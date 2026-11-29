//! Peer credentials and process-tree role binding for the team MCP socket (SEC-O5, plan
//! "Control channel" M1).
//!
//! A token alone is not enough: on accept the server reads the peer's pid and uid with
//! SO_PEERCRED and walks `/proc/<pid>/stat` parent links up to the [`Root`] vr-ide spawned for
//! that token (the leader's PTY child, or one worker). A token presented from any other tree is
//! refused, so a worker that reads the leader's `--mcp-config` and replays its token gets
//! nothing. Linux only, like the rest of the orchestrator; local only (SEC-O13).

use std::io;
use std::os::fd::AsFd;

// place: local-state (local-only, SEC-O13): reads /proc of this machine, never a remote place.
use rustix::fs::{CWD, Mode, OFlags, openat}; // place: local-state

/// The deepest parent walk; a deeper chain is refused rather than followed.
pub const MAX_DEPTH: usize = 64;

/// `/proc/<pid>/stat` is far smaller than this; a larger read is refused.
const STAT_MAX: usize = 4096;

/// Who is on the other end of an accepted socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCred {
    pub pid: u32,
    pub uid: u32,
}

/// SO_PEERCRED of a connected Unix socket (the credentials at `connect` time).
pub fn peer_cred(sock: impl AsFd) -> io::Result<PeerCred> {
    let c = rustix::net::sockopt::socket_peercred(sock)?;
    Ok(PeerCred {
        pid: c.pid.as_raw_nonzero().get() as u32,
        uid: c.uid.as_raw(),
    })
}

/// The effective uid of this process.
pub fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// The parent pid and start time (clock ticks since boot) of one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStat {
    pub ppid: u32,
    pub start: u64,
}

/// The process table the walk reads; [`LiveProcs`] in production, a map in tests.
pub trait ProcTable: Send + Sync {
    fn stat(&self, pid: u32) -> Option<ProcStat>;
}

/// This machine's `/proc`.
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveProcs;

impl ProcTable for LiveProcs {
    fn stat(&self, pid: u32) -> Option<ProcStat> {
        if pid == 0 {
            return None;
        }
        let path = format!("/proc/{pid}/stat");
        let fd = openat(
            CWD,
            path.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?;
        let mut buf = vec![0u8; STAT_MAX];
        let mut len = 0;
        loop {
            match rustix::io::read(&fd, &mut buf[len..]) {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return None,
            }
            if len == buf.len() {
                return None;
            }
        }
        parse_stat(std::str::from_utf8(&buf[..len]).ok()?)
    }
}

/// Parent pid (field 4) and start time (field 22) of a `/proc/<pid>/stat` line. The command
/// name (field 2) may hold spaces and parentheses, so fields are counted after the last `)`.
pub fn parse_stat(text: &str) -> Option<ProcStat> {
    let rest = &text[text.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    // rest[0] is field 3 (state).
    Some(ProcStat {
        ppid: fields.get(1)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
    })
}

/// A process vr-ide spawned (the leader's PTY child, a worker), pinned by its start time so a
/// reused pid is not taken for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Root {
    pub pid: u32,
    pub start: u64,
}

impl Root {
    /// The live process `pid` as a root; `None` when it does not exist.
    pub fn of(pid: u32, procs: &dyn ProcTable) -> Option<Root> {
        procs.stat(pid).map(|s| Root {
            pid,
            start: s.start,
        })
    }
}

/// `pid` is `root` or one of its descendants.
pub fn in_tree(procs: &dyn ProcTable, pid: u32, root: Root) -> bool {
    let mut cur = pid;
    for _ in 0..MAX_DEPTH {
        let Some(st) = procs.stat(cur) else {
            return false;
        };
        if cur == root.pid {
            return st.start == root.start;
        }
        if cur <= 1 || st.ppid == 0 || st.ppid == cur {
            return false;
        }
        cur = st.ppid;
    }
    false
}

/// Why a connection was refused; the text is for the log and the refused client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The peer runs as another user.
    ForeignUser,
    /// No session has this token.
    UnknownToken,
    /// The token's session has no spawned process yet.
    Unbound,
    /// The peer is outside the process tree the token belongs to.
    ForeignTree,
    /// A process inside a worker's tree presented a token other than that worker's.
    WorkerTree,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::ForeignUser => "peer runs as another user",
            Refusal::UnknownToken => "unknown token",
            Refusal::Unbound => "session has no process yet",
            Refusal::ForeignTree => "token used outside its process tree",
            Refusal::WorkerTree => "a worker's processes may use only that worker's token",
        })
    }
}

/// The binding check for one connection: same user, the token's session bound to a root, the
/// peer inside that root's tree, and — for a leader token — the peer inside no worker's tree.
pub fn check(
    cred: PeerCred,
    euid: u32,
    root: Option<Root>,
    leader: bool,
    worker_roots: &[Root],
    procs: &dyn ProcTable,
) -> Result<(), Refusal> {
    if cred.uid != euid {
        return Err(Refusal::ForeignUser);
    }
    let root = root.ok_or(Refusal::Unbound)?;
    if !in_tree(procs, cred.pid, root) {
        return Err(Refusal::ForeignTree);
    }
    if leader && worker_roots.iter().any(|w| in_tree(procs, cred.pid, *w)) {
        return Err(Refusal::WorkerTree);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// pid -> (ppid, start)
    struct Fake(HashMap<u32, ProcStat>);

    impl Fake {
        fn new(rows: &[(u32, u32, u64)]) -> Fake {
            Fake(
                rows.iter()
                    .map(|(pid, ppid, start)| {
                        (
                            *pid,
                            ProcStat {
                                ppid: *ppid,
                                start: *start,
                            },
                        )
                    })
                    .collect(),
            )
        }
    }

    impl ProcTable for Fake {
        fn stat(&self, pid: u32) -> Option<ProcStat> {
            self.0.get(&pid).copied()
        }
    }

    // init 1 -> vr-ide 100 -> leader shell 200 -> claude 201 -> bridge 202
    //                      -> worker 300 -> bridge 301
    // other 400 (child of init) -> 401
    fn table() -> Fake {
        Fake::new(&[
            (1, 0, 1),
            (100, 1, 10),
            (200, 100, 20),
            (201, 200, 21),
            (202, 201, 22),
            (300, 100, 30),
            (301, 300, 31),
            (400, 1, 40),
            (401, 400, 41),
        ])
    }

    const LEADER: Root = Root {
        pid: 200,
        start: 20,
    };
    const WORKER: Root = Root {
        pid: 300,
        start: 30,
    };
    const ME: u32 = 1000;

    fn cred(pid: u32) -> PeerCred {
        PeerCred { pid, uid: ME }
    }

    #[test]
    fn parse_stat_counts_fields_after_the_last_paren() {
        let line =
            "4242 (a) b (c)) S 17 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 987654 1 2\n";
        assert_eq!(
            parse_stat(line),
            Some(ProcStat {
                ppid: 17,
                start: 987654
            })
        );
        assert_eq!(parse_stat("1 (x) S"), None);
        assert_eq!(parse_stat("no paren"), None);
    }

    #[test]
    fn live_procs_read_this_process_and_its_parent() {
        let me = std::process::id();
        let st = LiveProcs.stat(me).expect("own /proc stat");
        assert_eq!(
            st.ppid,
            rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get() as u32)
        );
        assert!(LiveProcs.stat(0).is_none());
        assert!(in_tree(&LiveProcs, me, Root::of(me, &LiveProcs).unwrap()));
    }

    #[test]
    fn leader_token_works_only_from_the_leader_tree() {
        let t = table();
        for pid in [200, 201, 202] {
            assert_eq!(
                check(cred(pid), ME, Some(LEADER), true, &[WORKER], &t),
                Ok(())
            );
        }
        // A worker replaying the leader token it read from the leader's config.
        assert_eq!(
            check(cred(301), ME, Some(LEADER), true, &[WORKER], &t),
            Err(Refusal::ForeignTree)
        );
        // Any unrelated process, and vr-ide's own parent chain above the root.
        for pid in [401, 100, 1] {
            assert_eq!(
                check(cred(pid), ME, Some(LEADER), true, &[WORKER], &t),
                Err(Refusal::ForeignTree)
            );
        }
    }

    #[test]
    fn worker_tree_gets_only_its_worker_role() {
        let t = table();
        assert_eq!(
            check(cred(301), ME, Some(WORKER), false, &[WORKER], &t),
            Ok(())
        );
        assert_eq!(
            check(cred(202), ME, Some(WORKER), false, &[WORKER], &t),
            Err(Refusal::ForeignTree)
        );
        // Even a worker started under the leader's tree cannot use the leader token.
        let nested = Fake::new(&[(1, 0, 1), (200, 1, 20), (210, 200, 25), (211, 210, 26)]);
        let w = Root {
            pid: 210,
            start: 25,
        };
        assert_eq!(
            check(cred(211), ME, Some(LEADER), true, &[w], &nested),
            Err(Refusal::WorkerTree)
        );
        assert_eq!(check(cred(211), ME, Some(w), false, &[w], &nested), Ok(()));
    }

    #[test]
    fn reused_root_pid_foreign_user_and_unbound_are_refused() {
        let t = table();
        let stale = Root {
            pid: 200,
            start: 19,
        };
        assert_eq!(
            check(cred(202), ME, Some(stale), true, &[], &t),
            Err(Refusal::ForeignTree)
        );
        let other = PeerCred {
            pid: 202,
            uid: ME + 1,
        };
        assert_eq!(
            check(other, ME, Some(LEADER), true, &[], &t),
            Err(Refusal::ForeignUser)
        );
        assert_eq!(
            check(cred(202), ME, None, true, &[], &t),
            Err(Refusal::Unbound)
        );
    }

    #[test]
    fn walk_stops_on_loops_gaps_and_depth() {
        let looped = Fake::new(&[(5, 6, 1), (6, 5, 1)]);
        assert!(!in_tree(&looped, 5, Root { pid: 7, start: 1 }));
        let gap = Fake::new(&[(5, 6, 1)]);
        assert!(!in_tree(&gap, 5, Root { pid: 7, start: 1 }));
        let rows: Vec<(u32, u32, u64)> =
            (2..200).map(|p| (p, p - 1, 1)).chain([(1, 0, 1)]).collect();
        let deep = Fake::new(&rows);
        assert!(in_tree(
            &deep,
            150,
            Root {
                pid: 150 - MAX_DEPTH as u32 + 1,
                start: 1
            }
        ));
        assert!(!in_tree(
            &deep,
            150,
            Root {
                pid: 150 - MAX_DEPTH as u32,
                start: 1
            }
        ));
    }
}
