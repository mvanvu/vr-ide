//! End-to-end: the built binary in askpass mode (SEC-S2-11, SEC-S2-15, SEC-S2-20) against a real
//! `AskpassServer`. The test process is the child's parent, so it registers its own pid as the
//! master.
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use vr_ide::ssh_conn::askpass::{
    AskpassServer, ENV_SOCK, ENV_TOKEN, GHost, Prompt, PromptClass, Token,
};
use vr_ide::ssh_conn::model::{AuthKind, ConnId, SavedConnection, Secret};

/// A saved password connection `u@h:22`, matching [`PROMPT`].
fn entry() -> SavedConnection {
    SavedConnection {
        id: ConnId([1; 16]),
        name: String::from("n"),
        host: String::from("h"),
        port: 22,
        user: Some(String::from("u")),
        auth: AuthKind::Password,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    }
}

/// The `ssh -G -N` names of [`entry`].
fn g_host() -> GHost {
    GHost {
        user: String::from("u"),
        hostname: String::from("h"),
        host_key_alias: None,
        port: 22,
    }
}

const PROMPT: &str = "u@h's password: ";
const WAIT: Duration = Duration::from_secs(20);

struct Rig {
    _dir: tempfile::TempDir,
    server: AskpassServer,
    token: Token,
}

fn rig(master_pid: i32) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    let token = Token::random().unwrap();
    server.register(&token, master_pid, 3, &entry(), &g_host());
    Rig {
        _dir: dir,
        server,
        token,
    }
}

fn own_pid() -> i32 {
    std::process::id() as i32
}

fn spawn(sock: &std::path::Path, token: &str, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .args(args)
        .env(ENV_SOCK, sock)
        .env(ENV_TOKEN, token)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Polls the server until the child's request arrives or the child has exited.
fn next_prompt(server: &mut AskpassServer, child: &mut Child) -> Option<Prompt> {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if let Some(p) = server.poll().into_iter().next() {
            return Some(p);
        }
        if child.try_wait().unwrap().is_some() {
            return server.poll().into_iter().next();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no request and no exit within {WAIT:?}");
}

/// Keeps polling (so the server reads and closes refused requests) until the child exits.
fn finish(server: &mut AskpassServer, mut child: Child) -> Output {
    let end = Instant::now() + WAIT;
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the child did not exit");
        assert!(server.poll().is_empty(), "a refused request reached poll");
        std::thread::sleep(Duration::from_millis(5));
    }
    child.wait_with_output().unwrap()
}

fn assert_refused(out: &Output) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "stdout: {:?}", out.stdout);
    assert!(out.stderr.is_empty(), "stderr: {:?}", out.stderr);
}

#[test]
fn a_granted_secret_is_printed_once_with_a_newline_and_nothing_else() {
    let mut r = rig(own_pid());
    let mut child = spawn(r.server.socket_path(), &r.token.hex(), &[PROMPT]);
    let pid = child.id();
    let p = next_prompt(&mut r.server, &mut child).expect("prompt");
    assert_eq!(p.attempt, 3);
    assert_eq!(p.class, PromptClass::Password);
    // The child is waiting for the reply: it is non-dumpable (the files under its /proc folder
    // belong to root and its environment cannot be read) and may not write a core file.
    if rustix::process::getuid().as_raw() != 0 {
        let owner = std::fs::metadata(format!("/proc/{pid}/status"))
            .unwrap()
            .uid();
        assert_eq!(owner, 0, "the askpass child is still dumpable");
        let environ = std::fs::read(format!("/proc/{pid}/environ"));
        assert_eq!(
            environ.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let core = limits
        .lines()
        .find(|l| l.starts_with("Max core file size"))
        .unwrap();
    let words: Vec<_> = core.split_whitespace().collect();
    assert_eq!(&words[4..6], ["0", "0"], "{core}");
    p.reply
        .secret(Secret::new(b"hunter2-canary".to_vec()))
        .unwrap();
    let out = finish(&mut r.server, child);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"hunter2-canary\n");
    assert!(out.stderr.is_empty());
}

#[test]
fn a_confirmed_host_key_prints_yes() {
    let mut r = rig(own_pid());
    let mut child = spawn(r.server.socket_path(), &r.token.hex(), &["Are you sure? "]);
    let p = next_prompt(&mut r.server, &mut child).expect("prompt");
    p.reply.confirm().unwrap();
    let out = finish(&mut r.server, child);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"yes\n");
    assert!(out.stderr.is_empty());
}

#[test]
fn a_refusal_exits_1_without_output_or_an_echo_of_the_prompt() {
    let mut r = rig(own_pid());
    let mut child = spawn(r.server.socket_path(), &r.token.hex(), &[PROMPT]);
    let p = next_prompt(&mut r.server, &mut child).expect("prompt");
    p.reply.refuse().unwrap();
    assert_refused(&finish(&mut r.server, child));
}

#[test]
fn a_dropped_replier_exits_1_without_output() {
    let mut r = rig(own_pid());
    let mut child = spawn(r.server.socket_path(), &r.token.hex(), &[PROMPT]);
    let p = next_prompt(&mut r.server, &mut child).expect("prompt");
    drop(p);
    assert_refused(&finish(&mut r.server, child));
}

#[test]
fn a_wrong_or_expired_token_exits_1_without_output() {
    let mut r = rig(own_pid());
    let other = Token::random().unwrap().hex();
    let child = spawn(r.server.socket_path(), &other, &[PROMPT]);
    assert_refused(&finish(&mut r.server, child));

    r.server.unregister(&r.token);
    let child = spawn(r.server.socket_path(), &r.token.hex(), &[PROMPT]);
    assert_refused(&finish(&mut r.server, child));
}

#[test]
fn a_child_of_another_process_than_the_master_exits_1_without_output() {
    // The registered master is a live sibling of the asking process: neither its parent nor any
    // of its ancestors, so the refusal holds however few processes run between the test and
    // init. (Init itself is an ancestor of every process: a peer up to MAX_HOPS below it is a
    // jump-host prompt, not a refusal.)
    let mut master = Command::new("sleep").arg("30").spawn().unwrap();
    let mut r = rig(i32::try_from(master.id()).unwrap());
    let child = spawn(r.server.socket_path(), &r.token.hex(), &[PROMPT]);
    let out = finish(&mut r.server, child);
    let master_ran = master.try_wait().unwrap().is_none();
    let _ = master.kill();
    let _ = master.wait();
    assert!(
        master_ran,
        "the registered master exited before the request was refused"
    );
    assert_refused(&out);
}

#[test]
fn askpass_mode_creates_no_file_under_home() {
    // SEC-S2-11: no logger, config, recovery or keyring code runs, so HOME and every XDG folder
    // stay untouched for a grant and for a refusal.
    let home = tempfile::tempdir().unwrap();
    let mut r = rig(own_pid());
    let spawn_in_home = |sock: &std::path::Path, token: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_vr-ide"));
        cmd.arg(PROMPT)
            .env(ENV_SOCK, sock)
            .env(ENV_TOKEN, token)
            .env("HOME", home.path());
        for (var, sub) in [
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_STATE_HOME", ".local/state"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_CACHE_HOME", ".cache"),
            ("XDG_RUNTIME_DIR", "run"),
        ] {
            cmd.env(var, home.path().join(sub));
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut child = spawn_in_home(r.server.socket_path(), &r.token.hex());
    let p = next_prompt(&mut r.server, &mut child).expect("prompt");
    p.reply
        .secret(Secret::new(b"hunter2-canary".to_vec()))
        .unwrap();
    let out = finish(&mut r.server, child);
    assert_eq!(out.stdout, b"hunter2-canary\n");

    let other = Token::random().unwrap().hex();
    let child = spawn_in_home(r.server.socket_path(), &other);
    assert_refused(&finish(&mut r.server, child));

    let left: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(left.is_empty(), "askpass mode wrote under HOME: {left:?}");
}

#[test]
fn bad_arguments_a_missing_socket_or_token_and_a_huge_prompt_exit_1_without_output() {
    let mut r = rig(own_pid());
    let sock = r.server.socket_path().to_owned();
    let token = r.token.hex();
    let huge = "p".repeat(9 * 1024);
    for args in [vec![], vec![PROMPT, "extra"], vec![huge.as_str()]] {
        let child = spawn(&sock, &token, &args);
        assert_refused(&finish(&mut r.server, child));
    }
    let gone = sock.with_file_name("missing");
    assert_refused(&spawn(&gone, &token, &[PROMPT]).wait_with_output().unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg(PROMPT)
        .env(ENV_SOCK, &sock)
        .env_remove(ENV_TOKEN)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_refused(&out);
}
