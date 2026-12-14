//! ssh child processes: the launch channel as a [`Transport`], and short runs (probe, upload,
//! `-O check`, `-O exit`, `-G`) with a deadline, cancel and upload progress.
//!
//! Every child is the leader of its own process group, so a kill reaches whatever ssh started
//! (a `ProxyCommand` from the user's config included). A waiter thread first waits without
//! reaping (`WNOWAIT`), then marks the child gone and reaps it under the same lock a kill takes:
//! a kill never reaches a recycled process id. stderr is drained all the time into a bounded tail
//! so the remote side never blocks on a full pipe; that tail is shown only through
//! [`crate::error::details`] in a "Details" view and never logged (SEC-R26). While the child
//! runs, [`StderrNow`] reads everything it wrote to stderr so far.

use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

use crate::transport::{Killer, Transport};

/// Kept stderr tail, in bytes.
pub const STDERR_TAIL: usize = 16 * 1024;
/// Kept stdout of a short run, in bytes; more is read and dropped.
pub const STDOUT_MAX: usize = 64 * 1024;
/// How often a waiting caller looks at its cancel flag.
const CANCEL_SLICE: Duration = Duration::from_millis(50);
const UPLOAD_CHUNK: usize = 64 * 1024;
/// How long a finished child's stderr may take to reach its end (a grandchild can hold it).
const STDERR_WAIT: Duration = Duration::from_secs(2);
/// How long a kill waits for a child whose stdout already ended to exit by itself, so the exit
/// code that says why a launch failed (missing, mismatch, root) is not lost to the kill.
const EOF_GRACE: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Running,
    /// Exit code, `None` for a signal.
    Gone(Option<i32>),
}

struct Shared {
    pid: Pid,
    /// SIGKILL to the whole process group once the child exited, before it is reaped.
    kill_group_at_exit: bool,
    life: Mutex<Life>,
    cv: Condvar,
    tail: Mutex<Tail>,
    tail_cv: Condvar,
    /// The read end of the child's stderr, non-blocking. It is read only under the `tail` lock.
    stderr: Option<OwnedFd>,
}

#[derive(Default)]
struct Tail {
    buf: Vec<u8>,
    /// stderr reached its end (or there was none).
    done: bool,
}

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        if self.buf.len() > STDERR_TAIL {
            let cut = self.buf.len() - STDERR_TAIL;
            self.buf.drain(..cut);
        }
    }
}

impl Shared {
    /// Moves what stderr holds now into `t`, the locked tail, until the pipe is empty or ends.
    ///
    /// Trap: a byte leaves the pipe only here, under the tail lock, and lands in the tail before
    /// the lock is let go. So whoever takes the lock sees every byte written before it did,
    /// either in the tail already or read now; a reader that took bytes out of the pipe before
    /// taking the lock could hide them for a moment (ssh writes its host key warning to stderr
    /// before it starts askpass, and the question must not overtake the warning).
    fn drain(&self, t: &mut Tail) {
        let Some(fd) = &self.stderr else { return };
        let mut buf = [0u8; 4096];
        while !t.done {
            match rustix::io::read(fd, &mut buf) {
                Ok(0) => t.done = true,
                Ok(n) => t.push(buf.get(..n).unwrap_or_default()),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return,
                Err(_) => t.done = true,
            }
        }
        self.tail_cv.notify_all();
    }

    /// The stderr tail with everything written to stderr up to this call.
    fn now(&self) -> Vec<u8> {
        let mut t = lock(&self.tail);
        self.drain(&mut t);
        t.buf.clone()
    }

    /// The reader thread: waits for stderr outside the lock and drains it under the lock, until
    /// stderr ends.
    fn read_stderr(&self) {
        let Some(fd) = &self.stderr else { return };
        loop {
            let mut fds = [PollFd::new(fd, PollFlags::IN)];
            match poll(&mut fds, None) {
                Ok(_) | Err(Errno::INTR) => {}
                Err(_) => {
                    lock(&self.tail).done = true;
                    self.tail_cv.notify_all();
                    return;
                }
            }
            let mut t = lock(&self.tail);
            self.drain(&mut t);
            if t.done {
                return;
            }
        }
    }

    /// The stderr tail once stderr ended, or what is there after `STDERR_WAIT`.
    fn tail(&self) -> Vec<u8> {
        let deadline = Instant::now() + STDERR_WAIT;
        let mut t = lock(&self.tail);
        while !t.done {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            t = self
                .tail_cv
                .wait_timeout(t, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        t.buf.clone()
    }
}

impl Shared {
    fn kill(&self) {
        self.signal(Signal::KILL);
    }

    /// Sends `sig` to the child's process group while the child is not reaped yet.
    fn signal(&self, sig: Signal) {
        let life = lock(&self.life);
        if *life == Life::Running {
            // ESRCH: the group already ended.
            let _ = kill_process_group(self.pid, sig);
        }
    }
}

/// A running ssh child. Dropping it does not stop the process; use [`Proc::kill`].
pub struct Proc {
    sh: Arc<Shared>,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
}

/// Starts `cmd` in its own process group with piped standard streams.
pub fn spawn(mut cmd: Command) -> io::Result<Proc> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    start(cmd, false)
}

/// Starts `cmd` as the leader of a new session, which is also its own process group: it has no
/// controlling terminal, so nothing it starts can open `/dev/tty`. stdin is `/dev/null`, stdout
/// is discarded, stderr is drained into the tail. The child gets SIGTERM when the thread that
/// called this ends (`PR_SET_PDEATHSIG` follows the forking thread), so call it from a thread
/// that lives as long as the process (see `ssh::master`); a parent already gone at that point
/// makes the start fail. When the child exits, whatever is left in its process group (a
/// `ProxyCommand` that ignores SIGHUP and SIGTERM) gets SIGKILL while the exited leader still
/// holds the group id.
pub fn spawn_session(mut cmd: Command) -> io::Result<Proc> {
    use std::os::unix::process::CommandExt;
    let parent = rustix::process::getpid();
    // SAFETY: the hook only makes raw system calls (setsid, prctl, getppid) and builds its error
    // from a raw errno, so it neither allocates nor takes a lock between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            rustix::process::setsid()?;
            rustix::process::set_parent_process_death_signal(Some(Signal::TERM))?;
            if rustix::process::getppid() != Some(parent) {
                return Err(io::Error::from_raw_os_error(
                    rustix::io::Errno::SRCH.raw_os_error(),
                ));
            }
            Ok(())
        });
    }
    // stdout stays unread: `-N` prints nothing, and a pipe nobody reads could stall the child.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    start(cmd, true)
}

fn start(mut cmd: Command, kill_group_at_exit: bool) -> io::Result<Proc> {
    let mut child = cmd.spawn()?;
    let pid = Pid::from_child(&child);
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take().map(OwnedFd::from);
    if let Some(fd) = &stderr
        && let Err(e) = rustix::io::ioctl_fionbio(fd, true)
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.into());
    }
    let sh = Arc::new(Shared {
        pid,
        kill_group_at_exit,
        life: Mutex::new(Life::Running),
        cv: Condvar::new(),
        tail: Mutex::new(Tail {
            buf: Vec::new(),
            done: stderr.is_none(),
        }),
        tail_cv: Condvar::new(),
        stderr,
    });
    if sh.stderr.is_some() {
        let sh = sh.clone();
        thread::Builder::new()
            .name("vr-remote-ssh-stderr".into())
            .spawn(move || sh.read_stderr())?;
    }
    {
        let sh = sh.clone();
        thread::Builder::new()
            .name("vr-remote-ssh-wait".into())
            .spawn(move || reap(&sh, child))?;
    }
    Ok(Proc { sh, stdin, stdout })
}

fn reap(sh: &Shared, mut child: Child) {
    let exited = loop {
        match waitid(
            WaitId::Pid(sh.pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        ) {
            Err(rustix::io::Errno::INTR) => {}
            r => break r.is_ok(),
        }
    };
    if exited && sh.kill_group_at_exit {
        // The exited leader is not reaped yet, so its pid still names this group and no other
        // process. ESRCH: nothing was left.
        let _ = kill_process_group(sh.pid, Signal::KILL);
    }
    let mut life = lock(&sh.life);
    let code = child.wait().ok().and_then(|s| s.code());
    *life = Life::Gone(code);
    sh.cv.notify_all();
}

impl Proc {
    pub fn killer(&self) -> Killer {
        let sh = self.sh.clone();
        Killer::new(move || sh.kill())
    }

    pub fn kill(&self) {
        self.sh.kill();
    }

    /// Sends `sig` to the child's process group unless the child is already reaped.
    pub fn signal_group(&self, sig: Signal) {
        self.sh.signal(sig);
    }

    pub fn pid(&self) -> i32 {
        self.sh.pid.as_raw_nonzero().get()
    }

    /// The exit code once the child is gone: `Some(None)` after a signal, `None` while it runs
    /// past `timeout`.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<Option<i32>> {
        wait_life(&self.sh, timeout)
    }

    /// The last [`STDERR_TAIL`] bytes ssh and the remote side wrote to stderr; waits up to 2 s for
    /// its end, so call it once the child is gone.
    pub fn stderr_tail(&self) -> Vec<u8> {
        self.sh.tail()
    }

    /// A handle that reads the stderr tail without waiting for stderr's end.
    pub fn stderr_now(&self) -> StderrNow {
        StderrNow {
            sh: self.sh.clone(),
        }
    }

    /// The child's stdout and stdin as a transport whose killer ends the process group; plus a
    /// handle for the exit code and stderr. Once stdout has ended the killer first gives the
    /// child [`EOF_GRACE`] to exit on its own.
    pub fn into_transport(mut self) -> io::Result<(Transport, ProcHandle)> {
        let (Some(stdout), Some(stdin)) = (self.stdout.take(), self.stdin.take()) else {
            return Err(io::Error::other("ssh pipes missing"));
        };
        let eof = Arc::new(AtomicBool::new(false));
        let reader = EofReader {
            inner: stdout,
            eof: eof.clone(),
        };
        let sh = self.sh.clone();
        let killer = Killer::new(move || {
            if eof.load(Ordering::Acquire) {
                let _ = wait_life(&sh, EOF_GRACE);
            }
            sh.kill();
        });
        Ok((
            Transport::new(reader, stdin, killer),
            ProcHandle { sh: self.sh },
        ))
    }
}

/// The stderr of a child while it runs: [`StderrNow::read`] gives the last [`STDERR_TAIL`] bytes
/// with every byte the child wrote to stderr before the call, without waiting for more.
#[derive(Clone)]
pub struct StderrNow {
    sh: Arc<Shared>,
}

impl StderrNow {
    pub fn read(&self) -> Vec<u8> {
        self.sh.now()
    }
}

/// stdout that remembers reaching its end.
struct EofReader {
    inner: ChildStdout,
    eof: Arc<AtomicBool>,
}

impl Read for EofReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.eof.store(true, Ordering::Release);
        }
        Ok(n)
    }
}

/// Exit code and stderr of a child whose pipes became a transport.
#[derive(Clone)]
pub struct ProcHandle {
    sh: Arc<Shared>,
}

impl ProcHandle {
    pub fn wait_timeout(&self, timeout: Duration) -> Option<Option<i32>> {
        wait_life(&self.sh, timeout)
    }

    pub fn stderr_tail(&self) -> Vec<u8> {
        self.sh.tail()
    }

    pub fn kill(&self) {
        self.sh.kill();
    }

    pub fn pid(&self) -> i32 {
        self.sh.pid.as_raw_nonzero().get()
    }
}

fn wait_life(sh: &Shared, timeout: Duration) -> Option<Option<i32>> {
    let deadline = Instant::now() + timeout;
    let mut life = lock(&sh.life);
    loop {
        if let Life::Gone(code) = *life {
            return Some(code);
        }
        let left = deadline.checked_duration_since(Instant::now())?;
        life = sh
            .cv
            .wait_timeout(life, left)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

/// What a finished short run left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// `None` when a signal ended it.
    pub code: Option<i32>,
    /// At most [`STDOUT_MAX`] bytes.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunFail {
    Spawn,
    Cancelled,
    Timeout,
}

/// Runs `cmd` to its end: writes `input` to its stdin (then closes it), collects stdout and the
/// stderr tail, reports bytes written through `sent`. The process group is killed when `cancel`
/// is set or `timeout` passes; the call returns within about [`CANCEL_SLICE`] of either.
pub fn run(
    cmd: Command,
    input: Option<Arc<Vec<u8>>>,
    timeout: Duration,
    cancel: &AtomicBool,
    sent: &dyn Fn(u64),
) -> Result<Output, RunFail> {
    let mut p = spawn(cmd).map_err(|_| RunFail::Spawn)?;
    let written = Arc::new(AtomicU64::new(0));
    let stdin = p.stdin.take();
    let writer = {
        let written = written.clone();
        thread::Builder::new()
            .name("vr-remote-ssh-stdin".into())
            .spawn(move || {
                let Some(mut w) = stdin else { return };
                if let Some(bytes) = input {
                    for chunk in bytes.chunks(UPLOAD_CHUNK) {
                        if w.write_all(chunk).is_err() {
                            return;
                        }
                        written.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    }
                }
                // Dropping `w` closes stdin: the remote side sees the end of the bytes.
            })
    };
    let (out_tx, out_rx) = mpsc::channel();
    if let Some(mut out) = p.stdout.take() {
        let spawned = thread::Builder::new()
            .name("vr-remote-ssh-stdout".into())
            .spawn(move || {
                let mut kept = Vec::new();
                let mut buf = [0u8; 8192];
                while let Ok(n) = out.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let room = STDOUT_MAX.saturating_sub(kept.len());
                    kept.extend_from_slice(buf.get(..n.min(room)).unwrap_or_default());
                }
                let _ = out_tx.send(kept);
            });
        if spawned.is_err() {
            p.kill();
            return Err(RunFail::Spawn);
        }
    }
    if writer.is_err() {
        p.kill();
        return Err(RunFail::Spawn);
    }

    let deadline = Instant::now() + timeout;
    let mut reported = 0;
    let code = loop {
        if let Some(code) = p.wait_timeout(CANCEL_SLICE) {
            break code;
        }
        let now = written.load(Ordering::Relaxed);
        if now != reported {
            reported = now;
            sent(now);
        }
        let fail = if cancel.load(Ordering::Relaxed) {
            Some(RunFail::Cancelled)
        } else if Instant::now() >= deadline {
            Some(RunFail::Timeout)
        } else {
            None
        };
        if let Some(f) = fail {
            p.kill();
            let _ = p.wait_timeout(Duration::from_secs(5));
            return Err(f);
        }
    };
    let now = written.load(Ordering::Relaxed);
    if now != reported {
        sent(now);
    }
    // A grandchild that kept the pipe open must not hold the caller.
    let stdout = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    Ok(Output {
        code,
        stdout,
        stderr: p.sh.tail(),
    })
}

/// Kills `killer` when `cancel` is set, until dropped. For calls that block without a cancel of
/// their own (the session handshake).
pub struct CancelWatch {
    stop: Arc<AtomicBool>,
}

impl CancelWatch {
    pub fn new(cancel: Arc<AtomicBool>, killer: Killer) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let _ = thread::Builder::new()
            .name("vr-remote-cancel".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        killer.kill();
                        return;
                    }
                    thread::sleep(CANCEL_SLICE);
                }
            });
        CancelWatch { stop }
    }
}

impl Drop for CancelWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(stderr: OwnedFd) -> Arc<Shared> {
        rustix::io::ioctl_fionbio(&stderr, true).unwrap();
        Arc::new(Shared {
            pid: rustix::process::getpid(),
            kill_group_at_exit: false,
            life: Mutex::new(Life::Running),
            cv: Condvar::new(),
            tail: Mutex::new(Tail::default()),
            tail_cv: Condvar::new(),
            stderr: Some(stderr),
        })
    }

    /// With no reader thread at all, a read takes what the pipe holds: what the caller sees
    /// never depends on how far the reader thread got.
    #[test]
    fn process_stderr_now_reads_the_pipe_itself() {
        let (r, mut w) = io::pipe().unwrap();
        let now = StderrNow {
            sh: shared(OwnedFd::from(r)),
        };
        assert_eq!(now.read(), b"");
        w.write_all(b"warning\r\n").unwrap();
        assert_eq!(now.read(), b"warning\r\n");
        w.write_all(b"more\n").unwrap();
        assert_eq!(now.read(), b"warning\r\nmore\n");
        // The tail keeps its bound; the end of stderr is seen, and the tail stays.
        w.write_all(&vec![b'x'; STDERR_TAIL]).unwrap();
        drop(w);
        let all = now.read();
        assert_eq!(all.len(), STDERR_TAIL);
        assert!(lock(&now.sh.tail).done);
        assert_eq!(now.sh.tail(), all);
    }
}
