//! The window's saved connections and their attempts (free functions on `&mut App`).
//!
//! A connect runs [`attempt::run`] on a worker thread; [`tick`] reads its messages, answers the
//! master's askpass questions and turns the end of an attempt into a connection state, an SSH
//! place or a test result. Secrets: one secret per attempt, only to the password or passphrase
//! prompt the connection's sign-in kind expects, from the keyring only when its binding digest
//! matches the entry. A secret typed into the secret dialog is stored only after the login
//! succeeded; one the keyring did not take stays in memory for this run, checked against the
//! entry's binding digest at each use and dropped when ssh rejects it.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use vr_remote::error::Step;
use vr_remote::ssh::master::{MasterAuth, MasterExit, host_key_dns_mismatch};

use super::askpass::{Decision, GHost, Grants, PromptClass, Refusal};
use super::attempt::{
    self, Backend, Ended, IdLock, Job, MasterBackend, MasterHandle, Msg, OwnLinesNow, Question,
    Questions, Reached, Reply,
};
use super::connector::{
    Connectors, HeldCopy, Masters, Restarter, SharedHeld, SharedStop, SshConnectors,
};
use super::model::{
    AskWhy, AuthKind, Busy, ConnEvent, ConnId, ConnState, Fail, NoticeKind, Rejected,
    SavedConnection, Secret, SecretKind, SecretStore, Started, StoreError, StoreKind, StoredSecret,
    TermId, TestOk,
};
use super::secret_store::{self, GrantError};
use super::store::{SaveError, Store};
use crate::app::App;
use crate::i18n::{self, Lang};
use crate::places::PlaceId;
use crate::remote::connect::{Link, PlanRequest};
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::scripts::InstallDir;

/// How long the host key question waits for an answer.
pub const HOST_KEY_WAIT: Duration = Duration::from_secs(120);

/// The registry of one window.
pub struct Registry {
    pub(super) conns: Vec<ConnView>,
    tests: Vec<TestRun>,
    pub(super) events: Vec<ConnEvent>,
    next_attempt: u64,
    pub(super) backend: Arc<dyn Backend>,
    /// The keyring, opened by the first keyring worker that needs it.
    pub(super) secrets: Arc<OnceLock<Arc<dyn SecretStore>>>,
    /// The reconnect connectors of the connections that come up.
    connectors: Arc<dyn Connectors>,
    /// The lifecycle's own work (its first pass, secret deletions; [`super::lifecycle`]).
    pub(super) life: super::lifecycle::LifeWork,
    /// Each connection lock this window took ([`IdLock::held_mark`]): one still alive is held here,
    /// by an attempt, a test, a connection that is up or the end of one on a worker.
    own_locks: Vec<(ConnId, Weak<()>)>,
}

impl Default for Registry {
    fn default() -> Registry {
        Registry {
            conns: Vec::new(),
            tests: Vec::new(),
            events: Vec::new(),
            next_attempt: 1,
            backend: Arc::new(MasterBackend),
            secrets: Arc::new(OnceLock::new()),
            connectors: Arc::new(SshConnectors),
            life: super::lifecycle::LifeWork::default(),
            own_locks: Vec::new(),
        }
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("conns", &self.conns)
            .field("tests", &self.tests.len())
            .field("events", &self.events)
            .finish_non_exhaustive()
    }
}

/// One saved connection as the window sees it.
pub struct ConnView {
    pub entry: SavedConnection,
    pub state: ConnState,
    pub tabs: Vec<TermId>,
    attempt: Option<Attempt>,
    /// A secret the keyring did not take, for this run only.
    held: Option<Held>,
    /// Automatic connects are refused until the user connects.
    pub(super) automation_stopped: bool,
    /// The masters, link and lock of a connection that is up.
    pub(super) live: Option<LiveConn>,
    /// A typed secret on its way into the keyring.
    storing: Option<Storing>,
    /// Removed while an attempt still ran: the view goes once the attempt ended.
    pub(super) gone: bool,
    /// The place the next connection of this id takes again (a retry after a login stop, or after
    /// an Edit of a connection whose place was kept).
    refill: Option<PlaceId>,
    /// A connect that waits for this window's own end of the connection to let the lock go
    /// (a Connect right after Disconnect): it shows Connecting and starts at the [`tick`] after.
    queued: Option<Started>,
    /// The entry the last connect used, `None` while one waits ([`ConnView::shown`]).
    tried: Option<Arc<SavedConnection>>,
}

impl std::fmt::Debug for ConnView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnView")
            .field("id", &self.entry.id)
            .field("state", &self.state)
            .field("tabs", &self.tabs)
            .field("attempt", &self.attempt.as_ref().map(|a| a.n))
            .field("held", &self.held.is_some())
            .field("automation_stopped", &self.automation_stopped)
            .field("live", &self.live.is_some())
            .field("queued", &self.queued)
            .finish()
    }
}

impl ConnView {
    fn new(entry: SavedConnection) -> ConnView {
        ConnView {
            entry,
            state: ConnState::Idle,
            tabs: Vec::new(),
            attempt: None,
            held: None,
            automation_stopped: false,
            live: None,
            storing: None,
            gone: false,
            refill: None,
            queued: None,
            tried: None,
        }
    }

    /// An attempt runs.
    pub fn busy(&self) -> bool {
        self.attempt.is_some()
    }

    /// The entry the screens name this connection by: the server and sign-in it is up with, or
    /// its running or failed connect used, under the saved name (an Edit is used, and named, from
    /// the next connect).
    pub fn shown(&self) -> Cow<'_, SavedConnection> {
        let used = match (&self.live, &self.state) {
            (Some(live), _) => Some(&live.entry),
            (None, ConnState::Busy(_) | ConnState::Failed { .. }) => self.tried.as_deref(),
            _ => None,
        };
        match used {
            Some(used) if !same_link(used, &self.entry) => Cow::Owned(SavedConnection {
                name: self.entry.name.clone(),
                ..used.clone()
            }),
            _ => Cow::Borrowed(&self.entry),
        }
    }

    /// The entry's server or sign-in changed since the connection that is up was made.
    pub(super) fn edited(&self) -> bool {
        (self.live.as_ref()).is_some_and(|l| !same_link(&l.entry, &self.entry))
    }

    /// Automatic connects are refused until the user connects.
    pub fn automation_stopped(&self) -> bool {
        self.automation_stopped
    }

    /// A secret is kept in memory for this run.
    pub fn holds_secret(&self) -> bool {
        self.held.is_some()
    }

    /// The masters, link and lock of a connection that is up, taken out to be ended: its restarts
    /// get no held secret from then on.
    pub fn take_live(&mut self) -> Option<LiveConn> {
        let live = self.live.take();
        if let Some(l) = &live {
            *super::connector::lock(&l.held) = None;
        }
        live
    }

    /// Drops the in-memory secret (an edit of the entry's binding fields, a removal, a rejected
    /// login, a Disconnect), also the copy the live connection's restarts read; a typed secret
    /// whose keyring write still runs is not held when the keyring refuses it.
    pub fn drop_held(&mut self) {
        self.held = None;
        if let Some(st) = &mut self.storing {
            st.hold = false;
        }
        if let Some(live) = &self.live {
            *super::connector::lock(&live.held) = None;
        }
    }

    /// Forgets the place a new connect would take again (that place leaves the window).
    pub(super) fn take_refill(&mut self) -> Option<PlaceId> {
        self.refill.take()
    }

    /// An attempt runs (internal: [`ConnView::busy`] for the screen).
    pub(super) fn has_attempt(&self) -> bool {
        self.attempt.is_some()
    }

    /// A typed secret is on its way into the keyring.
    pub(super) fn storing(&self) -> bool {
        self.storing.is_some()
    }

    /// A connect waits for this window's own end of the connection ([`ConnView::queued`]).
    pub(super) fn queued(&self) -> bool {
        self.queued.is_some()
    }

    /// Holds `secret` for this run as a keyring refusal would (tests).
    #[cfg(test)]
    pub(crate) fn hold(&mut self, kind: SecretKind, secret: Secret) {
        self.held = Some(Held {
            kind,
            binding: secret_store::binding(&self.entry, kind),
            secret,
        });
    }
}

/// What a connection that is up owns besides its place: its masters (the current one last, one
/// more after each restart), how to reach them, the lock that keeps the connection in this
/// window, the install folder of its own connect (what a removal cleans up on the server,
/// SEC-R1), the place it became, the entry it was made with (an Edit applies at the next
/// connect) and the held secret its restarts read.
pub struct LiveConn {
    pub masters: Masters,
    pub link: Link,
    pub lock: Option<IdLock>,
    pub install_dir: InstallDir,
    pub place: PlaceId,
    pub entry: SavedConnection,
    pub held: SharedHeld,
    /// Written by the [`Restarter`].
    pub last: SharedStop,
}

impl LiveConn {
    /// Ends every master, newest first (each: `-O exit`, then its process group, then its
    /// socket folder), removes the connection's socket folder whatever the list held, then
    /// lets the lock go: last, so no other window takes the connection while a master of it
    /// still runs. Blocking: runs on a worker.
    pub fn end(self) {
        let LiveConn {
            masters,
            link,
            lock,
            ..
        } = self;
        end_masters(&masters, &link);
        remove_own_folder(&link);
        drop(lock);
    }
}

/// Ends the masters in `masters`, newest first.
pub(super) fn end_masters(masters: &Masters, link: &Link) {
    let all = std::mem::take(&mut *super::connector::lock(masters));
    for m in all.into_iter().rev() {
        m.end(link);
    }
}

/// Removes the connection's own control socket folder once its listed masters ended (a master
/// that died and was let go, or a restart master that never came up, is not in the list and
/// leaves the folder behind, SEC-S2-14). Blocking: runs on a worker.
pub(super) fn remove_own_folder(link: &Link) {
    link.cm.close_left(&link.ep);
}

struct Held {
    kind: SecretKind,
    binding: [u8; 32],
    secret: Secret,
}

impl Held {
    /// The copy a live connection's restarts read.
    fn copy(&self) -> HeldCopy {
        HeldCopy {
            kind: self.kind,
            binding: self.binding,
            secret: Secret::new(self.secret.expose().to_vec()),
        }
    }
}

struct Storing {
    kind: SecretKind,
    binding: [u8; 32],
    rx: Receiver<Stored>,
    /// A refused secret is held for this run; `false` once the held secret was dropped while the
    /// write ran ([`ConnView::drop_held`]).
    hold: bool,
}

enum Stored {
    Kept,
    Refused(Secret),
    /// Another window removed the entry meanwhile, so the secret was taken back.
    Removed {
        deleted: bool,
    },
}

struct TestRun {
    form: u64,
    entry: SavedConnection,
    attempt: Attempt,
}

/// How a host key question ended without a yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostKeyEnd {
    Refused,
    TimedOut,
}

struct KeyAnswer {
    store: StoreKind,
    result: Result<Option<Secret>, GrantError>,
}

/// The UI side of one running attempt.
struct Attempt {
    n: u64,
    /// The entry this attempt connects with; the view's entry takes an Edit saved meanwhile.
    entry: Arc<SavedConnection>,
    started: Started,
    test: bool,
    lock: Option<IdLock>,
    /// The helper options a connection that comes up reconnects with (its own connect's).
    reconnect: Option<ConnectOptions>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Msg>,
    steps: Receiver<Step>,
    state_dir: PathBuf,
    cm_dir: Option<PathBuf>,
    questions: Option<Box<dyn Questions>>,
    registered: bool,
    /// The grant policy of this attempt (SEC-S2-16, SEC-S2-17, SEC-S2-19).
    grants: Grants,
    /// ssh's own names for the target, once the master read its config.
    names: Option<GHost>,
    /// Reads ssh's own lines of the master so far, once it runs.
    own_lines: Option<OwnLinesNow>,
    /// The secret given to this attempt's master (at most one).
    granted: Option<SecretKind>,
    /// A copy of the secret the user typed, stored once the login succeeds.
    typed: Option<Secret>,
    /// A test's secret from the form, given first.
    given: Option<Secret>,
    host_key: Option<(Box<dyn Reply>, Instant)>,
    host_key_end: Option<HostKeyEnd>,
    secret_wait: Option<(SecretKind, Box<dyn Reply>)>,
    keyring: Option<Receiver<KeyAnswer>>,
    /// What a question decided about the failure; the first one wins, except a jump host's
    /// refusal, which a later prompt of the master itself replaces ([`on_question`]).
    verdict: Option<(Fail, Option<String>)>,
    keeps_host_keys: bool,
    /// The user stopped it or dismissed its dialog: it ends as Idle.
    dismissed: bool,
    /// The failure a dismissed secret question ends as instead of Idle: the keyring was locked
    /// or held a secret bound to another entry when the user was asked.
    cancelled_as: Option<Fail>,
    /// A test whose form closed: it ends without a result.
    form_gone: bool,
}

impl Attempt {
    fn set_verdict(&mut self, fail: Fail, details: Option<String>) {
        if self.verdict.is_none() {
            self.verdict = Some((fail, details));
        }
    }

    /// Answers every open question with a refusal.
    fn refuse_open(&mut self) {
        if let Some((reply, _)) = self.host_key.take() {
            let _ = reply.refuse();
        }
        if let Some((_, reply)) = self.secret_wait.take() {
            let _ = reply.refuse();
        }
        self.keyring = None;
    }

    /// Stops listening for questions (the askpass socket goes) and, when the master is gone,
    /// removes the attempt's control socket folder.
    fn close(&mut self, master_gone: bool) {
        self.refuse_open();
        self.questions = None;
        if master_gone && let Some(dir) = self.cm_dir.take() {
            attempt::remove_cm_dir(&dir);
        }
    }
}

/// How an attempt ended.
enum Done {
    Connected(Box<Reached>),
    Tested,
    Failed(Ended),
    Stopped,
}

/// What a step of an attempt may change outside it.
struct Ctx<'a> {
    /// The entry the attempt connects with.
    entry: &'a SavedConnection,
    /// The entry as it is saved now (an Edit saved while the attempt runs).
    current: &'a SavedConnection,
    state: Option<&'a mut ConnState>,
    held: Option<&'a mut Option<Held>>,
    storing: Option<&'a mut Option<Storing>>,
    events: &'a mut Vec<ConnEvent>,
    secrets: &'a Arc<OnceLock<Arc<dyn SecretStore>>>,
    lang: Lang,
}

impl Ctx<'_> {
    fn busy(&mut self, busy: Busy) {
        if let Some(state) = self.state.as_deref_mut() {
            let next = ConnState::Busy(busy);
            if *state != next {
                *state = next;
                self.events.push(ConnEvent::State(self.entry.id));
            }
        }
    }
}

struct Spawned {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Msg>,
    steps: Receiver<Step>,
}

impl Registry {
    /// Runs the attempts started after this call on `backend`.
    pub fn set_backend(&mut self, backend: Arc<dyn Backend>) {
        self.backend = backend;
    }

    /// Builds the reconnect connectors of connections that come up after this call with
    /// `connectors`.
    pub fn set_connectors(&mut self, connectors: Arc<dyn Connectors>) {
        self.connectors = connectors;
    }

    /// Uses `store` as the keyring instead of opening the machine's own.
    pub fn set_secret_store(&mut self, store: Arc<dyn SecretStore>) {
        let cell = OnceLock::new();
        let _ = cell.set(store);
        self.secrets = Arc::new(cell);
    }

    /// The saved connections as the store lists them: a view whose id is not in `entries` and
    /// that is not in use goes, a new id comes in Idle, an entry takes its new fields, also while
    /// it connects or is up (a running attempt and a live connection keep the entry they were
    /// started with; the next connect uses the new one). A change of its binding fields drops
    /// the in-memory secret, the live connection's copy included.
    pub fn set_entries(&mut self, entries: Vec<SavedConnection>) {
        self.conns.retain(|v| {
            entries.iter().any(|e| e.id == v.entry.id) || v.attempt.is_some() || v.live.is_some()
        });
        for entry in entries {
            match self.conns.iter_mut().find(|v| v.entry.id == entry.id) {
                Some(v) => {
                    let stale =
                        |kind: SecretKind, b: [u8; 32]| secret_store::binding(&entry, kind) != b;
                    let live_stale = v.live.as_ref().is_some_and(|l| {
                        let held = super::connector::lock(&l.held);
                        held.as_ref().is_some_and(|h| stale(h.kind, h.binding))
                    });
                    if live_stale || v.held.as_ref().is_some_and(|h| stale(h.kind, h.binding)) {
                        v.drop_held();
                    }
                    v.entry = entry;
                }
                None => self.conns.push(ConnView::new(entry)),
            }
        }
    }

    pub fn list(&self) -> &[ConnView] {
        &self.conns
    }

    pub fn get_mut(&mut self, id: &ConnId) -> Option<&mut ConnView> {
        self.conns.iter_mut().find(|v| v.entry.id == *id)
    }

    /// Connections up or connecting, tests included.
    fn live_count(&self) -> usize {
        self.conns
            .iter()
            .filter(|v| v.attempt.is_some() || v.live.is_some())
            .count()
            + self.tests.len()
    }

    /// Connection `id` is connecting, up or being tested in this window.
    fn in_use(&self, id: &ConnId) -> bool {
        self.conns.iter().any(|v| {
            v.entry.id == *id
                && (v.attempt.is_some()
                    || v.live.is_some()
                    || matches!(v.state, ConnState::Connected { .. }))
        }) || self.testing(id)
    }

    /// A test of connection `id` runs.
    fn testing(&self, id: &ConnId) -> bool {
        self.tests.iter().any(|r| r.entry.id == *id)
    }

    /// This window still holds the lock of connection `id` (an end of it on a worker, when
    /// nothing else of it runs here).
    fn holds_lock(&self, id: &ConnId) -> bool {
        (self.own_locks.iter()).any(|(i, w)| i == id && w.strong_count() > 0)
    }

    /// Records `lock` of connection `id` as taken by this window; locks let go are forgotten.
    fn took_lock(&mut self, id: ConnId, lock: &IdLock) {
        self.own_locks.retain(|(_, w)| w.strong_count() > 0);
        self.own_locks.push((id, lock.held_mark()));
    }

    fn start(&mut self, job_of: impl FnOnce(u64) -> Job) -> Option<(u64, Spawned)> {
        let n = self.next_attempt;
        self.next_attempt += 1;
        let job = job_of(n);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (steps_tx, steps) = mpsc::channel();
        let backend = self.backend.clone();
        let flag = cancel.clone();
        thread::Builder::new()
            .name("vr-ide-ssh-attempt".into())
            .spawn(move || attempt::run(&*backend, job, &flag, &tx, steps_tx))
            .ok()?;
        Some((n, Spawned { cancel, rx, steps }))
    }

    /// One pass over every attempt. Returns the connections that came up, for [`tick`] to
    /// place.
    fn pump(&mut self, lang: Lang, now: Instant) -> Vec<Up> {
        let mut reached = Vec::new();
        let Registry {
            conns,
            tests,
            events,
            secrets,
            ..
        } = self;
        for view in conns.iter_mut() {
            pump_storing(view, events);
            let Some(mut a) = view.attempt.take() else {
                continue;
            };
            let used = a.entry.clone();
            let ConnView {
                entry,
                state,
                held,
                storing,
                ..
            } = &mut *view;
            let mut ctx = Ctx {
                entry: &used,
                current: entry,
                state: Some(state),
                held: Some(held),
                storing: Some(storing),
                events,
                secrets,
                lang,
            };
            match step(&mut a, &mut ctx, now) {
                None => view.attempt = Some(a),
                Some(Done::Connected(r)) if a.dismissed => {
                    // The stop came after the worker's last check: the stop wins.
                    a.close(false);
                    let Reached {
                        master,
                        link,
                        remote,
                        ..
                    } = *r;
                    end_on_worker(Some(remote), vec![master], link, a.lock.take());
                    view.state = ConnState::Idle;
                    events.push(ConnEvent::State(view.entry.id));
                }
                Some(Done::Connected(r)) => {
                    a.close(false);
                    reached.push(Up {
                        id: view.entry.id,
                        entry: used,
                        reached: r,
                        lock: a.lock.take(),
                        opts: a.reconnect.take(),
                    });
                }
                Some(done) => finish_conn(view, a, done, lang, events),
            }
        }
        let mut i = 0;
        while i < tests.len() {
            let run = &mut tests[i];
            let mut ctx = Ctx {
                entry: &run.entry,
                current: &run.entry,
                state: None,
                held: None,
                storing: None,
                events,
                secrets,
                lang,
            };
            match step(&mut run.attempt, &mut ctx, now) {
                None => i += 1,
                Some(done) => {
                    let run = tests.remove(i);
                    finish_test(run, done, lang, events);
                }
            }
        }
        reached
    }
}

/// The `Busy` state a helper start step shows.
fn busy_of(step: &Step) -> Option<Busy> {
    let percent = |a: u64, b: u64| {
        a.min(b)
            .saturating_mul(100)
            .checked_div(b)
            .map_or(0, |p| u8::try_from(p).unwrap_or(100))
    };
    match *step {
        Step::Downloading { got, total } => Some(Busy::Copying {
            percent: percent(got, total),
        }),
        Step::Uploading { sent, total } => Some(Busy::Copying {
            percent: percent(sent, total),
        }),
        Step::Locating | Step::Probing | Step::Starting => Some(Busy::StartingHelper),
        Step::Ready => None,
    }
}

/// One pass of one attempt: progress, then the worker's messages, then the questions of its
/// master (registered before the first poll), then a keyring answer. `Some`: it ended.
fn step(a: &mut Attempt, ctx: &mut Ctx<'_>, now: Instant) -> Option<Done> {
    while let Ok(s) = a.steps.try_recv() {
        if let Some(b) = busy_of(&s) {
            ctx.busy(b);
        }
    }
    loop {
        match a.rx.try_recv() {
            Ok(Msg::Planned { cm_dir }) => a.cm_dir = Some(cm_dir),
            Ok(Msg::Questions(q)) => a.questions = Some(q),
            Ok(Msg::Spawned {
                pid,
                keeps_host_keys,
                names,
                own_lines,
            }) => {
                a.keeps_host_keys = keeps_host_keys;
                a.own_lines = Some(own_lines);
                if let Some(q) = a.questions.as_mut() {
                    q.register(pid, a.n, ctx.entry, &names);
                    a.registered = true;
                }
                a.names = Some(names);
            }
            Ok(Msg::Up) => on_up(a, ctx),
            Ok(Msg::Connected(r)) => return Some(Done::Connected(r)),
            Ok(Msg::Tested) => return Some(Done::Tested),
            Ok(Msg::Failed(e)) => return Some(Done::Failed(e)),
            Ok(Msg::Stopped) => return Some(Done::Stopped),
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                return Some(Done::Failed(Ended::Askpass(std::io::Error::other(
                    "the attempt's worker ended",
                ))));
            }
        }
    }
    if a.registered {
        let asked = a.questions.as_mut().map(|q| q.poll()).unwrap_or_default();
        for q in asked {
            on_question(a, ctx, q, now);
        }
    }
    if let Some(rx) = &a.keyring {
        let answer = match rx.try_recv() {
            Ok(ans) => Some(ans),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(KeyAnswer {
                store: StoreKind::None,
                result: Err(GrantError::Store(StoreError::Absent)),
            }),
        };
        if let Some(ans) = answer {
            a.keyring = None;
            on_keyring(a, ctx, ans);
        }
    }
    if let Some((_, since)) = &a.host_key
        && now.saturating_duration_since(*since) >= HOST_KEY_WAIT
        && let Some((reply, _)) = a.host_key.take()
    {
        let _ = reply.refuse();
        a.host_key_end = Some(HostKeyEnd::TimedOut);
        ctx.busy(Busy::Connecting);
    }
    None
}

/// The login succeeded: a secret the user typed goes into the keyring, on a worker. An attempt
/// the user stopped (Stop, Disconnect, Remove) stores nothing, nor one whose entry was edited
/// since in a binding field: the secret belongs to neither the saved entry nor a connection
/// that stays (SEC-S2-9, SEC-S2-10).
fn on_up(a: &mut Attempt, ctx: &mut Ctx<'_>) {
    if a.test || a.dismissed {
        a.typed = None;
        return;
    }
    ctx.busy(Busy::StartingHelper);
    let (Some(secret), Some(kind)) = (a.typed.take(), a.granted) else {
        return;
    };
    let binding = secret_store::binding(ctx.entry, kind);
    if binding != secret_store::binding(ctx.current, kind) {
        return;
    }
    let Some(storing) = ctx.storing.as_deref_mut() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let secrets = ctx.secrets.clone();
    let id = ctx.entry.id;
    let state_dir = a.state_dir.clone();
    let spawned = thread::Builder::new()
        .name("vr-ide-keyring-store".into())
        .spawn(move || {
            let store = secrets.get_or_init(secret_store::open).clone();
            let stored = StoredSecret { binding, secret };
            let file = Store::new(&state_dir);
            let put = store.set(&id, kind, &stored);
            let removed = match &put {
                Ok(()) => {
                    let flagged = file.set_secret_flag(id, kind, true);
                    matches!(flagged, Err(SaveError::Gone))
                }
                // The keyring may have stored it all the same.
                Err(StoreError::Timeout | StoreError::Other(_)) => {
                    file.load().is_ok_and(|now| now.get(&id).is_none())
                }
                Err(_) => false,
            };
            let back = match put {
                _ if removed => Stored::Removed {
                    deleted: secret_store::take_back(&*store, &file, &id, kind),
                },
                Ok(()) => Stored::Kept,
                Err(_) => Stored::Refused(stored.secret),
            };
            let _ = tx.send(back);
        });
    if spawned.is_ok() {
        *storing = Some(Storing {
            kind,
            binding,
            rx,
            hold: true,
        });
    }
}

/// A typed secret's trip into the keyring ended: stored, or kept in memory for this run while
/// the entry still has the binding it was typed for and the held secret was not dropped while
/// the write ran (Disconnect, Remove, a rejection, a binding Edit). A kept secret also goes to
/// the restarts of the live connection when that connection was made with the same binding
/// (D-SSH2-88); one of another binding never reaches them (SEC-S2-9).
fn pump_storing(view: &mut ConnView, events: &mut Vec<ConnEvent>) {
    let Some(st) = &view.storing else {
        return;
    };
    match st.rx.try_recv() {
        Ok(Stored::Removed { deleted: true }) => view.storing = None,
        Ok(end @ (Stored::Kept | Stored::Removed { .. })) => {
            match st.kind {
                SecretKind::Password => view.entry.has_password = true,
                SecretKind::Passphrase => view.entry.has_passphrase = true,
            }
            view.storing = None;
            // This window's own Remove tells the deletions that failed itself.
            if matches!(end, Stored::Removed { .. }) && !view.gone {
                let kind = NoticeKind::SecretNotDeleted;
                events.push(ConnEvent::Notice(kind, view.entry.id));
            }
        }
        Ok(Stored::Refused(secret)) => {
            if st.hold && st.binding == secret_store::binding(&view.entry, st.kind) {
                let held = Held {
                    kind: st.kind,
                    binding: st.binding,
                    secret,
                };
                if let Some(live) = &view.live
                    && secret_store::binding(&live.entry, held.kind) == held.binding
                {
                    *super::connector::lock(&live.held) = Some(held.copy());
                }
                view.held = Some(held);
            }
            view.storing = None;
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => view.storing = None,
    }
}

/// The secret kind the entry's sign-in expects, if any.
pub(super) fn expected_kind(auth: &AuthKind) -> Option<SecretKind> {
    match auth {
        AuthKind::Default => None,
        AuthKind::Password => Some(SecretKind::Password),
        AuthKind::Key { .. } => Some(SecretKind::Passphrase),
    }
}

fn give(a: &mut Attempt, ctx: &mut Ctx<'_>, kind: SecretKind, reply: Box<dyn Reply>, s: Secret) {
    let _ = reply.secret(s);
    a.granted = Some(kind);
    ctx.busy(Busy::Connecting);
}

/// One question of the master: the attempt's [`Grants`] decide, this turns the decision into an
/// answer, a dialog or the failure the attempt shows.
fn on_question(a: &mut Attempt, ctx: &mut Ctx<'_>, q: Question, now: Instant) {
    if q.attempt != a.n {
        let _ = q.reply.refuse();
        return;
    }
    // A prompt of the master itself shows that the jump connection is up: a jump host's refused
    // prompt is then not why the attempt ends, and the master's own failure is the one shown.
    if q.class != PromptClass::JumpHost
        && matches!(a.verdict, Some((Fail::NeedsInput { jump: true }, _)))
    {
        a.verdict = None;
    }
    let why = match a.grants.decide(&q.class) {
        Decision::Secret(kind) => return on_secret_question(a, ctx, kind, q.reply),
        Decision::AskHostKey {
            key_type,
            fingerprint,
        } => {
            // A non-matching SSHFP record gives the same question as no record; ssh wrote its
            // warning to its own lines before askpass started (D-SSH2-79). Only those are read:
            // the master's stderr may hold a jump host's banner with the same lines (FR-BANNER).
            if a.own_lines
                .as_ref()
                .is_some_and(|read| host_key_dns_mismatch(&read()))
            {
                let _ = q.reply.refuse();
                a.set_verdict(Fail::HostKeyDnsMismatch, None);
                return;
            }
            a.host_key = Some((q.reply, now));
            ctx.busy(Busy::HostKey);
            ctx.events.push(ConnEvent::AskHostKey {
                id: ctx.entry.id,
                attempt: a.n,
                key_type,
                fingerprint,
            });
            return;
        }
        Decision::Refuse(why) => why,
    };
    let _ = q.reply.refuse();
    match why {
        Refusal::OtherBuild => {
            let text = i18n::t(ctx.lang, "ssh_attempt.restart");
            a.set_verdict(attempt::helper_failed(text), None);
        }
        // A prompt the IDE cannot answer (a one-time code after the password, a menu): the
        // attempt needs the user's terminal, also after a granted secret.
        Refusal::NotAsked => a.set_verdict(Fail::NeedsInput { jump: false }, None),
        // A jump host's prompt: only the saved host's own prompts are answered (SEC-S2-19).
        Refusal::JumpHost => a.set_verdict(Fail::NeedsInput { jump: true }, None),
        // A secret prompt the connection's sign-in never answers: unless a secret was given,
        // whose rejection is then the failure shown, it needs the user's terminal.
        Refusal::DefaultAuth | Refusal::WrongSecret => {
            if a.granted.is_none() {
                a.set_verdict(Fail::NeedsInput { jump: false }, None);
            }
        }
        // ssh asks again after a rejected answer: one secret per attempt.
        Refusal::SecondSecret => {}
        Refusal::HostKeyNotUserStarted => a.set_verdict(Fail::HostKeyUnknown, None),
        Refusal::HostKeyAfterSecret | Refusal::SecondHostKey => {
            a.set_verdict(Fail::HostKeyCheckFailed, None);
        }
    }
}

/// The secret [`Grants`] allowed for a password or passphrase prompt: the form's, a held one
/// with the entry's binding, else the keyring's. A kind other than the one the saved entry's
/// sign-in expects, or a binding of the attempt's entry that differs from the saved entry's
/// (an Edit saved while the attempt runs), gets nothing.
fn on_secret_question(a: &mut Attempt, ctx: &mut Ctx<'_>, kind: SecretKind, reply: Box<dyn Reply>) {
    if expected_kind(&ctx.current.auth) != Some(kind) || edited_since(ctx, kind) {
        let _ = reply.refuse();
        a.set_verdict(Fail::Edited, None);
        return;
    }
    if let Some(s) = a.given.take() {
        return give(a, ctx, kind, reply, s);
    }
    let binding = secret_store::binding(ctx.entry, kind);
    if let Some(held) = ctx.held.as_deref_mut() {
        match held {
            Some(h) if h.kind == kind && h.binding == binding => {
                let copy = Secret::new(h.secret.expose().to_vec());
                return give(a, ctx, kind, reply, copy);
            }
            Some(h) if h.kind == kind => *held = None,
            _ => {}
        }
    }
    ask_keyring(a, ctx, kind, reply);
}

/// The saved entry was edited since the attempt started in a field the `kind` secret is bound to
/// (an Edit saved while it runs): the attempt gets no secret and nobody is asked for one, so no
/// dialog names a host the attempt does not contact (CWE-451, SEC-S2-9).
fn edited_since(ctx: &Ctx<'_>, kind: SecretKind) -> bool {
    secret_store::binding(ctx.entry, kind) != secret_store::binding(ctx.current, kind)
}

/// Looks the secret up on a keyring worker. A test never deletes a mismatched secret: the
/// form's entry may not be saved yet. A connect never deletes one bound to the entry saved now
/// (another window's Edit not read yet, [`secret_store::grant_current`]).
fn ask_keyring(a: &mut Attempt, ctx: &mut Ctx<'_>, kind: SecretKind, reply: Box<dyn Reply>) {
    let (tx, rx) = mpsc::channel();
    let secrets = ctx.secrets.clone();
    let entry = ctx.entry.clone();
    let test = a.test;
    let state_dir = a.state_dir.clone();
    let spawned = thread::Builder::new()
        .name("vr-ide-keyring-grant".into())
        .spawn(move || {
            let store = secrets.get_or_init(secret_store::open).clone();
            let result = if test {
                peek(&*store, &entry, kind)
            } else {
                secret_store::grant_current(&*store, &entry, kind, Some(&state_dir))
            };
            let _ = tx.send(KeyAnswer {
                store: store.kind(),
                result,
            });
        });
    if spawned.is_err() {
        let _ = reply.refuse();
        a.set_verdict(Fail::NoKeyring, None);
        return;
    }
    a.keyring = Some(rx);
    a.secret_wait = Some((kind, reply));
    ctx.busy(Busy::Keyring);
}

/// The stored secret if its binding matches, without deleting a mismatch.
fn peek(
    store: &dyn SecretStore,
    entry: &SavedConnection,
    kind: SecretKind,
) -> Result<Option<Secret>, GrantError> {
    match store.get(&entry.id, kind).map_err(GrantError::Store)? {
        None => Ok(None),
        Some(s) if s.binding == secret_store::binding(entry, kind) => Ok(Some(s.secret)),
        Some(_) => Err(GrantError::Mismatch {
            kind,
            delete_error: None,
        }),
    }
}

/// The keyring answered: its secret goes to the master; without one, the user is asked, and
/// an automatic connect refuses and stops. A secret bound to a newer saved entry, or an Edit of a
/// binding field saved while the keyring answered, means this attempt's entry is not the saved
/// one any more: nothing is given and nobody is asked.
fn on_keyring(a: &mut Attempt, ctx: &mut Ctx<'_>, ans: KeyAnswer) {
    let Some((kind, reply)) = a.secret_wait.take() else {
        return;
    };
    if edited_since(ctx, kind) || matches!(ans.result, Err(GrantError::Newer { .. })) {
        let _ = reply.refuse();
        a.set_verdict(Fail::Edited, None);
        return ctx.busy(Busy::Connecting);
    }
    let why = match (&ans.result, ans.store) {
        (Err(GrantError::Mismatch { .. }), _) => AskWhy::KeyringAfterMismatch,
        (Err(GrantError::Store(StoreError::Locked)), _) => AskWhy::Locked,
        (_, StoreKind::SecretService | StoreKind::SessionKeyring) => AskWhy::Session,
        (_, StoreKind::RunKeyring | StoreKind::None) => AskWhy::Run,
    };
    let fail = match &ans.result {
        Ok(Some(_)) => None,
        Ok(None) => Some(Fail::NeedsInput { jump: false }),
        Err(GrantError::Mismatch { kind, .. }) => Some(Fail::SecretMismatch(*kind)),
        Err(GrantError::Newer { .. }) => Some(Fail::Edited),
        Err(GrantError::Store(StoreError::Absent)) => Some(Fail::NoKeyring),
        Err(GrantError::Store(_)) => Some(Fail::KeyringLocked),
    };
    match (ans.result, fail) {
        (Ok(Some(secret)), _) => give(a, ctx, kind, reply, secret),
        (_, Some(fail)) if a.started == Started::User => {
            a.cancelled_as = match why {
                AskWhy::Locked | AskWhy::KeyringAfterMismatch => Some(fail),
                _ => None,
            };
            a.secret_wait = Some((kind, reply));
            ctx.busy(Busy::Connecting);
            ctx.events.push(ConnEvent::AskSecret {
                id: ctx.entry.id,
                attempt: a.n,
                kind,
                why,
            });
        }
        (_, fail) => {
            let _ = reply.refuse();
            a.set_verdict(fail.unwrap_or(Fail::KeyringLocked), None);
        }
    }
}

/// The failure an ended attempt shows, or `None` when it ends as Idle (stopped by the user, a
/// refused or unanswered host key question), with the notice to show.
fn outcome(
    a: &mut Attempt,
    done: &Done,
    entry: &SavedConnection,
    lang: Lang,
) -> (Option<(Fail, Option<String>)>, Option<NoticeKind>) {
    let ended = match done {
        Done::Failed(e) => e,
        Done::Stopped => return (a.cancelled_as.take().map(|f| (f, None)), None),
        Done::Tested | Done::Connected(_) => return (None, None),
    };
    if a.dismissed {
        return (a.cancelled_as.take().map(|f| (f, None)), None);
    }
    let exit = match ended {
        Ended::Exit { exit, .. } => Some(*exit),
        _ => None,
    };
    if exit == Some(MasterExit::HostKeyFailed) {
        match a.host_key_end {
            Some(HostKeyEnd::Refused) => return (None, Some(NoticeKind::HostKeyCancelled)),
            Some(HostKeyEnd::TimedOut) => return (None, Some(NoticeKind::HostKeyTimeout)),
            None => {}
        }
    }
    let rejected = match (a.granted, &entry.auth) {
        (Some(SecretKind::Password), _) | (None, AuthKind::Password) => Rejected::Password,
        (Some(SecretKind::Passphrase), _) => Rejected::Passphrase,
        (None, _) => Rejected::Key,
    };
    let own = a.own_lines.as_ref().map(|read| read()).unwrap_or_default();
    let names = (a.names.as_ref()).filter(|_| attempt::in_plain_known_hosts(&own));
    let (mut fail, mut details) = attempt::fail_of(lang, ended, rejected, names);
    let blocking = matches!(fail, Fail::HostKeyChanged { .. } | Fail::HostKeyDnsMismatch);
    if exit.is_some()
        && !blocking
        && let Some((f, d)) = a.verdict.take()
    {
        fail = f;
        details = d.or(details);
    }
    if fail == Fail::HostKeyUnknown && !a.keeps_host_keys {
        details = attempt::text_details(i18n::t(lang, "ssh_attempt.no_known_hosts"));
    }
    (Some((fail, details)), None)
}

/// Whether a failure stops automatic connects until the user connects (SEC-S2-19): anything
/// that needs the user, not a network that may come back.
fn stops_automation(fail: &Fail) -> bool {
    !matches!(
        fail,
        Fail::Offline
            | Fail::OtherWindow
            | Fail::Unreachable
            | Fail::ServerNotSupported { .. }
            | Fail::HelperFailed { .. }
    )
}

fn finish_conn(
    view: &mut ConnView,
    mut a: Attempt,
    done: Done,
    lang: Lang,
    events: &mut Vec<ConnEvent>,
) {
    a.close(true);
    if matches!(
        &done,
        Done::Failed(Ended::Exit {
            exit: MasterExit::AuthFailed,
            ..
        })
    ) {
        view.held = None;
        a.typed = None;
    }
    let used = a.entry.clone();
    let (fail, notice) = outcome(&mut a, &done, &used, lang);
    view.state = match fail {
        None => ConnState::Idle,
        Some((fail, details)) => {
            if a.started == Started::Automatic && stops_automation(&fail) {
                view.automation_stopped = true;
            }
            ConnState::Failed { fail, details }
        }
    };
    if let Some(kind) = notice {
        events.push(ConnEvent::Notice(kind, view.entry.id));
    }
    events.push(ConnEvent::State(view.entry.id));
}

/// The one [`ConnEvent::TestDone`] of a test. A test the client ended itself (its form closed,
/// or its secret dialog cancelled) has none.
fn finish_test(mut run: TestRun, done: Done, lang: Lang, events: &mut Vec<ConnEvent>) {
    run.attempt.close(true);
    if run.attempt.form_gone {
        return;
    }
    let result = match &done {
        Done::Tested => {
            let user = run
                .entry
                .user
                .clone()
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_default();
            Ok(TestOk {
                root_warning: user == "root",
                user,
                host: run.entry.host.clone(),
            })
        }
        _ => match outcome(&mut run.attempt, &done, &run.entry, lang) {
            (Some(f), _) => Err(f),
            // The host key question was refused or timed out: "host key not accepted".
            (None, Some(_)) => Err((Fail::HostKeyUnknown, None)),
            (None, None) => return,
        },
    };
    events.push(ConnEvent::TestDone {
        form: run.form,
        result,
    });
}

/// The plan request of the target `words` with the process environment.
fn plan_request(words: Vec<String>, state_dir: &Path) -> PlanRequest {
    PlanRequest {
        words: words.into_iter().map(Into::into).collect(),
        state_dir: state_dir.to_path_buf(),
        runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        path_env: std::env::var_os("PATH").unwrap_or_default(),
        env_remove: crate::remote::connect::internal_vars(std::env::vars_os()),
    }
}

pub(super) fn master_auth(auth: &AuthKind) -> MasterAuth {
    match auth {
        AuthKind::Default => MasterAuth::Default,
        AuthKind::Password => MasterAuth::Password,
        AuthKind::Key { identity } => MasterAuth::Key(identity.clone()),
    }
}

struct NewAttempt {
    entry: Arc<SavedConnection>,
    started: Started,
    grants: Grants,
    test: bool,
    lock: Option<IdLock>,
    reconnect: Option<ConnectOptions>,
    state_dir: PathBuf,
    given: Option<Secret>,
}

fn new_attempt(n: u64, sp: Spawned, new: NewAttempt) -> Attempt {
    Attempt {
        n,
        entry: new.entry,
        started: new.started,
        test: new.test,
        lock: new.lock,
        reconnect: new.reconnect,
        cancel: sp.cancel,
        rx: sp.rx,
        steps: sp.steps,
        state_dir: new.state_dir,
        cm_dir: None,
        questions: None,
        registered: false,
        grants: new.grants,
        names: None,
        own_lines: None,
        granted: None,
        typed: None,
        given: new.given,
        host_key: None,
        host_key_end: None,
        secret_wait: None,
        keyring: None,
        verdict: None,
        keeps_host_keys: true,
        dismissed: false,
        cancelled_as: None,
        form_gone: false,
    }
}

fn fail_view(app: &mut App, id: ConnId, fail: Fail, details: Option<String>) {
    let reg = &mut app.ssh.registry;
    if let Some(v) = reg.get_mut(&id) {
        v.state = ConnState::Failed { fail, details };
        reg.events.push(ConnEvent::State(id));
    }
}

/// Connects saved connection `id`. Nothing happens while it is connected or an attempt runs,
/// or for an automatic connect after automation stopped; the 17th live connection is refused
/// with a notice (SEC-S2-30).
pub fn connect(app: &mut App, id: ConnId, started: Started) {
    connect_with(app, id, started, &mut None);
}

/// [`connect`] with `kept`: the lock of `id` this window already holds (a retry of a live
/// connection whose masters still end), used instead of taking it again; it is left in `kept`
/// when no attempt starts.
fn connect_with(app: &mut App, id: ConnId, started: Started, kept: &mut Option<IdLock>) {
    let lang = app.lang();
    let install_dir = app.settings.remote.install_dir.clone();
    let download = app.settings.remote.helper_download;
    let state_dir = app.state_dir.clone();
    let reg = &mut app.ssh.registry;
    let live = reg.live_count();
    let testing = reg.testing(&id);
    let Some(view) = reg.get_mut(&id) else {
        return;
    };
    if view.attempt.is_some()
        || view.live.is_some()
        || view.queued.is_some()
        || matches!(view.state, ConnState::Connected { .. })
        || (started == Started::Automatic && view.automation_stopped)
    {
        return;
    }
    if started == Started::User {
        view.automation_stopped = false;
    }
    let entry = Arc::new(view.entry.clone());
    if live >= crate::ssh::MAX_SESSIONS {
        reg.events
            .push(ConnEvent::Notice(NoticeKind::TooManyConnections, id));
        return;
    }
    // Only from here on: the return above leaves the state, and the name, of the connect before.
    view.tried = Some(entry.clone());
    if testing {
        // One attempt per connection id (SEC-S2-19): a test of it runs in this window.
        let d = attempt::text_details(i18n::t(lang, "ssh_attempt.testing"));
        return fail_view(app, id, Fail::OtherWindow, d);
    }
    let Some(target) = super::store::target(&entry) else {
        return fail_view(app, id, Fail::InvalidEntry, None);
    };
    let Some(state_dir) = state_dir else {
        return fail_view(app, id, Fail::HelperFailed { detail: None }, None);
    };
    let lock = match kept.take() {
        Some(lock) => lock,
        None => match attempt::lock_id(&state_dir, &id) {
            Ok(Some(lock)) => {
                app.ssh.registry.took_lock(id, &lock);
                lock
            }
            // This window's own end of the connection still runs: the connect waits for it.
            Ok(None) if app.ssh.registry.holds_lock(&id) => return queue(app, id, started),
            Ok(None) => return fail_view(app, id, Fail::OtherWindow, None),
            Err(e) => {
                let d = attempt::text_details(&e.to_string());
                return fail_view(app, id, Fail::HelperFailed { detail: d }, None);
            }
        },
    };
    let opts = match attempt::connect_options(&install_dir, download) {
        Ok(o) => o,
        Err(e) => {
            *kept = Some(lock);
            let d = attempt::text_details(&crate::remote::connect::error_text(lang, &e));
            return fail_view(app, id, Fail::HelperFailed { detail: d }, None);
        }
    };
    // The same setting parsed again: the reconnects run with what this connect ran with.
    let reconnect = attempt::connect_options(&install_dir, download).ok();
    let req = plan_request(target.words(), &state_dir);
    let reg = &mut app.ssh.registry;
    let Some((n, sp)) = reg.start(|n| Job {
        attempt: n,
        req,
        auth: master_auth(&entry.auth),
        opts: Some(opts),
        folder: entry.start_folder.clone(),
    }) else {
        *kept = Some(lock);
        return fail_view(app, id, Fail::HelperFailed { detail: None }, None);
    };
    let a = new_attempt(
        n,
        sp,
        NewAttempt {
            grants: Grants::new(&entry.auth, started == Started::User),
            entry,
            started,
            test: false,
            lock: Some(lock),
            reconnect,
            state_dir,
            given: None,
        },
    );
    if let Some(v) = reg.get_mut(&id) {
        v.attempt = Some(a);
        v.state = ConnState::Busy(Busy::Connecting);
    }
    reg.events.push(ConnEvent::State(id));
}

/// A connect of `id` while this window's own end of that connection still holds its lock:
/// the row shows Connecting, and the connect starts once that end let the lock go
/// ([`start_queued`]); Stop, Disconnect and the window's close drop it.
fn queue(app: &mut App, id: ConnId, started: Started) {
    let reg = &mut app.ssh.registry;
    if let Some(v) = reg.get_mut(&id) {
        v.queued = Some(started);
        v.tried = None;
        v.state = ConnState::Busy(Busy::Connecting);
        reg.events.push(ConnEvent::State(id));
    }
}

/// The connects that waited for this window's own end of their connection start once that
/// end let the lock go; one whose lock another window took meanwhile fails as usual.
fn start_queued(app: &mut App) {
    let reg = &mut app.ssh.registry;
    let mut ready = Vec::new();
    for v in reg.conns.iter_mut() {
        let id = v.entry.id;
        let ours = (reg.own_locks.iter()).any(|(i, w)| *i == id && w.strong_count() > 0);
        if v.queued.is_some() && !ours {
            ready.extend(v.queued.take().map(|s| (id, s)));
            v.state = ConnState::Idle;
            reg.events.push(ConnEvent::State(id));
        }
    }
    for (id, started) in ready {
        connect_with(app, id, started, &mut None);
    }
}

/// Connects again after a drop or a failure. The connection keeps its place: after a drop or a
/// passing failure its supervisor runs one more cycle; after a stop that needs the user (a
/// login, a host key, the keyring), an end its reconnects cannot get past (the server's helper
/// version or protocol), or an Edit of its target or sign-in since it was made, its link ends,
/// the place stays with its documents, and a new connect started by the user with the saved
/// entry takes that place again.
pub fn retry(app: &mut App, id: ConnId) {
    let found = app
        .ssh
        .registry
        .get_mut(&id)
        .and_then(|v| Some((v.live.as_ref()?.place, v.edited())));
    let Some((place, edited)) = found else {
        return connect(app, id, Started::User);
    };
    use vr_remote::remote::{FailReason, LinkState};
    let state = crate::remote::remote_of(app, place).map(vr_remote::remote::Remote::state);
    let rebuild = match state {
        Some(LinkState::Failed(why)) => {
            edited
                || matches!(
                    why,
                    FailReason::Login(_) | FailReason::Version { .. } | FailReason::Protocol(_)
                )
        }
        Some(LinkState::Stalled) => edited,
        _ => false,
    };
    if !rebuild {
        return crate::remote::lifecycle::retry_place(app, place);
    }
    let reg = &mut app.ssh.registry;
    let Some(v) = reg.get_mut(&id) else {
        return;
    };
    let Some(mut live) = v.take_live() else {
        return;
    };
    v.refill = Some(place);
    v.state = ConnState::Idle;
    // The new connect keeps this window's lock while the old masters end; a connect that does
    // not start hands it back, to go after those masters.
    let mut kept = live.lock.take();
    connect_with(app, id, Started::User, &mut kept);
    live.lock = kept;
    crate::remote::retire_owned(app, place, live);
}

/// Two entries reach the same server the same way: target (user, host, port) and sign-in.
fn same_link(a: &SavedConnection, b: &SavedConnection) -> bool {
    let target = |e: &SavedConnection| super::store::target(e).map(|t| t.as_str().to_string());
    target(a) == target(b) && a.auth == b.auth
}

/// The place connection `id` has in this window: the place of the connection that is up, else
/// the place a new connect of it takes again (left by a retry whose connect has not come up)
/// while that place is still in the window as this connection's.
pub(crate) fn kept_place(app: &App, id: ConnId) -> Option<PlaceId> {
    let v = app.ssh.registry.list().iter().find(|v| v.entry.id == id)?;
    if let Some(live) = &v.live {
        return Some(live.place);
    }
    v.refill
        .filter(|p| (app.places.ssh(*p)).is_some_and(|s| s.conn == Some(id) && s.live().is_none()))
}

/// Stops the attempt of `id`: open questions are refused and the worker ends the master; the
/// connection stays busy until the worker is done, then shows Idle. A connect that waits for
/// this window's own end of the connection is dropped: Idle at once.
pub fn stop(app: &mut App, id: ConnId) {
    let reg = &mut app.ssh.registry;
    if let Some(v) = reg.get_mut(&id)
        && v.queued.take().is_some()
    {
        v.state = ConnState::Idle;
        reg.events.push(ConnEvent::State(id));
    }
    if let Some(a) = reg.get_mut(&id).and_then(|v| v.attempt.as_mut()) {
        a.dismissed = true;
        a.cancelled_as = None;
        a.typed = None;
        a.refuse_open();
        a.cancel.store(true, Ordering::SeqCst);
    }
}

/// Tests the form's `entry` with its own short-lived master: the login only, no helper. The
/// form's `typed` secret is given first, else the keyring's (never deleted on a mismatch).
/// The answer is one [`ConnEvent::TestDone`] for `form`. A test counts as an attempt of the
/// entry's id (SEC-S2-19): it is refused while that id connects, is up or is tested in this
/// window, or another window holds the id's lock, which the test holds until it ends.
pub fn test(app: &mut App, form: u64, entry: SavedConnection, typed: Option<Secret>) {
    let lang = app.lang();
    let state_dir = app.state_dir.clone();
    let reg = &mut app.ssh.registry;
    let fail = |reg: &mut Registry, fail: Fail, details: Option<String>| {
        reg.events.push(ConnEvent::TestDone {
            form,
            result: Err((fail, details)),
        });
    };
    if reg.live_count() >= crate::ssh::MAX_SESSIONS {
        reg.events
            .push(ConnEvent::Notice(NoticeKind::TooManyConnections, entry.id));
        let d = attempt::text_details(i18n::t(lang, "ssh_attempt.too_many"));
        return fail(reg, Fail::HelperFailed { detail: d }, None);
    }
    // Still ending in this window is told apart from another window's hold: the row is idle but the lock is still ours.
    if reg.in_use(&entry.id) {
        let d = attempt::text_details(i18n::t(lang, "ssh_attempt.in_use"));
        return fail(reg, Fail::OtherWindow, d);
    }
    if reg.holds_lock(&entry.id) {
        let d = attempt::text_details(i18n::t(lang, "ssh_attempt.ending"));
        return fail(reg, Fail::OtherWindow, d);
    }
    let Some(target) = super::store::target(&entry) else {
        return fail(reg, Fail::InvalidEntry, None);
    };
    let Some(state_dir) = state_dir else {
        return fail(reg, Fail::HelperFailed { detail: None }, None);
    };
    let lock = match attempt::lock_id(&state_dir, &entry.id) {
        Ok(Some(lock)) => {
            reg.took_lock(entry.id, &lock);
            lock
        }
        Ok(None) => return fail(reg, Fail::OtherWindow, None),
        Err(e) => {
            let d = attempt::text_details(&e.to_string());
            return fail(reg, Fail::HelperFailed { detail: d }, None);
        }
    };
    let req = plan_request(target.words(), &state_dir);
    let auth = master_auth(&entry.auth);
    let Some((n, sp)) = reg.start(|n| Job {
        attempt: n,
        req,
        auth,
        opts: None,
        folder: None,
    }) else {
        drop(lock);
        return fail(reg, Fail::HelperFailed { detail: None }, None);
    };
    let attempt = new_attempt(
        n,
        sp,
        NewAttempt {
            entry: Arc::new(entry.clone()),
            started: Started::User,
            grants: Grants::new(&entry.auth, true),
            test: true,
            lock: Some(lock),
            reconnect: None,
            state_dir,
            given: typed,
        },
    );
    reg.tests.push(TestRun {
        form,
        entry,
        attempt,
    });
}

/// Ends the test of `form` without a result.
pub fn cancel_test(app: &mut App, form: u64) {
    for run in app.ssh.registry.tests.iter_mut().filter(|r| r.form == form) {
        run.attempt.dismissed = true;
        run.attempt.form_gone = true;
        run.attempt.refuse_open();
        run.attempt.cancel.store(true, Ordering::SeqCst);
    }
}

/// The attempt `attempt` of connection `id`, or of a test of that entry (`true`).
fn attempt_of(reg: &mut Registry, id: ConnId, attempt: u64) -> Option<(&mut Attempt, bool)> {
    let Registry { conns, tests, .. } = reg;
    if let Some(a) = conns
        .iter_mut()
        .filter(|v| v.entry.id == id)
        .find_map(|v| v.attempt.as_mut().filter(|a| a.n == attempt))
    {
        return Some((a, false));
    }
    tests
        .iter_mut()
        .find(|r| r.entry.id == id && r.attempt.n == attempt)
        .map(|r| (&mut r.attempt, true))
}

/// The user's answer to the host key question of `attempt`. A refusal ends the attempt as Idle
/// with a notice.
pub fn answer_host_key(app: &mut App, id: ConnId, attempt: u64, accept: bool) {
    let reg = &mut app.ssh.registry;
    let Some((a, test)) = attempt_of(reg, id, attempt) else {
        return;
    };
    let Some((reply, _)) = a.host_key.take() else {
        return;
    };
    if accept {
        let _ = reply.confirm();
    } else {
        let _ = reply.refuse();
        a.host_key_end = Some(HostKeyEnd::Refused);
    }
    if !test && let Some(v) = reg.get_mut(&id) {
        v.state = ConnState::Busy(Busy::Connecting);
        reg.events.push(ConnEvent::State(id));
    }
}

/// The user's answer to the secret question of `attempt`: `None` (cancelled) refuses it and
/// stops the attempt, which ends as Idle, or as the locked keyring or mismatched secret that
/// made a connect ask (F14, F15). A typed secret is stored once the login succeeds. A secret
/// typed after an Edit of a binding field was saved is not given: the dialog named the entry the
/// attempt contacts, which is not the saved one any more (CWE-451, SEC-S2-9).
pub fn answer_secret(app: &mut App, id: ConnId, attempt: u64, secret: Option<Secret>) {
    let reg = &mut app.ssh.registry;
    let current = reg.get_mut(&id).map(|v| v.entry.clone());
    let Some((a, test)) = attempt_of(reg, id, attempt) else {
        return;
    };
    let Some((kind, reply)) = a.secret_wait.take() else {
        return;
    };
    let edited = !test
        && current.is_some_and(|c| {
            secret_store::binding(&a.entry, kind) != secret_store::binding(&c, kind)
        });
    match secret {
        Some(_) if edited => {
            let _ = reply.refuse();
            a.cancelled_as = None;
            a.set_verdict(Fail::Edited, None);
        }
        Some(secret) => {
            if !test {
                a.typed = Some(Secret::new(secret.expose().to_vec()));
            }
            let _ = reply.secret(secret);
            a.granted = Some(kind);
            a.cancelled_as = None;
        }
        None => {
            let _ = reply.refuse();
            a.dismissed = true;
            if test {
                a.cancelled_as = None;
            }
            a.refuse_open();
            a.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// The entry running attempt `attempt` of connection `id` contacts (a test's: the form's entry),
/// which an Edit saved meanwhile does not change; its questions name this entry.
pub fn attempt_entry(app: &App, id: ConnId, attempt: u64) -> Option<SavedConnection> {
    let reg = &app.ssh.registry;
    let conn = (reg.conns.iter().filter(|v| v.entry.id == id))
        .find_map(|v| v.attempt.as_ref().filter(|a| a.n == attempt));
    if let Some(a) = conn {
        return Some(SavedConnection::clone(&a.entry));
    }
    (reg.tests.iter())
        .find(|r| r.entry.id == id && r.attempt.n == attempt)
        .map(|r| r.entry.clone())
}

/// The events since the last call.
pub fn take_events(app: &mut App) -> Vec<ConnEvent> {
    std::mem::take(&mut app.ssh.registry.events)
}

/// Every saved connection with its state.
pub fn list(app: &App) -> &[ConnView] {
    app.ssh.registry.list()
}

/// A connection that came up, for [`tick`] to place.
struct Up {
    id: ConnId,
    /// The entry the attempt connected with.
    entry: Arc<SavedConnection>,
    reached: Box<Reached>,
    lock: Option<IdLock>,
    opts: Option<ConnectOptions>,
}

/// One pass: attempts move on, connections that came up become SSH places, connects that
/// waited for this window's own end of their connection start.
pub fn tick(app: &mut App, now: Instant) {
    let lang = app.lang();
    let reached = app.ssh.registry.pump(lang, now);
    for up in reached {
        place(app, up);
    }
    start_queued(app);
}

/// A connection that came up becomes an SSH place with its first folder (the place a retry
/// after a login stop left behind takes it again when it is on the same target, see
/// [`leave_old_place`]); the place records the connection's id, the
/// registry keeps the masters, the link and the lock, and the place's supervisor reconnects it
/// after a drop, once the user agrees, through a [`Restarter`] (with the options of its own
/// connect). A refused place ends the supervisor, the helper and the master on a worker and shows
/// the failure.
fn place(app: &mut App, up: Up) {
    let Up {
        id,
        entry,
        reached,
        lock,
        opts,
    } = up;
    let Reached {
        master,
        link,
        remote,
        server,
        folder,
    } = *reached;
    let masters: Masters = Arc::new(std::sync::Mutex::new(vec![master]));
    let state_dir = app.state_dir.clone();
    let reg = &mut app.ssh.registry;
    let Some(v) = reg.conns.iter_mut().find(|v| v.entry.id == id) else {
        remote.shutdown(true);
        return end_on_worker(None, take_all(&masters), link, lock);
    };
    let target = super::store::target(&entry).map(|t| t.as_str().to_string());
    let refill = v.refill.take();
    let held = v.held.as_ref().map(Held::copy);
    let held: SharedHeld = Arc::new(std::sync::Mutex::new(held));
    let last = SharedStop::default();
    let Some(target) = target else {
        remote.shutdown(true);
        end_on_worker(None, take_all(&masters), link, lock);
        return fail_view(app, id, Fail::HelperFailed { detail: None }, None);
    };
    let install_dir = opts.as_ref().map(|o| o.install_dir.clone());
    let connector = opts.map(|opts| {
        let mut restarter = Restarter {
            link: link.clone(),
            entry: (*entry).clone(),
            backend: reg.backend.clone(),
            connectors: reg.connectors.clone(),
            masters: masters.clone(),
            secrets: reg.secrets.clone(),
            held: held.clone(),
            state_dir: state_dir.clone(),
            last: last.clone(),
            n: 0,
        };
        let restart = Box::new(move |s: &vr_remote::supervisor::Stop| restarter.restart(s));
        reg.connectors.connector(&link, opts, restart)
    });
    let life = crate::remote::lifecycle::life_of(&remote, server.clone(), connector);
    let new = crate::places::NewSsh {
        target,
        server,
        remote,
        link: None,
        life: Some(life),
        folders: vec![folder],
        panel_tab: false,
    };
    let refill = refill.filter(|p| {
        app.places
            .ssh(*p)
            .is_some_and(|s| s.conn == Some(id) && s.live().is_none())
    });
    let refill = match refill {
        Some(p) if app.places.ssh(p).is_some_and(|s| s.target != new.target) => {
            leave_old_place(app, p, id);
            None
        }
        other => other,
    };
    let placed = match refill {
        Some(p) => app.refill_ssh(p, new, Vec::new()),
        None => app.add_ssh(new),
    };
    let (place, install_dir) = match (placed, install_dir) {
        (Ok(place), Some(dir)) => (place, dir),
        (Ok(place), None) => {
            // Not reached: a connect always has its options. The place goes with its link.
            crate::remote::lifecycle::disconnect_place(app, place);
            end_on_worker(None, take_all(&masters), link, lock);
            return fail_view(app, id, Fail::HelperFailed { detail: None }, None);
        }
        (Err(new), _) => {
            let mut new = *new;
            let sup = new.life.as_mut().and_then(|l| l.take_supervisor());
            if let Some(sup) = sup {
                sup.stop();
            }
            end_on_worker(Some(new.remote), take_all(&masters), link, lock);
            return fail_view(app, id, Fail::HelperFailed { detail: None }, None);
        }
    };
    if let Some(ws) = app.places.ssh_mut(place) {
        ws.conn = Some(id);
    }
    let reg = &mut app.ssh.registry;
    if let Some(v) = reg.get_mut(&id) {
        v.state = ConnState::Connected { place };
        v.live = Some(LiveConn {
            masters,
            link,
            lock,
            install_dir,
            place,
            entry: Arc::unwrap_or_clone(entry),
            held,
            last,
        });
    }
    reg.events.push(ConnEvent::State(id));
}

/// The place a retry left for connection `id` is on another target than its new connection (an
/// Edit of host, user or port): a document of one server never shows as the other's, so that
/// place does not take the connection. Its unsaved text is kept in the recovery folder as S8's
/// Discard keeps it, then the place leaves the window; when the text cannot be kept the place
/// stays, no longer tied to the connection, and the error shows.
fn leave_old_place(app: &mut App, place: PlaceId, id: ConnId) {
    let docs = super::actions::place_docs(app, place);
    match super::actions::keep_and_tell(app, &docs) {
        Ok(()) => {
            crate::remote::lifecycle::disconnect_place_then(app, place, None);
        }
        Err(e) => {
            if let Some(ws) = app.places.ssh_mut(place).filter(|s| s.conn == Some(id)) {
                ws.conn = None;
            }
            app.error(e);
        }
    }
}

/// Every master of `masters`, taken out.
fn take_all(masters: &Masters) -> Vec<Box<dyn MasterHandle>> {
    std::mem::take(&mut *super::connector::lock(masters))
}

/// Ends a connection that came up but is not kept, on a worker: the helper, then the masters
/// (newest first), then its socket folder, then the lock.
fn end_on_worker(
    remote: Option<vr_remote::remote::Remote>,
    masters: Vec<Box<dyn MasterHandle>>,
    link: Link,
    lock: Option<IdLock>,
) {
    let _ = thread::Builder::new()
        .name("vr-ide-ssh-end".into())
        .spawn(move || {
            if let Some(r) = remote {
                r.shutdown(true);
            }
            for m in masters.into_iter().rev() {
                m.end(&link);
            }
            remove_own_folder(&link);
            drop(lock);
        });
}
