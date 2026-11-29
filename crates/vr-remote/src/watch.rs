//! Watches of a remote window: [`WatchSet`]s over the helper's one `Watch` stream.
//!
//! The helper keeps one watch set per connection and one `Watch` stream, so every
//! [`WatchSet`] of a [`RemoteFs`](crate::fs::RemoteFs) shares a [`Hub`]: a path watched by two
//! sets is sent once (counted), and each event goes to the sets whose paths cover it.
//!
//! - Own saves are not reported back: a save marks its path while it runs and records the stamp
//!   the helper answered; a `Modified`/`Created` of that path is dropped while the file still has
//!   that stamp. The first other stamp drops the record (a later revert is someone else's change).
//! - The helper is untrusted (SEC-R7, SEC-R29): events naming an unknown root or a `rel` that is
//!   not plain are dropped, save temp names are never reported, error text is sanitized, and at
//!   most [`EVENTS_PER_WINDOW`] events per [`WINDOW`] are passed on; past that each root gets one
//!   `Rescan` for the rest of the window instead of a flood.
//! - A watch stream that ends (the helper ended it, or the client cancelled it on overflow) gives
//!   each root one `Rescan` and is opened again with a growing pause; the own-save check runs on
//!   a worker so the stream keeps being drained while a save waits for its answer.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use vr_core::{FsEvent, OwnWrites, WatchError};
use vr_fs::place::WatchSet;
use vr_proto::limits::WATCH_ITEMS_MAX;
use vr_proto::msg::{Event, FileStat, FsWire, Request, Stamp, WatchItem, WatchMode};

use crate::error::{RemoteError, server_text};
use crate::fs::{Live, Shared, io_of, lock};
use crate::session::{Canceller, Item, Stream};

/// Events passed on per [`WINDOW`] before the rest of the window becomes one `Rescan` per root.
pub const EVENTS_PER_WINDOW: usize = 4096;
pub const WINDOW: Duration = Duration::from_secs(1);
/// How long an event about a path being saved waits for that save's answer.
pub const OWN_WAIT: Duration = Duration::from_secs(2);
/// First pause before the watch stream is opened again after it ended.
const REOPEN_FIRST: Duration = Duration::from_millis(50);
/// Longest pause between two tries to open the watch stream again.
pub const REOPEN_MAX: Duration = Duration::from_secs(2);
/// A stream that stayed open this long starts a new outage when it ends; one that ended sooner,
/// even after an event, keeps the growing pause and the one `Rescan` already sent.
const STREAM_SETTLED: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Mode {
    Path,
    Dir,
}

impl Mode {
    fn wire(self) -> WatchMode {
        match self {
            Mode::Path => WatchMode::Path,
            Mode::Dir => WatchMode::Dir,
        }
    }
}

type ItemKey = (PathBuf, Mode);

struct SetEntry {
    tx: Sender<FsEvent>,
    items: HashMap<ItemKey, usize>,
}

#[derive(Default)]
struct HubState {
    /// Generation of the live watch stream; `None` when there is none.
    live: Option<u64>,
    generation: u64,
    canceller: Option<Canceller>,
    counts: HashMap<ItemKey, usize>,
    sets: HashMap<u64, SetEntry>,
    next_set: u64,
}

/// The watch stream and every set's paths.
#[derive(Default)]
pub(crate) struct Hub {
    st: Mutex<HubState>,
}

impl Hub {
    /// Sends `ev` to every set (a listing that arrived late).
    pub(crate) fn broadcast(&self, ev: FsEvent) {
        for s in lock(&self.st).sets.values() {
            let _ = s.tx.send(ev.clone());
        }
    }

    fn dispatch(&self, ev: FsEvent) {
        for s in lock(&self.st).sets.values() {
            if s.items.keys().any(|k| covers(k, &ev)) {
                let _ = s.tx.send(ev.clone());
            }
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        if let Some(c) = lock(&self.st).canceller.take() {
            c.cancel();
        }
    }
}

/// Whether the item `k` covers the path of `ev`.
fn covers(k: &ItemKey, ev: &FsEvent) -> bool {
    let (base, mode) = (k.0.as_path(), k.1);
    let hit = |p: &Path| match mode {
        Mode::Path => p.starts_with(base),
        Mode::Dir => p == base || p.parent() == Some(base),
    };
    match ev {
        FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) => hit(p),
        FsEvent::Renamed(a, b) => hit(a) || hit(b),
        FsEvent::Rescan(r) => base.starts_with(r) || r.starts_with(base),
        FsEvent::Error(_) => true,
    }
}

// --- own saves ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Own {
    Saving(u32),
    Saved(Stamp),
}

/// Saves of this place, so the watch does not report them back.
#[derive(Default)]
pub(crate) struct OwnSaves {
    map: Mutex<HashMap<PathBuf, Own>>,
    cv: Condvar,
}

impl OwnSaves {
    /// A save of `p` starts.
    pub(crate) fn begin(&self, p: &Path) {
        let mut m = lock(&self.map);
        let n = match m.get(p) {
            Some(Own::Saving(n)) => n.saturating_add(1),
            _ => 1,
        };
        m.insert(p.to_path_buf(), Own::Saving(n));
    }

    /// The save of `p` ended; `stamp` is the helper's stamp of the new file when it succeeded.
    pub(crate) fn finish(&self, p: &Path, stamp: Option<Stamp>) {
        {
            let mut m = lock(&self.map);
            match (m.get(p).copied(), stamp) {
                (Some(Own::Saving(n)), _) if n > 1 => {
                    m.insert(p.to_path_buf(), Own::Saving(n - 1));
                }
                (_, Some(s)) => {
                    m.insert(p.to_path_buf(), Own::Saved(s));
                }
                (_, None) => {
                    m.remove(p);
                }
            }
        }
        self.cv.notify_all();
    }

    /// The file at `p` is still this place's latest save of it (`stat` gives its stamp now).
    fn is_own(&self, p: &Path, stat: impl FnOnce() -> Option<Stamp>) -> bool {
        let until = Instant::now() + OWN_WAIT;
        let mut m = lock(&self.map);
        let saved = loop {
            match m.get(p).copied() {
                None => return false,
                Some(Own::Saved(s)) => break s,
                Some(Own::Saving(_)) => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    m = self
                        .cv
                        .wait_timeout(m, left)
                        .unwrap_or_else(|p| p.into_inner())
                        .0;
                }
            }
        };
        drop(m);
        if stat() == Some(saved) {
            return true;
        }
        let mut m = lock(&self.map);
        if matches!(m.get(p), Some(Own::Saved(s)) if *s == saved) {
            m.remove(p);
        }
        false
    }
}

// --- the stream ------------------------------------------------------------------------------------

/// Opens the watch stream unless one is live.
fn ensure_stream(sh: &Arc<Shared>) -> Result<(), RemoteError> {
    let mut st = lock(&sh.hub.st);
    if st.live.is_some() {
        return Ok(());
    }
    let stream = sh.remote.open(Request::Watch)?;
    st.generation += 1;
    let generation = st.generation;
    st.live = Some(generation);
    st.canceller = Some(stream.canceller());
    drop(st);
    let weak = Arc::downgrade(sh);
    let spawned = thread::Builder::new()
        .name("vr-remote-watch".into())
        .spawn(move || pump(stream, weak, generation));
    if spawned.is_err() {
        let mut st = lock(&sh.hub.st);
        st.live = None;
        return Err(RemoteError::Busy);
    }
    Ok(())
}

/// Owns the hub's watch stream of `generation` for as long as the place lives and no rearm
/// replaced it. When the stream ends (the helper ended it, or the client cancelled it on
/// overflow) every root gets one `Rescan`, since events may be lost, and the stream is opened
/// again after a pause that grows to [`REOPEN_MAX`]: the helper refuses a new stream (`Busy`)
/// while it still counts the old one. The own-save check runs on a worker so this thread
/// keeps draining the stream.
fn pump(stream: Stream, sh: Weak<Shared>, generation: u64) {
    let (tx, rx) = mpsc::sync_channel::<FsEvent>(EVENTS_PER_WINDOW);
    let worker_sh = sh.clone();
    let worker = thread::Builder::new()
        .name("vr-remote-watch-own".into())
        .spawn(move || deliver(rx, worker_sh));
    if worker.is_err() {
        if let Some(sh) = sh.upgrade() {
            let mut st = lock(&sh.hub.st);
            if st.live == Some(generation) {
                st.live = None;
                st.canceller = None;
            }
        }
        return;
    }
    let mut flood = Flood::default();
    let mut stream = Some(stream);
    let mut pause = REOPEN_FIRST;
    let mut outage = false;
    loop {
        if let Some(s) = stream.take() {
            let started = Instant::now();
            run(s, &sh, &mut flood, &tx);
            if started.elapsed() >= STREAM_SETTLED {
                outage = false;
                pause = REOPEN_FIRST;
            }
        }
        let Some(shared) = sh.upgrade() else { return };
        if lock(&shared.hub.st).live != Some(generation) {
            return;
        }
        if !outage {
            outage = true;
            tracing::debug!("watch stream ended: rescan and reopen");
            for root in shared.root_paths() {
                shared.hub.dispatch(FsEvent::Rescan(root));
            }
        }
        drop(shared);
        thread::sleep(pause);
        pause = pause.saturating_mul(2).min(REOPEN_MAX);
        let Some(shared) = sh.upgrade() else { return };
        let mut st = lock(&shared.hub.st);
        if st.live != Some(generation) {
            return;
        }
        match shared.remote.open(Request::Watch) {
            Ok(s) => {
                st.canceller = Some(s.canceller());
                stream = Some(s);
            }
            Err(e) => tracing::debug!(error = %e, "watch stream reopen failed"),
        }
    }
}

/// Passes the events of one watch stream on until it ends.
fn run(mut stream: Stream, sh: &Weak<Shared>, flood: &mut Flood, tx: &SyncSender<FsEvent>) {
    loop {
        let item = match stream.recv_within(Duration::from_millis(500)) {
            Ok(Some(i)) => i,
            Ok(None) => {
                if sh.strong_count() == 0 {
                    return;
                }
                continue;
            }
            Err(e) => {
                tracing::debug!(stream = stream.id(), error = %e, "watch stream ended");
                return;
            }
        };
        let Some(sh) = sh.upgrade() else {
            return;
        };
        match item {
            Item::Event(Event::Fs(w)) => {
                if let Some(ev) = to_event(&sh, w) {
                    flood.pass(&sh, ev, tx);
                }
            }
            Item::Done(_) => return,
            Item::Event(_) | Item::Data(_) | Item::End => {}
        }
    }
}

/// The worker behind the pump: drops echoes of this place's own saves (which may wait for the
/// save's answer and a `Stat`) and hands the rest to the sets, in order.
fn deliver(rx: Receiver<FsEvent>, sh: Weak<Shared>) {
    for ev in rx {
        let Some(sh) = sh.upgrade() else { return };
        if let FsEvent::Modified(p) | FsEvent::Created(p) = &ev
            && sh
                .own
                .is_own(p, || sh.stat(p).ok().map(|s: FileStat| s.stamp))
        {
            continue;
        }
        sh.hub.dispatch(ev);
    }
}

/// The client's event cap per window.
#[derive(Default)]
struct Flood {
    since: Option<Instant>,
    passed: usize,
    rescanned: HashSet<PathBuf>,
}

impl Flood {
    /// Queues `ev` for the worker, or past the cap (or a full worker queue) gives its root one
    /// `Rescan` for the rest of the window.
    fn pass(&mut self, sh: &Shared, ev: FsEvent, tx: &SyncSender<FsEvent>) {
        let now = Instant::now();
        if self.since.is_none_or(|s| now.duration_since(s) >= WINDOW) {
            self.since = Some(now);
            self.passed = 0;
            self.rescanned.clear();
        }
        let ev = if self.passed < EVENTS_PER_WINDOW {
            match tx.try_send(ev) {
                Ok(()) => {
                    self.passed += 1;
                    return;
                }
                Err(TrySendError::Full(ev)) => ev,
                Err(TrySendError::Disconnected(_)) => return,
            }
        } else {
            ev
        };
        let Some(root) = root_of(sh, &ev) else { return };
        if self.rescanned.insert(root.clone()) {
            tracing::debug!("watch events over the client cap: rescan");
            sh.hub.dispatch(FsEvent::Rescan(root));
        }
    }
}

fn root_of(sh: &Shared, ev: &FsEvent) -> Option<PathBuf> {
    let p = match ev {
        FsEvent::Modified(p)
        | FsEvent::Created(p)
        | FsEvent::Removed(p)
        | FsEvent::Rescan(p)
        | FsEvent::Renamed(_, p) => p,
        FsEvent::Error(_) => return None,
    };
    let (root, _) = sh.root_of(p).ok()?;
    sh.path_of(root, b"")
}

/// A helper save temp, `.<name>.vr-tmp.<hex>`: never reported.
fn is_temp(p: &Path) -> bool {
    p.file_name()
        .map(|n| n.as_encoded_bytes())
        .is_some_and(|n| n.starts_with(b".") && n.windows(8).any(|w| w == b".vr-tmp."))
}

/// The local event for a wire event, or `None` when it is dropped.
fn to_event(sh: &Shared, w: FsWire) -> Option<FsEvent> {
    let path = |(root, rel): (u32, Vec<u8>)| sh.path_of(root, &rel);
    let ev = match w {
        FsWire::Modified(rr) => FsEvent::Modified(path(rr)?),
        FsWire::Created(rr) => FsEvent::Created(path(rr)?),
        FsWire::Removed(rr) => FsEvent::Removed(path(rr)?),
        FsWire::Renamed(a, b) => {
            let (a, b) = (path(a)?, path(b)?);
            if is_temp(&a) {
                // A save's temp renamed into place: a change of the target.
                FsEvent::Modified(b)
            } else {
                FsEvent::Renamed(a, b)
            }
        }
        FsWire::Rescan(rr) => FsEvent::Rescan(path(rr)?),
        FsWire::Error(text) => FsEvent::Error(server_text(&text)),
    };
    match &ev {
        FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) if is_temp(p) => None,
        FsEvent::Renamed(_, b) if is_temp(b) => None,
        _ => Some(ev),
    }
}

// --- sets ----------------------------------------------------------------------------------------

/// The watches of one consumer (explorer, open files, git) of a remote window.
pub struct RemoteWatchSet {
    sh: Arc<Shared>,
    id: u64,
}

pub(crate) fn new_set(sh: &Arc<Shared>, tx: Sender<FsEvent>) -> RemoteWatchSet {
    let mut st = lock(&sh.hub.st);
    let id = st.next_set;
    st.next_set += 1;
    st.sets.insert(
        id,
        SetEntry {
            tx,
            items: HashMap::new(),
        },
    );
    RemoteWatchSet { sh: sh.clone(), id }
}

fn item_of(sh: &Shared, live: &Live, key: &ItemKey) -> Result<WatchItem, std::io::Error> {
    let (root, rel) = sh.locate(live, &key.0).map_err(|u| u.io(&key.0))?;
    Ok(WatchItem {
        root,
        rel,
        mode: key.1.wire(),
    })
}

fn send_set(
    sh: &Shared,
    live: &Live,
    add: Vec<WatchItem>,
    remove: Vec<WatchItem>,
) -> Result<(), RemoteError> {
    live.call(Request::WatchSet { add, remove }, sh.call_deadline())
        .map(|_| ())
}

impl RemoteWatchSet {
    fn add(&mut self, p: &Path, mode: Mode) -> Result<(), WatchError> {
        let key: ItemKey = (p.to_path_buf(), mode);
        let live = self.sh.live();
        let item =
            item_of(&self.sh, &live, &key).map_err(|e| WatchError::Path(p.to_path_buf(), e))?;
        ensure_stream(&self.sh).map_err(|e| WatchError::Path(p.to_path_buf(), io_of(e, p)))?;
        let first = {
            let mut st = lock(&self.sh.hub.st);
            let n = st.counts.entry(key.clone()).or_insert(0);
            *n += 1;
            let first = *n == 1;
            if let Some(s) = st.sets.get_mut(&self.id) {
                *s.items.entry(key.clone()).or_insert(0) += 1;
            }
            first
        };
        if first && let Err(e) = send_set(&self.sh, &live, vec![item], Vec::new()) {
            self.release(&key, false);
            return Err(WatchError::Path(p.to_path_buf(), io_of(e, p)));
        }
        Ok(())
    }

    /// Drops one use of `key` by this set; the last use anywhere removes it on the helper when
    /// `tell` is set.
    fn release(&mut self, key: &ItemKey, tell: bool) {
        let last = {
            let mut st = lock(&self.sh.hub.st);
            let Some(s) = st.sets.get_mut(&self.id) else {
                return;
            };
            match s.items.get_mut(key) {
                Some(n) if *n > 1 => *n -= 1,
                Some(_) => {
                    s.items.remove(key);
                }
                None => return,
            }
            match st.counts.get_mut(key) {
                Some(n) if *n > 1 => {
                    *n -= 1;
                    false
                }
                Some(_) => {
                    st.counts.remove(key);
                    true
                }
                None => false,
            }
        };
        let live = self.sh.live();
        if last
            && tell
            && let Ok(item) = item_of(&self.sh, &live, key)
            && let Err(e) = send_set(&self.sh, &live, Vec::new(), vec![item])
        {
            tracing::debug!(error = %e, "watch remove failed");
        }
    }

    fn remove(&mut self, p: &Path, mode: Mode) {
        self.release(&(p.to_path_buf(), mode), true);
    }
}

impl WatchSet for RemoteWatchSet {
    fn watch(&mut self, p: &Path) -> Result<(), WatchError> {
        self.add(p, Mode::Path)
    }

    fn unwatch(&mut self, p: &Path) {
        self.remove(p, Mode::Path);
    }

    fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError> {
        self.add(dir, Mode::Dir)
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        self.remove(dir, Mode::Dir);
    }

    /// Flat, as locally: each folder and its direct children, never the tree below.
    fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
        dirs.iter()
            .filter_map(|d| self.add(d, Mode::Dir).err().map(|e| (d.clone(), e)))
            .collect()
    }

    fn unwatch_dirs(&mut self, dirs: &[PathBuf]) {
        for d in dirs {
            self.remove(d, Mode::Dir);
        }
    }

    /// Own saves are tracked inside the remote place itself; this registry stays empty.
    fn own_writes(&self) -> OwnWrites {
        OwnWrites::default()
    }
}

impl Drop for RemoteWatchSet {
    fn drop(&mut self) {
        let keys: Vec<(ItemKey, usize)> = lock(&self.sh.hub.st)
            .sets
            .get(&self.id)
            .map(|s| s.items.iter().map(|(k, n)| (k.clone(), *n)).collect())
            .unwrap_or_default();
        for (k, n) in keys {
            for _ in 0..n {
                self.release(&k, true);
            }
        }
        lock(&self.sh.hub.st).sets.remove(&self.id);
    }
}

/// Opens a new watch stream and re-sends every watched path (after a reconnect; root ids may
/// have changed, so items are built from the paths again).
pub(crate) fn rearm(sh: &Arc<Shared>) -> Result<(), RemoteError> {
    let keys: Vec<ItemKey> = {
        let mut st = lock(&sh.hub.st);
        st.live = None;
        if let Some(c) = st.canceller.take() {
            c.cancel();
        }
        st.counts.keys().cloned().collect()
    };
    ensure_stream(sh)?;
    let live = sh.live();
    let items: Vec<WatchItem> = keys
        .iter()
        .filter_map(|k| item_of(sh, &live, k).ok())
        .collect();
    for chunk in items.chunks(WATCH_ITEMS_MAX) {
        send_set(sh, &live, chunk.to_vec(), Vec::new())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(n: u64) -> Stamp {
        Stamp {
            dev: 1,
            ino: n,
            size: 1,
            mtime_ns: 0,
            ctime_ns: 0,
            mode: 0o100644,
        }
    }

    #[test]
    fn watch_own_save_matches_only_its_stamp_and_then_forgets() {
        let own = OwnSaves::default();
        let p = Path::new("/w/a.txt");
        assert!(!own.is_own(p, || Some(stamp(1))), "never saved");
        own.begin(p);
        own.finish(p, Some(stamp(1)));
        assert!(own.is_own(p, || Some(stamp(1))));
        assert!(
            own.is_own(p, || Some(stamp(1))),
            "a second echo of the same save"
        );
        assert!(!own.is_own(p, || Some(stamp(2))), "someone else's write");
        assert!(!own.is_own(p, || Some(stamp(1))), "a revert is not ours");
        own.begin(p);
        own.finish(p, None);
        assert!(
            !own.is_own(p, || Some(stamp(1))),
            "a failed save records nothing"
        );
    }

    #[test]
    fn watch_event_during_a_save_waits_for_its_answer() {
        let own = Arc::new(OwnSaves::default());
        let p = PathBuf::from("/w/a.txt");
        own.begin(&p);
        let (o2, p2) = (own.clone(), p.clone());
        let t = thread::spawn(move || o2.is_own(&p2, || Some(stamp(3))));
        thread::sleep(Duration::from_millis(50));
        own.finish(&p, Some(stamp(3)));
        assert!(t.join().unwrap());
    }

    #[test]
    fn watch_covers_by_mode() {
        let path = (PathBuf::from("/w/d"), Mode::Path);
        let dir = (PathBuf::from("/w/d"), Mode::Dir);
        let deep = FsEvent::Created(PathBuf::from("/w/d/x/y"));
        let child = FsEvent::Created(PathBuf::from("/w/d/x"));
        let other = FsEvent::Created(PathBuf::from("/w/dd"));
        assert!(covers(&path, &deep) && covers(&path, &child) && !covers(&path, &other));
        assert!(!covers(&dir, &deep) && covers(&dir, &child) && !covers(&dir, &other));
        assert!(covers(&dir, &FsEvent::Rescan(PathBuf::from("/w"))));
        assert!(covers(&dir, &FsEvent::Error("x".into())));
    }

    #[test]
    fn watch_temp_names_are_recognised() {
        assert!(is_temp(Path::new("/w/.a.txt.vr-tmp.0123456789abcdef")));
        assert!(!is_temp(Path::new("/w/a.txt")));
        assert!(!is_temp(Path::new("/w/notes.vr-tmp.txt")));
    }
}
