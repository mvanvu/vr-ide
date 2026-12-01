//! Pacing of every cleanup pass (02_plan-cleanup.md §1 and M9, AC-C4): looked at before every
//! batch of 256 entries and before every item.
//!
//! - Input within the last 2 s, in this window or any other local window ([`INPUT_STAMP`]),
//!   pauses (looked at every 50 ms); no new item starts until 2 s after the last input.
//! - Pressure is relative: a baseline (median of 3 readings over 2 s) is taken when the pass
//!   starts; io or cpu `some avg10` above baseline + 20 pauses, above baseline + 10 slows (100 ms
//!   per batch). Pressure alone never holds a walk below one batch per second.
//! - Unlinks are capped at 512 per 100 ms.
//! - A pause never stops a running child and never sends it a signal; only Stop or the deadline
//!   end a pass ([`super::prio::run`] then sends SIGTERM).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::probe::{Clock, PSI_EVERY, Probes, Psi};

/// Entries per batch.
pub const BATCH: usize = 256;
/// Input this recent pauses a pass.
pub const INPUT_QUIET: Duration = Duration::from_secs(2);
/// How often a paused pass looks again.
pub const PAUSE_STEP: Duration = Duration::from_millis(50);
/// Points above the baseline that slow a pass.
pub const SLOW_ABOVE: f32 = 10.0;
/// Points above the baseline that pause a pass.
pub const PAUSE_ABOVE: f32 = 20.0;
/// Sleep per batch in slow mode.
pub const SLOW_SLEEP: Duration = Duration::from_millis(100);
/// Pressure never holds a walk longer than this between two batches.
pub const MIN_BATCH_EVERY: Duration = Duration::from_secs(1);
/// Unlinks per [`UNLINK_WINDOW`].
pub const UNLINK_CAP: usize = 512;
pub const UNLINK_WINDOW: Duration = Duration::from_millis(100);
/// Baseline readings and the time they are spread over.
pub const BASELINE_READS: usize = 3;
pub const BASELINE_SPAN: Duration = Duration::from_secs(2);
/// The file in the cleanup folder every local window rewrites (at most once per
/// [`STAMP_EVERY`], off the UI thread) while the user types, so typing in any window pauses
/// the pass of every window.
pub const INPUT_STAMP: &str = "input.stamp";
pub const STAMP_EVERY: Duration = Duration::from_secs(1);

/// Rewrites the input stamp of the cleanup folder `dir` (its mtime is what passes look at).
pub fn touch_input_stamp(dir: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    super::fsx::ensure_state_dir(dir)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC).bits() as i32)
        .open(dir.join(INPUT_STAMP))?;
    f.write_all(format!("{nanos}\n").as_bytes())
}

/// The input stamp's mtime (None: no stamp yet or unreadable).
fn stamp_time(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
}

/// Whether a pass goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Go,
    /// Stop was pressed or the deadline passed: end at once.
    Stop,
}

/// What a progress line shows besides the counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flow {
    #[default]
    Running,
    /// Slowed by pressure ("throttled: system busy").
    Slowed,
    /// Paused by pressure ("throttled: system busy").
    PausedBusy,
    /// Paused by the user's input.
    PausedInput,
}

/// What the walker and drainer call between batches.
pub trait Pace {
    /// Before a batch of [`BATCH`] entries.
    fn batch(&mut self) -> Gate;
    /// After `n` unlinks.
    fn unlinked(&mut self, n: usize) -> Gate;
}

/// No pacing (tests and tiny trees).
#[derive(Debug, Default, Clone, Copy)]
pub struct Unpaced;

impl Pace for Unpaced {
    fn batch(&mut self) -> Gate {
        Gate::Go
    }
    fn unlinked(&mut self, _n: usize) -> Gate {
        Gate::Go
    }
}

/// The pacing state of one pass.
pub struct Throttle {
    clock: Arc<dyn Clock>,
    probes: Arc<dyn Probes>,
    input: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    deadline: Instant,
    baseline: Psi,
    seen_input: u64,
    last_input: Option<Instant>,
    last_batch: Instant,
    psi: Option<(Instant, Psi)>,
    window: (Instant, usize),
    flow: Flow,
    /// The shared input stamp, its last mtime seen and when it was last looked at.
    stamp: Option<std::path::PathBuf>,
    stamp_seen: Option<std::time::SystemTime>,
    stamp_looked: Option<Instant>,
}

impl Throttle {
    /// A throttle for a pass ending at `deadline`; takes the pressure baseline first (2 s,
    /// on the pass's clock).
    pub fn new(
        clock: Arc<dyn Clock>,
        probes: Arc<dyn Probes>,
        input: Arc<AtomicU64>,
        stop: Arc<AtomicBool>,
        deadline: Instant,
    ) -> Throttle {
        let baseline = baseline(&*clock, &*probes, &stop);
        Throttle::with_baseline(clock, probes, input, stop, deadline, baseline)
    }

    /// As [`Throttle::new`] with a known baseline.
    pub fn with_baseline(
        clock: Arc<dyn Clock>,
        probes: Arc<dyn Probes>,
        input: Arc<AtomicU64>,
        stop: Arc<AtomicBool>,
        deadline: Instant,
        baseline: Psi,
    ) -> Throttle {
        let now = clock.now();
        let seen_input = input.load(Ordering::Relaxed);
        Throttle {
            clock,
            probes,
            input,
            stop,
            deadline,
            baseline,
            seen_input,
            last_input: None,
            last_batch: now,
            psi: None,
            window: (now, 0),
            flow: Flow::Running,
            stamp: None,
            stamp_seen: None,
            stamp_looked: None,
        }
    }

    /// Input of other windows: a change of the input stamp at `path` counts as input. A stamp
    /// written within the last [`INPUT_QUIET`] counts as input now.
    pub fn shared_input(mut self, path: std::path::PathBuf) -> Throttle {
        let seen = stamp_time(&path);
        let recent = seen
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < INPUT_QUIET);
        if recent {
            self.last_input = Some(self.clock.now());
        }
        self.stamp_seen = seen;
        self.stamp = Some(path);
        self
    }

    /// The time of the last input before the pass started (the UI thread saw it), so a pass
    /// started right after a key press waits its 2 s too.
    pub fn last_input_at(mut self, at: Option<Instant>) -> Throttle {
        self.last_input = at;
        self
    }

    pub fn baseline(&self) -> Psi {
        self.baseline
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Slowed or paused right now (the progress line's "throttled: system busy").
    pub fn flow(&self) -> Flow {
        self.flow
    }

    /// Stop pressed or the deadline passed.
    pub fn ended(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.clock.now() >= self.deadline
    }

    /// Notes input that arrived since the last look.
    fn note_input(&mut self, now: Instant) {
        let n = self.input.load(Ordering::Relaxed);
        if n != self.seen_input {
            self.seen_input = n;
            self.last_input = Some(now);
        }
        let due = self
            .stamp_looked
            .is_none_or(|t| now.saturating_duration_since(t) >= PAUSE_STEP);
        if let Some(path) = self.stamp.as_deref()
            && due
        {
            self.stamp_looked = Some(now);
            let t = stamp_time(path);
            if t.is_some() && t != self.stamp_seen {
                self.stamp_seen = t;
                self.last_input = Some(now);
            }
        }
    }

    fn typing(&self, now: Instant) -> bool {
        self.last_input
            .is_some_and(|t| now.saturating_duration_since(t) < INPUT_QUIET)
    }

    fn pressure(&mut self, now: Instant) -> Psi {
        match self.psi {
            Some((at, p)) if now.saturating_duration_since(at) < PSI_EVERY => p,
            _ => {
                let p = self.probes.psi();
                self.psi = Some((now, p));
                p
            }
        }
    }

    /// The highest rise of io or cpu pressure over the baseline.
    fn rise(&mut self, now: Instant) -> f32 {
        let p = self.pressure(now);
        let up = |v: Option<f32>, b: Option<f32>| match (v, b) {
            (Some(v), b) => v - b.unwrap_or(0.0),
            (None, _) => 0.0,
        };
        up(p.io, self.baseline.io).max(up(p.cpu, self.baseline.cpu))
    }

    /// Before an item (a child or a removal): waits until no input for 2 s; pressure pauses it
    /// too but never past one second since the last batch.
    pub fn before_item(&mut self) -> Gate {
        self.wait()
    }

    fn wait(&mut self) -> Gate {
        loop {
            if self.ended() {
                return Gate::Stop;
            }
            let now = self.clock.now();
            self.note_input(now);
            if self.typing(now) {
                self.flow = Flow::PausedInput;
                self.clock.sleep(PAUSE_STEP);
                continue;
            }
            let rise = self.rise(now);
            let held = now.saturating_duration_since(self.last_batch);
            if rise > PAUSE_ABOVE && held < MIN_BATCH_EVERY {
                self.flow = Flow::PausedBusy;
                self.clock.sleep(PAUSE_STEP.min(MIN_BATCH_EVERY - held));
                continue;
            }
            if rise > SLOW_ABOVE {
                self.flow = Flow::Slowed;
                // Never past one batch per second, also after a pause.
                let nap = SLOW_SLEEP.min(MIN_BATCH_EVERY.saturating_sub(held));
                if !nap.is_zero() {
                    self.clock.sleep(nap);
                }
                if self.ended() {
                    return Gate::Stop;
                }
            } else {
                self.flow = Flow::Running;
            }
            self.last_batch = self.clock.now();
            return Gate::Go;
        }
    }
}

impl Pace for Throttle {
    fn batch(&mut self) -> Gate {
        self.wait()
    }

    fn unlinked(&mut self, n: usize) -> Gate {
        let now = self.clock.now();
        if now.saturating_duration_since(self.window.0) >= UNLINK_WINDOW {
            self.window = (now, 0);
        }
        self.window.1 += n;
        if self.window.1 >= UNLINK_CAP {
            let left = UNLINK_WINDOW.saturating_sub(now.saturating_duration_since(self.window.0));
            self.clock.sleep(left);
            self.window = (self.clock.now(), 0);
        }
        if self.ended() { Gate::Stop } else { Gate::Go }
    }
}

/// Median of [`BASELINE_READS`] pressure readings spread over [`BASELINE_SPAN`], per field.
pub fn baseline(clock: &dyn Clock, probes: &dyn Probes, stop: &AtomicBool) -> Psi {
    let mut reads = Vec::with_capacity(BASELINE_READS);
    for i in 0..BASELINE_READS {
        if i > 0 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            clock.sleep(BASELINE_SPAN / (BASELINE_READS as u32 - 1));
        }
        reads.push(probes.psi());
    }
    let median = |f: fn(&Psi) -> Option<f32>| {
        let mut v: Vec<f32> = reads.iter().filter_map(f).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied()
    };
    Psi {
        io: median(|p| p.io),
        cpu: median(|p| p.cpu),
    }
}
