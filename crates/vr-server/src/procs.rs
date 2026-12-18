//! Child process bookkeeping and the cleanup ladder (SEC-R20, D32).
//!
//! Every PTY child is a session leader (`pty` calls `setsid` before exec), so its session id is
//! its pid. A session is tracked from the spawn until a scan finds that it has ended:
//! - processes that keep the session are found by their session id;
//! - processes that leave it (`setsid`, a double fork) are recorded as descendants while their
//!   parent chain is still visible (a ticker thread refreshes the record every few seconds while
//!   any session is tracked, whether or not a PTY is open);
//! - in the real helper, which `main` makes a child subreaper, orphans of those trees are
//!   re-parented to the helper, reaped there when they exit and swept from there at cleanup.
//!
//! A session id is the pid of a process that has exited, so the kernel hands it out again once no
//! process holds it. A session whose leader exited is therefore forgotten by the first scan that
//! finds no process in it (zombies count: they still hold the id), or that finds a different
//! process under the leader's pid. From then on no signal goes to that id, so a later session of
//! another program that got the same number is never touched.
//!
//! The connection hands the children over here when it ends: on a drop it calls
//! [`stop_reading`], waits its grace while [`live`] reports children, then calls [`cleanup`];
//! on `Shutdown` it calls [`cleanup`] at once.
//!
//! Signals go through a pidfd opened after the process was seen and checked again by start time,
//! so a reused pid never gets a signal meant for a process that is gone. Processes of the
//! helper's own session are never signalled: no PTY descendant can be in it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::os::fd::AsFd;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, WaitId, WaitIdOptions, WaitOptions};

use crate::dispatch::Ctx;

/// Ladder: SIGHUP, up to this long for the session to end, …
pub const HUP_WAIT: Duration = Duration::from_secs(1);
/// … then SIGHUP again with SIGTERM (and SIGCONT for stopped jobs), up to this long, then
/// SIGKILL. The second SIGHUP is for an interactive shell (it ignores SIGTERM) that took the
/// first one while it was still starting: it notes the signal without acting on it and then
/// waits in its prompt, where only a new signal reaches it. SIGKILL comes 5 s after the first
/// signal (threat model SEC-R20), which keeps `Shutdown` inside the client's 10 s deadline.
pub const TERM_WAIT: Duration = Duration::from_secs(4);
/// After SIGKILL: how long orphans that appear (re-parented to the helper) are still swept.
pub const KILL_WAIT: Duration = Duration::from_secs(1);
/// Descendants are recorded, adopted zombies reaped and ended sessions forgotten this often while
/// any session is tracked.
pub const TRACK_EVERY: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(50);
/// After a late SIGKILL (the ladder ran behind its schedule): sweep at least this long.
const KILL_MIN: Duration = Duration::from_millis(250);
/// Root of a recorded descendant whose tab's session is already forgotten: still this
/// connection's (swept at cleanup), but never matched to a session id again.
const NO_ROOT: u32 = 0;

/// Pids of live PTY session leaders of every connection in this process. Connections are one per
/// helper process in production; tests run several in-process, and a sweep of adopted processes
/// must never take another connection's leader.
static LEADERS: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Per-connection state of this module.
#[derive(Debug, Default)]
pub struct State {
    inner: Arc<Mutex<Inner>>,
    stopped: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sess {
    exited: bool,
    /// Start time of the leader (0 when it could not be read).
    start: u64,
}

#[derive(Debug, Default)]
struct Inner {
    /// Tracked sessions by id (= leader pid).
    sessions: HashMap<u32, Sess>,
    /// Descendants outside the tracked sessions: pid → (start time, session they came from).
    known: HashMap<u32, (u64, u32)>,
    /// Set by [`cleanup`]: a child spawned after it is refused (the spawner kills it).
    closed: bool,
    last_scan: Option<Instant>,
    /// The ticker thread runs.
    ticking: bool,
}

/// What a ladder or signal pass covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// One tab: its session (while tracked) and the descendants recorded from it.
    Tab(u32),
    /// The connection's end: every tracked session, every recorded descendant and, with
    /// `adopted`, every orphan the helper adopted.
    All { adopted: bool },
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Number of tracked children still running.
pub fn live(ctx: &Ctx) -> usize {
    lock(&ctx.procs.inner)
        .sessions
        .values()
        .filter(|s| !s.exited)
        .count()
}

/// After a drop: stop reading the PTYs, so children block on a full PTY instead of running on
/// unseen.
pub fn stop_reading(ctx: &Ctx) {
    ctx.procs.stopped.store(true, Ordering::Release);
}

/// Whether PTY output may still be read (false after a drop).
pub(crate) fn reading(ctx: &Ctx) -> bool {
    !ctx.procs.stopped.load(Ordering::Acquire)
}

/// The kill ladder on every tracked session, recorded descendant and adopted orphan.
pub fn cleanup(ctx: &Ctx) {
    cleanup_in(&ctx.procs, is_subreaper());
}

fn cleanup_in(state: &State, adopted: bool) {
    lock(&state.inner).closed = true;
    ladder(state, Scope::All { adopted });
    let mut st = lock(&state.inner);
    for sid in st.sessions.keys() {
        lock(&LEADERS).remove(sid);
    }
    st.sessions.clear();
    st.known.clear();
}

/// Starts tracking a new PTY child (its pid is its session id). `false` when the connection is
/// already cleaning up: the caller must kill the child itself.
pub(crate) fn track(ctx: &Ctx, pid: u32) -> bool {
    track_in(&ctx.procs, pid)
}

fn track_in(state: &State, pid: u32) -> bool {
    let start = read_proc(pid).map_or(0, |p| p.start);
    let mut st = lock(&state.inner);
    if st.closed {
        return false;
    }
    // An entry under this id belongs to a session that has ended (the kernel gave the id out
    // again): its recorded descendants must not be taken for the new tab's.
    if st.sessions.contains_key(&pid) {
        unroot(&mut st, pid);
    }
    st.sessions.insert(
        pid,
        Sess {
            exited: false,
            start,
        },
    );
    lock(&LEADERS).insert(pid);
    if !st.ticking {
        let inner = Arc::clone(&state.inner);
        st.ticking = thread::Builder::new()
            .name("vr-server-procs".into())
            .spawn(move || ticker(&inner))
            .is_ok();
    }
    true
}

/// Keeps the record fresh while any session is tracked; ends with the last one or at cleanup.
fn ticker(inner: &Mutex<Inner>) {
    loop {
        thread::sleep(TRACK_EVERY);
        let snap = scan();
        let mut st = lock(inner);
        if !st.closed {
            refresh(&mut st, &snap);
        }
        if st.closed || st.sessions.is_empty() {
            st.ticking = false;
            return;
        }
    }
}

fn refresh(st: &mut Inner, snap: &[Proc]) {
    st.last_scan = Some(Instant::now());
    record(st, snap);
    reap(st, snap);
}

/// The leader of session `pid` has exited (called before it is reaped, so its pid cannot be
/// reused while it is still tracked as running).
pub(crate) fn exited(ctx: &Ctx, pid: u32) {
    exited_in(&ctx.procs, pid);
}

fn exited_in(state: &State, pid: u32) {
    let mut st = lock(&state.inner);
    if let Some(s) = st.sessions.get_mut(&pid) {
        s.exited = true;
    }
    lock(&LEADERS).remove(&pid);
}

/// Records descendants, reaps adopted zombies of tracked trees and forgets ended sessions, at most
/// every [`TRACK_EVERY`]. Called from the PTY loops; a fallback for when the ticker thread could
/// not be started.
pub(crate) fn tick(ctx: &Ctx) {
    {
        let st = lock(&ctx.procs.inner);
        if st.ticking
            || st.sessions.is_empty()
            || st.last_scan.is_some_and(|t| t.elapsed() < TRACK_EVERY)
        {
            return;
        }
    }
    let snap = scan();
    refresh(&mut lock(&ctx.procs.inner), &snap);
}

/// One signal to every process of session `sid` and its recorded descendants (`PtySignal`).
pub(crate) fn signal(ctx: &Ctx, sid: u32, sig: Signal) {
    pass(&ctx.procs, Scope::Tab(sid), &[sig]);
}

/// The ladder on one session and its recorded descendants (tab closed, input overflow, cancel).
pub(crate) fn close(ctx: &Ctx, sid: u32) {
    ladder(&ctx.procs, Scope::Tab(sid));
}

/// SIGKILL to one session and its descendants at once (`PtySignal::Kill`).
pub(crate) fn kill_now(ctx: &Ctx, sid: u32) {
    kill_now_in(&ctx.procs, sid);
}

fn kill_now_in(state: &State, sid: u32) {
    pass(state, Scope::Tab(sid), &[Signal::KILL]);
    wait_gone(
        state,
        Scope::Tab(sid),
        Instant::now() + KILL_WAIT,
        Some(Signal::KILL),
    );
}

/// Ends a PTY child that has no waiter thread: SIGKILL to its session, then the leader is reaped
/// here, so it does not stay a zombie.
pub(crate) fn abandon(ctx: &Ctx, child: Child) {
    abandon_in(&ctx.procs, child);
}

fn abandon_in(state: &State, mut child: Child) {
    let pid = child.id();
    kill_now_in(state, pid);
    exited_in(state, pid);
    // The session pass is skipped while cleanup runs; the leader still must not survive.
    let _ = child.kill();
    let _ = child.wait();
}

/// The stages are timed from the first signal, not from the end of the previous stage: each pass
/// scans `/proc`, which is slow on a loaded host, and that time must not push SIGKILL (and the
/// `Shutdown` answer that waits for it) later.
fn ladder(state: &State, scope: Scope) {
    let t0 = Instant::now();
    pass(state, scope, &[Signal::HUP]);
    if wait_gone(state, scope, t0 + HUP_WAIT, None) {
        return;
    }
    pass(state, scope, &[Signal::HUP, Signal::TERM, Signal::CONT]);
    if wait_gone(state, scope, t0 + HUP_WAIT + TERM_WAIT, None) {
        return;
    }
    pass(state, scope, &[Signal::KILL]);
    // Killing a parent re-parents its children to the helper: keep sweeping for a moment.
    let end = (t0 + HUP_WAIT + TERM_WAIT + KILL_WAIT).max(Instant::now() + KILL_MIN);
    wait_gone(state, scope, end, Some(Signal::KILL));
}

/// Takes a snapshot, refreshes the record and returns the members of `scope`; `None` when a
/// tab-level pass is left to a running cleanup (which covers every tab, so the tab's own ladder
/// stops instead of scanning `/proc` alongside it).
fn current(state: &State, scope: Scope, reap_too: bool) -> Option<Vec<Proc>> {
    let snap = scan();
    let mut st = lock(&state.inner);
    if st.closed && matches!(scope, Scope::Tab(_)) {
        return None;
    }
    record(&mut st, &snap);
    if reap_too {
        reap(&st, &snap);
    }
    Some(members(&st, &snap, scope))
}

/// Signals every current member once with each of `sigs`, in order.
fn pass(state: &State, scope: Scope, sigs: &[Signal]) {
    for p in current(state, scope, false).unwrap_or_default() {
        for sig in sigs {
            send(&p, *sig);
        }
    }
}

/// Waits until no member is left (zombies do not count); `resend` goes to every member seen on
/// the way, until `deadline`. `true` when none is left (or a running cleanup took over).
fn wait_gone(state: &State, scope: Scope, deadline: Instant, resend: Option<Signal>) -> bool {
    loop {
        let Some(left) = current(state, scope, true) else {
            return true;
        };
        if left.is_empty() {
            return true;
        }
        if let Some(sig) = resend {
            for p in &left {
                send(p, sig);
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep(STEP.min(deadline - now));
    }
}

// --- /proc --------------------------------------------------------------------------------

/// One line of `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Proc {
    pub(crate) pid: u32,
    pub(crate) state: u8,
    pub(crate) ppid: u32,
    pub(crate) session: u32,
    pub(crate) start: u64,
}

/// Parses `/proc/<pid>/stat`. The command name is in parentheses and may itself hold spaces and
/// parentheses, so the fields are taken after the last `)`.
pub(crate) fn parse_stat(pid: u32, text: &[u8]) -> Option<Proc> {
    let close = text.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(text.get(close + 1..)?).ok()?;
    let f: Vec<&str> = rest.split_ascii_whitespace().collect();
    // f[0] = state (field 3), f[1] = ppid, f[3] = session, f[19] = starttime (field 22).
    Some(Proc {
        pid,
        state: *f.first()?.as_bytes().first()?,
        ppid: f.get(1)?.parse().ok()?,
        session: f.get(3)?.parse().ok()?,
        start: f.get(19)?.parse().ok()?,
    })
}

fn read_proc(pid: u32) -> Option<Proc> {
    let text = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat(pid, &text)
}

fn scan() -> Vec<Proc> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(read_proc)
        .collect()
}

fn me() -> (u32, u32) {
    let pid = rustix::process::getpid().as_raw_nonzero().get() as u32;
    let sid = rustix::process::getsid(None).map_or(0, |p| p.as_raw_nonzero().get() as u32);
    (pid, sid)
}

fn is_subreaper() -> bool {
    matches!(rustix::process::child_subreaper(), Ok(Some(_)))
}

/// Recorded descendants of `sid` stay this connection's but no longer belong to that id.
fn unroot(st: &mut Inner, sid: u32) {
    for (_, root) in st.known.values_mut() {
        if *root == sid {
            *root = NO_ROOT;
        }
    }
}

/// Forgets sessions whose leader exited and that have ended: no process holds the id any more,
/// or the leader's pid now names another process (the id was given out again).
fn forget_ended(st: &mut Inner, snap: &[Proc], by_pid: &HashMap<u32, &Proc>) {
    let held: HashSet<u32> = snap.iter().map(|p| p.session).collect();
    let ended: Vec<u32> = st
        .sessions
        .iter()
        .filter(|(sid, s)| {
            s.exited
                && (!held.contains(sid)
                    || (s.start != 0 && by_pid.get(sid).is_some_and(|p| p.start != s.start)))
        })
        .map(|(sid, _)| *sid)
        .collect();
    for sid in ended {
        st.sessions.remove(&sid);
        lock(&LEADERS).remove(&sid);
        unroot(st, sid);
    }
}

/// Forgets ended sessions and records of processes that are gone, then adds processes whose
/// parent belongs to a tracked tree and that left the tracked sessions.
fn record(st: &mut Inner, snap: &[Proc]) {
    let by_pid: HashMap<u32, &Proc> = snap.iter().map(|p| (p.pid, p)).collect();
    st.known
        .retain(|pid, (start, _)| by_pid.get(pid).is_some_and(|p| p.start == *start));
    forget_ended(st, snap, &by_pid);
    let (_, my_sid) = me();
    loop {
        let mut added = false;
        for p in snap {
            if p.session == my_sid || st.sessions.contains_key(&p.session) {
                continue;
            }
            if st.known.contains_key(&p.pid) {
                continue;
            }
            let parent_root = if st.sessions.contains_key(&p.pid) {
                None
            } else if let Some(parent) = by_pid.get(&p.ppid) {
                if st.sessions.contains_key(&parent.session) {
                    Some(parent.session)
                } else {
                    st.known.get(&p.ppid).map(|(_, root)| *root)
                }
            } else {
                None
            };
            if let Some(root) = parent_root {
                st.known.insert(p.pid, (p.start, root));
                added = true;
            }
        }
        if !added {
            return;
        }
    }
}

/// Live processes to signal in `scope`. Only sessions still tracked are matched by id (an ended
/// one is forgotten by [`record`] first). Never the helper itself, never a process of the
/// helper's own session, never another connection's leader.
fn members(st: &Inner, snap: &[Proc], scope: Scope) -> Vec<Proc> {
    let (my_pid, my_sid) = me();
    let (sids, all, adopted): (BTreeSet<u32>, bool, bool) = match scope {
        Scope::Tab(sid) => (
            st.sessions
                .contains_key(&sid)
                .then_some(sid)
                .into_iter()
                .collect(),
            false,
            false,
        ),
        Scope::All { adopted } => (st.sessions.keys().copied().collect(), true, adopted),
    };
    let leaders = lock(&LEADERS).clone();
    let foreign_leader = |p: &Proc| leaders.contains(&p.pid) && !sids.contains(&p.pid);
    let adopted_sessions: HashSet<u32> = if adopted {
        snap.iter()
            .filter(|p| p.ppid == my_pid && p.session != my_sid && !foreign_leader(p))
            .map(|p| p.session)
            .collect()
    } else {
        HashSet::new()
    };
    snap.iter()
        .filter(|p| p.state != b'Z' && p.pid != my_pid && p.pid > 1 && p.session != my_sid)
        .filter(|p| !foreign_leader(p))
        .filter(|p| {
            sids.contains(&p.session)
                || st
                    .known
                    .get(&p.pid)
                    .is_some_and(|(start, root)| *start == p.start && (all || sids.contains(root)))
                || (adopted && (p.ppid == my_pid || adopted_sessions.contains(&p.session)))
        })
        .copied()
        .collect()
}

/// Zombies the helper adopted from tracked trees: recorded descendants, and members of a tracked
/// session other than its leader (the leader is reaped by its own waiter). A zombie child of
/// another module (git runs in sessions of its own) is left to that module's wait.
fn reapable(st: &Inner, snap: &[Proc], my_pid: u32, leaders: &BTreeSet<u32>) -> Vec<Proc> {
    snap.iter()
        .filter(|p| p.state == b'Z' && p.ppid == my_pid)
        .filter(|p| {
            let recorded = st.known.get(&p.pid).is_some_and(|(s, _)| *s == p.start);
            let member = st.sessions.contains_key(&p.session)
                && !st.sessions.contains_key(&p.pid)
                && !leaders.contains(&p.pid);
            recorded || member
        })
        .copied()
        .collect()
}

fn reap(st: &Inner, snap: &[Proc]) {
    let (my_pid, _) = me();
    let leaders = lock(&LEADERS).clone();
    for p in reapable(st, snap, my_pid, &leaders) {
        reap_one(&p);
    }
}

/// Reaps `p` if it is still the zombie that was seen: through a pidfd, so a pid reused by another
/// module's child in the meantime is never collected from under that module's wait.
fn reap_one(p: &Proc) {
    let Some(pid) = Pid::from_raw(p.pid as i32) else {
        return;
    };
    match rustix::process::pidfd_open(pid, PidfdFlags::empty()) {
        Ok(fd) => {
            if read_proc(p.pid).is_some_and(|q| q.start == p.start) {
                let _ = rustix::process::waitid(
                    WaitId::PidFd(fd.as_fd()),
                    WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
                );
            }
        }
        Err(Errno::NOSYS) => {
            if read_proc(p.pid).is_some_and(|q| q.start == p.start) {
                let _ = rustix::process::waitpid(Some(pid), WaitOptions::NOHANG);
            }
        }
        Err(_) => {}
    }
}

/// Signals `p` if it is still the process that was seen (same start time).
fn send(p: &Proc, sig: Signal) {
    let Some(pid) = Pid::from_raw(p.pid as i32) else {
        return;
    };
    match rustix::process::pidfd_open(pid, PidfdFlags::empty()) {
        Ok(fd) => {
            if read_proc(p.pid).is_some_and(|q| q.start == p.start) {
                let _ = rustix::process::pidfd_send_signal(&fd, sig);
            }
        }
        // Kernels before 5.3: plain kill, checked by start time just before.
        Err(Errno::NOSYS) => {
            if read_proc(p.pid).is_some_and(|q| q.start == p.start) {
                let _ = rustix::process::kill_process(pid, sig);
            }
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    fn p(pid: u32, ppid: u32, session: u32) -> Proc {
        Proc {
            pid,
            state: b'S',
            ppid,
            session,
            start: u64::from(pid),
        }
    }

    fn zombie(pid: u32, ppid: u32, session: u32) -> Proc {
        Proc {
            state: b'Z',
            ..p(pid, ppid, session)
        }
    }

    fn sess(exited: bool, start: u64) -> Sess {
        Sess { exited, start }
    }

    fn pids(v: &[Proc]) -> Vec<u32> {
        v.iter().map(|p| p.pid).collect()
    }

    /// A child in a session of its own, as `pty` starts them.
    fn session_child(args: &[&str]) -> Child {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(args);
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| rustix::process::setsid().map(|_| ()).map_err(Into::into));
        }
        cmd.spawn().expect("spawn")
    }

    #[test]
    fn procs_stat_fields_are_read_after_the_last_parenthesis() {
        let line = b"4242 (a) b (c)) S 17 4242 4242 34816 4242 4194304 1 2 3 4 5 6 7 8 20 0 1 0 \
                     987654 1 2";
        let p = parse_stat(4242, line).expect("parsed");
        assert_eq!(
            p,
            Proc {
                pid: 4242,
                state: b'S',
                ppid: 17,
                session: 4242,
                start: 987654
            }
        );
        assert_eq!(parse_stat(1, b"1 (x) S 0"), None, "short line");
        assert_eq!(parse_stat(1, b"garbage"), None);
    }

    #[test]
    fn procs_own_process_is_seen_and_never_a_member() {
        let snap = scan();
        let (pid, sid) = me();
        let mine = snap.iter().find(|p| p.pid == pid).expect("own entry");
        assert_eq!(mine.session, sid);
        let mut st = Inner::default();
        st.sessions.insert(sid, sess(false, 0));
        st.sessions.insert(pid, sess(false, 0));
        let all = members(&st, &snap, Scope::All { adopted: true });
        assert!(
            all.iter().all(|p| p.pid != pid && p.session != sid),
            "the helper's own session is never signalled: {all:?}"
        );
    }

    #[test]
    fn procs_descendants_that_leave_the_session_are_recorded() {
        // A tracked session 100 with leader 100; 200 left it (own session) as 100's child; 300 is
        // 200's child; 400 is unrelated.
        let snap = [
            p(100, 1, 100),
            p(200, 100, 200),
            p(300, 200, 200),
            p(400, 1, 400),
        ];
        let mut st = Inner::default();
        st.sessions.insert(100, sess(false, 100));
        record(&mut st, &snap);
        assert_eq!(st.known.get(&200), Some(&(200, 100)));
        assert_eq!(st.known.get(&300), Some(&(300, 100)));
        assert!(!st.known.contains_key(&400));
        let got = pids(&members(&st, &snap, Scope::Tab(100)));
        assert_eq!(got, vec![100, 200, 300]);
        // 200 exits and its pid is reused by an unrelated process: the record is dropped.
        let reused = [
            p(100, 1, 100),
            Proc {
                start: 9,
                ..p(200, 1, 200)
            },
        ];
        record(&mut st, &reused);
        assert!(!st.known.contains_key(&200));
    }

    #[test]
    fn procs_an_ended_session_is_forgotten_and_its_id_never_signalled_again() {
        // Session 100: leader exited; 150 (still in it) and 200 (left it, recorded) live on.
        let mut st = Inner::default();
        st.sessions.insert(100, sess(true, 100));
        record(&mut st, &[p(150, 1, 100), p(200, 150, 200)]);
        assert!(
            st.sessions.contains_key(&100),
            "a member still holds the id"
        );
        assert_eq!(
            pids(&members(&st, &[p(150, 1, 100)], Scope::Tab(100))),
            [150]
        );

        // A zombie still holds the id too.
        record(&mut st, &[zombie(150, 1, 100), p(200, 1, 200)]);
        assert!(
            st.sessions.contains_key(&100),
            "a zombie still holds the id"
        );

        // No process holds it any more: forgotten at once.
        record(&mut st, &[p(200, 1, 200)]);
        assert!(!st.sessions.contains_key(&100));
        // Later another program's session gets the same id: nothing of it is a member, at tab
        // level or at cleanup.
        let foreign = [p(100, 1, 100), p(101, 100, 100), p(200, 1, 200)];
        record(&mut st, &foreign);
        assert!(members(&st, &foreign, Scope::Tab(100)).is_empty());
        assert_eq!(
            pids(&members(&st, &foreign, Scope::All { adopted: false })),
            [200],
            "the recorded descendant stays this connection's, swept at cleanup only"
        );
    }

    #[test]
    fn procs_a_session_whose_leader_pid_names_another_process_is_forgotten() {
        // The leader exited; between two scans its id went to a new session of another program
        // (its leader has pid 100 again, with another start time).
        let mut st = Inner::default();
        st.sessions.insert(100, sess(true, 100));
        let foreign = [
            Proc {
                start: 7777,
                ..p(100, 1, 100)
            },
            p(130, 100, 100),
        ];
        record(&mut st, &foreign);
        assert!(!st.sessions.contains_key(&100));
        assert!(members(&st, &foreign, Scope::All { adopted: false }).is_empty());
        // While the leader runs (not exited), nothing is forgotten, even on a snapshot that
        // does not show it yet.
        let mut st = Inner::default();
        st.sessions.insert(100, sess(false, 100));
        record(&mut st, &[]);
        assert!(st.sessions.contains_key(&100));
    }

    #[test]
    fn procs_adopted_session_members_are_reaped_but_not_leaders_or_other_sessions() {
        let me = 10;
        let mut st = Inner::default();
        st.sessions.insert(100, sess(true, 100));
        st.sessions.insert(500, sess(false, 500));
        st.known.insert(300, (300, 100));
        let snap = [
            zombie(100, me, 100), // a leader: its waiter reaps it
            zombie(150, me, 100), // an orphan that stayed in the session
            zombie(300, me, 300), // a recorded descendant
            zombie(400, me, 400), // git (own session, never tracked)
            zombie(160, 42, 100), // not the helper's child
            zombie(600, me, 500), // another connection's leader in-process
        ];
        let leaders = BTreeSet::from([600]);
        assert_eq!(pids(&reapable(&st, &snap, me, &leaders)), [150, 300]);
    }

    #[test]
    fn procs_ticker_forgets_an_ended_session_without_any_pty_loop() {
        let state = State::default();
        let mut child = session_child(&["-c", "exit 0"]);
        let pid = child.id();
        assert!(track_in(&state, pid));
        exited_in(&state, pid);
        child.wait().expect("wait");
        let until = Instant::now() + TRACK_EVERY * 15;
        while lock(&state.inner).sessions.contains_key(&pid) {
            assert!(Instant::now() < until, "ended session still tracked");
            thread::sleep(STEP);
        }
        cleanup_in(&state, false);
    }

    /// A shell that lets the first SIGHUP pass (an interactive shell that took it while it was
    /// still starting stays in its prompt) and ignores SIGTERM is hung up again with the
    /// SIGTERM pass, so it ends by SIGHUP long before SIGKILL.
    #[test]
    fn procs_a_shell_that_let_the_first_hang_up_pass_is_hung_up_again_before_sigkill() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ready = dir.path().join("ready");
        // The loop ends by itself after about 30 s, so a failing test leaves nothing running.
        let script = format!(
            "trap 'trap - HUP' HUP; trap '' TERM; : > '{}'; i=0; \
             while [ $i -lt 600 ]; do sleep 0.05; i=$((i + 1)); done",
            ready.display()
        );
        let state = State::default();
        let mut child = session_child(&["-c", &script]);
        let pid = child.id();
        assert!(track_in(&state, pid));
        let until = Instant::now() + Duration::from_secs(10);
        while !ready.exists() {
            assert!(Instant::now() < until, "the shell never set its traps");
            thread::sleep(Duration::from_millis(10));
        }
        cleanup_in(&state, false);
        let status = child.wait().expect("wait");
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(Signal::HUP.as_raw()),
            "ended by {status:?}, not by the second hang-up"
        );
    }

    #[test]
    fn procs_abandon_kills_the_session_and_reaps_the_leader() {
        let state = State::default();
        let child = session_child(&["-c", "sleep 30 & exec sleep 30"]);
        let pid = child.id();
        assert!(track_in(&state, pid));
        thread::sleep(Duration::from_millis(200));
        abandon_in(&state, child);
        // Neither the leader nor a zombie of it is left.
        assert!(
            read_proc(pid).is_none(),
            "leader left: {:?}",
            read_proc(pid)
        );
        let left: Vec<Proc> = scan()
            .into_iter()
            .filter(|p| p.session == pid && p.state != b'Z')
            .collect();
        assert!(left.is_empty(), "session members left: {left:?}");
        cleanup_in(&state, false);
    }
}
