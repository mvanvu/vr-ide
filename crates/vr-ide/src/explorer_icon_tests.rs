//! X3: the selected row follows the focus (accent, else neutral grey) and files get an icon in
//! the two cells a folder keeps for its chevron: a glyph from the window's icon font, or a
//! coloured dot, in the tone of the file's kind.

use std::fs;
use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::style::Color;
use vr_config::ExplorerIcons;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::explorer;
use crate::theme::{ExplorerKind, Theme};

const LONG: &str = "a_rather_long_file_name_that_cannot_fit_narrow.rs";

fn shop() -> (tempfile::TempDir, PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("shop");
    for f in ["src/main.rs", "docs/guide.md", "Cargo.lock", "notes", LONG] {
        let p = root.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, f).unwrap();
    }
    let (mut app, _) = test_app(&root);
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    app.focus = Focus::Explorer;
    (dir, root, app)
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// The drawn row of the entry `name`: its y and its text (symbols joined, separator left out).
fn row_of(t: &Terminal<TestBackend>, app: &App, name: &str) -> (u16, String) {
    let buf = t.backend().buffer();
    let a = app.explorer.area;
    for y in a.y..a.y + a.height {
        let text: String = (a.x..a.x + a.width - 1)
            .map(|x| buf[(x, y)].symbol())
            .collect();
        if text.contains(name) {
            return (y, text);
        }
    }
    panic!("no row {name:?}");
}

fn cell_x(buf: &Buffer, app: &App, y: u16, col: u16) -> ratatui::buffer::Cell {
    buf[(app.explorer.area.x + col, y)].clone()
}

fn put_cursor_on(app: &mut App, name: &str) {
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| !r.header && r.name() == name)
        .unwrap();
    app.explorer.selected.clear();
}

#[test]
fn the_selected_row_is_accent_with_the_focus_and_grey_without() {
    let (_d, _root, mut app) = shop();
    let th = Theme::default();
    put_cursor_on(&mut app, "Cargo.lock");
    let t = draw(&mut app, 80, 24);
    let (y, _) = row_of(&t, &app, "Cargo.lock");
    let x = app.explorer.area.x + 1;
    assert_eq!(
        t.backend().buffer()[(x, y)].bg,
        th.list_selected.bg.unwrap()
    );

    app.focus = Focus::Editor;
    let t = draw(&mut app, 80, 24);
    let (y, _) = row_of(&t, &app, "Cargo.lock");
    let grey = t.backend().buffer()[(x, y)].bg;
    assert_eq!(grey, th.list_idle.bg.unwrap());
    assert_ne!(grey, th.list_selected.bg.unwrap());
    let Color::Rgb(r, g, b) = grey else {
        panic!("true colour expected: {grey:?}")
    };
    assert!(r.abs_diff(g) <= 4 && g.abs_diff(b) <= 8, "grey: {grey:?}");
}

#[test]
fn a_file_icon_is_a_dot_in_the_terminal_in_the_tone_of_its_kind() {
    let (_d, _root, mut app) = shop();
    let th = Theme::default();
    put_cursor_on(&mut app, "docs");
    let t = draw(&mut app, 80, 24);
    let buf = t.backend().buffer();
    for (name, kind) in [
        ("Cargo.lock", ExplorerKind::Generated),
        ("notes", ExplorerKind::Plain),
    ] {
        let (y, text) = row_of(&t, &app, name);
        assert!(text.starts_with("│ ● "), "{name}: {text:?}");
        assert_eq!(cell_x(buf, &app, y, 2).fg, th.explorer_icon(kind), "{name}");
        assert_eq!(cell_x(buf, &app, y, 2).diff_option, CellDiffOption::None);
        // The name keeps the text colour (generated ones their dim name).
        assert_eq!(cell_x(buf, &app, y, 4).fg, th.explorer(kind).fg.unwrap());
    }
    // A folder keeps its chevron and gets no icon; its name starts where a file's does.
    let (_, folder) = row_of(&t, &app, "docs");
    assert!(folder.starts_with("│ ▸ docs"), "{folder:?}");
}

#[test]
fn the_glyph_setting_draws_the_kind_glyph_across_two_cells() {
    let (_d, _root, mut app) = shop();
    app.settings.explorer_icons = ExplorerIcons::Glyphs;
    let th = Theme::default();
    put_cursor_on(&mut app, "docs");
    let t = draw(&mut app, 80, 24);
    let buf = t.backend().buffer();
    let (y, text) = row_of(&t, &app, "Cargo.lock");
    let icon = cell_x(buf, &app, y, 2);
    assert_eq!(icon.symbol(), "\u{e672}");
    assert_eq!(icon.fg, th.explorer_icon(ExplorerKind::Generated));
    assert_eq!(
        icon.diff_option,
        CellDiffOption::ForcedWidth(std::num::NonZeroU16::new(2).unwrap()),
        "drawn over the icon cell and its neighbour"
    );
    assert_eq!(cell_x(buf, &app, y, 3).symbol(), " ");
    assert!(text.trim_end().ends_with("Cargo.lock"), "{text:?}");

    app.settings.explorer_icons = ExplorerIcons::Dots;
    let t = draw(&mut app, 80, 24);
    let (_, text) = row_of(&t, &app, "Cargo.lock");
    assert!(text.starts_with("│ ● "), "{text:?}");
}

#[test]
fn a_selected_row_keeps_its_icon_tone() {
    let (_d, _root, mut app) = shop();
    let th = Theme::default();
    for focus in [Focus::Explorer, Focus::Editor] {
        app.focus = focus;
        put_cursor_on(&mut app, "Cargo.lock");
        let t = draw(&mut app, 80, 24);
        let (y, _) = row_of(&t, &app, "Cargo.lock");
        let icon = cell_x(t.backend().buffer(), &app, y, 2);
        assert_eq!(icon.fg, th.explorer_icon(ExplorerKind::Generated));
    }
}

#[test]
fn the_icon_takes_no_name_space_at_narrow_widths() {
    for (w, h) in [(40, 12), (80, 24), (120, 40)] {
        let mut shown = Vec::new();
        for setting in [ExplorerIcons::Dots, ExplorerIcons::Glyphs] {
            let (_d, _root, mut app) = shop();
            app.settings.explorer_icons = setting;
            let t = draw(&mut app, w, h);
            let (y, text) = row_of(&t, &app, "a_rather");
            let area = app.explorer.area;
            let inner = usize::from(area.width - 1);
            let name: String = text.chars().skip(4).collect();
            assert!(text.chars().count() <= inner, "{w}x{h}");
            // The name starts where it did without an icon column: after the two icon cells.
            assert!(
                LONG.starts_with(name.trim_end_matches('…').trim_end()),
                "{w}x{h}: {name:?}"
            );
            if inner < 4 + LONG.chars().count() {
                assert!(name.ends_with('…'), "{w}x{h}: {name:?}");
                // Cut only by the width, not by an extra column.
                assert_eq!(text.chars().count(), inner, "{w}x{h}");
            }
            let _ = y;
            shown.push(name);
        }
        assert_eq!(
            shown[0], shown[1],
            "{w}x{h}: both icon paths lay the name out alike"
        );
    }
}
