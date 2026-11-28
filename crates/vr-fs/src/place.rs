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
use std::sync::mpsc::Sender;

use vr_core::{
    DiskState, DiskVersion, DocError, Document, FsEvent, OwnWrites, Saved, WatchError, Watcher,
    fence,
};

use crate::ops::{self, BatchResult, FsOpError, SystemTrash, Trash};
use crate::tree::{Node, Tree};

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
/// (a remote path never names a local file, see the fence in `vr_core::fence`).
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
        Document::open(path, max_highlight)
    }

    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
        match how {
            SaveHow::Checked => doc.save(),
            SaveHow::OverwriteSeen(seen) => doc.save_overwrite_seen(local_seen(seen)?),
            SaveHow::As(p) => doc.save_as(p),
            SaveHow::AsSeen(p, seen) => doc.save_as_seen(p, local_seen(seen)?),
        }
    }

    fn seen(&self, path: &Path) -> Result<Seen, DocError> {
        DiskVersion::of_path(path).map(Seen::local)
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
        // A refused path is reported as "not a folder" without a stat.
        fence::check_resolved(p).is_ok() && p.is_dir()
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

#[cfg(test)]
mod tests {
    //! The conformance suite on `LocalFs`, plus what only the local place does. Unit tests
    //! never arm the fence (`tests/fence.rs` does, in its own process).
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
        assert_eq!(local.as_local(), Some(&DiskVersion::of_path(&p).unwrap()));
        assert_eq!(local.as_remote(), None);
        let remote = Seen::remote(b"secret-ish".to_vec());
        assert_eq!(remote.as_remote(), Some(b"secret-ish".as_slice()));
        assert_eq!(remote.as_local(), None);
        assert_eq!(format!("{remote:?}"), "Seen::Remote(10 bytes)");
        assert_ne!(local, remote);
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
}
