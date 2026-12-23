//! Changes review (REQ 13): the CHANGES list of changed files in the side column, a unified
//! diff tab of one file against the last commit, Keep (hide it until its content changes) and
//! Revert (back to the last commit).
//!
//! Every git and file call runs on a thread of its own; the UI thread only applies answers
//! (from [`tick`]), and only the newest answer of each kind. Revert never writes before a
//! recovery copy of the current content exists, writes the committed bytes only over the
//! version it read (another writer's version stays), and moves files that are not in the last
//! commit to the trash on this machine. vr-git stays read-only: nothing is staged or unstaged.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::layout::Rect;
use vr_core::place::{At, PlaceId};
use vr_core::{DocError, Document};
use vr_fs::{FsOpError, NodeKind, PlaceFs, PlaceSave, Seen};
use vr_git::{DiffKind, FileStatus, HeadKind, Repo, StatusEntry};

use crate::app::{App, Focus, KeysAt};
use crate::commands::dialog::DialogAction;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

/// `View.title` of the diff tab.
pub const DIFF_TITLE: &str = "changes-diff";

/// A list refresh waits this long after the last file or `.git` event, so a build writing many
/// files asks git once.
pub const DEBOUNCE: Duration = Duration::from_millis(400);

/// Unchanged lines shown around each change in the diff.
const CONTEXT: usize = 3;

/// Bytes git looks at to call a file binary.
const BINARY_PROBE: usize = 8000;

/// One changed path of a workspace folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub place: PlaceId,
    /// The workspace folder (absolute) the list row belongs to.
    pub root: PathBuf,
    pub workdir: PathBuf,
    /// Repo-relative.
    pub rel: PathBuf,
    pub status: FileStatus,
    /// Absent from the work tree.
    pub missing: bool,
}

impl Change {
    pub fn abs(&self) -> PathBuf {
        self.workdir.join(&self.rel)
    }

    pub fn key(&self) -> (PlaceId, PathBuf) {
        (self.place, self.abs())
    }

    /// The status letter of the row.
    pub fn letter(&self) -> char {
        match &self.status {
            FileStatus::Modified if self.missing => 'D',
            FileStatus::Modified => 'M',
            FileStatus::Added => 'A',
            FileStatus::Untracked => 'U',
            FileStatus::Deleted => 'D',
            FileStatus::Renamed { .. } => 'R',
            FileStatus::Conflict => 'C',
            FileStatus::SubmoduleChanged => 'S',
            FileStatus::Ignored => 'I',
        }
    }

    /// The status as the explorer decorates it (a changed file that is gone reads deleted, as
    /// its letter does).
    pub fn row_git(&self) -> crate::git::RowGit {
        match &self.status {
            FileStatus::Modified if self.missing => crate::git::RowGit::Deleted,
            s => crate::git::RowGit::of(s),
        }
    }

    /// The path as shown: relative to its folder, a rename as `old → new`.
    pub fn label(&self) -> String {
        let shown = |rel: &Path| {
            let abs = self.workdir.join(rel);
            abs.strip_prefix(&self.root)
                .unwrap_or(rel)
                .to_string_lossy()
                .into_owned()
        };
        match &self.status {
            FileStatus::Renamed { from } => format!("{} → {}", shown(from), shown(&self.rel)),
            _ => shown(&self.rel),
        }
    }

    /// Conflicts and submodules are left to git.
    fn revertible(&self) -> bool {
        !matches!(
            self.status,
            FileStatus::Conflict | FileStatus::SubmoduleChanged | FileStatus::Ignored
        )
    }
}

/// What one workspace folder's part of the list holds.
#[derive(Debug, Clone)]
enum RootState {
    Loading,
    NoRepo,
    Failed(String),
    Ready {
        workdir: PathBuf,
        entries: Vec<StatusEntry>,
        truncated: bool,
    },
}

#[derive(Debug, Clone)]
struct RootList {
    place: PlaceId,
    root: PathBuf,
    name: String,
    state: RootState,
}

/// A row of the drawn list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A folder name (only when more than one folder is listed).
    Header(String),
    /// Index into [`ChangesView::changes`].
    File(usize),
    Loading,
    NoRepo,
    Failed(String),
    NoChanges,
    Truncated,
}

/// The diff tab's file and the kind of each of its lines (line 0 is the header).
#[derive(Debug, Clone)]
pub struct DiffShown {
    pub change: Change,
    pub kinds: Vec<Option<DiffKind>>,
    /// This diff came under the keys while the user was not waiting for it: it replaced another
    /// file's in the tab, or the tab got the keys when the part that had them went away. The
    /// next Keep or Revert may be meant for what was there before, so it only names this file.
    swapped: bool,
}

/// A path the user kept: hidden from the list while git reports the same status for it and
/// its content is the version seen when it was kept (`None` until that version was read).
struct Kept {
    status: FileStatus,
    seen: Option<Seen>,
}

type Key = (PlaceId, PathBuf);

struct ListAnswer {
    id: u64,
    roots: Vec<RootList>,
    /// The version of each kept path that git lists with the same status.
    seen: HashMap<Key, Option<Seen>>,
}

/// What the diff tab shows.
enum DiffBody {
    Lines(Vec<vr_git::DiffLine>),
    Binary,
    TooLarge,
    NotConnected,
    Failed(String),
}

struct DiffAnswer {
    id: u64,
    change: Change,
    body: DiffBody,
}

/// Why a revert wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The path's status is not the one the user confirmed.
    ListChanged,
    /// A conflict, a submodule, a folder, a link or a path the last commit does not hold.
    LeftToGit,
    /// A git filter (git-lfs, git-crypt) stores the file: its committed bytes are not its text.
    Filter,
    /// Binary content cannot be written on a server place.
    BinaryOnServer,
    TooLarge,
    /// The file changed after it was read; the newer version is kept.
    ChangedMeanwhile,
    /// The path is not a plain path below the work tree, or a folder on the way is a link: the
    /// write could land outside the work tree.
    Outside,
    /// The file mode cannot be set on a server place.
    ModeOnServer,
    /// A server file changed while it was being removed; it is kept under this name.
    MovedAside(String),
    /// No recovery copy could be written.
    Recovery(String),
    Failed(String),
}

/// What a revert did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The file holds the committed content: kept, nothing written.
    Same,
    Done {
        /// Recovery copies of the content the revert overwrote or took away.
        copies: Vec<PathBuf>,
        /// Paths written with their committed content.
        written: Vec<PathBuf>,
        /// A path of this machine to move to the trash (done on the UI thread) while it still is
        /// this version.
        trash: Option<(PathBuf, Seen)>,
        /// Paths deleted on a server place.
        deleted: Vec<PathBuf>,
        /// The path that was left as it is after another one was written, and why.
        failed: Option<(PathBuf, Refusal)>,
    },
    Refused(Refusal),
}

struct RevertAnswer {
    change: Change,
    outcome: Outcome,
}

/// A test hook run on the revert thread right before a write or a removal (`before_write`), or
/// right before a server delete (`before_delete`).
#[cfg(test)]
pub(crate) type BeforeWrite = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

/// The state of the CHANGES list and its diff tab.
#[derive(Default)]
pub struct ChangesView {
    /// The list is drawn in the side column (in place of the explorer).
    pub shown: bool,
    pub lines: Vec<Line>,
    pub changes: Vec<Change>,
    pub cursor: usize,
    pub top: usize,
    pub area: Rect,
    pub diff: Option<DiffShown>,
    roots: Vec<RootList>,
    kept: HashMap<Key, Kept>,
    /// Id of the newest list request; answers to older ones are dropped.
    asked: u64,
    list_rx: Option<Receiver<ListAnswer>>,
    /// A refresh is due at this time (events came in).
    due: Option<Instant>,
    /// The git change counter of each place as last seen.
    counters: HashMap<PlaceId, u64>,
    diff_asked: u64,
    /// Where the keys were when the newest diff was asked.
    diff_from: Option<KeysAt>,
    /// The diff tab had the keys when the user's last key or click was handled, or an answer
    /// they waited for brought it forward since.
    diff_had_keys: bool,
    diff_rx: Option<Receiver<DiffAnswer>>,
    keep_rx: Vec<Receiver<(Key, Result<Seen, String>)>>,
    reverts: Vec<(Key, Receiver<RevertAnswer>)>,
    #[cfg(test)]
    pub(crate) before_write: Option<BeforeWrite>,
    #[cfg(test)]
    pub(crate) before_delete: Option<BeforeWrite>,
}

impl ChangesView {
    /// The change on the cursor row.
    pub fn selected(&self) -> Option<&Change> {
        match self.lines.get(self.cursor)? {
            Line::File(i) => self.changes.get(*i),
            _ => None,
        }
    }

    /// A list, diff, keep or revert answer is still to come (tests).
    pub fn busy(&self) -> bool {
        self.list_rx.is_some()
            || self.diff_rx.is_some()
            || !self.reverts.is_empty()
            || !self.keep_rx.is_empty()
    }

    /// Paths kept from the list (tests).
    pub fn kept_count(&self) -> usize {
        self.kept.len()
    }

    /// Rebuilds the drawn rows from the last answer, keeping the cursor on the same file.
    fn rebuild(&mut self) {
        let was = self.selected().map(Change::key);
        self.lines.clear();
        self.changes.clear();
        let headers = self.roots.len() > 1;
        for r in &self.roots {
            if headers {
                self.lines.push(Line::Header(r.name.clone()));
            }
            match &r.state {
                RootState::Loading => self.lines.push(Line::Loading),
                RootState::NoRepo => self.lines.push(Line::NoRepo),
                RootState::Failed(e) => self.lines.push(Line::Failed(e.clone())),
                RootState::Ready {
                    workdir,
                    entries,
                    truncated,
                } => {
                    let before = self.changes.len();
                    for e in entries.iter().filter(|e| e.status != FileStatus::Ignored) {
                        let c = Change {
                            place: r.place,
                            root: r.root.clone(),
                            workdir: workdir.clone(),
                            rel: e.path.clone(),
                            status: e.status.clone(),
                            missing: e.missing,
                        };
                        if self.kept.contains_key(&c.key()) {
                            continue;
                        }
                        self.lines.push(Line::File(self.changes.len()));
                        self.changes.push(c);
                    }
                    if *truncated {
                        self.lines.push(Line::Truncated);
                    } else if self.changes.len() == before {
                        self.lines.push(Line::NoChanges);
                    }
                }
            }
        }
        let found = was.and_then(|k| {
            self.lines
                .iter()
                .position(|l| matches!(l, Line::File(i) if self.changes[*i].key() == k))
        });
        self.cursor = match found {
            Some(i) => i,
            None => self.cursor.min(self.lines.len().saturating_sub(1)),
        };
        if found.is_none()
            && !matches!(self.lines.get(self.cursor), Some(Line::File(_)))
            && let Some(i) = self.lines.iter().position(|l| matches!(l, Line::File(_)))
        {
            self.cursor = i;
        }
    }
}

/// The workspace folders of every place with a git, each with its repo when git found one.
fn folders(app: &App) -> Vec<(RootList, Option<Repo>, Option<PlaceFs>)> {
    let mut out = Vec::new();
    for place in crate::git::git_places(app) {
        let Some(ws) = crate::place_jobs::workspace_of(app, place) else {
            continue;
        };
        let git = crate::git::git_of(app, place);
        let fs = app.places.fs(place);
        let host = crate::commands::explorer::host(app, place);
        for root in ws.roots() {
            // place: own-place (the folder goes to this place's own git and stays paired with
            // `place` in its row)
            let Some(path) = root.on(place) else {
                continue;
            };
            let repo = git.and_then(|g| g.repo_of_root(path));
            let state = match (&repo, git) {
                (Some(_), _) => RootState::Loading,
                (None, Some(g)) if g.discovering() => RootState::Loading,
                _ => RootState::NoRepo,
            };
            let name = match &host {
                Some(h) => format!("{h}: {}", root.name),
                None => root.name.clone(),
            };
            out.push((
                RootList {
                    place,
                    root: path.to_path_buf(),
                    name,
                    state,
                },
                repo,
                fs.clone(),
            ));
        }
    }
    out
}

/// Asks git for the list again; an answer to an older request is dropped.
pub fn refresh(app: &mut App) {
    let found = folders(app);
    let view = &mut app.changes;
    view.asked += 1;
    view.due = None;
    let id = view.asked;
    // What is shown stays until the new answer comes; a new folder reads "loading".
    let roots = found
        .iter()
        .map(|(r, _, _)| {
            let old = view
                .roots
                .iter()
                .find(|o| o.place == r.place && o.root == r.root);
            match (old, &r.state) {
                (Some(o), RootState::Loading) => o.clone(),
                _ => r.clone(),
            }
        })
        .collect();
    view.roots = roots;
    view.rebuild();
    let kept: Vec<(Key, FileStatus)> = view
        .kept
        .iter()
        .map(|(k, v)| (k.clone(), v.status.clone()))
        .collect();
    let (tx, rx) = mpsc::channel();
    view.list_rx = Some(rx);
    std::thread::spawn(move || {
        let _ = tx.send(read_list(id, found, kept));
    });
    app.dirty = true;
}

/// The thread of a list request: one status per repo of a place (all its listed folders at
/// once), then the version of each kept path that git lists with the same status. Two places
/// may hold a repo at the same path; each place's folders go to its own git only.
fn read_list(
    id: u64,
    found: Vec<(RootList, Option<Repo>, Option<PlaceFs>)>,
    kept: Vec<(Key, FileStatus)>,
) -> ListAnswer {
    let mut by_repo: Vec<(PlaceId, Repo, Vec<usize>)> = Vec::new();
    for (i, (root, repo, _)) in found.iter().enumerate() {
        let Some(repo) = repo else { continue };
        match by_repo
            .iter_mut()
            .find(|(p, r, _)| *p == root.place && r.workdir() == repo.workdir())
        {
            Some((_, _, v)) => v.push(i),
            None => by_repo.push((root.place, repo.clone(), vec![i])),
        }
    }
    let mut roots: Vec<RootList> = found.iter().map(|(r, _, _)| r.clone()).collect();
    for (_, repo, idxs) in &by_repo {
        let folders: Vec<PathBuf> = idxs.iter().map(|&i| roots[i].root.clone()).collect();
        let status = match repo.status_in(&folders) {
            Ok(s) => s,
            Err(e) => {
                let text = sanitize(&e.to_string());
                for &i in idxs {
                    roots[i].state = RootState::Failed(text.clone());
                }
                continue;
            }
        };
        for &i in idxs {
            let root = roots[i].root.clone();
            let entries = status
                .entries()
                .iter()
                .filter(|e| repo.workdir().join(&e.path).starts_with(&root))
                .cloned()
                .collect();
            roots[i].state = RootState::Ready {
                workdir: repo.workdir().to_path_buf(),
                entries,
                truncated: status.truncated(),
            };
        }
    }
    let mut seen = HashMap::new();
    for (key, status) in kept {
        let listed = roots.iter().any(|r| match &r.state {
            _ if r.place != key.0 => false,
            RootState::Ready {
                workdir, entries, ..
            } => entries
                .iter()
                .any(|e| workdir.join(&e.path) == key.1 && e.status == status),
            _ => false,
        });
        if !listed {
            continue;
        }
        let fs = found
            .iter()
            .find(|(r, _, _)| r.place == key.0)
            .and_then(|(_, _, fs)| fs.clone());
        let version = fs.and_then(|fs| fs.seen(&At::new(key.0, &key.1)).ok());
        seen.insert(key, version);
    }
    ListAnswer { id, roots, seen }
}

/// Shows the list and gives it the keys; again while it has them: back to the explorer.
pub fn review(app: &mut App) {
    if app.changes.shown && app.focus == Focus::Changes {
        app.changes.shown = false;
        app.focus = if app.explorer.visible {
            Focus::Explorer
        } else {
            Focus::Editor
        };
        app.dirty = true;
        return;
    }
    app.changes.shown = true;
    app.explorer.menu = None;
    app.focus = Focus::Changes;
    refresh(app);
}

/// Called from `App::tick`: applies answers and refreshes after file and `.git` events.
pub fn tick(app: &mut App, now: Instant) {
    note_unasked_keys(app);
    poll_list(app);
    poll_diff(app);
    poll_keeps(app);
    poll_reverts(app);
    if !app.changes.shown {
        return;
    }
    let mut moved = false;
    for place in crate::git::git_places(app) {
        let Some(n) = crate::git::git_of(app, place).map(|g| g.change_count()) else {
            continue;
        };
        if app.changes.counters.insert(place, n) != Some(n) {
            moved = true;
        }
    }
    if moved {
        app.changes.due = Some(now + DEBOUNCE);
    }
    if app.changes.list_rx.is_none() && app.changes.due.is_some_and(|t| now >= t) {
        refresh(app);
    }
}

fn poll_list(app: &mut App) {
    let view = &mut app.changes;
    let Some(rx) = &view.list_rx else { return };
    let answer = match rx.try_recv() {
        Ok(a) => a,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            view.list_rx = None;
            return;
        }
    };
    view.list_rx = None;
    if answer.id != view.asked {
        return;
    }
    view.roots = answer.roots;
    // A kept path comes back when git reports it otherwise or its content changed; a path git
    // does not list is forgotten.
    let seen = answer.seen;
    view.kept.retain(|k, kept| match seen.get(k) {
        None => false,
        Some(now) => match (&kept.seen, now) {
            (Some(was), Some(now)) => was == now,
            (None, _) => true,
            (Some(_), None) => false,
        },
    });
    view.rebuild();
    app.dirty = true;
}

/// The file Keep and Revert act on; `None` after a notice says why there is none. The one
/// place that picks it, for every way in (the list's and the diff tab's `k` and `r`, the
/// palette, a keymap chord in any part): the diff tab's file while that tab is drawn with the
/// keys, named first when it came under them unasked ([`DiffShown::swapped`]); else the cursor
/// row of the list while the list is drawn.
fn target(app: &mut App) -> Option<Change> {
    note_unasked_keys(app);
    let found = if diff_active(app) {
        if app.changes.diff.as_ref().is_some_and(|d| d.swapped) {
            name_swapped_file(app);
            return None;
        }
        app.changes.diff.as_ref().map(|d| d.change.clone())
    } else if list_drawn(app) {
        app.changes.selected().cloned()
    } else {
        None
    };
    if found.is_none() {
        app.info(app.t("changes.nothing"));
    }
    found
}

/// The list is drawn in the side column: shown, the window gives the column cells, and no
/// full-screen terminal has the window.
fn list_drawn(app: &App) -> bool {
    app.changes.shown
        && app.part_drawn(Focus::Changes)
        && !crate::commands::terminal::full_screen(app)
}

/// The diff tab is drawn in the editor area (no editor-strip terminal over it) and the editor
/// has the keys.
pub fn diff_active(app: &App) -> bool {
    app.focus == Focus::Editor && diff_drawn(app)
}

/// The diff tab is the active view of an editor area that has cells, with no editor-strip
/// terminal over it.
fn diff_drawn(app: &App) -> bool {
    crate::commands::terminal::shown_editor(app).is_none()
        && app.part_drawn(Focus::Editor)
        && app
            .views
            .get(app.active)
            .is_some_and(|v| v.title == Some(DIFF_TITLE))
}

/// A key typed now reaches the diff tab: at once, or when the open palette closes.
fn diff_gets_keys(app: &App) -> bool {
    let focus = app.palette.as_ref().map_or(app.focus, |p| p.prev_focus);
    focus == Focus::Editor && diff_drawn(app)
}

/// The diff tab got the keys with no key or click of the user's and no answer they waited for
/// (the tab or terminal that had them closed, the panel that had them went away): its file is
/// marked [`DiffShown::swapped`]. Runs before each key and click is handled, on every tick and
/// before Keep or Revert pick their file.
fn note_unasked_keys(app: &mut App) {
    let has = diff_gets_keys(app);
    if has
        && !app.changes.diff_had_keys
        && let Some(d) = app.changes.diff.as_mut()
    {
        d.swapped = true;
    }
    app.changes.diff_had_keys = has;
}

/// Before a key or a click is handled.
pub(crate) fn before_input(app: &mut App) {
    note_unasked_keys(app);
}

/// After a key or a click was handled: where it left the keys is the user's doing.
pub(crate) fn after_input(app: &mut App) {
    app.changes.diff_had_keys = diff_gets_keys(app);
}

/// Opens the diff of the cursor row.
pub fn open(app: &mut App) {
    let Some(change) = app.changes.selected().cloned() else {
        return app.info(app.t("changes.nothing"));
    };
    open_diff(app, change);
}

fn max_file(app: &App, place: PlaceId) -> usize {
    crate::git::git_of(app, place)
        .map_or(vr_git::Options::default().max_file, |g| g.options.max_file)
}

fn open_diff(app: &mut App, change: Change) {
    let repo = crate::git::git_of(app, change.place).and_then(|g| g.repo_of_root(&change.root));
    let fs = app.places.fs(change.place);
    let max = max_file(app, change.place);
    // The open buffer when it has unsaved edits: the diff is what a save would make of it.
    let buffer = find_tab(app, change.place, &change.abs())
        .filter(|&i| app.docs[i].is_modified())
        .and_then(|i| app.docs[i].to_bytes().ok());
    let from = app.keys_at();
    let view = &mut app.changes;
    view.diff_from = Some(from);
    view.diff_asked += 1;
    let id = view.diff_asked;
    let (tx, rx) = mpsc::channel();
    view.diff_rx = Some(rx);
    std::thread::spawn(move || {
        let body = match (repo, fs) {
            (Some(repo), Some(fs)) => read_diff(&repo, &fs, &change, buffer, max),
            _ => DiffBody::NotConnected,
        };
        let _ = tx.send(DiffAnswer { id, change, body });
    });
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) || std::str::from_utf8(bytes).is_err()
}

/// The diff thread: the committed bytes (a rename's old path) against the file now.
fn read_diff(
    repo: &Repo,
    fs: &PlaceFs,
    c: &Change,
    buffer: Option<Vec<u8>>,
    max: usize,
) -> DiffBody {
    let head_path = match &c.status {
        FileStatus::Renamed { from } => from.clone(),
        _ => c.rel.clone(),
    };
    let old = match c.status {
        FileStatus::Untracked | FileStatus::Added => Vec::new(),
        _ => match repo.head_blob(&head_path) {
            Ok(Some(b)) => b.bytes,
            Ok(None) => Vec::new(),
            Err(vr_git::GitError::TooLarge { .. }) => return DiffBody::TooLarge,
            Err(e) => return DiffBody::Failed(sanitize(&e.to_string())),
        },
    };
    let new = match buffer {
        Some(b) => b,
        None if c.missing => Vec::new(),
        None => match read_current(fs, &At::new(c.place, c.abs()), max) {
            Ok(Some((now, _))) => now.bytes,
            Ok(None) => Vec::new(),
            Err(Refusal::TooLarge) => return DiffBody::TooLarge,
            Err(Refusal::Failed(e)) => return DiffBody::Failed(e),
            Err(_) => return DiffBody::Binary,
        },
    };
    if old.len() > max || new.len() > max {
        return DiffBody::TooLarge;
    }
    if is_binary(&old) || is_binary(&new) {
        return DiffBody::Binary;
    }
    let (old, new) = (String::from_utf8_lossy(&old), String::from_utf8_lossy(&new));
    DiffBody::Lines(vr_git::unified(&old, &new, CONTEXT))
}

/// A file as it is now: its bytes and, on this machine, git's executable bit.
struct Current {
    bytes: Vec<u8>,
    /// `None` on a server place, whose file mode is not read.
    exec: Option<bool>,
}

/// The file at `at` now and its version: `None` when it is absent. The version is taken
/// before the bytes, so a write in between makes a later write against it refuse; on a
/// server place the version the bytes came with is used.
fn read_now(fs: &PlaceFs, at: &At, max: usize) -> Result<(Seen, Option<Current>), Refusal> {
    let seen = fs
        .seen(at)
        .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?;
    Ok(match read_current(fs, at, max)? {
        Some((now, Some(read))) => (read, Some(now)),
        Some((now, None)) => (seen, Some(now)),
        None => (seen, None),
    })
}

/// The file at `at` now: `None` when it is absent; on a server place with the version of the
/// bytes read. A folder, a link or a special file is left to git. Open documents are not
/// touched: a server file is read without the document state its open tabs share.
fn read_current(
    fs: &PlaceFs,
    at: &At,
    max: usize,
) -> Result<Option<(Current, Option<Seen>)>, Refusal> {
    let failed = |e: &dyn std::fmt::Display| Refusal::Failed(sanitize(&e.to_string()));
    if let Some(p) = at.local() {
        let p = p.as_path();
        // place: local (a `LocalPath`: `at.local()` above, LOCAL only)
        let meta = match std::fs::symlink_metadata(p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(&e)),
        };
        // place: local (the metadata of that `LocalPath`, already read)
        if !meta.is_file() {
            return Err(Refusal::LeftToGit);
        }
        if meta.len() > max as u64 {
            return Err(Refusal::TooLarge);
        }
        // place: local (a `LocalPath`: `at.local()` above, LOCAL only)
        let bytes = std::fs::read(p).map_err(|e| failed(&e))?;
        if bytes.len() > max {
            return Err(Refusal::TooLarge);
        }
        let exec = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0;
        let exec = Some(exec);
        return Ok(Some((Current { bytes, exec }, None)));
    }
    match fs.read_bytes(at, max as u64) {
        Ok((bytes, seen)) if bytes.len() <= max => {
            Ok(Some((Current { bytes, exec: None }, Some(seen))))
        }
        Ok(_) => Err(Refusal::TooLarge),
        Err(DocError::Io(e)) => match e.kind() {
            std::io::ErrorKind::NotFound => Ok(None),
            std::io::ErrorKind::FileTooLarge => Err(Refusal::TooLarge),
            std::io::ErrorKind::IsADirectory | std::io::ErrorKind::InvalidInput => {
                Err(Refusal::LeftToGit)
            }
            _ => Err(failed(&e)),
        },
        Err(e) => Err(failed(&e)),
    }
}

fn poll_diff(app: &mut App) {
    let Some(rx) = &app.changes.diff_rx else {
        return;
    };
    let answer = match rx.try_recv() {
        Ok(a) => a,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            app.changes.diff_rx = None;
            return;
        }
    };
    app.changes.diff_rx = None;
    if answer.id != app.changes.diff_asked {
        return;
    }
    show_diff(app, answer.change, answer.body);
}

/// The answer of the diff asked may bring its tab forward with the keys: nothing modal is
/// open, and the keys are in the diff tab, or still where they were when the diff was asked
/// with no input since and no composition open. Anywhere else (the terminal, the palette, a
/// dialog, another tab, the list with its cursor moved off the asked row, an input method
/// composing a word) a key meant for that place would reach the diff tab's Keep or Revert.
fn may_take_keys(app: &App) -> bool {
    if app.modal_open() {
        return false;
    }
    diff_active(app)
        || app
            .changes
            .diff_from
            .is_some_and(|from| app.keys_unmoved(from))
}

/// The diff tab's name as the tab strip shows it: `± <file name>`.
pub fn diff_tab_name(app: &App) -> Option<String> {
    let name = app.changes.diff.as_ref()?.change.rel.file_name()?;
    Some(format!("± {}", sanitize(&name.to_string_lossy())))
}

/// Writes the diff into the diff tab (made when there is none). The tab comes forward with the
/// keys when [`may_take_keys`]; otherwise it is filled in the background and the keys and the
/// active tab stay where they are. Another file's diff replaced in the tab, unless the answer
/// comes forward on keys unmoved since the request, is marked [`DiffShown::swapped`].
fn show_diff(app: &mut App, change: Change, body: DiffBody) {
    let take = may_take_keys(app);
    let waited = take
        && app
            .changes
            .diff_from
            .is_some_and(|from| app.keys_unmoved(from));
    let tab = app.views.iter().position(|v| v.title == Some(DIFF_TITLE));
    let swapped = !waited
        && tab.is_some()
        && app
            .changes
            .diff
            .as_ref()
            .is_some_and(|d| d.swapped || d.change.key() != change.key());
    let mut text = format!(
        "{}  {}    k {} · r {}",
        change.letter(),
        sanitize(&change.label()),
        app.t("changes.keep_word"),
        app.t("changes.revert_word")
    );
    let mut kinds = vec![None];
    let note = match body {
        DiffBody::Binary => Some(app.t("changes.binary").to_string()),
        DiffBody::TooLarge => Some(app.t("changes.too_large").to_string()),
        DiffBody::NotConnected => Some(app.t("changes.disconnected").to_string()),
        DiffBody::Failed(e) => Some(app.tf("changes.failed", &[("error", &e)])),
        DiffBody::Lines(lines) => {
            for l in lines {
                let prefix = match l.kind {
                    DiffKind::Added => "+",
                    DiffKind::Removed => "-",
                    DiffKind::Context => " ",
                    DiffKind::Hunk | DiffKind::NoNewline => "",
                };
                text.push('\n');
                text.push_str(prefix);
                text.push_str(&keep_tabs(&l.text));
                kinds.push(Some(l.kind));
            }
            None
        }
    };
    if let Some(note) = note {
        text.push('\n');
        text.push_str(&note);
        kinds.push(Some(DiffKind::NoNewline));
    }
    let mut doc = Document::untitled();
    doc.buffer = vr_core::Buffer::from_str(&text);
    doc.read_only = true;
    app.changes.diff = Some(DiffShown {
        change,
        kinds,
        swapped,
    });
    match tab {
        Some(i) => {
            app.docs[i] = doc;
            app.views[i].top = 0;
            if take {
                app.set_active(i);
            }
        }
        None => {
            app.docs.push(doc);
            app.views.push(crate::app::View {
                title: Some(DIFF_TITLE),
                ..Default::default()
            });
            if take {
                app.set_active(app.docs.len() - 1);
            }
        }
    }
    if take {
        app.focus = Focus::Editor;
    }
    if waited {
        app.changes.diff_had_keys = true;
    }
    app.dirty = true;
}

/// A diff line as drawn: control characters a hostile file holds are made visible; tabs stay.
fn keep_tabs(s: &str) -> String {
    s.split('\t').map(sanitize).collect::<Vec<_>>().join("\t")
}

/// The open tab of `path` on `place`.
fn find_tab(app: &App, place: PlaceId, path: &Path) -> Option<usize> {
    app.docs.iter().enumerate().position(|(i, d)| {
        d.path.as_deref() == Some(path) && app.views.get(i).is_some_and(|v| v.place == place)
    })
}

/// Hides the target from the list until git reports it otherwise or its content changes.
pub fn keep(app: &mut App) {
    if let Some(change) = target(app) {
        keep_change(app, change);
    }
}

fn keep_change(app: &mut App, change: Change) {
    let key = change.key();
    app.changes.kept.insert(
        key.clone(),
        Kept {
            status: change.status.clone(),
            seen: None,
        },
    );
    if let Some(fs) = app.places.fs(change.place) {
        let (tx, rx) = mpsc::channel();
        app.changes.keep_rx.push(rx);
        let at = At::new(change.place, change.abs());
        std::thread::spawn(move || {
            let seen = fs.seen(&at).map_err(|e| sanitize(&e.to_string()));
            let _ = tx.send((key, seen));
        });
    }
    app.changes.rebuild();
    close_diff_of(app, &change);
    app.dirty = true;
}

/// Closes the diff tab when it shows `change`. When that tab had the keys and the list is
/// shown, the list gets them back, its cursor on the row that took the file's place.
fn close_diff_of(app: &mut App, change: &Change) {
    let shows = app
        .changes
        .diff
        .as_ref()
        .is_some_and(|d| d.change.key() == change.key());
    let Some(i) = app.views.iter().position(|v| v.title == Some(DIFF_TITLE)) else {
        return;
    };
    if !shows {
        return;
    }
    let had_keys = diff_active(app);
    app.close_doc(i);
    app.changes.diff = None;
    if had_keys && app.changes.shown {
        app.focus = Focus::Changes;
    }
}

fn poll_keeps(app: &mut App) {
    let mut failed = Vec::new();
    let view = &mut app.changes;
    let mut i = 0;
    while i < view.keep_rx.len() {
        match view.keep_rx[i].try_recv() {
            Ok((key, Ok(seen))) => {
                if let Some(k) = view.kept.get_mut(&key) {
                    k.seen = Some(seen);
                }
                view.keep_rx.swap_remove(i);
            }
            // Without the version kept, a later edit could not show the row again: not kept.
            Ok((key, Err(e))) => {
                if view.kept.remove(&key).is_some() {
                    failed.push((key, e));
                }
                view.keep_rx.swap_remove(i);
            }
            Err(TryRecvError::Empty) => i += 1,
            Err(TryRecvError::Disconnected) => {
                view.keep_rx.swap_remove(i);
            }
        }
    }
    if failed.is_empty() {
        return;
    }
    app.changes.rebuild();
    app.dirty = true;
    for (key, e) in failed {
        let path = app
            .changes
            .changes
            .iter()
            .find(|c| c.key() == key)
            .map_or_else(|| key.1.display().to_string(), Change::label);
        let path = sanitize(&path);
        app.warn(app.tf("changes.keep_failed", &[("path", &path), ("error", &e)]));
    }
}

/// Asks before reverting the target.
pub fn revert(app: &mut App) {
    if let Some(change) = target(app) {
        ask_revert(app, change);
    }
}

fn ask_revert(app: &mut App, change: Change) {
    let path = sanitize(&change.label());
    if !change.revertible() {
        return app.warn(app.tf("changes.refused_git", &[("path", &path)]));
    }
    if running(app, &change) {
        return app.info(app.tf("changes.busy", &[("path", &path)]));
    }
    let removes = matches!(change.status, FileStatus::Untracked | FileStatus::Added);
    let host = crate::commands::explorer::host(app, change.place);
    let msg = match (removes, &host) {
        (false, _) => app.tf("changes.revert_ask", &[("path", &path)]),
        (true, None) => app.tf("changes.remove_ask", &[("path", &path)]),
        (true, Some(h)) => app.tf("changes.remove_ask_ssh", &[("path", &path), ("host", h)]),
    };
    let mut dialog = ConfirmDialog::new(
        app.t("changes.revert_title"),
        msg,
        &[app.t("changes.revert_button"), app.t("dialog.cancel")],
    );
    dialog.note = Some(app.t("changes.recovery_note").to_string());
    dialog.selected = 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::ChangesRevert(Box::new(change)),
    );
}

fn running(app: &App, change: &Change) -> bool {
    let key = change.key();
    app.changes.reverts.iter().any(|(k, _)| *k == key)
}

/// Revert confirmed: the work runs on a thread; [`tick`] applies its answer.
pub fn answer_revert(app: &mut App, change: Change) {
    let path = sanitize(&change.label());
    if running(app, &change) {
        return app.info(app.tf("changes.busy", &[("path", &path)]));
    }
    let Some(dir) = app.recovery_dir.clone() else {
        return app.error(app.t("changes.no_recovery_dir"));
    };
    let repo = crate::git::git_of(app, change.place).and_then(|g| g.repo_of_root(&change.root));
    let fs = app.places.fs(change.place);
    let (Some(repo), Some(fs)) = (repo, fs) else {
        return app.error(app.tf("changes.not_connected", &[("path", &path)]));
    };
    let job = RevertJob {
        root_name: crate::place_jobs::workspace_of(app, change.place)
            .and_then(|ws| ws.root_of(&change.abs()))
            .map(|r| r.name.clone()),
        place_prefix: app.recovery_place_of(change.place),
        dir,
        max: max_file(app, change.place),
        #[cfg(test)]
        before_write: app.changes.before_write.clone(),
        #[cfg(test)]
        before_delete: app.changes.before_delete.clone(),
    };
    let (tx, rx) = mpsc::channel();
    app.changes.reverts.push((change.key(), rx));
    std::thread::spawn(move || {
        let outcome = job.run(&repo, &fs, &change);
        let _ = tx.send(RevertAnswer { change, outcome });
    });
}

/// What a revert thread needs besides the repo and the file system.
struct RevertJob {
    root_name: Option<String>,
    place_prefix: Option<String>,
    dir: PathBuf,
    max: usize,
    #[cfg(test)]
    before_write: Option<BeforeWrite>,
    #[cfg(test)]
    before_delete: Option<BeforeWrite>,
}

/// One path a revert changes, planned and checked before anything is written.
enum Step {
    /// Write the committed bytes and git's executable bit over the version `seen`.
    Restore {
        abs: PathBuf,
        head: Vec<u8>,
        exec: bool,
        seen: Seen,
        /// The content now, copied to recovery before anything is written; `None` when the
        /// file is absent or only its mode differs.
        current: Option<Vec<u8>>,
        /// Absent folders to make first, outermost first.
        missing: Vec<PathBuf>,
    },
    /// Remove a path the last commit does not hold, while it still is the version read.
    Remove {
        abs: PathBuf,
        seen: Seen,
        current: Vec<u8>,
    },
}

impl Step {
    fn abs(&self) -> &Path {
        match self {
            Step::Restore { abs, .. } | Step::Remove { abs, .. } => abs,
        }
    }

    fn current(&self) -> Option<&[u8]> {
        match self {
            Step::Restore { current, .. } => current.as_deref(),
            Step::Remove { current, .. } => Some(current),
        }
    }
}

/// What a path is, a link not followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Absent,
    Dir,
    File,
    Link,
}

impl RevertJob {
    fn run(&self, repo: &Repo, fs: &PlaceFs, c: &Change) -> Outcome {
        self.steps(repo, fs, c).unwrap_or_else(Outcome::Refused)
    }

    /// Every check of every path first, then every recovery copy, then the writes: a refusal
    /// before the first write leaves everything as it was.
    fn steps(&self, repo: &Repo, fs: &PlaceFs, c: &Change) -> Result<Outcome, Refusal> {
        // Git must report the path as the user confirmed it.
        let status = repo
            .status_in(std::slice::from_ref(&c.root))
            .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?;
        let now = status.entries().iter().find(|e| e.path == c.rel);
        if now.is_none_or(|e| e.status != c.status || e.missing != c.missing) {
            return Err(Refusal::ListChanged);
        }
        if !c.revertible() {
            return Err(Refusal::LeftToGit);
        }
        let mut plan = Vec::new();
        match &c.status {
            FileStatus::Untracked | FileStatus::Added => {
                if !c.missing {
                    plan.extend(self.plan_remove(fs, c, &c.rel)?);
                }
            }
            // The old path first: when removing the new one fails, both still exist.
            FileStatus::Renamed { from } => {
                plan.extend(self.plan_restore(repo, fs, c, from)?);
                if !c.missing {
                    plan.extend(self.plan_remove(fs, c, &c.rel)?);
                }
            }
            _ => plan.extend(self.plan_restore(repo, fs, c, &c.rel)?),
        }
        if plan.is_empty() {
            return Ok(Outcome::Same);
        }
        let mut done = Done::default();
        for step in &plan {
            if let Some(bytes) = step.current() {
                done.copies.push(self.copy(step.abs(), bytes)?);
            }
        }
        for step in plan {
            let abs = step.abs().to_path_buf();
            if let Err(r) = self.apply(fs, c, step, &mut done) {
                if done.changed_nothing() {
                    return Err(r);
                }
                done.failed = Some((abs, r));
                break;
            }
        }
        Ok(Outcome::Done {
            copies: done.copies,
            written: done.written,
            trash: done.trash,
            deleted: done.deleted,
            failed: done.failed,
        })
    }

    /// Plans putting the committed content and mode of `rel` back: `None` when the file holds
    /// them already.
    fn plan_restore(
        &self,
        repo: &Repo,
        fs: &PlaceFs,
        c: &Change,
        rel: &Path,
    ) -> Result<Option<Step>, Refusal> {
        let missing = inside(fs, c, rel)?;
        let head = match repo.head_blob(rel) {
            Ok(Some(h)) => h,
            Ok(None) => return Err(Refusal::LeftToGit),
            Err(vr_git::GitError::TooLarge { .. }) => return Err(Refusal::TooLarge),
            Err(e) => return Err(Refusal::Failed(sanitize(&e.to_string()))),
        };
        if !matches!(head.kind, HeadKind::File | HeadKind::Executable) {
            return Err(Refusal::LeftToGit);
        }
        // The committed bytes of a filtered file (git-lfs, git-crypt) are not its content,
        // whether the file is there or not.
        if repo
            .has_filter(rel)
            .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?
        {
            return Err(Refusal::Filter);
        }
        let abs = c.workdir.join(rel);
        let at = At::new(c.place, &abs);
        let on_server = at.local().is_none();
        if on_server && is_binary(&head.bytes) {
            return Err(Refusal::BinaryOnServer);
        }
        let exec = matches!(head.kind, HeadKind::Executable);
        let (seen, now) = read_now(fs, &at, self.max)?;
        let current = match now {
            Some(now) if now.bytes == head.bytes => match now.exec {
                Some(e) if e == exec => return Ok(None),
                // Only the mode differs: the bytes stay, so there is nothing to copy.
                Some(_) => None,
                // git lists the file, so its mode differs, and a server place cannot set it.
                None => return Err(Refusal::ModeOnServer),
            },
            Some(now) => Some(now.bytes),
            // A server place makes a new file without the executable bit.
            None if on_server && exec => return Err(Refusal::ModeOnServer),
            None => None,
        };
        Ok(Some(Step::Restore {
            abs,
            head: head.bytes,
            exec,
            seen,
            current,
            missing,
        }))
    }

    /// Plans removing `rel`, which the last commit does not hold: `None` when it is absent.
    fn plan_remove(&self, fs: &PlaceFs, c: &Change, rel: &Path) -> Result<Option<Step>, Refusal> {
        inside(fs, c, rel)?;
        let abs = c.workdir.join(rel);
        let (seen, now) = read_now(fs, &At::new(c.place, &abs), self.max)?;
        Ok(now.map(|now| Step::Remove {
            abs,
            seen,
            current: now.bytes,
        }))
    }

    /// Runs one planned step; a refusal leaves that step's path as it was.
    fn apply(&self, fs: &PlaceFs, c: &Change, step: Step, done: &mut Done) -> Result<(), Refusal> {
        #[cfg(test)]
        if let Some(hook) = &self.before_write {
            hook(step.abs());
        }
        match step {
            Step::Restore {
                abs,
                head,
                exec,
                seen,
                missing,
                ..
            } => {
                let at = At::new(c.place, &abs);
                let written = if at.local().is_some() {
                    // The folder is held open from here on: the write lands in it whatever
                    // is done to the names on its path meanwhile.
                    let held = Held::open(c, &abs)?;
                    let written = match (seen.as_local(), abs.parent(), abs.file_name()) {
                        (Some(version), Some(dir), Some(name)) => vr_core::write_bytes_if_seen_in(
                            &held.dir, dir, name, &head, version, exec,
                        ),
                        _ => Err(DocError::NotLocal),
                    };
                    if written.is_err() {
                        held.remove_made();
                    }
                    written
                } else {
                    make_dirs(fs, c, &missing)?;
                    // A document without a path of its own: the server compares `seen` with
                    // the version at `at` only.
                    Document::from_bytes(Path::new(""), head, 0).and_then(|mut doc| {
                        fs.save_doc(&mut doc, PlaceSave::AsSeen(&at, &seen))
                            .map(|_| ())
                    })
                };
                match written {
                    Ok(()) => {
                        done.written.push(abs);
                        Ok(())
                    }
                    Err(DocError::ChangedOnDisk) => Err(Refusal::ChangedMeanwhile),
                    Err(DocError::Binary | DocError::NotUtf8ReadOnly) => {
                        Err(Refusal::BinaryOnServer)
                    }
                    Err(e) => Err(Refusal::Failed(sanitize(&e.to_string()))),
                }
            }
            Step::Remove {
                abs, seen, current, ..
            } => {
                let at = At::new(c.place, &abs);
                if at.local().is_some() {
                    done.trash = Some((abs, seen));
                    return Ok(());
                }
                self.delete_on_server(fs, &at, &abs, &current)?;
                done.deleted.push(abs);
                Ok(())
            }
        }
    }

    /// Deletes a server file only while it holds `current`, the bytes copied: it is moved
    /// aside under a name no other writer uses, checked there, then deleted. A write that
    /// comes after the move makes a new file at the path, which stays; a moved file that
    /// differs is put back.
    fn delete_on_server(
        &self,
        fs: &PlaceFs,
        at: &At,
        abs: &Path,
        current: &[u8],
    ) -> Result<(), Refusal> {
        let failed = |e: &dyn std::fmt::Display| Refusal::Failed(sanitize(&e.to_string()));
        let aside_path = aside_name(abs);
        let aside = At::new(at.place(), &aside_path);
        match fs.rename(at, &aside) {
            Ok(()) => {}
            Err(FsOpError::NotFound(_)) => return Err(Refusal::ChangedMeanwhile),
            Err(e) => return Err(failed(&e)),
        }
        let put_back = |why: Refusal| match fs.rename(&aside, at) {
            Ok(()) => why,
            Err(_) => Refusal::MovedAside(sanitize(&aside_path.display().to_string())),
        };
        let held = fs.read_bytes(&aside, self.max as u64);
        if !matches!(&held, Ok((bytes, _)) if bytes.as_slice() == current) {
            return Err(put_back(Refusal::ChangedMeanwhile));
        }
        #[cfg(test)]
        if let Some(hook) = &self.before_delete {
            hook(abs);
        }
        match fs.delete(std::slice::from_ref(&aside)).pop() {
            Some((_, Ok(()))) => Ok(()),
            Some((_, Err(e))) => Err(put_back(failed(&e))),
            None => Err(put_back(failed(&"nothing deleted"))),
        }
    }

    fn copy(&self, abs: &Path, bytes: &[u8]) -> Result<PathBuf, Refusal> {
        crate::recovery::write_bytes_copy(
            abs,
            self.root_name.as_deref(),
            self.place_prefix.as_deref(),
            bytes,
            &self.dir,
        )
        .map_err(|e| Refusal::Recovery(sanitize(&e.to_string())))
    }
}

/// A name next to `abs` for a server file being removed: hidden, and unique to this process
/// and moment, so no other writer writes to it.
fn aside_name(abs: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    abs.with_file_name(format!(".vr-ide-revert-{}-{nanos}", std::process::id()))
}

/// Proves that `rel` names a path below the work tree that no link leads away from: plain
/// names only, every folder on the way a real folder or absent, and the file itself no link.
/// Returns the absent folders, outermost first.
fn inside(fs: &PlaceFs, c: &Change, rel: &Path) -> Result<Vec<PathBuf>, Refusal> {
    let mut names = Vec::new();
    for part in rel.components() {
        match part {
            Component::Normal(n) => names.push(n),
            _ => return Err(Refusal::Outside),
        }
    }
    let Some((file, folders)) = names.split_last() else {
        return Err(Refusal::Outside);
    };
    let mut p = c.workdir.clone();
    let mut missing = Vec::new();
    for name in folders {
        p.push(name);
        if !missing.is_empty() {
            missing.push(p.clone());
            continue;
        }
        match kind_of(fs, c, &p)? {
            Kind::Dir => {}
            Kind::Absent => missing.push(p.clone()),
            Kind::Link => return Err(Refusal::Outside),
            Kind::File => return Err(Refusal::LeftToGit),
        }
    }
    p.push(file);
    if missing.is_empty() && kind_of(fs, c, &p)? == Kind::Link {
        return Err(Refusal::LeftToGit);
    }
    Ok(missing)
}

/// What `p` is, a link not followed. On a server place the opened folder and the folders
/// above it are the ones the user opened, and the helper keeps every call inside the opened
/// folder; a path beside it is refused.
fn kind_of(fs: &PlaceFs, c: &Change, p: &Path) -> Result<Kind, Refusal> {
    let failed = |e: &dyn std::fmt::Display| Refusal::Failed(sanitize(&e.to_string()));
    let at = At::new(c.place, p);
    if let Some(l) = at.local() {
        // place: local (a `LocalPath`: `at.local()` above, LOCAL only)
        return match std::fs::symlink_metadata(l.as_path()) {
            Ok(m) if m.file_type().is_symlink() => Ok(Kind::Link),
            // place: local (the metadata of that `LocalPath`, already read)
            Ok(m) if m.is_dir() => Ok(Kind::Dir),
            Ok(_) => Ok(Kind::File),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kind::Absent),
            Err(e) => Err(failed(&e)),
        };
    }
    if c.root.starts_with(p) {
        return Ok(Kind::Dir);
    }
    let Some(parent) = p.parent().filter(|d| d.starts_with(&c.root)) else {
        return Err(Refusal::Outside);
    };
    let nodes = fs
        .children(
            &At::new(c.place, &c.root),
            &At::new(c.place, parent),
            true,
            true,
        )
        .map_err(|e| failed(&e))?;
    Ok(match nodes.iter().find(|n| n.at == at).map(|n| n.kind) {
        None => Kind::Absent,
        Some(NodeKind::Dir) => Kind::Dir,
        Some(NodeKind::File) => Kind::File,
        Some(NodeKind::Symlink(_)) => Kind::Link,
    })
}

/// Makes the absent server folders `dirs`, outermost first, each proved a real folder once
/// made. Folders made for a write that is refused afterwards stay: they hold nothing, and the
/// helper has no remove-if-empty call.
fn make_dirs(fs: &PlaceFs, c: &Change, dirs: &[PathBuf]) -> Result<(), Refusal> {
    for d in dirs {
        let r = fs.create_dir(&At::new(c.place, d));
        // A folder made by another writer meanwhile does as well, if it is a real one.
        match (r, kind_of(fs, c, d)) {
            (_, Ok(Kind::Dir)) => {}
            (Err(e), _) => return Err(Refusal::Failed(sanitize(&e.to_string()))),
            (Ok(()), Ok(_)) => return Err(Refusal::Outside),
            (Ok(()), Err(r)) => return Err(r),
        }
    }
    Ok(())
}

/// The folder of a file of this machine, held open: reached from the work tree one plain
/// name at a time with no link followed (`O_NOFOLLOW`), absent folders made on the way
/// (`mkdirat`). A folder swapped for a link after `inside` is refused here; one swapped after
/// this does not move a write into `dir`.
struct Held {
    // place: guarded (made only by `Held::open`, which `apply` calls after `at.local()`)
    dir: std::fs::File,
    /// The folders made on the way, outermost first: the folder each was made in and its name.
    made: Vec<(std::os::fd::OwnedFd, std::ffi::OsString)>,
}

impl Held {
    /// Called only for a file of this machine: `apply` checks `at.local()` first.
    fn open(c: &Change, abs: &Path) -> Result<Held, Refusal> {
        // place: guarded (types only; the caller's `at.local()` keeps a server work tree away)
        use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
        use rustix::io::Errno;
        let failed = |e: &dyn std::fmt::Display| Refusal::Failed(sanitize(&e.to_string()));
        let rel = abs.strip_prefix(&c.workdir).map_err(|_| Refusal::Outside)?;
        let mut names = Vec::new();
        for part in rel.components() {
            match part {
                Component::Normal(n) => names.push(n),
                _ => return Err(Refusal::Outside),
            }
        }
        let Some((_, folders)) = names.split_last() else {
            return Err(Refusal::Outside);
        };
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let mut held = Held {
            // place: guarded (the work tree of a LOCAL file: the caller checked `at.local()`)
            dir: rustix::fs::openat(CWD, c.workdir.as_path(), flags, Mode::empty())
                .map_err(|e| failed(&e))?
                .into(),
            made: Vec::new(),
        };
        for &name in folders {
            // place: guarded (a folder held by `Held::open`, LOCAL only)
            let below = |dir: &std::fs::File| {
                // place: guarded (a folder held by `Held::open`, LOCAL only)
                rustix::fs::openat(dir, name, flags | OFlags::NOFOLLOW, Mode::empty())
            };
            let opened = match below(&held.dir) {
                Err(Errno::NOENT) => {
                    // place: guarded (a folder held by `Held::open`, LOCAL only)
                    match rustix::fs::mkdirat(&held.dir, name, Mode::from_raw_mode(0o777)) {
                        Ok(()) => match held.dir.try_clone() {
                            Ok(parent) => held.made.push((parent.into(), name.to_owned())),
                            Err(e) => {
                                held.remove_made();
                                return Err(failed(&e));
                            }
                        },
                        // Made by another writer meanwhile: it does as well if it is a real
                        // folder, which the no-follow open below proves.
                        Err(Errno::EXIST) => {}
                        Err(e) => {
                            held.remove_made();
                            return Err(failed(&e));
                        }
                    }
                    below(&held.dir)
                }
                r => r,
            };
            let refusal = match opened {
                Ok(fd) => {
                    held.dir = fd.into();
                    continue;
                }
                Err(Errno::LOOP) => Refusal::Outside,
                // A no-follow folder open of a link fails as "not a folder" too: the entry
                // itself tells a link (outside) from a plain file (left to git).
                Err(Errno::NOTDIR) => {
                    // place: guarded (a folder held by `Held::open`, LOCAL only)
                    match rustix::fs::statat(&held.dir, name, AtFlags::SYMLINK_NOFOLLOW) {
                        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::Symlink => {
                            Refusal::Outside
                        }
                        Ok(_) => Refusal::LeftToGit,
                        Err(e) => failed(&e),
                    }
                }
                Err(e) => failed(&e),
            };
            held.remove_made();
            return Err(refusal);
        }
        Ok(held)
    }

    /// Takes back the folders made on the way, innermost first, while they are empty; each is
    /// removed from the folder it was made in, so no link on the path can redirect it.
    fn remove_made(self) {
        for (parent, name) in self.made.iter().rev() {
            // place: guarded (folders `Held::open` made on this machine, LOCAL only)
            let _ = rustix::fs::unlinkat(parent, name.as_os_str(), rustix::fs::AtFlags::REMOVEDIR);
        }
    }
}

#[derive(Default)]
struct Done {
    copies: Vec<PathBuf>,
    written: Vec<PathBuf>,
    trash: Option<(PathBuf, Seen)>,
    deleted: Vec<PathBuf>,
    failed: Option<(PathBuf, Refusal)>,
}

impl Done {
    fn changed_nothing(&self) -> bool {
        self.written.is_empty() && self.deleted.is_empty() && self.trash.is_none()
    }
}

fn poll_reverts(app: &mut App) {
    let mut answers = Vec::new();
    let view = &mut app.changes;
    let mut i = 0;
    while i < view.reverts.len() {
        match view.reverts[i].1.try_recv() {
            Ok(a) => {
                answers.push(a);
                view.reverts.swap_remove(i);
            }
            Err(TryRecvError::Empty) => i += 1,
            Err(TryRecvError::Disconnected) => {
                view.reverts.swap_remove(i);
            }
        }
    }
    for a in answers {
        finish_revert(app, a.change, a.outcome);
    }
}

/// Applies a revert on the UI thread: the trash move, open tabs, the notice and the list.
fn finish_revert(app: &mut App, change: Change, outcome: Outcome) {
    let path = sanitize(&change.label());
    match outcome {
        Outcome::Same => app.info(app.tf("changes.same", &[("path", &path)])),
        Outcome::Refused(r) => {
            let text = refusal_text(app, r, &path);
            app.warn(text);
        }
        Outcome::Done {
            copies,
            written,
            trash,
            deleted,
            mut failed,
        } => {
            let mut removed = deleted;
            if let Some((p, seen)) = trash {
                match trash_if_seen(app, change.place, &p, &seen) {
                    Ok(()) => removed.push(p),
                    Err(r) => failed = Some((p, r)),
                }
            }
            for p in &written {
                if let Some(i) = find_tab(app, change.place, p) {
                    crate::commands::file::reload_doc(app, i);
                }
            }
            for p in &removed {
                // A tab with unsaved edits stays: its text is the user's.
                if let Some(i) = find_tab(app, change.place, p)
                    && !app.docs[i].is_modified()
                {
                    app.close_doc(i);
                }
            }
            close_diff_of(app, &change);
            let file = copies
                .first()
                .map_or_else(String::new, |f| f.display().to_string());
            let args: [(&str, &dyn std::fmt::Display); 2] = [("path", &path), ("file", &file)];
            match failed {
                // Nothing was changed: the refusal says so.
                Some((_, r)) if written.is_empty() && removed.is_empty() => {
                    let text = refusal_text(app, r, &path);
                    app.warn(text);
                }
                Some((p, r)) => {
                    let left = sanitize(
                        &p.strip_prefix(&change.root)
                            .unwrap_or(&p)
                            .display()
                            .to_string(),
                    );
                    let error = why(app, r, &left);
                    app.warn(app.tf(
                        "changes.partial",
                        &[
                            ("path", &path),
                            ("left", &left),
                            ("error", &error),
                            ("file", &file),
                        ],
                    ));
                }
                None if written.is_empty() => app.info(app.tf("changes.removed", &args)),
                None if copies.is_empty() => app.info(app.tf("changes.restored", &args)),
                None => app.info(app.tf("changes.reverted", &args)),
            }
        }
    }
    refresh(app);
}

/// Moves a file of this machine to the trash while it still is the version `seen`; a newer
/// version stays where it is.
fn trash_if_seen(app: &mut App, place: PlaceId, p: &Path, seen: &Seen) -> Result<(), Refusal> {
    let failed = |e: &dyn std::fmt::Display| Refusal::Failed(sanitize(&e.to_string()));
    let Some(local) = At::new(place, p).local() else {
        return Err(Refusal::LeftToGit);
    };
    // place: local (a `LocalPath`: `At::local` above, LOCAL only)
    let now = vr_core::DiskVersion::of_local(&local).map_err(|e| failed(&e))?;
    if Seen::local(now) != *seen {
        return Err(Refusal::ChangedMeanwhile);
    }
    match app.trash.trash(&[p.to_path_buf()]).pop() {
        Some((_, Err(e))) => Err(failed(&e)),
        _ => Ok(()),
    }
}

/// The notice of a revert that wrote nothing.
fn refusal_text(app: &App, r: Refusal, path: &str) -> String {
    match r {
        Refusal::ListChanged => app.tf("changes.refused_list", &[("path", &path)]),
        Refusal::LeftToGit => app.tf("changes.refused_git", &[("path", &path)]),
        Refusal::Filter => app.tf("changes.refused_filter", &[("path", &path)]),
        Refusal::BinaryOnServer => app.tf("changes.refused_binary", &[("path", &path)]),
        Refusal::TooLarge => app.tf("changes.refused_large", &[("path", &path)]),
        Refusal::ChangedMeanwhile => app.tf("changes.refused_changed", &[("path", &path)]),
        Refusal::Outside => app.tf("changes.refused_outside", &[("path", &path)]),
        Refusal::ModeOnServer => app.tf("changes.refused_mode", &[("path", &path)]),
        Refusal::MovedAside(f) => app.tf("changes.refused_aside", &[("path", &path), ("file", &f)]),
        Refusal::Recovery(e) => app.tf("changes.refused_recovery", &[("error", &e)]),
        Refusal::Failed(e) => app.tf("changes.refused_failed", &[("path", &path), ("error", &e)]),
    }
}

/// Why the path `left` of a partly done revert was left as it is.
fn why(app: &App, r: Refusal, left: &str) -> String {
    match r {
        Refusal::ChangedMeanwhile => app.t("changes.why_changed").to_string(),
        Refusal::MovedAside(f) => app.tf("changes.why_aside", &[("file", &f)]),
        Refusal::Failed(e) | Refusal::Recovery(e) => e,
        r => refusal_text(app, r, left),
    }
}

/// Keys of the focused list. True when the key was taken.
pub fn handle_key(app: &mut App, key: &crossterm::event::KeyEvent) -> bool {
    use crossterm::event::KeyCode;
    if !key.modifiers.is_empty() {
        return false;
    }
    let page = usize::from(app.changes.area.height.saturating_sub(2).max(1));
    let last = app.changes.lines.len().saturating_sub(1);
    let view = &mut app.changes;
    match key.code {
        KeyCode::Up => view.cursor = view.cursor.saturating_sub(1),
        KeyCode::Down => view.cursor = (view.cursor + 1).min(last),
        KeyCode::PageUp => view.cursor = view.cursor.saturating_sub(page),
        KeyCode::PageDown => view.cursor = (view.cursor + page).min(last),
        KeyCode::Home => view.cursor = 0,
        KeyCode::End => view.cursor = last,
        KeyCode::Enter => open(app),
        KeyCode::Char('k') => keep(app),
        KeyCode::Char('r') => revert(app),
        KeyCode::Esc => app.focus = Focus::Editor,
        _ => return false,
    }
    app.dirty = true;
    true
}

/// Plain `k` and `r` in the read-only diff tab. True when the key was taken.
pub fn handle_diff_key(app: &mut App, key: &crossterm::event::KeyEvent) -> bool {
    use crossterm::event::KeyCode;
    if !diff_active(app) || !key.modifiers.is_empty() {
        return false;
    }
    match key.code {
        KeyCode::Char('k') => keep(app),
        KeyCode::Char('r') => revert(app),
        _ => return false,
    }
    app.dirty = true;
    true
}

/// The first Keep or Revert on a diff that came under the keys unasked: names the file shown
/// now and acts on nothing; the next one acts on that file.
fn name_swapped_file(app: &mut App) {
    let Some(d) = app.changes.diff.as_mut() else {
        return;
    };
    d.swapped = false;
    let path = sanitize(&d.change.label());
    app.info(app.tf("changes.swapped", &[("path", &path)]));
}

/// The listed line drawn on screen row `row`; the first row is the panel title.
fn line_at(app: &App, row: u16) -> Option<usize> {
    let dy = row.checked_sub(app.changes.area.y + 1)?;
    Some(app.changes.top + usize::from(dy)).filter(|&i| i < app.changes.lines.len())
}

/// A left click on the row would move the cursor there (and open a file's diff).
pub(crate) fn click_target(app: &App, row: u16) -> bool {
    line_at(app, row).is_some()
}

/// A click on a file row selects it and opens its diff; the wheel scrolls.
pub fn handle_mouse(app: &mut App, ev: &crossterm::event::MouseEvent) {
    use crossterm::event::{MouseButton, MouseEventKind};
    let count = app.changes.lines.len();
    match ev.kind {
        MouseEventKind::ScrollUp => app.changes.top = app.changes.top.saturating_sub(3),
        MouseEventKind::ScrollDown => {
            app.changes.top = (app.changes.top + 3).min(count.saturating_sub(1))
        }
        MouseEventKind::Down(MouseButton::Left) => {
            app.focus = Focus::Changes;
            if let Some(i) = line_at(app, ev.row) {
                app.changes.cursor = i;
                if matches!(app.changes.lines[i], Line::File(_)) {
                    open(app);
                }
            }
        }
        _ => {}
    }
    app.dirty = true;
}
