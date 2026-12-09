//! Low priority for everything the cleanup engine runs (AC-C4, SEC-C8): every child starts
//! below the supervision shim through [`command`], at nice 19 with the idle IO class asked for
//! (best effort: block queues without a scheduler ignore it), and the engine's own worker
//! thread lowers itself with [`lower_current_thread`]. No child is ever stopped with SIGSTOP:
//! a pause only keeps new children from starting; Stop or a deadline ends a child with SIGTERM,
//! then SIGKILL after [`TERM_GRACE`].

use std::ffi::OsString;
use std::io;
use std::os::unix::process::CommandExt;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use crate::supervise::watchdog::{Exit, Shimmed, SpawnOpts, Watchdog};

/// SIGTERM → SIGKILL for a cleanup child (02_plan-cleanup.md §1, time limits).
pub const TERM_GRACE: Duration = Duration::from_secs(3);
/// The nice value of every cleanup child and the worker thread.
pub const NICE: i32 = 19;
/// How often a running child's Stop flag and deadline are looked at.
const POLL: Duration = Duration::from_millis(50);

const IOPRIO_WHO_PROCESS: libc::c_long = 1;
const IOPRIO_CLASS_IDLE: libc::c_long = 3;
const IOPRIO_CLASS_SHIFT: u32 = 13;

/// The watchdog options of a cleanup child: no stall rule (a quiet `cargo clean` is fine),
/// [`TERM_GRACE`] between SIGTERM and SIGKILL.
pub fn spawn_opts() -> SpawnOpts {
    SpawnOpts {
        stall_after: None,
        grace: TERM_GRACE,
    }
}

/// `argv` below the shim with the wall limit `wall`, lowered to nice 19 and the idle IO class
/// before exec; the shim and everything it starts inherit both. The caller sets cwd, env and
/// stdio and starts it with [`Watchdog::spawn_shimmed`] and [`spawn_opts`].
pub fn command(argv: &[OsString], wall: Duration) -> Shimmed {
    let mut cmd = Watchdog::command(argv, Some(wall), TERM_GRACE);
    // SAFETY: setpriority and ioprio_set are plain syscalls (async-signal-safe); nothing
    // allocates. A failed ioprio_set is ignored on purpose (best effort, M2).
    unsafe {
        cmd.pre_exec(|| {
            rustix::process::setpriority_process(None, NICE)?;
            ioprio_idle(0);
            Ok(())
        });
    }
    cmd
}

/// Lowers the calling thread (only it) to nice 19 and the idle IO class. Each pass runs on a
/// fresh thread that calls this first.
pub fn lower_current_thread() {
    let tid = rustix::thread::gettid();
    let _ = rustix::process::setpriority_process(Some(tid), NICE);
    ioprio_idle(tid.as_raw_nonzero().get() as libc::c_long);
}

/// `ioprio_set(IOPRIO_WHO_PROCESS, who, IOPRIO_CLASS_IDLE)`; `who` 0 = the caller. The result
/// is ignored: priority is best effort.
fn ioprio_idle(who: libc::c_long) {
    // SAFETY: a raw syscall with integer arguments only.
    unsafe {
        libc::syscall(
            libc::SYS_ioprio_set,
            IOPRIO_WHO_PROCESS,
            who,
            IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT,
        );
    }
}

/// How a child ended under [`run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildEnd {
    /// It exited by itself (exit code or 128 + signal).
    Exited(i32),
    /// Stop or the deadline sent SIGTERM (and SIGKILL after [`TERM_GRACE`]).
    Ended { code: i32, by_stop: bool },
}

/// Starts `cmd` (from [`command`]) and waits for it until it exits, `stop()` turns true or
/// `deadline` passes; then SIGTERM to its group and SIGKILL [`TERM_GRACE`] later. A pause never
/// reaches a running child. The wait runs on its own thread so the stop flag is looked at
/// every 50 ms.
pub fn run(
    dog: &Arc<Watchdog>,
    cmd: &mut Shimmed,
    deadline: Instant,
    stop: &dyn Fn() -> bool,
) -> io::Result<ChildEnd> {
    let sup = dog.spawn_shimmed(cmd, spawn_opts())?;
    let tracker = sup.tracker();
    let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Exit>>(1);
    std::thread::Builder::new()
        .name("vr-cleanup-child".into())
        .spawn(move || {
            let _ = tx.send(sup.wait());
        })?;
    let mut ended: Option<(Instant, bool)> = None;
    loop {
        match rx.recv_timeout(POLL) {
            Ok(r) => {
                let exit = r?;
                return Ok(match ended {
                    Some((_, by_stop)) => ChildEnd::Ended {
                        code: exit.code(),
                        by_stop,
                    },
                    None => ChildEnd::Exited(exit.code()),
                });
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("the child's waiter ended"));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        match ended {
            None if stop() || now >= deadline => {
                ended = Some((now, stop()));
                tracker.terminate();
            }
            Some((at, _)) if now.saturating_duration_since(at) >= TERM_GRACE => {
                tracker.kill();
            }
            _ => {}
        }
    }
}
