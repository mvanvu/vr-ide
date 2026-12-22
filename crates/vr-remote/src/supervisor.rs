//! Connection supervisor (R21): reconnect after a drop with a fresh helper, fenced to the same
//! host and folders.
//!
//! States: `Connected → Stalled`, where the link stays until the user agrees
//! ([`Supervisor::retry`]), then `Reconnecting { n }` with the waits of [`BACKOFF`] (3 tries,
//! SEC-S2-19), then `Connected` or `Failed`. The supervisor never connects on its own: one yes of
//! the user starts one cycle, which re-runs only the endpoint and options of the connect the
//! user made in this run (the [`Connector`] holds them). Each try:
//!
//! 1. the ssh master is checked; gone → [`Connector::restart_master`] starts it again with no
//!    question to the user. A restart that needs the user (`FailReason::Login`: auth failed,
//!    host key unknown or changed, keyring locked, a prompt) ends the cycle at once and nothing
//!    more runs until the user's Retry; a connector that cannot restart a master reports
//!    `MasterGone`, a passing failure of that try;
//! 2. a fresh helper is launched (D32: never a reattach), with at most one reinstall per cycle;
//! 3. the fence (SEC-R16): `Welcome.install_id` and `uid` must equal the first connection's, and
//!    every open folder re-opened on the new helper must answer the same path and `(dev, ino)`.
//!    A mismatch ends in `Failed(DifferentServer | DifferentFolder)`: the new session is closed
//!    and nothing more is sent. Until the fence passed the new session is not installed in the
//!    [`Remote`], so no save, watch or PTY start can reach it;
//! 4. the session is installed; watches are re-armed, every known file's token is re-checked
//!    (`FilesChanged`), saves whose answer was lost are re-sent with their own save id and bytes
//!    (SEC-R15), and `Reconnected` is emitted.
//!
//! `PtysLost(n)` is emitted by the [`Remote`] itself at the drop, from the session's state report
//! (the same moment every PTY link ends with `ConnectionLost`), so it always comes before
//! `Reconnected`.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use vr_core::DocError;
use vr_proto::msg::{Request, Response};

use crate::builds::{self, CompiledBuild, HelperFile};
use crate::error::{ConnectError, RemoteError};
use crate::fs::{RemoteFs, Resent, RootInfo};
use crate::remote::{FailReason, HostInfo, LinkState, LoginStop, Remote, RemoteEvent};
use crate::session::Session;
use crate::ssh::argv::SshEndpoint;
use crate::ssh::control::ControlMaster;
use crate::ssh::install::{self, ConnectOptions};
use crate::ssh::master::{Master, MasterError, MasterExit, MasterSpec, spawn_master};

/// Wait before each reconnect try (SEC-S2-19); its length is the number of tries.
pub const BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(16),
];
/// Tries per reconnect cycle.
pub const MAX_TRIES: usize = BACKOFF.len();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Tells the supervisor to end; waits end early once it is set.
#[derive(Default)]
pub struct Stop {
    set: Mutex<bool>,
    cv: Condvar,
    flag: Arc<AtomicBool>,
}

impl Stop {
    pub fn set(&self) {
        *lock(&self.set) = true;
        self.flag.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }

    pub fn is_set(&self) -> bool {
        *lock(&self.set)
    }

    /// Waits `d`, or less once [`set`](Self::set).
    pub fn wait(&self, d: Duration) {
        let end = Instant::now() + d;
        let mut set = lock(&self.set);
        while !*set {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            set = self
                .cv
                .wait_timeout(set, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    /// A flag that turns true with [`set`](Self::set): the cancel of a launch in progress.
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
}

/// The waits between tries; tests inject one that records them.
pub trait Clock: Send {
    /// Waits `d`, or less once `stop` is set.
    fn wait(&mut self, d: Duration, stop: &Stop);
}

/// Real time.
pub struct SystemClock;

impl Clock for SystemClock {
    fn wait(&mut self, d: Duration, stop: &Stop) {
        stop.wait(d);
    }
}

/// One launch of a fresh helper.
pub struct Attempt {
    pub result: Result<(Session, HostInfo), ConnectError>,
    /// A helper was uploaded during this launch (also when it then failed).
    pub installed: bool,
}

/// Starts fresh helpers for the connection the user made; holds its endpoint and options.
pub trait Connector: Send {
    /// The ssh control master still answers (`ControlMaster::check`).
    fn master_alive(&mut self) -> bool;
    /// Launches a fresh helper; uploads one only with `may_install`. Gives up with `Cancelled`
    /// soon after `stop` is set.
    fn launch(&mut self, may_install: bool, stop: &Stop) -> Attempt;
    /// Starts the ssh master again after it ended, with no question to the user; `Ok` once it
    /// answers. `FailReason::Login` stops the cycle; `FailReason::Connect` is judged like a launch
    /// error (`Cancelled` soon after `stop` is set). This default cannot start a master: it
    /// reports `MasterGone`, a passing failure of the try.
    fn restart_master(&mut self, _stop: &Stop) -> Result<(), FailReason> {
        Err(FailReason::Connect(ConnectError::MasterGone))
    }
}

/// One restart of a connection's headless master, run by [`SshConnector::restart_master`] on the
/// supervisor's thread. The connection's owner builds each restart afresh: a new askpass token
/// in the spec, the new master's pid admitted before its login is awaited (SEC-S2-15), the
/// master kept by the owner, which ends it after [`Supervisor::stop`] returned (see
/// [`start_master`]).
pub type RestartFn = dyn FnMut(&Stop) -> Result<(), FailReason> + Send;

/// Extra time for a restarted master's login on top of its `ConnectTimeout`.
pub const MASTER_UP_EXTRA: Duration = Duration::from_secs(30);

/// What a failed restart means for the cycle. Host key and login refusals need the user;
/// refused or timed-out connections and unknown ends may pass with a later try (at most
/// [`MAX_TRIES`]); a master that forked away needs a config change.
pub fn restart_reason(exit: MasterExit, tail: &[u8]) -> FailReason {
    let passing = |code| {
        FailReason::Connect(ConnectError::Ssh {
            code,
            tail: crate::error::details(tail),
        })
    };
    match exit {
        MasterExit::AuthFailed => FailReason::Login(LoginStop::AuthFailed),
        MasterExit::HostKeyChanged => FailReason::Login(LoginStop::HostKeyChanged),
        MasterExit::HostKeyDnsMismatch => FailReason::Login(LoginStop::HostKeyDnsMismatch),
        MasterExit::HostKeyFailed => FailReason::Login(LoginStop::HostKeyUnknown),
        MasterExit::ForkedAway => FailReason::Login(LoginStop::Other),
        MasterExit::Refused | MasterExit::Timeout => passing(Some(255)),
        MasterExit::Other(code) => passing(code),
    }
}

/// Starts a headless master with `spec` in the connection's socket folder and waits for its
/// login (`spec.connect_timeout` + [`MASTER_UP_EXTRA`]). `spawned` sees the master as soon as it
/// runs, before the wait: its askpass children are admitted from then on. A master that did not
/// come up is ended keeping the folder for the next one; `Cancelled` once `stop` is set, else
/// [`restart_reason`]. Each call needs its own `spec` (a fresh askpass token).
pub fn start_master(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    spec: &MasterSpec,
    stop: &Stop,
    spawned: &mut dyn FnMut(&Master),
) -> Result<Master, FailReason> {
    let cancel = stop.flag();
    let master = spawn_master(ep, cm, spec, &cancel).map_err(|e| match e {
        MasterError::NoSsh => FailReason::Connect(ConnectError::NoSsh),
        MasterError::TooOld { .. }
        | MasterError::Config { .. }
        | MasterError::NotOwned
        | MasterError::BadWord(_)
        | MasterError::Running
        | MasterError::Spawn => FailReason::Login(LoginStop::Other),
        MasterError::Cancelled => FailReason::Connect(ConnectError::Cancelled),
    })?;
    spawned(&master);
    let deadline = spec.connect_timeout + MASTER_UP_EXTRA;
    match master.wait_up(cm, ep, deadline, &cancel) {
        Ok(()) => Ok(master),
        Err(exit) => {
            let tail = if master.exited().is_some() {
                master.stderr_tail()
            } else {
                Vec::new()
            };
            master.stop(ep, cm);
            if stop.is_set() {
                return Err(FailReason::Connect(ConnectError::Cancelled));
            }
            Err(restart_reason(exit, &tail))
        }
    }
}

/// A local helper lookup for [`SshConnector::with_builds`].
pub type LocateFn =
    dyn Fn(&str, &dyn Fn(u64, u64), &AtomicBool) -> Result<HelperFile, ConnectError> + Send;

/// The production [`Connector`]: the same ssh endpoint, control master and options as the
/// user's connect, through the same probe / upload / launch code (so the same argv rules,
/// SEC-R25). The probe runs on the first try only; later tries launch at once.
pub struct SshConnector {
    ep: SshEndpoint,
    cm: ControlMaster,
    opts: ConnectOptions,
    table: Vec<CompiledBuild>,
    /// `None`: the helper builds compiled into this vr-ide.
    locate: Option<Box<LocateFn>>,
    build: Option<CompiledBuild>,
    /// Set by [`SshConnector::with_master`]: the headless master is started again after a drop.
    restart: Option<Box<RestartFn>>,
}

impl SshConnector {
    pub fn new(ep: SshEndpoint, cm: ControlMaster, opts: ConnectOptions) -> SshConnector {
        SshConnector {
            ep,
            cm,
            opts,
            table: builds::compiled_builds().to_vec(),
            locate: None,
            build: None,
            restart: None,
        }
    }

    /// Starts the connection's headless master again with `restart` when it is gone at a
    /// reconnect try; each call is one restart, built afresh by the connection's owner.
    pub fn with_master(mut self, restart: Box<RestartFn>) -> SshConnector {
        self.restart = Some(restart);
        self
    }

    /// With an explicit build table and helper lookup (tests, the e2e suite).
    pub fn with_builds(
        ep: SshEndpoint,
        cm: ControlMaster,
        opts: ConnectOptions,
        table: Vec<CompiledBuild>,
        locate: Box<LocateFn>,
    ) -> SshConnector {
        SshConnector {
            ep,
            cm,
            opts,
            table,
            locate: Some(locate),
            build: None,
            restart: None,
        }
    }
}

impl Connector for SshConnector {
    fn master_alive(&mut self) -> bool {
        self.cm.check(&self.ep)
    }

    fn launch(&mut self, may_install: bool, stop: &Stop) -> Attempt {
        let (progress, _steps) = mpsc::channel();
        let cancel = stop.flag();
        let helper = &self.opts.helper;
        let compiled =
            |t: &str, p: &dyn Fn(u64, u64), c: &AtomicBool| builds::helper_for(t, helper, p, c);
        let locate: install::Locate<'_> = match &self.locate {
            Some(f) => &**f,
            None => &compiled,
        };
        let mut installed = false;
        let result = install::start_helper(
            &self.ep,
            &self.cm,
            &self.opts,
            &self.table,
            locate,
            &progress,
            &cancel,
            &mut self.build,
            may_install,
            &mut installed,
        )
        .map(|s| (s.session, s.info));
        Attempt { result, installed }
    }

    fn restart_master(&mut self, stop: &Stop) -> Result<(), FailReason> {
        match &mut self.restart {
            Some(restart) => restart(stop),
            None => Err(FailReason::Connect(ConnectError::MasterGone)),
        }
    }
}

/// The host fence (SEC-R16): the new helper runs from the same install (install id) as the
/// same user (uid) as the first one.
pub fn check_host(first: &HostInfo, now: &HostInfo) -> Result<(), FailReason> {
    if now.install_id != first.install_id || now.uid != first.uid {
        return Err(FailReason::DifferentServer);
    }
    Ok(())
}

/// The folder fence (SEC-R16): a re-opened folder resolves to the same path and is the same
/// directory (`dev`, `ino`) as at its first opening.
pub fn check_root(first: &RootInfo, real: &Path, dev: u64, ino: u64) -> Result<(), FailReason> {
    if real != first.path || dev != first.dev || ino != first.ino {
        return Err(FailReason::DifferentFolder);
    }
    Ok(())
}

enum Msg {
    Retry,
    Stop,
}

/// What a try ended with.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Done,
    Retry,
    Stop,
    Fail(FailReason),
}

/// How a failed launch counts. Exhaustive on purpose: a new error must be placed.
fn judge(e: ConnectError) -> Next {
    match e {
        ConnectError::Cancelled => Next::Stop,
        // Passing: the link, the host or the download may be back on a later try; a master
        // that is gone (or a hidden call that asked for a login without one) is started again
        // by the next try's master check.
        ConnectError::AuthNeeded
        | ConnectError::MasterGone
        | ConnectError::Timeout(_)
        | ConnectError::Ssh { .. }
        | ConnectError::HashMismatch
        | ConnectError::HelperFileChanged { .. }
        | ConnectError::DownloadFailed { .. }
        | ConnectError::NoSpace { .. } => Next::Retry,
        ConnectError::Proto { server } => Next::Fail(FailReason::Version { server }),
        // Lasting: nothing changes without the user.
        e @ (ConnectError::NoHelperBuild
        | ConnectError::HelperFileMismatch
        | ConnectError::PackageHelperMismatch
        | ConnectError::ExeReplaced
        | ConnectError::DownloadOff
        | ConnectError::DownloadMismatch
        | ConnectError::NoCurl
        | ConnectError::StartGarbage { .. }
        | ConnectError::Protocol(_)
        | ConnectError::BadInstallDir
        | ConnectError::NoSsh
        | ConnectError::LocalDir { .. }
        | ConnectError::ControlPathTooLong { .. }
        | ConnectError::Unsupported { .. }
        | ConnectError::NoExec { .. }
        | ConnectError::BadDir { .. }
        | ConnectError::NoParent { .. }
        | ConnectError::InstallIdRefused { .. }
        | ConnectError::NotWritable { .. }
        | ConnectError::NoHasher
        | ConnectError::RootRefused
        | ConnectError::Elevated) => Next::Fail(FailReason::Connect(e)),
    }
}

/// Reconnects one window's [`Remote`] after a drop, each time only once the user agreed
/// ([`retry`](Self::retry)). Dropping it stops it without waiting.
pub struct Supervisor {
    stop: Arc<Stop>,
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl Supervisor {
    /// Supervises `fs.remote()`; `fs` is the window's place, whose folders are re-opened and
    /// fenced (the `Remote` facade has no place of its own yet).
    pub fn start(fs: RemoteFs, connector: Box<dyn Connector>, clock: Box<dyn Clock>) -> Supervisor {
        let stop = Arc::new(Stop::default());
        let (tx, rx) = mpsc::channel();
        let remote = fs.remote().clone();
        {
            let (tx, stop) = (tx.clone(), stop.clone());
            remote.subscribe(move |e| {
                if *e == RemoteEvent::StateChanged(LinkState::Closed) {
                    stop.set();
                    let _ = tx.send(Msg::Stop);
                }
                !stop.is_set()
            });
        }
        let mut worker = Worker {
            remote,
            fs,
            conn: connector,
            clock,
            stop: stop.clone(),
        };
        let thread = thread::Builder::new()
            .name("vr-remote-supervisor".into())
            .spawn(move || worker.run(&rx))
            .map_err(|e| tracing::warn!(error = %e, "could not start the reconnect supervisor"))
            .ok();
        Supervisor { stop, tx, thread }
    }

    /// The user agrees to reconnect a dropped link, or retries after `Failed(GaveUp)` or a
    /// failed launch: one cycle. In every other state it does nothing. A fence refusal is final
    /// for the window.
    pub fn retry(&self) {
        let _ = self.tx.send(Msg::Retry);
    }

    /// Stops the supervisor and waits for its thread (a launch in progress is cancelled).
    pub fn stop(mut self) {
        self.halt();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn halt(&self) {
        self.stop.set();
        let _ = self.tx.send(Msg::Stop);
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.halt();
    }
}

struct Worker {
    remote: Remote,
    fs: RemoteFs,
    conn: Box<dyn Connector>,
    clock: Box<dyn Clock>,
    stop: Arc<Stop>,
}

impl Worker {
    fn run(&mut self, rx: &Receiver<Msg>) {
        while !self.ended() {
            match rx.recv() {
                Err(_) | Ok(Msg::Stop) => return,
                Ok(Msg::Retry) => {
                    if matches!(
                        self.remote.state(),
                        LinkState::Stalled
                            | LinkState::Failed(
                                FailReason::GaveUp | FailReason::Connect(_) | FailReason::Login(_)
                            )
                    ) {
                        self.cycle(rx);
                    }
                }
            }
        }
    }

    fn ended(&self) -> bool {
        self.stop.is_set() || self.remote.state() == LinkState::Closed
    }

    /// Writes the link state unless the supervisor has ended; `false` when it has.
    fn show(&self, s: LinkState) -> bool {
        if self.ended() {
            return false;
        }
        self.remote.set_state(s);
        true
    }

    /// One reconnect cycle. Once halted it writes no state: each write is preceded by a look at
    /// the stop. An answer given again meanwhile belongs to this cycle and is let go.
    fn cycle(&mut self, rx: &Receiver<Msg>) {
        let mut installed = false;
        for (n, wait) in (1..).zip(BACKOFF) {
            if !self.show(LinkState::Reconnecting { n }) {
                return;
            }
            self.clock.wait(wait, &self.stop);
            // A stop taken out here is not lost: its flag is set before it is sent.
            while rx.try_recv().is_ok() {}
            if self.ended() {
                return;
            }
            let next = match self.master_ready() {
                Ok(()) => {
                    let attempt = self.conn.launch(!installed, &self.stop);
                    installed |= attempt.installed;
                    match attempt.result {
                        Ok((session, _)) if self.ended() => {
                            session.close();
                            Next::Stop
                        }
                        Ok((session, info)) => self.adopt(session, &info),
                        Err(e) => judge(e),
                    }
                }
                Err(next) => next,
            };
            match next {
                Next::Done | Next::Stop => return,
                Next::Retry => {}
                Next::Fail(reason) => {
                    self.show(LinkState::Failed(reason));
                    return;
                }
            }
        }
        self.show(LinkState::Failed(FailReason::GaveUp));
    }

    /// The master answers, or was started again; otherwise what the try ends with.
    fn master_ready(&mut self) -> Result<(), Next> {
        if self.conn.master_alive() {
            return Ok(());
        }
        match self.conn.restart_master(&self.stop) {
            Ok(()) => Ok(()),
            Err(FailReason::Connect(e)) => Err(judge(e)),
            Err(reason) => Err(Next::Fail(reason)),
        }
    }

    /// The fence, then the session goes live and the window's state is restored.
    fn adopt(&mut self, session: Session, info: &HostInfo) -> Next {
        if let Err(reason) = check_host(self.remote.info(), info) {
            session.close();
            return Next::Fail(reason);
        }
        let deadline = self.fs.call_deadline();
        let mut ids = Vec::new();
        for root in self.fs.roots() {
            let req = Request::OpenRoot {
                path: root.path.as_os_str().as_bytes().to_vec(),
            };
            match session.call(req, deadline) {
                Ok(Response::Root {
                    root: id,
                    real,
                    dev,
                    ino,
                }) => {
                    let real = PathBuf::from(OsString::from_vec(real));
                    if let Err(reason) = check_root(&root, &real, dev, ino) {
                        session.close();
                        return Next::Fail(reason);
                    }
                    ids.push((root.path.clone(), id));
                }
                // The folder is gone or refused: not the folder the window had open.
                Ok(_) | Err(RemoteError::Rpc(_)) => {
                    session.close();
                    return Next::Fail(FailReason::DifferentFolder);
                }
                Err(e) => {
                    tracing::debug!(error = %e, "re-opening a folder failed");
                    session.close();
                    return Next::Retry;
                }
            }
        }
        if self.ended() {
            session.close();
            return Next::Stop;
        }

        // Ids first, session second: a request reads its root ids after taking the live
        // session (`fs::Live`), so new ids go out only on the new session and old ids only on
        // the dropped one, which refuses them.
        self.fs.adopt_root_ids(&ids);
        self.remote.replace_session(session.clone());
        match self.remote.state() {
            LinkState::Connected => {}
            LinkState::Closed => {
                session.close();
                return Next::Stop;
            }
            // Dropped again already: the next cycle waits for the user.
            LinkState::Stalled | LinkState::Reconnecting { .. } | LinkState::Failed(_) => {
                return Next::Done;
            }
        }
        if let Err(e) = self.fs.rearm_watches() {
            tracing::debug!(error = %e, "re-arming the watches failed");
        }
        let mut changed = self.fs.changed_docs();
        let mut resent = Vec::new();
        for (path, r) in self.fs.resend_lost_saves() {
            match r {
                Ok(Resent::Own(sha256)) => resent.push((path, Some(sha256))),
                Ok(Resent::Other) | Err(DocError::ChangedOnDisk) => changed.push(path),
                Err(e) => {
                    tracing::debug!(error = %e, "a lost save was not sent again");
                    // The link is down again: the next reconnect tells.
                    let down = matches!(&e, DocError::Io(e)
                        if e.kind() == std::io::ErrorKind::NotConnected);
                    if !down {
                        resent.push((path, None));
                    }
                }
            }
        }
        if !changed.is_empty() {
            self.remote.emit(RemoteEvent::FilesChanged(changed));
        }
        if !resent.is_empty() {
            self.remote.emit(RemoteEvent::SavesResent(resent));
        }
        self.remote.emit(RemoteEvent::Reconnected);
        Next::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Step, Violation};
    use crate::testkit;
    use std::sync::atomic::AtomicUsize;

    /// Upper bound for a state the test waits for; a pass is much faster.
    const T: Duration = Duration::from_secs(20);

    /// A clock that never waits (tries follow each other at once).
    struct NoWait;

    impl Clock for NoWait {
        fn wait(&mut self, _d: Duration, _stop: &Stop) {}
    }

    /// A connector whose master answers and whose launches fail: try `halt_at` (from 1) halts the
    /// supervisor, as a window closed during that launch, and answers `last`; every other try
    /// answers a passing timeout.
    struct Scripted {
        halt_at: Option<usize>,
        last: ConnectError,
        launches: Arc<AtomicUsize>,
    }

    impl Scripted {
        fn new(halt_at: Option<usize>, last: ConnectError) -> (Scripted, Arc<AtomicUsize>) {
            let launches = Arc::new(AtomicUsize::new(0));
            let conn = Scripted {
                halt_at,
                last,
                launches: launches.clone(),
            };
            (conn, launches)
        }
    }

    impl Connector for Scripted {
        fn master_alive(&mut self) -> bool {
            true
        }

        fn launch(&mut self, _may_install: bool, stop: &Stop) -> Attempt {
            let n = self.launches.fetch_add(1, Ordering::SeqCst) + 1;
            let e = if self.halt_at == Some(n) {
                stop.set();
                self.last.clone()
            } else {
                ConnectError::Timeout(Step::Starting)
            };
            Attempt {
                result: Err(e),
                installed: false,
            }
        }
    }

    /// The link states in the events received so far.
    fn states(rx: &Receiver<RemoteEvent>) -> Vec<LinkState> {
        rx.try_iter()
            .filter_map(|e| match e {
                RemoteEvent::StateChanged(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    /// Collects link states until `want` comes; panics with what came when it does not in time.
    fn until_state(rx: &Receiver<RemoteEvent>, want: &LinkState) -> Vec<LinkState> {
        let end = Instant::now() + T;
        let mut got = Vec::new();
        while got.last() != Some(want) {
            let left = end.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(RemoteEvent::StateChanged(s)) => got.push(s),
                Ok(_) => {}
                Err(_) => panic!("no {want:?} in time; got {got:?}"),
            }
        }
        got
    }

    /// A place on the in-process helper whose link just dropped (`Stalled`).
    fn dropped() -> (RemoteFs, testkit::ServerHandle, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (remote, handle) = testkit::remote(dir.path());
        let events = remote.events();
        handle.kill();
        until_state(&events, &LinkState::Stalled);
        (RemoteFs::new(remote), handle, dir)
    }

    /// The worker a [`Supervisor`] runs on its thread, here run on the test's own thread.
    fn worker(fs: &RemoteFs, conn: Scripted, stop: Arc<Stop>) -> Worker {
        Worker {
            remote: fs.remote().clone(),
            fs: fs.clone(),
            conn: Box::new(conn),
            clock: Box::new(NoWait),
            stop,
        }
    }

    /// The user agreed `n` times; no other message will come.
    fn agreed(n: usize) -> Receiver<Msg> {
        let (tx, rx) = mpsc::channel();
        for _ in 0..n {
            tx.send(Msg::Retry).unwrap();
        }
        rx
    }

    #[test]
    fn supervisor_on_a_dropped_link_runs_nothing_until_the_user_agrees() {
        let (fs, _handle, _dir) = dropped();
        let events = fs.remote().events();
        let (conn, launches) = Scripted::new(None, ConnectError::NoHasher);
        worker(&fs, conn, Arc::new(Stop::default())).run(&agreed(0));
        assert_eq!(states(&events), Vec::<LinkState>::new());
        assert_eq!(fs.remote().state(), LinkState::Stalled);
        assert_eq!(launches.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn supervisor_runs_one_cycle_for_two_answers_to_one_drop() {
        let (fs, _handle, _dir) = dropped();
        let (conn, launches) = Scripted::new(None, ConnectError::NoHasher);
        worker(&fs, conn, Arc::new(Stop::default())).run(&agreed(2));
        assert_eq!(fs.remote().state(), LinkState::Failed(FailReason::GaveUp));
        assert_eq!(launches.load(Ordering::SeqCst), MAX_TRIES);
    }

    #[test]
    fn supervisor_halted_before_its_thread_runs_writes_no_state() {
        let (fs, _handle, _dir) = dropped();
        let events = fs.remote().events();
        let stop = Arc::new(Stop::default());
        stop.set();
        let (conn, launches) = Scripted::new(None, ConnectError::NoHasher);
        worker(&fs, conn, stop).run(&agreed(1));
        assert_eq!(states(&events), Vec::<LinkState>::new());
        assert_eq!(fs.remote().state(), LinkState::Stalled);
        assert_eq!(launches.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn supervisor_halted_during_a_try_writes_no_later_state() {
        let passing = ConnectError::Timeout(Step::Starting);
        for k in 1..=MAX_TRIES {
            for last in [passing.clone(), ConnectError::NoHasher] {
                let (fs, _handle, _dir) = dropped();
                let events = fs.remote().events();
                let (conn, launches) = Scripted::new(Some(k), last.clone());
                worker(&fs, conn, Arc::new(Stop::default())).run(&agreed(1));
                let shown: Vec<_> = (1..=k as u32)
                    .map(|n| LinkState::Reconnecting { n })
                    .collect();
                assert_eq!(states(&events), shown, "halted at try {k} by {last:?}");
                assert_eq!(launches.load(Ordering::SeqCst), k);
            }
        }
    }

    #[test]
    fn supervisor_started_after_a_halted_one_still_sees_the_drop() {
        let (fs, _handle, _dir) = dropped();
        let events = fs.remote().events();
        let stop = Arc::new(Stop::default());
        stop.set();
        let (old, _) = Scripted::new(None, ConnectError::NoHasher);
        worker(&fs, old, stop).run(&agreed(1));

        let (conn, launches) = Scripted::new(None, ConnectError::NoHasher);
        let sup = Supervisor::start(fs.clone(), Box::new(conn), Box::new(NoWait));
        sup.retry();
        let got = until_state(&events, &LinkState::Failed(FailReason::GaveUp));
        sup.stop();
        assert_eq!(
            got,
            vec![
                LinkState::Reconnecting { n: 1 },
                LinkState::Reconnecting { n: 2 },
                LinkState::Reconnecting { n: 3 },
                LinkState::Failed(FailReason::GaveUp),
            ]
        );
        assert_eq!(launches.load(Ordering::SeqCst), MAX_TRIES);
    }

    fn info() -> HostInfo {
        HostInfo {
            server: "1".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            user: "u".into(),
            uid: 1000,
            host: "h".into(),
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            install_id: [7; 16],
            git: None,
        }
    }

    #[test]
    fn supervisor_host_fence_compares_install_id_and_uid_only() {
        let first = info();
        assert_eq!(check_host(&first, &info()), Ok(()));
        let mut other = info();
        other.install_id[15] ^= 1;
        assert_eq!(check_host(&first, &other), Err(FailReason::DifferentServer));
        let mut other = info();
        other.uid = 0;
        assert_eq!(check_host(&first, &other), Err(FailReason::DifferentServer));
        // Server text is not part of the identity (it is not trusted anyway).
        let mut other = info();
        other.host = "renamed".into();
        other.user = "x".into();
        assert_eq!(check_host(&first, &other), Ok(()));
    }

    #[test]
    fn supervisor_root_fence_compares_path_dev_and_ino() {
        let first = RootInfo {
            id: 1,
            path: "/w".into(),
            dev: 5,
            ino: 9,
        };
        assert_eq!(check_root(&first, Path::new("/w"), 5, 9), Ok(()));
        for (p, d, i) in [("/w", 6, 9), ("/w", 5, 10), ("/v", 5, 9)] {
            assert_eq!(
                check_root(&first, Path::new(p), d, i),
                Err(FailReason::DifferentFolder),
                "{p} {d} {i}"
            );
        }
    }

    #[test]
    fn supervisor_judges_launch_errors() {
        assert_eq!(judge(ConnectError::Cancelled), Next::Stop);
        assert_eq!(judge(ConnectError::AuthNeeded), Next::Retry);
        assert_eq!(judge(ConnectError::MasterGone), Next::Retry);
        assert_eq!(judge(ConnectError::Timeout(Step::Starting)), Next::Retry);
        assert_eq!(judge(ConnectError::HashMismatch), Next::Retry);
        assert_eq!(
            judge(ConnectError::Proto { server: 3 }),
            Next::Fail(FailReason::Version { server: 3 })
        );
        let e = ConnectError::Protocol(Violation::InstallIdRefused);
        assert_eq!(judge(e.clone()), Next::Fail(FailReason::Connect(e)));
        assert_eq!(
            judge(ConnectError::NoHasher),
            Next::Fail(FailReason::Connect(ConnectError::NoHasher))
        );
    }

    #[test]
    fn supervisor_backoff_is_three_tries() {
        assert_eq!(MAX_TRIES, 3);
        assert!(BACKOFF.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(BACKOFF[0], Duration::from_secs(1));
        assert_eq!(*BACKOFF.last().unwrap(), Duration::from_secs(16));
    }

    #[test]
    fn supervisor_restart_reasons_stop_on_login_and_host_key_only() {
        let login = |s| FailReason::Login(s);
        assert_eq!(
            restart_reason(MasterExit::AuthFailed, b""),
            login(LoginStop::AuthFailed)
        );
        assert_eq!(
            restart_reason(MasterExit::HostKeyChanged, b""),
            login(LoginStop::HostKeyChanged)
        );
        assert_eq!(
            restart_reason(MasterExit::HostKeyDnsMismatch, b""),
            login(LoginStop::HostKeyDnsMismatch)
        );
        assert_eq!(
            restart_reason(MasterExit::HostKeyFailed, b""),
            login(LoginStop::HostKeyUnknown)
        );
        assert_eq!(
            restart_reason(MasterExit::ForkedAway, b""),
            login(LoginStop::Other)
        );
        // Passing ends retry within the bounded cycle; the tail is sanitized for Details.
        for exit in [
            MasterExit::Refused,
            MasterExit::Timeout,
            MasterExit::Other(Some(1)),
            MasterExit::Other(None),
        ] {
            let r = restart_reason(exit, b"x\x1b[31m");
            let FailReason::Connect(e) = r else {
                panic!("{exit:?} → {r:?}")
            };
            assert_eq!(judge(e.clone()), Next::Retry, "{exit:?}");
            let ConnectError::Ssh { tail, .. } = e else {
                panic!("{exit:?}")
            };
            assert!(!tail.contains('\x1b'), "{tail:?}");
        }
    }
}
