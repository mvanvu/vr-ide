//! Application state and input dispatch. Everything here is driven without a terminal:
//! the event loop feeds it crossterm events and file-system events, and `ui::render` draws it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// Two presses on the same tab within this gap are a double click.
const TAB_DOUBLE_CLICK: Duration = Duration::from_millis(400);

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use vr_config::{ConfigWarning, Context, KeyChord, Keymap, Settings};
use vr_core::{BufferOptions, DiskState, Document, FsEvent, Selection, Watcher};

use crate::clipboard::Clipboard;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer::Explorer;
use crate::commands::palette::Palette;
use crate::commands::{self, CmdArgs};
use crate::event_loop::{chord_from_key, legacy_unreachable};
use crate::ui::dialog::{DialogWidget, Outcome};
use crate::ui::layout::AppLayout;
use crate::workspace::{Root, Workspace};

/// Where the keys go at one moment: the focused part, the active tab and the count of inputs
/// handled so far. Equal at two moments: the user did nothing in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeysAt {
    focus: Focus,
    active: usize,
    inputs: u64,
}

/// Which part of the screen receives keys. A dialog is modal and takes every key while
/// open, whatever the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Editor,
    Explorer,
    Palette,
    /// The find box in File scope (find / replace in the active file).
    FindBar,
    /// The find box in Project scope (project search / replace).
    Search,
    /// The integrated terminal panel (M5): every key but the `[terminal]` ones goes to it (D8).
    Terminal,
    /// The changed-file list (`crate::changes`): its own keys, then the global ones.
    Changes,
}

impl Focus {
    /// Keymap context. The find box in File scope sits on the editor, so the editor's keys
    /// (f4, ctrl+r) work in it; in Project scope it gets the global keys (ctrl+r there is the
    /// project replace, T21) plus the box's own editor keys (`search::handle_key`).
    pub fn context(self) -> Context {
        match self {
            Focus::Editor | Focus::FindBar => Context::Editor,
            Focus::Explorer => Context::Explorer,
            Focus::Palette => Context::Palette,
            Focus::Search | Focus::Changes => Context::Global,
            Focus::Terminal => Context::Terminal,
        }
    }
}

/// An open modal dialog: the widget and what its answer does.
#[derive(Debug, Clone)]
pub struct Dialog {
    pub widget: DialogWidget,
    pub action: DialogAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
    /// Info notices go away by themselves; warnings and errors stay until Escape.
    pub expires: Option<Instant>,
    /// Removed as soon as another notice arrives (a startup hint must not hide later news).
    pub until_next: bool,
    /// Shown after the dismiss hint and cut first (with an ellipsis) when the rows run out.
    pub detail: Option<String>,
}

pub const INFO_NOTICE_TTL: Duration = Duration::from_secs(5);

/// Enter is not taken by a dialog or the palette for this long after it opened: an Enter
/// typed for the editor just as a prompt appears must not answer it (D80).
pub const ENTER_SETTLE: Duration = Duration::from_millis(500);

/// An Enter press this soon after the previous one is taken as auto-repeat: legacy terminals
/// report a held key's repeats as presses (initial delay up to ~660 ms on X11), D65/D80.
pub const ENTER_REPEAT_GAP: Duration = Duration::from_millis(700);

/// How long the legacy-keyboard startup hint stays when nothing else is shown.
pub const KEYBOARD_NOTICE_TTL: Duration = Duration::from_secs(15);

/// Files kept in [`App::recent`].
pub const RECENT_MAX: usize = 8;

/// The key that dismisses a notice. Built in like the cursor keys (the plan keeps those out
/// of the keymap); see decisions.md.
pub const DISMISS_KEY: KeyCode = KeyCode::Esc;

/// Lines one wheel notch scrolls.
pub const WHEEL_LINES: usize = 3;

/// What a feature that needs a project folder says while the workspace has none (AC-3): the
/// English text of the catalog entry `app.no_folder` (`i18n_tests` checks they agree).
#[cfg(test)]
pub const NO_FOLDER: &str = "add a workspace folder first (+ Add workspace in the Explorer)";

/// Which welcome tip this launch shows: the start time in seconds (a fixed one in tests, so
/// screens do not change between runs).
fn launch_seed() -> usize {
    if cfg!(test) {
        return 0;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as usize)
}

/// Per-tab scroll state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// First visible line.
    pub top: usize,
    /// First visible display column.
    pub left: usize,
    /// Scroll so the cursor is visible on the next render (set by edits and cursor moves,
    /// not by wheel scrolling).
    pub follow_cursor: bool,
    /// Tab name of a generated read-only tab without a file (`/keys`); `None` for documents.
    pub title: Option<&'static str>,
    /// The tab shows a picture or a video ([`crate::media`]); its document is empty.
    pub media: bool,
    /// The place of the document's file (plan ssh-ws §1): saves, reloads, disk checks, its
    /// watch and its recovery name go to this place, whatever is focused later.
    pub place: vr_core::place::PlaceId,
    /// The user's last "Open as Picture" on this tab ([`crate::place_jobs::open_as_picture`]);
    /// 0 once the text was asked for later. An answer of an older choice changes nothing.
    pub picture_ask: u64,
    /// The sha256 and the revision of the texts sent to the tab's server file that got no answer
    /// since the last one that did: any of them may be, or still come to be, on the server.
    pub(crate) unanswered: Vec<([u8; 32], u64)>,
}

impl Default for View {
    fn default() -> View {
        View {
            top: 0,
            left: 0,
            follow_cursor: false,
            title: None,
            media: false,
            place: vr_core::place::PlaceId::LOCAL,
            picture_ask: 0,
            unanswered: Vec::new(),
        }
    }
}

pub struct App {
    /// The project folders (roots) of this window (D226); the explorer lists each one (W-2).
    pub workspace: Workspace,
    /// Recently opened workspaces and the file they are kept in (None: not kept, tests).
    pub recent_workspaces: vr_config::RecentWorkspaces,
    pub recent_workspaces_file: Option<PathBuf>,
    /// The recent workspaces as the welcome screen lists them, and the check of their folders.
    pub ws_list: commands::welcome_ws::WsView,
    pub ws_sync: commands::welcome_ws::WsSync,
    /// The welcome line the keyboard selected (workspaces first, then SSH hosts).
    pub welcome_sel: Option<usize>,
    /// Whether the last welcome draw showed the workspace lines and the host lines.
    pub welcome_drawn: std::cell::Cell<(bool, bool)>,
    /// Picks the key tip of this launch.
    pub tip_seed: usize,
    /// Open documents, one per tab; `views[i]` belongs to `docs[i]`.
    pub docs: Vec<Document>,
    pub views: Vec<View>,
    pub media: crate::media::Media,
    pub active: usize,
    /// Counts every change of the active tab; a late answer compares it with the count it saw.
    pub tab_switches: u64,
    /// Counts every closed tab, like `tab_switches` for a late answer to compare.
    pub tab_closes: u64,
    pub focus: Focus,
    /// The part whose keys went to a drawn part because the window gave it no cells, and the
    /// part they went to ([`App::part_drawn`]): the first gets them back once it is drawn again.
    pub(crate) unseen_focus: Option<(Focus, Focus)>,
    /// The window of the last frame; `None` before the first frame.
    pub frame_area: Option<ratatui::layout::Rect>,
    pub notices: VecDeque<Notice>,
    pub keymap: Keymap,
    pub settings: Settings,
    /// What settings.toml said when it was last applied (start, live reload): a reload applies
    /// only the settings whose value in the file differs from this (T24).
    pub(crate) settings_file: Settings,
    pub clipboard: Box<dyn Clipboard>,
    pub fs_rx: Option<Receiver<FsEvent>>,
    pub(crate) watcher: Option<Watcher>,
    /// Where watcher events go, kept so a place watcher can join the same channel.
    fs_tx: Option<mpsc::Sender<FsEvent>>,
    /// The terminal reports keys with the kitty protocol (all chords reachable).
    pub keyboard_enhanced: bool,
    /// A cell's size in device pixels in the window (0 x 0 in a terminal), which embedded
    /// terminals report to their programs with the grid size.
    pub cell_px: (u16, u16),
    /// Commands run, by name, in order (tests check which command a key ran).
    #[cfg(test)]
    pub ran: Vec<String>,
    pub quit: bool,
    /// Something changed since the last frame.
    pub dirty: bool,
    /// Areas of the last frame, for mouse hit tests and paging.
    pub layout: AppLayout,
    /// The panels of the last frame drawn as cards (empty on screens that have none).
    pub cards: Vec<crate::ui::layout::CardRect>,
    /// The popups of the last frame (palette, menus, dialogs, forms): the window draws no card
    /// over their cells.
    pub popups: Vec<ratatui::layout::Rect>,
    /// Mouse drag in the editor extends the selection.
    pub(crate) dragging: bool,
    /// The mouse button held now, as far as its events tell. A release may never reach the window:
    /// a motion without a button and the loss of the focus end it too.
    pub(crate) mouse_held: Option<MouseButton>,
    /// Where the mouse pointer is over the window; `None` outside it or before it moved.
    pub(crate) pointer_at: Option<crate::divider::PointerAt>,
    /// The divider under the pointer while no button is held ([`crate::divider`]).
    pub(crate) divider_hover: Option<crate::divider::Divider>,
    /// When the hover began, and whether it rested long enough to light up.
    pub(crate) divider_since: Option<Instant>,
    pub(crate) divider_lit: bool,
    /// Where unsaved buffers go when the user discards them (None: not kept).
    pub recovery_dir: Option<PathBuf>,
    /// The open modal dialog (takes all input).
    pub dialog: Option<Dialog>,
    /// The command palette while open (`Focus::Palette`).
    pub palette: Option<Palette>,
    /// The folder picker popup while open (AC-8; takes all input) and what its pick is for.
    pub folder_picker: Option<(
        crate::folder_picker::FolderPicker,
        crate::folder_picker::PickFor,
    )>,
    /// Printed to stderr after the terminal is restored (e.g. where discarded buffers went).
    pub exit_messages: Vec<String>,
    /// [`ENTER_SETTLE`] and [`ENTER_REPEAT_GAP`]; tests that do not exercise timing set zero.
    pub enter_settle: Duration,
    pub enter_repeat_gap: Duration,
    /// When the open dialog or the palette appeared.
    pub(crate) modal_since: Option<Instant>,
    /// Time of the last Enter press or repeat, in any context.
    last_enter: Option<Instant>,
    /// Time of the key event being handled (injectable clock for tests).
    event_time: Option<Instant>,
    /// Last left press on a tab bar tab (index, time): the first half of a double click.
    last_tab_click: Option<(usize, Instant)>,
    /// Ctrl+click links in terminal views: the press being swallowed, the underlined link.
    pub(crate) links: crate::links::Links,
    /// The project tree panel (AC-1, AC-8).
    pub explorer: Explorer,
    /// The changed-file list and its diff tab (`crate::changes`).
    pub changes: crate::changes::ChangesView,
    /// Where `explorer.delete` sends paths (D9); tests swap in `vr_fs::FakeTrash`.
    pub trash: Box<dyn vr_fs::Trash>,
    /// Go-to-file index (built in the background) and its build in progress.
    pub file_index: Option<vr_fs::FileIndex>,
    /// The place `file_index` (and the build in `index_rx`) lists.
    pub(crate) index_place: vr_core::place::PlaceId,
    pub(crate) index_rx: Option<Receiver<vr_fs::IndexMsg>>,
    /// An index was asked for (at startup or by go to file), even if there was no folder to
    /// list yet: the first folder added then builds it.
    pub(crate) index_wanted: bool,
    /// The "go to file lists the first N files" notice was shown (once per session: the
    /// index is rebuilt on every go-to-file open).
    index_cap_noticed: bool,
    /// In-file find / replace bar (AC-10).
    pub find: commands::find::FindBar,
    /// Project search / replace panel (AC-11, AC-12).
    pub search: commands::search::SearchPanel,
    /// The explorer got a `space` and waits for the second one (`space space` = Go to File in
    /// the folder, D-WS2-12).
    pub(crate) explorer_space_pending: bool,
    /// Keys, pastes and mouse presses handled so far: tells whether the user did anything
    /// between two moments.
    pub(crate) input_count: u64,
    /// An input method holds a composition (window frontend): the keys typed for it reach the
    /// app only once it is committed.
    pub(crate) composing: bool,
    /// Syntax highlighting of the open documents (M4).
    pub syntax: crate::syntax::Syntax,
    /// Resource monitor of the welcome screen; samples only while that screen is shown.
    pub monitor: crate::monitor::Monitor,
    /// Files opened this session, newest first (at most [`RECENT_MAX`]).
    pub recent: Vec<PathBuf>,
    /// Recently opened files of every vr-ide (`/recent`), newest first, and the state file
    /// they are kept in (None: not kept, tests). The file is written off the UI thread.
    pub recent_files: vr_config::RecentFiles,
    pub recent_files_file: Option<PathBuf>,
    recent_writer: Option<crate::recent_files::RecentWriter>,
    /// The folder of settings.toml and keymap.toml (`/config`, `/keymap`); None in tests.
    pub config_dir: Option<PathBuf>,
    /// vr-ide's own state folder (session and recent files); `None`: no
    /// state is read or written (tests that do not set one never touch the real state folder).
    pub state_dir: Option<PathBuf>,
    /// The integrated terminal panel (M5); no terminal runs until the user opens one (AC-1).
    pub terminal: commands::terminal::TerminalPanel,
    /// The editor-strip terminal shown in the editor area instead of the active document (D1);
    /// with the editor focused it has the keys. `None`: the active document is shown.
    pub editor_term: Option<crate::ssh_conn::model::TermId>,
    /// Branch and missing mark of each root for the welcome screen (W-2), read with the
    /// monitor's samples and when the roots change, never while drawing.
    pub root_info: Vec<RootInfo>,
    /// Files of each root in the go-to-file index, by root name (several roots), counted
    /// once when the index is ready.
    pub root_files: std::collections::HashMap<String, usize>,
    /// What a click on the welcome screen reaches (a recent workspace row, the Add workspace
    /// button), from the last frame.
    pub welcome_hits: Vec<(ratatui::layout::Rect, crate::ui::welcome::WelcomeHit)>,
    /// Add Folder / Open Workspace checks running off the UI thread (W-2).
    pub(crate) ws_job: Option<crate::app_workspace::WsJob>,
    /// How long the UI thread waits for such a check before it goes on and the result comes
    /// in later ([`crate::app_workspace::JOB_WAIT`]; tests set zero).
    pub ws_job_wait: Duration,
    /// Calls of a remote window that outlasted [`crate::place_jobs::JOB_WAIT`]: open, save,
    /// reload, the disk check and the explorer operations, applied when they answer.
    pub(crate) place_jobs: crate::place_jobs::PlaceJobs,
    /// Test hook: the next Add Folder check waits for this signal on its worker thread.
    #[cfg(test)]
    pub ws_check_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// Git context of the editor (M7-4a): per-root repos, gutter marks, branch, inline blame.
    pub git: crate::git::GitState,
    /// The `--session` store (D2, D3); `None` for every other launch, which never reads or
    /// writes the session.
    pub session: Option<crate::session::Keeper>,
    /// An IDE reload requested (D116): `main` starts the new vr-ide once this one has ended.
    pub reload: Option<crate::reload::Plan>,
    /// The look for a newer vr-ide install (D-WS2-25); on only in a real start.
    pub newer_install: crate::newest::Watch,
    /// The places of the window (LOCAL and each SSH workspace) and the one last active.
    pub places: crate::places::Places,
    /// The remote overlays and connect state ([`crate::remote`]).
    pub remote_ui: crate::remote::RemoteUi,
    /// Saved SSH connections ([`crate::ssh_conn`]).
    pub ssh: crate::ssh_conn::Ssh,
}

#[derive(PartialEq)]
struct HoverKey {
    menu: Option<usize>,
    link: Option<String>,
    marks: Vec<Option<usize>>,
    divider: Option<crate::divider::Divider>,
    focus: Focus,
    notices: usize,
}

/// What the welcome screen shows of one root besides its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootInfo {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub missing: bool,
}

impl App {
    /// An app on one project root.
    pub fn new(
        root: PathBuf,
        keymap: Keymap,
        settings: Settings,
        clipboard: Box<dyn Clipboard>,
    ) -> App {
        App::with_workspace(Workspace::single(root), keymap, settings, clipboard)
    }

    pub fn with_workspace(
        workspace: Workspace,
        keymap: Keymap,
        settings: Settings,
        clipboard: Box<dyn Clipboard>,
    ) -> App {
        // Without a folder the tree has no root: `set_roots` below leaves the explorer empty.
        let first = workspace
            .primary()
            .and_then(|r| r.local_path())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let mut explorer = Explorer::new(&first, settings.show_hidden, settings.show_ignored);
        explorer.compact = settings.explorer_compact_folders;
        let roots: Vec<(PathBuf, String)> = workspace
            .roots()
            .iter()
            .filter_map(|r| Some((r.local_path()?.to_path_buf(), r.name.clone())))
            .collect();
        explorer.set_roots(&roots);
        let mut terminal = commands::terminal::TerminalPanel::new(
            settings.terminal_height_percent,
            settings.scrollback,
        );
        terminal.position = settings.terminal_position;
        terminal.width_percent = settings.terminal_width_percent;
        App {
            workspace,
            recent_workspaces: Default::default(),
            recent_workspaces_file: None,
            ws_list: Default::default(),
            ws_sync: Default::default(),
            welcome_sel: None,
            welcome_drawn: std::cell::Cell::new((false, false)),
            tip_seed: launch_seed(),
            docs: Vec::new(),
            views: Vec::new(),
            media: Default::default(),
            active: 0,
            tab_switches: 0,
            tab_closes: 0,
            focus: Focus::Editor,
            unseen_focus: None,
            frame_area: None,
            notices: VecDeque::new(),
            keymap,
            settings_file: settings.clone(),
            settings,
            clipboard,
            fs_rx: None,
            watcher: None,
            fs_tx: None,
            keyboard_enhanced: false,
            cell_px: (0, 0),
            #[cfg(test)]
            ran: Vec::new(),
            quit: false,
            dirty: true,
            layout: AppLayout::default(),
            cards: Vec::new(),
            popups: Vec::new(),
            dragging: false,
            mouse_held: None,
            divider_hover: None,
            divider_since: None,
            divider_lit: false,
            recovery_dir: None,
            dialog: None,
            palette: None,
            folder_picker: None,
            exit_messages: Vec::new(),
            enter_settle: ENTER_SETTLE,
            enter_repeat_gap: ENTER_REPEAT_GAP,
            modal_since: None,
            last_enter: None,
            event_time: None,
            last_tab_click: None,
            links: crate::links::Links::default(),
            explorer,
            changes: crate::changes::ChangesView::default(),
            trash: Box::new(vr_fs::SystemTrash),
            file_index: None,
            index_rx: None,
            index_place: vr_core::place::PlaceId::LOCAL,
            index_wanted: false,
            index_cap_noticed: false,
            find: Default::default(),
            search: Default::default(),
            explorer_space_pending: false,
            input_count: 0,
            composing: false,
            syntax: crate::syntax::Syntax::new(crate::syntax::builtin_registry()),
            monitor: Default::default(),
            recent: Vec::new(),
            recent_files: Default::default(),
            recent_files_file: None,
            recent_writer: None,
            config_dir: None,
            state_dir: None,
            terminal,
            editor_term: None,
            root_info: Vec::new(),
            root_files: Default::default(),
            welcome_hits: Vec::new(),
            pointer_at: None,
            ws_job: None,
            ws_job_wait: crate::app_workspace::JOB_WAIT,
            place_jobs: Default::default(),
            #[cfg(test)]
            ws_check_gate: None,
            git: Default::default(),
            session: None,
            reload: None,
            newer_install: Default::default(),
            places: Default::default(),
            remote_ui: Default::default(),
            ssh: Default::default(),
        }
    }

    /// Builds the language table from the built-in `languages.toml` overridden by `user`
    /// (AC-13e: a language whose grammar is not compiled in becomes a startup notice, shown by
    /// [`App::report_config`]); returns the file's own warnings.
    pub fn load_languages(&mut self, user: Option<&Path>) -> Vec<ConfigWarning> {
        let (languages, warnings) = vr_config::Languages::load(user);
        self.syntax.set_languages(&languages);
        warnings
    }

    /// Loads keymap and settings from `config_dir()`; returns the load warnings for
    /// [`App::report_startup`].
    pub fn load(root: PathBuf, clipboard: Box<dyn Clipboard>) -> (App, Vec<ConfigWarning>) {
        App::load_workspace(Workspace::single(root), clipboard)
    }

    /// [`App::load`] for a workspace; also reads the recent-workspaces list (a corrupt one
    /// is a warning and starts fresh).
    pub fn load_workspace(
        workspace: Workspace,
        clipboard: Box<dyn Clipboard>,
    ) -> (App, Vec<ConfigWarning>) {
        App::load_workspace_in(
            workspace,
            clipboard,
            vr_config::config_dir(),
            vr_config::state_dir(),
        )
    }

    /// [`App::load_workspace`] with the config and state folders given.
    pub fn load_workspace_in(
        workspace: Workspace,
        clipboard: Box<dyn Clipboard>,
        dir: PathBuf,
        state: PathBuf,
    ) -> (App, Vec<ConfigWarning>) {
        let (keymap, mut warnings) = Keymap::load(Some(&dir.join("keymap.toml")));
        let (settings, w) = Settings::load(Some(&dir.join("settings.toml")));
        warnings.extend(w);
        let mut app = App::with_workspace(workspace, keymap, settings, clipboard);
        warnings.extend(app.load_languages(Some(&dir.join(vr_config::LANGUAGES_FILE))));
        app.recovery_dir = Some(state.join("recovery"));
        app.newer_install.enabled = true;
        let recent = state.join(vr_config::RECENT_FILE);
        let (list, w) = vr_config::RecentWorkspaces::load(&recent);
        warnings.extend(w);
        app.recent_workspaces = list;
        app.recent_workspaces_file = Some(recent);
        let files = state.join(vr_config::RECENT_FILES_FILE);
        let (list, w) = vr_config::RecentFiles::load(&files);
        warnings.extend(w);
        app.recent_files = list;
        app.recent_files_file = Some(files);
        app.state_dir = Some(state);
        app.config_dir = Some(dir);
        (app, warnings)
    }

    /// Terminal title (AC-1).
    pub fn title(&self) -> String {
        // A folder name may hold control characters; written raw they would end the title
        // sequence and reach the outer terminal as commands.
        let label: String = self
            .workspace
            .label()
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .collect();
        // The window is LOCAL's: its title names LOCAL's folders only; an SSH place is named
        // by its explorer section and its tabs, never by the title (no server text there).
        if label.is_empty() {
            // No folder (AC-1): the name alone.
            "vr-ide".to_string()
        } else {
            format!("vr-ide — {label}")
        }
    }

    /// The first root: the explorer's tree (one root: the project root); `None` without a
    /// folder.
    pub fn root(&self) -> Option<&Path> {
        self.workspace.primary().and_then(|r| r.local_path())
    }

    /// The root of the active file, else the first root (spec W): where a new terminal
    /// starts and relative paths are taken from. `None` without a folder (see
    /// [`App::work_dir`]).
    pub fn active_root(&self) -> Option<&Root> {
        // `App.workspace` holds LOCAL's folders: a server file's path names none of them.
        let file = self
            .active_doc()
            .filter(|_| {
                self.views
                    .get(self.active)
                    .is_some_and(|v| v.place.is_local())
            })
            .and_then(|d| d.path.as_deref());
        self.workspace.active_root(file)
    }

    /// Where something that needs a folder but not a project runs (a new terminal, a
    /// relative path): the active root, else the home folder, else `/` (AC-3).
    pub fn work_dir(&self) -> PathBuf {
        self.active_root()
            .and_then(|r| r.local_path())
            .map(Path::to_path_buf)
            .or_else(crate::session::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// For a feature that only works on a project folder: without a workspace folder it says
    /// once that one must be added first and gives `true`, so the caller stops (AC-3).
    pub fn needs_folder(&mut self, what: &str) -> bool {
        self.needs_folder_at(vr_core::place::PlaceId::LOCAL, what)
    }

    /// [`App::needs_folder`] on `place`'s folders: an SSH place's search runs on its own
    /// folders while LOCAL holds none.
    pub fn needs_folder_at(&mut self, place: vr_core::place::PlaceId, what: &str) -> bool {
        let none = crate::place_jobs::workspace_of(self, place)
            .is_none_or(crate::workspace::Workspace::is_empty);
        if none {
            self.warn(self.tf(
                "app.needs_folder",
                &[("what", &what), ("hint", &self.t("app.no_folder"))],
            ));
        }
        none
    }

    /// Startup notice: config warnings, unknown command names in the keymap (AC-5) and,
    /// without keyboard enhancement, the default chords the terminal cannot deliver.
    pub fn report_startup(&mut self, warnings: Vec<ConfigWarning>, keyboard_enhanced: bool) {
        self.report_config(warnings);
        self.report_keyboard(keyboard_enhanced);
    }

    /// Config warnings and unknown command names in the keymap (AC-5).
    pub fn report_config(&mut self, warnings: Vec<ConfigWarning>) {
        let names = commands::command_names();
        let unknown = self.keymap.validate(&names);
        for w in warnings.iter().chain(&unknown) {
            self.warn(crate::i18n::config_warning(self.lang(), w));
        }
        for w in self.syntax.take_startup_notices() {
            self.warn(w);
        }
    }

    /// Records whether the terminal reports keys with the kitty protocol; without it, lists
    /// the bound chords it cannot deliver.
    pub fn report_keyboard(&mut self, keyboard_enhanced: bool) {
        self.keyboard_enhanced = keyboard_enhanced;
        if let Some(n) = self.unreachable_keys_notice() {
            self.push_notice(n);
        }
    }

    /// Without the kitty protocol, the notice naming the keys the keymap binds that this
    /// terminal cannot send (startup and a live keymap reload); `None` when every command
    /// has a key that arrives.
    pub(crate) fn unreachable_keys_notice(&self) -> Option<Notice> {
        if self.keyboard_enhanced {
            return None;
        }
        let names = commands::command_names();
        // The keymap's keys this terminal cannot send (the window is the key reference,
        // USER-5: ctrl+shift+f / ctrl+shift+r / ctrl+shift+s by default), unless the
        // command has another one; `--tui` reaches them through the palette.
        let mut lost: Vec<String> = Vec::new();
        for (_, k, c) in self.keymap.bindings() {
            let has_reachable = self
                .keymap
                .keys_for(c)
                .iter()
                .any(|k| !legacy_unreachable(k));
            let name = k.to_string();
            if legacy_unreachable(k)
                && names.contains(&c)
                && !has_reachable
                && !lost.contains(&name)
            {
                lost.push(name);
            }
        }
        if lost.is_empty() {
            return None;
        }
        let palette = self
            .display_key("app.palette")
            .filter(|s| s.parse().is_ok_and(|k| !legacy_unreachable(&k)));
        let remedy = match palette {
            Some(key) => self.tf("app.kb_remedy_key", &[("key", &key)]),
            None => self.t("app.kb_remedy").to_string(),
        };
        Some(Notice {
            level: NoticeLevel::Warning,
            text: self.tf("app.kb_notice", &[("remedy", &remedy)]),
            expires: Some(Instant::now() + KEYBOARD_NOTICE_TTL),
            until_next: true,
            detail: Some(self.tf("app.kb_detail", &[("keys", &lost.join(", "))])),
        })
    }

    /// Starts the file watcher; open documents and later opens are watched.
    pub fn start_watcher(&mut self) {
        // A place watcher started first keeps its channel: both send into the same one.
        let (tx, rx) = match &self.fs_tx {
            Some(tx) if self.fs_rx.is_some() => (tx.clone(), None),
            _ => {
                let (tx, rx) = mpsc::channel();
                (tx, Some(rx))
            }
        };
        // place: local-state (the local watcher; SSH places' files have their own watches)
        match Watcher::new(tx.clone()) {
            Ok(mut w) => {
                let own = w.own_writes();
                let mut failed = Vec::new();
                // Only LOCAL's documents: a server file is watched by its place's watches.
                let local_docs = self
                    .docs
                    .iter_mut()
                    .zip(&self.views)
                    .filter(|(_, v)| v.place.is_local())
                    .map(|(d, _)| d);
                for doc in local_docs {
                    doc.set_own_writes(own.clone());
                    let Some(p) = &doc.path else {
                        continue;
                    };
                    // place: guarded (LOCAL's documents only, above)
                    if let Err(e) = w.watch(p) {
                        failed.push(e.to_string());
                    }
                }
                self.watcher = Some(w);
                if let Some(rx) = rx {
                    self.fs_rx = Some(rx);
                    self.fs_tx = Some(tx);
                }
                self.watch_config_files();
                for e in failed {
                    self.warn(self.tf("app.watch_failed", &[("error", &e)]));
                }
            }
            Err(e) => {
                self.warn(self.tf("app.watch_off", &[("error", &e)]));
            }
        }
        // The SSH places' watches do not need the local watcher.
        self.ensure_place_watches();
    }

    /// The watches of `place`: the local watcher for LOCAL, the SSH place's own watches
    /// (they take only that place's paths); `None` for a place without them (disconnected,
    /// not started, or not in the window).
    pub(crate) fn watcher_of(
        &mut self,
        place: vr_core::place::PlaceId,
    ) -> Option<&mut (dyn vr_fs::WatchSet + 'static)> {
        if place.is_local() {
            return self
                .watcher
                .as_mut()
                .map(|w| w as &mut (dyn vr_fs::WatchSet + 'static));
        }
        self.places
            .ssh_mut(place)?
            .watch
            .as_mut()
            .map(|w| w as &mut (dyn vr_fs::WatchSet + 'static))
    }

    /// Starts git for the workspace roots (M7-4a): each root's repo is found on a thread of
    /// its own, so main calls this after the first frame and nothing waits for git (AC-1).
    pub fn start_git(&mut self) {
        crate::git::start(self);
    }

    /// Starts the explorer's folder watches (D110): the project root plus each expanded
    /// folder, one non-recursive watch each, so the cost follows what is shown and not the
    /// size of the tree (node_modules, target). Later expands and collapses keep them in step
    /// through [`App::sync_explorer_watches`].
    pub fn watch_root(&mut self) {
        self.explorer.watching = true;
        self.sync_explorer_watches();
    }

    /// Watches folders that became shown and ends the watches of folders no longer shown.
    /// A folder that cannot be watched is named once and counted as done, so it is not
    /// retried on every event (it still refreshes after our own operations).
    pub(crate) fn sync_explorer_watches(&mut self) {
        if !self.explorer.watching {
            return;
        }
        self.ensure_place_watches();
        commands::explorer::sync_section_watches(self);
        let ex = &self.explorer;
        // Every root's own folder is watched (its top level is always listed), plus each
        // expanded folder.
        // A root marked missing already has its one notice; a watch would only fail and
        // add a second one (D292).
        let missing: Vec<&PathBuf> = ex
            .roots
            .iter()
            .filter(|r| r.missing)
            .map(|r| &r.path)
            .collect();
        let roots = self.workspace.local_paths();
        let shown = |p: &PathBuf| roots.contains(p) || ex.expanded.contains(p);
        let gone: Vec<PathBuf> = ex.watched.iter().filter(|p| !shown(p)).cloned().collect();
        let mut new: Vec<PathBuf> = ex
            .expanded
            .iter()
            .filter(|p| !ex.watched.contains(*p) && !missing.contains(p))
            .cloned()
            .collect();
        for root in &roots {
            if !ex.watched.contains(root) && !ex.expanded.contains(root) && !missing.contains(&root)
            {
                new.push(root.clone());
            }
        }
        // The watches can start before the explorer has listed anything (welcome screen):
        // a root not found here is marked missing and named once, instead of a watch error.
        // One stat per root about to be watched, never per frame.
        let mut found_missing = Vec::new();
        // (An SSH section learns it from the server's listing instead, never this disk.)
        if self.workspace.is_multi() {
            new.retain(|p| {
                let lost = roots.contains(p)
                    // place: guarded (`App.workspace` is LOCAL's folders)
                    && matches!(std::fs::metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
                if lost {
                    found_missing.push(p.clone());
                }
                !lost
            });
        }
        for p in found_missing {
            if let Some(r) = self.explorer.roots.iter_mut().find(|r| r.path == p) {
                r.missing = true;
            }
            commands::explorer::missing_root_notice(self, &p);
        }
        if gone.is_empty() && new.is_empty() {
            return;
        }
        let mut failed = Vec::new();
        if let Some(w) = self.watcher_of(vr_core::place::PlaceId::LOCAL) {
            for p in &gone {
                w.unwatch_dir(p);
            }
            for p in &new {
                // place: local-state (LOCAL's watcher, LOCAL's folders)
                if let Err(e) = w.watch_dir(p) {
                    failed.push(e.to_string());
                }
            }
        }
        for p in &gone {
            self.explorer.watched.remove(p);
        }
        self.explorer.watched.extend(new);
        for e in failed {
            let e = crate::ui::safe_text::sanitize(&e);
            self.warn(self.tf("app.explorer_watch", &[("error", &e)]));
        }
    }

    // ---- documents ---------------------------------------------------------------------

    /// LOCAL's files only: a server path never goes to a local recent list (AC-R20,
    /// SEC-R27); an SSH place's tab is added by `place_jobs`, which never calls this.
    fn remember_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(RECENT_MAX);
        self.recent_files.push(path.to_path_buf());
        let Some(file) = self.recent_files_file.clone() else {
            return;
        };
        let writer = self
            .recent_writer
            .get_or_insert_with(|| crate::recent_files::RecentWriter::start(file));
        writer.record(path.to_path_buf());
        if let Some(e) = writer.take_error() {
            self.warn(self.tf("app.recent_files_error", &[("error", &e)]));
        }
    }

    /// Waits until the recent-files writer has written what was recorded so far (tests).
    pub fn flush_recent_files(&mut self) {
        if let Some(w) = &self.recent_writer {
            w.flush();
        }
    }

    /// At exit: waits up to `wait` for the recent-files writer.
    pub fn close_recent_files(&mut self, wait: std::time::Duration) {
        if let Some(w) = &self.recent_writer {
            w.close(wait);
        }
    }

    /// The file `from` is now `to`: the recent-files list follows (in memory and on disk).
    pub fn recent_file_renamed(&mut self, from: &Path, to: &Path) {
        if self.recent.iter().any(|p| p == from) {
            self.recent.retain(|p| p != to);
            for p in &mut self.recent {
                if p == from {
                    *p = to.to_path_buf();
                }
            }
        }
        self.recent_files.renamed(from, to.to_path_buf());
        let Some(file) = self.recent_files_file.clone() else {
            return;
        };
        let writer = self
            .recent_writer
            .get_or_insert_with(|| crate::recent_files::RecentWriter::start(file));
        writer.renamed(from.to_path_buf(), to.to_path_buf());
        if let Some(e) = writer.take_error() {
            self.warn(self.tf("app.recent_files_error", &[("error", &e)]));
        }
    }

    /// Opens the LOCAL file `path` (relative paths are taken from the project root) in a new
    /// tab, or activates its tab when it is already open. An SSH place's file opens through
    /// `place_jobs::open_at` with its place.
    pub fn open_path(&mut self, path: &Path) -> anyhow::Result<()> {
        self.open_form(path, false)
    }

    /// [`App::open_path`] that opens an SVG as text, in place of its picture when that is open.
    pub fn open_text(&mut self, path: &Path) -> anyhow::Result<()> {
        self.open_form(path, true)
    }

    fn open_form(&mut self, path: &Path, as_text: bool) -> anyhow::Result<()> {
        let path = self.resolve(path);
        // A tab of a server file with the same path is another file (SEC-S1).
        let tab = self
            .docs
            .iter()
            .zip(&self.views)
            .position(|(d, v)| v.place.is_local() && d.path.as_deref() == Some(&path));
        let picture = tab.filter(|&i| as_text && crate::media::svg_picture(self, i));
        if let (Some(i), None) = (tab, picture) {
            crate::media::opened_again(self, i);
            self.set_active(i);
            self.remember_recent(&path);
            return Ok(());
        }
        // A running project replace never writes a file a tab opens on.
        let claim = commands::search::before_tab_opens(self, &path)
            .map_err(|m| anyhow::Error::new(commands::search::BeingReplaced(m)))?;
        let local = vr_core::place::PlaceId::LOCAL;
        let media = if as_text && crate::media::svg_name(&path) {
            None
        } else {
            crate::media::open(self, local, &path, false)
        };
        let opened = match media {
            Some(media) => media,
            // place: local (LOCAL's file system)
            None => self
                .local_fs()
                .open_doc(&path, self.settings.max_highlight_bytes, false),
        };
        let doc = match opened {
            Ok(d) => d,
            Err(e) => {
                if let Some((gate, c)) = claim {
                    gate.open_failed(&c);
                }
                anyhow::bail!(
                    "{}: {}",
                    crate::ui::safe_text::sanitize(&path.display().to_string()),
                    crate::i18n::doc_error(self.lang(), &e)
                );
            }
        };
        match picture {
            Some(i) => {
                self.set_active(i);
                self.replace_doc(i, doc);
                self.remember_recent(&path);
            }
            None => self.add_doc(doc, &path),
        }
        Ok(())
    }

    /// Shows `doc`, just opened from the file of tab `i`, in that tab, which keeps its position and
    /// watch. The active tab does not change, and nothing begun for the old document finds the new
    /// one. The caller made sure that no unsaved text is lost.
    pub(crate) fn replace_doc(&mut self, i: usize, mut doc: Document) {
        doc.buffer.set_options(self.buffer_options());
        let place = self.views[i].place;
        if let Some(w) = self.watcher_of(place) {
            doc.set_own_writes(w.own_writes());
        }
        let media = crate::media::holds(self, &doc);
        if let Some(path) = doc.path.clone() {
            if place.is_local() && doc.read_only && !media {
                self.warn_read_only(&doc, &path);
            }
            crate::git::forget_doc_at(self, &vr_core::place::At::new(place, path));
        }
        let old = std::mem::replace(&mut self.docs[i], doc);
        crate::media::closed(self, old.id());
        self.views[i] = View {
            follow_cursor: true,
            media,
            place,
            ..View::default()
        };
        self.syntax.reset(i);
        self.find.forget_matches();
        self.sync_syntax();
        self.sync_place();
    }

    /// Says why the LOCAL `doc` of `path` opened read-only.
    fn warn_read_only(&mut self, doc: &Document, path: &Path) {
        let what = not_utf8_reason(doc);
        self.warn(self.tf(
            "app.opened_read_only",
            &[("path", &self.display_path(path)), ("why", &what)],
        ));
    }

    /// Shows the just opened LOCAL `doc` of `path` in a new, active tab, watched by the local
    /// watcher (an SSH place's tab comes through `place_jobs`, watched by its place).
    pub(crate) fn add_doc(&mut self, mut doc: Document, path: &Path) {
        let path = path.to_path_buf();
        doc.buffer.set_options(self.buffer_options());
        let place = vr_core::place::PlaceId::LOCAL;
        let mut failed = None;
        if let Some(w) = self.watcher_of(place) {
            doc.set_own_writes(w.own_writes());
            // place: local-state (LOCAL's watcher, a LOCAL file)
            if let Err(e) = w.watch(&path) {
                failed = Some(crate::ui::safe_text::sanitize(&e.to_string()));
            }
        }
        if let Some(e) = failed {
            let msg = self.tf("app.watch_failed", &[("error", &e)]);
            self.warn(msg);
        }
        let media = crate::media::holds(self, &doc);
        if doc.read_only && !media {
            self.warn_read_only(&doc, &path);
        }
        self.remember_recent(&path);
        self.git.forget_doc(&path);
        self.docs.push(doc);
        self.views.push(View {
            follow_cursor: true,
            media,
            place,
            ..View::default()
        });
        self.set_active(self.docs.len() - 1);
        // The highlighter starts now (its parse runs on a worker), not at the first frame.
        self.sync_syntax();
        self.sync_place();
    }

    /// `path` made absolute (relative to the active root) with `.` and `..` removed
    /// lexically, so one file never gets two tabs.
    pub fn resolve(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            crate::workspace::normalize(path)
        } else {
            crate::workspace::normalize(&self.work_dir().join(path))
        }
    }

    /// After Save As: the watches of `place` (its document's) follow the document to its new
    /// path; another place's watches never see it (SEC-S1).
    pub fn rewatch(&mut self, place: vr_core::place::PlaceId, old: Option<&Path>, new: &Path) {
        if old == Some(new) {
            return;
        }
        let still_open = |p: &Path| {
            self.docs
                .iter()
                .zip(&self.views)
                .filter(|(d, v)| v.place == place && d.path.as_deref() == Some(p))
                .count()
        };
        let drop_old = old
            .filter(|p| still_open(p) == 0 && !self.is_config_file(place, p))
            .map(Path::to_path_buf);
        let Some(w) = self.watcher_of(place) else {
            return;
        };
        if let Some(p) = drop_old {
            w.unwatch(&p);
        }
        // place: guarded (`watcher_of(place)`: the document's own place's watches)
        if let Err(e) = w.watch(new) {
            let e = crate::ui::safe_text::sanitize(&e.to_string());
            let msg = self.tf("app.watch_failed", &[("error", &e)]);
            self.warn(msg);
        }
    }

    pub fn buffer_options(&self) -> BufferOptions {
        let tab_width = self.settings.tab_width.max(1);
        BufferOptions {
            tab_width,
            indent_unit: if self.settings.insert_spaces {
                " ".repeat(tab_width)
            } else {
                "\t".to_string()
            },
        }
    }

    pub fn set_active(&mut self, i: usize) {
        if i < self.docs.len() {
            // The document takes the editor area back from an editor-strip terminal.
            if self.editor_term.take().is_some() {
                self.dirty = true;
            }
            if i != self.active
                && let Some(d) = self.docs.get_mut(self.active)
            {
                d.buffer.break_undo_group();
            }
            if i != self.active {
                self.tab_switches += 1;
            }
            self.active = i;
            self.dirty = true;
        }
    }

    /// Removes tab `i` without asking (callers check for unsaved changes).
    pub fn close_doc(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        self.tab_closes += 1;
        let doc = self.docs.remove(i);
        let place = self.views.remove(i).place;
        crate::media::closed(self, doc.id());
        self.syntax.remove(i);
        // The watch is per place and path: another tab of the same file keeps needing it.
        let same_file = |app: &App, p: &Path| {
            app.docs
                .iter()
                .zip(&app.views)
                .any(|(d, v)| v.place == place && d.path.as_deref() == Some(p))
        };
        let shared = doc.path.as_deref().is_some_and(|p| same_file(self, p))
            // settings.toml and keymap.toml stay watched for the live reload (T24).
            || doc.path.as_deref().is_some_and(|p| self.is_config_file(place, p));
        if let (Some(p), false) = (&doc.path, shared)
            && let Some(w) = self.watcher_of(place)
        {
            w.unwatch(p);
        }
        if let Some(p) = doc.path.as_deref().filter(|p| !same_file(self, p)) {
            self.git.forget_doc(p);
        }
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.dirty = true;
    }

    /// Brings the active document's highlighter in step with its buffer (before each frame;
    /// other tabs catch up when they are shown) and shows why highlighting is off, once.
    pub fn sync_syntax(&mut self) {
        let i = self.active;
        if crate::media::is(self, i) {
            return;
        }
        let Some(doc) = self.docs.get(i) else {
            return;
        };
        let notice = self.syntax.sync(i, doc, self.settings.max_highlight_bytes);
        if let Some(n) = notice {
            let name = doc
                .path
                .as_deref()
                .map(|p| self.display_path(p))
                .unwrap_or_default();
            let level = if n.warning {
                NoticeLevel::Warning
            } else {
                NoticeLevel::Info
            };
            self.notify(level, format!("{name}: {}", n.text));
        }
    }

    pub fn active_doc(&self) -> Option<&Document> {
        self.docs.get(self.active)
    }

    pub fn active_doc_mut(&mut self) -> Option<&mut Document> {
        self.docs.get_mut(self.active)
    }

    pub fn active_view_mut(&mut self) -> Option<&mut View> {
        self.views.get_mut(self.active)
    }

    /// The active document if it may be edited; a read-only one gets a notice instead. Every
    /// text-changing key and command of the user goes through here; project replace and
    /// reloads from disk do not. The view follows the cursor afterwards.
    pub fn editable_doc(&mut self) -> Option<&mut Document> {
        let read_only = self.active_doc()?.read_only;
        if read_only {
            self.read_only_warning();
            return None;
        }
        self.sync_place();
        self.cursor_moved();
        self.docs.get_mut(self.active)
    }

    /// Every key, click, watcher event and tab change ends here: the place last active
    /// follows the focus (USER-13: code keeps it, nothing asks).
    pub(crate) fn sync_place(&mut self) {
        self.note_active_place();
    }

    /// Warning for an edit attempt on a document that is open read-only (not UTF-8, a media tab).
    pub(crate) fn read_only_warning(&mut self) {
        if crate::media::refuse(self, self.active) {
            return;
        }
        let Some(doc) = self.active_doc() else {
            return;
        };
        if let Some(title) = self.views.get(self.active).and_then(|v| v.title) {
            // The name the tab strip shows for the tab.
            let shown = if title == crate::changes::DIFF_TITLE {
                crate::changes::diff_tab_name(self).unwrap_or_else(|| title.to_string())
            } else {
                title.to_string()
            };
            self.warn(self.tf("app.read_only_generated", &[("title", &shown)]));
            return;
        }
        let what = not_utf8_reason(doc);
        let name = doc
            .path
            .clone()
            .map(|p| self.display_path(&p))
            .unwrap_or_else(|| self.t("app.file_word").to_string());
        self.warn(self.tf("app.read_only_why", &[("name", &name), ("why", &what)]));
    }

    /// The terminal was resized: redraw.
    pub fn on_resize(&mut self) {
        self.cursor_moved();
    }

    /// Marks the frame dirty and scrolls to the cursor on the next render.
    pub fn cursor_moved(&mut self) {
        if let Some(v) = self.views.get_mut(self.active) {
            v.follow_cursor = true;
        }
        self.dirty = true;
    }

    /// Display path of the active document ("" without one).
    pub fn active_name(&self) -> String {
        self.active_doc()
            .and_then(|d| d.path.as_deref())
            .map(|p| self.display_path(p))
            .unwrap_or_default()
    }

    /// Path relative to the project root when inside it; `root-name/relative` with several
    /// roots.
    pub fn display_path(&self, p: &Path) -> String {
        self.workspace.display_path(p)
    }

    // ---- notices -----------------------------------------------------------------------

    pub fn notify(&mut self, level: NoticeLevel, text: impl Into<String>) {
        let expires = (level == NoticeLevel::Info).then(|| Instant::now() + INFO_NOTICE_TTL);
        self.push_notice(Notice {
            level,
            text: text.into(),
            expires,
            until_next: false,
            detail: None,
        });
    }

    /// Adds a notice. The row shows the front one: a timed notice goes before those that stay
    /// until dismissed, so the reply to what the user just did is seen at once instead of
    /// expiring unseen behind a warning (timed ones keep their order among themselves).
    pub fn push_notice(&mut self, n: Notice) {
        self.notices.retain(|old| !old.until_next);
        let at = if n.expires.is_some() {
            self.notices
                .iter()
                .position(|old| old.expires.is_none())
                .unwrap_or(self.notices.len())
        } else {
            self.notices.len()
        };
        self.notices.insert(at, n);
        self.dirty = true;
    }

    /// Esc or a click dismisses the front notice; the next timed one gets a whole TTL from now.
    pub fn dismiss_notice(&mut self) {
        self.notices.pop_front();
        let floor = Instant::now() + INFO_NOTICE_TTL;
        if let Some(t) = self.notices.front_mut().and_then(|n| n.expires.as_mut()) {
            *t = (*t).max(floor);
        }
        self.dirty = true;
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.notify(NoticeLevel::Info, text);
    }

    /// The interface language in use (`settings.language`, AC-19); read on every frame, so a
    /// change shows at once.
    pub fn lang(&self) -> crate::i18n::Lang {
        self.settings.language
    }

    /// Interface text `key` in the language in use (see [`crate::i18n`]).
    pub fn t(&self, key: &'static str) -> &'static str {
        crate::i18n::t(self.lang(), key) // i18n-scan: forwards
    }

    /// The title of command `spec` in the language in use.
    pub fn cmd_title(&self, spec: &commands::registry::CommandSpec) -> &'static str {
        crate::i18n::command_title(self.lang(), spec.name, spec.title)
    }

    /// [`App::t`] with its `{name}` placeholders filled from `args`.
    pub fn tf(&self, key: &'static str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        crate::i18n::tf(self.lang(), key, args) // i18n-scan: forwards
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.notify(NoticeLevel::Warning, text);
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.notify(NoticeLevel::Error, text);
    }

    /// Drops expired info notices and runs a find rescan whose typing pause is over.
    pub fn tick(&mut self, now: Instant) {
        self.restore_unseen_focus();
        crate::session::tick(self, now);
        crate::remote::tick(self, now);
        crate::ssh_conn::tick(self, now);
        commands::welcome_ws::sync(self);
        commands::dialog::tick(self, now);
        crate::place_jobs::drain(self);
        crate::media::tick(self, now);
        crate::git::tick(self, now);
        crate::changes::tick(self, now);
        crate::newest::tick(self, now);
        commands::find::poll(self, now);
        commands::explorer::auto_reveal(self);
        // The welcome screen is the only reader of the monitor: nothing is read behind a file or a panel that covers it.
        // Before the first frame nothing is known: sample as usual.
        let covered = self.layout.status.height > 0 && self.layout.editor.height == 0;
        // The root sampled is LOCAL's (`active_root` never names a server folder, AC-R17).
        let welcome_drawn = crate::ui::welcome::visible(self) && !covered;
        // No folder open (empty workspace): the home folder's filesystem.
        // Only while the welcome is drawn: nothing reads the figure otherwise.
        if welcome_drawn {
            let root = self.active_root().and_then(|r| r.local_path());
            if let Some(dir) = root
                && self.monitor.disk_path() != dir
            {
                let dir = dir.to_path_buf();
                self.monitor.set_disk_path(&dir);
            } else if root.is_none()
                && let Some(home) = crate::session::home_dir()
                && self.monitor.disk_path() != home
            {
                self.monitor.set_disk_path(&home);
            }
        }
        if self.monitor.tick(now, welcome_drawn) {
            let branch = self
                .active_root()
                .and_then(|r| self.git.branch_of_root(r.local_path()?));
            self.monitor.branch = branch;
            if self.workspace.is_multi() {
                self.refresh_root_info();
            }
            self.dirty = true;
        }
        // Terminal full screen (f11) draws no notice row (D325). The row shows the front notice, so a timed
        // notice at place k keeps k+1 whole TTLs: once the IDE layout is back, each one is in
        // front for at least a TTL before it goes.
        if commands::terminal::full_screen(self) {
            let mut floor = now;
            for n in &mut self.notices {
                floor += INFO_NOTICE_TTL;
                if let Some(t) = &mut n.expires {
                    *t = (*t).max(floor);
                }
            }
        } else {
            // A timed notice does not age while another one is in front: once it reaches the
            // front it still has a whole TTL.
            for n in self.notices.iter_mut().skip(1) {
                if let Some(t) = &mut n.expires {
                    *t = (*t).max(now + INFO_NOTICE_TTL);
                }
            }
        }
        if self.terminal.copied_until.is_some_and(|t| t <= now) {
            self.terminal.copied_until = None;
            self.dirty = true;
        }
        let before = self.notices.len();
        self.notices.retain(|n| n.expires.is_none_or(|t| t > now));
        if self.notices.len() != before {
            self.dirty = true;
        }
    }

    /// The one key every place shows for `cmd` (USER-5, D261). The default keymap has one key
    /// per command; with a user keymap that adds more, the shortest key this terminal can send
    /// wins (a key it cannot send only when nothing else is bound). Without a keymap key, the
    /// built-in key of the editor (`tab`); `None` when there is neither.
    pub fn display_key(&self, cmd: &str) -> Option<String> {
        // Each key with whether a legacy terminal sends it.
        let keys: Vec<(bool, String)> = self
            .keymap
            .keys_for(cmd)
            .iter()
            .map(|k| (!legacy_unreachable(k), k.to_string()))
            .collect();
        let pick = |only_reachable: bool| {
            keys.iter()
                .filter(|(ok, _)| !only_reachable || *ok)
                .map(|(_, s)| s.clone())
                .min_by_key(String::len)
        };
        pick(!self.keyboard_enhanced)
            .or_else(|| pick(false))
            .or_else(|| builtin_key(cmd).map(str::to_owned))
    }

    /// The key to name in a notice or hint for `cmd` (never hard-coded, USER-1). A key this
    /// terminal cannot send is named as the way `--tui` reaches it: the palette key and the
    /// command's title (USER-5).
    pub fn key_hint(&self, cmd: &str) -> String {
        let Some(key) = self.display_key(cmd) else {
            return format!("run {cmd}");
        };
        let unsendable = !self.keyboard_enhanced
            && key
                .parse::<KeyChord>()
                .is_ok_and(|k| legacy_unreachable(&k));
        let palette = self
            .display_key("app.palette")
            .filter(|p| p.parse::<KeyChord>().is_ok_and(|k| !legacy_unreachable(&k)));
        match (unsendable, palette, commands::find(cmd)) {
            (true, Some(p), Some(spec)) => format!("{p} → {}", self.cmd_title(spec)),
            _ => key,
        }
    }

    /// The recovery-name prefix of place `id`'s buffers: `None` for LOCAL (no prefix), the SSH
    /// place's [`crate::recovery::place_prefix`] otherwise. A place no longer in the window
    /// still gets a prefix of its own (its id), so its buffers never take a local file's name.
    pub fn recovery_place_of(&self, id: vr_core::place::PlaceId) -> Option<String> {
        if id.is_local() {
            return None;
        }
        Some(match self.places.ssh(id) {
            Some(s) => s.recovery_prefix(),
            None => crate::recovery::place_prefix(&format!("place-{}", id.0), &[0; 16]),
        })
    }

    /// Writes the unsaved buffers of `idxs` to the recovery directory before they are
    /// discarded. Returns the files written; `Err` (with the message to show) when any buffer
    /// could not be written, and then the caller must not discard anything.
    pub fn keep_discarded(&mut self, idxs: &[usize]) -> Result<Vec<PathBuf>, String> {
        let Some(dir) = self.recovery_dir.clone() else {
            return Ok(Vec::new());
        };
        // Each place's buffers are named with that place's prefix (plan ssh-ws §2 Recovery).
        let mut by_place: std::collections::BTreeMap<vr_core::place::PlaceId, Vec<&Document>> =
            Default::default();
        for &i in idxs {
            if let (Some(d), Some(v)) = (self.docs.get(i), self.views.get(i))
                && d.is_modified()
            {
                by_place.entry(v.place).or_default().push(d);
            }
        }
        let count: usize = by_place.values().map(Vec::len).sum();
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut written = Vec::new();
        for (place, docs) in &by_place {
            let prefix = self.recovery_place_of(*place);
            // Each place's files are named relative to that place's own folders (a server
            // file is never named after a LOCAL root of the same path).
            let empty = crate::workspace::Workspace::empty();
            let ws = crate::place_jobs::workspace_of(self, *place).unwrap_or(&empty);
            written.extend(crate::recovery::write_docs_at(
                docs,
                ws,
                prefix.as_deref(),
                &dir,
            ));
        }
        if written.len() == count {
            Ok(written)
        } else {
            Err(format!(
                "could not write the unsaved changes to {}; nothing was discarded",
                dir.display()
            ))
        }
    }

    // ---- dialogs -----------------------------------------------------------------------

    /// Opens a modal dialog; it replaces any open one (an SSH dialog waits) and closes the palette.
    pub fn open_dialog(&mut self, widget: DialogWidget, action: DialogAction) {
        commands::ssh_dialogs::hold(self);
        commands::palette::close(self);
        self.explorer.menu = None;
        self.dialog = Some(Dialog { widget, action });
        self.modal_since = Some(self.now());
        self.dirty = true;
    }

    /// Hands a dialog's answer to its action (which may open the next dialog).
    fn answer_dialog(&mut self, outcome: Outcome) {
        if outcome == Outcome::Pending {
            return;
        }
        if let Some(d) = self.dialog.take() {
            commands::dialog::answer(self, d, outcome);
        }
    }

    // ---- input -------------------------------------------------------------------------

    /// Runs a command by name; errors become notices. Returns false for unknown names.
    pub fn run_command(&mut self, name: &str, args: CmdArgs) -> bool {
        let Some(spec) = commands::find(name) else {
            self.warn(self.tf("app.unknown_command", &[("name", &format!("{name:?}"))]));
            return false;
        };
        // A command may choose where the keys go, also the part that has them.
        self.unseen_focus = None;
        // The command guard (SEC-R8): one table decides what a remote window may run.
        if !self.place_allows(crate::place_table::command(name)) {
            self.dirty = true;
            return true;
        }
        #[cfg(test)]
        self.ran.push(name.to_owned());
        if let Err(e) = (spec.run)(self, args) {
            self.error(format!("{}: {e}", self.cmd_title(spec)));
        }
        self.sync_place();
        self.sync_explorer_watches();
        self.dirty = true;
        true
    }

    /// Routing: an open dialog takes every key; then the palette's built-in keys; Esc
    /// dismisses a notice; the editor's built-in keys; finally the keymap for the focus.
    pub fn handle_key(&mut self, key: KeyEvent) {
        self.handle_key_at(key, Instant::now());
    }

    /// [`App::handle_key`] at time `now`.
    pub fn handle_key_at(&mut self, key: KeyEvent, now: Instant) {
        self.event_time = Some(now);
        crate::changes::before_input(self);
        self.route_key(key, now);
        crate::changes::after_input(self);
        self.event_time = None;
        self.sync_place();
        self.sync_explorer_watches();
    }

    fn route_key(&mut self, key: KeyEvent, now: Instant) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        // No binding syntax names super (cmd) or hyper, and no terminal encoding carries them:
        // dropping the modifier would type the letter or run the plain key's binding.
        if key
            .modifiers
            .intersects(KeyModifiers::SUPER | KeyModifiers::HYPER)
        {
            return;
        }
        self.input_count += 1;
        self.dirty = true;
        if self.focus != Focus::Explorer || self.dialog.is_some() || self.explorer.menu.is_some() {
            self.explorer_space_pending = false;
        }
        let enter_ignored = key.code == KeyCode::Enter && self.enter_is_not_deliberate(&key, now);
        if key.code == KeyCode::Enter {
            self.last_enter = Some(now);
        }
        if self.modal_open() && enter_ignored {
            return;
        }
        if !self.input_to_drawn_part(Some(&key)) {
            return;
        }
        if self.dialog.is_some() {
            let outcome = commands::dialog::handle_key(self, &key, now);
            self.answer_dialog(outcome);
            return;
        }
        if commands::ssh_form::handle_key(self, &key, now) {
            return;
        }
        if let Some((p, _)) = &mut self.folder_picker {
            let outcome = p.handle_key(&key);
            self.answer_folder_picker(outcome);
            return;
        }
        // The explorer's right-click menu takes the keys it uses (T23).
        if let Some(menu) = &self.explorer.menu {
            // A terminal tab's menu (AC-TM6) is not the explorer's: it keeps the keys anywhere.
            if !menu.is_terminal() && (self.focus != Focus::Explorer || !self.explorer.visible) {
                self.explorer.menu = None;
            } else if commands::explorer_menu::handle_key(self, &key) {
                return;
            }
        }
        // A terminal tab's rename field takes the keys it uses (AC-TM6).
        if commands::terminal::rename_key(self, &key) {
            return;
        }
        if self.focus == Focus::Palette && commands::palette::handle_key(self, &key) {
            return;
        }
        // A focused terminal takes every key but its own table (D8); elsewhere a legacy
        // terminal's NUL stands for ctrl+` (D185).
        if commands::terminal::handle_key(self, &key)
            || commands::terminal::legacy_toggle(self, &key)
        {
            return;
        }
        // The find box uses Esc itself in either scope (close / back to the editor).
        // Keys never go to a Project-scope box that is not shown.
        if self.focus == Focus::Search && !self.search.visible {
            self.focus = Focus::Editor;
        }
        if self.focus == Focus::FindBar && commands::find::handle_key(self, &key) {
            return;
        }
        if self.focus == Focus::Search && commands::search::handle_key(self, &key) {
            return;
        }
        if key.code == DISMISS_KEY && key.modifiers.is_empty() && !self.notices.is_empty() {
            self.dismiss_notice();
            return;
        }
        // Keys never go to a CHANGES list that is not drawn: its Keep and Revert act unseen.
        if self.focus == Focus::Changes
            && self.changes.shown
            && crate::changes::handle_key(self, &key)
        {
            return;
        }
        // The explorer's navigation keys are built in like the editor's cursor keys, but a
        // chord the keymap binds for the explorer is the user's (USER-1) and goes to it.
        if self.focus == Focus::Explorer {
            let bound = chord_from_key(&key, self.keyboard_enhanced)
                .is_some_and(|c| self.keymap.command_for_in(Context::Explorer, &c).is_some());
            // `space space` is built in (a keymap binding has one key);
            // one space alone does nothing, as before.
            let pending = std::mem::take(&mut self.explorer_space_pending);
            if !bound && key.code == KeyCode::Char(' ') && key.modifiers.is_empty() {
                if pending {
                    self.run_command("explorer.goto_file", CmdArgs::None);
                } else {
                    self.explorer_space_pending = true;
                }
                return;
            }
            if !bound && commands::explorer::handle_builtin_key(self, &key) {
                return;
            }
        }
        if commands::welcome_ws::handle_key(self, &key) {
            return;
        }
        // Built-in cursor and typing keys come first: the plan keeps them out of the keymap.
        if self.focus == Focus::Editor && crate::changes::handle_diff_key(self, &key) {
            return;
        }
        if crate::media::handle_key(self, &key, enter_ignored) {
            return;
        }
        if self.focus == Focus::Editor && commands::edit::handle_builtin_key(self, &key) {
            return;
        }
        let Some(chord) = chord_from_key(&key, self.keyboard_enhanced) else {
            return;
        };
        if let Some(cmd) = self.keymap.command_for_in(self.focus.context(), &chord) {
            let cmd = cmd.to_owned();
            // A command started from the palette's context acts on the editor.
            commands::palette::close(self);
            self.run_command(&cmd, CmdArgs::None);
        }
    }

    /// The part `focus` names has cells in the window. Judged from the last frame's window
    /// size and the parts shown now, so a part that a key showed or hid before the next frame
    /// (keys handled in one batch) counts as that frame will draw it. Before the first frame
    /// nothing is known and every part counts as drawn. In a window with no cells nothing is.
    pub(crate) fn part_drawn(&self, focus: Focus) -> bool {
        let Some(area) = self.frame_area else {
            return true;
        };
        if area.is_empty() {
            return false;
        }
        // The terminal that has the keys fills a window of two rows or more (the renderer's
        // condition); one row lays out the IDE as usual.
        if area.height >= 2 && commands::terminal::full_screen(self) {
            return true;
        }
        let l = &self.layout;
        // A full-screen frame lays out only a terminal and the status row: the frame after it
        // lays out the IDE again, with an editor area.
        let full_frame = l.status.height > 0 && l.tabs.height == 0 && !l.editor_hidden;
        match focus {
            // The palette draws over the window; `terminal::handle_key` keeps the keys off a
            // panel that is hidden or covered.
            Focus::Palette | Focus::Terminal => true,
            // A window of three rows or more has a side column; a shorter one is all editor area.
            Focus::Explorer | Focus::Changes => {
                area.height >= 3 && crate::ui::layout::explorer_width(area.width) > 0
            }
            // Only the terminal panel takes all of the editor area's rows.
            // Content opened since a frame that hid it is drawn by the next one.
            Focus::Editor if l.editor_hidden => !self.nothing_for_editor(),
            Focus::Editor => full_frame || !l.editor.is_empty() || !self.terminal.visible,
            // The find box's fields leave the editor column at least one row.
            Focus::FindBar | Focus::Search => {
                let below = if l.terminal_sep.width == 0 {
                    l.terminal_top.height + l.terminal.height
                } else {
                    0
                };
                full_frame || l.editor_hidden || l.find_bar.height + l.editor.height + below >= 2
            }
        }
    }

    /// No tab, no find box and no welcome: the editor part has nothing to show.
    pub(crate) fn nothing_for_editor(&self) -> bool {
        self.docs.is_empty()
            && self.terminal.editor.is_empty()
            && crate::ui::find_bar::field_rows(self) == 0
            && !crate::ui::welcome::visible(self)
    }

    /// A frame that hid the editor part moves the keys off it, to the panel, else the side
    /// column; they go back once it is drawn again.
    pub(crate) fn leave_hidden_editor(&mut self) {
        if self.layout.editor_hidden
            && self.focus == Focus::Editor
            && let Some(to) = self.stand_in()
        {
            self.unseen_focus = Some((Focus::Editor, to));
            self.focus = to;
        }
    }

    /// Keys and pastes never act on a part the window gives no cells: a drawn part takes them
    /// ([`App::stand_in`]), else they are dropped (dialogs and the palette are not drawn then
    /// either). False when the input goes no further: dropped, or run as the find box's command.
    fn input_to_drawn_part(&mut self, key: Option<&KeyEvent>) -> bool {
        self.restore_unseen_focus();
        if self.part_drawn(self.focus) {
            self.settle_in_stand_in();
            return true;
        }
        // Run here, the key meets nothing that reads keys for the editor area it has no cells in.
        if let Some(cmd) = key.and_then(|k| self.find_box_command(k)) {
            self.run_command(cmd, CmdArgs::None);
            return false;
        }
        let Some(to) = self.stand_in() else {
            return false;
        };
        let was = self.unseen_focus.map_or(self.focus, |(was, _)| was);
        self.unseen_focus = Some((was, to));
        self.focus = to;
        true
    }

    /// Input that reaches the part standing in for a hidden editor part makes it keep the keys.
    fn settle_in_stand_in(&mut self) {
        if self.layout.editor_hidden
            && !self.modal_open()
            && self.unseen_focus == Some((Focus::Editor, self.focus))
        {
            self.unseen_focus = None;
        }
    }

    /// The find box command `key` is the editor's chord for, while a file editor has the keys
    /// but no cells and the window draws the box (its row comes before the terminal panel's).
    /// `None` while something else reads the keys first: a modal, a rename field, a terminal.
    fn find_box_command(&self, key: &KeyEvent) -> Option<&'static str> {
        let t = &self.terminal;
        let renaming = t
            .tabs
            .iter()
            .chain(&t.editor)
            .any(|tab| t.rename_field(tab.id()).is_some());
        if self.focus != Focus::Editor
            || self.modal_open()
            || renaming
            || commands::terminal::shown_editor(self).is_some()
            || !self.part_drawn(Focus::FindBar)
        {
            return None;
        }
        let chord = chord_from_key(key, self.keyboard_enhanced)?;
        let bound = self.keymap.command_for_in(Context::Editor, &chord)?;
        ["find.open", "find.replace_open"]
            .into_iter()
            .find(|c| *c == bound)
    }

    /// The drawn part that takes the keys of a part with no cells: the editor area, else the
    /// terminal panel that took its cells, else the side column; `None` when none is drawn.
    fn stand_in(&self) -> Option<Focus> {
        if self.part_drawn(Focus::Editor) {
            return Some(Focus::Editor);
        }
        if !self.part_drawn(Focus::Terminal) {
            return None;
        }
        if self.terminal.visible && !self.terminal.tabs.is_empty() {
            return Some(Focus::Terminal);
        }
        let side = if self.changes.shown {
            Focus::Changes
        } else if self.explorer.visible {
            Focus::Explorer
        } else {
            return None;
        };
        self.part_drawn(side).then_some(side)
    }

    /// The part is shown (open, visible) whatever room the window gives it.
    fn part_shown(&self, focus: Focus) -> bool {
        match focus {
            Focus::Editor => true,
            Focus::Palette => self.palette.is_some(),
            Focus::Explorer => self.explorer.visible && !self.changes.shown,
            Focus::Changes => self.changes.shown,
            Focus::FindBar => self.find.open,
            Focus::Search => self.search.visible,
            Focus::Terminal => self.terminal.visible && !self.terminal.tabs.is_empty(),
        }
    }

    /// The first part of [`App::unseen_focus`] gets the keys once it is drawn, while the
    /// second still has them and the first is shown; in any other case the pair is cleared.
    fn restore_unseen_focus(&mut self) {
        let Some((was, to)) = self.unseen_focus else {
            return;
        };
        if self.focus != to || !self.part_shown(was) {
            self.unseen_focus = None;
        } else if self.part_drawn(was) {
            self.focus = was;
            self.unseen_focus = None;
            self.dirty = true;
        }
    }

    /// A dialog, the folder picker, the palette, a right-click menu or the SSH form is open and
    /// takes the keys before the part that has the focus.
    pub(crate) fn modal_open(&self) -> bool {
        self.dialog.is_some()
            || self.folder_picker.is_some()
            || self.focus == Focus::Palette
            || self.explorer.menu.is_some()
            || commands::ssh_form::is_open(self)
    }

    /// An Enter that a dialog or the palette must not take: a labelled repeat, one within
    /// [`ENTER_SETTLE`] of the dialog opening (typed for what was there before), or one within
    /// [`ENTER_REPEAT_GAP`] of the previous Enter (legacy auto-repeat of a held key).
    fn enter_is_not_deliberate(&self, key: &KeyEvent, now: Instant) -> bool {
        let within = |t: Option<Instant>, d: Duration| {
            t.is_some_and(|t| now.saturating_duration_since(t) < d)
        };
        key.kind == KeyEventKind::Repeat
            || within(self.modal_since, self.enter_settle)
            || within(self.last_enter, self.enter_repeat_gap)
    }

    /// An input method composed or committed text (window frontend); `composing`: a
    /// composition is open now.
    pub fn ime_input(&mut self, composing: bool) {
        self.input_count += 1;
        self.composing = composing;
        self.dirty = true;
    }

    /// Where the keys go now; see [`KeysAt`].
    pub(crate) fn keys_at(&self) -> KeysAt {
        KeysAt {
            focus: self.focus,
            active: self.active,
            inputs: self.input_count,
        }
    }

    /// The keys are still where they were at `then`: nothing typed, composed or clicked since,
    /// and no composition open.
    pub(crate) fn keys_unmoved(&self, then: KeysAt) -> bool {
        !self.composing && self.keys_at() == then
    }

    /// Time of the event being handled.
    pub(crate) fn now(&self) -> Instant {
        self.event_time.unwrap_or_else(Instant::now)
    }

    /// Bracketed paste from the terminal.
    pub fn handle_paste(&mut self, text: &str) {
        self.input_count += 1;
        self.dirty = true;
        self.explorer_space_pending = false;
        if !self.input_to_drawn_part(None) {
            return;
        }
        if let Some(d) = &mut self.dialog {
            d.widget.handle_paste(text);
            return;
        }
        if commands::ssh_form::handle_paste(self, text) {
            return;
        }
        if let Some((p, _)) = &mut self.folder_picker {
            p.handle_paste(text);
            return;
        }
        if commands::terminal::rename_paste(self, text) {
            return;
        }
        match self.focus {
            Focus::Palette => commands::palette::paste(self, text),
            Focus::FindBar => commands::find::paste(self, text),
            Focus::Search => commands::search::paste(self, text),
            // Nothing in the explorer or the changes list takes text.
            Focus::Explorer | Focus::Changes => {}
            // An editor-strip terminal in the editor area takes the paste, as a focused one.
            Focus::Editor if commands::terminal::editor_has_keys(self) => {
                commands::terminal::paste(self, text)
            }
            Focus::Editor => commands::edit::insert_pasted(self, text),
            Focus::Terminal => commands::terminal::paste(self, text),
        }
    }

    /// Click places the cursor (shift+click extends), drag selects, the wheel scrolls the
    /// view without moving the cursor, a click on a tab activates it.
    pub fn handle_mouse(&mut self, ev: MouseEvent) {
        self.handle_mouse_at(ev, Instant::now());
    }

    /// `handle_mouse` with an injectable clock (double click timing).
    pub fn handle_mouse_at(&mut self, ev: MouseEvent, now: Instant) {
        match ev.kind {
            MouseEventKind::Down(b) | MouseEventKind::Drag(b) => self.mouse_held = Some(b),
            MouseEventKind::Up(_) | MouseEventKind::Moved => self.mouse_held = None,
            _ => {}
        }
        if ev.column == crate::divider::OFF_WINDOW && ev.row == crate::divider::OFF_WINDOW {
            self.pointer_at = None;
            self.clear_divider_hover();
            return;
        }
        self.pointer_at = Some(crate::divider::PointerAt::from(&ev));
        self.event_time = Some(now);
        // A motion draws a frame only when something drawn changed with it.
        let motion = (ev.kind == MouseEventKind::Moved).then(|| (self.dirty, self.hover_key()));
        crate::changes::before_input(self);
        self.route_mouse(ev);
        crate::changes::after_input(self);
        self.update_divider_hover(&ev);
        if let Some((dirty, hover)) = motion {
            // The same link keeps what the last frame knew about it (its target was seen).
            if let (Some(before), Some(now)) = (&self.links.before, &self.links.hover)
                && before.same(now)
            {
                self.links.hover = self.links.before.take();
            }
            self.dirty = dirty || self.hover_key() != hover;
        }
        self.event_time = None;
        self.sync_place();
        self.sync_explorer_watches();
    }

    /// Everything a mouse motion can change on screen.
    fn hover_key(&self) -> HoverKey {
        HoverKey {
            menu: self.explorer.menu.as_ref().map(|m| m.selected),
            link: self.links.hover.as_ref().map(|h| h.key()),
            marks: self.terminal.mark_hovers(),
            divider: self.divider_hover,
            focus: self.focus,
            notices: self.notices.len(),
        }
    }

    fn route_mouse(&mut self, ev: MouseEvent) {
        if matches!(ev.kind, MouseEventKind::Down(_)) {
            self.input_count += 1;
            // A press is the user's choice of where the keys go.
            self.unseen_focus = None;
            self.media.drag = None;
        }
        // A link stays underlined only while ctrl moves over it (the views set it again); the
        // link hook compares a ctrl+press with what the last frame showed.
        self.links.before = self.links.hover.take();
        // A command mark's hover shows only while the pointer rests on the mark.
        self.terminal.clear_mark_hover();
        // A ctrl change under a still pointer: only the link hover follows it (no menu row,
        // selection or program motion report).
        if crate::links::modifiers_only(&ev) {
            crate::links::follow_modifiers(self, &ev);
            self.dirty = true;
            return;
        }
        self.explorer_space_pending = false;
        // The first half of a tab double click lasts until the next mouse event other than a
        // release or a move: a drag, the wheel or a press anywhere but on a tab breaks it.
        let tab_click = match ev.kind {
            MouseEventKind::Up(_) | MouseEventKind::Moved => self.last_tab_click,
            _ => self.last_tab_click.take(),
        };
        let inside = |r: ratatui::layout::Rect| {
            ev.column >= r.x
                && ev.column < r.x + r.width
                && ev.row >= r.y
                && ev.row < r.y + r.height
        };
        self.dirty = true;
        let overlay = self.dialog.is_some()
            || self.ssh.form.open.is_some()
            || self.folder_picker.is_some()
            || self.explorer.menu.is_some()
            || self.palette.is_some()
            || inside(self.layout.notice)
            || inside(self.layout.terminal);
        if overlay && ev.kind == MouseEventKind::Down(MouseButton::Left) {
            self.media.overlay_press = Some(self.now());
        }
        if self.dialog.is_some() {
            let outcome = commands::dialog::handle_mouse(self, &ev, self.now());
            self.answer_dialog(outcome);
            return;
        }
        // The picker is modal: a click outside it does nothing.
        let now = self.now();
        if commands::ssh_form::handle_mouse(self, &ev, now) {
            return;
        }
        if let Some((p, _)) = &mut self.folder_picker {
            let outcome = p.handle_mouse_at(&ev, now);
            self.answer_folder_picker(outcome);
            return;
        }
        // A press anywhere saves an open tab rename (AC-TM6), then does what it does.
        commands::terminal::rename_press(self, &ev);
        // An open explorer menu sees every mouse event first (T23).
        if commands::explorer_menu::handle_mouse(self, &ev) {
            return;
        }
        if self.palette.is_some() {
            commands::palette::handle_mouse(self, &ev);
            return;
        }
        if commands::terminal::handle_mouse(self, &ev) {
            return;
        }
        // A click on the notice dismisses it without moving the focus: a focused terminal
        // keeps Esc for its program.
        if inside(self.layout.notice) {
            if matches!(ev.kind, MouseEventKind::Down(MouseButton::Left)) {
                self.dismiss_notice();
            }
            return;
        }
        let l = self.layout;
        if inside(l.explorer) {
            if self.changes.shown {
                crate::changes::handle_mouse(self, &ev);
                return;
            }
            commands::explorer::handle_mouse(self, &ev);
            return;
        }
        if inside(l.find_bar) {
            commands::find::handle_mouse(self, &ev);
            return;
        }
        if matches!(ev.kind, MouseEventKind::Down(_))
            && !l.editor_hidden
            && matches!(
                self.focus,
                Focus::Explorer | Focus::Changes | Focus::Search | Focus::FindBar | Focus::Terminal
            )
        {
            self.focus = Focus::Editor;
        }
        // An editor-strip terminal shown in the editor area: the mouse there is its own and never
        // reaches the document under it.
        if inside(l.editor) && commands::terminal::editor_mouse(self, &ev) {
            return;
        }
        if crate::media::handle_mouse(self, &ev) {
            return;
        }
        match ev.kind {
            // An editor-strip terminal's tab menu: Rename and Close (AC-TM6).
            MouseEventKind::Down(MouseButton::Right) if inside(l.tabs) => {
                use crate::ui::tabs::Part;
                let part =
                    crate::ui::tabs::hit_part(self, ev.column - l.tabs.x, l.tabs_strip().width);
                if let Some(Part::Close(i) | Part::Label(i)) = part
                    && let Some(k) = commands::terminal::strip_terminal(self, i)
                {
                    let id = self.terminal.editor[k].id();
                    commands::explorer_menu::open_terminal(self, id, ev.column, ev.row);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if inside(l.tabs) {
                    use crate::ui::tabs::Part;
                    let part =
                        crate::ui::tabs::hit_part(self, ev.column - l.tabs.x, l.tabs_strip().width);
                    // Entries after the documents are editor-strip terminals (D1).
                    let on_term = part.and_then(|p| {
                        let (Part::Close(i) | Part::Label(i)) = p;
                        commands::terminal::strip_terminal(self, i).map(|k| (p, k))
                    });
                    if let Some((p, k)) = on_term {
                        if matches!(p, Part::Close(_)) {
                            commands::terminal::close_editor_asking(self, k);
                        } else {
                            commands::terminal::show_editor_tab(self, k);
                        }
                    } else if let Some(Part::Close(i)) = part {
                        commands::file::request_close(self, i);
                    } else if let Some(Part::Label(i)) = part {
                        self.set_active(i);
                        let now = self.now();
                        // By tab, not by column: when the first press scrolled an overflowing
                        // bar, a second press on that tab where it is now still counts.
                        let double = tab_click.is_some_and(|(j, t)| {
                            j == i && now.saturating_duration_since(t) <= TAB_DOUBLE_CLICK
                        });
                        if double {
                            if self.docs[i].path.is_some() {
                                self.run_command("explorer.reveal", CmdArgs::None);
                            }
                        } else {
                            self.last_tab_click = Some((i, now));
                        }
                    }
                } else if crate::ui::welcome::visible(self) && inside(l.editor) {
                    // The welcome screen: a recent file row opens it; a recent workspace line opens it; the
                    // Add workspace button runs its command.
                    use crate::ui::welcome::WelcomeHit;
                    match self.welcome_hit(ev.column, ev.row) {
                        Some(WelcomeHit::AddWorkspace) => self.add_workspace_action(),
                        Some(WelcomeHit::ConnectSsh) => commands::welcome_ws::connect_ssh(self),
                        Some(WelcomeHit::Ssh(id)) => commands::welcome_ws::open_ssh(self, id),
                        Some(WelcomeHit::Workspace(entry)) => {
                            commands::welcome_ws::open(self, &entry)
                        }
                        Some(WelcomeHit::Recent(i)) => {
                            if let Some(path) = self.recent.get(i).cloned()
                                && let Err(e) = self.open_path(&path)
                            {
                                self.warn(e.to_string());
                            }
                        }
                        None => {}
                    }
                } else if inside(l.editor)
                    && let Some(pos) = self.char_at_screen(ev.column, ev.row)
                {
                    let extend = ev.modifiers.contains(KeyModifiers::SHIFT);
                    if let Some(doc) = self.active_doc_mut() {
                        let anchor = if extend {
                            doc.buffer.selection().primary().anchor
                        } else {
                            pos
                        };
                        doc.buffer.set_selection(Selection::single(anchor, pos));
                    }
                    self.dragging = true;
                    self.cursor_moved();
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                let bottom = (l.editor.y + l.editor.height).max(1) - 1;
                let row = ev.row.clamp(l.editor.y, bottom.max(l.editor.y));
                if let Some(pos) = self.char_at_screen(ev.column, row)
                    && let Some(doc) = self.active_doc_mut()
                {
                    let anchor = doc.buffer.selection().primary().anchor;
                    doc.buffer.set_selection(Selection::single(anchor, pos));
                    self.cursor_moved();
                }
            }
            MouseEventKind::Up(MouseButton::Left) => self.dragging = false,
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if inside(l.editor) => {
                let down = ev.kind == MouseEventKind::ScrollDown;
                let last = self
                    .active_doc()
                    .map_or(0, |d| d.buffer.text().len_lines().saturating_sub(1));
                if let Some(v) = self.views.get_mut(self.active) {
                    v.top = if down {
                        (v.top + WHEEL_LINES).min(last)
                    } else {
                        v.top.saturating_sub(WHEEL_LINES)
                    };
                    v.follow_cursor = false;
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    /// What the last drawn welcome screen has at the cell.
    pub(crate) fn welcome_hit(
        &self,
        column: u16,
        row: u16,
    ) -> Option<crate::ui::welcome::WelcomeHit> {
        self.welcome_hits
            .iter()
            .find(|(r, _)| r.contains((column, row).into()))
            .map(|(_, h)| h.clone())
    }

    /// Char offset under a screen cell of the editor area.
    fn char_at_screen(&self, column: u16, row: u16) -> Option<usize> {
        let doc = self.active_doc()?;
        let view = self.views.get(self.active)?;
        let area = self.layout.editor;
        let rope = doc.buffer.text();
        let gutter = crate::ui::editor_view::gutter_width(rope).min(area.width);
        let gutter = gutter + crate::git::blame_width(self, area.width, gutter);
        let last = rope.len_lines().saturating_sub(1);
        let line = (view.top + usize::from(row.saturating_sub(area.y))).min(last);
        let x = usize::from(column.saturating_sub(area.x + gutter));
        let tw = doc.buffer.options().tab_width;
        let slice = rope.line(line);
        Some(
            rope.line_to_char(line)
                + crate::ui::editor_view::char_at_screen_col(slice, view.left, x, tw),
        )
    }

    /// Applies a watcher event (AC-7): an unmodified document reloads; a modified one keeps
    /// the buffer, its tab is marked and the Reload / Keep mine prompt opens.
    pub fn handle_fs_event(&mut self, ev: FsEvent) {
        self.apply_fs_event(ev);
        commands::explorer::flush(self);
        self.sync_explorer_watches();
        self.sync_place();
    }

    /// [`App::handle_fs_event`] without re-reading the explorer folders it touched.
    fn apply_fs_event(&mut self, ev: FsEvent) {
        commands::explorer::on_fs_event(self, &ev);
        crate::git::on_fs_event(self, &ev);
        // settings.toml / keymap.toml changed by another program (T24): applied at once. A file
        // removed or renamed away is not read (editors do that for a moment while saving).
        match &ev {
            FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Renamed(_, p) => {
                self.config_file_changed(p, false)
            }
            FsEvent::Removed(_) | FsEvent::Rescan(_) | FsEvent::Error(_) => {}
        }
        match ev {
            FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) => self.recheck(&p),
            FsEvent::Renamed(from, to) => {
                self.recheck(&from);
                self.recheck(&to);
            }
            FsEvent::Rescan(dir) => {
                let paths: Vec<PathBuf> = self
                    .docs
                    .iter()
                    .filter_map(|d| d.path.clone())
                    .filter(|p| p.starts_with(&dir))
                    .collect();
                for p in paths {
                    self.recheck(&p);
                }
            }
            FsEvent::Error(msg) => self.warn(self.tf("app.watch_error", &[("error", &msg)])),
        }
    }

    /// Compares the open document at `path` with the disk: reload when unmodified, otherwise
    /// keep the buffer and mark the tab.
    /// An event of the local watcher names a LOCAL file: a server file of the same path is
    /// another file and is never checked here (its place's watches report it, SEC-S1).
    fn recheck(&mut self, path: &Path) {
        let Some(i) = self
            .docs
            .iter()
            .zip(&self.views)
            .position(|(d, v)| v.place.is_local() && d.path.as_deref() == Some(path))
        else {
            return;
        };
        if crate::media::is(self, i) {
            return crate::media::recheck(self, i);
        }
        let doc = &mut self.docs[i];
        let before = doc.disk_state;
        // place: guarded (LOCAL's documents only, above)
        let state = doc.check_disk();
        self.after_disk_check(i, before, state);
    }

    /// What follows a disk check of document `i` that went from `before` to `state`: a
    /// modified buffer asks (or its tab is marked), an unmodified one reloads. A remote window
    /// reloads an unmodified buffer itself before it gets here.
    pub(crate) fn after_disk_check(&mut self, i: usize, before: DiskState, state: DiskState) {
        if crate::media::is(self, i) {
            return;
        }
        let Some(path) = self.docs.get(i).and_then(|d| d.path.clone()) else {
            return;
        };
        let name = crate::ui::safe_text::sanitize(&self.display_path(&path));
        let doc = &mut self.docs[i];
        doc.set_disk_state(state);
        let modified = doc.is_modified();
        // A modified buffer asks (AC-7) unless another dialog is open; then the tab mark and
        // the notice tell, and saving asks.
        if modified && before != state && self.dialog.is_none() {
            match state {
                DiskState::ChangedOnDisk => {
                    commands::file::prompt_external_change(self, i, false);
                    return;
                }
                DiskState::DeletedOnDisk => {
                    commands::file::prompt_deleted(self, i);
                    return;
                }
                DiskState::InSync => {}
            }
        }
        if state == DiskState::ChangedOnDisk && !modified && !self.views[i].place.is_local() {
            // The server's bytes, never the local file of the same path (SEC-R8). The remote
            // re-check reloads before it gets here; this keeps any other caller safe.
            return crate::place_jobs::reload_remote(self, i);
        }
        let place = self.views[i].place;
        let doc = &mut self.docs[i];
        let msg = match state {
            // place: guarded (a server file returned above)
            DiskState::ChangedOnDisk if !modified => match doc.reload() {
                Ok(()) => {
                    self.syntax.reset(i);
                    None
                }
                Err(e) => Some((
                    NoticeLevel::Error,
                    self.tf("rfile.reload_failed", &[("name", &name), ("error", &e)]),
                )),
            },
            DiskState::ChangedOnDisk if before != state => Some((
                NoticeLevel::Warning,
                crate::remote::lifecycle::kept_notice(self, place, &name, false),
            )),
            DiskState::DeletedOnDisk if before != state => Some((
                NoticeLevel::Warning,
                crate::remote::lifecycle::kept_notice(self, place, &name, true),
            )),
            _ => None,
        };
        if let Some((level, text)) = msg {
            self.notify(level, text);
        }
        self.dirty = true;
    }

    /// Takes the go-to-file index once its background build finished.
    pub fn drain_index(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.index_rx else {
            return;
        };
        let done = loop {
            match rx.try_recv() {
                Ok(vr_fs::IndexMsg::Progress(_)) => {}
                Ok(vr_fs::IndexMsg::Ready(index)) => break Ok(index),
                Ok(vr_fs::IndexMsg::Error(e)) => break Err(e),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break Err("the file index stopped".to_string()),
            }
        };
        self.index_rx = None;
        match done {
            Ok(index) => {
                if index.truncated() {
                    self.note_index_cap(index.len());
                }
                self.file_index = Some(index);
                self.count_root_files();
            }
            // A failure without a reason says nothing the user can act on.
            Err(e) if e.is_empty() => {}
            Err(e) => self.warn(self.tf("app.goto_file_error", &[("error", &e)])),
        }
        commands::palette::refresh_keeping_selection(self);
    }

    /// Says that go to file lists only the first `listed` files of a project above the
    /// index cap.
    pub(crate) fn note_index_cap(&mut self, listed: usize) {
        if !self.index_cap_noticed {
            self.index_cap_noticed = true;
            self.info(self.tf("app.index_cap", &[("n", &listed)]));
        }
    }

    /// Takes the results the project search sent so far (see `commands::search::drain`).
    pub fn drain_search(&mut self) {
        commands::search::drain(self);
    }

    /// Builds the go-to-file index of the active place on a background thread;
    /// [`App::drain_index`] takes it. A build of that place already running is kept; a list
    /// of another place is dropped first (never offered for this one). Without a folder, or on
    /// a place that is not connected, there is nothing to list.
    pub fn start_index(&mut self) {
        self.index_wanted = true;
        let place = self.active_place();
        if self.index_place != place {
            // Dropping the receiver stops a build of the other place.
            self.file_index = None;
            self.index_rx = None;
        }
        let Some(ws) = crate::place_jobs::workspace_of(self, place) else {
            return;
        };
        if self.index_rx.is_some() || ws.is_empty() {
            return;
        }
        let roots = ws
            .roots()
            .iter()
            // place: own-place (the folders of `place`, listed by that same place below)
            .filter_map(|r| Some((r.on(place)?.to_path_buf(), r.name.clone())))
            .collect();
        let (tx, rx) = mpsc::channel();
        if place.is_local() {
            // Detached: the walk ends when it is done or when `index_rx` is dropped.
            // place: local (LOCAL's folders)
            drop(vr_fs::FileIndex::build_roots(roots, tx));
        } else {
            // The server lists its own files (SEC-R8): this disk is never walked.
            let Some(remote) = self
                .places
                .ssh(place)
                .and_then(|s| s.live())
                .map(|l| l.remote.clone())
            else {
                return;
            };
            remote.file_list(roots, tx);
        }
        self.index_place = place;
        self.index_rx = Some(rx);
    }

    /// The go-to-file index of `place`, when the one built (or being built) lists that place;
    /// a list of another place is never offered for this one.
    pub fn file_index_of(&self, place: vr_core::place::PlaceId) -> Option<&vr_fs::FileIndex> {
        self.file_index
            .as_ref()
            .filter(|_| self.index_place == place)
    }

    /// Handles every pending watcher event without blocking.
    pub fn drain_fs_events(&mut self) {
        let events: Vec<FsEvent> = match &self.fs_rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        let placed = self.drain_place_events();
        if self.fs_rx.is_none() && placed.is_empty() && !commands::explorer::checks_root(self) {
            return;
        }
        for ev in events {
            self.apply_fs_event(ev);
        }
        for (place, ev) in placed {
            self.apply_place_event(place, ev);
        }
        commands::explorer::flush(self);
        self.sync_explorer_watches();
        self.sync_place();
    }

    /// Every pending event of the SSH places' own watches, each with its place.
    fn drain_place_events(&self) -> Vec<(vr_core::place::PlaceId, FsEvent)> {
        let mut out = Vec::new();
        for s in self.places.all() {
            if let Some(rx) = &s.watch_rx {
                out.extend(rx.try_iter().map(|ev| (s.id(), ev)));
            }
        }
        out
    }

    /// An event of SSH place `place`'s watches: only that place hears it (SEC-S1) — its
    /// section re-reads the folders it touched (a late listing announced included), its git
    /// takes it, and its open files are checked against the server, never this disk.
    pub(crate) fn apply_place_event(&mut self, place: vr_core::place::PlaceId, ev: FsEvent) {
        commands::explorer::on_place_event(self, place, &ev);
        crate::git::on_fs_event_at(self, place, &ev);
        match ev {
            FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) => {
                crate::place_jobs::recheck_at(self, place, &p, false)
            }
            FsEvent::Renamed(from, to) => {
                crate::place_jobs::recheck_at(self, place, &from, false);
                crate::place_jobs::recheck_at(self, place, &to, false);
            }
            FsEvent::Rescan(dir) => {
                let paths: Vec<PathBuf> = self
                    .docs
                    .iter()
                    .zip(&self.views)
                    .filter(|(_, v)| v.place == place)
                    .filter_map(|(d, _)| d.path.clone())
                    .filter(|p| p.starts_with(&dir))
                    .collect();
                for p in paths {
                    crate::place_jobs::recheck_at(self, place, &p, false);
                }
            }
            FsEvent::Error(msg) => {
                let error = crate::ui::safe_text::sanitize(&msg);
                self.warn(self.tf("app.watch_error", &[("error", &error)]));
            }
        }
    }
}

/// Why a document is open read-only: "not valid UTF-8" or "<encoding>, not UTF-8".
fn not_utf8_reason(doc: &Document) -> String {
    let enc = encoding_name(doc);
    if enc == "non-UTF-8" {
        "not valid UTF-8".to_string()
    } else {
        format!("{enc}, not UTF-8")
    }
}

pub fn encoding_name(doc: &Document) -> String {
    match &doc.encoding {
        vr_core::Encoding::Utf8 => "UTF-8".to_string(),
        vr_core::Encoding::Utf8Bom => "UTF-8 BOM".to_string(),
        vr_core::Encoding::Other(name) => name.clone(),
    }
}

/// Keys built into the editor that run a command (Tab).
/// Shown where a command has no keymap key.
fn builtin_key(cmd: &str) -> Option<&'static str> {
    match cmd {
        "edit.indent" => Some("tab"),
        _ => None,
    }
}
