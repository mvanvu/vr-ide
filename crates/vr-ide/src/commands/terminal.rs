//! The integrated terminal panel (M5): terminal tabs, the panel's visibility and height, the
//! `terminal.*` and `focus.editor` commands, and how keys, paste and the mouse reach a focused
//! terminal (D8). The UI thread never blocks on a PTY: vr-term's reader thread feeds the
//! emulator, writes are queued, and each terminal's `Notify` only sets flags that the event loop
//! polls ([`TerminalPanel::take_wake`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::SetCursorStyle;
use crossterm::event::{
    KeyCode as K, KeyEvent, KeyModifiers, MouseButton as MB, MouseEvent, MouseEventKind as MK,
};
use ratatui::layout::Rect;
use vr_config::{Context, KeyChord, TerminalPosition};
use vr_core::place::{At, LocalPath, PlaceId};
use vr_term::{
    CursorShape, Grid, KeyCode as T, Modifiers, MouseButton, MouseKind, SpawnExtras, SpawnOptions,
    TermError, TermStatus, Terminal, encode_key, encode_mouse, encode_paste,
};

pub(crate) mod remote;

use super::dialog::DialogAction;
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus, WHEEL_LINES};
use crate::event_loop::chord_from_key;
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

/// What a terminal tab is to its place (plan ssh-ws §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermRole {
    /// A terminal like any other: closing it ends only its program.
    Plain,
    /// The `SSH: <host>` tab of SSH place `id`: closing it closes that place
    /// ([`crate::remote::lifecycle::close_place_asking`]).
    SshMain(PlaceId),
}

/// One terminal tab: the running (or exited) program and what the panel last showed of it.
pub struct TermTab {
    /// `None` only for a tab made by [`TermTab::fake`] (rendering tests).
    term: Option<Terminal>,
    shell: PathBuf,
    /// Lines scrolled back into the history; 0 follows the output.
    pub scroll: usize,
    /// The last snapshot: what the panel draws and what a selection copies.
    pub grid: Grid,
    /// Set by this terminal's `Notify` (new output, title or exit) until the loop looks.
    output: Arc<AtomicBool>,
    fake_status: TermStatus,
    fake_title: String,
    /// The SSH session this tab runs instead of a shell (FR-25).
    pub ssh: Option<super::ssh::Session>,
    /// The folder the shell was started in (a restored session reopens an exited one there).
    pub cwd: Option<PathBuf>,
    /// An account's login running in this tab (D64) and its hold on the account (SEC-37): a
    /// removal is refused until the program exits ([`release_login_holds`]) or the tab closes.
    pub login: Option<(String, crate::ai::accounts::AccountLock)>,
    /// The place the program runs on (plan ssh-ws §1): LOCAL, or an SSH place whose server
    /// PTY it is (R24): then its pid is a server pid and its folder a server path, never looked
    /// up on the local disk. Fixed when the program starts; a restart starts it there again.
    place: PlaceId,
    /// What the tab is to its place: a plain terminal, or an SSH workspace's own `SSH: <host>`
    /// tab (its close ends the place, S10b).
    role: TermRole,
    /// The visible ssh login of an SSH workspace connect (R28), titled with this label (built
    /// from the validated target only); the connect finds its tab by it.
    pub connect_login: Option<String>,
    /// The SSH place whose link this login was opened again for (a reconnect that needs a new
    /// login, AC-R13); `None` for the login of a connect and for every other tab.
    pub(crate) login_of: Option<PlaceId>,
    /// The fixed `SSH: <target>` label of an SSH workspace's own tab (built from the validated
    /// target only, SEC-S8): the server's title never replaces it.
    main_label: Option<String>,
}

impl TermTab {
    /// A tab without a process showing `grid` (deterministic rendering tests).
    pub fn fake(grid: Grid, title: &str, status: TermStatus) -> TermTab {
        TermTab {
            term: None,
            shell: PathBuf::from(title),
            scroll: 0,
            grid,
            output: Arc::default(),
            fake_status: status,
            fake_title: title.to_string(),
            ssh: None,
            cwd: None,
            login: None,
            place: PlaceId::LOCAL,
            role: TermRole::Plain,
            connect_login: None,
            main_label: None,
            login_of: None,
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

    pub fn role(&self) -> TermRole {
        self.role
    }

    /// The program runs on a server (any SSH place), not on this machine.
    pub fn is_remote(&self) -> bool {
        !self.place.is_local()
    }

    /// The program in this tab was started on `place` by code other than this module (an AI
    /// session on its server, R25 / S8a): its pid and folder are then never looked up on this
    /// disk unless `place` is LOCAL.
    pub(crate) fn set_place(&mut self, place: PlaceId) {
        self.place = place;
    }

    pub fn pid(&self) -> Option<u32> {
        self.term.as_ref().and_then(Terminal::pid)
    }

    /// See [`Terminal::shell_in_foreground`]; false for a fake tab and for an SSH session:
    /// what is typed there goes to the remote side, so it never counts as an idle local shell.
    pub fn shell_in_foreground(&self) -> bool {
        self.ssh.is_none()
            && self
                .term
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

    /// Takes a fresh snapshot into [`TermTab::grid`]; this also re-arms the terminal's `Notify`.
    pub fn refresh(&mut self) {
        if let Some(t) = &self.term {
            self.grid = t.snapshot();
            self.scroll = self.grid.scroll_offset;
        }
    }

    /// Takes a fresh snapshot; true when the view was scrolled back, in step with the last
    /// snapshot, and still shows the same lines in the same rows, so a selection on it still
    /// covers its text. Below the top of the history the emulator moves the offset by exactly
    /// the lines pushed, so nothing slides; at the top the scrollback cap may have dropped lines
    /// under the view, which only a changed screen tells.
    pub fn refresh_holds_view(&mut self) -> bool {
        let (in_step, holds) = self.refresh_checking_view();
        in_step && holds
    }

    /// Takes a fresh snapshot; returns (the view was scrolled back and in step with the last
    /// snapshot, the view still shows the same lines). A view in step that no longer holds has
    /// slid under whatever was selected on it.
    pub fn refresh_checking_view(&mut self) -> (bool, bool) {
        let old = self.grid.clone();
        let in_step = old.scroll_offset > 0 && old.scroll_offset == self.scroll;
        self.refresh();
        let g = &self.grid;
        let holds = g.scroll_offset >= old.scroll_offset
            && (g.rows, g.cols) == (old.rows, old.cols)
            && (g.scroll_offset < g.scrollback_len || g.cells == old.cells);
        (in_step, holds)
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

    /// Back to the bottom: the view follows the output again.
    pub fn scroll_to_bottom(&mut self) {
        if let Some(t) = &self.term {
            t.scroll_to_bottom();
        }
        self.scroll = 0;
    }

    /// The screen as text, one line per row (tests and selection).
    pub fn screen_text(&self) -> String {
        let g = self.grid_now();
        (0..g.rows)
            .map(|r| g.row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The tab's label text: `ssh <target>` for an SSH session (built from the validated target,
    /// never from what the remote side sends, SEC-S12); else the program's title (OSC 0/2)
    /// with control and direction-changing characters made visible, else the shell's name.
    pub fn title(&self) -> String {
        if let Some(label) = self.connect_login.as_ref().or(self.main_label.as_ref()) {
            return label.clone();
        }
        if let Some(session) = &self.ssh {
            return format!("ssh {}", session.target);
        }
        if self.term.is_none() {
            return self.fake_title.clone();
        }
        match self.grid.title.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => crate::ui::safe_text::sanitize(t),
            _ => self
                .shell
                .file_name()
                // A server PTY's shell is named by the server (SEC-R10).
                .map_or_else(
                    || "shell".to_string(),
                    |n| crate::ui::safe_text::sanitize(&n.to_string_lossy()),
                ),
        }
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

    /// Writes to this tab whether or not it is the active one (tests).
    #[cfg(test)]
    pub(crate) fn type_bytes(&self, bytes: &[u8]) -> Result<(), TermError> {
        self.write(bytes)
    }

    /// The PTY's grid and cell size in pixels, as last given (`None` for a fake tab).
    #[cfg(all(test, feature = "window"))]
    pub(crate) fn pty_size(&self) -> Option<((u16, u16), (u16, u16))> {
        self.term.as_ref().map(|t| (t.size(), t.cell_pixels()))
    }

    /// A tab for a started program (the AI panel's sessions use the same machinery).
    pub(crate) fn new(term: Terminal, shell: PathBuf, output: Arc<AtomicBool>) -> TermTab {
        TermTab {
            term: Some(term),
            shell,
            scroll: 0,
            grid: Grid::default(),
            output,
            fake_status: TermStatus::Running,
            fake_title: String::new(),
            ssh: None,
            cwd: None,
            login: None,
            place: PlaceId::LOCAL,
            role: TermRole::Plain,
            connect_login: None,
            main_label: None,
            login_of: None,
        }
    }

    /// The bells and notifications the program sent since the last call.
    pub(crate) fn take_attention(&self) -> Vec<vr_term::Attention> {
        self.term
            .as_ref()
            .map_or_else(Vec::new, Terminal::take_attention)
    }

    /// The program printed, changed its title or exited since the last call.
    pub(crate) fn take_output(&self) -> bool {
        self.output.swap(false, Ordering::AcqRel)
    }

    /// Gives the PTY `cols` x `rows` and the cell size in pixels (a no-op when equal; an exited
    /// one keeps its last size).
    pub(crate) fn resize(&self, cols: u16, rows: u16, cell_px: (u16, u16)) {
        if let Some(t) = &self.term {
            fit_term(t, cols, rows, cell_px);
        }
    }

    /// Puts a newly started program in this tab in place of the exited one.
    pub(crate) fn replace(&mut self, term: Terminal, shell: PathBuf, output: Arc<AtomicBool>) {
        let old = self.term.replace(term);
        self.shell = shell;
        self.output = output;
        self.scroll = 0;
        self.grid = Grid::default();
        drop_later(old);
    }

    /// Hangs the program's process group up without waiting ([`Terminal::hang_up`]): the tab
    /// keeps showing it until it has exited.
    pub(crate) fn hang_up(&self) {
        if let Some(t) = &self.term {
            t.hang_up();
        }
    }

    /// Kills the program's process group without waiting ([`Terminal::force_kill`]).
    pub(crate) fn force_kill(&self) {
        if let Some(t) = &self.term {
            t.force_kill();
        }
    }

    /// Ends the program off the UI thread (its process group is hung up).
    pub(crate) fn close_later(self) {
        drop_later(self.term);
    }

    /// Ends the program and waits for it (quit); `None` for a fake tab.
    pub(crate) fn into_terminal(self) -> Option<Terminal> {
        self.term
    }

    /// See [`Terminal::marker_seen`]; false for a fake tab.
    pub(crate) fn marker_seen(&self) -> bool {
        self.term.as_ref().is_some_and(Terminal::marker_seen)
    }
}

/// A mouse selection in grid cells of the active terminal (row, col), as dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

impl Selection {
    /// Start and end in reading order.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn contains(&self, row: usize, col: usize) -> bool {
        let (s, e) = self.ordered();
        (row, col) >= s && (row, col) <= e
    }
}

/// State of the terminal panel.
pub struct TerminalPanel {
    pub tabs: Vec<TermTab>,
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
    /// The active tab takes the whole window: chosen with f11 for any tab (Track F), or given
    /// by an SSH login (FR-25); see [`full_screen`] for when that is drawn.
    pub full: bool,
    /// The full screen was given by an SSH login or a click on a logged-in SSH tab (FR-25): it
    /// lasts only while the active tab is that live session. f11 full screen lasts for any tab.
    full_ssh: bool,
    /// Whether the panel was shown, and what had the keys, before f11 gave the active tab the
    /// window: f11 again gives that layout back.
    full_from: Option<(bool, Focus)>,
    pub selection: Option<Selection>,
    selecting: bool,
    /// The program got a mouse press; drags and the release go to it until that release.
    captured: bool,
    /// The panel's edge is being dragged: its tab bar at the bottom, the separator on the right.
    resizing: bool,
    /// The tab of terminal `i` is being dragged along the bar to a new place (FR-19).
    tab_drag: Option<usize>,
    /// Cell (column, row) of the press on a logged-in SSH tab: its release there, with no move
    /// in between, gives the session the window (a drag reorders it instead).
    full_on_release: Option<(u16, u16)>,
    /// "Quit anyway" was chosen; the next quit does not ask about terminals
    /// again (one shot).
    quit_confirmed: bool,
    /// Set by any terminal's `Notify`.
    wake: Arc<AtomicBool>,
}

impl TerminalPanel {
    pub fn new(height_percent: u16, scrollback: usize) -> TerminalPanel {
        TerminalPanel {
            tabs: Vec::new(),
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
            full_ssh: false,
            full_from: None,
            selection: None,
            selecting: false,
            captured: false,
            resizing: false,
            tab_drag: None,
            full_on_release: None,
            quit_confirmed: false,
            wake: Arc::default(),
        }
    }

    /// A terminal had something new since the last call.
    pub fn take_wake(&self) -> bool {
        self.wake.swap(false, Ordering::AcqRel)
    }

    /// The flag a background job sets to have the event loop look at the panel again.
    pub(crate) fn wake_handle(&self) -> Arc<AtomicBool> {
        self.wake.clone()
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
        self.full_ssh = false;
        self.full_from = None;
    }

    /// Another tab becomes active: an SSH login's full screen belonged to that session and
    /// ends (FR-25); f11 full screen shows the new active tab full (AC-F3).
    fn end_ssh_full(&mut self) {
        if self.full_ssh {
            self.end_full();
        }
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
    new_terminal(app);
    Ok(())
}

/// ctrl+w in a focused terminal (D330): the same as the active tab's 'x', question included.
fn close_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    let i = app.terminal.active;
    close_tab_asking(app, i);
    Ok(())
}

/// Where the '+' starts a shell: the active file's root, else the first root whose folder
/// exists; the active root when none does (the start then fails with a notice). One stat per
/// click. Without a folder: the home folder (AC-3).
pub(crate) fn new_tab_dir(app: &App) -> PathBuf {
    local_tab_dir(app).as_path().to_path_buf()
}

/// [`new_tab_dir`] of a local shell: only a folder of this machine (SEC-S6), the LOCAL
/// workspace's roots by [`crate::workspace::Root::local`], else the home folder.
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

/// The root of SSH place `place` a program of it starts in ([`server_tab_dir`]; an AI session
/// of that place, S8a): the active document's root when the document is on `place`, else its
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
///
/// The `SSH: <host>` tab of an SSH place closes that place instead (plan ssh-ws §2 Close),
/// running or exited: its own question names what else of the place ends.
pub fn close_tab_asking(app: &mut App, i: usize) {
    let Some(tab) = app.terminal.tabs.get(i) else {
        return;
    };
    if let TermRole::SshMain(place) = tab.role()
        && app.places.ssh(place).is_some()
    {
        crate::remote::lifecycle::close_place_asking(app, place);
        return;
    }
    if !tab.running() || tab.shell_in_foreground() {
        close_tab(app, i);
        return;
    }
    let program = tab
        .foreground_name()
        .unwrap_or_else(|| app.t("terminal.a_program").into());
    let message = app.tf("terminal.close_running", &[("program", &program)]);
    let mut dialog = ConfirmDialog::new(
        app.t("terminal.close_title"),
        message,
        &[app.t("terminal.close_button"), app.t("dialog.cancel")],
    );
    dialog.selected = 1;
    let pid = tab.pid();
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::CloseTerminal(pid),
    );
}

/// Close was chosen: the terminal asked about goes (found by pid; already gone = nothing).
pub fn answer_close(app: &mut App, pid: Option<u32>) {
    if let Some(i) = app.terminal.tabs.iter().position(|t| t.pid() == pid) {
        close_tab(app, i);
    }
}

/// Closes terminal `i` without asking: its process group is hung up; the last one hides the
/// panel.
pub fn close_tab(app: &mut App, i: usize) {
    if let Some(tab) = take_tab(app, i) {
        drop_later(tab.term);
    }
}

/// Takes terminal `i` out of the panel with its program still running (the SSH workspace
/// keeps its login out of view, R28); the last one hides the panel.
pub(crate) fn take_tab(app: &mut App, i: usize) -> Option<TermTab> {
    let p = &mut app.terminal;
    if i >= p.tabs.len() {
        return None;
    }
    let tab = p.tabs.remove(i);
    // f11 full screen goes on with the tab that becomes active (AC-F3); the last tab's close
    // ends it below (hide).
    p.end_ssh_full();
    p.selection = None;
    p.captured = false;
    p.tab_drag = None;
    if p.tabs.is_empty() {
        p.active = 0;
        hide(app);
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
    // L1-A: the AI panel holds the right column; the choice applies once it hides.
    let ai_holds = to == TerminalPosition::Right && app.ai.visible;
    let p = &mut app.terminal;
    p.position = to;
    // The grid changes shape: a selection or a drag of the old edge no longer applies.
    p.selection = None;
    p.selecting = false;
    p.resizing = false;
    p.tab_drag = None;
    app.dirty = true;
    if ai_holds {
        let key = app.key_hint("ai.toggle");
        app.info(app.tf("terminal.ai_holds", &[("key", &key)]));
        return;
    }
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
    // L1-A (D12): while the AI panel shows, a right terminal is drawn at the bottom.
    app.terminal.position == TerminalPosition::Right
        && crate::ui::layout::right_fits(width)
        && !app.ai.visible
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
    // Full screen lays out no editor, which is not a covered one: leave it as ctrl+` does.
    if full_screen(app) {
        hide(app);
        return Ok(());
    }
    // A panel that covers the whole editor keeps the keys: nothing would show them.
    if editor_covered(app) && has_keys(app) {
        return Ok(());
    }
    if crate::ai::covers_editor(app) && crate::ai::has_keys(app) {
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
    p.selection = None;
    p.selecting = false;
    p.captured = false;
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
    p.end_ssh_full();
    p.selection = None;
    // A release now would reach another program.
    p.captured = false;
    reveal(app);
}

/// Starts a terminal in a new tab and makes it active; a failure becomes an error notice.
/// A new terminal tab in the root of the active file, else the first root (spec W).
fn add_tab(app: &mut App) -> bool {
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
            push_tab(app, term, shell, output, None, true);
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
            push_tab(app, term, shell, output, None, true);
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

/// The `SSH: <target>` tab of SSH place `place` (plan ssh-ws §2 Connect step 5): its server
/// shell in `dir` (`None`: the home there), active and shown, labelled `label` (built from
/// the validated target only, SEC-S8), with the role that ties its close to the place (S10b).
/// False when nothing started (one notice says why).
pub(crate) fn add_ssh_main_tab(
    app: &mut App,
    place: PlaceId,
    dir: Option<At>,
    label: String,
) -> bool {
    if !add_server_tab(app, place, dir) {
        return false;
    }
    if let Some(t) = app.terminal.tabs.last_mut() {
        t.role = TermRole::SshMain(place);
        t.main_label = Some(label);
    }
    reveal(app);
    true
}

/// Adds a tab for a started program; `activate`: it becomes the active tab.
pub(crate) fn push_tab(
    app: &mut App,
    term: Terminal,
    shell: PathBuf,
    output: Arc<AtomicBool>,
    ssh: Option<super::ssh::Session>,
    activate: bool,
) {
    let p = &mut app.terminal;
    p.tabs.push(TermTab {
        term: Some(term),
        shell,
        scroll: 0,
        grid: Grid::default(),
        output,
        fake_status: TermStatus::Running,
        fake_title: String::new(),
        ssh,
        cwd: None,
        login: None,
        place: PlaceId::LOCAL,
        role: TermRole::Plain,
        connect_login: None,
        main_label: None,
        login_of: None,
    });
    if !activate {
        return;
    }
    p.active = p.tabs.len() - 1;
    p.end_ssh_full();
    p.selection = None;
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
    let tab = &mut app.terminal.tabs[i];
    let old = tab.term.replace(term);
    tab.shell = shell;
    tab.output = output;
    tab.scroll = 0;
    tab.grid = Grid::default();
    drop_later(old);
}

/// Enter on an exited terminal: a new shell in the same tab.
fn restart(app: &mut App) {
    let i = app.terminal.active;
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

/// Closes the active terminal as its tab's x does ([`close_tab_asking`]): an `SSH:` tab closes
/// its place, running or exited.
fn close_active(app: &mut App) {
    let i = app.terminal.active;
    close_tab_asking(app, i);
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
    let start = |shell: &Path| {
        spawn_program(app, output, shell, Vec::new(), cwd, SpawnExtras::default())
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

/// [`spawn_program`] with variables set after the terminal's own (they win over the user's
/// `terminal_env`): the ssh session's cleaned `PATH`.
pub(crate) fn spawn_program_env(
    app: &App,
    output: &Arc<AtomicBool>,
    program: &Path,
    args: Vec<OsString>,
    cwd: &Path,
    extras: SpawnExtras,
    env: Vec<(OsString, OsString)>,
) -> Result<Terminal, TermError> {
    let size = spawn_size(app);
    spawn_sized(app, output, program, args, cwd, extras, env, size)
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

/// The ssh login of the window's own link (R28 connect, R29 login again after a drop): a
/// vr-ide program on this machine in vr-ide's state folder, so it also starts in an SSH
/// workspace. Never a workspace program: `program` is the ssh the connect found and `cwd` the
/// state folder (both from the link, never from the server).
pub(crate) fn spawn_link_login(
    app: &App,
    output: &Arc<AtomicBool>,
    program: &Path,
    args: Vec<OsString>,
    cwd: &Path,
    extras: SpawnExtras,
    env: Vec<(OsString, OsString)>,
) -> Result<Terminal, TermError> {
    let size = spawn_size(app);
    spawn_here(app, output, program, args, cwd, extras, env, size)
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
    // SEC-38: every terminal child (shell, ssh, `/run`, agent) passes here.
    let mut extras = without_stray_vars(app.ai.state_dir.as_deref(), std::env::vars_os(), extras);
    if cfg!(test) {
        // Unit tests' programs run no start-up file the host's environment names (their default
        // shell reads none from `HOME`); an entry of the test's own `terminal.env` still applies.
        extras
            .env_remove
            .extend(["ENV", "BASH_ENV"].map(OsString::from));
    }
    let notify = notify_for(app, output);
    // place: guarded (place switch above; the link login runs in the state folder)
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
    let not_connected = |host: &str| app.tf("remote_term.not_connected", &[("host", &host)]);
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
    let (cols, rows) = spawn_size(app);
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
        agent: false,
    };
    match remote::start(r, start) {
        Ok(term) => Ok((term, r.info().shell.clone(), dir)),
        Err(remote::StartError::NotConnected) => Err(not_connected(&host)),
        Err(remote::StartError::Term(e)) => Err(app.tf("terminal.error", &[("error", &e)])),
    }
}

/// `extras` with the inherited `CLAUDE_CONFIG_DIR` / `CODEX_HOME` that point into vr-ide's
/// account folders added to `env_remove` (SEC-38); `vars` is the inherited environment. A
/// variable a session sets itself (a named account) is applied after the removal.
pub(crate) fn without_stray_vars(
    state: Option<&Path>,
    vars: impl Iterator<Item = (OsString, OsString)>,
    mut extras: SpawnExtras,
) -> SpawnExtras {
    if let Some(state) = state {
        for k in crate::ai::history::stray_vars(state, vars) {
            if !extras.env_remove.contains(&k) {
                extras.env_remove.push(k);
            }
        }
    }
    extras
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
/// to it. True when the panel must be redrawn.
pub fn refresh(app: &mut App) -> bool {
    let mut changed = super::ssh::poll(app);
    release_login_holds(app);
    let p = &mut app.terminal;
    for (i, tab) in p.tabs.iter_mut().enumerate() {
        if !tab.output.swap(false, Ordering::AcqRel) {
            continue;
        }
        // A selection in a scrolled-back view stays while the view keeps its lines (AC-F2);
        // following the output, the text moves under it, so it is dropped.
        if i == p.active && !(p.visible && p.selection.is_some() && tab.refresh_holds_view()) {
            p.selection = None;
        }
        // The active tab is snapshot by the next frame; a hidden panel draws nothing, and not
        // re-arming its Notify keeps a busy background program from waking the loop.
        if p.visible && i != p.active {
            tab.refresh();
        }
        changed |= p.visible;
    }
    changed
}

/// Lets go of the account holds of login tabs whose program has exited (SEC-37), so that the
/// account can be removed; a closed tab drops its hold with it.
pub fn release_login_holds(app: &mut App) {
    for tab in &mut app.terminal.tabs {
        if tab.login.is_some() && !tab.running() {
            tab.login = None;
        }
    }
}

/// Gives every terminal the panel's grid size (after each layout change; a no-op when equal).
pub fn fit(app: &mut App, grid: Rect) {
    if grid.width == 0 || grid.height == 0 {
        return;
    }
    for tab in &app.terminal.tabs {
        if let Some(t) = &tab.term {
            fit_term(t, grid.width, grid.height, app.cell_px);
        }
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

/// The active tab is an SSH session that logged in and still runs.
fn active_session_live(app: &App) -> bool {
    app.terminal
        .active_tab()
        .is_some_and(|t| t.ssh.as_ref().is_some_and(|s| s.logged_in) && t.running())
}

/// Full screen still applies to the active tab: any tab for f11 (Track F); for an SSH login's
/// full screen (FR-25) only while that tab is a logged-in session that still runs.
fn full_applies(app: &App) -> bool {
    has_focus(app) && (!app.terminal.full_ssh || active_session_live(app))
}

/// The active tab is drawn full screen (FR-25, AC-S3, AC-F1): it was chosen for it, the
/// terminal is where keys go, and no dialog needs the screen (a quit or close question must
/// be seen, SEC-S17).
pub fn full_screen(app: &App) -> bool {
    app.terminal.full && app.dialog.is_none() && full_applies(app)
}

/// Ends full screen for good once an SSH login's session ended or something else took the
/// keys (a dialog only suspends it). Called before keys are routed and before each frame.
pub fn sync_full(app: &mut App) {
    if app.terminal.full && !full_applies(app) {
        app.terminal.end_full();
    }
}

/// The grid changes shape and the tab bar comes or goes: nothing of the old view applies.
fn reset_view(p: &mut TerminalPanel) {
    p.selection = None;
    p.selecting = false;
    p.captured = false;
    p.resizing = false;
    p.tab_drag = None;
}

/// Gives the active tab the whole window when it is a logged-in SSH session (FR-25); a no-op
/// for every other tab. f11 full screen already on stays f11's (it outlives the session).
pub(crate) fn enter_full(app: &mut App) {
    if !active_session_live(app) {
        return;
    }
    let p = &mut app.terminal;
    if !p.full {
        p.full_ssh = true;
        p.full_from = None;
    }
    p.full = true;
    reset_view(p);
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
    p.full_ssh = false;
    p.full_from = Some(from);
    reset_view(p);
    app.dirty = true;
    Ok(())
}

/// f11 in full screen: the IDE layout of before full screen. An SSH login's full screen had
/// none: the panel stays shown with the keys.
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

/// Shows the panel with the keys on terminal `i` (an SSH session chosen from the list).
pub(crate) fn select_tab(app: &mut App, i: usize) {
    if i >= app.terminal.tabs.len() {
        return;
    }
    let p = &mut app.terminal;
    p.active = i;
    p.end_ssh_full();
    p.selection = None;
    p.captured = false;
    reveal(app);
}

/// Shows the panel with the keys on its active terminal.
pub(crate) fn reveal_panel(app: &mut App) {
    reveal(app);
}

/// Shows the panel but leaves the keys where they are.
pub(crate) fn show_panel(app: &mut App) {
    let focus = app.focus;
    reveal(app);
    app.focus = focus;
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
    if !has_keys(app) {
        return None;
    }
    let tab = app.terminal.active_tab()?;
    Some(match tab.grid.cursor.shape {
        CursorShape::Block | CursorShape::HollowBlock => SetCursorStyle::SteadyBlock,
        CursorShape::Underline => SetCursorStyle::SteadyUnderScore,
        CursorShape::Beam => SetCursorStyle::SteadyBar,
    })
}

// ---- keys, paste ------------------------------------------------------------------------------

/// Keys while the terminal has the focus (D8): the `[terminal]` table runs its commands; every
/// other key goes to the program. Built in: shift+pageup/pagedown scroll back (main screen),
/// ctrl+shift+c copies the selection, ctrl+shift+v pastes; on an exited terminal Enter restarts it and the close-file keys close
/// it. Returns false when the terminal does not have the focus.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if app.focus != Focus::Terminal || app.dialog.is_some() {
        return false;
    }
    if !app.terminal.visible || app.terminal.tabs.is_empty() {
        // Keys never go to a terminal that is not shown.
        super::search::focus_editor(app);
        return false;
    }
    sync_full(app);
    if covered(app) {
        super::search::focus_editor(app);
        return false;
    }
    let chord = chord_from_key(key, app.keyboard_enhanced);
    if let Some(cmd) = chord
        .as_ref()
        .and_then(|c| app.keymap.command_for_in(Context::Terminal, c))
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
        copy_chord_selection(app);
        return true;
    }
    app.terminal.selection = None;
    if let Some(tab) = app.terminal.active_mut() {
        tab.refresh();
    }
    let Some(tab) = app.terminal.active_tab() else {
        return true;
    };
    if !tab.running() {
        let closes = chord
            .as_ref()
            .is_some_and(|c| app.keymap.keys_for("file.close").contains(c));
        if key.code == K::Enter && key.modifiers.is_empty() {
            if let Some(place) = tab.login_of {
                // An ended login of an SSH place goes; a local shell in its tab would pass for
                // it. A new login opens only while that place's link still waits for one (a
                // link that came back or failed needs none).
                close_tab(app, app.terminal.active);
                if crate::remote::waits_for_login(app, place) {
                    crate::remote::reopen_login(app, place);
                }
            } else if tab.ssh.is_some() {
                // A plain ssh tab is a LOCAL program (`ssh` on this machine): it reconnects
                // from every place.
                super::ssh::reconnect(app, app.terminal.active);
            } else {
                restart(app);
            }
        } else if closes {
            close_active(app);
        }
        return true;
    }
    let modes = tab.grid.modes;
    let shift_only = key.modifiers == KeyModifiers::SHIFT;
    if shift_only && matches!(key.code, K::PageUp | K::PageDown) && !modes.alt_screen {
        let page = tab.grid.rows.saturating_sub(1).max(1);
        let lines = page as isize;
        let up = key.code == K::PageUp;
        if let Some(tab) = app.terminal.active_mut() {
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
        if let Some(tab) = app.terminal.active_mut() {
            tab.scroll_to_bottom();
        }
        send(app, &bytes);
    }
    true
}

/// Copies the selection for ctrl+shift+c; the key never reaches the program.
fn copy_chord_selection(app: &mut App) {
    let text = match (app.terminal.selection, app.terminal.active_tab()) {
        (Some(sel), Some(tab)) if sel.anchor != sel.head => selected_text(&tab.grid, sel),
        _ => String::new(),
    };
    if text.is_empty() {
        app.info(app.t("terminal.nothing_to_copy"));
    } else if let Err(e) = app.clipboard.set(&text) {
        app.error(app.tf(
            "terminal.copy_failed",
            &[("error", &crate::clipboard::error_text(app.lang(), &e))],
        ));
    }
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
    let Some(tab) = app.terminal.active_mut() else {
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
    // The view returns to the bottom: a selection made on a scrolled view no longer applies.
    app.terminal.selection = None;
    send(app, &bytes);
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

/// Types `line` and Enter into a terminal, shown with the keys on it (`/run`, `/ai`, T20).
/// The bytes go to the terminal's own shell as if typed: vr-ide adds no shell of its own, so
/// the shell reads, expands and reports errors as usual. A new shell reads the line once it
/// starts (the PTY holds it). Err: no terminal could be started (also an error notice).
pub fn type_line(app: &mut App, line: &str, target: LineTarget) -> Result<(), String> {
    let active = app
        .terminal
        .active_tab()
        .filter(|t| t.term.is_some() && t.running());
    // Only the shell itself reads a command line: a program it started (an agent, an editor,
    // a `sudo` prompt) would take the line as its own input (D269).
    let busy = target == LineTarget::Active && active.is_some_and(|t| !t.shell_in_foreground());
    let reuse = target == LineTarget::Active && active.is_some() && !busy;
    if !reuse && !add_tab(app) {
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

/// Writes to the active terminal; a program that stopped reading its input gets one warning.
fn send(app: &mut App, bytes: &[u8]) {
    let Some(tab) = app.terminal.active_tab() else {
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
/// drag of the rest of the tab bar (at the bottom) resizes the panel;
/// in the grid the mouse goes to the program when it asked for it (shift bypasses that, as in
/// xterm), otherwise a drag selects and copies, the wheel scrolls back (on the alternate screen
/// it sends arrow keys, as terminals do). Returns false for events outside the panel.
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
                // Any move off the pressed cell, or a move of the tab, makes it a drag.
                if app.terminal.full_on_release != Some((ev.column, ev.row)) {
                    app.terminal.full_on_release = None;
                }
                if drag_tab_to(app, ev.column) {
                    app.terminal.full_on_release = None;
                }
                return true;
            }
            MK::Up(MB::Left) => {
                app.terminal.tab_drag = None;
                // A click, not a drag: the session takes the window after the release, so no
                // part of the click reaches the program.
                if app.terminal.full_on_release.take() == Some((ev.column, ev.row)) {
                    enter_full(app);
                }
                return true;
            }
            // The release was let go where vr-ide could not see it.
            MK::Down(_) => {
                app.terminal.tab_drag = None;
                app.terminal.full_on_release = None;
            }
            _ => {}
        }
    }
    // A full-screen session has no tab bar row: the grid starts at the top.
    let full = full_screen(app);
    let bar = u16::from(!full);
    let grid_area = Rect::new(
        area.x,
        area.y + bar,
        area.width,
        area.height.saturating_sub(bar),
    );
    // A press the program got owns the mouse until its release, wherever that happens: drags
    // and the release reach the program clamped to its grid, as in any terminal emulator. A
    // new press ends it (the release was let go where vr-ide could not see it).
    if matches!(ev.kind, MK::Down(_)) {
        app.terminal.captured = false;
    }
    if app.terminal.captured && matches!(ev.kind, MK::Drag(_) | MK::Up(_)) {
        let (row, col) = clamp_cell(grid_area, ev.column, ev.row);
        if matches!(ev.kind, MK::Up(_)) {
            app.terminal.captured = false;
        }
        forward_mouse(app, ev, col as u16, row as u16);
        return true;
    }
    if app.terminal.selecting && matches!(ev.kind, MK::Drag(MB::Left) | MK::Up(MB::Left)) {
        let cell = clamp_cell(grid_area, ev.column, ev.row);
        if let Some(sel) = &mut app.terminal.selection {
            sel.head = cell;
        }
        if matches!(ev.kind, MK::Up(_)) {
            app.terminal.selecting = false;
            copy_selection(app);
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
    if !app.terminal.visible || !inside(area) {
        return false;
    }
    if !full && ev.row == area.y {
        if ev.kind == MK::Down(MB::Left) {
            match bar_hit(app, ev.column - area.x) {
                Some(BarHit::New) => new_terminal(app),
                Some(BarHit::Close(i)) => close_tab_asking(app, i),
                Some(BarHit::Tab(i)) => {
                    app.terminal.active = i;
                    app.terminal.selection = None;
                    app.terminal.captured = false;
                    app.terminal.tab_drag = Some(i);
                    app.focus = Focus::Terminal;
                    // Clicking a logged-in session's tab gives it the whole window again, on
                    // the release: entering on the press would end a drag of the tab (FR-19).
                    app.terminal.full_on_release =
                        active_session_live(app).then_some((ev.column, ev.row));
                }
                // At the bottom the tab bar is the top edge; on the right the separator is.
                None if app.layout.terminal_sep.width == 0 => app.terminal.resizing = true,
                None => {}
            }
        }
        return true;
    }
    if crate::links::mouse(app, crate::links::Pane::Terminal, ev, grid_area) {
        return true;
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.focus = Focus::Terminal;
    }
    let has_selection = app.terminal.selection.is_some();
    let Some(tab) = app.terminal.active_mut() else {
        return true;
    };
    // A hover is a snapshot too: one that sees the slid screen would hide the slide from the
    // next wake, so a selection whose view slid is dropped here.
    let slid = if has_selection {
        let (in_step, holds) = tab.refresh_checking_view();
        in_step && !holds
    } else {
        tab.refresh();
        false
    };
    if slid {
        app.terminal.selection = None;
    }
    let Some(tab) = app.terminal.active_mut() else {
        return true;
    };
    let modes = tab.grid.modes;
    let (col, row) = (ev.column - grid_area.x, ev.row - grid_area.y);
    let reporting = modes.mouse_reporting && tab.scroll == 0 && tab.running();
    if reporting && !ev.modifiers.contains(KeyModifiers::SHIFT) {
        if matches!(ev.kind, MK::Down(_)) {
            app.terminal.captured = true;
        }
        forward_mouse(app, ev, col, row);
        return true;
    }
    match ev.kind {
        MK::Down(MB::Left) => {
            let cell = (usize::from(row), usize::from(col));
            app.terminal.selection = Some(Selection {
                anchor: cell,
                head: cell,
            });
            app.terminal.selecting = true;
        }
        MK::ScrollUp | MK::ScrollDown => {
            let up = ev.kind == MK::ScrollUp;
            if modes.alt_screen {
                if tab.running() {
                    let k = vr_term::KeyEvent::plain(if up { T::Up } else { T::Down });
                    let bytes = encode_key(k, modes).repeat(WHEEL_LINES);
                    send(app, &bytes);
                }
            } else {
                let lines = WHEEL_LINES as isize;
                tab.scroll_by(if up { lines } else { -lines });
                app.terminal.selection = None;
            }
        }
        _ => {}
    }
    true
}

/// Sends a mouse event at grid cell (`col`, `row`) to the active terminal's program, encoded
/// for the mouse mode it asked for.
fn forward_mouse(app: &mut App, ev: &MouseEvent, col: u16, row: u16) {
    let (Some(kind), Some(tab)) = (mouse_kind(ev.kind), app.terminal.active_tab()) else {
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
    send(app, &bytes);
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

/// What a click on the tab bar hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarHit {
    /// The '+' after the tabs: a new terminal.
    New,
    /// The 'x' of terminal `i`'s tab.
    Close(usize),
    /// The rest of terminal `i`'s tab.
    Tab(usize),
}

/// What column `x` of the tab bar holds, as the bar is drawn at the panel's width.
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
            Some(c) if x == t.x + c => BarHit::Close(t.index),
            _ => BarHit::Tab(t.index),
        })
}

/// A dragged tab moves to the tab under screen column `column` and stays active; the terminal
/// keeps its pty and title. It moves only once the mouse would lie on it at its new place, so a
/// wide label dragged over a narrow one does not swap back on the next cell. Past the last drawn
/// tab (the `+N` marker, the '+', the empty bar) it moves after that tab, or one place further
/// when it already is that tab, which carries it past tabs hidden behind `+N`. Mirrored on the
/// left: on the first drawn tab's leading cells (its space and number) or left of the panel, it
/// moves one place toward the front, past tabs hidden before it (only a bar that draws the
/// active tab alone has hidden tabs before its first drawn one). Returns whether it moved.
fn drag_tab_to(app: &mut App, column: u16) -> bool {
    let Some(cur) = app.terminal.tab_drag else {
        return false;
    };
    let n = app.terminal.tabs.len();
    if cur >= n {
        app.terminal.tab_drag = None;
        return false;
    }
    let area = app.layout.terminal;
    let bar = crate::ui::terminal_view::tab_bar(app, area.width);
    let (Some(me), Some(last)) = (bar.tabs.iter().find(|t| t.index == cur), bar.tabs.last()) else {
        return false;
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
        return false;
    };
    let p = &mut app.terminal;
    let tab = p.tabs.remove(cur);
    p.tabs.insert(to, tab);
    p.active = to;
    p.tab_drag = Some(to);
    app.dirty = true;
    true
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

/// Copies the selected cells of the active terminal: lines joined by `\n`, trailing blanks
/// dropped, wide-character spacers skipped.
fn copy_selection(app: &mut App) {
    let (Some(sel), Some(tab)) = (app.terminal.selection, app.terminal.active_tab()) else {
        return;
    };
    // A click (press and release on one cell) only gives the focus: it selects nothing and
    // leaves what the user copied elsewhere on the clipboard (AC-P3).
    if sel.anchor == sel.head {
        app.terminal.selection = None;
        return;
    }
    let text = selected_text(&tab.grid, sel);
    if text.is_empty() {
        app.terminal.selection = None;
        return;
    }
    if let Err(e) = app.clipboard.set(&text) {
        app.error(app.tf(
            "terminal.copy_failed",
            &[("error", &crate::clipboard::error_text(app.lang(), &e))],
        ));
    }
}

pub fn selected_text(grid: &Grid, sel: Selection) -> String {
    let ((r0, c0), (r1, c1)) = sel.ordered();
    let mut lines = Vec::new();
    for r in r0..=r1.min(grid.rows.saturating_sub(1)) {
        let from = if r == r0 { c0 } else { 0 };
        let to = if r == r1 {
            c1
        } else {
            grid.cols.saturating_sub(1)
        };
        let mut line = String::new();
        for c in from..=to.min(grid.cols.saturating_sub(1)) {
            if let Some(cell) = grid.cell(r, c)
                && !cell.flags.wide_spacer
            {
                line.push_str(if cell.ch.is_empty() { " " } else { &cell.ch });
            }
        }
        line.truncate(line.trim_end().len());
        lines.push(line);
    }
    lines.join("\n")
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

/// What a quit would end: every place's terminals and the AI sessions, named by count, and a
/// Disk Cleanup run (also while an SSH place hides its view); `None` when nothing runs.
/// Shared by the terminals-only question and the one that also covers unsaved files (D199).
pub fn running_message(app: &App) -> Option<String> {
    // Local tabs left from before the window turned remote are named as local terminals.
    let remote = (app.terminal.tabs.iter())
        .filter(|t| t.is_remote() && t.running())
        .count();
    let local = app.terminal.running() - remote;
    let mut parts = Vec::new();
    match remote {
        0 => {}
        1 => parts.push(app.t("remote_term.quit_one").to_string()),
        n => parts.push(app.tf("remote_term.quit_many", &[("n", &n)])),
    }
    match local {
        0 => {}
        1 => parts.push(app.t("terminal.quit_one").to_string()),
        n => parts.push(app.tf("terminal.quit_many", &[("n", &n)])),
    }
    match app.ai.running() {
        0 => {}
        1 => parts.push(app.t("terminal.quit_ai_one").to_string()),
        n => parts.push(app.tf("terminal.quit_ai_many", &[("n", &n)])),
    }
    // Quit anyway stops it and waits for its results in the log (exit sequence).
    if super::cleanup::running(app) {
        parts.push(app.t("quit.cleanup_running").to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" "))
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
    let tabs = std::mem::take(&mut app.terminal.tabs);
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
