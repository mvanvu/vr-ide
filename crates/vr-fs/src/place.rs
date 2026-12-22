//! Where a window's workspace lives: the seam between vr-ide and the file system.
//!
//! A local window talks to [`LocalFs`], which only delegates to the calls vr-ide made before
//! (`Document::open/save/…`, [`Tree::children`], [`crate::ops`], a [`Trash`] and
//! `vr_core::Watcher`); no rule of the local save, listing or file operations moves here, so
//! a local window behaves exactly as it did. A remote window gets another implementation of
//! the same traits (vr-remote's `RemoteFs`); both pass the [`crate::conformance`] suite.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use vr_core::{
    At, Backing, DiskState, DiskVersion, DocError, Document, FsEvent, LocalPath, OwnWrites,
    PlaceId, Saved, WatchError, Watcher,
};

use crate::ops::{self, BatchResult, FsOpError, SystemTrash, Trash};
use crate::tree::{Node, NodeKind, Tree};

/// Which kind of place a [`WorkspaceFs`] reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Local,
    Remote,
}

/// How [`WorkspaceFs::save_doc`] writes a document.
#[derive(Debug, Clone, Copy)]
pub enum SaveHow<'a> {
    /// To its own path, refused with `DocError::ChangedOnDisk` when someone else changed the
    /// file since it was loaded or saved (`Document::save`).
    Checked,
    /// To its own path, replacing only the version the user was shown (`save_overwrite_seen`).
    OverwriteSeen(&'a Seen),
    /// To another path, replacing whatever version is there when the call begins (`save_as`).
    As(&'a Path),
    /// To another path, replacing only the version the user was shown (`save_as_seen`).
    AsSeen(&'a Path, &'a Seen),
}

/// A version of a file as the user was shown it, taken with [`WorkspaceFs::seen`] and handed
/// back in [`SaveHow`]. Opaque: a local `DiskVersion` or a remote token, and each
/// implementation accepts only its own kind.
#[derive(Clone, PartialEq, Eq)]
pub struct Seen(SeenKind);

#[derive(Clone, PartialEq, Eq)]
enum SeenKind {
    Local(DiskVersion),
    Remote(Vec<u8>),
}

impl Seen {
    pub fn local(v: DiskVersion) -> Self {
        Seen(SeenKind::Local(v))
    }

    /// A remote implementation's token, in whatever encoding it chooses.
    pub fn remote(token: Vec<u8>) -> Self {
        Seen(SeenKind::Remote(token))
    }

    pub fn as_local(&self) -> Option<&DiskVersion> {
        match &self.0 {
            SeenKind::Local(v) => Some(v),
            SeenKind::Remote(_) => None,
        }
    }

    pub fn as_remote(&self) -> Option<&[u8]> {
        match &self.0 {
            SeenKind::Local(_) => None,
            SeenKind::Remote(t) => Some(t),
        }
    }
}

impl fmt::Debug for Seen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            SeenKind::Local(v) => f.debug_tuple("Seen::Local").field(v).finish(),
            SeenKind::Remote(t) => write!(f, "Seen::Remote({} bytes)", t.len()),
        }
    }
}

/// The workspace file system of one window. Paths are absolute, in the place's own namespace
/// (a remote path never names a local file: [`PlaceFs`] hands each place only its own paths).
pub trait WorkspaceFs: Send + Sync {
    fn kind(&self) -> PlaceKind;
    /// Opens a file as a document. `allow_outside`: the user agreed that this path may lead
    /// outside the workspace (a remote link); a local place ignores it.
    fn open_doc(
        &self,
        path: &Path,
        max_highlight: u64,
        allow_outside: bool,
    ) -> Result<Document, DocError>;
    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError>;
    /// The version of `path` now (an absent file is a version too), for a "changed on disk"
    /// or "replace?" prompt.
    fn seen(&self, path: &Path) -> Result<Seen, DocError>;
    /// The bytes of the file at `path` and their version, read without opening a document: no
    /// state kept for open documents changes. A file over `max` bytes fails with
    /// `FileTooLarge`, an absent one with `NotFound`. Links: a server place refuses a link out
    /// of the opened folder; a local place refuses a link at `path` itself (`InvalidInput`)
    /// and, knowing no workspace bound, leaves the folders on the way to the caller.
    fn read_bytes(&self, path: &Path, max: u64) -> Result<(Vec<u8>, Seen), DocError>;
    /// [`read_bytes`](Self::read_bytes) with links followed as `open_doc` does. A larger file
    /// is refused before any of it is read, and anything but a regular file without waiting:
    /// `InvalidInput`, or `IsADirectory` for a folder of a server.
    fn read_media(
        &self,
        path: &Path,
        max: u64,
        allow_outside: bool,
    ) -> Result<(Vec<u8>, Seen), DocError>;
    fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError>;
    fn check_doc(&self, doc: &mut Document) -> DiskState;
    /// Direct children of `dir`, a folder at or below the workspace folder `root` (whose
    /// ignore files apply): directories first, then by name, `.git` never listed.
    fn children(
        &self,
        root: &Path,
        dir: &Path,
        hidden: bool,
        ignored: bool,
    ) -> io::Result<Vec<Node>>;
    fn is_dir(&self, p: &Path) -> bool;
    fn create_file(&self, p: &Path) -> Result<(), FsOpError>;
    fn create_dir(&self, p: &Path) -> Result<(), FsOpError>;
    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError>;
    fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError>;
    fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError>;
    /// Local: to the trash. Remote: permanent, after the caller asked the user.
    fn delete(&self, paths: &[PathBuf]) -> BatchResult;
    fn watcher(&self, tx: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError>;
}

/// The watches of one window, with the methods of `vr_core::Watcher`.
pub trait WatchSet: Send {
    fn watch(&mut self, p: &Path) -> Result<(), WatchError>;
    fn unwatch(&mut self, p: &Path);
    fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError>;
    fn unwatch_dir(&mut self, dir: &Path);
    fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)>;
    fn unwatch_dirs(&mut self, dirs: &[PathBuf]);
    fn own_writes(&self) -> OwnWrites;
}

impl WatchSet for Watcher {
    fn watch(&mut self, p: &Path) -> Result<(), WatchError> {
        Watcher::watch(self, p)
    }

    fn unwatch(&mut self, p: &Path) {
        Watcher::unwatch(self, p)
    }

    fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError> {
        Watcher::watch_dir(self, dir)
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        Watcher::unwatch_dir(self, dir)
    }

    fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
        Watcher::watch_dirs(self, dirs)
    }

    fn unwatch_dirs(&mut self, dirs: &[PathBuf]) {
        Watcher::unwatch_dirs(self, dirs)
    }

    fn own_writes(&self) -> OwnWrites {
        Watcher::own_writes(self)
    }
}

/// This machine's disk. Every method is one call to what a local window used before.
pub struct LocalFs {
    trash: Box<dyn Trash + Send + Sync>,
}

impl LocalFs {
    /// Deletes go to the system trash.
    pub fn new() -> Self {
        Self::with_trash(Box::new(SystemTrash))
    }

    /// Deletes go to `trash` (tests pass a `FakeTrash`).
    pub fn with_trash(trash: Box<dyn Trash + Send + Sync>) -> Self {
        LocalFs { trash }
    }
}

impl Default for LocalFs {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for LocalFs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalFs").finish_non_exhaustive()
    }
}

/// A remote token handed to the local place: not a version of any local file.
fn local_seen(seen: &Seen) -> Result<&DiskVersion, DocError> {
    seen.as_local().ok_or(DocError::NotLocal)
}

/// `p` as a path of this disk: `LocalFs` is the LOCAL place's own file system, so a path it
/// is handed is one of this machine (`PlaceFs::Local` checked the place; vr-ide's LOCAL
/// explorer and jobs hand it LOCAL paths only).
fn here(p: &Path) -> Result<LocalPath, DocError> {
    At::new(PlaceId::LOCAL, p).local().ok_or(DocError::NotLocal)
}

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, "file too large")
}

/// All of `from`, at most `max` bytes: one byte more is `FileTooLarge`, however much follows.
fn read_capped(from: impl io::Read, max: u64) -> io::Result<Vec<u8>> {
    use io::Read;
    let mut bytes = Vec::new();
    from.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_large());
    }
    Ok(bytes)
}

impl WorkspaceFs for LocalFs {
    fn kind(&self) -> PlaceKind {
        PlaceKind::Local
    }

    fn open_doc(
        &self,
        path: &Path,
        max_highlight: u64,
        _allow_outside: bool,
    ) -> Result<Document, DocError> {
        Document::open_local(&here(path)?, max_highlight)
    }

    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
        match how {
            SaveHow::Checked => doc.save(),
            SaveHow::OverwriteSeen(seen) => doc.save_overwrite_seen(local_seen(seen)?),
            SaveHow::As(p) => doc.save_as_local(&here(p)?),
            SaveHow::AsSeen(p, seen) => doc.save_as_seen_local(&here(p)?, local_seen(seen)?),
        }
    }

    fn seen(&self, path: &Path) -> Result<Seen, DocError> {
        DiskVersion::of_local(&here(path)?).map(Seen::local)
    }

    fn read_bytes(&self, path: &Path, max: u64) -> Result<(Vec<u8>, Seen), DocError> {
        use std::os::unix::fs::OpenOptionsExt;
        let p = here(path)?;
        // The version first: bytes written after it make a later check against it fail.
        let seen = DiskVersion::of_local(&p)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(p.as_path())
            .map_err(|e| {
                if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
                    io::Error::new(io::ErrorKind::InvalidInput, "a link is not followed")
                } else {
                    e
                }
            })?;
        Ok((read_capped(file, max)?, Seen::local(seen)))
    }

    fn read_media(
        &self,
        path: &Path,
        max: u64,
        _allow_outside: bool,
    ) -> Result<(Vec<u8>, Seen), DocError> {
        use std::os::fd::AsRawFd;
        let p = here(path)?;
        let denied = |e: io::Error| match e.kind() {
            io::ErrorKind::PermissionDenied => DocError::PermissionDenied(path.to_path_buf()),
            _ => DocError::Io(e),
        };
        let file = vr_core::open_regular(p.as_path()).map_err(denied)?;
        if file.metadata()?.len() > max {
            return Err(too_large().into());
        }
        // The version of the opened file: `path` may name another, larger one by now. Taken
        // before the bytes, so a write in between makes a later check against it fail.
        let opened = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        let seen = DiskVersion::of_local(&here(&opened)?)?;
        Ok((read_capped(file, max)?, Seen::local(seen)))
    }

    fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError> {
        doc.reload()
    }

    fn check_doc(&self, doc: &mut Document) -> DiskState {
        doc.check_disk()
    }

    fn children(
        &self,
        root: &Path,
        dir: &Path,
        hidden: bool,
        ignored: bool,
    ) -> io::Result<Vec<Node>> {
        Tree::new(root, hidden, ignored).children(dir)
    }

    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }

    fn create_file(&self, p: &Path) -> Result<(), FsOpError> {
        ops::create_file(p)
    }

    fn create_dir(&self, p: &Path) -> Result<(), FsOpError> {
        ops::create_dir(p)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        ops::rename(from, to)
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        ops::copy(from, to)
    }

    fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError> {
        ops::move_to(from, dest_dir)
    }

    fn delete(&self, paths: &[PathBuf]) -> BatchResult {
        self.trash.trash(paths)
    }

    fn watcher(&self, tx: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError> {
        Ok(Box::new(Watcher::new(tx)?))
    }
}

// --- place-typed file system (SEC-S1) -------------------------------------------------------

/// Panic instead of answering `Unsupported` when a path or document of another place arrives
/// (guard tests, see [`PlaceFs::set_mismatch_trap`]).
static MISMATCH_TRAP: AtomicBool = AtomicBool::new(false);

/// The file system of one place, taking only [`At`] paths and documents of that place. A path
/// or document of any other place is refused with `Unsupported` before any I/O, and every
/// path it returns is an `At` of its own place: a server path never reaches the local disk,
/// nor a local path a server.
#[derive(Clone)]
pub enum PlaceFs {
    /// This machine.
    Local(Arc<LocalFs>),
    /// An SSH workspace's file system (made by [`PlaceFs::remote`]).
    Remote(ServerFs),
}

/// The file system of one SSH workspace under its place id: vr-remote's `RemoteFs`, which
/// vr-fs cannot name (vr-remote depends on vr-fs). Made only by [`ServerFs::new`], which
/// refuses the local id and a file system that is not remote, so a `LocalFs` can never pose
/// as a server.
#[derive(Clone)]
pub struct ServerFs {
    place: PlaceId,
    fs: Arc<dyn WorkspaceFs>,
}

impl ServerFs {
    pub fn new(place: PlaceId, fs: Arc<dyn WorkspaceFs>) -> Option<ServerFs> {
        (!place.is_local() && fs.kind() == PlaceKind::Remote).then_some(ServerFs { place, fs })
    }

    pub fn place(&self) -> PlaceId {
        self.place
    }
}

impl fmt::Debug for PlaceFs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaceFs::Local(_) => f.write_str("PlaceFs::Local"),
            PlaceFs::Remote(s) => write!(f, "PlaceFs::Remote({})", s.place.0),
        }
    }
}

/// How [`PlaceFs::save_doc`] writes a document (see [`SaveHow`]); the `At` of `Checked` and
/// `OverwriteSeen` is the document's own path.
#[derive(Debug, Clone, Copy)]
pub enum PlaceSave<'a> {
    Checked(&'a At),
    OverwriteSeen(&'a At, &'a Seen),
    As(&'a At),
    AsSeen(&'a At, &'a Seen),
}

/// A listed entry of [`PlaceFs::children`]: a [`Node`] whose path is an `At`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceNode {
    pub at: At,
    pub kind: NodeKind,
    pub ignored: bool,
    pub depth: usize,
}

/// The watches of one place, taking only its own paths (see [`WatchSet`]).
pub struct PlaceWatch {
    place: PlaceId,
    inner: Box<dyn WatchSet>,
}

/// A path of another place: the error every refusal carries.
fn foreign() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "path of another place")
}

/// With the trap armed, a refusal panics instead of returning.
fn trap(what: fmt::Arguments<'_>) {
    if MISMATCH_TRAP.load(Ordering::SeqCst) {
        panic!("place mismatch: {what}");
    }
}

/// `at`'s path when it is on `place`, else a refusal.
fn own(place: PlaceId, at: &At) -> Option<&Path> {
    let p = at.on(place);
    if p.is_none() {
        trap(format_args!(
            "{} of place {} handed to place {}",
            at.display(),
            at.place().0,
            place.0
        ));
    }
    p
}

fn foreign_op(at: &At) -> FsOpError {
    FsOpError::Io {
        path: PathBuf::from(at.display()),
        source: foreign(),
    }
}

impl PlaceFs {
    /// Arms (or disarms) the mismatch trap for the whole process: a refused path or document
    /// then panics, so a guard test cannot miss a refusal that a caller swallowed. Test builds
    /// only, and only in a test binary where no test expects a refusal (`tests/remote_guard.rs`):
    /// every other test in the same process would panic on its refusals.
    #[cfg(any(test, feature = "test-util"))]
    pub fn set_mismatch_trap(on: bool) {
        MISMATCH_TRAP.store(on, Ordering::SeqCst);
    }

    /// The file system of the SSH workspace `place`; `None` for the local id or a file system
    /// that is not remote.
    pub fn remote(place: PlaceId, fs: Arc<dyn WorkspaceFs>) -> Option<PlaceFs> {
        ServerFs::new(place, fs).map(PlaceFs::Remote)
    }

    pub fn place(&self) -> PlaceId {
        match self {
            PlaceFs::Local(_) => PlaceId::LOCAL,
            PlaceFs::Remote(s) => s.place,
        }
    }

    fn fs(&self) -> &dyn WorkspaceFs {
        match self {
            PlaceFs::Local(l) => l.as_ref(),
            PlaceFs::Remote(s) => s.fs.as_ref(),
        }
    }

    /// `at`'s path when it is on this place.
    fn path<'a>(&self, at: &'a At) -> Option<&'a Path> {
        own(self.place(), at)
    }

    fn wrap(&self, p: PathBuf) -> At {
        At::new(self.place(), p)
    }

    /// The document's bytes belong to this place: a local disk document (an untitled one
    /// included) on a server, or a server document on this disk, is refused before any path
    /// is looked at. Save As would otherwise give a local-disk document a server path, which
    /// a later local save writes to this disk.
    fn fits(&self, doc: &Document) -> Result<(), DocError> {
        let fits = match self {
            PlaceFs::Local(_) => doc.backing() == Backing::LocalDisk,
            PlaceFs::Remote(_) => doc.backing() == Backing::External,
        };
        if !fits {
            trap(format_args!(
                "a {:?} document handed to place {}",
                doc.backing(),
                self.place().0
            ));
            return Err(foreign().into());
        }
        Ok(())
    }

    /// The document `doc` is of this place and is the one at `at`.
    fn doc_path<'a>(&self, at: &'a At, doc: &Document) -> Result<&'a Path, DocError> {
        self.fits(doc)?;
        let p = self.path(at).ok_or_else(foreign)?;
        if doc.path.as_deref() != Some(p) {
            return Err(foreign().into());
        }
        Ok(p)
    }

    pub fn open_doc(
        &self,
        at: &At,
        max_highlight: u64,
        allow_outside: bool,
    ) -> Result<Document, DocError> {
        let p = self.path(at).ok_or_else(foreign)?;
        self.fs().open_doc(p, max_highlight, allow_outside)
    }

    pub fn save_doc(&self, doc: &mut Document, how: PlaceSave<'_>) -> Result<Saved, DocError> {
        let how = match how {
            PlaceSave::Checked(at) => {
                self.doc_path(at, doc)?;
                SaveHow::Checked
            }
            PlaceSave::OverwriteSeen(at, seen) => {
                self.doc_path(at, doc)?;
                SaveHow::OverwriteSeen(seen)
            }
            PlaceSave::As(to) => {
                self.fits(doc)?;
                SaveHow::As(self.path(to).ok_or_else(foreign)?)
            }
            PlaceSave::AsSeen(to, seen) => {
                self.fits(doc)?;
                SaveHow::AsSeen(self.path(to).ok_or_else(foreign)?, seen)
            }
        };
        self.fs().save_doc(doc, how)
    }

    pub fn seen(&self, at: &At) -> Result<Seen, DocError> {
        let p = self.path(at).ok_or_else(foreign)?;
        self.fs().seen(p)
    }

    pub fn read_bytes(&self, at: &At, max: u64) -> Result<(Vec<u8>, Seen), DocError> {
        let p = self.path(at).ok_or_else(foreign)?;
        self.fs().read_bytes(p, max)
    }

    pub fn read_media(
        &self,
        at: &At,
        max: u64,
        allow_outside: bool,
    ) -> Result<(Vec<u8>, Seen), DocError> {
        let p = self.path(at).ok_or_else(foreign)?;
        self.fs().read_media(p, max, allow_outside)
    }

    pub fn reload_doc(&self, at: &At, doc: &mut Document) -> Result<(), DocError> {
        self.doc_path(at, doc)?;
        self.fs().reload_doc(doc)
    }

    pub fn check_doc(&self, at: &At, doc: &mut Document) -> Result<DiskState, DocError> {
        self.doc_path(at, doc)?;
        Ok(self.fs().check_doc(doc))
    }

    pub fn children(
        &self,
        root: &At,
        dir: &At,
        hidden: bool,
        ignored: bool,
    ) -> io::Result<Vec<PlaceNode>> {
        let root = self.path(root).ok_or_else(foreign)?;
        let dir = self.path(dir).ok_or_else(foreign)?;
        let nodes = self.fs().children(root, dir, hidden, ignored)?;
        Ok(nodes
            .into_iter()
            .map(|n| PlaceNode {
                at: self.wrap(n.path),
                kind: n.kind,
                ignored: n.ignored,
                depth: n.depth,
            })
            .collect())
    }

    /// `false` for a path of another place, without a stat.
    pub fn is_dir(&self, at: &At) -> bool {
        self.path(at).is_some_and(|p| self.fs().is_dir(p))
    }

    pub fn create_file(&self, at: &At) -> Result<(), FsOpError> {
        let p = self.path(at).ok_or_else(|| foreign_op(at))?;
        self.fs().create_file(p)
    }

    pub fn create_dir(&self, at: &At) -> Result<(), FsOpError> {
        let p = self.path(at).ok_or_else(|| foreign_op(at))?;
        self.fs().create_dir(p)
    }

    pub fn rename(&self, from: &At, to: &At) -> Result<(), FsOpError> {
        let f = self.path(from).ok_or_else(|| foreign_op(from))?;
        let t = self.path(to).ok_or_else(|| foreign_op(to))?;
        self.fs().rename(f, t)
    }

    pub fn copy(&self, from: &At, to: &At) -> Result<(), FsOpError> {
        let f = self.path(from).ok_or_else(|| foreign_op(from))?;
        let t = self.path(to).ok_or_else(|| foreign_op(to))?;
        self.fs().copy(f, t)
    }

    pub fn move_to(&self, from: &At, dest_dir: &At) -> Result<At, FsOpError> {
        let f = self.path(from).ok_or_else(|| foreign_op(from))?;
        let d = self.path(dest_dir).ok_or_else(|| foreign_op(dest_dir))?;
        self.fs().move_to(f, d).map(|p| self.wrap(p))
    }

    /// One path of another place refuses the whole batch: nothing is deleted.
    pub fn delete(&self, ats: &[At]) -> Vec<(At, Result<(), FsOpError>)> {
        let paths: Option<Vec<PathBuf>> = ats
            .iter()
            .map(|a| self.path(a).map(Path::to_path_buf))
            .collect();
        let Some(paths) = paths else {
            return ats
                .iter()
                .map(|a| (a.clone(), Err(foreign_op(a))))
                .collect();
        };
        self.fs()
            .delete(&paths)
            .into_iter()
            .map(|(p, r)| (self.wrap(p), r))
            .collect()
    }

    pub fn watcher(&self, tx: Sender<FsEvent>) -> Result<PlaceWatch, WatchError> {
        Ok(PlaceWatch {
            place: self.place(),
            inner: self.fs().watcher(tx)?,
        })
    }
}

impl PlaceWatch {
    fn path<'a>(&self, at: &'a At) -> Result<&'a Path, WatchError> {
        own(self.place, at).ok_or_else(|| WatchError::Path(PathBuf::from(at.display()), foreign()))
    }

    pub fn place(&self) -> PlaceId {
        self.place
    }

    pub fn watch(&mut self, at: &At) -> Result<(), WatchError> {
        let p = self.path(at)?;
        self.inner.watch(p)
    }

    pub fn unwatch(&mut self, at: &At) {
        if let Ok(p) = self.path(at) {
            self.inner.unwatch(p);
        }
    }

    pub fn watch_dir(&mut self, dir: &At) -> Result<(), WatchError> {
        let p = self.path(dir)?;
        self.inner.watch_dir(p)
    }

    pub fn unwatch_dir(&mut self, dir: &At) {
        if let Ok(p) = self.path(dir) {
            self.inner.unwatch_dir(p);
        }
    }

    pub fn own_writes(&self) -> OwnWrites {
        self.inner.own_writes()
    }
}

#[cfg(test)]
mod tests {
    //! The conformance suite on `LocalFs`, plus what only the local place does.
    use super::*;
    use crate::conformance::Fixture;
    use crate::ops::FakeTrash;
    use std::fs;

    fn with_local(case: fn(&Fixture)) {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        fs::create_dir(&ws).unwrap();
        // Outside the workspace, so a trashed path is gone from it as on the real trash.
        let place = LocalFs::with_trash(Box::new(FakeTrash::new(dir.path().join("trash"))));
        let fx = Fixture {
            fs: &place,
            root: ws.clone(),
            disk: ws,
        };
        case(&fx);
    }

    crate::conformance_tests!(with_local);

    #[test]
    fn local_place_is_local() {
        assert_eq!(LocalFs::new().kind(), PlaceKind::Local);
    }

    #[test]
    fn local_place_refuses_a_remote_token_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        fs::write(&p, "a\n").unwrap();
        let place = LocalFs::new();
        let mut doc = place.open_doc(&p, 1 << 20, false).unwrap();
        doc.buffer.insert_text("x");
        let token = Seen::remote(vec![1, 2, 3]);
        let other = dir.path().join("b.txt");
        for how in [
            SaveHow::OverwriteSeen(&token),
            SaveHow::AsSeen(&other, &token),
        ] {
            let r = place.save_doc(&mut doc, how);
            assert!(matches!(r, Err(DocError::NotLocal)), "{r:?}");
        }
        assert_eq!(fs::read_to_string(&p).unwrap(), "a\n");
        assert!(!other.exists());
        assert_eq!(doc.path.as_deref(), Some(p.as_path()));
    }

    #[test]
    fn seen_keeps_its_kind_and_hides_a_token_in_debug() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        fs::write(&p, "a\n").unwrap();
        let local = LocalFs::new().seen(&p).unwrap();
        assert_eq!(
            local.as_local(),
            Some(&DiskVersion::of_local(&here(&p).unwrap()).unwrap())
        );
        assert_eq!(local.as_remote(), None);
        let remote = Seen::remote(b"secret-ish".to_vec());
        assert_eq!(remote.as_remote(), Some(b"secret-ish".as_slice()));
        assert_eq!(remote.as_local(), None);
        assert_eq!(format!("{remote:?}"), "Seen::Remote(10 bytes)");
        assert_ne!(local, remote);
    }

    #[test]
    fn read_capped_stops_an_endless_reader() {
        // A file that grows faster than it is read never ends either.
        let e = read_capped(io::repeat(7), 1000).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(
            read_capped([7u8; 1000].as_slice(), 1000).unwrap().len(),
            1000
        );
        assert_eq!(read_capped(io::empty(), 0).unwrap(), b"");
    }

    #[test]
    fn local_place_is_shared_across_threads() {
        let place: std::sync::Arc<dyn WorkspaceFs> = std::sync::Arc::new(LocalFs::new());
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_path_buf();
        let p2 = place.clone();
        assert!(std::thread::spawn(move || p2.is_dir(&d)).join().unwrap());
        assert!(!place.is_dir(&dir.path().join("missing")));
    }

    /// The only test of this binary that arms the trap, and no other one hands `PlaceFs` a
    /// path or document of another place (see `set_mismatch_trap`).
    #[test]
    fn placefs_mismatch_trap_panics_on_a_foreign_path_and_document() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let local = PlaceFs::Local(Arc::new(LocalFs::new()));
        let foreign = At::new(PlaceId(2), "/srv/x");
        let mut server_doc = Document::from_bytes(Path::new("/srv/x"), b"s\n".to_vec(), 1).unwrap();
        let to = At::new(PlaceId::LOCAL, "/nowhere/x");
        PlaceFs::set_mismatch_trap(true);
        let path = catch_unwind(AssertUnwindSafe(|| local.is_dir(&foreign)));
        let doc = catch_unwind(AssertUnwindSafe(|| {
            local.save_doc(&mut server_doc, PlaceSave::As(&to))
        }));
        // A file operation too (the retired fence's `trap_mode_panics_on_a_file_operation`):
        // a server path that names a local folder panics before anything is created there.
        let dir = tempfile::tempdir().unwrap();
        let made = dir.path().join("new.txt");
        let op = catch_unwind(AssertUnwindSafe(|| {
            local.create_file(&At::new(PlaceId(2), &made))
        }));
        PlaceFs::set_mismatch_trap(false);
        let text = |r: Box<dyn std::any::Any + Send>| r.downcast_ref::<String>().cloned();
        let msg = text(path.unwrap_err()).unwrap_or_default();
        assert!(msg.contains("place mismatch: /srv/x of place 2"), "{msg}");
        let msg = text(op.unwrap_err()).unwrap_or_default();
        assert!(msg.contains("place mismatch:"), "{msg}");
        assert!(!made.exists());
        let msg = text(doc.unwrap_err()).unwrap_or_default();
        assert!(msg.contains("place mismatch: a External document"), "{msg}");
        // Disarmed again: refusals, not panics.
        assert!(!local.is_dir(&foreign));
        assert!(local.save_doc(&mut server_doc, PlaceSave::As(&to)).is_err());
    }
}
