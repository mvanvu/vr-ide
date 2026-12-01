//! Explorer panel state and the `explorer.*`, `file.goto` and `focus.cycle` commands
//! (AC-1, AC-8, AC-9). Rendering is in `ui::explorer`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use vr_core::place::At;
use vr_fs::{LocalFs, Node, NodeKind, PlaceFs, PlaceKind, Tree, WorkspaceFs};

use super::dialog::{DialogAction, reopen_with_error};
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus};
use crate::places::PlaceId;
use crate::ui::dialog::{ConfirmDialog, DialogWidget, PromptDialog};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "explorer.toggle",
        title: "Explorer: Toggle",
        run: toggle,
    },
    CommandSpec {
        name: "explorer.toggle_focus",
        title: "Explorer: Toggle and Focus",
        run: toggle_focus,
    },
    CommandSpec {
        name: "explorer.focus",
        title: "Explorer: Focus",
        run: focus,
    },
    CommandSpec {
        name: "explorer.reveal",
        title: "Explorer: Reveal Active File",
        run: reveal,
    },
    CommandSpec {
        name: "explorer.new",
        title: "Explorer: New File or Folder",
        run: new_entry,
    },
    CommandSpec {
        name: "explorer.new_file",
        title: "Explorer: New File",
        run: new_file,
    },
    CommandSpec {
        name: "explorer.new_folder",
        title: "Explorer: New Folder",
        run: new_folder,
    },
    CommandSpec {
        name: "explorer.rename",
        title: "Explorer: Rename",
        run: rename,
    },
    CommandSpec {
        name: "explorer.copy",
        title: "Explorer: Copy",
        run: copy,
    },
    CommandSpec {
        name: "explorer.cut",
        title: "Explorer: Cut",
        run: cut,
    },
    CommandSpec {
        name: "explorer.paste",
        title: "Explorer: Paste",
        run: paste,
    },
    CommandSpec {
        name: "explorer.move",
        title: "Explorer: Move",
        run: move_selection,
    },
    CommandSpec {
        name: "explorer.delete",
        title: "Explorer: Delete",
        run: delete,
    },
    CommandSpec {
        name: "explorer.search_folder",
        title: "Explorer: Search in Folder",
        run: search_folder,
    },
    CommandSpec {
        name: "explorer.replace_folder",
        title: "Explorer: Replace in Folder",
        run: replace_folder,
    },
    CommandSpec {
        name: "explorer.toggle_ignored",
        title: "Explorer: Toggle Ignored Files",
        run: toggle_ignored,
    },
    CommandSpec {
        name: "explorer.toggle_hidden",
        title: "Explorer: Toggle Hidden Files",
        run: toggle_hidden,
    },
    CommandSpec {
        name: "file.goto",
        title: "Go to File",
        run: goto_file,
    },
    CommandSpec {
        name: "focus.cycle",
        title: "Focus Next Part",
        run: focus_cycle,
    },
];

/// One visible line of the explorer. Each workspace root is a row of depth 0 (W-2); its
/// children have depth 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub kind: NodeKind,
    pub ignored: bool,
    pub depth: usize,
    /// A root row: its display name (D240).
    pub label: Option<String>,
    /// A root row whose folder is gone (listed so it can be removed).
    pub missing: bool,
    /// The placeholder under a folder whose listing is on its way (remote window): drawn as
    /// "reading…" and never acted on.
    pub reading: bool,
    /// A link on the server (remote window): shown with its own mark and never expanded,
    /// whatever it points at (SEC-R12: the helper decides what lies inside the root).
    pub link: bool,
    /// The place the row's path is on (plan ssh-ws §1): the same path in two sections is two
    /// rows of two places, never one.
    pub place: PlaceId,
    /// The header row of an SSH section (`SSH: <target>` and its x button); its `path` names
    /// no file.
    pub header: bool,
    /// A header whose place is disconnected: Enter or a click reconnects it.
    pub offline: bool,
    /// The line under a disconnected section's header that says so (a `header` row too, so
    /// it is acted on as the header: Enter or a click reconnects; it has no x button).
    pub status: bool,
}

/// A workspace root as the explorer shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerRoot {
    pub path: PathBuf,
    pub name: String,
    /// Its folder was not found the last time it was read (never a stat per frame).
    pub missing: bool,
}

impl Row {
    /// A folder the user can open in place (a server link never is).
    pub fn expandable(&self) -> bool {
        self.kind.is_expandable() && !self.link && !self.reading && !self.header
    }

    /// The row's path on its place.
    pub fn at(&self) -> At {
        At::new(self.place, self.path.clone())
    }

    pub fn name(&self) -> String {
        if let Some(l) = &self.label {
            return l.clone();
        }
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

/// The file system the explorer lists: LOCAL's [`crate::places::Places::local_fs`], kept in step by [`attach`].
#[derive(Clone)]
pub struct ExplorerFs(
    pub Arc<dyn WorkspaceFs>,
    pub Option<vr_remote::remote::Remote>,
);

impl std::fmt::Debug for ExplorerFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ExplorerFs({:?})", self.0.kind())
    }
}

/// What an SSH section's tree lists through: its own place's file system, `None` while the
/// place is disconnected (nothing is listed then), and the connection for the by-name check
/// of an empty root.
#[derive(Clone)]
struct SectionFs {
    fs: Option<PlaceFs>,
    remote: Option<vr_remote::remote::Remote>,
}

impl std::fmt::Debug for SectionFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SectionFs({:?})", self.fs)
    }
}

/// An SSH place of the window other than the one the window's own folders are on (plan
/// ssh-ws §1/§2): a header row `SSH: <target>` with its x button, then its folders. Its tree
/// keeps its own expanded folders, listings and pending reads and lists only through its
/// place's `PlaceFs`, so the same path on two places never shares state (SEC-S2).
#[derive(Debug, Clone)]
pub struct Section {
    pub place: PlaceId,
    /// `SSH: <target>`, the validated target made visible (SEC-S8); never the server's word.
    pub title: String,
    /// The place has a connection; a disconnected one lists nothing.
    pub live: bool,
    pub tree: Explorer,
}

impl Section {
    fn header_row(&self) -> Row {
        Row {
            // No real entry has a NUL in its name, so this path never names a file.
            path: PathBuf::from(format!("\u{0}ssh-{}", self.place.0)),
            kind: NodeKind::Dir,
            ignored: false,
            depth: 0,
            label: Some(self.title.clone()),
            missing: false,
            reading: false,
            link: false,
            place: self.place,
            header: true,
            offline: !self.live,
            status: false,
        }
    }

    /// The line under a disconnected section's header: the state, drawn translated.
    fn status_row(&self) -> Row {
        Row {
            // No real entry has a NUL in its name, so this path never names a file.
            path: PathBuf::from(format!("\u{0}ssh-{}-status", self.place.0)),
            label: Some(String::new()),
            status: true,
            ..self.header_row()
        }
    }
}

/// The header text of an SSH place's section: the validated target only, made visible; the
/// fixed placeholder for a place made without one (SEC-S8).
pub(crate) fn section_title(target: &str) -> String {
    let target = if target.trim().is_empty() {
        crate::places::NO_TARGET
    } else {
        target
    };
    format!("SSH: {}", host_label(target))
}

/// A listing that took this long may be the last one kept while a fresher one is on its way:
/// RemoteFs answers from its cache after waiting `LIST_WAIT` and announces the late answer.
/// Derived from that wait, a little below it so the timer's jitter does not hide a late one.
const LATE_LISTING: Duration =
    vr_remote::fs_cache::LIST_WAIT.saturating_sub(Duration::from_millis(50));
const _: () = assert!(
    LATE_LISTING.as_millis() > 0,
    "LIST_WAIT is too short to tell"
);

/// How long the by-name check of an empty server root may hold the UI.
const ROOT_CHECK_WAIT: Duration = vr_remote::fs_cache::LIST_WAIT;

/// The project tree as shown: which folders are expanded, the listing of each, the cursor and
/// the selection. Folders are read only when expanded (huge trees cost nothing until then).
#[derive(Debug, Clone)]
pub struct Explorer {
    /// Where LOCAL's own tree is listed ([`crate::places::Places::local_fs`]); a section lists through its
    /// place instead (`section`).
    pub fs: ExplorerFs,
    /// The place these folders are on: LOCAL for the window's own tree, the SSH place for a
    /// section's tree.
    pub place: PlaceId,
    /// A section's tree lists through its place's `PlaceFs` instead of `fs`.
    section: Option<SectionFs>,
    /// The SSH places other than the window's own, in the order they were added (window's
    /// tree only; a section's tree has none).
    pub sections: Vec<Section>,
    /// The place of `selected` (`None`: the window's own): a selection never spans places.
    pub sel_place: Option<PlaceId>,
    /// The place of `copied` (`None`: the window's own): paste refuses another place's paths
    /// before any I/O.
    pub copied_place: Option<PlaceId>,
    /// Folders whose (fresher) listing is on its way from the server; the late answer is
    /// announced as `Modified(dir)` and re-read then. One without any listing yet shows a
    /// "reading…" row.
    pending: HashSet<PathBuf>,
    /// Folders whose late answer was just announced: the next listing of each is that answer
    /// (now in the cache) and is taken as final, even when it comes after the wait again, so a
    /// slow link gets one re-read per announcement, never an endless chain of them.
    announced: HashSet<PathBuf>,
    /// The hidden / ignored toggles (one pair for every root) and the first root; each
    /// root's folders are listed with that root's own ignore files ([`Explorer::tree_for`]).
    pub tree: Tree,
    /// The workspace roots in order (W-2), kept in step by [`Explorer::set_roots`].
    pub roots: Vec<ExplorerRoot>,
    pub visible: bool,
    /// Expanded folders; the root is always in it once loaded. Their listings are in `children`.
    pub expanded: HashSet<PathBuf>,
    pub(crate) children: HashMap<PathBuf, Vec<Node>>,
    pub rows: Vec<Row>,
    /// Index into `rows`.
    pub cursor: usize,
    /// Selected paths (several with shift+Up/Down or ctrl+click); empty = the cursor row.
    pub selected: BTreeSet<PathBuf>,
    anchor: Option<usize>,
    /// First visible row.
    pub top: usize,
    /// The next frame scrolls the cursor into view; the wheel clears it so the view can move
    /// away from the cursor, keys and clicks set it again.
    pub follow_cursor: bool,
    /// `top` of the last frame drawn: clicks hit the rows that are on screen, even when a
    /// wheel event handled before the next frame moved `top` already.
    pub drawn_top: usize,
    /// Paths copied with `explorer.copy` or cut with `explorer.cut`, pasted by `explorer.paste`.
    pub copied: Vec<PathBuf>,
    /// `copied` came from a cut: paste moves them (once) instead of copying.
    pub cut: bool,
    /// Panel area in the last frame (mouse hit tests, paging).
    pub area: Rect,
    loaded: bool,
    /// Files a save wrote that their folder listing leaves out (hidden or gitignored): not
    /// stale, so saving them again re-reads nothing. A re-read of the folder forgets them.
    filtered: HashSet<PathBuf>,
    /// Expanded folders to re-read on the next flush (watcher events).
    dirty: HashSet<PathBuf>,
    /// Leftover temp files already named in a notice.
    reported_leftovers: HashSet<PathBuf>,
    /// Folders with a non-recursive watch: the expanded ones, once watching started (D110).
    pub watched: HashSet<PathBuf>,
    /// `App::watch_root` ran: from then on `watched` follows `expanded`.
    pub watching: bool,
    /// The right-click menu while open (T23); it takes keys and clicks first.
    pub menu: Option<super::explorer_menu::Menu>,
}

impl Explorer {
    pub fn new(root: &Path, show_hidden: bool, show_ignored: bool) -> Explorer {
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Explorer {
            // place: guarded (nothing is listed here; `attach` puts the window's fs in first)
            fs: ExplorerFs(Arc::new(LocalFs::new()), None),
            place: PlaceId::LOCAL,
            section: None,
            sections: Vec::new(),
            sel_place: None,
            copied_place: None,
            pending: HashSet::new(),
            announced: HashSet::new(),
            // place: fenced (Tree names the root; listings go through the window's fs)
            tree: Tree::new(root, show_hidden, show_ignored),
            roots: vec![ExplorerRoot {
                path: root.to_path_buf(),
                name,
                missing: false,
            }],
            visible: false,
            expanded: HashSet::new(),
            children: HashMap::new(),
            rows: Vec::new(),
            cursor: 0,
            selected: BTreeSet::new(),
            anchor: None,
            top: 0,
            follow_cursor: true,
            drawn_top: 0,
            copied: Vec::new(),
            cut: false,
            area: Rect::default(),
            loaded: false,
            filtered: HashSet::new(),
            dirty: HashSet::new(),
            reported_leftovers: HashSet::new(),
            watched: HashSet::new(),
            watching: false,
            menu: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.tree.root
    }

    /// Takes the workspace roots `(path, name)` in order. A root that stays keeps its
    /// expanded folders, listings and selection; what belonged to a removed root is dropped
    /// (its watches end with the next `App::sync_explorer_watches`). Returns the new roots,
    /// for the caller to read when the explorer is loaded.
    pub fn set_roots(&mut self, roots: &[(PathBuf, String)]) -> Vec<PathBuf> {
        let old = std::mem::take(&mut self.roots);
        let mut added = Vec::new();
        for (path, name) in roots {
            let missing = match old.iter().find(|r| &r.path == path) {
                Some(r) => r.missing,
                None => {
                    added.push(path.clone());
                    false
                }
            };
            self.roots.push(ExplorerRoot {
                path: path.clone(),
                name: name.clone(),
                missing,
            });
        }
        if let Some((first, _)) = roots.first() {
            self.tree.root = first.clone();
        }
        let now: Vec<PathBuf> = self.roots.iter().map(|r| r.path.clone()).collect();
        let kept = |p: &Path| now.iter().any(|r| p.starts_with(r));
        self.expanded.retain(|p| kept(p));
        self.children.retain(|p, _| kept(p));
        // Paths of a section's place are not this tree's to drop.
        if self.sel_place.is_none_or(|p| p == self.place) {
            self.selected.retain(|p| kept(p));
        }
        if self.copied_place.is_none_or(|p| p == self.place) {
            self.copied.retain(|p| kept(p));
        }
        if self.copied.is_empty() {
            self.cut = false;
            self.copied_place = None;
        }
        self.filtered.retain(|p| kept(p));
        self.dirty.retain(|p| kept(p));
        self.pending.retain(|p| kept(p));
        self.announced.retain(|p| kept(p));
        if self.loaded {
            self.rebuild();
        }
        added
    }

    /// More than one root: roots collapse, show their names, and moves stay in their root.
    pub fn is_multi(&self) -> bool {
        self.roots.len() > 1
    }

    /// The root `p` lies in.
    pub fn root_of(&self, p: &Path) -> Option<&ExplorerRoot> {
        self.roots.iter().find(|r| p.starts_with(&r.path))
    }

    /// `p` is one of the roots.
    pub fn is_root(&self, p: &Path) -> bool {
        self.roots.iter().any(|r| r.path == p)
    }

    /// A tree listing folders of the root `p` is in: that root's ignore files with the
    /// shared hidden / ignored toggles.
    pub fn tree_for(&self, p: &Path) -> Option<Tree> {
        self.root_of(p)
            // place: fenced (Tree names the root; listings go through the window's fs)
            .map(|r| Tree::new(&r.path, self.tree.show_hidden(), self.tree.show_ignored()))
    }

    /// Lists `dir` with its root's tree; reading a root's own folder also updates its
    /// missing mark (the only place the explorer learns it, so no frame stats a root).
    ///
    /// Through the window's file system: in a remote window the server answers, within its
    /// UI budget or with `WouldBlock` while the listing is on its way ([`Explorer::pending`]).
    fn list(&mut self, dir: &Path) -> io::Result<Vec<Node>> {
        let started = Instant::now();
        let (hidden, ignored) = (self.tree.show_hidden(), self.tree.show_ignored());
        let listed = match (self.root_of(dir), &self.section) {
            // A section lists only through its own place's file system, never `fs`.
            (Some(r), Some(s)) => match &s.fs {
                Some(fs) => list_on(fs, self.place, &r.path, dir, hidden, ignored),
                None => Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    format!("{} is on a disconnected host", dir.display()),
                )),
            },
            (Some(r), None) => self.fs.0.children(&r.path, dir, hidden, ignored),
            (None, _) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is outside every workspace folder", dir.display()),
            )),
        };
        let late = started.elapsed() >= LATE_LISTING;
        let announced = self.announced.remove(dir);
        let listed = match listed {
            // Only an answer that came in time: a late one is the cache's last listing, and a
            // link that slow would only hold the UI longer.
            Ok(nodes) if nodes.is_empty() && self.is_root(dir) && !late => self.empty_root(dir),
            other => other,
        };
        let waiting = match &listed {
            Err(e) => e.kind() == io::ErrorKind::WouldBlock,
            Ok(_) => self.is_remote() && late && !announced,
        };
        if waiting {
            self.pending.insert(dir.to_path_buf());
        } else {
            self.pending.remove(dir);
        }
        let blocked = matches!(&listed, Err(e) if e.kind() == io::ErrorKind::WouldBlock);
        if !blocked && let Some(r) = self.roots.iter_mut().find(|r| r.path == dir) {
            r.missing = matches!(&listed, Err(e) if is_gone(e));
        }
        listed
    }

    /// An empty listing of the root `dir`. A server folder that was removed still lists as
    /// empty through the helper's open handle, so in a remote window the path is asked once
    /// more by name (only for an empty root): not found there means missing.
    fn empty_root(&self, dir: &Path) -> io::Result<Vec<Node>> {
        use vr_proto::msg::RpcError;
        use vr_remote::error::RemoteError;
        let remote = match &self.section {
            Some(s) => s.remote.clone(),
            None => self.fs.1.clone(),
        };
        let Some(remote) = remote else {
            return Ok(Vec::new());
        };
        // `browse` may take its full listing deadline (30 s) on a stalled link: it runs on a
        // thread of its own and the UI waits at most ROOT_CHECK_WAIT for it; no answer in
        // time counts as "still there" (the next re-read asks again).
        let (tx, rx) = std::sync::mpsc::channel();
        let path = dir.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("vr-ide-root-check".into())
            .spawn(move || {
                let gone = matches!(
                    remote.browse(&path, false),
                    Err(RemoteError::Rpc(RpcError::NotFound | RpcError::NotDir))
                );
                let _ = tx.send(gone);
            });
        if spawned.is_ok() && rx.recv_timeout(ROOT_CHECK_WAIT) == Ok(true) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is gone on the server", dir.display()),
            ));
        }
        Ok(Vec::new())
    }

    /// This tree lists a server's files: it is an SSH place's section, or its own file system
    /// is a server's. The window itself is always LOCAL's.
    pub fn is_remote(&self) -> bool {
        self.section.is_some() || self.fs.0.kind() == PlaceKind::Remote
    }

    /// The section of SSH place `place`.
    pub fn section(&self, place: PlaceId) -> Option<&Section> {
        self.sections.iter().find(|s| s.place == place)
    }

    fn section_mut(&mut self, place: PlaceId) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.place == place)
    }

    /// `row`'s folder is shown open, in its own place's tree.
    pub fn is_expanded(&self, row: &Row) -> bool {
        if row.header {
            return false;
        }
        if row.place == self.place {
            return self.expanded.contains(&row.path);
        }
        self.section(row.place)
            .is_some_and(|s| s.live && s.tree.expanded.contains(&row.path))
    }

    /// `row` is part of the selection (which is on one place only).
    pub fn is_selected(&self, row: &Row) -> bool {
        !row.header
            && row.place == self.sel_place.unwrap_or(self.place)
            && self.selected.contains(&row.path)
    }

    /// The place of the row under the cursor; the window's own without one.
    pub fn cursor_place(&self) -> PlaceId {
        self.current().map_or(self.place, |r| r.place)
    }

    /// `dir`'s listing is on its way from the server.
    pub fn is_pending(&self, dir: &Path) -> bool {
        self.pending.contains(dir)
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The row under the cursor.
    pub fn current(&self) -> Option<&Row> {
        self.rows.get(self.cursor)
    }

    /// Reads `dir` (again) and shows it expanded. On an error it stays as it was.
    /// A listing still on its way shows the folder open with a "reading…" row (no error):
    /// the late answer replaces it through the watcher ([`on_fs_event`]).
    pub fn expand(&mut self, dir: &Path) -> io::Result<()> {
        let nodes = match self.list(dir) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.expanded.insert(dir.to_path_buf());
                self.rebuild();
                return Ok(());
            }
            Err(e) => {
                // A root found missing shows its mark at once.
                if self.loaded {
                    self.rebuild();
                }
                return Err(e);
            }
        };
        self.children.insert(dir.to_path_buf(), nodes);
        self.expanded.insert(dir.to_path_buf());
        self.rebuild();
        Ok(())
    }

    /// Collapses `dir` (never the only root); folders below it are read again when shown.
    pub fn collapse(&mut self, dir: &Path) {
        if !self.is_multi() && dir == self.root() {
            return;
        }
        self.expanded.retain(|p| !p.starts_with(dir));
        self.children.retain(|p, _| !p.starts_with(dir));
        self.pending.retain(|p| !p.starts_with(dir));
        self.announced.retain(|p| !p.starts_with(dir));
        self.rebuild();
    }

    /// Re-reads an expanded folder; one that cannot be read any more (removed, renamed) is
    /// collapsed with everything below it. Rows are rebuilt by the caller.
    fn reload(&mut self, dir: &Path) {
        if !self.expanded.contains(dir) {
            return;
        }
        #[cfg(test)]
        RELOADS.with(|c| c.set(c.get() + 1));
        self.filtered.retain(|p| p.parent() != Some(dir));
        match self.list(dir) {
            Ok(nodes) => {
                self.children.insert(dir.to_path_buf(), nodes);
            }
            // On its way: the shown listing stays until the late answer is announced.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) if self.is_root(dir) => {
                self.children.insert(dir.to_path_buf(), Vec::new());
            }
            Err(_) => {
                self.expanded.retain(|p| !p.starts_with(dir));
                self.children.retain(|p, _| !p.starts_with(dir));
                self.pending.retain(|p| !p.starts_with(dir));
            }
        }
    }

    /// Re-reads every expanded folder (settings toggles, rescans).
    pub fn reload_all(&mut self) {
        let mut dirs: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        // Parents first, so a vanished parent drops its children before they are read.
        dirs.sort_by_key(|p| p.components().count());
        for d in dirs {
            self.reload(&d);
        }
        // Sections follow the shared hidden / ignored toggles; a disconnected one reads nothing.
        let (hidden, ignored) = (self.tree.show_hidden(), self.tree.show_ignored());
        for s in &mut self.sections {
            s.tree.tree.set_show_hidden(hidden);
            s.tree.tree.set_show_ignored(ignored);
            if s.live {
                s.tree.reload_all();
            }
        }
        self.rebuild();
    }

    /// Flattens the expanded tree into rows, then each section's header and rows. The cursor
    /// stays on its row (or near its old place when that row is gone); selected paths that
    /// are gone are dropped.
    pub fn rebuild(&mut self) {
        let keep = self.current().map(|r| (r.place, r.header, r.path.clone()));
        let mut rows = self.own_rows();
        for s in &self.sections {
            rows.push(s.header_row());
            if s.live {
                rows.extend(s.tree.own_rows());
            } else {
                // Disconnected: the state on its own line (it never fits beside the target),
                // then the folders as names only (nothing was or is listed).
                rows.push(s.status_row());
                rows.extend(s.tree.own_rows().into_iter().filter(|r| r.depth == 0));
            }
        }
        let old = self.cursor;
        self.rows = rows;
        self.cursor = keep
            .and_then(|(place, header, p)| {
                self.rows
                    .iter()
                    .position(|r| r.place == place && r.header == header && r.path == p)
            })
            .unwrap_or(old.min(self.rows.len().saturating_sub(1)));
        let sel = self.sel_place.unwrap_or(self.place);
        let shown: HashSet<&PathBuf> = self
            .rows
            .iter()
            .filter(|r| r.place == sel && !r.header)
            .map(|r| &r.path)
            .collect();
        self.selected.retain(|p| shown.contains(p));
        if self.selected.is_empty() {
            self.sel_place = None;
        }
    }

    /// This tree's own rows: each root and, when open, what is listed under it.
    fn own_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for root in &self.roots {
            rows.push(Row {
                path: root.path.clone(),
                kind: NodeKind::Dir,
                ignored: false,
                depth: 0,
                label: Some(root.name.clone()),
                missing: root.missing,
                reading: false,
                link: false,
                place: self.place,
                header: false,
                offline: false,
                status: false,
            });
            if self.expanded.contains(&root.path) {
                self.push_children(&root.path, 1, &mut rows);
            }
        }
        rows
    }

    /// The rows under the expanded folder `dir`, whose children are at `depth`.
    fn push_children(&self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        let Some(nodes) = self.children.get(dir) else {
            if self.pending.contains(dir) {
                rows.push(Row {
                    // No real entry has a NUL in its name, so this path never names a file.
                    path: dir.join("\u{0}reading"),
                    kind: NodeKind::File,
                    ignored: false,
                    depth,
                    label: None,
                    missing: false,
                    reading: true,
                    link: false,
                    place: self.place,
                    header: false,
                    offline: false,
                    status: false,
                });
            }
            return;
        };
        let remote = self.is_remote();
        for n in nodes {
            let link = remote && matches!(n.kind, NodeKind::Symlink(_));
            rows.push(Row {
                path: n.path.clone(),
                kind: n.kind,
                ignored: n.ignored,
                depth: n.depth + 1,
                label: None,
                missing: false,
                reading: false,
                link,
                place: self.place,
                header: false,
                offline: false,
                status: false,
            });
            if n.kind.is_expandable() && !link && self.expanded.contains(&n.path) {
                self.push_children(&n.path, n.depth + 2, rows);
            }
        }
    }
}

/// A listing error that means the folder is not there: not found locally, or on the server
/// (or no longer under an open remote folder).
fn is_gone(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
        || matches!(
            vr_remote::fs::failure(e),
            Some(vr_remote::fs::FsFailure::NotInRoot { .. })
        )
}

/// `dir` of root `root` listed through `fs`, the file system of `place` (a section's): the
/// paths go out and come back as that place's `At`s, so another place's path is refused by
/// `PlaceFs` before any I/O.
fn list_on(
    fs: &PlaceFs,
    place: PlaceId,
    root: &Path,
    dir: &Path,
    hidden: bool,
    ignored: bool,
) -> io::Result<Vec<Node>> {
    let nodes = fs.children(&At::new(place, root), &At::new(place, dir), hidden, ignored)?;
    Ok(nodes
        .into_iter()
        .filter_map(|n| {
            Some(Node {
                path: n.at.on(place)?.to_path_buf(),
                kind: n.kind,
                ignored: n.ignored,
                depth: n.depth,
            })
        })
        .collect())
}

/// An empty tree of the SSH place `place`, listing through nothing until its section is
/// given the place's file system.
fn section_tree(place: PlaceId, hidden: bool, ignored: bool) -> Explorer {
    let mut tree = Explorer::new(Path::new(""), hidden, ignored);
    tree.roots.clear();
    tree.place = place;
    tree.section = Some(SectionFs {
        fs: None,
        remote: None,
    });
    tree
}

/// What [`sync_places`] takes from one SSH place.
struct PlaceView {
    place: PlaceId,
    title: String,
    fs: Option<PlaceFs>,
    remote: Option<vr_remote::remote::Remote>,
    roots: Vec<(PathBuf, String)>,
    missing: Vec<PathBuf>,
}

/// One section per SSH place of the window other than the window's own (plan ssh-ws §1/§2),
/// decided from `App.places` by code: a place added gets its section, a removed one loses
/// it; a place that went offline drops its listings (its folders stay as names), one that is
/// live again reads its open folders afresh. Saved folders missing on the server are shown as
/// `name (missing)` and never read. Listing happens only once the explorer is loaded.
pub fn sync_places(app: &mut App) {
    let primary = app.explorer.place;
    let views: Vec<PlaceView> = app
        .places
        .all()
        .iter()
        .filter(|s| s.id() != primary)
        .map(|s| PlaceView {
            place: s.id(),
            title: section_title(&s.target),
            fs: s.live().map(|l| l.fs.clone()),
            remote: s.live().map(|l| l.remote.clone()),
            roots: s.ws.named_paths(),
            missing: s.missing.clone(),
        })
        .collect();
    let ex = &mut app.explorer;
    let (hidden, ignored) = (ex.tree.show_hidden(), ex.tree.show_ignored());
    let loaded = ex.loaded;
    let before: Vec<(PlaceId, bool)> = ex.sections.iter().map(|s| (s.place, s.live)).collect();
    ex.sections
        .retain(|s| views.iter().any(|v| v.place == s.place));
    // Paths copied or selected on a place that is gone name nothing anymore (no I/O).
    let gone =
        |p: Option<PlaceId>| p.is_some_and(|p| p != primary && !views.iter().any(|v| v.place == p));
    if gone(ex.copied_place) {
        ex.copied.clear();
        ex.cut = false;
        ex.copied_place = None;
    }
    if gone(ex.sel_place) {
        ex.selected.clear();
        ex.anchor = None;
        ex.sel_place = None;
    }
    for v in views {
        let i = match ex.sections.iter().position(|s| s.place == v.place) {
            Some(i) => i,
            None => {
                ex.sections.push(Section {
                    place: v.place,
                    title: String::new(),
                    live: false,
                    tree: section_tree(v.place, hidden, ignored),
                });
                ex.sections.len() - 1
            }
        };
        let s = &mut ex.sections[i];
        s.title = v.title;
        let live = v.fs.is_some();
        if live != s.live {
            // What one connection listed is never shown for another (or for none).
            s.tree.children.clear();
            s.tree.pending.clear();
            s.tree.announced.clear();
            s.tree.filtered.clear();
            s.tree.loaded = false;
        }
        s.live = live;
        s.tree.section = Some(SectionFs {
            fs: v.fs,
            remote: v.remote,
        });
        let mut roots = v.roots;
        for m in &v.missing {
            if !roots.iter().any(|(p, _)| p == m) {
                let name = m
                    .file_name()
                    .map_or_else(|| m.display().to_string(), |n| n.to_string_lossy().into());
                roots.push((m.clone(), name));
            }
        }
        let added = s.tree.set_roots(&roots);
        for r in &mut s.tree.roots {
            if v.missing.contains(&r.path) {
                r.missing = true;
            }
        }
        // A folder missing on the server is never read: what was open in it before is
        // forgotten, so neither a reconnect nor a reload lists it again (AC-S5).
        let under_missing = |p: &Path| v.missing.iter().any(|m| p.starts_with(m));
        s.tree.expanded.retain(|p| !under_missing(p));
        s.tree.children.retain(|p, _| !under_missing(p));
        s.tree.pending.retain(|p| !under_missing(p));
        s.tree.announced.retain(|p| !under_missing(p));
        if !(loaded && s.live) {
            continue;
        }
        // A first read reads every folder (and the ones open before a drop); later only the
        // folders that came in.
        let first = !s.tree.loaded;
        s.tree.loaded = true;
        let mut reread: Vec<PathBuf> = s
            .tree
            .roots
            .iter()
            .filter(|r| !r.missing && (first || added.contains(&r.path)))
            .map(|r| r.path.clone())
            .chain(s.tree.expanded.iter().filter(|_| first).cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        {
            // Roots first (shorter paths), so a folder that went away drops what is under it.
            reread.sort_by_key(|p| p.components().count());
            for d in reread {
                if s.tree.is_root(&d) {
                    // A root that cannot be read stays listed with its mark (as the window's).
                    if s.tree.expand(&d).is_err() {
                        s.tree.expanded.insert(d.clone());
                        s.tree.children.insert(d, Vec::new());
                    }
                } else {
                    s.tree.reload(&d);
                }
            }
        }
    }
    let after: Vec<(PlaceId, bool)> = ex.sections.iter().map(|s| (s.place, s.live)).collect();
    if before != after || (loaded && !ex.sections.is_empty()) {
        ex.rebuild();
        app.dirty = true;
    }
}

/// The window's own tree lists LOCAL's folders through LOCAL's file system; the SSH places
/// follow as sections ([`sync_places`]).
pub(crate) fn attach(app: &mut App) {
    sync_places(app);
}

/// Watches each live section's shown folders (its roots and expanded folders) with its
/// place's own watches, and ends the watches of folders no longer shown. A folder that cannot
/// be watched is named once (the server's text sanitized) and counted as done.
pub(crate) fn sync_section_watches(app: &mut App) {
    let places: Vec<PlaceId> = app.explorer.sections.iter().map(|s| s.place).collect();
    let mut failed = Vec::new();
    for place in places {
        let Some(s) = app.explorer.sections.iter().find(|s| s.place == place) else {
            continue;
        };
        let tree = &s.tree;
        let shown: HashSet<PathBuf> = if s.live && tree.loaded {
            tree.roots
                .iter()
                .filter(|r| !r.missing)
                .map(|r| r.path.clone())
                .chain(tree.expanded.iter().cloned())
                .collect()
        } else {
            HashSet::new()
        };
        let gone: Vec<PathBuf> = tree.watched.difference(&shown).cloned().collect();
        let new: Vec<PathBuf> = shown.difference(&tree.watched).cloned().collect();
        if gone.is_empty() && new.is_empty() {
            continue;
        }
        let mut done = Vec::new();
        if let Some(w) = app.watcher_of(place) {
            for p in &gone {
                w.unwatch_dir(p);
            }
            for p in new {
                // place: guarded (the place's own watches, its own section's folders)
                if let Err(e) = w.watch_dir(&p) {
                    failed.push(e.to_string());
                }
                done.push(p);
            }
        }
        if let Some(s) = app.explorer.section_mut(place) {
            for p in &gone {
                s.tree.watched.remove(p);
            }
            s.tree.watched.extend(done);
        }
    }
    for e in failed {
        let e = crate::ui::safe_text::sanitize(&e);
        app.warn(app.tf("app.explorer_watch", &[("error", &e)]));
    }
}

/// SSH place `place`'s watches ended (its connection went): its section's folders are watched
/// again when it is live again.
pub(crate) fn forget_section_watches(app: &mut App, place: PlaceId) {
    if let Some(s) = app.explorer.section_mut(place) {
        s.tree.watched.clear();
    }
}

/// An event of SSH place `place`'s watches: its section notes the folders it touched (a late
/// listing announced included); [`flush`] re-reads them. Another place's tree never hears it.
pub fn on_place_event(app: &mut App, place: PlaceId, ev: &vr_core::FsEvent) {
    if let Some(s) = app.explorer.section_mut(place)
        && s.live
    {
        s.tree.note_event(ev);
    }
}

/// `p` as the user sees it, safe to draw: a server path may hold control or direction
/// characters (SEC-R10).
fn shown(app: &App, p: &Path) -> String {
    crate::ui::safe_text::sanitize(&app.display_path(p))
}

/// Reads the root listing the first time the explorer is needed.
pub fn ensure_loaded(app: &mut App) {
    attach(app);
    if app.explorer.loaded {
        return;
    }
    app.explorer.loaded = true;
    let roots: Vec<PathBuf> = app.explorer.roots.iter().map(|r| r.path.clone()).collect();
    for root in roots {
        load_root(app, &root);
    }
    // The sections read their folders now too.
    sync_places(app);
    app.explorer.rebuild();
}

/// Reads a root's own folder and shows it expanded; a folder that cannot be read stays
/// listed (a missing one marked so) with nothing under it.
fn load_root(app: &mut App, root: &Path) {
    // Named already when the watches started before the explorer was shown (D292).
    let named = app
        .explorer
        .roots
        .iter()
        .any(|r| r.path == root && r.missing);
    if let Err(e) = app.explorer.expand(root) {
        app.explorer.expanded.insert(root.to_path_buf());
        app.explorer.children.insert(root.to_path_buf(), Vec::new());
        app.explorer.rebuild();
        // Only another root can stay when this one goes (D241).
        if app.explorer.is_multi()
            && app
                .explorer
                .roots
                .iter()
                .any(|r| r.path == root && r.missing)
        {
            if !named {
                missing_root_notice(app, root);
            }
        } else {
            let path = crate::ui::safe_text::sanitize(&root.display().to_string());
            let error = crate::ui::safe_text::sanitize(&e.to_string());
            app.warn(app.tf(
                "explorer.cannot_read",
                &[("path", &path), ("error", &error)],
            ));
        }
        return;
    }
    report_leftovers(app, root);
}

/// The one notice for a workspace folder that is gone (D292: no watch error besides it).
pub(crate) fn missing_root_notice(app: &mut App, root: &Path) {
    let path = crate::ui::safe_text::sanitize(&root.display().to_string());
    app.warn(app.tf("rexplorer.missing_root", &[("path", &path)]));
}

/// The workspace roots changed (W-2): the explorer takes the new list and, when loaded,
/// reads the roots that are new; the cursor stays on its row when that row is still shown.
pub fn sync_roots(app: &mut App) {
    attach(app);
    let roots: Vec<(PathBuf, String)> = app
        .workspace
        .roots()
        .iter()
        .map(|r| (r.path.clone(), r.name.clone()))
        .collect();
    let added = app.explorer.set_roots(&roots);
    if app.explorer.loaded {
        for root in added {
            load_root(app, &root);
        }
        app.explorer.rebuild();
    }
    app.dirty = true;
}

/// Shows or hides the panel; hiding it while focused gives the editor the keys.
fn toggle(app: &mut App, _: CmdArgs) -> CmdResult {
    app.explorer.visible = !app.explorer.visible;
    app.explorer.menu = None;
    if app.explorer.visible {
        ensure_loaded(app);
    } else if app.focus == Focus::Explorer {
        app.focus = Focus::Editor;
    }
    Ok(())
}

/// Shown explorer: hides it and the editor gets the keys. Hidden: shows it and gives it the
/// keys, so the arrows move in the tree at once.
fn toggle_focus(app: &mut App, _: CmdArgs) -> CmdResult {
    if app.explorer.visible {
        app.explorer.visible = false;
        app.explorer.menu = None;
        app.focus = Focus::Editor;
    } else {
        show_and_focus(app);
    }
    Ok(())
}

/// Shows the panel and gives it the keys.
fn focus(app: &mut App, _: CmdArgs) -> CmdResult {
    show_and_focus(app);
    Ok(())
}

fn show_and_focus(app: &mut App) {
    app.explorer.visible = true;
    ensure_loaded(app);
    app.focus = Focus::Explorer;
    app.dirty = true;
}

/// Moves the cursor to row `i` (clamped). `extend` grows the selection from the anchor
/// (shift+arrows); otherwise the selection is just the cursor row.
fn move_cursor(app: &mut App, i: isize, extend: bool) {
    let ex = &mut app.explorer;
    if ex.rows.is_empty() {
        return;
    }
    let last = ex.rows.len() as isize - 1;
    let to = i.clamp(0, last) as usize;
    if extend {
        let anchor = *ex.anchor.get_or_insert(ex.cursor);
        let (a, b) = (anchor.min(to), anchor.max(to));
        // A selection stays on one place: the rows of the place the cursor lands on.
        let place = ex.rows[to].place;
        ex.selected = ex.rows[a..=b]
            .iter()
            .filter(|r| r.place == place && !r.header)
            .map(|r| r.path.clone())
            .collect();
        ex.sel_place = Some(place);
    } else {
        ex.anchor = None;
        ex.selected.clear();
        ex.sel_place = None;
    }
    ex.cursor = to;
    ex.follow_cursor = true;
    app.dirty = true;
}

/// Enter / click on a row: a folder opens or closes, a file opens in a tab (`to_editor`
/// then gives the editor the keys).
fn activate(app: &mut App, to_editor: bool) {
    let Some(row) = app.explorer.current().cloned() else {
        return;
    };
    if row.reading {
        return;
    }
    if row.header {
        // Enter on a disconnected section's header reconnects that place.
        if row.offline {
            place_action(app, PlaceAction::Reconnect, row.place);
        }
        return;
    }
    if row.place != app.explorer.place {
        // A section's folder opens and closes in its own tree; its files do not open from
        // here yet (the file commands still act on the window's own place).
        if row.expandable() && !row.link {
            toggle_row(app, &row);
        } else {
            let name = app
                .explorer
                .section(row.place)
                .map_or_else(|| section_title(""), |s| s.title.clone());
            app.warn(app.tf("explorer.other_place_open", &[("place", &name)]));
        }
        return;
    }
    if row.link {
        // What a server link leads to is the helper's call (SEC-R12): it is never followed
        // from the tree.
        app.info(app.tf(
            "rexplorer.link_not_opened",
            &[("path", &shown(app, &row.path))],
        ));
        return;
    }
    if row.expandable() {
        if app.explorer.expanded.contains(&row.path) {
            app.explorer.collapse(&row.path);
        } else {
            expand_dir(app, &row.path);
        }
        return;
    }
    match row.kind {
        NodeKind::File | NodeKind::Symlink(vr_fs::SymlinkTarget::File) => {
            match app.open_path(&row.path) {
                Ok(()) => {
                    if to_editor {
                        app.focus = Focus::Editor;
                    }
                }
                Err(e) => super::search::report_open_error(app, &e),
            }
        }
        _ => app.warn(app.tf("explorer.broken_link", &[("path", &shown(app, &row.path))])),
    }
}

/// Expands `dir`, reporting a folder that cannot be read.
fn expand_dir(app: &mut App, dir: &Path) {
    attach(app);
    if let Err(e) = app.explorer.expand(dir) {
        let error = crate::ui::safe_text::sanitize(&e.to_string());
        let msg = app.tf(
            "explorer.cannot_open_folder",
            &[("path", &shown(app, dir)), ("error", &error)],
        );
        app.warn(msg);
    } else {
        report_leftovers(app, dir);
    }
}

/// Opens `row`'s folder in its own place's tree, reporting one that cannot be read.
fn expand_row(app: &mut App, row: &Row) {
    if row.place == app.explorer.place {
        expand_dir(app, &row.path);
        return;
    }
    attach(app);
    let Some(s) = app.explorer.section_mut(row.place) else {
        return;
    };
    if !s.live {
        // Nothing is read on a disconnected place; its header says so and reconnects.
        return;
    }
    if row.missing {
        // A folder missing on the server is never read, even when it is back (AC-S5).
        let place = s.title.clone();
        let path = crate::ui::safe_text::sanitize(&row.path.display().to_string());
        app.warn(app.tf(
            "explorer.missing_elsewhere",
            &[("place", &place), ("path", &path)],
        ));
        return;
    }
    let listed = s.tree.expand(&row.path);
    app.explorer.rebuild();
    if let Err(e) = listed {
        // A server path: shown as listed, made visible (never made relative to a local root).
        let path = crate::ui::safe_text::sanitize(&row.path.display().to_string());
        let error = crate::ui::safe_text::sanitize(&e.to_string());
        let msg = app.tf(
            "explorer.cannot_open_folder",
            &[("path", &path), ("error", &error)],
        );
        app.warn(msg);
    }
    app.dirty = true;
}

/// Closes `row`'s folder in its own place's tree.
fn collapse_row(app: &mut App, row: &Row) {
    if row.place == app.explorer.place {
        app.explorer.collapse(&row.path);
        return;
    }
    if let Some(s) = app.explorer.section_mut(row.place) {
        s.tree.collapse(&row.path);
    }
    app.explorer.rebuild();
    app.dirty = true;
}

fn toggle_row(app: &mut App, row: &Row) {
    if app.explorer.is_expanded(row) {
        collapse_row(app, row);
    } else {
        expand_row(app, row);
    }
}

/// What a section header asks of its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaceAction {
    /// The x button: close the place (asking first when it has unsaved work).
    Close,
    /// Enter or a click on a disconnected header.
    Reconnect,
}

#[cfg(test)]
thread_local! {
    static PLACE_ACTIONS: std::cell::RefCell<Vec<(PlaceAction, PlaceId)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The header actions this thread asked for so far (tests).
#[cfg(test)]
pub(crate) fn place_actions() -> Vec<(PlaceAction, PlaceId)> {
    PLACE_ACTIONS.with(|a| a.borrow().clone())
}

/// Runs a header action through the place lifecycle (plan ssh-ws §2): the x button closes
/// the place, a disconnected header reconnects it. The decision is code's (USER-13); the
/// lifecycle asks the user only when the place has unsaved work.
fn place_action(app: &mut App, action: PlaceAction, place: PlaceId) {
    #[cfg(test)]
    PLACE_ACTIONS.with(|a| a.borrow_mut().push((action, place)));
    match action {
        PlaceAction::Close => crate::remote::lifecycle::close_place_asking(app, place),
        PlaceAction::Reconnect => crate::remote::lifecycle::reconnect_place(app, place),
    }
    app.dirty = true;
}

/// The file commands act on the window's own folders only for now: a row of another place's
/// section is refused with one notice naming that place, before anything is read or written.
pub(crate) fn refuse_other_place(app: &mut App, place: PlaceId) {
    let name = app
        .explorer
        .section(place)
        .map_or_else(|| section_title(""), |s| s.title.clone());
    app.warn(app.tf("explorer.other_place", &[("place", &name)]));
}

/// The cursor row is on another place's section: refused with [`refuse_other_place`].
fn on_other_place(app: &mut App) -> bool {
    let place = app.explorer.cursor_place();
    if place == app.explorer.place {
        return false;
    }
    refuse_other_place(app, place);
    true
}

/// Built-in explorer keys (arrows, shift+Up/Down, Enter, Home/End, PageUp/PageDown, Esc);
/// true when used. Other keys go to the keymap (`[explorer]`, then global); the rest are
/// swallowed so typing never reaches a buffer from the explorer.
pub fn handle_builtin_key(app: &mut App, key: &KeyEvent) -> bool {
    let m = key.modifiers;
    if m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return false;
    }
    let shift = m.contains(KeyModifiers::SHIFT);
    let cur = app.explorer.cursor as isize;
    let page = (app.explorer.area.height.max(2) - 1) as isize;
    match key.code {
        KeyCode::Up => move_cursor(app, cur - 1, shift),
        KeyCode::Down => move_cursor(app, cur + 1, shift),
        KeyCode::PageUp => move_cursor(app, cur - page, shift),
        KeyCode::PageDown => move_cursor(app, cur + page, shift),
        KeyCode::Home => move_cursor(app, 0, shift),
        KeyCode::End => move_cursor(app, isize::MAX, shift),
        KeyCode::Right => {
            let Some(row) = app.explorer.current().cloned() else {
                return true;
            };
            if row.expandable() {
                if app.explorer.is_expanded(&row) {
                    // Already open: step onto its first child, if any.
                    let next = app.explorer.rows.get(app.explorer.cursor + 1);
                    if next
                        .is_some_and(|n| n.place == row.place && n.path.parent() == Some(&row.path))
                    {
                        move_cursor(app, cur + 1, false);
                    }
                } else {
                    expand_row(app, &row);
                }
            }
        }
        KeyCode::Left => {
            let Some(row) = app.explorer.current().cloned() else {
                return true;
            };
            let multi = match app.explorer.section(row.place) {
                Some(s) => s.tree.is_multi(),
                None => app.explorer.is_multi(),
            };
            if (row.depth > 0 || multi) && row.expandable() && app.explorer.is_expanded(&row) {
                collapse_row(app, &row);
            } else if let Some(parent) = row.path.parent().filter(|_| !row.header)
                && let Some(i) = app
                    .explorer
                    .rows
                    .iter()
                    .position(|r| r.place == row.place && !r.header && r.path == parent)
            {
                move_cursor(app, i as isize, false);
            }
        }
        KeyCode::Enter if key.kind == KeyEventKind::Repeat => {}
        KeyCode::Enter => activate(app, true),
        KeyCode::Esc => app.focus = Focus::Editor,
        // Tab moves the focus on, as in the reading editor (T21).
        KeyCode::Tab if m.is_empty() => {
            app.run_command("focus.cycle", CmdArgs::None);
            return true;
        }
        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Tab | KeyCode::BackTab
            if m.difference(KeyModifiers::SHIFT).is_empty() =>
        {
            // Nothing in the explorer takes text; never let it fall through to an editor.
            return true;
        }
        _ => return false,
    }
    app.explorer.follow_cursor = true;
    app.dirty = true;
    true
}

/// Click selects (a folder toggles, a file opens and the explorer keeps the keys),
/// ctrl+click adds to or removes from the selection, shift+click selects a range, the wheel
/// scrolls. A right press selects its row (the root below the last row) and opens the
/// menu of the explorer's key actions there (T23).
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) {
    let area = app.explorer.area;
    match ev.kind {
        MouseEventKind::Down(MouseButton::Right) => {
            app.focus = Focus::Explorer;
            let i = app.explorer.drawn_top + usize::from(ev.row.saturating_sub(area.y));
            let in_selection = app
                .explorer
                .rows
                .get(i)
                .is_some_and(|r| app.explorer.is_selected(r));
            if app.explorer.rows.get(i).is_some_and(|r| r.header) {
                // A section header has no menu: its x and a click are its actions.
                move_cursor(app, i as isize, false);
                app.dirty = true;
                return;
            }
            if i >= app.explorer.rows.len() {
                // Below the last row: the root those rows belong to (the last one).
                let last_root = app.explorer.rows.iter().rposition(|r| r.depth == 0);
                move_cursor(app, last_root.unwrap_or(0) as isize, false);
            } else if in_selection {
                // A row of a multi-selection: the actions apply to the whole selection, as
                // its keys do.
                app.explorer.cursor = i;
                app.explorer.follow_cursor = true;
            } else {
                move_cursor(app, i as isize, false);
            }
            super::explorer_menu::open(app, ev.column, ev.row);
        }
        MouseEventKind::Down(MouseButton::Left) => {
            app.focus = Focus::Explorer;
            let i = app.explorer.drawn_top + usize::from(ev.row.saturating_sub(area.y));
            if i >= app.explorer.rows.len() {
                return;
            }
            app.explorer.follow_cursor = true;
            if let Some(row) = app.explorer.rows.get(i).filter(|r| r.header).cloned() {
                move_cursor(app, i as isize, false);
                if !row.status && on_close_button(area, ev.column) {
                    place_action(app, PlaceAction::Close, row.place);
                } else if row.offline {
                    place_action(app, PlaceAction::Reconnect, row.place);
                }
                app.dirty = true;
                return;
            }
            if ev.modifiers.contains(KeyModifiers::CONTROL) {
                let ex = &mut app.explorer;
                let place = ex.rows[i].place;
                if ex.sel_place.unwrap_or(ex.place) != place {
                    // A selection never spans places: ctrl+click on another place starts anew.
                    ex.selected.clear();
                }
                if ex.selected.is_empty()
                    && let Some(r) = ex.current().filter(|r| r.place == place && !r.header)
                {
                    let p = r.path.clone();
                    ex.selected.insert(p);
                }
                ex.sel_place = Some(place);
                let p = ex.rows[i].path.clone();
                if !ex.selected.remove(&p) {
                    ex.selected.insert(p);
                }
                ex.cursor = i;
                ex.anchor = Some(i);
            } else if ev.modifiers.contains(KeyModifiers::SHIFT) {
                move_cursor(app, i as isize, true);
            } else {
                move_cursor(app, i as isize, false);
                // Another place's file does not open from here yet: a click only puts the
                // cursor on it (Enter says why), so clicking around raises no notice.
                let ex = &app.explorer;
                let elsewhere = ex
                    .current()
                    .is_some_and(|r| r.place != ex.place && !(r.expandable() && !r.link));
                if !elsewhere {
                    activate(app, false);
                }
            }
        }
        MouseEventKind::ScrollDown => {
            let ex = &mut app.explorer;
            let last_top = ex
                .rows
                .len()
                .saturating_sub(usize::from(area.height).max(1));
            ex.top = (ex.top + crate::app::WHEEL_LINES).min(last_top);
            ex.follow_cursor = false;
        }
        MouseEventKind::ScrollUp => {
            let ex = &mut app.explorer;
            ex.top = ex.top.saturating_sub(crate::app::WHEEL_LINES);
            ex.follow_cursor = false;
        }
        _ => {}
    }
    app.dirty = true;
}

/// A click at `column` hits a section header's x button (the cell drawn and one on each
/// side, so a slightly missed click still closes).
fn on_close_button(area: Rect, column: u16) -> bool {
    crate::ui::explorer::close_x(area).is_some_and(|x| column + 1 >= x && column <= x + 1)
}

/// Ignore rules changed: files that were filtered out may be listed now.
fn is_ignore_file_name(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n == ".gitignore" || n == ".ignore")
}

fn is_ignore_file(ev: &vr_core::FsEvent) -> bool {
    use vr_core::FsEvent;
    match ev {
        FsEvent::Created(p) | FsEvent::Removed(p) | FsEvent::Modified(p) => is_ignore_file_name(p),
        FsEvent::Renamed(a, b) => is_ignore_file_name(a) || is_ignore_file_name(b),
        _ => false,
    }
}

/// Notes the expanded folders a watcher event touched; [`flush`] re-reads them (once per
/// batch of events). Content changes of listed files cost nothing.
pub fn on_fs_event(app: &mut App, ev: &vr_core::FsEvent) {
    app.explorer.note_event(ev);
}

impl Explorer {
    /// [`on_fs_event`] for this tree (the window's own, or a section's with its place's event).
    fn note_event(&mut self, ev: &vr_core::FsEvent) {
        note_event(self, ev);
    }
}

fn note_event(ex: &mut Explorer, ev: &vr_core::FsEvent) {
    use vr_core::FsEvent;
    if !ex.loaded {
        return;
    }
    if is_ignore_file(ev) {
        ex.filtered.clear();
    }
    let touch = |p: &Path, ex: &mut Explorer| {
        if let Some(parent) = p.parent()
            && ex.expanded.contains(parent)
        {
            ex.dirty.insert(parent.to_path_buf());
        }
        if ex.expanded.contains(p) {
            ex.dirty.insert(p.to_path_buf());
        }
    };
    match ev {
        FsEvent::Created(p) | FsEvent::Removed(p) => {
            touch(p, ex);
        }
        FsEvent::Renamed(a, b) => {
            touch(a, ex);
            touch(b, ex);
        }
        // The late answer of a listing on its way (RemoteFs announces it so).
        FsEvent::Modified(p) if ex.pending.contains(p) => {
            ex.pending.remove(p);
            if ex.expanded.contains(p) {
                ex.announced.insert(p.clone());
                ex.dirty.insert(p.clone());
            }
        }
        // A path the listing does not know yet (a create reported as a change).
        FsEvent::Modified(p) => {
            let known = p
                .parent()
                .and_then(|d| ex.children.get(d))
                .is_none_or(|nodes| nodes.iter().any(|n| &n.path == p));
            if !known {
                touch(p, ex);
            }
        }
        FsEvent::Rescan(dir) => {
            let under: Vec<PathBuf> = ex
                .expanded
                .iter()
                .filter(|e| e.starts_with(dir) || dir.starts_with(e))
                .cloned()
                .collect();
            ex.dirty.extend(under);
        }
        FsEvent::Error(_) => {}
    }
}

/// Re-reads the folders noted by [`on_fs_event`], keeping expansion, cursor and selection.
pub fn flush(app: &mut App) {
    attach(app);
    let ex = &mut app.explorer;
    let sections = ex.sections.iter().any(|s| !s.tree.dirty.is_empty());
    if ex.dirty.is_empty() && !sections {
        return;
    }
    ex.flush_dirty();
    // A section's folders are re-read through its own place's file system only.
    for s in &mut ex.sections {
        if s.live {
            s.tree.flush_dirty();
        } else {
            s.tree.dirty.clear();
        }
    }
    ex.rebuild();
    app.dirty = true;
}

impl Explorer {
    /// Re-reads this tree's noted folders, parents first.
    fn flush_dirty(&mut self) {
        let mut dirs: Vec<PathBuf> = self.dirty.drain().collect();
        dirs.sort_by_key(|p| p.components().count());
        for d in dirs {
            self.reload(&d);
        }
    }
}

#[cfg(test)]
thread_local! {
    static RELOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Folder re-reads done by this thread so far (tests count them).
#[cfg(test)]
pub fn reload_count() -> usize {
    RELOADS.with(std::cell::Cell::get)
}

/// A save of ours wrote `path`. The watcher drops events of our own writes (folder watches
/// included), so a file a save created (Save As to a new name, a save recreating a file
/// deleted on disk) would never get its row: the shown folder holding it is re-read when
/// its listing lacks the file. Content saves of listed files cost nothing.
pub fn note_written(app: &mut App, path: &Path) {
    attach(app);
    let ex = &mut app.explorer;
    if is_ignore_file_name(path) {
        ex.filtered.clear();
    }
    let Some(dir) = path.parent() else {
        return;
    };
    if !ex.loaded || !ex.expanded.contains(dir) {
        return;
    }
    let listed = ex
        .children
        .get(dir)
        .is_some_and(|nodes| nodes.iter().any(|n| n.path == path));
    if !listed && !ex.filtered.contains(path) {
        ex.reload(dir);
        let now_listed = ex
            .children
            .get(dir)
            .is_some_and(|nodes| nodes.iter().any(|n| n.path == path));
        if !now_listed {
            ex.filtered.insert(path.to_path_buf());
        }
        ex.rebuild();
        app.dirty = true;
    }
}

// ---- file operations ------------------------------------------------------------------------
//
// Every path an operation acts on goes through `ensure_within(root, ..)` and the operation
// uses the path it returns. Typed names pass `validate_name` (one component: no '/', no
// `..`). The root itself is never renamed, moved or trashed. Writes happen only through
// `vr_fs::ops`, which never replace an existing path.

/// The workspace root `p` is in (W-2: each operation is confined to its own root, D109);
/// the first root for a path in none (then `ensure_within` refuses it).
fn root_for(app: &App, p: &Path) -> PathBuf {
    app.explorer
        .root_of(p)
        .map_or_else(|| app.explorer.root().to_path_buf(), |r| r.path.clone())
}

/// `p` confined to its workspace root, as the path to act on.
fn within(app: &App, p: &Path) -> Result<PathBuf, String> {
    // No folder: nothing to confine to, so nothing is touched (the tree root is empty).
    if app.explorer.roots.is_empty() {
        return Err(app.t("app.no_folder").to_string());
    }
    vr_fs::ensure_within(&root_for(app, p), p).map_err(|e| describe(app, &e))
}

/// The window's own folders are on this machine: decided by the tree's place. Every local stat
/// and resolve of the file commands is behind it.
fn local_tree(app: &App) -> bool {
    app.explorer.place.is_local()
}

/// Explorer moves never cross workspace roots (spec W); a copy does.
fn cross_root(app: &App, from: &Path) -> String {
    app.tf("explorer.cross_root", &[("path", &shown(app, from))])
}

/// `dest` (lexically in `root`) resolves into another workspace root, e.g. through a
/// folder link `api/link -> ../web/sub`. A path that cannot be resolved, or that leads
/// outside every root, is left to the existing checks (D109).
fn really_in_another_root(app: &App, dest: &Path, root: &Path) -> bool {
    // A server path is resolved by the helper inside its own root (SEC-R12); nothing local.
    if !local_tree(app) {
        return false;
    }
    // place: guarded (local window only)
    let Ok(real) = std::fs::canonicalize(dest) else {
        return false;
    };
    app.explorer.roots.iter().any(|r| {
        r.path != root
            && !r.missing
            // place: guarded (local window only)
            && std::fs::canonicalize(&r.path).is_ok_and(|rp| real.starts_with(rp))
    })
}

/// The folder new entries and pastes go to: the cursor row when it is a folder, else its
/// parent.
fn target_dir(app: &App) -> PathBuf {
    match app.explorer.current() {
        Some(r) if r.expandable() => r.path.clone(),
        Some(r) => r
            .path
            .parent()
            .map_or_else(|| root_for(app, &r.path), Path::to_path_buf),
        None => app.explorer.root().to_path_buf(),
    }
}

/// "in src/Controller" / "in the project folder", for prompt labels.
fn place(app: &App, dir: &Path) -> String {
    let rel = shown(app, dir);
    if rel.is_empty() {
        app.t("explorer.in_project").to_string()
    } else {
        app.tf("explorer.in_dir", &[("dir", &rel)])
    }
}

/// Puts the cursor on `path` when it is shown (selection = that row).
fn select_path(app: &mut App, path: &Path) {
    let place = app.explorer.place;
    if let Some(i) = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == place && !r.header && r.path == path)
    {
        app.explorer.cursor = i;
        app.explorer.selected.clear();
        app.explorer.sel_place = None;
        app.explorer.anchor = None;
        app.explorer.follow_cursor = true;
    }
}

/// New File (global ctrl+n, D22): in the explorer its selection's folder; elsewhere the active
/// file's folder, else the explorer's selected folder, else the active root.
fn new_file(app: &mut App, _: CmdArgs) -> CmdResult {
    if app.needs_folder(app.t("explorer.what_new_file")) {
        return Ok(());
    }
    ensure_loaded(app);
    let file_dir = app
        .active_doc()
        .and_then(|d| d.path.as_deref())
        .filter(|p| app.workspace.root_of(p).is_some())
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    let dir = match file_dir {
        Some(dir) if app.focus != Focus::Explorer => dir,
        _ if app.explorer.current().is_some() => {
            if on_other_place(app) {
                return Ok(());
            }
            target_dir(app)
        }
        _ => app
            .active_root()
            .map_or_else(|| app.explorer.root().to_path_buf(), |r| r.path.clone()),
    };
    prompt_new_in(app, dir, false);
    Ok(())
}

fn new_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    prompt_new(app, true);
    Ok(())
}

/// ctrl+n in the explorer: File / Folder (File first), then the name prompt.
fn new_entry(app: &mut App, _: CmdArgs) -> CmdResult {
    if app.needs_folder(app.t("explorer.what_new")) {
        return Ok(());
    }
    ensure_loaded(app);
    if on_other_place(app) {
        return Ok(());
    }
    let dir = target_dir(app);
    let message = app.tf("explorer.create_what", &[("place", &place(app, &dir))]);
    app.open_dialog(
        DialogWidget::Confirm(ConfirmDialog::new(
            app.t("explorer.new_title"),
            message,
            &[
                app.t("explorer.button_file"),
                app.t("explorer.button_folder"),
            ],
        )),
        DialogAction::NewKind { dir },
    );
    Ok(())
}

fn prompt_new(app: &mut App, folder: bool) {
    if app.needs_folder(if folder {
        app.t("explorer.what_new_folder")
    } else {
        app.t("explorer.what_new_file")
    }) {
        return;
    }
    ensure_loaded(app);
    if on_other_place(app) {
        return;
    }
    let dir = target_dir(app);
    prompt_new_in(app, dir, folder);
}

/// The name prompt for a new file or folder in `dir`.
pub fn prompt_new_in(app: &mut App, dir: PathBuf, folder: bool) {
    let (title, what) = if folder {
        (
            app.t("explorer.new_folder_title"),
            app.t("explorer.folder_name"),
        )
    } else {
        (
            app.t("explorer.new_file_title"),
            app.t("explorer.file_name"),
        )
    };
    let label = app.tf(
        "explorer.name_label",
        &[("what", &what), ("place", &place(app, &dir))],
    );
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(title, label, "")),
        DialogAction::NewEntry { dir, folder },
    );
}

/// Creates the typed file (then opens it) or folder in `dir`.
pub fn answer_new(app: &mut App, widget: DialogWidget, dir: PathBuf, folder: bool, text: &str) {
    let action = DialogAction::NewEntry {
        dir: dir.clone(),
        folder,
    };
    let path = match vr_fs::validate_name(text)
        .map_err(|e| describe(app, &e))
        .and_then(|()| within(app, &dir.join(text)))
    {
        Ok(p) => p,
        Err(e) => return reopen_with_error(app, widget, action, e),
    };
    // On a place job (D93); the window's own tree is LOCAL's (S10a3 routes sections).
    let fs = app.local_fs();
    let p = path.clone();
    let what = op_job(app);
    crate::place_jobs::run_paths(
        app,
        vec![path.clone()],
        what,
        move || {
            if folder {
                fs.create_dir(&p)
            } else {
                fs.create_file(&p)
            }
        },
        move |app, made, _| match made {
            Err(e) => {
                let msg = describe(app, &e);
                reopen_with_error(app, widget, action, msg);
            }
            Ok(()) => created(app, &dir, &path, folder),
        },
    );
}

/// The name of a place job of the explorer.
fn op_job(app: &App) -> String {
    app.tf(
        "rfile.job_op",
        &[("host", &host(app).unwrap_or_else(|| "localhost".into()))],
    )
}

/// After a new entry was made: shown and selected; a new file opens in edit mode.
fn created(app: &mut App, dir: &Path, path: &Path, folder: bool) {
    let (dir, path) = (dir.to_path_buf(), path.to_path_buf());
    expand_dir(app, &dir);
    select_path(app, &path);
    if folder {
        app.focus = Focus::Explorer;
    } else {
        match app.open_path(&path) {
            // A new file is made to be written: it opens in edit mode (D145, ctrl+n).
            Ok(()) => {
                app.focus = Focus::Editor;
                app.enter_edit_mode();
            }
            Err(e) => super::search::report_open_error(app, &e),
        }
    }
}

/// `path` confined to the project and strictly below its root: what rename, move and trash
/// act on. `ensure_within` is lexical, so a path inside a linked folder that leads outside
/// the project passes it; those are refused here (D109), the link itself is not (its folder
/// is inside).
fn below_root(app: &App, path: &Path) -> Result<PathBuf, String> {
    below_root_of(app, &root_for(app, path), path)
}

/// [`below_root`] for the workspace root `root` (`/rename` of a file in any root).
fn below_root_of(app: &App, root: &Path, path: &Path) -> Result<PathBuf, String> {
    // No folder: nothing may be renamed, moved or trashed, whatever root the caller names.
    if app.explorer.roots.is_empty() {
        return Err(app.t("app.no_folder").to_string());
    }
    let within = |p: &Path| vr_fs::ensure_within(root, p).map_err(|e| describe(app, &e));
    let p = within(path)?;
    let root = within(Path::new(""))?;
    if p == root {
        return Err(app.t("explorer.root_refused").to_string());
    }
    // A remote window: whether the path really lies inside the root is the helper's check
    // after resolution (SEC-R12); a local canonicalize would read this disk.
    if !local_tree(app) {
        return Ok(p);
    }
    if let Some(parent) = p.parent()
        && let (Ok(real_root), Ok(real_parent)) =
            // place: guarded (a remote window returned above)
            (std::fs::canonicalize(&root), std::fs::canonicalize(parent))
        && !real_parent.starts_with(&real_root)
    {
        return Err(app.tf(
            "explorer.linked_outside",
            &[
                ("path", &app.display_path(&p)),
                ("real", &real_parent.display()),
            ],
        ));
    }
    Ok(p)
}

fn rename(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    let Some(row) = app.explorer.current().cloned() else {
        return Ok(());
    };
    if row.reading {
        return Ok(());
    }
    if on_other_place(app) {
        return Ok(());
    }
    if row.depth == 0 {
        app.warn(app.t("explorer.root_refused"));
        return Ok(());
    }
    let label = app.tf("explorer.rename_label", &[("path", &shown(app, &row.path))]);
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("explorer.rename_title"),
            label,
            // Made visible: a server name may hold direction characters (SEC-R10); Enter on it
            // unchanged keeps the real name ([`answer_rename`]).
            &crate::ui::safe_text::sanitize(&row.name()),
        )),
        DialogAction::Rename(row.path),
    );
    Ok(())
}

/// Renames `path` to the typed name in the same folder; open tabs follow.
pub fn answer_rename(app: &mut App, widget: DialogWidget, path: PathBuf, text: &str) {
    // The name as the prompt showed it, unchanged: nothing to do (the real name may differ).
    let as_shown = path
        .file_name()
        .map(|n| crate::ui::safe_text::sanitize(&n.to_string_lossy()));
    if as_shown.as_deref() == Some(text) {
        return;
    }
    let action = DialogAction::Rename(path.clone());
    let root = root_for(app, &path);
    rename_then(app, &root, &path, text, move |app, r, _| match r {
        Ok(Some(to)) => select_path(app, &to),
        Ok(None) => {}
        Err(e) => reopen_with_error(app, widget, action, e),
    });
}

/// [`rename_in`] whose answer goes to `then` (with [`crate::place_jobs::When`]): in a remote
/// window the server's rename runs on a place job (D93).
pub fn rename_then<R: 'static>(
    app: &mut App,
    root: &Path,
    path: &Path,
    text: &str,
    then: impl FnOnce(&mut App, Result<Option<PathBuf>, String>, crate::place_jobs::When) -> R + 'static,
) -> Option<R> {
    let checked = (|| {
        vr_fs::validate_name(text).map_err(|e| describe(app, &e))?;
        let from = below_root_of(app, root, path)?;
        let parent = from.parent().map(Path::to_path_buf).unwrap_or_default();
        let to = vr_fs::ensure_within(root, &parent.join(text)).map_err(|e| describe(app, &e))?;
        if from != to {
            check_tab_free(app, &from, &to)?;
        }
        Ok((from, to))
    })();
    let (from, to) = match checked {
        Ok(ft) => ft,
        Err(e) => return Some(then(app, Err(e), crate::place_jobs::When::Now)),
    };
    if from == to {
        return Some(then(app, Ok(None), crate::place_jobs::When::Now));
    }
    let fs = app.local_fs();
    let (f, t) = (from.clone(), to.clone());
    let what = op_job(app);
    crate::place_jobs::run_paths(
        app,
        vec![from.clone(), to.clone()],
        what,
        move || fs.rename(&f, &t),
        move |app, r, when| {
            let r = match r {
                Err(e) => Err(describe(app, &e)),
                Ok(()) => {
                    retarget(app, &from, &to);
                    refresh_after(app, &[&from, &to]);
                    Ok(Some(to))
                }
            };
            then(app, r, when)
        },
    )
}

/// Renames `path` (strictly below the workspace root `root`) to the name `text` in the same
/// folder, with the explorer's checks: one valid name, inside the root, never over an
/// existing path or a path an open tab holds. Open tabs follow. `Ok(None)`: the same name.
pub fn rename_in(
    app: &mut App,
    root: &Path,
    path: &Path,
    text: &str,
) -> Result<Option<PathBuf>, String> {
    // A server answer later than the UI budget is applied when it comes, its error as a
    // notice; until then this says nothing was renamed yet.
    rename_then(app, root, path, text, |app, r, when| {
        if when == crate::place_jobs::When::Late
            && let Err(e) = &r
        {
            app.error(e.clone());
        }
        r
    })
    .unwrap_or(Ok(None))
}

/// Tabs of `from` (a file, or every file under a folder) now point at `to`, unsaved edits
/// included, and the watcher and the project search results follow them; so do the
/// recent-files list and the git marks (the old path's are dropped, the new path asks
/// afresh). Every rename and move (F2, the menu, `/rename`, cut + paste, Move to) ends here.
fn retarget(app: &mut App, from: &Path, to: &Path) {
    let moved_path = |old: &Path| -> Option<PathBuf> {
        let rest = old.strip_prefix(from).ok()?;
        Some(if rest.as_os_str().is_empty() {
            to.to_path_buf()
        } else {
            to.join(rest)
        })
    };
    let mut moved = Vec::new();
    // The window's own tree renames LOCAL's files: a server tab of the same path is another
    // file and keeps its path (SEC-S2).
    for (doc, _) in app
        .docs
        .iter_mut()
        .zip(&app.views)
        .filter(|(_, v)| v.place.is_local())
    {
        let Some(old) = doc.path.clone() else {
            continue;
        };
        let Some(new) = moved_path(&old) else {
            continue;
        };
        doc.path = Some(new.clone());
        moved.push((old, new));
    }
    for (old, new) in &moved {
        app.rewatch(PlaceId::LOCAL, Some(old), new);
        app.git.forget_doc(old);
        app.git.forget_doc(new);
    }
    // Oldest first, so the moved entries keep their order at the front of the list.
    let recent: Vec<(PathBuf, PathBuf)> = app
        .recent_files
        .entries
        .iter()
        .rev()
        .filter_map(|old| moved_path(old).map(|new| (old.clone(), new)))
        .collect();
    for (old, new) in recent {
        app.recent_file_renamed(&old, &new);
    }
    super::search::paths_moved(app, from, to);
    app.dirty = true;
}

/// Refuses moving `from` to `to` while a tab not under `from` holds `to` or a path under it
/// (a tab whose file was deleted on disk keeps its path, D82): one path never gets two tabs
/// (D95), as Save As refuses too.
fn check_tab_free(app: &App, from: &Path, to: &Path) -> Result<(), String> {
    // An existing `to` is refused by vr-fs as taken; only a name free on disk can still be
    // held by a tab.
    // (A remote window has no local stat: the tabs are checked in every case.)
    // place: guarded (local window only)
    if local_tree(app) && to.symlink_metadata().is_ok() {
        return Ok(());
    }
    let held = app
        .docs
        .iter()
        .filter_map(|d| d.path.as_deref())
        .find(|p| p.starts_with(to) && !p.starts_with(from));
    match held {
        Some(p) => Err(app.tf("explorer.open_in_tab", &[("path", &shown(app, p))])),
        None => Ok(()),
    }
}

/// Re-reads the shown folders holding `paths` after an operation of ours.
fn refresh_after(app: &mut App, paths: &[&Path]) {
    attach(app);
    for p in paths {
        if let Some(parent) = p.parent() {
            app.explorer.reload(parent);
        }
        app.explorer.reload(p);
    }
    app.explorer.rebuild();
}

/// Remembers the selection for `explorer.paste` (the root is never copied).
fn copy(app: &mut App, _: CmdArgs) -> CmdResult {
    remember(app, false);
    Ok(())
}

/// Like copy, but paste moves the paths (D108).
fn cut(app: &mut App, _: CmdArgs) -> CmdResult {
    remember(app, true);
    Ok(())
}

fn remember(app: &mut App, cut: bool) {
    ensure_loaded(app);
    let (paths, had_root) = targets(app);
    if paths.is_empty() {
        if had_root {
            app.warn(if cut {
                app.t("explorer.root_refused")
            } else {
                app.t("explorer.root_no_copy")
            });
        }
        return;
    }
    let args: [(&str, &dyn std::fmt::Display); 2] = [
        ("list", &list(app, &paths)),
        ("key", &app.key_hint("explorer.paste")),
    ];
    let msg = if cut {
        app.tf("explorer.cut_notice", &args)
    } else {
        app.tf("explorer.copied_notice", &args)
    };
    // The paths keep the place they were copied on: paste checks it before any I/O.
    app.explorer.copied_place = Some(targets_place(app));
    app.explorer.copied = paths;
    app.explorer.cut = cut;
    app.info(msg);
}

/// `name` for the `n`-th try: "main.rs", "main copy.rs", "main copy 2.rs", ...
fn copy_name(name: &str, n: usize) -> String {
    if n == 0 {
        return name.to_string();
    }
    let p = Path::new(name);
    let (stem, ext) = match (p.file_stem(), p.extension()) {
        (Some(s), Some(e)) => (s.to_string_lossy(), format!(".{}", e.to_string_lossy())),
        _ => (name.into(), String::new()),
    };
    if n == 1 {
        format!("{stem} copy{ext}")
    } else {
        format!("{stem} copy {n}{ext}")
    }
}

/// Why [`copy_free`] copied nothing.
enum CopyFail {
    Op(vr_fs::FsOpError),
    NoFreeName(String),
}

/// Copies `from` under a free name in `dest` (below the workspace root `root`): an existing
/// name is never replaced (vr-fs refuses it atomically), the next "copy" name is tried instead.
/// Runs on a place job in a remote window (D93), so it touches nothing of the `App`.
fn copy_free(
    fs: &dyn vr_fs::WorkspaceFs,
    root: &Path,
    from: &Path,
    name: &str,
    dest: &Path,
) -> Result<PathBuf, CopyFail> {
    for n in 0..1000 {
        let to =
            vr_fs::ensure_within(root, &dest.join(copy_name(name, n))).map_err(CopyFail::Op)?;
        // Pasting into the source's own folder: its own name is taken by itself, and vr-fs
        // would refuse a folder as "into itself" before reporting the name as taken.
        if to == from {
            continue;
        }
        match fs.copy(from, &to) {
            Ok(()) => return Ok(to),
            Err(vr_fs::FsOpError::AlreadyExists(p)) if p == to => continue,
            Err(e) => return Err(CopyFail::Op(e)),
        }
    }
    Err(CopyFail::NoFreeName(name.to_string()))
}

/// Copies the remembered paths into the folder under the cursor.
fn paste(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    if app.explorer.copied.is_empty() {
        let msg = app.tf(
            "explorer.nothing_to_paste",
            &[("key", &app.key_hint("explorer.copy"))],
        );
        app.info(msg);
        return Ok(());
    }
    // Paths of one place never go to another (plan ssh-ws §1, M3): refused with one notice
    // before any path is resolved, read or written; the copied paths stay for a paste on
    // their own place.
    let from = app.explorer.copied_place.unwrap_or(app.explorer.place);
    if from != app.explorer.cursor_place() {
        app.warn(app.t("explorer.cross_place"));
        return Ok(());
    }
    if on_other_place(app) {
        return Ok(());
    }
    let dest = match within(app, &target_dir(app)) {
        Ok(d) => d,
        Err(e) => anyhow::bail!(e),
    };
    if app.explorer.cut {
        // A cut is pasted once; whatever did not move stays where it was.
        let paths = std::mem::take(&mut app.explorer.copied);
        app.explorer.cut = false;
        move_and_finish(app, paths, dest, None);
        return Ok(());
    }
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for src in app.explorer.copied.clone() {
        let named = within(app, &src).and_then(|from| {
            let name = from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| app.tf("explorer.no_file_name", &[("path", &shown(app, &from))]))?;
            Ok((from, name))
        });
        match named {
            Ok(item) => items.push(item),
            Err(e) => errors.push(e),
        }
    }
    let root = root_for(app, &dest);
    let fs = app.local_fs();
    let d = dest.clone();
    let what = op_job(app);
    // The copies read their sources and land in `dest`.
    let mut keys: Vec<PathBuf> = items.iter().map(|(from, _)| from.clone()).collect();
    keys.push(dest.clone());
    crate::place_jobs::run_paths(
        app,
        keys,
        what,
        move || {
            items
                .into_iter()
                .map(|(from, name)| copy_free(&*fs, &root, &from, &name, &d))
                .collect::<Vec<_>>()
        },
        move |app, results, _| {
            let mut made = Vec::new();
            for r in results {
                match r {
                    Ok(to) => made.push(to),
                    Err(CopyFail::Op(e)) => errors.push(describe(app, &e)),
                    Err(CopyFail::NoFreeName(name)) => {
                        errors.push(app.tf("explorer.no_free_name", &[("name", &name)]))
                    }
                }
            }
            finish_batch(app, &dest, &made, &errors, false);
        },
    );
    Ok(())
}

/// After a paste or move: re-read `dest`, show it open with the first new item selected,
/// and report what worked and each failure.
fn finish_batch(app: &mut App, dest: &Path, made: &[PathBuf], errors: &[String], moved: bool) {
    attach(app);
    app.explorer.reload_all();
    if !made.is_empty() {
        expand_dir(app, dest);
        select_path(app, &made[0]);
        let args: [(&str, &dyn std::fmt::Display); 1] = [("list", &list(app, made))];
        let msg = if moved {
            app.tf("explorer.moved", &args)
        } else {
            app.tf("explorer.pasted", &args)
        };
        app.info(msg);
    }
    if !errors.is_empty() {
        let args: [(&str, &dyn std::fmt::Display); 1] = [("errors", &errors.join("; "))];
        app.error(if moved {
            app.tf("explorer.not_moved", &args)
        } else {
            app.tf("explorer.not_pasted", &args)
        });
    }
}

/// Asks for the folder to move the selection into.
fn move_selection(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    if targets_elsewhere(app) {
        return Ok(());
    }
    let (paths, had_root) = targets(app);
    if paths.is_empty() {
        if had_root {
            app.warn(app.t("explorer.root_refused"));
        }
        return Ok(());
    }
    let from_dir = paths[0].parent().map(Path::to_path_buf).unwrap_or_default();
    let label = if app.explorer.is_multi() {
        app.tf("explorer.move_label_multi", &[("list", &list(app, &paths))])
    } else {
        app.tf("explorer.move_label", &[("list", &list(app, &paths))])
    };
    let initial = app.display_path(&from_dir);
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("explorer.move_title"),
            label,
            &initial,
        )),
        DialogAction::MoveTo(paths),
    );
    Ok(())
}

/// Moves each path into the typed folder (never over an existing name); tabs follow.
pub fn answer_move(app: &mut App, widget: DialogWidget, paths: Vec<PathBuf>, text: &str) {
    let action = DialogAction::MoveTo(paths.clone());
    let from_root = paths
        .first()
        .map_or_else(|| app.explorer.root().to_path_buf(), |p| root_for(app, p));
    let typed = typed_folder(app, text, &from_root);
    let dest = match within(app, &typed) {
        Ok(d) if root_for(app, &d) != from_root => {
            let msg = cross_root(app, &paths[0]);
            return reopen_with_error(app, widget, action, msg);
        }
        Ok(d) => d,
        Err(e) => return reopen_with_error(app, widget, action, e),
    };
    // Whether it is a folder is asked in the same place job as the moves.
    move_and_finish(app, paths, dest, Some((widget, action)));
}

/// A folder typed in the Move prompt as the explorer shows paths: relative to the project
/// folder with one root; with several, `root-name/path` (a path that does not start with a
/// root name stays in `from_root`). Absolute paths are taken as typed.
fn typed_folder(app: &App, text: &str, from_root: &Path) -> PathBuf {
    let typed = Path::new(text);
    if typed.is_absolute() {
        return typed.to_path_buf();
    }
    if app.explorer.is_multi() {
        let mut parts = typed.components();
        if let Some(first) = parts.next()
            && let Some(r) = app
                .explorer
                .roots
                .iter()
                .find(|r| first.as_os_str() == r.name.as_str())
        {
            return r.path.join(parts.as_path());
        }
    }
    from_root.join(typed)
}

/// Moves each path into `dest` (never over an existing name; one already in `dest` stays);
/// tabs follow. `paths` come from `targets` (nested paths dropped). Returns the new paths and
/// one message per failure. A path of another workspace root than `dest` is not moved.
/// `reopen`: the Move prompt, put back with "not a folder" when `dest` is none (asked in the
/// same place job as the moves, D93).
fn move_and_finish(
    app: &mut App,
    paths: Vec<PathBuf>,
    dest: PathBuf,
    reopen: Option<(DialogWidget, DialogAction)>,
) {
    let (todo, mut errors) = plan_moves(app, paths, &dest);
    let fs = app.local_fs();
    let d = dest.clone();
    let check = reopen.is_some();
    let what = op_job(app);
    // Each moved path and the name it takes in `dest`.
    let keys = todo
        .iter()
        .flat_map(|from| {
            [
                from.clone(),
                dest.join(from.file_name().unwrap_or_default()),
            ]
        })
        .collect();
    crate::place_jobs::run_paths(
        app,
        keys,
        what,
        move || {
            if check && !fs.is_dir(&d) {
                return None;
            }
            Some(
                todo.into_iter()
                    .map(|from| {
                        let r = fs.move_to(&from, &d);
                        (from, r)
                    })
                    .collect::<Vec<_>>(),
            )
        },
        move |app, done, _| {
            let Some(done) = done else {
                let msg = app.tf("explorer.not_a_folder", &[("path", &shown(app, &dest))]);
                if let Some((widget, action)) = reopen {
                    reopen_with_error(app, widget, action, msg);
                }
                return;
            };
            let mut moved = Vec::new();
            for (from, r) in done {
                match r {
                    Ok(to) => {
                        retarget(app, &from, &to);
                        moved.push(to);
                    }
                    Err(e) => errors.push(describe(app, &e)),
                }
            }
            finish_batch(app, &dest, &moved, &errors, true);
        },
    );
}

/// The checks of a move into `dest`, before any file call: the paths to move and one message
/// per path refused.
fn plan_moves(app: &App, paths: Vec<PathBuf>, dest: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let mut moved = Vec::new();
    let mut errors = Vec::new();
    let dest_root = root_for(app, dest);
    // `dest` is lexical: a folder link inside this root can lead into another root, where
    // the move would land (D292). One canonicalize per batch.
    if really_in_another_root(app, dest, &dest_root) {
        for p in &paths {
            errors.push(cross_root(app, p));
        }
        return (moved, errors);
    }
    for p in paths {
        let from = match below_root(app, &p) {
            Ok(f) => f,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if root_for(app, &from) != dest_root {
            errors.push(cross_root(app, &from));
            continue;
        }
        if from.parent() == Some(dest) {
            continue;
        }
        if let Some(name) = from.file_name()
            && let Err(e) = check_tab_free(app, &from, &dest.join(name))
        {
            errors.push(e);
            continue;
        }
        moved.push(from);
    }
    (moved, errors)
}

/// Paths shown in a confirmation before "and N more".
const LIST_MAX: usize = 5;

/// Drops every path that lies under another path of the list (a trashed or moved folder
/// takes them along) and repeats; order is kept. O(n log n): sorted by components, a
/// folder's descendants follow it directly, so one pass against the last kept path does.
pub fn drop_nested(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut sorted: Vec<&PathBuf> = paths.iter().collect();
    sorted.sort();
    let mut keep: HashSet<PathBuf> = HashSet::new();
    let mut last: Option<&PathBuf> = None;
    for p in sorted {
        if last.is_some_and(|l| p.starts_with(l)) {
            continue;
        }
        keep.insert(p.clone());
        last = Some(p);
    }
    paths.into_iter().filter(|p| keep.remove(p)).collect()
}

/// What a multi-item operation acts on: the selection (or the cursor row) in row order,
/// without the root and without paths nested in another selected one. The flag says the
/// root was asked for.
pub(crate) fn targets(app: &App) -> (Vec<PathBuf>, bool) {
    let ex = &app.explorer;
    let rows: Vec<&Row> = if ex.selected.is_empty() {
        ex.current().into_iter().collect()
    } else {
        ex.rows.iter().filter(|r| ex.is_selected(r)).collect()
    };
    // A section header is no folder: nothing to act on, and not a root either.
    let rows: Vec<&Row> = rows.into_iter().filter(|r| !r.header).collect();
    let had_root = rows.iter().any(|r| r.depth == 0);
    let paths = rows
        .into_iter()
        .filter(|r| r.depth > 0 && !r.reading)
        .map(|r| r.path.clone())
        .collect();
    (drop_nested(paths), had_root)
}

/// The place [`targets`] are on: the selection's, else the cursor row's.
pub(crate) fn targets_place(app: &App) -> PlaceId {
    let ex = &app.explorer;
    if ex.selected.is_empty() {
        ex.cursor_place()
    } else {
        ex.sel_place.unwrap_or(ex.place)
    }
}

/// [`targets`] are on another place's section: refused with one notice naming it.
fn targets_elsewhere(app: &mut App) -> bool {
    let place = targets_place(app);
    if place == app.explorer.place {
        return false;
    }
    refuse_other_place(app, place);
    true
}

/// "a.txt, src/b.rs and 3 more".
fn list(app: &App, paths: &[PathBuf]) -> String {
    let mut names: Vec<String> = paths.iter().take(LIST_MAX).map(|p| shown(app, p)).collect();
    if paths.len() > LIST_MAX {
        names.push(app.tf("explorer.and_more", &[("n", &(paths.len() - LIST_MAX))]));
    }
    names.join(", ")
}

/// Open tabs of `path` or of files under it.
fn tabs_under(app: &App, paths: &[PathBuf]) -> Vec<usize> {
    (0..app.docs.len())
        .filter(|&i| {
            app.docs[i]
                .path
                .as_deref()
                .is_some_and(|d| paths.iter().any(|p| d.starts_with(p)))
        })
        .collect()
}

/// The server as the delete dialog and its notices name it, for the window's own tree's place:
/// `None` for LOCAL (the window's tree is always LOCAL's; S10a3 names a section's place), else
/// the ssh target the user connected to (checked by the one target validator), the server's
/// own host word only for a place made without the connect flow.
pub(crate) fn host(app: &App) -> Option<String> {
    let place = app.explorer.place;
    if place.is_local() {
        return None;
    }
    Some(host_label(&crate::ai::remote::host(app, place)))
}

/// Characters of a host name the delete dialog and its notices show.
const HOST_MAX: usize = 64;

/// A server-reported host as the delete dialog and its notices show it: made visible and cut
/// to [`HOST_MAX`] characters, so a long name cannot push the meaning out of the title
/// (CWE-451). A validated target passes too (it is already plain and short).
pub(crate) fn host_label(raw: &str) -> String {
    let shown = crate::ui::safe_text::sanitize(raw);
    if shown.chars().count() <= HOST_MAX {
        return shown;
    }
    let mut cut: String = shown.chars().take(HOST_MAX - 1).collect();
    cut.push('…');
    cut
}

/// Asks before moving the selection to the trash (D9), or in a remote window before deleting it
/// permanently on the server (D35: no trash there); Cancel is the default button.
fn delete(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    if targets_elsewhere(app) {
        return Ok(());
    }
    let (paths, had_root) = targets(app);
    if paths.is_empty() {
        if had_root {
            app.warn(app.t("explorer.root_refused"));
        }
        return Ok(());
    }
    let what = if paths.len() == 1 {
        shown(app, &paths[0])
    } else {
        app.tf(
            "explorer.n_items",
            &[("n", &paths.len()), ("list", &list(app, &paths))],
        )
    };
    let host = host(app);
    let mut msg = match &host {
        // No trash on the server (D35): the words say it is gone for good.
        Some(_) => app.tf("rexplorer.delete_ask", &[("what", &what)]),
        None => app.tf("explorer.trash_ask", &[("what", &what)]),
    };
    let unsaved: Vec<PathBuf> = tabs_under(app, &paths)
        .into_iter()
        .filter(|&i| app.docs[i].is_modified())
        .filter_map(|i| app.docs[i].path.clone())
        .collect();
    if !unsaved.is_empty() {
        msg.push_str(&app.tf("explorer.trash_unsaved", &[("list", &list(app, &unsaved))]));
    }
    if had_root {
        msg.push_str(if host.is_some() {
            app.t("rexplorer.delete_root_note")
        } else {
            app.t("explorer.trash_root_note")
        });
    }
    let mut dialog = match &host {
        Some(h) => ConfirmDialog::new(
            app.tf("rexplorer.delete_title", &[("host", h)]),
            msg,
            &[app.t("rexplorer.delete_button"), app.t("dialog.cancel")],
        ),
        None => ConfirmDialog::new(
            app.t("explorer.delete_title"),
            msg,
            &[app.t("explorer.move_to_trash"), app.t("dialog.cancel")],
        ),
    };
    dialog.selected = 1;
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::Trash(paths));
    Ok(())
}

/// Move to Trash (Delete Permanently in a remote window): unsaved buffers of the paths go to recovery first (nothing is trashed
/// when that fails); then each path is trashed and reported on its own. `paths` come from
/// `targets`, nested paths already dropped.
pub fn answer_trash(app: &mut App, paths: &[PathBuf]) {
    let mut errors = Vec::new();
    let mut checked = Vec::new();
    for p in paths {
        match below_root(app, p) {
            Ok(c) => checked.push(c),
            Err(e) => errors.push(e),
        }
    }
    let open = tabs_under(app, &checked);
    let kept = match app.keep_discarded(&open) {
        Ok(files) => files,
        Err(e) => {
            app.error(e);
            return;
        }
    };
    // The tabs as they were when their edits went to recovery: one typed into after that is
    // not closed by the answer (its newer text is in no file).
    let snap: Vec<(u64, u64)> = open
        .iter()
        .filter_map(|&i| app.docs.get(i))
        .map(|d| (d.id(), d.buffer.revision()))
        .collect();
    let host = host(app);
    if host.is_some() {
        // Permanent, after "Delete permanently on {host}?" (D35), on a place job (D93).
        let fs = app.local_fs();
        let what = op_job(app);
        crate::place_jobs::run_paths(
            app,
            checked.clone(),
            what,
            move || fs.delete(&checked),
            move |app, results, _| finish_trash(app, results, errors, kept, host, &snap),
        );
    } else {
        let results = app.trash.trash(&checked);
        finish_trash(app, results, errors, kept, host, &snap);
    }
}

/// What a trash or delete did: tabs of what is gone close, the tree follows, one notice says
/// what went and one names each failure.
fn finish_trash(
    app: &mut App,
    results: vr_fs::BatchResult,
    mut errors: Vec<String>,
    kept: Vec<PathBuf>,
    host: Option<String>,
    snap: &[(u64, u64)],
) {
    let mut done: Vec<PathBuf> = Vec::new();
    for (p, res) in results {
        match res {
            Ok(()) => done.push(p),
            Err(e) => errors.push(describe(app, &e)),
        }
    }
    let mut edited = Vec::new();
    let mut close = tabs_under(app, &done);
    close.sort_unstable();
    for i in close.into_iter().rev() {
        let d = &app.docs[i];
        if d.is_modified() && !snap.contains(&(d.id(), d.buffer.revision())) {
            let name = shown(app, d.path.as_deref().unwrap_or(Path::new("")));
            app.docs[i].set_disk_state(vr_core::DiskState::DeletedOnDisk);
            edited.push(name);
        } else {
            app.close_doc(i);
        }
    }
    if !edited.is_empty() {
        edited.reverse();
        app.warn(app.tf("rfile.kept_deleted", &[("list", &edited.join(", "))]));
    }
    let refs: Vec<&Path> = done.iter().map(PathBuf::as_path).collect();
    refresh_after(app, &refs);
    if !done.is_empty() {
        let mut msg = match &host {
            Some(h) => app.tf(
                "rexplorer.deleted",
                &[("list", &list(app, &done)), ("host", h)],
            ),
            None => app.tf("explorer.trashed", &[("list", &list(app, &done))]),
        };
        if !kept.is_empty() {
            let files: Vec<String> = kept.iter().map(|f| f.display().to_string()).collect();
            msg.push_str(&app.tf("explorer.trashed_kept", &[("files", &files.join(", "))]));
        }
        app.info(msg);
    }
    if !errors.is_empty() {
        let errors = errors.join("; ");
        app.error(match &host {
            Some(h) => app.tf("rexplorer.not_deleted", &[("errors", &errors), ("host", h)]),
            None => app.tf("explorer.not_trashed", &[("errors", &errors)]),
        });
    }
}

/// A message for an operation error that names the paths (project-relative) and says what
/// state things were left in.
pub fn describe(app: &App, e: &vr_fs::FsOpError) -> String {
    // Names and errors may come from a server (SEC-R10).
    crate::ui::safe_text::sanitize(&describe_raw(app, e))
}

fn describe_raw(app: &App, e: &vr_fs::FsOpError) -> String {
    use vr_fs::FsOpError as E;
    let p = |path: &Path| shown(app, path);
    match e {
        E::AlreadyExists(path) => app.tf("explorer.err_exists", &[("path", &p(path))]),
        E::NotFound(path) => app.tf("explorer.err_not_found", &[("path", &p(path))]),
        E::IntoItself { from, to } => app.tf(
            "explorer.err_into_itself",
            &[("from", &p(from)), ("to", &p(to))],
        ),
        E::NoFileName(path) => app.tf("explorer.no_file_name", &[("path", &p(path))]),
        E::CrossDevice { from, to } => app.tf(
            "explorer.err_cross_device",
            &[("from", &p(from)), ("to", &p(to))],
        ),
        E::PartialCopy { to, source } => app.tf(
            "explorer.err_partial_copy",
            &[("to", &p(to)), ("error", &describe(app, source))],
        ),
        E::InvalidName(name) => app.tf(
            "explorer.err_invalid_name",
            &[("name", &format!("{name:?}"))],
        ),
        E::OutsideRoot(path) => app.tf("explorer.outside_project", &[("path", &path.display())]),
        E::TrashRefused { path, reason } => app.tf(
            "explorer.err_trash_refused",
            &[("path", &p(path)), ("reason", &reason)],
        ),
        E::LeftAt {
            path,
            intended,
            source,
        } => app.tf(
            "explorer.err_left_at",
            &[
                ("path", &p(path)),
                ("intended", &p(intended)),
                ("error", &describe(app, source)),
            ],
        ),
        E::BothNamesLeft { from, to, source } => app.tf(
            "explorer.err_both_names",
            &[("from", &p(from)), ("to", &p(to)), ("error", &source)],
        ),
        E::Io { path, source } => format!("{}: {source}", p(path)),
        E::Trash(msg) => app.tf("explorer.err_trash", &[("error", &msg)]),
    }
}

/// Shows the active file in the tree: its folders are expanded and the cursor is put on it.
fn reveal(app: &mut App, _: CmdArgs) -> CmdResult {
    show_and_focus(app);
    let Some(path) = app.active_doc().and_then(|d| d.path.clone()) else {
        return Ok(());
    };
    reveal_path(app, &path);
    Ok(())
}

/// Expands every folder between the root and `path` and selects `path` when it is shown.
pub fn reveal_path(app: &mut App, path: &Path) {
    let root = root_for(app, path);
    if !path.starts_with(&root) {
        let msg = app.tf("explorer.outside_project", &[("path", &path.display())]);
        app.info(msg);
        return;
    }
    // Root first: each step must be listed in its parent before the next folder is opened,
    // so a folder the tree hides is never expanded (nor watched).
    let mut steps: Vec<&Path> = path
        .ancestors()
        .take_while(|a| a.starts_with(&root) && *a != root)
        .collect();
    steps.reverse();
    for step in steps {
        let Some(parent) = step.parent() else {
            return;
        };
        if !app.explorer.expanded.contains(parent) {
            expand_dir(app, parent);
            if !app.explorer.expanded.contains(parent) {
                // Unreadable: expand_dir said so.
                return;
            }
        }
        if !listed(app, parent, step) {
            // The listing may predate the file; read it once more before giving up.
            app.explorer.reload(parent);
            app.explorer.rebuild();
        }
        if !listed(app, parent, step) {
            let msg = not_shown_reason(app, path);
            app.info(msg);
            return;
        }
    }
    select_path(app, path);
}

/// `child` is in the listing of the expanded folder `dir`.
fn listed(app: &App, dir: &Path, child: &Path) -> bool {
    app.explorer
        .children
        .get(dir)
        .is_some_and(|nodes| nodes.iter().any(|n| n.path == child))
}

/// Why `path` has no row, and how to show it (reveal never turns a filter off itself).
fn not_shown_reason(app: &App, path: &Path) -> String {
    let rel = shown(app, path);
    let names: Vec<String> = path
        .strip_prefix(root_for(app, path))
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let how = |cmd: &str| {
        if app.display_key(cmd).is_none() {
            app.tf("explorer.the_command", &[("cmd", &cmd)])
        } else {
            app.key_hint(cmd)
        }
    };
    if names.iter().any(|n| n == ".git") {
        app.tf("explorer.nr_git", &[("path", &rel)])
    // place: guarded (local window only)
    } else if local_tree(app) && path.symlink_metadata().is_err() {
        app.tf("explorer.nr_missing", &[("path", &rel)])
    } else if !app.explorer.tree.show_hidden() && names.iter().any(|n| n.starts_with('.')) {
        app.tf(
            "explorer.nr_hidden",
            &[("path", &rel), ("how", &how("explorer.toggle_hidden"))],
        )
    } else {
        app.tf(
            "explorer.nr_ignored",
            &[("path", &rel), ("how", &how("explorer.toggle_ignored"))],
        )
    }
}

/// Shows or hides paths matched by .gitignore (AC-9); shown ones are drawn dimmed.
fn toggle_ignored(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    let on = !app.explorer.tree.show_ignored();
    app.explorer.tree.set_show_ignored(on);
    app.explorer.reload_all();
    app.info(if on {
        app.t("explorer.ignored_shown")
    } else {
        app.t("explorer.ignored_hidden")
    });
    Ok(())
}

/// The folder row under the cursor (a root or a folder; never a file, a link or a root whose
/// folder is gone), as a canonical path for the search scope.
pub fn folder_under_cursor(app: &App) -> Option<PathBuf> {
    let row = app.explorer.current()?;
    // Search scopes the window's own folders only: another place's row (or a header) is no
    // folder of theirs, even when a path of the same name is.
    if row.kind != NodeKind::Dir || row.missing || row.header || row.place != app.explorer.place {
        return None;
    }
    if !local_tree(app) {
        // No local canonicalize: the server path as listed (its helper confines the search).
        return super::search::in_workspace(app, &row.path).then(|| row.path.clone());
    }
    // place: guarded (a remote window returned above)
    let canon = row.path.canonicalize().ok()?;
    // A child of an expanded link can resolve outside the workspace.
    super::search::in_workspace(app, &canon).then_some(canon)
}

fn folder_search(app: &mut App, replace: bool) -> CmdResult {
    ensure_loaded(app);
    if on_other_place(app) {
        return Ok(());
    }
    match folder_under_cursor(app) {
        Some(f) => super::search::open_folder(app, &f, replace),
        None => app.info(app.t("explorer.select_folder")),
    }
    Ok(())
}

/// Search in Folder (D328): the find box in Project scope limited to the folder under the cursor.
fn search_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    folder_search(app, false)
}

/// Replace in Folder (D328): as [`search_folder`], with the replace row.
fn replace_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    folder_search(app, true)
}

/// Shows or hides dotfiles (`.git` is never listed).
fn toggle_hidden(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    let on = !app.explorer.tree.show_hidden();
    app.explorer.tree.set_show_hidden(on);
    app.explorer.reload_all();
    app.info(if on {
        app.t("explorer.hidden_shown")
    } else {
        app.t("explorer.hidden_hidden")
    });
    Ok(())
}

/// Editor → explorer (when shown) → terminal (when shown with a terminal in it) → AI panel
/// (when shown) → editor
/// (D266). The find box (either scope) is not in the cycle: it keeps Tab for its own fields
/// and is reached with ctrl+f. A focused terminal keeps Tab for its program; ctrl+` gives
/// the keys back.
fn focus_cycle(app: &mut App, _: CmdArgs) -> CmdResult {
    let terminal = app.terminal.visible && !app.terminal.tabs.is_empty();
    let ai = app.ai.visible;
    app.focus = match app.focus {
        Focus::Editor | Focus::FindBar if app.explorer.visible => {
            ensure_loaded(app);
            Focus::Explorer
        }
        Focus::Editor | Focus::FindBar | Focus::Search | Focus::Explorer if terminal => {
            Focus::Terminal
        }
        Focus::Editor | Focus::FindBar | Focus::Search | Focus::Explorer | Focus::Terminal
            if ai =>
        {
            Focus::Ai
        }
        _ => {
            super::search::focus_editor(app);
            return Ok(());
        }
    };
    Ok(())
}

/// Go to file (ctrl+p): the palette lists project files by fuzzy name (AC-9: ignored files
/// are not in the index).
fn goto_file(app: &mut App, _: CmdArgs) -> CmdResult {
    super::palette::open_files(app);
    Ok(())
}

/// Temp files of an interrupted save (`.vr-ide-save-*.tmp`), conflict copies a refused save
/// kept (`*.vr-ide-conflict-*`) and stranded rename temps (`.*.vr-tmp-*`).
pub fn is_leftover(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    vr_core::document::is_save_temp(path)
        || name.contains(".vr-ide-conflict-")
        || (name.starts_with('.') && name.contains(".vr-tmp-"))
}

/// Names leftover files in `dir` that no notice named yet (D76.4). They may hold the only
/// copy of someone's data, so they are never deleted automatically.
fn report_leftovers(app: &mut App, dir: &Path) {
    // Keyed on the window's place (review R35 note 9), not the explorer's fs kind.
    let entries: Vec<PathBuf> = if !local_tree(app) || app.explorer.is_remote() {
        // The listing just read from the server; never this disk (SEC-R8).
        app.explorer
            .children
            .get(dir)
            .map(|nodes| nodes.iter().map(|n| n.path.clone()).collect())
            .unwrap_or_default()
    } else {
        // place: guarded (a remote window took the branch above)
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        entries.filter_map(Result::ok).map(|e| e.path()).collect()
    };
    let mut found: Vec<PathBuf> = entries
        .into_iter()
        .filter(|p| is_leftover(p) && !app.explorer.reported_leftovers.contains(p))
        .collect();
    if found.is_empty() {
        return;
    }
    found.sort();
    let msg = format!(
        "leftover files from interrupted or refused saves and moves (not deleted; check and \
         remove them yourself): {}",
        list(app, &found)
    );
    app.explorer.reported_leftovers.extend(found);
    app.warn(msg);
}
