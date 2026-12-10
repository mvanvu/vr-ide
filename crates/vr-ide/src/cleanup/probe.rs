//! What the cleanup engine reads about the machine: time, free space, load, pressure and battery.
//! Everything goes through [`Clock`] and [`Probes`] so
//! the time boxes, pauses and gates are tested on fake time and fake numbers; the real
//! implementations read `/proc` and `/sys` only (no child process, no lock taken); before the
//! free-space reading after a removal they ask that file system to commit ([`commit_fs`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Time as the engine sees it.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
    fn sleep(&self, d: Duration);
}

/// The real clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// `some avg10` of /proc/pressure/{io,cpu}, 0..=100; None when not readable.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Psi {
    pub io: Option<f32>,
    pub cpu: Option<f32>,
}

/// The battery state; None from [`Probes::battery`] means no battery (mains only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub discharging: bool,
    /// Lowest charge of the batteries found, 0..=100.
    pub percent: u8,
}

/// The machine readings the engine needs.
pub trait Probes: Send + Sync {
    /// Free bytes for an unprivileged writer on the filesystem of `path`.
    fn free_bytes(&self, path: &Path) -> Option<u64>;
    /// Lets the file system of `path` commit what deletions freed, so the next
    /// [`Probes::free_bytes`] counts it: btrfs and ZFS give space back only at their next
    /// commit (btrfs: about every 30 s). Bounded, and over as soon as `stop` is set (Stop and
    /// quit never wait for it); nothing when it cannot.
    fn commit_frees(&self, _path: &Path, _stop: &AtomicBool) {}
    /// One-minute load average.
    fn load1(&self) -> Option<f32>;
    /// CPUs this process may use.
    fn cores(&self) -> usize;
    /// Pressure stall numbers; cpu falls back to the load per core when PSI is missing.
    fn psi(&self) -> Psi;
    fn battery(&self) -> Option<Battery>;
}

/// The real readings: `/proc` and `/sys`.
#[derive(Debug, Clone)]
pub struct SysProbes {
    pub proc_root: PathBuf,
    pub sys_root: PathBuf,
}

impl SysProbes {
    /// The probes of this machine.
    pub fn new() -> SysProbes {
        SysProbes {
            proc_root: PathBuf::from("/proc"),
            sys_root: PathBuf::from("/sys"),
        }
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.proc_root.join(rel)).ok()
    }
}

impl Default for SysProbes {
    fn default() -> Self {
        SysProbes::new()
    }
}

impl Probes for SysProbes {
    fn free_bytes(&self, path: &Path) -> Option<u64> {
        crate::monitor::disk_usage(path).map(|d| d.free)
    }

    fn commit_frees(&self, path: &Path, stop: &AtomicBool) {
        commit_fs(path, COMMIT_WAIT, stop);
    }

    fn load1(&self) -> Option<f32> {
        crate::monitor::parse_loadavg(&self.read("loadavg")?).map(|l| l[0])
    }

    fn cores(&self) -> usize {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }

    fn psi(&self) -> Psi {
        let some = |name: &str| parse_psi_some(&self.read(&format!("pressure/{name}"))?);
        let cpu = some("cpu").or_else(|| {
            let per_core = self.load1()? / self.cores().max(1) as f32;
            Some((per_core * 100.0).clamp(0.0, 100.0))
        });
        Psi {
            io: some("io"),
            cpu,
        }
    }

    fn battery(&self) -> Option<Battery> {
        read_battery(&self.sys_root.join("class/power_supply"))
    }
}

/// `avg10` of the `some` line of a /proc/pressure file.
pub fn parse_psi_some(text: &str) -> Option<f32> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let v: f32 = line
        .split_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?
        .parse()
        .ok()?;
    (v.is_finite() && v >= 0.0).then_some(v.min(100.0))
}

/// The batteries under `dir` (`/sys/class/power_supply`): discharging when any is, the lowest
/// capacity. None without a battery.
pub fn read_battery(dir: &Path) -> Option<Battery> {
    let mut found: Option<Battery> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        let read = |n: &str| std::fs::read_to_string(p.join(n)).map(|s| s.trim().to_string());
        if read("type").ok().as_deref() != Some("Battery") {
            continue;
        }
        let Some(percent) = read("capacity").ok().and_then(|c| c.parse::<u8>().ok()) else {
            continue;
        };
        let discharging = read("status").ok().as_deref() == Some("Discharging");
        let b = found.get_or_insert(Battery {
            discharging,
            percent,
        });
        b.discharging |= discharging;
        b.percent = b.percent.min(percent);
    }
    found
}

/// How long [`Probes::psi`] readings are reused by the throttle.
pub const PSI_EVERY: Duration = Duration::from_millis(250);

/// How long a free-space reading waits for [`commit_fs`]; a slower commit goes on alone and
/// the reading may then miss part of what was freed.
pub const COMMIT_WAIT: Duration = Duration::from_secs(5);

/// How often a wait for [`commit_fs`] looks at the Stop flag: a Stop or quit during a commit
/// is held back by this much at most, far inside quit's wait for the run.
pub const STOP_SLICE: Duration = Duration::from_millis(50);

/// The first value on `rx` within `wait`; None when the wait runs out, the sender is gone or
/// `stop` is set (looked at every [`STOP_SLICE`]).
pub fn recv_unless_stopped<T>(rx: &Receiver<T>, wait: Duration, stop: &AtomicBool) -> Option<T> {
    let end = Instant::now() + wait;
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        match rx.recv_timeout(left.min(STOP_SLICE)) {
            Ok(v) => return Some(v),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

/// `syncfs` on the file system of the folder `path`, waited for at most `wait` and not at all
/// once `stop` is set. It runs on its own thread (which inherits the caller's low CPU and IO
/// priority), so a slow or hung file system costs the caller `wait` at most, and a Stop
/// [`STOP_SLICE`]; the folder is opened as a directory only, so a FIFO or device in its place
/// never blocks the open. Returns whether the commit finished in time.
#[cfg(target_os = "linux")]
pub fn commit_fs(path: &Path, wait: Duration, stop: &AtomicBool) -> bool {
    use rustix::fs::{Mode, OFlags};
    /// A commit is in flight: one that outlived its wait is not joined by another.
    static COMMITTING: AtomicBool = AtomicBool::new(false);
    if stop.load(Ordering::Relaxed) || COMMITTING.swap(true, Ordering::AcqRel) {
        return false;
    }
    let path = path.to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("cleanup-commit".into())
        .spawn(move || {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NONBLOCK;
            let done = rustix::fs::open(&path, flags, Mode::empty())
                .and_then(rustix::fs::syncfs)
                .is_ok();
            COMMITTING.store(false, Ordering::Release);
            let _ = tx.send(done);
        });
    if spawned.is_err() {
        COMMITTING.store(false, Ordering::Release);
        return false;
    }
    recv_unless_stopped(&rx, wait, stop).unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
pub fn commit_fs(_path: &Path, _wait: Duration, _stop: &AtomicBool) -> bool {
    false
}
