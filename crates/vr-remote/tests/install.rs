//! ssh bootstrap against `tests/bin/fake-ssh`: probe, upload, launch, ControlMaster and argv rules.
//!
//! The fake ssh runs the remote command locally with `HOME` set to a temp folder. The "helper" it
//! uploads and starts is a small shell script whose sha256 is the test's compiled hash; it records
//! each start and then runs this test binary as `fake_helper_entry`, which serves the real
//! `vr_server` protocol on stdin/stdout. No network and no real ssh are used.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use vr_remote::builds::{CompiledBuild, HelperFile, HelperOptions, TRIPLES, version_id};
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::{FORBIDDEN, forbidden_word};
use vr_remote::ssh::control::{ControlMaster, SOCKET_PATH_MAX, user_config};
use vr_remote::ssh::install::connect_with;
use vr_remote::ssh::scripts::{self, InstallDir};
use vr_remote::ssh::{ConnectOptions, SshEndpoint};

const FAKE_SSH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-ssh");
const FAKE_UNAME_FREEBSD: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-uname-freebsd");
const TARGET: &str = "testhost";

/// Runs only when started by the fake helper script: serves the real protocol on stdio.
#[test]
fn fake_helper_entry() {
    let Some(dir) = std::env::var_os("VR_REMOTE_FAKE_INSTALL") else {
        return;
    };
    let stdin = fs::File::from(io::stdin().as_fd().try_clone_to_owned().expect("stdin"));
    let stdout = fs::File::from(io::stdout().as_fd().try_clone_to_owned().expect("stdout"));
    let opts = vr_server::ServeOptions {
        install_dir: Some(PathBuf::from(dir)),
        grace: Duration::from_millis(200),
        silence: Duration::from_secs(5),
        ..Default::default()
    };
    let _ = vr_server::serve(stdin, stdout, opts);
    std::process::exit(0);
}

fn local_triple() -> (&'static str, &'static str) {
    if std::env::consts::ARCH == "aarch64" {
        (TRIPLES[1], TRIPLES[0])
    } else {
        (TRIPLES[0], TRIPLES[1])
    }
}

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

fn set_mode(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).expect("chmod");
}

struct Host {
    _root: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    state: PathBuf,
    helper: PathBuf,
    bytes: Vec<u8>,
}

impl Host {
    fn new() -> Host {
        Host::with_padding(0)
    }

    /// `pad` extra bytes in the helper script, for uploads that take more than one write.
    fn with_padding(pad: usize) -> Host {
        let tmp = tempfile::Builder::new()
            .prefix("r14-")
            .tempdir()
            .expect("temp dir");
        let root = tmp.path().to_path_buf();
        let bin = root.join("bin");
        let home = root.join("home");
        let state = root.join("state");
        for d in [&bin, &home, &state] {
            fs::create_dir(d).expect("mkdir");
            set_mode(d, 0o700);
        }
        // A link, not a copy: writing an executable while sibling test threads fork leaks the write
        // handle into a child, and exec then fails with ETXTBSY (reported as NoSsh).
        symlink(FAKE_SSH, bin.join("ssh")).expect("link fake ssh");
        fs::write(bin.join("home"), home.as_os_str().as_encoded_bytes()).expect("home");
        let exe = std::env::current_exe().expect("test binary");
        let mut script = format!(
            "#!/bin/sh\necho \"run $*\" >> {logs}/exec.log\n\
             if [ -e {logs}/root ] && [ \"$2\" != --allow-root ]; then echo 'vr-server: refusing root' >&2; exit 3; fi\n\
             VR_REMOTE_FAKE_INSTALL=$(dirname \"$(dirname \"$0\")\") exec {exe} fake_helper_entry --exact --nocapture --test-threads=1 -q\n",
            logs = root.display(),
            exe = exe.display(),
        );
        if pad > 0 {
            script.push('#');
            script.push_str(&"x".repeat(pad));
            script.push('\n');
        }
        let helper = root.join("local-vr-server");
        fs::write(&helper, script.as_bytes()).expect("helper");
        Host {
            _root: tmp,
            root,
            bin,
            home,
            state,
            helper,
            bytes: script.into_bytes(),
        }
    }

    fn table(&self) -> Vec<CompiledBuild> {
        let (local, other) = local_triple();
        let (sha256, size) = (sha(&self.bytes), self.bytes.len() as u64);
        vec![
            CompiledBuild {
                triple: local,
                sha256,
                size,
            },
            CompiledBuild {
                triple: other,
                sha256,
                size,
            },
        ]
    }

    fn ep(&self) -> SshEndpoint {
        SshEndpoint {
            ssh: self.bin.join("ssh"),
            target: vec![TARGET.into()],
            path_env: std::env::var_os("PATH").unwrap_or_default(),
            env_remove: vec!["VR_REMOTE_FAKE_INSTALL".into()],
            cwd: self.state.clone(),
        }
    }

    fn cm(&self) -> ControlMaster {
        ControlMaster::plan(&self.state, None, false).expect("control master")
    }

    fn mode(&self, m: &str) {
        fs::write(self.bin.join("mode"), m).expect("mode");
    }

    fn options(&self, dir: InstallDir) -> ConnectOptions {
        let mut o = ConnectOptions::new(
            dir,
            HelperOptions {
                exe_dir: self.root.join("nowhere"),
                cache_dir: self.root.join("nowhere"),
                download: false,
            },
        );
        o.session.ping_every = Duration::from_secs(3600);
        o.session.stall_after = Duration::from_secs(7200);
        o
    }

    fn connect(&self, opts: &ConnectOptions) -> Outcome {
        self.connect_cancel(opts, Arc::new(AtomicBool::new(false)), |_, _| {})
    }

    fn connect_cancel(
        &self,
        opts: &ConnectOptions,
        cancel: Arc<AtomicBool>,
        on_step: impl Fn(&Step, &AtomicBool) + Send + 'static,
    ) -> Outcome {
        let located = AtomicUsize::new(0);
        let helper = self.helper.clone();
        let table = self.table();
        let first = table[0];
        let locate = |t: &str, _p: &dyn Fn(u64, u64), _c: &AtomicBool| {
            located.fetch_add(1, Ordering::SeqCst);
            assert!(TRIPLES.contains(&t));
            Ok(HelperFile {
                path: helper.clone(),
                sha256: first.sha256,
                size: first.size,
            })
        };
        let (tx, rx) = mpsc::channel();
        let watcher = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                let mut steps = Vec::new();
                while let Ok(s) = rx.recv() {
                    on_step(&s, &cancel);
                    steps.push(s);
                }
                steps
            })
        };
        let started = Instant::now();
        let res = connect_with(&self.ep(), &self.cm(), opts, &table, &locate, &tx, &cancel);
        let took = started.elapsed();
        drop(tx);
        Outcome {
            res,
            steps: watcher.join().expect("steps"),
            located: located.load(Ordering::SeqCst),
            took,
        }
    }

    /// Every ssh call as its argv words.
    fn calls(&self) -> Vec<Vec<String>> {
        let log = fs::read_to_string(self.bin.join("argv.log")).unwrap_or_default();
        log.lines()
            .map(|l| {
                l.split('\u{1f}')
                    .filter(|w| !w.is_empty())
                    .map(String::from)
                    .collect()
            })
            .collect()
    }

    /// The remote scripts that ran, by name.
    fn scripts_run(&self) -> Vec<&'static str> {
        self.calls()
            .iter()
            .filter_map(|c| {
                let pos = c.iter().position(|w| w == "--")?;
                let script = c.get(pos + 4)?;
                scripts::ALL
                    .iter()
                    .find(|(_, s)| *script == format!("'{s}'"))
                    .map(|(n, _)| *n)
            })
            .collect()
    }

    fn execs(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("exec.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn install_dir(&self) -> PathBuf {
        self.home.join(".vr-ide-server")
    }

    fn version_dir(&self) -> PathBuf {
        self.install_dir().join(version_id(&sha(&self.bytes)))
    }

    fn temps(&self) -> Vec<String> {
        fs::read_dir(self.version_dir())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with(".vr-server.tmp."))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A remote PATH folder with the tools the scripts use, minus `drop`, plus `extra` stubs (name, path of a committed script).
    fn remote_path(&self, drop: &[&str], extra: &[(&str, &str)]) {
        let dir = self.root.join("rbin");
        fs::create_dir_all(&dir).expect("rbin");
        for tool in [
            "sh",
            "id",
            "ls",
            "uname",
            "mkdir",
            "cat",
            "wc",
            "chmod",
            "mv",
            "rm",
            "find",
            "dirname",
            "head",
            "sha256sum",
            "shasum",
            "openssl",
        ] {
            if drop.contains(&tool) {
                continue;
            }
            let Some(src) = ["/usr/bin", "/bin"]
                .iter()
                .map(|d| Path::new(d).join(tool))
                .find(|p| p.exists())
            else {
                continue;
            };
            let _ = symlink(src, dir.join(tool));
        }
        for (name, src) in extra {
            // Linked, never written here: a write handle leaked into a forked child would make
            // the later exec fail with ETXTBSY.
            let p = dir.join(name);
            let _ = fs::remove_file(&p);
            symlink(src, &p).expect("link tool");
        }
        fs::write(self.bin.join("path"), dir.as_os_str().as_encoded_bytes()).expect("path");
    }
}

struct Outcome {
    res: Result<Remote, ConnectError>,
    steps: Vec<Step>,
    located: usize,
    took: Duration,
}

impl Outcome {
    fn err(self) -> ConnectError {
        match self.res {
            Ok(_) => panic!("connect succeeded"),
            Err(e) => e,
        }
    }

    fn remote(self) -> Remote {
        match self.res {
            Ok(r) => r,
            Err(e) => panic!("connect failed: {e} ({e:?})"),
        }
    }
}

fn bad_dir() -> ConnectError {
    ConnectError::BadDir {
        dir: "~/.vr-ide-server".into(),
        why: "link, owner or mode check failed",
    }
}

/// Own words: everything before the target word.
fn own_words(call: &[String]) -> Vec<OsString> {
    call.iter()
        .take_while(|w| *w != TARGET)
        .map(OsString::from)
        .collect()
}

fn gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let Some(p) = rustix::process::Pid::from_raw(pid) else {
            return true;
        };
        if rustix::process::test_kill_process(p).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn install_fresh_host_uploads_verifies_and_launches() {
    let h = Host::new();
    let out = h.connect(&h.options(InstallDir::default()));
    let (steps, located) = (out.steps.clone(), out.located);
    let remote = out.remote();

    // Layout and modes (AC-R3): folders 0700, helper 0500 with the compiled sha256.
    let m = |p: &Path| fs::symlink_metadata(p).expect("meta").mode() & 0o7777;
    assert_eq!(m(&h.install_dir()), 0o700);
    assert_eq!(m(&h.version_dir()), 0o700);
    let installed = h.version_dir().join("vr-server");
    assert_eq!(m(&installed), 0o500);
    assert_eq!(sha(&fs::read(&installed).expect("read")), sha(&h.bytes));
    assert!(h.temps().is_empty());
    assert_eq!(located, 1);
    assert_eq!(h.scripts_run(), ["PROBE", "UPLOAD", "LAUNCH"]);
    assert_eq!(h.execs(), ["run --stdio"]);

    // Progress shows each step in order.
    let kinds: Vec<&str> = steps
        .iter()
        .map(|s| match s {
            Step::Probing => "probe",
            Step::Locating => "locate",
            Step::Downloading { .. } => "download",
            Step::Uploading { .. } => "upload",
            Step::Starting => "start",
            Step::Ready => "ready",
        })
        .collect();
    let mut dedup = kinds.clone();
    dedup.dedup();
    assert_eq!(dedup, ["probe", "locate", "upload", "start", "ready"]);
    let total = h.bytes.len() as u64;
    assert!(steps.contains(&Step::Uploading { sent: total, total }));

    // Every ssh call: cwd = state dir, own options first, no widening word, BatchMode on every
    // hidden call, `--` before the remote command, which is the constant plus checked args only
    // (no nonce, host name or path from the server) (SEC-R3, SEC-R24, SEC-R25).
    let cwds = fs::read_to_string(h.bin.join("cwd.log")).expect("cwd log");
    assert!(cwds.lines().all(|l| Path::new(l) == h.state));
    let socket = h.cm_socket_prefix();
    for call in h.calls() {
        let own = own_words(&call);
        assert_eq!(forbidden_word(&own, false), None, "{call:?}");
        assert!(
            own.windows(2)
                .any(|w| w[0] == "-o" && w[1] == "BatchMode=yes")
        );
        assert!(
            own.windows(2)
                .any(|w| w[0] == "-o" && w[1] == "ControlMaster=no")
        );
        assert!(own.iter().any(|w| {
            w.to_string_lossy()
                .starts_with(&format!("ControlPath={socket}"))
        }));
        let t = call.iter().position(|w| w == TARGET).expect("target");
        assert_eq!(call[t + 1], "--");
        let cmd = &call[t + 2..];
        assert_eq!(&cmd[..3], ["exec", "sh", "-c"]);
        assert_eq!(cmd[4], "vr-ide");
        assert!(cmd[5..].iter().all(|a| scripts::arg_ok(a)), "{cmd:?}");
        assert!(!cmd.iter().any(|a| a.contains(TARGET)));
    }
    remote.shutdown(false);
}

impl Host {
    fn cm_socket_prefix(&self) -> String {
        self.state.join("cm").display().to_string()
    }
}

#[test]
fn install_present_helper_is_not_uploaded_again() {
    let h = Host::new();
    let opts = h.options(InstallDir::default());
    h.connect(&opts).remote().shutdown(false);
    fs::remove_file(h.bin.join("argv.log")).expect("reset log");

    let out = h.connect(&opts);
    assert_eq!(
        out.located, 0,
        "no lookup or download when the helper matches"
    );
    assert!(
        !out.steps
            .iter()
            .any(|s| matches!(s, Step::Uploading { .. }))
    );
    out.remote().shutdown(false);
    assert_eq!(h.scripts_run(), ["PROBE", "LAUNCH"]);
}

#[test]
fn install_tampered_helper_is_replaced_and_never_run() {
    let h = Host::new();
    let vd = h.version_dir();
    fs::create_dir_all(&vd).expect("mkdir");
    set_mode(&h.install_dir(), 0o700);
    set_mode(&vd, 0o700);
    let evil = format!(
        "#!/bin/sh\necho TAMPERED >> {}/exec.log\n",
        h.root.display()
    );
    fs::write(vd.join("vr-server"), evil).expect("tampered");
    set_mode(&vd.join("vr-server"), 0o700);

    let out = h.connect(&h.options(InstallDir::default()));
    out.remote().shutdown(false);
    assert_eq!(h.scripts_run(), ["PROBE", "UPLOAD", "LAUNCH"]);
    assert_eq!(h.execs(), ["run --stdio"]);
    assert_eq!(
        sha(&fs::read(vd.join("vr-server")).expect("read")),
        sha(&h.bytes)
    );
}

#[test]
fn install_launch_that_finds_a_changed_helper_reinstalls_once() {
    let h = Host::new();
    let opts = h.options(InstallDir::default());
    h.connect(&opts).remote().shutdown(false);
    fs::remove_file(h.bin.join("argv.log")).expect("reset log");
    fs::remove_file(h.root.join("exec.log")).expect("reset exec log");
    // The helper changes between the probe (ok) and the launch: the launch refuses (41), the
    // client uploads once and launches again; the changed file never runs.
    h.mode("tamper-after-probe");
    let out = h.connect(&opts);
    out.remote().shutdown(false);
    assert_eq!(h.scripts_run(), ["PROBE", "LAUNCH", "UPLOAD", "LAUNCH"]);
    assert_eq!(h.execs(), ["run --stdio"]);
}

#[test]
fn install_unsafe_folders_are_refused_and_nothing_runs() {
    type Setup = fn(&Host);
    let cases: [(&str, Setup); 6] = [
        ("install dir is a link", |h| {
            let real = h.home.join("real");
            fs::create_dir(&real).expect("mkdir");
            set_mode(&real, 0o700);
            symlink(&real, h.install_dir()).expect("symlink");
        }),
        ("install dir 0777", |h| {
            fs::create_dir(h.install_dir()).expect("mkdir");
            set_mode(&h.install_dir(), 0o777);
        }),
        ("install dir group-writable", |h| {
            fs::create_dir(h.install_dir()).expect("mkdir");
            set_mode(&h.install_dir(), 0o770);
        }),
        ("HOME 0777", |h| set_mode(&h.home, 0o777)),
        ("version dir is a link", |h| {
            fs::create_dir(h.install_dir()).expect("mkdir");
            set_mode(&h.install_dir(), 0o700);
            let real = h.home.join("elsewhere");
            fs::create_dir(&real).expect("mkdir");
            set_mode(&real, 0o700);
            symlink(&real, h.version_dir()).expect("symlink");
        }),
        ("installed helper is a link", |h| {
            fs::create_dir_all(h.version_dir()).expect("mkdir");
            set_mode(&h.install_dir(), 0o700);
            set_mode(&h.version_dir(), 0o700);
            let real = h.home.join("other-helper");
            fs::write(&real, &h.bytes).expect("write");
            set_mode(&real, 0o700);
            symlink(&real, h.version_dir().join("vr-server")).expect("symlink");
        }),
    ];
    for (name, setup) in cases {
        let h = Host::new();
        setup(&h);
        let res = h.connect(&h.options(InstallDir::default())).res;
        if name == "installed helper is a link" {
            // A link in place of the helper is replaced by a verified copy; the link target
            // never runs.
            res.expect("replaced").shutdown(false);
            assert!(
                !fs::symlink_metadata(h.version_dir().join("vr-server"))
                    .expect("meta")
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(h.execs(), ["run --stdio"], "{name}");
            continue;
        }
        let err = res.err().unwrap_or_else(|| panic!("{name}: connected"));
        assert_eq!(err, bad_dir(), "{name}");
        assert!(
            err.to_string().contains("~/.vr-ide-server"),
            "{name}: {err}"
        );
        assert!(h.execs().is_empty(), "{name}: helper ran");
        assert_eq!(h.scripts_run(), ["PROBE"], "{name}");
        assert!(h.temps().is_empty(), "{name}");
    }
}

#[test]
fn install_parent_folder_rules_for_a_nested_setting() {
    // ~/apps/vr: `apps` group-writable → refused; sticky + group-writable → allowed.
    let h = Host::new();
    let apps = h.home.join("apps");
    fs::create_dir(&apps).expect("mkdir");
    set_mode(&apps, 0o770);
    let dir = InstallDir::parse("~/apps/vr").expect("setting");
    let err = h.connect(&h.options(dir.clone())).err();
    assert!(matches!(err, ConnectError::BadDir { ref dir, .. } if dir == "~/apps/vr"));
    assert!(h.execs().is_empty());

    set_mode(&apps, 0o1770);
    h.connect(&h.options(dir.clone())).remote().shutdown(false);
    assert_eq!(h.execs(), ["run --stdio"]);

    // A parent that is a link is refused even when its target is private.
    let h = Host::new();
    let real = h.home.join("real-apps");
    fs::create_dir(&real).expect("mkdir");
    set_mode(&real, 0o700);
    symlink(&real, h.home.join("apps")).expect("symlink");
    let err = h.connect(&h.options(dir)).err();
    assert!(matches!(err, ConnectError::BadDir { .. }));
    assert!(h.execs().is_empty());
}

#[test]
fn install_without_hasher_refuses_before_upload() {
    let h = Host::new();
    h.remote_path(&["sha256sum", "shasum", "openssl"], &[]);
    let out = h.connect(&h.options(InstallDir::default()));
    assert_eq!(out.located, 0);
    assert_eq!(out.err(), ConnectError::NoHasher);
    assert_eq!(h.scripts_run(), ["PROBE"]);
    assert!(!h.install_dir().exists(), "nothing created");
    assert!(h.execs().is_empty());
}

#[test]
fn install_unsupported_system_uploads_nothing() {
    let h = Host::new();
    h.remote_path(&["uname"], &[("uname", FAKE_UNAME_FREEBSD)]);
    let out = h.connect(&h.options(InstallDir::default()));
    assert_eq!(out.located, 0);
    let err = out.err();
    assert_eq!(
        err,
        ConnectError::Unsupported {
            os: "FreeBSD".into(),
            arch: "amd64".into()
        }
    );
    assert!(err.to_string().contains("FreeBSD"));
    assert_eq!(h.scripts_run(), ["PROBE"]);
    assert!(!h.install_dir().exists());
}

#[test]
fn install_truncated_upload_leaves_nothing() {
    let h = Host::new();
    h.mode("truncate");
    let out = h.connect(&h.options(InstallDir::default()));
    assert_eq!(out.err(), ConnectError::HashMismatch);
    assert!(!h.version_dir().join("vr-server").exists());
    assert!(h.temps().is_empty(), "the trap removed the temp file");
    assert!(h.execs().is_empty());
    assert_eq!(h.scripts_run(), ["PROBE", "UPLOAD"]);
}

#[test]
fn install_banner_before_answers_is_ignored() {
    let h = Host::new();
    h.mode("banner");
    h.connect(&h.options(InstallDir::default()))
        .remote()
        .shutdown(false);
    assert_eq!(h.execs(), ["run --stdio"]);
}

#[test]
fn install_login_prompt_on_a_hidden_call_fails_fast() {
    let h = Host::new();
    h.mode("password");
    let out = h.connect(&h.options(InstallDir::default()));
    assert!(out.took < Duration::from_secs(10));
    assert_eq!(out.err(), ConnectError::AuthNeeded);

    // ssh failing for another reason while the master is gone: log in again.
    let h = Host::new();
    h.mode("fail255");
    assert_eq!(
        h.connect(&h.options(InstallDir::default())).err(),
        ConnectError::MasterGone
    );
    // ... and with the master alive the ssh error is kept for Details only.
    fs::write(h.bin.join("master"), "").expect("master");
    let err = h.connect(&h.options(InstallDir::default())).err();
    let ConnectError::Ssh { code, tail } = &err else {
        panic!("{err:?}")
    };
    assert_eq!(*code, Some(255));
    assert!(tail.contains("Connection refused"));
    assert!(
        !err.to_string().contains("refused"),
        "remote text stays out of the message"
    );
    assert!(!format!("{err:?}").contains("refused"), "and out of Debug");
}

#[test]
fn install_cancel_during_upload_stops_ssh() {
    let h = Host::with_padding(1024 * 1024);
    h.mode("stall");
    let cancel = Arc::new(AtomicBool::new(false));
    let pid_file = h.bin.join("upload.pid");
    let out = h.connect_cancel(
        &h.options(InstallDir::default()),
        cancel,
        move |s, cancel| {
            if matches!(s, Step::Uploading { sent, .. } if *sent > 0) {
                // The first bytes can reach the pipe before the fake ssh has recorded its pid; cancel
                // only once it has, or there is no process to prove gone.
                let deadline = Instant::now() + Duration::from_secs(10);
                // The file is created before the pid is written, so wait for content.
                while !fs::read_to_string(&pid_file).is_ok_and(|s| !s.trim().is_empty())
                    && Instant::now() < deadline
                {
                    std::thread::park_timeout(Duration::from_millis(1));
                }
                cancel.store(true, Ordering::SeqCst);
            }
        },
    );
    assert!(out.took < Duration::from_secs(10));
    assert_eq!(out.err(), ConnectError::Cancelled);
    let pid: i32 = fs::read_to_string(h.bin.join("upload.pid"))
        .expect("upload pid")
        .trim()
        .parse()
        .expect("pid");
    assert!(gone(pid), "the ssh process of the upload is gone");
    assert!(!h.version_dir().join("vr-server").exists());
    assert!(h.execs().is_empty());
}

#[test]
fn install_cancel_before_start_runs_nothing() {
    let h = Host::new();
    let out = h.connect_cancel(
        &h.options(InstallDir::default()),
        Arc::new(AtomicBool::new(true)),
        |_, _| {},
    );
    assert_eq!(out.err(), ConnectError::Cancelled);
    assert!(h.calls().is_empty());
}

#[test]
fn install_parallel_connects_converge() {
    let h = Arc::new(Host::new());
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let h = h.clone();
            std::thread::spawn(move || {
                h.connect(&h.options(InstallDir::default()))
                    .remote()
                    .shutdown(false);
            })
        })
        .collect();
    for t in threads {
        t.join().expect("connect thread");
    }
    let installed = fs::read(h.version_dir().join("vr-server")).expect("installed");
    assert_eq!(sha(&installed), sha(&h.bytes));
    assert!(h.temps().is_empty());
    assert_eq!(h.execs(), ["run --stdio", "run --stdio"]);
}

#[test]
fn install_root_needs_confirmation() {
    let h = Host::new();
    fs::write(h.root.join("root"), "").expect("root flag");
    let mut opts = h.options(InstallDir::default());
    assert_eq!(h.connect(&opts).err(), ConnectError::RootRefused);
    opts.allow_root = true;
    h.connect(&opts).remote().shutdown(false);
    assert_eq!(
        h.execs().last().map(String::as_str),
        Some("run --stdio --allow-root")
    );
    assert_eq!(h.scripts_run().last(), Some(&"LAUNCH"));
}

#[test]
fn install_altered_local_helper_is_refused_before_upload() {
    let h = Host::new();
    let mut changed = h.bytes.clone();
    changed[20] ^= 1;
    fs::write(&h.helper, changed).expect("alter");
    let err = h.connect(&h.options(InstallDir::default())).err();
    assert!(
        matches!(err, ConnectError::HelperFileChanged { .. }),
        "{err:?}"
    );
    assert_eq!(h.scripts_run(), ["PROBE"], "no upload call");
    assert!(!h.install_dir().exists());
}

#[test]
fn install_no_build_or_relative_ssh_spawns_nothing() {
    let h = Host::new();
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, _rx) = mpsc::channel();
    let locate = |_: &str,
                  _: &dyn Fn(u64, u64),
                  _: &AtomicBool|
     -> Result<HelperFile, ConnectError> { unreachable!() };
    let opts = h.options(InstallDir::default());
    let err = connect_with(&h.ep(), &h.cm(), &opts, &[], &locate, &tx, &cancel).err();
    assert_eq!(err, Some(ConnectError::NoHelperBuild));
    let mut ep = h.ep();
    ep.ssh = "ssh".into();
    let err = connect_with(&ep, &h.cm(), &opts, &h.table(), &locate, &tx, &cancel).err();
    assert_eq!(err, Some(ConnectError::NoSsh));
    assert!(h.calls().is_empty());
}

#[test]
fn install_shutdown_leaves_no_ssh_process() {
    let h = Host::new();
    let remote = h.connect(&h.options(InstallDir::default())).remote();
    let pid: i32 = fs::read_to_string(h.bin.join("launch.pid"))
        .expect("launch pid")
        .trim()
        .parse()
        .expect("pid");
    assert!(!gone_now(pid), "the launch channel runs while connected");
    remote.shutdown(false);
    assert!(gone(pid), "no ssh process of the window is left");
}

fn gone_now(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_none_or(|p| rustix::process::test_kill_process(p).is_err())
}

#[test]
fn install_ssh_control_master_folders_and_argv() {
    let h = Host::new();
    let cm = h.cm();
    let sock = cm.socket().expect("own socket").to_path_buf();
    let dir = sock.parent().expect("window dir").to_path_buf();
    assert!(sock.as_os_str().len() <= SOCKET_PATH_MAX);
    for d in [h.state.join("cm"), dir.clone()] {
        let m = fs::symlink_metadata(&d).expect("meta");
        assert!(m.is_dir());
        assert_eq!(m.mode() & 0o777, 0o700);
    }
    let name = dir
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with(&format!("{}-", std::process::id())));

    let ep = h.ep();
    let mut cp = OsString::from("ControlPath=");
    cp.push(&sock);
    let want: Vec<OsString> = vec![
        "-o".into(),
        "ControlMaster=auto".into(),
        "-o".into(),
        cp,
        "-o".into(),
        "ControlPersist=no".into(),
        "-N".into(),
        TARGET.into(),
    ];
    assert_eq!(cm.login_argv(&ep), want);
    assert_eq!(forbidden_word(&want[..want.len() - 1], true), None);

    // check follows the master; close sends -O exit and removes the folder (AC-R16).
    assert!(!cm.check(&ep));
    fs::write(h.bin.join("master"), "").expect("master");
    assert!(cm.check(&ep));
    cm.close(&ep);
    assert_eq!(
        fs::read_to_string(h.bin.join("ops.log")).expect("ops"),
        "exit\n"
    );
    assert!(!h.bin.join("master").exists());
    assert!(!dir.exists());
    let exit_call = h
        .calls()
        .into_iter()
        .find(|c| c.contains(&"exit".to_string()))
        .expect("exit call");
    assert!(
        exit_call
            .windows(2)
            .any(|w| w[0] == "-o" && w[1] == "BatchMode=yes")
    );
    assert!(exit_call.iter().any(|w| w.starts_with("ControlPath=")));
}

#[test]
fn install_ssh_user_control_path_adds_no_option_and_is_never_closed() {
    let h = Host::new();
    let cm = ControlMaster::plan(&h.state, None, true).expect("plan");
    assert!(!cm.owned() && cm.socket().is_none());
    let ep = h.ep();
    assert_eq!(
        cm.login_argv(&ep),
        ["-o", "ControlMaster=auto", "-N", TARGET].map(OsString::from)
    );
    cm.close(&ep);
    assert!(h.calls().is_empty(), "no -O exit to the user's master");
    assert!(!h.state.join("cm").exists());

    fs::write(
        h.bin.join("ssh-g"),
        "user me\ncontrolpath /home/me/.ssh/cm-%C\nforwardagent yes\n",
    )
    .expect("ssh-g");
    let cfg = user_config(&ep).expect("ssh -G");
    assert!(cfg.control_path && cfg.forward_agent);
    fs::write(h.bin.join("ssh-g"), "controlpath none\nforwardagent no\n").expect("ssh-g");
    let cfg = user_config(&ep).expect("ssh -G");
    assert!(!cfg.control_path && !cfg.forward_agent);
}

#[test]
fn install_ssh_control_folder_checks() {
    // Pre-created 0755 or as a link → refused.
    let h = Host::new();
    fs::create_dir(h.state.join("cm")).expect("mkdir");
    set_mode(&h.state.join("cm"), 0o755);
    assert!(matches!(
        ControlMaster::plan(&h.state, None, false),
        Err(ConnectError::LocalDir { .. })
    ));
    let h = Host::new();
    let real = h.root.join("real-cm");
    fs::create_dir(&real).expect("mkdir");
    set_mode(&real, 0o700);
    symlink(&real, h.state.join("cm")).expect("symlink");
    assert!(matches!(
        ControlMaster::plan(&h.state, None, false),
        Err(ConnectError::LocalDir {
            why: "is a link",
            ..
        })
    ));

    // A long state path falls back to the runtime folder; never /tmp.
    let h = Host::new();
    let long = h.state.join("x".repeat(80));
    fs::create_dir(&long).expect("mkdir");
    set_mode(&long, 0o700);
    // A runtime folder must not be under /tmp, and the target dir is too deep for a socket: a
    // short-lived folder in $HOME stands in for $XDG_RUNTIME_DIR.
    let home = std::env::var_os("HOME").expect("HOME");
    let rt_tmp = tempfile::Builder::new()
        .prefix(".r14-rt-")
        .tempdir_in(home)
        .expect("runtime stand-in");
    let rt = rt_tmp.path().to_path_buf();
    let cm = ControlMaster::plan(&long, Some(&rt), false).expect("runtime dir");
    let sock = cm.socket().expect("socket");
    assert!(sock.starts_with(rt.join("vr-ide-cm")));
    assert!(sock.as_os_str().len() <= SOCKET_PATH_MAX);
    assert!(matches!(
        ControlMaster::plan(&long, Some(Path::new("/tmp")), false),
        Err(ConnectError::LocalDir { .. })
    ));
    assert!(matches!(
        ControlMaster::plan(&long, None, false),
        Err(ConnectError::LocalDir { .. })
    ));
}

#[test]
fn install_ssh_forbidden_words_are_caught() {
    for w in FORBIDDEN {
        assert!(forbidden_word(&[OsString::from(w)], true).is_some(), "{w}");
    }
    assert!(forbidden_word(&["-o".into(), "ForwardAgent=yes".into()], false).is_some());
    assert!(forbidden_word(&["-o".into(), "ProxyCommand=nc %h".into()], false).is_some());
    assert!(forbidden_word(&["-N".into()], false).is_some());
    assert_eq!(forbidden_word(&["-N".into()], true), None);
    assert_eq!(
        forbidden_word(&["-o".into(), "BatchMode=yes".into(), "-T".into()], false),
        None
    );
}

#[test]
fn install_ssh_sources_have_no_elevation_and_one_script_builder() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ssh");
    for e in fs::read_dir(&dir).expect("src/ssh") {
        let p = e.expect("entry").path();
        let text = fs::read_to_string(&p).expect("read");
        let words: Vec<&str> = text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '+')
            .collect();
        for bad in [
            "sudo", "su", "doas", "pkexec", "+s", "u+s", "g+s", "4755", "setcap",
        ] {
            assert!(!words.contains(&bad), "{}: {bad}", p.display());
        }
        assert!(!text.contains("chmod +s"), "{}", p.display());
        let name = p.file_name().expect("name").to_string_lossy().into_owned();
        if name != "scripts.rs" {
            assert!(
                !text.contains("sh -c"),
                "{name}: a remote command outside scripts.rs"
            );
            assert!(!text.contains("\"-c\""), "{name}");
        }
    }
}

#[test]
fn install_scripts_run_under_bash_too() {
    // dash is /bin/sh here and runs every other test; bash as the remote `sh` must agree.
    let Some(bash) = ["/usr/bin/bash", "/bin/bash"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        eprintln!("skipped: no bash");
        return;
    };
    let h = Host::new();
    h.remote_path(&["sh"], &[]);
    symlink(bash, h.root.join("rbin/sh")).expect("sh -> bash");
    let opts = h.options(InstallDir::default());
    h.connect(&opts).remote().shutdown(false);
    h.connect(&opts).remote().shutdown(false);
    assert_eq!(
        h.scripts_run(),
        ["PROBE", "UPLOAD", "LAUNCH", "PROBE", "LAUNCH"]
    );
    assert_eq!(h.execs(), ["run --stdio", "run --stdio"]);
}

const FULL_DISK_MKDIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-mkdir-full");

fn is_root() -> bool {
    rustix::process::getuid().is_root()
}

/// Runs one script the way the fake ssh does (`env -i sh -c`), without a connect around it.
fn run_script(h: &Host, cmd: &scripts::RemoteCommand, stdin: &[u8]) -> Option<i32> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let path = fs::read_to_string(h.bin.join("path"))
        .unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let mut child = Command::new("/bin/sh")
        .env_clear()
        .env("HOME", &h.home)
        .env("PATH", path)
        .arg("-c")
        .arg(cmd.script())
        .arg("vr-ide")
        .args(cmd.args())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sh");
    let mut input = child.stdin.take().expect("stdin");
    let _ = input.write_all(stdin);
    drop(input);
    child.wait().expect("wait").code()
}

#[test]
fn install_full_disk_at_folder_creation_is_no_space() {
    let no_space = ConnectError::NoSpace {
        dir: "~/.vr-ide-server".into(),
    };
    // Fresh install: `mkdir "$D"` fails.
    let h = Host::new();
    h.remote_path(&[], &[("mkdir", FULL_DISK_MKDIR)]);
    let err = h.connect(&h.options(InstallDir::default())).err();
    assert_eq!(err, no_space);
    assert_eq!(h.scripts_run(), ["PROBE", "UPLOAD"]);
    assert!(!h.install_dir().exists());
    assert!(h.execs().is_empty());
    let b = h.table()[0];
    let upload = scripts::upload(&InstallDir::default(), &b, "0123456789abcdef").expect("cmd");
    assert_eq!(
        run_script(&h, &upload, &h.bytes),
        Some(scripts::EXIT_NO_SPACE)
    );

    // Upgrade: the install folder is there (an older version in it), the new version folder
    // cannot be made.
    let h = Host::new();
    fs::create_dir(h.install_dir()).expect("mkdir");
    set_mode(&h.install_dir(), 0o700);
    fs::create_dir(h.install_dir().join("0.0.1-old")).expect("mkdir");
    h.remote_path(&[], &[("mkdir", FULL_DISK_MKDIR)]);
    let err = h.connect(&h.options(InstallDir::default())).err();
    assert_eq!(err, no_space);
    assert!(err.to_string().contains("no space left"), "{err}");
    assert!(!h.version_dir().exists());
    assert!(h.execs().is_empty());
    assert_eq!(
        run_script(&h, &upload, &h.bytes),
        Some(scripts::EXIT_NO_SPACE)
    );
}

#[test]
fn install_read_only_folder_at_creation_stays_not_writable() {
    if is_root() {
        eprintln!("skipped: root can write any folder");
        return;
    }
    let not_writable = ConnectError::NotWritable {
        dir: "~/.vr-ide-server".into(),
    };
    // Fresh install under a home the account cannot write.
    let h = Host::new();
    set_mode(&h.home, 0o500);
    let err = h.connect(&h.options(InstallDir::default())).err();
    set_mode(&h.home, 0o700);
    assert_eq!(err, not_writable);
    assert!(!h.install_dir().exists());

    // Upgrade: the install folder is there but read-only.
    let h = Host::new();
    fs::create_dir(h.install_dir()).expect("mkdir");
    set_mode(&h.install_dir(), 0o500);
    let err = h.connect(&h.options(InstallDir::default())).err();
    set_mode(&h.install_dir(), 0o700);
    assert_eq!(err, not_writable);
    assert!(!h.version_dir().exists());
    assert!(h.execs().is_empty());
}

#[test]
fn install_missing_parent_of_a_nested_setting_is_named() {
    let h = Host::new();
    let dir = InstallDir::parse("~/apps/vr").expect("setting");
    let err = h.connect(&h.options(dir.clone())).err();
    assert_eq!(
        err,
        ConnectError::NoParent {
            dir: "~/apps/vr".into()
        }
    );
    let text = err.to_string();
    assert!(text.contains("parent folder does not exist"), "{text}");
    assert!(!text.contains("group or others"), "{text}");
    assert_eq!(h.scripts_run(), ["PROBE"]);
    assert!(!h.home.join("apps").exists());
    assert!(h.execs().is_empty());

    // UPLOAD and LAUNCH give the same answer when they run without a probe first.
    let b = h.table()[0];
    let upload = scripts::upload(&dir, &b, "0123456789abcdef").expect("cmd");
    let launch = scripts::launch(&dir, &b, false).expect("cmd");
    assert_eq!(
        run_script(&h, &upload, &h.bytes),
        Some(scripts::EXIT_NO_PARENT)
    );
    assert_eq!(run_script(&h, &launch, b""), Some(scripts::EXIT_NO_PARENT));
    assert!(!h.home.join("apps").exists());

    // A missing folder deeper down: `~/apps` is there, `~/apps/x` is not.
    fs::create_dir(h.home.join("apps")).expect("mkdir");
    set_mode(&h.home.join("apps"), 0o700);
    let deeper = InstallDir::parse("~/apps/x/vr").expect("setting");
    assert_eq!(
        h.connect(&h.options(deeper)).err(),
        ConnectError::NoParent {
            dir: "~/apps/x/vr".into()
        }
    );
}

#[test]
fn install_helper_refusing_its_install_id_names_the_folder() {
    // The scripts accept the folder, the helper then refuses its install id (a file of the wrong
    // size): the helper did run, so the message must not say nothing was run.
    let h = Host::new();
    fs::create_dir(h.install_dir()).expect("mkdir");
    set_mode(&h.install_dir(), 0o700);
    let id = h.install_dir().join("install-id");
    fs::write(&id, b"short").expect("id");
    set_mode(&id, 0o600);
    let err = h.connect(&h.options(InstallDir::default())).err();
    assert_eq!(
        err,
        ConnectError::InstallIdRefused {
            dir: "~/.vr-ide-server".into()
        }
    );
    let text = err.to_string();
    assert!(text.contains("~/.vr-ide-server"), "{text}");
    assert!(!text.contains("nothing was run"), "{text}");
    assert_eq!(h.execs(), ["run --stdio"]);
}

#[test]
fn install_exit_code_survives_stdout_closing_before_exit() {
    // ssh closes its stdout, then exits 3 (root refused) a moment later: the code still counts.
    let h = Host::new();
    h.mode("close-stdout");
    let out = h.connect(&h.options(InstallDir::default()));
    assert!(out.took < Duration::from_secs(10), "{:?}", out.took);
    assert_eq!(out.err(), ConnectError::RootRefused);
}
