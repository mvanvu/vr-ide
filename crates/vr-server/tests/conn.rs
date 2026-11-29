//! Connection tests: launch handshake, Hello/Welcome, install id, stream rules, heartbeat, drop
//! detection, shutdown, and the hardening of the real `vr-server` binary.

use std::fs;
use std::io::{PipeWriter, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use vr_proto::ProtoError;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{ClientMsg, Request, Response, RpcError, ServerMsg};
use vr_server::{DropReason, End, ServeOptions};

const WAIT: Duration = Duration::from_secs(10);

type Incoming = Result<Option<ServerMsg>, ProtoError>;

fn nonce() -> Nonce {
    Nonce::from_bytes(*b"0123456789abcdef")
}

fn opts(install: &Path) -> ServeOptions {
    ServeOptions {
        install_dir: Some(install.to_path_buf()),
        ..ServeOptions::default()
    }
}

fn install_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
    d
}

/// Reads server messages on a thread so a test never blocks forever on a silent server.
fn spawn_reader<R: Read + Send + 'static>(mut r: R) -> Receiver<Incoming> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let m = ServerMsg::read(&mut r);
            let stop = !matches!(m, Ok(Some(_)));
            if tx.send(m).is_err() || stop {
                break;
            }
        }
    });
    rx
}

struct Client {
    w: Option<PipeWriter>,
    rx: Receiver<Incoming>,
    next: u32,
    server: Option<JoinHandle<End>>,
}

impl Client {
    /// Starts `serve` in-process over OS pipes and completes the start-line / marker exchange.
    fn launch(o: ServeOptions) -> Client {
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (mut cr, sw) = std::io::pipe().expect("pipe");
        let server = thread::spawn(move || vr_server::serve(sr, sw, o));
        cw.write_all(&start_line(&nonce())).expect("start line");
        let mut m = [0u8; MARKER_LEN];
        cr.read_exact(&mut m).expect("marker");
        assert_eq!(
            m.as_slice(),
            start_marker(&nonce()).as_slice(),
            "first bytes are the marker"
        );
        Client {
            w: Some(cw),
            rx: spawn_reader(cr),
            next: 1,
            server: Some(server),
        }
    }

    fn send(&mut self, m: ClientMsg) {
        let mut buf = Vec::new();
        m.encode(&mut buf).expect("encode");
        if let Some(w) = self.w.as_mut() {
            let _ = w.write_all(&buf);
        }
    }

    fn send_raw(&mut self, b: &[u8]) {
        if let Some(w) = self.w.as_mut() {
            let _ = w.write_all(b);
        }
    }

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        self.send(ClientMsg::Req { stream: id, req });
        id
    }

    fn recv(&self) -> ServerMsg {
        match self.rx.recv_timeout(WAIT) {
            Ok(Ok(Some(m))) => m,
            other => panic!("expected a server message, got {other:?}"),
        }
    }

    fn res(&self, stream: u32) -> Result<Response, RpcError> {
        match self.recv() {
            ServerMsg::Res { stream: s, res } if s == stream => res,
            other => panic!("expected Res on {stream}, got {other:?}"),
        }
    }

    fn hello(&mut self) -> Response {
        let id = self.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        self.res(id).expect("welcome")
    }

    /// The server closed its output: end of stream with no further frame.
    fn expect_closed(&self) {
        match self.rx.recv_timeout(WAIT) {
            Ok(Ok(None)) => {}
            other => panic!("expected the connection to close, got {other:?}"),
        }
    }

    fn hang_up(&mut self) {
        self.w = None;
    }

    fn end(mut self) -> End {
        let h = self.server.take().expect("server");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(h.join());
        });
        let e = rx
            .recv_timeout(WAIT)
            .expect("serve returned")
            .expect("serve did not panic");
        drop(self.w.take());
        e
    }
}

fn welcome_fields(r: &Response) -> (u16, String, u32, Vec<u8>, Vec<u8>, [u8; 16]) {
    match r {
        Response::Welcome {
            proto,
            server,
            uid,
            home,
            shell,
            install_id,
            ..
        } => (
            *proto,
            server.clone(),
            *uid,
            home.clone(),
            shell.clone(),
            *install_id,
        ),
        other => panic!("not a Welcome: {other:?}"),
    }
}

// --- handshake and Hello -------------------------------------------------------------------

#[test]
fn conn_hello_returns_welcome_with_install_id_and_absolute_home_and_shell() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    let w = c.hello();
    let (proto, server, uid, home, shell, id) = welcome_fields(&w);
    assert_eq!(proto, vr_proto::PROTO);
    assert_eq!(server, env!("CARGO_PKG_VERSION"));
    assert_eq!(uid, rustix::process::getuid().as_raw());
    assert!(home.starts_with(b"/") && !home.is_empty(), "home absolute");
    assert!(
        shell.starts_with(b"/") && !shell.is_empty(),
        "shell absolute"
    );
    let file = dir.path().join("install-id");
    assert_eq!(fs::read(&file).expect("install-id"), id.to_vec());
    let meta = fs::symlink_metadata(&file).expect("meta");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert!(meta.file_type().is_file());
    // Everything also passes the field bounds, or encode would have failed on the server.
    c.req(Request::Shutdown);
    assert_eq!(c.res(2), Ok(Response::Ok));
    assert_eq!(c.end(), End::Shutdown);
}

#[test]
fn conn_install_id_is_stable_per_dir_and_differs_between_dirs() {
    let a = install_dir();
    let b = install_dir();
    let id = |d: &Path| {
        let mut c = Client::launch(opts(d));
        let w = c.hello();
        c.hang_up();
        assert_eq!(c.end(), End::Dropped(DropReason::Eof));
        welcome_fields(&w).5
    };
    let first = id(a.path());
    assert_eq!(first, id(a.path()), "same install dir, same id");
    assert_ne!(first, id(b.path()), "another install dir, another id");
}

#[test]
fn conn_install_id_created_once_under_concurrent_first_runs() {
    let dir = install_dir();
    let p = dir.path().to_path_buf();
    let ids: Vec<[u8; 16]> = (0..8)
        .map(|_| {
            let p = p.clone();
            thread::spawn(move || vr_server::hello::install_id(&p).expect("install id"))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect();
    assert!(ids.windows(2).all(|w| w[0] == w[1]), "all runs agree");
    let names: Vec<_> = fs::read_dir(&p)
        .expect("ls")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(
        names,
        vec![std::ffi::OsString::from("install-id")],
        "no temp file left"
    );
}

type Setup = Box<dyn Fn(&Path)>;

#[test]
fn conn_untrusted_install_id_file_is_refused_without_welcome() {
    let cases: Vec<(&str, Setup)> = vec![
        (
            "group-writable",
            Box::new(|d: &Path| {
                let f = d.join("install-id");
                fs::write(&f, [7u8; 16]).expect("write");
                fs::set_permissions(&f, fs::Permissions::from_mode(0o620)).expect("chmod");
            }),
        ),
        (
            "wrong size",
            Box::new(|d: &Path| {
                let f = d.join("install-id");
                fs::write(&f, [7u8; 15]).expect("write");
                fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).expect("chmod");
            }),
        ),
        (
            "symlink",
            Box::new(|d: &Path| {
                let target = d.join("elsewhere");
                fs::write(&target, [7u8; 16]).expect("write");
                fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).expect("chmod");
                std::os::unix::fs::symlink(&target, d.join("install-id")).expect("symlink");
            }),
        ),
        (
            "install dir writable by others",
            Box::new(|d: &Path| {
                fs::set_permissions(d, fs::Permissions::from_mode(0o777)).expect("chmod");
            }),
        ),
    ];
    for (name, setup) in cases {
        let dir = install_dir();
        setup(dir.path());
        let mut c = Client::launch(opts(dir.path()));
        let id = c.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        match c.res(id) {
            Err(RpcError::Io { .. }) => {}
            other => panic!("{name}: expected an Io error, got {other:?}"),
        }
        c.expect_closed();
        assert_eq!(c.end(), End::Dropped(DropReason::Refused), "{name}");
    }
}

#[test]
fn conn_bad_start_line_writes_nothing() {
    let (sr, mut cw) = std::io::pipe().expect("pipe");
    let (mut cr, sw) = std::io::pipe().expect("pipe");
    let dir = install_dir();
    let o = opts(dir.path());
    let server = thread::spawn(move || vr_server::serve(sr, sw, o));
    cw.write_all(b"VRC2 0123456789abcdef0123456789abcdef\n")
        .expect("write");
    let mut out = Vec::new();
    cr.read_to_end(&mut out).expect("read");
    assert!(
        out.is_empty(),
        "no marker and no frame after a bad start line"
    );
    assert_eq!(
        server.join().expect("join"),
        End::BadStart(ProtoError::BadStartLine)
    );
}

#[test]
fn conn_first_request_other_than_hello_closes_without_answer() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.req(Request::Stat {
        root: 0,
        rel: Vec::new(),
    });
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::HelloOrder));
}

#[test]
fn conn_second_hello_is_a_protocol_error() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    c.req(Request::Hello {
        proto: vr_proto::PROTO,
        client: "again".into(),
    });
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::HelloOrder));
}

#[test]
fn conn_proto_mismatch_answers_proto_error_then_closes() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    let id = c.req(Request::Hello {
        proto: vr_proto::PROTO + 1,
        client: "future".into(),
    });
    assert_eq!(
        c.res(id),
        Err(RpcError::Proto {
            server: vr_proto::PROTO
        })
    );
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::Refused));
}

/// PROTO 2 paces PTY input with `InputCredit`; a PROTO 1 client would not wait for it, so it is
/// refused at the hello instead of having its terminals ended later.
#[test]
fn conn_a_proto_1_client_without_input_credit_is_refused() {
    assert_eq!(vr_proto::PROTO, 2);
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    let id = c.req(Request::Hello {
        proto: 1,
        client: "before input credit".into(),
    });
    assert_eq!(c.res(id), Err(RpcError::Proto { server: 2 }));
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::Refused));
}

// --- stream rules -------------------------------------------------------------------------

#[test]
fn conn_requests_reach_the_handler_modules() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    // Every handler module answers each request it owns; none is left without an answer.
    let reqs = vec![
        Request::Stat {
            root: 0,
            rel: Vec::new(),
        },
        Request::Create {
            root: 0,
            rel: b"a".to_vec(),
            dir: false,
        },
        Request::FileList { roots: vec![0] },
        Request::GitProbe { paths: Vec::new() },
        Request::Which {
            names: vec!["git".into()],
        },
        Request::WatchSet {
            add: Vec::new(),
            remove: Vec::new(),
        },
    ];
    for r in reqs {
        let id = c.req(r);
        let _answer = c.res(id);
    }
    // The connection is still alive.
    c.send(ClientMsg::Ping(5));
    assert_eq!(c.recv(), ServerMsg::Pong(5));
}

#[test]
fn conn_stream_ids_must_rise() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    c.send(ClientMsg::Req {
        stream: 1,
        req: Request::Stat {
            root: 0,
            rel: Vec::new(),
        },
    });
    c.expect_closed();
    match c.end() {
        End::Dropped(DropReason::Protocol(ProtoError::BadStream { stream: 1, .. })) => {}
        other => panic!("expected a stream-id protocol error, got {other:?}"),
    }
}

#[test]
fn conn_frame_for_a_never_opened_stream_is_a_protocol_error() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    c.send(ClientMsg::Data {
        stream: 9,
        data: b"x".to_vec(),
    });
    c.expect_closed();
    assert!(matches!(
        c.end(),
        End::Dropped(DropReason::Protocol(ProtoError::BadStream {
            stream: 9,
            ..
        }))
    ));
}

#[test]
fn conn_late_frames_of_a_finished_stream_are_ignored() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    let id = c.req(Request::Stat {
        root: 0,
        rel: Vec::new(),
    });
    let _ = c.res(id);
    c.send(ClientMsg::Cancel { stream: id });
    c.send(ClientMsg::Credit {
        stream: id,
        bytes: 10,
    });
    c.send(ClientMsg::Ping(77));
    assert_eq!(
        c.recv(),
        ServerMsg::Pong(77),
        "still connected, no extra Res"
    );
}

#[test]
fn conn_hostile_frames_close_the_connection_without_panic() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("oversized", {
            let mut b = (vr_proto::limits::MAX_BODY as u32 + 1)
                .to_le_bytes()
                .to_vec();
            b.extend_from_slice(&1u32.to_le_bytes());
            b.push(1);
            b
        }),
        ("unknown kind", {
            let mut b = 0u32.to_le_bytes().to_vec();
            b.extend_from_slice(&1u32.to_le_bytes());
            b.push(200);
            b
        }),
        ("server kind from client", {
            let mut b = 1u32.to_le_bytes().to_vec();
            b.extend_from_slice(&1u32.to_le_bytes());
            b.push(2);
            b.push(0);
            b
        }),
        ("garbage body", {
            let mut b = 3u32.to_le_bytes().to_vec();
            b.extend_from_slice(&1u32.to_le_bytes());
            b.push(1);
            b.extend_from_slice(&[0xff, 0xff, 0xff]);
            b
        }),
    ];
    for (name, bytes) in cases {
        let dir = install_dir();
        let mut c = Client::launch(opts(dir.path()));
        c.send_raw(&bytes);
        c.expect_closed();
        assert!(
            matches!(c.end(), End::Dropped(DropReason::Protocol(_))),
            "{name}"
        );
    }
}

// --- heartbeat, drop detection and shutdown ------------------------------------------------

#[test]
fn conn_ping_gets_pong_before_and_after_hello() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.send(ClientMsg::Ping(1));
    assert_eq!(c.recv(), ServerMsg::Pong(1));
    c.hello();
    c.send(ClientMsg::Ping(u64::MAX));
    assert_eq!(c.recv(), ServerMsg::Pong(u64::MAX));
}

#[test]
fn conn_silence_drops_and_pings_keep_alive() {
    let dir = install_dir();
    let mut o = opts(dir.path());
    // Pings every 100 ms for 2.5 silence windows prove they reset the deadline; the 900 ms
    // margin per ping absorbs scheduler stalls on a loaded runner.
    o.silence = Duration::from_millis(1000);
    let mut c = Client::launch(o);
    c.hello();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(2500) {
        c.send(ClientMsg::Ping(2));
        assert_eq!(c.recv(), ServerMsg::Pong(2));
        thread::sleep(Duration::from_millis(100));
    }
    let quiet = Instant::now();
    c.expect_closed();
    // Last ping was at most ~100 ms before `quiet`; load only delays the drop, never advances it.
    assert!(
        quiet.elapsed() >= Duration::from_millis(850),
        "no drop before the silence window has run out"
    );
    assert!(
        quiet.elapsed() < Duration::from_secs(3),
        "drop soon after the silence"
    );
    assert_eq!(c.end(), End::Dropped(DropReason::Silence));
}

#[test]
fn conn_silence_before_the_start_line_ends_the_helper() {
    let (sr, _cw) = std::io::pipe().expect("pipe");
    let (_cr, sw) = std::io::pipe().expect("pipe");
    let dir = install_dir();
    let mut o = opts(dir.path());
    o.silence = Duration::from_millis(200);
    let server = thread::spawn(move || vr_server::serve(sr, sw, o));
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(server.join()));
    let end = rx.recv_timeout(WAIT).expect("returned").expect("no panic");
    assert_eq!(end, End::Dropped(DropReason::Silence));
}

#[test]
fn conn_stdin_eof_drops_at_once_without_children() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    let t = Instant::now();
    c.hang_up();
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::Eof));
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "no grace wait without children"
    );
}

#[test]
fn conn_hangup_signal_drops() {
    let dir = install_dir();
    let (tx, rx): (Sender<()>, Receiver<()>) = mpsc::channel();
    let mut o = opts(dir.path());
    o.hangup = Some(rx);
    let mut c = Client::launch(o);
    c.hello();
    tx.send(()).expect("hangup");
    c.expect_closed();
    assert_eq!(c.end(), End::Dropped(DropReason::Hangup));
}

#[test]
fn conn_shutdown_answers_ok_and_ends() {
    let dir = install_dir();
    let mut c = Client::launch(opts(dir.path()));
    c.hello();
    let id = c.req(Request::Shutdown);
    assert_eq!(c.res(id), Ok(Response::Ok));
    c.expect_closed();
    assert_eq!(c.end(), End::Shutdown);
}

#[test]
fn conn_grace_from_env_only_shortens() {
    use vr_server::limits::{GRACE, grace_from_env};
    assert_eq!(grace_from_env(None), GRACE);
    assert_eq!(grace_from_env(Some("250")), Duration::from_millis(250));
    assert_eq!(grace_from_env(Some("0")), Duration::ZERO);
    assert_eq!(grace_from_env(Some("60000")), GRACE);
    assert_eq!(
        grace_from_env(Some("999999")),
        GRACE,
        "never longer than 60 s"
    );
    assert_eq!(grace_from_env(Some("-5")), GRACE);
    assert_eq!(grace_from_env(Some("soon")), GRACE);
}

// --- start-up checks of `main` -------------------------------------------------------------

#[test]
fn conn_ids_check_refuses_elevation_and_root() {
    use vr_server::{Ids, Refusal, check_ids};
    let me = Ids {
        uid: 1000,
        euid: 1000,
        gid: 1000,
        egid: 1000,
    };
    assert_eq!(check_ids(me, false), Ok(()));
    assert_eq!(
        check_ids(Ids { euid: 0, ..me }, false),
        Err(Refusal::Elevated)
    );
    assert_eq!(
        check_ids(Ids { egid: 0, ..me }, true),
        Err(Refusal::Elevated)
    );
    let root = Ids {
        uid: 0,
        euid: 0,
        gid: 0,
        egid: 0,
    };
    assert_eq!(check_ids(root, false), Err(Refusal::Root));
    assert_eq!(check_ids(root, true), Ok(()));
}

#[test]
fn conn_args_are_exact() {
    use std::ffi::OsString;
    use vr_server::{Mode, parse_args};
    let a = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        parse_args(&a(&["--stdio"])),
        Some(Mode::Stdio { allow_root: false })
    );
    assert_eq!(
        parse_args(&a(&["--stdio", "--allow-root"])),
        Some(Mode::Stdio { allow_root: true })
    );
    assert_eq!(parse_args(&a(&["--version"])), Some(Mode::Version));
    assert_eq!(parse_args(&a(&[])), None);
    assert_eq!(parse_args(&a(&["--allow-root"])), None);
    assert_eq!(parse_args(&a(&["--stdio", "--listen"])), None);
    assert_eq!(parse_args(&a(&["--stdio", "--stdio"])), None);
}

// --- the real binary -----------------------------------------------------------------------

struct Installed {
    _tmp: tempfile::TempDir,
    install: PathBuf,
    version_dir: PathBuf,
    exe: PathBuf,
}

/// Places the built helper at `<install>/<version>/vr-server`, the layout the bootstrap uses.
fn installed() -> Installed {
    let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tempdir");
    let install = tmp.path().join("inst");
    let version_dir = install.join("0.0.0-test");
    fs::create_dir_all(&version_dir).expect("mkdir");
    for d in [&install, &version_dir] {
        fs::set_permissions(d, fs::Permissions::from_mode(0o700)).expect("chmod");
    }
    let exe = version_dir.join("vr-server");
    let built = env!("CARGO_BIN_EXE_vr-server");
    if fs::hard_link(built, &exe).is_err() {
        fs::copy(built, &exe).expect("copy helper");
    }
    Installed {
        _tmp: tmp,
        install,
        version_dir,
        exe,
    }
}

fn spawn_helper(exe: &Path, args: &[&str], log: bool) -> Child {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("VR_SERVER_LOG")
        .env_remove("VR_SERVER_GRACE_MS");
    if log {
        cmd.env("VR_SERVER_LOG", "1");
    }
    cmd.spawn().expect("spawn helper")
}

fn wait_exit(mut child: Child) -> std::process::ExitStatus {
    let (tx, rx) = mpsc::channel();
    let pid = child.id();
    thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    match rx.recv_timeout(WAIT) {
        Ok(s) => s.expect("wait"),
        Err(_) => {
            if let Some(p) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
            panic!("helper did not exit");
        }
    }
}

/// Handshake + Hello on a spawned helper; returns the pipes and the Welcome.
fn connect(
    child: &mut Child,
    client: &str,
) -> (std::process::ChildStdin, Receiver<Incoming>, Response) {
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = child.stdout.take().expect("stdout");
    stdin.write_all(&start_line(&nonce())).expect("start line");
    let mut m = [0u8; MARKER_LEN];
    stdout.read_exact(&mut m).expect("marker");
    assert_eq!(m.as_slice(), start_marker(&nonce()).as_slice());
    let rx = spawn_reader(stdout);
    let mut buf = Vec::new();
    ClientMsg::Req {
        stream: 1,
        req: Request::Hello {
            proto: vr_proto::PROTO,
            client: client.into(),
        },
    }
    .encode(&mut buf)
    .expect("encode");
    stdin.write_all(&buf).expect("hello");
    let w = match rx.recv_timeout(WAIT) {
        Ok(Ok(Some(ServerMsg::Res {
            stream: 1,
            res: Ok(w),
        }))) => w,
        other => panic!("expected Welcome, got {other:?}"),
    };
    (stdin, rx, w)
}

fn send_to(stdin: &mut std::process::ChildStdin, m: ClientMsg) {
    let mut buf = Vec::new();
    m.encode(&mut buf).expect("encode");
    stdin.write_all(&buf).expect("send");
}

#[test]
fn conn_binary_is_hardened_and_holds_no_socket() {
    let inst = installed();
    let mut child = spawn_helper(&inst.exe, &["--stdio"], false);
    let pid = child.id();
    let (mut stdin, rx, w) = connect(&mut child, "test");
    let id = welcome_fields(&w).5;
    assert_eq!(
        fs::read(inst.install.join("install-id")).expect("install-id"),
        id.to_vec(),
        "install id lives in the install dir, beside the version dir"
    );
    let status = fs::read_to_string(format!("/proc/{pid}/status")).expect("status");
    assert!(
        status
            .lines()
            .any(|l| l.split_whitespace().eq(["Umask:", "0077"])),
        "umask 077"
    );
    let limits = fs::read_to_string(format!("/proc/{pid}/limits")).expect("limits");
    let core = limits
        .lines()
        .find(|l| l.starts_with("Max core file size"))
        .expect("core line");
    // Only the current limit is 0: the maximum is kept, so a terminal's shell may raise it.
    let hard = rustix::process::getrlimit(rustix::process::Resource::Core)
        .maximum
        .map_or_else(|| "unlimited".to_string(), |n| n.to_string());
    assert_eq!(
        core.split_whitespace().skip(4).take(2).collect::<Vec<_>>(),
        ["0", hard.as_str()],
        "RLIMIT_CORE current 0, maximum unchanged"
    );
    if rustix::process::getuid().as_raw() != 0 {
        // A non-dumpable process has its /proc entries owned by root.
        let meta = fs::metadata(format!("/proc/{pid}/status")).expect("meta");
        assert_eq!(meta.uid(), 0, "PR_SET_DUMPABLE 0");
    }
    let fd_dir = format!("/proc/{pid}/fd");
    match fs::read_dir(&fd_dir) {
        Ok(rd) => {
            assert_eq!(
                rustix::process::getuid().as_raw(),
                0,
                "{fd_dir} readable by another process of the uid: the helper is dumpable"
            );
            for e in rd.flatten() {
                if let Ok(t) = fs::read_link(e.path()) {
                    let t = t.to_string_lossy().into_owned();
                    assert!(!t.starts_with("socket:"), "helper holds a socket: {t}");
                }
            }
        }
        // Non-dumpable: the fd table is closed to us, so the socket rule is proven by tracing the
        // helper's syscalls instead (`conn_binary_makes_no_socket_or_fifo_syscalls`).
        Err(e) => assert_eq!(
            e.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{fd_dir}: {e}"
        ),
    }
    send_to(
        &mut stdin,
        ClientMsg::Req {
            stream: 2,
            req: Request::Shutdown,
        },
    );
    match rx.recv_timeout(WAIT) {
        Ok(Ok(Some(ServerMsg::Res {
            stream: 2,
            res: Ok(Response::Ok),
        }))) => {}
        other => panic!("expected Ok, got {other:?}"),
    }
    let st = wait_exit(child);
    assert_eq!(st.code(), Some(0));
    assert!(
        !inst.version_dir.join("log").exists(),
        "no log file unless VR_SERVER_LOG=1"
    );
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join(name))
            .find(|f| f.is_file())
    })
}

#[test]
fn conn_binary_makes_no_socket_or_fifo_syscalls() {
    // The helper is not dumpable, so its fd table cannot be read from outside; strace sees every
    // syscall of the helper and its threads instead. No strace means no proof: fail, never skip.
    let strace = find_on_path("strace")
        .expect("strace is required to prove SEC-R4 on the non-dumpable helper; install strace");
    let inst = installed();
    let trace = inst.install.join("trace.txt");
    let calls = "socket,socketpair,bind,listen,connect,accept,accept4,mknod,mknodat,pipe2";
    let mut child = Command::new(&strace)
        .args(["-f", "-qq", "-e"])
        .arg(format!("trace={calls}"))
        .arg("-o")
        .arg(&trace)
        .arg(&inst.exe)
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("VR_SERVER_LOG")
        .env_remove("VR_SERVER_GRACE_MS")
        .spawn()
        .expect("spawn strace");
    let (mut stdin, rx, _w) = connect(&mut child, "test");
    // A routed request, so the handler threads run too.
    send_to(
        &mut stdin,
        ClientMsg::Req {
            stream: 2,
            req: Request::Stat {
                root: 0,
                rel: Vec::new(),
            },
        },
    );
    assert!(matches!(
        rx.recv_timeout(WAIT),
        Ok(Ok(Some(ServerMsg::Res { stream: 2, .. })))
    ));
    send_to(
        &mut stdin,
        ClientMsg::Req {
            stream: 3,
            req: Request::Shutdown,
        },
    );
    assert!(matches!(
        rx.recv_timeout(WAIT),
        Ok(Ok(Some(ServerMsg::Res {
            stream: 3,
            res: Ok(Response::Ok)
        })))
    ));
    assert_eq!(wait_exit(child).code(), Some(0));
    let text = fs::read_to_string(&trace).expect("strace output");
    // The SIGHUP self-pipe shows the trace really covered the helper.
    assert!(
        text.contains("pipe2("),
        "trace saw the helper start:\n{text}"
    );
    for call in calls.split(',').filter(|c| *c != "pipe2") {
        let needle = format!(" {call}(");
        assert!(
            !text.lines().any(|l| l.contains(&needle)),
            "helper called {call}:\n{text}"
        );
    }
}

#[test]
fn conn_binary_sighup_runs_the_drop_path_instead_of_dying() {
    let inst = installed();
    let mut child = spawn_helper(&inst.exe, &["--stdio"], false);
    let pid = child.id();
    let (_stdin, _rx, _w) = connect(&mut child, "test");
    let p = rustix::process::Pid::from_raw(pid as i32).expect("pid");
    rustix::process::kill_process(p, rustix::process::Signal::HUP).expect("kill");
    let st = wait_exit(child);
    assert_eq!(
        st.code(),
        Some(0),
        "exited through the drop path, not killed by SIGHUP"
    );
}

#[test]
fn conn_binary_survives_a_closed_stdout() {
    let inst = installed();
    let mut child = spawn_helper(&inst.exe, &["--stdio"], false);
    let (mut stdin, rx, _w) = connect(&mut child, "test");
    // The reader thread drops the read end of stdout when it next gets a frame and finds no
    // receiver. Pongs written before that sit in the pipe buffer, so keep pinging until the
    // helper's writer hits EPIPE and the helper exits (then our own write fails).
    drop(rx);
    let t = Instant::now();
    let mut v = 0u64;
    while t.elapsed() < WAIT {
        let mut buf = Vec::new();
        ClientMsg::Ping(v).encode(&mut buf).expect("encode");
        if stdin.write_all(&buf).is_err() {
            break;
        }
        v += 1;
        thread::sleep(Duration::from_millis(10));
    }
    let st = wait_exit(child);
    assert_eq!(
        st.code(),
        Some(0),
        "EPIPE ends the helper normally, not SIGPIPE"
    );
}

#[test]
fn conn_binary_log_is_opt_in_0600_and_holds_no_content() {
    let inst = installed();
    let canary = "CANARY-c1ient-7d1";
    let mut child = spawn_helper(&inst.exe, &["--stdio"], true);
    let (mut stdin, rx, _w) = connect(&mut child, canary);
    send_to(
        &mut stdin,
        ClientMsg::Req {
            stream: 2,
            req: Request::Stat {
                root: 0,
                rel: b"CANARY-path-91".to_vec(),
            },
        },
    );
    let _ = rx.recv_timeout(WAIT).expect("answer");
    send_to(
        &mut stdin,
        ClientMsg::Req {
            stream: 3,
            req: Request::Shutdown,
        },
    );
    let _ = rx.recv_timeout(WAIT).expect("shutdown answer");
    assert_eq!(wait_exit(child).code(), Some(0));
    let log = inst.version_dir.join("log");
    let meta = fs::symlink_metadata(&log).expect("log exists");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let text = fs::read_to_string(&log).expect("read log");
    assert!(text.contains("hello"), "event names are logged: {text}");
    assert!(
        !text.contains("CANARY"),
        "no peer content in the log: {text}"
    );
}

#[test]
fn conn_binary_exit_codes() {
    let inst = installed();
    let run = |args: &[&str]| {
        Command::new(&inst.exe)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .expect("run")
    };
    let v = run(&["--version"]);
    assert_eq!(v.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&v.stdout).trim(),
        format!("vr-server {}", env!("CARGO_PKG_VERSION"))
    );
    let bad = run(&["--listen"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
    // stdin is /dev/null: EOF before the start line.
    let eof = run(&["--stdio"]);
    assert_eq!(eof.status.code(), Some(5));
    assert!(eof.stdout.is_empty(), "no marker without a start line");
}

// --- source checks ---------------------------------------------------------------------------

#[test]
fn conn_helper_source_opens_no_socket_or_fifo() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let banned = [
        "UnixListener",
        "TcpListener",
        "UdpSocket",
        "UnixStream",
        "UnixDatagram",
        "TcpStream",
        "mkfifo",
        "mknod",
        "std::net",
        "rustix::net",
        "SOCK_",
        "AF_UNIX",
        "AF_INET",
        // FFI declarations (main.rs already has an `extern "C"` block).
        "fn socket(",
        "fn socketpair(",
        "fn bind(",
        "fn listen(",
        "fn connect(",
        "fn accept(",
        "libc::",
        "syscall(",
    ];
    let mut n = 0;
    for e in fs::read_dir(&src).expect("src") {
        let p = e.expect("entry").path();
        if p.extension().is_some_and(|x| x == "rs") {
            n += 1;
            let text = fs::read_to_string(&p).expect("read");
            for b in banned {
                assert!(!text.contains(b), "{} uses {b}", p.display());
            }
        }
    }
    assert!(n >= 7, "scanned the helper sources");
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .expect("manifest");
    let rustix_line = manifest
        .lines()
        .find(|l| l.starts_with("rustix"))
        .expect("rustix dep");
    assert!(
        !rustix_line.contains("\"net\""),
        "no socket APIs for the helper"
    );
}
