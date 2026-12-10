//! The disk cleanup engine (02_plan-cleanup.md rev 2.1, D127–D129).
//!
//! vr-ide code decides every step (USER-13). Nothing runs unattended: removal happens only
//! from the Disk Cleanup view after the user's confirm (D129). This module is the core the
//! view uses:
//!
//! - [`tick`] is the one call of the event loop. It runs on the UI thread and does no file I/O:
//!   it has the window's open roots written to the registry and the input stamp touched, off
//!   the thread.
//! - Every pass runs on a fresh worker thread at nice 19 / idle IO ([`prio`]), takes the
//!   per-user run lock ([`lock`]), logs ([`log`]), paces itself ([`throttle`]) and is boxed in
//!   time ([`SCAN_BOX`], [`RUN_MAX`]).
//! - Removal moves an item aside and drains it ([`fsx`]); what a pass leaves is finished by
//!   the next one.
//!
//! A remote window does nothing here: no thread, no file, no process (LocalOnly).

pub mod cat;
pub mod fsx;
pub mod lock;
pub mod log;
pub mod prio;
pub mod probe;
pub mod procscan;
pub mod registry;
pub mod size;
pub mod throttle;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use vr_config::CleanupSettings;

use crate::app::App;
use crate::supervise::watchdog::Watchdog;
use probe::{Clock, Probes, RealClock, SysProbes};
use throttle::Throttle;

/// The cleanup folder below vr-ide's state folder.
pub const DIR: &str = "cleanup";

/// Wall clock of a scan, pauses included.
pub const SCAN_BOX: Duration = Duration::from_secs(60);
/// The longest a confirmed run may take (the sum of its item limits, capped here).
pub const RUN_MAX: Duration = Duration::from_secs(30 * 60);
/// Item limits of a confirmed run.
pub const ITEM_PROBE: Duration = Duration::from_secs(10);
pub const ITEM_TOOL: Duration = Duration::from_secs(10 * 60);
pub const ITEM_CACHE: Duration = Duration::from_secs(15 * 60);
pub const ITEM_DRAIN: Duration = Duration::from_secs(10 * 60);

/// A registry entry that could not be written is tried again after this.
pub const REGISTRY_RETRY: Duration = Duration::from_secs(5);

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

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The engine's state in a window (one field of [`App`]).
pub struct Cleanup {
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
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) probes: Arc<dyn Probes>,
}

impl Default for Cleanup {
    fn default() -> Self {
        Cleanup {
            registry_roots: None,
            registry_job: None,
            registry_retry: None,
            stamp_due: false,
            stamp_at: None,
            stamp_job: None,
            seen_input: 0,
            clock: Arc::new(RealClock),
            probes: Arc::new(SysProbes::new()),
        }
    }
}

impl Cleanup {
    fn finish(&mut self, now: Instant) {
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
}

/// LOCAL's workspace roots; an SSH place's folders are never among them.
pub(crate) fn local_roots(app: &App) -> Vec<PathBuf> {
    let mut v = app.workspace.local_paths();
    v.sort();
    v.dedup();
    v
}

/// The event loop's call (`event_loop::background_pass`). No file I/O here: work goes to
/// threads. Returns whether something on screen changed (nothing does now; kept for the
/// caller's shape).
pub fn tick(app: &mut App, now: Instant) -> bool {
    // The window is LOCAL's: an SSH place never gets a registry entry (D127, D153).
    // Tests and windows without a state folder keep nothing.
    let Some(state) = app.state_dir.clone() else {
        return false;
    };
    let dir = state.join(DIR);
    let input = app.input_count;
    let roots = local_roots(app);
    app.cleanup.finish(now);
    let c = &mut app.cleanup;
    if input != c.seen_input {
        c.seen_input = input;
        c.stamp_due = true;
    }
    // The shared input stamp, read by a Disk Cleanup pass in any window ("paused while you
    // type"): at most once per second, off the UI thread; like the registry, only a window
    // with a local folder writes (D-DC1-2).
    let stamp_free = c
        .stamp_at
        .is_none_or(|t| now.saturating_duration_since(t) >= throttle::STAMP_EVERY);
    if c.stamp_due && stamp_free && c.stamp_job.is_none() && !roots.is_empty() {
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
        let (d, r) = (dir, roots.clone());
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
            Ok(j) => c.registry_job = Some((j, roots)),
            Err(_) => c.registry_retry = Some(now + REGISTRY_RETRY),
        }
    }
    false
}
