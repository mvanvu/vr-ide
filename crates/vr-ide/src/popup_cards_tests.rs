//! Every popup a frame draws is recorded in `App::popups`, so the window draws no card part over
//! its cells (D-UX4-27); a closed popup leaves none behind.

use std::fs;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::dialog::DialogAction;
use crate::commands::ssh_form::{self, Mode};
use crate::folder_picker::{FolderPicker, PickFor};
use crate::ssh_conn::model::StoreKind;
use crate::ssh_conn::secret_store::MemoryStore;
use crate::terminal_tests::fake_tab;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};

const W: u16 = 120;
const H: u16 = 30;

fn project() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut app);
    crate::app_tests::keep_editor_shown(&mut app);
    draw(&mut app);
    (dir, app)
}

fn draw(app: &mut App) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(W, H)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// Draws a frame and returns the one popup it recorded, checked against the bordered box drawn.
fn the_popup(app: &mut App, what: &str) -> Rect {
    let t = draw(app);
    assert_eq!(app.popups.len(), 1, "{what}: one popup recorded");
    let r = app.popups[0];
    let buf = t.backend().buffer();
    assert_eq!(buf[(r.x, r.y)].symbol(), "┌", "{what}: its top-left corner");
    assert_eq!(
        buf[(r.right() - 1, r.bottom() - 1)].symbol(),
        "┘",
        "{what}: its bottom-right corner"
    );
    r
}

fn closed(app: &mut App, what: &str) {
    draw(app);
    assert!(
        app.popups.is_empty(),
        "{what}: a closed popup leaves no rectangle"
    );
    assert!(!app.cards.is_empty(), "{what}: the panels are still cards");
}

#[test]
fn each_popup_kind_is_recorded_while_open_and_dropped_when_closed() {
    let (dir, mut app) = project();
    assert!(app.popups.is_empty());
    let gap = app.layout.explorer.right() - 1;

    crate::commands::palette::open(&mut app);
    let r = the_popup(&mut app, "palette");
    assert!(
        (r.x..r.right()).contains(&gap),
        "the palette crosses the explorer's gap column"
    );
    app.palette = None;
    closed(&mut app, "palette");

    let row = app.layout.explorer.y + 1;
    crate::commands::explorer_menu::open(&mut app, gap - 2, row);
    the_popup(&mut app, "explorer menu");
    crate::commands::explorer_menu::close(&mut app);
    closed(&mut app, "explorer menu");

    let p = FolderPicker::new(dir.path(), dir.path());
    app.folder_picker = Some((p, PickFor::AddWorkspace));
    the_popup(&mut app, "folder picker");
    app.folder_picker = None;
    closed(&mut app, "folder picker");

    let state = tempfile::tempdir().unwrap();
    app.state_dir = Some(state.path().to_path_buf());
    let secrets = Arc::new(MemoryStore::new(StoreKind::SecretService));
    assert!(ssh_form::open_form(&mut app, Mode::Add, secrets));
    the_popup(&mut app, "ssh form");
    app.ssh.form.open = None;
    closed(&mut app, "ssh form");

    app.open_dialog(
        DialogWidget::Confirm(ConfirmDialog::new("Other", "x", &["OK"])),
        DialogAction::GotoLine,
    );
    the_popup(&mut app, "dialog");
    app.dialog = None;
    closed(&mut app, "dialog");
}

/// An app whose one terminal tab holds the whole window (f11), drawn once.
fn full_screen_app() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.terminal
        .tabs
        .push(fake_tab("sh", vr_term::TermStatus::Running));
    app.keyboard_enhanced = true;
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    assert!(crate::commands::terminal::full_screen(&app));
    draw(&mut app);
    (dir, app)
}

#[test]
fn full_screen_records_the_tab_menu_palette_and_picker() {
    let (dir, mut app) = full_screen_app();
    assert!(app.popups.is_empty());
    assert!(app.cards.is_empty(), "full screen has no window cards");

    let id = app.terminal.tabs[0].id();
    crate::commands::explorer_menu::open_terminal(&mut app, id, 2, 0);
    the_popup(&mut app, "full-screen tab menu");
    crate::commands::explorer_menu::close(&mut app);
    draw(&mut app);
    assert!(app.popups.is_empty(), "the closed tab menu leaves none");

    crate::commands::palette::open(&mut app);
    the_popup(&mut app, "full-screen palette");
    app.palette = None;
    draw(&mut app);
    assert!(app.popups.is_empty(), "the closed palette leaves none");

    let p = FolderPicker::new(dir.path(), dir.path());
    app.folder_picker = Some((p, PickFor::AddWorkspace));
    the_popup(&mut app, "full-screen folder picker");
    app.folder_picker = None;
    draw(&mut app);
    assert!(app.popups.is_empty(), "the closed picker leaves none");
}

#[test]
fn the_tab_menu_in_the_main_window_is_recorded() {
    let (_dir, mut app) = project();
    app.terminal
        .tabs
        .push(fake_tab("sh", vr_term::TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app);
    let id = app.terminal.tabs[0].id();
    let row = app.layout.terminal.y;
    let col = app.layout.terminal.x + 2;
    crate::commands::explorer_menu::open_terminal(&mut app, id, col, row);
    the_popup(&mut app, "tab menu");
    crate::commands::explorer_menu::close(&mut app);
    closed(&mut app, "tab menu");
}
