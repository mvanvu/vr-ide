//! The headless ssh master against `tests/bin/fake-ssh`: argv per auth kind and ssh version,
//! the version floor, the host key word from `ssh -G -N`, the process (new session, no
//! terminal, stdin `/dev/null`, SIGTERM when vr-ide dies), how an early end is read, the end
//! order, the stale socket folder sweep and the forbidden words. No network and no real ssh.
//!
//! The fake's askpass is a link to the fake itself named `askpass`: it logs each prompt and its
//! parent pid, and answers with the file `reply` (or refuses without one).

mod common;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use common::{T, alive, client_log, wait_for};
use vr_remote::ssh::SshEndpoint;
use vr_remote::ssh::argv::{ASKPASS_ENV, FORBIDDEN, HOST_KEY_WORDS, forbidden_word};
use vr_remote::ssh::control::{ControlMaster, sweep_stale};
use vr_remote::ssh::master::{
    HostKeyCheck, MasterAuth, MasterEnd, MasterError, MasterExit, MasterSpec, SshNames,
    SshNamesError, SshVersion, classify_exit, host_key_dns_mismatch, master_argv, master_config,
    parse_master_config, parse_version, spawn_master, ssh_version,
};
use vr_remote::ssh::process::STDERR_TAIL;

const FAKE_SSH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-ssh");
const TARGET: &str = "host.example";
const KEY: &str = "/home/user/.ssh/id_example";
const CHILD_ENV: &str = "VR_REMOTE_MASTER_CHILD";
static NEVER: AtomicBool = AtomicBool::new(false);

fn v(major: u32, minor: u32) -> SshVersion {
    SshVersion { major, minor }
}

fn words(w: &[&str]) -> Vec<OsString> {
    w.iter().map(OsString::from).collect()
}

/// A fake host: `bin/ssh` and `bin/askpass` are links to the fake, `state` the state folder.
struct Rig {
    _tmp: Option<tempfile::TempDir>,
    root: PathBuf,
    bin: PathBuf,
    state: PathBuf,
}

impl Rig {
    fn new() -> Rig {
        let tmp = tempfile::Builder::new()
            .prefix("m-")
            .tempdir()
            .expect("temp");
        Rig::at(tmp.path().to_path_buf(), Some(tmp))
    }

    /// The rig of a parent test, from a child process.
    fn at(root: PathBuf, tmp: Option<tempfile::TempDir>) -> Rig {
        let (bin, state) = (root.join("bin"), root.join("state"));
        if tmp.is_some() {
            for d in [&bin, &state] {
                fs::create_dir(d).expect("mkdir");
                fs::set_permissions(d, fs::Permissions::from_mode(0o700)).expect("chmod");
            }
            // Links, not copies: writing an executable while sibling tests fork makes exec fail.
            symlink(FAKE_SSH, bin.join("ssh")).expect("ssh link");
            symlink(FAKE_SSH, bin.join("askpass")).expect("askpass link");
        }
        Rig {
            _tmp: tmp,
            root,
            bin,
            state,
        }
    }

    fn ep(&self) -> SshEndpoint {
        SshEndpoint::new(
            self.bin.join("ssh"),
            vec![TARGET.into()],
            std::env::var_os("PATH").unwrap_or_default(),
            vec![CHILD_ENV.into()],
            self.state.clone(),
        )
    }

    fn cm(&self) -> ControlMaster {
        ControlMaster::plan_owned(&self.state, None).expect("control master")
    }

    fn set(&self, name: &str, body: &str) {
        fs::write(self.bin.join(name), body).expect("write");
    }

    fn mode(&self, m: &str) {
        self.set("mode", m);
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.bin.join(name)).unwrap_or_default()
    }

    fn spec(&self, auth: MasterAuth) -> MasterSpec {
        MasterSpec {
            auth,
            connect_timeout: Duration::from_secs(5),
            env: vec![
                ("SSH_ASKPASS".into(), self.bin.join("askpass").into()),
                ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
                (
                    "VR_IDE_ASKPASS_SOCK".into(),
                    self.state.join("askpass").into(),
                ),
                (
                    "VR_IDE_ASKPASS_TOKEN".into(),
                    "0123456789abcdef0123456789abcdef".into(),
                ),
            ],
        }
    }

    /// Every ssh call as its words.
    fn calls(&self) -> Vec<Vec<String>> {
        self.read("argv.log")
            .lines()
            .map(|l| {
                l.split('\u{1f}')
                    .filter(|w| !w.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .collect()
    }

    fn master_calls(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|c| c.iter().any(|w| w == "ControlMaster=yes"))
            .collect()
    }

    fn spawned(&self) -> Vec<i32> {
        self.read("spawned.log")
            .lines()
            .filter_map(|l| l.parse().ok())
            .collect()
    }

    fn prompts(&self) -> Vec<String> {
        let log = self.read("askpass.log");
        log.split("\n--\n")
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Starts a master, waits for it, and hands back the master and how `wait_up` ended.
    fn start(&self, auth: MasterAuth) -> (vr_remote::ssh::Master, Result<(), MasterExit>) {
        let (ep, cm) = (self.ep(), self.cm());
        let m = spawn_master(&ep, &cm, &self.spec(auth), &NEVER).expect("spawn");
        let up = m.wait_up(&cm, &ep, T, &NEVER);
        (m, up)
    }

    /// [`Rig::start`] with a password login into the given socket folder.
    fn start_with(&self, cm: &ControlMaster) -> (vr_remote::ssh::Master, Result<(), MasterExit>) {
        let ep = self.ep();
        let m = spawn_master(&ep, cm, &self.spec(MasterAuth::Password), &NEVER).expect("spawn");
        let up = m.wait_up(cm, &ep, T, &NEVER);
        (m, up)
    }
}

/// Live processes whose process group is `pgid`.
fn group(pgid: i32) -> Vec<i32> {
    let mut out = Vec::new();
    for e in fs::read_dir("/proc").expect("proc").flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let f: Vec<&str> = rest.split_whitespace().collect();
        // After the name: state, ppid, pgrp, session.
        if f.get(2).and_then(|g| g.parse::<i32>().ok()) == Some(pgid) && alive(pid) {
            out.push(pid);
        }
    }
    out
}

/// (pgrp, session) of a live process.
fn pgrp_session(pid: i32) -> (i32, i32) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("stat");
    let (_, rest) = stat.rsplit_once(')').expect("stat shape");
    let f: Vec<i32> = rest
        .split_whitespace()
        .skip(1)
        .take(4)
        .map(|x| x.parse().expect("number"))
        .collect();
    (f[1], f[2])
}

// ------------------------------------------------------------------------------- argv

#[test]
fn master_argv_per_auth_kind_and_ssh_version() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    let sock = cm.socket().expect("own socket").to_path_buf();
    let mut cp = String::from("ControlPath=");
    cp.push_str(sock.to_str().expect("utf-8"));
    let log = cm.log_path().expect("own log");
    assert_eq!(log, sock.with_file_name("log"), "beside the socket");
    let log = log.to_str().expect("utf-8").to_string();
    let head = |fork: bool| {
        let mut w = vec![
            "-o",
            "ControlMaster=yes",
            "-o",
            &cp,
            "-o",
            "ControlPersist=no",
            "-o",
            "BatchMode=no",
            "-o",
            "NumberOfPasswordPrompts=1",
        ];
        if fork {
            w.extend(["-o", "ForkAfterAuthentication=no"]);
        }
        w.extend([
            "-o",
            "ConnectTimeout=5",
            "-o",
            "LogLevel=ERROR",
            "-E",
            &log,
            "-o",
            "VisualHostKey=no",
            "-o",
            "FingerprintHash=sha256",
        ]);
        words(&w)
    };
    let off = words(&[
        "-o",
        "PasswordAuthentication=no",
        "-o",
        "KbdInteractiveAuthentication=no",
    ]);
    let cases: [(MasterAuth, Vec<OsString>); 3] = [
        (MasterAuth::Password, vec![]),
        (
            MasterAuth::Key(KEY.into()),
            [words(&["-i", KEY, "-o", "IdentitiesOnly=yes"]), off.clone()].concat(),
        ),
        (MasterAuth::Default, off.clone()),
    ];
    for (auth, auth_words) in cases {
        for (ver, fork) in [
            (v(8, 4), false),
            (v(8, 6), false),
            (v(8, 7), true),
            (v(9, 6), true),
        ] {
            for check in [
                HostKeyCheck::Yes,
                HostKeyCheck::AcceptNew,
                HostKeyCheck::Ask,
            ] {
                let got = master_argv(&cm, &ep, &r.spec(auth.clone()), ver, check).expect("argv");
                let want = [
                    head(fork),
                    words(&["-o", check.word()]),
                    auth_words.clone(),
                    words(&["-N", TARGET]),
                ]
                .concat();
                assert_eq!(got, want, "{auth:?} {ver} {check:?}");
                let own = &got[..got.len() - 1];
                assert_eq!(forbidden_word(own, true), None, "{got:?}");
                assert!(!got.iter().any(|w| w == "StrictHostKeyChecking=no"));
            }
        }
    }
}

#[test]
fn master_argv_offers_only_the_saved_key_on_a_key_login() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    for auth in [
        MasterAuth::Key(KEY.into()),
        MasterAuth::Password,
        MasterAuth::Default,
    ] {
        let got =
            master_argv(&cm, &ep, &r.spec(auth.clone()), v(9, 6), HostKeyCheck::Ask).expect("argv");
        let only = got
            .windows(2)
            .filter(|w| w[0] == "-o" && w[1] == "IdentitiesOnly=yes")
            .count();
        let want = usize::from(matches!(auth, MasterAuth::Key(_)));
        assert_eq!(only, want, "{auth:?} {got:?}");
        assert!(
            !got.iter()
                .any(|w| w.to_string_lossy().starts_with("IdentitiesOnly=no")),
            "{got:?}"
        );
    }
}

/// `{:?}` of an endpoint shows its other fields but never the ssh path, which only
/// `SshEndpoint::command` reads (SEC-S2-26).
#[test]
fn endpoint_debug_leaves_the_ssh_path_out() {
    let r = Rig::new();
    let shown = format!("{:?}", r.ep());
    assert!(shown.contains(TARGET), "{shown}");
    assert!(shown.contains(CHILD_ENV), "{shown}");
    let ssh = r.bin.join("ssh");
    assert!(!shown.contains(&*ssh.to_string_lossy()), "{shown}");
}

#[test]
fn master_argv_refuses_dash_words_relative_keys_and_foreign_sockets() {
    let r = Rig::new();
    let cm = r.cm();
    let spec = r.spec(MasterAuth::Password);
    let with_target = |t: &[&str]| {
        let mut ep = r.ep();
        ep.target = words(t);
        ep
    };
    let bad = |ep: &SshEndpoint, spec: &MasterSpec, cm: &ControlMaster| {
        master_argv(cm, ep, spec, v(9, 6), HostKeyCheck::Ask)
    };
    for t in [
        &["-oProxyCommand=sh -c x"][..],
        &["-x"],
        &["--"],
        &[""],
        &[],
        &["-o", "ProxyCommand=nc %h %p", TARGET],
        &["-o", "proxycommand=nc %h %p", TARGET],
        &["-oLocalCommand=x", TARGET],
        &["-A", TARGET],
        &["-L", "1:a:2", TARGET],
        // Only `-p <port>` and `-l <user>` pairs may come before the host.
        &["-S", "/home/user/other.sock", TARGET],
        &["-F", "/home/user/other_config", TARGET],
        &["-E", "/home/user/ssh.log", TARGET],
        &["-J", "jump.example", TARGET],
        &["-M", TARGET],
        &["-oKnownHostsCommand=/bin/true", TARGET],
        &["-fN", TARGET],
        &["-v", TARGET],
        &["-p", "0", TARGET],
        &["-p", "65536", TARGET],
        &["-p", "22x", TARGET],
        &["-p", "", TARGET],
        &["-p", TARGET],
        &["-l", "-oProxyCommand=x", TARGET],
        &["-l", "", TARGET],
        &["-l", TARGET],
        &["user", TARGET],
    ] {
        assert!(
            matches!(
                bad(&with_target(t), &spec, &cm),
                Err(MasterError::BadWord(_))
            ),
            "{t:?}"
        );
    }
    // Port and user words before the host stay allowed.
    let ok = bad(
        &with_target(&["-p", "2222", "-l", "user", TARGET]),
        &spec,
        &cm,
    )
    .expect("argv");
    assert_eq!(
        &ok[ok.len() - 5..],
        words(&["-p", "2222", "-l", "user", TARGET])
    );
    for t in [
        &["-p", "1", TARGET][..],
        &["-p", "65535", TARGET],
        &["-l", "user", TARGET],
        &["user@host.example"],
    ] {
        let ok = bad(&with_target(t), &spec, &cm).expect("argv");
        assert_eq!(&ok[ok.len() - t.len()..], words(t), "{t:?}");
    }

    for key in ["id_example", "-oProxyCommand=x", ".ssh/id_example"] {
        let spec = r.spec(MasterAuth::Key(key.into()));
        assert!(
            matches!(bad(&r.ep(), &spec, &cm), Err(MasterError::BadWord(_))),
            "{key}"
        );
    }
    // The user's own ControlPath is never used for a saved connection.
    let theirs = ControlMaster::plan(&r.state, None, true).expect("plan");
    assert_eq!(bad(&r.ep(), &spec, &theirs), Err(MasterError::NotOwned));

    // Only the askpass variables may be set on the master.
    let mut spec = r.spec(MasterAuth::Password);
    spec.env
        .push(("LD_PRELOAD".into(), "/home/user/x.so".into()));
    assert!(matches!(
        spawn_master(&r.ep(), &cm, &spec, &NEVER),
        Err(MasterError::BadWord(_))
    ));
    assert!(r.calls().is_empty(), "nothing ran");
}

#[test]
fn master_forbidden_words_grow_and_host_key_words_pass_only_in_the_login() {
    assert_eq!(FORBIDDEN.len(), 17);
    for w in ["GlobalKnownHostsFile", "UpdateHostKeys"] {
        assert!(FORBIDDEN.contains(&w));
        assert!(forbidden_word(&words(&["-o", &format!("{w}=x")]), true).is_some());
    }
    for w in HOST_KEY_WORDS {
        assert_eq!(forbidden_word(&words(&["-o", w]), true), None, "{w}");
        assert!(forbidden_word(&words(&["-o", w]), false).is_some(), "{w}");
    }
    for w in [
        "StrictHostKeyChecking=no",
        "StrictHostKeyChecking=off",
        "stricthostkeychecking=ask",
        "-oStrictHostKeyChecking=no",
        "UserKnownHostsFile=/dev/null",
        "userknownhostsfile=/dev/null",
        "-oUpdateHostKeys=yes",
        "forwardagent=yes",
    ] {
        assert!(forbidden_word(&words(&["-o", w]), true).is_some(), "{w}");
        assert!(forbidden_word(&words(&[w]), true).is_some(), "{w}");
    }
    assert_eq!(
        forbidden_word(&words(&["-o", "BatchMode=no", "-i", KEY, "-N"]), true),
        None
    );
}

#[test]
fn master_hidden_calls_and_terminals_never_carry_askpass_variables() {
    let r = Rig::new();
    let ep = r.ep();
    for args in [
        words(&["-G", "-N", TARGET]),
        words(&["-O", "check", TARGET]),
        words(&["-o", "BatchMode=yes", "-T", TARGET, "--", "true"]),
    ] {
        let cmd = ep.command(&args);
        for name in ASKPASS_ENV {
            assert!(
                cmd.get_envs()
                    .any(|(k, val)| k == OsStr::new(name) && val.is_none()),
                "{name} is removed from {args:?}"
            );
        }
    }
}

// --------------------------------------------------------------- version and ssh -G

#[test]
fn master_version_floor_refuses_old_or_unreadable_ssh_before_any_spawn() {
    for (text, want) in [
        (
            "OpenSSH_9.6p1 Ubuntu-3ubuntu13.20, OpenSSL 3.0.13 30 Jan 2024\n",
            Some(v(9, 6)),
        ),
        ("OpenSSH_8.4\n", Some(v(8, 4))),
        ("OpenSSH_10.0p2, LibreSSL 3.3.6\n", Some(v(10, 0))),
        ("OpenSSH_8.2p1 Ubuntu-4ubuntu0.5, OpenSSL\n", Some(v(8, 2))),
        ("Sun_SSH_1.1\n", None),
        ("OpenSSH_x.y\n", None),
        ("", None),
        ("\nOpenSSH_9.6p1\n", None),
    ] {
        assert_eq!(parse_version(text.as_bytes()), want, "{text:?}");
    }

    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    assert_eq!(ssh_version(&ep, &NEVER), Ok(v(9, 6)));
    r.set(
        "version",
        "OpenSSH_8.2p1 Ubuntu-4ubuntu0.5, OpenSSL 1.1.1f\n",
    );
    assert_eq!(
        ssh_version(&ep, &NEVER),
        Err(MasterError::TooOld {
            version: Some("8.2".into())
        })
    );
    let spec = r.spec(MasterAuth::Password);
    assert!(matches!(
        spawn_master(&ep, &cm, &spec, &NEVER),
        Err(MasterError::TooOld { .. })
    ));
    r.set("version", "something else\n");
    assert_eq!(
        spawn_master(&ep, &cm, &spec, &NEVER).err(),
        Some(MasterError::TooOld { version: None })
    );
    assert!(r.master_calls().is_empty(), "no master below the floor");
    assert!(r.spawned().is_empty());
    assert!(r.calls().iter().all(|c| c == &["-V"]), "{:?}", r.calls());

    // 8.4 to 8.6 run without the ForkAfterAuthentication word, which they do not know.
    r.set("version", "OpenSSH_8.6p1\n");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    m.end(&ep, &cm);
    let call = &r.master_calls()[0];
    assert!(
        !call
            .iter()
            .any(|w| w.starts_with("ForkAfterAuthentication"))
    );
}

#[test]
fn master_host_key_word_comes_from_ssh_g_with_n_and_never_turns_the_check_off() {
    for (cfg, want) in [
        ("stricthostkeychecking true\n", HostKeyCheck::Yes),
        ("stricthostkeychecking yes\n", HostKeyCheck::Yes),
        (
            "stricthostkeychecking accept-new\n",
            HostKeyCheck::AcceptNew,
        ),
        ("stricthostkeychecking ask\n", HostKeyCheck::Ask),
        ("stricthostkeychecking false\n", HostKeyCheck::Ask),
        ("stricthostkeychecking off\n", HostKeyCheck::Ask),
        ("stricthostkeychecking something\n", HostKeyCheck::Ask),
        ("", HostKeyCheck::Ask),
    ] {
        assert_eq!(
            parse_master_config(cfg.as_bytes()).host_key,
            want,
            "{cfg:?}"
        );
    }
    let c = parse_master_config(
        b"user user\nuserknownhostsfile /home/user/.ssh/known_hosts /home/user/.ssh/known_hosts2\n",
    );
    assert_eq!(
        c.known_hosts,
        [
            PathBuf::from("/home/user/.ssh/known_hosts"),
            PathBuf::from("/home/user/.ssh/known_hosts2")
        ]
    );
    let c = parse_master_config(b"userknownhostsfile /dev/null\n");
    assert_eq!(c.known_hosts, [PathBuf::from("/dev/null")]);

    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.set(
        "ssh-g",
        "controlpath /home/user/.ssh/cm-%C\nforwardagent yes\nstricthostkeychecking false\nuserknownhostsfile /dev/null\n",
    );
    let cfg = master_config(&ep, &NEVER).expect("ssh -G");
    assert_eq!(cfg.host_key, HostKeyCheck::Ask);
    let g = r.calls();
    assert_eq!(g[0], ["-G", "-N", TARGET], "every ssh -G carries -N");
    fs::remove_file(r.bin.join("argv.log")).expect("clear log");

    let (m, up) = r.start_with(&cm);
    assert_eq!(up, Ok(()));
    assert_eq!(m.config().host_key, HostKeyCheck::Ask);
    assert_eq!(m.config().known_hosts, [PathBuf::from("/dev/null")]);
    // The same read carries what the connect needs from the user's config: one `ssh -G`.
    assert!(m.config().user.control_path);
    assert!(m.config().user.forward_agent);
    let reads = r.calls().iter().filter(|c| c[0] == "-G").count();
    assert_eq!(reads, 1, "{:?}", r.calls());
    m.end(&ep, &cm);
    let call = &r.master_calls()[0];
    assert!(
        call.contains(&"StrictHostKeyChecking=ask".to_string()),
        "{call:?}"
    );
    // The user's ControlPath is ignored: the master uses vr-ide's own socket.
    let own = format!("ControlPath={}", cm.socket().unwrap().display());
    assert!(call.contains(&own), "{call:?}");
    assert!(!call.iter().any(|w| w.contains(".ssh/cm-")));
}

const NAMES: &str = "user deploy\nhostname build.example.org\nport 2222\n";

fn names(out: &str) -> Result<SshNames, SshNamesError> {
    parse_master_config(out.as_bytes()).names
}

#[test]
fn master_config_reads_ssh_s_own_target_names_from_the_same_read() {
    let want = SshNames {
        user: "deploy".into(),
        hostname: "build.example.org".into(),
        host_key_alias: None,
        port: 2222,
    };
    assert_eq!(names(NAMES), Ok(want.clone()));
    // Keys are matched case-blind, like the other `ssh -G` keys.
    assert_eq!(
        names("User deploy\nHostName build.example.org\nPort 2222\n"),
        Ok(want.clone())
    );
    let alias = |v: &str| names(&format!("{NAMES}hostkeyalias {v}\n"));
    assert_eq!(
        alias("pinned-name"),
        Ok(SshNames {
            host_key_alias: Some("pinned-name".into()),
            ..want.clone()
        })
    );
    // `none` is ssh's word for no alias, never an alias named "none".
    assert_eq!(alias("none"), Ok(want.clone()));
    assert_eq!(alias("NONE"), Ok(want.clone()));
    assert_eq!(
        names(&format!("{NAMES}port 22\n")),
        Err(SshNamesError::Malformed("port"))
    );
    // The whole `ssh -G` read of the live test still carries the names.
    let full = parse_master_config(
        format!("{NAMES}stricthostkeychecking yes\nuserknownhostsfile /dev/null\n").as_bytes(),
    );
    assert_eq!(full.host_key, HostKeyCheck::Yes);
    assert_eq!(full.names, Ok(want));
}

#[test]
fn master_config_names_are_never_guessed_when_missing_or_malformed() {
    use SshNamesError::{Malformed, Missing};
    // A missing value is never defaulted (no port 22, no local user).
    assert_eq!(names(""), Err(Missing("user")));
    assert_eq!(names("user deploy\nport 2222\n"), Err(Missing("hostname")));
    assert_eq!(names("user deploy\nhostname h\n"), Err(Missing("port")));
    assert_eq!(names("hostname h\nport 22\n"), Err(Missing("user")));
    // A key with no value is missing its value.
    assert_eq!(
        names("user deploy\nhostname h\nport\n"),
        Err(Malformed("port"))
    );
    assert_eq!(names("user\nhostname h\nport 22\n"), Err(Malformed("user")));
    // Ports outside 1..=65535 or with trailing text.
    for bad in ["0", "65536", "-1", "22x", "0x16", "+22", "２２", "22 23"] {
        assert_eq!(
            names(&format!("user deploy\nhostname h\nport {bad}\n")),
            Err(Malformed("port")),
            "{bad:?}"
        );
    }
    // Several words are never cut down to the first one.
    assert_eq!(
        names("user deploy x\nhostname h\nport 22\n"),
        Err(Malformed("user"))
    );
    assert_eq!(
        names("user deploy\nhostname h other\nport 22\n"),
        Err(Malformed("hostname"))
    );
    assert_eq!(
        names("user deploy\nhostname h\nport 22\nhostkeyalias a b\n"),
        Err(Malformed("hostkeyalias"))
    );
    assert_eq!(
        names("user deploy\nhostname h\nport 22\nhostkeyalias\n"),
        Err(Malformed("hostkeyalias"))
    );
    // A key printed twice is ambiguous: no pick between the two.
    assert_eq!(
        names("user deploy\nhostname h\nhostname other\nport 22\n"),
        Err(Malformed("hostname"))
    );
    assert_eq!(
        names("user deploy\nhostname h\nport 22\nhostkeyalias a\nhostkeyalias none\n"),
        Err(Malformed("hostkeyalias"))
    );
    // The malformed key is named even when an earlier key is missing.
    assert_eq!(names("port 22x\n"), Err(Malformed("port")));
    // The other settings still parse when the names do not.
    let c = parse_master_config(b"stricthostkeychecking yes\nport x\n");
    assert_eq!(c.host_key, HostKeyCheck::Yes);
    assert_eq!(c.names, Err(Malformed("port")));
}

/// `ssh -G` output whose `key` line holds `value`, the other names plain.
fn names_with(key: &str, value: &str) -> String {
    let line = |k: &str, plain: &str| format!("{k} {}\n", if k == key { value } else { plain });
    line("user", "deploy")
        + &line("hostname", "build.example.org")
        + &line("hostkeyalias", "pinned-name")
        + "port 2222\n"
}

const NAME_KEYS: [&str; 3] = ["user", "hostname", "hostkeyalias"];

#[test]
fn master_config_names_refuse_control_bidi_and_invisible_characters() {
    // These names reach the host-key dialog and the `ssh-keygen -R` hint, so no character
    // that drives the terminal, reorders the text or hides in it is ever taken.
    let c0 = [
        "\0",
        "\x01",
        "\x07",
        "\x08",
        "\x1b",
        "\x1b[31m",
        "\x1b]52;c;eA==\x07",
        "\x1f",
    ];
    let del_c1 = ["\x7f", "\u{80}", "\u{85}", "\u{9b}", "\u{9f}"];
    let bidi = [
        "\u{202a}", "\u{202b}", "\u{202c}", "\u{202d}", "\u{202e}", "\u{2066}", "\u{2067}",
        "\u{2068}", "\u{2069}", "\u{061c}",
    ];
    let format = [
        "\u{200b}", "\u{200c}", "\u{200d}", "\u{200e}", "\u{200f}", "\u{2060}", "\u{2064}",
        "\u{feff}",
    ];
    // ssh splits words on ASCII space, TAB and CR only: any other whitespace is part of
    // ssh's value, so it is never trimmed away into a different name.
    let spaces = ["\x0b", "\x0c", "\u{a0}", "\u{2028}", "\u{2029}", "\u{3000}"];
    let malformed = |key: &'static str, value: String| {
        assert_eq!(
            names(&names_with(key, &value)),
            Err(SshNamesError::Malformed(key)),
            "{key} {value:?}"
        );
    };
    for key in NAME_KEYS {
        for bad in c0
            .iter()
            .chain(&del_c1)
            .chain(&bidi)
            .chain(&format)
            .chain(&spaces)
        {
            malformed(key, format!("a{bad}b"));
            malformed(key, format!("{bad}ab"));
            malformed(key, format!("ab{bad}"));
        }
        // ssh's own separators inside the value make two words.
        for bad in [" ", "\t", "\r"] {
            malformed(key, format!("a{bad}b"));
        }
        // Spaces or tabs around the value are not ssh's value: refused, never trimmed.
        for line in [
            format!("{key}  ab"),
            format!("{key} ab "),
            format!("{key} \tab"),
            format!("\t{key} ab"),
            format!(" {key} ab"),
        ] {
            let mut padded = names_with(key, "ab").replacen(&format!("{key} ab"), "", 1);
            padded.push_str(&format!("{line}\r\n"));
            assert_eq!(
                names(&padded),
                Err(SshNamesError::Malformed(key)),
                "{key} {padded:?}"
            );
        }
        // One separator and a final CR are the whole frame.
        let mut framed = names_with(key, "ab").replacen(&format!("{key} ab"), "", 1);
        framed.push_str(&format!("{key} ab\r\n"));
        assert!(names(&framed).is_ok(), "{key} {framed:?}");
        // Bytes that are not UTF-8 come out of the lossy read as U+FFFD: not ssh's name.
        let mut out = names_with(key, "a@b").into_bytes();
        let at = out.iter().position(|b| *b == b'@').unwrap();
        out[at] = 0xff;
        assert_eq!(
            parse_master_config(&out).names,
            Err(SshNamesError::Malformed(key)),
            "{key} 0xff"
        );
    }
}

#[test]
fn master_config_names_refuse_more_invisible_characters() {
    let singles = [
        '\u{00ad}', '\u{034f}', '\u{180e}', '\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}',
    ];
    let ranges = [
        ('\u{206a}', '\u{206f}'),
        ('\u{fff9}', '\u{fffb}'),
        ('\u{fe00}', '\u{fe0f}'),
        ('\u{e0100}', '\u{e01ef}'),
        ('\u{e0000}', '\u{e007f}'),
    ];
    let mut bad: Vec<char> = singles.to_vec();
    for (lo, hi) in ranges {
        bad.extend([lo, hi]);
        bad.push(char::from_u32((lo as u32 + hi as u32) / 2).unwrap());
    }
    for key in NAME_KEYS {
        for c in &bad {
            for v in [format!("a{c}b"), format!("{c}ab"), format!("ab{c}")] {
                assert_eq!(
                    names(&names_with(key, &v)),
                    Err(SshNamesError::Malformed(key)),
                    "{key} {v:?}"
                );
            }
        }
    }
}

#[test]
fn master_config_host_names_refuse_shell_metacharacters() {
    for key in ["hostname", "hostkeyalias"] {
        let m = Err(SshNamesError::Malformed(key));
        assert_eq!(names(&names_with(key, "x';id;'")), m, "{key}");
        for c in "'\"`$\\;&<>|(){}".chars() {
            for v in [format!("a{c}b"), format!("{c}ab"), format!("ab{c}")] {
                assert_eq!(names(&names_with(key, &v)), m, "{key} {v:?}");
            }
        }
        for ok in [
            "a.b-c",
            "h1",
            "b\u{fc}cher.example",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(names(&names_with(key, ok)).is_ok(), "{key} {ok}");
        }
    }
    // The login name is not a host name: its characters are ssh's own business.
    assert!(names(&names_with("user", "o'brien")).is_ok());
}

#[test]
fn master_config_names_refuse_a_leading_dash() {
    // A name shaped like an option never reaches an argv or a hint to run.
    for key in NAME_KEYS {
        for value in ["-oProxyCommand=x", "-", "--", "-R"] {
            assert_eq!(
                names(&names_with(key, value)),
                Err(SshNamesError::Malformed(key)),
                "{key} {value:?}"
            );
        }
    }
    // Plain names keep their dashes, dots, digits and letters of any script.
    let n = names(
        "user d.e-p_l0y\nhostname xn--bcher-kva.example\nhostkeyalias pinned-name.\nport 22\n",
    )
    .expect("plain names");
    assert_eq!(n.user, "d.e-p_l0y");
    assert_eq!(n.hostname, "xn--bcher-kva.example");
    assert_eq!(n.host_key_alias.as_deref(), Some("pinned-name."));
    let n = names("user đặng\nhostname bücher.example\nhostkeyalias 主机\nport 22\n")
        .expect("non-ASCII names");
    assert_eq!(
        (
            n.user.as_str(),
            n.hostname.as_str(),
            n.host_key_alias.as_deref()
        ),
        ("đặng", "bücher.example", Some("主机"))
    );
}

#[test]
fn master_config_carries_the_names_from_the_one_ssh_g_run() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.set(
        "ssh-g",
        "user deploy\nhostname build.example.org\nport 2222\nhostkeyalias pinned-name\nuserknownhostsfile /dev/null\n",
    );
    let (m, up) = r.start_with(&cm);
    assert_eq!(up, Ok(()));
    let n = m.config().names.clone().expect("names");
    assert_eq!(n.user, "deploy");
    assert_eq!(n.hostname, "build.example.org");
    assert_eq!(n.host_key_alias.as_deref(), Some("pinned-name"));
    assert_eq!(n.port, 2222);
    let reads = r.calls().iter().filter(|c| c[0] == "-G").count();
    assert_eq!(reads, 1, "{:?}", r.calls());
    m.end(&ep, &cm);
}

// ------------------------------------------------------------------------- the process

#[test]
fn master_runs_headless_with_only_the_askpass_variables_and_ends_in_order() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    let dir = cm.socket().unwrap().parent().unwrap().to_path_buf();
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    let pid = m.pid();
    assert_eq!(r.spawned(), [pid]);
    // Its own session and process group; stdin is /dev/null.
    assert_eq!(pgrp_session(pid), (pid, pid));
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/fd/0")).expect("fd 0"),
        PathBuf::from("/dev/null")
    );
    let env = r.read("master-env.log");
    for name in ASKPASS_ENV {
        assert!(env.contains(&format!("{name}=")), "{name}: {env}");
    }
    // The other ssh calls of the same flow ran without them (BatchMode, removed variables).
    for call in r.calls() {
        if !call.iter().any(|w| w == "ControlMaster=yes") {
            assert!(!call.iter().any(|w| w == "BatchMode=no"), "{call:?}");
        }
    }

    // `-O exit` comes first; on a busy machine its reply may miss the 2 s step and SIGTERM
    // ends the master, which this mode obeys, so it is never killed.
    let how = m.end(&ep, &cm);
    assert_ne!(how, MasterEnd::Killed);
    let ops = r.read("ops.log");
    assert!(ops.starts_with("exit\n"), "-O exit first: {ops:?}");
    assert!(!alive(pid));
    assert!(wait_for(T, || group(pid).is_empty()), "{:?}", group(pid));
    assert!(!dir.exists(), "socket folder removed");
}

#[test]
fn master_end_escalates_to_term_then_kill_for_a_master_that_ignores_both() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hang");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    let pid = m.pid();
    assert_eq!(m.end(&ep, &cm), MasterEnd::Killed);
    // The order of the steps, not their timing: `-O exit` before SIGTERM (USR1 is the fake's
    // record of `-O exit` reaching it and may come at any point after `exit`).
    let ops = r.read("ops.log");
    let exit = ops.lines().position(|l| l == "exit");
    let term = ops.lines().position(|l| l == "term");
    assert!(
        exit.is_some() && term.is_some() && exit < term,
        "-O exit, then SIGTERM, then SIGKILL: {ops:?}"
    );
    assert!(!alive(pid));
    assert!(wait_for(T, || group(pid).is_empty()), "{:?}", group(pid));
}

/// Kills a stray test process, if the test failed before it ended.
struct KillOnDrop(Option<i32>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(p) = self.0.and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
        }
    }
}

#[test]
fn master_end_leaves_no_proxy_child_that_ignores_hangup_and_term() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("proxy-stays");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    let pid = m.pid();
    assert!(wait_for(T, || !r.read("proxy.pid").trim().is_empty()));
    let proxy: i32 = r.read("proxy.pid").trim().parse().expect("proxy pid");
    let _guard = KillOnDrop(Some(proxy));
    assert_eq!(
        pgrp_session(proxy).0,
        pid,
        "the proxy runs in the master's group"
    );
    // The master itself obeys `-O exit` (or SIGTERM); the proxy ignores both.
    assert_ne!(m.end(&ep, &cm), MasterEnd::Killed);
    assert!(
        wait_for(T, || !alive(proxy)),
        "the proxy outlived its master"
    );
    assert!(wait_for(T, || group(pid).is_empty()), "{:?}", group(pid));
}

#[test]
fn master_start_gives_up_at_once_when_cancelled() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    let spec = r.spec(MasterAuth::Password);
    // Set before the start: nothing runs.
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        spawn_master(&ep, &cm, &spec, &cancelled).err(),
        Some(MasterError::Cancelled)
    );
    assert!(r.calls().is_empty(), "{:?}", r.calls());

    // Set while `ssh -V` hangs: that run ends instead of waiting for its own deadline.
    r.set("version-hang", "");
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let setter = {
        let (cancel, log) = (cancel.clone(), r.bin.join("argv.log"));
        std::thread::spawn(move || {
            wait_for(T, || {
                fs::read_to_string(&log).is_ok_and(|l| l.contains("-V"))
            });
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    };
    assert_eq!(
        spawn_master(&ep, &cm, &spec, &cancel).err(),
        Some(MasterError::Cancelled)
    );
    setter.join().expect("setter");
    assert!(r.spawned().is_empty());
    assert!(r.master_calls().is_empty());
}

#[test]
fn master_refuses_to_start_beside_a_live_master_and_clears_a_dead_ones_socket() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    assert!(matches!(
        spawn_master(&ep, &cm, &r.spec(MasterAuth::Password), &NEVER),
        Err(MasterError::Running)
    ));
    m.end(&ep, &cm);
    // A socket a killed master left behind is removed before the next one starts.
    let cm = r.cm();
    let sock = cm.socket().unwrap().to_path_buf();
    drop(UnixListener::bind(&sock).expect("leftover socket"));
    let (m, up) = r.start_with(&cm);
    assert_eq!(up, Ok(()));
    assert!(!sock.exists());
    m.end(&ep, &cm);
}

// ------------------------------------------------------------- reading an early end

#[test]
fn master_exit_reading_never_turns_an_unknown_end_into_a_known_one() {
    let changed = b"@@@@@@@@@@@\r\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\nHost key verification failed.\r\n";
    for (code, tail, want) in [
        (Some(255), &changed[..], MasterExit::HostKeyChanged),
        (
            Some(255),
            b"Host key verification failed.\n",
            MasterExit::HostKeyFailed,
        ),
        (
            Some(255),
            b"user@host.example: Permission denied (publickey,password).\n",
            MasterExit::AuthFailed,
        ),
        (
            Some(255),
            b"Received disconnect from 192.0.2.10 port 22:2: Too many authentication failures\n",
            MasterExit::AuthFailed,
        ),
        (
            Some(255),
            b"ssh: connect to host host.example port 22: Connection refused\n",
            MasterExit::Refused,
        ),
        (
            Some(255),
            b"ssh: connect to host host.example port 22: Connection timed out\n",
            MasterExit::Timeout,
        ),
        (Some(255), b"", MasterExit::Other(Some(255))),
        (Some(255), b"anything else\n", MasterExit::Other(Some(255))),
        // Only 255 is read: the same words with another code mean nothing.
        (Some(1), &changed[..], MasterExit::Other(Some(1))),
        (
            Some(0),
            b"Permission denied (x).\n",
            MasterExit::Other(Some(0)),
        ),
        (None, &changed[..], MasterExit::Other(None)),
        (Some(2), b"", MasterExit::Other(Some(2))),
        // A line that only mentions the text is not ssh's line.
        (
            Some(255),
            b"note: Host key verification failed. (quoted)\n",
            MasterExit::Other(Some(255)),
        ),
        // The changed-key warning counts only at the start of ssh's own line, followed by
        // ssh's own refusal line.
        (
            Some(255),
            b"x @    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed.\n",
            MasterExit::HostKeyFailed,
        ),
        (
            Some(255),
            b"@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n",
            MasterExit::Other(Some(255)),
        ),
        (
            Some(255),
            b"Host key verification failed.\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n",
            MasterExit::HostKeyFailed,
        ),
    ] {
        assert_eq!(
            classify_exit(code, tail, b""),
            want,
            "{code:?} {}",
            String::from_utf8_lossy(tail)
        );
    }

    // Text the server chose (a disconnect reason, its method list, its algorithm offer) may hold
    // newlines; no host-key marker in or after it is ssh's own (SEC-S2-18, SEC-S2-20).
    let block = "@@@@@@@@@@@\r\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\nHost key verification failed.\r\n";
    for (server, want) in [
        (
            "Received disconnect from 192.0.2.10 port 22:2: x",
            MasterExit::Other(Some(255)),
        ),
        (
            "Disconnected from 192.0.2.10 port 22",
            MasterExit::Other(Some(255)),
        ),
        (
            "Unable to negotiate with 192.0.2.10 port 22: no matching host key type found. Their offer: x",
            MasterExit::Other(Some(255)),
        ),
        // A refused login may still be read from it: a wrong match only stops automation.
        (
            "user@host.example: Permission denied (x",
            MasterExit::AuthFailed,
        ),
    ] {
        for marker in [block, "Host key verification failed.\n"] {
            let tail = format!("{server}\r\n{marker}");
            assert_eq!(
                classify_exit(Some(255), tail.as_bytes(), b""),
                want,
                "{tail:?}"
            );
            let joined = format!("{server}{marker}");
            assert_eq!(
                classify_exit(Some(255), joined.as_bytes(), b""),
                want,
                "{joined:?}"
            );
        }
    }
    // A tail cut at its start may have lost the line that introduced server text.
    let mut cut = vec![b'x'; STDERR_TAIL - block.len() - 1];
    cut.push(b'\n');
    cut.extend_from_slice(block.as_bytes());
    assert_eq!(cut.len(), STDERR_TAIL);
    assert_eq!(
        classify_exit(Some(255), &cut, b""),
        MasterExit::Other(Some(255))
    );
    cut.drain(..1);
    assert_eq!(
        classify_exit(Some(255), &cut, b""),
        MasterExit::HostKeyChanged
    );
}

/// OpenSSH 10.2p1's stderr (`LogLevel=ERROR`) when a host's SSHFP record in DNS does not match
/// the key it sent, up to its unknown-host-key question; the fingerprint is a placeholder.
const SSHFP_MISMATCH_LINES: &str = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\r\n\
Someone could be eavesdropping on you right now (man-in-the-middle attack)!\r\n\
It is also possible that a host key has just been changed.\r\n\
The fingerprint for the ED25519 key sent by the remote host is\n\
SHA256:YcNnzUl2F6WWQ+melgy8XGiXMZxUtUAAw6oUJVtzdT0.\r\n\
Please contact your system administrator.\r\n\
Update the SSHFP RR in DNS with the new host key to get rid of this message.\r\n";

#[test]
fn master_sshfp_mismatch_is_read_from_ssh_s_own_lines() {
    assert!(host_key_dns_mismatch(SSHFP_MISMATCH_LINES.as_bytes()));
    // No SSHFP record, or a matching one: ssh prints nothing before its question.
    assert!(!host_key_dns_mismatch(b""));
    // Either of ssh's own lines alone, at the start of a line.
    let update = "Update the SSHFP RR in DNS with the new host key to get rid of this message.";
    let changed = "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @";
    for own in [update, changed] {
        assert!(
            host_key_dns_mismatch(format!("{own}\r\n").as_bytes()),
            "{own}"
        );
        assert!(
            host_key_dns_mismatch(format!("x\n{own}").as_bytes()),
            "{own}"
        );
    }
    for other in [
        format!("x {update}\r\n"),
        format!("x {changed}\r\n"),
        format!("{update} x\r\n"),
        String::from("Update the SSHFP RR in DNS\r\n"),
        String::from("Host key verification failed.\r\n"),
        String::from(
            "Warning: Permanently added '[h]:2222' (ED25519) to the list of known hosts.\r\n",
        ),
    ] {
        assert!(!host_key_dns_mismatch(other.as_bytes()), "{other:?}");
    }

    // The master's end after the question was refused: its own class, not a changed key whose
    // `ssh-keygen -R` hint has no known_hosts line to remove.
    let ended = format!("{SSHFP_MISMATCH_LINES}Host key verification failed.\r\n");
    assert_eq!(
        classify_exit(Some(255), ended.as_bytes(), b""),
        MasterExit::HostKeyDnsMismatch
    );
    // A changed known_hosts key without the SSHFP line stays a changed key.
    let changed_only = ended.replace(&format!("{update}\r\n"), "");
    assert_eq!(
        classify_exit(Some(255), changed_only.as_bytes(), b""),
        MasterExit::HostKeyChanged
    );
    // known_hosts holds another key and the SSHFP record does not match either (10.2p1 with
    // VerifyHostKeyDNS yes or ask): ssh's changed-key block follows its SSHFP block, so this is
    // a changed key whose known_hosts line must go. Read at question time it still refuses.
    let warning = SSHFP_MISMATCH_LINES.replace(&format!("{update}\r\n"), "");
    let both = format!(
        "{SSHFP_MISMATCH_LINES}{warning}\
         Add correct host key in /home/user/.ssh/known_hosts to get rid of this message.\r\n\
         Offending ED25519 key in /home/user/.ssh/known_hosts:1\r\n  remove with:\r\n  \
         ssh-keygen -f '/home/user/.ssh/known_hosts' -R '[host.example]:2222'\r\n\
         Host key for [host.example]:2222 has changed and you have requested strict checking.\r\n\
         Host key verification failed.\r\n"
    );
    assert_eq!(
        classify_exit(Some(255), both.as_bytes(), b""),
        MasterExit::HostKeyChanged
    );
    assert!(host_key_dns_mismatch(both.as_bytes()));
    // The SSHFP line after ssh's refusal, or only in text the server chose, is not read.
    let after = format!("Host key verification failed.\r\n{update}\r\n");
    assert_eq!(
        classify_exit(Some(255), after.as_bytes(), b""),
        MasterExit::HostKeyFailed
    );
    let served = format!("Received disconnect from 192.0.2.10 port 22:2: x\r\n{ended}");
    assert_eq!(
        classify_exit(Some(255), served.as_bytes(), b""),
        MasterExit::Other(Some(255))
    );
}

#[test]
fn master_server_disconnect_carrying_the_host_key_markers_is_not_a_host_key_error() {
    let r = Rig::new();
    let ep = r.ep();
    r.mode("disconnect");
    for reason in [
        "bye\n@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed.",
        "bye\nHost key verification failed.",
    ] {
        r.set("reason", reason);
        let cm = r.cm();
        let (m, up) = r.start_with(&cm);
        assert_eq!(up, Err(MasterExit::Other(Some(255))), "{reason:?}");
        let tail = String::from_utf8_lossy(&m.stderr_tail()).into_owned();
        assert!(tail.contains(reason), "the fake sent it: {tail:?}");
        m.end(&ep, &cm);
    }
}

#[test]
fn master_that_exits_0_without_the_socket_is_not_up() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("exit0");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::Other(Some(0))));
    m.end(&ep, &cm);
}

#[test]
fn master_changed_host_key_is_read_from_ssh_s_own_lines_without_any_prompt() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-changed");
    r.set("reply", "yes");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::HostKeyChanged));
    assert!(r.prompts().is_empty(), "no askpass call");
    let tail = String::from_utf8_lossy(&m.stderr_tail()).into_owned();
    assert!(tail.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"));
    m.end(&ep, &cm);
    assert!(!r.bin.join("known_hosts").exists());
}

/// ssh's SSHFP line and its changed-key line, as a jump host's userauth banner may carry them.
const BANNER_LINES: [&str; 2] = [
    "Update the SSHFP RR in DNS with the new host key to get rid of this message.",
    "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @",
];

/// A jump host's banner reaches the master's stderr through the ProxyJump child; holding ssh's
/// exact warning lines, it still never makes a refused unknown key a changed or SSHFP-mismatched
/// one (FR-BANNER).
#[test]
fn master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own() {
    for line in BANNER_LINES {
        let r = Rig::new();
        let (ep, cm) = (r.ep(), r.cm());
        r.mode("hostkey-new");
        r.set(
            "jump-banner",
            &format!(
                "Welcome to jump.example\r\n{}\r\n{line}\r\n",
                BANNER_LINES[1]
            ),
        );
        let (m, up) = r.start(MasterAuth::Password);
        assert_eq!(up, Err(MasterExit::HostKeyFailed), "{line}");
        assert_eq!(r.prompts().len(), 1, "the question was asked");
        let own = m.own_lines_now().read();
        assert!(
            !host_key_dns_mismatch(&own),
            "read at the question: {own:?}"
        );
        let shown = String::from_utf8_lossy(&m.stderr_tail()).into_owned();
        assert!(
            shown.contains(line) && shown.contains("Host key verification failed."),
            "Details keep both: {shown:?}"
        );
        m.end(&ep, &cm);
    }
}

/// ssh's own warnings keep their classes whatever a jump host's banner holds before them: text
/// that introduces server text, ssh's refusal line or its warning lines in the banner neither
/// hide nor change them (no fail-open).
#[test]
fn master_ssh_s_own_host_key_warnings_keep_their_class_after_any_jump_banner() {
    let banners = [
        String::new(),
        format!("{}\r\n{}\r\n", BANNER_LINES[0], BANNER_LINES[1]),
        String::from(
            "Received disconnect from 192.0.2.10 port 22:2: x\r\nHost key verification failed.\r\n",
        ),
        format!("{}\r\nHost key verification failed.\r\n", BANNER_LINES[0]),
    ];
    for banner in &banners {
        for (mode, want) in [
            ("hostkey-sshfp", MasterExit::HostKeyDnsMismatch),
            ("hostkey-changed", MasterExit::HostKeyChanged),
        ] {
            let r = Rig::new();
            let (ep, cm) = (r.ep(), r.cm());
            r.mode(mode);
            r.set("jump-banner", banner);
            let (m, up) = r.start(MasterAuth::Password);
            assert_eq!(up, Err(want), "{mode} after {banner:?}");
            assert!(
                host_key_dns_mismatch(&m.own_lines_now().read()),
                "read at the question: {mode} after {banner:?}"
            );
            m.end(&ep, &cm);
        }
    }
}

/// The host key classes come from ssh's own lines only; the stderr a ProxyJump child shares
/// (a jump host's banner) neither makes nor hides one. Other classes may still come from it.
#[test]
fn master_exit_host_key_classes_read_only_ssh_s_own_lines() {
    let refused = b"Host key verification failed.\r\n";
    for line in BANNER_LINES {
        let banner = format!("Welcome\r\n{line}\r\nHost key verification failed.\r\n");
        assert_eq!(
            classify_exit(Some(255), refused, banner.as_bytes()),
            MasterExit::HostKeyFailed,
            "{line}"
        );
        assert_eq!(
            classify_exit(Some(255), b"", banner.as_bytes()),
            MasterExit::Other(Some(255)),
            "{line}"
        );
    }
    let update = format!("{}\r\n", BANNER_LINES[0]);
    let sshfp = format!("{SSHFP_MISMATCH_LINES}Host key verification failed.\r\n");
    let changed = sshfp.replace(&update, "");
    let both = format!("{SSHFP_MISMATCH_LINES}{changed}");
    for stderr in [
        String::new(),
        String::from("Received disconnect from 192.0.2.10 port 22:2: x\r\n"),
        format!("{update}Host key verification failed.\r\n"),
        format!("{}\r\n{}\r\n", BANNER_LINES[1], BANNER_LINES[0]),
        "x".repeat(STDERR_TAIL),
    ] {
        let s = stderr.as_bytes();
        assert_eq!(
            classify_exit(Some(255), sshfp.as_bytes(), s),
            MasterExit::HostKeyDnsMismatch
        );
        assert_eq!(
            classify_exit(Some(255), changed.as_bytes(), s),
            MasterExit::HostKeyChanged
        );
        assert_eq!(
            classify_exit(Some(255), both.as_bytes(), s),
            MasterExit::HostKeyChanged
        );
    }
    // A jump host's refused login, printed by the ProxyJump child, still stops automation.
    assert_eq!(
        classify_exit(
            Some(255),
            b"Connection closed by UNKNOWN port 65535\r\n",
            b"user@jump.example: Permission denied (publickey).\r\n"
        ),
        MasterExit::AuthFailed
    );
}

/// Each master gets a new log file in its socket folder: a master started again in the same
/// folder never reads the earlier one's lines, and the folder still goes at the end.
#[test]
fn master_own_log_starts_empty_for_each_master() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    let dir = cm.socket().unwrap().parent().unwrap().to_path_buf();
    r.mode("hostkey-changed");
    let (m, up) = r.start_with(&cm);
    assert_eq!(up, Err(MasterExit::HostKeyChanged));
    assert!(host_key_dns_mismatch(&m.own_lines_now().read()));
    let log = cm.log_path().unwrap();
    let meta = fs::symlink_metadata(&log).expect("the log");
    assert!(
        meta.is_file() && meta.permissions().mode() & 0o077 == 0,
        "{meta:?}"
    );
    drop(m);
    assert!(log.exists(), "the folder is kept for the next master");
    r.mode("hostkey-new");
    let (m, up) = r.start_with(&cm);
    assert_eq!(
        up,
        Err(MasterExit::HostKeyFailed),
        "not the earlier changed key"
    );
    assert!(!host_key_dns_mismatch(&m.own_lines_now().read()));
    m.end(&ep, &cm);
    assert!(!dir.exists(), "the folder and its log are gone");
}

/// No log file, no master: a folder in its place stops the start before any ssh runs.
#[test]
fn master_own_log_that_cannot_be_made_starts_no_master() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    fs::create_dir(cm.log_path().unwrap()).expect("mkdir");
    assert!(matches!(
        spawn_master(&ep, &cm, &r.spec(MasterAuth::Password), &NEVER),
        Err(MasterError::Spawn)
    ));
    assert_eq!(r.read("spawned.log"), "", "no master was started");
}

#[test]
fn master_unknown_host_key_follows_the_askpass_answer_and_the_config_word() {
    // Refused: ssh fails, known_hosts untouched.
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-new");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::HostKeyFailed));
    m.end(&ep, &cm);
    let prompts = r.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains("key fingerprint is SHA256:"),
        "{prompts:?}"
    );
    assert!(
        prompts[0].ends_with("(yes/no/[fingerprint])? "),
        "{prompts:?}"
    );
    assert!(!r.bin.join("known_hosts").exists());

    // Accepted: ssh itself writes known_hosts.
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-new");
    r.set("reply", "yes");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    m.end(&ep, &cm);
    assert_eq!(r.read("known_hosts").lines().count(), 1);

    // StrictHostKeyChecking yes in the config: no prompt, refused.
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-new");
    r.set("reply", "yes");
    r.set("ssh-g", "stricthostkeychecking true\n");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::HostKeyFailed));
    m.end(&ep, &cm);
    assert!(r.prompts().is_empty());
    assert!(r.master_calls()[0].contains(&"StrictHostKeyChecking=yes".to_string()));
    assert!(!r.bin.join("known_hosts").exists());
}

#[test]
fn master_password_is_asked_once_and_never_passed_in_argv_or_env() {
    let canary = "canary-pw-5a1f";
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("askpass-password");
    r.set("secret", canary);
    r.set("reply", "wrong");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::AuthFailed));
    m.end(&ep, &cm);
    assert_eq!(r.prompts(), [format!("user@{TARGET}'s password: ")]);
    assert_eq!(r.spawned().len(), 1);

    r.set("reply", canary);
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    m.end(&ep, &cm);
    assert_eq!(r.prompts().len(), 2);
    assert!(!r.read("argv.log").contains(canary));
    assert!(!r.read("master-env.log").contains(canary));

    // With Default auth the password prompt cannot happen at all.
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("askpass-password");
    r.set("secret", canary);
    r.set("reply", canary);
    let (m, up) = r.start(MasterAuth::Default);
    assert_eq!(up, Err(MasterExit::AuthFailed));
    m.end(&ep, &cm);
    assert!(r.prompts().is_empty());
}

#[test]
fn master_passphrase_prompt_names_the_key_given_with_i() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("askpass-passphrase");
    r.set("secret", "pass");
    r.set("reply", "pass");
    let (m, up) = r.start(MasterAuth::Key(KEY.into()));
    assert_eq!(up, Ok(()));
    m.end(&ep, &cm);
    assert_eq!(r.prompts(), [format!("Enter passphrase for key '{KEY}': ")]);
}

#[test]
fn master_key_login_turns_keyboard_interactive_off_so_a_phishing_prompt_never_comes() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("kbd-phish");
    r.set("reply", "pass");
    let (m, up) = r.start(MasterAuth::Key(KEY.into()));
    assert_eq!(up, Err(MasterExit::AuthFailed));
    m.end(&ep, &cm);
    assert!(r.prompts().is_empty());
    assert!(!r.bin.join("phished").exists());

    // A password login keeps keyboard-interactive on: the prompt reaches askpass with ssh's
    // "(user@host) " prefix, which is how the askpass side tells it from the real prompts.
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("kbd-phish");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::AuthFailed));
    m.end(&ep, &cm);
    let prompts = r.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].starts_with(&format!("(user@{TARGET}) ")),
        "{prompts:?}"
    );
}

#[test]
fn master_jump_host_prompt_comes_from_a_child_of_the_master() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("jump-password");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::AuthFailed));
    let pid = m.pid();
    m.end(&ep, &cm);
    let ppids: Vec<i32> = r
        .read("askpass-ppid.log")
        .lines()
        .filter_map(|l| l.parse().ok())
        .collect();
    assert_eq!(ppids.len(), 1);
    assert_ne!(ppids[0], pid, "the askpass parent is not the master");
}

#[test]
fn master_forked_away_by_config_is_a_failure_and_the_forked_one_is_ended() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("fork-away");
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::ForkedAway));
    assert!(r.read("ops.log").contains("exit"), "-O exit sent");
    assert!(!r.bin.join("master").exists());
    let pid = m.pid();
    m.end(&ep, &cm);
    assert!(wait_for(T, || group(pid).is_empty()), "{:?}", group(pid));
}

#[test]
fn master_stderr_stays_out_of_the_log_and_out_of_debug_text() {
    let (log, installed) = client_log();
    assert!(installed, "the capture must be the subscriber");
    let canary = "canary-err-77c2";
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-changed");
    r.set(
        "stderr-extra",
        &format!("\x1b]0;{canary}\x07 \u{202e}{canary}\n"),
    );
    let (m, up) = r.start(MasterAuth::Password);
    let exit = up.expect_err("refused");
    let tail = m.stderr_tail();
    assert!(String::from_utf8_lossy(&tail).contains(canary));
    m.end(&ep, &cm);
    let shown = vr_remote::error::details(&tail);
    assert!(
        !shown.contains('\x1b') && !shown.contains('\u{202e}'),
        "{shown:?}"
    );
    assert!(!format!("{exit:?}").contains(canary));
    let cfg_err = MasterError::Config {
        code: Some(255),
        tail: canary.into(),
    };
    assert!(!format!("{cfg_err:?}").contains(canary));
    assert!(!format!("{:?}", r.spec(MasterAuth::Password)).contains("0123456789abcdef"));
    let log = log.lock().unwrap();
    assert!(!log.iter().any(|l| l.contains(canary)), "{log:?}");
}

// --------------------------------------------------------------------- abnormal end

/// Runs only in a child started by a test below: `orphan` starts a master and waits to be
/// killed; `tty` checks the terminal it got, then starts a `tty-probe` master.
#[test]
fn master_child_entry() {
    let Some(what) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let what = what.to_string_lossy().into_owned();
    let (kind, root) = what.split_once(':').expect("kind:root");
    let r = Rig::at(PathBuf::from(root), None);
    let (ep, cm) = (r.ep(), r.cm());
    match kind {
        "orphan" => {
            let (m, up) = r.start_with(&cm);
            assert_eq!(up, Ok(()));
            fs::write(r.root.join("child-master.pid"), m.pid().to_string()).expect("pid");
            std::thread::sleep(Duration::from_secs(120));
        }
        "tty" => {
            let ctty = fs::OpenOptions::new().write(true).open("/dev/tty").is_ok();
            fs::write(
                r.root.join("control.log"),
                if ctty { "ctty" } else { "none" },
            )
            .expect("control");
            let (m, up) = r.start_with(&cm);
            assert_eq!(up, Ok(()));
            m.end(&ep, &cm);
        }
        _ => panic!("unknown child kind"),
    }
    std::process::exit(0);
}

fn child(kind: &str, r: &Rig) -> Command {
    let mut cmd = Command::new(std::env::current_exe().expect("test binary"));
    cmd.args([
        "master_child_entry",
        "--exact",
        "--nocapture",
        "--test-threads=1",
        "-q",
    ])
    .env(CHILD_ENV, format!("{kind}:{}", r.root.display()));
    cmd
}

#[test]
fn master_ends_when_its_parent_process_is_killed() {
    let r = Rig::new();
    let mut c = child("orphan", &r)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("child");
    let pid_file = r.root.join("child-master.pid");
    assert!(
        wait_for(T, || pid_file.exists()),
        "the child started a master"
    );
    let pid: i32 = fs::read_to_string(&pid_file).unwrap().parse().unwrap();
    assert!(alive(pid));
    c.kill().expect("SIGKILL the parent");
    let _ = c.wait();
    assert!(
        wait_for(T, || !alive(pid)),
        "master {pid} outlived its parent"
    );
    assert!(wait_for(T, || group(pid).is_empty()), "{:?}", group(pid));
}

#[test]
fn master_ends_when_its_owner_unwinds_from_a_panic() {
    let r = Rig::new();
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Ok(()));
    let pid = m.pid();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _owned = m;
        panic!("owner panics");
    }));
    assert!(res.is_err());
    assert!(
        wait_for(T, || !alive(pid)),
        "master {pid} outlived the panic"
    );
}

#[test]
fn master_has_no_controlling_terminal_even_when_vr_ide_has_one() {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let r = Rig::new();
    r.mode("tty-probe");
    let pt = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).expect("openpt");
    grantpt(&pt).expect("grantpt");
    unlockpt(&pt).expect("unlockpt");
    let name = ptsname(&pt, Vec::new()).expect("ptsname");
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(Path::new(OsStr::from_bytes(name.as_bytes())))
        .expect("slave");
    let mut cmd = child("tty", &r);
    cmd.stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave);
    // SAFETY: only raw system calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?;
            Ok(())
        });
    }
    let mut c = cmd.spawn().expect("child on the terminal");
    drop(cmd);
    let mut reader = fs::File::from(pt.as_fd().try_clone_to_owned().expect("master side"));
    drop(pt);
    let drain = std::thread::spawn(move || {
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        // EIO once the last process holding the terminal is gone.
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&buf[..n]);
        }
        seen
    });
    let status = c.wait().expect("child");
    assert!(status.success(), "{status:?}");
    let seen = drain.join().expect("drain");
    assert_eq!(
        fs::read_to_string(r.root.join("control.log")).unwrap(),
        "ctty",
        "the child itself has the terminal"
    );
    assert_eq!(r.read("tty.log"), "tty-refused\n", "the master has none");
    assert!(
        !String::from_utf8_lossy(&seen).contains("TTY-CANARY-WRITE"),
        "nothing reached the terminal"
    );
}

// ------------------------------------------------------------------ stale folders

/// SEC-S2-14: a connection's own folder goes at its end whatever master list it kept; ssh runs
/// only when a socket is still there.
#[test]
fn master_close_left_removes_the_folder_and_ends_only_a_master_still_on_the_socket() {
    let r = Rig::new();
    let ep = r.ep();
    let empty = r.cm();
    let empty_dir = empty.socket().unwrap().parent().unwrap().to_path_buf();
    assert!(empty_dir.is_dir());
    empty.close_left(&ep);
    assert!(!empty_dir.exists(), "the empty folder goes");
    assert!(
        r.calls().is_empty(),
        "no ssh without a socket: {:?}",
        r.calls()
    );

    let left = r.cm();
    let sock = left.socket().unwrap().to_path_buf();
    let dir = sock.parent().unwrap().to_path_buf();
    let _listener = UnixListener::bind(&sock).expect("a socket left behind");
    left.close_left(&ep);
    let ops = r.read("ops.log");
    assert!(
        ops.starts_with("exit\n"),
        "-O exit to the socket left: {ops:?}"
    );
    assert!(!sock.exists() && !dir.exists(), "socket and folder go");
}

#[test]
fn master_sweep_removes_dead_windows_folders_only() {
    let r = Rig::new();
    let base = r.state.join("cm");
    // This window's folder: its pid runs.
    let own = r.cm();
    let own_dir = own.socket().unwrap().parent().unwrap().to_path_buf();
    // A pid that has ended.
    let mut done = Command::new("true").spawn().expect("true");
    let dead = done.id();
    done.wait().expect("wait");
    let make = |name: &str, mode: u32| {
        let d = base.join(name);
        fs::create_dir(&d).expect("mkdir");
        fs::set_permissions(&d, fs::Permissions::from_mode(mode)).expect("chmod");
        d
    };
    let gone = make(&format!("{dead}-a1b2c3"), 0o700);
    drop(UnixListener::bind(gone.join("m")).expect("socket"));
    drop(UnixListener::bind(gone.join("askpass")).expect("socket"));
    fs::write(gone.join("log"), "ssh's own lines\n").expect("log");
    let empty = make(&format!("{dead}-000000"), 0o700);
    let odd_file = make(&format!("{dead}-0000ff"), 0o700);
    fs::write(odd_file.join("m"), "not a socket").expect("file");
    let open_mode = make(&format!("{dead}-00ff00"), 0o755);
    let bad_name = make("notes", 0o700);
    let link_target = make("elsewhere", 0o700);
    symlink(&link_target, base.join(format!("{dead}-ff0000"))).expect("link");

    let removed = sweep_stale(&r.state, None);
    let mut want = vec![gone.clone(), empty.clone()];
    want.sort();
    let mut removed_sorted = removed.clone();
    removed_sorted.sort();
    assert_eq!(removed_sorted, want);
    assert!(!gone.exists() && !empty.exists());
    for kept in [&own_dir, &odd_file, &open_mode, &bad_name, &link_target] {
        assert!(kept.exists(), "{}", kept.display());
    }
    assert!(fs::symlink_metadata(base.join(format!("{dead}-ff0000"))).is_ok());

    // A base folder that fails its checks is not read at all.
    let r2 = Rig::new();
    let base2 = r2.state.join("cm");
    fs::create_dir(&base2).expect("mkdir");
    fs::set_permissions(&base2, fs::Permissions::from_mode(0o755)).expect("chmod");
    let d = base2.join(format!("{dead}-abcdef"));
    fs::create_dir(&d).expect("mkdir");
    fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).expect("chmod");
    assert!(sweep_stale(&r2.state, None).is_empty());
    assert!(d.exists());
}

/// A jump host's banner of 16 KiB or more fills the stderr tail; ssh's own lines still fit in
/// the Details text, which keeps only its first `DETAILS_MAX` bytes.
#[test]
fn master_big_jump_banner_leaves_ssh_s_own_lines_in_details() {
    let r = Rig::new();
    let (ep, cm) = (r.ep(), r.cm());
    r.mode("hostkey-new");
    r.set(
        "jump-banner",
        &format!("{}\r\n", "b".repeat(STDERR_TAIL + 4096)),
    );
    let (m, up) = r.start(MasterAuth::Password);
    assert_eq!(up, Err(MasterExit::HostKeyFailed));
    let raw = m.stderr_tail();
    let shown = vr_remote::error::details(&raw);
    assert!(
        shown.contains("Host key verification failed."),
        "ssh's own line is in Details: {} bytes",
        shown.len()
    );
    assert!(raw.len() <= vr_remote::error::DETAILS_MAX);
    m.end(&ep, &cm);
}

/// A jump banner whose bytes grow when sanitized (a control byte to `^X`, a C1 or BIDI
/// character to `<U+XXXX>`) still leaves ssh's own lines in the Details text.
#[test]
fn master_expanding_jump_banner_leaves_ssh_s_own_lines_in_details() {
    for unit in ["\u{1}", "\u{85}", "\u{202e}"] {
        let r = Rig::new();
        let (ep, cm) = (r.ep(), r.cm());
        r.mode("hostkey-new");
        r.set("jump-banner", &format!("{}\r\n", unit.repeat(8192)));
        let (m, up) = r.start(MasterAuth::Password);
        assert_eq!(up, Err(MasterExit::HostKeyFailed));
        let shown = vr_remote::error::details(&m.stderr_tail());
        assert!(
            shown.contains("Host key verification failed."),
            "ssh's own line is in Details after {unit:?}: {} bytes",
            shown.len()
        );
        m.end(&ep, &cm);
    }
}
