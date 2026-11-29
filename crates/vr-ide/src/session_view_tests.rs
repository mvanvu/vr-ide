//! P2-15 (AC-O9): the team Board / Agent view in the session file: kind and task ID only,
//! local windows only, a missing board or task gives the Board and one notice.

use std::path::PathBuf;
use std::time::Duration;

use vr_config::{Keymap, Settings};

use crate::ai::agent_tab::AgentPane;
use crate::ai::board_tab;
use crate::app::App;
use crate::clipboard::MemoryClipboard;
use crate::session::{self, RemoteSection, SESSION_FILE, Session, TeamView};
use crate::workspace::Workspace;

const FIXTURE: &str = include_str!("orch/testdata/02_tasks-p2.md");

struct Tree {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    state: PathBuf,
}

fn tree(with_board: bool) -> Tree {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let repo = base.join("repo");
    let ws = repo.join(".ai-dev-team/workspace");
    std::fs::create_dir_all(&ws).unwrap();
    if with_board {
        std::fs::write(ws.join("02_tasks.md"), FIXTURE).unwrap();
    }
    Tree {
        _dir: d,
        repo,
        state: base.join("state"),
    }
}

fn launch(t: &Tree) -> App {
    let mut started = session::start(&t.state);
    if started.workspace.is_empty() {
        started.workspace = Workspace::single(t.repo.clone());
    }
    let mut app = App::with_workspace(
        started.workspace,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    session::restore(&mut app, started.restore);
    crate::ai::restore::from_session(&mut app);
    app
}

fn quit(mut app: App) {
    session::save_on_quit(&mut app);
    crate::commands::terminal::shutdown(&mut app);
}

fn saved(t: &Tree) -> String {
    std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap()
}

fn first_task(app: &App) -> String {
    app.ai.board.as_ref().unwrap().board.as_ref().unwrap().rows[0]
        .id
        .clone()
}

fn texts(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

#[test]
fn session_view_board_round_trips_with_kind_only() {
    let t = tree(true);
    let mut app = launch(&t);
    board_tab::show(&mut app);
    quit(app);
    let body = saved(&t);
    assert!(body.contains("kind = \"board\""), "{body}");
    assert!(!body.contains("task ="), "{body}");
    let app = launch(&t);
    assert!(board_tab::shown(&app));
    assert!(app.ai.board.as_ref().unwrap().agent.is_none());
    assert!(texts(&app).is_empty(), "{:?}", texts(&app));
}

#[test]
fn session_view_agent_round_trips_with_task_id_only() {
    let t = tree(true);
    let mut app = launch(&t);
    board_tab::show(&mut app);
    let id = first_task(&app);
    app.ai.board.as_mut().unwrap().agent = Some(AgentPane {
        task: id.clone(),
        ..Default::default()
    });
    quit(app);
    let body = saved(&t);
    assert!(body.contains("kind = \"agent\""), "{body}");
    assert!(body.contains(&format!("task = \"{id}\"")), "{body}");
    // Only the kind and the task ID: no handle, no board text, no token.
    let view = body.split("[view]").nth(1).unwrap();
    assert_eq!(
        view.lines().filter(|l| l.contains('=')).count(),
        2,
        "{view}"
    );
    let app = launch(&t);
    let pane = app.ai.board.as_ref().unwrap().agent.as_ref().unwrap();
    assert_eq!(pane.task, id);
    assert!(texts(&app).is_empty(), "{:?}", texts(&app));
}

#[test]
fn session_view_missing_task_opens_the_board_with_one_notice() {
    let t = tree(true);
    std::fs::create_dir_all(&t.state).unwrap();
    session::create_private_dir_for_tests(&t.state);
    let body = format!(
        "roots = [\"{}\"]\n[view]\nkind = \"agent\"\ntask = \"NO-SUCH-TASK\"\n",
        t.repo.display()
    );
    std::fs::write(t.state.join(SESSION_FILE), body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        t.state.join(SESSION_FILE),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let app = launch(&t);
    assert!(board_tab::shown(&app));
    assert!(app.ai.board.as_ref().unwrap().agent.is_none());
    let notes = texts(&app);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("team view"), "{notes:?}");
}

#[test]
fn session_view_missing_board_opens_the_board_with_one_notice() {
    let t = tree(false);
    let mut app = launch(&t);
    board_tab::show(&mut app);
    quit(app);
    let app = launch(&t);
    assert!(board_tab::shown(&app));
    assert_eq!(texts(&app).len(), 1, "{:?}", texts(&app));
}

#[test]
fn session_view_remote_section_never_keeps_a_view() {
    let s = Session {
        remote: Some(RemoteSection {
            host: "user@example.com".into(),
            folders: vec![PathBuf::from("/home/bob/proj")],
        }),
        view: Some(TeamView {
            kind: "agent".into(),
            task: "P2-1".into(),
        }),
        ..Default::default()
    };
    assert!(session::sanitize(s).view.is_none());
}

#[test]
fn session_view_hostile_values_are_dropped_and_old_files_load() {
    let bad = |kind: &str, task: &str| {
        session::sanitize(Session {
            view: Some(TeamView {
                kind: kind.into(),
                task: task.into(),
            }),
            ..Default::default()
        })
        .view
    };
    assert!(bad("agent", "/etc/passwd").is_none());
    assert!(bad("agent", "a\u{1b}[31m").is_none());
    assert!(bad("agent", &"x".repeat(500)).is_none());
    assert!(bad("terminal", "P2-1").is_none());
    // A board view carries no task, whatever the file says.
    assert_eq!(bad("board", "P2-1").unwrap().task, "");
    // A file written before the field existed still loads.
    let old: Session = toml::from_str("roots = []\nactive_tab = 0\n").unwrap();
    assert!(old.view.is_none());
}
