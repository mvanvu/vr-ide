//! The workspace: the project folders (roots) one window holds (D226, spec W).
//!
//! Roots are kept in the order they were added; the first one is the primary root (the
//! explorer tree until it shows every root, the fallback of the active-root rule). Each
//! root has a display name, its folder name, disambiguated with the parent folder when two
//! roots share it. Roots are never nested: a folder inside (or around) a root is refused by
//! `add` (D-WS2-2: the window never asks to replace a root, which would move the sessions
//! running in it). The same folder twice (also through a link) is a duplicate.

use std::fmt;
use std::path::{Path, PathBuf};

use vr_config::RecentWorkspace;
use vr_core::DiskVersion;
use vr_core::place::{At, LocalPath, PlaceId};

/// Stable identity of a root while it is in the workspace (names can change when roots are
/// added or removed). Carries its place, so roots of two places never share an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RootId {
    place: PlaceId,
    n: u32,
}

impl RootId {
    pub fn place(self) -> PlaceId {
        self.place
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub id: RootId,
    /// Absolute; canonical when the folder existed when it was added. On the root's place, so
    /// never read as a bare path of any place: [`Root::at`], [`Root::local`] /
    /// [`Root::local_path`] (this machine) or [`Root::on`] (handed back to its own place).
    path: PathBuf,
    /// Display name (`api`, or `api (work)` when another root is also called `api`).
    pub name: String,
}

impl Root {
    /// The folder on its place.
    pub fn at(&self) -> At {
        At::new(self.id.place, self.path.clone())
    }

    /// The folder as a local disk path; `None` for a server folder.
    pub fn local(&self) -> Option<LocalPath> {
        self.at().local()
    }

    /// [`Root::local`] without the copy: the folder on this machine's disk, `None` for a
    /// server folder.
    pub fn local_path(&self) -> Option<&Path> {
        self.id.place.is_local().then_some(self.path.as_path())
    }

    /// The folder's path when the root is on `place`, `None` for a root of another place
    /// ([`At::on`] without the copy). Only to hand the folder back to that same place (its
    /// server, its git, its section), so each call in vr-ide is an `own-place` exception of
    /// the place audit like `At::on`.
    pub fn on(&self, place: PlaceId) -> Option<&Path> {
        (self.id.place == place).then_some(self.path.as_path())
    }

    /// The folder is gone (deleted or unmounted since it was added); it stays listed and
    /// removable. A server folder is never looked up on this disk: its server reports it
    /// (`false` here).
    pub fn missing(&self) -> bool {
        let Some(local) = self.local() else {
            return false;
        };
        // place: guarded (refresh_root_info asks the server in a remote window)
        !local.as_path().is_dir()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceError {
    NotFound(PathBuf),
    NotADirectory(PathBuf),
    Io(PathBuf, String),
    /// The folder is already a root (named `root`).
    Duplicate {
        path: PathBuf,
        root: String,
    },
    /// The folder is inside the root `root`.
    Nested {
        path: PathBuf,
        root: String,
    },
    /// The folder holds the root `root`.
    Contains {
        path: PathBuf,
        root: String,
    },
    /// A workspace keeps at least one root.
    LastRoot,
    UnknownRoot,
    /// Nothing was given to open: no path, or none that could be taken.
    NoFolder,
    /// A workspace file could not be read or written.
    File(String),
    /// The folder's path is not valid UTF-8: workspace files and the recent list (TOML)
    /// cannot hold it, so it would come back as a different, missing folder.
    NotUtf8(PathBuf),
    /// `/ws open` was given something that is neither a folder nor a `.vr-workspace` file.
    NotAWorkspace(PathBuf),
    /// The path is, or is under, a private folder (a folder older versions kept credentials in): never opened.
    Private(PathBuf),
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "{} does not exist", p.display()),
            Self::NotADirectory(p) => write!(f, "{} is not a folder", p.display()),
            Self::Io(p, e) => write!(f, "cannot access {}: {e}", p.display()),
            Self::Duplicate { path, root } => {
                write!(f, "{} is already in the workspace ({root})", path.display())
            }
            Self::Nested { path, root } => write!(
                f,
                "{} is inside the workspace folder {root}; nested folders are not added",
                path.display()
            ),
            Self::Contains { path, root } => write!(
                f,
                "{} contains the workspace folder {root}; nested folders are not added",
                path.display()
            ),
            Self::LastRoot => write!(f, "the last folder of the workspace cannot be removed"),
            Self::UnknownRoot => write!(f, "that folder is no longer in the workspace"),
            Self::NoFolder => write!(f, "no folder to open"),
            Self::File(m) => f.write_str(m),
            Self::NotUtf8(p) => write!(
                f,
                "{} has a name that is not UTF-8; vr-ide cannot keep it in a workspace",
                p.display()
            ),
            Self::Private(p) => write!(f, "private folder: {} cannot be opened", p.display()),
            Self::NotAWorkspace(p) => {
                write!(f, "{} is not a folder or a .vr-workspace file", p.display())
            }
        }
    }
}

impl WorkspaceError {
    /// The text shown in the UI, in `lang`; `Display` stays English for logs.
    pub fn message(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::tf;
        match self {
            Self::NotFound(p) => tf(lang, "wserr.not_found", &[("path", &p.display())]),
            Self::NotADirectory(p) => tf(lang, "wserr.not_dir", &[("path", &p.display())]),
            Self::Io(p, e) => tf(lang, "wserr.io", &[("path", &p.display()), ("error", e)]),
            Self::Duplicate { path, root } => tf(
                lang,
                "wserr.duplicate",
                &[("path", &path.display()), ("root", root)],
            ),
            Self::Nested { path, root } => tf(
                lang,
                "wserr.nested",
                &[("path", &path.display()), ("root", root)],
            ),
            Self::Contains { path, root } => tf(
                lang,
                "wserr.contains",
                &[("path", &path.display()), ("root", root)],
            ),
            Self::LastRoot => tf(lang, "wserr.last_root", &[]),
            Self::UnknownRoot => tf(lang, "wserr.unknown_root", &[]),
            Self::NoFolder => tf(lang, "wserr.no_folder", &[]),
            Self::File(m) => m.clone(),
            Self::NotUtf8(p) => tf(lang, "wserr.not_utf8", &[("path", &p.display())]),
            Self::Private(p) => tf(lang, "wserr.private", &[("path", &p.display())]),
            Self::NotAWorkspace(p) => tf(lang, "wserr.not_workspace", &[("path", &p.display())]),
        }
    }
}

impl std::error::Error for WorkspaceError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// The machine every root is on; fixed for the workspace's life.
    place: PlaceId,
    roots: Vec<Root>,
    next_id: u32,
    /// The `.vr-workspace` file the roots came from or were last saved to.
    file: Option<PathBuf>,
    /// The version of `file` read or written then: a save onto it replaces only this one
    /// (D244), so another window's save or a hand edit is never lost.
    file_version: Option<DiskVersion>,
}

impl Workspace {
    /// No folder at all (D1: a `--session` start without a saved session): the welcome
    /// screen until a folder is added or a workspace opened.
    pub fn empty() -> Workspace {
        Workspace::empty_in(PlaceId::LOCAL)
    }

    /// No folder yet, on `place` (an SSH workspace's roots are added by its server picker).
    pub fn empty_in(place: PlaceId) -> Workspace {
        Workspace {
            place,
            roots: Vec::new(),
            next_id: 0,
            file: None,
            file_version: None,
        }
    }

    pub fn place(&self) -> PlaceId {
        self.place
    }

    fn next_root_id(&mut self) -> RootId {
        let id = RootId {
            place: self.place,
            n: self.next_id,
        };
        self.next_id += 1;
        id
    }

    /// One root, taken as given (today's single project root).
    pub fn single(path: PathBuf) -> Workspace {
        let mut ws = Workspace::empty();
        ws.push(path);
        ws
    }

    /// Roots from a list of folders, in order. Folders that are nested in (or hold) an
    /// earlier one, or repeat it, are left out and returned as errors; a folder that does
    /// not exist is kept (shown as missing). `Err` when no folder is left.
    pub fn from_paths(
        paths: &[PathBuf],
    ) -> Result<(Workspace, Vec<WorkspaceError>), WorkspaceError> {
        let mut ws: Option<Workspace> = None;
        let mut refused = Vec::new();
        for p in paths {
            let p = real(&normalize(p));
            match &mut ws {
                None => ws = Some(Workspace::single(p)),
                Some(w) => {
                    if let Err(e) = w.check(&p) {
                        refused.push(e);
                    } else {
                        w.push(p);
                    }
                }
            }
        }
        let ws = ws.ok_or(WorkspaceError::NoFolder)?;
        Ok((ws, refused))
    }

    /// Roots of the workspace file `file` (see [`Workspace::from_paths`]). A `LocalPath`: the
    /// caller, which knows the place the path was given for, decides it is on this disk.
    pub fn from_file(file: &LocalPath) -> Result<(Workspace, Vec<WorkspaceError>), WorkspaceError> {
        // place: local (a LocalPath, made where the path's place is known)
        // Taken before the read: a change after it is a later version, and a save refuses it.
        let version = DiskVersion::of_local(file).ok();
        let path = file.as_path();
        let paths =
            vr_config::read_workspace(path).map_err(|e| WorkspaceError::File(e.to_string()))?;
        let (mut ws, refused) = Workspace::from_paths(&paths)?;
        ws.file = Some(real(path));
        ws.file_version = version;
        Ok((ws, refused))
    }

    /// What `/ws open` opens at `path`: a folder alone (links resolved, it must exist), or
    /// the roots of a `.vr-workspace` file. Anything else is refused. It stats: run it off
    /// the UI thread.
    pub fn from_folder_or_file(
        file: &LocalPath,
    ) -> Result<(Workspace, Vec<WorkspaceError>), WorkspaceError> {
        let path = file.as_path();
        // place: local (a LocalPath: /ws open names a folder of this disk)
        match std::fs::metadata(path) {
            // place: local (a LocalPath: /ws open names a folder of this disk)
            Ok(m) if m.is_dir() => {
                let canon = Workspace::check_folder(path, &[])?;
                Ok((Workspace::single(canon), Vec::new()))
            }
            // The workspace-file read keeps its own refusals (missing, FIFO, too big, bad TOML).
            _ if vr_config::is_workspace_file(path) => Workspace::from_file(file),
            Ok(_) => Err(WorkspaceError::NotAWorkspace(path.to_path_buf())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(WorkspaceError::NotFound(path.to_path_buf()))
            }
            Err(e) => Err(WorkspaceError::Io(path.to_path_buf(), e.to_string())),
        }
    }

    pub fn roots(&self) -> &[Root] {
        &self.roots
    }

    /// The first root; `None` while the workspace has no folder.
    pub fn primary(&self) -> Option<&Root> {
        self.roots.first()
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// More than one root: paths are shown as `root-name/relative/path`.
    pub fn is_multi(&self) -> bool {
        self.roots.len() > 1
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The version of [`Workspace::file`] last read or written (see `file_version`).
    pub fn file_version(&self) -> Option<&DiskVersion> {
        self.file_version.as_ref()
    }

    /// Sets the file with an unknown version: a save onto it then refuses until it is read or
    /// written again.
    pub fn set_file(&mut self, file: Option<PathBuf>) {
        self.file = file;
        self.file_version = None;
    }

    /// Sets the file and the version of it just read or written.
    pub fn set_file_with_version(&mut self, file: PathBuf, version: Option<DiskVersion>) {
        self.file = Some(file);
        self.file_version = version;
    }

    pub fn get(&self, id: RootId) -> Option<&Root> {
        self.roots.iter().find(|r| r.id == id)
    }

    /// The root folders in order, whatever the place: tests only. Code takes
    /// [`Workspace::local_paths`] (this disk) or [`Workspace::on`] (handed back to its place).
    #[cfg(test)]
    pub fn paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    /// The root folders in order as paths of this disk ([`Root::local_path`] of each): a
    /// server workspace gives none, so a server path never comes out of it as a local one.
    pub fn local_paths(&self) -> Vec<PathBuf> {
        self.roots
            .iter()
            .filter_map(|r| r.local_path().map(Path::to_path_buf))
            .collect()
    }

    /// The root folders in order when the workspace is `place`'s, none for another place
    /// ([`Root::on`] of each). Only to hand them back to that same place (its server, its
    /// git, its section, a lexical check against its own paths): like `At::on`, each call in
    /// vr-ide is a counted `own-place` exception of the place audit.
    pub fn on(&self, place: PlaceId) -> Vec<PathBuf> {
        if self.place != place {
            return Vec::new();
        }
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    /// Adds the existing folder `path` (links resolved) as the last root.
    pub fn add(&mut self, path: &Path) -> Result<RootId, WorkspaceError> {
        let canon = Workspace::check_folder(path, &self.local_named_paths())?;
        self.add_checked(canon)
    }

    /// The roots of this disk as `(path, name)`, for [`Workspace::check_folder`] on another
    /// thread; a server workspace gives none (its adds are checked by its server).
    pub fn local_named_paths(&self) -> Vec<(PathBuf, String)> {
        self.roots
            .iter()
            .filter_map(|r| Some((r.local_path()?.to_path_buf(), r.name.clone())))
            .collect()
    }

    /// The part of [`Workspace::add`] that asks the file system (it can hang on a dead
    /// mount, so Add Folder runs it off the UI thread): `path` must be a folder; returns it
    /// with links resolved, refused when it repeats, sits in or holds one of `roots`.
    pub fn check_folder(
        path: &Path,
        roots: &[(PathBuf, String)],
    ) -> Result<PathBuf, WorkspaceError> {
        if path.to_str().is_none() {
            return Err(WorkspaceError::NotUtf8(path.to_path_buf()));
        }
        // place: guarded (remote adds go to the helper)
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(WorkspaceError::NotFound(path.to_path_buf()));
            }
            Err(e) => return Err(WorkspaceError::Io(path.to_path_buf(), e.to_string())),
        };
        // place: guarded (remote adds go to the helper)
        if !meta.is_dir() {
            return Err(WorkspaceError::NotADirectory(path.to_path_buf()));
        }
        let canon = path
            // place: guarded (remote adds go to the helper)
            .canonicalize()
            .map_err(|e| WorkspaceError::Io(path.to_path_buf(), e.to_string()))?;
        if canon.to_str().is_none() {
            return Err(WorkspaceError::NotUtf8(canon));
        }
        check_against(&canon, roots.iter().map(|(p, n)| (real(p), n.as_str())))?;
        Ok(canon)
    }

    /// Adds `canon` (from [`Workspace::check_folder`]) without touching the file system: the
    /// roots may have changed since the check, so it is checked again against them as stored.
    pub fn add_checked(&mut self, canon: PathBuf) -> Result<RootId, WorkspaceError> {
        check_against(
            &canon,
            self.roots.iter().map(|r| (r.path.clone(), r.name.as_str())),
        )?;
        Ok(self.push(canon))
    }

    /// Test setup only (no add path replaces roots): the roots `canon` sits in or holds,
    /// compared as stored. Empty for a repeat or an unrelated folder.
    #[cfg(test)]
    pub fn overlapping(&self, canon: &Path) -> Vec<&Root> {
        self.roots
            .iter()
            .filter(|r| {
                r.path != canon && (canon.starts_with(&r.path) || r.path.starts_with(canon))
            })
            .collect()
    }

    /// Test setup only (no add path replaces roots): puts `canon` in place of the roots it
    /// sits in or holds, at the position of the first of them; the other roots keep their order.
    /// A repeat is still refused, and a folder that overlaps no root is simply added.
    #[cfg(test)]
    pub fn replace_nested(&mut self, canon: PathBuf) -> Result<RootId, WorkspaceError> {
        if let Some(r) = self.roots.iter().find(|r| r.path == canon) {
            return Err(WorkspaceError::Duplicate {
                path: canon,
                root: r.name.clone(),
            });
        }
        let gone: Vec<RootId> = self.overlapping(&canon).iter().map(|r| r.id).collect();
        let Some(at) = self.roots.iter().position(|r| gone.contains(&r.id)) else {
            return Ok(self.push(canon));
        };
        self.roots.retain(|r| !gone.contains(&r.id));
        let id = self.next_root_id();
        self.roots.insert(
            at,
            Root {
                id,
                path: canon,
                name: String::new(),
            },
        );
        self.rename();
        Ok(id)
    }

    /// The first root of this disk whose path is not valid UTF-8: a local workspace file or
    /// the local recent list cannot hold it (TOML strings are UTF-8). A server workspace
    /// gives none (it is never written to either).
    pub fn non_utf8_root(&self) -> Option<&Path> {
        self.roots
            .iter()
            .filter_map(Root::local_path)
            .find(|p| p.to_str().is_none())
    }

    /// Removes a root (nothing on disk is touched). The last root stays.
    pub fn remove(&mut self, id: RootId) -> Result<Root, WorkspaceError> {
        let i = self
            .roots
            .iter()
            .position(|r| r.id == id)
            .ok_or(WorkspaceError::UnknownRoot)?;
        if self.roots.len() == 1 {
            return Err(WorkspaceError::LastRoot);
        }
        let root = self.roots.remove(i);
        self.rename();
        Ok(root)
    }

    /// The root `p` is in (lexically: `p` as the app resolves paths).
    pub fn root_of(&self, p: &Path) -> Option<&Root> {
        self.roots.iter().find(|r| p.starts_with(&r.path))
    }

    /// The active-root rule: the root of the active file, else the first root whose folder
    /// exists (the first root when all are gone). Stats roots only without an active file in
    /// a root, and only up to the first one found; callers act on it (a terminal spawn, a
    /// typed path), never a frame. `None` only while the workspace has no folder.
    pub fn active_root(&self, active_file: Option<&Path>) -> Option<&Root> {
        self.active_root_by(active_file, Root::missing)
    }

    /// [`Workspace::active_root`] with `missing` telling which roots are gone (a remote window
    /// asks the server's last answer instead of this disk).
    pub fn active_root_by(
        &self,
        active_file: Option<&Path>,
        missing: impl Fn(&Root) -> bool,
    ) -> Option<&Root> {
        active_file
            .and_then(|p| self.root_of(p))
            .or_else(|| self.roots.iter().find(|r| !missing(r)))
            .or_else(|| self.primary())
    }

    /// `p` for display: relative to the root (one root, as before), `root-name/relative`
    /// with several roots, the full path outside every root.
    pub fn display_path(&self, p: &Path) -> String {
        if let (false, Some(root)) = (self.is_multi(), self.primary()) {
            return p
                .strip_prefix(&root.path)
                .unwrap_or(p)
                .display()
                .to_string();
        }
        match self.root_of(p) {
            Some(r) => {
                let rel = p.strip_prefix(&r.path).unwrap_or(p);
                if rel.as_os_str().is_empty() {
                    r.name.clone()
                } else {
                    format!("{}/{}", r.name, rel.display())
                }
            }
            None => p.display().to_string(),
        }
    }

    /// What the window is called: the root's path (one root), the workspace file's name, or
    /// the root names; empty without a folder.
    pub fn label(&self) -> String {
        if let Some(stem) = self.file.as_deref().and_then(Path::file_stem) {
            return stem.to_string_lossy().into_owned();
        }
        if let (false, Some(root)) = (self.is_multi(), self.primary()) {
            return root.path.display().to_string();
        }
        let names: Vec<&str> = self.roots.iter().map(|r| r.name.as_str()).collect();
        names.join(", ")
    }

    /// This workspace as an entry of the recent list.
    pub fn recent_entry(&self) -> RecentWorkspace {
        RecentWorkspace {
            file: self.file.clone(),
            roots: self.local_paths(),
        }
    }

    /// The text of a `.vr-workspace` file at `file` listing the roots (of this disk).
    pub fn to_toml(&self, file: &Path) -> String {
        vr_config::format_workspace(file, &self.local_paths())
    }

    /// Refuses `path` (canonical) when it repeats, sits in or holds a root.
    fn check(&self, path: &Path) -> Result<(), WorkspaceError> {
        // Server roots are compared as stored: their links are not resolved on this disk.
        let local = self.place.is_local();
        check_against(
            path,
            self.roots.iter().map(|r| {
                let p = if local { real(&r.path) } else { r.path.clone() };
                (p, r.name.as_str())
            }),
        )
    }

    fn push(&mut self, path: PathBuf) -> RootId {
        let id = self.next_root_id();
        self.roots.push(Root {
            id,
            path,
            name: String::new(),
        });
        self.rename();
        id
    }

    /// Display names: the folder name; `name (parent)` when roots share it; a number after
    /// that when the parents are the same too. Names never contain '/', so a shown path
    /// `name/relative` splits back unambiguously.
    fn rename(&mut self) {
        let base = |p: &Path| {
            p.file_name()
                .map_or_else(
                    || p.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
                .replace('/', "_")
        };
        let bases: Vec<String> = self.roots.iter().map(|r| base(&r.path)).collect();
        let mut names: Vec<String> = Vec::with_capacity(bases.len());
        for (i, r) in self.roots.iter().enumerate() {
            let shared = bases.iter().filter(|b| **b == bases[i]).count() > 1;
            let mut name = if shared {
                let parent = r.path.parent().map(base).unwrap_or_default();
                format!("{} ({parent})", bases[i])
            } else {
                bases[i].clone()
            };
            let mut n = 2;
            let first = name.clone();
            while names.contains(&name) {
                name = format!("{first} {n}");
                n += 1;
            }
            names.push(name);
        }
        for (r, n) in self.roots.iter_mut().zip(names) {
            r.name = n;
        }
    }
}

/// `p` with `.` removed and `..` applied lexically.
pub fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Refuses `path` when it is one of `roots` (`(path, name)`, compared as given), sits in
/// one or holds one. Also the rule for an SSH place's opened folders
/// (`remote::distinct_folders`), which are server paths and never canonicalized here.
pub(crate) fn check_against<'a>(
    path: &Path,
    roots: impl Iterator<Item = (PathBuf, &'a str)>,
) -> Result<(), WorkspaceError> {
    for (root, name) in roots {
        let (path_buf, root_name) = (path.to_path_buf(), name.to_string());
        if path == root {
            return Err(WorkspaceError::Duplicate {
                path: path_buf,
                root: root_name,
            });
        }
        if path.starts_with(&root) {
            return Err(WorkspaceError::Nested {
                path: path_buf,
                root: root_name,
            });
        }
        if root.starts_with(path) {
            return Err(WorkspaceError::Contains {
                path: path_buf,
                root: root_name,
            });
        }
    }
    Ok(())
}

/// `p` with links resolved when it exists, else as given.
fn real(p: &Path) -> PathBuf {
    // place: guarded (local workspaces only)
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// `p` as a path of this disk: tests that make local files and documents directly (vr-core's
/// typed `Document::open_local` and `DiskVersion::of_local` take nothing else).
#[cfg(test)]
pub(crate) fn test_local(p: impl Into<PathBuf>) -> LocalPath {
    At::new(PlaceId::LOCAL, p).local().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        (d, base)
    }

    fn mkdir(p: &Path) -> PathBuf {
        std::fs::create_dir_all(p).unwrap();
        p.to_path_buf()
    }

    fn names(ws: &Workspace) -> Vec<&str> {
        ws.roots().iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn roots_are_named_and_disambiguated_with_the_parent() {
        let (_d, base) = tmp();
        let mut ws = Workspace::single(mkdir(&base.join("work/api")));
        assert_eq!(names(&ws), ["api"]);
        ws.add(&mkdir(&base.join("web"))).unwrap();
        let other = ws.add(&mkdir(&base.join("old/api"))).unwrap();
        assert_eq!(names(&ws), ["api (work)", "web", "api (old)"]);
        ws.add(&mkdir(&base.join("x/old/api"))).unwrap();
        assert_eq!(
            names(&ws),
            ["api (work)", "web", "api (old)", "api (old) 2"]
        );
        // Removing a root renames the others back.
        ws.remove(other).unwrap();
        let last = ws.roots()[2].id;
        ws.remove(last).unwrap();
        assert_eq!(names(&ws), ["api", "web"]);
    }

    #[test]
    fn nested_duplicate_and_linked_roots_are_refused() {
        let (_d, base) = tmp();
        let a = mkdir(&base.join("a"));
        let mut ws = Workspace::single(a.clone());
        assert!(matches!(ws.add(&a), Err(WorkspaceError::Duplicate { .. })));
        assert!(matches!(
            ws.add(&base.join("a/./")),
            Err(WorkspaceError::Duplicate { .. })
        ));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&a, base.join("link")).unwrap();
            assert!(matches!(
                ws.add(&base.join("link")),
                Err(WorkspaceError::Duplicate { .. })
            ));
        }
        let e = ws.add(&mkdir(&base.join("a/inner"))).unwrap_err();
        assert!(matches!(e, WorkspaceError::Nested { .. }), "{e:?}");
        assert!(e.to_string().contains("nested"), "{e}");
        assert!(matches!(
            ws.add(&base),
            Err(WorkspaceError::Contains { .. })
        ));
        std::fs::write(base.join("f.txt"), "x").unwrap();
        assert!(matches!(
            ws.add(&base.join("f.txt")),
            Err(WorkspaceError::NotADirectory(_))
        ));
        assert!(matches!(
            ws.add(&base.join("none")),
            Err(WorkspaceError::NotFound(_))
        ));
        // A sibling whose name starts like the root is not nested.
        ws.add(&mkdir(&base.join("ab"))).unwrap();
        assert_eq!(ws.len(), 2);
        // The last root stays.
        let (a_id, ab_id) = (ws.roots()[0].id, ws.roots()[1].id);
        ws.remove(a_id).unwrap();
        assert_eq!(ws.remove(ab_id), Err(WorkspaceError::LastRoot));
        assert_eq!(ws.remove(a_id), Err(WorkspaceError::UnknownRoot));
    }

    #[test]
    fn display_path_and_active_root() {
        let (_d, base) = tmp();
        let (a, b) = (mkdir(&base.join("a")), mkdir(&base.join("b")));
        let mut ws = Workspace::single(a.clone());
        // One root: relative, as before.
        assert_eq!(ws.display_path(&a.join("src/x.rs")), "src/x.rs");
        assert_eq!(ws.display_path(Path::new("/etc/hosts")), "/etc/hosts");
        assert_eq!(ws.label(), a.display().to_string());
        ws.add(&b).unwrap();
        assert_eq!(ws.display_path(&a.join("src/x.rs")), "a/src/x.rs");
        assert_eq!(ws.display_path(&b.join("y.rs")), "b/y.rs");
        assert_eq!(ws.display_path(&b), "b");
        assert_eq!(ws.display_path(Path::new("/etc/hosts")), "/etc/hosts");
        assert_eq!(ws.label(), "a, b");
        assert_eq!(ws.active_root(Some(&b.join("y.rs"))).unwrap().path, b);
        assert_eq!(
            ws.active_root(Some(Path::new("/etc/hosts"))).unwrap().path,
            a
        );
        assert_eq!(ws.active_root(None).unwrap().path, a);
    }

    /// AC-1: a workspace with no folder answers every question without a root.
    #[test]
    fn an_empty_workspace_has_no_primary_or_active_root() {
        let (_d, base) = tmp();
        let mut ws = Workspace::empty();
        assert!(ws.is_empty() && !ws.is_multi());
        assert!(ws.primary().is_none());
        assert!(ws.active_root(None).is_none());
        assert!(ws.active_root(Some(Path::new("/etc/hosts"))).is_none());
        assert_eq!(ws.display_path(Path::new("/etc/hosts")), "/etc/hosts");
        assert_eq!(ws.label(), "");
        assert!(ws.paths().is_empty());
        assert!(ws.recent_entry().roots.is_empty());
        // The first folder added becomes the primary root.
        let a = mkdir(&base.join("a"));
        ws.add(&a).unwrap();
        assert_eq!(ws.primary().map(|r| r.path.clone()), Some(a.clone()));
        assert_eq!(ws.active_root(None).map(|r| r.path.clone()), Some(a));
    }

    #[test]
    fn from_paths_keeps_missing_roots_and_reports_refused_ones() {
        let (_d, base) = tmp();
        let a = mkdir(&base.join("a"));
        let gone = base.join("gone");
        let (ws, refused) =
            Workspace::from_paths(&[a.clone(), a.join("sub"), gone.clone(), a.clone()]).unwrap();
        assert_eq!(ws.paths(), [a.clone(), gone.clone()]);
        assert!(ws.roots()[1].missing() && !ws.roots()[0].missing());
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(Workspace::from_paths(&[]).is_err());

        // A workspace file round trip, relative inside its folder.
        let file = base.join("team.vr-workspace");
        std::fs::write(&file, ws.to_toml(&file)).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("\"a\"") && text.contains("\"gone\""),
            "{text}"
        );
        let (back, refused) = Workspace::from_file(&test_local(&file)).unwrap();
        assert!(refused.is_empty());
        assert_eq!(back.paths(), ws.paths());
        assert_eq!(back.file(), Some(file.as_path()));
        assert_eq!(back.label(), "team");
        assert_eq!(
            back.recent_entry(),
            RecentWorkspace {
                file: Some(file.clone()),
                roots: vec![a, gone]
            }
        );
        assert!(Workspace::from_file(&test_local(base.join("none.vr-workspace"))).is_err());
    }

    /// D31: a nested folder takes its root's place, a holding one replaces every root in it
    /// at the first one's place; a repeat is refused and an unrelated folder is appended.
    #[test]
    fn replace_nested_swaps_overlapping_roots_in_place() {
        let (_d, base) = tmp();
        let a = mkdir(&base.join("x/a"));
        let o = mkdir(&base.join("o"));
        let b = mkdir(&base.join("x/b"));
        let sub = mkdir(&base.join("x/a/sub"));
        let (mut ws, _) = Workspace::from_paths(&[a.clone(), o.clone(), b.clone()]).unwrap();

        assert_eq!(ws.overlapping(&sub).len(), 1);
        let id = ws.replace_nested(sub.clone()).unwrap();
        assert_eq!(ws.paths(), [sub.clone(), o.clone(), b.clone()]);
        assert_eq!(ws.get(id).unwrap().name, "sub");

        let x = base.join("x");
        let names: Vec<&str> = ws.overlapping(&x).iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["sub", "b"]);
        ws.replace_nested(x.clone()).unwrap();
        assert_eq!(ws.paths(), [x.clone(), o.clone()]);

        assert!(matches!(
            ws.replace_nested(o.clone()),
            Err(WorkspaceError::Duplicate { .. })
        ));
        let lone = mkdir(&base.join("lone"));
        assert!(ws.overlapping(&lone).is_empty());
        ws.replace_nested(lone.clone()).unwrap();
        assert_eq!(ws.paths(), [x, o, lone]);
    }
}
