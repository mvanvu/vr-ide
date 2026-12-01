//! The read-only Board view of the AI panel (P2-11, AC-O8, AC-O11): the task board of the
//! workspace folder, read through the orchestrator store as a viewer (`Access::ReadOnly`: nothing
//! is written, moved or imported on disk), and the ask notice area.
//!
//! The view takes the place of the session grid while it is shown; the tab bar stays, and a
//! click on it (or Esc) goes back. It is local-only: the place table refuses `team.board` in a
//! remote window before this code runs (SEC-O13).
//!
//! Which board: the store reads `.ai-dev-team/workspace/` when `.ai-dev-team/` exists, else
//! (viewer only) the legacy folder's `workspace/` (`orch::LEGACY_STATE_DIR`, chosen by
//! `store::team_name_for`). The boards there are listed on every read (`store::board_features`):
//! the view opens `main` (`02_tasks.md`) when it exists, else the first board, and ←/→ step
//! through the others when there are several (QC D2: a project with only `02_tasks-<f>.md`).
//!
//! Refresh: [`poll`] runs on the UI tick, at most once per [`POLL`], only while the view is
//! shown. It reloads the viewer's store and redraws when the board changed. The revision alone
//! cannot tell: a board that exists only as markdown reports revision 0 whatever its text, so
//! the board itself is compared.
//!
//! Ask notice (AC-O8, SEC-O12): the runtime drains the tools' question events on the UI tick
//! and fills [`set_ask`] with the oldest open `ask_user` question (`orch::runtime::ask_notice`);
//! `None` shows the placeholder line. `a` here (or `Team: Answer Question`) answers it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind as MK};

use crate::app::{App, Focus};
use crate::orch::board::Board;
use crate::orch::store::{self, Access, BoardStore, MAIN_FEATURE};

/// Least time between two reads of the board files.
pub const POLL: Duration = Duration::from_secs(1);
/// Longest question text kept (display filtering and truncation happen at draw time).
const ASK_MAX: usize = 2000;

pub struct BoardTab {
    pub(crate) repo: PathBuf,
    store: Option<BoardStore>,
    /// The board shown (its feature) and every board of the workspace, sorted.
    pub feature: String,
    pub features: Vec<String>,
    /// The last board read; `None` while there is none.
    pub board: Option<Board>,
    /// Why there is no board (the store's message), for the empty state.
    pub error: Option<String>,
    /// First row drawn.
    pub scroll: usize,
    /// Data rows the last frame had room for.
    pub(crate) page: std::cell::Cell<usize>,
    /// The pending `ask_user` question, as the tools gave it.
    pub ask: Option<String>,
    pub(crate) polled: Option<Instant>,
    /// Size and mtime of the board files at the last read.
    stamp: [Option<(u64, i64, i64)>; 2],
    /// What the panel showed when the view opened; any other state means a command or a click
    /// moved the panel on, and the view steps aside. `None` (tests): not anchored.
    anchor: Option<Anchor>,
    /// The workers the orchestrator side reported (P2-13), and the Agent pane when open.
    pub agents: Vec<crate::orch::tools::AgentView>,
    pub agent: Option<super::agent_tab::AgentPane>,
}

/// The panel state the view sits on: the active tab and the tabs there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Anchor {
    active: usize,
    sessions: usize,
    picker: bool,
    serial: Option<u64>,
}

impl Anchor {
    fn of(app: &App) -> Anchor {
        let p = &app.ai;
        Anchor {
            active: p.active,
            sessions: p.sessions.len(),
            picker: p.picker.is_some(),
            serial: p.active_session().map(|s| s.serial),
        }
    }
}

impl BoardTab {
    /// A view of the board of `repo`, read now.
    pub fn new(repo: PathBuf) -> BoardTab {
        let mut tab = BoardTab {
            repo,
            store: None,
            feature: MAIN_FEATURE.to_owned(),
            features: Vec::new(),
            board: None,
            error: None,
            scroll: 0,
            page: Default::default(),
            ask: None,
            polled: None,
            stamp: Default::default(),
            anchor: None,
            agents: Vec::new(),
            agent: None,
        };
        tab.read(true);
        tab
    }

    /// A view of a board already in hand (tests).
    #[cfg(test)]
    pub fn with_board(repo: PathBuf, board: Board) -> BoardTab {
        BoardTab {
            repo,
            store: None,
            feature: MAIN_FEATURE.to_owned(),
            features: vec![MAIN_FEATURE.to_owned()],
            board: Some(board),
            error: None,
            scroll: 0,
            page: Default::default(),
            ask: None,
            polled: None,
            stamp: Default::default(),
            anchor: None,
            agents: Vec::new(),
            agent: None,
        }
    }

    /// Opens the store when there is none, else reloads it; true when what the view shows changed.
    fn read(&mut self, force: bool) -> bool {
        // place: local-only (the place table refuses `team.board` in a remote window)
        let features = store::board_features(&self.repo);
        if features != self.features {
            self.features = features;
            if !self.features.contains(&self.feature) {
                // The board shown went away (or none was there): main, else the first one.
                self.feature = if self.features.iter().any(|f| f == MAIN_FEATURE) {
                    MAIN_FEATURE.to_owned()
                } else {
                    self.features
                        .first()
                        .cloned()
                        .unwrap_or_else(|| MAIN_FEATURE.to_owned())
                };
                self.store = None;
                self.scroll = 0;
            }
        }
        if self.store.is_none() {
            match BoardStore::open(&self.repo, &self.feature, Access::ReadOnly) {
                Ok(s) => self.store = Some(s),
                Err(e) => return self.set(None, Some(unread(&e))),
            }
        } else if let Some(s) = &mut self.store {
            // Nothing to read again while neither file changed (size, mtime).
            if !force && s.files_stamp() == self.stamp {
                return false;
            }
            // place: guarded (`show` and `poll`, which read the board, refuse a remote window)
            if let Err(e) = s.reload() {
                self.store = None;
                return self.set(None, Some(unread(&e)));
            }
        }
        if let Some(s) = &self.store {
            self.stamp = s.files_stamp();
        }
        let board = self.store.as_ref().and_then(|s| s.board().cloned());
        let error = board.is_none().then(|| NO_BOARD.to_string());
        self.set(board, error)
    }

    fn set(&mut self, board: Option<Board>, error: Option<String>) -> bool {
        if board == self.board && error == self.error {
            return false;
        }
        self.board = board;
        self.error = error;
        let rows = self.board.as_ref().map_or(0, |b| b.rows.len());
        self.scroll = self.scroll.min(rows.saturating_sub(1));
        true
    }

    /// Shows the next (`delta` 1) or previous (-1) board of the workspace; false when there is
    /// only one.
    pub(crate) fn step_board(&mut self, delta: isize) -> bool {
        let n = self.features.len();
        if n < 2 {
            return false;
        }
        let at = self
            .features
            .iter()
            .position(|f| *f == self.feature)
            .unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(n as isize) as usize;
        self.feature = self.features[next].clone();
        self.store = None;
        self.scroll = 0;
        self.stamp = Default::default();
        self.read(true);
        true
    }

    fn stale(&self, app: &App) -> bool {
        self.anchor.is_some_and(|a| a != Anchor::of(app))
    }

    /// Moves the first drawn row by `delta`, within the board.
    pub(crate) fn scroll_by(&mut self, delta: isize) {
        let rows = self.board.as_ref().map_or(0, |b| b.rows.len());
        let max = rows.saturating_sub(self.page.get().max(1));
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }
}

/// Opens the view (or refreshes the open one) and gives the panel the keys.
pub fn show(app: &mut App) {
    // The board is read from the local store (SEC-O13); the place table refuses `team.board`
    // in a remote window, and this keeps any other caller (the Agent pane) from reading it.
    if app.is_remote() {
        return close(app);
    }
    // The team is local-only (plan ssh-ws §3): beside an active SSH workspace (its document,
    // terminal or AI session) the board is refused with the table's own notice, so it never
    // sits over a server session.
    let rule = crate::place_table::command("team.board");
    if let crate::place_table::Where::LocalOnly(feature) = rule
        && !crate::place::allowed_at(rule, app.active_place())
    {
        app.warn(crate::place::not_available(app.lang(), feature));
        return close(app);
    }
    let repo = super::start_folder(app);
    super::reveal(app);
    match &mut app.ai.board {
        Some(tab) if tab.repo == repo => {
            tab.read(true);
        }
        slot => *slot = Some(BoardTab::new(repo)),
    }
    let anchor = Anchor::of(app);
    if let Some(tab) = &mut app.ai.board {
        tab.anchor = Some(anchor);
    }
    app.dirty = true;
}

/// The view is on screen: the panel shows and has not moved on since the view opened.
pub fn shown(app: &App) -> bool {
    app.ai.visible && app.ai.board.as_ref().is_some_and(|t| !t.stale(app))
}

/// Drops a view the panel moved on from (a new session, the picker, another tab, a close, a
/// restore): it never stays under what the panel shows now, and never takes its keys.
pub fn sync(app: &mut App) {
    if app.ai.board.as_ref().is_some_and(|t| t.stale(app)) {
        close(app);
    }
}

pub fn close(app: &mut App) {
    app.ai.board = None;
    app.dirty = true;
}

/// The ask notice: the open question as `from: text`, or `None` when none is open.
/// The text is data (SEC-O6): it is cut here and filtered by `ui::safe_text` when drawn.
pub fn set_ask(app: &mut App, text: Option<&str>) {
    if let Some(tab) = &mut app.ai.board {
        tab.ask = text.map(|t| t.chars().take(ASK_MAX).collect());
        app.dirty = true;
    }
}

/// UI tick: re-reads the board while the view is shown. True when it must be redrawn.
pub fn poll(app: &mut App, now: Instant) -> bool {
    sync(app);
    if app.is_remote() && app.ai.board.is_some() {
        // A view left over from before the window became remote reads nothing more.
        close(app);
        return true;
    }
    if !app.ai.visible {
        return false;
    }
    let Some(tab) = &mut app.ai.board else {
        return false;
    };
    if tab.polled.is_some_and(|t| now.duration_since(t) < POLL) {
        return false;
    }
    tab.polled = Some(now);
    tab.read(false)
}

/// Keys while the view is shown: Esc closes it, `a` answers the open question, the global keys
/// of `team.*` commands run them, the arrows,
/// page keys and home / end scroll; every other key is taken (the session behind it is not typed into).
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    sync(app);
    if !shown(app) {
        return false;
    }
    // The Agent pane (P2-13) takes the keys while it is open; Esc there goes back to the board.
    if super::agent_tab::handle_key(app, key) {
        return true;
    }
    // The team commands' global keys work here too (ctrl+f11, Team: Import Board, is what the
    // board's refusal notice asks for); other global keys stay swallowed, as before.
    if let Some(cmd) = crate::event_loop::chord_from_key(key, app.keyboard_enhanced)
        .and_then(|c| {
            app.keymap
                .command_for_in(vr_config::Context::Global, &c)
                .map(str::to_owned)
        })
        .filter(|c| c.starts_with("team."))
    {
        app.run_command(&cmd, crate::commands::CmdArgs::None);
        app.dirty = true;
        return true;
    }
    if key.code == KeyCode::Esc {
        close(app);
        return true;
    }
    // `a` answers the open question (the `team.answer` prompt, bound to its id).
    if key.code == KeyCode::Char('a')
        && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        && app.ai.board.as_ref().is_some_and(|t| t.ask.is_some())
    {
        app.run_command("team.answer", crate::commands::CmdArgs::None);
        app.dirty = true;
        return true;
    }
    if key.code == KeyCode::Enter {
        if !super::agent_tab::open_from_board(app) {
            let note = app.t("orch_agent.no_agent_row");
            app.info(note);
        }
        app.dirty = true;
        return true;
    }
    if let Some(tab) = &mut app.ai.board {
        let page = tab.page.get().max(1) as isize;
        match key.code {
            KeyCode::Up => tab.scroll_by(-1),
            KeyCode::Down => tab.scroll_by(1),
            KeyCode::PageUp => tab.scroll_by(-page),
            KeyCode::PageDown => tab.scroll_by(page),
            KeyCode::Home => tab.scroll_by(isize::MIN / 2),
            KeyCode::End => tab.scroll_by(isize::MAX / 2),
            KeyCode::Left => {
                tab.step_board(-1);
            }
            KeyCode::Right => {
                tab.step_board(1);
            }
            _ => {}
        }
    }
    app.dirty = true;
    true
}

/// The mouse over the view: the wheel scrolls, a click on the tab bar closes the view and is
/// then handled as a tab click (returns false), anything else is taken.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    sync(app);
    if !shown(app) {
        return false;
    }
    if matches!(ev.kind, MK::Down(_)) && ev.row == app.layout.ai.y {
        close(app);
        return false;
    }
    if super::agent_tab::handle_mouse(app, ev) {
        app.dirty = true;
        return true;
    }
    if let Some(tab) = &mut app.ai.board {
        match ev.kind {
            MK::ScrollUp => tab.scroll_by(-3),
            MK::ScrollDown => tab.scroll_by(3),
            _ => {}
        }
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.focus = Focus::Ai;
    }
    app.dirty = true;
    true
}

/// A repo with no team folder or board is the empty state, not an error.
fn unread(e: &crate::orch::store::StoreError) -> String {
    use crate::orch::store::StoreError as E;
    match e {
        E::NotADirectory(_) | E::NoBoard => NO_BOARD.to_string(),
        other => other.to_string(),
    }
}

const NO_BOARD: &str = "no board yet";
