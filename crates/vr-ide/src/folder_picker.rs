//! Folder picker popup state (AC-8, D5): browse folders from inside the IDE and pick one.
//!
//! The picker knows nothing about workspaces. Its owner opens it, feeds it keys, pastes and
//! mouse events, draws it with [`crate::ui::folder_picker::render`] and turns the
//! [`PickOutcome`] into an action (open the folder as the workspace, add it as a root, …).
//!
//! Folders are read on their own thread ([`FolderPicker::poll`] picks the answer up): a local
//! disk answers within [`LOAD_WAIT`] so the list shows at once, while a hung mount or a huge
//! folder leaves the UI responsive with a "reading…" row.
//!
//! Built-in keys (popup only, like the palette's): Up/Down/PageUp/PageDown move, Enter goes
//! into the highlighted folder (or to a typed path), Backspace on an empty input goes up,
//! typing filters, ctrl+o picks the current folder, ctrl+t shows hidden folders, Esc cancels.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::i18n::{t, tf};
use crate::ui::dialog::LineInput;

/// How long a key waits on the UI thread for a folder's listing before showing "reading…".
pub const LOAD_WAIT: Duration = Duration::from_millis(150);
/// Entries read from one folder at most (files included); the rest is left out with a notice.
pub const READ_LIMIT: usize = 20_000;
/// Folder reads running at once (a hung mount keeps its reader thread); more are refused.
pub const MAX_READS: usize = 4;
/// Two clicks on the same row within this time go into it.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Rows one wheel notch moves.
pub const WHEEL_STEP: usize = 3;
/// Title used when the owner gives none.
pub const DEFAULT_TITLE: &str = "Open Folder";

/// What the owner does with a pick (`App.folder_picker` holds it beside the picker). One
/// variant per use; add yours and its arm in `App::answer_folder_picker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickFor {
    /// Welcome "Add workspace" (shift+f1): the folder is added as one more root (`/ws add`
    /// rules, D-WS2-1); nothing is replaced or closed.
    AddWorkspace,
    /// The AI picker's `+ Add folder…` (AC-8): the folder is added to `place` (`/ws add`
    /// rules), then a New session of `tool` on `account` starts there.
    AiAddFolder {
        tool: String,
        account: Option<String>,
        place: vr_core::place::PlaceId,
    },
    /// Add Folder on SSH place `.0` (R28e): the server folder picked is added to that place's
    /// section, checked by its helper.
    AddFolder(vr_core::place::PlaceId),
    /// Open on SSH place `.0`: the server folder picked becomes that place's only folder.
    OpenServerFolder(vr_core::place::PlaceId),
    /// The SSH connect (R28, AC-R5): a folder of the server, read through the helper; picking
    /// opens it as the window's remote workspace, Esc ends the connect.
    RemoteConnect,
}

/// Counts a reader thread as running until it ends.
struct InFlight(Arc<AtomicUsize>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What a key, click or paste did to the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOutcome {
    /// Still open (moved, typed, went into a folder, ignored).
    Pending,
    /// "Open this folder": the folder shown (or the typed path). Not checked here; the owner
    /// applies its own rules (`/ws open`, `/ws add`) and reports what it refuses.
    Picked(PathBuf),
    /// Esc or the Cancel button.
    Cancelled,
}

/// One sub-folder of the folder shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name on disk (may not be UTF-8).
    pub name: OsString,
    /// The name as shown: lossy UTF-8, control characters made safe.
    pub label: String,
}

impl Entry {
    pub fn new(name: impl Into<OsString>) -> Entry {
        let name = name.into();
        let label = crate::ui::safe_text::sanitize(&name.to_string_lossy());
        Entry { name, label }
    }

    pub fn hidden(&self) -> bool {
        self.label.starts_with('.')
    }
}

/// What a folder read gave: the sub-folders sorted, and whether [`READ_LIMIT`] cut the read.
pub type ReadResult = Result<(Vec<Entry>, bool), String>;

/// Reads one folder (runs on the picker's thread). Tests inject slow or fake readers.
pub type Reader = Arc<dyn Fn(&Path) -> ReadResult + Send + Sync>;

/// The listing of the folder shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    Loading,
    Ready { entries: Vec<Entry>, capped: bool },
    Failed(String),
}

/// How a notice row is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// "reading…", "no sub-folders".
    Dim,
    /// The folder cannot be read.
    Error,
}

/// One row of the list as drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// `..`: the parent folder.
    Up,
    /// A sub-folder, by index into the listing's entries.
    Folder(usize),
    /// A line that is not a folder (cannot be selected).
    Notice(String, NoticeKind),
    /// What Enter does with the typed path (not selectable).
    GoTo(PathBuf),
}

impl Row {
    fn selectable(&self) -> bool {
        matches!(self, Row::Up | Row::Folder(_))
    }
}

/// Screen areas of the last frame (mouse hit tests). Set by the renderer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Geometry {
    /// The whole popup.
    pub popup: Rect,
    /// The list rows; row `i` of it shows `Row` number `top + i`.
    pub list: Rect,
    pub open_button: Rect,
    pub cancel_button: Rect,
    pub hidden_toggle: Rect,
}

pub struct FolderPicker {
    title: String,
    /// The pick is added to the workspace (Add Folder): the confirm button says so (QC R28e).
    adds: bool,
    /// The folder shown (absolute, lexically normalised).
    dir: PathBuf,
    /// Where `~` points.
    home: PathBuf,
    show_hidden: bool,
    /// Typed text: a filter, or a path when it starts with `/` or `~` or holds a `/`.
    pub input: LineInput,
    listing: Listing,
    /// Index into [`FolderPicker::rows`].
    pub selected: usize,
    /// First row drawn (kept by the renderer so the selection stays visible).
    pub top: usize,
    /// Set by the renderer.
    pub geometry: Geometry,
    /// Language of the notices; set by the renderer each frame.
    pub lang: crate::i18n::Lang,
    reader: Reader,
    wait: Duration,
    /// Bumped per read: an answer for an older read is dropped.
    generation: u64,
    job: Option<Receiver<(u64, ReadResult)>>,
    /// The folder `job` reads.
    job_dir: Option<PathBuf>,
    /// Reader threads still running (a hung mount keeps its thread).
    in_flight: Arc<AtomicUsize>,
    /// After a read, highlight this folder (the one just left by going up).
    prefer: Option<OsString>,
    last_click: Option<(Instant, usize)>,
}

impl std::fmt::Debug for FolderPicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderPicker")
            .field("title", &self.title)
            .field("dir", &self.dir)
            .field("show_hidden", &self.show_hidden)
            .field("input", &self.input)
            .field("listing", &self.listing)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

/// Where the picker starts: the parent of the active workspace folder when there is one
/// (its siblings are the likely picks), else the home folder.
pub fn start_dir(home: &Path, active_root: Option<&Path>) -> PathBuf {
    match active_root {
        Some(root) => root.parent().unwrap_or(root).to_path_buf(),
        None => home.to_path_buf(),
    }
}

/// The default reader: the sub-folders of `dir` (links to folders included), sorted by name
/// ignoring case. Nothing under one of `private` is listed, not even names (SEC-16).
pub fn read_folders(dir: &Path, private: &[PathBuf]) -> ReadResult {
    if !private.is_empty()
        // place: guarded (the local picker opens in a local window only)
        && let Ok(real) = dir.canonicalize()
        && private.iter().any(|p| {
            // place: guarded (the local picker opens in a local window only)
            p.canonicalize()
                .is_ok_and(|p| real == p || real.starts_with(&p))
        })
    {
        return Err("private folder: not listed".into());
    }
    // place: guarded (the local picker opens in a local window only)
    let rd = std::fs::read_dir(dir).map_err(|e| describe(&e))?;
    let mut entries = Vec::new();
    let mut capped = false;
    for (seen, e) in rd.enumerate() {
        if seen == READ_LIMIT {
            capped = true;
            break;
        }
        let Ok(e) = e else { continue };
        let Ok(kind) = e.file_type() else { continue };
        // Only a link costs a stat: it lists like what it points to.
        let is_dir = if kind.is_symlink() {
            // place: guarded (the local picker opens in a local window only)
            std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir())
        } else {
            // place: guarded (the local picker opens in a local window only)
            kind.is_dir()
        };
        if is_dir {
            entries.push(Entry::new(e.file_name()));
        }
    }
    sort(&mut entries);
    Ok((entries, capped))
}

/// The folders of a listing another reader got as `(name, is a folder)` (the server's, R28),
/// cut at [`READ_LIMIT`] and sorted like [`read_folders`].
pub fn folders_of(list: Vec<(OsString, bool)>) -> (Vec<Entry>, bool) {
    let mut entries: Vec<Entry> = list
        .into_iter()
        .filter(|(_, dir)| *dir)
        .map(|(name, _)| Entry::new(name))
        .collect();
    let capped = entries.len() > READ_LIMIT;
    entries.truncate(READ_LIMIT);
    sort(&mut entries);
    (entries, capped)
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// A read error in a few words.
fn describe(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::PermissionDenied => "cannot read: permission denied".into(),
        ErrorKind::NotFound => "no such folder".into(),
        ErrorKind::NotADirectory => "not a folder".into(),
        _ => format!("cannot read: {e}"),
    }
}

impl FolderPicker {
    /// A picker showing `start` (see [`start_dir`]); `home` is where `~` points. Folders are
    /// read with [`read_folders`]; nothing under `private` is listed.
    pub fn new(start: &Path, home: &Path, private: Vec<PathBuf>) -> FolderPicker {
        let reader: Reader = Arc::new(move |dir: &Path| read_folders(dir, &private));
        FolderPicker::with_reader(start, home, reader, LOAD_WAIT)
    }

    /// [`FolderPicker::new`] with another reader and wait (tests: slow or fake folders).
    pub fn with_reader(start: &Path, home: &Path, reader: Reader, wait: Duration) -> FolderPicker {
        let home = crate::workspace::normalize(home);
        let start = if start.is_absolute() {
            crate::workspace::normalize(start)
        } else {
            home.join(start)
        };
        let mut p = FolderPicker {
            title: DEFAULT_TITLE.to_string(),
            adds: false,
            dir: start.clone(),
            home,
            show_hidden: false,
            input: LineInput::default(),
            listing: Listing::Loading,
            selected: 0,
            top: 0,
            geometry: Geometry::default(),
            lang: crate::i18n::Lang::default(),
            reader,
            wait,
            generation: 0,
            job: None,
            job_dir: None,
            in_flight: Arc::default(),
            prefer: None,
            last_click: None,
        };
        p.go_to(start, None);
        p
    }

    /// The popup's title (what picking does: "Add Workspace", "Add Folder").
    pub fn titled(mut self, title: impl Into<String>) -> FolderPicker {
        self.title = title.into();
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// `adds`: the pick is added to the workspace, so the confirm button reads "Add this
    /// folder" instead of "Open this folder".
    pub fn adding(mut self, adds: bool) -> FolderPicker {
        self.adds = adds;
        self
    }

    pub fn adds(&self) -> bool {
        self.adds
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    /// The typed path, resolved (`~` expanded, relative to the folder shown), when the input
    /// holds a path rather than a filter: `~`, or text with a `/` (`~user` is not expanded).
    pub fn typed_path(&self) -> Option<PathBuf> {
        let t = self.input.text().trim();
        if t != "~" && !t.contains('/') {
            return None;
        }
        let p = if t == "~" {
            self.home.clone()
        } else if let Some(rest) = t.strip_prefix("~/") {
            self.home.join(rest)
        } else if t.starts_with('/') {
            PathBuf::from(t)
        } else {
            self.dir.join(t)
        };
        Some(crate::workspace::normalize(&p))
    }

    /// The filter text (empty while a path is typed).
    fn filter(&self) -> &str {
        if self.typed_path().is_some() {
            ""
        } else {
            self.input.text()
        }
    }

    /// A read error as shown: the reader's English text (a log-safe string) mapped to its entry.
    fn error_text(&self, e: &str) -> String {
        let lang = self.lang;
        match e {
            "private folder: not listed" => t(lang, "picker.err_private").into(),
            "cannot read: permission denied" => t(lang, "picker.err_denied").into(),
            "no such folder" => t(lang, "picker.err_not_found").into(),
            "not a folder" => t(lang, "picker.err_not_dir").into(),
            "too many folder reads are stuck; wait or go elsewhere" => {
                t(lang, "picker.err_stuck").into()
            }
            "the folder read stopped" => t(lang, "picker.err_stopped").into(),
            _ => match e.strip_prefix("cannot read: ") {
                Some(rest) => tf(lang, "picker.err_read", &[("error", &rest)]),
                None => match e.strip_prefix("cannot start a thread: ") {
                    Some(rest) => tf(lang, "picker.err_thread", &[("error", &rest)]),
                    None => e.to_string(),
                },
            },
        }
    }

    /// The rows as drawn: `..`, the matching sub-folders, or a notice.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        if let Some(p) = self.typed_path() {
            rows.push(Row::GoTo(p));
            return rows;
        }
        let filter = self.filter().to_lowercase();
        if filter.is_empty() && self.dir.parent().is_some() {
            rows.push(Row::Up);
        }
        match &self.listing {
            Listing::Loading => rows.push(Row::Notice(
                t(self.lang, "picker.reading").into(),
                NoticeKind::Dim,
            )),
            Listing::Failed(e) => rows.push(Row::Notice(self.error_text(e), NoticeKind::Error)),
            Listing::Ready { entries, capped } => {
                // A typed dot asks for hidden folders, as in a shell.
                let hidden = self.show_hidden || filter.starts_with('.');
                let before = rows.len();
                rows.extend(
                    entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| hidden || !e.hidden())
                        .filter(|(_, e)| {
                            filter.is_empty() || e.label.to_lowercase().contains(&filter)
                        })
                        .map(|(i, _)| Row::Folder(i)),
                );
                if rows.len() == before {
                    let text = if !filter.is_empty() {
                        tf(
                            self.lang,
                            "picker.no_match",
                            &[("text", &self.input.text())],
                        )
                    } else if entries.is_empty() {
                        t(self.lang, "picker.no_subfolders").to_string()
                    } else {
                        t(self.lang, "picker.only_hidden").to_string()
                    };
                    rows.push(Row::Notice(text, NoticeKind::Dim));
                }
                if *capped {
                    rows.push(Row::Notice(
                        tf(self.lang, "picker.first_n", &[("n", &READ_LIMIT)]),
                        NoticeKind::Dim,
                    ));
                }
            }
        }
        rows
    }

    /// A path for display: under home as `~/…`, made safe.
    pub fn tilde(&self, p: &Path) -> String {
        let shown = match p.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => p.display().to_string(),
        };
        crate::ui::safe_text::sanitize(&shown)
    }

    /// The entry a `Row::Folder` names.
    pub fn entry(&self, i: usize) -> Option<&Entry> {
        match &self.listing {
            Listing::Ready { entries, .. } => entries.get(i),
            _ => None,
        }
    }

    /// Shows `dir` and starts reading it; waits up to the picker's wait for the answer.
    fn go_to(&mut self, dir: PathBuf, prefer: Option<OsString>) {
        self.dir = dir;
        self.listing = Listing::Loading;
        self.prefer = prefer;
        self.selected = usize::MAX;
        self.top = 0;
        self.last_click = None;
        // The folder is already being read: wait on that read, never start a second one.
        let rx = match self.job.take() {
            Some(rx) if self.job_dir.as_deref() == Some(self.dir.as_path()) => rx,
            _ => {
                if self.in_flight.load(Ordering::SeqCst) >= MAX_READS {
                    self.job = None;
                    self.listing = Listing::Failed(
                        "too many folder reads are stuck; wait or go elsewhere".into(),
                    );
                    return;
                }
                self.generation += 1;
                let generation = self.generation;
                let (tx, rx) = mpsc::channel();
                let reader = Arc::clone(&self.reader);
                let path = self.dir.clone();
                self.in_flight.fetch_add(1, Ordering::SeqCst);
                let guard = InFlight(Arc::clone(&self.in_flight));
                let spawned = std::thread::Builder::new()
                    .name("vr-folder-picker".into())
                    .spawn(move || {
                        let _guard = guard;
                        let _ = tx.send((generation, reader(&path)));
                    });
                if let Err(e) = spawned {
                    self.job = None;
                    self.listing = Listing::Failed(format!("cannot start a thread: {e}"));
                    return;
                }
                self.job_dir = Some(self.dir.clone());
                rx
            }
        };
        match rx.recv_timeout(self.wait) {
            Ok((g, r)) => {
                self.job = None;
                self.apply(g, r);
            }
            Err(RecvTimeoutError::Timeout) => self.job = Some(rx),
            Err(RecvTimeoutError::Disconnected) => {
                self.job = None;
                self.listing = Listing::Failed("the folder read stopped".into());
            }
        }
        self.fix_selection();
    }

    fn apply(&mut self, generation: u64, result: ReadResult) {
        if generation != self.generation {
            return;
        }
        self.listing = match result {
            Ok((entries, capped)) => Listing::Ready { entries, capped },
            Err(e) => Listing::Failed(e),
        };
        let prefer = self.prefer.take();
        self.selected = usize::MAX;
        self.fix_selection();
        if let Some(name) = prefer {
            let rows = self.rows();
            if let Some(i) = rows.iter().position(
                |r| matches!(r, Row::Folder(i) if self.entry(*i).is_some_and(|e| e.name == name)),
            ) {
                self.selected = i;
            }
        }
    }

    /// Picks up a listing that outlasted the wait (event loop; never blocks). True when the
    /// picker changed and needs a redraw.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.job else {
            return false;
        };
        match rx.try_recv() {
            Ok((g, r)) => {
                self.job = None;
                self.apply(g, r);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.listing = Listing::Failed("the folder read stopped".into());
                true
            }
        }
    }

    /// Reader threads still running, answered or not.
    pub fn reads_in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// Whether a read is still under way.
    pub fn loading(&self) -> bool {
        self.job.is_some()
    }

    /// Keeps the selection on a selectable row: the first folder while filtering, else the
    /// first row after `..` when there is one.
    fn fix_selection(&mut self) {
        let rows = self.rows();
        if rows.get(self.selected).is_some_and(Row::selectable) {
            return;
        }
        self.selected = rows
            .iter()
            .position(|r| matches!(r, Row::Folder(_)))
            .or_else(|| rows.iter().position(Row::selectable))
            .unwrap_or(0);
    }

    /// After the input changed: the first match is highlighted.
    fn input_changed(&mut self) {
        self.selected = usize::MAX;
        self.top = 0;
        self.fix_selection();
    }

    fn go_up(&mut self) {
        if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
            let from = self.dir.file_name().map(OsString::from);
            self.input.set("");
            self.go_to(parent, from);
        }
    }

    fn go_into(&mut self, i: usize) {
        if let Some(name) = self.entry(i).map(|e| e.name.clone()) {
            let dir = self.dir.join(name);
            self.input.set("");
            self.go_to(dir, None);
        }
    }

    /// Enter, or a double click: go into the highlighted row (or to the typed path).
    fn activate(&mut self) {
        if let Some(p) = self.typed_path() {
            self.input.set("");
            self.go_to(p, None);
            return;
        }
        match self.rows().get(self.selected) {
            Some(Row::Up) => self.go_up(),
            Some(Row::Folder(i)) => self.go_into(*i),
            _ => {}
        }
    }

    /// What "Open this folder" picks: the typed path, else the folder shown.
    pub fn pick(&self) -> PathBuf {
        self.typed_path().unwrap_or_else(|| self.dir.clone())
    }

    pub fn toggle_hidden(&mut self) {
        let keep = match self.rows().get(self.selected) {
            Some(Row::Folder(i)) => self.entry(*i).map(|e| e.name.clone()),
            _ => None,
        };
        self.show_hidden = !self.show_hidden;
        self.selected = usize::MAX;
        self.fix_selection();
        if let Some(name) = keep {
            let rows = self.rows();
            if let Some(i) = rows.iter().position(
                |r| matches!(r, Row::Folder(i) if self.entry(*i).is_some_and(|e| e.name == name)),
            ) {
                self.selected = i;
            }
        }
    }

    /// Moves the highlight by `delta` selectable rows (clamped).
    fn move_by(&mut self, delta: isize) {
        let rows = self.rows();
        let sel: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].selectable()).collect();
        if sel.is_empty() {
            return;
        }
        let at = sel.iter().position(|&i| i == self.selected).unwrap_or(0) as isize;
        let to = (at + delta).clamp(0, sel.len() as isize - 1) as usize;
        self.selected = sel[to];
    }

    /// Rows a page key moves (the list's height in the last frame).
    fn page(&self) -> isize {
        match self.geometry.list.height {
            // Not drawn yet: a typical list height.
            0 => 10,
            h => h as isize,
        }
    }

    pub fn handle_key(&mut self, key: &KeyEvent) -> PickOutcome {
        if key.kind == KeyEventKind::Release {
            return PickOutcome::Pending;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return PickOutcome::Cancelled,
            KeyCode::Char('o') if ctrl => return PickOutcome::Picked(self.pick()),
            KeyCode::Char('t') if ctrl => self.toggle_hidden(),
            // The key that opened the popup may still be held: auto-repeat never goes in.
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => {}
            KeyCode::Enter => self.activate(),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Down => self.move_by(1),
            KeyCode::PageUp => self.move_by(-self.page()),
            KeyCode::PageDown => self.move_by(self.page()),
            KeyCode::Backspace if self.input.text().is_empty() && !ctrl => self.go_up(),
            _ => {
                let before = self.input.text().to_string();
                if self.input.handle_key(key) && self.input.text() != before {
                    self.input_changed();
                }
            }
        }
        PickOutcome::Pending
    }

    /// Pasted text goes into the input (a pasted path: Enter goes there, ctrl+o picks it).
    pub fn handle_paste(&mut self, text: &str) {
        self.input.insert_str(text.trim_end_matches(['\n', '\r']));
        self.input_changed();
    }

    pub fn handle_mouse(&mut self, ev: &MouseEvent) -> PickOutcome {
        self.handle_mouse_at(ev, Instant::now())
    }

    /// [`FolderPicker::handle_mouse`] with the clock given (double click).
    pub fn handle_mouse_at(&mut self, ev: &MouseEvent, now: Instant) -> PickOutcome {
        let g = self.geometry;
        let at = |r: Rect| contains(r, ev.column, ev.row);
        match ev.kind {
            MouseEventKind::ScrollDown if at(g.popup) => self.move_by(WHEEL_STEP as isize),
            MouseEventKind::ScrollUp if at(g.popup) => self.move_by(-(WHEEL_STEP as isize)),
            MouseEventKind::Down(MouseButton::Left) => {
                if at(g.open_button) {
                    return PickOutcome::Picked(self.pick());
                }
                if at(g.cancel_button) {
                    return PickOutcome::Cancelled;
                }
                if at(g.hidden_toggle) {
                    self.toggle_hidden();
                    return PickOutcome::Pending;
                }
                if at(g.list) {
                    let i = self.top + usize::from(ev.row - g.list.y);
                    if !self.rows().get(i).is_some_and(Row::selectable) {
                        return PickOutcome::Pending;
                    }
                    let double = self
                        .last_click
                        .is_some_and(|(t, row)| row == i && now.duration_since(t) <= DOUBLE_CLICK);
                    self.selected = i;
                    if double {
                        self.last_click = None;
                        self.activate();
                    } else {
                        self.last_click = Some((now, i));
                    }
                }
            }
            _ => {}
        }
        PickOutcome::Pending
    }
}

fn contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;

    use super::*;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn typed(p: &mut FolderPicker, s: &str) {
        for c in s.chars() {
            p.handle_key(&k(KeyCode::Char(c)));
        }
    }

    /// Labels of the folder rows (`..` as "..").
    fn names(p: &FolderPicker) -> Vec<String> {
        p.rows()
            .iter()
            .filter_map(|r| match r {
                Row::Up => Some("..".to_string()),
                Row::Folder(i) => Some(p.entry(*i).unwrap().label.clone()),
                Row::Notice(..) | Row::GoTo(_) => None,
            })
            .collect()
    }

    fn selected_name(p: &FolderPicker) -> String {
        match &p.rows()[p.selected] {
            Row::Up => "..".into(),
            Row::Folder(i) => p.entry(*i).unwrap().label.clone(),
            Row::Notice(t, _) => format!("notice: {t}"),
            Row::GoTo(p) => format!("go to: {}", p.display()),
        }
    }

    fn notices(p: &FolderPicker) -> Vec<(String, NoticeKind)> {
        p.rows()
            .into_iter()
            .filter_map(|r| match r {
                Row::Notice(t, k) => Some((t, k)),
                _ => None,
            })
            .collect()
    }

    /// home/{DEV/{beta,Alpha,.git,gamma},notes.txt,.config}
    fn tree() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        for p in [
            "DEV/beta",
            "DEV/Alpha",
            "DEV/.git",
            "DEV/gamma/src",
            ".config",
        ] {
            fs::create_dir_all(home.join(p)).unwrap();
        }
        fs::write(home.join("DEV/notes.txt"), "x").unwrap();
        fs::write(home.join("file.txt"), "x").unwrap();
        (d, home)
    }

    fn picker(home: &Path, start: &Path) -> FolderPicker {
        FolderPicker::new(start, home, Vec::new())
    }

    #[test]
    fn folder_picker_starts_in_home_or_the_parent_of_the_active_root() {
        let home = Path::new("/home/u");
        assert_eq!(start_dir(home, None), home);
        assert_eq!(
            start_dir(home, Some(Path::new("/home/u/DEV/shop"))),
            Path::new("/home/u/DEV")
        );
        assert_eq!(start_dir(home, Some(Path::new("/"))), Path::new("/"));
    }

    #[test]
    fn folder_picker_lists_sorted_sub_folders_hidden_behind_a_toggle() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        assert_eq!(p.dir(), home.join("DEV"));
        // Files are not listed; names sorted ignoring case; `..` first; first folder selected.
        assert_eq!(names(&p), ["..", "Alpha", "beta", "gamma"]);
        assert_eq!(selected_name(&p), "Alpha");
        assert_eq!(p.handle_key(&ctrl('t')), PickOutcome::Pending);
        assert!(p.show_hidden());
        assert_eq!(names(&p), ["..", ".git", "Alpha", "beta", "gamma"]);
        assert_eq!(
            selected_name(&p),
            "Alpha",
            "the highlight stays on its folder"
        );
        p.handle_key(&ctrl('t'));
        assert_eq!(names(&p), ["..", "Alpha", "beta", "gamma"]);
        // A typed dot shows hidden folders without the toggle.
        typed(&mut p, ".g");
        assert_eq!(names(&p), [".git"]);
    }

    #[test]
    fn folder_picker_enter_goes_in_and_backspace_or_dotdot_goes_up() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        p.handle_key(&k(KeyCode::Down));
        p.handle_key(&k(KeyCode::Down));
        assert_eq!(selected_name(&p), "gamma");
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(p.dir(), home.join("DEV/gamma"));
        assert_eq!(names(&p), ["..", "src"]);
        // Backspace on an empty input goes up and highlights the folder just left.
        p.handle_key(&k(KeyCode::Backspace));
        assert_eq!(p.dir(), home.join("DEV"));
        assert_eq!(selected_name(&p), "gamma");
        // The `..` row goes up too.
        p.handle_key(&k(KeyCode::PageUp));
        assert_eq!(selected_name(&p), "..");
        p.handle_key(&k(KeyCode::Up));
        assert_eq!(selected_name(&p), "..", "clamped at the top");
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(p.dir(), home);
        assert_eq!(selected_name(&p), "DEV");
        // A held Enter (auto-repeat) never goes in.
        let mut held = k(KeyCode::Enter);
        held.kind = KeyEventKind::Repeat;
        p.handle_key(&held);
        assert_eq!(p.dir(), home);
        // At the file-system root there is no `..` and Backspace does nothing.
        let mut r = picker(&home, Path::new("/"));
        assert!(!names(&r).contains(&"..".to_string()));
        r.handle_key(&k(KeyCode::Backspace));
        assert_eq!(r.dir(), Path::new("/"));
    }

    #[test]
    fn folder_picker_typing_filters_and_enter_takes_the_top_match() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        typed(&mut p, "A");
        // Case-insensitive substring; no `..` while filtering.
        assert_eq!(names(&p), ["Alpha", "beta", "gamma"]);
        typed(&mut p, "m");
        assert_eq!(names(&p), ["gamma"]);
        assert_eq!(selected_name(&p), "gamma");
        typed(&mut p, "x");
        assert_eq!(names(&p), Vec::<String>::new());
        assert_eq!(
            notices(&p),
            [("no folder matches “Amx”".to_string(), NoticeKind::Dim)]
        );
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(p.dir(), home.join("DEV"), "Enter on no match does nothing");
        p.handle_key(&k(KeyCode::Backspace));
        assert_eq!(
            p.dir(),
            home.join("DEV"),
            "Backspace edits a non-empty input"
        );
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(p.dir(), home.join("DEV/gamma"));
        assert_eq!(p.input.text(), "", "going in clears the filter");
    }

    #[test]
    fn folder_picker_typed_or_pasted_path_with_tilde() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        typed(&mut p, "~/DEV/gamma/");
        assert_eq!(p.typed_path(), Some(home.join("DEV/gamma")));
        assert_eq!(p.rows(), [Row::GoTo(home.join("DEV/gamma"))]);
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(p.dir(), home.join("DEV/gamma"));
        assert_eq!(p.input.text(), "");
        // A pasted absolute path (with its line break) is picked as typed by ctrl+o.
        let abs = home.join("DEV/beta");
        p.handle_paste(&format!("{}\n", abs.display()));
        assert_eq!(p.handle_key(&ctrl('o')), PickOutcome::Picked(abs));
        // Relative paths are under the folder shown; `..` is resolved lexically.
        p.input.set("");
        typed(&mut p, "src/../src");
        assert_eq!(p.typed_path(), Some(home.join("DEV/gamma/src")));
        p.input.set("~");
        assert_eq!(p.typed_path(), Some(home.clone()));
        p.input.set("~other");
        assert_eq!(p.typed_path(), None, "~user is a filter, not expanded");
    }

    #[test]
    fn folder_picker_ctrl_o_picks_the_folder_shown_and_esc_cancels() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        typed(&mut p, "gam");
        // The filter does not change what is picked: the folder shown.
        assert_eq!(
            p.handle_key(&ctrl('o')),
            PickOutcome::Picked(home.join("DEV"))
        );
        assert_eq!(p.handle_key(&k(KeyCode::Esc)), PickOutcome::Cancelled);
        // No alt keys and no plain key picks.
        let alt = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT);
        assert_eq!(p.handle_key(&alt), PickOutcome::Pending);
    }

    #[test]
    fn folder_picker_unreadable_or_missing_folder_shows_a_notice_row() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("nope"));
        assert_eq!(
            notices(&p),
            [("no such folder".to_string(), NoticeKind::Error)]
        );
        assert_eq!(names(&p), [".."], "the way out stays");
        assert_eq!(selected_name(&p), "..");
        let f = picker(&home, &home.join("file.txt"));
        assert_eq!(
            notices(&f),
            [("not a folder".to_string(), NoticeKind::Error)]
        );
        // Permission denied (skipped where the test runs as root and can read anyway).
        use std::os::unix::fs::PermissionsExt;
        let locked = home.join("DEV/beta");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok();
        p.handle_paste(&locked.display().to_string());
        p.handle_key(&k(KeyCode::Enter));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert_eq!(
                notices(&p),
                [(
                    "cannot read: permission denied".to_string(),
                    NoticeKind::Error
                )]
            );
        }
        // Keys on the notice-only list never panic.
        for code in [KeyCode::Down, KeyCode::PageDown, KeyCode::Enter] {
            p.handle_key(&k(code));
        }
    }

    #[test]
    fn folder_picker_lists_links_to_folders_and_hides_private_folders() {
        let (d, home) = tree();
        std::os::unix::fs::symlink(home.join("DEV/gamma"), home.join("DEV/link")).unwrap();
        std::os::unix::fs::symlink(home.join("DEV/notes.txt"), home.join("DEV/flink")).unwrap();
        let p = picker(&home, &home.join("DEV"));
        assert_eq!(names(&p), ["..", "Alpha", "beta", "gamma", "link"]);
        // Nothing under a private folder is listed, not even names (SEC-16).
        let private = home.join("DEV/gamma");
        let mut p = FolderPicker::new(&home.join("DEV"), &home, vec![private.clone()]);
        p.handle_paste(&private.display().to_string());
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(names(&p), [".."]);
        assert_eq!(notices(&p)[0].1, NoticeKind::Error, "{:?}", notices(&p));
        // The same through a link to it.
        p.handle_paste(&home.join("DEV/link").display().to_string());
        p.handle_key(&k(KeyCode::Enter));
        assert_eq!(names(&p), [".."]);
        drop(d);
    }

    #[test]
    fn folder_picker_huge_folder_is_capped_with_a_notice() {
        let entries: Vec<Entry> = (0..3).map(|i| Entry::new(format!("d{i}"))).collect();
        let reader: Reader = Arc::new(move |_: &Path| Ok((entries.clone(), true)));
        let p = FolderPicker::with_reader(Path::new("/x"), Path::new("/h"), reader, LOAD_WAIT);
        assert_eq!(names(&p), ["..", "d0", "d1", "d2"]);
        assert_eq!(
            notices(&p),
            [(format!("first {READ_LIMIT} entries only"), NoticeKind::Dim)]
        );
    }

    /// A slow folder (hung mount) never blocks a key beyond the wait; its answer comes
    /// through `poll`, and an answer for a folder already left is dropped.
    #[test]
    fn folder_picker_slow_folder_does_not_block_the_ui() {
        type Gates = Arc<Mutex<Vec<(PathBuf, mpsc::Sender<()>)>>>;
        let gates: Gates = Arc::default();
        let g = Arc::clone(&gates);
        let reader: Reader = Arc::new(move |dir: &Path| {
            let (tx, rx) = mpsc::channel();
            g.lock().unwrap().push((dir.to_path_buf(), tx));
            let _ = rx.recv();
            Ok((vec![Entry::new(format!("in-{}", dir.display()))], false))
        });
        let wait = Duration::from_millis(30);
        let t0 = Instant::now();
        let mut p = FolderPicker::with_reader(Path::new("/slow"), Path::new("/h"), reader, wait);
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert!(p.loading());
        assert_eq!(notices(&p), [("reading…".to_string(), NoticeKind::Dim)]);
        assert!(!p.poll(), "nothing yet");
        // Leave for another folder before the first answers.
        let t1 = Instant::now();
        p.handle_paste("/other");
        p.handle_key(&k(KeyCode::Enter));
        assert!(t1.elapsed() < Duration::from_secs(1));
        assert_eq!(p.dir(), Path::new("/other"));
        // The old folder answers late: dropped.
        let take = |dir: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let mut held = gates.lock().unwrap();
                if let Some(i) = held.iter().position(|(d, _)| d == Path::new(dir)) {
                    return held.remove(i).1;
                }
                drop(held);
                assert!(Instant::now() < deadline, "reader for {dir} never ran");
                std::thread::yield_now();
            }
        };
        take("/slow").send(()).unwrap();
        take("/other").send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !p.poll() {
            assert!(Instant::now() < deadline, "no answer");
            std::thread::yield_now();
        }
        assert_eq!(names(&p), ["..", "in-/other"]);
        assert!(!p.loading());
    }

    /// Reads of folders on a hung mount do not pile up: no second read for the folder already
    /// being read, and only a few reads at a time.
    #[test]
    fn folder_picker_reads_in_flight_are_bounded_and_not_repeated() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let release = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicUsize::new(0));
        let (r, s) = (Arc::clone(&release), Arc::clone(&started));
        let reader: Reader = Arc::new(move |_: &Path| {
            s.fetch_add(1, Ordering::SeqCst);
            while !r.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok((Vec::new(), false))
        });
        let wait = Duration::from_millis(1);
        let mut p = FolderPicker::with_reader(Path::new("/m0"), Path::new("/h"), reader, wait);
        assert_eq!(p.reads_in_flight(), 1);
        // The same folder again (typed path, Enter): no new read.
        for _ in 0..5 {
            p.handle_paste("/m0");
            p.handle_key(&k(KeyCode::Enter));
        }
        assert_eq!(p.reads_in_flight(), 1, "the folder is already loading");
        // Many different folders: reads stay within the bound.
        for i in 1..20 {
            p.handle_paste(&format!("/m{i}"));
            p.handle_key(&k(KeyCode::Enter));
            assert!(p.reads_in_flight() <= MAX_READS, "{}", p.reads_in_flight());
        }
        assert_eq!(p.reads_in_flight(), MAX_READS);
        assert!(
            matches!(p.listing(), Listing::Failed(_)),
            "{:?}",
            p.listing()
        );
        // Once the stuck reads end, folders read again.
        release.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while p.reads_in_flight() > 0 {
            assert!(Instant::now() < deadline, "reads never ended");
            std::thread::yield_now();
        }
        p.handle_paste("/ok");
        p.handle_key(&k(KeyCode::Enter));
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(p.listing(), Listing::Loading) {
            p.poll();
            assert!(Instant::now() < deadline, "no answer");
            std::thread::yield_now();
        }
        assert!(
            matches!(p.listing(), Listing::Ready { .. }),
            "{:?}",
            p.listing()
        );
        assert!(started.load(Ordering::SeqCst) <= MAX_READS + 1);
    }

    #[test]
    fn folder_picker_mouse_click_double_click_and_wheel() {
        let (_d, home) = tree();
        let mut p = picker(&home, &home.join("DEV"));
        // As drawn: list at rows 5.., buttons on row 20.
        p.geometry = Geometry {
            popup: Rect::new(2, 1, 60, 22),
            list: Rect::new(3, 5, 58, 10),
            open_button: Rect::new(4, 20, 18, 1),
            cancel_button: Rect::new(23, 20, 8, 1),
            hidden_toggle: Rect::new(50, 4, 10, 1),
        };
        let click = |col, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let t = Instant::now();
        // Row 5 = `..`, 6 = Alpha, 7 = beta, 8 = gamma.
        assert_eq!(p.handle_mouse_at(&click(10, 7), t), PickOutcome::Pending);
        assert_eq!(selected_name(&p), "beta");
        // A second click on another row, then a slow second click: no double click.
        p.handle_mouse_at(&click(10, 8), t);
        p.handle_mouse_at(&click(10, 8), t + DOUBLE_CLICK + Duration::from_millis(1));
        assert_eq!(p.dir(), home.join("DEV"));
        // A quick second click on the same row goes in.
        let t2 = t + Duration::from_secs(5);
        p.handle_mouse_at(&click(10, 8), t2);
        p.handle_mouse_at(&click(10, 8), t2 + Duration::from_millis(100));
        assert_eq!(p.dir(), home.join("DEV/gamma"));
        // A click under the last row does nothing.
        p.handle_mouse_at(&click(10, 14), t2);
        assert_eq!(p.dir(), home.join("DEV/gamma"));
        // Wheel over the popup moves the highlight; outside it does nothing.
        p.handle_key(&k(KeyCode::Backspace));
        assert_eq!(selected_name(&p), "gamma");
        let wheel = |kind, col| MouseEvent {
            kind,
            column: col,
            row: 6,
            modifiers: KeyModifiers::NONE,
        };
        p.handle_mouse(&wheel(MouseEventKind::ScrollUp, 10));
        assert_eq!(selected_name(&p), "..");
        p.handle_mouse(&wheel(MouseEventKind::ScrollDown, 10));
        assert_eq!(selected_name(&p), "gamma");
        p.handle_mouse(&wheel(MouseEventKind::ScrollUp, 70));
        assert_eq!(selected_name(&p), "gamma");
        // Toggle, Open and Cancel by click.
        p.handle_mouse(&click(52, 4));
        assert!(p.show_hidden());
        assert_eq!(
            p.handle_mouse(&click(5, 20)),
            PickOutcome::Picked(home.join("DEV"))
        );
        assert_eq!(p.handle_mouse(&click(24, 20)), PickOutcome::Cancelled);
        // Outside the popup: nothing.
        assert_eq!(p.handle_mouse(&click(70, 23)), PickOutcome::Pending);
    }
}
