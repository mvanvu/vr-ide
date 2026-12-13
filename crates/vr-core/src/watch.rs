//! Debounced file watching for open documents and the project tree.
//!
//! A watched file is observed through its (canonical) parent directory, because editors and
//! other programs usually replace files by renaming a temp file over them, which ends an inotify
//! watch on the file itself. Events arrive on the debouncer's thread, are coalesced to one
//! event per path per batch and are sent with the paths the caller passed to `watch`.
//!
//! Own saves: give each `Document` the watcher's `own_writes()` once (`set_own_writes`);
//! `save` then records what it wrote and the watcher drops events while the file still holds
//! exactly that content. A kernel queue overflow becomes `Modified`/`Removed` for every watched
//! file plus `Rescan` per watched directory (`watch` and `watch_dir`); later watcher failures arrive as `FsEvent::Error`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};

use crate::document::{OwnWrites, is_save_temp};

/// Quiet time before a burst of changes to one path is reported.
pub const DEBOUNCE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsEvent {
    Modified(PathBuf),
    Removed(PathBuf),
    Created(PathBuf),
    Renamed(PathBuf, PathBuf),
    /// Events under this watched directory were lost (kernel queue overflow): re-read it.
    Rescan(PathBuf),
    /// The watcher failed after `watch` returned (e.g. the inotify watch limit); changes may
    /// go unreported until the user acts.
    Error(String),
}

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error(transparent)]
    Notify(#[from] notify::Error),
    #[error("cannot watch {0}: {1}")]
    Path(PathBuf, io::Error),
}

/// What the caller asked for, keyed by resolved (canonical) path.
#[derive(Default)]
struct Scope {
    /// Resolved file → path as given to `watch`.
    files: HashMap<PathBuf, PathBuf>,
    /// Resolved directory root (recursive) → path as given.
    dirs: HashMap<PathBuf, PathBuf>,
    /// Resolved directory watched for its own entries only (`watch_dir`) → path as given.
    flat: HashMap<PathBuf, PathBuf>,
    /// Saves of our own documents (filled by `Document::save`).
    own: OwnWrites,
}

impl Scope {
    fn dir_root(&self, p: &Path) -> Option<(&PathBuf, &PathBuf)> {
        self.dirs.iter().find(|(root, _)| p.starts_with(root))
    }

    /// The `watch_dir` directory that `p` is, or is a direct entry of.
    fn flat_root(&self, p: &Path) -> Option<(&PathBuf, &PathBuf)> {
        self.flat
            .get_key_value(p)
            .or_else(|| p.parent().and_then(|d| self.flat.get_key_value(d)))
    }

    /// The watched directory (recursive first) whose scope includes `p`.
    fn tree_root(&self, p: &Path) -> Option<(&PathBuf, &PathBuf)> {
        self.dir_root(p).or_else(|| self.flat_root(p))
    }

    fn contains(&self, p: &Path) -> bool {
        self.files.contains_key(p) || self.tree_root(p).is_some()
    }

    /// The caller's spelling of `p`.
    fn caller_path(&self, p: &Path) -> PathBuf {
        if let Some(given) = self.files.get(p) {
            return given.clone();
        }
        match self.tree_root(p) {
            Some((root, given)) => match p.strip_prefix(root) {
                Ok(rest) if rest.as_os_str().is_empty() => given.clone(),
                Ok(rest) => given.join(rest),
                Err(_) => p.to_path_buf(),
            },
            None => p.to_path_buf(),
        }
    }

    /// Our own save is still what is on disk.
    fn is_own_write(&self, p: &Path) -> bool {
        self.own.is_own(p)
    }

    /// Notify watches needed: recursive roots, each `watch_dir` directory outside them (one
    /// inotify watch, no walk), plus the parent of each file outside both.
    fn notify_roots(&self) -> HashMap<PathBuf, RecursiveMode> {
        let mut roots = HashMap::new();
        for r in self.dirs.keys() {
            let nested = self.dirs.keys().any(|o| o != r && r.starts_with(o));
            if !nested {
                roots.insert(r.clone(), RecursiveMode::Recursive);
            }
        }
        for d in self.flat.keys() {
            if self.dir_root(d).is_none() {
                roots.insert(d.clone(), RecursiveMode::NonRecursive);
            }
        }
        for f in self.files.keys() {
            if let Some(parent) = f.parent()
                && self.dir_root(parent).is_none()
            {
                roots
                    .entry(parent.to_path_buf())
                    .or_insert(RecursiveMode::NonRecursive);
            }
        }
        roots
    }
}

pub struct Watcher {
    debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
    scope: Arc<Mutex<Scope>>,
    active: HashMap<PathBuf, RecursiveMode>,
}

impl Watcher {
    /// Starts the debouncer thread; it stops when the `Watcher` is dropped.
    pub fn new(tx: Sender<FsEvent>) -> Result<Self, WatchError> {
        let scope = Arc::new(Mutex::new(Scope::default()));
        let shared = Arc::clone(&scope);
        let debouncer = new_debouncer(DEBOUNCE, None, move |res: DebounceEventResult| {
            deliver(res, &shared, &tx);
        })?;
        Ok(Self {
            debouncer,
            scope,
            active: HashMap::new(),
        })
    }

    /// A directory is watched recursively (every path under it is reported); a file
    /// (existing or not yet created) is reported only for itself. Symlinks are followed and
    /// events use the path given here.
    pub fn watch(&mut self, p: &Path) -> Result<(), WatchError> {
        let is_dir = fs::metadata(p).is_ok_and(|m| m.is_dir());
        let resolved = resolve(p).map_err(|e| WatchError::Path(p.to_path_buf(), e))?;
        {
            let mut scope = lock(&self.scope);
            if is_dir {
                scope.dirs.insert(resolved.clone(), p.to_path_buf());
            } else {
                scope.files.insert(resolved.clone(), p.to_path_buf());
            }
        }
        if let Err(e) = self.sync() {
            let mut scope = lock(&self.scope);
            scope.dirs.remove(&resolved);
            scope.files.remove(&resolved);
            drop(scope);
            let _ = self.sync();
            return Err(e);
        }
        Ok(())
    }

    pub fn unwatch(&mut self, p: &Path) {
        {
            let mut scope = lock(&self.scope);
            scope.files.retain(|_, given| given != p);
            scope.dirs.retain(|_, given| given != p);
            let scope = &*scope;
            scope.own.retain(|r| scope.contains(r));
        }
        if let Err(e) = self.sync() {
            tracing::warn!(path = %p.display(), error = %e, "unwatch could not update watches");
        }
    }

    /// Watches one directory for its own entries only: an entry created, removed, renamed or
    /// modified in `dir` is reported (with `dir` as given here as the prefix), and so is `dir`
    /// itself being removed; nothing below its subdirectories is. This is the explorer's
    /// watch: the root plus each expanded folder.
    ///
    /// Cost: one inotify watch and no directory walk, whatever `dir` holds (Linux uses no
    /// file-id cache; elsewhere the debouncer caches only the direct entries). The call is a
    /// canonicalize plus one request to notify's event-loop thread, so it is safe on the UI
    /// thread (about 1 ms, debug build, for a directory of 10,000 subdirectories). Symlinked
    /// entries are not followed; a symlink passed as `dir` itself is resolved once.
    pub fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError> {
        let resolved = fs::canonicalize(dir).map_err(|e| WatchError::Path(dir.to_path_buf(), e))?;
        if !resolved.is_dir() {
            let e = io::Error::from(io::ErrorKind::NotADirectory);
            return Err(WatchError::Path(dir.to_path_buf(), e));
        }
        lock(&self.scope)
            .flat
            .insert(resolved.clone(), dir.to_path_buf());
        if let Err(e) = self.sync() {
            lock(&self.scope).flat.remove(&resolved);
            let _ = self.sync();
            return Err(e);
        }
        Ok(())
    }

    /// Ends a `watch_dir` of `dir` (spelled as given there); file watches and recursive
    /// watches are untouched.
    pub fn unwatch_dir(&mut self, dir: &Path) {
        {
            let mut scope = lock(&self.scope);
            scope.flat.retain(|_, given| given != dir);
            let scope = &*scope;
            scope.own.retain(|r| scope.contains(r));
        }
        if let Err(e) = self.sync() {
            tracing::warn!(path = %dir.display(), error = %e, "unwatch_dir could not update watches");
        }
    }

    /// `watch_dir` for the directories of a tree the caller walks itself (resolved paths, as
    /// events will name them): one inotify watch each, nothing walked, and the cost of adding
    /// one does not grow with the number already watched. Returns the ones that could not be
    /// watched (gone meanwhile, or the inotify watch limit).
    pub fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
        let mut failed = Vec::new();
        for dir in dirs {
            let covered = {
                let mut scope = lock(&self.scope);
                if scope.flat.contains_key(dir) {
                    continue;
                }
                scope.flat.insert(dir.clone(), dir.clone());
                scope.dir_root(dir).is_some()
            };
            if covered || self.active.contains_key(dir) {
                continue;
            }
            match self.debouncer.watch(dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.active.insert(dir.clone(), RecursiveMode::NonRecursive);
                }
                Err(e) => {
                    lock(&self.scope).flat.remove(dir);
                    failed.push((dir.clone(), e.into()));
                }
            }
        }
        failed
    }

    /// Ends `watch_dirs` watches (same paths); a directory another watch still needs stays.
    pub fn unwatch_dirs(&mut self, dirs: &[PathBuf]) {
        for dir in dirs {
            let needed = {
                let mut scope = lock(&self.scope);
                scope.flat.remove(dir);
                scope.dir_root(dir).is_some()
                    || scope
                        .files
                        .keys()
                        .any(|f| f.parent() == Some(dir.as_path()))
            };
            if !needed && self.active.get(dir) == Some(&RecursiveMode::NonRecursive) {
                // Fails when the directory is already gone, which ends the watch anyway.
                let _ = self.debouncer.unwatch(dir);
                self.active.remove(dir);
            }
        }
    }

    /// Hand this to `Document::set_own_writes` so the document's saves are not reported back.
    pub fn own_writes(&self) -> OwnWrites {
        lock(&self.scope).own.clone()
    }

    fn sync(&mut self) -> Result<(), WatchError> {
        let wanted = lock(&self.scope).notify_roots();
        let stale: Vec<PathBuf> = self
            .active
            .iter()
            .filter(|(path, mode)| wanted.get(*path) != Some(*mode))
            .map(|(path, _)| path.clone())
            .collect();
        for path in stale {
            // Fails when the directory is already gone, which ends the watch anyway.
            let _ = self.debouncer.unwatch(&path);
            self.active.remove(&path);
        }
        for (path, mode) in wanted {
            if !self.active.contains_key(&path) {
                self.debouncer.watch(&path, mode)?;
                self.active.insert(path, mode);
            }
        }
        Ok(())
    }
}

/// Sends one batch to the caller; false once the receiver is gone.
fn deliver(res: DebounceEventResult, scope: &Mutex<Scope>, tx: &Sender<FsEvent>) -> bool {
    let out = match res {
        Ok(events) => translate(&events, &lock(scope)),
        Err(errors) => errors
            .into_iter()
            .map(|e| {
                tracing::warn!(error = %e, "file watcher error");
                FsEvent::Error(e.to_string())
            })
            .collect(),
    };
    out.into_iter().all(|e| tx.send(e).is_ok())
}

fn lock(scope: &Mutex<Scope>) -> MutexGuard<'_, Scope> {
    scope
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Canonical path; for a path that does not exist yet, its canonical parent joined with
/// the file name.
fn resolve(p: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(p) {
        Ok(r) => Ok(r),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = p
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
            let parent = match p.parent() {
                Some(d) if !d.as_os_str().is_empty() => d,
                _ => Path::new("."),
            };
            Ok(fs::canonicalize(parent)?.join(name))
        }
        Err(e) => Err(e),
    }
}

/// One `FsEvent` per path for a debounced batch; the final kind of a touched path is read
/// from the file system, which also folds create+modify and delete+recreate bursts.
fn translate(events: &[DebouncedEvent], scope: &Scope) -> Vec<FsEvent> {
    let mut renames = Vec::new();
    let mut touched: Vec<PathBuf> = Vec::new();
    let mut created: HashSet<PathBuf> = HashSet::new();
    let mut touch = |p: &Path, is_create: bool, touched: &mut Vec<PathBuf>| {
        if !touched.iter().any(|t| t == p) {
            touched.push(p.to_path_buf());
        }
        if is_create {
            created.insert(p.to_path_buf());
        }
    };
    let mut rescan = false;
    for ev in events {
        if ev.event.need_rescan() {
            rescan = true;
            continue;
        }
        match ev.event.kind {
            EventKind::Access(_)
            | EventKind::Modify(ModifyKind::Metadata(_))
            | EventKind::Other => {}
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if ev.event.paths.len() == 2 => {
                let (from, to) = (&ev.event.paths[0], &ev.event.paths[1]);
                if is_save_temp(from) || !scope.contains(from) {
                    // Content moved into place: for `to` this is new content, not a rename
                    // (a watched file reports it as Modified, a tree path as Created).
                    touch(to, true, &mut touched);
                } else {
                    renames.push((from.clone(), to.clone()));
                }
            }
            // Moved in from outside the watched scope.
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                for p in &ev.event.paths {
                    touch(p, true, &mut touched);
                }
            }
            _ => {
                for p in &ev.event.paths {
                    touch(p, false, &mut touched);
                }
            }
        }
    }

    let mut out = Vec::new();
    let mut done: HashSet<PathBuf> = HashSet::new();
    if rescan {
        // Events were lost: every open file must be re-checked and every tree re-read.
        for (resolved, given) in &scope.files {
            out.push(if fs::symlink_metadata(resolved).is_ok() {
                FsEvent::Modified(given.clone())
            } else {
                FsEvent::Removed(given.clone())
            });
            done.insert(resolved.clone());
        }
        out.extend(
            scope
                .dirs
                .values()
                .chain(
                    // A directory also watched recursively already gets its Rescan above.
                    scope
                        .flat
                        .iter()
                        .filter(|(resolved, _)| !scope.dirs.contains_key(*resolved))
                        .map(|(_, given)| given),
                )
                .map(|given| FsEvent::Rescan(given.clone())),
        );
    }
    for (from, to) in renames {
        out.push(FsEvent::Renamed(
            scope.caller_path(&from),
            scope.caller_path(&to),
        ));
        // An open document at `to` was replaced by the rename.
        if scope.files.contains_key(&to) {
            out.push(FsEvent::Modified(scope.caller_path(&to)));
        }
        done.insert(from);
        done.insert(to);
    }
    for p in touched {
        if is_save_temp(&p) || done.contains(&p) || !scope.contains(&p) {
            continue;
        }
        let ev = if fs::symlink_metadata(&p).is_err() {
            FsEvent::Removed(scope.caller_path(&p))
        } else if scope.is_own_write(&p) {
            continue;
        } else if created.contains(&p) && !scope.files.contains_key(&p) {
            FsEvent::Created(scope.caller_path(&p))
        } else {
            FsEvent::Modified(scope.caller_path(&p))
        };
        out.push(ev);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Instant;

    use super::*;
    use crate::document::Document;
    use crate::motion;

    /// Everything that arrives within `d`.
    fn collect(rx: &Receiver<FsEvent>, d: Duration) -> Vec<FsEvent> {
        let end = Instant::now() + d;
        let mut out = Vec::new();
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(e) => out.push(e),
                Err(_) => break,
            }
        }
        out
    }

    /// Longest wait for an expected event. A loaded machine can stall the whole test process
    /// for over a second; an event the watcher lost still fails, at this bound.
    const LATE: Duration = Duration::from_secs(10);

    /// Quiet time after the last expected event in which an extra event still fails the test:
    /// two debounce windows (a following batch) plus a tick.
    const TAIL: Duration = Duration::from_millis(500);

    /// The events of one action: waits up to `LATE` until `n` events have come, then adds
    /// whatever else arrives within `TAIL`. A wrong, missing or extra event still fails the
    /// caller's `assert_eq!`; a late one under load does not.
    fn events(rx: &Receiver<FsEvent>, n: usize) -> Vec<FsEvent> {
        let start = Instant::now();
        let end = start + LATE;
        let mut out = Vec::new();
        while out.len() < n {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                break;
            };
            match rx.recv_timeout(left) {
                Ok(e) => out.push(e),
                Err(_) => break,
            }
        }
        let took = start.elapsed();
        if took > Duration::from_millis(700) {
            eprintln!("late events: waited {took:?} for {n}, got {out:?}");
        }
        out.extend(collect(rx, TAIL));
        out
    }

    /// The first event within `d`, and how long it took.
    fn first(rx: &Receiver<FsEvent>, d: Duration) -> Option<(FsEvent, Duration)> {
        let t = Instant::now();
        rx.recv_timeout(d).ok().map(|e| (e, t.elapsed()))
    }

    fn setup() -> (tempfile::TempDir, Watcher, Receiver<FsEvent>) {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        (dir, Watcher::new(tx).unwrap(), rx)
    }

    #[test]
    fn watch_modified_event() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "1").unwrap();
        w.watch(&p).unwrap();
        fs::write(&p, "2").unwrap();
        let (ev, took) = first(&rx, Duration::from_secs(1)).expect("event within 1 s");
        assert_eq!(ev, FsEvent::Modified(p.clone()));
        assert!(took < Duration::from_secs(1));
        assert_eq!(collect(&rx, Duration::from_millis(400)), vec![]);
    }

    #[test]
    fn watch_removed_event() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "1").unwrap();
        w.watch(&p).unwrap();
        fs::remove_file(&p).unwrap();
        let (ev, _) = first(&rx, Duration::from_secs(1)).expect("event within 1 s");
        assert_eq!(ev, FsEvent::Removed(p));
    }

    #[test]
    fn watch_debounces_burst() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "0").unwrap();
        w.watch(&p).unwrap();
        // 20 writes ~5 ms apart. The debouncer reports a path once per DEBOUNCE window that
        // starts at its first unreported change, so a burst spanning S gives at most
        // S / DEBOUNCE + 2 events: 1-2 for the ~100 ms it takes on an idle machine. A loaded
        // machine stretches the sleeps; the bound follows the span the writes really took
        // instead of assuming 100 ms.
        let start = Instant::now();
        let mut widest_gap = Duration::ZERO;
        for i in 0..20 {
            let t = Instant::now();
            fs::write(&p, i.to_string()).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            widest_gap = widest_gap.max(t.elapsed());
        }
        let span = start.elapsed();
        let events = collect(&rx, Duration::from_millis(1200));
        let most = (span.as_millis() / DEBOUNCE.as_millis()) as usize + 2;
        assert!(
            (1..=most).contains(&events.len()),
            "20 writes in {span:?} → 1–{most} events, got {events:?}"
        );
        // Never one event per write: every pause between writes was shorter than DEBOUNCE,
        // so the burst is coalesced.
        if widest_gap < DEBOUNCE {
            assert!(events.len() < 20 / 2, "not coalesced: {events:?}");
        }
        assert!(events.iter().all(|e| *e == FsEvent::Modified(p.clone())));
    }

    #[test]
    fn watch_atomic_replace_by_other_tool_is_modified() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "old").unwrap();
        w.watch(&p).unwrap();
        // What most editors and tools do: write a sibling temp file, rename it over.
        let tmp = dir.path().join("a.txt.agent-tmp");
        fs::write(&tmp, "new").unwrap();
        fs::rename(&tmp, &p).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(p)]);
    }

    #[test]
    fn watch_ignores_own_save() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "a").unwrap();
        let mut doc = Document::open_path(&p, 1 << 20).unwrap();
        // Registered once per document; every later save is suppressed by `save` itself.
        doc.set_own_writes(w.own_writes());
        w.watch(&p).unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("b");
        doc.save().unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(700)), vec![]);
        // Someone else writing afterwards is reported again.
        fs::write(&p, "agent").unwrap();
        let (ev, _) = first(&rx, Duration::from_secs(1)).expect("event within 1 s");
        assert_eq!(ev, FsEvent::Modified(p));
    }

    #[test]
    fn revert_to_our_saved_content_is_reported() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "base\n").unwrap();
        let mut doc = Document::open_path(&p, 1 << 20).unwrap();
        doc.set_own_writes(w.own_writes());
        w.watch(&p).unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("C1");
        doc.save().unwrap();
        let saved = fs::read(&p).unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        fs::write(&p, "agent edit\n").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(p.clone())]);
        doc.reload().unwrap();
        // `git checkout` (or another program undoing its edit) puts our earlier save back.
        fs::write(&p, &saved).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(p.clone())]);
        assert_eq!(doc.check_disk(), crate::document::DiskState::ChangedOnDisk);
    }

    #[test]
    fn revert_without_reload_is_reported() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        fs::write(&p, "base\n").unwrap();
        let mut doc = Document::open_path(&p, 1 << 20).unwrap();
        doc.set_own_writes(w.own_writes());
        w.watch(&p).unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("C1");
        doc.save().unwrap();
        let saved = fs::read(&p).unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        // Rewritten with identical bytes by someone else: a new write, not our save.
        fs::write(&p, &saved).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(p.clone())]);
    }

    #[test]
    fn watch_dir_reports_create_rename_remove() {
        let (dir, mut w, rx) = setup();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("sub").join("b.txt");
        fs::create_dir(dir.path().join("sub")).unwrap();
        w.watch(dir.path()).unwrap();
        fs::write(&a, "x").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(a.clone())]);
        fs::rename(&a, &b).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Renamed(a, b.clone())]);
        fs::remove_file(&b).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Removed(b)]);
    }

    #[test]
    fn watch_filters_siblings_and_unwatch_stops() {
        let (dir, mut w, rx) = setup();
        let p = dir.path().join("a.txt");
        let sibling = dir.path().join("b.txt");
        fs::write(&p, "1").unwrap();
        w.watch(&p).unwrap();
        fs::write(&sibling, "x").unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        w.unwatch(&p);
        fs::write(&p, "2").unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
    }

    #[test]
    fn watch_symlinked_file_reports_link_path() {
        let (dir, mut w, rx) = setup();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let target = real.join("t.txt");
        fs::write(&target, "1").unwrap();
        let link = dir.path().join("link.txt");
        symlink(&target, &link).unwrap();
        w.watch(&link).unwrap();
        fs::write(&target, "2").unwrap();
        let (ev, _) = first(&rx, Duration::from_secs(1)).expect("event within 1 s");
        assert_eq!(ev, FsEvent::Modified(link));
    }

    #[test]
    fn rescan_reports_every_watched_file() {
        let (dir, mut w, _rx) = setup();
        let present = dir.path().join("a.txt");
        fs::write(&present, "1").unwrap();
        let gone = dir.path().join("gone.txt");
        let sub = tempfile::tempdir().unwrap();
        w.watch(&present).unwrap();
        w.watch(&gone).unwrap();
        w.watch(sub.path()).unwrap();
        // What notify-debouncer-full sends after an inotify queue overflow.
        let overflow = DebouncedEvent {
            event: notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            time: Instant::now(),
        };
        let mut out = translate(&[overflow], &lock(&w.scope));
        out.sort_by_key(|e| format!("{e:?}"));
        let mut want = vec![
            FsEvent::Modified(present),
            FsEvent::Removed(gone),
            FsEvent::Rescan(sub.path().to_path_buf()),
        ];
        want.sort_by_key(|e| format!("{e:?}"));
        assert_eq!(out, want);
    }

    #[test]
    fn watcher_errors_reach_the_caller() {
        let scope = Mutex::new(Scope::default());
        let (tx, rx) = mpsc::channel();
        let err = notify::Error::generic("inotify watch limit reached");
        assert!(deliver(Err(vec![err]), &scope, &tx));
        match rx.try_recv() {
            Ok(FsEvent::Error(m)) => assert!(m.contains("watch limit"), "{m}"),
            other => panic!("expected FsEvent::Error, got {other:?}"),
        }
    }

    #[test]
    fn dir_watch_reports_entry_create_modify_rename_remove() {
        let (dir, mut w, rx) = setup();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        w.watch_dir(dir.path()).unwrap();
        fs::write(&a, "x").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(a.clone())]);
        fs::write(&a, "y").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(a.clone())]);
        fs::rename(&a, &b).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Renamed(a, b.clone())]);
        fs::remove_file(&b).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Removed(b)]);
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(sub)]);
    }

    /// Kernel inotify watches held by the watcher that watches `dir`: the lines of the one
    /// inotify fd of this process that has a watch on `dir`'s inode (each `Watcher` owns its
    /// own inotify instance, so parallel tests do not interfere). 0 when none watches it.
    fn inotify_watches(dir: &Path) -> usize {
        use std::os::unix::fs::MetadataExt;
        let ino = format!("ino:{:x} ", fs::metadata(dir).unwrap().ino());
        let mut found = 0;
        for entry in fs::read_dir("/proc/self/fdinfo").unwrap().flatten() {
            let Ok(info) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let lines: Vec<&str> = info.lines().filter(|l| l.starts_with("inotify ")).collect();
            if lines.iter().any(|l| l.contains(&ino)) {
                assert_eq!(found, 0, "two inotify instances watch {}", dir.display());
                found = lines.len();
            }
        }
        found
    }

    #[test]
    fn dir_watch_ignores_deeper_levels_and_adds_no_watch() {
        let (dir, mut w, rx) = setup();
        let deep = dir.path().join("sub").join("deep");
        fs::create_dir_all(&deep).unwrap();
        w.watch_dir(dir.path()).unwrap();
        assert_eq!(inotify_watches(dir.path()), 1);
        fs::write(deep.join("f.txt"), "x").unwrap();
        fs::write(dir.path().join("sub").join("g.txt"), "x").unwrap();
        fs::create_dir(deep.join("deeper")).unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        assert_eq!(inotify_watches(dir.path()), 1);
        // A direct entry is still reported, so the silence above is not a dead watcher.
        let direct = dir.path().join("direct.txt");
        fs::write(&direct, "x").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(direct)]);
    }

    #[test]
    fn unwatch_dir_stops_events_and_keeps_file_watches() {
        let (dir, mut w, rx) = setup();
        let open = dir.path().join("open.txt");
        fs::write(&open, "1").unwrap();
        w.watch(&open).unwrap();
        w.watch_dir(dir.path()).unwrap();
        let a = dir.path().join("a.txt");
        fs::write(&a, "x").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(a)]);
        w.unwatch_dir(dir.path());
        fs::write(dir.path().join("b.txt"), "x").unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        // The open file in the same directory is still watched.
        fs::write(&open, "2").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Modified(open.clone())]);
        w.unwatch(&open);
        assert_eq!(inotify_watches(dir.path()), 0);
    }

    #[test]
    fn dir_watch_of_ten_thousand_subdirs_is_one_watch_and_no_walk() {
        let (dir, mut w, rx) = setup();
        let ends = [dir.path().join("d00000"), dir.path().join("d09999")];
        for i in 0..10_000 {
            fs::create_dir(dir.path().join(format!("d{i:05}"))).unwrap();
        }
        // The watch count is the O(1) proof for inotify; the access times prove nothing listed
        // the directory or its subdirectories (any walk, or a file-id cache filling itself,
        // starts with a listing). Unlike a time bound, neither depends on machine load.
        let listed = ListProbe::new([dir.path(), &ends[0], &ends[1]]);
        let t = Instant::now();
        w.watch_dir(dir.path()).unwrap();
        eprintln!("watch_dir over 10,000 subdirs took {:?}", t.elapsed());
        assert_eq!(inotify_watches(dir.path()), 1);
        assert_eq!(listed.read(), Vec::<PathBuf>::new(), "watch_dir listed");
        let t = Instant::now();
        w.unwatch_dir(dir.path());
        eprintln!("unwatch_dir took {:?}", t.elapsed());
        assert_eq!(inotify_watches(dir.path()), 0);
        assert_eq!(listed.read(), Vec::<PathBuf>::new(), "unwatch_dir listed");
        assert_eq!(collect(&rx, Duration::from_millis(300)), vec![]);
        assert_eq!(listed.read(), Vec::<PathBuf>::new(), "listed later");
        listed.assert_live();
    }

    /// Tells which of some directories were listed (`readdir`) since it was made, from their
    /// access times: these are set far in the past, so a listing moves them to now while a
    /// `stat`, `open` or path lookup leaves them.
    struct ListProbe {
        dirs: Vec<PathBuf>,
        old: std::time::SystemTime,
    }

    impl ListProbe {
        fn new<'a>(dirs: impl IntoIterator<Item = &'a Path>) -> Self {
            let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            let dirs: Vec<PathBuf> = dirs.into_iter().map(Path::to_path_buf).collect();
            for d in &dirs {
                let times = fs::FileTimes::new().set_accessed(old);
                fs::File::open(d).unwrap().set_times(times).unwrap();
            }
            let probe = Self { dirs, old };
            assert_eq!(probe.read(), Vec::<PathBuf>::new(), "access time not set");
            probe
        }

        /// The directories listed so far.
        fn read(&self) -> Vec<PathBuf> {
            self.dirs
                .iter()
                .filter(|d| fs::metadata(d).unwrap().accessed().unwrap() != self.old)
                .cloned()
                .collect()
        }

        /// Fails when this file system does not record listings (e.g. mounted `noatime`),
        /// which would make every `read` above pass without proving anything.
        fn assert_live(&self) {
            for d in &self.dirs {
                fs::read_dir(d).unwrap().for_each(drop);
            }
            assert_eq!(
                self.read(),
                self.dirs,
                "listing does not update access times here; the probe proves nothing"
            );
        }
    }

    #[test]
    fn dir_watch_does_not_follow_symlinked_dirs() {
        let (dir, mut w, rx) = setup();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), dir.path().join("link")).unwrap();
        w.watch_dir(dir.path()).unwrap();
        fs::write(outside.path().join("f.txt"), "x").unwrap();
        fs::create_dir(outside.path().join("sub")).unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(600)), vec![]);
        assert_eq!(inotify_watches(dir.path()), 1);
        assert_eq!(inotify_watches(outside.path()), 0);
        let direct = dir.path().join("direct.txt");
        fs::write(&direct, "x").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(direct)]);
    }

    #[test]
    fn rescan_covers_dir_watches() {
        let (_dir, mut w, _rx) = setup();
        let flat = tempfile::tempdir().unwrap();
        w.watch_dir(flat.path()).unwrap();
        let overflow = DebouncedEvent {
            event: notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            time: Instant::now(),
        };
        let out = translate(&[overflow], &lock(&w.scope));
        assert_eq!(out, vec![FsEvent::Rescan(flat.path().to_path_buf())]);
    }

    #[test]
    fn rescan_is_sent_once_for_a_dir_watched_both_ways() {
        let (dir, mut w, _rx) = setup();
        w.watch(dir.path()).unwrap();
        w.watch_dir(dir.path()).unwrap();
        let overflow = DebouncedEvent {
            event: notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            time: Instant::now(),
        };
        let out = translate(&[overflow], &lock(&w.scope));
        assert_eq!(out, vec![FsEvent::Rescan(dir.path().to_path_buf())]);
    }

    #[test]
    fn watch_move_in_from_outside_is_created() {
        let (dir, mut w, rx) = setup();
        let outside = tempfile::tempdir().unwrap();
        let src = outside.path().join("x.php");
        fs::write(&src, "<?php").unwrap();
        w.watch(dir.path()).unwrap();
        let dest = dir.path().join("x.php");
        fs::rename(&src, &dest).unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(dest)]);
    }

    /// A tree walked by the caller: every directory is one flat watch, entries of each are
    /// reported, and a directory taken off again is silent.
    #[test]
    fn watch_dirs_reports_entries_of_each_and_unwatch_dirs_ends_it() {
        let (dir, mut w, rx) = setup();
        let root = fs::canonicalize(dir.path()).unwrap();
        let (a, b) = (root.join("a"), root.join("a/b"));
        fs::create_dir_all(&b).unwrap();
        let gone = root.join("gone");
        let failed = w.watch_dirs(&[root.clone(), a.clone(), b.clone(), gone.clone()]);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, gone);
        fs::write(a.join("x"), "1").unwrap();
        fs::write(b.join("y"), "1").unwrap();
        let mut got = events(&rx, 2);
        got.sort_by_key(|e| format!("{e:?}"));
        assert_eq!(
            got,
            vec![FsEvent::Created(b.join("y")), FsEvent::Created(a.join("x"))]
        );
        w.unwatch_dirs(std::slice::from_ref(&b));
        fs::write(b.join("z"), "1").unwrap();
        fs::write(a.join("w"), "1").unwrap();
        assert_eq!(events(&rx, 1), vec![FsEvent::Created(a.join("w"))]);
    }
}
