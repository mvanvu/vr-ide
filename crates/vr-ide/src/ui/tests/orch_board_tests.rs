//! The Board view of the AI panel (P2-11): snapshots at 120x40 and 80x24 in both themes from the
//! P2 fixture board, hostile cells, state counts, refresh on a changed file, keys, and the
//! local-only command. Every test name starts with `orch_board`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::ai::board_tab::{self, BoardTab};
use crate::app::Focus;
use crate::app_tests::test_app;
use crate::orch::board::{Board, Row, Status};
use crate::orch::board_md;

const FIXTURE: &str = include_str!("../../orch/testdata/02_tasks-p2.md");
const ROOT: &str = "/home/user/DEV/vr-ide";

fn fixture() -> Board {
    board_md::parse(FIXTURE).expect("fixture parses")
}

fn app_with(board: Board, theme: &str) -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.theme = theme.into();
    app.ai.board = Some(BoardTab::with_board(PathBuf::from(ROOT), board));
    app.ai.visible = true;
    app.focus = Focus::Ai;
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

#[test]
fn orch_board_snapshots_both_themes_and_sizes() {
    for theme in ["dark", "light"] {
        let mut app = app_with(fixture(), theme);
        for (w, h) in [(120, 40), (80, 24)] {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("orch_board_{theme}_{w}x{h}"), t.backend());
        }
    }
}

#[test]
fn orch_board_state_counts_match_the_rows() {
    let board = fixture();
    let (by_state, unknown) = crate::ui::orch_board::counts(&board.rows);
    let total: usize = by_state.iter().map(|(_, n)| n).sum::<usize>() + unknown;
    assert_eq!(total, board.rows.len());
    let queued = board
        .rows
        .iter()
        .filter(|r| r.status_kind() == Some(Status::Queued))
        .count();
    assert_eq!(
        by_state
            .iter()
            .find(|(s, _)| *s == Status::Queued)
            .map_or(0, |(_, n)| *n),
        queued
    );
    let mut app = app_with(board, "dark");
    let shown = text(&screen(&mut app, 120, 40));
    assert!(shown.contains(&format!("queued {queued}")), "{shown}");
}

fn hostile() -> Board {
    let mut b = fixture();
    b.rows.truncate(2);
    b.rows.push(Row {
        id: "X1".into(),
        task: "\u{202e}rtl \x1b[2J\x07\x1b]52;c;ZXZpbA==".into(),
        owner: "\x1b[31mfe".into(),
        status: "done\x1b[0m".into(),
        rounds: 1,
        ..Row::default()
    });
    b
}

#[test]
fn orch_board_hostile_cells_render_escaped() {
    let mut app = app_with(hostile(), "dark");
    if let Some(t) = &mut app.ai.board {
        t.ask = Some("run \x1b[2J now\n\u{9b}31m".into());
    }
    let t = screen(&mut app, 120, 40);
    let shown = text(&t);
    for c in ['\x1b', '\x07', '\u{202e}', '\u{9b}'] {
        assert!(!shown.contains(c), "raw {c:?} reached the screen");
    }
    assert!(shown.contains("^[[2J"), "{shown}");
    assert!(shown.contains("<U+202E>"), "{shown}");
}

#[test]
fn orch_board_long_task_is_truncated_not_wrapped() {
    let mut b = fixture();
    b.rows.truncate(1);
    b.rows[0].task = "word ".repeat(80);
    let mut app = app_with(b, "dark");
    let t = screen(&mut app, 80, 24);
    assert!(text(&t).contains('…'));
}

#[test]
fn orch_board_ask_notice_shows_the_question_or_the_placeholder() {
    let mut app = app_with(fixture(), "dark");
    assert!(text(&screen(&mut app, 120, 40)).contains("No pending question"));
    board_tab::set_ask(&mut app, Some("Which account should P2-12a use?"));
    assert!(text(&screen(&mut app, 120, 40)).contains("? Which account should P2-12a use?"));
    board_tab::set_ask(&mut app, None);
    assert!(text(&screen(&mut app, 120, 40)).contains("No pending question"));
}

/// P2-17 (USER-2): the open question renders in the attention colour of each theme, on one
/// line, with `a answers` in the keys line; the frame is the same buffer the window and --tui
/// draw.
#[test]
fn orch_board_team_ask_line_in_light_and_dark() {
    for theme in ["dark", "light"] {
        let mut app = app_with(fixture(), theme);
        board_tab::set_ask(&mut app, Some("leader: deploy\nnow?"));
        // Wide enough for the keys line beside the title.
        let t = screen(&mut app, 200, 40);
        let shown = text(&t);
        // A line break in the question is shown, not followed.
        assert!(shown.contains("? leader: deploy^Jnow?"), "{theme}: {shown}");
        assert!(shown.contains("a answers"), "{theme}: {shown}");
        let want = crate::theme::Theme::named(theme).unwrap().attention.fg;
        let buf = t.backend().buffer();
        let (x, y) = (0..buf.area.height)
            .find_map(|y| {
                let row: String = (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect();
                row.find("? leader")
                    .map(|i| (row[..i].chars().count() as u16, y))
            })
            .expect("the ask line");
        assert_eq!(buf[(x, y)].fg, want.unwrap_or_default(), "{theme}");
    }
}

#[test]
fn orch_board_scroll_keys_and_esc() {
    let mut app = app_with(fixture(), "dark");
    screen(&mut app, 80, 12);
    let key =
        |app: &mut App, code| board_tab::handle_key(app, &KeyEvent::new(code, KeyModifiers::NONE));
    assert!(key(&mut app, KeyCode::Down));
    assert_eq!(app.ai.board.as_ref().unwrap().scroll, 1);
    assert!(key(&mut app, KeyCode::End));
    let last = app.ai.board.as_ref().unwrap().scroll;
    assert!(last > 1);
    assert!(key(&mut app, KeyCode::Down));
    assert_eq!(
        app.ai.board.as_ref().unwrap().scroll,
        last,
        "stops at the end"
    );
    assert!(key(&mut app, KeyCode::Home));
    assert_eq!(app.ai.board.as_ref().unwrap().scroll, 0);
    // Any other key is taken, never typed into the session behind.
    assert!(key(&mut app, KeyCode::Char('x')));
    assert!(key(&mut app, KeyCode::Esc));
    assert!(app.ai.board.is_none());
    assert!(!key(&mut app, KeyCode::Char('x')));
}

fn repo_with_board(md: &str) -> tempfile::TempDir {
    repo_with_board_in(crate::orch::STATE_DIR, md)
}

fn repo_with_board_in(state: &str, md: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join(state).join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("02_tasks.md"), md).unwrap();
    dir
}

const SMALL: &str = "# Board\n\n| ID | Task | Owner | Status | Rounds |\n|---|---|---|---|---|\n| A1 | first | fe | queued | 0 |\n";

#[test]
fn orch_board_reads_the_store_and_refreshes_when_the_file_changes() {
    let dir = repo_with_board(SMALL);
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    let rows = |app: &App| {
        app.ai
            .board
            .as_ref()
            .unwrap()
            .board
            .as_ref()
            .map(|b| b.rows.len())
    };
    assert_eq!(rows(&app), Some(1));
    // Not re-read inside the poll interval; re-read after it, and only a change redraws.
    let md = dir.path().join(".ai-dev-team/workspace/02_tasks.md");
    std::fs::write(&md, format!("{SMALL}| A2 | second | fe | done | 1 |\n")).unwrap();
    let t0 = Instant::now();
    assert!(board_tab::poll(&mut app, t0));
    assert_eq!(rows(&app), Some(2));
    std::fs::write(&md, format!("{SMALL}| A2 | second | fe | review | 1 |\n")).unwrap();
    assert!(!board_tab::poll(&mut app, t0 + Duration::from_millis(200)));
    assert_eq!(rows(&app), Some(2));
    app.dirty = false;
    assert!(board_tab::poll(&mut app, t0 + Duration::from_secs(2)));
    let status = app.ai.board.as_ref().unwrap().board.as_ref().unwrap().rows[1]
        .status
        .clone();
    assert_eq!(status, "review");
    // Unchanged file: no redraw.
    assert!(!board_tab::poll(&mut app, t0 + Duration::from_secs(4)));
}

#[test]
fn orch_board_missing_board_shows_the_empty_state_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    let t = screen(&mut app, 80, 24);
    assert!(text(&t).contains("No task board found"), "{}", text(&t));
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn orch_board_command_opens_the_view_in_a_local_window() {
    let dir = repo_with_board(SMALL);
    let (mut app, _) = test_app(dir.path());
    assert!(crate::commands::find("team.board").is_some());
    assert!(app.run_command("team.board", crate::commands::CmdArgs::None));
    assert!(app.ai.visible);
    assert_eq!(app.focus, Focus::Ai);
    let t = screen(&mut app, 80, 24);
    assert!(text(&t).contains("first"), "{}", text(&t));
    assert!(text(&t).contains("Team board"));
}

#[test]
fn orch_board_columns_drop_the_owner_when_narrow() {
    let rows = fixture().rows;
    assert!(crate::ui::orch_board::columns(&rows, 120, 11).owner > 0);
    let narrow = crate::ui::orch_board::columns(&rows, 40, 11);
    assert_eq!(narrow.owner, 0);
    assert!(narrow.task >= 12);
}

fn first_task(app: &App) -> String {
    app.ai.board.as_ref().unwrap().board.as_ref().unwrap().rows[0]
        .task
        .clone()
}

#[test]
fn orch_board_reads_the_state_folder_when_it_exists() {
    let dir = repo_with_board_in(crate::orch::STATE_DIR, SMALL);
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    assert_eq!(first_task(&app), "first");
}

#[test]
fn orch_board_falls_back_to_the_legacy_folder_without_the_state_folder() {
    let dir = repo_with_board_in(crate::orch::LEGACY_STATE_DIR, SMALL);
    assert!(!dir.path().join(crate::orch::STATE_DIR).exists());
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    assert_eq!(first_task(&app), "first");
    // Still read only: no `.ai-dev-team/` appeared.
    assert!(!dir.path().join(crate::orch::STATE_DIR).exists());
}

#[test]
fn orch_board_state_folder_wins_over_the_legacy_folder() {
    let dir = repo_with_board_in(crate::orch::STATE_DIR, SMALL);
    let legacy = dir
        .path()
        .join(crate::orch::LEGACY_STATE_DIR)
        .join("workspace");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("02_tasks.md"), SMALL.replace("first", "old")).unwrap();
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    assert_eq!(first_task(&app), "first");
}

fn fake_session(app: &mut App, tool: &str) {
    use crate::ai::AiSession;
    use crate::ai::spawn::StartMode;
    use crate::commands::terminal::TermTab;
    use vr_term::{Grid, TermStatus};
    app.ai.sessions.push(AiSession::new(
        TermTab::fake(Grid::default(), tool, TermStatus::Running),
        tool,
        None,
        PathBuf::from(ROOT),
        StartMode::New,
    ));
}

fn open_board(app: &mut App, dir: &Path) {
    let _ = dir;
    app.ai.visible = true;
    board_tab::show(app);
    assert!(board_tab::shown(app));
}

#[test]
fn orch_board_steps_aside_for_ai_new_and_the_picker_gets_its_keys() {
    let dir = repo_with_board(SMALL);
    let (mut app, _) = test_app(dir.path());
    fake_session(&mut app, "claude");
    open_board(&mut app, dir.path());
    assert!(app.run_command("ai.new", crate::commands::CmdArgs::None));
    assert!(app.ai.board.is_none());
    assert!(app.ai.picker_active());
    // The picker is drawn, not the board.
    let shown = text(&screen(&mut app, 120, 40));
    assert!(!shown.contains("Team board"), "{shown}");
}

#[test]
fn orch_board_steps_aside_for_next_and_previous_tab() {
    for cmd in ["ai.next", "ai.prev"] {
        let dir = repo_with_board(SMALL);
        let (mut app, _) = test_app(dir.path());
        fake_session(&mut app, "claude");
        fake_session(&mut app, "codex");
        open_board(&mut app, dir.path());
        assert!(app.run_command(cmd, crate::commands::CmdArgs::None));
        assert!(app.ai.board.is_none(), "{cmd}");
    }
}

#[test]
fn orch_board_steps_aside_when_the_panel_moves_on_by_any_other_path() {
    let dir = repo_with_board(SMALL);
    let (mut app, _) = test_app(dir.path());
    fake_session(&mut app, "claude");
    fake_session(&mut app, "codex");
    open_board(&mut app, dir.path());
    // A tab-bar click, a switch or a restore changes the active tab without a command.
    app.ai.active = 1;
    assert!(!board_tab::shown(&app));
    let t = screen(&mut app, 120, 40);
    assert!(app.ai.board.is_none());
    assert!(!text(&t).contains("Team board"));
    // The next key is the session's, not swallowed.
    open_board(&mut app, dir.path());
    crate::ai::open_picker(&mut app);
    assert!(!board_tab::shown(&app));
    board_tab::sync(&mut app);
    assert!(app.ai.board.is_none());
    assert!(app.ai.picker_active());
}

#[test]
fn orch_board_status_column_fits_the_state_word_not_the_note() {
    let mut b = fixture();
    b.rows.truncate(1);
    b.rows[0].status = "in progress (R1, R3, round 2)".into();
    let mut app = app_with(b, "dark");
    let shown = text(&screen(&mut app, 120, 40));
    assert!(shown.contains("in progress"), "{shown}");
    assert!(!shown.contains("(R1"), "{shown}");
}

#[test]
fn orch_board_poll_skips_the_read_while_the_files_are_unchanged() {
    let dir = repo_with_board(SMALL);
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    board_tab::show(&mut app);
    let t0 = Instant::now();
    assert!(!board_tab::poll(&mut app, t0));
    // A change in size is seen at the next due poll.
    let md = dir.path().join(".ai-dev-team/workspace/02_tasks.md");
    std::fs::write(&md, format!("{SMALL}| A2 | second | fe | done | 1 |\n")).unwrap();
    assert!(board_tab::poll(&mut app, t0 + Duration::from_secs(2)));
}

#[test]
fn orch_board_shows_a_feature_board_and_steps_through_several() {
    // QC D2: a project with only `02_tasks-<feature>.md` shows that board; with several, the
    // header names the one shown and ←/→ step through them.
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join(".ai-dev-team/workspace");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("02_tasks-ops.md"),
        SMALL.replace("first", "ops task"),
    )
    .unwrap();
    let (mut app, _) = test_app(dir.path());
    app.ai.visible = true;
    app.focus = Focus::Ai;
    board_tab::show(&mut app);
    let tab = app.ai.board.as_ref().unwrap();
    assert_eq!(tab.feature, "ops");
    let t = screen(&mut app, 140, 24);
    assert!(text(&t).contains("ops task"), "{}", text(&t));
    assert!(text(&t).contains("Team board · ops"), "{}", text(&t));
    assert!(!text(&t).contains("(1/1)"), "one board: no chooser");
    // A second board appears: the view keeps ops and offers ←/→.
    std::fs::write(
        ws.join("02_tasks-demo.md"),
        SMALL.replace("first", "demo task"),
    )
    .unwrap();
    board_tab::poll(&mut app, Instant::now());
    let tab = app.ai.board.as_ref().unwrap();
    assert_eq!(tab.features, ["demo", "ops"]);
    assert_eq!(tab.feature, "ops");
    let t = screen(&mut app, 140, 24);
    assert!(text(&t).contains("ops (2/2)"), "{}", text(&t));
    assert_eq!(
        app.t("orch_board.hint_boards"),
        "Esc closes · ↑↓ scroll · ←→ board"
    );
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    assert!(board_tab::handle_key(&mut app, &right));
    let t = screen(&mut app, 140, 24);
    assert!(text(&t).contains("demo task"), "{}", text(&t));
    assert!(text(&t).contains("demo (1/2)"), "{}", text(&t));
    // A main board is preferred when the view opens fresh.
    std::fs::write(ws.join("02_tasks.md"), SMALL.replace("first", "main task")).unwrap();
    board_tab::close(&mut app);
    board_tab::show(&mut app);
    assert_eq!(app.ai.board.as_ref().unwrap().feature, "main");
    // Nothing was written: a viewer imports nothing.
    assert!(!ws.join("board-ops.json").exists());
}
