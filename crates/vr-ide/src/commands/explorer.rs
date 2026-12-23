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
use super::explorer_ssh::{SshRequest, SshRowKind, SshView};
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus, KeysAt};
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
        name: "explorer.collapse_all",
        title: "Explorer: Collapse Folders in Explorer",
        run: collapse_all,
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
        name: "explorer.goto_file",
        title: "Explorer: Go to File in Folder",
        run: goto_file_in_folder,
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
    /// A section row that names no file (the WORKSPACES header and add row; the SSH header,
    /// add row, store error, a connection that is not connected, a status line, a folder
    /// error): its `path` is a NUL-marked name and file commands refuse it.
    pub header: bool,
    /// The row's kind in its section; also set on a connected connection's row, which
    /// is its start folder's root (`header` is false there).
    pub ssh: Option<SshRowKind>,
    /// A compact row (setting `explorer_compact_folders`): the first folder of a chain of
    /// folders that each hold only the next one, drawn as one row `a/b/c`. `path` is the last
    /// folder of the chain, which the row's commands act on.
    pub compact: Option<PathBuf>,
}

/// Longest chain of single-child folders read ahead when one is opened (a guard against a
/// folder tree that never ends).
const MAX_CHAIN: usize = 64;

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

    /// The name as drawn: a compact row's folders joined by `/` from its first one.
    pub fn shown_name(&self) -> String {
        let Some(head) = &self.compact else {
            return self.name();
        };
        let base = head.parent().unwrap_or(head);
        self.path
            .strip_prefix(base)
            .unwrap_or(&self.path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }

    /// The first folder this row stands for: the head of a compact row, else its own path.
    pub fn first_path(&self) -> &Path {
        self.compact.as_deref().unwrap_or(&self.path)
    }

    /// `p` is shown by this row: its own path, or a folder of its compact chain.
    pub fn stands_for(&self, p: &Path) -> bool {
        self.path == p
            || self
                .compact
                .as_ref()
                .is_some_and(|h| p.starts_with(h) && self.path.starts_with(p))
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
/// ssh-ws §1/§2): its tree is listed under the connection's row of the SSH section. Its tree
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

/// A row of the SSH section: a NUL-marked path names no file.
fn ssh_row(path: String, depth: usize, place: PlaceId, label: String, kind: SshRowKind) -> Row {
    Row {
        path: PathBuf::from(format!("\u{0}ssh-{path}")),
        kind: NodeKind::File,
        ignored: false,
        depth,
        label: Some(label),
        missing: false,
        reading: false,
        link: false,
        place,
        header: true,
        ssh: Some(kind),
        compact: None,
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

/// A listing that took this long held the UI already: an empty root's by-name check is not
/// waited for after it. Whether the folder waits for a fresher listing is told by the answer
/// itself ([`vr_remote::fs::take_listed`]), never by this time. Derived from RemoteFs's
/// `LIST_WAIT`, a little below it so the timer's jitter does not hide a late one.
const LATE_LISTING: Duration =
    vr_remote::fs_cache::LIST_WAIT.saturating_sub(Duration::from_millis(50));
const _: () = assert!(
    LATE_LISTING.as_millis() > 0,
    "LIST_WAIT is too short to tell"
);

/// How long the by-name check of an empty server root may hold the UI.
const ROOT_CHECK_WAIT: Duration = vr_remote::fs_cache::LIST_WAIT;

#[cfg(test)]
thread_local! {
    /// Tests: this thread acts as on a loaded machine (see [`act_loaded`]).
    static LOADED: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

/// Tests: from now on this thread acts as on a loaded machine: no by-name root check answers
/// within its wait (`checks`), every listing is measured late (`listings`).
#[cfg(test)]
pub fn act_loaded(checks: bool, listings: bool) {
    LOADED.with(|l| l.set((checks, listings)));
}

#[cfg(test)]
thread_local! {
    /// Tests: the by-name root checks started on this thread, held for the test to answer
    /// (see [`hold_root_checks`]); `None` while checks ask the server.
    static HELD_CHECKS: std::cell::RefCell<Option<Vec<Arc<RootCheck>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Tests: from now on a by-name root check started on this thread asks nothing and answers
/// when the test says so ([`answer_held_root_checks`]), as a check whose answer comes before
/// or after the root's listing.
#[cfg(test)]
pub fn hold_root_checks() {
    HELD_CHECKS.with(|h| *h.borrow_mut() = Some(Vec::new()));
}

/// Tests: answers every held root check with `gone`; how many were held.
#[cfg(test)]
pub fn answer_held_root_checks(gone: bool) -> usize {
    HELD_CHECKS.with(|h| {
        let held = h
            .borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        for check in &held {
            check.answer(gone);
        }
        held.len()
    })
}

/// [`ROOT_CHECK_WAIT`] (zero for a test acting loaded).
fn root_check_wait() -> Duration {
    #[cfg(test)]
    if LOADED.with(std::cell::Cell::get).0 {
        return Duration::ZERO;
    }
    ROOT_CHECK_WAIT
}

/// [`LATE_LISTING`] (zero for a test acting loaded).
fn late_listing() -> Duration {
    #[cfg(test)]
    if LOADED.with(std::cell::Cell::get).1 {
        return Duration::ZERO;
    }
    LATE_LISTING
}

/// The by-name check of an empty server root, run on a thread of its own: its answer
/// (`Some(gone)`) once that thread has it.
#[derive(Debug, Default)]
struct RootCheck {
    gone: std::sync::Mutex<Option<bool>>,
    cv: std::sync::Condvar,
}

impl RootCheck {
    fn answer(&self, gone: bool) {
        *self
            .gone
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(gone);
        self.cv.notify_all();
    }

    /// The answer, waiting at most `wait` for it.
    fn wait(&self, wait: Duration) -> Option<bool> {
        let until = Instant::now() + wait;
        let mut gone = self
            .gone
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while gone.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            gone = self
                .cv
                .wait_timeout(gone, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        *gone
    }
}

/// A by-name root check's answer, kept for the root's next re-read.
#[derive(Debug, Clone, Copy)]
struct RootAnswer {
    gone: bool,
    /// Taken on the announcement of the listing that outlasted the check's re-read: this
    /// re-read is the last one of that check, late or not.
    last: bool,
}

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
    /// slow link gets one re-read per announcement, never an endless chain of them. Unless the
    /// cache tells that listing early (the announcement is still to come: the event taken for
    /// it was a change of the folder itself), then the folder waits for the real one.
    announced: HashSet<PathBuf>,
    /// Folders a watcher event changed (a create, remove or rename in them, a change of a path
    /// their listing does not know, the folder itself, a rescan) since the last flush. A late listing of one of
    /// them is never final, announced or not: the listing kept may be older than that change,
    /// so the folder stays pending until a fresher listing is announced. A set, so the order
    /// of the events within one drain does not matter.
    touched: HashSet<PathBuf>,
    /// Folders whose cache announcement (`Modified(dir)`) is still to come: every listing
    /// answered from the cache's older one, or not at all yet, has one. When nobody waits for
    /// it any more (that listing was final, or a fresher one was read meanwhile) it is taken
    /// and dropped, so a `Modified(dir)` after it is a change of the folder itself.
    owed: HashSet<PathBuf>,
    /// By-name checks of empty server roots that did not answer within their wait; the root
    /// stays pending meanwhile. [`flush`] takes each answer once it is in and re-reads its
    /// root then ([`Explorer::take_root_answers`]).
    root_checks: HashMap<PathBuf, Arc<RootCheck>>,
    /// The answers taken so: the re-read uses its root's answer instead of asking again, so a
    /// slow link gets one check per re-read, never an endless chain of them.
    root_answers: HashMap<PathBuf, RootAnswer>,
    /// Roots whose re-read took a check's answer but got a late listing: the cache's older
    /// one, while the fresher listing is still on its way. Its announcement (`Modified(dir)`)
    /// re-reads the root once more with the same answer, the last re-read of that check.
    late_answers: HashMap<PathBuf, bool>,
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
    /// The SSH section as the owner last set it (`None`: no section is drawn).
    pub ssh: Option<SshView>,
    /// What the SSH rows asked for since the owner last took them.
    pub ssh_requests: Vec<SshRequest>,
    /// Folders of a section whose listing failed: the reason (made visible) shown as an error
    /// row under the open folder until it is read again.
    pub(crate) list_errors: HashMap<PathBuf, String>,
    /// Compact folders (setting `explorer_compact_folders`): a chain of folders that each hold
    /// only the next one is one row, and opening a folder also reads such a chain below it.
    pub compact: bool,
    /// The active file the explorer last revealed by itself (setting `explorer_auto_reveal`):
    /// it is revealed again only when another file becomes active or the panel is shown again.
    pub revealed: Option<At>,
    /// The folder of the [`Explorer::revealed`] file's tree whose late listing the reveal waits
    /// for: once its answer is in, the reveal carries on from there; closed meanwhile, it stops.
    pub reveal_wait: Option<PathBuf>,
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
            touched: HashSet::new(),
            owed: HashSet::new(),
            root_checks: HashMap::new(),
            root_answers: HashMap::new(),
            late_answers: HashMap::new(),
            // place: guarded (`Tree::new` reads nothing; listings use the place's fs)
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
            ssh: None,
            ssh_requests: Vec::new(),
            list_errors: HashMap::new(),
            compact: true,
            revealed: None,
            reveal_wait: None,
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
        self.touched.retain(|p| kept(p));
        self.owed.retain(|p| kept(p));
        self.root_checks.retain(|p, _| kept(p));
        self.root_answers.retain(|p, _| kept(p));
        self.late_answers.retain(|p, _| kept(p));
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
            // place: guarded (`Tree::new` reads nothing; listings use the place's fs)
            .map(|r| Tree::new(&r.path, self.tree.show_hidden(), self.tree.show_ignored()))
    }

    /// Lists `dir` with its root's tree; reading a root's own folder also updates its
    /// missing mark (the only place the explorer learns it, so no frame stats a root).
    ///
    /// Through the window's file system: in a remote window the server answers, within its
    /// UI budget or with `WouldBlock` while the listing is on its way ([`Explorer::pending`]).
    fn list(&mut self, dir: &Path) -> io::Result<Vec<Node>> {
        let started = Instant::now();
        vr_remote::fs::take_listed();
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
        let late = started.elapsed() >= late_listing();
        // The cache's older listing, while the fresher one is on its way and is announced.
        // `early`: asked while an earlier listing's announcement is still to come, so the event
        // taken as the announcement was not it.
        let (stale, early) = match vr_remote::fs::take_listed() {
            Some(vr_remote::fs::Listed::Stale { early }) => (true, early),
            _ => (false, false),
        };
        if stale || matches!(&listed, Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
            self.owed.insert(dir.to_path_buf());
        }
        self.late_answers.remove(dir);
        let check_answer = self
            .root_answers
            .get(dir)
            .filter(|a| !a.last)
            .map(|a| a.gone);
        // An announced listing is final unless a watcher event changed the folder since, or the
        // cache announcement it was read for is still to come (a check's answer is no cache
        // announcement: the late listing it took is re-read on that one, `late_answers`).
        let fin = self.announced.remove(dir)
            && !self.touched.contains(dir)
            && (check_answer.is_some() || !early);
        let mut checking = false;
        let listed = match listed {
            Ok(nodes) if nodes.is_empty() && self.is_root(dir) => {
                let (listed, on_its_way) = self.empty_root(dir, late);
                checking = on_its_way;
                listed
            }
            other => {
                // A root with files, or one that cannot be listed: a check's answer is moot.
                if !matches!(&other, Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
                    self.root_checks.remove(dir);
                    self.root_answers.remove(dir);
                }
                other
            }
        };
        let waiting = match &listed {
            Err(e) => e.kind() == io::ErrorKind::WouldBlock,
            Ok(_) => checking || (stale && !fin),
        };
        if waiting {
            self.pending.insert(dir.to_path_buf());
        } else {
            self.pending.remove(dir);
            // A check's answer settled the root, but this listing may be the cache's older one
            // while the fresher listing is still on its way: its announcement re-reads once more.
            if stale
                && listed.is_ok()
                && let Some(gone) = check_answer
            {
                self.late_answers.insert(dir.to_path_buf(), gone);
            }
        }
        let blocked = matches!(&listed, Err(e) if e.kind() == io::ErrorKind::WouldBlock);
        if !blocked && let Some(r) = self.roots.iter_mut().find(|r| r.path == dir) {
            r.missing = matches!(&listed, Err(e) if is_gone(e));
        }
        listed
    }

    /// An empty listing of the root `dir`, and whether its by-name check is still on its way.
    /// The helper lists a server folder deleted under its open handle as empty, so on a
    /// server the path is asked once more by name (only for an empty root): not found there
    /// means missing.
    ///
    /// `browse` may take its full listing deadline (30 s) on a stalled link: it runs on a
    /// thread of its own and the UI waits at most ROOT_CHECK_WAIT for it, and not at all after
    /// a late listing (that one held the UI already) or for a check already on its way. A
    /// check that has not answered keeps the root pending; [`flush`] re-reads the root once
    /// its answer is in, and that re-read uses the answer.
    fn empty_root(&mut self, dir: &Path, late: bool) -> (io::Result<Vec<Node>>, bool) {
        if let Some(answer) = self.root_answers.remove(dir) {
            return (root_answer(dir, answer.gone), false);
        }
        let (check, waited) = match self.root_checks.remove(dir) {
            Some(check) => (check, true),
            None => match self.start_root_check(dir) {
                Some(check) => (check, late),
                None => return (Ok(Vec::new()), false),
            },
        };
        let wait = if waited {
            Duration::ZERO
        } else {
            root_check_wait()
        };
        match check.wait(wait) {
            Some(gone) => (root_answer(dir, gone), false),
            None => {
                self.root_checks.insert(dir.to_path_buf(), check);
                (Ok(Vec::new()), true)
            }
        }
    }

    /// Asks the server for the root `dir` by name on a thread of its own; `None` for a tree
    /// not on a server or when no thread can start (the root counts as still there then).
    fn start_root_check(&self, dir: &Path) -> Option<Arc<RootCheck>> {
        use vr_proto::msg::RpcError;
        use vr_remote::error::RemoteError;
        let remote = match &self.section {
            Some(s) => s.remote.clone(),
            None => self.fs.1.clone(),
        }?;
        let check = Arc::new(RootCheck::default());
        #[cfg(test)]
        if HELD_CHECKS
            .with(|h| h.borrow_mut().as_mut().map(|held| held.push(check.clone())))
            .is_some()
        {
            return Some(check);
        }
        let answer = check.clone();
        let path = dir.to_path_buf();
        std::thread::Builder::new()
            .name("vr-ide-root-check".into())
            .spawn(move || {
                answer.answer(matches!(
                    remote.browse(&path, false),
                    Err(RemoteError::Rpc(RpcError::NotFound | RpcError::NotDir))
                ));
            })
            .ok()?;
        Some(check)
    }

    /// Takes the answers of root checks that came in since the last pass: each root that is
    /// still shown is re-read on this flush, taken as final like an announced listing. When
    /// that listing is late, the listing still on its way gets one more re-read on its
    /// announcement ([`Explorer::late_answers`]).
    fn take_root_answers(&mut self) {
        let answered: Vec<(PathBuf, bool)> = self
            .root_checks
            .iter()
            .filter_map(|(dir, check)| Some((dir.clone(), check.wait(Duration::ZERO)?)))
            .collect();
        for (dir, gone) in answered {
            self.root_checks.remove(&dir);
            if self.expanded.contains(&dir) {
                self.root_answers
                    .insert(dir.clone(), RootAnswer { gone, last: false });
                self.announced.insert(dir.clone());
                self.dirty.insert(dir);
            }
        }
    }

    /// A by-name root check of this tree is on its way.
    fn checks_root(&self) -> bool {
        !self.root_checks.is_empty()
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
        self.list_errors.remove(dir);
        let nodes = match self.list(dir) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.expanded.insert(dir.to_path_buf());
                self.rebuild();
                return Ok(());
            }
            Err(e) if self.section.is_some() && !self.is_root(dir) && !is_gone(&e) => {
                // A server folder that cannot be read stays open with its reason on an error
                // row; Enter or a click reads it again.
                let reason = crate::ui::safe_text::sanitize(&e.to_string());
                self.children.remove(dir);
                self.list_errors.insert(dir.to_path_buf(), reason);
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
        self.read_chain(dir);
        self.rebuild();
        Ok(())
    }

    /// With compact folders, opens the chain of folders below the just opened `dir` that each
    /// hold only the next folder, so the compact row shows the last one's content at once. A
    /// root's only child starts a chain of its own and stays closed (a root never merges).
    /// A linked folder never joins a chain: it is a row of its own, read when opened.
    fn read_chain(&mut self, dir: &Path) {
        if !self.compact || self.is_root(dir) {
            return;
        }
        let mut cur = dir.to_path_buf();
        for _ in 0..MAX_CHAIN {
            let next = match self.children.get(&cur).map(Vec::as_slice) {
                Some([only]) if only.kind == NodeKind::Dir => only.path.clone(),
                _ => return,
            };
            match self.list(&next) {
                Ok(nodes) => {
                    self.children.insert(next.clone(), nodes);
                    self.expanded.insert(next.clone());
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // Shown open with its "reading…" row until the late answer comes.
                    self.expanded.insert(next);
                    return;
                }
                // Left closed: opening it shows why.
                Err(_) => return,
            }
            cur = next;
        }
    }

    /// Folds every open folder below the roots of this tree, keeping the roots open; when
    /// none is open below them, folds the roots too (VS Code's Collapse Folders in Explorer).
    /// A compact row folds at its last folder, so the chain stays one row. Returns whether
    /// anything was folded.
    fn collapse_all_folders(&mut self, roots_too: bool) -> bool {
        let roots: HashSet<PathBuf> = self.roots.iter().map(|r| r.path.clone()).collect();
        // The folders shown open: a chain's inner folders are part of their row, not open rows.
        let open: Vec<PathBuf> = self
            .own_rows()
            .into_iter()
            .filter(|r| r.expandable() && self.expanded.contains(&r.path))
            .filter(|r| roots_too || !roots.contains(&r.path))
            .map(|r| r.path)
            .collect();
        for dir in &open {
            self.list_errors.retain(|p, _| !p.starts_with(dir));
            self.expanded.retain(|p| !p.starts_with(dir));
            self.children.retain(|p, _| !p.starts_with(dir));
            self.pending.retain(|p| !p.starts_with(dir));
            self.announced.retain(|p| !p.starts_with(dir));
            self.owed.retain(|p| !p.starts_with(dir));
            self.root_checks.retain(|p, _| !p.starts_with(dir));
            self.root_answers.retain(|p, _| !p.starts_with(dir));
            self.late_answers.retain(|p, _| !p.starts_with(dir));
        }
        !open.is_empty()
    }

    /// A row below a root of this tree is an open folder (a compact chain's inner folders do
    /// not count: they are part of their row).
    fn has_open_below_roots(&self) -> bool {
        self.own_rows()
            .iter()
            .any(|r| r.depth > 0 && r.expandable() && self.expanded.contains(&r.path))
    }

    /// Collapses `dir` (a root too, like a connection's row); folders below it are read again
    /// when shown.
    pub fn collapse(&mut self, dir: &Path) {
        self.list_errors.retain(|p, _| !p.starts_with(dir));
        self.expanded.retain(|p| !p.starts_with(dir));
        self.children.retain(|p, _| !p.starts_with(dir));
        self.pending.retain(|p| !p.starts_with(dir));
        self.announced.retain(|p| !p.starts_with(dir));
        self.owed.retain(|p| !p.starts_with(dir));
        self.root_checks.retain(|p, _| !p.starts_with(dir));
        self.root_answers.retain(|p, _| !p.starts_with(dir));
        self.late_answers.retain(|p, _| !p.starts_with(dir));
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
                self.owed.retain(|p| !p.starts_with(dir));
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

    /// Flattens the expanded tree into rows under the WORKSPACES header, then the SSH section.
    /// The cursor stays on its row (or near its old place when that row is gone); selected
    /// paths that are gone are dropped.
    pub fn rebuild(&mut self) {
        let keep = self.current().map(|r| {
            (
                r.place,
                r.header,
                r.path.clone(),
                r.first_path().to_path_buf(),
            )
        });
        let keep_conn = match self.current().and_then(|r| r.ssh.as_ref()) {
            Some(SshRowKind::Connection(id)) => Some(*id),
            _ => None,
        };
        let mut rows = Vec::new();
        self.push_workspace_rows(&mut rows);
        self.push_ssh_rows(&mut rows);
        let old = self.cursor;
        self.rows = rows;
        // The same row, else the compact row that now holds its folder (a chain that grew or
        // shrank keeps the cursor on the folder it was on).
        // A connection's row changes form with its tree: it is followed by id, not by path.
        let kept = keep.and_then(|(place, header, p, first)| {
            let at = |f: &dyn Fn(&Row) -> bool| {
                self.rows
                    .iter()
                    .position(|r| r.place == place && r.header == header && f(r))
            };
            keep_conn
                .and_then(|id| self.connection_row(id))
                .or_else(|| at(&|r| r.path == p))
                .or_else(|| at(&|r| r.stands_for(&p)))
                .or_else(|| at(&|r| r.stands_for(&first)))
                .or_else(|| self.row_of_down_place(place))
        });
        self.cursor = kept.unwrap_or(old.min(self.rows.len().saturating_sub(1)));
        if kept.is_none() {
            self.leave_section_row();
        }
        let sel = self.sel_place.unwrap_or(self.place);
        let shown: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| r.place == sel && !r.header && r.ssh.is_none())
            .collect();
        // A selected folder that joined a compact chain is selected as that chain's row.
        self.selected = std::mem::take(&mut self.selected)
            .into_iter()
            .filter_map(|p| {
                let exact = shown.iter().find(|r| r.path == p);
                exact
                    .or_else(|| shown.iter().find(|r| r.stands_for(&p)))
                    .map(|r| r.path.clone())
            })
            .collect();
        if self.selected.is_empty() {
            self.sel_place = None;
        }
    }

    fn connection_row(&self, id: crate::ssh_conn::model::ConnId) -> Option<usize> {
        (self.rows.iter()).position(|r| r.ssh == Some(SshRowKind::Connection(id)))
    }

    /// The row of the connection that holds `place`, while that place's tree is not listed.
    fn row_of_down_place(&self, place: PlaceId) -> Option<usize> {
        let conns = &self.ssh.as_ref()?.conns;
        let c = conns.iter().find(|c| c.place == Some(place))?;
        let live = self.section(place)?.live;
        if live && super::explorer_ssh::lists_tree(&c.state) {
            return None;
        }
        self.connection_row(c.id)
    }

    /// With a folder open, moves a cursor that sits on a section row (header or add row) to
    /// the first folder row, the root of the open folder.
    fn leave_section_row(&mut self) {
        if self.roots.is_empty() || self.rows.get(self.cursor).is_none_or(|r| r.ssh.is_none()) {
            return;
        }
        if let Some(i) = self.rows.iter().position(|r| r.ssh.is_none()) {
            self.cursor = i;
        }
    }

    /// The WORKSPACES section's rows, drawn with the SSH section (a window that has one): its
    /// header, then the add row while there is no folder, else each workspace root with its
    /// tree. Without the sections, the roots and their trees alone.
    fn push_workspace_rows(&self, rows: &mut Vec<Row>) {
        if self.ssh.is_some() {
            let own = self.place;
            rows.push(ssh_row(
                "ws-header".into(),
                0,
                own,
                String::new(),
                SshRowKind::WorkspacesHeader,
            ));
            if self.roots.is_empty() {
                rows.push(ssh_row(
                    "ws-add".into(),
                    1,
                    own,
                    String::new(),
                    SshRowKind::WorkspacesAdd,
                ));
            }
        }
        rows.extend(self.own_rows());
    }

    /// The SSH section's rows: its header, then the add row, the store error or each saved
    /// connection with its status line and, when connected, its tree (the first folder of the
    /// section's tree is the connection's row itself). Trees of places no connection owns
    /// are listed as plain folders.
    fn push_ssh_rows(&self, rows: &mut Vec<Row>) {
        let own = self.place;
        let mut owned: HashSet<PlaceId> = HashSet::new();
        if let Some(view) = &self.ssh {
            rows.push(ssh_row(
                "header".into(),
                0,
                own,
                String::new(),
                SshRowKind::Header,
            ));
            if view.store_refused.is_some() {
                rows.push(ssh_row(
                    "store".into(),
                    1,
                    own,
                    String::new(),
                    SshRowKind::StoreError,
                ));
            } else if view.conns.is_empty() {
                rows.push(ssh_row(
                    "add".into(),
                    1,
                    own,
                    String::new(),
                    SshRowKind::AddRow,
                ));
            }
            for c in &view.conns {
                let kind = SshRowKind::Connection(c.id);
                let status = super::explorer_ssh::has_status(&c.state).then(|| {
                    ssh_row(
                        format!("{}-status", c.id),
                        1,
                        own,
                        c.name.clone(),
                        SshRowKind::Status(c.id),
                    )
                });
                // A place of the connection is never a section of its own, whatever its state; its
                // tree shows only while its link is up and the state lists it.
                let section = c.place.and_then(|p| self.section(p));
                if let Some(s) = section {
                    owned.insert(s.place);
                }
                let tree = section.filter(|s| s.live && super::explorer_ssh::lists_tree(&c.state));
                if let Some(s) = tree {
                    let mut srows = s.tree.own_rows().into_iter();
                    let first = srows.next();
                    match first {
                        Some(mut r) => {
                            r.label = Some(c.name.clone());
                            r.missing = false;
                            r.ssh = Some(kind);
                            rows.push(r);
                        }
                        None => {
                            rows.push(ssh_row(c.id.to_string(), 0, own, c.name.clone(), kind));
                        }
                    }
                    rows.extend(status);
                    rows.extend(srows);
                } else {
                    rows.push(ssh_row(c.id.to_string(), 0, own, c.name.clone(), kind));
                    rows.extend(status);
                }
            }
        }
        for s in &self.sections {
            if owned.contains(&s.place) {
                continue;
            }
            if s.live {
                rows.extend(s.tree.own_rows());
            } else {
                rows.extend(s.tree.own_rows().into_iter().filter(|r| r.depth == 0));
            }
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
                ssh: None,
                compact: None,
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
                    ssh: None,
                    compact: None,
                });
            } else if let Some(reason) = self.list_errors.get(dir) {
                let mut r = Row {
                    path: dir.join("\u{0}error"),
                    ..ssh_row(
                        String::new(),
                        depth,
                        self.place,
                        reason.clone(),
                        SshRowKind::FolderError,
                    )
                };
                r.place = self.place;
                rows.push(r);
            }
            return;
        };
        let remote = self.is_remote();
        for n in nodes {
            let link = remote && matches!(n.kind, NodeKind::Symlink(_));
            let mut row = Row {
                path: n.path.clone(),
                kind: n.kind,
                ignored: n.ignored,
                depth,
                label: None,
                missing: false,
                reading: false,
                link,
                place: self.place,
                header: false,
                ssh: None,
                compact: None,
            };
            if n.kind.is_expandable() && !link {
                self.compact_chain(&mut row);
            }
            let open = row.expandable() && self.expanded.contains(&row.path);
            let dir = row.path.clone();
            rows.push(row);
            if open {
                self.push_children(&dir, depth + 1, rows);
            }
        }
    }

    /// With compact folders, makes the folder row `row` stand for the chain of open folders
    /// below it that each hold only the next folder: its path becomes the chain's last folder.
    /// Linked folders are left out, so links that lead back to each other never repeat.
    fn compact_chain(&self, row: &mut Row) {
        if !self.compact {
            return;
        }
        for _ in 0..MAX_CHAIN {
            if !self.expanded.contains(&row.path) {
                return;
            }
            let Some([only]) = self.children.get(&row.path).map(Vec::as_slice) else {
                return;
            };
            if only.kind != NodeKind::Dir {
                return;
            }
            row.compact.get_or_insert_with(|| row.path.clone());
            row.path = only.path.clone();
            row.kind = only.kind;
            row.ignored = only.ignored;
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

/// What the by-name check of the root `dir` answered: `gone` is missing, else an empty folder.
fn root_answer(dir: &Path, gone: bool) -> io::Result<Vec<Node>> {
    if gone {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is gone on the server", dir.display()),
        ));
    }
    Ok(Vec::new())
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
                // place: own-place (a listed path back into `place`'s own section tree)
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
fn section_tree(place: PlaceId, hidden: bool, ignored: bool, compact: bool) -> Explorer {
    let mut tree = Explorer::new(Path::new(""), hidden, ignored);
    tree.compact = compact;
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

/// The folders of `ws` with their names when it is `place`'s workspace (an SSH section's),
/// none for another place.
fn named_roots(ws: &crate::workspace::Workspace, place: PlaceId) -> Vec<(PathBuf, String)> {
    ws.roots()
        .iter()
        // place: own-place (the section lists them through the place's own file system)
        .filter_map(|r| Some((r.on(place)?.to_path_buf(), r.name.clone())))
        .collect()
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
        .map(|s| {
            // A link that is not up shows its section disconnected; Enter on the header
            // retries it.
            let up = s
                .live()
                .filter(|l| crate::remote::lifecycle::link_up(&l.remote.state()));
            (s, up)
        })
        .map(|(s, up)| PlaceView {
            place: s.id(),
            title: section_title(&s.target),
            fs: up.map(|l| l.fs.clone()),
            remote: up.map(|l| l.remote.clone()),
            roots: named_roots(&s.ws, s.id()),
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
                    tree: section_tree(v.place, hidden, ignored, ex.compact),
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
            s.tree.list_errors.clear();
            s.tree.pending.clear();
            s.tree.announced.clear();
            s.tree.owed.clear();
            s.tree.root_checks.clear();
            s.tree.root_answers.clear();
            s.tree.late_answers.clear();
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
        s.tree.owed.retain(|p| !under_missing(p));
        s.tree.root_checks.retain(|p, _| !under_missing(p));
        s.tree.root_answers.retain(|p, _| !under_missing(p));
        s.tree.late_answers.retain(|p, _| !under_missing(p));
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

/// A connect gave SSH place `place` its connection: its section is brought into view. The
/// explorer shows (a window without a folder has it hidden), the cursor goes to the section's
/// header and the view scrolls so the header and as many of its rows as fit are shown, below
/// however many rows the window's own tree has. The keys stay where they are (the place's
/// `SSH:` tab has them).
pub(crate) fn reveal_section(app: &mut App, place: PlaceId) {
    app.explorer.visible = true;
    ensure_loaded(app);
    let ex = &mut app.explorer;
    let Some(header) = ex
        .rows
        .iter()
        .position(|r| r.place == place && matches!(r.ssh, Some(SshRowKind::Connection(_))))
    else {
        return;
    };
    ex.cursor = header;
    ex.anchor = None;
    // The height of the last frame; before any frame the header goes to the top.
    let height = usize::from(ex.area.height);
    ex.top = match height {
        0 => header,
        h => header.min(ex.rows.len().saturating_sub(h)),
    };
    ex.follow_cursor = true;
    app.dirty = true;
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
    app.explorer.leave_section_row();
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
        .filter_map(|r| Some((r.local_path()?.to_path_buf(), r.name.clone())))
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
    // The changes list shares the side column: the explorer replaces it there.
    app.explorer.visible = !app.explorer.visible || app.changes.shown;
    app.changes.shown = false;
    app.explorer.menu = None;
    if app.focus == Focus::Changes {
        app.focus = Focus::Editor;
    }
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
    if app.explorer.visible && !app.changes.shown {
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
    take_side_column(app);
    app.focus = Focus::Explorer;
}

/// Shows the explorer in the side column, in place of the CHANGES list (D-UX4-16). Keys that
/// were in the list, or that the open palette gives back to it on close, go to the explorer:
/// a list that is not drawn never has the keys.
fn take_side_column(app: &mut App) {
    app.explorer.visible = true;
    app.changes.shown = false;
    if app.focus == Focus::Changes {
        app.focus = Focus::Explorer;
    }
    if let Some(p) = app
        .palette
        .as_mut()
        .filter(|p| p.prev_focus == Focus::Changes)
    {
        p.prev_focus = Focus::Explorer;
    }
    ensure_loaded(app);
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
    // The SSH rows take no selection: the cursor moves and the selection is dropped.
    let extend = extend
        && ex.rows[to].ssh.is_none()
        && ex.rows.get(ex.cursor).is_none_or(|r| r.ssh.is_none());
    if extend {
        let anchor = *ex.anchor.get_or_insert(ex.cursor);
        let (a, b) = (anchor.min(to), anchor.max(to));
        // A selection stays on one place: the rows of the place the cursor lands on.
        let place = ex.rows[to].place;
        ex.selected = ex.rows[a..=b]
            .iter()
            .filter(|r| r.place == place && !r.header && r.ssh.is_none())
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
    if row.header || row.ssh.is_some() {
        // The SSH rows have their own Enter and click ([`ssh_enter`], [`ssh_click`]).
        return;
    }
    if row.link {
        // What a server link leads to is the helper's call (SEC-R12): it is never followed
        // from the tree.
        app.info(app.tf(
            "rexplorer.link_not_opened",
            &[("path", &shown_in(app, row.place, &row.path))],
        ));
        return;
    }
    if row.place != app.explorer.place {
        // A section's folder opens and closes in its own tree; its file opens through its
        // own place (never this disk's file of the same path).
        if row.expandable() {
            toggle_row(app, &row);
            return;
        }
        if !usable(app, row.place, false) {
            return;
        }
        match row.kind {
            NodeKind::File | NodeKind::Symlink(vr_fs::SymlinkTarget::File) => {
                let opened = crate::place_jobs::open_at_then(
                    app,
                    row.place,
                    row.path.clone(),
                    false,
                    move |app, open| {
                        if open && to_editor {
                            app.focus = Focus::Editor;
                        }
                    },
                );
                if let Some(Err(e)) = opened {
                    app.error(e);
                }
            }
            _ => app.warn(app.tf(
                "explorer.broken_link",
                &[("path", &shown_in(app, row.place, &row.path))],
            )),
        }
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
    expand_in(app, row.place, &row.path);
}

/// Opens `dir` in `place`'s tree (the window's own, or a live section's), reporting a
/// folder that cannot be read; a disconnected section reads nothing.
fn expand_in(app: &mut App, place: PlaceId, dir: &Path) {
    if place == app.explorer.place {
        expand_dir(app, dir);
        return;
    }
    let Some(s) = app.explorer.section_mut(place).filter(|s| s.live) else {
        return;
    };
    let listed = s.tree.expand(dir);
    app.explorer.rebuild();
    if let Err(e) = listed {
        // A server path: shown as listed, made visible (never made relative to a local root).
        let path = crate::ui::safe_text::sanitize(&dir.display().to_string());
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

impl Explorer {
    /// Sets the SSH section's content (`None`: no section); rows follow.
    pub fn set_ssh(&mut self, view: Option<SshView>) {
        if self.ssh != view {
            self.ssh = view;
            self.rebuild();
        }
    }

    /// What the SSH rows asked for since the last call.
    pub fn take_ssh_requests(&mut self) -> Vec<SshRequest> {
        std::mem::take(&mut self.ssh_requests)
    }

    /// The row index drawn at screen line `y`; `None` above the panel.
    pub fn row_at(&self, y: u16) -> Option<usize> {
        let line = usize::from(y.checked_sub(self.area.y)?);
        Some(self.drawn_top + line)
    }

    /// The saved connection `id` as the section shows it.
    pub fn conn(
        &self,
        id: crate::ssh_conn::model::ConnId,
    ) -> Option<&super::explorer_ssh::SshConn> {
        self.ssh.as_ref()?.conns.iter().find(|c| c.id == id)
    }
}

/// Add Connection: a request for the add form; a refused store never takes it.
fn ssh_add(app: &mut App) {
    if app
        .explorer
        .ssh
        .as_ref()
        .is_some_and(|v| v.store_refused.is_some())
    {
        app.warn(app.t("ssh_conn.row_store_refused_add"));
    } else {
        app.explorer.ssh_requests.push(SshRequest::Add);
    }
    app.dirty = true;
}

fn ssh_do(
    app: &mut App,
    action: crate::ssh_conn::model::SshAction,
    id: crate::ssh_conn::model::ConnId,
) {
    app.explorer.ssh_requests.push(SshRequest::Do(action, id));
    app.dirty = true;
}

fn store_details(app: &mut App) {
    if let Some(why) = app.explorer.ssh.as_ref().and_then(|v| v.store_refused) {
        app.explorer
            .ssh_requests
            .push(SshRequest::StoreDetails(why));
        app.dirty = true;
    }
}

/// Reads the folder under a folder error row again.
fn reread_folder(app: &mut App, row: &Row) {
    if let Some(dir) = row.path.parent() {
        expand_in(app, row.place, dir);
    }
}

/// The screen cell of the cursor row (where a menu opened with Enter hangs).
fn cursor_cell(app: &App) -> (u16, u16) {
    let ex = &app.explorer;
    let line = ex.cursor.saturating_sub(ex.drawn_top);
    (ex.area.x + 2, ex.area.y + line as u16)
}

/// Enter on a section row (USER-13: code picks the action from the state).
fn ssh_enter(app: &mut App, row: &Row, kind: &SshRowKind) {
    match kind {
        SshRowKind::WorkspacesHeader | SshRowKind::WorkspacesAdd => app.add_workspace_action(),
        SshRowKind::Header | SshRowKind::AddRow => ssh_add(app),
        SshRowKind::StoreError => store_details(app),
        SshRowKind::Connection(id) => {
            let (col, line) = cursor_cell(app);
            super::explorer_menu::open_ssh(app, *id, true, col, line);
        }
        SshRowKind::Status(id) => {
            if let Some(c) = app.explorer.conn(*id) {
                let action = super::explorer_ssh::plan(&c.state).enter;
                ssh_do(app, action, *id);
            }
        }
        SshRowKind::FolderError => reread_folder(app, row),
    }
}

/// A left click at `column` on a section row.
fn ssh_click(app: &mut App, row: &Row, kind: &SshRowKind, column: u16) {
    use super::explorer_ssh as es;
    let area = app.explorer.area;
    let off = usize::from(column.saturating_sub(area.x));
    let room = usize::from(area.width.saturating_sub(1));
    let lang = app.lang();
    match kind {
        SshRowKind::WorkspacesHeader | SshRowKind::WorkspacesAdd => app.add_workspace_action(),
        SshRowKind::Header | SshRowKind::AddRow => ssh_add(app),
        SshRowKind::StoreError => store_details(app),
        SshRowKind::FolderError => reread_folder(app, row),
        SshRowKind::Connection(id) => {
            let Some(c) = app.explorer.conn(*id) else {
                return;
            };
            if !row.header && es::lists_tree(&c.state) {
                toggle_row(app, row);
            } else if let Some(a) = es::plan(&c.state).click {
                ssh_do(app, a, *id);
            }
        }
        SshRowKind::Status(id) => {
            let Some(c) = app.explorer.conn(*id) else {
                return;
            };
            let plan = es::plan(&c.state);
            let forms = es::status_forms(lang, &c.state);
            let word = es::pick_status(&forms, 2, room).and_then(|(_, words)| {
                words
                    .into_iter()
                    .find(|(a, b, _)| off >= *a && off < *b)
                    .map(|(_, _, act)| act)
            });
            if let Some(a) = word.or(plan.click) {
                ssh_do(app, a, *id);
            }
        }
    }
}

/// A left click at the screen row would select an Explorer row, whatever else it does.
pub(crate) fn click_target(app: &App, row: u16) -> bool {
    app.explorer
        .row_at(row)
        .is_some_and(|i| i < app.explorer.rows.len())
}

/// An action on the window's own folders only (Remove Folder from Workspace) on a row
/// of another place's section: refused with one notice naming that place, before anything is
/// read or written.
pub(crate) fn refuse_other_place(app: &mut App, place: PlaceId) {
    let name = place_name(app, place);
    app.warn(app.tf("explorer.other_place", &[("place", &name)]));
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
            if row.expandable() && app.explorer.is_expanded(&row) {
                collapse_row(app, &row);
            } else if let Some(parent) = row.first_path().parent().filter(|_| !row.header)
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
        KeyCode::Enter => {
            if let Some(row) = app.explorer.current().cloned()
                && let Some(kind) = row.ssh.clone()
            {
                ssh_enter(app, &row, &kind);
            } else {
                activate(app, true);
            }
        }
        KeyCode::Esc => app.focus = Focus::Editor,
        // Tab moves the focus on to the next explorer control.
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
            let Some(i) = app.explorer.row_at(ev.row) else {
                return;
            };
            let in_selection = app
                .explorer
                .rows
                .get(i)
                .is_some_and(|r| app.explorer.is_selected(r));
            if app.explorer.rows.get(i).is_some_and(|r| r.ssh.is_some()) {
                // The SSH rows have their own menu (none on a store or folder error row).
                move_cursor(app, i as isize, false);
                super::explorer_menu::open(app, ev.column, ev.row);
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
            let Some(i) = app
                .explorer
                .row_at(ev.row)
                .filter(|&i| i < app.explorer.rows.len())
            else {
                return;
            };
            app.explorer.follow_cursor = true;
            if let Some(row) = app
                .explorer
                .rows
                .get(i)
                .filter(|r| r.ssh.is_some())
                .cloned()
            {
                move_cursor(app, i as isize, false);
                let plain = !ev
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::SHIFT);
                if plain && let Some(kind) = row.ssh.clone() {
                    ssh_click(app, &row, &kind, ev.column);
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
                activate(app, false);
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
            ex.touched.insert(parent.to_path_buf());
        }
        if ex.expanded.contains(p) {
            ex.dirty.insert(p.to_path_buf());
            ex.touched.insert(p.to_path_buf());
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
            ex.owed.remove(p);
            if ex.expanded.contains(p) {
                ex.announced.insert(p.clone());
                ex.dirty.insert(p.clone());
            }
        }
        // The late answer of a root listing that a check's re-read outlasted: re-read once
        // more with the same answer, as an announced listing.
        FsEvent::Modified(p) if ex.late_answers.contains_key(p) => {
            ex.owed.remove(p);
            if let Some(gone) = ex.late_answers.remove(p)
                && ex.expanded.contains(p)
            {
                #[cfg(test)]
                LATE_ANSWERS.with(|c| c.set(c.get() + 1));
                ex.root_answers
                    .insert(p.clone(), RootAnswer { gone, last: true });
                ex.announced.insert(p.clone());
                ex.dirty.insert(p.clone());
            }
        }
        // The announcement of a listing nobody waits for any more: nothing to read.
        FsEvent::Modified(p) if ex.owed.contains(p) => {
            ex.owed.remove(p);
        }
        // An open folder reported changed itself (replaced by a rename over it, or made
        // again): re-read, and a late listing of it is not final.
        FsEvent::Modified(p) if ex.expanded.contains(p) => {
            ex.dirty.insert(p.clone());
            ex.touched.insert(p.clone());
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
            ex.touched.extend(under.iter().cloned());
            ex.dirty.extend(under);
        }
        FsEvent::Error(_) => {}
    }
}

/// A by-name root check is on its way in the window's tree or a live section: [`flush`] has
/// its answer to take even when no watcher event comes.
pub(crate) fn checks_root(app: &App) -> bool {
    app.explorer.checks_root()
        || app
            .explorer
            .sections
            .iter()
            .any(|s| s.live && s.tree.checks_root())
}

/// Re-reads the folders noted by [`on_fs_event`], keeping expansion, cursor and selection.
pub fn flush(app: &mut App) {
    attach(app);
    let ex = &mut app.explorer;
    ex.take_root_answers();
    for s in &mut ex.sections {
        if s.live {
            s.tree.take_root_answers();
        }
    }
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
            s.tree.touched.clear();
        }
    }
    ex.rebuild();
    app.dirty = true;
}

impl Explorer {
    /// Re-reads this tree's noted folders, parents first; the changes noted for them are
    /// then read (or the folders wait, pending, for a fresher listing).
    fn flush_dirty(&mut self) {
        let mut dirs: Vec<PathBuf> = self.dirty.drain().collect();
        dirs.sort_by_key(|p| p.components().count());
        for d in dirs {
            self.reload(&d);
        }
        self.touched.clear();
    }
}

#[cfg(test)]
thread_local! {
    static RELOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LATE_ANSWERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Folder re-reads done by this thread so far (tests count them).
#[cfg(test)]
pub fn reload_count() -> usize {
    RELOADS.with(std::cell::Cell::get)
}

/// Announcements of a root listing that outlasted its check's re-read, each taken by
/// [`note_event`] to re-read the root once more, on this thread so far (tests count them).
#[cfg(test)]
pub fn late_answer_count() -> usize {
    LATE_ANSWERS.with(std::cell::Cell::get)
}

/// A save of ours wrote `path`. The watcher drops events of our own writes (folder watches
/// included), so a file a save created (Save As to a new name, a save recreating a file
/// deleted on disk) would never get its row: the shown folder holding it is re-read when
/// its listing lacks the file. Content saves of listed files cost nothing.
pub fn note_written(app: &mut App, path: &Path) {
    let place = app.explorer.place;
    note_written_at(app, place, path);
}

/// [`note_written`] for a save of `place`: its own tree (the window's, or that place's
/// section) is the one re-read; a file of another place on the same path is another file.
pub fn note_written_at(app: &mut App, place: PlaceId, path: &Path) {
    attach(app);
    let Some(ex) = tree_of_mut(app, place) else {
        return;
    };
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
        // A section's rows are part of the window's list: that list is rebuilt.
        app.explorer.rebuild();
        app.dirty = true;
    }
}

// ---- file operations ------------------------------------------------------------------------
//
// Every path an operation acts on goes through `ensure_within(root, ..)` and the operation
// uses the path it returns. Typed names pass `validate_name` (one component: no '/', no
// `..`). The root itself is never renamed, moved or trashed. Writes happen only through
// `vr_fs::ops`, which never replace an existing path.

/// The tree listing `place`'s folders: the window's own, or that place's section's.
fn tree_of(app: &App, place: PlaceId) -> Option<&Explorer> {
    if place == app.explorer.place {
        return Some(&app.explorer);
    }
    app.explorer.section(place).map(|s| &s.tree)
}

fn tree_of_mut(app: &mut App, place: PlaceId) -> Option<&mut Explorer> {
    if place == app.explorer.place {
        return Some(&mut app.explorer);
    }
    app.explorer.section_mut(place).map(|s| &mut s.tree)
}

/// The place of `p` for a caller that names a path only (`/rename`, the path-only entry
/// points): the tree whose roots hold it, the window's own first. The explorer's own
/// commands never ask this: their place is the row they started from, fixed in the dialog.
#[cfg(test)]
pub(crate) fn place_of_path(app: &App, p: &Path) -> PlaceId {
    if app.explorer.root_of(p).is_some() {
        return app.explorer.place;
    }
    app.explorer
        .sections
        .iter()
        .find(|s| s.tree.root_of(p).is_some())
        .map_or(app.explorer.place, |s| s.place)
}

/// The workspace root of `place` that `p` is in (W-2: each operation is confined to its own
/// root, D109); that place's first root for a path in none (then `ensure_within` refuses it).
fn root_for(app: &App, place: PlaceId, p: &Path) -> PathBuf {
    let Some(tree) = tree_of(app, place) else {
        return PathBuf::new();
    };
    tree.root_of(p)
        .map_or_else(|| tree.root().to_path_buf(), |r| r.path.clone())
}

/// `p` confined to its workspace root of `place`, as the path to act on.
fn within(app: &App, place: PlaceId, p: &Path) -> Result<PathBuf, String> {
    // No folder: nothing to confine to, so nothing is touched (the tree root is empty).
    if tree_of(app, place).is_none_or(|t| t.roots.is_empty()) {
        return Err(app.t("app.no_folder").to_string());
    }
    vr_fs::ensure_within(&root_for(app, place, p), p).map_err(|e| describe(app, &e))
}

/// The section title naming `place` in a notice (`SSH: <target>`).
fn place_name(app: &App, place: PlaceId) -> String {
    app.explorer
        .section(place)
        .map_or_else(|| section_title(""), |s| s.title.clone())
}

/// The file system an operation of `place` runs on, taking plain paths of that place: LOCAL's
/// disk ([`App::local_fs`]) or the SSH place's own `PlaceFs` (the paths go out as its `At`s,
/// so nothing of it can reach this disk).
#[derive(Clone)]
enum OpFs {
    Local(Arc<dyn WorkspaceFs>),
    Place(PlaceFs),
}

impl OpFs {
    fn at(fs: &PlaceFs, p: &Path) -> At {
        At::new(fs.place(), p)
    }

    /// `at` back as a path of this place (a path of another place names nothing here).
    fn back(fs: &PlaceFs, at: &At, asked: &Path) -> Result<PathBuf, vr_fs::FsOpError> {
        // place: own-place (an operation's answer back as a plain path of the same `fs`)
        at.on(fs.place())
            .map(Path::to_path_buf)
            .ok_or_else(|| vr_fs::FsOpError::Io {
                path: asked.to_path_buf(),
                source: io::Error::new(io::ErrorKind::Unsupported, "path of another place"),
            })
    }

    fn is_dir(&self, p: &Path) -> bool {
        match self {
            OpFs::Local(f) => f.is_dir(p),
            OpFs::Place(f) => f.is_dir(&Self::at(f, p)),
        }
    }

    fn create_file(&self, p: &Path) -> Result<(), vr_fs::FsOpError> {
        match self {
            OpFs::Local(f) => f.create_file(p),
            OpFs::Place(f) => f.create_file(&Self::at(f, p)),
        }
    }

    fn create_dir(&self, p: &Path) -> Result<(), vr_fs::FsOpError> {
        match self {
            OpFs::Local(f) => f.create_dir(p),
            OpFs::Place(f) => f.create_dir(&Self::at(f, p)),
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), vr_fs::FsOpError> {
        match self {
            OpFs::Local(f) => f.rename(from, to),
            OpFs::Place(f) => f.rename(&Self::at(f, from), &Self::at(f, to)),
        }
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), vr_fs::FsOpError> {
        match self {
            OpFs::Local(f) => f.copy(from, to),
            OpFs::Place(f) => f.copy(&Self::at(f, from), &Self::at(f, to)),
        }
    }

    fn move_to(&self, from: &Path, dest: &Path) -> Result<PathBuf, vr_fs::FsOpError> {
        match self {
            OpFs::Local(f) => f.move_to(from, dest),
            OpFs::Place(f) => {
                let to = f.move_to(&Self::at(f, from), &Self::at(f, dest))?;
                Self::back(f, &to, from)
            }
        }
    }

    fn delete(&self, paths: &[PathBuf]) -> vr_fs::BatchResult {
        match self {
            OpFs::Local(f) => f.delete(paths),
            OpFs::Place(f) => {
                let ats: Vec<At> = paths.iter().map(|p| Self::at(f, p)).collect();
                f.delete(&ats)
                    .into_iter()
                    .zip(paths)
                    .map(|((at, r), asked)| match Self::back(f, &at, asked) {
                        Ok(p) => (p, r),
                        Err(e) => (asked.clone(), Err(e)),
                    })
                    .collect()
            }
        }
    }
}

/// The file system of `place` for an operation; a place that is disconnected (or gone) has
/// none: `Err` with the notice naming it, and nothing is read or written.
fn op_fs(app: &App, place: PlaceId) -> Result<OpFs, String> {
    if place.is_local() {
        return Ok(OpFs::Local(app.local_fs()));
    }
    app.places.fs(place).map(OpFs::Place).ok_or_else(|| {
        app.tf(
            "ssh_conn.not_connected_row",
            &[("name", &place_name(app, place))],
        )
    })
}

/// Whether the rows of `place` take a file command now: the window's own always; a section's
/// while its place is live, never on its header (no folder). Otherwise one notice names the
/// place and nothing is read or written.
fn usable(app: &mut App, place: PlaceId, header: bool) -> bool {
    if header {
        // A row of the SSH section names no file: one notice, nothing is read or written.
        let msg = match app.explorer.current().map(|r| (&r.ssh, r.label.clone())) {
            Some((Some(SshRowKind::Connection(_) | SshRowKind::Status(_)), Some(name))) => {
                let name = crate::ui::safe_text::sanitize(&name);
                app.tf("ssh_conn.not_connected_row", &[("name", &name)])
            }
            _ => app.t("ssh_conn.on_section_row").to_string(),
        };
        app.warn(msg);
        return false;
    }
    if place == app.explorer.place {
        return true;
    }
    let live =
        app.explorer.section(place).is_some_and(|s| s.live) && app.places.fs(place).is_some();
    let name = place_name(app, place);
    if !live {
        app.warn(app.tf("ssh_conn.not_connected_row", &[("name", &name)]));
        return false;
    }
    true
}

/// [`usable`] for the cursor row.
fn cursor_usable(app: &mut App) -> Option<PlaceId> {
    let (place, header) = app
        .explorer
        .current()
        .map_or((app.explorer.place, false), |r| (r.place, r.header));
    usable(app, place, header).then_some(place)
}

/// [`usable`] for what a multi-item command acts on (the selection, else the cursor row).
fn targets_usable(app: &mut App) -> Option<PlaceId> {
    let place = targets_place(app);
    let header =
        app.explorer.selected.is_empty() && app.explorer.current().is_some_and(|r| r.header);
    usable(app, place, header).then_some(place)
}

/// Explorer moves never cross workspace roots (spec W); a copy does.
fn cross_root(app: &App, from: &Path) -> String {
    app.tf("explorer.cross_root", &[("path", &shown(app, from))])
}

/// `dest` (lexically in `root`) resolves into another workspace root, e.g. through a
/// folder link `api/link -> ../web/sub`. A path that cannot be resolved, or that leads
/// outside every root, is left to the existing checks (D109).
fn really_in_another_root(app: &App, place: PlaceId, dest: &Path, root: &Path) -> bool {
    // A server path is resolved by the helper inside its own root (SEC-R12); nothing local.
    if !place.is_local() {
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
            .map_or_else(|| root_for(app, r.place, &r.path), Path::to_path_buf),
        None => app.explorer.root().to_path_buf(),
    }
}

/// `p` relative to `place`'s own folders, made visible (a server's names, SEC-R10).
pub(crate) fn shown_in(app: &App, place: PlaceId, p: &Path) -> String {
    if place.is_local() {
        return shown(app, p);
    }
    let text = crate::place_jobs::workspace_of(app, place)
        .map_or_else(|| p.display().to_string(), |ws| ws.display_path(p));
    crate::ui::safe_text::sanitize(&text)
}

/// "in src/Controller" / "in the project folder", for prompt labels.
fn in_dir_label(app: &App, place: PlaceId, dir: &Path) -> String {
    let rel = shown_in(app, place, dir);
    if rel.is_empty() {
        app.t("explorer.in_project").to_string()
    } else {
        app.tf("explorer.in_dir", &[("dir", &rel)])
    }
}

/// Puts the cursor on `place`'s `path` when it is shown (selection = that row).
fn select_path(app: &mut App, place: PlaceId, path: &Path) {
    if let Some(i) = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == place && !r.header && r.path == path)
        .or_else(|| {
            // A folder inside a compact chain is shown by the chain's row.
            app.explorer
                .rows
                .iter()
                .position(|r| r.place == place && !r.header && r.stands_for(path))
        })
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
    // The active file's folder, on that file's own place (a server file of a path LOCAL also
    // has is never taken for LOCAL's).
    let file_dir = app.active_doc().and_then(|d| d.path.clone()).and_then(|p| {
        let place = super::file::doc_place(app, app.active);
        crate::place_jobs::workspace_of(app, place)?.root_of(&p)?;
        Some((place, p.parent()?.to_path_buf()))
    });
    let (place, dir) = match file_dir {
        Some(pd) if app.focus != Focus::Explorer => pd,
        _ => {
            ensure_loaded(app);
            if app.explorer.current().is_some() {
                let Some(place) = cursor_usable(app) else {
                    return Ok(());
                };
                (place, target_dir(app))
            } else {
                let place = app.active_place();
                let root = if place.is_local() {
                    app.active_root().and_then(|r| r.local_path())
                } else {
                    crate::place_jobs::workspace_of(app, place)
                        .and_then(|ws| ws.roots().first())
                        // place: own-place (the new file goes on that same place)
                        .and_then(|r| r.on(place))
                };
                let root = root.map(Path::to_path_buf);
                (
                    place,
                    root.unwrap_or_else(|| app.explorer.root().to_path_buf()),
                )
            }
        }
    };
    if app.needs_folder_at(place, app.t("explorer.what_new_file")) {
        return Ok(());
    }
    if !usable(app, place, false) {
        return Ok(());
    }
    ensure_loaded(app);
    prompt_new_in(app, place, dir, false);
    Ok(())
}

fn new_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    prompt_new(app, true);
    Ok(())
}

/// ctrl+n in the explorer: File / Folder (File first), then the name prompt, on the cursor
/// row's place.
fn new_entry(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    let Some(place) = cursor_usable(app) else {
        return Ok(());
    };
    if app.needs_folder_at(place, app.t("explorer.what_new")) {
        return Ok(());
    }
    let dir = target_dir(app);
    let message = app.tf(
        "explorer.create_what",
        &[("place", &in_dir_label(app, place, &dir))],
    );
    app.open_dialog(
        DialogWidget::Confirm(ConfirmDialog::new(
            app.t("explorer.new_title"),
            message,
            &[
                app.t("explorer.button_file"),
                app.t("explorer.button_folder"),
            ],
        )),
        DialogAction::NewKind { place, dir },
    );
    Ok(())
}

fn prompt_new(app: &mut App, folder: bool) {
    ensure_loaded(app);
    let Some(place) = cursor_usable(app) else {
        return;
    };
    if app.needs_folder_at(
        place,
        if folder {
            app.t("explorer.what_new_folder")
        } else {
            app.t("explorer.what_new_file")
        },
    ) {
        return;
    }
    let dir = target_dir(app);
    prompt_new_in(app, place, dir, folder);
}

/// The name prompt for a new file or folder in `dir` of `place`.
pub fn prompt_new_in(app: &mut App, place: PlaceId, dir: PathBuf, folder: bool) {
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
        &[("what", &what), ("place", &in_dir_label(app, place, &dir))],
    );
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(title, label, "")),
        DialogAction::NewEntry { place, dir, folder },
    );
}

/// [`answer_new_at`] on the place whose folders hold `dir` (tests naming a path only).
#[cfg(test)]
pub fn answer_new(app: &mut App, widget: DialogWidget, dir: PathBuf, folder: bool, text: &str) {
    attach(app);
    let place = place_of_path(app, &dir);
    answer_new_at(app, place, widget, dir, folder, text);
}

/// Creates the typed file (then opens it) or folder in `dir` of `place`.
pub fn answer_new_at(
    app: &mut App,
    place: PlaceId,
    widget: DialogWidget,
    dir: PathBuf,
    folder: bool,
    text: &str,
) {
    let action = DialogAction::NewEntry {
        place,
        dir: dir.clone(),
        folder,
    };
    // The place first: a closed section or a dropped connection is named, not "no folder".
    let fs = match op_fs(app, place) {
        Ok(fs) => fs,
        Err(e) => return reopen_with_error(app, widget, action, e),
    };
    let path = match vr_fs::validate_name(text)
        .map_err(|e| describe(app, &e))
        .and_then(|()| within(app, place, &dir.join(text)))
    {
        Ok(p) => p,
        Err(e) => return reopen_with_error(app, widget, action, e),
    };
    // On a place job (D93).
    let p = path.clone();
    let what = op_job(app, place);
    let from = app.keys_at();
    crate::place_jobs::run_paths(
        app,
        place,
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
            Ok(()) => created(app, place, &dir, &path, folder, from),
        },
    );
}

/// The name of a place job of the explorer on `place`.
fn op_job(app: &App, place: PlaceId) -> String {
    app.tf(
        "rfile.job_op",
        &[(
            "host",
            &host(app, place).unwrap_or_else(|| "localhost".into()),
        )],
    )
}

/// After a new entry was made on `place`: shown and selected; a new file opens (through its
/// place). A new folder brings the explorer back in the side column (D-UX4-16) and gives it
/// the keys only while they are still where they were at `from`, when the name was answered;
/// keys in the list it replaces move to it with the column ([`take_side_column`]).
fn created(app: &mut App, place: PlaceId, dir: &Path, path: &Path, folder: bool, from: KeysAt) {
    let (dir, path) = (dir.to_path_buf(), path.to_path_buf());
    let unmoved = app.keys_unmoved(from);
    if folder {
        take_side_column(app);
    }
    expand_in(app, place, &dir);
    select_path(app, place, &path);
    if folder {
        // The new folder keeps the cursor: the active file counts as revealed, so a panel shown
        // just now does not move the cursor back to it on the next loop turn.
        app.explorer.revealed = active_file(app).map(|(p, f)| At::new(p, f));
        app.explorer.reveal_wait = None;
        if unmoved {
            app.focus = Focus::Explorer;
        }
    } else {
        // A new SVG is empty: there is no picture to show yet.
        super::file::open_as_text(app, place, path, false);
    }
}

/// `path` confined to the project and strictly below its root: what rename, move and trash
/// act on. `ensure_within` is lexical, so a path inside a linked folder that leads outside
/// the project passes it; those are refused here (D109), the link itself is not (its folder
/// is inside).
fn below_root(app: &App, place: PlaceId, path: &Path) -> Result<PathBuf, String> {
    below_root_of(app, place, &root_for(app, place, path), path)
}

/// [`below_root`] for the workspace root `root` of `place` (`/rename` of a file in any root).
fn below_root_of(app: &App, place: PlaceId, root: &Path, path: &Path) -> Result<PathBuf, String> {
    // No folder: nothing may be renamed, moved or trashed, whatever root the caller names.
    if tree_of(app, place).is_none_or(|t| t.roots.is_empty()) {
        return Err(app.t("app.no_folder").to_string());
    }
    let within = |p: &Path| vr_fs::ensure_within(root, p).map_err(|e| describe(app, &e));
    let p = within(path)?;
    let root = within(Path::new(""))?;
    if p == root {
        return Err(app.t("explorer.root_refused").to_string());
    }
    // A server place: whether the path really lies inside the root is the helper's check
    // after resolution (SEC-R12); a local canonicalize would read this disk.
    if !place.is_local() {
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
    if !usable(app, row.place, row.header) {
        return Ok(());
    }
    if row.depth == 0 {
        app.warn(app.t("explorer.root_refused"));
        return Ok(());
    }
    let label = app.tf(
        "explorer.rename_label",
        &[("path", &shown_in(app, row.place, &row.path))],
    );
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("explorer.rename_title"),
            label,
            // Made visible: a server name may hold direction characters (SEC-R10); Enter on it
            // unchanged keeps the real name ([`answer_rename`]).
            &crate::ui::safe_text::sanitize(&row.name()),
        )),
        DialogAction::Rename(row.place, row.path),
    );
    Ok(())
}

/// Renames `place`'s `path` to the typed name in the same folder; open tabs follow.
pub fn answer_rename(
    app: &mut App,
    widget: DialogWidget,
    place: PlaceId,
    path: PathBuf,
    text: &str,
) {
    // The name as the prompt showed it, unchanged: nothing to do (the real name may differ).
    let as_shown = path
        .file_name()
        .map(|n| crate::ui::safe_text::sanitize(&n.to_string_lossy()));
    if as_shown.as_deref() == Some(text) {
        return;
    }
    let action = DialogAction::Rename(place, path.clone());
    let root = root_for(app, place, &path);
    rename_then(app, place, &root, &path, text, move |app, r, _| match r {
        Ok(Some(to)) => select_path(app, place, &to),
        Ok(None) => {}
        Err(e) => reopen_with_error(app, widget, action, e),
    });
}

/// [`rename_in`] of `place` whose answer goes to `then` (with [`crate::place_jobs::When`]): a
/// server's rename runs on a place job (D93).
pub fn rename_then<R: 'static>(
    app: &mut App,
    place: PlaceId,
    root: &Path,
    path: &Path,
    text: &str,
    then: impl FnOnce(&mut App, Result<Option<PathBuf>, String>, crate::place_jobs::When) -> R + 'static,
) -> Option<R> {
    let checked = (|| {
        let fs = op_fs(app, place)?;
        vr_fs::validate_name(text).map_err(|e| describe(app, &e))?;
        let from = below_root_of(app, place, root, path)?;
        let parent = from.parent().map(Path::to_path_buf).unwrap_or_default();
        let to = vr_fs::ensure_within(root, &parent.join(text)).map_err(|e| describe(app, &e))?;
        if from != to {
            check_tab_free(app, place, &from, &to)?;
        }
        Ok((from, to, fs))
    })();
    let (from, to, fs) = match checked {
        Ok(ft) => ft,
        Err(e) => return Some(then(app, Err(e), crate::place_jobs::When::Now)),
    };
    if from == to {
        return Some(then(app, Ok(None), crate::place_jobs::When::Now));
    }
    let (f, t) = (from.clone(), to.clone());
    let what = op_job(app, place);
    crate::place_jobs::run_paths(
        app,
        place,
        vec![from.clone(), to.clone()],
        what,
        move || fs.rename(&f, &t),
        move |app, r, when| {
            let r = match r {
                Err(e) => Err(describe(app, &e)),
                Ok(()) => {
                    retarget(app, place, &from, &to);
                    refresh_after(app, place, &[&from, &to]);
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
#[cfg(test)]
pub fn rename_in(
    app: &mut App,
    root: &Path,
    path: &Path,
    text: &str,
) -> Result<Option<PathBuf>, String> {
    attach(app);
    let place = place_of_path(app, path);
    rename_in_at(app, place, root, path, text)
}

/// [`rename_in`] of `place`'s `path` (`/rename` of the active file, on that file's own place).
pub fn rename_in_at(
    app: &mut App,
    place: PlaceId,
    root: &Path,
    path: &Path,
    text: &str,
) -> Result<Option<PathBuf>, String> {
    // A server answer later than the UI budget is applied when it comes, its error as a
    // notice; until then this says nothing was renamed yet.
    rename_then(app, place, root, path, text, |app, r, when| {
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
fn retarget(app: &mut App, place: PlaceId, from: &Path, to: &Path) {
    let moved_path = |old: &Path| -> Option<PathBuf> {
        let rest = old.strip_prefix(from).ok()?;
        Some(if rest.as_os_str().is_empty() {
            to.to_path_buf()
        } else {
            to.join(rest)
        })
    };
    let mut moved = Vec::new();
    // Only `place`'s tabs follow: a tab of another place on the same path is another file and
    // keeps its path (SEC-S2).
    for (doc, _) in app
        .docs
        .iter_mut()
        .zip(&app.views)
        .filter(|(_, v)| v.place == place)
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
        app.rewatch(place, Some(old), new);
        if place.is_local() {
            app.git.forget_doc(old);
            app.git.forget_doc(new);
        }
    }
    crate::media::renamed(app);
    // The recent-files list holds LOCAL's files only (AC-R20).
    if place.is_local() {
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
    }
    super::search::paths_moved(app, place, from, to);
    app.dirty = true;
}

/// Refuses moving `from` to `to` of `place` while a tab of that place not under `from` holds
/// `to` or a path under it (a tab whose file was deleted on disk keeps its path, D82): one
/// path never gets two tabs (D95), as Save As refuses too.
fn check_tab_free(app: &App, place: PlaceId, from: &Path, to: &Path) -> Result<(), String> {
    // An existing `to` is refused by vr-fs as taken; only a name free on disk can still be
    // held by a tab.
    // (A server place has no local stat: the tabs are checked in every case.)
    // place: guarded (local window only)
    if place.is_local() && to.symlink_metadata().is_ok() {
        return Ok(());
    }
    let held = app
        .docs
        .iter()
        .zip(&app.views)
        .filter(|(_, v)| v.place == place)
        .filter_map(|(d, _)| d.path.as_deref())
        .find(|p| p.starts_with(to) && !p.starts_with(from));
    match held {
        Some(p) => Err(app.tf(
            "explorer.open_in_tab",
            &[("path", &shown_in(app, place, p))],
        )),
        None => Ok(()),
    }
}

/// Re-reads the shown folders of `place` holding `paths` after an operation of ours.
fn refresh_after(app: &mut App, place: PlaceId, paths: &[&Path]) {
    attach(app);
    if let Some(tree) = tree_of_mut(app, place) {
        for p in paths {
            if let Some(parent) = p.parent() {
                tree.reload(parent);
            }
            tree.reload(p);
        }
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
        ("list", &list(app, targets_place(app), &paths)),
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
    fs: &OpFs,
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
    let Some(place) = cursor_usable(app) else {
        return Ok(());
    };
    let dest = match within(app, place, &target_dir(app)) {
        Ok(d) => d,
        Err(e) => anyhow::bail!(e),
    };
    let fs = match op_fs(app, place) {
        Ok(fs) => fs,
        Err(e) => anyhow::bail!(e),
    };
    if app.explorer.cut {
        // A cut is pasted once; whatever did not move stays where it was.
        let paths = std::mem::take(&mut app.explorer.copied);
        app.explorer.cut = false;
        move_and_finish(app, place, paths, dest, None);
        return Ok(());
    }
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for src in app.explorer.copied.clone() {
        let named = within(app, place, &src).and_then(|from| {
            let name = from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| {
                    app.tf(
                        "explorer.no_file_name",
                        &[("path", &shown_in(app, place, &from))],
                    )
                })?;
            Ok((from, name))
        });
        match named {
            Ok(item) => items.push(item),
            Err(e) => errors.push(e),
        }
    }
    let root = root_for(app, place, &dest);
    let d = dest.clone();
    let what = op_job(app, place);
    // The copies read their sources and land in `dest`.
    let mut keys: Vec<PathBuf> = items.iter().map(|(from, _)| from.clone()).collect();
    keys.push(dest.clone());
    crate::place_jobs::run_paths(
        app,
        place,
        keys,
        what,
        move || {
            items
                .into_iter()
                .map(|(from, name)| copy_free(&fs, &root, &from, &name, &d))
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
            finish_batch(app, place, &dest, &made, &errors, false);
        },
    );
    Ok(())
}

/// After a paste or move on `place`: re-read `dest`, show it open with the first new item
/// selected, and report what worked and each failure.
fn finish_batch(
    app: &mut App,
    place: PlaceId,
    dest: &Path,
    made: &[PathBuf],
    errors: &[String],
    moved: bool,
) {
    attach(app);
    app.explorer.reload_all();
    if !made.is_empty() {
        expand_in(app, place, dest);
        select_path(app, place, &made[0]);
        let args: [(&str, &dyn std::fmt::Display); 1] = [("list", &list(app, place, made))];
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
    let Some(place) = targets_usable(app) else {
        return Ok(());
    };
    let (paths, had_root) = targets(app);
    if paths.is_empty() {
        if had_root {
            app.warn(app.t("explorer.root_refused"));
        }
        return Ok(());
    }
    let from_dir = paths[0].parent().map(Path::to_path_buf).unwrap_or_default();
    let multi = tree_of(app, place).is_some_and(Explorer::is_multi);
    let label = if multi {
        app.tf(
            "explorer.move_label_multi",
            &[("list", &list(app, place, &paths))],
        )
    } else {
        app.tf(
            "explorer.move_label",
            &[("list", &list(app, place, &paths))],
        )
    };
    let initial = if place.is_local() {
        app.display_path(&from_dir)
    } else {
        shown_in(app, place, &from_dir)
    };
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("explorer.move_title"),
            label,
            &initial,
        )),
        DialogAction::MoveTo(place, paths),
    );
    Ok(())
}

/// [`answer_move_at`] on the place whose folders hold the first path (tests naming paths
/// only).
#[cfg(test)]
pub fn answer_move(app: &mut App, widget: DialogWidget, paths: Vec<PathBuf>, text: &str) {
    attach(app);
    let place = paths
        .first()
        .map_or(app.explorer.place, |p| place_of_path(app, p));
    answer_move_at(app, place, widget, paths, text);
}

/// Moves each path of `place` into the typed folder (never over an existing name); tabs
/// follow.
pub fn answer_move_at(
    app: &mut App,
    place: PlaceId,
    widget: DialogWidget,
    paths: Vec<PathBuf>,
    text: &str,
) {
    let action = DialogAction::MoveTo(place, paths.clone());
    if let Err(e) = op_fs(app, place) {
        return reopen_with_error(app, widget, action, e);
    }
    let from_root = match paths.first() {
        Some(p) => root_for(app, place, p),
        None => tree_of(app, place).map_or_else(PathBuf::new, |t| t.root().to_path_buf()),
    };
    let typed = typed_folder(app, place, text, &from_root);
    let dest = match within(app, place, &typed) {
        Ok(d) if root_for(app, place, &d) != from_root => {
            let msg = cross_root(app, &paths[0]);
            return reopen_with_error(app, widget, action, msg);
        }
        Ok(d) => d,
        Err(e) => return reopen_with_error(app, widget, action, e),
    };
    // Whether it is a folder is asked in the same place job as the moves.
    move_and_finish(app, place, paths, dest, Some((widget, action)));
}

/// A folder typed in the Move prompt as the explorer shows paths: relative to the project
/// folder with one root; with several, `root-name/path` (a path that does not start with a
/// root name stays in `from_root`). Absolute paths are taken as typed.
fn typed_folder(app: &App, place: PlaceId, text: &str, from_root: &Path) -> PathBuf {
    let typed = Path::new(text);
    if typed.is_absolute() {
        return typed.to_path_buf();
    }
    if let Some(tree) = tree_of(app, place).filter(|t| t.is_multi()) {
        let mut parts = typed.components();
        if let Some(first) = parts.next()
            && let Some(r) = tree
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
    place: PlaceId,
    paths: Vec<PathBuf>,
    dest: PathBuf,
    reopen: Option<(DialogWidget, DialogAction)>,
) {
    let fs = match op_fs(app, place) {
        Ok(fs) => fs,
        Err(e) => {
            match reopen {
                Some((widget, action)) => reopen_with_error(app, widget, action, e),
                None => app.warn(e),
            }
            return;
        }
    };
    let (todo, mut errors) = plan_moves(app, place, paths, &dest);
    let d = dest.clone();
    let check = reopen.is_some();
    let what = op_job(app, place);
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
        place,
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
                let msg = app.tf(
                    "explorer.not_a_folder",
                    &[("path", &shown_in(app, place, &dest))],
                );
                if let Some((widget, action)) = reopen {
                    reopen_with_error(app, widget, action, msg);
                }
                return;
            };
            let mut moved = Vec::new();
            for (from, r) in done {
                match r {
                    Ok(to) => {
                        retarget(app, place, &from, &to);
                        moved.push(to);
                    }
                    Err(e) => errors.push(describe(app, &e)),
                }
            }
            finish_batch(app, place, &dest, &moved, &errors, true);
        },
    );
}

/// The checks of a move into `dest` of `place`, before any file call: the paths to move and
/// one message per path refused.
fn plan_moves(
    app: &App,
    place: PlaceId,
    paths: Vec<PathBuf>,
    dest: &Path,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut moved = Vec::new();
    let mut errors = Vec::new();
    let dest_root = root_for(app, place, dest);
    // `dest` is lexical: a folder link inside this root can lead into another root, where
    // the move would land (D292). One canonicalize per batch.
    if really_in_another_root(app, place, dest, &dest_root) {
        for p in &paths {
            errors.push(cross_root(app, p));
        }
        return (moved, errors);
    }
    for p in paths {
        let from = match below_root(app, place, &p) {
            Ok(f) => f,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if root_for(app, place, &from) != dest_root {
            errors.push(cross_root(app, &from));
            continue;
        }
        if from.parent() == Some(dest) {
            continue;
        }
        if let Some(name) = from.file_name()
            && let Err(e) = check_tab_free(app, place, &from, &dest.join(name))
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

/// "a.txt, src/b.rs and 3 more" (paths of `place`).
fn list(app: &App, place: PlaceId, paths: &[PathBuf]) -> String {
    let mut names: Vec<String> = paths
        .iter()
        .take(LIST_MAX)
        .map(|p| shown_in(app, place, p))
        .collect();
    if paths.len() > LIST_MAX {
        names.push(app.tf("explorer.and_more", &[("n", &(paths.len() - LIST_MAX))]));
    }
    names.join(", ")
}

/// Open tabs of `place` on `path` or on files under it (a tab of another place on the same
/// path is another file).
fn tabs_under(app: &App, place: PlaceId, paths: &[PathBuf]) -> Vec<usize> {
    (0..app.docs.len())
        .filter(|&i| {
            app.views.get(i).is_some_and(|v| v.place == place)
                && app.docs[i]
                    .path
                    .as_deref()
                    .is_some_and(|d| paths.iter().any(|p| d.starts_with(p)))
        })
        .collect()
}

/// The server as the delete dialog and its notices name it, for `place`: `None` for LOCAL,
/// else the ssh target the user connected to (checked by the one target validator), the
/// server's own host word only for a place made without the connect flow.
pub(crate) fn host(app: &App, place: PlaceId) -> Option<String> {
    if place.is_local() {
        return None;
    }
    Some(host_label(&crate::remote::host(app, place)))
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
    let Some(place) = targets_usable(app) else {
        return Ok(());
    };
    let (paths, had_root) = targets(app);
    if paths.is_empty() {
        if had_root {
            app.warn(app.t("explorer.root_refused"));
        }
        return Ok(());
    }
    let what = if paths.len() == 1 {
        shown_in(app, place, &paths[0])
    } else {
        app.tf(
            "explorer.n_items",
            &[("n", &paths.len()), ("list", &list(app, place, &paths))],
        )
    };
    let host = host(app, place);
    let mut msg = match &host {
        // No trash on the server (D35): the words say it is gone for good.
        Some(_) => app.tf("rexplorer.delete_ask", &[("what", &what)]),
        None => app.tf("explorer.trash_ask", &[("what", &what)]),
    };
    let unsaved: Vec<PathBuf> = tabs_under(app, place, &paths)
        .into_iter()
        .filter(|&i| app.docs[i].is_modified())
        .filter_map(|i| app.docs[i].path.clone())
        .collect();
    if !unsaved.is_empty() {
        msg.push_str(&app.tf(
            "explorer.trash_unsaved",
            &[("list", &list(app, place, &unsaved))],
        ));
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
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::Trash(place, paths),
    );
    Ok(())
}

/// [`answer_trash_at`] on the place whose folders hold the first path (tests naming paths
/// only).
#[cfg(test)]
pub fn answer_trash(app: &mut App, paths: &[PathBuf]) {
    attach(app);
    let place = paths
        .first()
        .map_or(app.explorer.place, |p| place_of_path(app, p));
    answer_trash_at(app, place, paths);
}

/// Move to Trash on LOCAL, Delete Permanently on a server place: unsaved buffers of the paths
/// go to recovery first (nothing is deleted when that fails); then each path is deleted and
/// reported on its own. `paths` come from `targets`, nested paths already dropped.
pub fn answer_trash_at(app: &mut App, place: PlaceId, paths: &[PathBuf]) {
    // A disconnected place deletes nothing (and keeps every tab): one notice names it.
    let fs = match op_fs(app, place) {
        Ok(fs) => fs,
        Err(e) => return app.warn(e),
    };
    let mut errors = Vec::new();
    let mut checked = Vec::new();
    for p in paths {
        match below_root(app, place, p) {
            Ok(c) => checked.push(c),
            Err(e) => errors.push(e),
        }
    }
    let open = tabs_under(app, place, &checked);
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
    let host = host(app, place);
    if host.is_some() {
        // Permanent, after "Delete permanently on {host}?" (D35), on a place job (D93).
        let what = op_job(app, place);
        crate::place_jobs::run_paths(
            app,
            place,
            checked.clone(),
            what,
            move || fs.delete(&checked),
            move |app, results, _| finish_trash(app, place, results, errors, kept, host, &snap),
        );
    } else {
        let results = app.trash.trash(&checked);
        finish_trash(app, place, results, errors, kept, host, &snap);
    }
}

/// What a trash or delete did: tabs of what is gone close, the tree follows, one notice says
/// what went and one names each failure.
fn finish_trash(
    app: &mut App,
    place: PlaceId,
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
    let mut close = tabs_under(app, place, &done);
    close.sort_unstable();
    for i in close.into_iter().rev() {
        let d = &app.docs[i];
        if d.is_modified() && !snap.contains(&(d.id(), d.buffer.revision())) {
            let name = shown_in(app, place, d.path.as_deref().unwrap_or(Path::new("")));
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
    refresh_after(app, place, &refs);
    if !done.is_empty() {
        let mut msg = match &host {
            Some(h) => app.tf(
                "rexplorer.deleted",
                &[("list", &list(app, place, &done)), ("host", h)],
            ),
            None => app.tf("explorer.trashed", &[("list", &list(app, place, &done))]),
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
    // In the tree of the file's own place: a server file is shown in its section.
    let place = super::file::doc_place(app, app.active);
    if !usable(app, place, false) {
        return Ok(());
    }
    reveal_at(app, place, &path);
    Ok(())
}

/// Expands every folder between the root and `path` and selects `path` when it is shown.
pub fn reveal_path(app: &mut App, path: &Path) {
    reveal_at(app, app.explorer.place, path);
}

/// [`reveal_path`] in the tree of `place`.
fn reveal_at(app: &mut App, place: PlaceId, path: &Path) {
    let root = root_for(app, place, path);
    if !path.starts_with(&root) {
        let msg = app.tf("explorer.outside_project", &[("path", &path.display())]);
        app.info(msg);
        return;
    }
    let expanded =
        |app: &App, dir: &Path| tree_of(app, place).is_some_and(|t| t.expanded.contains(dir));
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
        if !expanded(app, parent) {
            expand_in(app, place, parent);
            if !expanded(app, parent) {
                // Unreadable: expand_in said so.
                return;
            }
        }
        if !listed(app, place, parent, step) {
            // The listing may predate the file; read it once more before giving up.
            if let Some(tree) = tree_of_mut(app, place) {
                tree.reload(parent);
            }
            app.explorer.rebuild();
        }
        if !listed(app, place, parent, step) {
            let msg = not_shown_reason(app, place, path);
            app.info(msg);
            return;
        }
    }
    select_path(app, place, path);
}

/// Folder names whose files are never revealed by themselves (VS Code's
/// `explorer.autoRevealExclude` default).
const REVEAL_EXCLUDE: [&str; 2] = ["node_modules", "bower_components"];

/// Reveals and selects the active file in the tree when it changed (setting
/// `explorer_auto_reveal`, VS Code's `explorer.autoReveal`), and again each time the panel is
/// shown. The keys stay where they are. Runs every loop turn: it does nothing while the same
/// file stays active, so a folder the user closes stays closed. A folder whose listing is late
/// is waited for: once its answer is in, the reveal carries on (nothing is read meanwhile);
/// closed by the user meanwhile, it stays closed. On a place that is offline the reveal waits
/// too, and carries on once the place is live again and its folders are read afresh.
pub fn auto_reveal(app: &mut App) {
    if !app.settings.explorer_auto_reveal {
        return;
    }
    if !app.explorer.visible || !app.explorer.is_loaded() {
        app.explorer.revealed = None;
        return;
    }
    let Some((place, path)) = active_file(app) else {
        return;
    };
    let at = At::new(place, path.clone());
    if app.explorer.revealed.as_ref() == Some(&at) {
        let Some(dir) = app.explorer.reveal_wait.clone() else {
            return;
        };
        let (open, waiting, rooted) = tree_of(app, place).map_or((false, false, false), |t| {
            let rooted = t.root_of(&dir).is_some_and(|r| !r.missing);
            (t.expanded.contains(&dir), t.is_pending(&dir), rooted)
        });
        // An offline place keeps the wait on a folder still under one of its roots, open or
        // not yet read: whether it stays open is known once the place is live and read again.
        if (open && waiting) || (rooted && !reveal_live(app, place)) {
            return;
        }
        app.explorer.reveal_wait = None;
        if !open {
            return;
        }
    } else {
        app.explorer.revealed = Some(at);
        app.explorer.reveal_wait = None;
    }
    if !reveal_live(app, place) {
        // Nothing is read on an offline place: the reveal waits on the file's root, which the
        // place reads afresh once it is live again.
        let root = root_for(app, place, &path);
        app.explorer.reveal_wait = (!root.as_os_str().is_empty()).then_some(root);
        return;
    }
    if app
        .explorer
        .current()
        .is_some_and(|r| r.place == place && !r.header && r.path == path)
    {
        return;
    }
    app.explorer.reveal_wait = reveal_quiet(app, place, &path);
}

/// The active tab's file with its place (`None`: a tab with no file).
fn active_file(app: &App) -> Option<(PlaceId, PathBuf)> {
    let path = app.active_doc().and_then(|d| d.path.clone())?;
    Some((super::file::doc_place(app, app.active), path))
}

/// Whether the automatic reveal may read `place`'s tree: the window's own place, or a section
/// whose place has a connection.
fn reveal_live(app: &App, place: PlaceId) -> bool {
    place == app.explorer.place
        || (app.explorer.section(place).is_some_and(|s| s.live) && app.places.fs(place).is_some())
}

/// [`reveal_at`] without notices, for the automatic reveal: it stops at a folder that cannot
/// be read, a path the tree does not list (hidden, filtered), a gitignored folder or a folder
/// of [`REVEAL_EXCLUDE`], and never opens one of those. Returns the folder whose listing is
/// still on its way when the path is not listed yet ([`auto_reveal`] waits for its answer).
fn reveal_quiet(app: &mut App, place: PlaceId, path: &Path) -> Option<PathBuf> {
    let root = root_for(app, place, path);
    if !path.starts_with(&root) || path == root {
        return None;
    }
    let mut steps: Vec<PathBuf> = path
        .ancestors()
        .take_while(|a| a.starts_with(&root) && *a != root)
        .map(Path::to_path_buf)
        .collect();
    steps.reverse();
    attach(app);
    for step in steps {
        let parent = step.parent()?;
        let open = |app: &App| tree_of(app, place).is_some_and(|t| t.expanded.contains(parent));
        if !open(app) {
            if let Some(tree) = tree_of_mut(app, place) {
                let _ = tree.expand(parent);
            }
            app.explorer.rebuild();
            if !open(app) {
                return None;
            }
        }
        let tree = tree_of(app, place)?;
        let node =
            (tree.children.get(parent)).and_then(|nodes| nodes.iter().find(|n| n.path == step));
        let Some(node) = node else {
            return tree.is_pending(parent).then(|| parent.to_path_buf());
        };
        let excluded = step
            .file_name()
            .is_some_and(|n| REVEAL_EXCLUDE.iter().any(|x| n == *x));
        if step != path && (node.ignored || excluded) {
            return None;
        }
    }
    select_path(app, place, path);
    app.dirty = true;
    None
}

/// Turns compact folders on or off in every tree (setting `explorer_compact_folders`); the
/// rows follow at once, the cursor stays on its folder.
pub fn set_compact(app: &mut App, on: bool) {
    let ex = &mut app.explorer;
    ex.compact = on;
    for s in &mut ex.sections {
        s.tree.compact = on;
    }
    ex.rebuild();
    app.dirty = true;
}

/// Collapse Folders in Explorer: folds every open folder below the roots of every tree (the
/// workspace roots and the SSH connections stay open); when none is open below them, folds
/// those too. The cursor moves to the row that still shows its file.
fn collapse_all(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    let cur = app
        .explorer
        .current()
        .filter(|r| !r.header)
        .map(|r| (r.place, r.path.clone()));
    let ex = &mut app.explorer;
    let below = ex.has_open_below_roots()
        || ex
            .sections
            .iter()
            .any(|s| s.live && s.tree.has_open_below_roots());
    ex.collapse_all_folders(!below);
    for s in &mut ex.sections {
        if s.live {
            s.tree.collapse_all_folders(!below);
        }
    }
    ex.rebuild();
    if let Some((place, p)) = cur {
        let at = |a: &Path| {
            ex.rows
                .iter()
                .position(|r| r.place == place && !r.header && r.stands_for(a))
        };
        if let Some(i) = p.ancestors().find_map(at) {
            ex.cursor = i;
        }
    }
    ex.follow_cursor = true;
    app.dirty = true;
    Ok(())
}

/// `child` is in the listing of `place`'s expanded folder `dir`.
fn listed(app: &App, place: PlaceId, dir: &Path, child: &Path) -> bool {
    tree_of(app, place)
        .and_then(|t| t.children.get(dir))
        .is_some_and(|nodes| nodes.iter().any(|n| n.path == child))
}

/// Why `place`'s `path` has no row, and how to show it (reveal never turns a filter off
/// itself).
fn not_shown_reason(app: &App, place: PlaceId, path: &Path) -> String {
    let rel = shown_in(app, place, path);
    let names: Vec<String> = path
        .strip_prefix(root_for(app, place, path))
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
    } else if place.is_local() && path.symlink_metadata().is_err() {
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
/// folder is gone), as a path for the search scope of the row's place: canonical on LOCAL, as
/// listed on a live server place (its helper confines the search).
pub fn folder_under_cursor(app: &App) -> Option<PathBuf> {
    let row = app.explorer.current()?;
    // A header is no folder.
    if row.kind != NodeKind::Dir || row.missing || row.header {
        return None;
    }
    scoped_folder(app, row.place, &row.path)
}

/// The scope of the explorer's folder keys: the folder under the cursor, a file's own folder.
fn scope_folder_under_cursor(app: &App) -> Option<PathBuf> {
    let row = app.explorer.current()?;
    if row.missing || row.header || row.reading {
        return None;
    }
    if row.kind == NodeKind::Dir {
        return scoped_folder(app, row.place, &row.path);
    }
    scoped_folder(app, row.place, row.path.parent()?)
}

/// `path` as a folder of `place` that a search may be limited to: a folder of another place is
/// searched only in that place, even when a path of the same name is LOCAL's.
fn scoped_folder(app: &App, place: PlaceId, path: &Path) -> Option<PathBuf> {
    if !place.is_local() {
        let live = app.explorer.section(place).is_some_and(|s| s.live);
        // No local canonicalize: the server path as listed.
        return (live && super::search::in_workspace_at(app, place, path))
            .then(|| path.to_path_buf());
    }
    // place: guarded (a server row returned above)
    let canon = path.canonicalize().ok()?;
    // A child of an expanded link can resolve outside the workspace.
    super::search::in_workspace(app, &canon).then_some(canon)
}

fn folder_search(app: &mut App, replace: bool) -> CmdResult {
    ensure_loaded(app);
    let Some(place) = cursor_usable(app) else {
        return Ok(());
    };
    match scope_folder_under_cursor(app) {
        Some(f) => super::search::open_folder_at(app, place, &f, replace),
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

/// Go to File limited to the files under the folder under the cursor (D-WS2-12): `space space`.
fn goto_file_in_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    ensure_loaded(app);
    if cursor_usable(app).is_none() {
        return Ok(());
    }
    match scope_folder_under_cursor(app) {
        Some(f) => super::palette::open_files_in(app, f),
        None => app.info(app.t("explorer.select_folder")),
    }
    Ok(())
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

/// Editor → side column (when shown: the explorer or the CHANGES list in its place) →
/// terminal (when shown with a terminal in it) → editor (D266). The find box (either scope)
/// is not in the cycle: it keeps Tab for its own fields and is reached with ctrl+f. A focused
/// terminal keeps Tab for its program; ctrl+` gives the keys back.
fn focus_cycle(app: &mut App, _: CmdArgs) -> CmdResult {
    let terminal = app.terminal.visible && !app.terminal.tabs.is_empty();
    app.focus = match app.focus {
        Focus::Editor | Focus::FindBar if app.changes.shown => Focus::Changes,
        Focus::Editor | Focus::FindBar if app.explorer.visible => {
            ensure_loaded(app);
            Focus::Explorer
        }
        Focus::Editor | Focus::FindBar | Focus::Search | Focus::Explorer | Focus::Changes
            if terminal =>
        {
            Focus::Terminal
        }
        // A hidden editor part is not a stop of the cycle.
        _ if app.layout.editor_hidden && app.nothing_for_editor() && app.changes.shown => {
            Focus::Changes
        }
        _ if app.layout.editor_hidden && app.nothing_for_editor() && app.explorer.visible => {
            Focus::Explorer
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
    let entries: Vec<PathBuf> = if !app.explorer.place.is_local() || app.explorer.is_remote() {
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
        list(app, app.explorer.place, &found)
    );
    app.explorer.reported_leftovers.extend(found);
    app.warn(msg);
}

#[cfg(test)]
mod touched_tests {
    use super::*;

    #[test]
    fn set_roots_keeps_touched_folders_only_under_the_remaining_roots() {
        let (a, b) = (PathBuf::from("/ws/a"), PathBuf::from("/ws/b"));
        let mut ex = Explorer::new(&a, false, false);
        ex.set_roots(&[(a.clone(), "a".into()), (b.clone(), "b".into())]);
        ex.touched.insert(a.join("src"));
        ex.touched.insert(b.join("src"));
        ex.set_roots(&[(a.clone(), "a".into())]);
        let left: Vec<&PathBuf> = ex.touched.iter().collect();
        assert_eq!(left, vec![&a.join("src")]);
    }
}
