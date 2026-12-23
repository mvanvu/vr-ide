//! T8: explorer panel, file operations through it, go-to-file and focus, driven through the
//! `App` API (no terminal).

use std::fs;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::explorer;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// A project: src/{Controller/Order.php, main.rs}, tests/, composer.json, README.md.
fn project() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join("src/Controller")).unwrap();
    fs::create_dir(r.join("tests")).unwrap();
    fs::write(r.join("src/Controller/Order.php"), "<?php\n").unwrap();
    fs::write(r.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(r.join("composer.json"), "{}\n").unwrap();
    fs::write(r.join("README.md"), "# shop\n").unwrap();
    let (mut app, _) = test_app(r);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    (dir, app)
}

/// Rows as "  name" with two spaces per depth level.
fn rows(app: &App) -> Vec<String> {
    app.explorer
        .rows
        .iter()
        .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name()))
        .collect()
}

fn root_name(dir: &Path) -> String {
    dir.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn explorer_shows_root_tree() {
    let (d, app) = project();
    assert_eq!(
        rows(&app),
        [
            root_name(d.path()),
            "  src".into(),
            "  tests".into(),
            "  composer.json".into(),
            "  README.md".into(),
        ]
    );
    assert_eq!(app.explorer.rows[0].path, d.path());
    assert_eq!(app.focus, Focus::Editor);
}

fn cursor_name(app: &App) -> String {
    app.explorer.current().unwrap().name()
}

fn draw(app: &mut App, w: u16, h: u16) {
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
}

/// Left click at the explorer row showing `name`.
fn click_row(app: &mut App, name: &str, mods: KeyModifiers) {
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.name() == name)
        .unwrap_or_else(|| panic!("no row {name}: {:?}", rows(app)));
    let a = app.explorer.area;
    let y = a.y + (i - app.explorer.top) as u16;
    for kind in [
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        crossterm::event::MouseEventKind::Up(crossterm::event::MouseButton::Left),
    ] {
        app.handle_mouse(crossterm::event::MouseEvent {
            kind,
            column: a.x + 3,
            row: y,
            modifiers: mods,
        });
    }
}

#[test]
fn explorer_expand_collapse_keyboard_and_mouse() {
    let (_d, mut app) = project();
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    assert_eq!(app.focus, Focus::Explorer);
    // Keys go to the explorer, never into a buffer.
    app.handle_key(key(KeyCode::Down));
    assert_eq!(cursor_name(&app), "src");
    app.handle_key(key(KeyCode::Right));
    assert!(
        rows(&app).contains(&"    main.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    app.handle_key(key(KeyCode::Right));
    assert_eq!(cursor_name(&app), "Controller");
    app.handle_key(key(KeyCode::Enter));
    assert!(rows(&app).contains(&"      Order.php".to_string()));
    app.handle_key(key(KeyCode::Left));
    assert!(!rows(&app).contains(&"      Order.php".to_string()));
    app.handle_key(key(KeyCode::Left));
    assert_eq!(cursor_name(&app), "src");
    app.handle_key(key(KeyCode::Left));
    assert_eq!(rows(&app).len(), 5, "{:?}", rows(&app));
    app.handle_key(key(KeyCode::End));
    assert_eq!(cursor_name(&app), "README.md");
    app.handle_key(key(KeyCode::Home));
    assert_eq!(app.explorer.cursor, 0);
    app.handle_key(key(KeyCode::Char('x')));
    assert!(app.docs.is_empty());
    // Enter on a file opens it and gives the editor the keys.
    app.handle_key(key(KeyCode::End));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.active_name(), "README.md");
    assert_eq!(app.focus, Focus::Editor);

    // Mouse: a click on a folder toggles it, on a file opens it; the explorer gets focus.
    draw(&mut app, 80, 24);
    click_row(&mut app, "src", KeyModifiers::NONE);
    assert_eq!(app.focus, Focus::Explorer);
    assert!(rows(&app).contains(&"    main.rs".to_string()));
    draw(&mut app, 80, 24);
    click_row(&mut app, "main.rs", KeyModifiers::NONE);
    assert_eq!(app.active_name(), "src/main.rs");
    assert_eq!(cursor_name(&app), "main.rs");
    draw(&mut app, 80, 24);
    click_row(&mut app, "src", KeyModifiers::NONE);
    assert!(!rows(&app).contains(&"    main.rs".to_string()));
    // A click in the editor gives it focus back.
    let e = app.layout.editor;
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: e.x + 2,
        row: e.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.focus, Focus::Editor);
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

fn prompt(app: &App) -> Option<(String, Option<String>)> {
    match &app.dialog.as_ref()?.widget {
        crate::ui::dialog::DialogWidget::Prompt(p) => {
            Some((p.input.text().to_string(), p.error.clone()))
        }
        crate::ui::dialog::DialogWidget::Confirm(_) => None,
    }
}

/// Replaces the prompt's text with `s` and presses Enter.
fn submit(app: &mut App, s: &str) {
    let (text, _) = prompt(app).expect("a prompt");
    app.handle_key(key(KeyCode::End));
    for _ in 0..text.chars().count() {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(app, s);
    app.handle_key(key(KeyCode::Enter));
}

/// Puts the explorer cursor on the row at `rel` (expanding its folders) with focus.
fn select(app: &mut App, rel: &str) {
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    let target = app.root().unwrap().join(rel);
    for a in target.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if a.starts_with(app.root().unwrap()) && a != target && !app.explorer.expanded.contains(a) {
            app.explorer.expand(a).unwrap();
        }
    }
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == target)
        .unwrap_or_else(|| panic!("no row {rel}: {:?}", rows(app)));
    app.explorer.cursor = i;
    app.explorer.selected.clear();
}

#[test]
fn explorer_new_file_opens_it() {
    let (d, mut app) = project();
    let r = d.path();
    select(&mut app, "src/main.rs");
    // ctrl+n in the explorer asks File / Folder first (File is the default), then the name.
    app.handle_key(ctrl('n'));
    let kind = confirm(&app).expect("ctrl+n asks File / Folder");
    assert_eq!(kind.buttons, ["File", "Folder"]);
    assert_eq!(kind.selected, 0, "File is the default");
    app.handle_key(key(KeyCode::Enter));
    assert!(prompt(&app).is_some(), "then the name prompt");
    // Names with a slash, `..`, or an existing name are refused in the prompt.
    for bad in ["a/b.rs", "..", "main.rs"] {
        submit(&mut app, bad);
        let (_, err) = prompt(&app).unwrap_or_else(|| panic!("{bad}: prompt closed"));
        assert!(err.is_some(), "{bad}: no error shown");
    }
    assert_eq!(
        fs::read_to_string(r.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert!(!r.join("a").exists() && !r.join("src/a").exists());
    submit(&mut app, "lib.rs");
    assert!(app.dialog.is_none());
    assert_eq!(fs::read_to_string(r.join("src/lib.rs")).unwrap(), "");
    assert_eq!(app.active_name(), "src/lib.rs");
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(cursor_name(&app), "lib.rs");

    // New folder in the folder under the cursor: ctrl+n, then Folder.
    select(&mut app, "tests");
    app.handle_key(ctrl('n'));
    app.handle_key(key(KeyCode::Right));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        prompt(&app).map(|p| p.0),
        Some(String::new()),
        "folder name prompt"
    );
    submit(&mut app, "unit");
    assert!(r.join("tests/unit").is_dir());
    assert_eq!(cursor_name(&app), "unit");
    assert_eq!(app.focus, Focus::Explorer);
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn tab_paths(app: &App) -> Vec<String> {
    app.docs
        .iter()
        .map(|d| app.display_path(d.path.as_deref().unwrap()))
        .collect()
}

#[test]
fn explorer_rename_open_file_updates_tab() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    app.open_path(Path::new("src/main.rs")).unwrap();
    typ(&mut app, "x");
    app.open_path(Path::new("README.md")).unwrap();
    select(&mut app, "src/main.rs");
    app.handle_key(key(KeyCode::F(2)));
    assert_eq!(
        prompt(&app).expect("f2 opens the rename prompt").0,
        "main.rs"
    );
    // An existing name is refused; nothing moves.
    submit(&mut app, "lib.rs.tmp/x");
    assert!(prompt(&app).unwrap().1.is_some());
    fs::write(r.join("src/taken.rs"), "taken\n").unwrap();
    submit(&mut app, "taken.rs");
    assert!(prompt(&app).unwrap().1.is_some());
    assert_eq!(
        fs::read_to_string(r.join("src/taken.rs")).unwrap(),
        "taken\n"
    );
    submit(&mut app, "app.rs");
    assert!(app.dialog.is_none());
    assert!(!r.join("src/main.rs").exists());
    assert_eq!(
        fs::read_to_string(r.join("src/app.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert_eq!(tab_paths(&app), ["src/app.rs", "README.md"]);
    // The unsaved edit stays in the buffer and is saved under the new name.
    assert!(app.docs[0].is_modified());
    assert_eq!(app.docs[0].buffer.text().to_string(), "xfn main() {}\n");
    assert_eq!(cursor_name(&app), "app.rs");

    // Renaming a folder moves every tab under it.
    app.open_path(Path::new("src/Controller/Order.php"))
        .unwrap();
    select(&mut app, "src");
    app.handle_key(key(KeyCode::F(2)));
    submit(&mut app, "source");
    assert_eq!(
        tab_paths(&app),
        ["source/app.rs", "README.md", "source/Controller/Order.php"]
    );
    assert!(r.join("source/Controller/Order.php").is_file());
    app.set_active(0);
    app.run_command("file.save", crate::commands::CmdArgs::None);
    assert_eq!(
        fs::read_to_string(r.join("source/app.rs")).unwrap(),
        "xfn main() {}\n"
    );
    assert!(!r.join("src").exists());

    // The root is never renamed.
    select(&mut app, "");
    app.handle_key(key(KeyCode::F(2)));
    assert!(app.dialog.is_none());
    assert!(
        notices(&app).contains("project folder"),
        "{}",
        notices(&app)
    );
}

/// FakeTrash shared with the test after the app owns its box.
struct SharedTrash(std::rc::Rc<vr_fs::FakeTrash>);

impl vr_fs::Trash for SharedTrash {
    fn trash(&self, paths: &[PathBuf]) -> vr_fs::BatchResult {
        self.0.trash(paths)
    }
}

fn fake_trash(app: &mut App, holding: &Path) -> std::rc::Rc<vr_fs::FakeTrash> {
    let t = std::rc::Rc::new(vr_fs::FakeTrash::new(holding));
    app.trash = Box::new(SharedTrash(t.clone()));
    t
}

fn confirm(app: &App) -> Option<crate::ui::dialog::ConfirmDialog> {
    match &app.dialog.as_ref()?.widget {
        crate::ui::dialog::DialogWidget::Confirm(c) => Some(c.clone()),
        crate::ui::dialog::DialogWidget::Prompt(_) => None,
    }
}

#[test]
fn explorer_delete_confirms_then_trashes() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    let side = tempfile::tempdir().unwrap();
    let trash = fake_trash(&mut app, &side.path().join("trash"));
    app.recovery_dir = Some(side.path().join("recovery"));
    app.open_path(Path::new("README.md")).unwrap();
    typ(&mut app, "unsaved ");
    app.open_path(Path::new("composer.json")).unwrap();
    app.open_path(Path::new("src/main.rs")).unwrap();

    // src (expanded) down to README.md: src/Controller and src/main.rs sit under src.
    select(&mut app, "src/main.rs");
    select(&mut app, "src");
    app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT));
    assert_eq!(
        app.explorer.selected.len(),
        6,
        "{:?}",
        app.explorer.selected
    );
    app.handle_key(key(KeyCode::Delete));
    let c = confirm(&app).expect("delete asks first (D9)");
    assert_eq!(c.buttons, ["Move to Trash", "Cancel"]);
    assert_eq!(
        c.buttons[c.selected], "Cancel",
        "the default button is Cancel"
    );
    assert!(c.message.contains("README.md"), "{}", c.message);
    assert!(c.message.contains("recovery"), "{}", c.message);
    app.handle_key(key(KeyCode::Enter));
    assert!(trash.trashed().is_empty());
    assert!(r.join("README.md").exists());

    app.handle_key(key(KeyCode::Delete));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        trash.trashed(),
        [
            r.join("src"),
            r.join("tests"),
            r.join("composer.json"),
            r.join("README.md")
        ],
        "nested paths are dropped before the batch"
    );
    assert!(!r.join("src").exists() && !r.join("README.md").exists());
    // The unsaved buffer went to the recovery folder first; trashed files' tabs are closed.
    let rec: Vec<String> = fs::read_dir(side.path().join("recovery"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert_eq!(rec, ["unsaved # shop\n"]);
    assert!(app.docs.is_empty(), "{:?}", tab_paths(&app));
    assert_eq!(rows(&app).len(), 1, "{:?}", rows(&app));

    // The root is never trashed.
    select(&mut app, "");
    app.handle_key(key(KeyCode::Delete));
    assert!(app.dialog.is_none());
    assert!(notices(&app).contains("project folder"));

    // Per-path results: one item vanished before the confirmation, the other is trashed.
    fs::write(r.join("a.txt"), "a\n").unwrap();
    fs::write(r.join("b.txt"), "b\n").unwrap();
    app.explorer.reload_all();
    select(&mut app, "a.txt");
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    app.handle_key(key(KeyCode::Delete));
    fs::remove_file(r.join("a.txt")).unwrap();
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(!r.join("b.txt").exists());
    let n = notices(&app);
    assert!(n.contains("a.txt") && n.contains("does not exist"), "{n}");
}

#[test]
fn explorer_copy_paste_and_move() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    select(&mut app, "src/main.rs");
    app.handle_key(ctrl('c'));
    select(&mut app, "tests");
    app.handle_key(ctrl('v'));
    assert_eq!(
        fs::read_to_string(r.join("tests/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    // Pasting where the name exists never replaces it: a free "copy" name is used.
    app.handle_key(ctrl('v'));
    assert!(r.join("tests/main copy.rs").is_file());
    app.handle_key(ctrl('v'));
    assert!(r.join("tests/main copy 2.rs").is_file());
    assert_eq!(
        fs::read_to_string(r.join("tests/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    // A folder copies with everything in it; into itself is refused with its name.
    select(&mut app, "src");
    app.handle_key(ctrl('c'));
    select(&mut app, "tests");
    app.handle_key(ctrl('v'));
    assert!(r.join("tests/src/Controller/Order.php").is_file());
    select(&mut app, "src/Controller");
    app.handle_key(ctrl('v'));
    assert!(notices(&app).contains("into itself"), "{}", notices(&app));
    assert!(!r.join("src/Controller/src").exists());

    // Move: README.md (open in a tab) and composer.json into tests/.
    app.open_path(Path::new("README.md")).unwrap();
    app.active_doc_mut().unwrap().buffer.insert_text("unsaved ");
    select(&mut app, "composer.json");
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    app.run_command("explorer.move", crate::commands::CmdArgs::None);
    submit(&mut app, "no/such/dir");
    assert!(prompt(&app).unwrap().1.is_some());
    submit(&mut app, "../outside");
    assert!(
        prompt(&app)
            .unwrap()
            .1
            .unwrap()
            .contains("outside the project")
    );
    submit(&mut app, "tests");
    assert!(app.dialog.is_none());
    assert!(r.join("tests/README.md").is_file() && r.join("tests/composer.json").is_file());
    assert!(!r.join("README.md").exists());
    assert_eq!(tab_paths(&app), ["tests/README.md"]);
    assert!(app.docs[0].is_modified(), "a move keeps the unsaved buffer");
    assert_eq!(app.docs[0].buffer.text().to_string(), "unsaved # shop\n");
    // A name taken in the destination: that item stays, the error names it.
    fs::write(r.join("main.rs"), "top\n").unwrap();
    app.explorer.reload_all();
    select(&mut app, "main.rs");
    app.run_command("explorer.move", crate::commands::CmdArgs::None);
    submit(&mut app, "tests");
    assert_eq!(fs::read_to_string(r.join("main.rs")).unwrap(), "top\n");
    assert_eq!(
        fs::read_to_string(r.join("tests/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert!(
        notices(&app).contains("tests/main.rs already exists"),
        "{}",
        notices(&app)
    );
    // The root is never moved.
    select(&mut app, "");
    app.run_command("explorer.move", crate::commands::CmdArgs::None);
    assert!(app.dialog.is_none());
}

#[test]
fn explorer_reveal_active_file() {
    let (_d, mut app) = project();
    app.open_path(Path::new("src/Controller/Order.php"))
        .unwrap();
    app.explorer.visible = false;
    app.run_command("explorer.reveal", crate::commands::CmdArgs::None);
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    assert_eq!(cursor_name(&app), "Order.php");
    assert!(rows(&app).contains(&"      Order.php".to_string()));
}

#[test]
fn explorer_toggle_ignored() {
    let (d, mut app) = project();
    fs::write(d.path().join(".gitignore"), "target/\n*.log\n").unwrap();
    fs::create_dir(d.path().join("target")).unwrap();
    fs::write(d.path().join("debug.log"), "x\n").unwrap();
    app.explorer.reload_all();
    // Ignored paths are listed by default, flagged for the dimmed style.
    let shown: Vec<_> = app
        .explorer
        .rows
        .iter()
        .filter(|r| r.ignored)
        .map(|r| r.name())
        .collect();
    assert_eq!(shown, ["target", "debug.log"]);
    app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    assert!(
        !rows(&app)
            .iter()
            .any(|r| r.contains("target") || r.contains("debug.log"))
    );
    // Dotfiles follow explorer.toggle_hidden (shown by default).
    assert!(rows(&app).contains(&"  .gitignore".to_string()));
    app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    assert!(!rows(&app).contains(&"  .gitignore".to_string()));
}

#[test]
fn explorer_refreshes_on_fs_events() {
    use vr_core::FsEvent;
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    select(&mut app, "src/Controller/Order.php");
    select(&mut app, "tests");
    app.explorer.expand(&r.join("tests")).unwrap();
    select(&mut app, "src/main.rs");
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    let selected = app.explorer.selected.clone();
    assert_eq!(selected.len(), 2);

    // Created outside the editor (another program): appears; expansion and selection are kept.
    fs::write(r.join("src/added.rs"), "").unwrap();
    app.handle_fs_event(FsEvent::Created(r.join("src/added.rs")));
    assert!(
        rows(&app).contains(&"    added.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    assert!(rows(&app).contains(&"      Order.php".to_string()));
    assert_eq!(app.explorer.selected, selected);
    assert_eq!(cursor_name(&app), "tests");

    fs::rename(r.join("src/added.rs"), r.join("src/renamed.rs")).unwrap();
    app.handle_fs_event(FsEvent::Renamed(
        r.join("src/added.rs"),
        r.join("src/renamed.rs"),
    ));
    assert!(rows(&app).contains(&"    renamed.rs".to_string()));
    assert!(!rows(&app).contains(&"    added.rs".to_string()));
    fs::remove_file(r.join("src/renamed.rs")).unwrap();
    app.handle_fs_event(FsEvent::Removed(r.join("src/renamed.rs")));
    assert!(!rows(&app).contains(&"    renamed.rs".to_string()));

    // Lost events (queue overflow): Rescan re-reads every expanded folder under it.
    fs::write(r.join("tests/t1.rs"), "").unwrap();
    fs::write(r.join("src/Controller/User.php"), "").unwrap();
    app.handle_fs_event(FsEvent::Rescan(r.clone()));
    assert!(
        rows(&app).contains(&"    t1.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    assert!(rows(&app).contains(&"      User.php".to_string()));
    assert_eq!(app.explorer.selected, selected);

    // A folder removed outside: its rows go, the cursor stays in place.
    fs::remove_dir_all(r.join("src")).unwrap();
    app.handle_fs_event(FsEvent::Removed(r.join("src")));
    assert_eq!(
        rows(&app),
        [
            root_name(&r),
            "  tests".into(),
            "    t1.rs".into(),
            "  composer.json".into(),
            "  README.md".into()
        ]
    );
}

/// A folder replaced by another renamed over it is reported by the watcher as a change of the
/// folder itself, `Modified(folder)`, and as nothing else: an open folder is read again.
#[test]
fn explorer_rereads_an_open_folder_reported_changed_itself() {
    use vr_core::FsEvent;
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    app.explorer.expand(&r.join("tests")).unwrap();
    fs::create_dir(r.join("incoming")).unwrap();
    fs::write(r.join("incoming/t2.rs"), "").unwrap();
    fs::rename(r.join("incoming"), r.join("tests")).unwrap();
    app.handle_fs_event(FsEvent::Modified(r.join("tests")));
    assert!(
        rows(&app).contains(&"    t2.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    // A folder that is not open costs nothing.
    let before = explorer::reload_count();
    app.handle_fs_event(FsEvent::Modified(r.join("src")));
    assert_eq!(explorer::reload_count() - before, 0);
}

#[test]
fn explorer_follows_the_real_watcher() {
    let (d, mut app) = project();
    app.start_watcher();
    app.watch_root();
    let added = d.path().join("from_agent.txt");
    fs::write(&added, "x\n").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !rows(&app).contains(&"  from_agent.txt".to_string()) {
        assert!(std::time::Instant::now() < deadline, "{:?}", rows(&app));
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.drain_fs_events();
    }
}

#[test]
fn focus_cycle_editor_explorer() {
    let (_d, mut app) = project();
    app.keyboard_enhanced = true;
    app.open_path(Path::new("README.md")).unwrap();
    // f6 (focus.cycle): editor → explorer → editor.
    crate::app_tests::run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Explorer);
    crate::app_tests::run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Editor);
    // ctrl+b focuses the explorer, ctrl+e hides it and the editor gets the keys back.
    crate::app_tests::press(&mut app, "ctrl+b");
    assert_eq!(app.focus, Focus::Explorer);
    crate::app_tests::press(&mut app, "ctrl+e");
    assert!(!app.explorer.visible);
    assert_eq!(app.focus, Focus::Editor);
    // Hidden: focus.cycle stays in the editor; ctrl+e shows the panel again (and focuses it).
    crate::app_tests::run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Editor);
    crate::app_tests::press(&mut app, "ctrl+e");
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    app.handle_key(key(KeyCode::Esc));
    // Esc in the explorer returns to the editor.
    crate::app_tests::run(&mut app, "focus.cycle");
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.focus, Focus::Editor);
}

/// Drains index messages until the go-to-file index is built (5 s at most).
fn wait_index(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.index_rx.is_some() {
        assert!(std::time::Instant::now() < deadline, "index never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.drain_index();
    }
}

fn items(app: &App) -> Vec<String> {
    app.palette
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.title.clone())
        .collect()
}

#[test]
fn goto_file_opens_selected() {
    let (d, mut app) = project();
    fs::write(d.path().join(".gitignore"), "target/\n").unwrap();
    fs::create_dir(d.path().join("target")).unwrap();
    fs::write(d.path().join("target/OrderGen.php"), "").unwrap();
    app.handle_key(ctrl('p'));
    assert_eq!(app.focus, Focus::Palette);
    wait_index(&mut app);
    typ(&mut app, "order");
    let p = app.palette.as_ref().unwrap();
    assert_eq!(
        p.items[0].path.as_deref(),
        Some(Path::new("src/Controller/Order.php"))
    );
    assert_eq!(
        items(&app),
        ["Order.php"],
        "gitignored files are not offered (AC-9)"
    );
    app.handle_key(key(KeyCode::Enter));
    assert!(app.palette.is_none());
    assert_eq!(app.active_name(), "src/Controller/Order.php");
    assert_eq!(app.focus, Focus::Editor);

    // A file created later is found once the watcher reported it.
    fs::write(d.path().join("src/OrderService.php"), "").unwrap();
    app.handle_fs_event(vr_core::FsEvent::Created(
        d.path().join("src/OrderService.php"),
    ));
    app.handle_key(ctrl('p'));
    wait_index(&mut app);
    typ(&mut app, "ordersvc");
    assert_eq!(
        items(&app).first().map(String::as_str),
        Some("OrderService.php")
    );
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn startup_lists_leftover_temp_files_and_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir(r.join("src")).unwrap();
    let leftovers = [
        r.join(".vr-ide-save-4242-0.tmp"),
        r.join("a.txt.vr-ide-conflict-4242-1"),
        r.join("src/.main.rs.vr-tmp-4242-99-0"),
    ];
    for p in &leftovers {
        fs::write(p, "kept\n").unwrap();
    }
    fs::write(r.join("a.txt"), "a\n").unwrap();
    let (mut app, _) = test_app(r);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    let n = notices(&app);
    assert!(n.contains(".vr-ide-save-4242-0.tmp"), "{n}");
    assert!(n.contains("a.txt.vr-ide-conflict-4242-1"), "{n}");
    assert!(!n.contains("vr-tmp"), "src is not expanded yet: {n}");
    app.notices.clear();
    select(&mut app, "src/.main.rs.vr-tmp-4242-99-0");
    let src = app.root().unwrap().join("src");
    app.explorer.collapse(&src);
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    let i = app
        .explorer
        .rows
        .iter()
        .position(|row| row.path == src)
        .unwrap();
    app.explorer.cursor = i;
    app.handle_key(key(KeyCode::Right));
    assert!(
        notices(&app).contains("src/.main.rs.vr-tmp-4242-99-0"),
        "{}",
        notices(&app)
    );
    for p in &leftovers {
        assert_eq!(
            fs::read_to_string(p).unwrap(),
            "kept\n",
            "{} was touched",
            p.display()
        );
    }
}

#[test]
fn operation_errors_name_their_paths() {
    use vr_fs::FsOpError as E;
    let (d, app) = project();
    let p = |s: &str| d.path().join(s);
    let io = || std::io::Error::other("EPERM");
    let cases = [
        (
            E::CrossDevice {
                from: p("a.txt"),
                to: p("mnt/a.txt"),
            },
            &[
                "a.txt",
                "mnt/a.txt",
                "different file systems",
                "nothing was moved",
                "copy",
            ][..],
        ),
        (
            E::PartialCopy {
                to: p("dst"),
                source: Box::new(E::Io {
                    path: p("dst/x"),
                    source: io(),
                }),
            },
            &["dst", "incomplete", "dst/x", "original is untouched"][..],
        ),
        (
            E::BothNamesLeft {
                from: p("a.txt"),
                to: p("b.txt"),
                source: io(),
            },
            &["a.txt", "b.txt", "both names", "nothing was deleted"][..],
        ),
        (
            E::LeftAt {
                path: p(".a.txt.vr-tmp-1-2-3"),
                intended: p("A.txt"),
                source: Box::new(E::AlreadyExists(p("A.txt"))),
            },
            &[".a.txt.vr-tmp-1-2-3", "A.txt", "safe"][..],
        ),
        (
            E::TrashRefused {
                path: p("link"),
                reason: "another device".into(),
            },
            &["link", "not moved to the trash", "another device"][..],
        ),
        (
            E::AlreadyExists(p("src/x.rs")),
            &["src/x.rs", "already exists", "nothing was replaced"][..],
        ),
    ];
    for (e, want) in cases {
        let msg = explorer::describe(&app, &e);
        for w in want {
            assert!(msg.contains(w), "{msg:?} lacks {w:?}");
        }
        assert!(
            !msg.contains(&d.path().display().to_string()),
            "absolute path in {msg:?}"
        );
    }
}

#[test]
fn trash_of_unsaved_file_stops_when_recovery_fails() {
    let (d, mut app) = project();
    let side = tempfile::tempdir().unwrap();
    let trash = fake_trash(&mut app, &side.path().join("trash"));
    // A file where the recovery folder should be: writing there fails.
    fs::write(side.path().join("blocked"), "").unwrap();
    app.recovery_dir = Some(side.path().join("blocked/recovery"));
    app.open_path(Path::new("README.md")).unwrap();
    typ(&mut app, "mine ");
    select(&mut app, "README.md");
    app.handle_key(key(KeyCode::Delete));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(trash.trashed().is_empty());
    assert!(d.path().join("README.md").exists());
    assert_eq!(app.docs.len(), 1);
    assert!(app.docs[0].is_modified());
    assert!(
        notices(&app).contains("nothing was discarded"),
        "{}",
        notices(&app)
    );
}

/// Rename (f2) or move (explorer.move) through the explorer while a writer keeps rewriting
/// the file: no version the writer completed may be lost (`assert_versions_survive`), and an
/// open tab follows the file.
fn race_explorer(op: &str) {
    use vr_core::testutil::{RacingWriter, WriterMode, assert_versions_survive, sweep_offsets};
    const INITIAL: &[u8] = b"initial\n";
    let step = std::time::Duration::from_micros(25);
    for mode in [WriterMode::InPlace, WriterMode::TempRename] {
        for offset in sweep_offsets(20, step) {
            let dir = tempfile::tempdir().unwrap();
            let r = dir.path();
            fs::create_dir(r.join("dest")).unwrap();
            let src = r.join("src.txt");
            fs::write(&src, INITIAL).unwrap();
            let (mut app, _) = test_app(r);
            app.explorer.visible = true;
            explorer::ensure_loaded(&mut app);
            app.open_path(&src).unwrap();
            select(&mut app, "src.txt");
            let to = if op == "rename" {
                app.handle_key(key(KeyCode::F(2)));
                r.join("renamed.txt")
            } else if op == "cut" {
                app.run_command("explorer.cut", crate::commands::CmdArgs::None);
                select(&mut app, "dest");
                r.join("dest/src.txt")
            } else {
                app.run_command("explorer.move", crate::commands::CmdArgs::None);
                r.join("dest/src.txt")
            };
            if op != "cut" {
                let typed = if op == "rename" {
                    "renamed.txt"
                } else {
                    "dest"
                };
                let (text, _) = prompt(&app).unwrap();
                app.handle_key(key(KeyCode::End));
                for _ in 0..text.chars().count() {
                    app.handle_key(key(KeyCode::Backspace));
                }
                typ(&mut app, typed);
            }
            let writer = RacingWriter::start_after(
                offset,
                &src,
                mode,
                std::time::Duration::from_micros(200),
                12,
            );
            if op == "cut" {
                app.run_command("explorer.paste", crate::commands::CmdArgs::None);
            } else {
                app.handle_key(key(KeyCode::Enter));
            }
            let versions = writer.stop();
            assert!(app.dialog.is_none(), "{op}: {}", notices(&app));
            let found: Vec<Vec<u8>> = [&src, &to]
                .iter()
                .filter_map(|p| fs::read(p).ok())
                .collect();
            assert_versions_survive(INITIAL, &found, &versions);
            assert_eq!(
                app.docs[0].path.as_deref(),
                Some(to.as_path()),
                "the tab follows"
            );
        }
    }
}

#[test]
fn explorer_rename_never_loses_a_concurrent_write() {
    race_explorer("rename");
}

#[test]
fn explorer_move_never_loses_a_concurrent_write() {
    race_explorer("move");
}

#[test]
fn paste_into_own_parent_makes_a_copy_name() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    // A folder pasted next to itself (target = the project root) gets "src copy".
    select(&mut app, "src");
    app.handle_key(ctrl('c'));
    select(&mut app, "README.md");
    app.handle_key(ctrl('v'));
    assert!(
        r.join("src copy/Controller/Order.php").is_file(),
        "{}",
        notices(&app)
    );
    // The paste selected "src copy" (a folder); paste into the root again.
    select(&mut app, "README.md");
    app.handle_key(ctrl('v'));
    assert!(r.join("src copy 2/main.rs").is_file(), "{}", notices(&app));
    // A file pasted into its own folder.
    select(&mut app, "README.md");
    app.handle_key(ctrl('c'));
    app.handle_key(ctrl('v'));
    assert_eq!(
        fs::read_to_string(r.join("README copy.md")).unwrap(),
        "# shop\n"
    );
    // The originals are untouched.
    assert_eq!(fs::read_to_string(r.join("README.md")).unwrap(), "# shop\n");
    assert_eq!(
        fs::read_to_string(r.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
}

fn wheel(app: &mut App, down: bool) {
    let a = app.explorer.area;
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: if down {
            crossterm::event::MouseEventKind::ScrollDown
        } else {
            crossterm::event::MouseEventKind::ScrollUp
        },
        column: a.x + 2,
        row: a.y + 1,
        modifiers: KeyModifiers::NONE,
    });
}

fn click_at(app: &mut App, row_y: u16) {
    let a = app.explorer.area;
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: a.x + 3,
        row: a.y + row_y,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn explorer_wheel_scrolls_freely_and_clicks_hit_drawn_rows() {
    let (d, mut app) = project();
    for i in 0..60 {
        fs::write(d.path().join(format!("f{i:02}.txt")), "").unwrap();
    }
    app.explorer.reload_all();
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    app.handle_key(key(KeyCode::Down));
    draw(&mut app, 80, 24);
    // The wheel scrolls past the cursor (row 1) and the view stays there after a redraw.
    for _ in 0..4 {
        wheel(&mut app, true);
    }
    draw(&mut app, 80, 24);
    assert_eq!(app.explorer.cursor, 1);
    assert_eq!(
        app.explorer.top, 12,
        "the redraw pulled the view back to the cursor"
    );
    // A click picks the row drawn under it.
    let want = app.explorer.rows[12 + 2].name();
    click_at(&mut app, 2);
    assert_eq!(cursor_name(&app), want);
    // A wheel tick handled before the next frame: the click still hits what is on screen.
    draw(&mut app, 80, 24);
    let top = app.explorer.top;
    let want = app.explorer.rows[top + 3].name();
    wheel(&mut app, true);
    click_at(&mut app, 3);
    assert_eq!(
        cursor_name(&app),
        want,
        "click hit a row that was not drawn there"
    );
    // Keys bring the cursor back into view.
    draw(&mut app, 80, 24);
    for _ in 0..3 {
        wheel(&mut app, false);
    }
    app.handle_key(key(KeyCode::Down));
    draw(&mut app, 80, 24);
    let ex = &app.explorer;
    assert!(
        ex.cursor >= ex.top && ex.cursor < ex.top + usize::from(ex.area.height),
        "cursor {} not in view from {}",
        ex.cursor,
        ex.top
    );
}

#[test]
fn user_explorer_bindings_of_plain_keys_win_over_built_ins() {
    let (d, mut app) = project();
    let km = d.path().join("keymap.toml");
    fs::write(
        &km,
        "[explorer]\n\"space\" = \"explorer.toggle_ignored\"\n\"backspace\" = \"explorer.toggle_hidden\"\n",
    )
    .unwrap();
    let (keymap, warnings) = vr_config::Keymap::load(Some(&km));
    assert!(warnings.is_empty(), "{warnings:?}");
    app.keymap = keymap;
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    let ignored = app.explorer.tree.show_ignored();
    let hidden = app.explorer.tree.show_hidden();
    app.handle_key(key(KeyCode::Char(' ')));
    app.handle_key(key(KeyCode::Backspace));
    assert_eq!(
        app.explorer.tree.show_ignored(),
        !ignored,
        "space binding never ran"
    );
    assert_eq!(
        app.explorer.tree.show_hidden(),
        !hidden,
        "backspace binding never ran"
    );
    // Unbound typing is still swallowed, and navigation keys stay built in.
    app.handle_key(key(KeyCode::Char('q')));
    assert!(app.docs.is_empty());
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.explorer.cursor, 1);
}

#[test]
fn explorer_cut_then_paste_moves() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    assert!(crate::commands::find("explorer.cut").is_some());
    // ctrl+x is the default explorer key (D108).
    app.open_path(Path::new("README.md")).unwrap();
    app.active_doc_mut().unwrap().buffer.insert_text("unsaved ");
    select(&mut app, "README.md");
    app.handle_key(ctrl('x'));
    assert!(r.join("README.md").is_file(), "cut alone moves nothing");
    select(&mut app, "tests");
    app.handle_key(ctrl('v'));
    assert!(!r.join("README.md").exists(), "{}", notices(&app));
    assert_eq!(
        fs::read_to_string(r.join("tests/README.md")).unwrap(),
        "# shop\n"
    );
    assert_eq!(tab_paths(&app), ["tests/README.md"]);
    assert!(app.docs[0].is_modified(), "the tab keeps its unsaved edit");
    // A cut is pasted once: the paths are gone from where they were.
    app.handle_key(ctrl('v'));
    assert!(!r.join("tests/README copy.md").exists());
    assert!(!r.join("tests/tests").exists());
    // Pasting into the folder it is already in leaves it there.
    select(&mut app, "src/main.rs");
    app.handle_key(ctrl('x'));
    select(&mut app, "src");
    app.handle_key(ctrl('v'));
    assert_eq!(
        fs::read_to_string(r.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    // A name taken in the destination is never replaced.
    fs::write(r.join("tests/main.rs"), "other\n").unwrap();
    select(&mut app, "src/main.rs");
    app.handle_key(ctrl('x'));
    select(&mut app, "tests");
    app.handle_key(ctrl('v'));
    assert_eq!(
        fs::read_to_string(r.join("tests/main.rs")).unwrap(),
        "other\n"
    );
    assert!(r.join("src/main.rs").is_file());
    assert!(
        notices(&app).contains("already exists"),
        "{}",
        notices(&app)
    );
    // A folder into itself is refused; the root is never cut.
    select(&mut app, "src");
    app.handle_key(ctrl('x'));
    select(&mut app, "src/Controller");
    app.handle_key(ctrl('v'));
    assert!(r.join("src/Controller/Order.php").is_file());
    assert!(notices(&app).contains("into itself"), "{}", notices(&app));
    select(&mut app, "");
    app.handle_key(ctrl('x'));
    assert!(app.explorer.copied.is_empty());
}

#[test]
fn goto_file_keeps_selection_when_index_arrives() {
    let (d, mut app) = project();
    app.handle_key(ctrl('p'));
    wait_index(&mut app);
    app.handle_key(key(KeyCode::Esc));
    // A create makes the index stale: the next ctrl+p rebuilds it while the old one lists.
    fs::write(d.path().join("src/Other.rs"), "").unwrap();
    app.handle_fs_event(vr_core::FsEvent::Created(d.path().join("src/Other.rs")));
    app.handle_key(ctrl('p'));
    assert!(app.index_rx.is_some(), "a rebuild is running");
    typ(&mut app, "r");
    app.handle_key(key(KeyCode::Down));
    let p = app.palette.as_ref().unwrap();
    assert!(p.selected > 0, "{:?}", items(&app));
    let chosen = p.items[p.selected].path.clone();
    wait_index(&mut app);
    let p = app.palette.as_ref().unwrap();
    assert_eq!(p.items[p.selected].path, chosen, "{:?}", items(&app));
}

/// Time this thread spent on a CPU (Linux `schedstat`, ns); wall-clock time where that is not
/// readable.
enum CpuClock {
    Cpu(u64),
    Wall(std::time::Instant),
}

impl CpuClock {
    fn now_ns() -> Option<u64> {
        let s = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        s.split_whitespace().next()?.parse().ok()
    }

    fn start() -> CpuClock {
        match CpuClock::now_ns() {
            Some(ns) => CpuClock::Cpu(ns),
            None => CpuClock::Wall(std::time::Instant::now()),
        }
    }

    fn elapsed(&self) -> std::time::Duration {
        match self {
            CpuClock::Cpu(start) => std::time::Duration::from_nanos(
                CpuClock::now_ns().unwrap_or(*start).saturating_sub(*start),
            ),
            CpuClock::Wall(t) => t.elapsed(),
        }
    }
}

#[test]
fn drop_nested_keeps_order_and_scales() {
    let p = |s: &str| PathBuf::from(s);
    // Shift+End over a big expanded tree: one folder and every row below it, then as many
    // unrelated paths.
    let tree = |n: usize| {
        let mut many = vec![p("/r/big")];
        many.extend((0..n).map(|i| PathBuf::from(format!("/r/big/d{}/f{i}.txt", i % 100))));
        many.extend((0..n).map(|i| PathBuf::from(format!("/r/other{i}.txt"))));
        many
    };
    assert_eq!(explorer::drop_nested(tree(20_000)).len(), 20_001);
    // Scaling, not a wall-clock limit (a loaded machine stretches any absolute time): 4x the
    // paths costs about 4-5x when O(n log n) and 16x when quadratic. Timed in this thread's
    // CPU time, so time spent waiting for a CPU does not count; the best of several
    // interleaved runs per size drops the rest of the noise.
    let best = |n: usize, best: &mut std::time::Duration| {
        let many = tree(n);
        let t = CpuClock::start();
        let kept = explorer::drop_nested(many);
        *best = (*best).min(t.elapsed());
        assert_eq!(kept.len(), n + 1);
    };
    let (mut small, mut large) = (std::time::Duration::MAX, std::time::Duration::MAX);
    for _ in 0..5 {
        best(5_000, &mut small);
        best(20_000, &mut large);
    }
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
    assert!(
        ratio < 10.0,
        "4x the paths took {ratio:.1}x the time ({small:?} -> {large:?})"
    );
    // Order is kept; a path listed twice is acted on once.
    assert_eq!(
        explorer::drop_nested(vec![
            p("/r/src/main.rs"),
            p("/r/b"),
            p("/r/src"),
            p("/r/a b"),
            p("/r/a"),
            p("/r/a/x"),
            p("/r/b"),
        ]),
        [p("/r/b"), p("/r/src"), p("/r/a b"), p("/r/a")]
    );
}

#[test]
fn explorer_watches_only_shown_folders() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    app.start_watcher();
    app.watch_root();
    let set = |v: &[&str]| {
        v.iter()
            .map(|s| if s.is_empty() { r.clone() } else { r.join(s) })
            .collect::<std::collections::HashSet<PathBuf>>()
    };
    assert_eq!(
        app.explorer.watched,
        set(&[""]),
        "the root only, not recursive"
    );
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Right));
    assert_eq!(cursor_name(&app), "src");
    assert_eq!(app.explorer.watched, set(&["", "src"]));
    // The expanded folder's own watch reports a create in it.
    fs::write(r.join("src/new.rs"), "").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !rows(&app).contains(&"    new.rs".to_string()) {
        assert!(std::time::Instant::now() < deadline, "{:?}", rows(&app));
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.drain_fs_events();
    }
    // Collapsing ends the watch of the folder and of folders below it.
    app.handle_key(key(KeyCode::Right));
    app.handle_key(key(KeyCode::Right));
    assert_eq!(cursor_name(&app), "Controller");
    assert_eq!(app.explorer.watched, set(&["", "src", "src/Controller"]));
    app.handle_key(key(KeyCode::Up));
    app.handle_key(key(KeyCode::Left));
    assert_eq!(cursor_name(&app), "src");
    assert_eq!(app.explorer.watched, set(&[""]));
}

#[test]
fn goto_file_rebuilds_its_index_each_time_it_opens() {
    let (d, mut app) = project();
    app.handle_key(ctrl('p'));
    wait_index(&mut app);
    app.handle_key(key(KeyCode::Esc));
    // A file made where no folder is watched (nothing reported it).
    fs::create_dir_all(d.path().join("deep/er")).unwrap();
    fs::write(d.path().join("deep/er/Unseen.rs"), "").unwrap();
    app.handle_key(ctrl('p'));
    assert!(
        app.index_rx.is_some(),
        "opening go to file rebuilds the index"
    );
    wait_index(&mut app);
    typ(&mut app, "unseen");
    assert_eq!(items(&app).first().map(String::as_str), Some("Unseen.rs"));
}

#[cfg(unix)]
#[test]
fn linked_folder_outside_the_project_refuses_destructive_ops() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("x.txt"), "keep\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), r.join("link")).unwrap();
    let side = tempfile::tempdir().unwrap();
    let trash = fake_trash(&mut app, &side.path().join("trash"));
    app.explorer.reload_all();
    // Rename inside the linked folder: refused, nothing renamed.
    select(&mut app, "link/x.txt");
    app.handle_key(key(KeyCode::F(2)));
    submit(&mut app, "y.txt");
    let err = prompt(&app)
        .and_then(|p| p.1)
        .unwrap_or_else(|| notices(&app));
    assert!(err.contains("outside the project"), "{err}");
    app.dialog = None;
    assert!(outside.path().join("x.txt").is_file());
    // Trash: refused, nothing trashed.
    select(&mut app, "link/x.txt");
    app.handle_key(key(KeyCode::Delete));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(trash.trashed().is_empty());
    assert!(outside.path().join("x.txt").is_file());
    assert!(
        notices(&app).contains("outside the project"),
        "{}",
        notices(&app)
    );
    // Move (cut + paste) out of it: refused.
    select(&mut app, "link/x.txt");
    app.handle_key(ctrl('x'));
    select(&mut app, "tests");
    app.handle_key(ctrl('v'));
    assert!(outside.path().join("x.txt").is_file());
    assert!(!r.join("tests/x.txt").exists());
    // New file and paste into it stay allowed; the link itself can be trashed.
    select(&mut app, "link/x.txt");
    app.handle_key(ctrl('n'));
    app.handle_key(key(KeyCode::Enter));
    submit(&mut app, "new.txt");
    assert!(outside.path().join("new.txt").is_file());
    select(&mut app, "README.md");
    app.handle_key(ctrl('c'));
    select(&mut app, "link/x.txt");
    app.handle_key(ctrl('v'));
    assert!(
        outside.path().join("README.md").is_file(),
        "{}",
        notices(&app)
    );
    select(&mut app, "link");
    app.handle_key(key(KeyCode::Delete));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(trash.trashed().len(), 1, "{}", notices(&app));
    assert!(outside.path().join("x.txt").is_file());
}

/// REQ-UI3 (14): an ignored row is only dimmed; no dot or other marker follows its name.
#[test]
fn ignored_rows_are_dimmed_without_a_marker() {
    let (d, mut app) = project();
    fs::write(d.path().join(".gitignore"), "target/\n").unwrap();
    fs::create_dir(d.path().join("target")).unwrap();
    app.explorer.reload_all();
    app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    assert!(
        notices(&app).contains("dimmed"),
        "the notice says how ignored rows look: {}",
        notices(&app)
    );
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let buf = t.backend().buffer().clone();
    let a = app.explorer.area;
    let line = |y: u16| -> String {
        (a.x..a.x + a.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect()
    };
    let lines: Vec<String> = (a.y..a.y + a.height).map(line).collect();
    let target = lines
        .iter()
        .find(|l| l.contains("target"))
        .expect("target row");
    let target = target.trim_end_matches(['│', ' ']);
    assert!(target.ends_with("target"), "{target:?}");
    assert!(!target.contains('·'), "{target:?}");
    // The name is drawn in the dim tone.
    let y = a.y + lines.iter().position(|l| l.contains("target")).unwrap() as u16;
    let x = a.x + target[..target.find("target").unwrap()].chars().count() as u16;
    let dim = crate::theme::Theme::default().dim.fg;
    assert_eq!(buf[(x, y)].fg, dim.unwrap_or_default(), "{target:?}");
}

#[test]
fn default_layout_with_explorer_clicks_editor_and_tabs() {
    let (d, mut app) = project();
    fs::write(d.path().join("a.txt"), "abcdef\nghijkl\n").unwrap();
    app.open_path(Path::new("README.md")).unwrap();
    app.open_path(Path::new("a.txt")).unwrap();
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let l = app.layout;
    assert!(l.explorer.width > 0 && l.editor.x > 0, "{l:?}");
    let gutter = crate::ui::editor_view::gutter_width(app.active_doc().unwrap().buffer.text());
    let mouse = |kind, column, row| crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    use crossterm::event::{MouseButton, MouseEventKind as K};
    // Click at line 2, column 3 of the editor, then drag to line 1, column 2.
    app.handle_mouse(mouse(
        K::Down(MouseButton::Left),
        l.editor.x + gutter + 2,
        l.editor.y + 1,
    ));
    assert_eq!(app.focus, Focus::Editor);
    let sel = app.active_doc().unwrap().buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (9, 9));
    app.handle_mouse(mouse(
        K::Drag(MouseButton::Left),
        l.editor.x + gutter + 1,
        l.editor.y,
    ));
    app.handle_mouse(mouse(
        K::Up(MouseButton::Left),
        l.editor.x + gutter + 1,
        l.editor.y,
    ));
    let sel = app.active_doc().unwrap().buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (9, 1));
    // A click on the first tab's name activates it.
    let buf = t.backend().buffer().clone();
    let row: String = (0..80)
        .map(|x| buf[(x, l.tabs.y)].symbol().to_string())
        .collect();
    let byte = row.find("README.md").expect("tab drawn");
    let x = row[..byte].chars().count() as u16;
    app.handle_mouse(mouse(K::Down(MouseButton::Left), x + 1, l.tabs.y));
    assert_eq!(app.active_name(), "README.md");
}

#[test]
fn explorer_cut_paste_never_loses_a_concurrent_write() {
    race_explorer("cut");
}

/// FR-5: Save As to a new name in an expanded folder shows the new row at once (the
/// watcher drops our own writes, so the save refreshes the tree itself) and reveal selects
/// it.
#[test]
fn save_as_new_name_appears_in_the_explorer() {
    let (_d, mut app) = project();
    select(&mut app, "src/main.rs");
    app.open_path(Path::new("src/main.rs")).unwrap();
    app.focus = Focus::Editor;
    app.run_command("file.save_as", crate::commands::CmdArgs::None);
    submit(&mut app, "src/new.rs");
    assert!(app.dialog.is_none(), "{:?}", prompt(&app));
    assert_eq!(app.active_name(), "src/new.rs");
    assert!(
        rows(&app).contains(&"    new.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    app.run_command("explorer.reveal", crate::commands::CmdArgs::None);
    assert_eq!(cursor_name(&app), "new.rs");
}

/// FR-5: Save on a file deleted on disk recreates it, and its row comes back although the
/// watcher drops the event of that (own) write.
#[test]
fn save_recreating_a_deleted_file_brings_its_row_back() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    app.start_watcher();
    app.watch_root();
    select(&mut app, "src/main.rs");
    app.open_path(Path::new("src/main.rs")).unwrap();
    app.focus = Focus::Editor;
    fs::remove_file(r.join("src/main.rs")).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rows(&app).contains(&"    main.rs".to_string()) {
        assert!(std::time::Instant::now() < deadline, "{:?}", rows(&app));
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.drain_fs_events();
    }
    app.run_command("file.save", crate::commands::CmdArgs::None);
    assert!(r.join("src/main.rs").is_file(), "{}", notices(&app));
    assert!(
        rows(&app).contains(&"    main.rs".to_string()),
        "{:?}",
        rows(&app)
    );
    // Later events of the save (suppressed or not) keep it there.
    std::thread::sleep(std::time::Duration::from_millis(300));
    app.drain_fs_events();
    assert!(rows(&app).contains(&"    main.rs".to_string()));
}

/// FR-5: reveal of a file the tree hides (a dotfile folder while hidden files are off,
/// a gitignored file) expands nothing, watches nothing and says how to show it.
#[test]
fn reveal_of_a_hidden_or_ignored_file_says_how_to_show_it() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    fs::create_dir_all(r.join(".github/workflows")).unwrap();
    fs::write(r.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    fs::write(r.join(".gitignore"), "build/\n").unwrap();
    fs::create_dir(r.join("build")).unwrap();
    fs::write(r.join("build/out.txt"), "x\n").unwrap();
    app.watch_root();
    app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    assert!(!app.explorer.tree.show_hidden());
    app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    assert!(!app.explorer.tree.show_ignored());
    for (file, dir, hint) in [
        (".github/workflows/ci.yml", ".github", "ctrl+h"),
        ("build/out.txt", "build", "ctrl+f6"),
    ] {
        app.notices.clear();
        app.open_path(Path::new(file)).unwrap();
        app.run_command("explorer.reveal", crate::commands::CmdArgs::None);
        assert!(
            !app.explorer
                .expanded
                .iter()
                .any(|p| p.starts_with(r.join(dir))),
            "{file}: hidden folder expanded"
        );
        assert!(
            !app.explorer
                .watched
                .iter()
                .any(|p| p.starts_with(r.join(dir))),
            "{file}: hidden folder watched"
        );
        let n = notices(&app);
        assert!(n.contains(file) && n.contains(hint), "{file}: {n}");
    }
    // Once shown, reveal selects it.
    app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    app.open_path(Path::new(".github/workflows/ci.yml"))
        .unwrap();
    app.run_command("explorer.reveal", crate::commands::CmdArgs::None);
    assert_eq!(cursor_name(&app), "ci.yml");
}

/// FR-5 (D95): a rename or move onto a path that a tab already holds (its file deleted on
/// disk, D82) is refused, so one path never has two tabs.
#[test]
fn rename_or_move_onto_a_path_open_in_a_tab_is_refused() {
    use vr_core::FsEvent;
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    fs::create_dir(r.join("tests/sub")).unwrap();
    fs::write(r.join("tests/sub/main.rs"), "old\n").unwrap();
    fs::write(r.join("src/lib.rs"), "lib\n").unwrap();
    app.open_path(Path::new("src/lib.rs")).unwrap();
    app.open_path(Path::new("tests/sub/main.rs")).unwrap();
    app.open_path(Path::new("src/main.rs")).unwrap();
    for gone in ["src/lib.rs", "tests/sub/main.rs"] {
        fs::remove_file(r.join(gone)).unwrap();
        app.handle_fs_event(FsEvent::Removed(r.join(gone)));
    }
    let before = tab_paths(&app);

    // Rename src/main.rs to lib.rs: the lib.rs tab holds that path.
    select(&mut app, "src/main.rs");
    app.handle_key(key(KeyCode::F(2)));
    submit(&mut app, "lib.rs");
    let err = prompt(&app)
        .and_then(|p| p.1)
        .expect("refused in the prompt");
    assert!(err.contains("src/lib.rs") && err.contains("tab"), "{err}");
    app.handle_key(key(KeyCode::Esc));
    assert!(r.join("src/main.rs").is_file() && !r.join("src/lib.rs").exists());
    assert_eq!(tab_paths(&app), before);

    // Move src/main.rs into tests/sub: the tests/sub/main.rs tab holds that path.
    select(&mut app, "src/main.rs");
    app.run_command("explorer.move", crate::commands::CmdArgs::None);
    submit(&mut app, "tests/sub");
    assert!(app.dialog.is_none());
    assert!(
        notices(&app).contains("not moved") && notices(&app).contains("tests/sub/main.rs"),
        "{}",
        notices(&app)
    );
    assert!(r.join("src/main.rs").is_file() && !r.join("tests/sub/main.rs").exists());
    assert_eq!(tab_paths(&app), before);
}

/// FR-5: closing one of two tabs on a path keeps the watch the other one needs.
#[test]
fn closing_a_tab_keeps_the_watch_of_another_tab_on_the_path() {
    let (d, mut app) = project();
    let p = d.path().join("README.md");
    app.start_watcher();
    app.open_path(&p).unwrap();
    // Two tabs on one path cannot be made through the UI any more; build the state.
    app.docs.push(
        vr_core::Document::open_local(
            &crate::workspace::test_local(&p),
            app.settings.max_highlight_bytes,
        )
        .unwrap(),
    );
    app.views.push(crate::app::View::default());
    app.close_doc(1);
    fs::write(&p, "# changed\n").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.docs[0].buffer.text() != "# changed\n" {
        assert!(
            std::time::Instant::now() < deadline,
            "the remaining tab lost its watch"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.drain_fs_events();
    }
}

/// A rename onto an existing file that is also open in a tab reports the name as taken,
/// not "not on disk".
#[test]
fn rename_onto_an_existing_open_file_says_it_exists() {
    let (_d, mut app) = project();
    app.open_path(Path::new("README.md")).unwrap();
    select(&mut app, "composer.json");
    app.handle_key(key(KeyCode::F(2)));
    submit(&mut app, "README.md");
    let err = prompt(&app)
        .and_then(|p| p.1)
        .expect("refused in the prompt");
    assert!(
        err.contains("already exists") && !err.contains("not on disk"),
        "{err}"
    );
}

/// FR-8: saving a file the tree filters out (hidden, gitignored) re-reads nothing: the missing
/// row is not stale, and a save runs on the UI thread.
#[test]
fn saving_a_filtered_file_does_not_re_read_the_folder() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    fs::write(r.join(".env"), "A=1\n").unwrap();
    app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    assert!(!app.explorer.tree.show_hidden());
    app.open_path(Path::new(".env")).unwrap();
    app.focus = Focus::Editor;
    assert!(!rows(&app).contains(&"  .env".to_string()));
    let base = explorer::reload_count();
    for _ in 0..3 {
        app.run_command("file.save", crate::commands::CmdArgs::None);
    }
    assert_eq!(explorer::reload_count() - base, 1, "one re-read, then none");
    // Showing hidden files lists it again; a later save still costs nothing.
    app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    assert!(
        rows(&app).contains(&"  .env".to_string()),
        "{:?}",
        rows(&app)
    );
    let base = explorer::reload_count();
    app.run_command("file.save", crate::commands::CmdArgs::None);
    assert_eq!(explorer::reload_count(), base);
}

/// FR-8 qp1: editing .gitignore forgets which saved files were filtered, so a file that is
/// no longer ignored gets its row on its next save.
#[test]
fn unignoring_a_saved_file_shows_its_row_on_the_next_save() {
    let (d, mut app) = project();
    let r = d.path().to_path_buf();
    fs::write(r.join(".gitignore"), "x.txt\n").unwrap();
    fs::write(r.join("x.txt"), "x\n").unwrap();
    if app.explorer.tree.show_ignored() {
        app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    }
    app.explorer.reload_all();
    app.open_path(Path::new("x.txt")).unwrap();
    app.focus = Focus::Editor;
    assert!(
        !rows(&app).contains(&"  x.txt".to_string()),
        "{:?}",
        rows(&app)
    );
    app.run_command("file.save", crate::commands::CmdArgs::None);
    fs::write(r.join(".gitignore"), "").unwrap();
    explorer::on_fs_event(&mut app, &vr_core::FsEvent::Modified(r.join(".gitignore")));
    app.run_command("file.save", crate::commands::CmdArgs::None);
    assert!(
        rows(&app).contains(&"  x.txt".to_string()),
        "{:?}",
        rows(&app)
    );
}

/// FR-10: the explorer starts hidden (user 21:02, amends D101); ctrl+e shows it.
#[test]
fn explorer_is_hidden_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(
        dir.path().to_path_buf(),
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    assert!(!app.explorer.visible);
    assert_eq!(app.focus, Focus::Editor);
}

/// FR-10: ctrl+e on a hidden explorer shows it and gives it the keys, so the arrows move
/// the tree cursor at once (the user's report: arrows did nothing in the tree).
#[test]
fn ctrl_e_shows_and_focuses_the_explorer_so_arrows_move() {
    let (_d, mut app) = project();
    app.open_path(Path::new("README.md")).unwrap();
    app.explorer.visible = false;
    app.handle_key(ctrl('e'));
    assert!(app.explorer.visible);
    assert!(app.palette.is_none(), "ctrl+e is no longer Go to File");
    assert_eq!(app.focus, Focus::Explorer);
    draw(&mut app, 80, 24);
    let start = app.explorer.cursor;
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.explorer.cursor, start + 1);
    let folder = cursor_name(&app);
    app.handle_key(key(KeyCode::Right));
    assert!(
        app.explorer.expanded.iter().any(|p| p.ends_with(&folder)),
        "Right expands {folder}"
    );
    app.handle_key(key(KeyCode::Up));
    assert_eq!(app.explorer.cursor, start);
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "# shop\n"
    );
}

/// FR-10: ctrl+e on a shown explorer hides it and the editor gets the keys, whether the
/// explorer or the editor had them.
#[test]
fn ctrl_e_hides_the_explorer_and_returns_focus_to_the_editor() {
    let (_d, mut app) = project();
    app.open_path(Path::new("README.md")).unwrap();
    for focus in [Focus::Explorer, Focus::Editor] {
        app.explorer.visible = true;
        app.focus = focus;
        app.handle_key(ctrl('e'));
        assert!(!app.explorer.visible, "from {focus:?}");
        assert_eq!(app.focus, Focus::Editor, "from {focus:?}");
        assert!(app.palette.is_none());
    }
    // Keys typed now go to the file, not the hidden tree.
    app.handle_key(key(KeyCode::Char('x')));
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "x# shop\n"
    );
}

/// FR-10: ctrl+e acts in every place ctrl+b does (editor, explorer, find bar, search
/// panel, palette), shown or hidden.
#[test]
fn ctrl_e_works_wherever_ctrl_b_does() {
    fn setup(app: &mut App, place: &str, shown: bool) {
        app.explorer.visible = shown;
        app.focus = Focus::Editor;
        let ok = match place {
            "editor" => true,
            "explorer" => {
                app.explorer.visible = true;
                app.focus = Focus::Explorer;
                true
            }
            "find bar" => app.run_command("find.open", crate::commands::CmdArgs::None),
            "search panel" => app.run_command("search.project", crate::commands::CmdArgs::None),
            "palette" => app.run_command("app.palette", crate::commands::CmdArgs::None),
            _ => unreachable!(),
        };
        assert!(ok, "{place}");
    }
    // The find box (either scope) sits above the editor: only the explorer is in the column.
    fn side(app: &App) -> bool {
        app.explorer.visible
    }
    for place in ["editor", "explorer", "find bar", "search panel", "palette"] {
        for shown in [false, true] {
            let (_d, mut app) = project();
            app.open_path(Path::new("README.md")).unwrap();
            setup(&mut app, place, shown);
            let before = side(&app);
            app.handle_key(ctrl('b'));
            let b_acts = side(&app) != before;
            let (_d2, mut app) = project();
            app.open_path(Path::new("README.md")).unwrap();
            setup(&mut app, place, shown);
            let before = side(&app);
            app.handle_key(ctrl('e'));
            let e_acts = side(&app) != before;
            if b_acts {
                assert!(e_acts, "ctrl+e does nothing in the {place} (shown {shown})");
            }
            // Hiding gives the editor the keys; showing gives them to the tree.
            if e_acts {
                let want = if app.explorer.visible {
                    Focus::Explorer
                } else {
                    Focus::Editor
                };
                assert_eq!(app.focus, want, "{place} (shown {shown})");
            }
        }
    }
}

#[test]
fn explorer_names_take_their_kind_colour() {
    let (_d, mut app) = project();
    let theme = crate::theme::Theme::with_depth(crate::theme::ColorDepth::TrueColor);
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
    t.draw(|f| crate::ui::render_with(f, &mut app, &theme))
        .unwrap();
    let area = app.explorer.area;
    let buf = t.backend().buffer().clone();
    let fg_of = |name: &str| {
        let i = app
            .explorer
            .rows
            .iter()
            .position(|r| r.name() == name)
            .unwrap();
        let y = area.y + (i - app.explorer.top) as u16;
        let x = area.x + 2 * app.explorer.rows[i].depth as u16 + 2;
        buf[(x, y)].fg
    };
    let want = |k| theme.explorer(k).fg.unwrap();
    assert_eq!(fg_of("src"), want(crate::theme::ExplorerKind::Folder));
    assert_eq!(
        fg_of("composer.json"),
        want(crate::theme::ExplorerKind::Config)
    );
    assert_eq!(fg_of("README.md"), want(crate::theme::ExplorerKind::Docs));
}

// ---- S3: one section per place (plan ssh-ws §1/§2, AC-S1/S3/S5/S6, SEC-S2/S8) --------------

use crate::commands::explorer_ssh::SshRowKind;
use crate::places::{Live, PlaceId, SshState, SshWorkspace};
use crate::remote_explorer_tests::snapshot as tree_of;

/// A window whose own folder `W` is on this disk (holding `local-only.txt`, `src/a.rs`) and an
/// SSH place on the same path string: the testkit server serves `W` from under its prefix,
/// holding `server-only.txt`, `src/b.rs`. Only a section that really lists through its own
/// place's file system shows the server's names.
pub(crate) struct TwoPlaces {
    _tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    _handle: vr_remote::testkit::ServerHandle,
    pub(crate) app: App,
    pub(crate) ssh: PlaceId,
    /// `W` on this disk (the window's folder).
    pub(crate) local: PathBuf,
    /// `W` as the server keeps it.
    pub(crate) server: PathBuf,
}

pub(crate) fn two_places(target: &str, host: &str) -> TwoPlaces {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let local = base.join("w");
    let prefix = base.join("srv");
    let server = prefix.join(local.strip_prefix("/").unwrap());
    for (dir, files) in [
        (&local, ["local-only.txt", "src/a.rs"]),
        (&server, ["server-only.txt", "src/b.rs"]),
    ] {
        for f in files {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, f).unwrap();
        }
    }
    let (mut app, _) = test_app(&local);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let rfs = vr_remote::fs::RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    let id = app.places.reserve_id();
    let live = Live {
        remote,
        fs: vr_fs::PlaceFs::remote(id, std::sync::Arc::new(rfs)).unwrap(),
        link: None,
        life: None,
    };
    let mut ws = SshWorkspace::new(id, target, host, [0; 16], SshState::Live(Box::new(live)));
    ws.ws.add_checked(local.clone()).unwrap();
    app.places.insert(ws).unwrap();
    explorer::sync_places(&mut app);
    TwoPlaces {
        _tmp: tmp,
        _install: install,
        _handle: handle,
        app,
        ssh: id,
        local,
        server,
    }
}

/// Rows as "<place> <indent><name>" ("L" for the window's own, "S<n>" for SSH place n).
/// Shows the SSH section the way the registry will: one connection per section, connected
/// while its place is live, offline otherwise (a test fake of the owner's view).
fn show_ssh(app: &mut App) {
    use crate::ssh_conn::model::{ConnId, ConnState, Fail};
    let conns = app
        .explorer
        .sections
        .iter()
        .map(|s| crate::commands::explorer_ssh::SshConn {
            id: ConnId([s.place.0 as u8; 16]),
            name: s.title.clone(),
            user: None,
            host: String::new(),
            state: if s.live {
                ConnState::Connected { place: s.place }
            } else {
                ConnState::Failed {
                    fail: Fail::Offline,
                    details: None,
                }
            },
            place: Some(s.place),
        })
        .collect();
    app.explorer
        .set_ssh(Some(crate::commands::explorer_ssh::SshView {
            store_refused: None,
            conns,
        }));
}

fn placed_rows(app: &App) -> Vec<String> {
    app.explorer
        .rows
        .iter()
        .map(|r| {
            let place = if r.place == app.explorer.place {
                "L".to_string()
            } else {
                format!("S{}", r.place.0)
            };
            format!("{place} {}{}", "  ".repeat(r.depth), r.name())
        })
        .collect()
}

/// Puts the cursor on the row of `place` at `path` (headers excluded).
fn cursor_to(app: &mut App, place: PlaceId, path: &Path) {
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == place && !r.header && r.path == path)
        .unwrap_or_else(|| panic!("no row {path:?} of {place:?}: {:?}", placed_rows(app)));
    app.explorer.cursor = i;
    app.explorer.selected.clear();
    app.explorer.sel_place = None;
}

fn row_of<'a>(app: &'a App, place: PlaceId, path: &Path) -> &'a explorer::Row {
    app.explorer
        .rows
        .iter()
        .find(|r| r.place == place && !r.header && r.path == path)
        .unwrap()
}

#[test]
fn same_path_two_sections_separate_state() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    let local_before = tree_of(&t.local);
    let server_before = tree_of(&t.server);
    // AC-S1: the window's folder, then the SSH section with the server's own files.
    assert_eq!(
        placed_rows(app),
        [
            "L w",
            "L   src",
            "L   local-only.txt",
            &format!("S{} w", ssh.0),
            &format!("S{}   src", ssh.0),
            &format!("S{}   server-only.txt", ssh.0),
        ]
    );
    let sec = app.explorer.section(ssh).unwrap();
    assert!(sec.live && sec.tree.place == ssh);

    // Opening `src` in the SSH section opens it there only (keyed by place, SEC-S2).
    app.focus = Focus::Explorer;
    cursor_to(app, ssh, &w.join("src"));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.explorer.is_expanded(row_of(app, ssh, &w.join("src"))));
    assert!(
        !app.explorer
            .is_expanded(row_of(app, PlaceId::LOCAL, &w.join("src")))
    );
    assert!(!app.explorer.expanded.contains(&w.join("src")));
    assert!(placed_rows(app).contains(&format!("S{}     b.rs", ssh.0)));
    assert!(!placed_rows(app).iter().any(|r| r.ends_with("a.rs")));
    // ...and the same path opened on this machine stays its own.
    cursor_to(app, PlaceId::LOCAL, &w.join("src"));
    app.handle_key(key(KeyCode::Enter));
    assert!(placed_rows(app).contains(&"L     a.rs".to_string()));
    cursor_to(app, ssh, &w.join("src"));
    app.handle_key(key(KeyCode::Left));
    assert!(!app.explorer.is_expanded(row_of(app, ssh, &w.join("src"))));
    assert!(
        app.explorer
            .is_expanded(row_of(app, PlaceId::LOCAL, &w.join("src")))
    );

    // A selection is on one place: the same paths on the other place are not selected.
    cursor_to(app, PlaceId::LOCAL, &w.join("src"));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert!(
        app.explorer
            .is_selected(row_of(app, PlaceId::LOCAL, &w.join("src")))
    );
    assert!(!app.explorer.is_selected(row_of(app, ssh, &w.join("src"))));
    // Shift+Down onto the SSH rows is refused: no selection is made there.
    show_ssh(app);
    let header = (app.explorer.rows.iter())
        .position(|r| r.ssh == Some(SshRowKind::Header))
        .unwrap();
    app.explorer.cursor = header - 2;
    app.handle_key(key(KeyCode::Down));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert!(app.explorer.selected.is_empty());
    assert_eq!(app.explorer.sel_place, None);
    // Among the section's own files the selection is on that place.
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == ssh && r.ssh.is_none())
        .unwrap();
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.explorer.sel_place, Some(ssh));
    assert!(
        app.explorer
            .rows
            .iter()
            .filter(|r| app.explorer.is_selected(r))
            .all(|r| r.place == ssh && !r.header)
    );
    // Copying on the window's folder keeps its place with the paths.
    cursor_to(app, PlaceId::LOCAL, &w.join("local-only.txt"));
    app.run_command("explorer.copy", crate::commands::CmdArgs::None);
    assert_eq!(app.explorer.copied_place, Some(PlaceId::LOCAL));

    // A removed place takes its section with it; the window's folder keeps its state.
    app.places.remove(ssh);
    explorer::sync_places(app);
    assert!(app.explorer.sections.is_empty());
    assert!(app.explorer.expanded.contains(&w.join("src")));
    assert!(placed_rows(app).iter().all(|r| r.starts_with("L ")));
    assert_eq!(tree_of(&t.local), local_before, "nothing local changed");
    assert_eq!(
        tree_of(&t.server),
        server_before,
        "nothing on the server changed"
    );
}

#[test]
fn paste_across_places_refused() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    app.focus = Focus::Explorer;
    let local_before = tree_of(&t.local);
    let server_before = tree_of(&t.server);
    let refused = app.t("explorer.cross_place").to_string();
    let only_notice = |app: &mut App| {
        let n: Vec<String> = app.notices.iter().map(|n| n.text.clone()).collect();
        app.notices.clear();
        n
    };
    for cut in [false, true] {
        // This machine → the server.
        cursor_to(app, PlaceId::LOCAL, &w.join("local-only.txt"));
        let what = if cut { "explorer.cut" } else { "explorer.copy" };
        app.run_command(what, crate::commands::CmdArgs::None);
        app.notices.clear();
        cursor_to(app, ssh, &w.join("src"));
        app.run_command("explorer.paste", crate::commands::CmdArgs::None);
        assert_eq!(
            only_notice(app),
            std::slice::from_ref(&refused),
            "local → ssh, cut {cut}"
        );
        assert_eq!(crate::place_jobs::pending(app), 0, "no job started");
        // The copied paths stay for a paste on their own place.
        assert_eq!(app.explorer.copied, [w.join("local-only.txt")]);
        assert_eq!(app.explorer.cut, cut);
        // The server → this machine.
        cursor_to(app, ssh, &w.join("server-only.txt"));
        app.run_command(what, crate::commands::CmdArgs::None);
        assert_eq!(app.explorer.copied_place, Some(ssh));
        app.notices.clear();
        cursor_to(app, PlaceId::LOCAL, &w.join("src"));
        app.run_command("explorer.paste", crate::commands::CmdArgs::None);
        assert_eq!(
            only_notice(app),
            std::slice::from_ref(&refused),
            "ssh → local, cut {cut}"
        );
        assert_eq!(crate::place_jobs::pending(app), 0);
        assert_eq!(app.explorer.copied, [w.join("server-only.txt")]);
    }
    // Two SSH places: one host's paths never go to the other either.
    let other = app.places.test_add("alice@other");
    explorer::sync_places(app);
    show_ssh(app);
    let id = crate::ssh_conn::model::ConnId([other.0 as u8; 16]);
    let row = app
        .explorer
        .rows
        .iter()
        .position(|r| r.ssh == Some(SshRowKind::Connection(id)))
        .unwrap();
    app.explorer.cursor = row;
    app.run_command("explorer.paste", crate::commands::CmdArgs::None);
    assert_eq!(only_notice(app), [refused]);
    // Nothing was read or written anywhere: both trees as they were.
    assert_eq!(tree_of(&t.local), local_before);
    assert_eq!(tree_of(&t.server), server_before);
}

#[test]
fn section_header_validated_target_only() {
    let mut t = two_places("bob@devbox", "evil\u{1b}[31mHOST\u{202e}gnp.exe");
    let app = &mut t.app;
    // A place made without a validated target shows the fixed placeholder, never the host.
    let id = app.places.reserve_id();
    let ws = SshWorkspace::new(
        id,
        "",
        "evil-host-word",
        [0; 16],
        SshState::Disconnected { gave_up: true },
    );
    app.places.insert(ws).unwrap();
    explorer::sync_places(app);
    show_ssh(app);
    let titles: Vec<String> = app
        .explorer
        .rows
        .iter()
        .filter(|r| matches!(r.ssh, Some(SshRowKind::Connection(_))))
        .map(|r| r.name())
        .collect();
    assert_eq!(
        titles,
        [
            "SSH: bob@devbox".to_string(),
            format!("SSH: {}", crate::places::NO_TARGET)
        ]
    );
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 20)).unwrap();
    term.draw(|f| crate::ui::render(f, app)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("SSH: bob@devbox"), "{text}");
    // Disconnected: the title as it is, the state on the line under it.
    assert!(text.contains("SSH: (ssh)"), "{text}");
    assert!(text.contains(app.t("ssh_conn.row_offline")), "{text}");
    for word in ["HOST", "evil", "\u{202e}", "\u{1b}"] {
        assert!(!text.contains(word), "{word:?} drawn: {text}");
    }
    // A target is drawn made visible, whatever it holds (it is validated before it gets here).
    assert_eq!(
        explorer::section_title("bob@dev\u{202e}box"),
        format!(
            "SSH: {}",
            crate::ui::safe_text::sanitize("bob@dev\u{202e}box")
        )
    );
    assert!(!explorer::section_title("bob@dev\u{202e}box").contains('\u{202e}'));
}

#[test]
fn disconnected_connection_row_lists_no_folders_and_takes_no_file_command() {
    let (_d, mut app) = project();
    let id = app.places.test_add("bob@devbox");
    let p = PathBuf::from("/nonexistent-s3/home/bob/p");
    let gone = PathBuf::from("/nonexistent-s3/home/bob/gone");
    {
        let s = app.places.ssh_mut(id).unwrap();
        s.ws.add_checked(p.clone()).unwrap();
        s.missing.push(gone.clone());
    }
    explorer::sync_places(&mut app);
    show_ssh(&mut app);
    // Disconnected: the connection row and its state line alone; nothing read.
    let tail: Vec<String> = placed_rows(&app)
        .into_iter()
        .skip_while(|r| !r.contains("SSH"))
        .collect();
    assert_eq!(
        tail,
        [
            "L SSH: bob@devbox".to_string(),
            "L   SSH: bob@devbox".to_string()
        ]
    );
    let sec = app.explorer.section(id).unwrap();
    assert!(!sec.live && sec.tree.children.is_empty() && !sec.tree.is_loaded());
    assert!(sec.tree.roots.iter().any(|r| r.path == gone && r.missing));
    app.focus = Focus::Explorer;
    // The connection row and its state line take no file command: one notice each names the
    // connection, nothing is read.
    for row in [
        app.explorer
            .rows
            .iter()
            .position(|r| matches!(r.ssh, Some(SshRowKind::Connection(_))))
            .unwrap(),
        app.explorer
            .rows
            .iter()
            .position(|r| matches!(r.ssh, Some(SshRowKind::Status(_))))
            .unwrap(),
    ] {
        app.explorer.cursor = row;
        app.notices.clear();
        app.run_command("explorer.delete", crate::commands::CmdArgs::None);
        app.run_command("explorer.rename", crate::commands::CmdArgs::None);
        let n: Vec<String> = app.notices.iter().map(|n| n.text.clone()).collect();
        let off = app.tf(
            "ssh_conn.not_connected_row",
            &[("name", &"SSH: bob@devbox")],
        );
        assert_eq!(n, [off.clone(), off]);
        assert!(app.dialog.is_none());
    }
}

#[test]
fn live_section_rows_take_file_commands_there() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    let server_before = tree_of(&t.server);
    draw(app, 80, 24);
    show_ssh(app);
    draw(app, 80, 24);
    let header = app.explorer.rows.iter().position(|r| r.header).unwrap();
    let a = app.explorer.area;
    // The SSH header is no folder: a file command there says so and does nothing.
    app.explorer.cursor = header;
    app.notices.clear();
    app.run_command("explorer.rename", crate::commands::CmdArgs::None);
    assert_eq!(notice_texts(app), [app.t("ssh_conn.on_section_row")]);
    assert!(app.dialog.is_none());
    // A file command on a row of the section opens its dialog fixed to that row's place;
    // nothing is read or written before it is answered.
    use crate::commands::dialog::DialogAction;
    for cmd in [
        "explorer.new_folder",
        "explorer.rename",
        "explorer.delete",
        "explorer.move",
    ] {
        cursor_to(app, ssh, &w.join("server-only.txt"));
        app.notices.clear();
        app.run_command(cmd, crate::commands::CmdArgs::None);
        assert!(notice_texts(app).is_empty(), "{cmd}");
        let place = match app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::NewEntry { place, .. })
            | Some(DialogAction::Rename(place, _))
            | Some(DialogAction::MoveTo(place, _))
            | Some(DialogAction::Trash(place, _)) => *place,
            other => panic!("{cmd}: {other:?}"),
        };
        assert_eq!(place, ssh, "{cmd}");
        app.handle_key(key(KeyCode::Esc));
        assert!(app.dialog.is_none(), "{cmd}");
    }
    // Search in Folder scopes the search to the section's folder on its own place.
    cursor_to(app, ssh, &w.join("src"));
    app.run_command("explorer.search_folder", crate::commands::CmdArgs::None);
    assert!(notice_texts(app).is_empty());
    assert_eq!(app.search.place, ssh);
    assert_eq!(app.search.folder.as_deref(), Some(w.join("src").as_path()));
    app.focus = Focus::Explorer;
    // Enter on a server file opens the server's bytes in a tab of that place, never the local
    // disk's file of the same path.
    cursor_to(app, ssh, &w.join("server-only.txt"));
    app.handle_key(key(KeyCode::Enter));
    assert!(jobs_done(app));
    assert_eq!(
        tab_text(app, ssh, &w.join("server-only.txt")),
        "server-only.txt"
    );
    assert!(
        app.docs
            .iter()
            .zip(&app.views)
            .all(|(d, v)| v.place == ssh || d.path.as_deref() != Some(&w.join("server-only.txt")))
    );
    // Its menu offers the file commands of a live place (Paste once something is copied).
    app.focus = Focus::Explorer;
    crate::commands::explorer_menu::open(app, a.x + 2, a.y + 2);
    assert_eq!(
        app.explorer.cursor_place(),
        ssh,
        "the menu is a section row's"
    );
    let enabled: Vec<&str> = app
        .explorer
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .filter(|i| i.enabled)
        .filter_map(|i| match i.action {
            crate::commands::explorer_menu::MenuAction::Command(c) => Some(c),
            _ => None,
        })
        .collect();
    for cmd in [
        "explorer.new",
        "explorer.copy",
        "explorer.cut",
        "explorer.delete",
    ] {
        assert!(enabled.contains(&cmd), "{cmd}: {enabled:?}");
    }
    assert!(!enabled.contains(&"explorer.paste"), "{enabled:?}");
    assert_eq!(tree_of(&t.server), server_before);
}

#[test]
fn ssh_section_snapshots() {
    // AC-S6: the window's folder, a live SSH section opened one level, a disconnected one
    // with a folder the server no longer has; 120x40 and 80x24.
    for (w, h) in [(120, 40), (80, 24)] {
        let mut t = two_places("bob@devbox", "devbox");
        let app = &mut t.app;
        let id = app.places.test_add("alice@build-01");
        app.places
            .ssh_mut(id)
            .unwrap()
            .missing
            .push(PathBuf::from("/srv/old-release"));
        explorer::sync_places(app);
        // A local file open, so no temporary path shows (the welcome screen names the folder).
        app.open_path(&t.local.join("src/a.rs")).unwrap();
        app.focus = Focus::Explorer;
        cursor_to(app, t.ssh, &t.local.join("src"));
        app.handle_key(key(KeyCode::Enter));
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::render(f, app)).unwrap();
        insta::assert_snapshot!(format!("ssh_sections_{w}x{h}"), term.backend());
    }
}

/// A left click on the explorer's row `i`.
fn click_row_at(app: &mut App, i: usize) {
    let a = app.explorer.area;
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: a.x + 2,
        row: a.y + (i - app.explorer.top) as u16,
        modifiers: KeyModifiers::NONE,
    });
}

fn notice_texts(app: &mut App) -> Vec<String> {
    let n = app.notices.iter().map(|n| n.text.clone()).collect();
    app.notices.clear();
    n
}

#[test]
fn missing_section_folder_never_read_on_enter_click_or_reconnect() {
    let mut t = two_places("bob@devbox", "devbox");
    // `old` beside `W`: the server has it again, the place keeps it as missing (AC-S5).
    let old = t.local.parent().unwrap().join("old");
    let on_server = t.server.parent().unwrap().join("old");
    fs::create_dir_all(&on_server).unwrap();
    fs::write(on_server.join("back.txt"), "x").unwrap();
    let (app, ssh) = (&mut t.app, t.ssh);
    app.places.ssh_mut(ssh).unwrap().missing.push(old.clone());
    explorer::sync_places(app);
    let unread = |app: &App, step: &str| {
        let s = app.explorer.section(ssh).unwrap();
        assert!(
            !s.tree.children.contains_key(&old) && !s.tree.expanded.contains(&old),
            "{step}: {:?}",
            placed_rows(app)
        );
        assert!(row_of(app, ssh, &old).missing, "{step}");
        assert!(
            !placed_rows(app).iter().any(|r| r.ends_with("back.txt")),
            "{step}"
        );
    };
    unread(app, "synced");
    let said = app.tf(
        "explorer.missing_elsewhere",
        &[
            ("place", &"SSH: bob@devbox"),
            ("path", &old.display().to_string()),
        ],
    );
    // Enter, Right and a click on it read nothing; each says why once.
    app.focus = Focus::Explorer;
    cursor_to(app, ssh, &old);
    app.notices.clear();
    app.handle_key(key(KeyCode::Enter));
    unread(app, "enter");
    assert_eq!(notice_texts(app), std::slice::from_ref(&said));
    app.handle_key(key(KeyCode::Right));
    unread(app, "right");
    assert_eq!(notice_texts(app), std::slice::from_ref(&said));
    draw(app, 80, 24);
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == ssh && r.path == old)
        .unwrap();
    click_row_at(app, i);
    unread(app, "click");
    assert_eq!(notice_texts(app), std::slice::from_ref(&said));
    // Reconnect: a folder open before the drop and missing since is not read again.
    let live = std::mem::replace(
        &mut app.places.ssh_mut(ssh).unwrap().state,
        SshState::Disconnected { gave_up: false },
    );
    explorer::sync_places(app);
    let sec = app
        .explorer
        .sections
        .iter_mut()
        .find(|s| s.place == ssh)
        .unwrap();
    assert!(!sec.live);
    sec.tree.expanded.insert(old.clone());
    app.places.ssh_mut(ssh).unwrap().state = live;
    explorer::sync_places(app);
    assert!(app.explorer.section(ssh).unwrap().live);
    unread(app, "reconnected");
    assert!(placed_rows(app).contains(&format!("S{}   server-only.txt", ssh.0)));
}

#[test]
fn offline_connection_row_and_state_line_show_at_both_sizes_and_read_in_light() {
    use crate::theme::Theme;
    use ratatui::style::{Color, Modifier};
    for (w, h) in [(120, 40), (80, 24)] {
        let mut t = two_places("bob@devbox", "devbox");
        let app = &mut t.app;
        let id = app.places.test_add("alice@build-01");
        explorer::sync_places(app);
        show_ssh(app);
        crate::app_tests::keep_editor_shown(app);
        let want = format!(
            "{} · {}",
            app.t("ssh_conn.row_offline"),
            app.t("ssh_conn.act_retry")
        );
        app.focus = Focus::Editor;
        let cid = crate::ssh_conn::model::ConnId([id.0 as u8; 16]);
        let conn = app
            .explorer
            .rows
            .iter()
            .position(|r| r.ssh == Some(SshRowKind::Connection(cid)))
            .unwrap();
        let status = conn + 1;
        assert_eq!(app.explorer.rows[status].ssh, Some(SshRowKind::Status(cid)));
        let theme = Theme::default();
        for on_cursor in [false, true] {
            // The cursor on the state line while the explorer has no focus: neutral grey.
            app.explorer.cursor = if on_cursor { status } else { 0 };
            let mut term =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            term.draw(|f| crate::ui::render_with(f, app, &theme))
                .unwrap();
            let buf = term.backend().buffer().clone();
            let a = app.explorer.area;
            let y = a.y + (conn - app.explorer.top) as u16;
            let line = |y: u16| -> String {
                (a.x..a.x + a.width - 1)
                    .map(|x| buf[(x, y)].symbol())
                    .collect()
            };
            let at = format!("{w}x{h} cursor={on_cursor}");
            // The row: chevron, the state's glyph and the name (cut to the panel), bold.
            assert!(
                line(y).starts_with("▸ ! SSH: alice@b"),
                "{at}: {:?}",
                line(y)
            );
            assert!(buf[(a.x + 4, y)].modifier.contains(Modifier::BOLD), "{at}");
            // The state and its action, on its own line under it, whole.
            assert_eq!(line(y + 1).trim(), want, "{at}");
            let x = a.x + (line(y + 1).len() - line(y + 1).trim_start().len()) as u16;
            let cell = &buf[(x, y + 1)];
            if on_cursor {
                assert_eq!(cell.fg, theme.text.fg.unwrap_or(Color::Reset), "{at}");
                assert_eq!(Some(cell.bg), theme.list_idle.bg, "{at}");
            } else {
                assert_eq!(Some(cell.fg), theme.error.fg, "{at}");
            }
        }
    }
}
#[test]
fn section_file_click_and_enter_open_the_servers_file_in_its_place() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    let file = w.join("server-only.txt");
    app.focus = Focus::Explorer;
    draw(app, 80, 24);
    app.notices.clear();
    // A click opens the server's file as a click on a local row does, quietly.
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == ssh && r.path == file)
        .unwrap();
    click_row_at(app, i);
    assert!(jobs_done(app));
    // The cursor stays on the row it was on.
    let on = app.explorer.current().map(|r| (r.place, r.path.clone()));
    assert_eq!(on, Some((ssh, file.clone())));
    assert!(notice_texts(app).is_empty());
    assert_eq!(tab_text(app, ssh, &file), "server-only.txt");
    // Enter on it again keeps that one tab of the place: no second tab, no local file.
    app.focus = Focus::Explorer;
    app.handle_key(key(KeyCode::Enter));
    assert!(jobs_done(app));
    assert!(notice_texts(app).is_empty());
    let tabs: Vec<PlaceId> = app
        .docs
        .iter()
        .zip(&app.views)
        .filter(|(d, _)| d.path.as_deref() == Some(&file))
        .map(|(_, v)| v.place)
        .collect();
    assert_eq!(tabs, [ssh]);
}

#[test]
fn removed_place_drops_its_copied_and_selected_paths() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    app.focus = Focus::Explorer;
    // Copied on this machine: another place going leaves it alone.
    cursor_to(app, PlaceId::LOCAL, &w.join("local-only.txt"));
    app.run_command("explorer.copy", crate::commands::CmdArgs::None);
    let other = app.places.test_add("alice@build-01");
    explorer::sync_places(app);
    app.places.remove(other);
    explorer::sync_places(app);
    assert_eq!(app.explorer.copied, [w.join("local-only.txt")]);
    assert_eq!(app.explorer.copied_place, Some(PlaceId::LOCAL));
    // Cut and selected on the SSH place: gone with it.
    cursor_to(app, ssh, &w.join("src"));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    app.run_command("explorer.cut", crate::commands::CmdArgs::None);
    assert_eq!(app.explorer.copied_place, Some(ssh));
    assert_eq!(app.explorer.sel_place, Some(ssh));
    app.places.remove(ssh);
    explorer::sync_places(app);
    let ex = &app.explorer;
    assert!(ex.copied.is_empty() && !ex.cut && ex.copied_place.is_none());
    assert!(ex.selected.is_empty() && ex.sel_place.is_none());
}

/// S7 (SEC-S2): with no file tab, Search in Workspace Folder takes the folder of the
/// explorer's selected row on the row's own place: a row of the explorer's place gives its
/// root there; a row of an SSH section on the same path string is no folder of this
/// machine, so the scope is never this disk's folder of that path.
#[test]
fn workspace_folder_scope_takes_the_explorer_rows_place() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    assert!(app.active_doc().and_then(|d| d.path.as_ref()).is_none());
    cursor_to(app, PlaceId::LOCAL, &w.join("src"));
    assert_eq!(
        crate::commands::search::active_workspace_folder(app),
        Some((PlaceId::LOCAL, w.clone()))
    );
    cursor_to(app, ssh, &w.join("src"));
    assert_eq!(crate::commands::search::active_workspace_folder(app), None);
}

// ---- S10a2: watches, session and renames per place (SEC-S1, SEC-S2, SEC-R9) -----------------

/// Runs the loop's background work until no place job is left; false after 20 s.
fn jobs_done(app: &mut App) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.drain_fs_events();
        app.tick(std::time::Instant::now());
        if crate::place_jobs::pending(app) == 0 {
            return true;
        }
        if std::time::Instant::now() > until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Opens `path` of `place` in a tab the way the product does ([`crate::place_jobs::open_at`]).
fn open_tab_at(app: &mut App, place: PlaceId, path: &Path) {
    let before = app.docs.len();
    let r = crate::place_jobs::open_at(app, place, path.to_path_buf(), false);
    assert!(!matches!(r, Some(Err(_))), "{r:?}");
    assert!(jobs_done(app), "the open finished");
    assert_eq!(app.docs.len(), before + 1, "a new tab of {place:?}");
    assert_eq!(app.views[app.active].place, place);
}

/// The text of the tab of `place` on `path`.
fn tab_text(app: &App, place: PlaceId, path: &Path) -> String {
    let i = app
        .docs
        .iter()
        .zip(&app.views)
        .position(|(d, v)| v.place == place && d.path.as_deref() == Some(path))
        .unwrap_or_else(|| panic!("no tab {path:?} of {place:?}"));
    app.docs[i].buffer.text().to_string()
}

/// A second live SSH place `target` whose server (its own testkit helper, under `srv2`) holds
/// the same folder path string `w` as the first one.
fn second_place(
    t: &mut TwoPlaces,
    target: &str,
) -> (
    PlaceId,
    PathBuf,
    tempfile::TempDir,
    vr_remote::testkit::ServerHandle,
) {
    let base = t.local.parent().unwrap().to_path_buf();
    let prefix = base.join("srv2");
    let server = prefix.join(t.local.strip_prefix("/").unwrap());
    fs::create_dir_all(server.join("src")).unwrap();
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let rfs = vr_remote::fs::RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&t.local).unwrap(), t.local);
    let id = t.app.places.reserve_id();
    let live = Live {
        remote,
        fs: vr_fs::PlaceFs::remote(id, std::sync::Arc::new(rfs)).unwrap(),
        link: None,
        life: None,
    };
    let mut ws = SshWorkspace::new(id, target, "other", [1; 16], SshState::Live(Box::new(live)));
    ws.ws.add_checked(t.local.clone()).unwrap();
    t.app.places.insert(ws).unwrap();
    explorer::sync_places(&mut t.app);
    (id, server, install, handle)
}

/// An event of place A's watches reaches only place A: its tab of `W/src/a.rs` takes the
/// server's new text, while place B's tab of the same path string (changed on B's server
/// too) and LOCAL's tab stay as they were until B's own watches say so.
#[test]
fn place_watch_event_reaches_only_its_own_place() {
    let mut t = two_places("bob@devbox", "devbox");
    let a = t.ssh;
    let (b, b_server, _b_install, _b_handle) = second_place(&mut t, "ann@other");
    let file = t.local.join("src/a.rs");
    fs::write(t.server.join("src/a.rs"), "a old\n").unwrap();
    fs::write(b_server.join("src/a.rs"), "b old\n").unwrap();
    let app = &mut t.app;
    app.open_path(&file).unwrap();
    open_tab_at(app, a, &file);
    open_tab_at(app, b, &file);
    assert_eq!(tab_text(app, a, &file), "a old\n");
    assert_eq!(tab_text(app, b, &file), "b old\n");
    // Both servers change the file (sizes differ from the old ones).
    fs::write(t.server.join("src/a.rs"), "a changed on server A\n").unwrap();
    fs::write(b_server.join("src/a.rs"), "b changed on server B\n").unwrap();
    // Only A's watches announce it, through A's own receiver.
    let (tx, rx) = std::sync::mpsc::channel();
    app.places.ssh_mut(a).unwrap().watch_rx = Some(rx);
    tx.send(vr_core::FsEvent::Modified(file.clone())).unwrap();
    app.drain_fs_events();
    assert!(jobs_done(app), "the recheck finished");
    assert_eq!(tab_text(app, a, &file), "a changed on server A\n");
    assert_eq!(
        tab_text(app, b, &file),
        "b old\n",
        "B never heard A's event"
    );
    assert_eq!(tab_text(app, PlaceId::LOCAL, &file), "src/a.rs");
    // B's own event reloads B's tab: the check above was not B's tab ignoring every event.
    app.apply_place_event(b, vr_core::FsEvent::Modified(file.clone()));
    assert!(jobs_done(app), "B's recheck finished");
    assert_eq!(tab_text(app, b, &file), "b changed on server B\n");
    assert_eq!(tab_text(app, PlaceId::LOCAL, &file), "src/a.rs");
}

/// SEC-R9/SEC-S1: the session keeps LOCAL's tabs only; a tab of an SSH place (its path a
/// server's) is never written as a tab of this machine, whichever tab is active.
#[test]
fn session_never_saves_an_ssh_tab_as_a_local_tab() {
    let mut t = two_places("bob@devbox", "devbox");
    let (ssh, w) = (t.ssh, t.local.clone());
    let app = &mut t.app;
    app.open_path(&w.join("local-only.txt")).unwrap();
    open_tab_at(app, ssh, &w.join("server-only.txt"));
    open_tab_at(app, ssh, &w.join("src/b.rs"));
    let kept = crate::session::snapshot(app);
    let paths: Vec<PathBuf> = kept.tabs.iter().map(|s| s.path.clone()).collect();
    assert_eq!(paths, [w.join("local-only.txt")]);
    assert_eq!(kept.active_tab, 0);
    // The same with the LOCAL tab active.
    let local = app
        .views
        .iter()
        .position(|v| v.place == PlaceId::LOCAL)
        .unwrap();
    app.set_active(local);
    let kept = crate::session::snapshot(app);
    let paths: Vec<PathBuf> = kept.tabs.iter().map(|s| s.path.clone()).collect();
    assert_eq!(paths, [w.join("local-only.txt")]);
}

/// SEC-S2: a rename in the window's own tree moves LOCAL's tabs only; an SSH place's tab of
/// the same path string is another file and keeps its path, and the server's file stays.
#[test]
fn explorer_rename_in_the_local_tree_moves_only_local_tabs() {
    let mut t = two_places("bob@devbox", "devbox");
    let (ssh, w) = (t.ssh, t.local.clone());
    fs::write(t.server.join("src/a.rs"), "server a\n").unwrap();
    let server_before = tree_of(&t.server);
    let app = &mut t.app;
    let file = w.join("src/a.rs");
    app.open_path(&file).unwrap();
    open_tab_at(app, ssh, &file);
    app.explorer.expand(&w.join("src")).unwrap();
    explorer::flush(app);
    cursor_to(app, PlaceId::LOCAL, &file);
    app.focus = Focus::Explorer;
    app.handle_key(key(KeyCode::F(2)));
    assert_eq!(prompt(app).expect("the rename prompt").0, "a.rs");
    submit(app, "c.rs");
    assert!(jobs_done(app), "the rename finished");
    assert!(app.dialog.is_none(), "{:?}", prompt(app));
    assert!(w.join("src/c.rs").exists() && !file.exists());
    let tabs: Vec<(PlaceId, PathBuf)> = app
        .docs
        .iter()
        .zip(&app.views)
        .map(|(d, v)| (v.place, d.path.clone().unwrap()))
        .collect();
    assert_eq!(
        tabs,
        [(PlaceId::LOCAL, w.join("src/c.rs")), (ssh, file.clone())]
    );
    assert_eq!(tab_text(app, ssh, &file), "server a\n");
    assert_eq!(tree_of(&t.server), server_before, "the server is untouched");
}

/// A fresh explorer lists `.env*` files even when `.gitignore` matches them (dimmed rows), and
/// `explorer.toggle_ignored` hides them again.
#[test]
fn gitignored_env_files_show_by_default_and_toggle_hides_them() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join(".gitignore"), ".env*\n!.env.example\n").unwrap();
    for n in [".env", ".env.staging", ".env.local", ".env.example"] {
        fs::write(r.join(n), "A=1\n").unwrap();
    }
    let (mut app, _) = test_app(r);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    let shown = rows(&app);
    for n in [".env", ".env.staging", ".env.local", ".env.example"] {
        assert!(shown.contains(&format!("  {n}")), "{n} missing: {shown:?}");
    }
    let staging = app
        .explorer
        .rows
        .iter()
        .find(|x| x.name() == ".env.staging")
        .unwrap();
    assert!(staging.ignored);
    app.run_command("explorer.toggle_ignored", crate::commands::CmdArgs::None);
    let shown = rows(&app);
    assert!(!shown.contains(&"  .env.staging".to_string()), "{shown:?}");
    assert!(shown.contains(&"  .env.example".to_string()), "{shown:?}");
}

mod ssh_rows {
    use super::*;
    use crate::commands::explorer_menu::MenuAction;
    use crate::commands::explorer_ssh::{
        self as es, SshConn, SshRequest, SshView, pick_status, plan, row_layout, status_forms,
    };
    use crate::i18n::Lang;
    use crate::ssh_conn::model::{
        Busy, ConnId, ConnState, Fail, Rejected, SecretKind, SshAction::*,
    };
    use crate::ssh_conn::store::Refused;

    fn cid(n: u8) -> ConnId {
        ConnId([n; 16])
    }

    fn conn(n: u8, name: &str, state: ConnState) -> SshConn {
        SshConn {
            id: cid(n),
            name: name.into(),
            user: Some("deploy".into()),
            host: "host.example".into(),
            state,
            place: None,
        }
    }

    fn failed(fail: Fail) -> ConnState {
        ConnState::Failed {
            fail,
            details: None,
        }
    }

    fn with_view(conns: Vec<SshConn>, refused: Option<Refused>) -> (tempfile::TempDir, App) {
        let (d, mut app) = project();
        app.explorer.set_ssh(Some(SshView {
            store_refused: refused,
            conns,
        }));
        app.focus = Focus::Explorer;
        draw(&mut app, 80, 24);
        (d, app)
    }

    fn row_of_kind(app: &App, kind: SshRowKind) -> usize {
        app.explorer
            .rows
            .iter()
            .position(|r| r.ssh.as_ref() == Some(&kind))
            .unwrap_or_else(|| panic!("no {kind:?}"))
    }

    fn click_at(app: &mut App, i: usize, dx: u16) {
        let a = app.explorer.area;
        app.handle_mouse(crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: a.x + dx,
            row: a.y + (i - app.explorer.top) as u16,
            modifiers: KeyModifiers::NONE,
        });
    }

    #[test]
    fn plan_table_matches_the_states() {
        let p = |s: &ConnState| {
            let p = plan(s);
            (p.click, p.enter, p.first, p.first_enabled)
        };
        assert_eq!(p(&ConnState::Idle), (Some(Connect), Connect, Connect, true));
        assert_eq!(
            p(&ConnState::Busy(Busy::Connecting)),
            (None, Stop, Stop, true)
        );
        let up = ConnState::Connected {
            place: vr_core::place::PlaceId::LOCAL,
        };
        assert_eq!(p(&up), (None, NewTerminal, Disconnect, true));
        assert_eq!(p(&failed(Fail::Offline)), (Some(Retry), Retry, Retry, true));
        let rej = failed(Fail::Rejected(Rejected::Password));
        assert_eq!(p(&rej), (Some(Edit), Edit, Retry, true));
        assert_eq!(
            p(&failed(Fail::HostKeyUnknown)),
            (Some(Connect), Connect, Connect, true)
        );
        let mismatch = failed(Fail::SecretMismatch(SecretKind::Password));
        assert_eq!(p(&mismatch), (Some(Edit), Edit, Connect, true));
        // An invalid entry never offers Connect.
        assert_eq!(
            p(&failed(Fail::InvalidEntry)),
            (Some(Edit), Edit, Connect, false)
        );
        assert_eq!(
            p(&failed(Fail::HelperFailed { detail: None })),
            (Some(Details), Details, Retry, true)
        );
    }

    fn widest(lang: Lang, state: &ConnState, room: usize) -> Option<String> {
        pick_status(&status_forms(lang, state), 2, room).map(|(t, _)| t)
    }

    #[test]
    fn status_text_shrinks_long_mid_short() {
        let (narrow, wide) = (19 - 2, 39 - 2);
        let rej = failed(Fail::Rejected(Rejected::Password));
        assert_eq!(
            widest(Lang::En, &rej, wide).unwrap().trim(),
            "password rejected · Edit · Retry"
        );
        assert_eq!(
            widest(Lang::En, &rej, narrow).unwrap().trim(),
            "auth failed"
        );
        let re = ConnState::Busy(Busy::Reconnecting { n: 2 });
        assert_eq!(
            widest(Lang::En, &re, wide).unwrap().trim(),
            "reconnecting (2/3)"
        );
        assert_eq!(widest(Lang::En, &re, narrow).unwrap().trim(), "retry 2/3");
        let mm = failed(Fail::SecretMismatch(SecretKind::Passphrase));
        assert_eq!(
            widest(Lang::En, &mm, wide).unwrap().trim(),
            "no longer matches · Edit"
        );
        let other = failed(Fail::OtherWindow);
        assert_eq!(
            widest(Lang::En, &other, narrow).unwrap().trim(),
            "other window"
        );
        // The SSHFP mismatch offers Details in the wide room, like the changed key beside it.
        let dns = failed(Fail::HostKeyDnsMismatch);
        for (lang, wide_text, narrow_text) in [
            (Lang::En, "SSHFP mismatch · Details", "SSHFP mismatch"),
            (Lang::Vi, "SSHFP không khớp · Chi tiết", "SSHFP không khớp"),
        ] {
            assert_eq!(widest(lang, &dns, wide).unwrap().trim(), wide_text);
            assert_eq!(widest(lang, &dns, narrow).unwrap().trim(), narrow_text);
        }
        assert!(status_forms(Lang::En, &ConnState::Idle).is_empty());
        assert!(!es::has_status(&ConnState::Idle));
    }

    #[test]
    fn connection_row_layout_rules() {
        // `lab` leaves 12 >= 10 at 19 cells: the target is drawn; a 6-cell name is not.
        assert_eq!(row_layout(19, 3, 12), (3, Some(10)));
        assert_eq!(row_layout(19, 6, 12), (6, None));
        assert_eq!(row_layout(19, 30, 12), (15, None));
        assert_eq!(row_layout(39, 31, 12), (31, None));
        assert_eq!(row_layout(39, 11, 40), (11, Some(22)));
    }

    #[test]
    fn rows_draw_glyphs_chevron_and_status_lines() {
        let (_d, mut app) = with_view(
            vec![
                conn(1, "lab", ConnState::Busy(Busy::Connecting)),
                conn(2, "db-backup", failed(Fail::Rejected(Rejected::Password))),
                conn(3, "web", ConnState::Idle),
            ],
            None,
        );
        crate::app_tests::keep_editor_shown(&mut app);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let buf = term.backend().buffer().clone();
        let a = app.explorer.area;
        let lines: Vec<String> = (0..a.height)
            .map(|y| {
                (a.x..a.x + a.width - 1)
                    .map(|x| buf[(x, y)].symbol())
                    .collect()
            })
            .collect();
        let text = lines.join("\n");
        assert!(text.contains("SSH"), "{text}");
        assert!(lines.iter().any(|l| l.starts_with("▸ ◌ lab")), "{text}");
        assert!(lines.iter().any(|l| l.trim() == "connecting…"), "{text}");
        assert!(
            lines.iter().any(|l| l.starts_with("▸ ! db-backup")),
            "{text}"
        );
        assert!(lines.iter().any(|l| l.trim() == "auth failed"), "{text}");
        // A not connected row has the chevron closed and no status line.
        let web = lines.iter().position(|l| l.starts_with("▸ ○ web")).unwrap();
        assert!(lines.get(web + 1).is_none_or(|l| l.trim().is_empty()));
        assert!(
            lines
                .iter()
                .filter(|l| l.contains("lab") || l.contains("web") || l.contains("db-backup"))
                .all(|l| !l.contains('▾')),
            "{text}"
        );
    }

    #[test]
    fn enter_opens_the_menu_with_the_states_action_highlighted() {
        let (_d, mut app) = with_view(
            vec![
                conn(1, "a", failed(Fail::Rejected(Rejected::Password))),
                conn(
                    2,
                    "b",
                    failed(Fail::HostKeyChanged {
                        hint: String::new(),
                    }),
                ),
            ],
            None,
        );
        for (n, want) in [(1, Edit), (2, Details)] {
            app.explorer.cursor = row_of_kind(&app, SshRowKind::Connection(cid(n)));
            app.handle_key(key(KeyCode::Enter));
            let m = app.explorer.menu.as_ref().expect("menu");
            assert_eq!(m.items[m.selected].action, MenuAction::Ssh(want, cid(n)));
            app.handle_key(key(KeyCode::Esc));
            assert!(app.explorer.menu.is_none());
        }
        // Enter on the menu's highlighted item sends that action.
        app.explorer.cursor = row_of_kind(&app, SshRowKind::Connection(cid(1)));
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            app.explorer.take_ssh_requests(),
            [SshRequest::Do(Edit, cid(1))]
        );
    }

    #[test]
    fn click_runs_the_main_action_and_a_status_word_its_own() {
        let (_d, mut app) = with_view(
            vec![
                conn(1, "idle", ConnState::Idle),
                conn(2, "busy", ConnState::Busy(Busy::Connecting)),
                conn(3, "off", failed(Fail::Offline)),
            ],
            None,
        );
        let i = row_of_kind(&app, SshRowKind::Connection(cid(1)));
        click_at(&mut app, i, 6);
        assert_eq!(
            app.explorer.take_ssh_requests(),
            [SshRequest::Do(Connect, cid(1))]
        );
        // A busy row has no click action.
        let i = row_of_kind(&app, SshRowKind::Connection(cid(2)));
        click_at(&mut app, i, 6);
        assert!(app.explorer.take_ssh_requests().is_empty());
        // `offline · Retry`: the word Retry is cells 12..17 of the line.
        let i = row_of_kind(&app, SshRowKind::Status(cid(3)));
        click_at(&mut app, i, 13);
        assert_eq!(
            app.explorer.take_ssh_requests(),
            [SshRequest::Do(Retry, cid(3))]
        );
    }

    #[test]
    fn file_keys_do_nothing_on_ssh_rows() {
        fn check(app: &mut App) -> usize {
            let kinds: Vec<(usize, SshRowKind)> = app
                .explorer
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.header || !matches!(r.ssh, Some(SshRowKind::Connection(_))))
                .filter_map(|(i, r)| r.ssh.clone().map(|k| (i, k)))
                .collect();
            for (i, kind) in &kinds {
                app.explorer.cursor = *i;
                for cmd in [
                    "explorer.new",
                    "explorer.rename",
                    "explorer.delete",
                    "explorer.paste",
                    "explorer.copy",
                    "explorer.cut",
                    "explorer.open",
                ] {
                    app.notices.clear();
                    app.run_command(cmd, crate::commands::CmdArgs::None);
                    assert!(app.dialog.is_none(), "{cmd} on {kind:?}");
                    if cmd.ends_with("new")
                        || cmd.ends_with("rename")
                        || cmd.ends_with("delete")
                        || cmd.ends_with("paste")
                    {
                        assert_eq!(app.notices.len(), 1, "{cmd} on {kind:?}: one notice");
                    }
                    assert!(app.notices.len() <= 1, "{cmd} on {kind:?}");
                    assert!(
                        app.explorer.take_ssh_requests().is_empty(),
                        "{cmd} on {kind:?}"
                    );
                }
            }
            kinds.len()
        }
        let (_d, mut app) = with_view(vec![conn(1, "idle", ConnState::Idle)], None);
        check(&mut app);
        let (_d, mut app) = with_view(
            vec![
                conn(1, "busy", ConnState::Busy(Busy::Connecting)),
                conn(2, "off", failed(Fail::Offline)),
            ],
            None,
        );
        let n = check(&mut app);
        assert!(n >= 5, "Header, 2 Connection, Status rows: {n}");
        let (_d, mut app) = with_view(Vec::new(), Some(Refused::WritableByOthers));
        check(&mut app);
        // A live section: its connection row is the server root and takes file commands, so only
        // the folder error row is checked here.
        use std::os::unix::fs::PermissionsExt;
        let mut t = two_places("bob@devbox", "devbox");
        let denied = t.server.join("src");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        let (app, ssh, local) = (&mut t.app, t.ssh, t.local.clone());
        show_ssh(app);
        app.focus = Focus::Explorer;
        let src = local.join("src");
        app.explorer.cursor = app
            .explorer
            .rows
            .iter()
            .position(|r| r.place == ssh && !r.header && r.path == src)
            .unwrap();
        app.handle_key(key(KeyCode::Right));
        let has = |app: &App, f: fn(&SshRowKind) -> bool| {
            app.explorer
                .rows
                .iter()
                .any(|r| r.ssh.as_ref().is_some_and(f))
        };
        let ok = has(app, |k| matches!(k, SshRowKind::FolderError))
            && has(app, |k| matches!(k, SshRowKind::Connection(_)));
        if ok {
            check(app);
        }
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(ok, "folder error and connected connection rows present");
    }

    #[test]
    fn empty_list_shows_the_add_row_and_it_adds() {
        let (_d, mut app) = with_view(Vec::new(), None);
        let i = row_of_kind(&app, SshRowKind::AddRow);
        click_at(&mut app, i, 4);
        assert_eq!(app.explorer.take_ssh_requests(), [SshRequest::Add]);
        app.explorer.cursor = i;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.explorer.take_ssh_requests(), [SshRequest::Add]);
    }

    #[test]
    fn refused_store_has_an_error_row_with_details_and_no_add() {
        let (_d, mut app) = with_view(Vec::new(), Some(Refused::WritableByOthers));
        assert!(
            app.explorer
                .rows
                .iter()
                .all(|r| r.ssh != Some(SshRowKind::AddRow))
        );
        assert!(
            app.explorer
                .rows
                .iter()
                .all(|r| !matches!(r.ssh, Some(SshRowKind::Connection(_))))
        );
        let i = row_of_kind(&app, SshRowKind::StoreError);
        click_at(&mut app, i, 4);
        assert_eq!(
            app.explorer.take_ssh_requests(),
            [SshRequest::StoreDetails(Refused::WritableByOthers)]
        );
        // The header's Add says why it is off and requests nothing.
        let h = row_of_kind(&app, SshRowKind::Header);
        app.explorer.cursor = h;
        app.notices.clear();
        app.handle_key(key(KeyCode::Enter));
        assert!(app.explorer.take_ssh_requests().is_empty());
        assert_eq!(
            notice_texts(&mut app),
            [app.t("ssh_conn.row_store_refused_add")]
        );
        // No menu on the error row; the header's menu has Add dimmed.
        app.explorer.cursor = i;
        crate::commands::explorer_menu::open(&mut app, 3, 3);
        assert!(app.explorer.menu.is_none());
        app.explorer.cursor = h;
        crate::commands::explorer_menu::open(&mut app, 3, 3);
        assert!(!app.explorer.menu.as_ref().unwrap().items[0].enabled);
    }

    #[test]
    fn store_refused_text_names_one_fixed_reason() {
        for lang in [Lang::En, Lang::Vi] {
            for why in [
                Refused::Link,
                Refused::NotRegular,
                Refused::OtherOwner,
                Refused::WritableByOthers,
                Refused::TooLarge,
                Refused::TooMany,
                Refused::NotValid,
                Refused::Unreadable,
            ] {
                let (title, body) = es::store_refused_text(lang, why);
                assert!(!title.is_empty() && !body.is_empty() && !body.contains('{'));
            }
        }
    }

    #[test]
    fn invalid_entry_row_menu_dims_connect() {
        let (_d, mut app) = with_view(vec![conn(1, "bad", failed(Fail::InvalidEntry))], None);
        app.explorer.cursor = row_of_kind(&app, SshRowKind::Connection(cid(1)));
        app.handle_key(key(KeyCode::Enter));
        let m = app.explorer.menu.as_ref().unwrap();
        assert!(!m.items[0].enabled, "Connect is dimmed");
        assert_eq!(m.items[m.selected].action, MenuAction::Ssh(Edit, cid(1)));
    }

    /// The explorer panel as drawn, one string per screen line.
    fn panel_lines(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::render(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        let a = app.explorer.area;
        (a.y..a.y + a.height)
            .map(|y| {
                (a.x..a.x + a.width - 1)
                    .map(|x| buf[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn vi_status_forms_fit_17_and_37_cells() {
        let (narrow, wide) = (19 - 2, 39 - 2);
        let cases = [
            (
                failed(Fail::Rejected(Rejected::Password)),
                "sai mật khẩu",
                "đăng nhập lỗi",
            ),
            (
                ConnState::Busy(Busy::Reconnecting { n: 2 }),
                "đang kết nối lại (2/3)",
                "thử lại 2/3",
            ),
            (
                failed(Fail::SecretMismatch(SecretKind::Passphrase)),
                "không còn khớp",
                "không còn khớp",
            ),
            (failed(Fail::OtherWindow), "ở cửa sổ khác", "ở cửa sổ khác"),
        ];
        for (state, long, short) in cases {
            let at = |room| widest(Lang::Vi, &state, room).unwrap();
            let (w, n) = (at(wide), at(narrow));
            assert!(w.trim().starts_with(long), "{w:?}");
            assert_eq!(n.trim(), short, "{state:?}");
            assert!(
                ratatui::text::Span::raw(n.as_str()).width() <= narrow,
                "{n:?}"
            );
            assert!(
                ratatui::text::Span::raw(w.as_str()).width() <= wide,
                "{w:?}"
            );
        }
    }

    #[test]
    fn no_folder_draws_the_workspaces_rows_above_the_ssh_section() {
        let (_d, mut app) = project();
        app.explorer.roots.clear();
        app.explorer.set_ssh(Some(SshView {
            store_refused: None,
            conns: vec![conn(1, "lab", ConnState::Idle)],
        }));
        app.focus = Focus::Explorer;
        let lines = panel_lines(&mut app, 80, 24);
        let a = app.explorer.area;
        assert!(lines[0].starts_with("WORKSPACES"), "{lines:?}");
        assert!(lines[1].starts_with("  + Add workspace"), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains(app.t("welcome.no_folder"))));
        // The rows start at the top and a click maps to the row drawn there.
        assert!(lines[2].starts_with("SSH"), "{lines:?}");
        assert_eq!(app.explorer.row_at(a.y), Some(0));
        let i = row_of_kind(&app, SshRowKind::Connection(cid(1)));
        click_at_line(&mut app, a.y + (i as u16), 6);
        assert_eq!(
            app.explorer.take_ssh_requests(),
            [SshRequest::Do(Connect, cid(1))]
        );
    }

    fn click_at_line(app: &mut App, y: u16, dx: u16) {
        let a = app.explorer.area;
        app.handle_mouse(crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: a.x + dx,
            row: y,
            modifiers: KeyModifiers::NONE,
        });
    }

    #[test]
    fn name_and_host_are_sanitised_in_the_drawn_row() {
        let mut c = conn(1, "n", ConnState::Idle);
        c.host = "\u{1b}\u{202e}".into();
        c.user = None;
        let mut d = conn(2, "a\u{1b}[b\u{202e}", ConnState::Idle);
        d.user = None;
        let (_d, mut app) = with_view(vec![c, d], None);
        let lines = panel_lines(&mut app, 80, 24);
        let text = lines.join("\n");
        assert!(text.contains("a^[[b<U+202E>"), "{text:?}");
        assert!(text.contains("^[<U+202E>"), "{text:?}");
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{202e}'),
            "{text:?}"
        );
    }

    #[test]
    fn folder_error_reason_with_control_characters_is_drawn_visibly() {
        use std::os::unix::fs::PermissionsExt;
        let mut t = two_places("bob@devbox", "devbox");
        let (app, ssh, server) = (&mut t.app, t.ssh, t.local.clone());
        let denied = t.server.join("src");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        show_ssh(app);
        app.focus = Focus::Explorer;
        let dir = server.join("src");
        let i = app
            .explorer
            .rows
            .iter()
            .position(|r| r.place == ssh && !r.header && r.path == dir)
            .unwrap();
        app.explorer.cursor = i;
        app.handle_key(key(KeyCode::Right));
        for s in app.explorer.sections.iter_mut() {
            for reason in s.tree.list_errors.values_mut() {
                *reason = "a\u{1b}[2Jb\u{202e}".into();
            }
            s.tree.rebuild();
        }
        app.explorer.rebuild();
        let lines = panel_lines(app, 400, 24);
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
        let text = lines.join("\n");
        assert!(text.contains("! cannot read"), "{text:?}");
        let line = lines.iter().find(|l| l.contains("! cannot read")).unwrap();
        assert!(line.contains("a^[[2Jb<U+202E>"), "{line:?}");
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }

    #[test]
    fn folder_error_row_rereads_on_enter_and_click_and_shrinks() {
        use std::os::unix::fs::PermissionsExt;
        let mut t = two_places("bob@devbox", "devbox");
        let (app, ssh, server) = (&mut t.app, t.ssh, t.local.clone());
        show_ssh(app);
        app.focus = Focus::Explorer;
        let src = server.join("src");
        let denied = t.server.join("src");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        let src_row = |app: &App| {
            app.explorer
                .rows
                .iter()
                .position(|r| r.place == ssh && !r.header && r.path == src)
                .unwrap()
        };
        let err_row = |app: &App| {
            app.explorer
                .rows
                .iter()
                .position(|r| r.ssh == Some(SshRowKind::FolderError))
        };
        app.explorer.cursor = src_row(app);
        app.handle_key(key(KeyCode::Right));
        let Some(e) = err_row(app) else {
            fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
            panic!("no folder error row: {:?}", placed_rows(app));
        };
        let lines = panel_lines(app, 80, 24);
        let text = lines.join("\n");
        assert!(text.contains("! cannot read"), "{text}");
        // Still unreadable: Enter reads again and the error row stays.
        app.explorer.cursor = e;
        app.handle_key(key(KeyCode::Enter));
        assert!(err_row(app).is_some());
        // The folder becomes readable: a click on the error row lists it.
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
        let e = err_row(app).unwrap();
        let a = app.explorer.area;
        click_at_line(app, a.y + (e - app.explorer.top) as u16, 6);
        assert!(err_row(app).is_none(), "{:?}", placed_rows(app));
        assert!(
            placed_rows(app).iter().any(|r| r.ends_with("b.rs")),
            "{:?}",
            placed_rows(app)
        );
    }

    #[test]
    fn folder_error_row_uses_the_short_form_when_the_reason_does_not_fit() {
        use std::os::unix::fs::PermissionsExt;
        let mut t = two_places("bob@devbox", "devbox");
        let (app, ssh, server) = (&mut t.app, t.ssh, t.local.clone());
        show_ssh(app);
        crate::app_tests::keep_editor_shown(app);
        let src = server.join("src");
        let denied = t.server.join("src");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        let i = app
            .explorer
            .rows
            .iter()
            .position(|r| r.place == ssh && !r.header && r.path == src)
            .unwrap();
        app.explorer.cursor = i;
        app.focus = Focus::Explorer;
        app.handle_key(key(KeyCode::Right));
        let lines = panel_lines(app, 80, 24);
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
        let w = app.explorer.area.width as usize - 1;
        let line = lines.iter().find(|l| l.contains("! cannot read")).unwrap();
        // The panel is narrow enough that the reason is dropped, never cut mid-word.
        assert!(line.trim_end().ends_with("! cannot read"), "{line:?} ({w})");
    }

    #[test]
    fn left_from_a_server_child_goes_to_the_connection_row() {
        let mut t = two_places("bob@devbox", "devbox");
        let (app, ssh, server) = (&mut t.app, t.ssh, t.local.clone());
        show_ssh(app);
        app.focus = Focus::Explorer;
        let child = server.join("server-only.txt");
        app.explorer.cursor = app
            .explorer
            .rows
            .iter()
            .position(|r| r.place == ssh && !r.header && r.path == child)
            .unwrap();
        app.handle_key(key(KeyCode::Left));
        let row = app.explorer.current().unwrap();
        assert!(
            matches!(row.ssh, Some(SshRowKind::Connection(_))),
            "{row:?}"
        );
    }
}

/// Snapshots of the explorer's SSH section (UI spec S1-a..k and S2) at 80x24 and 160x48 in
/// English and Vietnamese. Only canary names and example hosts appear (SEC-S2-27).
mod ssh_snapshots {
    use super::*;
    use crate::commands::explorer_ssh::{SshConn, SshView};
    use crate::i18n::Lang;
    use crate::ssh_conn::model::{Busy, ConnId, ConnState, Fail, Rejected, SecretKind, SshAction};
    use crate::ssh_conn::store::Refused;

    const SIZES: [(u16, u16); 2] = [(80, 24), (160, 48)];

    fn cid(n: u8) -> ConnId {
        ConnId([n; 16])
    }

    fn conn(n: u8, name: &str, user: Option<&str>, host: &str, state: ConnState) -> SshConn {
        SshConn {
            id: cid(n),
            name: name.into(),
            user: user.map(Into::into),
            host: host.into(),
            state,
            place: None,
        }
    }

    fn failed(fail: Fail) -> ConnState {
        ConnState::Failed {
            fail,
            details: None,
        }
    }

    fn show(app: &mut App, conns: Vec<SshConn>, refused: Option<Refused>) {
        app.explorer.set_ssh(Some(SshView {
            store_refused: refused,
            conns,
        }));
        app.focus = Focus::Explorer;
    }

    /// The cursor on the row of connection `n`.
    fn on_conn(app: &mut App, n: u8) {
        let i = app
            .explorer
            .rows
            .iter()
            .position(|r| r.ssh == Some(SshRowKind::Connection(cid(n))))
            .unwrap_or_else(|| panic!("no connection {n}: {:?}", placed_rows(app)));
        app.explorer.cursor = i;
    }

    fn on_header(app: &mut App) {
        let i = app
            .explorer
            .rows
            .iter()
            .position(|r| r.ssh == Some(SshRowKind::Header))
            .unwrap();
        app.explorer.cursor = i;
    }

    fn text_of(term: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
        format!("{}", term.backend())
    }

    /// Builds a fresh window per language and size, runs `setup`, draws, snapshots
    /// `<name>_<lang>_<w>x<h>` and returns each drawn screen with its size.
    fn shots(name: &str, setup: impl Fn(&mut TwoPlaces)) -> Vec<(Lang, u16, String)> {
        shots_in(name, true, setup)
    }

    /// As [`shots`], with the testkit SSH place removed: only the saved connections show.
    fn shots_plain(name: &str, setup: impl Fn(&mut TwoPlaces)) -> Vec<(Lang, u16, String)> {
        shots_in(name, false, setup)
    }

    fn shots_in(
        name: &str,
        keep_place: bool,
        setup: impl Fn(&mut TwoPlaces),
    ) -> Vec<(Lang, u16, String)> {
        let mut out = Vec::new();
        for (lang, tag) in [(Lang::En, "en"), (Lang::Vi, "vi")] {
            for (w, h) in SIZES {
                let mut t = two_places("bob@devbox", "devbox");
                t.app.settings.language = lang;
                if !keep_place {
                    t.app.places.remove(t.ssh);
                    explorer::sync_places(&mut t.app);
                }
                // A file open, so the welcome screen (which names the folder) is not drawn.
                t.app.open_path(&t.local.join("src/a.rs")).unwrap();
                setup(&mut t);
                let mut term =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
                term.draw(|f| crate::ui::render(f, &mut t.app)).unwrap();
                insta::assert_snapshot!(format!("ssh_{name}_{tag}_{w}x{h}"), term.backend());
                out.push((lang, w, text_of(&term)));
            }
        }
        out
    }

    /// The explorer column of every drawn row of `screen` (`width` cells wide).
    fn panel(screen: &str, w: u16) -> Vec<String> {
        let explorer = if w == 80 { 19 } else { 39 };
        screen
            .lines()
            .map(|l| {
                l.trim_matches('"')
                    .chars()
                    .take(explorer)
                    .collect::<String>()
            })
            .collect()
    }

    fn mixed(t: &mut TwoPlaces) {
        let mut web = conn(
            1,
            "web-prod",
            Some("deploy"),
            "host.example",
            ConnState::Connected { place: t.ssh },
        );
        web.place = Some(t.ssh);
        show(
            &mut t.app,
            vec![
                web,
                conn(
                    2,
                    "db-backup",
                    Some("admin"),
                    "db.host.example",
                    failed(Fail::Rejected(Rejected::Password)),
                ),
                conn(
                    3,
                    "lab",
                    None,
                    "192.0.2.10",
                    ConnState::Busy(Busy::Connecting),
                ),
                conn(
                    4,
                    "customer-portal-staging-eu-west",
                    Some("deploy"),
                    "host.example",
                    ConnState::Idle,
                ),
            ],
            None,
        );
    }

    #[test]
    fn s1_a_b_connections_in_several_states() {
        let screens = shots("s1ab_mixed", mixed);
        for (lang, w, s) in &screens {
            let rows = panel(s, *w);
            // Rule 3: `lab` leaves room for its host at both widths; the long name does not.
            let lab = rows.iter().find(|r| r.contains("lab")).unwrap();
            assert!(lab.contains("192.0.2.10"), "{lang:?} {w}: {lab:?}");
            let long = rows.iter().find(|r| r.contains("customer-porta")).unwrap();
            assert!(!long.contains("host.example"), "{lang:?} {w}: {long:?}");
            if *w == 80 {
                // Rule 2: the name is cut with an ellipsis, short status form (17 cells).
                assert!(long.contains('…'), "{long:?}");
                let short = if *lang == Lang::En {
                    "  auth failed"
                } else {
                    "  đăng nhập lỗi"
                };
                assert!(rows.iter().any(|r| r.trim_end() == short), "{rows:?}");
            } else {
                if *lang == Lang::En {
                    assert!(
                        rows.iter().any(|r| r.contains("password rejected")),
                        "{rows:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn s1_c_empty_list() {
        shots_plain("s1c_empty", |t| show(&mut t.app, vec![], None));
    }

    #[test]
    fn s1_d_no_folder_open() {
        for (name, conns) in [
            (
                "s1d_with_conns",
                vec![
                    conn(1, "web-prod", None, "host.example", ConnState::Idle),
                    conn(2, "db-backup", None, "db.host.example", ConnState::Idle),
                    conn(3, "lab", None, "192.0.2.10", ConnState::Idle),
                ],
            ),
            ("s1d_none", vec![]),
        ] {
            for (lang, tag) in [(Lang::En, "en"), (Lang::Vi, "vi")] {
                for (w, h) in SIZES {
                    let (_d, mut app) = project();
                    crate::app_tests::keep_editor_shown(&mut app);
                    app.settings.language = lang;
                    app.explorer.roots.clear();
                    show(&mut app, conns.clone(), None);
                    on_header(&mut app);
                    let mut term =
                        ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
                    term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
                    let rows = panel(&text_of(&term), w);
                    assert!(rows[2].starts_with("SSH"), "{rows:?}");
                    // The WORKSPACES header and its add row sit above the SSH section.
                    let first: String = crate::i18n::t(lang, "welcome.section_workspaces")
                        .chars()
                        .take(4)
                        .collect();
                    assert!(rows[0].starts_with(&first), "{lang:?} {w}: {rows:?}");
                    insta::assert_snapshot!(
                        format!("ssh_{name}_{tag}_{w}x{h}"),
                        rows[..rows.len() - 1].join("\n")
                    );
                }
            }
        }
    }

    #[test]
    fn s1_e_reconnecting_and_offline() {
        for (name, state) in [
            (
                "s1e_reconnecting",
                ConnState::Busy(Busy::Reconnecting { n: 2 }),
            ),
            ("s1e_offline", failed(Fail::Offline)),
        ] {
            let screens = shots(name, |t| {
                let mut c = conn(1, "web-prod", None, "host.example", state.clone());
                c.place = Some(t.ssh);
                show(&mut t.app, vec![c], None);
            });
            for (lang, w, s) in &screens {
                let rows = panel(s, *w);
                // A down or reconnecting row draws no server tree, under it or as a section.
                assert!(
                    !rows.iter().any(|r| r.contains("server-only.txt")),
                    "{lang:?} {w}: {rows:?}"
                );
                if name == "s1e_reconnecting" && *lang == Lang::En {
                    let want = if *w == 80 {
                        "  retry 2/3"
                    } else {
                        "  reconnecting (2/3)"
                    };
                    assert!(rows.iter().any(|r| r.trim_end() == want), "{w}: {rows:?}");
                }
            }
        }
    }

    #[test]
    fn s1_f_folder_error() {
        use std::os::unix::fs::PermissionsExt;
        // A folder that cannot be read: the warning row replaces its children.
        let denied = std::cell::RefCell::new(None::<PathBuf>);
        let screens = shots("s1f_folder_error", |t| {
            let dir = t.server.join("src");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
            let mut c = conn(
                1,
                "web-prod",
                Some("deploy"),
                "host.example",
                ConnState::Connected { place: t.ssh },
            );
            c.place = Some(t.ssh);
            show(&mut t.app, vec![c], None);
            cursor_to(&mut t.app, t.ssh, &t.local.join("src"));
            t.app.handle_key(key(KeyCode::Right));
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            *denied.borrow_mut() = Some(dir);
        });
        for (lang, w, s) in &screens {
            let rows = panel(s, *w);
            let line = rows
                .iter()
                .find(|r| r.contains('!'))
                .unwrap_or_else(|| panic!("{rows:?}"));
            // The indent holds the guides `│` of the folders above; the error text follows them.
            let text = line.trim_start_matches(['│', ' ']).trim_end();
            assert!(text.starts_with('!'), "{lang:?} {w}: {line:?}");
            if *w == 80 {
                let short = crate::i18n::t(*lang, "ssh_conn.row_folder_error_short");
                assert_eq!(text, short, "{lang:?}: cut at 80x24");
            }
        }
    }

    #[test]
    fn s1_g_restored_after_restart() {
        shots_plain("s1g_restored", |t| {
            show(
                &mut t.app,
                vec![
                    conn(1, "web-prod", None, "host.example", ConnState::Idle),
                    conn(2, "db-backup", None, "db.host.example", ConnState::Idle),
                ],
                None,
            );
        });
    }

    #[test]
    fn s1_h_row_menus() {
        let cases: [(&str, ConnState); 4] = [
            ("offline_kept", failed(Fail::Offline)),
            (
                "connected",
                ConnState::Connected {
                    place: PlaceId::LOCAL,
                },
            ),
            ("auth_failed", failed(Fail::Rejected(Rejected::Password))),
            (
                "host_key_changed",
                failed(Fail::HostKeyChanged {
                    hint: String::new(),
                }),
            ),
        ];
        for (name, state) in cases {
            shots(&format!("s1h_menu_{name}"), |t| {
                let mut c = conn(1, "web-prod", None, "host.example", state.clone());
                if matches!(state, ConnState::Connected { .. }) {
                    c.state = ConnState::Connected { place: t.ssh };
                    c.place = Some(t.ssh);
                }
                if name == "offline_kept" {
                    c.place = Some(t.ssh);
                    show(&mut t.app, vec![c.clone()], None);
                    on_conn(&mut t.app, 1);
                    t.app.handle_key(key(KeyCode::Enter));
                    let items = &t.app.explorer.menu.as_ref().unwrap().items;
                    assert_eq!(
                        items[0].action,
                        crate::commands::explorer_menu::MenuAction::Ssh(
                            crate::ssh_conn::model::SshAction::Retry,
                            c.id,
                        )
                    );
                    assert_eq!(
                        items[1].action,
                        crate::commands::explorer_menu::MenuAction::Ssh(
                            crate::ssh_conn::model::SshAction::Disconnect,
                            c.id,
                        )
                    );
                    assert!(items[1].enabled);
                    t.app.explorer.menu = None;
                }
                show(&mut t.app, vec![c], None);
                on_conn(&mut t.app, 1);
                t.app.handle_key(key(KeyCode::Enter));
                assert!(t.app.explorer.menu.is_some(), "{name}");
            });
        }
    }

    #[test]
    fn s1_i_error_states() {
        use crate::ssh_conn::model::SecretKind::{Passphrase, Password};
        let states: Vec<(&str, ConnState)> = vec![
            ("mismatch_password", failed(Fail::SecretMismatch(Password))),
            (
                "mismatch_passphrase",
                failed(Fail::SecretMismatch(Passphrase)),
            ),
            ("keyring_locked", failed(Fail::KeyringLocked)),
            ("host_key_unknown", failed(Fail::HostKeyUnknown)),
            (
                "host_key_changed",
                failed(Fail::HostKeyChanged {
                    hint: String::new(),
                }),
            ),
            ("invalid_entry", failed(Fail::InvalidEntry)),
            ("ssh_too_old", failed(Fail::SshTooOld { version: None })),
            ("other_window", failed(Fail::OtherWindow)),
            ("needs_input", failed(Fail::NeedsInput { jump: false })),
            ("needs_input_jump", failed(Fail::NeedsInput { jump: true })),
            ("unreachable", failed(Fail::Unreachable)),
            ("no_keyring", failed(Fail::NoKeyring)),
            (
                "not_supported",
                failed(Fail::ServerNotSupported { detail: None }),
            ),
            ("helper_failed", failed(Fail::HelperFailed { detail: None })),
            ("rejected_key", failed(Fail::Rejected(Rejected::Key))),
            (
                "rejected_passphrase",
                failed(Fail::Rejected(Rejected::Passphrase)),
            ),
            ("host_key_check_failed", failed(Fail::HostKeyCheckFailed)),
            ("host_key_dns_mismatch", failed(Fail::HostKeyDnsMismatch)),
            ("edited", failed(Fail::Edited)),
            ("no_secret_password", failed(Fail::NoSecret(Password))),
            ("no_secret_passphrase", failed(Fail::NoSecret(Passphrase))),
        ];
        // Four connections per screen keep the 80x24 panel readable.
        for chunk in states.chunks(4) {
            let name = format!("s1i_{}", chunk[0].0);
            let screens = shots_plain(&name, |t| {
                let conns = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, (n, s))| {
                        conn(
                            i as u8 + 1,
                            &format!("c{}-{n}", i + 1)
                                .replace('_', "-")
                                .chars()
                                .take(5)
                                .collect::<String>(),
                            Some("deploy"),
                            "host.example",
                            s.clone(),
                        )
                    })
                    .collect();
                show(&mut t.app, conns, None);
            });
            for (lang, w, s) in &screens {
                let width = if *w == 80 { 19 } else { 39 };
                for r in panel(s, *w) {
                    assert!(
                        ratatui::text::Span::raw(r.as_str()).width() <= width,
                        "{lang:?} {w}: {r:?}"
                    );
                }
                // Each status line is one whole form (never cut with an ellipsis) at its room.
                let rows = panel(s, *w);
                for (i, (name, state)) in chunk.iter().enumerate() {
                    // Connection i's status line: after the WORKSPACES header, the folder's 3 rows,
                    // the SSH header and the connection's own row.
                    let line = rows[6 + 2 * i].trim().to_string();
                    let forms: Vec<String> =
                        crate::commands::explorer_ssh::status_forms(*lang, state)
                            .iter()
                            .map(|f| {
                                f.iter()
                                    .map(|(t, _)| t.as_str())
                                    .collect::<Vec<_>>()
                                    .join(crate::commands::explorer_ssh::SEP)
                            })
                            .collect();
                    assert!(
                        forms.contains(&line),
                        "{lang:?} {w} {name}: {line:?} is not a whole form of {forms:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn s1_busy_states() {
        let states = [
            ConnState::Busy(Busy::HostKey),
            ConnState::Busy(Busy::Keyring),
            ConnState::Busy(Busy::Copying { percent: 40 }),
            ConnState::Busy(Busy::StartingHelper),
        ];
        shots_plain("s1_busy", |t| {
            let conns = states
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    conn(
                        i as u8 + 1,
                        &format!("srv-{}", i + 1),
                        None,
                        "host.example",
                        s.clone(),
                    )
                })
                .collect();
            show(&mut t.app, conns, None);
        });
    }

    #[test]
    fn s1_k_store_refused() {
        for (name, why) in [("link", Refused::Link), ("too_large", Refused::TooLarge)] {
            let screens = shots_plain(&format!("s1k_{name}"), |t| {
                show(&mut t.app, vec![], Some(why));
            });
            for (lang, w, s) in &screens {
                let rows = panel(s, *w);
                let line = rows
                    .iter()
                    .find(|r| r.trim_start().starts_with('!'))
                    .unwrap_or_else(|| panic!("{lang:?} {w}: {rows:?}"));
                // Not cut mid-word: the fixed short or long text fits whole.
                assert!(
                    !line.contains('…') || line.trim_end().ends_with("…"),
                    "{line:?}"
                );
            }
        }
    }

    /// S2: the keyboard path through the section (cursor row, collapse, menu from the keys).
    #[test]
    fn s2_keyboard_path() {
        shots("s2_cursor_on_header", |t| {
            mixed(t);
            on_header(&mut t.app);
        });
        shots("s2_cursor_on_connection", |t| {
            mixed(t);
            on_conn(&mut t.app, 2);
        });
        // Left on the connected row collapses it; Right expands it again.
        shots("s2_collapsed", |t| {
            mixed(t);
            on_conn(&mut t.app, 1);
            t.app.handle_key(key(KeyCode::Left));
        });
        // Down from the header, Enter on the connected row: menu with New Terminal highlighted.
        shots("s2_enter_menu", |t| {
            mixed(t);
            on_header(&mut t.app);
            t.app.handle_key(key(KeyCode::Down));
            t.app.handle_key(key(KeyCode::Enter));
            assert!(t.app.explorer.menu.is_some());
        });
        let _ = (SshAction::Connect, SecretKind::Password);
    }
}

// ---- a place that is down shows only its connection's row ------------------------------------

/// The SSH view with one connection, on `place`, in `state`.
fn show_one(app: &mut App, place: PlaceId, state: crate::ssh_conn::model::ConnState) {
    use crate::commands::explorer_ssh::{SshConn, SshView};
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: crate::ssh_conn::model::ConnId([7; 16]),
            name: "web".into(),
            user: None,
            host: "example.com".into(),
            state,
            place: Some(place),
        }],
    }));
}

fn offline() -> crate::ssh_conn::model::ConnState {
    crate::ssh_conn::model::ConnState::Failed {
        fail: crate::ssh_conn::model::Fail::Offline,
        details: None,
    }
}

fn take_link(app: &mut App, place: PlaceId) -> SshState {
    let live = std::mem::replace(
        &mut app.places.ssh_mut(place).unwrap().state,
        SshState::Disconnected { gave_up: false },
    );
    explorer::sync_places(app);
    live
}

fn give_link(app: &mut App, place: PlaceId, live: SshState) {
    app.places.ssh_mut(place).unwrap().state = live;
    explorer::sync_places(app);
}

/// The rows from the SSH header on.
fn ssh_tail(app: &App) -> Vec<String> {
    let at = (app.explorer.rows.iter())
        .position(|r| r.ssh == Some(SshRowKind::Header))
        .expect("the SSH header");
    placed_rows(app).split_off(at)
}

fn connection_row(app: &App) -> usize {
    (app.explorer.rows.iter())
        .position(|r| matches!(r.ssh, Some(SshRowKind::Connection(_))))
        .expect("the connection row")
}

/// Adds the server folder `logs` as a second root of the SSH place.
fn second_root(t: &mut TwoPlaces) -> PathBuf {
    let logs = t.local.parent().unwrap().join("logs");
    let on_server = t.server.parent().unwrap().join("logs");
    fs::create_dir_all(&on_server).unwrap();
    let remote = (t.app.places.ssh(t.ssh).unwrap().live().unwrap())
        .remote
        .clone();
    vr_remote::fs::RemoteFs::new(remote)
        .open_root(&logs)
        .unwrap();
    let ws = &mut t.app.places.ssh_mut(t.ssh).unwrap().ws;
    ws.add_checked(logs.clone()).unwrap();
    explorer::sync_places(&mut t.app);
    logs
}

#[test]
fn a_down_connection_shows_only_its_row() {
    use crate::ssh_conn::model::{Busy, ConnState};
    let mut t = two_places("bob@devbox", "devbox");
    let logs = second_root(&mut t);
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    let up = ConnState::Connected { place: ssh };
    show_one(app, ssh, up.clone());
    app.focus = Focus::Explorer;
    for dir in [w.join("src"), logs.clone()] {
        if !app.explorer.is_expanded(row_of(app, ssh, &dir)) {
            cursor_to(app, ssh, &dir);
            app.handle_key(key(KeyCode::Enter));
        }
    }
    let before = ssh_tail(app);
    assert!(before.iter().any(|r| r.ends_with("b.rs")), "{before:?}");
    assert!(before.iter().any(|r| r.ends_with("logs")), "{before:?}");

    let live = take_link(app, ssh);
    for (state, lines) in [
        (up.clone(), 2),
        (offline(), 3),
        (ConnState::Busy(Busy::Reconnecting { n: 2 }), 3),
        (ConnState::Idle, 2),
    ] {
        show_one(app, ssh, state.clone());
        let rows = ssh_tail(app);
        assert_eq!(rows.len(), lines, "{state:?}: {rows:?}");
        assert!(
            app.explorer.rows.iter().all(|r| r.place != ssh),
            "{state:?}: {:?}",
            placed_rows(app)
        );
    }
    give_link(app, ssh, live);
    show_one(app, ssh, up);
    assert_eq!(ssh_tail(app), before);
}

#[test]
fn a_reconnecting_connection_lists_no_tree() {
    use crate::ssh_conn::model::{Busy, ConnState};
    let mut t = two_places("bob@devbox", "devbox");
    show_one(
        &mut t.app,
        t.ssh,
        ConnState::Busy(Busy::Reconnecting { n: 1 }),
    );
    assert_eq!(ssh_tail(&t.app).len(), 3, "{:?}", ssh_tail(&t.app));
}

#[test]
fn a_down_connection_hides_its_folders_and_no_other_places() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh) = (&mut t.app, t.ssh);
    let other = app.places.test_add("alice@build-01");
    app.places
        .ssh_mut(other)
        .unwrap()
        .ws
        .add_checked(PathBuf::from("/nonexistent/srv/other"))
        .unwrap();
    explorer::sync_places(app);
    use crate::commands::explorer_ssh::{SshConn, SshView};
    use crate::ssh_conn::model::{ConnId, ConnState};
    let conn = |n: u8, name: &str, place, state| SshConn {
        id: ConnId([n; 16]),
        name: name.into(),
        user: None,
        host: "example.com".into(),
        state,
        place: Some(place),
    };
    let local = |app: &App| -> Vec<PathBuf> {
        let own = app.explorer.place;
        (app.explorer.rows.iter())
            .filter(|r| r.place == own && !r.header && r.ssh.is_none())
            .map(|r| r.path.clone())
            .collect()
    };
    let local_before = local(app);
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![
            conn(1, "web", other, offline()),
            conn(2, "db", ssh, ConnState::Connected { place: ssh }),
        ],
    }));
    let rows = placed_rows(app);
    assert!(
        app.explorer.rows.iter().all(|r| r.place != other),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.ends_with("server-only.txt")),
        "{rows:?}"
    );
    assert_eq!(local(app), local_before);
}

#[test]
fn the_cursor_on_a_dropped_folder_moves_to_its_connection_row() {
    use crate::ssh_conn::model::ConnState;
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    let up = ConnState::Connected { place: ssh };
    show_one(app, ssh, up.clone());
    app.focus = Focus::Explorer;
    cursor_to(app, ssh, &w.join("server-only.txt"));
    app.handle_key(key(KeyCode::Enter));
    let tabs = tab_paths(app);
    app.focus = Focus::Explorer;
    cursor_to(app, ssh, &w.join("src"));
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.explorer.sel_place, Some(ssh));

    let live = take_link(app, ssh);
    show_one(app, ssh, offline());
    assert_eq!(
        app.explorer.cursor,
        connection_row(app),
        "{:?}",
        placed_rows(app)
    );
    assert!(app.explorer.selected.is_empty() && app.explorer.sel_place.is_none());
    assert_eq!(tab_paths(app), tabs, "the file tab of the place stays");
    // Keys and the pointer stop at the last drawn row.
    for _ in 0..4 {
        app.handle_key(key(KeyCode::Down));
    }
    assert_eq!(app.explorer.cursor, app.explorer.rows.len() - 1);
    draw(app, 80, 24);
    let end = app.explorer.rows.len();
    let at = app.explorer.cursor;
    click_row_at(app, end);
    assert_eq!(app.explorer.cursor, at);
    assert!(app.explorer.take_ssh_requests().is_empty());

    app.explorer.cursor = connection_row(app);
    give_link(app, ssh, live);
    show_one(app, ssh, up);
    assert_eq!(
        app.explorer.cursor,
        connection_row(app),
        "{:?}",
        placed_rows(app)
    );
    assert!(app.explorer.is_expanded(row_of(app, ssh, &w.join("src"))));
}

#[test]
fn a_down_place_without_a_saved_connection_keeps_its_root_rows() {
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh) = (&mut t.app, t.ssh);
    app.explorer
        .set_ssh(Some(crate::commands::explorer_ssh::SshView {
            store_refused: None,
            conns: Vec::new(),
        }));
    let _live = take_link(app, ssh);
    let rows: Vec<String> = (placed_rows(app).into_iter())
        .filter(|r| r.starts_with('S'))
        .collect();
    assert_eq!(rows, [format!("S{} w", ssh.0)]);
}

/// The view can name the drop before the section's link is seen down (one tick apart).
#[test]
fn the_cursor_moves_to_the_connection_row_when_only_the_view_knows_of_the_drop() {
    use crate::ssh_conn::model::ConnState;
    let mut t = two_places("bob@devbox", "devbox");
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    show_one(app, ssh, ConnState::Connected { place: ssh });
    cursor_to(app, ssh, &w.join("src"));
    show_one(app, ssh, offline());
    assert!(app.explorer.section(ssh).unwrap().live);
    assert_eq!(
        app.explorer.cursor,
        connection_row(app),
        "{:?}",
        placed_rows(app)
    );
}
