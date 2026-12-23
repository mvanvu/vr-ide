//! X2: the explorer tree like VS Code's — compact folders (a chain of folders that each hold
//! only the next one is one row `a/b/c`), the active file revealed and selected by itself,
//! Collapse Folders in Explorer, and indent guides with the active folder's guide brighter.

use std::fs;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer;
use crate::commands::explorer_ssh::{SshConn, SshRowKind, SshView};
use crate::ssh_conn::model::{ConnId, ConnState};
use crate::theme::Theme;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn write(root: &Path, rel: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, rel).unwrap();
}

/// A workspace folder `shop`: src/main/java/{App.java, Util.java}, lib/only/x.rs,
/// docs/guide.md, docs/api.md, README.md; the explorer shown, loaded, with the keys.
fn shop() -> (tempfile::TempDir, PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("shop");
    for f in [
        "src/main/java/App.java",
        "src/main/java/Util.java",
        "lib/only/x.rs",
        "docs/guide.md",
        "docs/api.md",
        "README.md",
    ] {
        write(&root, f);
    }
    let (mut app, _) = test_app(&root);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    (dir, root, app)
}

/// Rows as "<indent><name as drawn>", section rows by kind.
fn names(app: &App) -> Vec<String> {
    (app.explorer.rows.iter())
        .map(|r| match &r.ssh {
            Some(SshRowKind::WorkspacesHeader) => "[WORKSPACES]".into(),
            Some(SshRowKind::Header) => "[SSH]".into(),
            Some(k) if r.header => format!("[{k:?}]"),
            _ => format!("{}{}", "  ".repeat(r.depth), r.shown_name()),
        })
        .collect()
}

fn row_at(app: &App, p: &Path) -> usize {
    (app.explorer.rows.iter())
        .position(|r| !r.header && r.path == p)
        .unwrap_or_else(|| panic!("no row {p:?} in {:?}", names(app)))
}

fn cursor_on(app: &mut App, p: &Path) {
    app.explorer.cursor = row_at(app, p);
    app.explorer.selected.clear();
    app.explorer.sel_place = None;
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// The explorer panel as drawn (separator left out), one string per line, blanks trimmed.
fn panel(t: &Terminal<TestBackend>, app: &App) -> Vec<String> {
    let buf = t.backend().buffer();
    let a = app.explorer.area;
    (a.y..a.y + a.height)
        .map(|y| {
            (a.x..a.x + a.width - 1)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn open_src(app: &mut App, root: &Path) {
    cursor_on(app, &root.join("src"));
    app.handle_key(key(KeyCode::Right));
}

// ---- REQ 3: compact folders --------------------------------------------------------------

#[test]
fn opening_a_folder_shows_its_single_child_chain_as_one_row() {
    let (_d, root, mut app) = shop();
    open_src(&mut app, &root);
    assert_eq!(
        names(&app),
        [
            "shop",
            "  docs",
            "  lib",
            "  src/main/java",
            "    App.java",
            "    Util.java",
            "  README.md",
        ]
    );
    let row = &app.explorer.rows[3];
    assert_eq!(
        row.path,
        root.join("src/main/java"),
        "the row acts on its last folder"
    );
    assert_eq!(row.compact.as_deref(), Some(root.join("src").as_path()));
    assert!(app.explorer.is_expanded(row));
    // The cursor stays on the folder it opened, now the chain's row.
    assert_eq!(app.explorer.cursor, 3);
    let t = draw(&mut app, 100, 20);
    assert!(
        panel(&t, &app)
            .iter()
            .any(|l| l.ends_with("▾ src/main/java"))
    );
}

#[test]
fn a_root_never_merges_with_its_only_folder_and_files_never_join_a_chain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("one");
    write(&root, "only/deep/file.txt");
    let (mut app, _) = test_app(&root);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    // The root's only child is a row of its own, closed (a root's child is never read ahead).
    assert_eq!(names(&app), ["one", "  only"]);
    cursor_on(&mut app, &root.join("only"));
    app.handle_key(key(KeyCode::Right));
    // `deep` holds a file only: the chain stops at the folder.
    assert_eq!(names(&app), ["one", "  only/deep", "    file.txt"]);
}

/// Two folders that each hold only a link to the other: a chain that followed links would
/// read them back and forth up to its limit and show one row of dozens of segments.
#[cfg(unix)]
#[test]
fn a_symlinked_folder_never_joins_a_chain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("one");
    fs::create_dir_all(root.join("a")).unwrap();
    fs::create_dir_all(root.join("b")).unwrap();
    std::os::unix::fs::symlink(root.join("b"), root.join("a/x")).unwrap();
    std::os::unix::fs::symlink(root.join("a"), root.join("b/y")).unwrap();
    let (mut app, _) = test_app(&root);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    cursor_on(&mut app, &root.join("a"));
    app.handle_key(key(KeyCode::Right));
    // The link is a row of its own, closed; nothing below it was read.
    assert_eq!(names(&app), ["one", "  a", "    x", "  b"]);
    assert!(!app.explorer.expanded.contains(&root.join("a/x")));
    // Opened by hand it shows the linked folder's entry, again closed.
    cursor_on(&mut app, &root.join("a/x"));
    app.handle_key(key(KeyCode::Right));
    assert_eq!(names(&app), ["one", "  a", "    x", "      y", "  b"]);
}

#[test]
fn closing_a_compact_row_keeps_the_chain_and_reopens_it() {
    let (_d, root, mut app) = shop();
    open_src(&mut app, &root);
    app.handle_key(key(KeyCode::Left));
    assert_eq!(names(&app)[3], "  src/main/java");
    assert!(!app.explorer.is_expanded(&app.explorer.rows[3]));
    assert_eq!(names(&app).len(), 5);
    // Left again goes to the folder holding the chain's first folder: the root.
    app.handle_key(key(KeyCode::Left));
    assert_eq!(app.explorer.cursor, row_at(&app, &root));
    cursor_on(&mut app, &root.join("src/main/java"));
    app.handle_key(key(KeyCode::Right));
    assert_eq!(names(&app)[4], "    App.java");
}

#[test]
fn rename_new_file_and_delete_on_a_compact_row_act_on_its_last_folder() {
    let (_d, root, mut app) = shop();
    open_src(&mut app, &root);
    let java = root.join("src/main/java");
    assert_eq!(app.explorer.cursor, row_at(&app, &java));
    app.run_command("explorer.rename", CmdArgs::None);
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::Rename(_, p)) => assert_eq!(p, &java),
        other => panic!("{other:?}"),
    }
    match &app.dialog.as_ref().unwrap().widget {
        crate::ui::dialog::DialogWidget::Prompt(p) => assert_eq!(p.input.text(), "java"),
        other => panic!("{other:?}"),
    }
    app.dialog = None;
    app.run_command("explorer.new_file", CmdArgs::None);
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::NewEntry { dir, .. }) => assert_eq!(dir, &java),
        other => panic!("{other:?}"),
    }
    app.dialog = None;
    let (targets, _) = explorer::targets(&app);
    assert_eq!(targets, [java]);
}

#[test]
fn cursor_and_selection_stay_on_their_folder_when_a_chain_grows_or_splits() {
    let (_d, root, mut app) = shop();
    write(&root, "src/main/notes.txt");
    open_src(&mut app, &root);
    let main = root.join("src/main");
    assert_eq!(names(&app)[3], "  src/main");
    assert_eq!(app.explorer.cursor, row_at(&app, &main));
    app.explorer.selected.insert(main.clone());
    // notes.txt goes: main holds only java, the chain grows to src/main/java.
    fs::remove_file(root.join("src/main/notes.txt")).unwrap();
    app.explorer.reload_all();
    assert_eq!(names(&app)[3], "  src/main/java");
    let java = root.join("src/main/java");
    assert_eq!(app.explorer.cursor, 3, "{:?}", names(&app));
    assert!(app.explorer.selected.contains(&java));
    assert!(!app.explorer.selected.contains(&main));
    // A file in main again: the chain splits; the cursor stays on the folder the row acted on.
    write(&root, "src/main/more.txt");
    app.explorer.reload_all();
    assert_eq!(names(&app)[3], "  src/main");
    assert_eq!(app.explorer.cursor, row_at(&app, &java));
}

#[test]
fn compact_folders_off_shows_every_folder_of_the_chain() {
    let (_d, root, mut app) = shop();
    open_src(&mut app, &root);
    let mut s = app.settings.clone();
    s.explorer_compact_folders = false;
    crate::commands::slash::apply_settings(&mut app, s);
    assert_eq!(
        names(&app)[3..8],
        [
            "  src",
            "    main",
            "      java",
            "        App.java",
            "        Util.java"
        ]
    );
    assert_eq!(
        app.explorer.cursor,
        row_at(&app, &root.join("src/main/java"))
    );
    explorer::set_compact(&mut app, true);
    assert_eq!(names(&app)[3], "  src/main/java");
}

#[test]
fn a_compact_row_shows_the_git_dot_of_changes_anywhere_in_its_chain() {
    use crate::git_tests::{Fixture, single, wait};
    let f = Fixture::new();
    f.write("src/main/.env", "A=1\n");
    f.write("src/main/java/App.java", "class App {}\n");
    f.git(&["add", "-A"]);
    f.git(&["commit", "-q", "-m", "init"]);
    f.write("src/main/.env", "A=2\n");
    let mut app = single(&f, &f.dir);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    // The hidden file is filtered out: main lists java only and joins the chain.
    app.run_command("explorer.toggle_hidden", CmdArgs::None);
    wait(&mut app, "the first status", |a| a.git.has_status(&f.dir));
    cursor_on(&mut app, &f.dir.join("src"));
    app.handle_key(key(KeyCode::Right));
    let i = row_at(&app, &f.dir.join("src/main/java"));
    assert_eq!(app.explorer.rows[i].shown_name(), "src/main/java");
    app.explorer.cursor = 0;
    let t = draw(&mut app, 100, 20);
    let buf = t.backend().buffer();
    let a = app.explorer.area;
    let y = a.y + (i - app.explorer.drawn_top) as u16;
    assert_eq!(buf[(a.x + a.width - 3, y)].symbol(), "●");
}

/// An SSH connection's tree compacts like a workspace folder's (same row model).
#[test]
fn a_connection_tree_compacts_like_a_workspace_tree() {
    let mut t = crate::explorer_tests::two_places("bob@devbox", "devbox");
    let deep = t.server.join("deep/x/y/z.txt");
    fs::create_dir_all(deep.parent().unwrap()).unwrap();
    fs::write(&deep, "z").unwrap();
    let (app, ssh, w) = (&mut t.app, t.ssh, t.local.clone());
    app.explorer.reload_all();
    let sec = app.explorer.section(ssh).unwrap();
    assert!(
        sec.tree.compact,
        "the section tree takes the window's setting"
    );
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == ssh && r.path == w.join("deep"))
        .unwrap();
    app.explorer.cursor = i;
    app.focus = Focus::Explorer;
    app.handle_key(key(KeyCode::Right));
    let row = app
        .explorer
        .rows
        .iter()
        .find(|r| r.place == ssh && r.compact.is_some())
        .expect("a compact row in the connection's tree");
    assert_eq!(row.shown_name(), "deep/x/y");
    assert_eq!(row.path, w.join("deep/x/y"));
}

// ---- REQ 5: Collapse Folders in Explorer ---------------------------------------------------

#[test]
fn collapse_all_folds_below_the_roots_then_the_roots_and_never_section_rows() {
    let (_d, root, mut app) = shop();
    let other = root.parent().unwrap().join("other");
    write(&other, "pkg/mod.rs");
    write(&other, "pkg/lib.rs");
    app.add_root(&other).unwrap();
    explorer::sync_roots(&mut app);
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: ConnId([1; 16]),
            name: "web".into(),
            user: None,
            host: "h".into(),
            state: ConnState::Idle,
            place: None,
        }],
    }));
    open_src(&mut app, &root);
    cursor_on(&mut app, &root.join("docs"));
    app.handle_key(key(KeyCode::Right));
    cursor_on(&mut app, &other.join("pkg"));
    app.handle_key(key(KeyCode::Right));
    cursor_on(&mut app, &root.join("src/main/java/App.java"));
    let mut ctrl_left = key(KeyCode::Left);
    ctrl_left.modifiers = KeyModifiers::CONTROL;
    app.handle_key(ctrl_left);
    assert_eq!(
        names(&app),
        [
            "[WORKSPACES]",
            "shop",
            "  docs",
            "  lib",
            "  src/main/java",
            "  README.md",
            "other",
            "  pkg",
            "[SSH]",
            "[Connection(ConnId(01010101010101010101010101010101))]",
        ]
    );
    // The cursor moved to the row that still shows its file.
    assert_eq!(
        app.explorer.cursor,
        row_at(&app, &root.join("src/main/java"))
    );
    // Nothing open below the roots any more: the next one folds the roots too.
    app.handle_key(ctrl_left);
    assert_eq!(names(&app)[..4], ["[WORKSPACES]", "shop", "other", "[SSH]"]);
    assert_eq!(app.explorer.cursor, row_at(&app, &root));
    assert_eq!(app.focus, Focus::Explorer);
}

#[test]
fn collapse_all_has_one_key_in_the_explorer_and_a_palette_title() {
    let (_d, _root, app) = shop();
    let keys = app.keymap.keys_for("explorer.collapse_all");
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert_eq!(
        app.display_key("explorer.collapse_all").as_deref(),
        Some("ctrl+left")
    );
    assert_eq!(
        app.cmd_title(
            (explorer::COMMANDS.iter())
                .find(|c| c.name == "explorer.collapse_all")
                .unwrap()
        ),
        "Explorer: Collapse Folders in Explorer"
    );
}

// ---- REQ 4: auto reveal ----------------------------------------------------------------------

#[test]
fn opening_a_file_reveals_and_selects_it_and_the_editor_keeps_the_keys() {
    let (_d, root, mut app) = shop();
    let file = root.join("src/main/java/Util.java");
    app.open_path(&file).unwrap();
    app.focus = Focus::Editor;
    app.tick(std::time::Instant::now());
    assert_eq!(app.explorer.cursor, row_at(&app, &file));
    assert_eq!(names(&app)[3], "  src/main/java");
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.notices.is_empty(), "{:?}", app.notices);
}

#[test]
fn a_folder_closed_by_hand_stays_closed_while_the_same_file_is_active() {
    let (_d, root, mut app) = shop();
    let file = root.join("docs/guide.md");
    app.open_path(&file).unwrap();
    explorer::auto_reveal(&mut app);
    assert_eq!(app.explorer.cursor, row_at(&app, &file));
    cursor_on(&mut app, &root.join("docs"));
    app.handle_key(key(KeyCode::Left));
    explorer::auto_reveal(&mut app);
    assert!(!names(&app).contains(&"    guide.md".to_string()));
    // Another file becoming active is revealed.
    let other = root.join("docs/api.md");
    app.open_path(&other).unwrap();
    explorer::auto_reveal(&mut app);
    assert_eq!(app.explorer.cursor, row_at(&app, &other));
}

#[test]
fn auto_reveal_leaves_ignored_and_node_modules_folders_closed() {
    let (_d, root, mut app) = shop();
    write(&root, ".gitignore");
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    write(&root, "target/debug/out.txt");
    write(&root, "node_modules/pkg/index.js");
    app.explorer.reload_all();
    for f in ["target/debug/out.txt", "node_modules/pkg/index.js"] {
        app.open_path(&root.join(f)).unwrap();
        explorer::auto_reveal(&mut app);
        let top = f.split('/').next().unwrap();
        assert!(!app.explorer.expanded.contains(&root.join(top)), "{f}");
        assert!(app.notices.is_empty(), "{:?}", app.notices);
    }
    // The command still reveals it when asked.
    app.run_command("explorer.reveal", CmdArgs::None);
    assert_eq!(
        app.explorer.cursor,
        row_at(&app, &root.join("node_modules/pkg/index.js"))
    );
}

#[test]
fn auto_reveal_off_or_a_hidden_explorer_leaves_the_tree_alone_until_shown() {
    let (_d, root, mut app) = shop();
    let file = root.join("docs/guide.md");
    app.settings.explorer_auto_reveal = false;
    app.open_path(&file).unwrap();
    explorer::auto_reveal(&mut app);
    assert!(!app.explorer.expanded.contains(&root.join("docs")));
    app.settings.explorer_auto_reveal = true;
    app.explorer.visible = false;
    explorer::auto_reveal(&mut app);
    assert!(!app.explorer.expanded.contains(&root.join("docs")));
    // Shown again: the active file is revealed then.
    app.explorer.visible = true;
    explorer::auto_reveal(&mut app);
    assert_eq!(app.explorer.cursor, row_at(&app, &file));
}

/// A new folder made while the explorer was never shown: the explorer comes up with the new
/// folder selected, and the loop turns after it leave the cursor there (the panel just shown
/// does not reveal the open file over it). A file opened later is revealed as usual.
#[test]
fn a_new_folder_made_with_the_explorer_never_shown_keeps_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("shop");
    for f in ["docs/guide.md", "docs/api.md", "README.md"] {
        write(&root, f);
    }
    let (mut app, _) = test_app(&root);
    app.settings.explorer_auto_reveal = true;
    app.explorer.visible = false;
    let file = root.join("docs/guide.md");
    app.open_path(&file).unwrap();
    app.focus = Focus::Editor;
    app.tick(std::time::Instant::now());
    assert!(!app.explorer.visible);
    explorer::answer_new(
        &mut app,
        crate::ui::dialog::DialogWidget::Prompt(crate::ui::dialog::PromptDialog::new(
            "New", "name", "",
        )),
        root.clone(),
        true,
        "made",
    );
    assert!(root.join("made").is_dir());
    assert!(app.explorer.visible);
    assert_eq!(app.explorer.cursor, row_at(&app, &root.join("made")));
    for _ in 0..3 {
        app.tick(std::time::Instant::now());
    }
    assert_eq!(
        app.explorer.cursor,
        row_at(&app, &root.join("made")),
        "{:?}",
        names(&app)
    );
    assert_eq!(app.focus, Focus::Explorer);
    let other = root.join("docs/api.md");
    app.open_path(&other).unwrap();
    app.tick(std::time::Instant::now());
    assert_eq!(app.explorer.cursor, row_at(&app, &other));
}

// ---- REQ 7: indent guides ------------------------------------------------------------------

/// The guide cells of a drawn row: `(column, symbol, is_bright)` for each `│` in the indent.
fn guide_cells(t: &Terminal<TestBackend>, app: &App, i: usize) -> Vec<(u16, bool)> {
    let buf = t.backend().buffer();
    let a = app.explorer.area;
    let y = a.y + (i - app.explorer.drawn_top) as u16;
    let theme = Theme::default();
    let row = &app.explorer.rows[i];
    (0..(2 * row.depth) as u16)
        .filter(|dx| buf[(a.x + dx, y)].symbol() == "│")
        .map(|dx| {
            let fg = buf[(a.x + dx, y)].fg;
            assert!(
                fg == theme.indent_guide.fg.unwrap() || fg == theme.indent_guide_active.fg.unwrap(),
                "guide colour {fg:?}"
            );
            (dx, fg == theme.indent_guide_active.fg.unwrap())
        })
        .collect()
}

#[test]
fn indent_guides_mark_each_level_and_the_active_folder_is_brighter() {
    let (_d, root, mut app) = shop();
    write(&root, "lib/only/deeper/y.rs");
    open_src(&mut app, &root);
    cursor_on(&mut app, &root.join("lib"));
    app.handle_key(key(KeyCode::Right));
    // lib/only holds x.rs and deeper/: lib/only is one row; open deeper too.
    cursor_on(&mut app, &root.join("lib/only/deeper"));
    app.handle_key(key(KeyCode::Right));
    let y = root.join("lib/only/deeper/y.rs");
    cursor_on(&mut app, &y);
    app.focus = Focus::Editor;
    let t = draw(&mut app, 120, 30);
    // Depth 0: no guide. Depth 1: one guide under the root's chevron.
    assert!(guide_cells(&t, &app, row_at(&app, &root)).is_empty());
    let readme = row_at(&app, &root.join("README.md"));
    assert_eq!(guide_cells(&t, &app, readme), [(0, false)]);
    // y.rs (depth 3) in deeper/: the guide of deeper (level 2) is the bright one.
    assert_eq!(
        guide_cells(&t, &app, row_at(&app, &y)),
        [(0, false), (2, false), (4, true)]
    );
    // The last row of a folder keeps its guides like the others (no corner, no gap).
    let util = row_at(&app, &root.join("src/main/java/Util.java"));
    assert_eq!(guide_cells(&t, &app, util), [(0, false), (2, false)]);
    // On an open folder with rows under it, that folder's own guide is the bright one.
    cursor_on(&mut app, &root.join("src/main/java"));
    let t = draw(&mut app, 120, 30);
    assert_eq!(guide_cells(&t, &app, util), [(0, false), (2, true)]);
    assert_eq!(guide_cells(&t, &app, readme), [(0, false)]);
    // The guides never cover a name: the row text after the indent is whole.
    let text = &panel(&t, &app)[util - app.explorer.drawn_top];
    assert!(text.ends_with("Util.java"), "{text}");
}

#[test]
fn indent_guides_fit_a_narrow_explorer_and_skip_section_rows() {
    let (_d, root, mut app) = shop();
    crate::app_tests::keep_editor_shown(&mut app);
    open_src(&mut app, &root);
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: Vec::new(),
    }));
    // 76 columns: a 19-column explorer.
    let t = draw(&mut app, 76, 24);
    assert_eq!(app.explorer.area.width, 19);
    let lines = panel(&t, &app);
    let app_row = row_at(&app, &root.join("src/main/java/App.java"));
    assert_eq!(lines[app_row - app.explorer.drawn_top], "│ │ ● App.java");
    // The section header and add row carry no guide.
    for (i, r) in app.explorer.rows.iter().enumerate() {
        if r.ssh.is_some() {
            assert!(
                !lines[i - app.explorer.drawn_top].starts_with('│'),
                "{:?}",
                r.ssh
            );
        }
    }
}
