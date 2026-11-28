//! Child process bookkeeping and the cleanup ladder (SEC-R20, D32).
//!
//! Every PTY child is a session leader (`pty` calls `setsid` before exec), so its session id is
//! its pid. A session is tracked from the spawn until the connection's cleanup:
//! - processes that keep the session are found by their session id;
//! - processes that leave it (`setsid`, a double fork) are recorded as descendants while their
//!   parent chain is still visible ([`tick`] refreshes the record every few seconds);
//! - in the real helper, which `main` makes a child subreaper, orphans of those trees are
//!   re-parented to the helper and swept from there at cleanup.
//!
//! The connection hands the children over here when it ends: on a drop it calls
//! [`stop_reading`], waits its grace while [`live`] reports children, then calls [`cleanup`];
//! on `Shutdown` it calls [`cleanup`] at once.
//!
//! Signals go through a pidfd opened after the process was seen and checked again by start time,
//! so a reused pid never gets a signal meant for a process that is gone. Processes of the
//! helper's own session are never signalled: no PTY descendant can be in it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, WaitOptions};

use crate::dispatch::Ctx;

/// Ladder: SIGHUP, up to this long for the session to end, …
pub const HUP_WAIT: Duration = Duration::from_secs(1);
/// … then SIGTERM (and SIGCONT for stopped jobs), up to this long, then SIGKILL. SIGKILL comes
/// 5 s after the first signal (threat model SEC-R20), which keeps `Shutdown` inside the client's
/// 10 s deadline.
pub const TERM_WAIT: Duration = Duration::from_secs(4);
/// After SIGKILL: how long orphans that appear (re-parented to the helper) are still swept.
pub const KILL_WAIT: Duration = Duration::from_secs(1);
/// Descendants are recorded at most this often while PTYs run.
pub const TRACK_EVERY: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(50);

/// Pids of live PTY session leaders of every connection in this process. Connections are one per
/// helper process in production; tests run several in-process, and a sweep of adopted processes
/// must never take another connection's leader.
static LEADERS: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Per-connection state of this module.
#[derive(Debug, Default)]
pub struct State {
    inner: Mutex<Inner>,
    stopped: AtomicBool,
}

#[derive(Debug, Default)]
struct Inner {
    /// Tracked sessions (= leader pids) → whether the leader has exited.
    sessions: HashMap<u32, bool>,
    /// Descendants outside the tracked sessions: pid → (start time, session they came from).
    known: HashMap<u32, (u64, u32)>,
    /// Set by [`cleanup`]: a child spawned after it is refused (the spawner kills it).
    closed: bool,
    last_scan: Option<Instant>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Number of tracked children still running.
pub fn live(ctx: &Ctx) -> usize {
    lock(&ctx.procs.inner)
        .sessions
        .values()
        .filter(|exited| !**exited)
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
    let sids: BTreeSet<u32> = {
        let mut st = lock(&ctx.procs.inner);
        st.closed = true;
        st.sessions.keys().copied().collect()
    };
    ladder(ctx, &sids, is_subreaper());
    let mut st = lock(&ctx.procs.inner);
    for sid in st.sessions.keys() {
        lock(&LEADERS).remove(sid);
    }
    st.sessions.clear();
    st.known.clear();
}

/// Starts tracking a new PTY child (its pid is its session id). `false` when the connection is
/// already cleaning up: the caller must kill the child itself.
pub(crate) fn track(ctx: &Ctx, pid: u32) -> bool {
    let mut st = lock(&ctx.procs.inner);
    if st.closed {
        return false;
    }
    if st.sessions.len() >= 2 * crate::limits::MAX_PTYS {
        // Forget sessions whose leader exited and that have nobody left.
        let snap = scan();
        let alive: HashSet<u32> = snap
            .iter()
            .filter(|p| p.state != b'Z')
            .map(|p| p.session)
            .collect();
        st.sessions
            .retain(|sid, exited| !*exited || alive.contains(sid));
    }
    st.sessions.insert(pid, false);
    lock(&LEADERS).insert(pid);
    true
}

/// The leader of session `pid` has exited (called before it is reaped, so its pid cannot be
/// reused while it is still tracked as running).
pub(crate) fn exited(ctx: &Ctx, pid: u32) {
    let mut st = lock(&ctx.procs.inner);
    if let Some(e) = st.sessions.get_mut(&pid) {
        *e = true;
    }
    lock(&LEADERS).remove(&pid);
}

/// Records descendants and reaps adopted zombies of tracked trees; scans at most every
/// [`TRACK_EVERY`]. Called from the PTY loops.
pub(crate) fn tick(ctx: &Ctx) {
    {
        let st = lock(&ctx.procs.inner);
        if st.sessions.is_empty() || st.last_scan.is_some_and(|t| t.elapsed() < TRACK_EVERY) {
            return;
        }
    }
    let snap = scan();
    let mut st = lock(&ctx.procs.inner);
    st.last_scan = Some(Instant::now());
    record(&mut st, &snap);
    reap(&st, &snap);
}

/// One signal to every process of session `sid` and its recorded descendants (`PtySignal`).
pub(crate) fn signal(ctx: &Ctx, sid: u32, sig: Signal) {
    let sids = BTreeSet::from([sid]);
    pass(ctx, &sids, false, sig);
}

/// The ladder on one session (tab closed, input overflow, cancel).
pub(crate) fn close(ctx: &Ctx, sid: u32) {
    ladder(ctx, &BTreeSet::from([sid]), false);
}

/// SIGKILL to one session and its descendants at once (`PtySignal::Kill`).
pub(crate) fn kill_now(ctx: &Ctx, sid: u32) {
    let sids = BTreeSet::from([sid]);
    pass(ctx, &sids, false, Signal::KILL);
    wait_gone(ctx, &sids, false, KILL_WAIT, Some(Signal::KILL));
}

fn ladder(ctx: &Ctx, sids: &BTreeSet<u32>, adopted: bool) {
    pass(ctx, sids, adopted, Signal::HUP);
    if wait_gone(ctx, sids, adopted, HUP_WAIT, None) {
        return;
    }
    pass(ctx, sids, adopted, Signal::TERM);
    pass(ctx, sids, adopted, Signal::CONT);
    if wait_gone(ctx, sids, adopted, TERM_WAIT, None) {
        return;
    }
    pass(ctx, sids, adopted, Signal::KILL);
    // Killing a parent re-parents its children to the helper: keep sweeping for a moment.
    wait_gone(ctx, sids, adopted, KILL_WAIT, Some(Signal::KILL));
}

/// Signals every current member once.
fn pass(ctx: &Ctx, sids: &BTreeSet<u32>, adopted: bool, sig: Signal) {
    let snap = scan();
    let targets = {
        let mut st = lock(&ctx.procs.inner);
        record(&mut st, &snap);
        members(&st, &snap, sids, adopted)
    };
    for p in &targets {
        send(p, sig);
    }
}

/// Waits until no member is left (zombies do not count); `resend` goes to every member seen on
/// the way. `true` when none is left.
fn wait_gone(
    ctx: &Ctx,
    sids: &BTreeSet<u32>,
    adopted: bool,
    limit: Duration,
    resend: Option<Signal>,
) -> bool {
    let start = Instant::now();
    loop {
        let snap = scan();
        let left = {
            let mut st = lock(&ctx.procs.inner);
            record(&mut st, &snap);
            reap(&st, &snap);
            members(&st, &snap, sids, adopted)
        };
        if left.is_empty() {
            return true;
        }
        if let Some(sig) = resend {
            for p in &left {
                send(p, sig);
            }
        }
        if start.elapsed() >= limit {
            return false;
        }
        thread::sleep(STEP);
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

/// Adds processes whose parent belongs to a tracked tree and that left the tracked sessions, and
/// forgets records of processes that are gone.
fn record(st: &mut Inner, snap: &[Proc]) {
    let by_pid: HashMap<u32, &Proc> = snap.iter().map(|p| (p.pid, p)).collect();
    st.known
        .retain(|pid, (start, _)| by_pid.get(pid).is_some_and(|p| p.start == *start));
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

/// Live processes to signal: members of `sids`, descendants recorded from them and, with
/// `adopted`, orphans the helper adopted (and their sessions). Never the helper itself, never a
/// process of the helper's own session, never another connection's leader.
fn members(st: &Inner, snap: &[Proc], sids: &BTreeSet<u32>, adopted: bool) -> Vec<Proc> {
    let (my_pid, my_sid) = me();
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
                    .is_some_and(|(start, root)| *start == p.start && sids.contains(root))
                || (adopted && (p.ppid == my_pid || adopted_sessions.contains(&p.session)))
        })
        .copied()
        .collect()
}

/// Reaps zombies the helper adopted from tracked trees. Only recorded descendants: a zombie child
/// of another module (git) is left to that module's own wait.
fn reap(st: &Inner, snap: &[Proc]) {
    let (my_pid, _) = me();
    for p in snap {
        let ours = st.known.get(&p.pid).is_some_and(|(s, _)| *s == p.start);
        if ours
            && p.state == b'Z'
            && p.ppid == my_pid
            && let Some(pid) = Pid::from_raw(p.pid as i32)
        {
            let _ = rustix::process::waitpid(Some(pid), WaitOptions::NOHANG);
        }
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
        let st = Inner::default();
        let all = members(&st, &snap, &BTreeSet::from([sid, pid]), true);
        assert!(
            all.iter().all(|p| p.pid != pid && p.session != sid),
            "the helper's own session is never signalled: {all:?}"
        );
    }

    #[test]
    fn procs_descendants_that_leave_the_session_are_recorded() {
        // A tracked session 100 with leader 100; 200 left it (own session) as 100's child; 300 is
        // 200's child; 400 is unrelated.
        let p = |pid, ppid, session| Proc {
            pid,
            state: b'S',
            ppid,
            session,
            start: u64::from(pid),
        };
        let snap = [
            p(100, 1, 100),
            p(200, 100, 200),
            p(300, 200, 200),
            p(400, 1, 400),
        ];
        let mut st = Inner::default();
        st.sessions.insert(100, false);
        record(&mut st, &snap);
        assert_eq!(st.known.get(&200), Some(&(200, 100)));
        assert_eq!(st.known.get(&300), Some(&(300, 100)));
        assert!(!st.known.contains_key(&400));
        let got: Vec<u32> = members(&st, &snap, &BTreeSet::from([100]), false)
            .iter()
            .map(|p| p.pid)
            .collect();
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
}
