//! The explorer's WORKSPACES section, built like the SSH section: its header with `+` and,
//! without a folder, the `+ Add workspace` row; otherwise each workspace root as a row that
//! collapses and expands like a connection's row, with its tree beneath; the SSH section below.

use std::fs;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::explorer;
use crate::commands::explorer_menu::MenuAction;
use crate::commands::explorer_ssh::{SshConn, SshRowKind, SshView};
use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{ConnId, ConnState};

const SIZES: [(u16, u16); 2] = [(80, 24), (120, 40)];

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// A workspace folder `shop` (src/main.rs, README.md) shown in the explorer with the keys.
fn window() -> (tempfile::TempDir, PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("shop");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("README.md"), "# shop\n").unwrap();
    let (mut app, _) = test_app(&root);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    (dir, root, app)
}

/// The SSH section with one saved connection that is not connected.
fn show_sections(app: &mut App) {
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: ConnId([1; 16]),
            name: "web-prod".into(),
            user: Some("deploy".into()),
            host: "host.example".into(),
            state: ConnState::Idle,
            place: None,
        }],
    }));
}

/// The window without its folder (the explorer as a window with no folder lists it).
fn no_folder(app: &mut App) {
    app.explorer.set_roots(&[]);
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// The explorer panel as drawn (separator left out), one string per screen line, trailing
/// blanks trimmed.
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

fn row_of(app: &App, kind: SshRowKind) -> usize {
    (app.explorer.rows.iter())
        .position(|r| r.ssh.as_ref() == Some(&kind))
        .unwrap_or_else(|| panic!("no {kind:?}"))
}

fn row_at_path(app: &App, p: &Path) -> usize {
    (app.explorer.rows.iter())
        .position(|r| !r.header && r.path == p)
        .unwrap_or_else(|| panic!("no row {p:?}"))
}

fn press(app: &mut App, button: MouseButton, i: usize, dx: u16) {
    let a = app.explorer.area;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(button),
        column: a.x + dx,
        row: a.y + (i - app.explorer.drawn_top) as u16,
        modifiers: KeyModifiers::NONE,
    });
}

/// Rows as "<indent><name>", section rows by kind.
fn names(app: &App) -> Vec<String> {
    (app.explorer.rows.iter())
        .map(|r| match &r.ssh {
            Some(SshRowKind::WorkspacesHeader) => "[WORKSPACES]".into(),
            Some(SshRowKind::WorkspacesAdd) => "[add workspace]".into(),
            Some(SshRowKind::Header) => "[SSH]".into(),
            Some(SshRowKind::AddRow) => "[add connection]".into(),
            Some(SshRowKind::Connection(_)) if r.header => format!("[conn {}]", r.name()),
            _ => format!("{}{}", "  ".repeat(r.depth), r.name()),
        })
        .collect()
}

/// No folder: the WORKSPACES header and its add row, then the SSH section; one folder: the
/// header, the folder's row and tree, then the SSH section. Both languages and sizes.
#[test]
fn workspaces_section_snapshots() {
    for (state, folder) in [("none", false), ("one", true)] {
        for (lang, tag) in [(Lang::En, "en"), (Lang::Vi, "vi")] {
            for (w, h) in SIZES {
                let (_d, root, mut app) = window();
                app.settings.language = lang;
                if folder {
                    // A file open, so the welcome screen is not drawn beside the tree.
                    app.open_path(&root.join("README.md")).unwrap();
                    app.focus = Focus::Explorer;
                } else {
                    no_folder(&mut app);
                    crate::app_tests::keep_editor_shown(&mut app);
                }
                show_sections(&mut app);
                app.explorer.cursor = 0;
                let t = draw(&mut app, w, h);
                let lines = panel(&t, &app);
                let title = i18n::t(lang, "welcome.section_workspaces");
                let first: String = title.chars().take(4).collect();
                assert!(lines[0].starts_with(&first), "{lines:?}");
                assert!(lines[0].ends_with('+'), "{lines:?}");
                let ssh = lines.iter().position(|l| l.starts_with("SSH")).unwrap();
                assert!(lines[ssh].ends_with('+'), "{lines:?}");
                let no_folder_hint = i18n::t(lang, "welcome.no_folder");
                assert!(
                    !lines.iter().any(|l| l.contains(no_folder_hint)),
                    "{lines:?}"
                );
                if folder {
                    assert_eq!(lines[1], "▾ shop", "{lines:?}");
                    assert!(lines[2].contains("▸ src"), "{lines:?}");
                    assert!(lines[3].contains("README.md"), "{lines:?}");
                    assert_eq!(ssh, 4, "{lines:?}");
                } else {
                    let add = format!("  {}", i18n::t(lang, "welcome.add_workspace"));
                    assert!(add.starts_with(lines[1].trim_end_matches('…')), "{lines:?}");
                    assert_eq!(ssh, 2, "{lines:?}");
                }
                insta::assert_snapshot!(
                    format!("workspaces_{state}_{tag}_{w}x{h}"),
                    lines.join("\n").trim_end()
                );
            }
        }
    }
}

/// The header's `+`, the add row and the header's menu all open the folder picker the
/// welcome's `+ Add workspace` opens; by click and by Enter.
#[test]
fn the_header_and_add_row_open_the_add_workspace_picker() {
    let (_d, _root, mut app) = window();
    no_folder(&mut app);
    show_sections(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(
        names(&app)[..3],
        ["[WORKSPACES]", "[add workspace]", "[SSH]"]
    );
    let header = row_of(&app, SshRowKind::WorkspacesHeader);
    let add = row_of(&app, SshRowKind::WorkspacesAdd);
    let plus = crate::ui::explorer::close_x(app.explorer.area).unwrap() - app.explorer.area.x;
    for (i, dx) in [(header, plus), (header, 1), (add, 4)] {
        app.folder_picker = None;
        press(&mut app, MouseButton::Left, i, dx);
        assert!(app.folder_picker.is_some(), "click on row {i} at {dx}");
        assert!(
            app.explorer.take_ssh_requests().is_empty(),
            "never the SSH add"
        );
    }
    for i in [header, add] {
        app.folder_picker = None;
        app.focus = Focus::Explorer;
        app.explorer.cursor = i;
        app.handle_key(key(KeyCode::Enter));
        assert!(app.folder_picker.is_some(), "Enter on row {i}");
    }
    // Right click: one item, Add Workspace…, which is the picker.
    app.folder_picker = None;
    draw(&mut app, 80, 24);
    press(&mut app, MouseButton::Right, header, 1);
    let menu = app.explorer.menu.as_ref().expect("the header's menu");
    let items: Vec<_> = (menu.items.iter())
        .map(|i| (i.label, i.action, i.enabled))
        .collect();
    assert_eq!(
        items,
        [(
            i18n::t(Lang::En, "explorer.menu_add_workspace"),
            MenuAction::AddRoot,
            true
        )]
    );
    app.handle_key(key(KeyCode::Enter));
    assert!(
        app.folder_picker.is_some(),
        "the menu item opens the picker"
    );
}

/// A workspace root, the only one too, collapses and expands like a connection's row: by
/// Left / Right, by Enter and by a click; its chevron follows.
#[test]
fn a_workspace_root_collapses_and_expands_like_a_connection() {
    let (_d, root, mut app) = window();
    show_sections(&mut app);
    let tree = ["[WORKSPACES]", "shop", "  src", "  README.md", "[SSH]"];
    assert_eq!(names(&app)[..5], tree);
    let at = row_at_path(&app, &root);
    app.explorer.cursor = at;
    app.handle_key(key(KeyCode::Left));
    assert_eq!(names(&app)[..3], ["[WORKSPACES]", "shop", "[SSH]"]);
    assert_eq!(panel(&draw(&mut app, 80, 24), &app)[1], "▸ shop");
    app.handle_key(key(KeyCode::Right));
    assert_eq!(names(&app)[..5], tree);
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(names(&app)[..3], ["[WORKSPACES]", "shop", "[SSH]"]);
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(names(&app)[..5], tree);
    draw(&mut app, 80, 24);
    press(&mut app, MouseButton::Left, at, 2);
    assert_eq!(names(&app)[..3], ["[WORKSPACES]", "shop", "[SSH]"]);
    draw(&mut app, 80, 24);
    press(&mut app, MouseButton::Left, at, 2);
    assert_eq!(names(&app)[..5], tree);
    assert_eq!(panel(&draw(&mut app, 80, 24), &app)[1], "▾ shop");
}

/// The keys walk from the WORKSPACES rows into the SSH section and back; a selection never
/// takes a section row, and the cursor stays on its row when the sections change.
#[test]
fn keys_walk_through_both_sections_and_selection_skips_section_rows() {
    let (_d, root, mut app) = window();
    show_sections(&mut app);
    app.handle_key(key(KeyCode::Home));
    assert_eq!(
        app.explorer.current().unwrap().ssh,
        Some(SshRowKind::WorkspacesHeader)
    );
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.explorer.current().unwrap().path, root);
    app.handle_key(key(KeyCode::End));
    assert!(matches!(
        app.explorer.current().unwrap().ssh,
        Some(SshRowKind::Connection(_))
    ));
    app.handle_key(key(KeyCode::Up));
    assert_eq!(
        app.explorer.current().unwrap().ssh,
        Some(SshRowKind::Header)
    );
    app.handle_key(key(KeyCode::Up));
    assert_eq!(app.explorer.current().unwrap().name(), "README.md");
    // shift+Up from the root onto the header: the header takes no selection.
    app.explorer.cursor = row_at_path(&app, &root.join("src"));
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(app.explorer.current().unwrap().path, root);
    assert_eq!(
        app.explorer.selected.iter().collect::<Vec<_>>(),
        [&root, &root.join("src")]
    );
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert!(
        app.explorer.selected.is_empty(),
        "{:?}",
        app.explorer.selected
    );
    // The cursor keeps its row when the SSH section is set again.
    app.explorer.cursor = row_at_path(&app, &root.join("README.md"));
    app.explorer.set_ssh(None);
    show_sections(&mut app);
    assert_eq!(app.explorer.current().unwrap().name(), "README.md");
}

/// The roots under the WORKSPACES header keep their git colours and badges.
#[test]
fn rows_under_the_workspaces_header_keep_their_git_marks() {
    use crate::git_tests::{Fixture, single, wait};
    let f = Fixture::new();
    f.commit("mod.txt", "1\n", "init");
    f.write("mod.txt", "2\n");
    let mut app = single(&f, &f.dir);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    wait(&mut app, "the first status", |a| a.git.has_status(&f.dir));
    show_sections(&mut app);
    assert_eq!(names(&app)[..3], ["[WORKSPACES]", "repo", "  mod.txt"]);
    let t = draw(&mut app, 100, 30);
    let buf = t.backend().buffer();
    let a = app.explorer.area;
    let badge = a.x + a.width - 1 - 2;
    let theme = crate::theme::Theme::default();
    let (root_y, file_y) = (a.y + 1, a.y + 2);
    assert_eq!(buf[(badge, root_y)].symbol(), "●", "the root holds changes");
    assert_eq!(buf[(badge, file_y)].symbol(), "M");
    assert_eq!(buf[(a.x + 4, file_y)].fg, theme.warning.fg.unwrap());
}

/// With a folder open and no row to keep, the cursor goes to the folder's root, never to a
/// section row.
#[test]
fn the_cursor_falls_back_to_the_folder_root_not_a_section_row() {
    let (_d, root, mut app) = window();
    show_sections(&mut app);
    app.explorer.rows.clear();
    app.explorer.cursor = 0;
    app.explorer.rebuild();
    let row = app.explorer.current().unwrap();
    assert!(row.ssh.is_none(), "cursor on a section row");
    assert_eq!(app.explorer.cursor, row_at_path(&app, &root));
}

/// Focusing the explorer of a folder window that drew its sections first puts the cursor on
/// the folder's root.
#[test]
fn focusing_the_explorer_starts_on_the_folder_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("shop");
    fs::create_dir_all(&root).unwrap();
    let (mut app, _) = test_app(&root);
    show_sections(&mut app);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    let row = app.explorer.current().unwrap();
    assert!(row.ssh.is_none(), "cursor on a section row");
    assert_eq!(app.explorer.cursor, row_at_path(&app, &root));
}
