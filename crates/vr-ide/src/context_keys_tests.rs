//! Run 7 T8 (AC-14, AC-15, D22, D29, D30, D44): ctrl+shift+f / ctrl+shift+r search and replace in the
//! active workspace folder, ctrl+n / ctrl+w by focus, read mode's space space (go to file) and
//! ctrl+i (edit mode). Keys are sent as the native window delivers them (vr-window's
//! translation: ctrl+shift+f is `Char('S')` + ctrl + shift, ctrl+i is `Char('i')` + ctrl).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Keymap, Settings};

use crate::app::{App, Focus, NO_FOLDER};
use crate::clipboard::MemoryClipboard;
use crate::commands::dialog::DialogAction;
use crate::commands::find::Scope;
use crate::workspace::Workspace;

const CS: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::SHIFT);

/// ctrl+shift+<letter> as the window sends it.
fn ctrl_shift(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c.to_ascii_uppercase()), CS)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn plain(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// Folders `a` and `b` (with `a/src/x.txt`, `b/y.txt`, `b/docs/z.txt`) under one temp dir.
fn two_roots() -> (tempfile::TempDir, Vec<PathBuf>) {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    for rel in ["a/src/x.txt", "b/y.txt", "b/docs/z.txt"] {
        let p = base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "needle\n").unwrap();
    }
    (d, vec![base.join("a"), base.join("b")])
}

fn ws_app(ws: Workspace) -> App {
    let mut app = App::with_workspace(
        ws,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.keyboard_enhanced = true;
    app
}

fn roots_app(roots: &[PathBuf]) -> App {
    let (ws, refused) = Workspace::from_paths(roots).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    ws_app(ws)
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// Puts the explorer's cursor on `path` (its rows are loaded first).
fn select_in_explorer(app: &mut App, path: &Path) {
    app.focus = Focus::Explorer;
    app.explorer.visible = true;
    crate::commands::explorer::reveal_path(app, path);
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == path)
        .unwrap_or_else(|| panic!("{} is not shown", path.display()));
    app.explorer.cursor = i;
}

// ---- ctrl+shift+f / ctrl+shift+r ------------------------------------------------------------

#[test]
fn ctrl_shift_f_searches_the_folder_of_the_active_file() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[1].join("y.txt")).unwrap();
    app.handle_key(ctrl_shift('f'));
    assert!(app.find.open, "{:?}", notices(&app));
    assert_eq!(app.find.scope, Scope::Project);
    assert_eq!(app.search.folder.as_deref(), Some(roots[1].as_path()));
    assert!(!app.search.replace_mode);
    assert_eq!(app.focus, Focus::Search);
    assert_eq!(
        app.ran.last().map(String::as_str),
        Some("search.workspace_folder")
    );
}

#[test]
fn ctrl_shift_r_replaces_in_the_same_scope() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.handle_key(ctrl_shift('r'));
    assert!(app.find.open, "{:?}", notices(&app));
    assert_eq!(app.search.folder.as_deref(), Some(roots[0].as_path()));
    assert!(app.search.replace_mode, "the replace row is shown");
    assert_eq!(
        app.ran.last().map(String::as_str),
        Some("search.replace_workspace_folder")
    );
}

#[test]
fn without_an_active_file_the_explorer_selection_picks_the_folder() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    select_in_explorer(&mut app, &roots[1].join("docs"));
    app.handle_key(ctrl_shift('f'));
    assert_eq!(app.search.folder.as_deref(), Some(roots[1].as_path()));
}

#[test]
fn with_no_active_folder_the_search_covers_every_folder() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    // An earlier folder scope does not stick.
    crate::commands::search::open_folder(&mut app, &roots[0], false);
    crate::commands::find::close_box(&mut app);
    app.explorer.rows.clear();
    app.focus = Focus::Editor;
    app.handle_key(ctrl_shift('f'));
    assert!(app.find.open);
    assert_eq!(app.search.folder, None, "all folders");
}

/// Leaving a folder scope for every folder searches the kept query again, as a folder scope
/// does (review T8).
#[test]
fn a_kept_query_is_searched_again_over_every_folder() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    crate::commands::search::open_folder(&mut app, &roots[0], false);
    app.search.input.set("needle");
    crate::commands::search::start(&mut app);
    crate::commands::find::close_box(&mut app);
    app.explorer.rows.clear();
    app.focus = Focus::Editor;
    app.handle_key(ctrl_shift('f'));
    assert_eq!(app.search.folder, None, "all folders");
    assert_eq!(
        app.search.query.as_ref().map(|q| q.pattern.as_str()),
        Some("needle"),
        "the kept query runs again"
    );
    assert_ne!(app.search.status, crate::commands::search::Status::Idle);
}

#[test]
fn search_keys_work_from_the_open_find_box_too() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[1].join("y.txt")).unwrap();
    app.handle_key(ctrl('f'));
    assert_eq!(app.focus, Focus::FindBar);
    app.handle_key(ctrl_shift('r'));
    assert_eq!(app.search.folder.as_deref(), Some(roots[1].as_path()));
    assert!(app.search.replace_mode);
    // From the project box (global keys there) ctrl+shift+f keeps the scope and puts the keys
    // in the query; like Search in Project it leaves a shown replace row.
    assert_eq!(app.focus, Focus::Search);
    app.search.field = crate::commands::search::Field::Replace;
    app.handle_key(ctrl_shift('f'));
    assert_eq!(app.search.folder.as_deref(), Some(roots[1].as_path()));
    assert_eq!(app.search.field, crate::commands::search::Field::Query);
}

#[test]
fn ctrl_r_is_the_in_file_replace_only() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    // Outside the editor ctrl+r has no key any more (the project replace moved to ctrl+shift+r).
    app.focus = Focus::Explorer;
    app.ran.clear();
    app.handle_key(ctrl('r'));
    assert!(app.ran.is_empty(), "{:?}", app.ran);
    assert!(!app.find.open);
    // In the editor it stays the in-file replace.
    app.focus = Focus::Editor;
    app.handle_key(ctrl('r'));
    assert_eq!(
        app.ran.last().map(String::as_str),
        Some("find.replace_open")
    );
    assert_eq!(app.find.scope, Scope::File);
    assert!(app.find.replace_mode, "the in-file replace row");
}

/// D44: ctrl+f finds in the open file (File scope, no replace row).
#[test]
fn ctrl_f_finds_in_the_open_file() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.handle_key(ctrl('f'));
    assert_eq!(app.ran.last().map(String::as_str), Some("find.open"));
    assert_eq!(app.focus, Focus::FindBar);
    assert_eq!(app.find.scope, Scope::File);
    assert!(!app.find.replace_mode);
}

/// D44: in the open file ctrl+s saves and ctrl+shift+s is Save As (the existing prompt).
#[test]
fn ctrl_shift_s_is_save_as() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.handle_key(ctrl_shift('s'));
    assert_eq!(app.ran.last().map(String::as_str), Some("file.save_as"));
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::SaveAs(_))
        ),
        "{:?}",
        app.dialog.as_ref().map(|d| &d.action)
    );
    assert!(!app.find.open, "not the workspace search any more");
    app.dialog = None;
    app.handle_key(ctrl('s'));
    assert_eq!(app.ran.last().map(String::as_str), Some("file.save"));
}

#[test]
fn without_a_folder_search_replace_and_new_file_ask_for_one() {
    for (key, what) in [
        (ctrl_shift('f'), "Search in Workspace Folder"),
        (ctrl_shift('r'), "Replace in Workspace Folder"),
        (ctrl('n'), "New File"),
    ] {
        let mut app = ws_app(Workspace::empty());
        app.handle_key(key);
        assert_eq!(notices(&app), [format!("{what}: {NO_FOLDER}")], "{what}");
        assert!(!app.find.open && app.dialog.is_none(), "{what}");
    }
}

// ---- ctrl+n / ctrl+w ------------------------------------------------------------------------

fn new_file_dir(app: &App) -> PathBuf {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::NewEntry {
            place: crate::places::PlaceId::LOCAL,
            dir,
            folder: false,
        }) => dir.clone(),
        other => panic!("not the New File prompt: {other:?}"),
    }
}

#[test]
fn ctrl_n_creates_the_file_next_to_the_active_file() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    // The explorer's cursor is elsewhere: the active file's folder wins.
    select_in_explorer(&mut app, &roots[1].join("docs"));
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.focus = Focus::Editor;
    app.handle_key(ctrl('n'));
    assert_eq!(new_file_dir(&app), roots[0].join("src"));
}

#[test]
fn ctrl_n_without_a_file_uses_the_explorer_folder_then_the_active_root() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    select_in_explorer(&mut app, &roots[1].join("docs"));
    app.focus = Focus::Editor;
    app.handle_key(ctrl('n'));
    assert_eq!(new_file_dir(&app), roots[1].join("docs"));

    let mut app = roots_app(&roots);
    app.explorer.rows.clear();
    app.focus = Focus::Editor;
    app.handle_key(ctrl('n'));
    assert_eq!(new_file_dir(&app), roots[0], "the active root");
}

#[test]
fn ctrl_n_in_the_explorer_still_asks_file_or_folder_there() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    select_in_explorer(&mut app, &roots[1].join("docs"));
    app.handle_key(ctrl('n'));
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::NewKind {
            place: crate::places::PlaceId::LOCAL,
            dir,
        }) => assert_eq!(dir, &roots[1].join("docs")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ctrl_w_closes_the_active_file_tab_outside_the_terminal() {
    let (_d, roots) = two_roots();
    for focus in [Focus::Editor, Focus::Explorer] {
        let mut app = roots_app(&roots);
        app.open_path(&roots[0].join("src/x.txt")).unwrap();
        app.focus = focus;
        app.handle_key(ctrl('w'));
        assert!(app.docs.is_empty(), "{focus:?}");
    }
}

// ---- read mode: space space, ctrl+i ---------------------------------------------------------

#[test]
fn space_space_opens_go_to_file_and_not_the_palette() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.ran.clear();
    app.handle_key(plain(KeyCode::Char(' ')));
    app.handle_key(plain(KeyCode::Char(' ')));
    assert_eq!(app.ran, ["file.goto"]);
    assert_eq!(app.focus, Focus::Palette);
}

#[test]
fn ctrl_i_edits_and_space_i_no_longer_does() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.handle_key(plain(KeyCode::Char(' ')));
    app.handle_key(plain(KeyCode::Char('i')));
    assert!(!app.edit_mode(), "space i");
    assert_eq!(
        notices(&app),
        [crate::app::SPACE_HINT],
        "space + a key only shows the hint"
    );
    assert!(!crate::app::SPACE_HINT.contains("space i"));
    assert!(crate::app::SPACE_HINT.contains("space space: go to file"));
    app.notices.clear();
    app.handle_key(ctrl('i'));
    assert!(app.edit_mode(), "ctrl+i");
    // In edit mode ctrl+i types nothing.
    app.handle_key(ctrl('i'));
    assert!(app.edit_mode());
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "needle\n"
    );
}

#[test]
fn a_legacy_tab_is_not_ctrl_i() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.keyboard_enhanced = false;
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.ran.clear();
    app.handle_key(plain(KeyCode::Tab));
    assert!(!app.edit_mode());
    assert_eq!(app.ran, ["focus.cycle"]);
}

#[test]
fn the_read_mode_hint_names_ctrl_i_or_the_palette_in_a_legacy_terminal() {
    let (_d, roots) = two_roots();
    let mut app = roots_app(&roots);
    app.open_path(&roots[0].join("src/x.txt")).unwrap();
    app.handle_key(plain(KeyCode::Char('x')));
    assert_eq!(notices(&app), ["Read mode: ctrl+i to edit"]);
    // A terminal without the kitty protocol sends ctrl+i as Tab: the hint names the palette.
    app.notices.clear();
    app.keyboard_enhanced = false;
    app.handle_key(plain(KeyCode::Char('x')));
    assert_eq!(notices(&app), ["Read mode: f1 → Enter Edit Mode to edit"]);
}
