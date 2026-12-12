//! One cleanup pass per user at a time, across every vr-ide window (SEC-C5): an exclusive,
//! non-blocking `flock` on `<state>/cleanup/run.lock` (opened without following a link), held
//! for the whole pass, with an owner file next to it saying which process holds it.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, OFlags};
use rustix::io::Errno;

pub const RUN_LOCK: &str = "run.lock";
pub const RUN_OWNER: &str = "run.lock.owner";

/// How long a pass waits for the run lock before it says another pass holds it. A child any
/// thread of the window forks while a pass holds the lock (a terminal, a tool) keeps a copy of
/// it until its exec closes it (it is close-on-exec), so a pass started right after another can
/// find it held for a moment.
pub const RUN_LOCK_WAIT: Duration = Duration::from_secs(1);

/// The held run lock; dropping it releases the lock.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
}

fn flags() -> i32 {
    (OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32
}

impl RunLock {
    /// Takes the run lock of the cleanup folder `state`; None while another pass (this window's
    /// or another's) holds it.
    pub fn try_take(state: &Path) -> io::Result<Option<RunLock>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(flags())
            .open(state.join(RUN_LOCK))?;
        match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // The owner line is a hint for people; a failure to write it does not matter.
        if let Ok(mut f) = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(flags())
            .open(state.join(RUN_OWNER))
        {
            let _ = writeln!(f, "pid {} since {since}", std::process::id());
        }
        Ok(Some(RunLock { _file: file }))
    }

    /// [`RunLock::try_take`], tried again every 10 ms while the lock is held, for at most
    /// `wait` and not after `stop` is set; None when it is still held then.
    pub fn take_within(
        state: &Path,
        wait: Duration,
        stop: &AtomicBool,
    ) -> io::Result<Option<RunLock>> {
        let until = Instant::now() + wait;
        loop {
            if let Some(held) = Self::try_take(state)? {
                return Ok(Some(held));
            }
            if stop.load(Ordering::Relaxed) || Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
