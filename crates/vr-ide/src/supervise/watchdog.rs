//! Process-group watchdog for children vr-ide started (SEC-O8).
//!
//! Every child spawned through [`Watchdog::spawn`] leads its own process group and carries
//! `PR_SET_PDEATHSIG(SIGKILL)`, so it dies with vr-ide even when vr-ide is SIGKILLed. Signals only
//! ever go to the group of a pid this watchdog spawned and still tracks: there is no API that takes
//! a raw pid or a process name. A tracked child stays a zombie (it is observed with `WNOWAIT`)
//! until it has been untracked, so its group id cannot be reused by another process while a signal
//! may still be sent to it. PDEATHSIG reaches the leader only, so commands with children of
//! their own are built with [`Watchdog::command`], which puts the supervision shim
//! ([`super::shim`]) in front.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

use super::shim::Shim;

/// Time between SIGTERM and SIGKILL when nothing else is configured (run-heavy.sh: `timeout -k 30`).
pub const DEFAULT_GRACE: Duration = Duration::from_secs(30);

/// How a supervised child is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnOpts {
    /// The child counts as stalled after this long without output ([`Tracker::touch`]).
    pub stall_after: Option<Duration>,
    /// Time between SIGTERM and SIGKILL to the group.
    pub grace: Duration,
}

impl Default for SpawnOpts {
    fn default() -> Self {
        SpawnOpts {
            stall_after: None,
            grace: DEFAULT_GRACE,
        }
    }
}

#[derive(Debug)]
struct Entry {
    last_output: Instant,
    stall_after: Option<Duration>,
    grace: Duration,
    stalled: bool,
    term_at: Option<Instant>,
    kill_sent: bool,
}

impl Entry {
    fn kill_requested(&self) -> bool {
        self.term_at.is_some() || self.kill_sent
    }
}

/// The children vr-ide started, by pid (= process group id).
#[derive(Debug, Default)]
pub struct Watchdog {
    tracked: Mutex<HashMap<i32, Entry>>,
    /// Set by [`Watchdog::shutdown`] under the `tracked` lock: no child is spawned or tracked
    /// after it, so a call already running when the runtime stops (a heavy run, a git child)
    /// cannot leave a child nobody stops (review_P2-0b #2).
    stopping: AtomicBool,
}

/// How a supervised child ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
    pub status: ExitStatus,
    /// The watchdog marked it stalled (no output for `stall_after`).
    pub stalled: bool,
    /// vr-ide sent its group a SIGTERM or SIGKILL.
    pub killed: bool,
}

impl Exit {
    /// The shell convention: the exit code, or 128 + the signal that ended the child.
    pub fn code(&self) -> i32 {
        exit_code(self.status)
    }
}

/// The exit code, or 128 + the signal number when a signal ended the process.
pub fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(1)
}

/// A command built by [`Watchdog::command`] (the shim in front); set its cwd and stdio through
/// `Deref`, start it with [`Watchdog::spawn_shimmed`].
#[derive(Debug)]
pub struct Shimmed(Command);

impl std::ops::Deref for Shimmed {
    type Target = Command;
    fn deref(&self) -> &Command {
        &self.0
    }
}

impl std::ops::DerefMut for Shimmed {
    fn deref_mut(&mut self) -> &mut Command {
        &mut self.0
    }
}

/// Shared handle on one supervised child: feed output activity, ask for its group to stop.
#[derive(Debug, Clone)]
pub struct Tracker {
    dog: Arc<Watchdog>,
    pid: i32,
}

/// A child spawned by the watchdog. [`Supervised::wait`] reaps it; dropping it unwaited kills its
/// group and reaps it.
#[derive(Debug)]
pub struct Supervised {
    child: Option<Child>,
    tracker: Tracker,
}

impl Watchdog {
    pub fn new() -> Arc<Watchdog> {
        Arc::new(Watchdog::default())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<i32, Entry>> {
        self.tracked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Spawns `cmd` as the leader of a new process group with `PR_SET_PDEATHSIG(SIGKILL)` and
    /// tracks it. The parent-death signal fires when the *thread* that forked exits, so call this
    /// from a thread that lives until [`Supervised::wait`] returns (for example the one that waits).
    /// PDEATHSIG reaches the leader only; the rest of the group is stopped by group signals.
    pub fn spawn(self: &Arc<Self>, cmd: &mut Command, opts: SpawnOpts) -> io::Result<Supervised> {
        self.spawn_as(cmd, opts, Some(Signal::KILL))
    }

    /// Spawns a command from [`Watchdog::command`]: the shim leads the group and gets no
    /// parent-death signal. It watches vr-ide through a pidfd and must outlive it long enough to
    /// kill its group; a SIGKILL death signal would end it first.
    pub fn spawn_shimmed(
        self: &Arc<Self>,
        cmd: &mut Shimmed,
        opts: SpawnOpts,
    ) -> io::Result<Supervised> {
        self.spawn_as(&mut cmd.0, opts, None)
    }

    fn spawn_as(
        self: &Arc<Self>,
        cmd: &mut Command,
        opts: SpawnOpts,
        death_signal: Option<Signal>,
    ) -> io::Result<Supervised> {
        cmd.process_group(0);
        let parent = rustix::process::getpid();
        // SAFETY: prctl and getppid are plain syscalls (async-signal-safe); nothing allocates,
        // and the error is built from a raw errno.
        unsafe {
            cmd.pre_exec(move || {
                rustix::process::set_parent_process_death_signal(death_signal)?;
                // The parent may have died before the prctl: then the signal never comes.
                if rustix::process::getppid() != Some(parent) {
                    return Err(rustix::io::Errno::SRCH.into());
                }
                Ok(())
            });
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err(stopping());
        }
        let mut child = cmd.spawn()?;
        let pid = child.id() as i32;
        let mut map = self.lock();
        // Checked again under the lock shutdown sets it under: a child spawned while it ran is
        // killed here, never left untracked.
        if self.stopping.load(Ordering::SeqCst) {
            // Not reaped yet, so the group is still ours.
            signal_group(pid, Signal::KILL);
            drop(map);
            let _ = child.wait();
            return Err(stopping());
        }
        map.insert(
            pid,
            Entry {
                last_output: Instant::now(),
                stall_after: opts.stall_after,
                grace: opts.grace,
                stalled: false,
                term_at: None,
                kill_sent: false,
            },
        );
        drop(map);
        Ok(Supervised {
            child: Some(child),
            tracker: Tracker {
                dog: Arc::clone(self),
                pid,
            },
        })
    }

    /// A command that runs `argv` below the supervision shim. Spawned with
    /// [`Watchdog::spawn_shimmed`], the shim leads the group and the command runs inside it, so
    /// the whole group dies with vr-ide even when vr-ide is SIGKILLed, and the shim enforces
    /// `wall` on its own (SEC-O8). Every heavy or worker child is started this way.
    pub fn command(argv: &[OsString], wall: Option<Duration>, grace: Duration) -> Shimmed {
        Shimmed(Shim::current().command(argv, wall, grace))
    }

    /// The pids (= group ids) currently tracked.
    pub fn tracked(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.lock().keys().map(|p| *p as u32).collect();
        v.sort_unstable();
        v
    }

    /// One watchdog pass: marks children silent past `stall_after` as stalled and sends their group
    /// SIGTERM, and SIGKILL once the grace has passed. Returns the pids newly marked stalled.
    pub fn tick(&self, now: Instant) -> Vec<u32> {
        let mut map = self.lock();
        let mut stalled = Vec::new();
        for (pid, e) in map.iter_mut() {
            if step(*pid, e, now) {
                stalled.push(*pid as u32);
            }
        }
        stalled.sort_unstable();
        stalled
    }

    /// Stops every tracked child (vr-ide exit): SIGTERM to each group, SIGKILL to the groups still
    /// tracked after `grace`. Returns once every child was reaped by its owner or killed.
    pub fn shutdown(&self, grace: Duration) {
        let now = Instant::now();
        let mut map = self.lock();
        self.stopping.store(true, Ordering::SeqCst);
        for (pid, e) in map.iter_mut() {
            if e.term_at.is_none() {
                e.term_at = Some(now);
                signal_group(*pid, Signal::TERM);
            }
        }
        drop(map);
        let deadline = now + grace;
        while Instant::now() < deadline && !self.lock().is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        for (pid, e) in self.lock().iter_mut() {
            e.kill_sent = true;
            signal_group(*pid, Signal::KILL);
        }
    }
}

/// The per-child part of a tick; true when the child was newly marked stalled.
fn step(pid: i32, e: &mut Entry, now: Instant) -> bool {
    let mut newly = false;
    if !e.stalled
        && e.stall_after
            .is_some_and(|s| now.saturating_duration_since(e.last_output) >= s)
    {
        e.stalled = true;
        newly = true;
        if e.term_at.is_none() {
            e.term_at = Some(now);
            signal_group(pid, Signal::TERM);
        }
    }
    if let Some(t) = e.term_at
        && !e.kill_sent
        && now.saturating_duration_since(t) >= e.grace
    {
        e.kill_sent = true;
        signal_group(pid, Signal::KILL);
    }
    newly
}

/// The refusal of a spawn once [`Watchdog::shutdown`] ran.
fn stopping() -> io::Error {
    io::Error::other("vr-ide is stopping its children; nothing new starts")
}

/// Sends `sig` to the process group `pgid`. Callers hold the tracking lock and have checked that
/// the group is one this watchdog spawned.
fn signal_group(pgid: i32, sig: Signal) {
    if let Some(p) = Pid::from_raw(pgid) {
        // ESRCH: the whole group is already gone.
        let _ = rustix::process::kill_process_group(p, sig);
    }
}

impl Tracker {
    /// The child's pid, which is also its process group id.
    pub fn pid(&self) -> u32 {
        self.pid as u32
    }

    /// Records output activity: the stall clock starts again.
    pub fn touch(&self) {
        if let Some(e) = self.dog.lock().get_mut(&self.pid) {
            e.last_output = Instant::now();
        }
    }

    /// Whether the watchdog marked the child stalled.
    pub fn is_stalled(&self) -> bool {
        self.dog.lock().get(&self.pid).is_some_and(|e| e.stalled)
    }

    /// The watchdog pass for this child alone (see [`Watchdog::tick`]); true when newly stalled.
    pub fn tick(&self, now: Instant) -> bool {
        self.dog
            .lock()
            .get_mut(&self.pid)
            .is_some_and(|e| step(self.pid, e, now))
    }

    /// SIGTERM to the child's group; false when the child is no longer tracked.
    pub fn terminate(&self) -> bool {
        let mut map = self.dog.lock();
        let Some(e) = map.get_mut(&self.pid) else {
            return false;
        };
        e.term_at.get_or_insert_with(Instant::now);
        signal_group(self.pid, Signal::TERM);
        true
    }

    /// SIGKILL to the child's group; false when the child is no longer tracked.
    pub fn kill(&self) -> bool {
        let mut map = self.dog.lock();
        let Some(e) = map.get_mut(&self.pid) else {
            return false;
        };
        e.kill_sent = true;
        signal_group(self.pid, Signal::KILL);
        true
    }
}

impl Supervised {
    pub fn pid(&self) -> u32 {
        self.tracker.pid()
    }

    /// A shared handle for other threads (output readers, wall-limit timers).
    pub fn tracker(&self) -> Tracker {
        self.tracker.clone()
    }

    /// The child, to take its piped stdio.
    pub fn child_mut(&mut self) -> &mut Child {
        self.child
            .as_mut()
            .expect("the child is present until wait or drop")
    }

    /// Waits for the leader to exit, then untracks and reaps it. The rest of the group gets a
    /// SIGKILL first, however the leader ended, while the zombie leader still holds the group
    /// id: nothing a run left behind (a `cmd &`) outlives it unsupervised (SEC-O8).
    pub fn wait(mut self) -> io::Result<Exit> {
        let child = self
            .child
            .take()
            .expect("the child is present until wait or drop");
        self.finish(child)
    }

    fn finish(&self, mut child: Child) -> io::Result<Exit> {
        let pid = Pid::from_child(&child);
        loop {
            match rustix::process::waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
            ) {
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => {
                    // Someone else reaped it (ECHILD): the pid may already be reused, so untrack
                    // without signalling.
                    self.tracker.dog.lock().remove(&self.tracker.pid);
                    return Err(e.into());
                }
            }
        }
        let entry = {
            let mut map = self.tracker.dog.lock();
            let entry = map.remove(&self.tracker.pid);
            // The zombie leader keeps the group id from being reused until `child.wait` below.
            signal_group(self.tracker.pid, Signal::KILL);
            entry
        };
        let status = child.wait()?;
        Ok(Exit {
            status,
            stalled: entry.as_ref().is_some_and(|e| e.stalled),
            killed: entry.as_ref().is_some_and(Entry::kill_requested),
        })
    }
}

impl Drop for Supervised {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            self.tracker.kill();
            let _ = self.finish(child);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use vr_core::testutil::tie_to_test;

    /// (state, start time) of `pid` from /proc; None when it no longer exists.
    pub(crate) fn proc_stat(pid: u32) -> Option<(char, u64)> {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &s[s.rfind(')')? + 2..];
        let f: Vec<&str> = rest.split_whitespace().collect();
        Some((f.first()?.chars().next()?, f.get(19)?.parse().ok()?))
    }

    /// True once `pid` (started at `start`) is gone or a zombie, waiting at most `max`.
    pub(crate) fn gone_within(pid: u32, start: u64, max: Duration) -> bool {
        let deadline = Instant::now() + max;
        loop {
            match proc_stat(pid) {
                None => return true,
                Some((st, t)) if st == 'Z' || t != start => return true,
                _ => {}
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        c
    }

    fn first_line(sup: &mut Supervised) -> String {
        let out = sup.child_mut().stdout.take().unwrap();
        let mut line = String::new();
        BufReader::new(out).read_line(&mut line).unwrap();
        line.trim().to_string()
    }

    fn opts(stall: Option<u64>, grace: u64) -> SpawnOpts {
        SpawnOpts {
            stall_after: stall.map(Duration::from_millis),
            grace: Duration::from_millis(grace),
        }
    }

    #[test]
    fn child_leads_its_own_group() {
        let dog = Watchdog::new();
        let mut sup = dog
            .spawn(&mut sh("echo ready; exec sleep 30"), opts(None, 200))
            .unwrap();
        assert_eq!(first_line(&mut sup), "ready");
        let pid = Pid::from_raw(sup.pid() as i32).unwrap();
        assert_eq!(rustix::process::getpgid(Some(pid)).unwrap(), pid);
        assert_ne!(
            rustix::process::getpgid(None).unwrap(),
            pid,
            "not in the test's group"
        );
        assert_eq!(dog.tracked(), vec![sup.pid()]);
        assert!(sup.tracker().terminate());
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), 128 + 15);
        assert!(exit.killed && !exit.stalled);
        assert!(dog.tracked().is_empty());
    }

    #[test]
    fn group_kill_reaches_a_forked_sleeper() {
        let dog = Watchdog::new();
        // The sleeper inherits the ignored SIGTERM, so only the SIGKILL to the group stops it.
        let mut sup = dog
            .spawn(
                &mut sh(&tie_to_test(
                    "trap '' TERM; @TEST_WAIT_MAX@ & echo $!; wait",
                )),
                opts(None, 100),
            )
            .unwrap();
        let sleeper: u32 = first_line(&mut sup).parse().unwrap();
        let (_, start) = proc_stat(sleeper).expect("sleeper running");
        let t = sup.tracker();
        assert!(t.terminate());
        assert!(
            !gone_within(sleeper, start, Duration::from_millis(150)),
            "SIGTERM is ignored"
        );
        assert!(t.kill());
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), 128 + 9);
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
        assert!(!t.kill(), "an untracked child is never signalled again");
    }

    #[test]
    fn stall_tick_kills_only_the_silent_child_and_leaves_others() {
        let dog = Watchdog::new();
        // The tick clock is the test's own: `before` is no later than any child's start (a
        // tick at it sees no silence at all, however long the spawns take under load) and
        // `t0` no earlier than any (so `later` is 150 ms past every child's last output).
        let before = Instant::now();
        let silent = dog
            .spawn(&mut sh("exec sleep 30"), opts(Some(100), 100))
            .unwrap();
        let mut busy = dog
            .spawn(&mut sh("exec sleep 30"), opts(Some(10_000), 100))
            .unwrap();
        let mut unrelated = Command::new("sleep").arg("30").spawn().unwrap();
        let t0 = Instant::now();
        assert!(dog.tick(before).is_empty());
        let later = t0 + Duration::from_millis(150);
        assert_eq!(dog.tick(later), vec![silent.pid()]);
        assert!(silent.tracker().is_stalled());
        // Grace passes on a later tick: SIGKILL (the sleep already died on SIGTERM).
        dog.tick(later + Duration::from_millis(150));
        let exit = silent.wait().unwrap();
        assert!(exit.stalled && exit.killed);
        assert_eq!(exit.code(), 128 + 15);
        assert!(
            busy.child_mut().try_wait().unwrap().is_none(),
            "busy child untouched"
        );
        assert!(
            unrelated.try_wait().unwrap().is_none(),
            "unrelated process untouched"
        );
        assert_eq!(dog.tracked(), vec![busy.pid()]);
        drop(busy);
        assert!(dog.tracked().is_empty());
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }

    #[test]
    fn touch_restarts_the_stall_clock() {
        let dog = Watchdog::new();
        let sup = dog
            .spawn(&mut sh("exec sleep 30"), opts(Some(200), 100))
            .unwrap();
        let t = sup.tracker();
        std::thread::sleep(Duration::from_millis(120));
        t.touch();
        assert!(!t.tick(Instant::now() + Duration::from_millis(100)));
        assert!(t.tick(Instant::now() + Duration::from_millis(250)));
        let exit = sup.wait().unwrap();
        assert!(exit.stalled);
    }

    #[test]
    fn shutdown_stops_tracked_groups_and_leaves_unrelated_processes() {
        let dog = Watchdog::new();
        let mut a = dog
            .spawn(
                &mut sh(&tie_to_test(
                    "trap '' TERM; @TEST_WAIT_MAX@ & echo $!; wait",
                )),
                opts(None, 100),
            )
            .unwrap();
        let sleeper: u32 = first_line(&mut a).parse().unwrap();
        let (_, start) = proc_stat(sleeper).unwrap();
        let mut unrelated = Command::new("sleep").arg("30").spawn().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || tx.send(a.wait().unwrap()).unwrap());
        dog.shutdown(Duration::from_millis(200));
        let exit = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        waiter.join().unwrap();
        assert_eq!(exit.code(), 128 + 9);
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
        assert!(
            unrelated.try_wait().unwrap().is_none(),
            "unrelated process untouched"
        );
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }

    #[test]
    fn nothing_is_spawned_after_shutdown() {
        // review_P2-0b #2: a call still running when the runtime stops cannot start a child.
        let dog = Watchdog::new();
        dog.shutdown(Duration::from_millis(10));
        let e = dog
            .spawn(&mut sh("echo started"), opts(None, 100))
            .unwrap_err();
        assert!(e.to_string().contains("stopping"), "{e}");
        assert!(dog.tracked().is_empty());
    }

    #[test]
    fn dropping_an_unwaited_child_kills_its_group() {
        let dog = Watchdog::new();
        let mut sup = dog
            .spawn(
                &mut sh(&tie_to_test("@TEST_WAIT_MAX@ & echo $!; wait")),
                opts(None, 100),
            )
            .unwrap();
        let sleeper: u32 = first_line(&mut sup).parse().unwrap();
        let (_, start) = proc_stat(sleeper).unwrap();
        drop(sup);
        assert!(dog.tracked().is_empty());
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
    }

    #[test]
    fn exit_codes_follow_the_shell_convention() {
        let dog = Watchdog::new();
        let sup = dog.spawn(&mut sh("exit 3"), SpawnOpts::default()).unwrap();
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), 3);
        assert!(!exit.killed && !exit.stalled);
        assert_eq!(exit_code(ExitStatus::from_raw(9)), 137);
    }

    #[test]
    fn a_child_reaped_elsewhere_is_untracked_without_a_signal() {
        // F5: a waitid error (ECHILD) used to leave the reaped pid tracked.
        let dog = Watchdog::new();
        let sup = dog.spawn(&mut sh("exit 0"), opts(None, 100)).unwrap();
        let pid = Pid::from_raw(sup.pid() as i32).unwrap();
        // Reap it behind the watchdog's back (as a reap-all loop would).
        rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty()).unwrap();
        let t = sup.tracker();
        assert!(sup.wait().is_err());
        assert!(dog.tracked().is_empty());
        assert!(!t.kill(), "the reaped pid is never signalled");
    }

    const HELPER_ENV: &str = "VR_IDE_P2_5_HELPER_PARENT";

    /// Run only as the helper parent of `sigkilled_parent_leaves_no_child`: spawns a supervised
    /// sleeper, prints its pid and waits to be SIGKILLed (gives up after 30 s).
    #[test]
    #[ignore = "helper process for sigkilled_parent_leaves_no_child"]
    fn helper_parent() {
        if std::env::var_os(HELPER_ENV).is_none() {
            return;
        }
        let dog = Watchdog::new();
        let mut cmd = Command::new("sleep");
        cmd.arg("300");
        let sup = dog.spawn(&mut cmd, SpawnOpts::default()).unwrap();
        println!("child-pid: {}", sup.pid());
        std::thread::sleep(Duration::from_secs(30));
        drop(sup);
    }

    #[test]
    fn sigkilled_parent_leaves_no_child() {
        let mut helper = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "supervise::watchdog::tests::helper_parent",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HELPER_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(helper.stdout.take().unwrap());
        let mut pid = None;
        for line in out.lines() {
            let line = line.unwrap();
            // libtest prints `test … ... ` on the same line first.
            if let Some((_, p)) = line.split_once("child-pid: ") {
                pid = Some(p.trim().parse::<u32>().unwrap());
                break;
            }
        }
        let pid = pid.expect("helper printed its child's pid");
        let (state, start) = proc_stat(pid).expect("child alive before the parent dies");
        assert_ne!(state, 'Z');
        helper.kill().unwrap(); // SIGKILL to the helper (own child).
        helper.wait().unwrap();
        assert!(
            gone_within(pid, start, Duration::from_secs(5)),
            "PDEATHSIG took the child down with its parent"
        );
    }
}
