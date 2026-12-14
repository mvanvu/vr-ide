//! End to end through a real OpenSSH (D33): a user-level `sshd` on 127.0.0.1 with a temp host
//! key, its own `authorized_keys` and a high port, stopped after the test. vr-ide's headless
//! master logs in with the key, the helper from `dist/server` is installed and started through
//! the master, the master is killed (the helper's session ends, no process of it is left), and
//! a second master reuses the installed helper (AC-R3, AC-R13, AC-R15, AC-R16,
//! SEC-R2, SEC-R20, SEC-R25).
//!
//! Without `/usr/sbin/sshd` the test fails like a missing build (`common::cannot_run`), unless
//! `VR_REMOTE_E2E_SKIP=1` is set. The session's `HOME` is set to a temp folder by the sshd config
//! (`SetEnv`), and the test checks that before anything is installed, so the user's real home is
//! never written; `PermitUserRC no` keeps sshd from running the user's own `~/.ssh/rc`.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use common::{RealSshd, SshdSetup, T, set_mode, sha};
use vr_fs::place::WorkspaceFs;
use vr_remote::builds::{CompiledBuild, HelperFile, HelperOptions, version_id};
use vr_remote::error::Step;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{LinkState, Remote};
use vr_remote::ssh::argv::forbidden_word;
use vr_remote::ssh::install::connect_with;
use vr_remote::ssh::master::{MasterEnd, master_argv};
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::ssh::{
    ConnectOptions, ControlMaster, Master, MasterAuth, MasterSpec, SshEndpoint, spawn_master,
};

static NEVER: AtomicBool = AtomicBool::new(false);

/// The shared user-level sshd, the client key it accepts and vr-ide's state folder.
struct Rig {
    sshd: RealSshd,
    state: PathBuf,
    _work: tempfile::TempDir,
}

impl std::ops::Deref for Rig {
    type Target = RealSshd;

    fn deref(&self) -> &RealSshd {
        &self.sshd
    }
}

impl Rig {
    fn start() -> Rig {
        let work = tempfile::Builder::new().prefix("r30s-").tempdir().unwrap();
        let dir = work.path().canonicalize().unwrap();
        set_mode(&dir, 0o700);
        let state = dir.join("state");
        fs::create_dir(&state).unwrap();
        set_mode(&state, 0o700);
        let key = dir.join("client_key");
        common::keygen(&key, "");
        let sshd = RealSshd::start(&SshdSetup {
            authorized: vec![dir.join("client_key.pub")],
            identity: Some(key),
            ..SshdSetup::default()
        });
        sshd.trust();
        Rig {
            sshd,
            state,
            _work: work,
        }
    }

    /// The words that name the server to ssh.
    fn target(&self) -> Vec<OsString> {
        vec![
            "-p".into(),
            self.port.to_string().into(),
            "127.0.0.1".into(),
        ]
    }

    fn ep(&self) -> SshEndpoint {
        SshEndpoint::new(
            self.ssh(),
            self.target(),
            std::env::var_os("PATH").unwrap_or_default(),
            Vec::new(),
            self.state.clone(),
        )
    }
}

/// vr-ide's headless master: a key login (the client key has no passphrase, so no askpass).
fn master_spec() -> MasterSpec {
    MasterSpec {
        auth: MasterAuth::Default,
        connect_timeout: Duration::from_secs(10),
        env: Vec::new(),
    }
}

/// Starts the headless master and waits until it answers on vr-ide's socket.
fn start_master(s: &Rig, cm: &ControlMaster) -> Master {
    let ep = s.ep();
    let master = spawn_master(&ep, cm, &master_spec(), &NEVER).expect("spawn the master");
    let up = master.wait_up(cm, &ep, T, &NEVER);
    assert!(
        up.is_ok(),
        "the master answers: {up:?}; sshd log: {}",
        fs::read_to_string(s.dir.join("sshd.log")).unwrap_or_default()
    );
    master
}

/// Processes running the installed helper.
fn helpers(installed: &Path) -> Vec<i32> {
    let mut out = Vec::new();
    for e in fs::read_dir("/proc").unwrap().flatten() {
        let Some(n) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        // By command line: the helper is not dumpable, so its `exe` link cannot be read.
        if common::alive(n)
            && common::cmdline(n).starts_with(&format!("{} --stdio", installed.display()))
        {
            out.push(n);
        }
    }
    out
}

fn connect(s: &Rig, cm: &ControlMaster, b: &common::Built) -> (Remote, Vec<Step>) {
    let mut opts = ConnectOptions::new(
        InstallDir::default(),
        HelperOptions {
            exe_dir: s.dir.join("nowhere"),
            cache_dir: s.dir.join("nowhere"),
            download: false,
        },
    );
    opts.session.ping_every = Duration::from_secs(3600);
    opts.session.stall_after = Duration::from_secs(7200);
    let table = [CompiledBuild {
        triple: b.triple,
        sha256: b.sha256,
        size: b.size,
    }];
    let bb = b.clone();
    let locate = move |_t: &str, _p: &dyn Fn(u64, u64), _c: &AtomicBool| {
        Ok(HelperFile {
            path: bb.path.clone(),
            sha256: bb.sha256,
            size: bb.size,
        })
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let r = connect_with(
        &s.ep(),
        cm,
        &opts,
        &table,
        &locate,
        &tx,
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap_or_else(|e| {
        panic!(
            "connect through sshd: {e} ({e:?}); sshd log: {}",
            fs::read_to_string(s.dir.join("sshd.log")).unwrap_or_default()
        )
    });
    drop(tx);
    (r, rx.iter().collect())
}

#[test]
fn e2e_sshd_master_install_kill_of_the_master_and_a_second_master() {
    if let Some(why) = common::sshd_missing(false) {
        common::cannot_run(
            "e2e_sshd_master_install_kill_of_the_master_and_a_second_master",
            &why,
        );
        return;
    }
    let Some(b) = need!("e2e_sshd_master_install_kill_of_the_master_and_a_second_master") else {
        return;
    };
    let s = Rig::start();
    let cm = ControlMaster::plan(&s.state, None, false).expect("control master");
    let ep = s.ep();
    let master = start_master(&s, &cm);
    // vr-ide's own words never widen ssh (SEC-R25).
    let words: Vec<OsString> = master_argv(
        &cm,
        &ep,
        &master_spec(),
        master.version(),
        master.config().host_key,
    )
    .expect("master argv");
    let own: Vec<OsString> = words[..words.len() - s.target().len()].to_vec();
    assert_eq!(forbidden_word(&own, true), None, "{words:?}");

    // Safety before any install: the session's HOME is the temp home, not the user's.
    let mut probe: Vec<OsString> = vec![
        "-o".into(),
        format!("ControlPath={}", cm.socket().unwrap().display()).into(),
        "-o".into(),
        "BatchMode=yes".into(),
    ];
    probe.extend(s.target());
    probe.push("printf %s \"$HOME\"".into());
    let out = ep
        .command(&probe)
        .stdin(Stdio::null())
        .output()
        .expect("probe HOME");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        s.home.to_string_lossy(),
        "sshd SetEnv HOME took effect: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let (remote, steps) = connect(&s, &cm, &b);
    let installed = s
        .home
        .join(".vr-ide-server")
        .join(version_id(&b.sha256))
        .join("vr-server");
    assert!(steps.iter().any(|st| matches!(st, Step::Uploading { .. })));
    assert_eq!(sha(&fs::read(&installed).unwrap()), b.sha256);
    assert_eq!(common::mode_of(&installed), 0o500);
    let w = s.home.join("w");
    fs::create_dir(&w).unwrap();
    fs::write(w.join("a.txt"), "over real ssh\n").unwrap();
    let place = RemoteFs::new(remote.clone());
    let root = place.open_root(&w).unwrap();
    let doc = place.open_doc(&root.join("a.txt"), 1 << 20, false).unwrap();
    assert_eq!(doc.buffer.text().to_string(), "over real ssh\n");
    let running = helpers(&installed);
    assert_eq!(running.len(), 1, "one helper: {running:?}");

    // The master dies: the channel goes with it, the helper sees the end and exits.
    let pid = rustix::process::Pid::from_raw(master.pid()).expect("master pid");
    rustix::process::kill_process(pid, rustix::process::Signal::KILL).expect("kill the master");
    assert!(
        common::wait_for(T, || remote.state() != LinkState::Connected),
        "the client sees the drop"
    );
    assert!(
        common::wait_for(common::AFTER_DROP, || helpers(&installed).is_empty()),
        "no helper left after the grace"
    );
    assert!(
        common::wait_for(T, || master.exited().is_some()),
        "the killed master is reaped"
    );
    drop(master);
    remote.shutdown(true);

    // A second master: the installed helper is reused.
    let ino = fs::metadata(&installed).unwrap().ino();
    let master = start_master(&s, &cm);
    let (remote, steps) = connect(&s, &cm, &b);
    assert!(
        !steps.iter().any(|st| matches!(st, Step::Uploading { .. })),
        "no second upload"
    );
    assert_eq!(fs::metadata(&installed).unwrap().ino(), ino);
    let place = RemoteFs::new(remote.clone());
    assert!(place.open_root(&w).is_ok());

    // Disconnect: helper exits, the master ends with `-O exit` first (it never needs SIGKILL),
    // its socket and socket folder are gone (AC-R16).
    remote.shutdown(true);
    assert_ne!(master.end(&ep, &cm), MasterEnd::Killed);
    assert!(
        common::wait_for(T, || helpers(&installed).is_empty()),
        "the helper exits on shutdown"
    );
    assert!(!cm.socket().unwrap().exists(), "control socket removed");
    assert!(
        common::wait_for(T, || common::procs_under(&s.state).is_empty()),
        "no local ssh left: {:?}",
        common::procs_under(&s.state)
    );
}
