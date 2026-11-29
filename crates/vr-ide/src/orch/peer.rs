//! Peer credentials and process-tree role binding for the team MCP socket (SEC-O5, plan
//! "Control channel" M1).
//!
//! A token alone is not enough: on accept the server reads the peer's pid and uid with
//! SO_PEERCRED, pins the pid by its start time ([`Peer`]) and walks `/proc/<pid>/stat` parent
//! links up to the [`Root`]s vr-ide spawned (the leader's PTY child, the workers). The tree
//! decides the session before any token is read ([`classify`]); the token must then be that
//! session's. A worker that reads the leader's `--mcp-config` and replays its token gets
//! nothing, and a pid reused after connect is caught by the start time. Linux only, like the
//! rest of the orchestrator; local only (SEC-O13).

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

/// A connected peer, pinned when it was accepted: the pid and uid of SO_PEERCRED plus the
/// start time read right then. Every later decision re-checks the start time, so a process
/// that later takes over the pid (pid reuse) is not taken for the peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub pid: u32,
    pub uid: u32,
    pub start: u64,
}

impl Peer {
    /// `None` when the peer is already gone.
    pub fn pin(cred: PeerCred, procs: &dyn ProcTable) -> Option<Peer> {
        procs.stat(cred.pid).map(|s| Peer {
            pid: cred.pid,
            uid: cred.uid,
            start: s.start,
        })
    }

    /// The pid still names the process that connected.
    pub fn same_process(&self, procs: &dyn ProcTable) -> bool {
        procs.stat(self.pid).map(|s| s.start) == Some(self.start)
    }
}

/// The kind of session a bound root belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Leader,
    Worker,
}

/// One session whose process is known: `key` is the caller's handle for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    pub key: usize,
    pub kind: Kind,
    pub root: Root,
}

/// The sessions a peer's process tree allows, decided before any token is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tree {
    /// Inside exactly one worker's tree: only that worker's session.
    Worker(usize),
    /// Inside the leader's tree and no worker's: any of these leader sessions.
    Leader(Vec<usize>),
}

impl Tree {
    pub fn allows(&self, key: usize) -> bool {
        match self {
            Tree::Worker(k) => *k == key,
            Tree::Leader(keys) => keys.contains(&key),
        }
    }
}

/// Why a connection was refused; the text is for the log, the client only hears "refused".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The peer runs as another user.
    ForeignUser,
    /// The pid no longer names the process that connected.
    Reused,
    /// The peer is inside no session's process tree.
    ForeignTree,
    /// The peer is inside two workers' trees; neither role is safe to give.
    Ambiguous,
    /// The token is not the one of the session the peer's tree allows (a worker replaying the
    /// leader token, a stale or made-up token).
    WrongToken,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::ForeignUser => "peer runs as another user",
            Refusal::Reused => "peer process changed since connect",
            Refusal::ForeignTree => "peer is outside every session's process tree",
            Refusal::Ambiguous => "peer is inside two workers' trees",
            Refusal::WrongToken => "token does not match the peer's process tree",
        })
    }
}

/// Decides which sessions the peer's process tree allows (SEC-O5): same user; still the
/// process that connected; a peer inside a worker's tree gets only that worker, whatever token
/// it holds; otherwise the leader sessions whose tree holds it; otherwise nothing.
pub fn classify(
    peer: &Peer,
    euid: u32,
    bound: &[Bound],
    procs: &dyn ProcTable,
) -> Result<Tree, Refusal> {
    if peer.uid != euid {
        return Err(Refusal::ForeignUser);
    }
    if !peer.same_process(procs) {
        return Err(Refusal::Reused);
    }
    let holding = |kind: Kind| -> Vec<usize> {
        bound
            .iter()
            .filter(|b| b.kind == kind && in_tree(procs, peer.pid, b.root))
            .map(|b| b.key)
            .collect()
    };
    let workers = holding(Kind::Worker);
    let tree = match workers.as_slice() {
        [one] => Tree::Worker(*one),
        [] => {
            let leaders = holding(Kind::Leader);
            if leaders.is_empty() {
                return Err(Refusal::ForeignTree);
            }
            Tree::Leader(leaders)
        }
        _ => return Err(Refusal::Ambiguous),
    };
    // The walk read /proc again: the pid must still be the peer after it.
    if !peer.same_process(procs) {
        return Err(Refusal::Reused);
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// pid -> (ppid, start); changeable, for pid reuse.
    struct Fake(Mutex<HashMap<u32, ProcStat>>);

    impl Fake {
        fn new(rows: &[(u32, u32, u64)]) -> Fake {
            Fake(Mutex::new(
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
            ))
        }

        fn set(&self, pid: u32, ppid: u32, start: u64) {
            self.0.lock().unwrap().insert(pid, ProcStat { ppid, start });
        }
    }

    impl ProcTable for Fake {
        fn stat(&self, pid: u32) -> Option<ProcStat> {
            self.0.lock().unwrap().get(&pid).copied()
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

    const LEADER_KEY: usize = 0;
    const WORKER_KEY: usize = 1;
    const ME: u32 = 1000;

    fn bound() -> Vec<Bound> {
        vec![
            Bound {
                key: LEADER_KEY,
                kind: Kind::Leader,
                root: Root {
                    pid: 200,
                    start: 20,
                },
            },
            Bound {
                key: WORKER_KEY,
                kind: Kind::Worker,
                root: Root {
                    pid: 300,
                    start: 30,
                },
            },
        ]
    }

    fn peer(t: &Fake, pid: u32) -> Peer {
        Peer::pin(PeerCred { pid, uid: ME }, t).unwrap()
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
        let p = Peer::pin(PeerCred { pid: me, uid: ME }, &LiveProcs).unwrap();
        assert!(p.same_process(&LiveProcs));
    }

    #[test]
    fn the_tree_decides_the_role_before_any_token() {
        let t = table();
        let b = bound();
        for pid in [200, 201, 202] {
            assert_eq!(
                classify(&peer(&t, pid), ME, &b, &t),
                Ok(Tree::Leader(vec![LEADER_KEY]))
            );
        }
        // A worker's processes get only the worker session: the leader token it may have
        // read from the leader's config does not fit `Tree::Worker`.
        let w = classify(&peer(&t, 301), ME, &b, &t).unwrap();
        assert_eq!(w, Tree::Worker(WORKER_KEY));
        assert!(!w.allows(LEADER_KEY));
        // Unrelated processes and vr-ide's own chain above the roots get nothing.
        for pid in [401, 100, 1] {
            assert_eq!(
                classify(&peer(&t, pid), ME, &b, &t),
                Err(Refusal::ForeignTree)
            );
        }
    }

    #[test]
    fn a_worker_nested_in_the_leader_tree_is_still_only_a_worker() {
        let t = Fake::new(&[(1, 0, 1), (200, 1, 20), (210, 200, 25), (211, 210, 26)]);
        let b = vec![
            Bound {
                key: LEADER_KEY,
                kind: Kind::Leader,
                root: Root {
                    pid: 200,
                    start: 20,
                },
            },
            Bound {
                key: WORKER_KEY,
                kind: Kind::Worker,
                root: Root {
                    pid: 210,
                    start: 25,
                },
            },
        ];
        assert_eq!(
            classify(&peer(&t, 211), ME, &b, &t),
            Ok(Tree::Worker(WORKER_KEY))
        );
        let mut two = b.clone();
        two[0].kind = Kind::Worker;
        assert_eq!(
            classify(&peer(&t, 211), ME, &two, &t),
            Err(Refusal::Ambiguous)
        );
    }

    #[test]
    fn pid_reuse_after_connect_is_refused() {
        let t = table();
        let b = bound();
        // A worker process 301 connects and is pinned, then exits; a leader-tree process takes
        // pid 301 before the auth line arrives.
        let p = peer(&t, 301);
        t.set(301, 201, 99);
        assert_eq!(classify(&p, ME, &b, &t), Err(Refusal::Reused));
        // Gone entirely.
        let q = peer(&t, 202);
        t.0.lock().unwrap().remove(&202);
        assert_eq!(classify(&q, ME, &b, &t), Err(Refusal::Reused));
    }

    #[test]
    fn reused_root_pid_and_foreign_user_are_refused() {
        let t = table();
        let mut b = bound();
        b[0].root.start = 19;
        assert_eq!(
            classify(&peer(&t, 202), ME, &b, &t),
            Err(Refusal::ForeignTree)
        );
        let other = Peer {
            uid: ME + 1,
            ..peer(&t, 202)
        };
        assert_eq!(
            classify(&other, ME, &bound(), &t),
            Err(Refusal::ForeignUser)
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
