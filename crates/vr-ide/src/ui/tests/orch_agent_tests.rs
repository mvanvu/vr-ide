//! The Agent view of the AI panel (P2-13): snapshots at 120x40 and 80x24 in both themes from the
//! recorded streams (`orch/testdata/streams`), state words, hostile stream text, keys, opening
//! from the Board and the command. Every test name starts with `orch_agent`.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::ai::agent_tab;
use crate::ai::board_tab::{self, BoardTab};
use crate::app::Focus;
use crate::app_tests::test_app;
use crate::orch::board_md;
use crate::orch::stream::{Tracker, tests::fixture_dir};
use crate::orch::tools::{AgentState, AgentView};

const ROOT: &str = "/home/user/DEV/vr-ide";
const TASKS: &str = include_str!("../../orch/testdata/02_tasks-p2.md");

fn view(handle: &str, task: &str, stream: &str, state: AgentState) -> AgentView {
    let mut t = Tracker::new("ai-dev-team:developer");
    let raw = std::fs::read_to_string(fixture_dir().join(stream)).unwrap();
    for l in raw.lines() {
        t.push_line(l);
    }
    AgentView {
        handle: handle.into(),
        task_id: task.into(),
        role: "developer",
        model: t.init.as_ref().map(|i| i.model.clone()).unwrap_or_default(),
        state,
        feed: t.feed(),
        cost_usd: t.outcome.as_ref().map(|o| o.total_cost_usd),
        usage: t.outcome.as_ref().map(|o| o.usage),
        turns: t.outcome.as_ref().map_or(0, |o| o.num_turns),
    }
}

fn app_with(views: Vec<AgentView>, theme: &str) -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.theme = theme.into();
    let board = board_md::parse(TASKS).unwrap();
    let mut tab = BoardTab::with_board(PathBuf::from(ROOT), board);
    tab.agents = views;
    app.ai.board = Some(tab);
    app.ai.visible = true;
    app.focus = Focus::Ai;
    agent_tab::show(&mut app);
    app
}

fn screen(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render(f, app)).unwrap();
    t
}

fn text(t: &Terminal<TestBackend>) -> String {
    let buf = t.backend().buffer();
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn key(app: &mut App, code: KeyCode) -> bool {
    board_tab::handle_key(app, &KeyEvent::new(code, KeyModifiers::NONE))
}

#[test]
fn orch_agent_snapshots_both_themes_and_sizes() {
    for theme in ["dark", "light"] {
        let mut app = app_with(
            vec![view("agent-1", "P2-13", "tool_use.jsonl", AgentState::Done)],
            theme,
        );
        for (w, h) in [(120, 40), (80, 24)] {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("orch_agent_{theme}_{w}x{h}"), t.backend());
        }
    }
}

#[test]
fn orch_agent_shows_identity_events_and_footer() {
    let mut app = app_with(
        vec![view("agent-1", "P2-13", "normal.jsonl", AgentState::Done)],
        "dark",
    );
    let shown = text(&screen(&mut app, 120, 40));
    for want in [
        "developer",
        "P2-13",
        "model claude-opus-4-1-20250805",
        "state done",
        "say ",
        "cost $",
        "3 turns",
    ] {
        assert!(shown.contains(want), "{want}\n{shown}");
    }
}

#[test]
fn orch_agent_state_words() {
    for (state, word) in [
        (AgentState::Running, "running"),
        (AgentState::Waiting, "waiting"),
        (AgentState::Done, "done"),
        (AgentState::Failed, "failed"),
        (AgentState::Stalled, "stalled"),
    ] {
        let mut app = app_with(vec![view("agent-1", "T1", "normal.jsonl", state)], "dark");
        let shown = text(&screen(&mut app, 100, 20));
        assert!(shown.contains(&format!("state {word}")), "{word}\n{shown}");
    }
}

#[test]
fn orch_agent_errors_and_missing_usage() {
    let mut v = view("agent-1", "T1", "error_result.jsonl", AgentState::Failed);
    assert!(
        v.feed
            .iter()
            .any(|f| f.kind == crate::orch::stream::FeedKind::Error)
    );
    v.cost_usd = None;
    v.usage = None;
    let mut app = app_with(vec![v], "dark");
    let shown = text(&screen(&mut app, 100, 20));
    assert!(shown.contains("error"), "{shown}");
    assert!(shown.contains("No usage reported yet"), "{shown}");
}

#[test]
fn orch_agent_hostile_stream_text_never_reaches_the_terminal() {
    for theme in ["dark", "light"] {
        let mut v = view("agent-1", "T1", "hostile.jsonl", AgentState::Running);
        // Fields the tracker does not clip are also drawn filtered.
        v.model = "m\x1b[2J\u{202e}".into();
        v.task_id = "T\x1b]52;c;ZXZpbA==\x07".into();
        let mut app = app_with(vec![v], theme);
        for (w, h) in [(120, 40), (80, 24)] {
            let t = screen(&mut app, w, h);
            let shown = text(&t);
            for c in ['\x1b', '\x07', '\u{202e}', '\u{9b}', '\r'] {
                assert!(!shown.contains(c), "raw {c:?} reached the screen\n{shown}");
            }
            assert!(shown.contains("^["), "{shown}");
            insta::assert_snapshot!(format!("orch_agent_hostile_{theme}_{w}x{h}"), t.backend());
        }
    }
}

#[test]
fn orch_agent_empty_and_missing_agent() {
    let mut app = app_with(vec![], "dark");
    assert!(text(&screen(&mut app, 100, 20)).contains("No agent has been started"));
    agent_tab::set_views(
        &mut app,
        vec![view("agent-1", "T1", "normal.jsonl", AgentState::Done)],
    );
    // The pane takes the only agent (P2-20); the arrows stay on it.
    assert!(key(&mut app, KeyCode::Right));
    assert!(text(&screen(&mut app, 100, 20)).contains("1/1"));
    agent_tab::set_views(&mut app, vec![]);
    assert!(text(&screen(&mut app, 100, 20)).contains("No agent has been started"));
}

#[test]
fn orch_agent_enter_on_the_board_opens_the_running_agent() {
    let board = board_md::parse(TASKS).unwrap();
    let first = board.rows[0].id.clone();
    let second = board.rows[1].id.clone();
    let mut app = app_with(
        vec![
            view("agent-1", &first, "normal.jsonl", AgentState::Done),
            view("agent-2", &second, "tool_use.jsonl", AgentState::Running),
        ],
        "dark",
    );
    app.ai.board.as_mut().unwrap().agent = None;
    assert!(key(&mut app, KeyCode::Enter));
    assert_eq!(
        app.ai
            .board
            .as_ref()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .handle,
        "agent-2"
    );
    // Left / Right cycle, Esc goes back to the board, Esc again closes it.
    assert!(key(&mut app, KeyCode::Right));
    assert_eq!(
        app.ai
            .board
            .as_ref()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .handle,
        "agent-1"
    );
    assert!(key(&mut app, KeyCode::Esc));
    assert!(app.ai.board.as_ref().unwrap().agent.is_none());
    assert!(text(&screen(&mut app, 100, 20)).contains("Team board"));
    assert!(key(&mut app, KeyCode::Esc));
    assert!(app.ai.board.is_none());
}

#[test]
fn orch_agent_enter_without_an_agent_changes_nothing() {
    let mut app = app_with(vec![], "dark");
    app.ai.board.as_mut().unwrap().agent = None;
    assert!(key(&mut app, KeyCode::Enter));
    assert!(app.ai.board.as_ref().unwrap().agent.is_none());
    assert!(
        app.notices
            .iter()
            .any(|n| n.text.contains("No agent is running")),
        "one short notice"
    );
}

#[test]
fn orch_agent_narrow_header_keeps_the_task_id() {
    let mut app = app_with(
        vec![view(
            "agent-1",
            "P2-13",
            "normal.jsonl",
            AgentState::Running,
        )],
        "dark",
    );
    assert!(text(&screen(&mut app, 80, 24)).contains("P2-13"));
}

#[test]
fn orch_agent_scroll_goes_back_in_time_and_stops() {
    let mut app = app_with(
        vec![view("agent-1", "T1", "tool_use.jsonl", AgentState::Running)],
        "dark",
    );
    screen(&mut app, 80, 6);
    let back = |app: &App| app.ai.board.as_ref().unwrap().agent.as_ref().unwrap().back;
    assert_eq!(back(&app), 0);
    key(&mut app, KeyCode::Up);
    let n = back(&app);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::End);
    assert_eq!(back(&app), 0, "End is the tail; {n}");
    assert!(key(&mut app, KeyCode::Char('x')), "keys are taken");
}

#[test]
fn orch_agent_steps_aside_with_the_board() {
    let mut app = app_with(
        vec![view("agent-1", "T1", "normal.jsonl", AgentState::Done)],
        "dark",
    );
    assert!(board_tab::shown(&app));
    board_tab::close(&mut app);
    assert!(!board_tab::shown(&app));
    assert!(!key(&mut app, KeyCode::Right));
}

#[test]
fn orch_agent_command_is_registered() {
    assert!(crate::commands::find("team.agent").is_some());
}

#[test]
fn orch_agent_palette_command_picks_the_running_worker_once_views_arrive() {
    // P2-20: the command opens a fresh board whose views are still empty (the tick fills them);
    // the pane must not stay on "no longer listed" once a running worker is reported.
    let mut app = app_with(vec![], "dark");
    assert_eq!(
        app.ai
            .board
            .as_ref()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .handle,
        ""
    );
    agent_tab::set_views(
        &mut app,
        vec![
            view("agent-1", "T1", "normal.jsonl", AgentState::Done),
            view("agent-2", "T2", "tool_use.jsonl", AgentState::Running),
        ],
    );
    let handle = &app
        .ai
        .board
        .as_ref()
        .unwrap()
        .agent
        .as_ref()
        .unwrap()
        .handle;
    assert_eq!(handle, "agent-2");
    assert!(!text(&screen(&mut app, 100, 20)).contains("no longer listed"));
}

#[test]
fn orch_agent_palette_command_falls_back_to_the_first_worker_when_none_runs() {
    // P2-20 review: like `show()`, a pane opened before the views arrive takes the first agent
    // when every worker is done.
    let mut app = app_with(vec![], "dark");
    agent_tab::set_views(
        &mut app,
        vec![
            view("agent-1", "T1", "normal.jsonl", AgentState::Done),
            view("agent-2", "T2", "tool_use.jsonl", AgentState::Done),
        ],
    );
    let handle = &app
        .ai
        .board
        .as_ref()
        .unwrap()
        .agent
        .as_ref()
        .unwrap()
        .handle;
    assert_eq!(handle, "agent-1");
    assert!(!text(&screen(&mut app, 100, 20)).contains("no longer listed"));
}
