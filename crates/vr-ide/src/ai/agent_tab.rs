//! The Agent view of the AI panel (P2-13, AC-O8): one worker's stream (role, task, model, state,
//! the last events, a cost footer), drawn by `ui::orch_agent`.
//!
//! It is a pane of the Board view, not a second view: it lives in [`BoardTab::agent`], so the
//! anchoring of P2-11 (the view steps aside for a new session, the picker, another tab) and the
//! local-only rule of the place table (`team.agent`, SEC-O13) cover it with no new hook in the
//! panel. Esc closes the pane (the board shows again), Esc again closes the board.
//!
//! Opening: `Enter` on the Board opens the first running agent whose task is on a row at or
//! below the first drawn row (else the first agent of those rows); the palette command
//! `Team: Show Agent` opens the board on the first running agent. Left / Right (or Tab) go to
//! the next / previous agent; Up / Down / page keys / Home / End scroll the feed (End is the
//! tail, the default). No new key binding is needed.
//!
//! Data: [`set_views`] is how the orchestrator side pushes [`AgentView`]s (bounded,
//! display-safe copies made by `ToolEnv::agent_views`); the UI never touches a run. Every text in
//! a view went through `stream::display_line` and is filtered again when drawn (SEC-O6).

use crossterm::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind as MK};

use super::board_tab::{self, BoardTab};
use crate::app::App;
use crate::orch::tools::{AgentState, AgentView};

/// Agents kept in the view (the orchestrator forgets old finished ones too).
const MAX_VIEWS: usize = 64;

#[derive(Debug, Default)]
pub struct AgentPane {
    /// The agent shown, by handle; empty while there is none.
    pub handle: String,
    /// Lines scrolled up from the tail (0 follows the newest event).
    pub back: usize,
    /// The task the pane was restored on (P2-15) while no agent is listed yet.
    pub task: String,
    pub(crate) page: std::cell::Cell<usize>,
}

impl AgentPane {
    pub fn of(handle: &str) -> AgentPane {
        AgentPane {
            handle: handle.to_owned(),
            ..AgentPane::default()
        }
    }
}

/// The agents the orchestrator side reported, replacing the last list; redraws on a change.
pub fn set_views(app: &mut App, mut views: Vec<AgentView>) {
    views.truncate(MAX_VIEWS);
    if let Some(tab) = &mut app.ai.board
        && tab.agents != views
    {
        tab.agents = views;
        // `Team: Show Agent` opens a fresh board whose views arrive on the next tick: a pane
        // that named no agent yet takes the first running one, else the first (as `show()`).
        // A pane restored on a task (P2-15) only takes an agent of that task.
        if let Some(pane) = tab.agent.as_mut()
            && pane.handle.is_empty()
            && let Some(handle) = pick(&tab.agents, &pane.task)
        {
            pane.handle = handle;
        }
        app.dirty = true;
    }
}

fn running(v: &AgentView) -> bool {
    matches!(v.state, AgentState::Running | AgentState::Waiting)
}

/// The first running agent, else the first; only agents of `task` when it is not empty.
fn pick(agents: &[AgentView], task: &str) -> Option<String> {
    let mut of_task = agents
        .iter()
        .filter(|v| task.is_empty() || v.task_id == task);
    of_task
        .clone()
        .find(|v| running(v))
        .or_else(|| of_task.next())
        .map(|v| v.handle.clone())
}

/// `Team: Show Agent`: the board with the Agent pane on the first running agent (else the first).
pub fn show(app: &mut App) {
    if !board_tab::shown(app) {
        board_tab::show(app);
    }
    if let Some(tab) = &mut app.ai.board {
        let handle = pick(&tab.agents, "").unwrap_or_default();
        tab.agent = Some(AgentPane::of(&handle));
    }
    app.dirty = true;
}

impl BoardTab {
    /// The agent of the first board row (from the first drawn one) that has one, running first.
    fn row_agent(&self) -> Option<String> {
        let rows = &self.board.as_ref()?.rows;
        let mut first = None;
        for row in rows.iter().skip(self.scroll) {
            let mut of_row = self.agents.iter().filter(|v| v.task_id == row.id);
            if let Some(v) = of_row.clone().find(|v| running(v)) {
                return Some(v.handle.clone());
            }
            if first.is_none() {
                first = of_row.next().map(|v| v.handle.clone());
            }
        }
        first
    }
}

/// Enter on the Board: opens the Agent pane on a row's agent; false when no row has one.
pub fn open_from_board(app: &mut App) -> bool {
    let Some(tab) = &mut app.ai.board else {
        return false;
    };
    let Some(handle) = tab.row_agent() else {
        return false;
    };
    tab.agent = Some(AgentPane::of(&handle));
    app.dirty = true;
    true
}

/// The agent the pane shows, if it is still in the list.
pub fn current(tab: &BoardTab) -> Option<&AgentView> {
    let pane = tab.agent.as_ref()?;
    tab.agents.iter().find(|v| v.handle == pane.handle)
}

fn cycle(tab: &mut BoardTab, forward: bool) {
    let n = tab.agents.len();
    let Some(pane) = &mut tab.agent else { return };
    if n == 0 {
        return;
    }
    let at = tab.agents.iter().position(|v| v.handle == pane.handle);
    let next = match (at, forward) {
        (None, _) => 0,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    pane.handle = tab.agents[next].handle.clone();
    pane.back = 0;
}

fn scroll(tab: &mut BoardTab, delta: isize) {
    let feed = current(tab).map_or(0, |v| v.feed.len());
    if let Some(p) = &mut tab.agent {
        let max = feed.saturating_sub(p.page.get().max(1));
        // `back` counts from the tail: Up goes back in time.
        p.back = p.back.saturating_add_signed(-delta).min(max);
    }
}

/// Keys while the pane is open (called by the Board's key handler); always taken.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    let Some(tab) = &mut app.ai.board else {
        return false;
    };
    if tab.agent.is_none() {
        return false;
    }
    if key.code == KeyCode::Esc {
        tab.agent = None;
    } else {
        let page = tab.agent.as_ref().map_or(1, |p| p.page.get().max(1)) as isize;
        match key.code {
            KeyCode::Right | KeyCode::Tab => cycle(tab, true),
            KeyCode::Left | KeyCode::BackTab => cycle(tab, false),
            KeyCode::Up => scroll(tab, -1),
            KeyCode::Down => scroll(tab, 1),
            KeyCode::PageUp => scroll(tab, -page),
            KeyCode::PageDown => scroll(tab, page),
            KeyCode::Home => scroll(tab, isize::MIN / 2),
            KeyCode::End => scroll(tab, isize::MAX / 2),
            _ => {}
        }
    }
    app.dirty = true;
    true
}

/// The wheel over the pane; true when the pane is open and took the event.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    let Some(tab) = &mut app.ai.board else {
        return false;
    };
    if tab.agent.is_none() {
        return false;
    }
    match ev.kind {
        MK::ScrollUp => scroll(tab, -3),
        MK::ScrollDown => scroll(tab, 3),
        _ => {}
    }
    true
}
