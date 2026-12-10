//! The drop timer on the real helper binary (D32, AC-R15, AC-R16, SEC-R20): on a drop the helper
//! stops reading the PTYs, waits the grace (shortened here with `VR_SERVER_GRACE_MS`), runs the
//! kill ladder on every session, recorded descendant and adopted orphan, and exits; `Shutdown`
//! does the same at once.
//!
//! Processes of a test are found by the marker each PTY gets in `LC_IDENTIFICATION`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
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
use vr_core::testutil::tie_to_test;
use vr_proto::limits::MAX_DATA;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{ClientMsg, Event, Expect, Program, Request, Response, ServerMsg, Token};

const WAIT: Duration = Duration::from_secs(60);

/// The fake program. Its long waits end with the test process (`@TEST_WAIT@`, see `tie_to_test`): a
/// test that fails or is killed before the helper's kill ladder ran leaves nothing behind, while
/// during the test `hold` still needs the ladder's SIGKILL.
///
/// `spew` writes with the shell's builtin `printf`, one process and every byte through write(2):
/// the tests watch its output by `wchar` (`/proc/<pid>/io`), and a `yes` may move its output with
/// calls that `wchar` does not count, which would make "output flows" and "output stopped" both
/// unprovable.
const FAKE_PROG: &str = r#"#!/bin/sh
case "$1" in
hold) trap '' HUP TERM; printf 'READY\n'; exec @TEST_WAIT@;;
escape) setsid @TEST_WAIT@ & (setsid @TEST_WAIT@ &); printf 'READY\n'; exec @TEST_WAIT@;;
spew) while :; do printf 'vr-spew vr-spew vr-spew vr-spew vr-spew vr-spew vr-spew vr-spew\n'; done;;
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
    /// Markers given to this helper's PTYs: `Drop` kills what still carries one.
    markers: Vec<String>,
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
        let prog = bin.join("fakeprog");
        fs::write(&prog, tie_to_test(FAKE_PROG)).expect("prog");
        fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).expect("chmod");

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
            markers: Vec::new(),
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

    /// Starts the fake program in `mode`; returns (stream, pid) once it printed `ready` (which the
    /// echo of the typed `exec` line never holds), so the shell before it has gone.
    fn prog(&mut self, mode: &str, marker: &str, ready: &str) -> (u32, u32) {
        if !self.markers.iter().any(|m| m == marker) {
            self.markers.push(marker.to_string());
        }
        let id = self.req(Request::PtyOpen {
            root: None,
            rel: Vec::new(),
            program: Program::Shell,
            env: vec![("LC_IDENTIFICATION".into(), marker.as_bytes().to_vec())],
            cols: 80,
            rows: 24,
            px: (0, 0),
        });
        // The marker is set again on the `exec`: a login profile may rewrite locale variables it
        // does not recognise, and the program must still carry the marker its shell got.
        // Markers and modes hold no shell-special characters.
        self.send(ClientMsg::Data {
            stream: id,
            data: format!("exec env LC_IDENTIFICATION={marker} fakeprog {mode}\n").into_bytes(),
        });
        let mut pid = 0;
        let mut out = String::new();
        loop {
            match self.recv() {
                ServerMsg::Evt {
                    stream,
                    evt: Event::PtyStarted { pid: p },
                } if stream == id => pid = p,
                ServerMsg::Data { stream, data } if stream == id => {
                    out.push_str(&String::from_utf8_lossy(&data));
                    if out.contains(ready) && pid != 0 {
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
        // A failed test must not leave the helper's children behind. They go first: a killed
        // helper runs no ladder, and some of them ignore SIGHUP/SIGTERM.
        for m in &self.markers {
            kill_marked(m);
        }
        drop(self.stdin.take());
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        for m in &self.markers {
            kill_marked(m);
        }
    }
}

/// SIGKILL to every live process whose environment holds `marker`.
fn kill_marked(marker: &str) {
    for pid in with_marker(marker) {
        if let Some(p) = rustix::process::Pid::from_raw(pid as i32) {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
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
    h.prog("hold", &m, "READY");
    h.prog("escape", &m, "READY");
    // Its first output, not its start: until the shell has run `exec`, its login profile may
    // still start short-lived commands that carry the marker.
    let (spew, spew_pid) = h.prog("spew", &m, "vr-spew");
    // The client keeps reading: the writer only stops when the helper stops reading.
    h.send(ClientMsg::Credit {
        stream: spew,
        bytes: u32::MAX,
    });
    wait_written_grows(spew_pid, WAIT);
    // hold, escape and its two escaped waits, spew: each a single process.
    wait_until("the five processes", || with_marker(&m).len() == 5);
    let mut alive = with_marker(&m);
    alive.sort_unstable();

    let t0 = Instant::now();
    h.hang_up();
    // Grace: nothing is killed before it ends. The helper sees the hang-up after `t0`, so a
    // snapshot taken before `t0 + GRACE` lies inside the grace however loaded the machine is.
    let mut during = with_marker(&m);
    let seen = t0.elapsed();
    during.sort_unstable();
    assert!(seen < GRACE, "snapshot only after the grace: {seen:?}");
    assert_eq!(during, alive, "children kept during the grace");
    // Stop reading: the PTY fills and the writer blocks, while it still lives.
    wait_written_stops(spew_pid, Duration::from_millis(400), WAIT);
    assert!(
        with_marker(&m).contains(&spew_pid),
        "the writer was ended before its output stopped being read"
    );

    let st = h.wait_exit(WAIT);
    let took = t0.elapsed();
    assert_eq!(st.code(), Some(0), "exit after a drop");
    assert!(took >= GRACE, "exited before the grace: {took:?}");
    // Grace + ladder (SIGKILL 5 s after it) + sweep: far inside the AC-R15 bound (60 + 10 s) even
    // with room for a loaded machine.
    assert!(took < GRACE + Duration::from_secs(20), "{took:?}");
    let left = with_marker(&m);
    assert!(left.is_empty(), "left after cleanup: {left:?}");
}

#[test]
fn drop_grace_ends_early_when_the_children_exit() {
    // A grace far longer than `brief` lives: an exit well before it ended is the early end.
    const GRACE: Duration = Duration::from_secs(60);
    let mut h = Helper::start(Some("60000"));
    let m = marker("early");
    h.prog("brief", &m, "READY");
    let t0 = Instant::now();
    h.hang_up();
    let st = h.wait_exit(GRACE / 2);
    assert_eq!(st.code(), Some(0));
    assert!(t0.elapsed() < GRACE / 2, "{:?}", t0.elapsed());
    assert!(with_marker(&m).is_empty());
}

#[test]
fn drop_shutdown_cleans_up_at_once_inside_the_client_deadline() {
    // Full 60 s grace: Shutdown must not wait for it.
    let mut h = Helper::start(None);
    let m = marker("shutdown");
    h.prog("hold", &m, "READY");
    h.prog("escape", &m, "READY");
    // hold, escape and its two escaped waits.
    wait_until("the four processes", || with_marker(&m).len() == 4);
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

// --- fakes never outlive their test ------------------------------------------------------------
//
// `hold` ignores SIGHUP/SIGTERM, so only SIGKILL ends it. A test that fails unwinds through
// `Helper::drop`, which kills what carries the test's markers; a test process that is killed
// outright runs no Drop, and then the fakes' waits end with it (`tie_to_test`).

/// Set for the child test process that `drop_fakes_end_when_their_test_process_is_killed`
/// starts and kills.
const INNER: &str = "VR_DROP_TEST_INNER";

#[test]
fn drop_helper_drop_kills_children_that_ignore_the_ladder() {
    let m = marker("guard");
    {
        let mut h = Helper::start(None);
        h.prog("hold", &m, "READY");
        h.prog("escape", &m, "READY");
        wait_until("the four processes", || with_marker(&m).len() == 4);
        // Dropped here as on a panic: no Shutdown, no ladder, the test process still alive.
    }
    wait_until("the children killed", || with_marker(&m).is_empty());
}

/// The child test of `drop_fakes_end_when_their_test_process_is_killed`: starts the fakes, says
/// so with the helper's pid and its temp folder, then waits to be killed.
#[test]
#[ignore = "run and killed by drop_fakes_end_when_their_test_process_is_killed"]
fn drop_fakes_inner_killed_mid_test() {
    if std::env::var_os(INNER).is_none() {
        return;
    }
    // A grace longer than the parent test waits: the helper's ladder cannot be what ends them.
    let mut h = Helper::start(Some("30000"));
    let m = marker("killed");
    h.prog("hold", &m, "READY");
    h.prog("escape", &m, "READY");
    wait_until("the four processes", || with_marker(&m).len() == 4);
    let server = h.child.as_ref().expect("helper").id();
    let mut out = std::io::stdout();
    let tmp = h.tmp.path().display().to_string();
    // With --nocapture the harness has just printed "test <name> ... " without a newline; the
    // parent matches the line's start, so the marker begins a line of its own.
    writeln!(out, "\nVR-INNER-READY {server} {tmp}").expect("ready line");
    out.flush().expect("flush");
    thread::sleep(WAIT);
}

/// Kills what the killed child test may still have running if this test fails part-way, and
/// removes the temp folder its killed `Helper` never removed.
struct Inner {
    child: Child,
    marker: String,
    server: Option<u32>,
    tmp: Option<PathBuf>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        kill_marked(&self.marker);
        if let Some(pid) = self.server {
            let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if cmdline.windows(9).any(|w| w == b"vr-server")
                && let Some(p) = rustix::process::Pid::from_raw(pid as i32)
            {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
        }
        // Only a folder of this test run: the line it came from is the child's output.
        if let Some(dir) = self.tmp.as_ref()
            && dir.starts_with(env!("CARGO_TARGET_TMPDIR"))
        {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn drop_fakes_end_when_their_test_process_is_killed() {
    let child = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "drop_fakes_inner_killed_mid_test",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(INNER, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("child test");
    let mut inner = Inner {
        marker: format!("vrdrop-{}-killed", child.id()),
        child,
        server: None,
        tmp: None,
    };
    let out = inner.child.stdout.take().expect("stdout");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(rest) = line.strip_prefix("VR-INNER-READY ") {
                let (pid, tmp) = rest.split_once(' ').unwrap_or((rest, ""));
                let _ = tx.send(pid.parse::<u32>().ok().map(|p| (p, PathBuf::from(tmp))));
                return;
            }
        }
        let _ = tx.send(None);
    });
    match rx.recv_timeout(WAIT) {
        Ok(Some((pid, tmp))) => {
            inner.server = Some(pid);
            inner.tmp = Some(tmp);
        }
        other => panic!("the child test never got ready: {other:?}"),
    }
    let fakes = with_marker(&inner.marker);
    assert_eq!(fakes.len(), 4, "hold, escape and its two waits: {fakes:?}");

    // Ended the way a timeout or the OOM killer ends a test: no unwinding, no Drop.
    let _ = inner.child.kill();
    let _ = inner.child.wait();
    let t0 = Instant::now();
    let limit = Duration::from_secs(20);
    loop {
        let left = with_marker(&inner.marker);
        if left.is_empty() {
            break;
        }
        assert!(
            t0.elapsed() < limit,
            "fakes outlived their test by {limit:?}: {left:?}"
        );
        thread::sleep(Duration::from_millis(50));
    }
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
