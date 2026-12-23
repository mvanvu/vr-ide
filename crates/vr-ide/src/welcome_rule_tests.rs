//! AC-6: when the welcome screen is shown, and that a hidden one has no targets.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::app::{App, Focus};
use crate::app_tests::{empty_app, run, test_app};
use crate::commands::dialog::DialogAction;
use crate::terminal_tests::{ctrl_backtick, draw, fake_tab, row_text};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::welcome::visible;
use vr_config::TerminalPosition;
use vr_term::TermStatus;

#[test]
fn the_left_column_hides_the_welcome_and_its_targets() {
    let mut app = empty_app();
    draw(&mut app, 100, 30);
    assert!(visible(&app) && !app.welcome_hits.is_empty());
    app.explorer.visible = true;
    draw(&mut app, 100, 30);
    assert!(!visible(&app));
    assert!(app.welcome_hits.is_empty());
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.welcome_sel, None);
}

#[test]
fn the_changes_list_hides_the_welcome() {
    let mut app = empty_app();
    app.changes.shown = true;
    draw(&mut app, 100, 30);
    assert!(!visible(&app));
}

#[test]
fn a_screen_too_narrow_for_the_column_keeps_the_welcome() {
    let mut app = empty_app();
    app.explorer.visible = true;
    draw(&mut app, 29, 24);
    assert!(visible(&app));
}

#[test]
fn a_third_panel_hides_the_welcome() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app, 100, 30);
    assert!(visible(&app), "welcome and terminal are two panels");
    run(&mut app, "search.project");
    assert!(app.find.open);
    draw(&mut app, 100, 30);
    assert!(!visible(&app));
    assert!(!app.layout.editor_hidden, "an open find box is content");
    assert!(app.layout.find_bar.height > 0 && app.layout.editor.height > 0);
}

fn panels(explorer: bool, at: Option<TerminalPosition>) -> (tempfile::TempDir, App) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.txt"), "hello\n").unwrap();
    let (mut app, _) = test_app(d.path());
    app.explorer.visible = explorer;
    if let Some(position) = at {
        app.terminal.position = position;
        app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
        app.terminal.visible = true;
    }
    (d, app)
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

fn click(app: &mut App, column: u16, row: u16) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), column, row);
    mouse(app, MouseEventKind::Up(MouseButton::Left), column, row);
}

/// The panel sizes as the user left them.
fn sizes(app: &App) -> (u16, u16, Option<u16>) {
    let t = &app.terminal;
    (t.width_percent, t.height_percent, t.width_cols)
}

#[test]
fn a_right_terminal_takes_the_whole_column_of_a_hidden_editor() {
    let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
    app.terminal.width_cols = Some(40);
    let before = sizes(&app);
    let t = draw(&mut app, 120, 40);
    let l = app.layout;
    assert!(l.editor_hidden);
    assert!(l.editor.is_empty() && l.tabs.is_empty() && l.find_bar.is_empty());
    assert!(l.terminal_sep.is_empty() && l.terminal_top.is_empty());
    assert_eq!(
        l.terminal,
        Rect::new(l.explorer.width, 0, 120 - l.explorer.width, l.notice.y)
    );
    assert_eq!(app.cards.len(), 2);
    assert!(
        row_text(&t, 0).contains("sh"),
        "the panel's tab bar is on row 0"
    );
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(sizes(&app), before);
    let again = draw(&mut app, 120, 40);
    assert_eq!(app.layout, l);
    assert_eq!(again.backend().buffer(), t.backend().buffer());
}

#[test]
fn a_bottom_terminal_takes_the_whole_column_of_a_hidden_editor() {
    let (_d, mut app) = panels(true, Some(TerminalPosition::Bottom));
    draw(&mut app, 120, 40);
    let l = app.layout;
    assert!(l.editor_hidden && l.terminal_top.is_empty());
    assert_eq!(
        l.terminal,
        Rect::new(l.explorer.width, 0, 120 - l.explorer.width, l.notice.y)
    );
}

#[test]
fn the_left_column_alone_fills_the_width() {
    let (_d, mut app) = panels(true, None);
    draw(&mut app, 120, 40);
    let l = app.layout;
    assert!(l.editor_hidden && l.editor.is_empty() && l.tabs.is_empty());
    assert_eq!(l.explorer.width, 120);
    assert_eq!(app.cards.len(), 1);
    assert_eq!(app.cards[0].rect.width, 120);
    assert!(!app.cards[0].right);
    assert_eq!(app.focus, Focus::Explorer);
}

#[test]
fn a_file_or_a_shown_welcome_brings_the_editor_back_with_the_users_sizes() {
    let (d, mut app) = panels(true, Some(TerminalPosition::Right));
    app.terminal.width_cols = Some(40);
    draw(&mut app, 120, 40);
    app.open_path(&d.path().join("a.txt")).unwrap();
    draw(&mut app, 120, 40);
    assert!(!app.layout.editor_hidden);
    assert_eq!(app.layout.terminal.width, 40);
    assert!(!app.layout.editor.is_empty() && !app.layout.terminal_sep.is_empty());

    let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
    draw(&mut app, 120, 40);
    run(&mut app, "explorer.toggle");
    draw(&mut app, 120, 40);
    assert!(!app.layout.editor_hidden && visible(&app));
    assert!(!app.layout.editor.is_empty() && app.layout.terminal.width < 80);
}

#[test]
fn closing_the_last_tab_moves_the_focus_off_the_hidden_editor() {
    for (at, want) in [
        (Some(TerminalPosition::Right), Focus::Terminal),
        (None, Focus::Explorer),
    ] {
        let (d, mut app) = panels(true, at);
        app.open_path(&d.path().join("a.txt")).unwrap();
        app.focus = Focus::Editor;
        draw(&mut app, 120, 40);
        run(&mut app, "file.close");
        draw(&mut app, 120, 40);
        assert!(app.docs.is_empty());
        assert_eq!(app.focus, want);
    }
}

#[test]
fn commands_that_focus_the_editor_do_not_strand_the_focus() {
    let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
    draw(&mut app, 120, 40);
    for cmd in ["focus.editor", "focus.cycle", "focus.cycle", "focus.cycle"] {
        run(&mut app, cmd);
        draw(&mut app, 120, 40);
        assert_ne!(app.focus, Focus::Editor, "{cmd}");
    }
    app.focus = Focus::Explorer;
    run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Terminal);
    run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Explorer);
}

#[test]
fn a_file_opened_from_a_focused_terminal_gets_the_keys() {
    let (d, mut app) = panels(true, Some(TerminalPosition::Right));
    draw(&mut app, 120, 40);
    assert_eq!(app.focus, Focus::Terminal);
    app.open_path(&d.path().join("a.txt")).unwrap();
    run(&mut app, "focus.editor");
    draw(&mut app, 120, 40);
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn a_hidden_editor_has_no_edge_to_drag_and_no_size_to_step() {
    let (d, mut app) = panels(true, Some(TerminalPosition::Right));
    app.open_path(&d.path().join("a.txt")).unwrap();
    draw(&mut app, 120, 40);
    let sep = app.layout.terminal_sep.x;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sep, 10);
    assert!(app.terminal.resizing);
    let before = sizes(&app);
    run(&mut app, "file.close");
    draw(&mut app, 120, 40);
    assert!(!app.terminal.resizing);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 30, 10);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 30, 10);
    for x in [sep, app.layout.terminal.x] {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, 10);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 9, 30);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 9, 30);
        assert!(app.terminal.visible && !app.terminal.resizing);
    }
    run(&mut app, "terminal.grow");
    run(&mut app, "terminal.shrink");
    run(&mut app, "terminal.shrink");
    assert_eq!(sizes(&app), before);
    let x = app.layout.terminal.x + 2;
    click(&mut app, x, 20);
    assert_eq!(app.focus, Focus::Terminal);
}

#[test]
fn showing_the_terminal_over_a_full_width_explorer_keeps_the_explorer() {
    let (_d, mut app) = panels(true, None);
    draw(&mut app, 120, 40);
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    ctrl_backtick(&mut app);
    assert_eq!(app.focus, Focus::Terminal);
    assert!(app.explorer.visible);
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(app.focus, Focus::Terminal, "a key before the next frame");
    draw(&mut app, 120, 40);
    assert!(app.layout.terminal.width > 0 && app.layout.explorer.width < 120);
}

/// A window too narrow for the side column shows the welcome again, in the editor part.
fn narrow(app: &mut App) {
    draw(app, 20, 40);
    assert!(!app.layout.editor_hidden && visible(app));
}

#[test]
fn a_key_or_a_paste_delivered_to_the_stand_in_keeps_it_there() {
    for paste in [false, true] {
        let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
        draw(&mut app, 120, 40);
        if paste {
            app.handle_paste("l");
        } else {
            app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        }
        narrow(&mut app);
        app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        assert_eq!(app.focus, Focus::Terminal, "paste: {paste}");
    }
}

#[test]
fn an_unused_stand_in_gives_the_keys_back_to_the_editor_part() {
    let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
    draw(&mut app, 120, 40);
    narrow(&mut app);
    app.tick(std::time::Instant::now());
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn a_key_for_a_dialog_does_not_settle_the_stand_in() {
    let (_d, mut app) = panels(true, Some(TerminalPosition::Right));
    draw(&mut app, 120, 40);
    let dialog = ConfirmDialog::new("Title", "Message", &["Proceed", "Stop"]);
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::Reload);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(app.dialog.is_some());
    app.dialog = None;
    narrow(&mut app);
    app.tick(std::time::Instant::now());
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn every_screen_size_draws_a_hidden_editor() {
    let sizes = [
        (80, 24),
        (120, 40),
        (40, 12),
        (30, 3),
        (31, 4),
        (20, 5),
        (10, 2),
        (1, 1),
    ];
    for at in [
        None,
        Some(TerminalPosition::Right),
        Some(TerminalPosition::Bottom),
    ] {
        for (w, h) in sizes {
            let (_d, mut app) = panels(true, at);
            draw(&mut app, w, h);
            crate::commands::palette::open(&mut app);
            draw(&mut app, w, h);
            let screen = Rect::new(0, 0, w, h);
            let l = app.layout;
            assert_eq!(app.focus, Focus::Palette, "{w}x{h}");
            let palette = app.palette.as_ref().expect("the palette is open");
            if w >= 40 && h >= 12 {
                assert!(l.editor_hidden && !palette.area.is_empty(), "{w}x{h}");
            }
            for r in [l.explorer, l.editor, l.terminal, l.tabs] {
                assert!(r.is_empty() || screen.union(r) == screen, "{w}x{h} {r:?}");
            }
        }
    }
}
