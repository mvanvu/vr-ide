//! Monitor runtime wiring (P3 M6b; AC-M1, AC-M4, AC-M5, AC-M9, SEC-M10, SEC-M11, USER-13): the
//! orchestrating runtime drives the monitor state machine (`mon_run`) with the real monitor
//! spawner (`Worker::spawn_monitor`, M5a) on a thread of its own.
//!
//! - Only the orchestrator: [`MonitorLoop::start`] needs the orchestrator lock (an Owner store
//!   handle) and the team tools; a viewer instance never starts one, so it runs no monitor and
//!   settles nothing (AC-O12, AC-M9).
//! - Start: the thread first settles interrupted D1 landings with `mon_apply::reconcile` under
//!   the store's flock, once; only then is the store handle handed to the tools (report_findings)
//!   and published to the window ([`Shared::store`], the approve path of M9). Nothing can apply
//!   or approve before the reconcile ended.
//! - The one Owner store handle of the runtime is shared by the state machine, the tools and the
//!   window; it is opened once per runtime start (a second Owner open would reset approvals).
//! - Taps (AC-M2): worker stream lines and heavy/merge outcomes come from the tools
//!   ([`MonitorFeed`]), ask_user/ask_leader from the runtime's question events; each goes into a
//!   bounded tap the collector reads from its cursor.
//! - Stages: the state machine asks the spawner for a stage while it holds the store handle; the
//!   launch waits until the tick let the handle go, then opens the stage in the tools (its digest
//!   lines, the draft's rule base and the MON-6 identifiers) before the session is spawned (so the
//!   new session's init event lands on the new slot), and a reader checks the session's init
//!   event (`monitor_init`) and kills the group on a refusal.
//! - While a stage runs the scheduler sees `max_verifiers - 1` and, while monitoring is on, the
//!   leader's checkpoint replies name `monitor_status` ([`ToolEnv::set_monitor_flags`]).
//! - Monitoring off kills the stage's process group; shutdown and re-exec (the runtime's drop)
//!   stop the thread, which kills the stage and removes its folder; the stored state resumes on
//!   the next start (`mon_run`).
//! - The PR lane (D-WS2-8, AC-M1..AC-M3): after each tick, while monitoring is on, the thread
//!   takes the next accepted text proposal for the plugin repository (`mon_pr::next_auto`,
//!   claimed `applying` in one store write) and commits it to its run's branch on a thread of
//!   its own (`mon_pr::commit`), one at a time; the tick never waits for git, the check or gh,
//!   and the commit's notices come back on a later tick. The run is the watched leader tab's
//!   team run id, never its claude session (`/clear` gives the leader a new one); until a leader
//!   tab is known the lane takes nothing (one branch per team run). A commit a quit or a crash
//!   cut short leaves its proposal `applying`: the next start's Owner store open gives it
//!   `waiting` back (AC-M9).
//!
//! Every decision here is code (USER-13): when to scan, which run's snapshot a stage reads, the
//! draft's targets, the identifiers, the reconcile, which proposal is committed and when, and
//! the stop.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::i18n::Lang;
use crate::orch::board::{Board, Status};
use crate::orch::mon_apply::{self, PluginCheck, WorkConfig};
use crate::orch::mon_collect::{Outcome, OutcomeItem, Sources, StreamItem, Tap};
use crate::orch::mon_digest::TargetText;
use crate::orch::mon_model::{Destination, Finding, ProposalKind, ProposalState, Stage};
use crate::orch::mon_override::TEAM_DIR;
use crate::orch::mon_pr::{self, How, PrConfig, PrJob, PrNote};
use crate::orch::mon_run::{
    Clock, MonRun, RowExtra, Spawner, StageEnd, StageRequest, StageRun, Tick,
};
use crate::orch::mon_store::{MonStoreError, MonitorFile, MonitorStore};
use crate::orch::mon_validate::{self, BaseSource, ProposalContext, TreeBase};
use crate::orch::sched::{Role as SchedRole, Running};
use crate::orch::store::{Access, OrchestratorLock};
use crate::orch::stream::{self, Event};
use crate::orch::tools::{AskEvent, MonitorFeed, StageInput, ToolEnv};
use crate::orch::worker::{MonitorSpec, PinnedRun, SessionId, Worker, WorkerEnv};

/// How often the monitor thread ticks the state machine.
pub const MON_TICK: Duration = Duration::from_secs(2);
/// How long a stopping runtime waits for the monitor thread to stop its stage.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// Draft targets at most (a proposal edits at most 3 files, AC-M7).
pub const MAX_DRAFT_TARGETS: usize = 3;
/// The draft's target when no rule file names a finding's rule.
pub const DEFAULT_TARGET: &str = "skills/dev-team/SKILL.md";
/// The exit a stage gets when its session could not be started (a failed attempt).
const NOT_STARTED: i32 = 127;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the monitor of one orchestrating runtime needs.
pub struct MonitorSetup {
    /// The runtime's worker environment (claude, vr-ide, run dir, sessions, watchdog); each stage
    /// runs on a copy pinned to the watched leader's run.
    pub workers: WorkerEnv,
    /// The D1 work clone the start reconcile settles; None: nothing to settle with.
    pub work: Option<WorkConfig>,
    /// Where accepted text proposals are committed while monitoring is on (D-WS2-8); None: the
    /// PR lane does not run (nothing is committed automatically).
    pub pr: Option<PrConfig>,
    pub state: PathBuf,
    pub lang: Lang,
    pub tick: Duration,
    pub clock: Box<dyn Clock + Send>,
}

/// The boxed clock as the state machine's clock.
struct BoxClock(Box<dyn Clock + Send>);

impl Clock for BoxClock {
    fn now(&self) -> i64 {
        self.0.now()
    }
}

/// What the UI thread and the tools hand the monitor thread, and what it hands back.
#[derive(Default)]
pub struct Shared {
    taps: Mutex<Option<Taps>>,
    view: Mutex<View>,
    notices: Mutex<Vec<String>>,
    /// The runtime's one Owner store handle, published once the start reconcile ended.
    store: Mutex<Option<Arc<Mutex<MonitorStore>>>>,
    running: AtomicBool,
    /// This runtime's start: the PR run until a leader tab's run is known ([`run_key_of`]).
    epoch: u64,
    /// Tests: the next step panics.
    #[cfg(test)]
    pub(crate) panic_next: AtomicBool,
}

#[derive(Clone)]
struct Taps {
    streams: Tap<StreamItem>,
    outcomes: Tap<OutcomeItem>,
}

/// The board and leader the collector reads, as the UI thread last saw them.
#[derive(Default)]
struct View {
    board: Option<Board>,
    feature: Option<String>,
    /// The leader tab's claude session id: the transcript collected.
    leader: Option<String>,
    /// The leader tab's team run id: the PR run its proposals are committed for.
    run: Option<String>,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Shared {
    fn new(epoch: u64) -> Shared {
        Shared {
            taps: Mutex::new(Some(Taps {
                streams: Tap::new(epoch),
                outcomes: Tap::new(epoch),
            })),
            epoch,
            ..Shared::default()
        }
    }

    fn notice(&self, text: String) {
        lock(&self.notices).push(text);
    }

    fn push_outcome(&self, actor: &str, outcome: Outcome) {
        if let Some(t) = lock(&self.taps).as_mut() {
            t.outcomes.push(OutcomeItem {
                at: now_unix(),
                actor: actor.to_owned(),
                outcome,
            });
        }
    }
}

impl MonitorFeed for Shared {
    fn stream_line(&self, row: &str, line: &str) {
        let items = StreamItem::from_event(now_unix(), row, &stream::parse_line(line));
        if let Some(t) = lock(&self.taps).as_mut() {
            for item in items {
                t.streams.push(item);
            }
        }
    }

    fn outcome(&self, actor: &str, outcome: Outcome) {
        self.push_outcome(actor, outcome);
    }
}

/// The monitor thread of one orchestrating runtime. Dropping it stops the thread: the running
/// stage's group is killed and its folder removed.
pub struct MonitorLoop {
    shared: Arc<Shared>,
    stop: Option<Sender<()>>,
    done: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl MonitorLoop {
    /// Starts the monitor of `repo` on its own thread. `lock` is the orchestrator lock this
    /// runtime holds: the store handle is an Owner one (SEC-M10); without the lock there is no
    /// monitor (a viewer never reaches this).
    pub fn start(
        repo: &Path,
        lock: &Arc<OrchestratorLock>,
        env: &Arc<ToolEnv>,
        setup: MonitorSetup,
    ) -> Result<MonitorLoop, String> {
        let store = MonitorStore::open(&setup.state, repo, Access::Owner(Arc::clone(lock)))
            .map_err(|e| format!("monitor: the monitor store could not be opened ({e})"))?;
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ u64::from(std::process::id());
        let shared = Arc::new(Shared::new(epoch));
        // Tapped from now on, so nothing that happens during the reconcile is lost.
        env.set_monitor_feed(Arc::clone(&shared) as Arc<dyn MonitorFeed>);
        let (stop_tx, stop_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let ctx = Ctx {
            repo: repo.to_path_buf(),
            env: Arc::clone(env),
            shared: Arc::clone(&shared),
            store: Arc::new(Mutex::new(store)),
            setup,
        };
        let thread = std::thread::Builder::new()
            .name("vr-monitor".into())
            .spawn(move || {
                ctx.run(&stop_rx);
                drop(done_tx);
            })
            .map_err(|e| format!("monitor: no thread ({e})"))?;
        Ok(MonitorLoop {
            shared,
            stop: Some(stop_tx),
            done: done_rx,
            thread: Some(thread),
        })
    }

    /// The runtime's Owner store handle, once the start reconcile ended (None before).
    pub fn store(&self) -> Option<Arc<Mutex<MonitorStore>>> {
        lock(&self.shared.store).clone()
    }

    /// A stage runs now.
    pub fn running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }

    /// Notices since the last call (skipped inputs, refused sessions, settled landings).
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.shared.notices))
    }

    /// The board the collector reads (the runtime's open board) and its feature.
    pub fn set_board(&self, board: Option<&Board>, feature: Option<&str>) {
        let mut v = lock(&self.shared.view);
        if v.board.as_ref().map(|b| b.revision) != board.map(|b| b.revision)
            || v.feature.as_deref() != feature
        {
            v.board = board.cloned();
            v.feature = feature.map(str::to_owned);
        }
    }

    /// MON-6 identifiers of `repo`'s run as the scan uses them (the board set by
    /// [`MonitorLoop::set_board`]).
    pub fn identifiers(&self, repo: &Path) -> Vec<String> {
        mon6_identifiers(repo, lock(&self.shared.view).board.as_ref())
    }

    /// The leader tab: its claude session id (its transcript is collected) and its team run id
    /// (the run its proposals are committed for; it outlives the session).
    pub fn set_leader(&self, session: Option<String>, run: Option<String>) {
        let mut v = lock(&self.shared.view);
        v.leader = session;
        v.run = run;
    }

    /// The team run proposals are committed for now: [`run_key_of`]. The Monitor view's approve
    /// and revert use the same key as the PR lane.
    pub fn run_key(&self) -> String {
        run_key_of(&self.shared)
    }

    /// A question was asked (`ask_user` / `ask_leader`): one outcome event.
    pub fn asked(&self, ev: &AskEvent) {
        let actor = ev.from.strip_prefix("worker:").unwrap_or(&ev.from);
        let outcome = match ev.to {
            crate::orch::tools::AskTarget::User => Outcome::AskUser,
            crate::orch::tools::AskTarget::Leader => Outcome::AskLeader,
        };
        self.shared.push_outcome(actor, outcome);
    }

    /// The shared state (tests).
    #[cfg(test)]
    pub(crate) fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }
}

impl Drop for MonitorLoop {
    fn drop(&mut self) {
        self.stop = None;
        // The thread stops its stage on its way out; a thread busy in a git call of the start
        // reconcile is not waited for past STOP_WAIT (its store writes are refused once the
        // lock is released, and the watchdog's shutdown kills every child).
        let _ = self.done.recv_timeout(STOP_WAIT);
        if let Some(t) = self.thread.take()
            && t.is_finished()
        {
            let _ = t.join();
        }
    }
}

/// What the monitor thread owns.
struct Ctx {
    repo: PathBuf,
    env: Arc<ToolEnv>,
    shared: Arc<Shared>,
    store: Arc<Mutex<MonitorStore>>,
    setup: MonitorSetup,
}

/// A stage asked for during a tick, launched once the tick let the store handle go.
struct Launch {
    req: StageRequest,
    slot: Arc<Mutex<Slot>>,
}

enum Slot {
    Waiting,
    Running(Worker),
    Ended(StageEnd),
    Stopped,
}

/// Stages whose tools slot must be closed. `MonRun` polls and stops stages while the store
/// handle is held, and closing takes the tools' monitor desk, which other callers take before
/// the store (`start_leader_view`, `monitor_status`): so the close waits until the guard is
/// gone, and desk then store stays the only order.
type Closes = Rc<RefCell<Vec<(String, Stage)>>>;

/// The real spawner: it queues the stage for [`Ctx::launch`].
pub(super) struct StageSpawner {
    queue: Rc<RefCell<Vec<Launch>>>,
    closes: Closes,
    env: Arc<ToolEnv>,
}

impl StageSpawner {
    pub(super) fn new(env: Arc<ToolEnv>) -> StageSpawner {
        StageSpawner {
            queue: Rc::default(),
            closes: Rc::default(),
            env,
        }
    }
}

impl Spawner for StageSpawner {
    fn spawn(&mut self, req: &StageRequest) -> Result<Box<dyn StageRun>, String> {
        // The verifier slot is the monitor's from here on, not only once the launch ran.
        self.env.reserve_monitor_slot();
        let slot = Arc::new(Mutex::new(Slot::Waiting));
        self.queue.borrow_mut().push(Launch {
            req: req.clone(),
            slot: Arc::clone(&slot),
        });
        Ok(Box::new(MonStage {
            slot,
            closes: Rc::clone(&self.closes),
            scan_id: req.scan_id.clone(),
            stage: req.stage,
        }))
    }
}

/// One stage as the state machine sees it.
struct MonStage {
    slot: Arc<Mutex<Slot>>,
    closes: Closes,
    scan_id: String,
    stage: Stage,
}

impl MonStage {
    /// Its report can no longer be taken: closed by [`Ctx::close_stages`] after the tick.
    fn close(&self) {
        self.closes
            .borrow_mut()
            .push((self.scan_id.clone(), self.stage));
    }
}

impl StageRun for MonStage {
    fn poll(&mut self) -> Option<StageEnd> {
        let mut s = lock(&self.slot);
        let end = match &*s {
            Slot::Waiting => return None,
            Slot::Running(w) => StageEnd::from_exit(&w.exit()?),
            Slot::Ended(e) => *e,
            Slot::Stopped => StageEnd::Failed(NOT_STARTED),
        };
        self.close();
        *s = Slot::Ended(end);
        Some(end)
    }

    fn stop(&mut self) {
        let mut s = lock(&self.slot);
        if let Slot::Running(w) = &*s {
            // The whole group at once: the stage holds nothing worth a grace period.
            w.kill();
        }
        self.close();
        *s = Slot::Stopped;
    }
}

/// Resets what the monitor thread published when it ends by a panic: without it the scheduler
/// would keep one verifier slot less and the leader the checkpoint nudge until a restart.
struct RunGuard {
    env: Arc<ToolEnv>,
    shared: Arc<Shared>,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.env.set_monitor_flags(false, false);
            self.shared.running.store(false, Ordering::SeqCst);
            let why = "monitor: stopped after an internal error; restart vr-ide to resume it";
            self.shared.notice(why.into());
        }
    }
}

impl Ctx {
    fn run(mut self, stop: &Receiver<()>) {
        // AC-M9: settle interrupted landings before anything can apply or approve.
        for n in reconcile_at_start(
            &self.store,
            self.setup.work.as_ref(),
            &self.setup.state,
            self.setup.lang,
        ) {
            self.shared.notice(n);
        }
        // A commit of an earlier instance that never ended needs no release here: the Owner
        // store open already gave every `applying` back `waiting` (AC-M9).
        if matches!(
            stop.try_recv(),
            Ok(()) | Err(mpsc::TryRecvError::Disconnected)
        ) {
            return;
        }
        self.env
            .set_monitor(Arc::clone(&self.store), self.setup.state.clone());
        *lock(&self.shared.store) = Some(Arc::clone(&self.store));

        let _guard = RunGuard {
            env: Arc::clone(&self.env),
            shared: Arc::clone(&self.shared),
        };
        let spawner = StageSpawner::new(Arc::clone(&self.env));
        let (queue, closes) = (Rc::clone(&spawner.queue), Rc::clone(&spawner.closes));
        let run_dir = self.setup.workers.run_dir.clone();
        // The clock moves into the state machine; the setup keeps the wall clock in its place.
        let clock = BoxClock(std::mem::replace(
            &mut self.setup.clock,
            Box::new(crate::orch::mon_run::SystemClock),
        ));
        let mut mon = MonRun::new(clock, spawner, run_dir);
        let mut lane = PrLane::default();
        while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(self.setup.tick) {
            self.step(&mut mon, &queue, &closes);
            self.pr_lane(&mut lane);
        }
        self.stop_lane(&mut lane);
        mon.stop();
        self.close_stages(&closes);
        for l in queue.borrow_mut().drain(..) {
            *lock(&l.slot) = Slot::Stopped;
        }
        self.env.set_monitor_flags(false, false);
        self.shared.running.store(false, Ordering::SeqCst);
    }

    /// One tick of the state machine, then the launch of what it asked for.
    fn step(
        &self,
        mon: &mut MonRun<BoxClock, StageSpawner>,
        queue: &Rc<RefCell<Vec<Launch>>>,
        closes: &Closes,
    ) {
        #[cfg(test)]
        if self.shared.panic_next.swap(false, Ordering::SeqCst) {
            panic!("monitor step: injected by a test");
        }
        let pin = self.env.latest_pinned_run();
        // No leader bound yet: nothing to watch and no snapshot to read, so no stage starts. A
        // stage that runs is still polled (its leader may have ended) and off still stops.
        let on = lock(&self.store).data().state.on;
        if pin.is_none() && !mon.running() && on {
            self.flags(on, mon);
            return;
        }
        let base: RefCell<Option<Arc<TreeBase>>> = RefCell::new(None);
        {
            let mut g = lock(&self.store);
            run_tick(mon, &mut g, self, pin.as_ref(), &base);
        }
        // The guard is gone: the tools' desk may be taken now (closes first, so an ended scan's
        // slot is shut before its draft's opens).
        self.close_stages(closes);
        for n in mon.take_notices() {
            self.shared.notice(n);
        }
        let launches: Vec<Launch> = queue.borrow_mut().drain(..).collect();
        let mut started = true;
        for l in launches {
            started &= self.launch(l, pin.as_ref(), base.borrow_mut().take());
        }
        let on = lock(&self.store).data().state.on;
        // A stage that did not start holds no slot, though the machine sees it until its poll.
        let running = mon.running() && started;
        self.env.set_monitor_flags(on, running);
        self.shared.running.store(running, Ordering::SeqCst);
    }

    fn flags(&self, on: bool, mon: &MonRun<BoxClock, StageSpawner>) {
        let running = mon.running();
        self.env.set_monitor_flags(on, running);
        self.shared.running.store(running, Ordering::SeqCst);
    }

    /// Closes the tools slots of the stages the last tick ended or stopped; never called with
    /// the store guard held.
    fn close_stages(&self, closes: &Closes) {
        let done: Vec<(String, Stage)> = closes.borrow_mut().drain(..).collect();
        for (scan_id, stage) in done {
            self.env.close_monitor_stage(&scan_id, stage);
        }
    }

    /// Opens the stage in the tools, then spawns its session (never the other way round: the
    /// session's init event must land on the new slot). False when it did not start.
    fn launch(&self, l: Launch, pin: Option<&PinnedRun>, base: Option<Arc<TreeBase>>) -> bool {
        let mut slot = lock(&l.slot);
        if !matches!(*slot, Slot::Waiting) {
            return false;
        }
        let req = l.req;
        let fail = |slot: &mut Slot, why: String| {
            self.shared.notice(format!(
                "monitor: the {} stage of scan {} did not start ({why})",
                stage_name(req.stage),
                req.scan_id
            ));
            *slot = Slot::Ended(StageEnd::Failed(NOT_STARTED));
            false
        };
        let Some(pin) = pin else {
            return fail(&mut slot, "no team run is pinned".into());
        };
        let base: Option<Arc<dyn BaseSource + Send + Sync>> = match req.stage {
            Stage::Scan => None,
            Stage::Draft => base.map(|b| b as Arc<dyn BaseSource + Send + Sync>),
        };
        let input = StageInput {
            lines: req.lines.clone(),
            base,
            identifiers: self.identifiers(),
        };
        self.env.open_monitor_stage(&req.scan_id, req.stage, input);
        let session = match SessionId::generate() {
            Ok(s) => s,
            Err(e) => {
                self.env.close_monitor_stage(&req.scan_id, req.stage);
                return fail(&mut slot, e.to_string());
            }
        };
        let spec = MonitorSpec {
            scan_id: req.scan_id.clone(),
            stage: req.stage,
            digest: req.digest.clone(),
            session,
        };
        let wenv = WorkerEnv {
            run: Arc::new(Mutex::new(Some(pin.clone()))),
            ..self.setup.workers.clone()
        };
        match Worker::spawn_monitor(&wenv, &spec, req.brief.clone()) {
            Ok(mut w) => {
                let lines = w.take_lines();
                let tracker = w.tracker();
                let (env, shared) = (Arc::clone(&self.env), Arc::clone(&self.shared));
                let (scan_id, stage) = (req.scan_id.clone(), req.stage);
                let reader = std::thread::Builder::new()
                    .name(format!("vr-monitor-{scan_id}"))
                    .spawn(move || {
                        for line in lines.iter() {
                            let Event::Init(init) = stream::parse_line(&line) else {
                                continue;
                            };
                            if let Err(why) = env.monitor_init(&scan_id, stage, &init) {
                                tracker.kill();
                                shared.notice(format!(
                                    "monitor: the {} stage of scan {scan_id} was stopped: {why}",
                                    stage_name(stage)
                                ));
                            }
                        }
                    });
                if let Err(e) = reader {
                    w.kill();
                    self.env.close_monitor_stage(&req.scan_id, req.stage);
                    return fail(&mut slot, format!("no reader thread: {e}"));
                }
                *slot = Slot::Running(w);
                true
            }
            Err(e) => {
                self.env.close_monitor_stage(&req.scan_id, req.stage);
                fail(&mut slot, e.to_string())
            }
        }
    }

    /// MON-6 identifiers of the watched run: [`mon6_identifiers`] on the leader view's board.
    fn identifiers(&self) -> Vec<String> {
        mon6_identifiers(&self.repo, lock(&self.shared.view).board.as_ref())
    }

    /// The PR lane after a tick: a finished commit hands over its notices; with none running,
    /// the next proposal `mon_pr::next_auto` picks is claimed and committed on a thread of its
    /// own. Nothing runs without a PR setup or while monitoring is off (`next_auto`).
    fn pr_lane(&self, lane: &mut PrLane) {
        if let Some(job) = lane.job.take() {
            match job.rx.try_recv() {
                Ok(notes) => {
                    let _ = job.thread.join();
                    self.pr_notes(notes);
                }
                Err(TryRecvError::Empty) => lane.job = Some(job),
                Err(TryRecvError::Disconnected) => {
                    let _ = job.thread.join();
                    self.release(&job.id, "stopped after an internal error");
                }
            }
            return;
        }
        let Some(cfg) = &self.setup.pr else {
            return;
        };
        // One branch per team run (D-WS2-8): before the leader tab's run is known (a restart,
        // before `set_leader`) a commit could only go to a runtime run beside the leader's.
        let (session, team_run) = {
            let v = lock(&self.shared.view);
            (v.leader.clone(), v.run.clone())
        };
        let Some(team_run) = team_run.filter(|r| !r.is_empty()) else {
            return;
        };
        let run = mon_pr::run_key(Some(&team_run), self.shared.epoch);
        if let Some(s) = session.filter(|s| !lane.legacy_refused.contains(s))
            && let Err(e) = mon_pr::adopt_legacy(&self.store, &s, &run)
        {
            // Told once per session: a store that refuses writes is not asked every tick.
            self.shared.notice(format!(
                "monitor: the open branch of the leader's earlier session was not taken over ({e})"
            ));
            lane.legacy_refused.insert(s);
        }
        let picked = {
            let g = lock(&self.store);
            let f = g.data();
            mon_pr::next_auto(f)
                .filter(|id| !lane.refused.contains(id))
                .map(|id| {
                    let scan = f
                        .proposals
                        .iter()
                        .find(|p| p.proposal.id == id)
                        .map(|p| p.scan_id.clone())
                        .unwrap_or_default();
                    let rules = mon_pr::rules_of(f, &scan);
                    (id, rules)
                })
        };
        let Some((id, rules)) = picked else {
            return;
        };
        match mon_pr::claim_auto(&self.store, &id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                // Asked once per proposal: a store that refuses writes is not asked every tick.
                lane.refused.insert(id.clone());
                self.shared
                    .notice(format!("monitor: {id} was not taken for its commit ({e})"));
                return;
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let input = LaneInput {
            cfg: cfg.clone(),
            store: Arc::clone(&self.store),
            run,
            identifiers: self.identifiers(),
            rules,
            scratch: self.setup.state.join(TEAM_DIR),
            lang: self.setup.lang,
            cancel: Arc::clone(&cancel),
        };
        let (tx, rx) = mpsc::channel();
        let job_id = id.clone();
        let started = std::thread::Builder::new()
            .name("vr-monitor-pr".into())
            .spawn(move || {
                let _ = tx.send(input.commit(&job_id));
            });
        match started {
            Ok(thread) => {
                lane.job = Some(LaneJob {
                    id,
                    rx,
                    thread,
                    cancel,
                })
            }
            Err(e) => self.release(&id, &format!("did not start (no thread: {e})")),
        }
    }

    /// Stops the lane at the thread's end: the running commit's check is killed and nothing
    /// more is started; it is waited for up to [`STOP_WAIT`] (a git or gh call ends within its
    /// own limit after that, and the next start gives an unfinished proposal back).
    fn stop_lane(&self, lane: &mut PrLane) {
        let Some(job) = lane.job.take() else {
            return;
        };
        job.cancel.store(true, Ordering::SeqCst);
        match job.rx.recv_timeout(STOP_WAIT) {
            Ok(notes) => {
                let _ = job.thread.join();
                self.pr_notes(notes);
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = job.thread.join();
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    fn pr_notes(&self, notes: Vec<PrNote>) {
        for n in notes {
            self.shared.notice(n.text);
        }
    }

    /// `id` claimed by the lane but not committed: `waiting` again (it stays marked as taken, so
    /// the lane does not take it again; `a` still can), with a notice.
    fn release(&self, id: &str, why: &str) {
        let note = match release_applying(&self.store, Some(id)) {
            Ok(_) => format!("monitor: the commit of {id} {why}; it waits again"),
            Err(e) => format!("monitor: the commit of {id} {why}; it was not given back ({e})"),
        };
        self.shared.notice(note);
    }
}

/// The team run of the view's approve and revert (code-chosen): the watched leader tab's team
/// run id, else this runtime's start (`mon_pr::run_key`). The PR lane commits only once a
/// leader tab's run is known.
fn run_key_of(shared: &Shared) -> String {
    let run = lock(&shared.view).run.clone();
    mon_pr::run_key(run.as_deref(), shared.epoch)
}

/// The PR lane's state on the monitor thread.
#[derive(Default)]
struct PrLane {
    /// The commit that runs now (one at a time).
    job: Option<LaneJob>,
    /// Proposals whose claim the store refused this runtime: not asked again every tick.
    refused: BTreeSet<String>,
    /// Leader sessions whose legacy run the store refused to hand over: not asked again.
    legacy_refused: BTreeSet<String>,
}

/// One automatic commit on its own thread.
struct LaneJob {
    id: String,
    rx: Receiver<Vec<PrNote>>,
    thread: JoinHandle<()>,
    /// Set when the monitor thread stops: the check is killed, nothing more is started.
    cancel: Arc<AtomicBool>,
}

/// What an automatic commit's thread owns.
struct LaneInput {
    cfg: PrConfig,
    store: Arc<Mutex<MonitorStore>>,
    run: String,
    identifiers: Vec<String>,
    rules: Vec<String>,
    scratch: PathBuf,
    lang: Lang,
    cancel: Arc<AtomicBool>,
}

impl LaneInput {
    fn commit(&self, id: &str) -> Vec<PrNote> {
        let gate = PluginCheck {
            cancel: Some(Arc::clone(&self.cancel)),
            ..PluginCheck::default()
        };
        let job = PrJob {
            cfg: &self.cfg,
            store: &self.store,
            run: &self.run,
            gate: &gate,
            scratch: &self.scratch,
            lang: self.lang,
            cancel: &self.cancel,
        };
        let ctx = ProposalContext {
            destination: Destination::Repo,
            identifiers: &self.identifiers,
            rules_findings: &self.rules,
        };
        mon_pr::commit(&job, id, How::Auto(ctx))
    }
}

/// Gives text proposals for the plugin repository left `applying` their `waiting` state back
/// (`only`: that one proposal), in one store write tried again once when another writer moved
/// the file on. A proposal an unsettled legacy landing names keeps its state (the start
/// reconcile settles it). The ids given back.
fn release_applying(
    store: &Mutex<MonitorStore>,
    only: Option<&str>,
) -> Result<Vec<String>, MonStoreError> {
    let mut released = Vec::new();
    let mut edit = |f: &mut MonitorFile| {
        released.clear();
        let settling: Vec<String> = f
            .mrs
            .iter()
            .filter(|m| m.phase.in_progress())
            .map(|m| m.proposal.clone())
            .collect();
        for p in &mut f.proposals {
            if p.state == ProposalState::Applying
                && p.proposal.kind == ProposalKind::Text
                && p.proposal.destination == Destination::Repo
                && only.is_none_or(|id| id == p.proposal.id)
                && !settling.contains(&p.proposal.id)
            {
                p.state = ProposalState::Waiting;
                released.push(p.proposal.id.clone());
            }
        }
    };
    {
        let mut g = lock(store);
        if released_needed(g.data(), only) {
            match g.update(&mut edit) {
                Err(MonStoreError::Stale { .. }) => g.update(&mut edit).map(drop)?,
                r => r.map(drop)?,
            }
        }
    }
    Ok(released)
}

/// A proposal [`release_applying`] would give back exists (nothing is written otherwise).
fn released_needed(f: &MonitorFile, only: Option<&str>) -> bool {
    f.proposals.iter().any(|p| {
        p.state == ProposalState::Applying
            && p.proposal.kind == ProposalKind::Text
            && p.proposal.destination == Destination::Repo
            && only.is_none_or(|id| id == p.proposal.id)
    })
}

/// MON-6 identifiers of a watched run (code-chosen): the repo folder name and the Files paths
/// of `board`'s rows (the leader view's board), each once. The one definition the scan's
/// validation and the Monitor view's approve-time check share, so they cannot drift apart.
pub fn mon6_identifiers(repo: &Path, board: Option<&Board>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(name) = repo.file_name().and_then(|n| n.to_str()) {
        ids.push(name.to_owned());
    }
    for r in board.iter().flat_map(|b| &b.rows) {
        for f in &r.files {
            if !f.is_empty() && !ids.contains(f) {
                ids.push(f.clone());
            }
        }
    }
    ids
}

/// One `MonRun::tick` with this runtime's inputs, the store handle held by the caller.
fn run_tick(
    mon: &mut MonRun<BoxClock, StageSpawner>,
    store: &mut MonitorStore,
    ctx: &Ctx,
    pin: Option<&PinnedRun>,
    base: &RefCell<Option<Arc<TreeBase>>>,
) -> crate::orch::mon_run::Step {
    let taps = lock(&ctx.shared.taps).clone();
    let (board, feature, leader) = {
        let v = lock(&ctx.shared.view);
        (v.board.clone(), v.feature.clone(), v.leader.clone())
    };
    let running = running_tasks(board.as_ref(), &ctx.env);
    let extras = std::collections::BTreeMap::<String, RowExtra>::new();
    let history = super::shared_history(&ctx.setup.state);
    let notices = RefCell::new(Vec::new());
    let targets = |rules: &[Finding]| -> Vec<TargetText> {
        let Some(pin) = pin else {
            return Vec::new();
        };
        match draft_base(pin, rules) {
            Ok((b, picked)) => {
                let texts = picked
                    .iter()
                    .filter_map(|t| {
                        b.file(t).map(|f| TargetText {
                            target: t.clone(),
                            text: f.text,
                        })
                    })
                    .collect();
                *base.borrow_mut() = Some(Arc::new(b));
                texts
            }
            Err(e) => {
                notices.borrow_mut().push(format!(
                    "monitor: the draft's rule base could not be read ({e})"
                ));
                Vec::new()
            }
        }
    };
    let tick = Tick {
        sources: Sources {
            repo: &ctx.repo,
            history: history.as_deref(),
            leader_session: leader.as_deref(),
            feature: feature.as_deref(),
            board: board.as_ref(),
            streams: taps.as_ref().map(|t| &t.streams),
            outcomes: taps.as_ref().map(|t| &t.outcomes),
            now: 0,
        },
        running: &running,
        max_verifiers: ctx.env.configured_caps().max_verifiers,
        extras: &extras,
        targets: &targets,
    };
    let step = mon.tick(store, &tick);
    for n in notices.into_inner() {
        ctx.shared.notice(n);
    }
    step
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Scan => "scan",
        Stage::Draft => "draft",
    }
}

/// The tasks holding a slot now: rows a developer works on (from the board) and the reviewer
/// and qc workers that run (verifier slots, AC-M4).
fn running_tasks(board: Option<&Board>, env: &ToolEnv) -> Vec<Running> {
    let mut out: Vec<Running> = board
        .map(|b| b.rows.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|r| {
            matches!(
                r.status_kind(),
                Some(Status::InProgress | Status::Running | Status::Merging)
            )
        })
        .map(|r| Running {
            id: r.id.clone(),
            role: SchedRole::Developer,
            files: r.files.clone(),
        })
        .collect();
    for w in env.team_live() {
        if matches!(w.agent.name(), "reviewer" | "qc") {
            out.push(Running {
                id: w.task_id.clone(),
                role: SchedRole::Verifier,
                files: Vec::new(),
            });
        }
    }
    out
}

/// The draft's rule base (code-chosen, USER-13): the Markdown rule files of the watched run's
/// pinned snapshot commit that name an accepted finding's `rule_ref`, at most
/// [`MAX_DRAFT_TARGETS`]; [`DEFAULT_TARGET`] when none does. Read from the verified plugin clone
/// (`mon_validate::d2_base`: only a commit on the accepted history).
fn draft_base(pin: &PinnedRun, rules: &[Finding]) -> Result<(TreeBase, Vec<String>), String> {
    let reader = pin.source.reader().map_err(|e| e.to_string())?;
    let tree = reader.tree(&pin.commit).map_err(|e| e.to_string())?;
    let md: Vec<String> = tree
        .into_iter()
        .filter(|e| {
            (e.path.starts_with("skills/") || e.path.starts_with("agents/"))
                && e.path.ends_with(".md")
                && e.mode == 0o100644
        })
        .map(|e| e.path)
        .collect();
    let all = mon_validate::d2_base(&pin.source, &pin.commit, &md).map_err(|e| e.to_string())?;
    let refs: Vec<&str> = rules
        .iter()
        .map(|f| f.rule_ref.trim())
        .filter(|r| !r.is_empty())
        .collect();
    let files: Vec<(&str, String)> = md
        .iter()
        .filter_map(|t| Some((t.as_str(), all.file(t)?.text)))
        .collect();
    let mut picked = pick_targets(files.iter().map(|(p, t)| (*p, t.as_str())), &refs);
    if picked.is_empty() && all.file(DEFAULT_TARGET).is_some() {
        picked.push(DEFAULT_TARGET.to_owned());
    }
    let base =
        mon_validate::d2_base(&pin.source, &pin.commit, &picked).map_err(|e| e.to_string())?;
    Ok((base, picked))
}

/// The draft's targets among `files` (path, text) in tree order: files that name one of `refs`
/// as a whole word, those that define it (a heading, table row or list item starting with it)
/// before those that only mention it, at most [`MAX_DRAFT_TARGETS`].
pub(super) fn pick_targets<'a>(
    files: impl Iterator<Item = (&'a str, &'a str)>,
    refs: &[&str],
) -> Vec<String> {
    let mut defines = Vec::new();
    let mut mentions = Vec::new();
    for (path, text) in files {
        if refs.iter().any(|r| defines_rule(text, r)) {
            defines.push(path.to_owned());
        } else if refs.iter().any(|r| names_rule(text, r)) {
            mentions.push(path.to_owned());
        }
    }
    defines.extend(mentions);
    defines.truncate(MAX_DRAFT_TARGETS);
    defines
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `rule` in `text` with no word character right before or after it (BASE-1 is not BASE-12).
fn names_rule(text: &str, rule: &str) -> bool {
    text.match_indices(rule)
        .any(|(i, _)| word_at(text, i, rule))
}

fn word_at(text: &str, i: usize, rule: &str) -> bool {
    let before = text[..i].chars().next_back();
    let after = text[i + rule.len()..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// A line whose content, after Markdown heading, list or table marks and emphasis, starts with
/// `rule` as a whole word.
fn defines_rule(text: &str, rule: &str) -> bool {
    text.lines().any(|line| {
        let t = line.trim_start();
        let marked = t.starts_with(['#', '|', '-', '*']);
        let head = t.trim_start_matches(['#', '|', '-', '*', ' ', '`']);
        marked && head.starts_with(rule) && word_at(head, 0, rule)
    })
}

/// AC-M9: settles the landings an earlier instance left non-terminal (`mon_apply::reconcile`),
/// once, under the store's flock; nothing to settle reads no work clone and runs no git.
pub fn reconcile_at_start(
    store: &Mutex<MonitorStore>,
    work: Option<&WorkConfig>,
    state: &Path,
    lang: Lang,
) -> Vec<String> {
    let needed = {
        let g = lock(store);
        let f = g.data();
        f.mrs.iter().any(|m| m.phase.in_progress()) || !mon_apply::abandoned(f).is_empty()
    };
    if !needed {
        return Vec::new();
    }
    let Some(cfg) = work else {
        return vec!["monitor: an interrupted rule landing waits; no work clone is set".into()];
    };
    // place: local-state — the work clone is vr-ide's own folder; an absent one is not cloned
    // here (cloning is a landing's job), so nothing is settled until it exists.
    if std::fs::symlink_metadata(&cfg.dir).is_err() {
        return vec![format!(
            "monitor: an interrupted rule landing waits; the work clone {} is missing",
            cfg.dir.display()
        )];
    }
    let w = match mon_apply::open_work(cfg) {
        Ok(w) => w,
        Err(kind) => {
            let n = mon_apply::Notice {
                proposal: String::new(),
                kind,
            };
            return vec![n.text(lang)];
        }
    };
    let scratch = state.join("team");
    let mut g = lock(store);
    let mut out = Vec::new();
    for _ in 0..2 {
        match g.update(|f| out = mon_apply::reconcile(&w, &scratch, f)) {
            Ok(_) => return out.iter().map(|n| n.text(lang)).collect(),
            Err(MonStoreError::Stale { .. }) => continue,
            Err(e) => {
                return vec![format!(
                    "monitor: the settled landings could not be stored ({e})"
                )];
            }
        }
    }
    vec!["monitor: the monitor store moved on twice during the start reconcile".into()]
}
