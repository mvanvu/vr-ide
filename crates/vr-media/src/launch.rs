//! One bounded run of a helper program (ffprobe, ffmpeg, the SVG child): its input is an open
//! file on stdin, its environment and descriptors are cleaned, and it never outlives the call.

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, Resource, Rlimit, Signal, WaitId, WaitIdOptions};

use crate::MediaError;

/// The longest one picture may take, whatever number of programs it needs.
pub(crate) const RUN_TIME: Duration = Duration::from_secs(10);

/// How often cancel, the deadline and the program's end are looked at while it prints nothing.
const TICK: Duration = Duration::from_millis(20);
const CHUNK: usize = 64 * 1024;
const STDERR_KEPT: usize = 8 * 1024;

/// What the program sees of the environment, besides `LC_ALL=C`.
const KEPT_ENV: [&str; 5] = [
    "PATH",
    "LD_LIBRARY_PATH",
    "HOME",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
];

pub(crate) struct Job<'a> {
    /// Absolute: the program starts in `/`.
    pub program: &'a Path,
    pub args: &'a [String],
    pub stdin: File,
    /// Address space in bytes.
    pub memory: u64,
    pub cpu_seconds: Option<u64>,
    /// One byte more than this on stdout ends the run as `Broken`.
    pub max_stdout: usize,
    pub deadline: Instant,
}

pub(crate) struct Done {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    /// The last 8 KiB.
    pub stderr: Vec<u8>,
}

/// Runs the job to its end on this thread. However it returns, the program and its process
/// group were killed and the program was reaped.
pub(crate) fn run(job: Job<'_>, cancel: &AtomicBool) -> Result<Done, MediaError> {
    check(cancel, job.deadline)?;
    let mut cmd = Command::new(job.program);
    cmd.args(job.args)
        .current_dir("/")
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(job.stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in KEPT_ENV {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    let parent = rustix::process::getpid();
    let (memory, cpu) = (job.memory, job.cpu_seconds);
    // SAFETY: the hook makes only plain system calls and builds its errors from raw errnos, so
    // it neither allocates nor takes a lock between fork and exec.
    unsafe {
        cmd.pre_exec(move || prepare(parent, memory, cpu));
    }
    let mut group = Group::start(cmd)?;
    let mut pipes = Pipes::of(&mut group.child, job.max_stdout)?;
    while !group.leader_exited()? {
        check(cancel, job.deadline)?;
        pipes.wait(job.deadline.saturating_duration_since(Instant::now()));
        pipes.read()?;
    }
    let status = group.end()?;
    // Everything the program printed is in the pipes by now. End of file is not waited for: a
    // process that left the group may hold a pipe open for ever.
    while pipes.read()? {
        check(cancel, job.deadline)?;
    }
    let mut stderr = pipes.stderr;
    keep_tail(&mut stderr);
    Ok(Done {
        status,
        stdout: pipes.stdout,
        stderr,
    })
}

pub(crate) fn check(cancel: &AtomicBool, deadline: Instant) -> Result<(), MediaError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(MediaError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(MediaError::TimedOut);
    }
    Ok(())
}

/// Between fork and exec: no allocation, no lock.
fn prepare(parent: Pid, memory: u64, cpu_seconds: Option<u64>) -> io::Result<()> {
    rustix::process::setsid()?;
    // The signal follows the thread that forked: `run` stays on it until the program is reaped.
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    if rustix::process::getppid() != Some(parent) {
        return Err(io::Error::from_raw_os_error(libc::ESRCH));
    }
    limit(Resource::Core, 0, 0)?;
    limit(Resource::Fsize, 0, 0)?;
    limit(Resource::As, memory, memory)?;
    if let Some(s) = cpu_seconds {
        // The hard limit kills without a trace; one second earlier SIGXCPU names the reason.
        limit(Resource::Cpu, s, s + 1)?;
    }
    close_the_rest_at_exec();
    Ok(())
}

/// Never above the hard limit this process already has: raising that one is refused.
fn limit(resource: Resource, soft: u64, hard: u64) -> io::Result<()> {
    let ceiling = rustix::process::getrlimit(resource)
        .maximum
        .unwrap_or(u64::MAX);
    let hard = hard.min(ceiling);
    rustix::process::setrlimit(
        resource,
        Rlimit {
            current: Some(soft.min(hard)),
            maximum: Some(hard),
        },
    )?;
    Ok(())
}

/// Marked instead of closed: the standard library still reports a failed exec through one of
/// these descriptors.
fn close_the_rest_at_exec() {
    // SAFETY: a system call on integers; it touches no memory of this process.
    let done = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if done == 0 {
        return;
    }
    // Linux before 5.11.
    let open = rustix::process::getrlimit(Resource::Nofile).current;
    for fd in 3..open.unwrap_or(1 << 16).min(1 << 20) as libc::c_int {
        // SAFETY: as above; a number that is not open only answers EBADF.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

/// The program as leader of its own process group; dropping it ends both.
struct Group {
    child: Child,
    pid: Pid,
    ended: bool,
}

impl Group {
    fn start(mut cmd: Command) -> io::Result<Self> {
        let child = cmd.spawn()?;
        Ok(Self {
            pid: Pid::from_child(&child),
            child,
            ended: false,
        })
    }

    /// Looks without reaping: the exited leader keeps the group's number taken.
    fn leader_exited(&self) -> io::Result<bool> {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        match rustix::process::waitid(WaitId::Pid(self.pid), options) {
            Ok(found) => Ok(found.is_some()),
            Err(rustix::io::Errno::INTR) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// The kill comes before the wait: once the leader is reaped its number may name a
    /// stranger's group.
    fn end(&mut self) -> io::Result<ExitStatus> {
        self.ended = true;
        let _ = rustix::process::kill_process_group(self.pid, Signal::KILL);
        self.child.wait()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.end();
        }
    }
}

struct Pipes {
    out: Option<OwnedFd>,
    err: Option<OwnedFd>,
    buf: Vec<u8>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    max_stdout: usize,
}

impl Pipes {
    fn of(child: &mut Child, max_stdout: usize) -> io::Result<Self> {
        let out = child.stdout.take().map(OwnedFd::from);
        let err = child.stderr.take().map(OwnedFd::from);
        for fd in [&out, &err].into_iter().flatten() {
            rustix::io::ioctl_fionbio(fd, true)?;
        }
        Ok(Self {
            out,
            err,
            buf: vec![0; CHUNK],
            stdout: Vec::new(),
            stderr: Vec::new(),
            max_stdout,
        })
    }

    /// Returns when something can be read, or after at most a tick.
    fn wait(&self, longest: Duration) {
        let mut fds: Vec<PollFd<'_>> = [&self.out, &self.err]
            .into_iter()
            .flatten()
            .map(|fd| PollFd::new(fd, PollFlags::IN))
            .collect();
        // With both pipes closed the program is about to exit.
        let tick = if fds.is_empty() { TICK / 10 } else { TICK };
        let time = Timespec {
            tv_sec: 0,
            tv_nsec: longest.min(tick).subsec_nanos().into(),
        };
        // An interrupted wait is only a shorter one.
        let _ = poll(&mut fds, Some(&time));
    }

    /// Takes at most one chunk from each pipe, so a program that floods one cannot keep the
    /// caller from its deadline. False when nothing was there.
    fn read(&mut self) -> Result<bool, MediaError> {
        let out = read_chunk(&mut self.out, &mut self.buf);
        self.stdout.extend_from_slice(&self.buf[..out]);
        if self.stdout.len() > self.max_stdout {
            return Err(MediaError::Broken);
        }
        let err = read_chunk(&mut self.err, &mut self.buf);
        self.stderr.extend_from_slice(&self.buf[..err]);
        if self.stderr.len() > CHUNK {
            keep_tail(&mut self.stderr);
        }
        Ok(out + err > 0)
    }
}

/// Zero when nothing is there now; a pipe that ended is closed.
fn read_chunk(pipe: &mut Option<OwnedFd>, buf: &mut [u8]) -> usize {
    let Some(fd) = pipe else { return 0 };
    match rustix::io::read(&*fd, &mut *buf) {
        Ok(0) => {
            *pipe = None;
            0
        }
        Ok(n) => n,
        Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => 0,
        Err(_) => {
            *pipe = None;
            0
        }
    }
}

fn keep_tail(text: &mut Vec<u8>) {
    let over = text.len().saturating_sub(STDERR_KEPT);
    text.drain(..over);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::os::fd::AsRawFd;

    use vr_core::testutil::tie_to_test;

    use super::*;

    const HANG_GUARD: Duration = Duration::from_secs(120);

    fn job<'a>(program: &'a str, args: &'a [String]) -> Job<'a> {
        Job {
            program: Path::new(program),
            args,
            stdin: File::open("/dev/null").unwrap(),
            memory: 3 << 30,
            cpu_seconds: None,
            max_stdout: 1 << 20,
            deadline: Instant::now() + HANG_GUARD,
        }
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), tie_to_test(script)]
    }

    fn output(program: &str, args: &[String]) -> String {
        let done = run(job(program, args), &AtomicBool::new(false)).unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
        String::from_utf8(done.stdout).unwrap()
    }

    #[test]
    fn the_program_sees_only_the_listed_environment() {
        // cargo sets CARGO_* for every test, so an unfiltered environment shows here.
        assert!(std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("CARGO")));
        let seen = output("/bin/cat", &["/proc/self/environ".into()]);
        let seen: BTreeMap<&str, &str> = seen
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(|s| s.split_once('=').unwrap())
            .collect();
        for name in KEPT_ENV {
            let here = std::env::var(name).ok();
            assert_eq!(
                seen.get(name).copied(),
                here.as_deref(),
                "{name} is passed on"
            );
        }
        assert_eq!(seen.get("LC_ALL"), Some(&"C"));
        for name in seen.keys() {
            assert!(*name == "LC_ALL" || KEPT_ENV.contains(name), "{name}");
        }
    }

    #[test]
    fn the_program_starts_in_the_root_folder_with_three_descriptors() {
        // A descriptor that a library opened without the close-on-exec flag.
        let leak = File::open("/dev/null").unwrap();
        rustix::io::fcntl_setfd(&leak, rustix::io::FdFlags::empty()).unwrap();
        let seen = output("/bin/ls", &["-1".into(), "/proc/self/fd".into()]);
        // The fourth is the folder `ls` itself reads.
        assert_eq!(
            seen.split_whitespace().collect::<Vec<_>>(),
            ["0", "1", "2", "3"],
            "leaked {}",
            leak.as_raw_fd()
        );
        assert_eq!(
            output("/bin/readlink", &["/proc/self/cwd".into()]).trim(),
            "/"
        );
    }

    #[test]
    fn the_program_runs_under_its_limits_in_its_own_session() {
        let args = ["/proc/self/limits".into(), "/proc/self/stat".into()];
        let mut job = job("/bin/cat", &args);
        job.cpu_seconds = Some(10);
        let done = run(job, &AtomicBool::new(false)).unwrap();
        let seen = String::from_utf8(done.stdout).unwrap();
        let soft_hard = |name: &str| {
            let line = seen.lines().find(|l| l.starts_with(name)).unwrap();
            let mut words = line[name.len()..].split_whitespace();
            (
                words.next().unwrap().to_owned(),
                words.next().unwrap().to_owned(),
            )
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(soft_hard("Max core file size"), pair("0", "0"));
        assert_eq!(soft_hard("Max file size"), pair("0", "0"));
        assert_eq!(
            soft_hard("Max address space"),
            pair("3221225472", "3221225472")
        );
        assert_eq!(soft_hard("Max cpu time"), pair("10", "11"));
        // pid (comm) state ppid pgrp session
        let stat = seen.lines().last().unwrap();
        let pid = stat.split_whitespace().next().unwrap();
        let rest: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        assert_eq!((rest[2], rest[3]), (pid, pid), "group and session leader");
    }

    #[test]
    fn a_program_that_never_ends_meets_the_deadline() {
        let args = sh("@TEST_WAIT@");
        let mut late = job("/bin/sh", &args);
        late.deadline = Instant::now() + Duration::from_millis(200);
        let r = run(late, &AtomicBool::new(false));
        assert!(matches!(r, Err(MediaError::TimedOut)));
    }

    #[test]
    fn nothing_starts_after_cancel_or_the_deadline() {
        // A program that does not exist would answer `Io` if it were started.
        let r = run(job("/nonexistent/tool", &[]), &AtomicBool::new(true));
        assert!(matches!(r, Err(MediaError::Cancelled)));
        let mut late = job("/nonexistent/tool", &[]);
        late.deadline = Instant::now();
        let r = run(late, &AtomicBool::new(false));
        assert!(matches!(r, Err(MediaError::TimedOut)));
        let r = run(job("/nonexistent/tool", &[]), &AtomicBool::new(false));
        assert!(matches!(r, Err(MediaError::Io(_))));
    }

    #[test]
    fn stdout_stops_at_its_limit_and_stderr_keeps_its_tail() {
        let r = run(
            job(
                "/bin/sh",
                &sh("while @TEST_ALIVE@; do head -c 65536 /dev/zero; done"),
            ),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(MediaError::Broken)));

        let args =
            sh("head -c 20000 /dev/zero; head -c 3000000 /dev/zero >&2; echo end >&2; exit 3");
        let done = run(job("/bin/sh", &args), &AtomicBool::new(false)).unwrap();
        assert_eq!(done.status.code(), Some(3));
        assert_eq!(done.stdout.len(), 20_000);
        assert_eq!(done.stderr.len(), STDERR_KEPT);
        assert!(done.stderr.ends_with(b"\0end\n"));
    }

    #[test]
    fn a_process_that_left_the_group_does_not_hold_the_call() {
        // It keeps both pipes open after the program itself exited, and it left before that.
        let args = sh("trap 'echo done; exit 0' USR1
             setsid sh -c 'kill -USR1 $0; @TEST_WAIT_MAX@' $$ & wait");
        assert_eq!(output("/bin/sh", &args), "done\n");
    }
}
