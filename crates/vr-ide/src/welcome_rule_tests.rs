//! AC-6: when the welcome screen is shown, and that a hidden one has no targets.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::App;
use crate::app_tests::{empty_app, run, test_app};
use crate::terminal_tests::{draw, fake_tab, row_text};
use crate::ui::welcome::visible;
use vr_term::TermStatus;

fn editor_is_blank(app: &mut App, w: u16, h: u16) -> bool {
    let t = draw(app, w, h);
    let e = app.layout.editor;
    (e.y..e.bottom()).all(|y| {
        let row: String = row_text(&t, y)
            .chars()
            .skip(usize::from(e.x))
            .take(usize::from(e.width))
            .collect();
        row.trim().is_empty()
    })
}

#[test]
fn the_left_column_hides_the_welcome_and_its_targets() {
    let mut app = empty_app();
    draw(&mut app, 100, 30);
    assert!(visible(&app) && !app.welcome_hits.is_empty());
    app.explorer.visible = true;
    assert!(editor_is_blank(&mut app, 100, 30));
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
    assert!(editor_is_blank(&mut app, 100, 30));
    assert!(!visible(&app));
}
