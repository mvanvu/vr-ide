//! File watch handlers (SEC-R12, SEC-R29, AC-R6).
//!
//! `Watch` opens the connection's one event stream; it ends only by Cancel or the connection.
//! `WatchSet` adds and removes [`WatchItem`]s on its own stream, in any order relative to `Watch`
//! (each request runs on its own thread). The watch set lives as long as the connection; events
//! that arrive while no `Watch` stream is open wait in the bounded queue.
//!
//! Every item is resolved beneath its root without following links. `Dir` watches one folder's
//! own entries; `Path` on a folder watches the folder tree, which the helper walks itself (no
//! directory link followed, new subfolders added as they appear) and registers folder by folder
//! with `Watcher::watch_dirs`. `Watcher::watch` on a folder is not used: notify's recursive mode
//! follows directory links, which would report paths outside the root. `Path` on a file (or a
//! name not created yet) uses `Watcher::watch`; a file link is accepted only when its target is
//! beneath the root. At most [`MAX_WATCHED`] folders and files are watched per connection.
//!
//! Events come debounced from vr-core's watcher (200 ms), are mapped to `(root, rel)` only for
//! paths an item covers, and go through a queue of at most [`QUEUE_MAX`] events. When it is full
//! the queued events are dropped and replaced by one `Rescan((root, ""))` per root involved, so a
//! flood costs bounded memory and the client one re-read.
//!
//! `WatchSet` applies every item it can; when some fail it answers the first error.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::Duration;

use vr_core::watch::{FsEvent, WatchError, Watcher};
use vr_proto::limits::Bounded;
use vr_proto::msg::{Event, FsWire, Request, Response, RootRel, RpcError, WatchItem, WatchMode};

use crate::dispatch::{Ctx, Stream, rpc_io};
use crate::search::{Found, beneath, canonical_root, link_error, root_dir};

/// Folders and files one connection may watch (SEC-R29).
pub const MAX_WATCHED: usize = 4096;
/// Events waiting for the `Watch` stream; more collapse into one `Rescan` per root (SEC-R29).
pub const QUEUE_MAX: usize = 4096;
/// Events sent per wake-up of the `Watch` stream.
const SEND_MAX: usize = 256;
/// How often the `Watch` stream looks at its cancel flag while no event comes.
const TICK: Duration = Duration::from_millis(250);

const LIMIT_MSG: &str = "watch limit reached; some folders are not watched";
/// Watcher failures are reported with a fixed text: notify's message can name paths.
const WATCHER_MSG: &str = "file watcher error; changes may be missed";

/// Per-connection state of this module.
#[derive(Default)]
pub struct State {
    hub: Mutex<Option<Arc<Hub>>>,
    streaming: AtomicBool,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("watch::State")
            .field("streaming", &self.streaming.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl State {
    fn hub(&self) -> Arc<Hub> {
        let mut slot = lock(&self.hub);
        Arc::clone(slot.get_or_insert_with(Hub::new))
    }
}

/// Answers the requests `dispatch` routes here.
pub fn handle(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    match req {
        Request::Watch => stream_events(ctx, stream),
        Request::WatchSet { add, remove } => {
            let res = watch_set(ctx, add, &remove).map(|()| Response::Ok);
            stream.finish(res);
        }
        _ => stream.finish(Err(RpcError::BadRequest("not a watch request".into()))),
    }
}

fn stream_events(ctx: &Ctx, stream: Stream) {
    let state = &ctx.watch;
    if state.streaming.swap(true, Ordering::AcqRel) {
        stream.finish(Err(RpcError::Busy("a watch stream is already open".into())));
        return;
    }
    let hub = state.hub();
    'run: while !stream.is_cancelled() && ctx.connected() {
        for e in hub.wait(TICK) {
            if stream.event(Event::Fs(e)).is_err() {
                break 'run;
            }
        }
    }
    state.streaming.store(false, Ordering::Release);
    stream.finish(Err(RpcError::Cancelled));
}

fn watch_set(ctx: &Ctx, add: Vec<WatchItem>, remove: &[WatchItem]) -> Result<(), RpcError> {
    let hub = ctx.watch.hub();
    hub.remove(remove);
    let mut first: Option<RpcError> = None;
    let mut resolved = Vec::with_capacity(add.len());
    for item in add {
        match root_dir(ctx, item.root).and_then(|d| canonical_root(&d)) {
            Ok(dir) => resolved.push((dir, item)),
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    if let Err(e) = hub.add(resolved) {
        first.get_or_insert(e);
    }
    first.map_or(Ok(()), Err)
}

/// The watch set of one connection: items, the watcher and the event queue.
pub struct Hub {
    this: Weak<Hub>,
    inner: Mutex<Inner>,
    queue: Mutex<EventQueue>,
    ready: Condvar,
}

#[derive(Default)]
struct Inner {
    watcher: Option<Watcher>,
    items: HashMap<Key, Item>,
    /// Watched folder → number of items using it.
    dirs: HashMap<PathBuf, usize>,
    /// Watched file → number of items using it.
    files: HashMap<PathBuf, usize>,
}

/// `(root, rel, recursive-or-file)`: `WatchMode` has no `Hash`.
type Key = (u32, Vec<u8>, bool);

struct Item {
    root: u32,
    root_dir: PathBuf,
    what: What,
}

enum What {
    File(PathBuf),
    Dir(PathBuf),
    /// Every folder of a tree, as walked (links not followed).
    Tree(HashSet<PathBuf>),
}

impl What {
    fn covers(&self, p: &Path) -> bool {
        match self {
            What::File(f) => p == f,
            What::Dir(d) => p == d || p.parent() == Some(d.as_path()),
            What::Tree(set) => set.contains(p) || p.parent().is_some_and(|d| set.contains(d)),
        }
    }
}

fn key(item: &WatchItem) -> Key {
    (item.root, item.rel.clone(), item.mode == WatchMode::Path)
}

impl Hub {
    pub fn new() -> Arc<Hub> {
        Arc::new_cyclic(|this| Hub {
            this: this.clone(),
            inner: Mutex::new(Inner::default()),
            queue: Mutex::new(EventQueue::new(QUEUE_MAX)),
            ready: Condvar::new(),
        })
    }

    /// Folders and files watched now.
    pub fn watched(&self) -> usize {
        let inner = lock(&self.inner);
        inner.dirs.len() + inner.files.len()
    }

    /// Adds items whose root directory (canonical) is given with each. An item already present
    /// is left as it is. Every item that can be added is; the first failure is answered.
    pub fn add(&self, items: Vec<(PathBuf, WatchItem)>) -> Result<(), RpcError> {
        let mut first = None;
        let mut inner = lock(&self.inner);
        for (root_dir, item) in items {
            if let Err(e) = self.add_one(&mut inner, root_dir, &item) {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    fn add_one(
        &self,
        inner: &mut Inner,
        root_dir: PathBuf,
        item: &WatchItem,
    ) -> Result<(), RpcError> {
        let k = key(item);
        if inner.items.contains_key(&k) {
            return Ok(());
        }
        let found = beneath(&root_dir, &item.rel)?;
        let what = match (item.mode, found) {
            (WatchMode::Dir, Found::Dir(d)) => What::Dir(d),
            (WatchMode::Dir, Found::File(_)) => return Err(RpcError::NotDir),
            (WatchMode::Dir, Found::Missing(_)) => return Err(RpcError::NotFound),
            (WatchMode::Path, Found::Dir(d)) => {
                let room = MAX_WATCHED.saturating_sub(inner.dirs.len() + inner.files.len());
                What::Tree(walk_tree(&d, &inner.dirs, room).ok_or_else(limit_error)?)
            }
            (WatchMode::Path, Found::File(f) | Found::Missing(f)) => What::File(f),
            (WatchMode::Path, Found::Link(f, None)) => What::File(f),
            (WatchMode::Path, Found::Link(f, Some(t)))
                if t.starts_with(&root_dir) && !t.is_dir() =>
            {
                What::File(f)
            }
            (_, Found::Link(_, target)) => return Err(link_error(&root_dir, target)),
        };
        self.ensure_watcher(inner)?;
        match &what {
            What::File(f) => {
                if !inner.files.contains_key(f) {
                    if inner.dirs.len() + inner.files.len() >= MAX_WATCHED {
                        return Err(limit_error());
                    }
                    watcher(inner)?.watch(f).map_err(|e| watch_error(&e))?;
                }
                *inner.files.entry(f.clone()).or_default() += 1;
            }
            What::Dir(d) => {
                let dirs = std::slice::from_ref(d);
                self.watch_new_dirs(inner, dirs)?;
            }
            What::Tree(set) => {
                let dirs: Vec<PathBuf> = set.iter().cloned().collect();
                self.watch_new_dirs(inner, &dirs)?;
            }
        }
        inner.items.insert(
            k,
            Item {
                root: item.root,
                root_dir,
                what,
            },
        );
        Ok(())
    }

    /// Registers the folders not watched yet (all or none) and counts one more user of each.
    fn watch_new_dirs(&self, inner: &mut Inner, dirs: &[PathBuf]) -> Result<(), RpcError> {
        let new: Vec<PathBuf> = dirs
            .iter()
            .filter(|d| !inner.dirs.contains_key(*d))
            .cloned()
            .collect();
        if inner.dirs.len() + inner.files.len() + new.len() > MAX_WATCHED {
            return Err(limit_error());
        }
        let w = watcher(inner)?;
        let failed = w.watch_dirs(&new);
        if let Some((_, e)) = failed.first() {
            let err = watch_error(e);
            w.unwatch_dirs(&new);
            return Err(err);
        }
        for d in dirs {
            *inner.dirs.entry(d.clone()).or_default() += 1;
        }
        Ok(())
    }

    fn ensure_watcher(&self, inner: &mut Inner) -> Result<(), RpcError> {
        if inner.watcher.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel::<FsEvent>();
        let w = Watcher::new(tx).map_err(|e| watch_error(&e))?;
        // The thread holds the hub weakly: dropping the hub drops the watcher, whose sender
        // then closes the channel and ends the thread.
        let weak = self.this.clone();
        thread::Builder::new()
            .name("vr-watch".into())
            .spawn(move || {
                for ev in rx {
                    match weak.upgrade() {
                        Some(hub) => hub.push_fs_event(ev),
                        None => break,
                    }
                }
            })
            .map_err(|e| rpc_io(&e))?;
        inner.watcher = Some(w);
        Ok(())
    }

    /// Removes items (missing ones are ignored) and the watches no other item uses.
    pub fn remove(&self, items: &[WatchItem]) {
        let mut inner = lock(&self.inner);
        for item in items {
            let Some(old) = inner.items.remove(&key(item)) else {
                continue;
            };
            match old.what {
                What::File(f) => {
                    if release(&mut inner.files, &f)
                        && let Some(w) = inner.watcher.as_mut()
                    {
                        w.unwatch(&f);
                    }
                }
                What::Dir(d) => release_dirs(&mut inner, &[d]),
                What::Tree(set) => {
                    let dirs: Vec<PathBuf> = set.into_iter().collect();
                    release_dirs(&mut inner, &dirs);
                }
            }
        }
    }

    /// Entry of the watcher thread: maps one vr-core event to wire events and queues them.
    /// Public so tests can feed synthetic floods.
    pub fn push_fs_event(&self, ev: FsEvent) {
        let out = {
            let mut inner = lock(&self.inner);
            self.grow_and_shrink(&mut inner, &ev);
            translate(&inner, &ev)
        };
        if out.is_empty() {
            return;
        }
        let mut q = lock(&self.queue);
        for e in out {
            q.push(e);
        }
        drop(q);
        self.ready.notify_all();
    }

    /// Keeps tree items in step with the disk: a new folder in a watched tree is walked and
    /// watched (within the cap); a removed one is forgotten.
    fn grow_and_shrink(&self, inner: &mut Inner, ev: &FsEvent) {
        let (gone, new) = match ev {
            FsEvent::Created(p) => (None, Some(p)),
            FsEvent::Removed(p) => (Some(p), None),
            FsEvent::Renamed(a, b) => (Some(a), Some(b)),
            _ => (None, None),
        };
        if let Some(p) = gone {
            let mut released = Vec::new();
            for item in inner.items.values_mut() {
                if let What::Tree(set) = &mut item.what {
                    set.retain(|d| {
                        let hit = d.starts_with(p);
                        if hit {
                            released.push(d.clone());
                        }
                        !hit
                    });
                }
            }
            release_dirs(inner, &released);
        }
        let Some(p) = new else { return };
        // `symlink_metadata`: a link to a folder is an entry, never a folder to watch.
        if !fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
            return;
        }
        let owners: Vec<Key> = inner
            .items
            .iter()
            .filter(|(_, it)| matches!(&it.what, What::Tree(set) if p.parent().is_some_and(|d| set.contains(d))))
            .map(|(k, _)| k.clone())
            .collect();
        for k in owners {
            let room = MAX_WATCHED.saturating_sub(inner.dirs.len() + inner.files.len());
            let added = walk_tree(p, &inner.dirs, room).and_then(|dirs| {
                let dirs: Vec<PathBuf> = dirs.into_iter().collect();
                self.watch_new_dirs(inner, &dirs).ok().map(|()| dirs)
            });
            match added {
                Some(dirs) => {
                    if let Some(What::Tree(set)) = inner.items.get_mut(&k).map(|i| &mut i.what) {
                        set.extend(dirs);
                    }
                }
                None => {
                    lock(&self.queue).push(FsWire::Error(LIMIT_MSG.into()));
                }
            }
        }
    }

    /// Waits up to `timeout` for events and takes at most a batch of them.
    pub fn wait(&self, timeout: Duration) -> Vec<FsWire> {
        let mut q = lock(&self.queue);
        if q.is_empty() {
            q = match self.ready.wait_timeout(q, timeout) {
                Ok((g, _)) => g,
                Err(p) => p.into_inner().0,
            };
        }
        q.take(SEND_MAX)
    }
}

fn watcher(inner: &mut Inner) -> Result<&mut Watcher, RpcError> {
    inner.watcher.as_mut().ok_or_else(|| RpcError::Io {
        kind: 0,
        msg: "no watcher".into(),
    })
}

/// One user fewer of `p`; true when none is left (the entry is removed).
fn release(map: &mut HashMap<PathBuf, usize>, p: &Path) -> bool {
    match map.get_mut(p) {
        Some(n) if *n > 1 => {
            *n -= 1;
            false
        }
        Some(_) => {
            map.remove(p);
            true
        }
        None => false,
    }
}

fn release_dirs(inner: &mut Inner, dirs: &[PathBuf]) {
    let unused: Vec<PathBuf> = dirs
        .iter()
        .filter(|d| release(&mut inner.dirs, d))
        .cloned()
        .collect();
    if !unused.is_empty()
        && let Some(w) = inner.watcher.as_mut()
    {
        w.unwatch_dirs(&unused);
    }
}

/// The folders of the tree at `top` (itself included), walked without following links. `None`
/// when the folders not watched yet would be more than `room`. Unreadable folders are skipped.
fn walk_tree(
    top: &Path,
    watched: &HashMap<PathBuf, usize>,
    room: usize,
) -> Option<HashSet<PathBuf>> {
    let mut found = HashSet::new();
    let mut new = 0usize;
    let mut todo = vec![top.to_path_buf()];
    while let Some(dir) = todo.pop() {
        if !watched.contains_key(&dir) {
            new += 1;
            if new > room {
                return None;
            }
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                // `DirEntry::file_type` does not follow links.
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    todo.push(entry.path());
                }
            }
        }
        found.insert(dir);
    }
    Some(found)
}

fn limit_error() -> RpcError {
    RpcError::Busy(format!("watch limit: {MAX_WATCHED} folders and files"))
}

fn watch_error(e: &WatchError) -> RpcError {
    match e {
        WatchError::Path(_, io) => rpc_io(io),
        WatchError::Notify(_) => RpcError::Io {
            kind: 0,
            msg: WATCHER_MSG.into(),
        },
    }
}

/// The `(root, rel)` places of `p` for every item that covers it.
fn places(inner: &Inner, p: &Path) -> Vec<RootRel> {
    let mut out: Vec<RootRel> = Vec::new();
    for item in inner.items.values() {
        if !item.what.covers(p) {
            continue;
        }
        let Ok(rel) = p.strip_prefix(&item.root_dir) else {
            continue;
        };
        let place = (item.root, rel.as_os_str().as_bytes().to_vec());
        if !out.contains(&place) {
            out.push(place);
        }
    }
    out
}

fn translate(inner: &Inner, ev: &FsEvent) -> Vec<FsWire> {
    let simple = |p: &Path, f: fn(RootRel) -> FsWire| places(inner, p).into_iter().map(f).collect();
    let out: Vec<FsWire> = match ev {
        FsEvent::Modified(p) => simple(p, FsWire::Modified),
        FsEvent::Created(p) => simple(p, FsWire::Created),
        FsEvent::Removed(p) => simple(p, FsWire::Removed),
        FsEvent::Rescan(p) => simple(p, FsWire::Rescan),
        FsEvent::Renamed(a, b) => {
            let (from, mut to) = (places(inner, a), places(inner, b));
            let mut out = Vec::new();
            for f in from {
                match to.iter().position(|t| t.0 == f.0) {
                    Some(i) => out.push(FsWire::Renamed(f, to.remove(i))),
                    None => out.push(FsWire::Removed(f)),
                }
            }
            out.extend(to.into_iter().map(FsWire::Created));
            out
        }
        FsEvent::Error(_) => vec![FsWire::Error(WATCHER_MSG.into())],
    };
    out.into_iter().filter(|e| e.check().is_ok()).collect()
}

/// Bounded queue of wire events. Full → everything queued (and everything pushed until the next
/// [`EventQueue::take`]) collapses into one `Rescan((root, ""))` per root involved.
#[derive(Debug)]
pub struct EventQueue {
    items: VecDeque<FsWire>,
    cap: usize,
    overflowed: bool,
    rescan: BTreeSet<u32>,
}

impl EventQueue {
    pub fn new(cap: usize) -> EventQueue {
        EventQueue {
            items: VecDeque::new(),
            cap,
            overflowed: false,
            rescan: BTreeSet::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && !self.overflowed
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn push(&mut self, e: FsWire) {
        if !self.overflowed && self.items.len() < self.cap {
            self.items.push_back(e);
            return;
        }
        if !self.overflowed {
            self.overflowed = true;
            let queued: Vec<FsWire> = self.items.drain(..).collect();
            for q in &queued {
                self.note_root(q);
            }
        }
        self.note_root(&e);
    }

    fn note_root(&mut self, e: &FsWire) {
        match e {
            FsWire::Modified((r, _))
            | FsWire::Created((r, _))
            | FsWire::Removed((r, _))
            | FsWire::Rescan((r, _)) => {
                self.rescan.insert(*r);
            }
            FsWire::Renamed((a, _), (b, _)) => {
                self.rescan.insert(*a);
                self.rescan.insert(*b);
            }
            // The rescan makes the client re-read, which covers what an error may have missed.
            FsWire::Error(_) => {}
        }
    }

    /// At most `max` events, oldest first; after an overflow, the rescans.
    pub fn take(&mut self, max: usize) -> Vec<FsWire> {
        if self.overflowed {
            self.overflowed = false;
            return std::mem::take(&mut self.rescan)
                .into_iter()
                .map(|r| FsWire::Rescan((r, Vec::new())))
                .collect();
        }
        let n = self.items.len().min(max);
        self.items.drain(..n).collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_queue_overflow_collapses_to_one_rescan_per_root() {
        let mut q = EventQueue::new(4);
        for i in 0..10u32 {
            q.push(FsWire::Modified((i % 2, b"a".to_vec())));
        }
        q.push(FsWire::Error("x".into()));
        assert_eq!(
            q.take(100),
            vec![
                FsWire::Rescan((0, Vec::new())),
                FsWire::Rescan((1, Vec::new()))
            ]
        );
        assert!(q.is_empty());
        q.push(FsWire::Created((0, b"b".to_vec())));
        assert_eq!(q.take(100), vec![FsWire::Created((0, b"b".to_vec()))]);
    }

    #[test]
    fn watch_tree_coverage_is_the_folders_and_their_entries() {
        let set: HashSet<PathBuf> = [PathBuf::from("/r"), PathBuf::from("/r/a")].into();
        let t = What::Tree(set);
        assert!(t.covers(Path::new("/r/a/x")));
        assert!(t.covers(Path::new("/r/a")));
        assert!(!t.covers(Path::new("/r/b/x")));
        let d = What::Dir(PathBuf::from("/r"));
        assert!(d.covers(Path::new("/r/a")));
        assert!(!d.covers(Path::new("/r/a/x")));
    }
}
