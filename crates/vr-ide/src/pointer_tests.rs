//! AC-4: the mouse pointer is the hand over what a left click acts on, the I-beam next to it, and
//! a divider's resize shape where a divider is. Each table lists the cells of one surface.

use std::path::Path;

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind as MK};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use vr_config::TerminalPosition;

use crate::app::App;
use crate::app_tests::{app_with_file, empty_app, press, run, test_app};
use crate::commands::explorer_ssh::SshView;
use crate::divider::OFF_WINDOW;
use crate::frontend::Pointer;
use crate::terminal_tests::{draw, snapshot_app};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use vr_term::TermStatus;

const HAND: Pointer = Pointer::Hand;
const TEXT: Pointer = Pointer::Text;
const NONE: KeyModifiers = KeyModifiers::NONE;

fn mouse(app: &mut App, kind: MK, (column, row): (u16, u16), modifiers: KeyModifiers) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    });
}

fn shape(app: &mut App, at: (u16, u16)) -> Pointer {
    mouse(app, MK::Moved, at, NONE);
    app.pointer()
}

#[track_caller]
fn table(app: &mut App, rows: &[(&str, (u16, u16), Pointer)]) {
    for (what, at, want) in rows {
        assert_eq!(shape(app, *at), *want, "{what} at {at:?}");
    }
}

/// The cell where `needle` starts inside `area`.
#[track_caller]
fn cell(t: &Terminal<TestBackend>, area: Rect, needle: &str) -> (u16, u16) {
    let buf = t.backend().buffer();
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let line: String = (x..area.right()).map(|x| buf[(x, y)].symbol()).collect();
            if line.starts_with(needle) {
                return (x, y);
            }
        }
    }
    panic!("{needle:?} is not in {area:?}");
}

fn row_of(r: Rect) -> Rect {
    Rect { height: 1, ..r }
}

#[test]
fn file_tabs_and_notices_are_hands_and_the_text_is_not() {
    let (d, _p, mut app, _) = app_with_file("one two\n");
    let other = d.path().join("b.txt");
    std::fs::write(&other, "x\n").unwrap();
    app.open_path(&other).unwrap();
    app.info("hello");
    let t = draw(&mut app, 100, 24);
    let l = app.layout;
    let a = cell(&t, row_of(l.tabs), "a.txt");
    table(
        &mut app,
        &[
            ("tab label", a, HAND),
            ("tab x", (a.0 + 6, a.1), HAND),
            ("empty tab row", (90, 0), TEXT),
            ("editor text", (8, l.editor.y), TEXT),
            ("notice", (1, l.notice.y), HAND),
            ("status bar", (1, l.status.y), TEXT),
        ],
    );
}

#[test]
fn a_bottom_panels_tabs_are_hands_and_its_grid_and_divider_are_not() {
    let (_d, mut app) = snapshot_app();
    let t = draw(&mut app, 100, 30);
    let l = app.layout;
    let bar = row_of(l.terminal);
    table(
        &mut app,
        &[
            ("first tab", cell(&t, bar, "sh"), HAND),
            ("second tab", cell(&t, bar, "htop"), HAND),
            ("plus", cell(&t, bar, "+"), HAND),
            ("grid", (3, l.terminal.y + 2), TEXT),
            ("divider", (3, l.terminal_top.y), Pointer::NsResize),
            ("empty bar", (99, bar.y), Pointer::NsResize),
        ],
    );
}

#[test]
fn a_right_panels_tabs_on_the_first_row_are_hands() {
    let (_d, mut app) = snapshot_app();
    app.terminal.position = TerminalPosition::Right;
    let t = draw(&mut app, 120, 30);
    let l = app.layout;
    let bar = row_of(l.terminal);
    assert_eq!(bar.y, 0);
    table(
        &mut app,
        &[
            ("tab", cell(&t, bar, "htop"), HAND),
            ("plus", cell(&t, bar, "+"), HAND),
            ("separator", (l.terminal_sep.x, 0), Pointer::EwResize),
            ("grid", (l.terminal.x + 2, 4), TEXT),
        ],
    );
    let htop = cell(&t, bar, "htop");
    mouse(&mut app, MK::Down(MouseButton::Left), htop, NONE);
    assert_eq!(
        app.terminal.active, 1,
        "the tab on the first row is clicked"
    );
}

/// A click on a connecting row runs nothing but moves the cursor there.
#[test]
fn explorer_rows_a_click_only_selects_are_hands() {
    use crate::commands::explorer_ssh::SshConn;
    use crate::ssh_conn::model::ConnId;
    use crate::ssh_conn::model::{Busy, ConnState};
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    app.explorer.visible = true;
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: ConnId([1; 16]),
            name: "devbox".into(),
            user: None,
            host: "devbox".into(),
            state: ConnState::Busy(Busy::Connecting),
            place: None,
        }],
    }));
    let t = draw(&mut app, 100, 30);
    let a = app.layout.explorer;
    let name = cell(&t, a, "devbox");
    let status = cell(&t, a, app.t("ssh_conn.row_connecting"));
    table(
        &mut app,
        &[("connecting", name, HAND), ("status line", status, HAND)],
    );
    let before = app.explorer.cursor;
    mouse(&mut app, MK::Down(MouseButton::Left), name, NONE);
    assert_ne!(app.explorer.cursor, before, "the click selects the row");
}

#[test]
fn the_edited_connection_row_and_its_connect_are_hands() {
    use crate::commands::explorer_ssh::SshConn;
    use crate::ssh_conn::model::{ConnId, ConnState, Fail};
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    app.explorer.visible = true;
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: ConnId([1; 16]),
            name: "devbox".into(),
            user: None,
            host: "devbox".into(),
            state: ConnState::Failed {
                fail: Fail::Edited,
                details: None,
            },
            place: None,
        }],
    }));
    let t = draw(&mut app, 120, 30);
    let a = app.layout.explorer;
    let status = cell(&t, a, app.t("ssh_conn.row_edited_short"));
    let line = Rect {
        y: status.1,
        height: 1,
        ..a
    };
    let connect = cell(&t, line, "Connect");
    table(
        &mut app,
        &[("state", status, HAND), ("Connect", connect, HAND)],
    );
    mouse(&mut app, MK::Down(MouseButton::Left), connect, NONE);
    assert_eq!(app.explorer.take_ssh_requests().len(), 1);
}

#[test]
fn explorer_rows_and_headers_are_hands_and_the_room_below_is_not() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("b.txt"), "x\n").unwrap();
    let (mut app, _) = test_app(d.path());
    app.explorer.visible = true;
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: Vec::new(),
    }));
    let t = draw(&mut app, 100, 30);
    let a = app.layout.explorer;
    let add = cell(&t, a, app.t("ssh_conn.add_row"));
    let header = cell(&t, a, app.t("ssh_conn.section"));
    table(
        &mut app,
        &[
            ("folder", cell(&t, a, "src"), HAND),
            ("file", cell(&t, a, "b.txt"), HAND),
            ("ssh header", header, HAND),
            ("add row", add, HAND),
            ("below the rows", (2, a.bottom() - 1), TEXT),
        ],
    );
}

/// With no folder open the welcome is gone once the Explorer shows: its rows add both.
#[test]
fn the_explorer_adds_a_folder_and_a_connection_without_the_welcome() {
    let mut app = empty_app();
    app.explorer.visible = true;
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: Vec::new(),
    }));
    let t = draw(&mut app, 100, 30);
    let a = app.layout.explorer;
    let ssh = cell(&t, a, app.t("ssh_conn.add_row"));
    let folder = cell(&t, a, app.t("welcome.add_workspace"));
    assert!(!crate::ui::welcome::visible(&app));
    table(&mut app, &[("folder", folder, HAND), ("ssh", ssh, HAND)]);
    mouse(&mut app, MK::Down(MouseButton::Left), ssh, NONE);
    assert_eq!(app.explorer.take_ssh_requests().len(), 1);
    mouse(&mut app, MK::Down(MouseButton::Left), folder, NONE);
    assert!(app.folder_picker.is_some());
}

#[test]
fn welcome_lines_and_buttons_are_hands() {
    let mut app = empty_app();
    let t = draw(&mut app, 100, 30);
    let e = app.layout.editor;
    let button = cell(&t, e, app.t("welcome.add_workspace"));
    let name = cell(&t, e, "vr-ide");
    table(&mut app, &[("button", button, HAND), ("name", name, TEXT)]);
}

#[test]
fn find_results_are_hands_and_its_fields_are_not() {
    let (_d, _p, mut app, _) = app_with_file("alpha\nalpha\n");
    press(&mut app, "ctrl+f");
    for c in "alpha".chars() {
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(c),
            NONE,
        ));
    }
    let start = std::time::Instant::now();
    while app.find.matches.len() < 2 {
        assert!(start.elapsed().as_secs() < 10, "no matches");
        app.tick(std::time::Instant::now());
    }
    draw(&mut app, 100, 30);
    let list = app.find.list_area;
    let field = (list.x + 2, app.find.area.y);
    table(
        &mut app,
        &[
            ("result", (list.x + 2, list.y), HAND),
            ("field", field, TEXT),
        ],
    );
}

#[test]
fn under_a_modal_only_its_own_targets_show_the_hand() {
    let (_d, _p, mut app, _) = app_with_file("x\n");
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "a.txt");
    assert_eq!(shape(&mut app, tab), HAND);

    run(&mut app, "app.palette");
    draw(&mut app, 100, 30);
    let list = app.palette.as_ref().unwrap().list_area;
    table(
        &mut app,
        &[
            ("palette row", (list.x + 2, list.y), HAND),
            ("palette input", (list.x + 2, list.y - 1), TEXT),
            ("tab behind the palette", tab, TEXT),
        ],
    );
    app.palette = None;

    let dialog = ConfirmDialog::new("Title", "Message", &["Proceed", "Stop"]);
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        crate::commands::dialog::DialogAction::Reload,
    );
    let t = draw(&mut app, 100, 30);
    let all = Rect::new(0, 0, 100, 30);
    let button = cell(&t, all, "Proceed");
    let message = cell(&t, all, "Message");
    table(
        &mut app,
        &[
            ("button", button, HAND),
            ("message", message, TEXT),
            ("tab behind the dialog", tab, TEXT),
        ],
    );
}

#[test]
fn enabled_menu_items_are_hands() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("b.txt"), "x\n").unwrap();
    let (mut app, _) = test_app(d.path());
    app.explorer.visible = true;
    let t = draw(&mut app, 100, 30);
    let file = cell(&t, app.layout.explorer, "b.txt");
    mouse(&mut app, MK::Down(MouseButton::Right), file, NONE);
    draw(&mut app, 100, 30);
    let m = app.explorer.menu.as_ref().unwrap().area;
    table(
        &mut app,
        &[
            ("item", (m.x + 2, m.y + 1), HAND),
            ("border", (m.x, m.y), TEXT),
            ("outside", (90, 20), TEXT),
        ],
    );
}

#[test]
fn folder_picker_buttons_and_rows_are_hands() {
    let mut app = empty_app();
    app.add_workspace_action();
    draw(&mut app, 100, 30);
    let g = app.folder_picker.as_ref().unwrap().0.geometry;
    let at = |r: Rect| (r.x, r.y);
    table(
        &mut app,
        &[
            ("open", at(g.open_button), HAND),
            ("cancel", at(g.cancel_button), HAND),
            ("hidden toggle", at(g.hidden_toggle), HAND),
            ("first row", at(g.list), HAND),
            ("popup corner", at(g.popup), TEXT),
        ],
    );
}

#[test]
fn ssh_form_buttons_are_hands_and_its_fields_are_not() {
    use crate::ssh_conn::model::StoreKind;
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    app.state_dir = Some(d.path().to_path_buf());
    let secrets = std::sync::Arc::new(crate::ssh_conn::secret_store::MemoryStore::new(
        StoreKind::None,
    ));
    assert!(crate::commands::ssh_form::open_form(
        &mut app,
        crate::commands::ssh_form::Mode::Add,
        secrets
    ));
    let t = draw(&mut app, 100, 40);
    let all = Rect::new(0, 0, 100, 40);
    let cancel = cell(&t, all, app.t("dialog.cancel"));
    let port = cell(&t, all, "22");
    table(&mut app, &[("cancel", cancel, HAND), ("field", port, TEXT)]);
}

#[test]
fn a_link_is_a_hand_only_while_ctrl_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let grid = crate::links_tests::grid(80, 9, &["$ curl https://example.com/x"]);
    let mut app = crate::links_tests::term_fake_app(dir.path(), grid);
    let t = draw(&mut app, 80, 24);
    let at = crate::links_tests::find(&t, "example.com");
    table(&mut app, &[("no modifier", at, TEXT)]);
    mouse(&mut app, MK::Moved, at, KeyModifiers::CONTROL);
    assert_eq!(app.pointer(), HAND);
    mouse(&mut app, MK::Moved, (at.0, at.1 + 2), KeyModifiers::CONTROL);
    assert_eq!(app.pointer(), TEXT, "no link there");
    // Ctrl pressed and released under a still pointer.
    mouse(&mut app, MK::Moved, at, NONE);
    mouse(
        &mut app,
        MK::Moved,
        at,
        KeyModifiers::CONTROL | crate::links::MODIFIERS_ONLY,
    );
    assert_eq!(app.pointer(), HAND);
    mouse(&mut app, MK::Moved, at, crate::links::MODIFIERS_ONLY);
    assert_eq!(app.pointer(), TEXT);
}

#[test]
fn the_shape_follows_a_redraw_under_a_still_pointer() {
    let (_d, _p, mut app, _) = app_with_file("x\n");
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "a.txt");
    assert_eq!(shape(&mut app, tab), HAND);
    app.close_doc(0);
    draw(&mut app, 100, 30);
    assert_eq!(app.pointer(), TEXT);
}

#[test]
fn leaving_the_window_gives_the_i_beam() {
    let (_d, _p, mut app, _) = app_with_file("x\n");
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "a.txt");
    assert_eq!(shape(&mut app, tab), HAND);
    mouse(&mut app, MK::Moved, (OFF_WINDOW, OFF_WINDOW), NONE);
    assert_eq!(app.pointer(), TEXT);
}

/// The window reports a release outside it at the clamped cell, then the off-window motion.
#[test]
fn a_drag_that_ends_off_the_window_holds_no_button_and_no_pointer() {
    let (_d, _p, mut app, _) = app_with_file("one two\n");
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "a.txt");
    let text = (6, app.layout.editor.y);
    mouse(&mut app, MK::Down(MouseButton::Left), text, NONE);
    mouse(&mut app, MK::Drag(MouseButton::Left), tab, NONE);
    assert_eq!(app.mouse_held, Some(MouseButton::Left), "left while held");
    mouse(&mut app, MK::Up(MouseButton::Left), tab, NONE);
    mouse(&mut app, MK::Moved, (OFF_WINDOW, OFF_WINDOW), NONE);
    assert_eq!(app.mouse_held, None);
    assert_eq!(app.pointer(), TEXT);
}

#[test]
fn a_text_drag_keeps_the_i_beam() {
    let (_d, _p, mut app, _) = app_with_file("one two\n");
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "a.txt");
    let text = (6, app.layout.editor.y);
    mouse(&mut app, MK::Down(MouseButton::Left), text, NONE);
    mouse(&mut app, MK::Drag(MouseButton::Left), tab, NONE);
    assert_eq!(app.pointer(), TEXT);
}

#[test]
fn motion_over_text_does_not_redraw() {
    let (_d, _p, mut app, _) = app_with_file("one two\n");
    draw(&mut app, 100, 30);
    app.dirty = false;
    mouse(&mut app, MK::Moved, (6, 1), NONE);
    mouse(&mut app, MK::Moved, (7, 1), NONE);
    assert!(!app.dirty);
}

#[test]
fn the_changes_rows_a_click_selects_are_hands() {
    let f = crate::git_tests::Fixture::new();
    f.commit("a.txt", "one\n", "first");
    f.write("a.txt", "two\n");
    let mut app = crate::git_tests::single(&f, &f.dir);
    run(&mut app, "changes.review");
    crate::git_tests::wait(&mut app, "the changes list", |a| {
        !a.changes.busy() && !a.changes.lines.contains(&crate::changes::Line::Loading)
    });
    app.changes
        .lines
        .insert(0, crate::changes::Line::Header("proj".into()));
    let t = draw(&mut app, 100, 30);
    let a = app.layout.explorer;
    table(
        &mut app,
        &[
            ("file row", cell(&t, a, "a.txt"), HAND),
            ("section header", (a.x + 1, a.y + 1), HAND),
            ("title", (a.x + 1, a.y), TEXT),
            ("below the rows", (a.x + 1, a.bottom() - 1), TEXT),
        ],
    );
}

#[test]
fn the_open_as_text_label_of_an_svg_is_a_hand() {
    let d = tempfile::tempdir().unwrap();
    let pic = d.path().join("p.svg");
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>\n";
    std::fs::write(&pic, svg).unwrap();
    let (mut app, _) = test_app(Path::new(d.path()));
    app.open_path(&pic).unwrap();
    draw(&mut app, 100, 30);
    let label = app.media.text_at;
    assert!(label.width > 0);
    table(
        &mut app,
        &[
            ("label", (label.x, label.y), HAND),
            ("beside it", (label.right() + 1, label.y), TEXT),
        ],
    );
}

#[test]
fn the_hand_reaches_a_terminal_as_osc22() {
    assert_eq!(Pointer::Hand.osc_name(), "pointer");
}

/// An SSH terminal tab in the editor strip, shown in the editor area.
fn show_ssh_tab(app: &mut App) {
    use crate::commands::terminal::{self as term, TermTab};
    let conn = crate::ssh_conn::model::ConnId([7; 16]);
    let strip = TermTab::fake_editor(conn, "web", vr_core::place::PlaceId::LOCAL);
    app.terminal.editor.push(strip);
    term::show_editor_tab(app, 0);
}

#[test]
fn the_rename_field_of_an_ssh_tab_keeps_the_i_beam() {
    let (_d, _p, mut app, _) = app_with_file("x\n");
    show_ssh_tab(&mut app);
    let t = draw(&mut app, 100, 30);
    let tab = cell(&t, row_of(app.layout.tabs), "web");
    assert_eq!(shape(&mut app, tab), HAND);
    let id = app.terminal.editor[0].id();
    crate::commands::terminal::start_rename(&mut app, id);
    draw(&mut app, 100, 30);
    assert_eq!(shape(&mut app, tab), TEXT);
}

#[test]
fn the_tab_bar_of_a_full_screen_ssh_tab_is_a_hand() {
    let (_d, _p, mut app, _) = app_with_file("x\n");
    show_ssh_tab(&mut app);
    draw(&mut app, 100, 30);
    run(&mut app, "terminal.full_screen");
    let t = draw(&mut app, 100, 30);
    assert!(!app.terminal.visible, "the panel stays hidden");
    let bar = row_of(app.layout.terminal);
    let tab = cell(&t, bar, "web");
    table(
        &mut app,
        &[("tab", tab, HAND), ("grid", (3, bar.y + 3), TEXT)],
    );
}

#[test]
fn a_guarded_button_is_a_hand_only_after_its_guard() {
    let mut app = empty_app();
    let now = std::time::Instant::now();
    let span = std::time::Duration::from_secs(600);
    for (opened, want) in [(now, TEXT), (now - span, HAND)] {
        app.dialog = None;
        let dialog =
            ConfirmDialog::new("Title", "Message", &["Proceed", "Stop"]).guarded(0, span, opened);
        app.open_dialog(
            DialogWidget::Confirm(dialog),
            crate::commands::dialog::DialogAction::Reload,
        );
        let t = draw(&mut app, 100, 30);
        let button = cell(&t, Rect::new(0, 0, 100, 30), "Proceed");
        table(&mut app, &[("button", button, want)]);
    }
}

#[test]
fn project_search_results_are_hands() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("b.txt"), "alpha\n").unwrap();
    let (mut app, _) = test_app(d.path());
    run(&mut app, "search.project");
    for c in "alpha".chars() {
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(c),
            NONE,
        ));
    }
    press(&mut app, "enter");
    let start = std::time::Instant::now();
    while app.search.running() || app.search.busy() {
        assert!(start.elapsed().as_secs() < 20, "search did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
        app.drain_search();
    }
    assert!(!app.search.rows().is_empty());
    draw(&mut app, 100, 30);
    let list = app.search.list_area;
    table(
        &mut app,
        &[
            ("result", (list.x + 2, list.y), HAND),
            ("below the results", (list.x + 2, list.bottom() - 1), TEXT),
        ],
    );
}

/// The lookup reads the disk, so a still pointer keeps its answer until the grid is drawn again.
#[test]
fn a_link_is_looked_up_again_only_after_a_redraw() {
    let dir = tempfile::tempdir().unwrap();
    let grid = |line: &str| crate::links_tests::grid(80, 9, &[line]);
    let link = grid("$ curl https://example.com/x");
    let mut app = crate::links_tests::term_fake_app(dir.path(), link);
    let t = draw(&mut app, 80, 24);
    let at = crate::links_tests::find(&t, "example.com");
    mouse(&mut app, MK::Moved, at, KeyModifiers::CONTROL);
    assert_eq!(app.pointer(), HAND);
    app.terminal.tabs[0].show_grid(grid("$ nothing to open here"));
    assert_eq!(app.pointer(), HAND, "not drawn yet: no second lookup");
    draw(&mut app, 80, 24);
    assert_eq!(app.pointer(), TEXT, "the new grid under the still pointer");
}

#[test]
fn a_kept_link_answer_follows_the_cell_and_the_tab() {
    let dir = tempfile::tempdir().unwrap();
    let grid = |line: &str| crate::links_tests::grid(80, 9, &[line]);
    let link = grid("$ curl https://example.com/x");
    let mut app = crate::links_tests::term_fake_app(dir.path(), link);
    let other = grid("$ nothing to open here");
    let tab = crate::commands::terminal::TermTab::fake(other, "two", TermStatus::Running);
    app.terminal.tabs.push(tab);
    app.terminal.active = 0;
    let t = draw(&mut app, 80, 24);
    let at = crate::links_tests::find(&t, "example.com");
    mouse(&mut app, MK::Moved, at, KeyModifiers::CONTROL);
    assert_eq!(app.pointer(), HAND);
    mouse(&mut app, MK::Moved, (at.0, at.1 + 1), KeyModifiers::CONTROL);
    assert_eq!(
        app.pointer(),
        TEXT,
        "another cell, nothing drawn in between"
    );
    mouse(&mut app, MK::Moved, at, KeyModifiers::CONTROL);
    assert_eq!(app.pointer(), HAND);
    run(&mut app, "terminal.next");
    draw(&mut app, 80, 24);
    assert_eq!(app.pointer(), TEXT, "the other tab under the still pointer");
}
