//! P2-15 (AC-O9): the team Board / Agent view in the session file: kind and task ID only,
//! local windows only, a missing board or task gives the Board and one notice.

use std::path::PathBuf;
use std::time::Duration;

use vr_config::{Keymap, Settings};

use crate::ai::agent_tab::{self, AgentPane};
use crate::ai::board_tab;
use crate::app::App;
use crate::clipboard::MemoryClipboard;
use crate::orch::tools::{AgentState, AgentView};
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

/// A "team view gone" or "team board not available" notice (an active SSH place adds notices of
/// its own about the AI tools).
fn view_notice(app: &App) -> bool {
    texts(app)
        .iter()
        .any(|t| t.contains("team view") || t.contains("team board"))
}

/// S8b: the team commands are refused while an SSH place is active, but session restore reopens
/// the saved Board / Agent view whatever place is active: no "view gone" notice, and the view is
/// kept for the next save.
#[test]
fn session_view_restore_keeps_the_view_while_an_ssh_place_is_active() {
    let t = tree(true);
    let mut app = launch(&t);
    board_tab::show(&mut app);
    let id = first_task(&app);
    board_tab::close(&mut app);
    assert!(!board_tab::shown(&app));
    let server = app.places.test_add("bob@devbox");
    let doc = t.repo.join("a.txt");
    std::fs::write(&doc, "x\n").unwrap();
    app.open_path(&doc).unwrap();
    let a = app.active;
    app.views[a].place = server;
    app.focus = crate::app::Focus::Editor;
    assert_eq!(app.active_place(), server);
    let board = TeamView {
        kind: session::VIEW_BOARD.into(),
        task: String::new(),
    };
    crate::ai::restore::restore_view(&mut app, &board);
    assert!(board_tab::shown(&app), "{:?}", texts(&app));
    assert!(!view_notice(&app), "{:?}", texts(&app));
    assert_eq!(crate::ai::restore::capture_view(&app), Some(board));
    let agent = TeamView {
        kind: session::VIEW_AGENT.into(),
        task: id,
    };
    crate::ai::restore::restore_view(&mut app, &agent);
    assert!(!view_notice(&app), "{:?}", texts(&app));
    assert_eq!(crate::ai::restore::capture_view(&app), Some(agent));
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

fn agent_view(handle: &str, task: &str, state: AgentState) -> AgentView {
    AgentView {
        handle: handle.into(),
        task_id: task.into(),
        role: "developer",
        model: String::new(),
        state,
        feed: Vec::new(),
        cost_usd: None,
        usage: None,
        turns: 0,
    }
}

fn pane_handle(app: &App) -> String {
    let tab = app.ai.board.as_ref().unwrap();
    tab.agent.as_ref().unwrap().handle.clone()
}

/// P2-20 review: an Agent pane restored on `P2-1` is not moved to a worker of another task when
/// the views arrive; it takes the worker of its own task once one is listed, and the saved
/// choice survives the next save.
#[test]
fn session_view_restored_agent_pane_keeps_its_task_when_views_arrive() {
    let t = tree(true);
    write_session(
        &t,
        &format!(
            "roots = [\"{}\"]\n[view]\nkind = \"agent\"\ntask = \"P2-1\"\n",
            t.repo.display()
        ),
    );
    let mut app = launch(&t);
    assert_eq!(
        app.ai.board.as_ref().unwrap().agent.as_ref().unwrap().task,
        "P2-1"
    );
    agent_tab::set_views(
        &mut app,
        vec![agent_view("agent-3", "P2-3", AgentState::Running)],
    );
    assert_eq!(pane_handle(&app), "", "moved to another task's worker");
    agent_tab::set_views(
        &mut app,
        vec![
            agent_view("agent-3", "P2-3", AgentState::Running),
            agent_view("agent-1", "P2-1", AgentState::Done),
        ],
    );
    assert_eq!(pane_handle(&app), "agent-1");
    quit(app);
    let body = saved(&t);
    assert!(body.contains("task = \"P2-1\""), "{body}");
}

/// A `launch` whose `claude` is a fake agent and whose team copy is checked in a throwaway
/// state folder, so a saved team tab reopens (QC D3).
fn launch_with_team(t: &Tree) -> App {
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
    let base = t.state.parent().unwrap();
    let bin = base.join("bin");
    let team_state = base.join("team-state");
    if !bin.exists() {
        std::fs::create_dir(&bin).unwrap();
    }
    if !team_state.exists() {
        // vr-ide makes its state folder 0700; a group-writable one is refused (SEC-T2).
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&team_state)
            .unwrap();
    }
    let agent = crate::ai_tests::script(&bin, "agent", "#!/bin/sh\nexec cat\n");
    app.settings.ai_tools = vec![crate::ai_tests::tool("claude", &agent, true)];
    // P4-2a: team tabs start on an ai-dev-team snapshot from a local fixture origin.
    crate::ai::plugin_fixture::install(&mut app, &team_state);
    app.ai.state_dir = Some(team_state);
    session::restore(&mut app, started.restore);
    crate::ai::restore::from_session(&mut app);
    app
}

/// Loop passes until every copy check answered, then a few more (the view drops a moved panel
/// on a pass).
fn settle(app: &mut App) {
    let deadline = std::time::Instant::now() + crate::ai_tests::WAIT;
    while !app.ai.team_start.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the team check never answered"
        );
        crate::ai_tests::pass(app, std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..3 {
        crate::ai_tests::pass(app, std::time::Instant::now() + board_tab::POLL);
    }
}

fn write_session(t: &Tree, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(&t.state).unwrap();
    session::create_private_dir_for_tests(&t.state);
    std::fs::write(t.state.join(SESSION_FILE), body).unwrap();
    std::fs::set_permissions(
        t.state.join(SESSION_FILE),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
}

/// QC D3 (AC-O9): with a team tab in the session, the Agent view comes back with the tab after
/// its copy check, and `[view]` stays in the file across save → load → save.
#[test]
fn session_view_agent_round_trips_with_a_team_tab() {
    let t = tree(true);
    write_session(
        &t,
        &format!(
            "roots = [\"{0}\"]\n[ai]\nshown = true\n[[ai.sessions]]\ntool = \"claude\"\n\
             folder = \"{0}\"\nlabel = \"team\"\nkind = \"team\"\n",
            t.repo.display()
        ),
    );
    let mut app = launch_with_team(&t);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", texts(&app));
    assert!(app.ai.sessions[0].team);
    board_tab::show(&mut app);
    let id = first_task(&app);
    app.ai.board.as_mut().unwrap().agent = Some(AgentPane {
        task: id.clone(),
        ..Default::default()
    });
    quit(app);
    let body = saved(&t);
    assert!(body.contains("kind = \"team\""), "{body}");
    assert!(body.contains("kind = \"agent\""), "{body}");
    assert!(body.contains(&format!("task = \"{id}\"")), "{body}");

    let mut app = launch_with_team(&t);
    // While the team tab waits for its check, a save keeps the view as read.
    assert_eq!(
        crate::ai::restore::capture_view(&app),
        Some(TeamView {
            kind: session::VIEW_AGENT.into(),
            task: id.clone(),
        })
    );
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", texts(&app));
    assert!(app.ai.picker.is_none());
    assert!(board_tab::shown(&app), "{:?}", texts(&app));
    let pane = app.ai.board.as_ref().unwrap().agent.as_ref().unwrap();
    assert_eq!(pane.task, id);
    assert!(
        !texts(&app).iter().any(|n| n.contains("team view")),
        "{:?}",
        texts(&app)
    );
    quit(app);
    let body = saved(&t);
    assert!(body.contains("kind = \"team\""), "{body}");
    assert!(body.contains("[view]"), "{body}");
    assert!(body.contains(&format!("task = \"{id}\"")), "{body}");
}

/// The same round trip without a team tab: the view opens at once and stays.
#[test]
fn session_view_agent_round_trips_without_a_team_tab() {
    let t = tree(true);
    let mut app = launch_with_team(&t);
    board_tab::show(&mut app);
    let id = first_task(&app);
    app.ai.board.as_mut().unwrap().agent = Some(AgentPane {
        task: id.clone(),
        ..Default::default()
    });
    quit(app);
    let body = saved(&t);
    assert!(body.contains("sessions = []"), "{body}");
    assert!(body.contains("kind = \"agent\""), "{body}");
    let mut app = launch_with_team(&t);
    assert!(app.ai.restore_view.is_none());
    assert!(board_tab::shown(&app));
    settle(&mut app);
    assert!(board_tab::shown(&app));
    assert_eq!(
        app.ai.board.as_ref().unwrap().agent.as_ref().unwrap().task,
        id
    );
    quit(app);
    assert!(saved(&t).contains(&format!("task = \"{id}\"")));
}

/// A session file with a team tab and the Agent view on `P2-1` (the fixture's first task).
fn team_session_with_agent_view(t: &Tree) {
    write_session(
        t,
        &format!(
            "roots = [\"{0}\"]\n[ai]\nshown = true\n[[ai.sessions]]\ntool = \"claude\"\n\
             folder = \"{0}\"\nlabel = \"team\"\nkind = \"team\"\n[view]\nkind = \"agent\"\n\
             task = \"P2-1\"\n",
            t.repo.display()
        ),
    );
}

/// QC D3 review: a team tab whose copy check is refused is not reopened, and the held view is
/// released then (shown on the panel as it is), never held for ever.
#[test]
fn session_view_held_for_a_refused_team_tab_is_released() {
    let t = tree(true);
    team_session_with_agent_view(&t);
    let base = t.state.parent().unwrap();
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(base.join("team-state"))
        .unwrap();
    // An unsafe copy folder: the check refuses it.
    std::os::unix::fs::symlink(&elsewhere, base.join("team-state/team")).unwrap();
    let mut app = launch_with_team(&t);
    assert!(app.ai.restore_view.is_some(), "held while the check runs");
    settle(&mut app);
    assert!(app.ai.sessions.is_empty(), "{:?}", texts(&app));
    assert!(app.ai.restore_view.is_none());
    assert!(board_tab::shown(&app), "{:?}", texts(&app));
    let pane = app.ai.board.as_ref().unwrap().agent.as_ref().unwrap();
    assert_eq!(pane.task, "P2-1");
    quit(app);
    let body = saved(&t);
    assert!(body.contains("task = \"P2-1\""), "{body}");
    assert!(!body.contains("kind = \"team\""), "{body}");
}

/// QC D3 review: the user moves the focus during the wait: their pick stands, the held view is
/// dropped (not saved, not opened over the panel later).
#[test]
fn session_view_held_is_dropped_when_the_user_moves_on_during_the_wait() {
    let t = tree(true);
    team_session_with_agent_view(&t);
    let mut app = launch_with_team(&t);
    assert!(app.ai.restore_view.is_some());
    assert_ne!(app.focus, crate::app::Focus::Explorer);
    app.focus = crate::app::Focus::Explorer;
    assert_eq!(crate::ai::restore::capture_view(&app), None);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", texts(&app));
    assert!(app.ai.restore_view.is_none());
    assert!(app.ai.board.is_none());
    assert_eq!(app.focus, crate::app::Focus::Explorer);
    quit(app);
    let body = saved(&t);
    assert!(!body.contains("[view]"), "{body}");
}

/// QC D3 review: a view the user opens during the wait stays theirs: the saved Agent pane is
/// not put over it.
#[test]
fn session_view_held_never_overrides_a_view_the_user_opened() {
    let t = tree(true);
    team_session_with_agent_view(&t);
    let mut app = launch_with_team(&t);
    board_tab::show(&mut app);
    settle(&mut app);
    assert!(app.ai.restore_view.is_none());
    assert!(
        app.ai.board.as_ref().is_none_or(|b| b.agent.is_none()),
        "the saved Agent pane was put over the user's view"
    );
}

// ---- M11 (AC-M15): the Monitor view across a restart ----------------------------------------

use crate::ai::monitor_tab;
use crate::ai::monitor_tab_tests::{Fx, fx, sample};

/// A window on the monitor fixture's repo whose session folder is `sess`, restored like a start.
fn launch_monitor(f: &Fx, sess: &std::path::Path) -> App {
    let mut started = session::start(sess);
    if started.workspace.is_empty() {
        started.workspace = Workspace::single(f.repo.clone());
    }
    let mut app = App::with_workspace(
        started.workspace,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.ai.mon_watch.set_state(f.state.clone());
    session::restore(&mut app, started.restore);
    crate::ai::restore::from_session(&mut app);
    app
}

fn render_120x40(app: &mut App) -> String {
    use ratatui::{Terminal, backend::TestBackend};
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    t.draw(|fr| crate::ui::render(fr, app)).unwrap();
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
fn session_view_monitor_round_trips_kind_only_and_rereads_the_store_live() {
    let f = fx();
    let sess = f.state.parent().unwrap().join("sess");
    let mut store = f.owner();
    store.update(|file| *file = sample()).unwrap();
    let mut app = launch_monitor(&f, &sess);
    monitor_tab::show(&mut app);
    assert!(monitor_tab::shown(&app));
    session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(sess.join(SESSION_FILE)).unwrap();
    assert!(body.contains("kind = \"monitor\""), "{body}");
    // The kind only: no finding text, no run path, no store path, no task.
    let view = body.split("[view]").nth(1).unwrap();
    assert_eq!(
        view.lines().filter(|l| l.contains('=')).count(),
        1,
        "{view}"
    );
    assert!(!body.contains("git add"), "{body}");
    assert!(!body.contains("not applicable"), "{body}");
    assert!(!body.contains(".ai-dev-team"), "{body}");
    assert!(!body.contains("monitor.json"), "{body}");
    drop(app);

    // The restart reads the store again: a finding written meanwhile is on the restored tab.
    store
        .update(|file| {
            let mut late = crate::ai::monitor_tab_tests::finding(
                "F-9",
                crate::orch::mon_model::FindingClass::RunFix,
            );
            late.finding.text = "written while vr-ide was down".into();
            file.findings.push(late);
        })
        .unwrap();
    let mut app = launch_monitor(&f, &sess);
    assert!(monitor_tab::shown(&app));
    assert!(app.ai.board.is_none());
    assert_eq!(
        crate::ai::restore::capture_view(&app).map(|v| v.kind),
        Some(session::VIEW_MONITOR.to_string())
    );
    let screen = render_120x40(&mut app);
    // Rows are cut at the panel width: the live read shows as the header counts and the new row.
    assert!(
        screen.contains("8 findings · 7 proposals (1 waiting)"),
        "{screen}"
    );
    assert!(screen.contains("F-9   open"), "{screen}");
}

#[test]
fn session_view_monitor_unknown_kind_is_ignored_without_failing_the_restore() {
    let f = fx();
    let sess = f.state.parent().unwrap().join("sess");
    for kind in ["monitor2", "Monitor", "monitor-old", ""] {
        let _ = std::fs::remove_dir_all(&sess);
        std::fs::create_dir_all(&sess).unwrap();
        session::create_private_dir_for_tests(&sess);
        let body = format!(
            "roots = [\"{}\"]\n[view]\nkind = \"{kind}\"\n",
            f.repo.display()
        );
        std::fs::write(sess.join(SESSION_FILE), body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            sess.join(SESSION_FILE),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let app = launch_monitor(&f, &sess);
        assert!(!monitor_tab::shown(&app), "{kind}");
        assert!(app.ai.monitor.is_none(), "{kind}");
        assert!(app.ai.board.is_none(), "{kind}");
        assert_eq!(
            app.workspace.roots().len(),
            1,
            "{kind}: the restore went on"
        );
    }
}

/// A view the user opens during the wait stays theirs: the saved view is not put over a Monitor
/// view (`Mark.monitor` tells the two panels apart).
#[test]
fn session_view_held_is_dropped_when_the_user_opens_the_monitor_during_the_wait() {
    let t = tree(true);
    team_session_with_agent_view(&t);
    let mut app = launch_with_team(&t);
    assert!(app.ai.restore_view.is_some());
    app.ai.mon_watch.set_state(t.state.join("mon-state"));
    crate::ai::monitor_tab::show(&mut app);
    assert_eq!(
        crate::ai::restore::capture_view(&app).map(|v| v.kind),
        Some(session::VIEW_MONITOR.to_string()),
        "the held Agent view was kept over the user's Monitor view"
    );
    settle(&mut app);
    assert!(app.ai.restore_view.is_none());
    assert!(
        app.ai.board.is_none(),
        "the saved Agent pane was put over the user's Monitor view"
    );
}

/// QC: a hostile session file (long or path values, extra keys) neither crashes the restore nor
/// leaves a long value, a path or an extra key in the file saved again.
#[test]
fn session_view_monitor_hostile_values_are_dropped_and_not_saved_again() {
    let f = fx();
    let sess = f.state.parent().unwrap().join("sess");
    let long = "z".repeat(100_000);
    let cases = [
        format!("kind = \"monitor\"\ntask = \"{long}\"\nextra = \"{long}\"\n"),
        "kind = \"/etc/passwd\"\n".to_string(),
        format!("kind = \"{long}\"\n"),
    ];
    for view in cases {
        let _ = std::fs::remove_dir_all(&sess);
        std::fs::create_dir_all(&sess).unwrap();
        session::create_private_dir_for_tests(&sess);
        let body = format!("roots = [\"{}\"]\n[view]\n{view}", f.repo.display());
        std::fs::write(sess.join(SESSION_FILE), body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            sess.join(SESSION_FILE),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let mut app = launch_monitor(&f, &sess);
        session::save_on_quit(&mut app);
        let out = std::fs::read_to_string(sess.join(SESSION_FILE)).unwrap();
        assert!(!out.contains("zzzz"), "a long value was kept");
        assert!(!out.contains("passwd"), "{out}");
        assert!(!out.contains("extra"), "{out}");
        assert!(!out.contains("task"), "{out}");
    }
}

/// SEC-M10: a remote window never opens the Monitor view from a saved kind.
#[test]
fn session_view_monitor_kind_on_a_remote_window_opens_nothing() {
    let t = tree(false);
    let (mut app, _) = crate::app_tests::test_app(&t.repo);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = vr_remote::fs::RemoteFs::new(remote.clone());
    app.become_remote(crate::place::RemotePlace::new(
        remote,
        std::sync::Arc::new(fs),
    ))
    .expect("a local window turns remote");
    let view = TeamView {
        kind: session::VIEW_MONITOR.into(),
        task: String::new(),
    };
    crate::ai::restore::restore_view(&mut app, &view);
    assert!(app.ai.monitor.is_none());
}
