//! Background git queries for one repo: versioned requests, coalescing and a result cache.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};

use crate::blame::Blame;
use crate::diff::LineChange;
use crate::exec::PathProbe;
use crate::repo::{AheadBehind, Head, Repo};
use crate::status::Status;
use crate::{GitError, Result};

/// A query for the worker. Buffer texts are shared, not copied, between the editor and the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Head,
    AheadBehind,
    /// Per-file status ([`Repo::status_in`]) of `folders` (absolute, or relative to the work
    /// tree); empty = the folder discovery started from for a parent repo, else the whole work
    /// tree. Runs on its own lane, uncached: a slow status never holds back the other reads.
    Status {
        folders: Vec<PathBuf>,
    },
    /// Inline blame of the cursor line (automatic read: short timeout).
    InlineBlame {
        path: PathBuf,
        text: Arc<str>,
    },
    LineChanges {
        path: PathBuf,
        text: Arc<str>,
    },
    /// Blame of the whole file for the blame column (a read the user asked for: user timeout).
    FileBlame {
        path: PathBuf,
        text: Arc<str>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Head(Head),
    AheadBehind(Option<AheadBehind>),
    Blame(Option<Blame>),
    LineChanges(Option<Vec<LineChange>>),
    Status(Status),
}

/// The answer to request `id`. A request replaced by a newer one of the same kind and path
/// before it ran is answered with [`GitError::Superseded`].
#[derive(Debug, Clone)]
pub struct Response {
    pub id: u64,
    pub request: Request,
    pub result: Result<Arc<Reply>>,
}

/// Coalescing key: kind and target, never the buffer text (the newest text wins).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: u8,
    path: Option<PathBuf>,
}

/// Kinds below this are repo-wide: a change of any file drops them, while per-file replies of
/// other files stay cached.
const REPO_WIDE_KINDS: u8 = 3;

impl Request {
    fn key(&self) -> Key {
        let k = |kind, path: Option<&PathBuf>| Key {
            kind,
            path: path.cloned(),
        };
        match self {
            Request::Head => k(0, None),
            Request::AheadBehind => k(1, None),
            Request::Status { .. } => k(2, None),
            Request::InlineBlame { path, .. } => k(3, Some(path)),
            Request::LineChanges { path, .. } => k(4, Some(path)),
            Request::FileBlame { path, .. } => k(5, Some(path)),
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Request::InlineBlame { text, .. }
            | Request::LineChanges { text, .. }
            | Request::FileBlame { text, .. } => Some(text),
            _ => None,
        }
    }

    /// What a lane compares to decide whether a newer request kills the running one.
    fn lane_target(&self) -> Vec<PathBuf> {
        match self {
            Request::Status { folders } => folders.clone(),
            other => other.path().map(Path::to_path_buf).into_iter().collect(),
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Request::InlineBlame { path, .. }
            | Request::LineChanges { path, .. }
            | Request::FileBlame { path, .. } => Some(path.as_path()),
            _ => None,
        }
    }
}

enum Msg {
    Req(u64, Request),
    Invalidate(Option<PathBuf>),
}

/// Runs the queries of one repo on its own thread, whole-file blames on a second one and status
/// on a third (the lanes), so a blame or a status that takes many seconds never holds back the
/// automatic reads; no method blocks.
pub struct GitWorker {
    tx: Sender<Msg>,
    lane: Arc<Lane>,
    status_lane: Arc<Lane>,
    rx: Receiver<Response>,
    next_id: std::cell::Cell<u64>,
    workdir: PathBuf,
    /// Shares the runner with the worker thread's repo, for [`GitWorker::shutdown`].
    repo: Repo,
}

impl GitWorker {
    /// Start the worker thread; `notify` runs (on the worker thread) after each response is queued.
    pub fn start(repo: Repo, notify: impl Fn() + Send + 'static) -> GitWorker {
        let (tx, req_rx) = mpsc::channel();
        let (resp_tx, rx) = mpsc::channel();
        let workdir = repo.workdir().to_path_buf();
        let handle = repo.clone();
        let out = Arc::new(Out {
            tx: resp_tx,
            notify: Mutex::new(Box::new(notify)),
        });
        let lane = Arc::new(Lane::default());
        let (lane_repo, lane_out, lane_in) = (repo.clone(), out.clone(), lane.clone());
        let status_lane = Arc::new(Lane::default());
        let (st_repo, st_out, st_in) = (repo.clone(), out.clone(), status_lane.clone());
        std::thread::Builder::new()
            .name("vr-git".into())
            .spawn(move || run(repo, req_rx, out))
            .expect("spawn git worker");
        std::thread::Builder::new()
            .name("vr-git-blame".into())
            .spawn(move || run_lane(lane_repo, lane_in, lane_out))
            .expect("spawn git blame lane");
        std::thread::Builder::new()
            .name("vr-git-status".into())
            .spawn(move || run_lane(st_repo, st_in, st_out))
            .expect("spawn git status lane");
        GitWorker {
            tx,
            lane,
            status_lane,
            rx,
            next_id: std::cell::Cell::new(0),
            workdir,
            repo: handle,
        }
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Queue a query; returns its id (increasing), which the matching [`Response`] carries.
    pub fn request(&self, req: Request) -> u64 {
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        if matches!(req, Request::FileBlame { .. }) {
            // One file blame waiting and one running per repo, never more.
            self.lane.submit(id, req);
        } else if matches!(req, Request::Status { .. }) {
            self.status_lane.submit(id, req);
        } else {
            let _ = self.tx.send(Msg::Req(id, req));
        }
        id
    }

    /// Drop every cached result (HEAD, index or many files changed).
    pub fn invalidate(&self) {
        let _ = self.tx.send(Msg::Invalidate(None));
    }

    /// Drop cached results of one file.
    pub fn invalidate_path(&self, path: &Path) {
        let _ = self.tx.send(Msg::Invalidate(Some(path.to_path_buf())));
    }

    /// Drop file blame `id` if it waits, kill its git if it runs (answered
    /// [`GitError::Superseded`]); nothing when it already ended.
    pub fn cancel_file_blame(&self, id: u64) {
        self.lane.cancel(id);
    }

    pub fn try_recv(&self) -> Option<Response> {
        self.rx.try_recv().ok()
    }
}

impl GitWorker {
    /// Kill the running git (with its children) and refuse further queries of this repo
    /// ([`Repo::shutdown`]); queued requests are answered with [`GitError::ShutDown`].
    pub fn shutdown(&self) {
        self.repo.shutdown();
    }
}

impl Drop for GitWorker {
    fn drop(&mut self) {
        self.lane.close();
        self.status_lane.close();
        self.shutdown();
    }
}

/// What a cached result depended on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    repo: Vec<Option<PathProbe>>,
    file: Option<PathProbe>,
    text: u64,
}

const CACHE_MAX: usize = 256;

struct Cache {
    map: HashMap<Key, (Option<Stamp>, Arc<Reply>)>,
}

/// The stamp of `req`: the file it names and the files whose change means HEAD, the index or
/// refs moved, probed through the repo's exec (one call, plus one for the branch's ref files).
fn stamp_of(repo: &Repo, req: &Request) -> Option<Stamp> {
    let file = req.path().map(|p| {
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            repo.workdir().join(p)
        }
    });
    let (g, c) = (repo.git_dir(), repo.common_dir());
    let mut paths: Vec<PathBuf> = vec![
        g.join("HEAD"),
        g.join("index"),
        g.join("logs/HEAD"),
        c.join("packed-refs"),
        c.join("FETCH_HEAD"),
    ];
    paths.extend(file);
    let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let mut probes = repo.probe(&refs);
    let file = if paths.len() > REPO_FILES {
        probes.pop().flatten()
    } else {
        None
    };
    let head = probes[0].as_ref().and_then(|p| p.head.clone());
    if let Some(r) = head.as_deref().and_then(|h| h.trim().strip_prefix("ref: ")) {
        let r = Path::new(r);
        // A ref name never leaves the refs: a hostile HEAD cannot make the stamp probe elsewhere.
        if r.components().all(|c| matches!(c, Component::Normal(_))) {
            let (a, b) = (c.join(r), c.join("logs").join(r));
            probes.extend(repo.probe(&[&a, &b]));
        }
    }
    let text = req.text().map_or(0, |t| {
        let mut h = DefaultHasher::new();
        t.hash(&mut h);
        h.finish()
    });
    Some(Stamp {
        repo: probes,
        file,
        text,
    })
}

/// HEAD, index, logs/HEAD, packed-refs, FETCH_HEAD.
const REPO_FILES: usize = 5;

fn execute(repo: &Repo, req: &Request) -> Result<Reply> {
    Ok(match req {
        Request::Head => Reply::Head(repo.head()?),
        Request::AheadBehind => Reply::AheadBehind(repo.ahead_behind()?),
        Request::Status { folders } => Reply::Status(repo.status_in(folders)?),
        Request::InlineBlame { path, text } => Reply::Blame(repo.inline_blame(path, text)?),
        Request::LineChanges { path, text } => Reply::LineChanges(repo.line_changes(path, text)?),
        Request::FileBlame { path, text } => Reply::Blame(repo.file_blame(path, text)?),
    })
}

/// Where both threads of a worker put their answers.
struct Out {
    tx: Sender<Response>,
    notify: Mutex<Box<dyn Fn() + Send>>,
}

impl Out {
    /// False once the worker's owner is gone.
    fn send(&self, r: Response) -> bool {
        let ok = self.tx.send(r).is_ok();
        (self.notify.lock().unwrap())();
        ok
    }
}

/// A lane (file blames, status): at most one request waiting and one running. A newer request
/// replaces the waiting one; for another target (file, status folders) it also kills the
/// running one, so switching tabs or roots never stacks reads up. A newer request for the
/// running target waits for it: killing it would let a busy work tree (asking again faster than
/// the read takes) keep the answer from ever arriving.
#[derive(Default)]
struct LaneState {
    queued: Option<(u64, Request)>,
    /// Id, target and cancel flag of the request that runs.
    running: Option<(u64, Vec<PathBuf>, Arc<AtomicBool>)>,
    /// Requests replaced or cancelled before they ran, still to be answered.
    dropped: Vec<(u64, Request)>,
    closed: bool,
}

#[derive(Default)]
struct Lane {
    state: Mutex<LaneState>,
    wake: Condvar,
}

impl Lane {
    fn submit(&self, id: u64, req: Request) {
        let mut s = self.state.lock().unwrap();
        if let Some((_, running, cancel)) = &s.running
            && req.lane_target() != *running
        {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(old) = s.queued.replace((id, req)) {
            s.dropped.push(old);
        }
        self.wake.notify_one();
    }

    fn cancel(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        if let Some(old) = s.queued.take_if(|(q, _)| *q == id) {
            s.dropped.push(old);
        }
        if let Some((r, _, cancel)) = &s.running
            && *r == id
        {
            cancel.store(true, Ordering::SeqCst);
        }
        self.wake.notify_one();
    }

    fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        if let Some((_, _, cancel)) = &s.running {
            cancel.store(true, Ordering::SeqCst);
        }
        self.wake.notify_one();
    }
}

/// The requests of one lane, one at a time, uncached: the blame column asks once per saved state
/// of a file, and status once per settled change of the work tree.
fn run_lane(repo: Repo, lane: Arc<Lane>, out: Arc<Out>) {
    loop {
        let (dropped, next, closed) = {
            let mut s = lane.state.lock().unwrap();
            while s.queued.is_none() && s.dropped.is_empty() && !s.closed {
                s = lane.wake.wait(s).unwrap();
            }
            let next = s.queued.take().map(|(id, req)| {
                let cancel = Arc::new(AtomicBool::new(false));
                s.running = Some((id, req.lane_target(), cancel.clone()));
                (id, req, cancel)
            });
            (std::mem::take(&mut s.dropped), next, s.closed)
        };
        for (id, request) in dropped {
            let result = Err(GitError::Superseded);
            if !out.send(Response {
                id,
                request,
                result,
            }) {
                return;
            }
        }
        let Some((id, request, cancel)) = next else {
            if closed {
                return;
            }
            continue;
        };
        let result = if closed {
            Err(GitError::ShutDown)
        } else {
            match &request {
                Request::FileBlame { path, text } => repo
                    .file_blame_cancellable(path, text, cancel)
                    .map(|b| Arc::new(Reply::Blame(b))),
                Request::Status { folders } => repo
                    .status_in_cancellable(folders, cancel)
                    .map(|s| Arc::new(Reply::Status(s))),
                other => execute(&repo, other).map(Arc::new),
            }
        };
        lane.state.lock().unwrap().running = None;
        if !out.send(Response {
            id,
            request,
            result,
        }) || closed
        {
            return;
        }
    }
}

fn run(repo: Repo, rx: Receiver<Msg>, out: Arc<Out>) {
    let mut cache = Cache {
        map: HashMap::new(),
    };
    let send = |r: Response| -> bool { out.send(r) };
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        loop {
            match rx.try_recv() {
                Ok(m) => batch.push(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let mut reqs: Vec<(u64, Request)> = Vec::new();
        for m in batch {
            match m {
                Msg::Invalidate(None) => cache.map.clear(),
                Msg::Invalidate(Some(p)) => cache
                    .map
                    .retain(|k, _| k.path.as_deref() != Some(&p) && k.kind >= REPO_WIDE_KINDS),
                Msg::Req(id, r) => reqs.push((id, r)),
            }
        }
        // Keep only the newest request per key; older ones are answered as superseded.
        let mut newest: HashMap<Key, u64> = HashMap::new();
        for (id, r) in &reqs {
            newest.insert(r.key(), *id);
        }
        for (id, req) in reqs {
            let key = req.key();
            if newest.get(&key) != Some(&id) {
                if !send(Response {
                    id,
                    request: req,
                    result: Err(GitError::Superseded),
                }) {
                    return;
                }
                continue;
            }
            let stamp = stamp_of(&repo, &req);
            let cached = cache
                .map
                .get(&key)
                .filter(|(s, _)| *s == stamp)
                .map(|(_, r)| r.clone());
            let result = match cached {
                Some(r) => Ok(r),
                None => {
                    let r = execute(&repo, &req).map(Arc::new);
                    if let Ok(reply) = &r {
                        if cache.map.len() >= CACHE_MAX {
                            cache.map.clear();
                        }
                        cache.map.insert(key, (stamp, reply.clone()));
                    }
                    r
                }
            };
            if !send(Response {
                id,
                request: req,
                result,
            }) {
                return;
            }
        }
    }
}
