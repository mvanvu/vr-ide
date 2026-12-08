//! Server PTYs on the real helper binary (AC-R9, AC-R10, SEC-R18, SEC-R19, SEC-R20, SEC-R29).
//!
//! Every test starts its own `vr-server --stdio` with a controlled environment (`HOME` and `PATH`
//! in a temp dir, a fake `claude` agent). Processes of a test are found by a marker the PTY gets
//! through the allowed `LC_IDENTIFICATION` variable, so tests running side by side never look at
//! each other's processes, and each test checks that none of its processes is left.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use vr_core::testutil::tie_to_test;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{
    AgentTool, ClientMsg, Event, Program, PtySig, Request, Response, RpcError, ServerMsg,
};

const WAIT: Duration = Duration::from_secs(10);

/// The fake agent: what it does is chosen by its first argument. Its long waits end with the test
/// process (`@TEST_WAIT@`, see `tie_to_test`): a test that fails or is killed before the helper's
/// kill ladder ran leaves nothing behind, while during the test `hold` still needs the SIGKILL.
const FAKE_AGENT: &str = r#"#!/bin/sh
case "$1" in
args) shift; printf 'ARGS'; for a in "$@"; do printf '[%s]' "$a"; done; printf '\n'; exit 0;;
env) printf 'ENV-START\n'; env; printf 'ENV-END\n'; exit 0;;
fds) exec /bin/sh -c 'printf "FDS-START\n"; ls -l /proc/$$/fd; printf "FDS-END\n"';;
hold) trap '' HUP TERM; printf 'READY\n'; exec @TEST_WAIT@;;
escape) setsid @TEST_WAIT@ & (setsid @TEST_WAIT@ &); printf 'READY\n'; exec @TEST_WAIT@;;
flood) head -c 600000 /dev/zero | tr '\0' x; printf '\nDONE\n'; exec @TEST_WAIT@;;
noread) printf 'READY\n'; exec @TEST_WAIT@;;
slowcat) stty raw -echo; printf 'READY\n'; sleep 1; exec cat;;
drain) stty -echo; printf 'READY\n'; exec wc -c;;
code) exit "$2";;
orphan) (sleep 0.2 &); printf 'READY\n'; exec @TEST_WAIT@;;
recorded) sh -c 'setsid @TEST_WAIT@ & sleep 3' & printf 'READY\n'; exec @TEST_WAIT@;;
limits) : > "$LC_VRPROBE/umask-probe"; printf 'U[%s] C[%s] H[%s]\n' "$(umask)" "$(ulimit -c)" "$(ulimit -Hc)"; exit 0;;
esac
"#;

fn nonce() -> Nonce {
    Nonce::from_bytes(*b"0123456789abcdef")
}

type Incoming = Result<Option<ServerMsg>, vr_proto::ProtoError>;

/// A temp layout: `<tmp>/inst/0.0.0-test/vr-server` (the install dir must be 0700, as the
/// bootstrap makes it), `<tmp>/home`, `<tmp>/bin/claude`.
struct Place {
    tmp: tempfile::TempDir,
    exe: PathBuf,
}

impl Place {
    fn new() -> Place {
        let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tempdir");
        let inst = tmp.path().join("inst");
        let ver = inst.join("0.0.0-test");
        fs::create_dir_all(&ver).expect("mkdir");
        for d in [&inst, &ver] {
            fs::set_permissions(d, fs::Permissions::from_mode(0o700)).expect("chmod");
        }
        let exe = ver.join("vr-server");
        if fs::hard_link(env!("CARGO_BIN_EXE_vr-server"), &exe).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_vr-server"), &exe).expect("copy helper");
        }
        fs::create_dir(tmp.path().join("home")).expect("home");
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).expect("bin");
        write_exec(&bin.join("claude"), &tie_to_test(FAKE_AGENT));
        Place { tmp, exe }
    }

    fn bin(&self) -> PathBuf {
        self.tmp.path().join("bin")
    }
}

fn write_exec(p: &Path, text: &str) {
    fs::write(p, text).expect("write");
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).expect("chmod");
}

struct Helper {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Receiver<Incoming>,
    backlog: Vec<ServerMsg>,
    next: u32,
    welcome: Response,
    /// Markers given to this helper's PTYs: `Drop` kills what still carries one.
    markers: Vec<String>,
}

impl Helper {
    /// Starts the helper with `PATH` = `path`, `HOME` in the temp dir, cwd `cwd`, plus `extra`.
    fn start(place: &Place, path: &str, cwd: &Path, extra: &[(&str, &str)]) -> Helper {
        Helper::start_with(place, path, cwd, extra, None)
    }

    /// `start`, with the helper's starting umask set to `umask`.
    fn start_with(
        place: &Place,
        path: &str,
        cwd: &Path,
        extra: &[(&str, &str)],
        umask: Option<u32>,
    ) -> Helper {
        let mut cmd = Command::new(&place.exe);
        if let Some(m) = umask {
            // SAFETY: umask(2) is async-signal-safe and allocates nothing.
            unsafe {
                cmd.pre_exec(move || {
                    rustix::process::umask(rustix::fs::Mode::from_raw_mode(m));
                    Ok(())
                });
            }
        }
        cmd.arg("--stdio")
            .env_clear()
            .env("PATH", path)
            .env("HOME", place.tmp.path().join("home"))
            .env("LANG", "C")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in extra {
            cmd.env(k, v);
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
            child: Some(child),
            stdin: Some(stdin),
            rx,
            backlog: Vec::new(),
            next: 1,
            welcome: Response::Ok,
            markers: Vec::new(),
        };
        let id = h.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "pty-test".into(),
        });
        h.welcome = h.res(id, WAIT).expect("welcome");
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

    fn next_msg(&mut self, until: Instant) -> Option<ServerMsg> {
        let left = until.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(left) {
            Ok(Ok(Some(m))) => Some(m),
            Ok(other) => panic!("connection ended: {other:?}"),
            Err(_) => None,
        }
    }

    /// The answer of `stream`; Data and events of other streams are kept for later.
    fn res(&mut self, stream: u32, wait: Duration) -> Result<Response, RpcError> {
        if let Some(i) = self
            .backlog
            .iter()
            .position(|m| matches!(m, ServerMsg::Res { stream: s, .. } if *s == stream))
            && let ServerMsg::Res { res, .. } = self.backlog.remove(i)
        {
            return res;
        }
        let until = Instant::now() + wait;
        loop {
            match self.next_msg(until) {
                Some(ServerMsg::Res { stream: s, res }) if s == stream => return res,
                Some(m) => self.backlog.push(m),
                None => panic!("no answer on stream {stream}; backlog {:?}", self.backlog),
            }
        }
    }

    /// PTY output of `stream` until it holds `needle`; returns all output read.
    fn output_until(&mut self, stream: u32, needle: &str, wait: Duration) -> String {
        let mut out = String::new();
        let until = Instant::now() + wait;
        loop {
            match self.next_msg(until) {
                Some(ServerMsg::Data { stream: s, data }) if s == stream => {
                    out.push_str(&String::from_utf8_lossy(&data));
                    if out.contains(needle) {
                        return out;
                    }
                }
                Some(m) => self.backlog.push(m),
                None => panic!("{needle:?} not seen on {stream}; output so far: {out:?}"),
            }
        }
    }

    /// The next event of `stream` (other messages are kept).
    fn event(&mut self, stream: u32, wait: Duration) -> Event {
        let until = Instant::now() + wait;
        loop {
            match self.next_msg(until) {
                Some(ServerMsg::Evt { stream: s, evt }) if s == stream => return evt,
                Some(m) => self.backlog.push(m),
                None => panic!("no event on {stream}"),
            }
        }
    }

    fn open(&mut self, program: Program, env: &[(&str, &str)]) -> (u32, u32) {
        for (k, v) in env {
            if *k == "LC_IDENTIFICATION" && !self.markers.iter().any(|m| m == v) {
                self.markers.push((*v).to_string());
            }
        }
        let id = self.req(Request::PtyOpen {
            root: None,
            rel: Vec::new(),
            program,
            env: env
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.as_bytes().to_vec()))
                .collect(),
            cols: 80,
            rows: 24,
            px: (0, 0),
        });
        match self.event(id, WAIT) {
            Event::PtyStarted { pid } => (id, pid),
            other => panic!("expected PtyStarted, got {other:?}"),
        }
    }

    fn agent(&mut self, args: &[&str], marker: &str) -> (u32, u32) {
        self.open(
            Program::Agent {
                tool: AgentTool::Claude,
                args: args.iter().map(|a| a.as_bytes().to_vec()).collect(),
            },
            &[("LC_IDENTIFICATION", marker)],
        )
    }

    fn type_in(&mut self, stream: u32, text: &str) {
        self.send(ClientMsg::Data {
            stream,
            data: text.as_bytes().to_vec(),
        });
    }

    /// Shutdown, then wait for the helper to exit; returns how long the answer took.
    fn shutdown(mut self) -> Duration {
        let t = Instant::now();
        let id = self.req(Request::Shutdown);
        assert_eq!(self.res(id, Duration::from_secs(10)), Ok(Response::Ok));
        let took = t.elapsed();
        self.wait_exit();
        took
    }

    fn wait_exit(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let until = Instant::now() + WAIT;
        loop {
            if let Ok(Some(st)) = child.try_wait() {
                assert_eq!(st.code(), Some(0), "helper exit");
                return;
            }
            if Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                panic!("helper did not exit");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // A failed test must not leave a helper (and its children) behind. Its children go first:
        // a killed helper runs no ladder, and some of them ignore SIGHUP/SIGTERM.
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

fn marker(name: &str) -> String {
    format!("vrtest-{}-{name}", std::process::id())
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

fn wait_none(marker: &str, wait: Duration) {
    let until = Instant::now() + wait;
    loop {
        let left = with_marker(marker);
        if left.is_empty() {
            return;
        }
        assert!(Instant::now() < until, "processes left: {left:?}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn path_with_bin(place: &Place) -> String {
    format!("{}:/usr/bin:/bin", place.bin().display())
}

#[test]
fn pty_login_shell_runs_in_home_and_reports_the_exit_code() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let home = match &h.welcome {
        Response::Welcome { home, .. } => String::from_utf8(home.clone()).expect("utf8"),
        other => panic!("{other:?}"),
    };
    let m = marker("shell");
    let (id, _pid) = h.open(Program::Shell, &[("LC_IDENTIFICATION", m.as_str())]);
    // The command echo shows the expressions; only the shell's answers show the sums. One wait
    // for the last answer: both answers may come in the same frame.
    h.type_in(
        id,
        "case $0 in -*) echo LOG$((40+2))IN;; esac; echo \"P[$(pwd)]E$((1+1))\"; exit 7\r",
    );
    let out = h.output_until(id, "]E2", WAIT);
    assert!(out.contains("LOG42IN"), "login shell: {out:?}");
    assert!(
        out.contains(&format!("P[{home}]E2")),
        "cwd is home: {out:?}"
    );
    assert_eq!(
        h.res(id, WAIT),
        Ok(Response::PtyExit {
            code: Some(7),
            signal: None
        })
    );
    wait_none(&m, WAIT);
    // A PTY in a root that was never opened is refused.
    let r = h.req(Request::PtyOpen {
        root: Some(0),
        rel: Vec::new(),
        program: Program::Shell,
        env: Vec::new(),
        cols: 80,
        rows: 24,
        px: (0, 0),
    });
    assert_eq!(
        h.res(r, WAIT),
        Err(RpcError::BadRequest("unknown root".into()))
    );
    h.shutdown();
}

#[test]
fn pty_resize_reaches_the_child_and_foreground_changes_are_events() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("resize");
    let (id, pid) = h.open(Program::Shell, &[("LC_IDENTIFICATION", m.as_str())]);
    let r = h.req(Request::PtyResize {
        pty: id,
        cols: 123,
        rows: 45,
        px: (1230, 900),
    });
    assert_eq!(h.res(r, WAIT), Ok(Response::Ok));
    h.type_in(id, "stty size\r");
    h.output_until(id, "45 123", WAIT);
    h.type_in(id, "sleep 1\r");
    // `stty` may still have been seen in front; then `sleep` holds the terminal, then the shell.
    let mut others = 0;
    loop {
        match h.event(id, WAIT) {
            Event::PtyFg { shell: true, pgid } => {
                assert_eq!(pgid, pid);
                break;
            }
            Event::PtyFg { shell: false, pgid } => {
                assert_ne!(pgid, pid);
                others += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(others >= 1, "the foreground job was reported");
    for req in [
        Request::PtyResize {
            pty: 999,
            cols: 1,
            rows: 1,
            px: (0, 0),
        },
        Request::PtySignal {
            pty: 999,
            sig: PtySig::Hup,
        },
    ] {
        let r = h.req(req);
        assert_eq!(h.res(r, WAIT), Err(RpcError::NotFound));
    }
    // Hup ends an interactive shell.
    let r = h.req(Request::PtySignal {
        pty: id,
        sig: PtySig::Hup,
    });
    assert_eq!(h.res(r, WAIT), Ok(Response::Ok));
    match h.res(id, WAIT) {
        Ok(Response::PtyExit { .. }) => {}
        other => panic!("{other:?}"),
    }
    wait_none(&m, WAIT);
    h.shutdown();
}

#[test]
fn pty_agent_gets_argv_only_allowed_env_and_no_helper_descriptor() {
    let place = Place::new();
    let mut h = Helper::start(
        &place,
        &format!(".:{}:/usr/bin::/bin", place.bin().display()),
        place.tmp.path(),
        &[
            ("VR_SERVER_GRACE_MS", "60000"),
            ("SERVER_OWN", "kept"),
            ("TERM", "screen"),
        ],
    );
    // argv: no shell between the client and the program.
    let (id, _) = h.agent(&["args", "a b", "x; id", "$(id)", "`id`"], &marker("args"));
    h.output_until(id, "ARGS[a b][x; id][$(id)][`id`]", WAIT);
    assert_eq!(
        h.res(id, WAIT),
        Ok(Response::PtyExit {
            code: Some(0),
            signal: None
        })
    );

    let client_env = [
        ("COLORTERM", "truecolor"),
        ("LANG", "C.UTF-8"),
        ("LC_TIME", "C"),
        ("TERM", "dumb"),
        ("CLAUDE_CONFIG_DIR", "/local/claude"),
        ("CODEX_HOME", "/local/codex"),
        ("BROWSER", "firefox"),
        ("SSH_AUTH_SOCK", "/local/agent.sock"),
        ("ANTHROPIC_API_KEY", "sk-local"),
        ("GITHUB_TOKEN", "gh-local"),
        ("VR_IDE_STATE_DIR", "/local/state"),
        ("PATH", "/local/bin"),
        ("LD_PRELOAD", "/local/x.so"),
    ];
    let id = h.req(Request::PtyOpen {
        root: None,
        rel: Vec::new(),
        program: Program::Agent {
            tool: AgentTool::Claude,
            args: vec![b"env".to_vec()],
        },
        env: client_env
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.as_bytes().to_vec()))
            .collect(),
        cols: 80,
        rows: 24,
        px: (0, 0),
    });
    let out = h.output_until(id, "ENV-END", WAIT);
    let vars: Vec<(String, String)> = out
        .split("ENV-START")
        .nth(1)
        .expect("env start")
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let get = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("TERM"), Some("xterm-256color"));
    assert_eq!(get("COLORTERM"), Some("truecolor"));
    assert_eq!(get("LANG"), Some("C.UTF-8"));
    assert_eq!(get("LC_TIME"), Some("C"));
    assert_eq!(
        get("SERVER_OWN"),
        Some("kept"),
        "the helper's own environment"
    );
    assert_eq!(
        get("PATH"),
        Some(format!("{}:/usr/bin:/bin", place.bin().display()).as_str()),
        "relative PATH entries dropped for agents"
    );
    for (name, value) in client_env.iter().skip(4) {
        assert!(
            vars.iter()
                .all(|(k, v)| k != name || *name == "PATH" && v != value),
            "{name} reached the agent: {out:?}"
        );
        assert!(!out.contains(value), "{value} reached the agent");
    }
    assert_eq!(get("VR_SERVER_GRACE_MS"), None, "helper-private variable");
    let _ = h.res(id, WAIT);

    // Only the PTY as stdio; nothing else of the helper (its fd 0/1 are the transport).
    let (id, _) = h.agent(&["fds"], &marker("fds"));
    let out = h.output_until(id, "FDS-END", WAIT);
    let fds: Vec<String> = out
        .split("FDS-START")
        .nth(1)
        .expect("start")
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').split_once(" -> "))
        .map(|(left, target)| {
            let fd = left.rsplit(' ').next().unwrap_or_default();
            format!("fd{fd}={target}")
        })
        .collect();
    let pts: Vec<&String> = fds.iter().filter(|l| l.contains("=/dev/pts/")).collect();
    assert_eq!(fds.len(), 3, "exactly stdio: {fds:?}");
    assert_eq!(pts.len(), 3, "stdio is the PTY: {fds:?}");
    for (i, l) in fds.iter().enumerate() {
        assert!(l.starts_with(&format!("fd{i}=")), "{fds:?}");
    }
    let _ = h.res(id, WAIT);
    h.shutdown();
}

#[test]
fn pty_agents_and_which_use_absolute_path_entries_only() {
    let place = Place::new();
    // The workspace holds its own `claude` and `codex`; PATH starts with `.` and has an empty
    // entry, both of which mean the current folder.
    let ws = place.tmp.path().join("ws");
    fs::create_dir(&ws).expect("ws");
    write_exec(
        &ws.join("claude"),
        "#!/bin/sh\necho WORKSPACE-CLAUDE\nsleep 5\n",
    );
    write_exec(&ws.join("codex"), "#!/bin/sh\necho WORKSPACE-CODEX\n");
    // Only `sh` is reachable through an absolute entry: a host that keeps a real `claude` or
    // `codex` in /usr/bin would otherwise be started by the first loop.
    let shbin = place.tmp.path().join("shbin");
    fs::create_dir(&shbin).expect("shbin");
    std::os::unix::fs::symlink("/bin/sh", shbin.join("sh")).expect("sh link");
    let mut h = Helper::start(&place, &format!(".::{}", shbin.display()), &ws, &[]);
    for tool in [AgentTool::Claude, AgentTool::Codex] {
        let id = h.req(Request::PtyOpen {
            root: None,
            rel: Vec::new(),
            program: Program::Agent {
                tool,
                args: Vec::new(),
            },
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px: (0, 0),
        });
        assert_eq!(h.res(id, WAIT), Err(RpcError::NoTool), "{tool:?}");
    }
    let id = h.req(Request::Which {
        names: vec!["claude".into(), "codex".into(), "sh".into()],
    });
    match h.res(id, WAIT) {
        Ok(Response::Found(f)) => {
            assert_eq!(f[0], None);
            assert_eq!(f[1], None);
            let sh = f[2].clone().expect("sh found");
            assert_eq!(sh, shbin.join("sh").as_os_str().as_encoded_bytes());
        }
        other => panic!("{other:?}"),
    }
    h.shutdown();

    let mut h = Helper::start(&place, &place.bin().display().to_string(), &ws, &[]);
    let id = h.req(Request::Which {
        names: vec!["claude".into(), "codex".into()],
    });
    let want = place.bin().join("claude");
    assert_eq!(
        h.res(id, WAIT),
        Ok(Response::Found(vec![
            Some(want.as_os_str().as_encoded_bytes().to_vec()),
            None
        ]))
    );
    h.shutdown();
}

#[test]
fn pty_output_waits_for_credit() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("credit");
    let (id, _) = h.agent(&["flood"], &m);
    // Without Credit the server stops at the initial 256 KiB.
    let mut got = 0usize;
    let mut quiet_since = Instant::now();
    let until = Instant::now() + WAIT;
    while quiet_since.elapsed() < Duration::from_millis(800) {
        assert!(Instant::now() < until, "output never paused");
        match h.next_msg(Instant::now() + Duration::from_millis(100)) {
            Some(ServerMsg::Data { stream, data }) if stream == id => {
                got += data.len();
                quiet_since = Instant::now();
            }
            Some(m) => h.backlog.push(m),
            None => {}
        }
    }
    assert!(got > 0, "some output before credit");
    assert!(
        got as u64 <= vr_server::pty::INITIAL_CREDIT,
        "{got} bytes sent beyond the initial credit"
    );
    h.send(ClientMsg::Credit {
        stream: id,
        bytes: 4 << 20,
    });
    h.output_until(id, "DONE", WAIT);
    h.shutdown();
    wait_none(&m, WAIT);
}

#[test]
fn pty_cancel_runs_the_ladder_on_the_whole_session() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("ladder");
    // Ignores SIGHUP and SIGTERM (its wait inherits that).
    let (id, _) = h.agent(&["hold"], &m);
    h.output_until(id, "READY", WAIT);
    assert!(!with_marker(&m).is_empty());
    let t = Instant::now();
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    wait_none(&m, Duration::from_secs(9));
    let took = t.elapsed();
    assert!(
        took >= Duration::from_secs(4),
        "SIGKILL came before the ladder's SIGHUP/SIGTERM waits: {took:?}"
    );
    // The connection is still usable afterwards.
    h.send(ClientMsg::Ping(3));
    let until = Instant::now() + WAIT;
    loop {
        match h.next_msg(until) {
            Some(ServerMsg::Pong(3)) => break,
            Some(_) => {}
            None => panic!("no pong"),
        }
    }
    h.shutdown();
}

#[test]
fn pty_kill_signal_ends_the_session_and_shutdown_sweeps_escaped_orphans() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("escape");
    // The first escaped wait leaves the session under a live parent; the second (`( … &)`)
    // leaves it and is orphaned at once (re-parented to the helper, a child subreaper).
    let (id, _) = h.agent(&["escape"], &m);
    h.output_until(id, "READY", WAIT);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(with_marker(&m).len(), 3, "agent + two escaped waits");
    let r = h.req(Request::PtySignal {
        pty: id,
        sig: PtySig::Kill,
    });
    assert_eq!(h.res(r, WAIT), Ok(Response::Ok));
    assert_eq!(
        h.res(id, WAIT),
        Ok(Response::PtyExit {
            code: None,
            signal: Some(9)
        })
    );
    let took = h.shutdown();
    assert!(took < Duration::from_secs(7), "shutdown took {took:?}");
    wait_none(&m, Duration::from_secs(2));
}

#[test]
fn pty_seventeenth_is_busy_and_shutdown_ends_every_session_in_time() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("cap");
    let mut ids = Vec::new();
    for _ in 0..vr_server::limits::MAX_PTYS {
        let (id, _) = h.agent(&["noread"], &m);
        ids.push(id);
    }
    let over = h.req(Request::PtyOpen {
        root: None,
        rel: Vec::new(),
        program: Program::Shell,
        env: Vec::new(),
        cols: 80,
        rows: 24,
        px: (0, 0),
    });
    match h.res(over, WAIT) {
        Err(RpcError::Busy(_)) => {}
        other => panic!("17th PTY: {other:?}"),
    }
    // Closing one frees its slot.
    let r = h.req(Request::PtySignal {
        pty: ids[0],
        sig: PtySig::Kill,
    });
    assert_eq!(h.res(r, WAIT), Ok(Response::Ok));
    let _ = h.res(ids[0], WAIT);
    let (_again, _) = h.agent(&["hold"], &m);
    let took = h.shutdown();
    // One child ignores SIGHUP and SIGTERM: the ladder reaches SIGKILL at 5 s, well inside the
    // client's 10 s Shutdown deadline.
    assert!(took < Duration::from_secs(7), "shutdown took {took:?}");
    wait_none(&m, Duration::from_secs(2));
}

/// A paste of just under the 256 KiB the client allows in one paste, in 1 KiB lines.
const PASTE: usize = 255 * 1024;
const INPUT_CREDIT: usize = vr_proto::limits::INITIAL_PTY_INPUT_CREDIT as usize;

struct Paced {
    sent: usize,
    granted: usize,
}

impl Paced {
    fn credit(&self) -> usize {
        INPUT_CREDIT + self.granted - self.sent
    }
}

impl Helper {
    /// The next `InputCredit` of `stream` within `wait` (other messages are kept). An answer on
    /// `stream` instead is a failure: the helper ended the program.
    fn grant(&mut self, stream: u32, wait: Duration) -> Option<usize> {
        if let Some(i) = self
            .backlog
            .iter()
            .position(|m| matches!(m, ServerMsg::InputCredit { stream: s, .. } if *s == stream))
            && let ServerMsg::InputCredit { bytes, .. } = self.backlog.remove(i)
        {
            return Some(bytes as usize);
        }
        let until = Instant::now() + wait;
        loop {
            match self.next_msg(until) {
                Some(ServerMsg::InputCredit { stream: s, bytes }) if s == stream => {
                    return Some(bytes as usize);
                }
                Some(ServerMsg::Res { stream: s, res }) if s == stream => {
                    panic!("the stream was answered while input waited: {res:?}")
                }
                Some(m) => self.backlog.push(m),
                None => return None,
            }
        }
    }

    /// Sends `pastes` pastes of [`PASTE`] bytes as a conforming client does: Data frames of at
    /// most 64 KiB, never past the input credit (the starting credit plus every grant). With no
    /// credit left it waits up to `patience` for a grant, and stops when none comes.
    fn paced_pastes(&mut self, stream: u32, pastes: usize, patience: Duration) -> Paced {
        let blob = ("y".repeat(1023) + "\n").repeat(PASTE / 1024);
        let total = pastes * PASTE;
        let mut p = Paced {
            sent: 0,
            granted: 0,
        };
        while p.sent < total {
            if p.credit() == 0 {
                match self.grant(stream, patience) {
                    Some(n) => p.granted += n,
                    None => break,
                }
                continue;
            }
            let off = p.sent % PASTE;
            let n = p.credit().min(65_536).min(PASTE - off);
            self.send(ClientMsg::Data {
                stream,
                data: blob.as_bytes()[off..off + n].to_vec(),
            });
            p.sent += n;
        }
        p
    }

    /// Waits for the answer to a heartbeat: the connection is up and its loop runs.
    fn ping(&mut self, v: u64) {
        self.send(ClientMsg::Ping(v));
        let until = Instant::now() + WAIT;
        loop {
            match self.next_msg(until) {
                Some(ServerMsg::Pong(p)) if p == v => return,
                Some(m) => self.backlog.push(m),
                None => panic!("no pong {v}"),
            }
        }
    }
}

#[test]
fn pty_repeated_large_pastes_into_a_program_that_reads_nothing_wait_and_it_lives() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("noread-pastes");
    let (id, _) = h.agent(&["noread"], &m);
    h.output_until(id, "READY", WAIT);
    // Five pastes just under the client's paste cap: the PTY takes a little, the rest waits on
    // the client side for credit that does not come.
    let p = h.paced_pastes(id, 5, Duration::from_secs(1));
    assert!(
        p.sent < 5 * PASTE,
        "a program that reads nothing took {} bytes",
        p.sent
    );
    assert!(p.sent >= INPUT_CREDIT, "the starting credit was not usable");
    assert!(
        p.granted < INPUT_CREDIT,
        "{} bytes granted for a program that reads nothing",
        p.granted
    );
    // Nothing ends: no answer on the stream, the program runs, the connection answers.
    let until = Instant::now() + Duration::from_secs(1);
    while let Some(msg) = h.next_msg(until) {
        assert!(
            !matches!(msg, ServerMsg::Res { stream, .. } if stream == id),
            "the program was ended: {msg:?}"
        );
        h.backlog.push(msg);
    }
    assert!(!with_marker(&m).is_empty(), "the program was ended");
    h.ping(9);
    // Closing the tab still ends it at once.
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    wait_none(&m, Duration::from_secs(8));
    h.shutdown();
}

/// Threads of the helper process.
fn threads_of(pid: u32) -> usize {
    fs::read_dir(format!("/proc/{pid}/task"))
        .map(|d| d.count())
        .unwrap_or(0)
}

#[test]
fn pty_closing_a_tab_whose_input_waits_ends_every_thread_of_that_pty() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let helper = h.child.as_ref().expect("helper").id();
    h.ping(1);
    let base = threads_of(helper);
    let m = marker("noread-close");
    let (id, _) = h.agent(&["noread"], &m);
    h.output_until(id, "READY", WAIT);
    // The helper's PTY writer is now blocked on a full PTY.
    let p = h.paced_pastes(id, 5, Duration::from_secs(1));
    assert!(p.sent < 5 * PASTE, "the program took every paste");
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    wait_none(&m, Duration::from_secs(8));
    // The writer, the reader, the waiter and the stream's own thread all end with the tab, so
    // no thread keeps the PTY master open until the helper exits.
    let until = Instant::now() + Duration::from_secs(5);
    while threads_of(helper) > base {
        assert!(
            Instant::now() < until,
            "threads {base} -> {} after the tab closed",
            threads_of(helper)
        );
        thread::sleep(Duration::from_millis(50));
    }
    h.ping(2);
    h.shutdown();
}

#[test]
fn pty_input_credit_comes_back_as_the_program_reads_it() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("drain");
    let (id, _) = h.agent(&["drain"], &m);
    h.output_until(id, "READY", WAIT);
    let t = Instant::now();
    let mut p = h.paced_pastes(id, 4, WAIT);
    assert_eq!(p.sent, 4 * PASTE, "input stalled: {} granted", p.granted);
    while p.credit() == 0 {
        p.granted += h.grant(id, WAIT).expect("a grant for read input");
    }
    h.type_in(id, "\x04");
    h.output_until(id, &(4 * PASTE).to_string(), WAIT);
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "1 MiB took {:?}",
        t.elapsed()
    );
    // Grants never exceed what was sent.
    assert!(p.granted <= p.sent, "{} granted for {}", p.granted, p.sent);
    h.shutdown();
    wait_none(&m, WAIT);
}

/// A client that ignores the input credit cannot make the helper hold more than the credit.
#[test]
fn pty_input_past_the_credit_ends_the_stream_busy_and_closes_the_session() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("overflow");
    let (id, _) = h.agent(&["noread"], &m);
    h.output_until(id, "READY", WAIT);
    let chunk = vec![b'x'; 65_536];
    for _ in 0..40 {
        h.send(ClientMsg::Data {
            stream: id,
            data: chunk.clone(),
        });
    }
    match h.res(id, WAIT) {
        Err(RpcError::Busy(msg)) => assert!(msg.contains("input"), "{msg}"),
        other => panic!("{other:?}"),
    }
    wait_none(&m, Duration::from_secs(8));
    h.shutdown();
}

/// The input credit counts bytes, so a client may split them into as many frames as it likes.
#[test]
fn pty_a_burst_of_tiny_input_frames_within_the_credit_reaches_a_slow_reader_in_order() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let m = marker("tiny-frames");
    let (id, _) = h.agent(&["slowcat"], &m);
    h.output_until(id, "READY", WAIT);
    // One write holding every frame: the helper decodes them as fast as it can, while the
    // program does not read for a second.
    let sent: Vec<u8> = (0..4096u32).map(|i| b'a' + (i % 26) as u8).collect();
    let mut burst = Vec::new();
    for b in &sent {
        ClientMsg::Data {
            stream: id,
            data: vec![*b],
        }
        .encode(&mut burst)
        .expect("encode");
    }
    if let Some(w) = h.stdin.as_mut() {
        w.write_all(&burst).expect("burst");
    }
    let mut out = Vec::new();
    let until = Instant::now() + WAIT;
    while out.len() < sent.len() {
        match h.next_msg(until) {
            Some(ServerMsg::Data { stream, data }) if stream == id => out.extend(data),
            Some(ServerMsg::Res { stream, res }) if stream == id => {
                panic!("the program was ended after {} bytes: {res:?}", out.len())
            }
            Some(msg) => h.backlog.push(msg),
            None => panic!("{} of {} bytes came back", out.len(), sent.len()),
        }
    }
    assert!(out == sent, "bytes changed or out of order");
    h.ping(1);
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    wait_none(&m, Duration::from_secs(8));
    h.shutdown();
}

/// (pid, state, ppid) of `/proc/<pid>/stat`.
fn stat_of(pid: u32) -> Option<(u8, u32)> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = s.rsplit_once(')')?;
    let mut f = rest.split_ascii_whitespace();
    let state = *f.next()?.as_bytes().first()?;
    let ppid = f.next()?.parse().ok()?;
    Some((state, ppid))
}

/// Zombie children of `parent`.
fn zombies_of(parent: u32) -> Vec<u32> {
    fs::read_dir("/proc")
        .expect("proc")
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| stat_of(*pid) == Some((b'Z', parent)))
        .collect()
}

#[test]
fn pty_orphans_that_stay_in_the_session_are_reaped() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let helper = h.child.as_ref().expect("helper").id();
    let m = marker("orphan");
    // `(sleep 0.2 &)`: the subshell exits at once, `sleep` is re-parented to the helper (a child
    // subreaper) while still in the PTY session, and exits 0.2 s later.
    let (id, _) = h.agent(&["orphan"], &m);
    h.output_until(id, "READY", WAIT);
    thread::sleep(Duration::from_millis(500));
    // Reaped within the record interval (2 s), not left for the connection's life.
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let z = zombies_of(helper);
        if z.is_empty() {
            break;
        }
        assert!(
            Instant::now() < until,
            "zombie children of the helper: {z:?}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    h.shutdown();
    wait_none(&m, Duration::from_secs(2));
}

#[test]
fn pty_tab_close_ends_recorded_descendants_that_left_the_session() {
    let place = Place::new();
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let helper = h.child.as_ref().expect("helper").id();
    let m = marker("recorded");
    // The escaped wait leaves the session (setsid) under a parent that lives 3 s, long enough to be
    // recorded; then it is orphaned and re-parented to the helper.
    let (id, _) = h.agent(&["recorded"], &m);
    h.output_until(id, "READY", WAIT);
    thread::sleep(Duration::from_millis(3500));
    let left = with_marker(&m);
    assert_eq!(left.len(), 2, "agent's wait + escaped wait: {left:?}");
    assert!(
        left.iter()
            .any(|p| stat_of(*p).is_some_and(|(_, pp)| pp == helper)),
        "the escapee is an orphan of the helper by now: {left:?}"
    );
    h.send(ClientMsg::Cancel { stream: id });
    assert_eq!(h.res(id, WAIT), Err(RpcError::Cancelled));
    // Gone on tab close, with the connection still up.
    wait_none(&m, Duration::from_secs(7));
    h.send(ClientMsg::Ping(4));
    let until = Instant::now() + WAIT;
    loop {
        match h.next_msg(until) {
            Some(ServerMsg::Pong(4)) => break,
            Some(_) => {}
            None => panic!("no pong"),
        }
    }
    h.shutdown();
}

#[test]
fn pty_children_get_the_starting_umask_and_may_raise_the_core_limit() {
    let place = Place::new();
    // A starting umask other than the usual 022, so a fixed value cannot pass.
    let mut h = Helper::start_with(
        &place,
        &path_with_bin(&place),
        place.tmp.path(),
        &[],
        Some(0o027),
    );
    let m = marker("limits");
    let dir = place.tmp.path().join("home");
    let (id, _) = h.open(
        Program::Agent {
            tool: AgentTool::Claude,
            args: vec![b"limits".to_vec()],
        },
        &[
            ("LC_IDENTIFICATION", m.as_str()),
            ("LC_VRPROBE", dir.to_str().expect("utf8")),
        ],
    );
    let out = h.output_until(id, "]\r\n", WAIT);
    assert!(
        out.contains("U[0027] C[0] H["),
        "umask 0027 (not the helper's 077), soft core limit 0: {out:?}"
    );
    // The shell prints the hard limit in its own block unit; only "unlimited" vs 0 matters.
    let hard = out.split("H[").nth(1).and_then(|s| s.split(']').next());
    match rustix::process::getrlimit(rustix::process::Resource::Core).maximum {
        None => assert_eq!(hard, Some("unlimited"), "{out:?}"),
        Some(0) => assert_eq!(hard, Some("0"), "{out:?}"),
        Some(_) => assert_ne!(hard, Some("0"), "hard core limit kept: {out:?}"),
    }
    let _ = h.res(id, WAIT);
    let probe = dir.join("umask-probe");
    let mode = fs::metadata(&probe).expect("probe").permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "file made by a terminal child");
    h.shutdown();
}

#[test]
fn pty_open_in_an_open_root_starts_in_that_folder_until_close() {
    // R10b: `PtyOpen.root` reads fs_read's root table; the PTY starts in `rel` beneath it.
    let place = Place::new();
    let work = fs::canonicalize(place.tmp.path())
        .expect("canon")
        .join("work");
    fs::create_dir_all(work.join("sub")).expect("mkdir");
    std::os::unix::fs::symlink(place.tmp.path(), work.join("out")).expect("symlink");
    let mut h = Helper::start(&place, &path_with_bin(&place), place.tmp.path(), &[]);
    let r = h.req(Request::OpenRoot {
        path: work.as_os_str().as_encoded_bytes().to_vec(),
    });
    let root = match h.res(r, WAIT) {
        Ok(Response::Root { root, .. }) => root,
        other => panic!("{other:?}"),
    };
    let open = |h: &mut Helper, rel: &str| {
        h.req(Request::PtyOpen {
            root: Some(root),
            rel: rel.as_bytes().to_vec(),
            program: Program::Agent {
                tool: AgentTool::Claude,
                args: vec![b"noread".to_vec()],
            },
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px: (0, 0),
        })
    };
    let id = open(&mut h, "sub");
    let pid = match h.event(id, WAIT) {
        Event::PtyStarted { pid } => pid,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/cwd")).expect("cwd"),
        work.join("sub")
    );
    let k = h.req(Request::PtySignal {
        pty: id,
        sig: PtySig::Kill,
    });
    assert_eq!(h.res(k, WAIT), Ok(Response::Ok));
    let _ = h.res(id, WAIT);
    // A link out of the root is not a starting folder.
    let id = open(&mut h, "out");
    assert!(h.res(id, WAIT).is_err());
    let r = h.req(Request::CloseRoot { root });
    assert_eq!(h.res(r, WAIT), Ok(Response::Ok));
    let id = open(&mut h, "sub");
    assert_eq!(
        h.res(id, WAIT),
        Err(RpcError::BadRequest("unknown root".into()))
    );
    h.shutdown();
}
