//! The disk cleanup engine (02_plan-cleanup.md rev 2.1, D127–D129, USER-14).
//!
//! vr-ide code decides every step (USER-13). The only unattended work is the team janitor (the
//! AI team's own build output, USER-14); everything else runs only from the Disk Cleanup view
//! after the user's confirm (D129). This module is the core both use:
//!
//! - [`tick`] is the one call of the event loop. It runs on the UI thread and does no file I/O:
//!   it hands input counts to the running pass, collects pass results, starts the janitor pass
//!   when it is due, and has the window's open roots written to the registry off the thread.
//! - Every pass runs on a fresh worker thread at nice 19 / idle IO ([`prio`]), takes the
//!   per-user run lock ([`lock`]), logs ([`log`]), paces itself ([`throttle`]) and is boxed in
//!   time ([`SCAN_BOX`], [`JANITOR_BOX`], [`RUN_MAX`]).
//! - Removal moves an item aside and drains it ([`fsx`]); what a pass leaves is finished by
//!   the next one.
//!
//! A remote window does nothing here: no thread, no file, no process (LocalOnly).

pub mod cat;
pub mod fsx;
pub mod janitor;
pub mod lock;
pub mod log;
pub mod prio;
pub mod probe;
pub mod procscan;
pub mod registry;
pub mod throttle;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use vr_config::{CleanupMode, CleanupSettings};

use crate::app::App;
use crate::supervise::watchdog::Watchdog;
use probe::{Clock, Probes, RealClock, SysProbes};
use throttle::Throttle;

/// The cleanup folder below vr-ide's state folder.
pub const DIR: &str = "cleanup";

/// Wall clock of a scan, pauses included.
pub const SCAN_BOX: Duration = Duration::from_secs(60);
/// Wall clock of a janitor pass, pauses included.
pub const JANITOR_BOX: Duration = Duration::from_secs(60);
/// The longest a confirmed run may take (the sum of its item limits, capped here).
pub const RUN_MAX: Duration = Duration::from_secs(30 * 60);
/// Item limits of a confirmed run.
pub const ITEM_PROBE: Duration = Duration::from_secs(10);
pub const ITEM_TOOL: Duration = Duration::from_secs(10 * 60);
pub const ITEM_CACHE: Duration = Duration::from_secs(15 * 60);
pub const ITEM_DRAIN: Duration = Duration::from_secs(10 * 60);

/// Janitor triggers: every 10 minutes, and 30 s after the last input at the earliest.
pub const JANITOR_EVERY: Duration = Duration::from_secs(10 * 60);
pub const JANITOR_IDLE: Duration = Duration::from_secs(30);
/// While a heavy slot is (or was lately) busy, the janitor looks again this often, so a slot
/// going from busy to free starts a pass soon after.
pub const HEAVY_RECHECK: Duration = Duration::from_secs(30);
/// How long after a busy heavy slot the short recheck goes on (the load average lags).
pub const HEAVY_AFTER: Duration = Duration::from_secs(5 * 60);
/// A registry entry that could not be written is tried again after this.
pub const REGISTRY_RETRY: Duration = Duration::from_secs(5);
/// Below this charge a discharging battery holds the janitor (unless below the disk floor).
pub const BATTERY_MIN_PERCENT: u8 = 30;
const GIB: u64 = 1 << 30;

/// The deadline of a confirmed run of items with these limits, from `start`.
pub fn run_deadline(start: Instant, items: &[Duration]) -> Instant {
    let sum = items
        .iter()
        .fold(Duration::ZERO, |a, d| a.saturating_add(*d));
    start + sum.min(RUN_MAX)
}

/// The wall limit of a child started at `now` within a pass ending at `deadline`: it must be
/// gone, SIGKILL included, by the deadline. None when there is no time left for one.
pub fn child_wall(now: Instant, deadline: Instant) -> Option<Duration> {
    let left = deadline.saturating_duration_since(now);
    left.checked_sub(prio::TERM_GRACE).filter(|w| !w.is_zero())
}

/// Why the janitor did not run although it was due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Load average at or above half the cores.
    Load,
    /// On a discharging battery below [`BATTERY_MIN_PERCENT`].
    Battery,
    /// A short recheck found a heavy slot still busy: it ended after the probe (no lock, no
    /// log, no work); the full pass runs at the first look that finds the slot free.
    HeavyBusy,
}

/// Free space (the lowest over `paths`) is below `floor` bytes.
fn below_floor(probes: &dyn Probes, paths: &[PathBuf], floor: u64) -> bool {
    paths
        .iter()
        .filter_map(|p| probes.free_bytes(p))
        .any(|f| f < floor)
}

/// The janitor's machine gate (input idle is checked by [`tick`] before a pass starts): load
/// below half the cores and not on a low, discharging battery, unless free space (the lowest
/// over `paths`) is below `floor` bytes.
pub fn janitor_gate(probes: &dyn Probes, paths: &[PathBuf], floor: u64) -> Result<(), Hold> {
    if below_floor(probes, paths, floor) {
        return Ok(());
    }
    if probes
        .battery()
        .is_some_and(|b| b.discharging && b.percent < BATTERY_MIN_PERCENT)
    {
        return Err(Hold::Battery);
    }
    let half = probes.cores().max(1) as f32 / 2.0;
    match probes.load1() {
        Some(l) if l < half => Ok(()),
        _ => Err(Hold::Load),
    }
}

/// What a pass gets: where its state lives, its clock and probes, the window's input count and
/// the Stop flag, the settings and the roots of this window.
#[derive(Clone)]
pub struct Ctx {
    /// `<state>/cleanup`.
    pub dir: PathBuf,
    pub clock: Arc<dyn Clock>,
    pub probes: Arc<dyn Probes>,
    pub input: Arc<AtomicU64>,
    pub stop: Arc<AtomicBool>,
    /// When the UI thread last saw input before the pass started.
    pub last_input: Option<Instant>,
    pub settings: CleanupSettings,
    /// `cleanup.disk_floor_gb` in bytes.
    pub floor: u64,
    /// This window's local roots (other windows' come from the registry).
    pub roots: Vec<PathBuf>,
    pub dog: Arc<Watchdog>,
    /// A short recheck after a busy heavy slot: a slot still busy ends the pass after the
    /// probe ([`Hold::HeavyBusy`]).
    pub recheck: bool,
}

impl Ctx {
    /// The pass's throttle, its pressure baseline taken now; input in any local window
    /// pauses it.
    pub fn throttle(&self, deadline: Instant) -> Throttle {
        Throttle::new(
            Arc::clone(&self.clock),
            Arc::clone(&self.probes),
            Arc::clone(&self.input),
            Arc::clone(&self.stop),
            deadline,
        )
        .last_input_at(self.last_input)
        .shared_input(self.dir.join(throttle::INPUT_STAMP))
    }

    /// Local roots of every live window, this one's included. When the registry could not
    /// be read in full, [`registry::OpenRoots::holds`] holds every project item.
    pub fn open_roots(&self) -> registry::OpenRoots {
        let mut all = registry::open_roots(&self.dir, &registry::pid_alive);
        for r in &self.roots {
            all.add(r);
        }
        all
    }
}

/// The janitor's own work inside a pass (02_plan-cleanup.md row DC2, [`janitor::run`]); it
/// runs after the leftovers of earlier passes were finished and says what it removed.
pub type JanitorBody = fn(&Ctx, &mut Throttle, &mut log::Log) -> janitor::Done;

/// A body that does nothing (tests).
pub fn no_janitor(_: &Ctx, _: &mut Throttle, _: &mut log::Log) -> janitor::Done {
    janitor::Done::default()
}

/// What one janitor pass did.
#[derive(Debug, Clone, Default)]
pub struct PassReport {
    /// The machine gate held it.
    pub held: Option<Hold>,
    /// A heavy slot was busy when it started (None: unknown).
    pub heavy_busy: Option<bool>,
    /// Another window's pass held the run lock.
    pub locked_elsewhere: bool,
    /// The pass ran (lock taken, leftovers looked at, janitor body called).
    pub ran: bool,
    /// What happened to the leftovers of earlier passes.
    pub pending: Vec<fsx::Pending>,
    /// What the janitor body removed.
    pub done: janitor::Done,
    pub error: Option<String>,
}

/// What a worker sends back.
#[derive(Debug)]
pub enum Event {
    Janitor(PassReport),
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// One janitor pass on the calling thread (a fresh worker thread).
pub fn janitor_pass(ctx: &Ctx, body: JanitorBody) -> PassReport {
    prio::lower_current_thread();
    let mut report = PassReport {
        heavy_busy: ctx.probes.heavy_busy(),
        ..PassReport::default()
    };
    let mut paths = ctx.roots.clone();
    paths.push(ctx.dir.clone());
    if ctx.recheck
        && report.heavy_busy == Some(true)
        && !below_floor(&*ctx.probes, &paths, ctx.floor)
    {
        report.held = Some(Hold::HeavyBusy);
        return report;
    }
    if let Err(h) = janitor_gate(&*ctx.probes, &paths, ctx.floor) {
        report.held = Some(h);
        return report;
    }
    if let Err(e) = fsx::ensure_state_dir(&ctx.dir) {
        report.error = Some(e.to_string());
        return report;
    }
    let _lock = match lock::RunLock::try_take(&ctx.dir) {
        Ok(Some(l)) => l,
        Ok(None) => {
            report.locked_elsewhere = true;
            return report;
        }
        Err(e) => {
            report.error = Some(e.to_string());
            return report;
        }
    };
    let now = now_secs();
    let offset = crate::ui::ai_changes::utc_offset(now);
    let mut log = match log::Log::open(&ctx.dir, now, offset) {
        Ok(l) => l,
        Err(e) => {
            report.error = Some(e.to_string());
            return report;
        }
    };
    log::prune(&ctx.dir, log::KEEP_DAYS);
    log.line(now, "janitor: pass starts");
    let deadline = ctx.clock.now() + JANITOR_BOX;
    let mut throttle = ctx.throttle(deadline);
    report.ran = true;
    match fsx::finish_pending(&ctx.dir, &mut throttle) {
        Ok(done) => {
            for p in &done {
                log.line(now_secs(), &pending_line(p));
            }
            report.pending = done;
        }
        Err(e) => log.line(now_secs(), &format!("janitor: trash list: {e}")),
    }
    if !throttle.ended() {
        report.done = body(ctx, &mut throttle, &mut log);
    }
    log.line(now_secs(), "janitor: pass ends");
    report
}

fn pending_line(p: &fsx::Pending) -> String {
    match p {
        fsx::Pending::Finished(e, d) => {
            format!("pending removal finished: {} ({d:?})", e.path.display())
        }
        fsx::Pending::Mismatch(e) => format!(
            "pending removal dropped, the path holds something else now: {}",
            e.path.display()
        ),
        fsx::Pending::Restored(e) => format!(
            "a folder swapped in during a removal was moved back from {}",
            e.path.display()
        ),
        fsx::Pending::Left(e, d) => {
            format!(
                "pending removal left for later: {} ({d:?})",
                e.path.display()
            )
        }
    }
}

/// The engine's state in a window (one field of [`App`]).
pub struct Cleanup {
    worker: Option<JoinHandle<()>>,
    rx: Option<Receiver<Event>>,
    /// The window's input count as the running pass sees it.
    input: Arc<AtomicU64>,
    /// Set to end the running pass at its next batch.
    stop: Arc<AtomicBool>,
    janitor_next: Option<Instant>,
    /// A full pass is due at the next look from then on, a heavy slot busy or not (every
    /// [`JANITOR_EVERY`] after the last pass that ran).
    full_due: Option<Instant>,
    /// The roots the registry holds for this window (set once the writer succeeded).
    registry_roots: Option<Vec<PathBuf>>,
    /// The running writer and the roots it writes; it answers whether the write succeeded.
    registry_job: Option<(JoinHandle<bool>, Vec<PathBuf>)>,
    /// A failed write is tried again from then on.
    registry_retry: Option<Instant>,
    /// Input arrived that the shared stamp does not show yet.
    stamp_due: bool,
    /// When the stamp writer last started.
    stamp_at: Option<Instant>,
    stamp_job: Option<JoinHandle<()>>,
    seen_input: u64,
    last_input: Option<Instant>,
    started: Option<Instant>,
    /// Short rechecks go on until then (a heavy slot was busy).
    recheck_until: Option<Instant>,
    /// The last janitor report (tests, DC2 notices).
    pub(crate) last_report: Option<PassReport>,
    /// A pass removed something: one notice to show.
    notice: Option<janitor::Done>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) probes: Arc<dyn Probes>,
    pub(crate) janitor_body: JanitorBody,
    dog: Arc<Watchdog>,
}

impl Default for Cleanup {
    fn default() -> Self {
        Cleanup {
            worker: None,
            rx: None,
            input: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            janitor_next: None,
            full_due: None,
            registry_roots: None,
            registry_job: None,
            registry_retry: None,
            stamp_due: false,
            stamp_at: None,
            stamp_job: None,
            seen_input: 0,
            last_input: None,
            started: None,
            recheck_until: None,
            last_report: None,
            notice: None,
            clock: Arc::new(RealClock),
            probes: Arc::new(SysProbes::new()),
            janitor_body: janitor::run,
            dog: Watchdog::new(),
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        // The running pass ends at its next batch; nobody waits for it.
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Cleanup {
    /// A pass is running in this window.
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    /// When the next janitor pass is due (None: at the first idle moment).
    pub fn janitor_next(&self) -> Option<Instant> {
        self.janitor_next
    }

    fn finish(&mut self, now: Instant) {
        // Looked at before the channel is drained: a worker that has ended sent its report
        // before, so draining after this never loses it.
        let ended = self.worker.as_ref().is_some_and(|w| w.is_finished());
        if let Some(rx) = &self.rx {
            while let Ok(Event::Janitor(r)) = rx.try_recv() {
                if r.heavy_busy == Some(true) {
                    self.recheck_until = Some(now + HEAVY_AFTER);
                }
                let short = self.recheck_until.is_some_and(|u| now < u)
                    && (r.heavy_busy == Some(true) || r.held.is_some() || r.locked_elsewhere);
                self.janitor_next = Some(now + if short { HEAVY_RECHECK } else { JANITOR_EVERY });
                if r.ran {
                    self.full_due = Some(now + JANITOR_EVERY);
                }
                if r.done.removed > 0 {
                    self.notice = Some(r.done.clone());
                }
                self.last_report = Some(r);
            }
        }
        if ended {
            if let Some(w) = self.worker.take() {
                let _ = w.join();
            }
            self.rx = None;
            // A pass that ended without a report (a panic) waits a full period.
            if self.janitor_next.is_none_or(|t| t <= now) {
                self.janitor_next = Some(now + JANITOR_EVERY);
            }
        }
        if self
            .registry_job
            .as_ref()
            .is_some_and(|(j, _)| j.is_finished())
            && let Some((j, roots)) = self.registry_job.take()
        {
            // SEC-C5: only a written entry counts; anything else is tried again.
            if j.join().unwrap_or(false) {
                self.registry_roots = Some(roots);
                self.registry_retry = None;
            } else {
                self.registry_retry = Some(now + REGISTRY_RETRY);
            }
        }
        if self.stamp_job.as_ref().is_some_and(|j| j.is_finished())
            && let Some(j) = self.stamp_job.take()
        {
            let _ = j.join();
        }
    }

    fn start_janitor(&mut self, ctx: Ctx) {
        let (tx, rx): (Sender<Event>, Receiver<Event>) = std::sync::mpsc::channel();
        let body = self.janitor_body;
        let spawned = std::thread::Builder::new()
            .name("vr-cleanup".into())
            .spawn(move || {
                let r = janitor_pass(&ctx, body);
                let _ = tx.send(Event::Janitor(r));
            });
        match spawned {
            Ok(h) => {
                self.worker = Some(h);
                self.rx = Some(rx);
            }
            Err(_) => self.janitor_next = Some(self.clock.now() + JANITOR_EVERY),
        }
    }
}

/// LOCAL's workspace roots; an SSH place's folders are never among them.
pub(crate) fn local_roots(app: &App) -> Vec<PathBuf> {
    let mut v = app.workspace.local_paths();
    v.sort();
    v.dedup();
    v
}

/// One info notice for a janitor pass that removed something (02_plan-cleanup.md §3).
fn show_notice(app: &mut App) -> bool {
    let Some(d) = app.cleanup.notice.take() else {
        return false;
    };
    let log = d
        .log
        .as_deref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let items = crate::i18n::pick(
        d.removed,
        app.tf("cleanup.janitor_items_one", &[]),
        app.tf("cleanup.janitor_items", &[("count", &d.removed)]),
    );
    // Items that held no bytes (empty leftovers) must not read as "freed 0 B".
    let text = if d.freed > 0 {
        let size = janitor::size_label(d.freed);
        app.tf(
            "cleanup.janitor_freed",
            &[("size", &size), ("items", &items), ("log", &log)],
        )
    } else {
        app.tf(
            "cleanup.janitor_removed",
            &[("items", &items), ("log", &log)],
        )
    };
    app.info(text);
    true
}

/// The event loop's call (`event_loop::background_pass`). No file I/O here: work goes to
/// threads. Returns whether something on screen changed.
pub fn tick(app: &mut App, now: Instant) -> bool {
    // The window is LOCAL's: its janitor serves local roots only (D127, D153); an SSH place
    // never starts a pass or gets a registry entry.
    // Tests and windows without a state folder keep nothing.
    let Some(state) = app.ai.state_dir.clone() else {
        return false;
    };
    let dir = state.join(DIR);
    let input = app.input_count;
    let roots = local_roots(app);
    let settings = app.settings.cleanup.clone();
    let floor = app.settings.cleanup.disk_floor_gb.saturating_mul(GIB);
    app.cleanup.finish(now);
    let shown = show_notice(app);
    let c = &mut app.cleanup;
    let started = *c.started.get_or_insert(now);
    if input != c.seen_input {
        c.seen_input = input;
        c.input.store(input, Ordering::Relaxed);
        c.last_input = Some(now);
        c.stamp_due = true;
    }
    // The shared input stamp: at most once per second, off the UI thread; like the registry,
    // only a window with a local folder writes (D-DC1-2). With cleanup.team off no pass runs,
    // so nothing reads the stamp and typing touches no file.
    let stamp_free = c
        .stamp_at
        .is_none_or(|t| now.saturating_duration_since(t) >= throttle::STAMP_EVERY);
    let pass_can_run = settings.team != CleanupMode::Off;
    if !pass_can_run {
        c.stamp_due = false;
    }
    if c.stamp_due && stamp_free && c.stamp_job.is_none() && !roots.is_empty() && pass_can_run {
        let d = dir.clone();
        let job = std::thread::Builder::new()
            .name("vr-cleanup-input".into())
            .spawn(move || {
                if let Err(e) = throttle::touch_input_stamp(&d) {
                    tracing::warn!("cleanup: input stamp not written: {e}");
                }
            });
        if let Ok(j) = job {
            c.stamp_job = Some(j);
            c.stamp_at = Some(now);
            c.stamp_due = false;
        }
    }
    // The registry: a window that never had a local root writes nothing; a failed write is
    // tried again until it succeeds.
    let changed = match &c.registry_roots {
        Some(old) => *old != roots,
        None => !roots.is_empty(),
    };
    let retry_ok = c.registry_retry.is_none_or(|t| now >= t);
    if changed && retry_ok && c.registry_job.is_none() {
        let (d, r) = (dir.clone(), roots.clone());
        let pid = std::process::id();
        let job = std::thread::Builder::new()
            .name("vr-cleanup-registry".into())
            .spawn(move || match registry::write_entry(&d, pid, &r) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("cleanup: registry entry not written, will retry: {e}");
                    false
                }
            });
        match job {
            Ok(j) => c.registry_job = Some((j, roots.clone())),
            Err(_) => c.registry_retry = Some(now + REGISTRY_RETRY),
        }
    }
    // The janitor (USER-14): due, idle for 30 s, nothing running, not turned off.
    if settings.team != CleanupMode::Auto || c.worker.is_some() {
        return shown;
    }
    if c.janitor_next.is_some_and(|t| now < t) {
        return shown;
    }
    let quiet_since = c.last_input.unwrap_or(started);
    if now.saturating_duration_since(quiet_since) < JANITOR_IDLE {
        c.janitor_next = Some(quiet_since + JANITOR_IDLE);
        return shown;
    }
    c.stop.store(false, Ordering::Relaxed);
    // A short recheck (a heavy slot was busy lately) before the next full pass is due only
    // probes the slot.
    let recheck = c.recheck_until.is_some_and(|u| now < u) && c.full_due.is_some_and(|t| now < t);
    let ctx = Ctx {
        dir,
        clock: Arc::clone(&c.clock),
        probes: Arc::clone(&c.probes),
        input: Arc::clone(&c.input),
        stop: Arc::clone(&c.stop),
        last_input: c.last_input,
        settings,
        floor,
        roots,
        dog: Arc::clone(&c.dog),
        recheck,
    };
    c.start_janitor(ctx);
    shown
}
