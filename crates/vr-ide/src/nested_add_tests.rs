//! AC-16 (D31): Add Folder of a folder nested in (or holding) workspace folders asks Replace /
//! Cancel instead of refusing; Replace swaps the roots with the switch rules, Cancel changes
//! nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Keymap, Settings};
use vr_term::TermStatus;

use crate::app::App;
use crate::clipboard::MemoryClipboard;
use crate::commands::terminal::TermTab;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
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

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn confirm(app: &App) -> ConfirmDialog {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Confirm(c)) => c.clone(),
        _ => panic!("no confirm dialog: {}", notices(app)),
    }
}

/// Moves the selection to the button `label` and presses Enter.
fn choose(app: &mut App, label: &str) {
    let c = confirm(app);
    let i = c.buttons.iter().position(|b| b == label).unwrap();
    let n = c.buttons.len();
    for _ in 0..(i + n - c.selected) % n {
        key(app, KeyCode::Right);
    }
    key(app, KeyCode::Enter);
}

/// `/ws add <path>` typed in the F1 window and run.
fn ws_add(app: &mut App, path: &Path) {
    crate::slash_tests::slash(app, &format!("/ws add {}", path.display()));
    key(app, KeyCode::Enter);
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

fn root_names(app: &App) -> Vec<String> {
    app.workspace
        .roots()
        .iter()
        .map(|r| r.name.clone())
        .collect()
}

fn open_paths(app: &App) -> Vec<PathBuf> {
    app.docs.iter().filter_map(|d| d.path.clone()).collect()
}

/// A folder inside a root: the question names both, Replace / Cancel with Cancel selected;
/// Cancel leaves roots, tabs and terminals as they were and shows no error.
#[test]
fn nested_ws_add_asks_replace_and_cancel_changes_nothing() {
    let (_d, roots) = folders(&[("api", &[("sub/in.txt", "1\n"), ("out.txt", "2\n")])]);
    let mut app = ws_app(&roots);
    let sub = roots[0].join("sub");
    app.open_path(&roots[0].join("out.txt")).unwrap();
    fake_terminal(&mut app, "sh", &roots[0]);

    ws_add(&mut app, &sub);
    let c = confirm(&app);
    assert_eq!(c.title, "Add Folder");
    assert_eq!(
        c.message,
        format!(
            "{} is inside workspace folder api. Replace api with {}?",
            sub.display(),
            sub.display()
        )
    );
    assert_eq!(c.buttons, ["Replace", "Cancel"]);
    assert_eq!(c.selected, 1, "Cancel selected");
    assert_eq!(c.note.as_deref(), Some("Replacing closes terminal sh."));
    assert!(
        !notices(&app).contains("nested folders are not added"),
        "{}",
        notices(&app)
    );

    key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), roots);
    assert_eq!(open_paths(&app), [roots[0].join("out.txt")]);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(
        !notices(&app).to_lowercase().contains("error"),
        "{}",
        notices(&app)
    );
}

/// Replace puts the nested folder in the root's place (the other root keeps its place and
/// name); what lies in the new root stays open, what lies only in the old one closes.
#[test]
fn replace_swaps_the_root_in_place_and_keeps_what_is_inside_the_new_one() {
    let (_d, roots) = folders(&[
        ("api", &[("sub/in.txt", "1\n"), ("out.txt", "2\n")]),
        ("web", &[("w.txt", "3\n")]),
    ]);
    let mut app = ws_app(&roots);
    let sub = roots[0].join("sub");
    for f in [
        roots[0].join("sub/in.txt"),
        roots[0].join("out.txt"),
        roots[1].join("w.txt"),
    ] {
        app.open_path(&f).unwrap();
    }
    fake_terminal(&mut app, "old", &roots[0]);
    fake_terminal(&mut app, "inner", &sub);
    fake_terminal(&mut app, "web", &roots[1]);

    ws_add(&mut app, &sub);
    assert_eq!(
        confirm(&app).note.as_deref(),
        Some("Replacing closes terminal old.")
    );
    choose(&mut app, "Replace");
    assert!(app.dialog.is_none(), "no unsaved files: no second question");

    assert_eq!(app.workspace.paths(), [sub.clone(), roots[1].clone()]);
    assert_eq!(root_names(&app), ["sub", "web"]);
    assert_eq!(
        open_paths(&app),
        [roots[0].join("sub/in.txt"), roots[1].join("w.txt")]
    );
    let titles: Vec<String> = app.terminal.tabs.iter().map(|t| t.title()).collect();
    assert_eq!(titles, ["inner", "web"]);
    assert!(
        notices(&app).contains("workspace: replaced api with sub"),
        "{}",
        notices(&app)
    );
    assert_eq!(app.explorer.root(), sub);
}

/// A folder that holds several roots: one question lists them; Replace leaves one root in
/// the place of the first, and nothing inside it closes.
#[test]
fn a_folder_holding_roots_replaces_them_all() {
    let (d, roots) = folders(&[("x/a", &[("a.txt", "")]), ("other", &[]), ("x/b", &[])]);
    let mut app = ws_app(&roots);
    let x = d.path().canonicalize().unwrap().join("x");
    app.open_path(&roots[0].join("a.txt")).unwrap();
    fake_terminal(&mut app, "sh", &roots[2]);

    ws_add(&mut app, &x);
    let c = confirm(&app);
    assert_eq!(c.message, format!("Replace a, b with {}?", x.display()));
    assert_eq!(c.note, None, "nothing closes: everything is inside x");
    choose(&mut app, "Replace");

    assert_eq!(app.workspace.paths(), [x.clone(), roots[1].clone()]);
    assert_eq!(open_paths(&app), [roots[0].join("a.txt")]);
    assert_eq!(app.terminal.tabs.len(), 1);
}

/// An unsaved file that would close is asked about after Replace (Save all / Discard /
/// Cancel); Cancel keeps everything, Discard keeps a recovery copy and replaces.
#[test]
fn replace_asks_about_unsaved_files_that_close() {
    let (d, roots) = folders(&[("api", &[("sub/in.txt", "1\n"), ("out.txt", "2\n")])]);
    let mut app = ws_app(&roots);
    let state = d.path().join("state");
    app.recovery_dir = Some(state.join("recovery"));
    let sub = roots[0].join("sub");
    app.open_path(&roots[0].join("sub/in.txt")).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    crate::slash_tests::typ(&mut app, "y");
    app.open_path(&roots[0].join("out.txt")).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    crate::slash_tests::typ(&mut app, "x");
    key(&mut app, KeyCode::Esc);

    ws_add(&mut app, &sub);
    choose(&mut app, "Replace");
    let c = confirm(&app);
    assert_eq!(c.buttons, ["Save all", "Discard", "Cancel"]);
    assert!(
        c.message.contains("out.txt") && !c.message.contains("in.txt"),
        "only the file that closes: {}",
        c.message
    );
    choose(&mut app, "Cancel");
    assert_eq!(app.workspace.paths(), roots);
    assert_eq!(app.docs.len(), 2);
    assert!(app.docs.iter().all(|d| d.is_modified()));

    ws_add(&mut app, &sub);
    choose(&mut app, "Replace");
    choose(&mut app, "Discard");
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&sub));
    assert_eq!(open_paths(&app), [roots[0].join("sub/in.txt")]);
    assert!(
        app.docs[0].is_modified(),
        "the file inside the new root keeps its edit"
    );
    assert_eq!(
        std::fs::read_to_string(roots[0].join("out.txt")).unwrap(),
        "2\n"
    );
    let kept: Vec<String> = std::fs::read_dir(state.join("recovery"))
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert_eq!(kept, ["x2\n"]);
}

/// AI sessions started in the replaced root are named in the question and closed by Replace.
#[test]
fn replace_names_and_closes_ai_sessions_of_the_replaced_root() {
    let (d, mut app) = crate::ai_tests::ai_app();
    let root = crate::ai_tests::canonical(&d);
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    let pid = app.ai.sessions[0].tab.pid();

    ws_add(&mut app, &sub);
    assert_eq!(
        confirm(&app).note.as_deref(),
        Some("Replacing closes AI session gemini.")
    );
    choose(&mut app, "Replace");
    assert!(app.ai.sessions.is_empty());
    assert_eq!(app.workspace.paths(), [sub]);
    if let Some(pid) = pid {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while Path::new(&format!("/proc/{pid}")).exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "process {pid} still there"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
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
