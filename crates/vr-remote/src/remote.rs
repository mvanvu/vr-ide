//! The Remote facade: one connected host as the rest of vr-ide sees it.
//!
//! R6 defines the core (host info, link state, events, raw requests, shutdown). Each adapter adds
//! its own `impl Remote` block in its own file (`fs.rs`, `pty.rs`, `git.rs`, `search.rs`,
//! `supervisor.rs`, `ssh/*`), using [`Remote::session`] for the live [`Session`].

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use vr_proto::msg::{Request, Response};

use crate::error::{ConnectError, RemoteError, Violation};
use crate::session::{Session, SessionOptions, SessionState, Stream};
use crate::transport::Transport;

/// What the helper said about the host in `Welcome`, after the exact version check. Strings are
/// raw server text: show them only through `ui/safe_text.rs::sanitize` (SEC-R10); the title
/// and status use the validated ssh target, never `host` (SEC-R21).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub server: String,
    pub os: String,
    pub arch: String,
    pub user: String,
    pub uid: u32,
    pub host: String,
    /// Absolute (checked by the wire bounds).
    pub home: PathBuf,
    /// Absolute (checked by the wire bounds).
    pub shell: PathBuf,
    pub install_id: [u8; 16],
    pub git: Option<String>,
}

impl HostInfo {
    /// `None` when `res` is not a `Welcome`.
    pub(crate) fn from_welcome(res: Response) -> Option<HostInfo> {
        match res {
            Response::Welcome {
                proto: _,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
            } => Some(HostInfo {
                server,
                os,
                arch,
                user,
                uid,
                host,
                home: PathBuf::from(OsString::from_vec(home)),
                shell: PathBuf::from(OsString::from_vec(shell)),
                install_id,
                git,
            }),
            Response::Root { .. }
            | Response::Ok
            | Response::Dir { .. }
            | Response::Stat(..)
            | Response::Token(..)
            | Response::ReadDone { .. }
            | Response::Written { .. }
            | Response::Deleted(..)
            | Response::SearchDone { .. }
            | Response::FileListDone { .. }
            | Response::GitDone { .. }
            | Response::Probes(..)
            | Response::PtyExit { .. } => None,
        }
    }
}

/// Why a link is `Failed`; the supervisor (R21) adds the reconnect reasons' producers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailReason {
    /// The server broke the protocol; the connection was closed (SEC-R6, SEC-R7).
    Protocol(Violation),
    /// The helper is another version even after one reinstall.
    Version { server: u16 },
    /// Reconnect reached a host with another install id or uid (SEC-R16).
    DifferentServer,
    /// A re-opened root has another `(dev, ino)` (SEC-R16).
    DifferentFolder,
    /// A reconnect try could not start.
    Connect(ConnectError),
    /// Every reconnect try failed (SEC-S2-19).
    GaveUp,
    /// The ssh master could not be started again without the user; automation stops until a
    /// user action (SEC-S2-19).
    Login(LoginStop),
}

/// Why starting the ssh master again needs the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStop {
    /// ssh refused the login (a wrong or missing secret, a refused key).
    AuthFailed,
    /// ssh asked about a host key it does not know, or refused one.
    HostKeyUnknown,
    /// ssh found another host key than the one it knows.
    HostKeyChanged,
    /// ssh found that the host's SSHFP record in DNS does not match the key it sent.
    HostKeyDnsMismatch,
    /// The secret store is locked.
    KeyringLocked,
    /// A question only the user can answer (a secret that is not stored, another prompt).
    /// `jump`: the question came from the ssh that reaches a jump host (ProxyJump), as the
    /// caller that answers the questions knows from where that ssh runs, never from its text.
    NeedsInput { jump: bool },
    /// Anything else that will not pass by itself.
    Other,
}

/// State of the link as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    Connected,
    /// The connection dropped or went silent; calls fail at once with `Disconnected`.
    Stalled,
    Reconnecting {
        n: u32,
    },
    Failed(FailReason),
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteEvent {
    StateChanged(LinkState),
    Reconnected,
    FilesChanged(Vec<PathBuf>),
    /// Files whose save lost its answer with the link and was sent again, each with the sha256 of
    /// the bytes it has now; `None`: no answer about the file, which may have that save or not.
    /// Before `Reconnected`.
    SavesResent(Vec<(PathBuf, Option<[u8; 32]>)>),
    PtysLost(usize),
}

/// One event subscriber; it answers `false` once it is gone, and is then dropped.
type Subscriber = Box<dyn Fn(&RemoteEvent) -> bool + Send>;

struct Inner {
    info: HostInfo,
    link: Mutex<Link>,
    subscribers: Mutex<Vec<Subscriber>>,
}

struct Link {
    session: Session,
    /// Bumped when the supervisor installs a new session, so the old one's state reports are
    /// ignored.
    generation: u64,
    state: LinkState,
    /// PTY links started on this generation's session and not ended by an exit or a local
    /// close: the ones a drop of that session loses (`PtysLost`).
    ptys: usize,
}

/// Counts one live PTY link of a session generation until the link ends (see `Link::ptys`).
pub(crate) struct PtyTicket {
    inner: Weak<Inner>,
    generation: u64,
    armed: bool,
}

impl PtyTicket {
    /// The link ended because the connection was lost: it stays counted for `PtysLost`.
    pub(crate) fn lost(mut self) {
        self.armed = false;
    }
}

impl Drop for PtyTicket {
    /// The link ended any other way (exit, local close): it is no longer live.
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(inner) = self.inner.upgrade() {
            let mut link = lock(&inner.link);
            if link.generation == self.generation {
                link.ptys = link.ptys.saturating_sub(1);
            }
        }
    }
}

/// One connected host; cheap to clone.
#[derive(Clone)]
pub struct Remote {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Remote {
    /// Starts a session on `transport` (handshake, exact version check) and wraps it.
    pub fn start(transport: Transport, opts: SessionOptions) -> Result<Remote, ConnectError> {
        let (session, info) = Session::start(transport, opts)?;
        Ok(Remote::new(session, info))
    }

    pub fn new(session: Session, info: HostInfo) -> Remote {
        let state = link_state(&session.state());
        let inner = Arc::new(Inner {
            info,
            link: Mutex::new(Link {
                session: session.clone(),
                generation: 0,
                state,
                ptys: 0,
            }),
            subscribers: Mutex::new(Vec::new()),
        });
        watch(&inner, &session, 0);
        Remote { inner }
    }

    pub fn info(&self) -> &HostInfo {
        &self.inner.info
    }

    pub fn state(&self) -> LinkState {
        lock(&self.inner.link).state.clone()
    }

    /// A new receiver of every later event. Each call is its own subscriber.
    pub fn events(&self) -> Receiver<RemoteEvent> {
        let (tx, rx) = mpsc::channel();
        self.subscribe(move |e| tx.send(e.clone()).is_ok());
        rx
    }

    /// Calls `f` with every later event until it returns `false` (supervisor use).
    pub(crate) fn subscribe(&self, f: impl Fn(&RemoteEvent) -> bool + Send + 'static) {
        lock(&self.inner.subscribers).push(Box::new(f));
    }

    /// The live session and its generation (a PTY start takes a [`PtyTicket`] for it; a request
    /// built from root ids goes out only on the session it read them under, see `fs::Live`).
    pub(crate) fn live_session(&self) -> Result<(Session, u64), RemoteError> {
        let link = lock(&self.inner.link);
        match link.state {
            LinkState::Connected => Ok((link.session.clone(), link.generation)),
            LinkState::Stalled
            | LinkState::Reconnecting { .. }
            | LinkState::Failed(_)
            | LinkState::Closed => Err(RemoteError::Disconnected),
        }
    }

    /// Counts a PTY link started on the session of `generation`. A ticket for a session that is
    /// no longer the live, connected one counts nothing: its drop was already reported.
    pub(crate) fn pty_ticket(&self, generation: u64) -> PtyTicket {
        let mut link = lock(&self.inner.link);
        let live = link.generation == generation && link.state == LinkState::Connected;
        if live {
            link.ptys += 1;
        }
        PtyTicket {
            inner: Arc::downgrade(&self.inner),
            generation,
            armed: live,
        }
    }

    /// The live session, or `Disconnected` at once in any state other than `Connected`.
    pub fn session(&self) -> Result<Session, RemoteError> {
        let link = lock(&self.inner.link);
        match link.state {
            LinkState::Connected => Ok(link.session.clone()),
            LinkState::Stalled
            | LinkState::Reconnecting { .. }
            | LinkState::Failed(_)
            | LinkState::Closed => Err(RemoteError::Disconnected),
        }
    }

    /// One request and its answer within `deadline`.
    pub fn call(&self, req: Request, deadline: Duration) -> Result<Response, RemoteError> {
        self.session()?.call(req, deadline)
    }

    /// Opens a stream for a request whose answer comes with events or data.
    pub fn open(&self, req: Request) -> Result<Stream, RemoteError> {
        self.session()?.open(req)
    }

    /// Ends the connection. With `kill`, the helper is first asked to end its processes at once
    /// (`Shutdown`); without, the link just closes and the helper's drop timer cleans up after
    /// its grace period (D32).
    pub fn shutdown(&self, kill: bool) {
        let session = lock(&self.inner.link).session.clone();
        session.shutdown(kill);
        self.set_state(LinkState::Closed);
    }

    /// Sets the state and tells subscribers when it changed (supervisor use).
    pub(crate) fn set_state(&self, s: LinkState) {
        set_state(&self.inner, None, s);
    }

    /// Installs a fresh session after a reconnect (supervisor use).
    pub(crate) fn replace_session(&self, session: Session) {
        let generation = {
            let mut link = lock(&self.inner.link);
            link.generation += 1;
            link.session = session.clone();
            link.ptys = 0;
            link.generation
        };
        watch(&self.inner, &session, generation);
        set_state(&self.inner, Some(generation), link_state(&session.state()));
    }

    /// Sends `e` to every live subscriber.
    pub(crate) fn emit(&self, e: RemoteEvent) {
        emit(&self.inner, e);
    }
}

fn emit(inner: &Inner, e: RemoteEvent) {
    lock(&inner.subscribers).retain(|f| f(&e));
}

/// `generation` is that of the session reporting `s`, `None` for the supervisor's own states.
fn set_state(inner: &Inner, generation: Option<u64>, s: LinkState) {
    let (changed, lost) = {
        let mut link = lock(&inner.link);
        if generation.is_some_and(|g| g != link.generation) {
            (false, 0)
        } else {
            // The live session ended other than by the user's close: every PTY link still
            // counted ends with `ConnectionLost` now (D32), reported once with the drop.
            let lost = match (&s, generation) {
                (LinkState::Stalled | LinkState::Failed(_), Some(_)) => {
                    std::mem::take(&mut link.ptys)
                }
                _ => 0,
            };
            if link.state == s || link.state == LinkState::Closed {
                // Closed is final: a late report of the old session must not reopen it.
                (false, lost)
            } else {
                link.state = s.clone();
                (true, lost)
            }
        }
    };
    if changed {
        emit(inner, RemoteEvent::StateChanged(s));
    }
    if lost > 0 {
        emit(inner, RemoteEvent::PtysLost(lost));
    }
}

fn watch(inner: &Arc<Inner>, session: &Session, generation: u64) {
    let weak: Weak<Inner> = Arc::downgrade(inner);
    session.on_state(move |st| {
        if let Some(inner) = weak.upgrade() {
            set_state(&inner, Some(generation), link_state(st));
        }
    });
}

fn link_state(st: &SessionState) -> LinkState {
    match st {
        SessionState::Connected => LinkState::Connected,
        SessionState::Stalled | SessionState::Dropped => LinkState::Stalled,
        SessionState::Violated(v) => LinkState::Failed(FailReason::Protocol(*v)),
        SessionState::Closed => LinkState::Closed,
    }
}
