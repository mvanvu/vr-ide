//! W1 (spec WS2, D-WS2-1, D-WS2-2, AC-W1, AC-W2): every add path (shift+f1 / the palette's
//! Add Workspace, `/ws add`, the welcome screen's recent workspace row) adds the folder as one
//! more root with no question; an AI session, terminal or file open on the first root keeps
//! running untouched. A folder nested in (or holding) a root is refused with one message
//! naming that root; nothing is asked and nothing changes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::{Keymap, Settings};
use vr_term::TermStatus;

use crate::app::{App, Focus};
use crate::clipboard::MemoryClipboard;
use crate::commands::CmdArgs;
use crate::commands::terminal::TermTab;
use crate::ui::welcome::WelcomeHit;
use crate::workspace::Workspace;

/// Folders `names` (each holding `files`) under one temp dir, links resolved.
fn folders(spec: &[(&str, &[(&str, &str)])]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let mut roots = Vec::new();
    for (name, files) in spec {
        let root = base.join(name);
        std::fs::create_dir_all(&root).unwrap();
        for (rel, body) in *files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        roots.push(root);
    }
    (d, roots)
}

fn ws_app(roots: &[PathBuf]) -> App {
    let (ws, refused) = Workspace::from_paths(roots).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    let mut app = App::with_workspace(
        ws,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, mods));
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `/ws add <path>` typed in the F1 window and run.
fn ws_add(app: &mut App, path: &Path) {
    crate::slash_tests::slash(app, &format!("/ws add {}", path.display()));
    key(app, KeyCode::Enter);
}

/// shift+f1 (Add Workspace), `path` pasted into the folder picker, ctrl+o picks it.
fn add_workspace_key(app: &mut App, path: &Path) {
    app.focus = Focus::Editor;
    press(app, KeyCode::F(1), KeyModifiers::SHIFT);
    assert!(app.folder_picker.is_some(), "shift+f1 opens the picker");
    app.handle_paste(&path.display().to_string());
    press(app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(app.folder_picker.is_none(), "closed after the pick");
}

/// The palette's "Workspace: Add Workspace…" (the welcome button's command), then the pick.
fn add_workspace_command(app: &mut App, path: &Path) {
    assert!(app.run_command(crate::ui::welcome::ADD_WORKSPACE_COMMAND, CmdArgs::None));
    assert!(app.folder_picker.is_some(), "the command opens the picker");
    app.handle_paste(&path.display().to_string());
    press(app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(app.folder_picker.is_none(), "closed after the pick");
}

/// A click on the welcome screen's recent workspace row of `roots` (the AI panel is hidden
/// so the welcome screen has the whole editor area; its sessions keep running).
fn add_recent_row(app: &mut App, roots: &[PathBuf]) {
    app.recent_workspaces.push(vr_config::RecentWorkspace {
        file: None,
        roots: roots.to_vec(),
    });
    crate::ai::hide(app);
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    let i = app
        .recent_workspaces
        .entries
        .iter()
        .position(|e| e.roots == roots)
        .expect("the entry is listed");
    let (r, _) = *app
        .welcome_hits
        .iter()
        .find(|(_, hit)| *hit == WelcomeHit::Recent(i))
        .expect("the recent workspace row");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        });
    }
}

/// A terminal tab (no process) whose shell was started in `cwd`.
fn fake_terminal(app: &mut App, title: &str, cwd: &Path) {
    let mut tab = TermTab::fake(
        crate::terminal_tests::fake_grid(20, 4),
        title,
        TermStatus::Running,
    );
    tab.cwd = Some(cwd.to_path_buf());
    app.terminal.tabs.push(tab);
}

fn open_paths(app: &App) -> Vec<PathBuf> {
    app.docs.iter().filter_map(|d| d.path.clone()).collect()
}

/// What runs and is open before an add, to compare after it.
#[derive(Debug, PartialEq)]
struct Running {
    serials: Vec<u64>,
    pids: Vec<Option<u32>>,
    roots: Vec<PathBuf>,
    terminals: Vec<String>,
    docs: Vec<PathBuf>,
}

fn running(app: &App) -> Running {
    Running {
        serials: app.ai.sessions.iter().map(|s| s.serial).collect(),
        pids: app.ai.sessions.iter().map(|s| s.tab.pid()).collect(),
        roots: app.ai.sessions.iter().map(|s| s.root.clone()).collect(),
        terminals: app.terminal.tabs.iter().map(|t| t.title()).collect(),
        docs: open_paths(app),
    }
}

type AddPath = fn(&mut App, &Path);

/// The add paths of D-WS2-1 that take one folder (the recent row is checked on its own).
fn add_paths() -> Vec<(&'static str, AddPath)> {
    vec![
        ("/ws add", ws_add as AddPath),
        ("shift+f1", add_workspace_key),
        ("Workspace: Add Workspace…", add_workspace_command),
    ]
}

/// A window on root `a` with a gemini session running in it, a terminal and a file of `a`
/// open, and a folder `b` beside it.
fn session_app() -> (tempfile::TempDir, tempfile::TempDir, PathBuf, PathBuf, App) {
    let (d, mut app) = crate::ai_tests::ai_app();
    let a = crate::ai_tests::canonical(&d);
    let other = tempfile::tempdir().unwrap();
    let b = other.path().canonicalize().unwrap().join("b");
    std::fs::create_dir(&b).unwrap();
    std::fs::write(a.join("a.txt"), "a\n").unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    assert_eq!(app.ai.sessions.len(), 1, "{}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, a);
    (d, other, a, b, app)
}

fn assert_alive(app: &App) {
    for s in &app.ai.sessions {
        assert_eq!(s.tab.status(), TermStatus::Running, "{}", s.tool);
        if let Some(pid) = s.tab.pid() {
            assert!(
                Path::new(&format!("/proc/{pid}")).exists(),
                "process {pid} ended"
            );
        }
    }
}

/// AC-W1: with an AI session running on root A, each add path adds B with no question; the
/// session keeps its tab, process and root A; the terminal and the open file stay.
#[test]
fn every_add_path_adds_a_root_and_leaves_the_ai_session_running() {
    for (way, add) in add_paths() {
        let (_d, _o, a, b, mut app) = session_app();
        app.open_path(&a.join("a.txt")).unwrap();
        fake_terminal(&mut app, "sh", &a);
        let before = running(&app);

        add(&mut app, &b);

        assert!(app.dialog.is_none(), "{way}: no question");
        assert_eq!(
            app.workspace.paths(),
            [a.clone(), b.clone()],
            "{way}: {}",
            notices(&app)
        );
        assert_eq!(running(&app), before, "{way}: nothing closed or moved");
        assert_alive(&app);
        assert!(
            notices(&app).contains("workspace: added b"),
            "{way}: {}",
            notices(&app)
        );
        crate::ai::shutdown(&mut app);
    }
}

/// AC-W1 for the welcome screen's recent workspace row: its folder is added, not switched to;
/// the session keeps running on A.
#[test]
fn the_recent_workspace_row_adds_its_folders_and_leaves_the_ai_session_running() {
    let (_d, _o, a, b, mut app) = session_app();
    let before = running(&app);

    add_recent_row(&mut app, std::slice::from_ref(&b));

    assert!(app.dialog.is_none(), "no question");
    assert_eq!(
        app.workspace.paths(),
        [a.clone(), b.clone()],
        "{}",
        notices(&app)
    );
    assert_eq!(running(&app), before);
    assert_alive(&app);
    crate::ai::shutdown(&mut app);
}

/// Unsaved work is no reason to ask: the add closes nothing, so the edited buffer stays.
#[test]
fn an_add_with_unsaved_work_asks_nothing_and_keeps_the_edit() {
    let (_d, roots) = folders(&[("api", &[("a.txt", "1\n")]), ("web", &[])]);
    let mut app = ws_app(&roots[..1]);
    app.open_path(&roots[0].join("a.txt")).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    crate::slash_tests::typ(&mut app, "x");
    key(&mut app, KeyCode::Esc);
    assert!(app.docs[0].is_modified());

    add_workspace_key(&mut app, &roots[1]);

    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(app.workspace.paths(), roots);
    assert!(app.docs[0].is_modified(), "the edit stays");
}

/// AC-W2: a folder inside a root is refused on every add path with one message naming the
/// root; no question, and roots, session, terminal and files are as before.
#[test]
fn a_nested_folder_is_refused_naming_its_root_on_every_add_path() {
    for (way, add) in add_paths() {
        let (_d, _o, a, _b, mut app) = session_app();
        let sub = a.join("sub");
        std::fs::create_dir(&sub).unwrap();
        app.open_path(&a.join("a.txt")).unwrap();
        fake_terminal(&mut app, "sh", &a);
        let before = running(&app);
        let name = app.workspace.roots()[0].name.clone();

        add(&mut app, &sub);

        assert!(app.dialog.is_none(), "{way}: no question");
        let said = crate::slash_tests::error(&app)
            .into_iter()
            .chain(app.notices.iter().map(|n| n.text.clone()))
            .filter(|t| t.contains("is inside the workspace folder"))
            .collect::<Vec<_>>();
        assert_eq!(said.len(), 1, "{way}: one message: {}", notices(&app));
        assert!(
            said[0].contains(&format!("inside the workspace folder {name}")),
            "{way}: names the root: {}",
            said[0]
        );
        assert_eq!(app.workspace.paths(), std::slice::from_ref(&a), "{way}");
        assert_eq!(running(&app), before, "{way}");
        assert_alive(&app);
        crate::ai::shutdown(&mut app);
    }
}

/// AC-W2: a folder holding a root is refused the same way, naming the root it holds.
#[test]
fn a_folder_holding_a_root_is_refused_naming_it() {
    let (d, roots) = folders(&[("x/a", &[("a.txt", "")]), ("other", &[])]);
    let mut app = ws_app(&roots);
    let x = d.path().canonicalize().unwrap().join("x");
    app.open_path(&roots[0].join("a.txt")).unwrap();
    fake_terminal(&mut app, "sh", &roots[0]);

    ws_add(&mut app, &x);

    assert!(app.dialog.is_none(), "no question");
    let err = crate::slash_tests::error(&app).unwrap_or_default();
    assert!(err.contains("contains the workspace folder a"), "{err}");
    assert_eq!(app.workspace.paths(), roots);
    assert_eq!(open_paths(&app), [roots[0].join("a.txt")]);
    assert_eq!(app.terminal.tabs.len(), 1);
}

/// AC-W2 through the recent row: its nested folder is refused with a notice naming the root;
/// a folder of the same entry that fits is still added.
#[test]
fn the_recent_row_refuses_its_nested_folder_and_adds_the_others() {
    let (_d, roots) = folders(&[("api", &[("sub/in.txt", "")]), ("web", &[])]);
    let mut app = ws_app(&roots[..1]);
    let sub = roots[0].join("sub");

    add_recent_row(&mut app, &[sub.clone(), roots[1].clone()]);

    assert!(app.dialog.is_none(), "no question");
    assert_eq!(app.workspace.paths(), roots, "{}", notices(&app));
    let n = notices(&app);
    assert!(n.contains("inside the workspace folder api"), "{n}");
    assert!(n.contains("workspace: added web"), "{n}");
}

/// A repeat is still refused as before, with no question.
#[test]
fn the_same_folder_is_still_refused() {
    let (_d, roots) = folders(&[("api", &[])]);
    let mut app = ws_app(&roots);
    ws_add(&mut app, &roots[0]);
    assert!(app.dialog.is_none());
    let err = crate::slash_tests::error(&app).unwrap_or_default();
    assert!(err.contains("already in the workspace"), "{err}");
}

/// An empty window takes a recent `.vr-workspace` entry whole, its file included, so
/// `/ws save` writes back to that file.
#[test]
fn an_empty_window_takes_a_recent_workspace_file_whole() {
    let (d, roots) = folders(&[("api", &[]), ("web", &[])]);
    let file = d.path().canonicalize().unwrap().join("team.vr-workspace");
    std::fs::write(
        &file,
        Workspace::from_paths(&roots).unwrap().0.to_toml(&file),
    )
    .unwrap();
    let mut app = crate::app_tests::empty_app();
    app.recent_workspaces.push(vr_config::RecentWorkspace {
        file: Some(file.clone()),
        roots: roots.clone(),
    });
    let entry = app.recent_workspaces.entries[0].clone();

    app.add_recent_workspace(&entry).unwrap();

    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), roots, "{}", notices(&app));
    assert_eq!(app.workspace.file(), Some(file.as_path()));
}

/// A slow check (a hung mount) still adds without a question when its answer comes, and
/// the session keeps running meanwhile.
#[test]
fn a_slow_add_lands_later_without_a_question() {
    let (_d, _o, a, b, mut app) = session_app();
    let before = running(&app);
    let (tx, rx) = std::sync::mpsc::channel();
    app.ws_check_gate = Some(rx);
    app.ws_job_wait = Duration::from_millis(10);

    ws_add(&mut app, &b);
    assert!(app.ws_job.is_some(), "still checked: {}", notices(&app));
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&a));
    tx.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.workspace.paths().len() < 2 {
        assert!(std::time::Instant::now() < deadline, "{}", notices(&app));
        app.drain_ws_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), [a, b]);
    assert_eq!(running(&app), before);
    assert_alive(&app);
    crate::ai::shutdown(&mut app);
}

/// A slow read of a recent entry still adds its folder when the answer comes, with no
/// question, and the session keeps running meanwhile.
#[test]
fn a_slow_recent_row_add_lands_later() {
    let (_d, _o, a, b, mut app) = session_app();
    let before = running(&app);
    let (tx, rx) = std::sync::mpsc::channel();
    app.ws_check_gate = Some(rx);
    app.ws_job_wait = Duration::from_millis(10);

    add_recent_row(&mut app, std::slice::from_ref(&b));
    assert!(app.ws_job.is_some(), "still read: {}", notices(&app));
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&a));
    tx.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.workspace.paths().len() < 2 {
        assert!(std::time::Instant::now() < deadline, "{}", notices(&app));
        app.drain_ws_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), [a, b]);
    assert_eq!(running(&app), before);
    assert_alive(&app);
    crate::ai::shutdown(&mut app);
}

/// A recent entry whose folder is gone is refused with a notice; the roots and the session
/// stay as they were.
#[test]
fn a_recent_row_whose_folder_is_gone_is_refused() {
    let (_d, _o, a, b, mut app) = session_app();
    let before = running(&app);
    std::fs::remove_dir(&b).unwrap();

    add_recent_row(&mut app, std::slice::from_ref(&b));

    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&a));
    assert!(!notices(&app).is_empty(), "a refusal notice");
    assert_eq!(running(&app), before);
    assert_alive(&app);
    crate::ai::shutdown(&mut app);
}

/// SEC-16: no add path takes a folder of the accounts store in, whatever the entry point.
fn accounts_app() -> (tempfile::TempDir, Vec<PathBuf>, PathBuf, App) {
    let (d, roots) = folders(&[("api", &[])]);
    let mut app = ws_app(&roots);
    let state = d.path().canonicalize().unwrap().join("state");
    let accounts = state.join("accounts");
    let private = accounts.join("acc");
    std::fs::create_dir_all(&private).unwrap();
    vr_core::private::protect(&accounts);
    app.state_dir = Some(state);
    (d, roots, private, app)
}

#[test]
fn typed_ws_add_refuses_the_accounts_folder() {
    let (_d, roots, private, mut app) = accounts_app();
    ws_add(&mut app, &private);
    let err = crate::slash_tests::error(&app).unwrap_or_default();
    assert!(err.contains("private"), "{err}");
    assert_eq!(app.workspace.paths(), roots);
}

#[test]
fn the_recent_row_refuses_the_accounts_folder() {
    let (_d, roots, private, mut app) = accounts_app();
    add_recent_row(&mut app, std::slice::from_ref(&private));
    assert_eq!(app.workspace.paths(), roots, "{}", notices(&app));
    assert!(!notices(&app).is_empty(), "a refusal notice");

    // An empty window does not adopt such an entry whole either.
    let mut empty = crate::app_tests::empty_app();
    empty.state_dir = app.state_dir.clone();
    let entry = vr_config::RecentWorkspace {
        file: None,
        roots: vec![private],
    };
    empty.add_recent_workspace(&entry).unwrap();
    assert!(empty.workspace.is_empty(), "{}", notices(&empty));
}
