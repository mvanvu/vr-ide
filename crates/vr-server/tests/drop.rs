//! The drop timer on the real helper binary (D32, AC-R15, AC-R16, SEC-R20): on a drop the helper
//! stops reading the PTYs, waits the grace (shortened here with `VR_SERVER_GRACE_MS`), runs the
//! kill ladder on every session, recorded descendant and adopted orphan, and exits; `Shutdown`
//! does the same at once.
//!
//! Processes of a test are found by the marker each PTY gets in `LC_IDENTIFICATION`.

use std::fs;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, Mode, OFlags};
use sha2::{Digest, Sha256};
use vr_proto::limits::MAX_DATA;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{
    AgentTool, ClientMsg, Event, Expect, Program, Request, Response, ServerMsg, Token,
};

const WAIT: Duration = Duration::from_secs(60);

const FAKE_AGENT: &str = r#"#!/bin/sh
case "$1" in
hold) trap '' HUP TERM; printf 'READY\n'; while :; do sleep 1; done;;
escape) setsid sleep 991 & (setsid sleep 992 &); printf 'READY\n'; exec sleep 1000;;
spew) exec yes vr-spew;;
brief) printf 'READY\n'; sleep 1; exit 0;;
esac
"#;

type Incoming = Result<Option<ServerMsg>, vr_proto::ProtoError>;

struct Helper {
    tmp: tempfile::TempDir,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Receiver<Incoming>,
    next: u32,
}

impl Helper {
    fn start(grace_ms: Option<&str>) -> Helper {
        let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tempdir");
        let ver = tmp.path().join("inst/0.0.0-test");
        fs::create_dir_all(&ver).expect("mkdir");
        for d in [tmp.path().join("inst"), ver.clone()] {
            fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).expect("chmod");
        }
        let exe = ver.join("vr-server");
        if fs::hard_link(env!("CARGO_BIN_EXE_vr-server"), &exe).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_vr-server"), &exe).expect("copy helper");
        }
        let bin: PathBuf = tmp.path().join("bin");
        fs::create_dir(&bin).expect("bin");
        let agent = bin.join("claude");
        fs::write(&agent, FAKE_AGENT).expect("agent");
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).expect("chmod");

        let mut cmd = Command::new(&exe);
        cmd.arg("--stdio")
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", tmp.path())
            .current_dir(tmp.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(g) = grace_ms {
            cmd.env("VR_SERVER_GRACE_MS", g);
        }
        let mut child = cmd.spawn().expect("spawn helper");
        let mut stdin = child.stdin.take().expect("stdin");
        let mut stdout = child.stdout.take().expect("stdout");
        stdin.write_all(&start_line(&nonce())).expect("start line");
        let mut m = [0u8; MARKER_LEN];
        stdout.read_exact(&mut m).expect("marker");
        assert_eq!(m.as_slice(), start_marker(&nonce()).as_slice());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let m = ServerMsg::read(&mut stdout);
                let stop = !matches!(m, Ok(Some(_)));
                if tx.send(m).is_err() || stop {
                    break;
                }
            }
        });
        let mut h = Helper {
            tmp,
            child: Some(child),
            stdin: Some(stdin),
            rx,
            next: 1,
        };
        let id = h.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "drop-test".into(),
        });
        assert!(matches!(h.until_res(id), Ok(Response::Welcome { .. })));
        h
    }

    fn send(&mut self, m: ClientMsg) {
        let mut buf = Vec::new();
        m.encode(&mut buf).expect("encode");
        if let Some(w) = self.stdin.as_mut() {
            let _ = w.write_all(&buf);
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
            other => panic!("expected a message, got {other:?}"),
        }
    }

    fn until_res(&self, stream: u32) -> Result<Response, vr_proto::msg::RpcError> {
        loop {
            if let ServerMsg::Res { stream: s, res } = self.recv()
                && s == stream
            {
                return res;
            }
        }
    }

    /// Starts the fake agent in `mode`; returns (stream, pid) once it printed `ready` (if any).
    fn agent(&mut self, mode: &str, marker: &str, ready: Option<&str>) -> (u32, u32) {
        let id = self.req(Request::PtyOpen {
            root: None,
            rel: Vec::new(),
            program: Program::Agent {
                tool: AgentTool::Claude,
                args: vec![mode.as_bytes().to_vec()],
            },
            env: vec![("LC_IDENTIFICATION".into(), marker.as_bytes().to_vec())],
            cols: 80,
            rows: 24,
            px: (0, 0),
        });
        let mut pid = 0;
        let mut out = String::new();
        loop {
            match self.recv() {
                ServerMsg::Evt {
                    stream,
                    evt: Event::PtyStarted { pid: p },
                } if stream == id => {
                    pid = p;
                    if ready.is_none() {
                        return (id, pid);
                    }
                }
                ServerMsg::Data { stream, data } if stream == id => {
                    out.push_str(&String::from_utf8_lossy(&data));
                    if ready.is_some_and(|r| out.contains(r)) && pid != 0 {
                        return (id, pid);
                    }
                }
                ServerMsg::Res { stream, res } if stream == id => panic!("ended: {res:?}"),
                _ => {}
            }
        }
    }

    /// Closes the helper's stdin: the link is gone (EOF).
    fn hang_up(&mut self) {
        drop(self.stdin.take());
    }

    fn wait_exit(&mut self, limit: Duration) -> ExitStatus {
        let mut child = self.child.take().expect("child");
        let until = Instant::now() + limit;
        loop {
            if let Ok(Some(st)) = child.try_wait() {
                return st;
            }
            if Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                panic!("helper did not exit within {limit:?}");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn nonce() -> Nonce {
    Nonce::from_bytes(*b"0123456789abcdef")
}

fn marker(name: &str) -> String {
    format!("vrdrop-{}-{name}", std::process::id())
}

/// Live processes whose environment holds `marker`.
fn with_marker(marker: &str) -> Vec<u32> {
    let needle = format!("LC_IDENTIFICATION={marker}");
    let mut out = Vec::new();
    for e in fs::read_dir("/proc").expect("proc").flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(env) = fs::read(format!("/proc/{pid}/environ")) else {
            continue;
        };
        let zombie = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| {
                s.rsplit_once(')')
                    .map(|(_, r)| r.trim_start().starts_with('Z'))
            })
            .unwrap_or(true);
        if !zombie && env.split(|b| *b == 0).any(|v| v == needle.as_bytes()) {
            out.push(pid);
        }
    }
    out
}

/// Bytes `pid` has written so far (`/proc/<pid>/io`).
fn written(pid: u32) -> u64 {
    let io = fs::read_to_string(format!("/proc/{pid}/io")).expect("io");
    io.lines()
        .find_map(|l| l.strip_prefix("wchar: "))
        .and_then(|v| v.trim().parse().ok())
        .expect("wchar")
}

/// Waits until `pid` has written more than it had when this was called; panics at `limit`.
fn wait_written_grows(pid: u32, limit: Duration) {
    let before = written(pid);
    let until = Instant::now() + limit;
    while written(pid) <= before {
        assert!(Instant::now() < until, "output flows while connected");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until `pid` has written nothing for `quiet`; panics at `limit` (it never stops).
fn wait_written_stops(pid: u32, quiet: Duration, limit: Duration) {
    let until = Instant::now() + limit;
    let mut last = written(pid);
    let mut since = Instant::now();
    while since.elapsed() < quiet {
        assert!(
            Instant::now() < until,
            "PTY output is still read after the drop"
        );
        thread::sleep(Duration::from_millis(10));
        let now = written(pid);
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}

#[test]
fn drop_stops_reading_waits_the_grace_then_cleans_up_every_tree_and_exits() {
    // The grace leaves room for the checks inside it on a loaded machine.
    const GRACE: Duration = Duration::from_secs(6);
    let mut h = Helper::start(Some("6000"));
    let m = marker("eof");
    // Ignores SIGHUP/SIGTERM; leaves its session twice (one escapee orphaned at once).
    h.agent("hold", &m, Some("READY"));
    h.agent("escape", &m, Some("READY"));
    let (spew, spew_pid) = h.agent("spew", &m, None);
    // The client keeps reading: the writer only stops when the helper stops reading.
    h.send(ClientMsg::Credit {
        stream: spew,
        bytes: u32::MAX,
    });
    wait_written_grows(spew_pid, Duration::from_secs(30));
    let alive = with_marker(&m).len();
    assert!(
        alive >= 5,
        "hold + its sleep, escape + 2 sleeps, spew: {alive}"
    );

    let t0 = Instant::now();
    h.hang_up();
    // Stop reading: the PTY fills and the writer blocks.
    wait_written_stops(spew_pid, Duration::from_millis(400), GRACE / 2);
    // Grace: nothing is killed before it ends.
    assert!(t0.elapsed() < GRACE * 9 / 10, "{:?}", t0.elapsed());
    // (`hold` starts a new `sleep` every second, so the exact count may move by one.)
    let during = with_marker(&m);
    assert!(during.contains(&spew_pid), "children kept during the grace");
    assert!(
        during.len() + 1 >= alive,
        "children kept during the grace: {during:?}"
    );

    let st = h.wait_exit(Duration::from_secs(60));
    let took = t0.elapsed();
    assert_eq!(st.code(), Some(0), "exit after a drop");
    assert!(
        took >= GRACE,
        "exited before the grace: {took:?}"
    );
    // Grace + ladder (SIGKILL 5 s after it) + sweep: far inside the AC-R15 bound (60 + 10 s) even
    // with room for a loaded machine.
    assert!(took < GRACE + Duration::from_secs(20), "{took:?}");
    let left = with_marker(&m);
    assert!(left.is_empty(), "left after cleanup: {left:?}");
}

#[test]
fn drop_grace_ends_early_when_the_children_exit() {
    let mut h = Helper::start(Some("30000"));
    let m = marker("early");
    h.agent("brief", &m, Some("READY"));
    let t0 = Instant::now();
    h.hang_up();
    let st = h.wait_exit(Duration::from_secs(10));
    assert_eq!(st.code(), Some(0));
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    assert!(with_marker(&m).is_empty());
}

#[test]
fn drop_shutdown_cleans_up_at_once_inside_the_client_deadline() {
    // Full 60 s grace: Shutdown must not wait for it.
    let mut h = Helper::start(None);
    let m = marker("shutdown");
    h.agent("hold", &m, Some("READY"));
    h.agent("escape", &m, Some("READY"));
    thread::sleep(Duration::from_millis(200));
    let t0 = Instant::now();
    let id = h.req(Request::Shutdown);
    assert_eq!(h.until_res(id), Ok(Response::Ok));
    let took = t0.elapsed();
    // The client's Shutdown deadline is 10 s (R6).
    assert!(took < Duration::from_secs(7), "{took:?}");
    let st = h.wait_exit(Duration::from_secs(5));
    assert_eq!(st.code(), Some(0));
    let left = with_marker(&m);
    assert!(left.is_empty(), "left after Shutdown: {left:?}");
}

// --- saves running when the connection ends (R30-F1, SEC-R14) --------------------------------
//
// The process exits as soon as `serve` returns, killing every thread on the spot: the exit must
// wait for a running save, or its temp file stays on the host (cut before End) or its rename
// never happens (cut past End).

impl Helper {
    /// `ws/a.txt` holding `bytes`, its root id and its token.
    fn workspace_file(&mut self, bytes: &[u8]) -> (PathBuf, u32, Token) {
        let ws = self.tmp.path().join("ws");
        fs::create_dir_all(&ws).expect("ws");
        fs::write(ws.join("a.txt"), bytes).expect("write");
        let id = self.req(Request::OpenRoot {
            path: ws.as_os_str().as_bytes().to_vec(),
        });
        let root = match self.until_res(id) {
            Ok(Response::Root { root, .. }) => root,
            other => panic!("OpenRoot: {other:?}"),
        };
        let id = self.req(Request::Hash {
            root,
            rel: b"a.txt".to_vec(),
        });
        let token = match self.until_res(id) {
            Ok(Response::Token(t)) => t,
            other => panic!("Hash: {other:?}"),
        };
        (ws, root, token)
    }

    /// Opens a save of `a.txt` declaring `bytes` and sends the first `sent` of them, no End.
    fn begin_save(&mut self, root: u32, token: Token, bytes: &[u8], sent: usize) -> u32 {
        let id = self.req(Request::Write {
            root,
            rel: b"a.txt".to_vec(),
            expect: Expect::Token(token),
            save_id: [7; 16],
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
            new_mode: None,
        });
        for chunk in bytes[..sent].chunks(MAX_DATA) {
            self.send(ClientMsg::Data {
                stream: id,
                data: chunk.to_vec(),
            });
        }
        id
    }
}

fn temps(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .expect("ls")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.as_bytes().windows(8).any(|w| w == b".vr-tmp."))
        })
        .collect()
}

fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let until = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn hold_dir_lock(dir: &Path) -> OwnedFd {
    let fd = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("dir");
    rustix::fs::flock(&fd, FlockOperation::LockExclusive).expect("flock");
    fd
}

#[test]
fn drop_cut_before_end_leaves_no_temp_after_the_helper_exits() {
    // The race lost 2 runs out of 3 in R30; ten rounds make a pass meaningful.
    for _ in 0..10 {
        let mut h = Helper::start(Some("0"));
        let (ws, root, token) = h.workspace_file(b"original");
        let bytes = vec![b'n'; 300_000];
        h.begin_save(root, token, &bytes, 150_000);
        wait_until("the temp file", || temps(&ws).len() == 1);
        h.hang_up();
        assert_eq!(h.wait_exit(WAIT).code(), Some(0));
        assert_eq!(temps(&ws), Vec::<PathBuf>::new(), "temp left after exit");
        assert_eq!(fs::read(ws.join("a.txt")).expect("read"), b"original");
    }
}

#[test]
fn drop_shutdown_before_end_leaves_no_temp_after_the_helper_exits() {
    for _ in 0..5 {
        let mut h = Helper::start(None);
        let (ws, root, token) = h.workspace_file(b"original");
        let bytes = vec![b'n'; 300_000];
        h.begin_save(root, token, &bytes, 150_000);
        wait_until("the temp file", || temps(&ws).len() == 1);
        let id = h.req(Request::Shutdown);
        assert_eq!(h.until_res(id), Ok(Response::Ok));
        assert_eq!(h.wait_exit(WAIT).code(), Some(0));
        assert_eq!(temps(&ws), Vec::<PathBuf>::new(), "temp left after exit");
        assert_eq!(fs::read(ws.join("a.txt")).expect("read"), b"original");
    }
}

#[test]
fn drop_cut_after_end_completes_the_save_before_the_helper_exits() {
    let mut h = Helper::start(Some("0"));
    let (ws, root, token) = h.workspace_file(b"original");
    // The folder lock keeps the save running past the cut, as a slow disk would.
    let held = hold_dir_lock(&ws);
    let bytes = b"saved after the cut".to_vec();
    let id = h.begin_save(root, token, &bytes, bytes.len());
    h.send(ClientMsg::End { stream: id });
    h.hang_up();
    let unlock = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        drop(held);
    });
    assert_eq!(h.wait_exit(WAIT).code(), Some(0));
    unlock.join().expect("unlock");
    assert_eq!(fs::read(ws.join("a.txt")).expect("read"), bytes, "landed");
    assert_eq!(temps(&ws), Vec::<PathBuf>::new(), "temp left after exit");
}
