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
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::layout::Rect;
use vr_core::place::{At, PlaceId};
use vr_core::{DocError, Document};
use vr_fs::{PlaceFs, PlaceSave, Seen};
use vr_git::{DiffKind, FileStatus, HeadKind, Repo, StatusEntry};

use crate::app::{App, Focus};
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
        /// A path of this machine to move to the trash (done on the UI thread).
        trash: Option<PathBuf>,
        /// Paths deleted on a server place.
        deleted: Vec<PathBuf>,
    },
    Refused(Refusal),
}

struct RevertAnswer {
    change: Change,
    outcome: Outcome,
}

/// A test hook run on the revert thread right before the write or the removal.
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
    diff_rx: Option<Receiver<DiffAnswer>>,
    keep_rx: Vec<Receiver<(Key, Option<Seen>)>>,
    reverts: Vec<(Key, Receiver<RevertAnswer>)>,
    #[cfg(test)]
    pub(crate) before_write: Option<BeforeWrite>,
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

/// The thread of a list request: one status per repo (all its listed folders at once), then
/// the version of each kept path that git lists with the same status.
fn read_list(
    id: u64,
    found: Vec<(RootList, Option<Repo>, Option<PlaceFs>)>,
    kept: Vec<(Key, FileStatus)>,
) -> ListAnswer {
    let mut by_repo: Vec<(Repo, Vec<usize>)> = Vec::new();
    for (i, (_, repo, _)) in found.iter().enumerate() {
        let Some(repo) = repo else { continue };
        match by_repo
            .iter_mut()
            .find(|(r, _)| r.workdir() == repo.workdir())
        {
            Some((_, v)) => v.push(i),
            None => by_repo.push((repo.clone(), vec![i])),
        }
    }
    let mut roots: Vec<RootList> = found.iter().map(|(r, _, _)| r.clone()).collect();
    for (repo, idxs) in &by_repo {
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

/// The change the keep and revert commands act on: the diff tab's file while that tab is
/// active and has the keys, else the list's cursor row.
fn target(app: &App) -> Option<Change> {
    if diff_active(app) {
        return app.changes.diff.as_ref().map(|d| d.change.clone());
    }
    app.changes.selected().cloned()
}

/// The diff tab is the active tab and the editor has the keys.
pub fn diff_active(app: &App) -> bool {
    app.focus == Focus::Editor
        && app
            .views
            .get(app.active)
            .is_some_and(|v| v.title == Some(DIFF_TITLE))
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
    let view = &mut app.changes;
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
        None => match read_now(fs, &At::new(c.place, c.abs()), max) {
            Ok(Some(b)) => b,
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

/// The bytes of a file now: `None` when it is absent. A folder or a special file is left to
/// git; a server file that is not text is [`Refusal::BinaryOnServer`].
fn read_now(fs: &PlaceFs, at: &At, max: usize) -> Result<Option<Vec<u8>>, Refusal> {
    if let Some(p) = at.local() {
        let p = p.as_path();
        let meta = match std::fs::symlink_metadata(p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Refusal::Failed(sanitize(&e.to_string()))),
        };
        if !meta.is_file() {
            return Err(Refusal::LeftToGit);
        }
        if meta.len() > max as u64 {
            return Err(Refusal::TooLarge);
        }
        return std::fs::read(p)
            .map(Some)
            .map_err(|e| Refusal::Failed(sanitize(&e.to_string())));
    }
    if fs.is_dir(at) {
        return Err(Refusal::LeftToGit);
    }
    match fs.open_doc(at, 0, false) {
        Ok(doc) => doc
            .to_bytes()
            .map(Some)
            .map_err(|_| Refusal::BinaryOnServer),
        Err(DocError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(DocError::Binary | DocError::NotUtf8ReadOnly) => Err(Refusal::BinaryOnServer),
        Err(e) => Err(Refusal::Failed(sanitize(&e.to_string()))),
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

/// Writes the diff into the diff tab (made when there is none) and shows it.
fn show_diff(app: &mut App, change: Change, body: DiffBody) {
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
    app.changes.diff = Some(DiffShown { change, kinds });
    match app.views.iter().position(|v| v.title == Some(DIFF_TITLE)) {
        Some(i) => {
            app.docs[i] = doc;
            app.views[i].top = 0;
            app.set_active(i);
        }
        None => {
            app.docs.push(doc);
            app.views.push(crate::app::View {
                title: Some(DIFF_TITLE),
                ..Default::default()
            });
            app.set_active(app.docs.len() - 1);
        }
    }
    app.focus = Focus::Editor;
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
    let Some(change) = target(app) else {
        return app.info(app.t("changes.nothing"));
    };
    keep_change(app, change);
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
            let _ = tx.send((key, fs.seen(&at).ok()));
        });
    }
    app.changes.rebuild();
    app.dirty = true;
}

fn poll_keeps(app: &mut App) {
    let view = &mut app.changes;
    let mut i = 0;
    while i < view.keep_rx.len() {
        match view.keep_rx[i].try_recv() {
            Ok((key, seen)) => {
                if let Some(k) = view.kept.get_mut(&key) {
                    k.seen = seen;
                }
                view.keep_rx.swap_remove(i);
            }
            Err(TryRecvError::Empty) => i += 1,
            Err(TryRecvError::Disconnected) => {
                view.keep_rx.swap_remove(i);
            }
        }
    }
}

/// Asks before reverting the target.
pub fn revert(app: &mut App) {
    let Some(change) = target(app) else {
        return app.info(app.t("changes.nothing"));
    };
    ask_revert(app, change);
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
}

impl RevertJob {
    fn run(&self, repo: &Repo, fs: &PlaceFs, c: &Change) -> Outcome {
        self.steps(repo, fs, c).unwrap_or_else(Outcome::Refused)
    }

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
        let mut done = Done::default();
        match &c.status {
            FileStatus::Untracked | FileStatus::Added => {
                if c.missing {
                    return Ok(Outcome::Same);
                }
                self.remove(fs, c, &c.abs(), &mut done)?;
            }
            FileStatus::Renamed { from } => {
                self.restore(repo, fs, c, from, &mut done)?;
                if !c.missing {
                    self.remove(fs, c, &c.abs(), &mut done)?;
                }
            }
            _ => {
                if self.restore(repo, fs, c, &c.rel, &mut done)? {
                    return Ok(Outcome::Same);
                }
            }
        }
        Ok(Outcome::Done {
            copies: done.copies,
            written: done.written,
            trash: done.trash,
            deleted: done.deleted,
        })
    }

    /// Puts the committed content of `rel` back. True when the file holds it already.
    fn restore(
        &self,
        repo: &Repo,
        fs: &PlaceFs,
        c: &Change,
        rel: &Path,
        done: &mut Done,
    ) -> Result<bool, Refusal> {
        let head = match repo.head_blob(rel) {
            Ok(Some(h)) => h,
            Ok(None) => return Err(Refusal::LeftToGit),
            Err(vr_git::GitError::TooLarge { .. }) => return Err(Refusal::TooLarge),
            Err(e) => return Err(Refusal::Failed(sanitize(&e.to_string()))),
        };
        if !matches!(head.kind, HeadKind::File | HeadKind::Executable) {
            return Err(Refusal::LeftToGit);
        }
        let abs = c.workdir.join(rel);
        let at = At::new(c.place, &abs);
        // The version first, then the content: a write in between makes the write refuse.
        let seen = fs
            .seen(&at)
            .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?;
        let current = read_now(fs, &at, self.max)?;
        if current.as_deref() == Some(head.bytes.as_slice()) {
            return Ok(true);
        }
        if current.is_some()
            && repo
                .has_filter(rel)
                .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?
        {
            return Err(Refusal::Filter);
        }
        let local = at.local();
        if local.is_none() && is_binary(&head.bytes) {
            return Err(Refusal::BinaryOnServer);
        }
        if let Some(cur) = &current {
            done.copies.push(self.copy(&abs, cur)?);
        }
        #[cfg(test)]
        if let Some(hook) = &self.before_write {
            hook(&abs);
        }
        let written = match &local {
            Some(p) => match seen.as_local() {
                Some(version) => vr_core::write_bytes_if_seen(p, &head.bytes, version),
                None => Err(DocError::NotLocal),
            },
            // A document without a path of its own: the server compares `seen` with the
            // version at `at` only.
            None => {
                Document::from_bytes(Path::new(""), head.bytes.clone(), 0).and_then(|mut doc| {
                    fs.save_doc(&mut doc, PlaceSave::AsSeen(&at, &seen))
                        .map(|_| ())
                })
            }
        };
        match written {
            Ok(()) => {
                done.written.push(abs);
                Ok(false)
            }
            Err(DocError::ChangedOnDisk) => Err(Refusal::ChangedMeanwhile),
            Err(DocError::Binary | DocError::NotUtf8ReadOnly) => Err(Refusal::BinaryOnServer),
            Err(e) => Err(Refusal::Failed(sanitize(&e.to_string()))),
        }
    }

    /// Keeps a copy of a path the last commit does not hold, then removes it: to the trash on
    /// this machine (by the UI thread); deleted on a server while its version is the one copied.
    fn remove(&self, fs: &PlaceFs, c: &Change, abs: &Path, done: &mut Done) -> Result<(), Refusal> {
        let at = At::new(c.place, abs);
        let seen = fs
            .seen(&at)
            .map_err(|e| Refusal::Failed(sanitize(&e.to_string())))?;
        let Some(current) = read_now(fs, &at, self.max)? else {
            return Ok(());
        };
        done.copies.push(self.copy(abs, &current)?);
        #[cfg(test)]
        if let Some(hook) = &self.before_write {
            hook(abs);
        }
        if at.local().is_some() {
            done.trash = Some(abs.to_path_buf());
            return Ok(());
        }
        if fs.seen(&at).ok().as_ref() != Some(&seen) {
            return Err(Refusal::ChangedMeanwhile);
        }
        match fs.delete(std::slice::from_ref(&at)).pop() {
            Some((_, Ok(()))) => {
                done.deleted.push(abs.to_path_buf());
                Ok(())
            }
            Some((_, Err(e))) => Err(Refusal::Failed(sanitize(&e.to_string()))),
            None => Err(Refusal::Failed("nothing deleted".into())),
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

#[derive(Default)]
struct Done {
    copies: Vec<PathBuf>,
    written: Vec<PathBuf>,
    trash: Option<PathBuf>,
    deleted: Vec<PathBuf>,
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
        Outcome::Same => {
            keep_change(app, change);
            app.info(app.tf("changes.same", &[("path", &path)]));
        }
        Outcome::Refused(r) => {
            let text = match r {
                Refusal::ListChanged => app.tf("changes.refused_list", &[("path", &path)]),
                Refusal::LeftToGit => app.tf("changes.refused_git", &[("path", &path)]),
                Refusal::Filter => app.tf("changes.refused_filter", &[("path", &path)]),
                Refusal::BinaryOnServer => app.tf("changes.refused_binary", &[("path", &path)]),
                Refusal::TooLarge => app.tf("changes.refused_large", &[("path", &path)]),
                Refusal::ChangedMeanwhile => app.tf("changes.refused_changed", &[("path", &path)]),
                Refusal::Recovery(e) => app.tf("changes.refused_recovery", &[("error", &e)]),
                Refusal::Failed(e) => {
                    app.tf("changes.refused_failed", &[("path", &path), ("error", &e)])
                }
            };
            app.warn(text);
        }
        Outcome::Done {
            copies,
            written,
            trash,
            deleted,
        } => {
            let mut removed = deleted;
            if let Some(p) = trash {
                match app.trash.trash(std::slice::from_ref(&p)).pop() {
                    Some((_, Ok(()))) => removed.push(p),
                    Some((_, Err(e))) => {
                        let e = sanitize(&e.to_string());
                        app.warn(
                            app.tf("changes.refused_failed", &[("path", &path), ("error", &e)]),
                        );
                    }
                    None => {}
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
            if app
                .changes
                .diff
                .as_ref()
                .is_some_and(|d| d.change.key() == change.key())
                && let Some(i) = app.views.iter().position(|v| v.title == Some(DIFF_TITLE))
            {
                app.close_doc(i);
                app.changes.diff = None;
            }
            let file = copies
                .first()
                .map_or_else(String::new, |f| f.display().to_string());
            let args: [(&str, &dyn std::fmt::Display); 2] = [("path", &path), ("file", &file)];
            let text = if written.is_empty() {
                app.tf("changes.removed", &args)
            } else {
                app.tf("changes.reverted", &args)
            };
            app.info(text);
        }
    }
    refresh(app);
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

/// A click on a file row selects it and opens its diff; the wheel scrolls.
pub fn handle_mouse(app: &mut App, ev: &crossterm::event::MouseEvent) {
    use crossterm::event::{MouseButton, MouseEventKind};
    let area = app.changes.area;
    let count = app.changes.lines.len();
    match ev.kind {
        MouseEventKind::ScrollUp => app.changes.top = app.changes.top.saturating_sub(3),
        MouseEventKind::ScrollDown => {
            app.changes.top = (app.changes.top + 3).min(count.saturating_sub(1))
        }
        MouseEventKind::Down(MouseButton::Left) => {
            app.focus = Focus::Changes;
            // Row 0 is the panel title.
            let Some(dy) = ev.row.checked_sub(area.y + 1) else {
                return;
            };
            let i = app.changes.top + usize::from(dy);
            if i < count {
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
