//! Remote PTY adapter: a program in a PTY on the server, as a [`vr_term::PtyLink`] that
//! `Terminal::attach` runs like a local one, and the server's absolute-PATH tool lookup.
//!
//! Per PTY there are three threads. The output pump owns the `PtyOpen` stream: it writes each
//! Data frame into the output pipe and grants that many bytes of credit back only after the pipe
//! took them, so a terminal that stops reading stops the server's reader and client memory stays
//! at the starting credit (SEC-R29). The input pump moves the input pipe's bytes onto the stream
//! within the helper's input credit: for a program that reads nothing it waits, the pipe and then
//! the terminal's input queue fill, and the terminal refuses more with its backlog error, as for
//! a local program; the program and the session go on.
//! The control worker sends `PtyResize` / `PtySignal`, so `PtyControl` calls never wait for the
//! link on the caller's thread.
//!
//! At a drop the link ends with [`TermStatus::ConnectionLost`] as soon as the session leaves
//! `Connected`, even while the output pump is blocked on a full pipe (D32: no reattach; a new
//! shell after the reconnect is the caller's). Only an allow-list of locale and colour variables
//! with plain values is ever sent (SEC-R19); the server filters again.

use std::ffi::{OsStr, OsString};
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use vr_proto::limits::{ENV_MAX, INITIAL_PTY_CREDIT, WHICH_MAX};
pub use vr_proto::msg::{AgentTool, Program};
use vr_proto::msg::{Event, PtySig, Request, Response};
use vr_term::{Foreground, PtyControl, PtyLink, PtySignal, TermError, TermStatus};

use crate::error::RemoteError;
use crate::remote::{PtyTicket, Remote};
use crate::search::{CALL_DEADLINE, close_root, open_root};
use crate::session::{Canceller, Item, Session, SessionState, Stream, StreamSender};

/// How long the helper may take to start the program (`PtyStarted`).
pub const START_DEADLINE: Duration = Duration::from_secs(10);
/// The status of a program whose stream ended without an exit answer that was not a link loss
/// (the helper refused input past its credit, the stream was cancelled).
pub const END_UNKNOWN: i32 = -1;
/// Longest value of an allowed variable; locale and colour names are short.
const ENV_VALUE_MAX: usize = 64;
/// Input read per frame: the wire's largest Data frame, so a paste costs the helper few inbox slots.
const INPUT_CHUNK: usize = vr_proto::limits::MAX_DATA;
/// Output bytes taken by the terminal before they are granted back in one `Credit`. The helper
/// queues credit frames with input in a small inbox, so one frame per data frame would overflow
/// it after a stall; holding back less than a quarter never leaves the helper short of credit
/// for long (it still has three quarters in hand or in flight).
const CREDIT_BATCH: u32 = INITIAL_PTY_CREDIT / 4;

/// What to start in a server PTY.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtyRequest {
    /// Absolute folder on the server to start in; `None` is the user's home there.
    pub dir: Option<PathBuf>,
    /// The login shell or a known agent with its arguments (SEC-R18).
    pub program: Program,
    /// Candidate variables, e.g. [`local_env`]; only [`env_allowed`] ones with plain values are
    /// sent (SEC-R19).
    pub env: Vec<(OsString, OsString)>,
    pub cols: u16,
    pub rows: u16,
    /// The whole window in pixels (0: not known).
    pub px_w: u16,
    pub px_h: u16,
}

/// Whether a variable of this name may be sent: `COLORTERM`, `LANG`, `LC_<A-Z_>` (the
/// helper's own allow-list; `TERM` is set by the helper).
pub fn env_allowed(name: &str) -> bool {
    match name {
        "COLORTERM" | "LANG" => true,
        _ => name.strip_prefix("LC_").is_some_and(|rest| {
            !rest.is_empty()
                && rest.len() <= 32
                && rest.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        }),
    }
}

/// A value safe to send: a short locale or colour word. Anything that could be a local path
/// (a `/`) or carry more than a name is dropped.
fn value_allowed(v: &[u8]) -> bool {
    (1..=ENV_VALUE_MAX).contains(&v.len())
        && v.iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
}

/// The variables of `vars` that may cross the wire, sorted by name, first value per name, at
/// most the wire's 32.
pub fn filter_env<I, K, V>(vars: I) -> Vec<(String, Vec<u8>)>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    for (k, v) in vars {
        let Some(name) = k.as_ref().to_str() else {
            continue;
        };
        let value = v.as_ref().as_bytes();
        if !env_allowed(name) || !value_allowed(value) || out.iter().any(|(n, _)| n == name) {
            continue;
        }
        out.push((name.to_owned(), value.to_vec()));
    }
    out.sort();
    out.truncate(ENV_MAX);
    out
}

/// This process's variables that may be sent ([`filter_env`] over the environment).
pub fn local_env() -> Vec<(OsString, OsString)> {
    filter_env(std::env::vars_os())
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from_vec(v)))
        .collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct St {
    status: TermStatus,
    pid: Option<u32>,
    fg: Option<Foreground>,
    /// Counts this link for `PtysLost` while it runs.
    live: Option<PtyTicket>,
}

/// What the pumps learn and the control reports.
struct PtyState {
    st: Mutex<St>,
    cv: Condvar,
}

impl PtyState {
    /// The first end wins: a late exit answer after a drop does not change it, nor the reverse.
    fn end(&self, status: TermStatus) {
        let mut st = lock(&self.st);
        if st.status == TermStatus::Running {
            st.status = status;
            let live = st.live.take();
            drop(st);
            if let Some(t) = live
                && status == TermStatus::ConnectionLost
            {
                t.lost();
            }
            self.cv.notify_all();
        }
    }

    fn running(&self) -> bool {
        lock(&self.st).status == TermStatus::Running
    }
}

enum Cmd {
    Resize(u16, u16, u16, u16),
    Signal(PtySig),
}

/// The [`PtyControl`] of one server PTY.
struct RemotePty {
    state: Arc<PtyState>,
    cmds: Mutex<Sender<Cmd>>,
    canceller: Canceller,
}

impl PtyControl for RemotePty {
    fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError> {
        if cols == 0 || rows == 0 {
            return Err(TermError::BadSize { cols, rows });
        }
        if self.state.running() {
            // A worker gone means the link is gone; the status says so on its own.
            let _ = lock(&self.cmds).send(Cmd::Resize(cols, rows, px_w, px_h));
        }
        Ok(())
    }

    fn signal(&self, sig: PtySignal) -> bool {
        if !self.state.running() {
            return false;
        }
        let sig = match sig {
            PtySignal::Hup => PtySig::Hup,
            PtySignal::Kill => PtySig::Kill,
        };
        lock(&self.cmds).send(Cmd::Signal(sig)).is_ok()
    }

    fn foreground(&self) -> Option<Foreground> {
        lock(&self.state.st).fg
    }

    fn pid(&self) -> Option<u32> {
        lock(&self.state.st).pid
    }

    fn wait(&self, timeout: Duration) -> Option<TermStatus> {
        let st = lock(&self.state.st);
        let (st, _) = self
            .state
            .cv
            .wait_timeout_while(st, timeout, |s| s.status == TermStatus::Running)
            .unwrap_or_else(|p| p.into_inner());
        (st.status != TermStatus::Running).then_some(st.status)
    }
}

impl Drop for RemotePty {
    /// The terminal is gone: the helper ends the program's whole session (its kill ladder),
    /// whatever signals did or did not reach it (AC-R9 tab close).
    fn drop(&mut self) {
        self.canceller.cancel();
    }
}

/// Closes the root opened for the start folder once the program started (or failed to).
struct RootLease<'a> {
    /// The session the start runs on; the id is only a number of its helper (SEC-R16).
    session: &'a Session,
    id: Option<u32>,
}

impl Drop for RootLease<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            close_root(self.session, id);
        }
    }
}

fn exit_status(code: Option<i32>, signal: Option<i32>) -> TermStatus {
    match (code, signal) {
        (Some(c), _) => TermStatus::Exited(c),
        (None, Some(s)) => TermStatus::Exited(128_i32.saturating_add(s)),
        (None, None) => TermStatus::Exited(END_UNKNOWN),
    }
}

fn spawn_thread(name: &str, f: impl FnOnce() + Send + 'static) -> Result<(), RemoteError> {
    thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .map(drop)
        .map_err(|e| {
            tracing::warn!(error = %e, "could not start a remote PTY thread");
            RemoteError::Busy
        })
}

impl Remote {
    /// Starts `req.program` in a PTY on the server and returns the link for
    /// `Terminal::attach`. Blocks until the helper started it (at most [`START_DEADLINE`]);
    /// run it off the UI thread. `Disconnected` at once while the link is down (D32); `Busy`
    /// at 16 PTYs (SEC-R29) or when no pipe or thread can be made here.
    pub fn spawn_pty(&self, req: PtyRequest) -> Result<PtyLink, RemoteError> {
        let (session, generation) = self.live_session()?;
        let env = filter_env(req.env.iter().map(|(k, v)| (k, v)));
        // Pipes first: a local failure must not start anything on the server.
        let pipes = std::io::pipe().and_then(|o| std::io::pipe().map(|i| (o, i)));
        let ((out_r, out_w), (in_r, in_w)) = pipes.map_err(|e| {
            tracing::warn!(kind = ?e.kind(), "could not make the PTY pipes");
            RemoteError::Busy
        })?;
        let mut lease = RootLease {
            session: &session,
            id: None,
        };
        let root = match &req.dir {
            None => None,
            Some(dir) if dir.is_absolute() => {
                let (id, _) = open_root(&session, dir)?;
                lease.id = Some(id);
                Some(id)
            }
            Some(_) => return Err(RemoteError::Invalid(vr_proto::ProtoError::Encode)),
        };
        let mut stream = session.open(Request::PtyOpen {
            root,
            rel: Vec::new(),
            program: req.program,
            env,
            cols: req.cols,
            rows: req.rows,
            px: (req.px_w, req.px_h),
        })?;
        let pty = stream.id();
        let state = Arc::new(PtyState {
            st: Mutex::new(St {
                status: TermStatus::Running,
                pid: None,
                fg: None,
                live: None,
            }),
            cv: Condvar::new(),
        });
        let first = wait_started(&mut stream, &state)?;
        drop(lease);
        lock(&state.st).live = Some(self.pty_ticket(generation));
        // Registered after the start: a drop during the start already failed it above.
        let weak = Arc::downgrade(&state);
        let answered = stream.answered();
        session.on_state(move |s| {
            if *s != SessionState::Connected
                // An exit that arrived before the drop is reported by the pump as the exit.
                && !answered.load(Ordering::Acquire)
                && let Some(state) = weak.upgrade()
            {
                state.end(TermStatus::ConnectionLost);
            }
        });
        tracing::debug!(stream = pty, "remote pty started");

        let sender = stream.sender()?;
        let canceller = stream.canceller();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let control = Arc::new(RemotePty {
            state: state.clone(),
            cmds: Mutex::new(cmd_tx),
            canceller,
        });
        let st = state.clone();
        spawn_thread("vr-remote-pty-out", move || {
            pump_output(stream, first, out_w, &st)
        })?;
        spawn_thread("vr-remote-pty-in", move || pump_input(in_r, &sender))?;
        spawn_thread("vr-remote-pty-ctl", move || {
            control_worker(&session, pty, &cmd_rx)
        })?;
        Ok(PtyLink {
            output: out_r.into(),
            input: in_w.into(),
            control,
        })
    }

    /// The server's absolute path of each tool, found only on absolute entries of its `PATH`
    /// (SEC-R18); `None` for one that is not there. A failed call (link down, refused) gives
    /// `None` for every name; use [`Remote::try_which`] to tell those apart.
    pub fn which(&self, names: &[&str]) -> Vec<Option<PathBuf>> {
        self.try_which(names)
            .unwrap_or_else(|_| vec![None; names.len()])
    }

    /// [`Remote::which`] that reports a failed call. At most 8 names per call.
    pub fn try_which(&self, names: &[&str]) -> Result<Vec<Option<PathBuf>>, RemoteError> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        if names.len() > WHICH_MAX {
            return Err(RemoteError::Invalid(vr_proto::ProtoError::Encode));
        }
        let req = Request::Which {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
        };
        match self.call(req, CALL_DEADLINE)? {
            // The session already checked that the list has one entry per name.
            Response::Found(found) => Ok(found
                .into_iter()
                .map(|p| {
                    let p = PathBuf::from(OsString::from_vec(p?));
                    // A hostile server's relative answer is not a found tool.
                    p.is_absolute().then_some(p)
                })
                .collect()),
            _ => Err(RemoteError::Invalid(vr_proto::ProtoError::Decode)),
        }
    }
}

/// Waits for `PtyStarted`. Any other first item (output before the event) is handed back for
/// the output pump.
fn wait_started(stream: &mut Stream, state: &PtyState) -> Result<Option<Item>, RemoteError> {
    match stream.recv_within(START_DEADLINE)? {
        Some(Item::Event(Event::PtyStarted { pid })) => {
            let mut st = lock(&state.st);
            st.pid = Some(pid);
            // The program starts as its own session and foreground group; the helper reports
            // later changes.
            st.fg = Some(Foreground {
                shell: true,
                pgid: pid,
            });
            Ok(None)
        }
        Some(other) => Ok(Some(other)),
        None => {
            stream.cancel();
            Err(RemoteError::Timeout)
        }
    }
}

fn pump_output(mut stream: Stream, first: Option<Item>, out: PipeWriter, state: &PtyState) {
    let mut out = Some(out);
    let mut pending = first;
    let mut owed: u32 = 0;
    loop {
        let item = match pending.take() {
            Some(i) => Ok(i),
            None => stream.recv(),
        };
        match item {
            Ok(Item::Data(bytes)) => {
                if let Some(w) = out.as_mut()
                    && w.write_all(&bytes).is_err()
                {
                    // The terminal closed its end; keep draining until the cancel lands.
                    out = None;
                }
                // Granted back only now: what the pipe has not taken is never re-granted.
                owed = owed.saturating_add(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
                if owed >= CREDIT_BATCH {
                    let _ = stream.credit(owed);
                    owed = 0;
                }
            }
            Ok(Item::End) => out = None,
            Ok(Item::Event(Event::PtyFg { shell, pgid })) => {
                lock(&state.st).fg = Some(Foreground { shell, pgid });
            }
            Ok(Item::Event(Event::PtyStarted { pid })) => {
                let mut st = lock(&state.st);
                st.pid = st.pid.or(Some(pid));
            }
            Ok(Item::Event(_)) => {}
            Ok(Item::Done(Response::PtyExit { code, signal })) => {
                state.end(exit_status(code, signal));
                break;
            }
            Ok(Item::Done(_)) => {
                state.end(TermStatus::Exited(END_UNKNOWN));
                break;
            }
            Err(RemoteError::Disconnected) => {
                state.end(TermStatus::ConnectionLost);
                break;
            }
            Err(e) => {
                tracing::debug!(stream = stream.id(), error = %e, "remote pty stream ended");
                state.end(TermStatus::Exited(END_UNKNOWN));
                break;
            }
        }
    }
    // Dropping the writer gives the terminal's reader its end of file.
    drop(out);
}

fn pump_input(mut input: PipeReader, sender: &StreamSender) {
    let mut buf = vec![0u8; INPUT_CHUNK];
    loop {
        match input.read(&mut buf) {
            Ok(0) => {
                let _ = sender.send_end();
                return;
            }
            Ok(n) => {
                if sender.send_data(&buf[..n]).is_err() {
                    // Link or program gone: closing our end makes the terminal's writes fail.
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

fn control_worker(session: &Session, pty: u32, cmds: &Receiver<Cmd>) {
    while let Ok(mut cmd) = cmds.recv() {
        // Only the newest size matters when several queued up behind a slow link.
        while let Cmd::Resize(..) = cmd {
            match cmds.try_recv() {
                Ok(next @ Cmd::Resize(..)) => cmd = next,
                Ok(other) => {
                    send_cmd(session, pty, cmd);
                    cmd = other;
                }
                Err(_) => break,
            }
        }
        send_cmd(session, pty, cmd);
    }
}

fn send_cmd(session: &Session, pty: u32, cmd: Cmd) {
    let req = match cmd {
        Cmd::Resize(cols, rows, w, h) => Request::PtyResize {
            pty,
            cols,
            rows,
            px: (w, h),
        },
        Cmd::Signal(sig) => Request::PtySignal { pty, sig },
    };
    if let Err(e) = session.call(req, CALL_DEADLINE) {
        tracing::debug!(stream = pty, error = %e, "remote pty control call failed");
    }
}
