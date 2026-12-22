//! The integrated terminal panel (M5): terminal tabs, the panel's visibility and height, the
//! `terminal.*` and `focus.editor` commands, and how keys, paste and the mouse reach a focused
//! terminal (D8). The UI thread never blocks on a PTY: vr-term's reader thread feeds the
//! emulator, writes are queued, and each terminal's `Notify` only sets flags that the event loop
//! polls ([`TerminalPanel::take_wake`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossterm::cursor::SetCursorStyle;
use crossterm::event::{
    KeyCode as K, KeyEvent, KeyModifiers, MouseButton as MB, MouseEvent, MouseEventKind as MK,
};
use ratatui::layout::Rect;
use vr_config::{Context, KeyChord, TerminalPosition};
use vr_core::place::{At, LocalPath, PlaceId};
use vr_term::{
    CommandMark, Copied, Copies, CursorShape, Grid, KeyCode as T, Modifiers, MouseButton,
    MouseKind, SelectionKind, SpawnExtras, SpawnOptions, TermError, TermStatus, Terminal,
    encode_key, encode_mouse, encode_paste,
};

pub(crate) mod remote;

use super::dialog::DialogAction;
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus, NoticeLevel, WHEEL_LINES};
use crate::event_loop::chord_from_key;
use crate::folder_picker::DOUBLE_CLICK;
use crate::ssh_conn::model::{ConnId, ConnState, NoticeKind, Placement, SavedConnection, TermId};
use crate::ui::dialog::LineInput;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "terminal.toggle",
        title: "Terminal: Toggle Terminal",
        run: toggle,
    },
    CommandSpec {
        name: "terminal.hide",
        title: "Terminal: Hide Terminal",
        run: hide_terminal,
    },
    CommandSpec {
        name: "terminal.new",
        title: "Terminal: New Terminal",
        run: new_cmd,
    },
    CommandSpec {
        name: "terminal.close",
        title: "Terminal: Close Terminal",
        run: close_cmd,
    },
    CommandSpec {
        name: "terminal.agent",
        title: "Agent: Open Agent Terminal",
        run: agent_cmd,
    },
    CommandSpec {
        name: "terminal.next",
        title: "Terminal: Focus Next Terminal",
        run: next,
    },
    CommandSpec {
        name: "terminal.prev",
        title: "Terminal: Focus Previous Terminal",
        run: prev,
    },
    CommandSpec {
        name: "terminal.grow",
        title: "Terminal: Increase Panel Size",
        run: grow,
    },
    CommandSpec {
        name: "terminal.shrink",
        title: "Terminal: Decrease Panel Size",
        run: shrink,
    },
    CommandSpec {
        name: "terminal.toggle_position",
        title: "Terminal: Toggle Panel Position",
        run: toggle_position,
    },
    CommandSpec {
        name: "terminal.full_screen",
        title: "Terminal: Toggle Full Screen",
        run: toggle_full,
    },
    CommandSpec {
        name: "terminal.scroll_to_prev_command",
        title: "Terminal: Scroll to Previous Command",
        run: scroll_to_prev_command,
    },
    CommandSpec {
        name: "terminal.scroll_to_next_command",
        title: "Terminal: Scroll to Next Command",
        run: scroll_to_next_command,
    },
    CommandSpec {
        name: "focus.editor",
        title: "Focus Editor",
        run: focus_editor,
    },
];

/// grow / shrink step and the bounds of the panel height, in percent of the screen.
pub const HEIGHT_STEP: u16 = 5;
pub const HEIGHT_MIN: u16 = 10;
pub const HEIGHT_MAX: u16 = 90;

/// The largest paste sent to a server PTY at once. Input to a server PTY waits for the helper's
/// input credit, so a larger paste would not end the program; it would sit in the terminal's
/// input queue for as long as the program does not read.
pub const REMOTE_PASTE_MAX: usize = 256 * 1024;

/// The shell when `$SHELL` is unset or cannot be started.
const FALLBACK_SHELL: &str = "/bin/sh";

/// The folder in the state folder that holds the shell integration scripts.
const SHELL_INTEGRATION_DIR: &str = "shell-integration";

/// One terminal tab: the running (or exited) program and what the panel last showed of it.
pub struct TermTab {
    /// `None` only for a tab made by [`TermTab::fake`] (rendering tests).
    term: Option<Terminal>,
    shell: PathBuf,
    /// Lines scrolled back into the history; 0 follows the output.
    pub scroll: usize,
    /// The last snapshot: what the panel draws.
    pub grid: Grid,
    /// Set by this terminal's `Notify` (new output, title or exit) until the loop looks.
    output: Arc<AtomicBool>,
    fake_status: TermStatus,
    fake_title: String,
    /// The folder the shell was started in (a restored session reopens an exited one there).
    pub cwd: Option<PathBuf>,
    /// The place the program runs on (plan ssh-ws §1): LOCAL, or an SSH place whose server
    /// PTY it is (R24): then its pid is a server pid and its folder a server path, never looked
    /// up on the local disk. Fixed when the program starts; a restart starts it there again.
    place: PlaceId,
    /// Unique among every terminal of the process.
    id: TermId,
    /// The panel's tab bar, or the editor strip as a tab of a saved connection (D1).
    placement: Placement,
    /// An editor-strip tab's saved connection name, its only title (SEC-S2-24).
    name: String,
    /// The program showed something (a non-blank cell) or ended; until then an editor-strip tab
    /// is "starting" (S6-a).
    seen_output: bool,
    /// The cells of the http(s) URLs on `grid`, found when a snapshot brings new text.
    urls: Vec<vr_term::LinkSpan>,
    /// The name the user gave the tab (AC-TM6): its title from then on, wherever its shell goes.
    custom: Option<String>,
    /// The name of the shell's working folder at the last snapshot (D-UI3-6).
    folder: Option<String>,
    /// Set on an agent tab (`terminal.agent`): the first word of the command, the tab's title.
    agent: Option<String>,
    /// The shell started through the shell integration scripts: its commands are marked in a
    /// one-column gutter left of the grid.
    marks: bool,
    /// The commands whose prompt starts on the view, from the last snapshot.
    pub commands: Vec<CommandMark>,
    /// The view row of the command mark under the mouse pointer (its hover shows).
    pub mark_hover: Option<usize>,
    /// How many times the shell's folder was looked up (tests: no lookup without new output).
    #[cfg(test)]
    pub folder_reads: usize,
}

/// The next [`TermId`]; ids are never reused while the process runs.
static NEXT_TERM_ID: AtomicU64 = AtomicU64::new(1);

fn next_term_id() -> TermId {
    TermId(NEXT_TERM_ID.fetch_add(1, Ordering::Relaxed))
}

impl TermTab {
    /// A tab without a process showing `grid` (deterministic rendering tests).
    pub fn fake(grid: Grid, title: &str, status: TermStatus) -> TermTab {
        TermTab {
            term: None,
            shell: PathBuf::from(title),
            scroll: 0,
            urls: vr_term::url_spans(&grid),
            grid,
            output: Arc::default(),
            fake_status: status,
            fake_title: title.to_string(),
            cwd: None,
            place: PlaceId::LOCAL,
            id: next_term_id(),
            placement: Placement::Panel,
            name: String::new(),
            seen_output: true,
            custom: None,
            folder: None,
            agent: None,
            marks: false,
            commands: Vec::new(),
            mark_hover: None,
            #[cfg(test)]
            folder_reads: 0,
        }
    }

    /// An editor-strip tab of connection `conn` named `name` that shows a running program
    /// (no process behind it; flow tests).
    #[cfg(test)]
    pub fn fake_editor(conn: ConnId, name: &str, place: PlaceId) -> TermTab {
        let mut t = TermTab::fake(Grid::default(), "vim", TermStatus::Running);
        t.placement = Placement::Editor(conn);
        t.name = name.to_string();
        t.place = place;
        t
    }

    /// A panel tab for a started program.
    fn started(term: Terminal, shell: PathBuf, output: Arc<AtomicBool>) -> TermTab {
        let marks = term.shell_integration();
        TermTab {
            term: Some(term),
            shell,
            scroll: 0,
            grid: Grid::default(),
            urls: Vec::new(),
            output,
            fake_status: TermStatus::Running,
            fake_title: String::new(),
            cwd: None,
            place: PlaceId::LOCAL,
            id: next_term_id(),
            placement: Placement::Panel,
            name: String::new(),
            seen_output: false,
            custom: None,
            folder: None,
            agent: None,
            marks,
            commands: Vec::new(),
            mark_hover: None,
            #[cfg(test)]
            folder_reads: 0,
        }
    }

    pub fn id(&self) -> TermId {
        self.id
    }

    /// The cells of the http(s) URLs on [`TermTab::grid`] (AC-TM2), taken once per new snapshot.
    pub fn urls(&self) -> &[vr_term::LinkSpan] {
        &self.urls
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// The saved connection of an editor-strip tab.
    pub fn conn(&self) -> Option<ConnId> {
        match self.placement {
            Placement::Editor(c) => Some(c),
            Placement::Panel => None,
        }
    }

    pub fn status(&self) -> TermStatus {
        self.term
            .as_ref()
            .map_or(self.fake_status, Terminal::status)
    }

    pub fn running(&self) -> bool {
        self.status() == TermStatus::Running
    }

    /// The place the program runs on.
    pub fn place(&self) -> PlaceId {
        self.place
    }

    /// The program runs on a server (any SSH place), not on this machine. An editor-strip tab
    /// is always a server PTY of its connection, whatever place it was given (SEC-S2-24): its
    /// pid, group and folder are never looked up on this disk.
    pub fn is_remote(&self) -> bool {
        !self.place.is_local() || matches!(self.placement, Placement::Editor(_))
    }

    /// Marks the program in this tab as started on `place` (tests): its pid and folder are then
    /// never looked up on this disk unless `place` is LOCAL.
    #[cfg(test)]
    pub(crate) fn set_place(&mut self, place: PlaceId) {
        self.place = place;
    }

    pub fn pid(&self) -> Option<u32> {
        self.term.as_ref().and_then(Terminal::pid)
    }

    /// See [`Terminal::shell_in_foreground`]; false for a fake tab.
    pub fn shell_in_foreground(&self) -> bool {
        self.term
            .as_ref()
            .is_some_and(Terminal::shell_in_foreground)
    }

    /// Name of the program holding the terminal's foreground (`/proc/<pgid>/comm`); `None` for a
    /// server PTY, whose group id is the server's.
    pub fn foreground_name(&self) -> Option<String> {
        if self.is_remote() {
            return None;
        }
        let pgid = self.term.as_ref()?.foreground_pgid()?;
        // place: guarded (a server PTY returned above)
        let name = std::fs::read_to_string(format!("/proc/{pgid}/comm")).ok()?;
        let name = name.trim();
        (!name.is_empty()).then(|| name.to_string())
    }

    /// The PTY's foreground process group (`tcgetpgrp`); `None` for a server PTY, whose group
    /// id is the server's, and for a fake tab.
    pub fn foreground_pgid(&self) -> Option<u32> {
        if self.is_remote() {
            return None;
        }
        self.term.as_ref()?.foreground_pgid()
    }

    /// Columns and rows of the PTY (of the grid for a fake tab).
    pub fn size(&self) -> (u16, u16) {
        self.term.as_ref().map_or(
            (self.grid.cols as u16, self.grid.rows as u16),
            Terminal::size,
        )
    }

    /// A fresh snapshot at the tab's scroll position (the stored grid for a fake tab).
    pub fn grid_now(&self) -> Grid {
        match &self.term {
            Some(t) => t.snapshot(),
            None => self.grid.clone(),
        }
    }

    /// `grid` becomes the stored screen; its URLs are looked for only when its text or shape
    /// differs from the last one (a frame with no new output costs one comparison). True when
    /// the screen differs in anything (text, cursor, history, scroll).
    fn set_grid(&mut self, grid: Grid) -> bool {
        let g = &self.grid;
        let fresh = grid != *g;
        if fresh
            && ((grid.rows, grid.cols) != (g.rows, g.cols)
                || grid.cells != g.cells
                || grid.wrapped != g.wrapped)
        {
            self.urls = vr_term::url_spans(&grid);
        }
        self.grid = grid;
        fresh
    }

    /// Takes a fresh snapshot into [`TermTab::grid`]; this also re-arms the terminal's `Notify`.
    pub fn refresh(&mut self) {
        if let Some(t) = &self.term {
            let (grid, commands) = t.snapshot_marked();
            let fresh = self.set_grid(grid);
            if self.marks {
                self.commands = commands;
            }
            self.scroll = self.grid.scroll_offset;
            self.note_output();
            // A shell changes folder only by running something, which shows on its screen
            // (a `cd` prints the next prompt): a frame with nothing new reads nothing.
            if fresh {
                self.track_folder();
            }
        }
    }

    /// Reads the running shell's working folder on this machine (`/proc/<pid>/cwd`), so the
    /// title follows a `cd` (D-UI3-6). A server PTY's pid is the server's: never looked up here.
    fn track_folder(&mut self) {
        if self.is_remote() || self.custom.is_some() || !self.running() {
            return;
        }
        #[cfg(test)]
        {
            self.folder_reads += 1;
        }
        let dir = self
            .pid()
            // place: local (a shell on this machine: remote tabs returned above)
            .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok());
        if let Some(dir) = dir {
            self.folder = Some(folder_name(&dir));
        }
    }

    /// Gives the tab the name `name` (AC-TM6); `None` gives back the folder title. A named tab
    /// does not follow its shell's folder, so clearing the name reads the folder once, then:
    /// the title is where the shell is now, without waiting for new output.
    pub fn rename(&mut self, name: Option<&str>) {
        self.custom = name.map(str::to_string);
        if self.custom.is_none() {
            self.track_folder();
        }
    }

    /// The user named this tab.
    pub fn renamed(&self) -> bool {
        self.custom.is_some()
    }

    /// Records that the program showed something once the stored grid has a non-blank cell,
    /// scrollback, or the program ended.
    fn note_output(&mut self) {
        if !self.seen_output {
            let g = &self.grid;
            self.seen_output = !self.running()
                || g.scrollback_len > 0
                || g.cells.iter().any(|c| !c.ch.trim().is_empty());
        }
    }

    /// Stores `grid` as the program's latest screen, as a refresh would (rendering tests).
    #[cfg(test)]
    pub fn show_grid(&mut self, grid: Grid) {
        self.set_grid(grid);
        self.note_output();
    }

    /// The program runs and has shown nothing yet (a server shell still starting, S6-a).
    pub fn starting(&self) -> bool {
        !self.seen_output && self.running()
    }

    /// Marks a tab as one whose program has shown nothing yet (rendering tests).
    #[cfg(test)]
    pub fn set_starting(&mut self) {
        self.seen_output = false;
    }

    /// Starts a selection of `kind` at cell (`row`, `col`) of the view, in place of the one
    /// this terminal had ([`Terminal::select_start`]). A tab without a program has none.
    pub fn select_start(&mut self, kind: SelectionKind, row: usize, col: usize) {
        if let Some(t) = &self.term {
            t.select_start(kind, row, col);
            self.refresh();
        }
    }

    /// Moves the selection's end to cell (`row`, `col`) of the view ([`Terminal::select_to`]).
    pub fn select_to(&mut self, row: usize, col: usize) {
        if let Some(t) = &self.term {
            // No snapshot here: the frame takes one, and a second one can wait tens of
            // milliseconds while the reader reads off a long selection.
            t.select_to(row, col);
        }
    }

    /// Moves the selection's end like [`TermTab::select_to`] and returns the selected text
    /// ([`Terminal::select_end`]).
    pub fn select_end(&mut self, row: usize, col: usize) -> Option<String> {
        let text = self.term.as_ref()?.select_end(row, col);
        self.refresh();
        text
    }

    /// Drops this terminal's selection; the next snapshot shows it gone.
    pub fn clear_selection(&self) {
        if let Some(t) = &self.term {
            t.clear_selection();
        }
    }

    /// The selected text as the emulator reads it; `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term.as_ref().and_then(Terminal::selection_text)
    }

    /// Puts `term` behind a tab made by [`TermTab::fake`], which keeps its placement and name
    /// (tests that select on an editor-strip terminal).
    #[cfg(test)]
    pub(crate) fn set_term(&mut self, term: Terminal) {
        self.term = Some(term);
        self.refresh();
    }

    /// As the terminal's `Notify` does (tests).
    #[cfg(test)]
    pub(crate) fn mark_output(&self) {
        self.output.store(true, Ordering::Release);
    }

    /// Moves the view `lines` up into the history (negative: down), clamped. A real
    /// terminal keeps the view on its lines while output arrives (AC-F2).
    pub fn scroll_by(&mut self, lines: isize) {
        self.scroll = match &self.term {
            Some(t) => t.scroll(lines),
            None => self
                .scroll
                .saturating_add_signed(lines)
                .min(self.grid.scrollback_len),
        };
    }

    /// Scrolls to the command before (`up`) or after the one in view, as VS Code's "Scroll to
    /// Previous / Next Command" does ([`Terminal::scroll_to_command`]).
    pub fn scroll_to_command(&mut self, up: bool) {
        if let Some(t) = &self.term {
            t.scroll_to_command(up);
            self.refresh();
        }
    }

    /// Columns left of the grid for the command marks: one when the shell marks its commands.
    pub fn gutter(&self) -> u16 {
        u16::from(self.marks)
    }

    /// Shows `commands` in the gutter as if the shell had marked them (rendering tests).
    #[cfg(test)]
    pub fn show_commands(&mut self, commands: Vec<CommandMark>) {
        self.marks = true;
        self.commands = commands;
    }

    /// Back to the bottom: the view follows the output again.
    pub fn scroll_to_bottom(&mut self) {
        if let Some(t) = &self.term {
            t.scroll_to_bottom();
        }
        self.scroll = 0;
    }

    /// The screen as text, one line per row (tests).
    pub fn screen_text(&self) -> String {
        let g = self.grid_now();
        (0..g.rows)
            .map(|r| g.row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The tab's label text, with control and direction-changing characters made visible: the
    /// name the user gave it, else the name of its shell's working folder (D-UI3-6: the folder
    /// it was started in until a snapshot reads where it is now), else the shell's name. The
    /// program's own title (OSC 0/2) is never the label.
    pub fn title(&self) -> String {
        use crate::ui::safe_text::sanitize;
        if let Some(name) = &self.custom {
            return sanitize(name);
        }
        // An editor-strip tab is named by its saved connection only, never by the remote
        // program (SEC-S2-24).
        if let Placement::Editor(_) = self.placement {
            return sanitize(&self.name);
        }
        if let Some(label) = &self.agent {
            return sanitize(label);
        }
        let folder = self
            .folder
            .clone()
            .or_else(|| self.cwd.as_deref().map(folder_name));
        if let Some(folder) = folder {
            return sanitize(&folder);
        }
        if self.term.is_none() {
            return self.fake_title.clone();
        }
        self.shell
            .file_name()
            // A server PTY's shell is named by the server (SEC-R10).
            .map_or_else(|| "shell".to_string(), |n| sanitize(&n.to_string_lossy()))
    }

    pub(crate) fn write(&self, bytes: &[u8]) -> Result<(), TermError> {
        match &self.term {
            Some(t) if !bytes.is_empty() => t.write(bytes),
            _ => Ok(()),
        }
    }

    /// Bytes queued for the program and not yet read by it.
    pub fn pending_input(&self) -> usize {
        self.term.as_ref().map_or(0, Terminal::pending_input)
    }

    /// The PTY's grid and cell size in pixels, as last given (`None` for a fake tab).
    #[cfg(all(test, feature = "window"))]
    pub(crate) fn pty_size(&self) -> Option<((u16, u16), (u16, u16))> {
        self.term.as_ref().map(|t| (t.size(), t.cell_pixels()))
    }

    /// Gives the PTY `cols` x `rows` and the cell size in pixels (tests).
    #[cfg(test)]
    pub(crate) fn resize(&self, cols: u16, rows: u16, cell_px: (u16, u16)) {
        if let Some(t) = &self.term {
            fit_term(t, cols, rows, cell_px);
        }
    }
}

/// The last part of `dir` (`/` for the root), as a tab title shows a folder.
fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || dir.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A left press that started a selection: where and when, and how many presses on that cell
/// came one after another (1 to 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Click {
    at: Instant,
    term: TermId,
    cell: (usize, usize),
    count: u8,
}

/// State of the terminal panel.
pub struct TerminalPanel {
    /// The panel's own terminals: the tab bar, f8, the quit question, the session and a reload
    /// see these only.
    pub tabs: Vec<TermTab>,
    /// Terminals shown as editor-strip tabs, in open order (D1): owned here, never in the
    /// panel's bar, cycle, quit count, session or reload handover.
    pub editor: Vec<TermTab>,
    pub active: usize,
    pub visible: bool,
    /// Panel height in percent of the screen (setting `terminal_height_percent`).
    pub height_percent: u16,
    /// Where the panel sits this session (setting `terminal_position`, T19).
    pub position: TerminalPosition,
    /// Width on the right in percent of the editor column (`terminal_width_percent`).
    pub width_percent: u16,
    /// Exact panel width in columns set by a drag, so the separator stays under the mouse on
    /// wide columns where one percent is several cells; grow / shrink and a changed setting
    /// clear it.
    pub width_cols: Option<u16>,
    /// Program to run instead of `$SHELL` (tests).
    pub shell: Option<PathBuf>,
    /// Extra environment for new terminals (tests).
    pub env: Vec<(OsString, OsString)>,
    pub scrollback: usize,
    /// The active tab takes the whole window (f11, Track F); see [`full_screen`] for when that
    /// is drawn.
    pub full: bool,
    /// Whether the panel was shown, and what had the keys, before f11 gave the active tab the
    /// window: f11 again gives that layout back.
    full_from: Option<(bool, Focus)>,
    /// Full screen shows this editor-strip terminal (`None`: the panel's active tab).
    full_editor: Option<TermId>,
    /// A left press started a selection: drags and the release move its end, the release
    /// copies it.
    selecting: bool,
    /// The last left press that started a selection (double and triple clicks).
    last_click: Option<Click>,
    /// The program got a mouse press; drags and the release go to it until that release.
    captured: bool,
    /// The editor-strip terminal drawn in the editor area whose grid the last press went to,
    /// so its drag and release go there too; `None`: the panel's grid or the full-screen one.
    sel_on: Option<TermId>,
    /// The panel's edge is being dragged: its tab bar at the bottom, the separator on the right.
    pub(crate) resizing: bool,
    /// The tab of terminal `i` is being dragged along the bar to a new place (FR-19).
    tab_drag: Option<usize>,
    /// "Quit anyway" was chosen; the next quit does not ask about terminals
    /// again (one shot).
    quit_confirmed: bool,
    /// Set by any terminal's `Notify`.
    wake: Arc<AtomicBool>,
    program_copies: ProgramCopies,
    /// The terminal whose tab label is being renamed in place, with the text typed so far
    /// (AC-TM6).
    renaming: Option<(TermId, LineInput)>,
}

/// The shortest time between two texts of programs put on the clipboard: over SSH a long one
/// takes a while to write, and keys wait for it.
pub(crate) const COPY_PAUSE: Duration = Duration::from_millis(250);

/// What programs copied and is not on the clipboard yet.
#[derive(Default)]
struct ProgramCopies {
    waiting: Copies,
    /// When the last one was put on the clipboard.
    last: Option<Instant>,
    /// The clipboard's [`set_at`](crate::clipboard::Clipboard::set_at) then: another time there
    /// now is a copy of the user's.
    set_at: Option<Instant>,
}

impl TerminalPanel {
    pub fn new(height_percent: u16, scrollback: usize) -> TerminalPanel {
        TerminalPanel {
            tabs: Vec::new(),
            editor: Vec::new(),
            active: 0,
            visible: false,
            height_percent: height_percent.clamp(HEIGHT_MIN, HEIGHT_MAX),
            position: TerminalPosition::Bottom,
            width_percent: 40,
            width_cols: None,
            // Unit tests never start the user's `$SHELL`: an interactive bash reads the host's
            // `~/.bashrc`, which may start an agent per test.
            shell: if cfg!(test) {
                Some(PathBuf::from(FALLBACK_SHELL))
            } else {
                None
            },
            env: Vec::new(),
            scrollback,
            full: false,
            full_from: None,
            full_editor: None,
            selecting: false,
            last_click: None,
            captured: false,
            sel_on: None,
            resizing: false,
            tab_drag: None,
            quit_confirmed: false,
            wake: Arc::default(),
            program_copies: ProgramCopies::default(),
            renaming: None,
        }
    }

    /// Panel tab `i`'s label text (D-UI3-6): its title, then ` 2`, ` 3`… when tabs opened
    /// before it have the same folder title. A name the user gave is shown as typed.
    pub fn label(&self, i: usize) -> String {
        let Some(tab) = self.tabs.get(i) else {
            return String::new();
        };
        let title = tab.title();
        if tab.renamed() {
            return title;
        }
        // Ids grow in open order, whatever order the tabs were dragged into.
        let earlier = self
            .tabs
            .iter()
            .filter(|t| t.id.0 < tab.id.0 && !t.renamed() && t.title() == title)
            .count();
        match earlier {
            0 => title,
            n => format!("{title} {}", n + 1),
        }
    }

    /// The in-place rename field of terminal `id`'s tab, while it is open.
    pub fn rename_field(&self, id: TermId) -> Option<&LineInput> {
        self.renaming
            .as_ref()
            .filter(|(r, _)| *r == id)
            .map(|(_, input)| input)
    }

    /// Where terminal `id` is: a panel tab or an editor-strip tab.
    pub fn slot_of(&self, id: TermId) -> Option<Slot> {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            return Some(Slot::Panel(i));
        }
        self.editor_index(id).map(Slot::Editor)
    }

    pub fn tab(&self, slot: Slot) -> Option<&TermTab> {
        match slot {
            Slot::Panel(i) => self.tabs.get(i),
            Slot::Editor(i) => self.editor.get(i),
        }
    }

    fn tab_mut(&mut self, slot: Slot) -> Option<&mut TermTab> {
        match slot {
            Slot::Panel(i) => self.tabs.get_mut(i),
            Slot::Editor(i) => self.editor.get_mut(i),
        }
    }

    /// Where editor-strip terminal `id` is in [`TerminalPanel::editor`].
    pub fn editor_index(&self, id: TermId) -> Option<usize> {
        self.editor.iter().position(|t| t.id == id)
    }

    /// The editor-strip terminals of saved connection `conn`, in open order.
    pub fn editor_ids(&self, conn: ConnId) -> Vec<TermId> {
        let of_conn = self.editor.iter().filter(|t| t.conn() == Some(conn));
        of_conn.map(|t| t.id).collect()
    }

    /// Ends a selection drag; the selection stays. Called by the release, by any sign that the
    /// release was missed (a motion without a button, a press, a key, the window's focus loss)
    /// and wherever the view changes under the drag.
    pub fn end_drag(&mut self) {
        if std::mem::take(&mut self.selecting) {
            let tabs = self.tabs.iter().chain(&self.editor);
            for term in tabs.filter_map(|t| t.term.as_ref()) {
                term.select_release();
            }
        }
    }

    /// Hides every command-mark hover; the mouse event being routed shows it again while the
    /// pointer stays on a mark.
    pub fn clear_mark_hover(&mut self) {
        for tab in self.tabs.iter_mut().chain(self.editor.iter_mut()) {
            tab.mark_hover = None;
        }
    }

    /// A selection drag is going on (tests).
    #[cfg(test)]
    pub(crate) fn selecting(&self) -> bool {
        self.selecting
    }

    /// A text a program copied waits for its turn (tests).
    #[cfg(test)]
    pub(crate) fn program_copy_waits(&self) -> bool {
        self.program_copies.waiting != Copies::default()
    }

    /// Pretends the last text of a program was put on the clipboard at `at` (tests): later than
    /// now keeps the next one waiting, `None` lets it go.
    #[cfg(test)]
    pub(crate) fn set_last_program_copy(&mut self, at: Option<Instant>) {
        self.program_copies.last = at;
    }

    /// How many left presses in a row cell `cell` of terminal `term` got with this one at
    /// `now`: 1, then 2 and 3 for presses within [`DOUBLE_CLICK`] of the one before on the
    /// same cell, then 1 again.
    fn click_count(&mut self, term: TermId, cell: (usize, usize), now: Instant) -> u8 {
        let count = match self.last_click {
            Some(c)
                if c.term == term
                    && c.cell == cell
                    && now.saturating_duration_since(c.at) <= DOUBLE_CLICK =>
            {
                c.count % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click {
            at: now,
            term,
            cell,
            count,
        });
        count
    }

    /// A terminal had something new since the last call.
    pub fn take_wake(&self) -> bool {
        self.wake.swap(false, Ordering::AcqRel)
    }

    pub fn active_tab(&self) -> Option<&TermTab> {
        self.tabs.get(self.active)
    }

    fn active_mut(&mut self) -> Option<&mut TermTab> {
        self.tabs.get_mut(self.active)
    }

    /// Terminals whose program still runs.
    pub fn running(&self) -> usize {
        self.tabs.iter().filter(|t| t.running()).count()
    }

    /// Leaves full screen, whichever way it came.
    fn end_full(&mut self) {
        self.full = false;
        self.full_from = None;
        self.full_editor = None;
    }
}

/// One terminal: a panel tab or an editor-strip tab, by its index in that list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Panel(usize),
    Editor(usize),
}

// ---- editor strip (D1) -----------------------------------------------------------------------

/// The editor-strip terminal shown in the editor area ([`App::editor_term`]), by its index.
pub fn shown_editor(app: &App) -> Option<usize> {
    app.terminal.editor_index(app.editor_term?)
}

/// The terminal `focus` gives the keys to: the panel's active tab while the panel is shown,
/// the shown editor-strip terminal while the editor has the focus.
fn slot_for(app: &App, focus: Focus) -> Option<Slot> {
    let p = &app.terminal;
    match focus {
        Focus::Terminal if p.visible && p.active < p.tabs.len() => Some(Slot::Panel(p.active)),
        Focus::Editor => shown_editor(app).map(Slot::Editor),
        _ => None,
    }
}

/// The terminal that has the keys: no dialog or palette over it.
pub fn key_slot(app: &App) -> Option<Slot> {
    if app.dialog.is_some() || app.palette.is_some() {
        return None;
    }
    slot_for(app, app.focus)
}

/// The terminal keys go to, also while the palette is open over it.
pub fn focus_slot(app: &App) -> Option<Slot> {
    let focus = app.palette.as_ref().map_or(app.focus, |p| p.prev_focus);
    slot_for(app, focus)
}

/// The shown editor-strip terminal has the keys (the editor is focused on it).
pub fn editor_has_keys(app: &App) -> bool {
    matches!(key_slot(app), Some(Slot::Editor(_)))
}

/// Full screen shows an editor-strip terminal.
fn full_is_editor(app: &App) -> bool {
    app.terminal.full && app.terminal.full_editor.is_some()
}

/// The terminal whose grid the mouse and the selection work on: the full-screen one, else the
/// panel's active tab.
fn view_slot(app: &App) -> Slot {
    match full_screen(app).then(|| focus_slot(app)).flatten() {
        Some(slot) => slot,
        None => Slot::Panel(app.terminal.active),
    }
}

/// The terminals the tab bar lists, in order: the panel's tabs; in full screen the editor-strip
/// terminals after them, so every terminal tab is one click away there (AC-TM3, D-UI3-11).
pub fn bar_slots(app: &App) -> Vec<Slot> {
    let p = &app.terminal;
    let panel = (0..p.tabs.len()).map(Slot::Panel);
    if full_screen(app) {
        panel.chain((0..p.editor.len()).map(Slot::Editor)).collect()
    } else {
        panel.collect()
    }
}

/// The terminal the tab bar marks as active: the one in full screen, else the panel's active tab.
pub fn bar_active(app: &App) -> Slot {
    view_slot(app)
}

/// The editor-strip terminal drawn in the editor area (not full screen) when the last press
/// went to its grid, with that grid's area.
fn editor_grab(app: &App) -> Option<(Slot, Rect)> {
    if full_screen(app) {
        return None;
    }
    let k = shown_editor(app)?;
    (app.terminal.sel_on == Some(app.terminal.editor[k].id()))
        .then_some((Slot::Editor(k), app.layout.editor))
}

/// The editor-strip terminal at strip entry `i` (entries after the documents, D1).
pub fn strip_terminal(app: &App, i: usize) -> Option<usize> {
    i.checked_sub(app.docs.len())
        .filter(|k| *k < app.terminal.editor.len())
}

/// The strip entry shown in the editor area: the editor-strip terminal, else the active
/// document; `None` with neither.
pub fn strip_current(app: &App) -> Option<usize> {
    match shown_editor(app) {
        Some(k) => Some(app.docs.len() + k),
        None => (app.active < app.docs.len()).then_some(app.active),
    }
}

/// Shows editor-strip terminal `k` in the editor area and gives it the keys.
pub fn show_editor_tab(app: &mut App, k: usize) {
    let Some(id) = app.terminal.editor.get(k).map(TermTab::id) else {
        return;
    };
    if let Some(d) = app.docs.get_mut(app.active) {
        d.buffer.break_undo_group();
    }
    app.editor_term = Some(id);
    app.focus = Focus::Editor;
    app.dirty = true;
}

/// Opens `tab` as an editor-strip terminal of saved connection `conn` on that connection's
/// place `place`, named `name` (the saved, validated name), shown full screen with the keys
/// (S6-a). f11 then leaves full screen and the tab keeps the keys in the strip.
pub fn open_editor_tab(
    app: &mut App,
    mut tab: TermTab,
    conn: ConnId,
    place: PlaceId,
    name: &str,
) -> TermId {
    tab.placement = Placement::Editor(conn);
    tab.place = place;
    tab.name = name.to_string();
    let id = tab.id;
    app.terminal.editor.push(tab);
    let k = app.terminal.editor.len() - 1;
    show_editor_tab(app, k);
    let p = &mut app.terminal;
    p.full = true;
    p.full_from = Some((p.visible, Focus::Editor));
    p.full_editor = Some(id);
    reset_view(p);
    id
}

/// [`open_editor_tab`] for a started program whose `Notify` came from [`notify_for`].
pub fn open_editor_term(
    app: &mut App,
    conn: ConnId,
    place: PlaceId,
    name: &str,
    term: Terminal,
    shell: PathBuf,
    output: Arc<AtomicBool>,
) -> TermId {
    open_editor_tab(
        app,
        TermTab::started(term, shell, output),
        conn,
        place,
        name,
    )
}

/// Most terminal tabs one saved connection has open at once (SEC-S2-30, SEC-R29); the next is
/// refused with the `too_many_tabs` notice.
pub const MAX_SSH_TABS: usize = 16;

/// Saved connection `conn` as the registry knows it, and the place it is connected on when
/// that place has its connection now (`None`: not connected, reconnecting or offline).
fn ssh_conn(app: &App, conn: ConnId) -> Option<(SavedConnection, Option<PlaceId>)> {
    let view = crate::ssh_conn::registry::list(app)
        .iter()
        .find(|v| v.entry.id == conn)?;
    let place = match view.state {
        ConnState::Connected { place } => Some(place),
        _ => None,
    };
    let live = place.filter(|p| app.places.ssh(*p).is_some_and(|s| s.is_live()));
    Some((view.entry.clone(), live))
}

/// The S10 notice `kind` about saved connection `entry`.
fn ssh_notice(app: &mut App, kind: NoticeKind, entry: &SavedConnection) {
    super::ssh_dialogs::notice(app, kind, entry);
}

/// A new SSH terminal tab of saved connection `conn` (A1, AC-8): the host's login shell in a
/// helper PTY on the connection's place, started in that place's folder (never a local shell,
/// never a remote `cd` string), titled with the saved name only, shown full screen with the keys
/// (S6-a, A3). Refused with one notice when the connection is not up (`nt_not_connected`) or
/// already has [`MAX_SSH_TABS`] tabs (`too_many_tabs`); `None` then, and when nothing started.
pub fn open_ssh_tab(app: &mut App, conn: ConnId) -> Option<TermId> {
    let (entry, place) = ssh_conn(app, conn)?;
    let Some(place) = place else {
        ssh_notice(app, NoticeKind::NotConnected, &entry);
        return None;
    };
    if app.terminal.editor_ids(conn).len() >= MAX_SSH_TABS {
        ssh_notice(app, NoticeKind::TooManyTabs, &entry);
        return None;
    }
    let output = Arc::new(AtomicBool::new(false));
    let dir = server_tab_dir(app, place);
    let size = full_size(app);
    match spawn_remote_sized(app, place, &output, dir.as_ref(), size) {
        Ok((term, shell, dir)) => {
            let id = open_editor_term(app, conn, place, &entry.name, term, shell, output);
            if let Some(k) = app.terminal.editor_index(id) {
                app.terminal.editor[k].cwd = dir;
            }
            if let Some(v) = app.ssh.registry.get_mut(&conn) {
                v.tabs.push(id);
            }
            Some(id)
        }
        Err(Spawned::NotConnected(_)) => {
            ssh_notice(app, NoticeKind::NotConnected, &entry);
            None
        }
        Err(Spawned::Failed(text)) => {
            app.warn(text);
            None
        }
    }
}

/// Enter on the ended SSH tab `k`: a new shell of its connection in the same tab, in its own
/// start folder, while the connection is up; otherwise the `nt_not_connected` notice (S6-d).
fn restart_ssh(app: &mut App, k: usize) {
    let Some(tab) = app.terminal.editor.get(k) else {
        return;
    };
    let Some(conn) = tab.conn() else {
        return;
    };
    let cwd = tab.cwd.clone();
    let Some((entry, place)) = ssh_conn(app, conn) else {
        return;
    };
    let Some(place) = place else {
        ssh_notice(app, NoticeKind::NotConnected, &entry);
        return;
    };
    let output = Arc::new(AtomicBool::new(false));
    let dir = cwd.map(|c| At::new(place, c));
    let size = app.terminal.editor[k].size();
    match spawn_remote_sized(app, place, &output, dir.as_ref(), size) {
        Ok((term, shell, dir)) => {
            replace_slot(app, Slot::Editor(k), term, shell, output);
            let tab = &mut app.terminal.editor[k];
            tab.place = place;
            tab.cwd = dir;
        }
        Err(Spawned::NotConnected(_)) => ssh_notice(app, NoticeKind::NotConnected, &entry),
        Err(Spawned::Failed(text)) => app.warn(text),
    }
}

/// The grid of a terminal drawn full screen: the window less its status row (80 x 23 before
/// the first frame).
fn full_size(app: &App) -> (u16, u16) {
    let s = app.layout.status;
    let (w, h) = (s.x + s.width, s.y + s.height);
    if w > 0 && h > 1 { (w, h - 1) } else { (80, 23) }
}

/// Closes terminal `id` the user chose to close (its 'x', ctrl+w, the close question): the
/// last SSH tab of a connection that stays up says how to disconnect (S6-d, `last_tab_closed`).
fn close_chosen(app: &mut App, id: TermId) {
    let conn = app
        .terminal
        .editor_index(id)
        .and_then(|k| app.terminal.editor[k].conn());
    if !close_by_id(app, id) {
        return;
    }
    let Some(conn) = conn else {
        return;
    };
    if app.terminal.editor_ids(conn).is_empty()
        && let Some((entry, Some(_))) = ssh_conn(app, conn)
    {
        ssh_notice(app, NoticeKind::LastTabClosed, &entry);
    }
}

/// Closes terminal `id`, panel or editor strip, without asking (its process group is hung up
/// off the UI thread). Closing the shown editor-strip terminal shows its neighbour in the
/// strip, else the active document; full screen of the last one ends with it. False when no
/// terminal has that id.
pub fn close_by_id(app: &mut App, id: TermId) -> bool {
    if let Some(i) = app.terminal.tabs.iter().position(|t| t.id == id) {
        close_tab(app, i);
        return true;
    }
    let Some(k) = app.terminal.editor_index(id) else {
        return false;
    };
    let tab = app.terminal.editor.remove(k);
    if let Some(v) = tab.conn().and_then(|c| app.ssh.registry.get_mut(&c)) {
        v.tabs.retain(|t| *t != id);
    }
    if app.terminal.sel_on == Some(id) {
        reset_view(&mut app.terminal);
    }
    if app.editor_term == Some(id) {
        let p = &mut app.terminal;
        let next = p.editor.get(k.min(p.editor.len().saturating_sub(1)));
        app.editor_term = next.map(TermTab::id);
        // Full screen goes on with the terminal shown next (as AC-F3 in the panel).
        if p.full_editor == Some(id) {
            reset_view(p);
            match app.editor_term {
                Some(next) => p.full_editor = Some(next),
                None => p.end_full(),
            }
        }
    }
    app.dirty = true;
    drop_later(tab.term);
    true
}

/// The 'x' of editor-strip terminal `k` (and ctrl+w in it): as a panel tab's 'x', asking first
/// while a program other than the shell runs.
pub fn close_editor_asking(app: &mut App, k: usize) {
    ask_close(app, Slot::Editor(k));
}

/// Closes every editor-strip terminal once (a workspace switch); the user closed none of them,
/// so no connection says it stays up.
pub fn close_editor_tabs(app: &mut App) {
    let ids: Vec<TermId> = app.terminal.editor.iter().map(TermTab::id).collect();
    for id in ids {
        close_by_id(app, id);
    }
}

/// The mouse over the editor area while it shows an editor-strip terminal: its grid works as
/// the panel's does ([`grid_mouse`]: a press gives it the keys, a drag selects and copies, the
/// wheel scrolls back, a program that asked for the mouse gets it); the document under it is
/// never reached. Drags and the release after a press here are followed by [`handle_mouse`].
/// False when the editor area shows a document.
pub fn editor_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    let Some(k) = shown_editor(app) else {
        return false;
    };
    if matches!(ev.kind, MK::Down(_)) {
        app.terminal.captured = false;
        app.terminal.end_drag();
    }
    let owner = Some(app.terminal.editor[k].id());
    grid_mouse(app, ev, Slot::Editor(k), app.layout.editor, owner);
    app.dirty = true;
    true
}

/// Gives the terminal in `slot` a grid of `area` (a no-op when equal).
pub fn fit_slot(app: &App, slot: Slot, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if let Some(tab) = app.terminal.tab(slot)
        && let Some(t) = &tab.term
    {
        let area = cells_area(Some(tab), area);
        fit_term(t, area.width, area.height, app.cell_px);
    }
}

/// Snapshot of the terminal in `slot` for this frame.
pub fn snapshot_slot(app: &mut App, slot: Slot) {
    if let Some(tab) = app.terminal.tab_mut(slot) {
        tab.refresh();
    }
}

// ---- commands ------------------------------------------------------------------------------

/// ctrl+`, the one key a focused terminal keeps (D280): hidden, show the panel and give it the
/// keys (a terminal starts when there is none); shown, hide it, whatever has the keys. The
/// terminals keep running while hidden.
fn toggle(app: &mut App, _: CmdArgs) -> CmdResult {
    if app.terminal.visible {
        hide(app);
    } else {
        show(app);
    }
    Ok(())
}

/// Hides the panel (shift+f12); the terminals keep running.
fn hide_terminal(app: &mut App, _: CmdArgs) -> CmdResult {
    hide(app);
    Ok(())
}

/// The tab bar's '+' (D280, D291): a new terminal tab, shown with
/// the keys, its shell started in the active file's root (the first root still on disk when
/// that one is gone).
pub fn new_terminal(app: &mut App) {
    if add_tab(app) {
        reveal(app);
    }
}

/// ctrl+n in a focused terminal (D330): the same as the '+'. Bound in `[terminal]` only; the
/// palette does not list it (D291).
fn new_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    // In an SSH tab the new tab belongs to the same connection, never a local shell (S6-d).
    if let Some(Slot::Editor(k)) = key_slot(app) {
        if let Some(conn) = app.terminal.editor[k].conn() {
            open_ssh_tab(app, conn);
        }
        return Ok(());
    }
    new_terminal(app);
    Ok(())
}

/// ctrl+w in a focused terminal (D330): the same as that tab's 'x', question included; in an
/// editor-strip terminal it closes that tab only.
fn close_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    match key_slot(app) {
        Some(slot @ Slot::Editor(_)) => ask_close(app, slot),
        _ => {
            let i = app.terminal.active;
            close_tab_asking(app, i);
        }
    }
    Ok(())
}

/// `terminal.agent`: opens the configured agent command in its own tab in the active workspace
/// folder; the same folder's running agent tab is focused instead of a second one.
fn agent_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    open_agent(app);
    Ok(())
}

/// The first word of an agent command: the tab's title.
pub(crate) fn agent_label(command: &str) -> String {
    command
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Opens (or focuses) the agent tab of the active place's workspace folder. The folder is the
/// active root (the home folder when no local folder is open); on an SSH place the shell is
/// the server's, in that place's root. The command is typed into the shell, so the shell
/// resolves it and shows its own error when it is not found.
pub(crate) fn open_agent(app: &mut App) {
    let command = app.settings.agent.command.trim().to_string();
    let place = new_tab_place(app);
    let dir: Option<PathBuf> = if place.is_local() {
        Some(local_tab_dir(app).as_path().to_path_buf())
    } else {
        // place: own-place (compared with the same place's own tabs only)
        server_tab_dir(app, place).and_then(|d| d.on(place).map(Path::to_path_buf))
    };
    let same = |t: &TermTab| t.agent.is_some() && t.running() && t.place == place && t.cwd == dir;
    if let Some(i) = app.terminal.tabs.iter().position(same) {
        app.terminal.active = i;
        app.terminal.end_drag();
        reveal(app);
        return;
    }
    if !add_placed_tab(app) {
        return;
    }
    reveal(app);
    if let Some(t) = app.terminal.tabs.last_mut() {
        t.agent = Some(agent_label(&command));
    }
    let mut bytes = command.into_bytes();
    bytes.push(b'\r');
    send(app, &bytes);
}

/// Where a local shell starts: only a folder of this machine (SEC-S6): the active file's root,
/// else the first root whose folder exists (one stat per click), else the home folder.
fn local_tab_dir(app: &App) -> LocalPath {
    let active = app.active_root().and_then(|r| r.local());
    let found = active
        .clone()
        // place: local (a LocalPath)
        .filter(|p| p.as_path().is_dir())
        .or_else(|| {
            let mut roots = app.workspace.roots().iter().filter_map(|r| r.local());
            // place: local (a LocalPath)
            roots.find(|p| p.as_path().is_dir())
        })
        .or(active);
    found.unwrap_or_else(local_home)
}

/// The home folder of this machine (`/` when it cannot be told).
fn local_home() -> LocalPath {
    local_at(crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/")))
}

/// `path` on this machine: a path vr-ide itself chose there (the home folder, a restored
/// local terminal's folder), never one a server named.
fn local_at(path: PathBuf) -> LocalPath {
    match At::new(PlaceId::LOCAL, path).local() {
        Some(p) => p,
        None => unreachable!("an At on LOCAL is a local path"),
    }
}

/// The place a new terminal starts on: the place commands act on now ([`App::active_place`]:
/// the active tab's, the active document's, the place last active).
pub(crate) fn new_tab_place(app: &App) -> PlaceId {
    app.active_place()
}

/// The place a line typed by [`type_line`] with [`LineTarget::Active`] (`/run`) runs on, by
/// the same reuse decision: the active tab's place when its program is running with the shell
/// in the foreground (it takes the line), else the place a new tab starts on.
pub(crate) fn line_place(app: &App) -> PlaceId {
    let reused = app
        .terminal
        .active_tab()
        .filter(|t| t.term.is_some() && t.running() && t.shell_in_foreground());
    match reused {
        Some(tab) => app.tab_place(tab),
        None => new_tab_place(app),
    }
}

/// Where a server shell of SSH place `place` starts: that place's root of the active
/// document when the document is on it, else its first root; `None` (the server's home)
/// without one. Only folders of `place` itself: never a local root or another server's
/// (SEC-S6), and nothing is looked up on the local disk (SEC-R8).
fn server_tab_dir(app: &App, place: PlaceId) -> Option<At> {
    server_root(app, place).map(crate::workspace::Root::at)
}

/// The root of SSH place `place` a program of it starts in ([`server_tab_dir`]): the active
/// document's root when the document is on `place`, else its
/// first root; `None` without one, and for LOCAL.
pub(crate) fn server_root(app: &App, place: PlaceId) -> Option<&crate::workspace::Root> {
    if place.is_local() {
        return None;
    }
    let on_place = app.views.get(app.active).is_some_and(|v| v.place == place);
    let file = app
        .active_doc()
        .and_then(|d| d.path.as_deref())
        .filter(|_| on_place);
    match app.places.ssh(place) {
        Some(s) if !s.ws.is_empty() => s.ws.active_root_by(file, |r| {
            // place: own-place (matched against that same place's missing folders)
            r.on(place)
                .is_some_and(|p| s.missing.iter().any(|m| m == p))
        }),
        _ => None,
    }
}

/// A tab's 'x' in the tab bar (D280, D296): closes that terminal (its process group is hung
/// up) at once, unless a program other than the shell holds its foreground: then "Close
/// terminal?" asks first, Cancel selected. When the foreground cannot be told on a running
/// terminal it asks too, naming "A program"; an exited terminal closes at once.
pub fn close_tab_asking(app: &mut App, i: usize) {
    ask_close(app, Slot::Panel(i));
}

/// [`close_tab_asking`] for the terminal in `slot`; the question carries that terminal's id.
fn ask_close(app: &mut App, slot: Slot) {
    let Some(tab) = app.terminal.tab(slot) else {
        return;
    };
    let id = tab.id;
    if !tab.running() || tab.shell_in_foreground() {
        close_chosen(app, id);
        return;
    }
    let program = tab
        .foreground_name()
        .unwrap_or_else(|| app.t("terminal.a_program").into());
    let message = app.tf("terminal.close_running", &[("program", &program)]);
    // Close is the default (Enter, or y); Cancel answers Esc and n (D-UI3-14).
    let dialog = ConfirmDialog::new(
        app.t("terminal.close_title"),
        message,
        &[app.t("terminal.close_button"), app.t("dialog.cancel")],
    )
    .with_yes_no(0);
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::CloseTerminal(id),
    );
}

/// Close was chosen: terminal `id` goes (a server or helper PTY may have no local pid to tell
/// it by); already gone = nothing.
pub fn answer_close(app: &mut App, id: TermId) {
    close_chosen(app, id);
}

/// Closes terminal `i` without asking: its process group is hung up; the last one hides the
/// panel.
pub fn close_tab(app: &mut App, i: usize) {
    if let Some(tab) = take_tab(app, i) {
        drop_later(tab.term);
    }
}

/// Takes terminal `i` out of the panel with its program still running; the last one hides
/// the panel.
fn take_tab(app: &mut App, i: usize) -> Option<TermTab> {
    let p = &mut app.terminal;
    if i >= p.tabs.len() {
        return None;
    }
    let tab = p.tabs.remove(i);
    // f11 full screen goes on with the tab that becomes active (AC-F3); the last tab's close
    // ends it below (hide). An editor-strip terminal's full screen is not the panel's: it stays,
    // and leaving it later finds the panel hidden.
    p.end_drag();
    p.captured = false;
    p.tab_drag = None;
    if p.tabs.is_empty() {
        p.active = 0;
        let editor_full = p.full_editor.filter(|_| p.full);
        hide(app);
        if let Some(id) = editor_full {
            let p = &mut app.terminal;
            p.full = true;
            p.full_from = Some((false, Focus::Editor));
            p.full_editor = Some(id);
        }
    } else if i < p.active || p.active >= p.tabs.len() {
        p.active = p.active.saturating_sub(1).min(p.tabs.len() - 1);
    }
    app.dirty = true;
    Some(tab)
}

fn next(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, true);
    Ok(())
}

fn prev(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, false);
    Ok(())
}

/// grow / shrink: the panel's height at the bottom, its width on the right (T19). The stored
/// share is clamped to what can be drawn, so the next key press changes the panel at once.
fn grow(app: &mut App, _: CmdArgs) -> CmdResult {
    step_size(app, true);
    Ok(())
}

fn shrink(app: &mut App, _: CmdArgs) -> CmdResult {
    step_size(app, false);
    Ok(())
}

/// Full screen hides the panel and its layout: a size or place change there would apply to
/// something unseen, measured on the wrong grid. Says so instead (shown after full screen).
fn held_in_full_screen(app: &mut App) -> bool {
    if !full_screen(app) {
        return false;
    }
    let back = app.key_hint("terminal.full_screen");
    let text = app.tf("terminal.full_screen", &[("back", &back)]);
    // Repeated presses must not stack copies for when the layout is back.
    if !app.notices.iter().any(|n| n.text == text) {
        app.info(text);
    }
    true
}

fn step_size(app: &mut App, up: bool) {
    use crate::ui::layout::{EDITOR_MIN_ROWS, TERMINAL_MIN_ROWS, right_cols};
    if held_in_full_screen(app) {
        return;
    }
    let right = right_now(app);
    let column = app.layout.tabs.width;
    let screen = app.layout.status.y + app.layout.status.height;
    // Drawable range in percent; the whole 10..=90 before the first frame.
    let (lo, hi) = if right && column > 0 {
        (
            share(right_cols(column, HEIGHT_MIN), column),
            share(right_cols(column, HEIGHT_MAX), column),
        )
    } else if !right && app.terminal.visible && screen > 0 && app.layout.terminal.height > 0 {
        let total =
            app.layout.terminal.height + app.layout.terminal_top.height + app.layout.editor.height;
        let max_rows = if total >= TERMINAL_MIN_ROWS + EDITOR_MIN_ROWS {
            total - EDITOR_MIN_ROWS
        } else {
            total
        };
        (
            share(TERMINAL_MIN_ROWS.min(total), screen),
            share(max_rows, screen),
        )
    } else {
        (HEIGHT_MIN, HEIGHT_MAX)
    };
    let lo = lo.clamp(HEIGHT_MIN, HEIGHT_MAX);
    let hi = hi.clamp(lo, HEIGHT_MAX);
    if right {
        app.terminal.width_cols = None;
    }
    let p = &mut app.terminal;
    let v = if right {
        &mut p.width_percent
    } else {
        &mut p.height_percent
    };
    // A stored share outside the drawable range counts as the nearest drawn one.
    let now = (*v).clamp(lo, hi);
    *v = if up {
        (now + HEIGHT_STEP).min(hi)
    } else {
        now.saturating_sub(HEIGHT_STEP).max(lo)
    };
}

/// `cells` of `total` as a rounded percent.
pub(crate) fn share(cells: u16, total: u16) -> u16 {
    ((u32::from(cells) * 100 + u32::from(total) / 2) / u32::from(total.max(1))) as u16
}

/// ctrl+f7: bottom ↔ right for this session (D227). A hidden panel stays hidden.
fn toggle_position(app: &mut App, _: CmdArgs) -> CmdResult {
    if held_in_full_screen(app) {
        return Ok(());
    }
    let to = match app.terminal.position {
        TerminalPosition::Bottom => TerminalPosition::Right,
        TerminalPosition::Right => TerminalPosition::Bottom,
    };
    set_position(app, to);
    Ok(())
}

/// Puts the panel at `to` for this session (ctrl+f7, `/term right|bottom`) and says so: where
/// it is shown when the editor column is too narrow for the right, and the setting that keeps
/// the choice when it differs from settings.toml (the file is never written, D227).
pub fn set_position(app: &mut App, to: TerminalPosition) {
    let name = |p: TerminalPosition| match p {
        TerminalPosition::Bottom => "bottom",
        TerminalPosition::Right => "right",
    };
    let place = match to {
        TerminalPosition::Bottom => app.t("terminal.at_bottom"),
        TerminalPosition::Right => app.t("terminal.on_right"),
    };
    if app.terminal.position == to {
        app.info(app.tf("terminal.already", &[("place", &place)]));
        return;
    }
    let p = &mut app.terminal;
    p.position = to;
    // The grid changes shape: a drag of a selection or of the old edge no longer applies.
    p.end_drag();
    p.resizing = false;
    p.tab_drag = None;
    app.dirty = true;
    let mut text = app.tf("terminal.placed", &[("place", &place)]);
    if to == TerminalPosition::Right && !right_now(app) {
        text.push_str(&app.tf(
            "terminal.narrow",
            &[("n", &crate::ui::layout::TERMINAL_RIGHT_MIN_COLUMNS)],
        ));
    }
    if app.settings.terminal_position != to {
        text.push_str(&app.tf("terminal.keep", &[("name", &name(to))]));
    }
    app.info(text);
}

/// The panel goes on the right in an editor column `width` cells wide (the setting, unless the
/// column is too narrow).
pub fn right_in(app: &App, width: u16) -> bool {
    app.terminal.position == TerminalPosition::Right && crate::ui::layout::right_fits(width)
}

/// The panel is (or, shown, would be) on the right at the last frame's size. The tab bar spans
/// the editor column; before the first frame the setting alone decides.
fn right_now(app: &App) -> bool {
    let column = app.layout.tabs.width;
    if app.layout.status.height == 0 {
        return app.terminal.position == TerminalPosition::Right;
    }
    right_in(app, column)
}

/// The editor gets the keys; the panel stays (`focus.editor`, also what a click on the editor does).
fn focus_editor(app: &mut App, _: CmdArgs) -> CmdResult {
    // An editor-strip terminal in full screen goes back to the strip, keeping the keys.
    if full_screen(app) && full_is_editor(app) {
        leave_full(app);
        return Ok(());
    }
    // Full screen lays out no editor, which is not a covered one: leave it as ctrl+` does.
    if full_screen(app) {
        hide(app);
        return Ok(());
    }
    // A panel that covers the whole editor keeps the keys: nothing would show them.
    if editor_covered(app) && has_keys(app) {
        return Ok(());
    }
    super::search::focus_editor(app);
    Ok(())
}

/// The last frame left the editor no rows (a window too short for both editor and panel).
/// Before the first frame nothing is known and the editor counts as shown.
pub fn editor_covered(app: &App) -> bool {
    app.layout.status.height > 0 && app.layout.editor.height == 0
}

/// Shows the panel with the keys on it, starting a terminal when there is none.
fn show(app: &mut App) {
    if app.terminal.tabs.is_empty() && !add_tab(app) {
        return;
    }
    reveal(app);
}

pub(crate) fn reveal(app: &mut App) {
    // Full screen of an editor-strip terminal ends: the panel and its keys are shown instead.
    if full_is_editor(app) {
        let p = &mut app.terminal;
        p.end_full();
        reset_view(p);
    }
    if !app.terminal.visible {
        // While hidden, tabs were not snapshot after a wake (their Notify stays disarmed until
        // the next snapshot): take one of each so titles and exit markers are current, which
        // also re-arms every Notify.
        for tab in &mut app.terminal.tabs {
            tab.refresh();
        }
    }
    // A side column that took the whole width would leave the panel no cells.
    if app.layout.editor.width == 0 && app.layout.explorer.width > 0 {
        app.explorer.visible = false;
    }
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app.dirty = true;
}

/// The last frame left the panel no cells (a side column took the whole width, or the editor has
/// no rows): keys must not go to a terminal nobody can see.
fn covered(app: &App) -> bool {
    let l = &app.layout;
    l.status.height > 0
        && (l.terminal.width == 0 || l.terminal.height == 0)
        && (l.editor.width == 0 || l.editor.height == 0)
}

/// Hides the panel; terminals keep running. The editor gets the keys if the panel had them.
fn hide(app: &mut App) {
    let p = &mut app.terminal;
    p.visible = false;
    p.end_full();
    p.end_drag();
    p.captured = false;
    p.sel_on = None;
    p.resizing = false;
    p.tab_drag = None;
    if app.focus == Focus::Terminal {
        super::search::focus_editor(app);
    }
    app.dirty = true;
}

fn step(app: &mut App, forward: bool) {
    let n = app.terminal.tabs.len();
    if n == 0 {
        return;
    }
    let p = &mut app.terminal;
    p.active = if forward {
        (p.active + 1) % n
    } else {
        (p.active + n - 1) % n
    };
    p.end_drag();
    // A release now would reach another program.
    p.captured = false;
    reveal(app);
}

/// Starts a local shell in a new panel tab and makes it active; a failure becomes an error
/// notice. The panel holds local terminals only (A12): its folder is [`panel_dir`].
fn add_tab(app: &mut App) -> bool {
    let cwd = panel_dir(app);
    add_local_tab(app, &cwd)
}

/// Where a panel terminal starts (A12): the active local folder ([`local_tab_dir`]); while an
/// SSH tab is shown or a server file is the active document, the first local workspace folder
/// that exists, else the home folder. Never a path the active server place names (a local
/// folder may carry the same path as a decoy).
fn panel_dir(app: &App) -> LocalPath {
    let remote_shown = shown_editor(app).is_some()
        || app
            .views
            .get(app.active)
            .is_some_and(|v| !v.place.is_local());
    if !remote_shown {
        return local_tab_dir(app);
    }
    let mut roots = app.workspace.roots().iter().filter_map(|r| r.local());
    // place: local (a LocalPath)
    let first = roots.find(|p| p.as_path().is_dir());
    first.unwrap_or_else(local_home)
}

/// A new tab on the place commands act on ([`new_tab_place`]) for a line typed by
/// [`type_line`]: a local shell in the root of the active file, else the first root (spec W),
/// or a server shell in that place's folder.
fn add_placed_tab(app: &mut App) -> bool {
    let place = new_tab_place(app);
    if place.is_local() {
        let cwd = local_tab_dir(app);
        return add_local_tab(app, &cwd);
    }
    let dir = server_tab_dir(app, place);
    add_server_tab(app, place, dir)
}

/// A new local terminal tab whose shell starts in `cwd`, a LOCAL folder as the session
/// restores it.
pub(crate) fn add_tab_in(app: &mut App, cwd: &Path) -> bool {
    add_local_tab(app, &local_at(cwd.to_path_buf()))
}

/// A new local shell in `cwd`, made active. False when nothing started (one notice says why).
fn add_local_tab(app: &mut App, cwd: &LocalPath) -> bool {
    let output = Arc::new(AtomicBool::new(false));
    match spawn(app, &output, cwd) {
        Ok((term, shell)) => {
            push_tab(app, term, shell, output);
            if let Some(t) = app.terminal.tabs.last_mut() {
                t.cwd = Some(cwd.as_path().to_path_buf());
            }
            true
        }
        Err(e) => {
            app.error(app.tf("terminal.error", &[("error", &e)]));
            false
        }
    }
}

/// A new tab whose shell runs on the server of SSH place `place`, in `dir` (`None`: the home
/// there), made active. False when nothing started (one notice says why).
fn add_server_tab(app: &mut App, place: PlaceId, dir: Option<At>) -> bool {
    let output = Arc::new(AtomicBool::new(false));
    match spawn_remote(app, place, &output, dir.as_ref()) {
        Ok((term, shell, dir)) => {
            push_tab(app, term, shell, output);
            if let Some(t) = app.terminal.tabs.last_mut() {
                t.cwd = dir;
                t.place = place;
            }
            true
        }
        Err(text) => {
            app.warn(text);
            false
        }
    }
}

/// The first server tab of SSH place `place` once it has its connection (plan ssh-ws §2
/// Connect step 5): its server shell in `dir` (`None`: the home there), active and shown, a
/// terminal like any other of the place. False when nothing started (one notice says why).
pub(crate) fn add_place_tab(app: &mut App, place: PlaceId, dir: Option<At>) -> bool {
    if !add_server_tab(app, place, dir) {
        return false;
    }
    reveal(app);
    true
}

/// Adds a tab for a started program and makes it the active tab.
fn push_tab(app: &mut App, term: Terminal, shell: PathBuf, output: Arc<AtomicBool>) {
    let p = &mut app.terminal;
    p.tabs.push(TermTab::started(term, shell, output));
    p.active = p.tabs.len() - 1;
    p.end_drag();
    p.captured = false;
}

/// Puts a newly started program in tab `i` in place of the exited one.
pub(crate) fn replace_term(
    app: &mut App,
    i: usize,
    term: Terminal,
    shell: PathBuf,
    output: Arc<AtomicBool>,
) {
    replace_slot(app, Slot::Panel(i), term, shell, output);
}

/// Puts a newly started program in the tab of `slot` in place of the exited one; the tab shows
/// "starting" again until the program shows something.
fn replace_slot(
    app: &mut App,
    slot: Slot,
    term: Terminal,
    shell: PathBuf,
    output: Arc<AtomicBool>,
) {
    let Some(tab) = app.terminal.tab_mut(slot) else {
        drop_later(Some(term));
        return;
    };
    let old = tab.term.replace(term);
    tab.shell = shell;
    tab.output = output;
    tab.scroll = 0;
    tab.set_grid(Grid::default());
    tab.seen_output = false;
    drop_later(old);
}

/// Enter on an exited terminal: a new shell in the same tab. An editor-strip terminal restarts
/// through its own connection only, never as a local shell (S6-d).
fn restart(app: &mut App, slot: Slot) {
    let i = match slot {
        Slot::Panel(i) => i,
        Slot::Editor(k) => return restart_ssh(app, k),
    };
    let Some(tab) = app.terminal.tabs.get(i) else {
        return;
    };
    // The tab's own place.
    let place = tab.place();
    let output = Arc::new(AtomicBool::new(false));
    if !place.is_local() {
        // A server tab restarts in its own start folder there (AC-R15).
        let dir = tab.cwd.as_ref().map(|c| At::new(place, c));
        match spawn_remote(app, place, &output, dir.as_ref()) {
            Ok((term, shell, dir)) => {
                replace_term(app, i, term, shell, output);
                let tab = &mut app.terminal.tabs[i];
                tab.place = place;
                tab.cwd = dir;
            }
            Err(text) => app.warn(text),
        }
        return;
    }
    // A local shell starts in the active LOCAL folder, else the home folder (SEC-S6).
    let cwd = (app.active_root().and_then(|r| r.local())).unwrap_or_else(local_home);
    match spawn(app, &output, &cwd) {
        Ok((term, shell)) => replace_term(app, i, term, shell, output),
        Err(e) => app.error(app.tf("terminal.error", &[("error", &e)])),
    }
}

/// Closes the terminal in `slot` as its tab's x does ([`close_tab_asking`]).
fn close_active(app: &mut App, slot: Slot) {
    ask_close(app, slot);
}

/// Drops a terminal off the UI thread: vr-term's Drop waits up to a grace period for a child
/// that ignores SIGHUP.
fn drop_later(term: Option<Terminal>) {
    let Some(term) = term else {
        return;
    };
    // When no thread can be started the closure, and the terminal with it, is dropped here.
    let _ = std::thread::Builder::new()
        .name("vr-term-close".into())
        .spawn(move || drop(term));
}

/// `$SHELL` (or the test override), falling back to `/bin/sh` when it cannot start, in `cwd`:
/// a folder of this machine only (SEC-S6).
fn spawn(
    app: &App,
    output: &Arc<AtomicBool>,
    cwd: &LocalPath,
) -> Result<(Terminal, PathBuf), TermError> {
    let cwd = cwd.as_path();
    let p = &app.terminal;
    let preferred = p.shell.clone().or_else(|| {
        std::env::var_os("SHELL")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    });
    // bash and zsh start through vr-ide's shell integration scripts, which mark each command;
    // unit tests start no such shell and write nothing into the state folder.
    let extras = SpawnExtras {
        shell_integration: (!cfg!(test))
            .then(|| vr_config::state_dir().join(SHELL_INTEGRATION_DIR)),
        ..SpawnExtras::default()
    };
    let start = |shell: &Path| {
        spawn_program(app, output, shell, Vec::new(), cwd, extras.clone())
            .map(|t| (t, shell.to_path_buf()))
    };
    let fallback = Path::new(FALLBACK_SHELL);
    match preferred {
        Some(shell) if shell != fallback => match start(&shell) {
            Err(TermError::Spawn { .. }) => start(fallback),
            other => other,
        },
        _ => start(fallback),
    }
}

/// Starts `program` in a PTY of the panel's size with the terminal environment; its `Notify`
/// sets `output` and the panel's wake flag.
pub(crate) fn spawn_program(
    app: &App,
    output: &Arc<AtomicBool>,
    program: &Path,
    args: Vec<OsString>,
    cwd: &Path,
    extras: SpawnExtras,
) -> Result<Terminal, TermError> {
    let size = spawn_size(app);
    spawn_sized(app, output, program, args, cwd, extras, Vec::new(), size)
}

/// [`spawn_program`] at `(cols, rows)` with `env` added after the terminal environment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_sized(
    app: &App,
    output: &Arc<AtomicBool>,
    program: &Path,
    args: Vec<OsString>,
    cwd: &Path,
    extras: SpawnExtras,
    env: Vec<(OsString, OsString)>,
    (cols, rows): (u16, u16),
) -> Result<Terminal, TermError> {
    // A program of this machine: an SSH place's programs run on the server ([`spawn_remote`]).
    spawn_here(app, output, program, args, cwd, extras, env, (cols, rows))
}

/// Starts `program` on this machine, without the place switch (callers decide).
#[allow(clippy::too_many_arguments)]
fn spawn_here(
    app: &App,
    output: &Arc<AtomicBool>,
    program: &Path,
    args: Vec<OsString>,
    cwd: &Path,
    extras: SpawnExtras,
    env: Vec<(OsString, OsString)>,
    (cols, rows): (u16, u16),
) -> Result<Terminal, TermError> {
    let p = &app.terminal;
    let mut child = child_env(&p.env, crate::theme::ColorDepth::detect());
    child.extend(env);
    let mut extras = extras;
    if cfg!(test) {
        // Unit tests' programs run no start-up file the host's environment names (their default
        // shell reads none from `HOME`); an entry of the test's own `terminal.env` still applies.
        extras
            .env_remove
            .extend(["ENV", "BASH_ENV"].map(OsString::from));
    }
    let notify = notify_for(app, output);
    // place: guarded (place switch above)
    Terminal::spawn_with(
        SpawnOptions {
            shell: program.to_path_buf(),
            args,
            cwd: cwd.to_path_buf(),
            env: child,
            cols,
            rows,
            scrollback: p.scrollback,
        },
        extras,
        notify,
    )
}

/// The `Notify` of a terminal: sets `output` and the panel's wake flag.
pub(crate) fn notify_for(app: &App, output: &Arc<AtomicBool>) -> vr_term::Notify {
    let (o, w) = (output.clone(), app.terminal.wake.clone());
    Arc::new(move || {
        o.store(true, Ordering::Release);
        w.store(true, Ordering::Release);
    })
}

/// Starts the host's login shell on the server of SSH place `place` in `dir` (`None`: the home
/// there) at the panel's size (AC-R9). Only a folder of `place` itself is sent (SEC-S6): a
/// path of another place is dropped and the shell starts in the home there. Returns at once:
/// the server is asked off the UI thread ([`remote::start`]). Only the locale and colour
/// variables vr-remote allows are sent (SEC-R19). Ok: the program, its shell and the folder
/// sent; Err: the notice to show; "not connected" while the place has no link (D32).
fn spawn_remote(
    app: &App,
    place: PlaceId,
    output: &Arc<AtomicBool>,
    dir: Option<&At>,
) -> Result<(Terminal, PathBuf, Option<PathBuf>), String> {
    spawn_remote_sized(app, place, output, dir, spawn_size(app)).map_err(|e| match e {
        Spawned::NotConnected(text) | Spawned::Failed(text) => text,
    })
}

/// Why a server shell did not start.
#[derive(Debug)]
enum Spawned {
    /// The place has no link now; the panel's "not connected" text.
    NotConnected(String),
    /// The server refused or the PTY failed; the notice to show.
    Failed(String),
}

/// [`spawn_remote`] at `(cols, rows)`, telling "not connected" apart from other failures.
fn spawn_remote_sized(
    app: &App,
    place: PlaceId,
    output: &Arc<AtomicBool>,
    dir: Option<&At>,
    (cols, rows): (u16, u16),
) -> Result<(Terminal, PathBuf, Option<PathBuf>), Spawned> {
    let not_connected =
        |host: &str| Spawned::NotConnected(app.tf("remote_term.not_connected", &[("host", &host)]));
    let Some(ssh) = app.places.ssh(place) else {
        return Err(not_connected("?"));
    };
    let Some(r) = ssh.live().map(|l| &l.remote) else {
        // The validated target names a place without a connection (SEC-S8).
        return Err(not_connected(&crate::ui::safe_text::sanitize(&ssh.target)));
    };
    let host = crate::ui::safe_text::sanitize(&r.info().host);
    // The place's own path only, with the id of the place the shell starts on: a folder of
    // another place gives `None` and the shell starts in the home there.
    // place: own-place (sent only to `place`'s own server)
    let dir = dir.and_then(|d| d.on(place)).map(Path::to_path_buf);
    let p = &app.terminal;
    let mut env = child_env(&p.env, crate::theme::ColorDepth::detect());
    env.extend(vr_remote::pty::local_env());
    let start = remote::Start {
        program: vr_remote::pty::Program::Shell,
        dir: dir.clone(),
        env,
        cols,
        rows,
        scrollback: p.scrollback,
        extras: SpawnExtras::default(),
        notify: notify_for(app, output),
        lang: app.lang(),
    };
    match remote::start(r, start) {
        Ok(term) => Ok((term, r.info().shell.clone(), dir)),
        Err(remote::StartError::NotConnected) => Err(not_connected(&host)),
        Err(remote::StartError::Term(e)) => {
            Err(Spawned::Failed(app.tf("terminal.error", &[("error", &e)])))
        }
    }
}

/// Environment of a new terminal: `COLORTERM=truecolor` only when vr-ide itself can show true
/// colour (its cells are otherwise downsampled, so a program must not be told it may use it);
/// the user's own entries come last and win.
pub(crate) fn child_env(
    user: &[(OsString, OsString)],
    depth: crate::theme::ColorDepth,
) -> Vec<(OsString, OsString)> {
    let mut env = Vec::new();
    if depth == crate::theme::ColorDepth::TrueColor {
        env.push((OsString::from("COLORTERM"), OsString::from("truecolor")));
    }
    env.extend(user.iter().cloned());
    env
}

/// Size for a new terminal: the panel's grid when laid out, else where the next frame puts it.
fn spawn_size(app: &App) -> (u16, u16) {
    let grid = |t: Rect| (t.height > 1 && t.width > 0).then(|| (t.width, t.height - 1));
    if let Some(size) = grid(app.layout.terminal) {
        return size;
    }
    let mut l = app.layout;
    let screen = l.status.y + l.status.height;
    if screen > 0 {
        if right_in(app, l.editor.width) {
            crate::ui::layout::place_terminal_right(
                &mut l,
                app.terminal.width_percent,
                app.terminal.width_cols,
            );
        } else {
            crate::ui::layout::place_terminal(&mut l, screen, app.terminal.height_percent);
        }
        if let Some(size) = grid(l.terminal) {
            return size;
        }
    }
    (80, 24)
}

// ---- event loop, layout ----------------------------------------------------------------------

/// After a wake: the tab bar's titles of the other tabs are refreshed. Output leaves a
/// scrolled-back view where it is (AC-F2): only a key, a paste or a scroll to the bottom returns
/// to it. A selection lives in the emulator and moves with its text. What programs copied goes
/// to the clipboard, from hidden terminals too. True when the panel must be redrawn.
pub fn refresh(app: &mut App) -> bool {
    let mut changed = false;
    let shown = shown_editor(app);
    // An editor-strip terminal in full screen draws the tab bar with the panel hidden: the
    // panel tabs' labels are kept current there too.
    let bar_only = full_is_editor(app);
    let mut copies = Copies::default();
    let p = &mut app.terminal;
    // Editor-strip terminals: the one in the editor area is snapshot by the next frame; the
    // others are refreshed so their strip labels stay current.
    for (k, tab) in p.editor.iter_mut().enumerate() {
        if !tab.output.swap(false, Ordering::AcqRel) {
            continue;
        }
        if let Some(term) = &tab.term {
            copies.merge(term.take_copies());
        }
        if shown != Some(k) {
            tab.refresh();
        }
        changed = true;
    }
    for (i, tab) in p.tabs.iter_mut().enumerate() {
        if !tab.output.swap(false, Ordering::AcqRel) {
            continue;
        }
        if let Some(term) = &tab.term {
            copies.merge(term.take_copies());
        }
        // The active tab is snapshot by the next frame; a hidden panel draws nothing, and not
        // re-arming its Notify keeps a busy background program from waking the loop.
        if (p.visible && i != p.active) || bar_only {
            tab.refresh();
        }
        changed |= p.visible || bar_only;
    }
    copy_program_text(app, copies);
    changed
}

/// Gives every terminal the panel's grid size (after each layout change; a no-op when equal).
pub fn fit(app: &mut App, grid: Rect) {
    if grid.width == 0 || grid.height == 0 {
        return;
    }
    for tab in &app.terminal.tabs {
        if let Some(t) = &tab.term {
            let cells = cells_area(Some(tab), grid);
            fit_term(t, cells.width, cells.height, app.cell_px);
        }
    }
}

/// Where `tab`'s cells are drawn in `area`: right of its command gutter, when it has one and
/// the area is wide enough to keep a column of cells beside it.
pub fn cells_area(tab: Option<&TermTab>, area: Rect) -> Rect {
    let gutter = tab.map_or(0, TermTab::gutter);
    if area.width <= gutter {
        return area;
    }
    Rect {
        x: area.x + gutter,
        width: area.width - gutter,
        ..area
    }
}

/// Resizes `t` when its grid or the window's cell size in pixels (`cell_px`, 0 x 0 in a
/// terminal) changed; the PTY reports both to the program. An exited terminal refuses
/// (`Closed`); its last screen keeps the old size.
pub(crate) fn fit_term(t: &Terminal, cols: u16, rows: u16, cell_px: (u16, u16)) {
    if t.size() != (cols, rows) || t.cell_pixels() != cell_px {
        let _ = t.resize_with_pixels(cols, rows, cell_px.0, cell_px.1);
    }
}

/// Snapshot of the active terminal for this frame.
pub fn snapshot_active(app: &mut App) {
    if let Some(tab) = app.terminal.active_mut() {
        tab.refresh();
    }
}

/// The active tab is drawn full screen (AC-F1): it was chosen for it, the terminal is where keys
/// go, and no dialog needs the screen (a quit or close question must be seen, SEC-S17).
pub fn full_screen(app: &App) -> bool {
    app.terminal.full && app.dialog.is_none() && full_keeps_focus(app)
}

/// The terminal full screen was chosen for is still where keys go: the panel's tab while the
/// panel is focused, or that same editor-strip terminal while the editor shows it.
fn full_keeps_focus(app: &App) -> bool {
    match app.terminal.full_editor {
        Some(id) => matches!(focus_slot(app), Some(Slot::Editor(_))) && app.editor_term == Some(id),
        None => has_focus(app),
    }
}

/// Ends full screen for good once something else took the
/// keys (a dialog only suspends it). Called before keys are routed and before each frame.
pub fn sync_full(app: &mut App) {
    if app.terminal.full && !full_keeps_focus(app) {
        app.terminal.end_full();
    }
}

/// The grid changes shape and the tab bar comes or goes: nothing of the old view applies.
fn reset_view(p: &mut TerminalPanel) {
    p.end_drag();
    p.captured = false;
    p.sel_on = None;
    p.resizing = false;
    p.tab_drag = None;
}

/// ctrl+up (`terminal.scroll_to_prev_command`, VS Code's "Scroll to Previous Command").
fn scroll_to_prev_command(app: &mut App, _: CmdArgs) -> CmdResult {
    scroll_to_command(app, true);
    Ok(())
}

/// ctrl+down (`terminal.scroll_to_next_command`, VS Code's "Scroll to Next Command").
fn scroll_to_next_command(app: &mut App, _: CmdArgs) -> CmdResult {
    scroll_to_command(app, false);
    Ok(())
}

/// The commands that only act on command marks: their keys belong to the program in a terminal
/// whose shell marks none.
fn needs_marks(cmd: &str) -> bool {
    matches!(
        cmd,
        "terminal.scroll_to_prev_command" | "terminal.scroll_to_next_command"
    )
}

/// Moves the view of the terminal with the keys (else the panel's active tab) to the command
/// before or after the one in view; a terminal whose shell marks no commands stays as it is
/// (its keys go to the program, see [`handle_key`]).
fn scroll_to_command(app: &mut App, up: bool) {
    let slot = focus_slot(app).unwrap_or(Slot::Panel(app.terminal.active));
    if let Some(tab) = app.terminal.tab_mut(slot)
        && tab.marks
    {
        tab.scroll_to_command(up);
    }
    app.dirty = true;
}

/// f11 (`terminal.full_screen`, AC-F1..F4): the active terminal tab, whatever runs in it,
/// takes the window with one status row; again, the layout from before comes back (the panel
/// hidden or shown, the editor or explorer with the keys). No terminal tab: one notice.
fn toggle_full(app: &mut App, _: CmdArgs) -> CmdResult {
    sync_full(app);
    if app.terminal.full {
        leave_full(app);
        return Ok(());
    }
    // An editor-strip terminal with the keys takes the window itself; the panel stays as it is.
    if let Some(Slot::Editor(k)) = focus_slot(app) {
        let p = &mut app.terminal;
        p.full = true;
        p.full_from = Some((p.visible, Focus::Editor));
        p.full_editor = Some(p.editor[k].id);
        reset_view(p);
        app.dirty = true;
        return Ok(());
    }
    if app.terminal.tabs.is_empty() {
        let text = app.t("terminal.no_full_screen").to_string();
        // Repeated presses must not stack copies.
        if !app.notices.iter().any(|n| n.text == text) {
            app.info(text);
        }
        return Ok(());
    }
    let from = (app.terminal.visible, app.focus);
    reveal(app);
    let p = &mut app.terminal;
    p.full = true;
    p.full_from = Some(from);
    reset_view(p);
    app.dirty = true;
    Ok(())
}

/// f11 in full screen: the IDE layout of before full screen.
fn leave_full(app: &mut App) {
    let from = app.terminal.full_from;
    let p = &mut app.terminal;
    p.end_full();
    reset_view(p);
    app.dirty = true;
    match from {
        Some((false, _)) => hide(app),
        Some((true, Focus::Editor)) => super::search::focus_editor(app),
        Some((true, Focus::Explorer)) if app.explorer.visible => app.focus = Focus::Explorer,
        _ => {}
    }
}

/// Full screen goes on with panel tab `i` (a click on the full-screen tab bar, AC-TM3); from an
/// editor-strip terminal's full screen the panel is shown with the keys. f11 still gives back
/// the layout of before full screen.
fn full_to_panel(app: &mut App, i: usize) {
    let from = app.terminal.full_from;
    reveal(app);
    let p = &mut app.terminal;
    p.active = i.min(p.tabs.len().saturating_sub(1));
    p.full = true;
    p.full_from = from;
    reset_view(p);
    app.dirty = true;
}

/// Full screen goes on with editor-strip terminal `k` (a click on the full-screen tab bar,
/// AC-TM3), which gets the keys; f11 still gives back the layout of before full screen.
fn full_to_editor(app: &mut App, k: usize) {
    let from = app.terminal.full_from;
    show_editor_tab(app, k);
    let Some(id) = app.terminal.editor.get(k).map(TermTab::id) else {
        return;
    };
    let p = &mut app.terminal;
    p.full = true;
    p.full_from = from;
    p.full_editor = Some(id);
    reset_view(p);
    app.dirty = true;
}

/// The terminal has the keys: focused, shown, no dialog or palette over it.
pub fn has_keys(app: &App) -> bool {
    app.focus == Focus::Terminal
        && app.terminal.visible
        && app.dialog.is_none()
        && app.palette.is_none()
}

/// The terminal is where keys go, also while the palette is open over it (status badge).
pub fn has_focus(app: &App) -> bool {
    let focus = app.palette.as_ref().map_or(app.focus, |p| p.prev_focus);
    focus == Focus::Terminal && app.terminal.visible && !app.terminal.tabs.is_empty()
}

/// The cursor shape the focused terminal's program asked for; `None` when the terminal does not
/// have the keys (the editor's own shapes apply then).
pub fn cursor_style(app: &App) -> Option<SetCursorStyle> {
    let tab = app.terminal.tab(key_slot(app)?)?;
    Some(match tab.grid.cursor.shape {
        CursorShape::Block | CursorShape::HollowBlock => SetCursorStyle::SteadyBlock,
        CursorShape::Underline => SetCursorStyle::SteadyUnderScore,
        CursorShape::Beam => SetCursorStyle::SteadyBar,
    })
}

// ---- keys, paste ------------------------------------------------------------------------------

/// Keys while the terminal has the focus (D8): the `[terminal]` table runs its commands; every
/// other key goes to the program, and so do the keys of the commands that need command marks in
/// a terminal whose shell marks none (D-UX4-28). Built in: shift+pageup/pagedown scroll back (main screen),
/// ctrl+shift+c copies the selection, ctrl+shift+v pastes; on an exited terminal Enter restarts it and the close-file keys close
/// it. Returns false when the terminal does not have the focus.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if app.dialog.is_some() {
        return false;
    }
    if app.focus == Focus::Terminal {
        let shown = app.terminal.visible && !app.terminal.tabs.is_empty();
        if shown {
            sync_full(app);
        }
        // Keys never go to a terminal that is not shown.
        if !shown || covered(app) {
            super::search::focus_editor(app);
            // The editor area may show an editor-strip terminal: it takes the key then.
            if shown_editor(app).is_none() {
                return false;
            }
        }
    }
    // An editor-strip terminal shown in the editor area has the keys while the editor does.
    let slot = match app.focus {
        Focus::Terminal => Slot::Panel(app.terminal.active),
        Focus::Editor => match shown_editor(app) {
            Some(k) => Slot::Editor(k),
            None => return false,
        },
        _ => return false,
    };
    sync_full(app);
    let chord = chord_from_key(key, app.keyboard_enhanced);
    if let Some(cmd) = chord
        .as_ref()
        .and_then(|c| app.keymap.command_for_in(Context::Terminal, c))
        .filter(|cmd| !needs_marks(cmd) || app.terminal.tab(slot).is_some_and(|t| t.marks))
    {
        let cmd = cmd.to_owned();
        app.run_command(&cmd, CmdArgs::None);
        return true;
    }
    // D214: a legacy terminal sends ctrl+` as NUL; here too it means ctrl+` (a [terminal]
    // ctrl+space binding was looked up first), unless the user wants NUL for the program.
    if nul_toggles_in_terminal(app)
        && is_nul(key)
        && let Some(cmd) = app.keymap.command_for_in(Context::Terminal, &tick_chord())
    {
        let cmd = cmd.to_owned();
        app.run_command(&cmd, CmdArgs::None);
        return true;
    }
    if chord.as_ref() == Some(&copy_chord()) {
        copy_chord_selection(app, slot);
        return true;
    }
    // A key ends a drag whose release was not seen: the program's answer must show.
    app.terminal.end_drag();
    // Typing drops the terminal's selection, as in other terminals.
    if let Some(tab) = app.terminal.tab_mut(slot) {
        tab.clear_selection();
        tab.refresh();
    }
    let Some(tab) = app.terminal.tab(slot) else {
        return true;
    };
    if !tab.running() {
        let closes = chord
            .as_ref()
            .is_some_and(|c| app.keymap.keys_for("file.close").contains(c));
        if key.code == K::Enter && key.modifiers.is_empty() {
            restart(app, slot);
        } else if closes {
            close_active(app, slot);
        }
        return true;
    }
    let modes = tab.grid.modes;
    let shift_only = key.modifiers == KeyModifiers::SHIFT;
    if shift_only && matches!(key.code, K::PageUp | K::PageDown) && !modes.alt_screen {
        let page = tab.grid.rows.saturating_sub(1).max(1);
        let lines = page as isize;
        let up = key.code == K::PageUp;
        if let Some(tab) = app.terminal.tab_mut(slot) {
            tab.scroll_by(if up { lines } else { -lines });
        }
        return true;
    }
    if chord.as_ref() == Some(&paste_chord()) {
        let text = app.clipboard.get();
        if let Some(text) = text {
            paste(app, &text);
        }
        return true;
    }
    if let Some(k) = term_key(key) {
        let bytes = encode_key(k, modes);
        if let Some(tab) = app.terminal.tab_mut(slot) {
            tab.scroll_to_bottom();
        }
        send_to(app, slot, &bytes);
    }
    true
}

/// Copies the selection of the terminal in `slot` for ctrl+shift+c; the key never reaches the
/// program.
fn copy_chord_selection(app: &mut App, slot: Slot) {
    let text = app.terminal.tab(slot).and_then(TermTab::selection_text);
    let Some(text) = text else {
        nothing_to_copy(app);
        return;
    };
    copy_text(app, &text);
}

pub(crate) fn copy_chord() -> KeyChord {
    "ctrl+shift+c".parse().expect("valid chord")
}

pub(crate) fn paste_chord() -> KeyChord {
    "ctrl+shift+v".parse().expect("valid chord")
}

pub(crate) fn tick_chord() -> KeyChord {
    "ctrl+`".parse().expect("valid chord")
}

/// NUL as crossterm reports it (ctrl+space; `Null` on some platforms).
pub(crate) fn is_nul(key: &KeyEvent) -> bool {
    key.code == K::Null || (key.code == K::Char(' ') && key.modifiers == KeyModifiers::CONTROL)
}

/// Inside a focused terminal NUL stands for ctrl+` too: only without the kitty protocol (there
/// ctrl+` arrives as itself) and unless `terminal_pass_nul` gives NUL to the program (D214).
/// A panel that covers the whole editor leaves no editor to click, so there NUL always hides
/// the panel: it is the only way out from the keyboard.
pub fn nul_toggles_in_terminal(app: &App) -> bool {
    !app.keyboard_enhanced && (!app.settings.terminal_pass_nul || editor_covered(app))
}

/// A focused terminal's toggle key can hide the panel: always with the kitty protocol, and in a
/// legacy terminal while NUL is not passed to the program (the panel hint follows this).
pub fn hide_key_works(app: &App) -> bool {
    app.keyboard_enhanced || nul_toggles_in_terminal(app)
}

/// A legacy terminal sends ctrl+` as NUL, which crossterm reports as ctrl+space: outside a
/// focused terminal (and the palette) it runs what ctrl+` is bound to, unless the keymap binds
/// ctrl+space there itself (D185). With the kitty protocol ctrl+` arrives as itself. A focused
/// terminal handles NUL itself ([`handle_key`], D214).
pub fn legacy_toggle(app: &mut App, key: &KeyEvent) -> bool {
    if app.keyboard_enhanced
        || app.dialog.is_some()
        || matches!(app.focus, Focus::Terminal | Focus::Palette)
    {
        return false;
    }
    if !is_nul(key) {
        return false;
    }
    let ctx = app.focus.context();
    let space: KeyChord = "ctrl+space".parse().expect("valid chord");
    if app.keymap.command_for_in(ctx, &space).is_some() {
        return false;
    }
    let Some(cmd) = app.keymap.command_for_in(ctx, &tick_chord()) else {
        return false;
    };
    let cmd = cmd.to_owned();
    app.run_command(&cmd, CmdArgs::None);
    true
}

/// Pasted text for the focused terminal, bracketed when the program enabled it.
pub fn paste(app: &mut App, text: &str) {
    let Some(slot) = key_slot(app) else {
        return;
    };
    app.terminal.end_drag();
    let Some(tab) = app.terminal.tab_mut(slot) else {
        return;
    };
    tab.refresh();
    if !tab.running() {
        return;
    }
    let remote = tab.is_remote();
    tab.scroll_to_bottom();
    let bytes = encode_paste(text, tab.grid.modes);
    if remote && bytes.len() > REMOTE_PASTE_MAX {
        // One paste stays capped; what is sent waits on the link's input credit, so a program
        // that is not reading holds it back instead of being ended.
        let kib = REMOTE_PASTE_MAX / 1024;
        app.warn(app.tf("remote_term.paste_too_big", &[("kib", &kib)]));
        return;
    }
    // A paste is typing: it drops the terminal's selection.
    if let Some(tab) = app.terminal.tab_mut(slot) {
        tab.clear_selection();
        tab.refresh();
    }
    send_to(app, slot, &bytes);
}

/// Where [`type_line`] types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTarget {
    /// The active terminal when its shell is in the foreground; a new one when there is none,
    /// its shell has exited or a program it started holds the terminal (D269).
    Active,
    /// Always a new terminal tab.
    NewTab,
}

/// Types `line` and Enter into a terminal, shown with the keys on it (`/run`, T20).
/// The bytes go to the terminal's own shell as if typed: vr-ide adds no shell of its own, so
/// the shell reads, expands and reports errors as usual. A new shell reads the line once it
/// starts (the PTY holds it). Err: no terminal could be started (also an error notice).
pub fn type_line(app: &mut App, line: &str, target: LineTarget) -> Result<(), String> {
    let active = app
        .terminal
        .active_tab()
        .filter(|t| t.term.is_some() && t.running());
    // Only the shell itself reads a command line: a program it started (an editor, a pager,
    // a `sudo` prompt) would take the line as its own input (D269).
    let busy = target == LineTarget::Active && active.is_some_and(|t| !t.shell_in_foreground());
    let reuse = target == LineTarget::Active && active.is_some() && !busy;
    if !reuse && !add_placed_tab(app) {
        return Err(app.t("terminal.none_started").into());
    }
    if busy {
        app.info(app.t("terminal.busy_new_tab"));
    }
    reveal(app);
    if let Some(tab) = app.terminal.active_mut() {
        tab.scroll_to_bottom();
    }
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\r');
    send(app, &bytes);
    Ok(())
}

/// Writes to the active panel terminal.
fn send(app: &mut App, bytes: &[u8]) {
    send_to(app, Slot::Panel(app.terminal.active), bytes);
}

/// Writes to the terminal in `slot`; a program that stopped reading its input gets one warning.
fn send_to(app: &mut App, slot: Slot, bytes: &[u8]) {
    let Some(tab) = app.terminal.tab(slot) else {
        return;
    };
    match tab.write(bytes) {
        Ok(()) | Err(TermError::Closed) => {}
        Err(e) => {
            let text = app.tf("terminal.error", &[("error", &e)]);
            if !app.notices.iter().any(|n| n.text == text) {
                app.warn(text);
            }
        }
    }
}

/// crossterm → vr-term key; `None` for keys a terminal program has no bytes for.
pub(crate) fn term_key(key: &KeyEvent) -> Option<vr_term::KeyEvent> {
    let m = key.modifiers;
    let mods = Modifiers {
        shift: m.contains(KeyModifiers::SHIFT),
        alt: m.contains(KeyModifiers::ALT),
        ctrl: m.contains(KeyModifiers::CONTROL),
    };
    let code = match key.code {
        K::Char(c) => T::Char(c),
        K::Null => return Some(vr_term::KeyEvent::new(T::Char(' '), Modifiers::CTRL)),
        K::Enter => T::Enter,
        K::Tab => T::Tab,
        K::BackTab => T::BackTab,
        K::Backspace => T::Backspace,
        K::Esc => T::Esc,
        K::Left => T::Left,
        K::Right => T::Right,
        K::Up => T::Up,
        K::Down => T::Down,
        K::Home => T::Home,
        K::End => T::End,
        K::PageUp => T::PageUp,
        K::PageDown => T::PageDown,
        K::Insert => T::Insert,
        K::Delete => T::Delete,
        K::F(n) if (1..=12).contains(&n) => T::F(n),
        _ => return None,
    };
    Some(vr_term::KeyEvent::new(code, mods))
}

// ---- mouse ----------------------------------------------------------------------------------

/// Mouse on the panel: a click on a tab activates it and dragging it moves it along the bar, a
/// drag of the rest of the tab bar (at the bottom) resizes the panel; in the grid the mouse goes
/// to the program when it asked for it (shift bypasses that, as in xterm), otherwise a drag
/// selects and its release copies (a double click a word, a triple click a line), the wheel
/// scrolls back (on the alternate screen it sends arrow keys, as terminals do). Returns false
/// for events outside the panel.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    let area = app.layout.terminal;
    if app.terminal.resizing {
        match ev.kind {
            MK::Drag(MB::Left) => resize_to(app, ev.column, ev.row),
            MK::Up(MB::Left) => app.terminal.resizing = false,
            _ => {}
        }
        return true;
    }
    // A tab drag follows the mouse wherever it goes until the release, like the resize above.
    if app.terminal.tab_drag.is_some() {
        match ev.kind {
            MK::Drag(MB::Left) => {
                drag_tab_to(app, ev.column);
                return true;
            }
            MK::Up(MB::Left) => {
                app.terminal.tab_drag = None;
                return true;
            }
            // The release was let go where vr-ide could not see it.
            MK::Down(_) => {
                app.terminal.tab_drag = None;
            }
            _ => {}
        }
    }
    // The tab bar is the first row: the panel's, and in full screen the one of every terminal
    // tab (AC-TM3); the grid is under it.
    let full = full_screen(app);
    // The grid under the mouse: the full-screen terminal, else the panel's active tab.
    let slot = view_slot(app);
    let grid_area = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    // A press the program got owns the mouse until its release, wherever that happens: drags
    // and the release reach the program clamped to its grid, as in any terminal emulator. A
    // new press ends it (the release was let go where vr-ide could not see it). The grid that
    // got the press: the editor-area one ([`editor_mouse`]), else the one in view.
    if matches!(ev.kind, MK::Down(_)) {
        app.terminal.captured = false;
    }
    let (held, held_area) = match app.terminal.sel_on {
        None => (slot, grid_area),
        Some(_) => match editor_grab(app) {
            Some(grab) => grab,
            None => {
                // The editor-area terminal that got the press is hidden: its drag ends.
                app.terminal.captured = false;
                app.terminal.end_drag();
                (slot, grid_area)
            }
        },
    };
    // Drags and releases land on the cells of that grid, right of its command gutter.
    let held_area = cells_area(app.terminal.tab(held), held_area);
    if app.terminal.captured && matches!(ev.kind, MK::Drag(_) | MK::Up(_)) {
        let (row, col) = clamp_cell(held_area, ev.column, ev.row);
        if matches!(ev.kind, MK::Up(_)) {
            app.terminal.captured = false;
        }
        forward_mouse(app, held, ev, col as u16, row as u16);
        return true;
    }
    // Anything but the left button's drag or release during a drag (a motion without a button,
    // a press, the wheel): its release was let go where vr-ide could not see it.
    if app.terminal.selecting && !matches!(ev.kind, MK::Drag(MB::Left) | MK::Up(MB::Left)) {
        app.terminal.end_drag();
    }
    if app.terminal.selecting && matches!(ev.kind, MK::Drag(MB::Left) | MK::Up(MB::Left)) {
        let (row, col) = clamp_cell(held_area, ev.column, ev.row);
        if matches!(ev.kind, MK::Up(_)) {
            let tab = app.terminal.tab_mut(held);
            let text = tab.and_then(|tab| tab.select_end(row, col));
            copy_drag(app, text, (row, col));
            app.terminal.end_drag();
        } else if let Some(tab) = app.terminal.tab_mut(held) {
            tab.select_to(row, col);
        }
        return true;
    }
    let inside = |r: Rect| {
        ev.column >= r.x && ev.column < r.x + r.width && ev.row >= r.y && ev.row < r.y + r.height
    };
    // The separator of a panel on the right, or the divider of one at the bottom, is its drag handle.
    if app.terminal.visible && (inside(app.layout.terminal_sep) || inside(app.layout.terminal_top))
    {
        if ev.kind == MK::Down(MB::Left) {
            app.terminal.resizing = true;
        }
        return true;
    }
    // An editor-strip terminal in full screen is drawn with the panel hidden.
    if !(app.terminal.visible || full) || !inside(area) {
        return false;
    }
    // A press here: its drag belongs to this grid, not to the editor-area one.
    if matches!(ev.kind, MK::Down(_)) && app.terminal.sel_on.is_some() {
        app.terminal.end_drag();
        app.terminal.sel_on = None;
    }
    if ev.row == area.y {
        match ev.kind {
            MK::Down(MB::Left) => match bar_hit(app, ev.column - area.x) {
                // An editor-strip terminal's full screen goes on with the new panel shell.
                Some(BarHit::New) if full_is_editor(app) => {
                    if add_tab(app) {
                        let i = app.terminal.active;
                        full_to_panel(app, i);
                    }
                }
                Some(BarHit::New) => new_terminal(app),
                Some(BarHit::Close(Slot::Panel(i))) => close_tab_asking(app, i),
                Some(BarHit::Close(Slot::Editor(k))) => close_editor_asking(app, k),
                Some(BarHit::Tab(Slot::Editor(k))) => full_to_editor(app, k),
                Some(BarHit::Tab(Slot::Panel(i))) => {
                    if full_is_editor(app) {
                        full_to_panel(app, i);
                    }
                    app.terminal.active = i;
                    app.terminal.captured = false;
                    app.terminal.tab_drag = Some(i);
                    app.focus = Focus::Terminal;
                }
                // At the bottom the tab bar is the top edge; on the right the separator is. Full
                // screen has no panel edge to drag.
                None if !full && app.layout.terminal_sep.width == 0 => {
                    app.terminal.resizing = true;
                }
                None => {}
            },
            // The tab's menu: Rename and Close (AC-TM6).
            MK::Down(MB::Right) => {
                if let Some(BarHit::Tab(slot) | BarHit::Close(slot)) =
                    bar_hit(app, ev.column - area.x)
                    && let Some(id) = app.terminal.tab(slot).map(TermTab::id)
                {
                    super::explorer_menu::open_terminal(app, id, ev.column, ev.row);
                }
            }
            _ => {}
        }
        return true;
    }
    grid_mouse(app, ev, slot, grid_area, None);
    true
}

/// The mouse in the grid of the terminal in `slot` drawn at `grid_area` (the event is inside
/// it): links, the focus, the program's mouse, selection, the wheel. A program that asked for
/// the mouse gets plain presses, drags and the wheel; with shift held a press selects there too.
/// Otherwise a left press starts a selection: one press by cells, a second on the same cell a
/// word, a third a line; drags and the release ([`handle_mouse`]) move its end. `owner`: the
/// [`TerminalPanel::sel_on`] of this grid (the editor-area terminal's id, else `None`).
fn grid_mouse(app: &mut App, ev: &MouseEvent, slot: Slot, grid_area: Rect, owner: Option<TermId>) {
    // The command gutter left of the cells: the pointer over a mark shows its hover; any other
    // event there acts on the first column of cells.
    let grid_area = cells_area(app.terminal.tab(slot), grid_area);
    if ev.column < grid_area.x && ev.kind == MK::Moved {
        let row = usize::from(ev.row - grid_area.y);
        if let Some(tab) = app.terminal.tab_mut(slot)
            && tab.commands.iter().any(|m| m.row == row)
        {
            tab.mark_hover = Some(row);
        }
        return;
    }
    let ev = &MouseEvent {
        column: ev.column.max(grid_area.x),
        ..*ev
    };
    if matches!(ev.kind, MK::Down(_)) {
        app.terminal.end_drag();
        app.terminal.sel_on = owner;
    }
    // An editor-strip terminal's links open URLs only, never a path (SEC-S2-24).
    let pane = match slot {
        Slot::Panel(_) => crate::links::Pane::Terminal,
        Slot::Editor(_) => crate::links::Pane::Ssh,
    };
    if crate::links::mouse(app, pane, ev, grid_area) {
        return;
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.focus = match slot {
            Slot::Panel(_) => Focus::Terminal,
            Slot::Editor(_) => Focus::Editor,
        };
    }
    let now = app.now();
    let Some(tab) = app.terminal.tab_mut(slot) else {
        return;
    };
    tab.refresh();
    let modes = tab.grid.modes;
    let (col, row) = (ev.column - grid_area.x, ev.row - grid_area.y);
    let reporting = modes.mouse_reporting && tab.scroll == 0 && tab.running();
    if reporting && !ev.modifiers.contains(KeyModifiers::SHIFT) {
        if matches!(ev.kind, MK::Down(_)) {
            app.terminal.captured = true;
        }
        forward_mouse(app, slot, ev, col, row);
        return;
    }
    match ev.kind {
        MK::Down(MB::Left) => {
            let (row, col) = (usize::from(row), usize::from(col));
            let id = tab.id();
            let kind = match app.terminal.click_count(id, (row, col), now) {
                2 => SelectionKind::Word,
                3 => SelectionKind::Line,
                _ => SelectionKind::Simple,
            };
            if let Some(tab) = app.terminal.tab_mut(slot) {
                tab.select_start(kind, row, col);
            }
            app.terminal.selecting = true;
        }
        MK::ScrollUp | MK::ScrollDown => {
            let up = ev.kind == MK::ScrollUp;
            if modes.alt_screen {
                if tab.running() {
                    let k = vr_term::KeyEvent::plain(if up { T::Up } else { T::Down });
                    let bytes = encode_key(k, modes).repeat(WHEEL_LINES);
                    send_to(app, slot, &bytes);
                }
            } else {
                let lines = WHEEL_LINES as isize;
                tab.scroll_by(if up { lines } else { -lines });
            }
        }
        _ => {}
    }
}

/// Sends a mouse event at grid cell (`col`, `row`) to the program of the terminal in `slot`,
/// encoded for the mouse mode it asked for.
fn forward_mouse(app: &mut App, slot: Slot, ev: &MouseEvent, col: u16, row: u16) {
    let (Some(kind), Some(tab)) = (mouse_kind(ev.kind), app.terminal.tab(slot)) else {
        return;
    };
    let m = vr_term::MouseEvent {
        kind,
        col,
        row,
        mods: Modifiers {
            shift: false,
            alt: ev.modifiers.contains(KeyModifiers::ALT),
            ctrl: ev.modifiers.contains(KeyModifiers::CONTROL),
        },
    };
    let bytes = encode_mouse(m, tab.grid.modes);
    send_to(app, slot, &bytes);
}

pub(crate) fn mouse_kind(kind: MK) -> Option<MouseKind> {
    let b = |b: MB| match b {
        MB::Left => MouseButton::Left,
        MB::Middle => MouseButton::Middle,
        MB::Right => MouseButton::Right,
    };
    Some(match kind {
        MK::Down(x) => MouseKind::Press(b(x)),
        MK::Up(x) => MouseKind::Release(b(x)),
        MK::Drag(x) => MouseKind::Drag(b(x)),
        MK::Moved => MouseKind::Move,
        MK::ScrollUp => MouseKind::ScrollUp,
        MK::ScrollDown => MouseKind::ScrollDown,
        _ => return None,
    })
}

pub(crate) fn clamp_cell(grid: Rect, column: u16, row: u16) -> (usize, usize) {
    let r = row.clamp(grid.y, (grid.y + grid.height).max(grid.y + 1) - 1) - grid.y;
    let c = column.clamp(grid.x, (grid.x + grid.width).max(grid.x + 1) - 1) - grid.x;
    (usize::from(r), usize::from(c))
}

/// What a click on the tab bar hits: a panel tab or, in full screen, an editor-strip terminal's
/// tab, by its [`Slot`] (never by its place in the bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarHit {
    /// The '+' after the tabs: a new terminal.
    New,
    /// The 'x' of the terminal's tab.
    Close(Slot),
    /// The rest of the terminal's tab.
    Tab(Slot),
}

/// What column `x` of the tab bar holds, as the bar is drawn at the panel's (or full
/// screen's) width.
fn bar_hit(app: &App, x: u16) -> Option<BarHit> {
    let bar = crate::ui::terminal_view::tab_bar(app, app.layout.terminal.width);
    if bar
        .plus
        .is_some_and(|p| x >= p && x < p + crate::ui::terminal_view::PLUS_WIDTH)
    {
        return Some(BarHit::New);
    }
    bar.tabs
        .iter()
        .find(|t| x >= t.x && x < t.x + t.width)
        .map(|t| match t.close {
            Some(c) if x == t.x + c => BarHit::Close(t.slot),
            _ => BarHit::Tab(t.slot),
        })
}

/// A dragged tab moves to the tab under screen column `column` and stays active; the terminal
/// keeps its pty and title. It moves only once the mouse would lie on it at its new place, so a
/// wide label dragged over a narrow one does not swap back on the next cell. Past the last drawn
/// tab (the `+N` marker, the '+', the empty bar) it moves after that tab, or one place further
/// when it already is that tab, which carries it past tabs hidden behind `+N`. Mirrored on the
/// left: on the first drawn tab's leading cells (its space and `>`) or left of the panel, it
/// moves one place toward the front, past tabs hidden before it (only a bar that draws the
/// active tab alone has hidden tabs before its first drawn one).
fn drag_tab_to(app: &mut App, column: u16) {
    let Some(cur) = app.terminal.tab_drag else {
        return;
    };
    let n = app.terminal.tabs.len();
    if cur >= n {
        app.terminal.tab_drag = None;
        return;
    }
    let area = app.layout.terminal;
    let mut bar = crate::ui::terminal_view::tab_bar(app, area.width);
    // Panel tabs move among panel tabs only; editor-strip tabs after them (full screen) stay.
    bar.tabs.retain(|t| matches!(t.slot, Slot::Panel(_)));
    let (Some(me), Some(last)) = (bar.tabs.iter().find(|t| t.index == cur), bar.tabs.last()) else {
        return;
    };
    // Left of the panel (the separator, the editor) counts as its first column.
    let x = column.saturating_sub(area.x);
    let to = if x >= last.x + last.width {
        if last.index == cur {
            (cur + 1 < n).then_some(cur + 1)
        } else {
            Some(last.index)
        }
    } else if x < me.x + 2 && bar.tabs.first().is_some_and(|t| t.index == cur) {
        cur.checked_sub(1)
    } else {
        bar.tabs
            .iter()
            .find(|t| x >= t.x && x < t.x + t.width)
            .and_then(|t| match t.index.cmp(&cur) {
                std::cmp::Ordering::Greater => (x + me.width >= t.x + t.width).then_some(t.index),
                std::cmp::Ordering::Less => (x < t.x + me.width).then_some(t.index),
                std::cmp::Ordering::Equal => None,
            })
    };
    let Some(to) = to else {
        return;
    };
    let p = &mut app.terminal;
    let tab = p.tabs.remove(cur);
    p.tabs.insert(to, tab);
    p.active = to;
    p.tab_drag = Some(to);
    app.dirty = true;
}

// ---- tab rename (AC-TM6) ---------------------------------------------------------------------

/// The label terminal `id`'s tab shows now: a panel tab's numbered label, an editor-strip tab's
/// title.
fn shown_label(app: &App, id: TermId) -> Option<String> {
    match app.terminal.slot_of(id)? {
        Slot::Panel(i) => Some(app.terminal.label(i)),
        Slot::Editor(k) => Some(app.terminal.editor[k].title()),
    }
}

/// Opens the in-place rename field on terminal `id`'s tab, holding the label it shows.
pub fn start_rename(app: &mut App, id: TermId) {
    let Some(label) = shown_label(app, id) else {
        return;
    };
    app.terminal.renaming = Some((id, LineInput::new(&label)));
    app.dirty = true;
}

/// Closes the rename field; `save` gives the tab the typed name. An empty name gives back the
/// folder title; the label left as it was changes nothing.
fn finish_rename(app: &mut App, save: bool) {
    let Some((id, input)) = app.terminal.renaming.take() else {
        return;
    };
    app.dirty = true;
    let shown = shown_label(app, id);
    let Some(slot) = app.terminal.slot_of(id) else {
        return;
    };
    let text = input.text().trim();
    if !save || shown.as_deref() == Some(text) {
        return;
    }
    if let Some(tab) = app.terminal.tab_mut(slot) {
        tab.rename((!text.is_empty()).then_some(text));
    }
}

/// Keys while a tab's rename field is open (before any other owner of the keys): Enter saves,
/// Esc cancels, the editing keys edit. Any other key closes the field unsaved and goes on as
/// usual (false), as with the right-click menu.
pub fn rename_key(app: &mut App, key: &KeyEvent) -> bool {
    // A tab that went away while its field was open took the field with it.
    if let Some((id, _)) = &app.terminal.renaming
        && app.terminal.slot_of(*id).is_none()
    {
        app.terminal.renaming = None;
    }
    let Some((_, input)) = &mut app.terminal.renaming else {
        return false;
    };
    let plain = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    let used = match key.code {
        K::Enter if plain => {
            // A held Enter never saves.
            if key.kind != crossterm::event::KeyEventKind::Repeat {
                finish_rename(app, true);
            }
            true
        }
        K::Esc if plain => {
            finish_rename(app, false);
            true
        }
        _ => input.handle_key(key),
    };
    if !used {
        app.terminal.renaming = None;
    }
    app.dirty = true;
    used
}

/// A paste while the rename field is open goes into it (line breaks become spaces).
pub fn rename_paste(app: &mut App, text: &str) -> bool {
    let Some((_, input)) = &mut app.terminal.renaming else {
        return false;
    };
    input.insert_str(text);
    app.dirty = true;
    true
}

/// A mouse press anywhere while the rename field is open saves the typed name first; the press
/// then does what it does.
pub fn rename_press(app: &mut App, ev: &MouseEvent) {
    if matches!(ev.kind, MK::Down(_)) && app.terminal.renaming.is_some() {
        finish_rename(app, true);
    }
}

/// The column at `offset` of the panel's tab bar holds no tab, label or button: a grab of the
/// panel's edge.
pub(crate) fn bar_empty_at(app: &App, offset: u16) -> bool {
    bar_hit(app, offset).is_none()
}

/// The tab menu's Close (AC-TM6): as the tab's 'x', asking first while a program runs.
pub fn close_asking(app: &mut App, id: TermId) {
    if let Some(slot) = app.terminal.slot_of(id) {
        ask_close(app, slot);
    }
}

/// Dragging the edge: at the bottom the panel reaches from the mouse row to its bottom; on the
/// right from the column after the mouse to the editor column's right edge, within the
/// minimums of panel and editor so the share always matches what is drawn.
fn resize_to(app: &mut App, column: u16, row: u16) {
    let area = app.layout.terminal;
    if app.layout.terminal_sep.width > 0 {
        let editor_column = app.layout.tabs.width;
        if editor_column == 0 {
            return;
        }
        let right_edge = area.x + area.width;
        let want = right_edge.saturating_sub(column + 1);
        let cols = want
            .min(crate::ui::layout::right_cols(editor_column, HEIGHT_MAX))
            .max(crate::ui::layout::right_cols(editor_column, HEIGHT_MIN));
        app.terminal.width_percent = share(cols, editor_column).clamp(HEIGHT_MIN, HEIGHT_MAX);
        app.terminal.width_cols = Some(cols);
        return;
    }
    let screen = app.layout.status.y + app.layout.status.height;
    if screen == 0 || area.height == 0 {
        return;
    }
    let bottom = area.y + area.height;
    let rows = bottom.saturating_sub(row).max(1);
    let percent = (u32::from(rows) * 100 + u32::from(screen) / 2) / u32::from(screen);
    app.terminal.height_percent = (percent as u16).clamp(HEIGHT_MIN, HEIGHT_MAX);
}

/// Copies the text a drag selected at its release on `cell`: to the clipboard and to the primary
/// selection (a middle click pastes it). A click selects nothing and leaves what the user copied
/// elsewhere on the clipboard (AC-P3); a drag to another cell without a text says so.
fn copy_drag(app: &mut App, text: Option<String>, cell: (usize, usize)) {
    let Some(text) = text else {
        if app.terminal.last_click.is_some_and(|c| c.cell != cell) {
            nothing_to_copy(app);
        }
        return;
    };
    if copy_text(app, &text) {
        copy_primary(app, &text);
    }
}

/// Puts `text` on the clipboard, or says why it could not (false).
fn copy_text(app: &mut App, text: &str) -> bool {
    let done = app.clipboard.set(text);
    copy_done(app, done)
}

/// Puts `text` in the primary selection, or says why it could not.
fn copy_primary(app: &mut App, text: &str) {
    let done = app.clipboard.set_primary(text);
    copy_done(app, done);
}

fn copy_done(app: &mut App, done: Result<(), String>) -> bool {
    let Err(e) = done else { return true };
    let error = crate::clipboard::error_text(app.lang(), &e);
    let text = app.tf("terminal.copy_failed", &[("error", &error)]);
    notify_once(app, NoticeLevel::Error, text);
    false
}

/// Shows the notice `text` unless it still stands: a program can copy in a loop, and an error
/// stays until it is dismissed.
fn notify_once(app: &mut App, level: NoticeLevel, text: String) {
    if !app.notices.iter().any(|n| n.text == text) {
        app.notify(level, text);
    }
}

fn nothing_to_copy(app: &mut App) {
    let text = app.t("terminal.nothing_to_copy").to_string();
    notify_once(app, NoticeLevel::Info, text);
}

/// Puts what programs copied with OSC 52 on the clipboard and the primary selection, the newest
/// text of each and at most once in [`COPY_PAUSE`]: until then it waits, and the loop comes back
/// for it. A text older than a copy of the user's is dropped.
fn copy_program_text(app: &mut App, copies: Copies) {
    if copies.too_long {
        let text = app.t("terminal.copy_too_long").to_string();
        notify_once(app, NoticeLevel::Error, text);
    }
    let now = app.now();
    let p = &mut app.terminal.program_copies;
    p.waiting.merge(copies);
    if p.waiting.clipboard.is_none() && p.waiting.primary.is_none() {
        return;
    }
    if (p.last).is_some_and(|t| now.saturating_duration_since(t) < COPY_PAUSE) {
        app.terminal.wake.store(true, Ordering::Release);
        return;
    }
    let waiting = std::mem::take(&mut p.waiting);
    let user = app.clipboard.set_at().filter(|t| Some(*t) != p.set_at);
    let newer = |c: &Copied| user.is_none_or(|t| c.at > t);
    let (clipboard, primary) = (
        waiting.clipboard.filter(newer),
        waiting.primary.filter(newer),
    );
    let mut done = true;
    if let Some(c) = clipboard {
        done = copy_text(app, &c.text);
        app.terminal.program_copies.set_at = app.clipboard.set_at();
    }
    if let Some(c) = primary.filter(|_| done) {
        copy_primary(app, &c.text);
    }
    app.terminal.program_copies.last = Some(app.now());
}

// ---- quit -----------------------------------------------------------------------------------

/// Quit while terminals run, asks first: Quit anyway / Cancel, Cancel
/// selected (AC-14d). True when quitting may go on.
pub fn quit_allowed(app: &mut App) -> bool {
    quit_allowed_for(app, DialogAction::QuitTerminals)
}

/// [`quit_allowed`] whose question is answered by `action` (`/q!` keeps its discard).
pub fn quit_allowed_for(app: &mut App, action: DialogAction) -> bool {
    if std::mem::take(&mut app.terminal.quit_confirmed) {
        return true;
    }
    let Some(message) = running_message(app) else {
        return true;
    };
    let mut dialog = ConfirmDialog::new(
        app.t("quit.title"),
        message,
        &[app.t("quit.anyway"), app.t("dialog.cancel")],
    );
    dialog.selected = 1;
    app.open_dialog(DialogWidget::Confirm(dialog), action);
    false
}

/// [`running_message`] unless the terminals were already agreed to (Quit anyway, one shot).
pub fn unconfirmed_running_message(app: &App) -> Option<String> {
    if app.terminal.quit_confirmed {
        None
    } else {
        running_message(app)
    }
}

/// What a quit would end: every place's terminals, named by count; `None` when nothing runs.
/// Shared by the terminals-only question and the one that also covers unsaved files (D199).
pub fn running_message(app: &App) -> Option<String> {
    let parts = running_parts(app, true);
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The sentences of [`running_message`]; without `with_remote` the server terminals are left out
/// (a question that names them itself).
pub fn running_parts(app: &App, with_remote: bool) -> Vec<String> {
    // Local tabs left from before the window turned remote are named as local terminals.
    let remote = (app.terminal.tabs.iter())
        .filter(|t| t.is_remote() && t.running())
        .count();
    let local = app.terminal.running() - remote;
    let mut parts = Vec::new();
    match remote {
        0 => {}
        _ if !with_remote => {}
        1 => parts.push(app.t("remote_term.quit_one").to_string()),
        n => parts.push(app.tf("remote_term.quit_many", &[("n", &n)])),
    }
    match local {
        0 => {}
        1 => parts.push(app.t("terminal.quit_one").to_string()),
        n => parts.push(app.tf("terminal.quit_many", &[("n", &n)])),
    }
    parts
}

/// Quit anyway was chosen: the next quit does not ask about the terminals
/// again (one shot).
pub fn confirm_quit(app: &mut App) {
    app.terminal.quit_confirmed = true;
}

/// The answer to [`quit_allowed`]'s terminals-only question: Quit anyway goes on with the quit.
/// With unsaved files the terminals share the one `Quit` question (D199) and never reach here.
pub fn answer_quit(app: &mut App, button: usize) {
    if button == 0 {
        app.terminal.quit_confirmed = true;
        app.run_command("app.quit", CmdArgs::None);
    }
}

/// Ends every terminal (SIGHUP to each process group, SIGKILL after the grace period) and waits
/// for them, in parallel so the exit waits for the slowest one only.
pub fn shutdown(app: &mut App) {
    let mut tabs = std::mem::take(&mut app.terminal.tabs);
    // The editor-strip terminals end with them, each once.
    tabs.append(&mut app.terminal.editor);
    app.editor_term = None;
    app.terminal.visible = false;
    let handles: Vec<_> = tabs
        .into_iter()
        .filter_map(|t| t.term)
        .filter_map(|term| {
            // No thread: the terminal is dropped (and waited for) right here.
            std::thread::Builder::new()
                .name("vr-term-quit".into())
                .spawn(move || drop(term))
                .ok()
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
}
