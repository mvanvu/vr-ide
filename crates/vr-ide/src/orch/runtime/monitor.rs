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
//!
//! Every decision here is code (USER-13): when to scan, which run's snapshot a stage reads, the
//! draft's targets, the identifiers, the reconcile and the stop.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::i18n::Lang;
use crate::orch::board::{Board, Status};
use crate::orch::mon_apply::{self, WorkConfig};
use crate::orch::mon_collect::{Outcome, OutcomeItem, Sources, StreamItem, Tap};
use crate::orch::mon_digest::TargetText;
use crate::orch::mon_model::{Finding, Stage};
use crate::orch::mon_run::{
    Clock, MonRun, RowExtra, Spawner, StageEnd, StageRequest, StageRun, Tick,
};
use crate::orch::mon_store::{MonStoreError, MonitorStore};
use crate::orch::mon_validate::{self, BaseSource, TreeBase};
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
    leader: Option<String>,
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

    /// The claude session id of the leader tab (its transcript is collected).
    pub fn set_leader(&self, session: Option<String>) {
        lock(&self.shared.view).leader = session;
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

/// The real spawner: it queues the stage for [`Ctx::launch`].
struct StageSpawner {
    queue: Rc<RefCell<Vec<Launch>>>,
    env: Arc<ToolEnv>,
}

impl Spawner for StageSpawner {
    fn spawn(&mut self, req: &StageRequest) -> Result<Box<dyn StageRun>, String> {
        let slot = Arc::new(Mutex::new(Slot::Waiting));
        self.queue.borrow_mut().push(Launch {
            req: req.clone(),
            slot: Arc::clone(&slot),
        });
        Ok(Box::new(MonStage {
            slot,
            env: Arc::clone(&self.env),
            scan_id: req.scan_id.clone(),
            stage: req.stage,
        }))
    }
}

/// One stage as the state machine sees it.
struct MonStage {
    slot: Arc<Mutex<Slot>>,
    env: Arc<ToolEnv>,
    scan_id: String,
    stage: Stage,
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
        // Its report can no longer be taken.
        self.env.close_monitor_stage(&self.scan_id, self.stage);
        *s = Slot::Ended(end);
        Some(end)
    }

    fn stop(&mut self) {
        let mut s = lock(&self.slot);
        if let Slot::Running(w) = &*s {
            // The whole group at once: the stage holds nothing worth a grace period.
            w.kill();
        }
        self.env.close_monitor_stage(&self.scan_id, self.stage);
        *s = Slot::Stopped;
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
        if matches!(
            stop.try_recv(),
            Ok(()) | Err(mpsc::TryRecvError::Disconnected)
        ) {
            return;
        }
        self.env
            .set_monitor(Arc::clone(&self.store), self.setup.state.clone());
        *lock(&self.shared.store) = Some(Arc::clone(&self.store));

        let queue: Rc<RefCell<Vec<Launch>>> = Rc::default();
        let spawner = StageSpawner {
            queue: Rc::clone(&queue),
            env: Arc::clone(&self.env),
        };
        let run_dir = self.setup.workers.run_dir.clone();
        // The clock moves into the state machine; the setup keeps the wall clock in its place.
        let clock = BoxClock(std::mem::replace(
            &mut self.setup.clock,
            Box::new(crate::orch::mon_run::SystemClock),
        ));
        let mut mon = MonRun::new(clock, spawner, run_dir);
        while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(self.setup.tick) {
            self.step(&mut mon, &queue);
        }
        mon.stop();
        for l in queue.borrow_mut().drain(..) {
            *lock(&l.slot) = Slot::Stopped;
        }
        self.env.set_monitor_flags(false, false);
        self.shared.running.store(false, Ordering::SeqCst);
    }

    /// One tick of the state machine, then the launch of what it asked for.
    fn step(&self, mon: &mut MonRun<BoxClock, StageSpawner>, queue: &Rc<RefCell<Vec<Launch>>>) {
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
        for n in mon.take_notices() {
            self.shared.notice(n);
        }
        let launches: Vec<Launch> = queue.borrow_mut().drain(..).collect();
        for l in launches {
            self.launch(l, pin.as_ref(), base.borrow_mut().take());
        }
        let on = lock(&self.store).data().state.on;
        self.flags(on, mon);
    }

    fn flags(&self, on: bool, mon: &MonRun<BoxClock, StageSpawner>) {
        let running = mon.running();
        self.env.set_monitor_flags(on, running);
        self.shared.running.store(running, Ordering::SeqCst);
    }

    /// Opens the stage in the tools, then spawns its session (never the other way round: the
    /// session's init event must land on the new slot).
    fn launch(&self, l: Launch, pin: Option<&PinnedRun>, base: Option<Arc<TreeBase>>) {
        let mut slot = lock(&l.slot);
        if !matches!(*slot, Slot::Waiting) {
            return;
        }
        let req = l.req;
        let fail = |slot: &mut Slot, why: String| {
            self.shared.notice(format!(
                "monitor: the {} stage of scan {} did not start ({why})",
                stage_name(req.stage),
                req.scan_id
            ));
            *slot = Slot::Ended(StageEnd::Failed(NOT_STARTED));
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
            }
            Err(e) => {
                self.env.close_monitor_stage(&req.scan_id, req.stage);
                fail(&mut slot, e.to_string());
            }
        }
    }

    /// MON-6 identifiers of the watched run (code-chosen): the repo folder name and the Files
    /// paths of the board's rows.
    fn identifiers(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if let Some(name) = self.repo.file_name().and_then(|n| n.to_str()) {
            ids.push(name.to_owned());
        }
        if let Some(b) = &lock(&self.shared.view).board {
            for r in &b.rows {
                for f in &r.files {
                    if !f.is_empty() && !ids.contains(f) {
                        ids.push(f.clone());
                    }
                }
            }
        }
        ids
    }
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
    let mut picked: Vec<String> = md
        .iter()
        .filter(|t| {
            all.file(t)
                .is_some_and(|f| refs.iter().any(|r| f.text.contains(r)))
        })
        .take(MAX_DRAFT_TARGETS)
        .cloned()
        .collect();
    if picked.is_empty() && all.file(DEFAULT_TARGET).is_some() {
        picked.push(DEFAULT_TARGET.to_owned());
    }
    let base =
        mon_validate::d2_base(&pin.source, &pin.commit, &picked).map_err(|e| e.to_string())?;
    Ok((base, picked))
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
