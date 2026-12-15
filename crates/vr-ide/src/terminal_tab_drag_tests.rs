//! FR-19 (AC-F3): terminal tabs reorder by a mouse drag along the panel's tab bar, at the
//! bottom and on the right, with overflowing tabs; a press without movement still switches, the
//! `+` and `x` keep working and a press on the empty bar still resizes a bottom panel.

use std::path::Path;

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use vr_config::TerminalPosition;
use vr_term::TermStatus;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::terminal_tests::{draw, fake_tab, row_text};
use crate::ui::terminal_view::tab_bar;

/// A shown panel with fake terminals titled `titles`, the first one active and focused.
fn tabs_app(titles: &[&str]) -> App {
    let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
    for t in titles {
        app.terminal.tabs.push(fake_tab(t, TermStatus::Running));
    }
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app
}

fn titles(app: &App) -> Vec<String> {
    app.terminal.tabs.iter().map(|t| t.title()).collect()
}

fn active_title(app: &App) -> String {
    app.terminal.tabs[app.terminal.active].title()
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

/// Screen column of the middle of terminal `i`'s label as the bar is laid out now.
fn label_col(app: &App, i: usize) -> u16 {
    let bar = tab_bar(app, app.layout.terminal.width);
    let t = bar
        .tabs
        .iter()
        .find(|t| t.index == i)
        .unwrap_or_else(|| panic!("tab {i} is not drawn"));
    app.layout.terminal.x + t.x + 2
}

/// Press at `from`, move cell by cell to `to` on row `row` (as terminals report a drag), release.
fn drag(app: &mut App, from: u16, to: u16, row: u16) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), from, row);
    let mut x = from;
    while x != to {
        x = if to > x { x + 1 } else { x - 1 };
        mouse(app, MouseEventKind::Drag(MouseButton::Left), x, row);
    }
    mouse(app, MouseEventKind::Up(MouseButton::Left), to, row);
}

#[test]
fn dragging_a_tab_right_moves_it_there_and_keeps_it_active() {
    let mut app = tabs_app(&["one", "two", "three"]);
    draw(&mut app, 80, 24);
    let height = app.terminal.height_percent;
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 0), label_col(&app, 2));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["two", "three", "one"]);
    assert_eq!(active_title(&app), "one");
    assert_eq!(app.terminal.active, 2);
    // A drag on a label moves the tab; it does not resize the panel.
    assert_eq!(app.terminal.height_percent, height);
    // The labels follow the new order.
    let t = draw(&mut app, 80, 24);
    let bar = row_text(&t, app.layout.terminal.y);
    assert!(bar.starts_with(" >_ two x  >_ three x  >_ one x "), "{bar}");
}

#[test]
fn dragging_a_tab_left_moves_it_there() {
    let mut app = tabs_app(&["one", "two", "three"]);
    app.terminal.active = 2;
    draw(&mut app, 80, 24);
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 2), label_col(&app, 0));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["three", "one", "two"]);
    assert_eq!(active_title(&app), "three");
    assert_eq!(app.terminal.active, 0);
}

#[test]
fn a_press_and_release_without_movement_only_switches() {
    let mut app = tabs_app(&["one", "two", "three"]);
    draw(&mut app, 80, 24);
    let y = app.layout.terminal.y;
    let x = label_col(&app, 1);
    drag(&mut app, x, x, y);
    assert_eq!(titles(&app), ["one", "two", "three"]);
    assert_eq!(app.terminal.active, 1);
    // A drag that stays on the pressed tab moves nothing either.
    let x = label_col(&app, 2);
    drag(&mut app, x, x + 3, y);
    assert_eq!(titles(&app), ["one", "two", "three"]);
    assert_eq!(app.terminal.active, 2);
}

#[test]
fn f8_and_shift_f8_follow_the_new_order() {
    let mut app = tabs_app(&["one", "two", "three"]);
    draw(&mut app, 80, 24);
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 0), label_col(&app, 1));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["two", "one", "three"]);
    assert_eq!(active_title(&app), "one");
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(active_title(&app), "three");
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(active_title(&app), "two");
    app.run_command("terminal.prev", CmdArgs::None);
    assert_eq!(active_title(&app), "three");
    // The status bar counts in the new order.
    app.run_command("terminal.prev", CmdArgs::None);
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, 23).contains(" 2/3 "), "{}", row_text(&t, 23));
}

/// Moving a wide label over a narrow one does not swap it back on the next cell: the tab only
/// moves once the mouse would lie on it at its new place.
#[test]
fn a_wide_tab_over_a_narrow_one_does_not_flip_back() {
    let mut app = tabs_app(&["a-rather-long-title", "b", "c"]);
    draw(&mut app, 100, 24);
    let y = app.layout.terminal.y;
    let start = label_col(&app, 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), start, y);
    let mut seen = Vec::new();
    let end = label_col(&app, 2) + 1;
    for x in start + 1..=end {
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
        let a = app
            .terminal
            .tabs
            .iter()
            .position(|t| t.title() == "a-rather-long-title")
            .unwrap();
        if seen.last() != Some(&a) {
            seen.push(a);
        }
    }
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), end, y);
    // It only ever moves right, one place at a time.
    assert!(seen.windows(2).all(|w| w[1] == w[0] + 1), "{seen:?}");
    assert_eq!(seen.last(), Some(&2), "{seen:?}");
    assert_eq!(active_title(&app), "a-rather-long-title");
}

#[test]
fn a_drag_released_outside_the_panel_ends_the_move() {
    let mut app = tabs_app(&["one", "two", "three"]);
    draw(&mut app, 80, 24);
    let y = app.layout.terminal.y;
    let from = label_col(&app, 0);
    let to = label_col(&app, 1);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), from, y);
    for x in from + 1..=to {
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
    }
    // Up over the editor: the move stays, the drag is over.
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), to, 3);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), to, 3);
    assert_eq!(titles(&app), ["two", "one", "three"]);
    let before = titles(&app);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 2, y);
    assert_eq!(
        titles(&app),
        before,
        "a stray drag after the release moved a tab"
    );
    // The editor gets the next click.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 5, 3);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 5, 3);
    assert_ne!(app.focus, Focus::Terminal);
}

#[test]
fn the_empty_bar_still_resizes_and_plus_and_x_still_work() {
    let mut app = tabs_app(&["one", "two", "three"]);
    // Exited, so its 'x' closes it without asking (a fake terminal has no foreground to tell).
    app.terminal.tabs[0] = fake_tab("one", TermStatus::Exited(0));
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    let height = app.terminal.height_percent;
    // Empty part of the bar (left of the hint), dragged up: a resize.
    let bar = tab_bar(&app, area.width);
    let empty = area.x + bar.plus.unwrap() + crate::ui::terminal_view::PLUS_WIDTH + 2;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        empty,
        area.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        empty,
        area.y - 4,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        empty,
        area.y - 4,
    );
    assert!(app.terminal.height_percent > height);
    assert_eq!(titles(&app), ["one", "two", "three"]);
    draw(&mut app, 80, 24);
    // After a move the 'x' of the moved tab closes that terminal.
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 0), label_col(&app, 2));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["two", "three", "one"]);
    draw(&mut app, 80, 24);
    let bar = tab_bar(&app, app.layout.terminal.width);
    let t = bar.tabs.iter().find(|t| t.index == 2).unwrap();
    let x = app.layout.terminal.x + t.x + t.close.unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(titles(&app), ["two", "three"]);
}

#[test]
fn tabs_reorder_on_the_right_too() {
    let mut app = tabs_app(&["one", "two", "three"]);
    app.terminal.position = TerminalPosition::Right;
    draw(&mut app, 160, 40);
    assert!(app.layout.terminal_sep.width > 0, "panel is on the right");
    let before = (app.terminal.height_percent, app.terminal.width_percent);
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 0), label_col(&app, 2));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["two", "three", "one"]);
    assert_eq!(active_title(&app), "one");
    let (from, to) = (label_col(&app, 2), label_col(&app, 1));
    drag(&mut app, from, to, y);
    assert_eq!(titles(&app), ["two", "one", "three"]);
    assert_eq!(
        (app.terminal.height_percent, app.terminal.width_percent),
        before
    );
}

/// With more tabs than fit, the active one stays in view behind `+N`: dragging it onto the
/// marker carries it past the hidden tabs one place per cell, dragging it left past the first
/// drawn tab carries it back.
#[test]
fn an_overflowing_bar_carries_the_tab_past_hidden_ones() {
    let names: Vec<String> = (1..=6)
        .map(|i| format!("user@host: ~/DEV/project-{i}"))
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut app = tabs_app(&refs);
    draw(&mut app, 50, 24);
    let bar = tab_bar(&app, app.layout.terminal.width);
    assert!(bar.more.is_some(), "the bar overflows at 50 columns");
    let y = app.layout.terminal.y;
    let first = names[0].clone();
    let from = label_col(&app, 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), from, y);
    // Onto the `+N` marker and a few cells along it.
    let bar = tab_bar(&app, app.layout.terminal.width);
    let last = bar.tabs.last().unwrap();
    let marker = app.layout.terminal.x + last.x + last.width;
    for x in from + 1..=marker + 8 {
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
        draw(&mut app, 50, 24);
    }
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        marker + 8,
        y,
    );
    assert_eq!(app.terminal.tabs.last().unwrap().title(), first);
    assert_eq!(active_title(&app), first);
    // Back to the front: drag left from the tab to the bar's first column, a cell at a time.
    draw(&mut app, 50, 24);
    let from = label_col(&app, 5);
    let x0 = app.layout.terminal.x;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), from, y);
    let mut x = from;
    let mut moves = 0;
    while app.terminal.active > 0 && moves < 200 {
        x = if x > x0 { x - 1 } else { x0 };
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
        draw(&mut app, 50, 24);
        moves += 1;
    }
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(app.terminal.tabs[0].title(), first, "{:?}", titles(&app));
    assert_eq!(active_title(&app), first);
}

/// A narrow panel on the right draws only the active tab, with the others hidden before it:
/// dragging it left onto the panel's edge and over the editor walks it toward the front, one
/// place per cell, as `+N` does to the right.
#[test]
fn a_lone_drawn_tab_walks_left_past_hidden_ones() {
    let names: Vec<String> = (1..=6)
        .map(|i| format!("user@host: ~/DEV/a-much-longer-title-{i}"))
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut app = tabs_app(&refs);
    app.terminal.position = TerminalPosition::Right;
    app.terminal.active = 5;
    draw(&mut app, 80, 24);
    assert!(app.layout.terminal_sep.width > 0, "panel is on the right");
    let bar = tab_bar(&app, app.layout.terminal.width);
    assert_eq!(bar.tabs.len(), 1, "one tab drawn");
    assert!(bar.more.is_some(), "the others are hidden");
    let y = app.layout.terminal.y;
    let from = label_col(&app, 5);
    let edge = app.layout.terminal.x;
    // Onto the label's mark without leaving the panel: one place toward the front.
    drag(&mut app, from, edge + 1, y);
    assert_eq!(app.terminal.active, 4, "{:?}", titles(&app));
    assert_eq!(active_title(&app), names[5]);
    draw(&mut app, 80, 24);
    let from = label_col(&app, 4);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), from, y);
    let mut x = from;
    while x > edge - 8 {
        x -= 1;
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
        draw(&mut app, 80, 24);
    }
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(active_title(&app), names[5]);
    assert_eq!(app.terminal.active, 0, "{:?}", titles(&app));
    // The others keep their order.
    assert_eq!(titles(&app)[1..], names[..5]);
}

// ---- U6: titles, the accent mark, the tab menu and rename (AC-TM4..6, D-UI3-6) -----------------

use crate::commands::terminal as term;
use crate::terminal_tests::{ctrl_backtick, term_app, typ, wait_text};
use crossterm::event::{KeyCode, KeyEvent};

/// A shown panel with fake terminals started in `dirs`, the first one active and focused.
fn dirs_app(dirs: &[&str]) -> App {
    let mut app = tabs_app(&vec!["sh"; dirs.len()]);
    for (tab, dir) in app.terminal.tabs.iter_mut().zip(dirs) {
        tab.cwd = Some(std::path::PathBuf::from(dir));
    }
    app
}

fn labels(app: &App) -> Vec<String> {
    (0..app.terminal.tabs.len())
        .map(|i| app.terminal.label(i))
        .collect()
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// The labels of the right-click menu open now.
fn menu_labels(app: &App) -> Vec<&'static str> {
    let menu = app.explorer.menu.as_ref().expect("a menu is open");
    menu.items.iter().map(|i| i.label).collect()
}

/// Right-clicks panel tab `i`, then left-clicks the menu's item `item`.
fn menu_pick(app: &mut App, i: usize, item: usize) {
    draw(app, 80, 24);
    let y = app.layout.terminal.y;
    mouse(
        app,
        MouseEventKind::Down(MouseButton::Right),
        label_col(app, i),
        y,
    );
    draw(app, 80, 24);
    let area = app.explorer.menu.as_ref().expect("a menu is open").area;
    mouse(
        app,
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y + 1 + item as u16,
    );
}

/// AC-TM5 / D-UI3-6: a tab is titled with its folder's name; tabs in the same folder get ` 2`,
/// ` 3` in the order they were opened, whatever order the bar shows them in.
#[test]
fn terminal_tabs_are_titled_by_folder_and_numbered_in_open_order() {
    let mut app = dirs_app(&[
        "/home/user/DEV/shop",
        "/home/user/DEV/shop",
        "/srv/api",
        "/",
    ]);
    app.terminal.tabs.push({
        let mut t = fake_tab("sh", TermStatus::Running);
        t.cwd = Some("/home/user/DEV/shop".into());
        t
    });
    assert_eq!(labels(&app), ["shop", "shop 2", "api", "/", "shop 3"]);
    let t = draw(&mut app, 120, 24);
    let bar = row_text(&t, app.layout.terminal.y);
    assert!(
        bar.starts_with(" >_ shop x  >_ shop 2 x  >_ api x  >_ / x  >_ shop 3 x "),
        "{bar}"
    );
    // Dragged to the front, the second-opened tab keeps its number.
    let y = app.layout.terminal.y;
    let (from, to) = (label_col(&app, 1), label_col(&app, 0));
    drag(&mut app, from, to - 2, y);
    assert_eq!(labels(&app), ["shop 2", "shop", "api", "/", "shop 3"]);
    // The first one closed: the next in open order takes the plain title.
    term::close_tab(&mut app, 1);
    assert_eq!(labels(&app), ["shop", "api", "/", "shop 2"]);
}

/// AC-TM5 / AC-TM6 on a real shell: the title follows `cd` until the tab is renamed; the name
/// then sticks wherever the shell goes.
#[test]
fn a_terminal_tab_follows_its_shells_folder_until_renamed() {
    let (d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    draw(&mut app, 80, 24);
    let folder = d.path().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(app.terminal.label(0), folder);
    typ(&mut app, "mkdir sub; cd sub; echo in-$((2+3))\n");
    wait_text(&app, "in-5");
    draw(&mut app, 80, 24);
    assert_eq!(app.terminal.label(0), "sub");
    let id = app.terminal.tabs[0].id();
    term::start_rename(&mut app, id);
    for _ in 0.."sub".len() {
        key(&mut app, KeyCode::Backspace);
    }
    typ(&mut app, "build\n");
    assert_eq!(app.terminal.label(0), "build");
    typ(&mut app, "cd ..; echo out-$((3+4))\n");
    wait_text(&app, "out-7");
    let t = draw(&mut app, 80, 24);
    assert_eq!(app.terminal.label(0), "build");
    assert!(row_text(&t, app.layout.terminal.y).starts_with(" >_ build x "));
}

/// Gives the tab `id` an empty name from its rename field: back to the automatic title.
fn clear_name(app: &mut App, id: crate::ssh_conn::model::TermId) {
    term::start_rename(app, id);
    let typed = app.terminal.rename_field(id).expect("field open").text();
    for _ in 0..typed.chars().count() {
        key(app, KeyCode::Backspace);
    }
    key(app, KeyCode::Enter);
    assert!(app.terminal.rename_field(id).is_none());
}

/// AC-TM6: a renamed tab whose shell moved, then cleared, is titled by the folder the shell is
/// in now straight away (one folder read), not by its start folder until new output.
#[test]
fn clearing_a_rename_titles_the_tab_by_the_shells_folder_now() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    draw(&mut app, 80, 24);
    let id = app.terminal.tabs[0].id();
    app.terminal.tabs[0].rename(Some("build"));
    typ(&mut app, "mkdir beta; cd beta; echo in-$((2+3))\n");
    wait_text(&app, "in-5");
    draw(&mut app, 80, 24);
    assert_eq!(app.terminal.label(0), "build");
    let reads = app.terminal.tabs[0].folder_reads;
    clear_name(&mut app, id);
    assert_eq!(app.terminal.label(0), "beta");
    assert_eq!(app.terminal.tabs[0].folder_reads, reads + 1);
    let t = draw(&mut app, 80, 24);
    assert!(
        row_text(&t, app.layout.terminal.y).starts_with(" >_ beta x "),
        "{}",
        row_text(&t, app.layout.terminal.y)
    );
    // Redraws with nothing new read nothing more.
    for _ in 0..5 {
        draw(&mut app, 80, 24);
    }
    assert_eq!(app.terminal.tabs[0].folder_reads, reads + 1);

    // The same for a tab in the background: renamed, moved, a second tab made active, cleared.
    typ(&mut app, "mkdir gamma; cd gamma; echo in-$((3+4))\n");
    wait_text(&app, "in-7");
    draw(&mut app, 80, 24);
    app.terminal.tabs[0].rename(Some("db"));
    typ(&mut app, "cd ..; echo out-$((4+5))\n");
    wait_text(&app, "out-9");
    app.run_command("terminal.new", CmdArgs::None);
    assert_eq!(app.terminal.active, 1);
    draw(&mut app, 80, 24);
    clear_name(&mut app, id);
    assert_eq!(app.terminal.label(0), "beta");
    assert_eq!(app.terminal.active, 1);
}

/// A tab whose shell changed folder while the panel was hidden shows that folder once the
/// panel is shown again.
#[test]
fn a_folder_change_while_the_panel_is_hidden_shows_when_it_is_shown() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    draw(&mut app, 80, 24);
    typ(
        &mut app,
        "mkdir delta; sleep 0.3; cd delta; echo in-$((5+6))\n",
    );
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible);
    wait_text(&app, "in-11");
    for _ in 0..3 {
        draw(&mut app, 80, 24);
    }
    ctrl_backtick(&mut app);
    assert!(app.terminal.visible);
    let t = draw(&mut app, 80, 24);
    assert_eq!(app.terminal.label(0), "delta");
    assert!(
        row_text(&t, app.layout.terminal.y).starts_with(" >_ delta x "),
        "{}",
        row_text(&t, app.layout.terminal.y)
    );
}

/// A redraw with nothing new on the shell's screen looks up no folder (no syscall per frame);
/// new output does.
#[test]
fn the_folder_is_read_only_after_new_output() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    draw(&mut app, 80, 24);
    std::thread::sleep(std::time::Duration::from_millis(150));
    draw(&mut app, 80, 24);
    let reads = app.terminal.tabs[0].folder_reads;
    assert!(reads > 0, "the first screen reads the folder");
    for _ in 0..5 {
        draw(&mut app, 80, 24);
    }
    assert_eq!(app.terminal.tabs[0].folder_reads, reads);
    typ(&mut app, "echo more-$((1+1))\n");
    wait_text(&app, "more-2");
    draw(&mut app, 80, 24);
    assert!(app.terminal.tabs[0].folder_reads > reads);
}

/// A server PTY in the panel is titled by the folder it was started in; its pid and folder are
/// the server's and are never looked up on this disk.
#[test]
fn a_server_panel_tab_is_titled_by_its_start_folder() {
    let mut app = dirs_app(&["/srv/app"]);
    app.terminal.tabs[0].set_place(crate::places::PlaceId(7));
    assert!(app.terminal.tabs[0].is_remote());
    app.terminal.tabs[0].refresh();
    assert_eq!(app.terminal.label(0), "app");
}

/// Control and direction-changing characters in a folder or a typed name are made visible.
#[test]
fn folder_and_typed_names_are_made_visible() {
    let mut app = dirs_app(&["/tmp/a\u{1b}[31mb"]);
    assert!(
        !app.terminal.label(0).contains('\u{1b}'),
        "{:?}",
        app.terminal.label(0)
    );
    let id = app.terminal.tabs[0].id();
    term::start_rename(&mut app, id);
    app.handle_paste("x\u{202e}y");
    key(&mut app, KeyCode::Enter);
    let label = app.terminal.label(0);
    assert!(!label.contains('\u{202e}'), "{label:?}");
    assert!(app.terminal.tabs[0].renamed());
}

/// AC-TM4: the active terminal tab's `>_` is in the accent (the focus colour) on the stronger
/// active background; the others' `>_` is muted on the bar's background. The same in the
/// editor strip, where terminal tabs sit beside file tabs.
#[test]
fn the_active_terminal_tab_is_marked_in_the_accent() {
    let mut app = dirs_app(&["/home/user/DEV/shop", "/srv/api"]);
    let theme = crate::theme::Theme::default();
    let t = draw(&mut app, 80, 24);
    let buf = t.backend().buffer();
    let y = app.layout.terminal.y;
    let bar = tab_bar(&app, 80);
    let (a, b) = (&bar.tabs[0], &bar.tabs[1]);
    let cell = |x: u16| &buf[(app.layout.terminal.x + x, y)];
    assert_eq!(cell(a.x + 1).symbol(), ">");
    assert_eq!(Some(cell(a.x + 1).fg), theme.focus.fg);
    assert_eq!(Some(cell(a.x + 2).fg), theme.focus.fg);
    assert_eq!(Some(cell(b.x + 1).fg), theme.dim.fg);
    assert_eq!(Some(cell(a.x + 4).bg), theme.tab_active.bg);
    assert_eq!(Some(cell(b.x + 4).bg), theme.tab_inactive.bg);
    assert_ne!(theme.tab_active.bg, theme.tab_inactive.bg);
    assert_ne!(theme.focus.fg, theme.dim.fg);
    // The editor strip: the shown terminal's mark in the accent, a file tab has none.
    let (_d, _, mut app, _) = crate::app_tests::app_with_file("one\n");
    crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, app.layout.tabs.y);
    let marks: Vec<usize> = row.match_indices(">_").map(|(i, _)| i).collect();
    assert_eq!(marks.len(), 2, "{row}");
    let buf = t.backend().buffer();
    let fg = |i: usize| buf[(app.layout.tabs.x + i as u16, app.layout.tabs.y)].fg;
    // The second SSH tab is the one shown.
    assert_eq!(Some(fg(marks[1])), theme.focus.fg, "{row}");
    assert_eq!(Some(fg(marks[0])), theme.dim.fg, "{row}");
}

/// AC-TM6: right-click on a terminal tab opens a menu with Rename and Close (en and vi).
#[test]
fn right_click_on_a_terminal_tab_offers_rename_and_close() {
    for (lang, want) in [
        (crate::i18n::Lang::En, ["Rename", "Close"]),
        (crate::i18n::Lang::Vi, ["Đổi tên", "Đóng"]),
    ] {
        let mut app = dirs_app(&["/home/user/DEV/shop", "/srv/api"]);
        app.settings.language = lang;
        draw(&mut app, 80, 24);
        let y = app.layout.terminal.y;
        let x = label_col(&app, 1);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Right), x, y);
        assert_eq!(menu_labels(&app), want);
        let t = draw(&mut app, 80, 24);
        assert!(crate::terminal_tests::frame_text(&t).contains(want[0]));
        // The active tab and the keys stay where they were.
        assert_eq!(app.terminal.active, 0);
    }
}

/// AC-TM6: Rename edits the label in place; Enter saves, Esc cancels, the name sticks.
#[test]
fn rename_edits_the_label_in_place_enter_saves_esc_cancels() {
    let mut app = dirs_app(&["/home/user/DEV/shop", "/srv/api"]);
    menu_pick(&mut app, 1, 0);
    assert!(app.explorer.menu.is_none());
    let id = app.terminal.tabs[1].id();
    assert_eq!(app.terminal.rename_field(id).map(|f| f.text()), Some("api"));
    // Drawn in place, the cursor in the field.
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let bar = tab_bar(&app, 80);
    let field = bar.tabs[1].field.expect("the field is drawn");
    let y = app.layout.terminal.y;
    let fx = app.layout.terminal.x + bar.tabs[1].x + field.0;
    assert!(
        row_text(&t, y).contains(" >_ api              x "),
        "{}",
        row_text(&t, y)
    );
    t.backend_mut().assert_cursor_position((fx + 3, y));
    for _ in 0..3 {
        key(&mut app, KeyCode::Backspace);
    }
    typ(&mut app, "db");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.rename_field(id), None);
    assert_eq!(app.terminal.label(1), "db");
    // Esc leaves the name as it was.
    menu_pick(&mut app, 1, 0);
    typ(&mut app, "zzz");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.terminal.label(1), "db");
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, y).contains(" >_ db x "), "{}", row_text(&t, y));
    // Enter on the label as shown changes nothing: a numbered tab keeps following its folder.
    let mut app = dirs_app(&["/home/user/DEV/shop", "/home/user/DEV/shop"]);
    menu_pick(&mut app, 1, 0);
    key(&mut app, KeyCode::Enter);
    assert!(!app.terminal.tabs[1].renamed());
    assert_eq!(app.terminal.label(1), "shop 2");
}

/// A press elsewhere while the field is open saves the typed name.
#[test]
fn a_press_elsewhere_saves_the_rename() {
    let mut app = dirs_app(&["/home/user/DEV/shop", "/srv/api"]);
    menu_pick(&mut app, 0, 0);
    typ(&mut app, "-x");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 5, 2);
    assert_eq!(app.terminal.label(0), "shop-x");
}

/// An empty name gives the tab its folder title back.
#[test]
fn an_empty_rename_goes_back_to_the_folder_title() {
    let mut app = dirs_app(&["/home/user/DEV/shop"]);
    app.terminal.tabs[0].rename(Some("db"));
    menu_pick(&mut app, 0, 0);
    for _ in 0..2 {
        key(&mut app, KeyCode::Backspace);
    }
    key(&mut app, KeyCode::Enter);
    assert!(!app.terminal.tabs[0].renamed());
    assert_eq!(app.terminal.label(0), "shop");
}

/// A tab closed while its field is open takes the field with it; the next key is not eaten.
#[test]
fn rename_of_a_closed_tab_ends_quietly() {
    let mut app = dirs_app(&["/home/user/DEV/shop", "/srv/api"]);
    let id = app.terminal.tabs[1].id();
    term::start_rename(&mut app, id);
    term::close_tab(&mut app, 1);
    assert!(!term::rename_key(
        &mut app,
        &KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)
    ));
    assert_eq!(app.terminal.rename_field(id), None);
    assert_eq!(labels(&app), ["shop"]);
}

/// AC-TM6: Close in the menu closes the tab as its 'x' does.
#[test]
fn close_in_the_tab_menu_closes_the_tab() {
    let mut app = dirs_app(&["/home/user/DEV/shop"]);
    app.terminal
        .tabs
        .push(fake_tab("sh", TermStatus::Exited(0)));
    app.terminal.tabs[1].cwd = Some("/srv/api".into());
    menu_pick(&mut app, 1, 1);
    assert_eq!(labels(&app), ["shop"]);
}

/// AC-TM6 in the editor strip: an SSH terminal tab's menu renames it in place.
#[test]
fn an_editor_strip_terminal_tab_is_renamed_from_its_menu() {
    let (_d, _, mut app, _) = crate::app_tests::app_with_file("one\n");
    let id = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, app.layout.tabs.y);
    let x = row.find(">_ web-prod").expect("the strip tab") as u16 + app.layout.tabs.x;
    let y = app.layout.tabs.y;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Right), x + 4, y);
    assert_eq!(menu_labels(&app), ["Rename", "Close"]);
    draw(&mut app, 80, 24);
    let area = app.explorer.menu.as_ref().unwrap().area;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y + 1,
    );
    assert!(app.terminal.rename_field(id).is_some());
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, app.layout.tabs.y);
    // The field is 16 cells wide, then the ` x `.
    assert!(row.contains(&format!(">_ {:<16} x", "web-prod")), "{row}");
    for _ in 0.."web-prod".len() {
        key(&mut app, KeyCode::Backspace);
    }
    typ(&mut app, "db\n");
    let k = app.terminal.editor_index(id).unwrap();
    assert_eq!(app.terminal.editor[k].title(), "db");
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, app.layout.tabs.y).contains(">_ db x"));
}

/// A panel tab whose shell changed folder while an editor-strip terminal is full screen (the
/// bar is drawn, the panel is not) shows the new folder on the bar, read only on new output.
#[test]
fn a_panel_tab_label_follows_its_folder_under_a_strip_full_screen() {
    let (_d, mut app, _) = crate::terminal_tests::term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    crate::terminal_tests::ctrl_backtick(&mut app);
    crate::terminal_tests::wait_text(&app, "$");
    draw(&mut app, 80, 24);
    crate::terminal_tests::typ(&mut app, "mkdir eps; sleep 0.3; cd eps; echo in-$((2+3))\n");
    crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    draw(&mut app, 80, 24);
    assert!(term::full_screen(&app));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.terminal.label(0) != "eps" {
        term::refresh(&mut app);
        assert!(
            std::time::Instant::now() < deadline,
            "label {}",
            app.terminal.label(0)
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let reads = app.terminal.tabs[0].folder_reads;
    for _ in 0..20 {
        term::refresh(&mut app);
        draw(&mut app, 80, 24);
    }
    assert_eq!(
        app.terminal.tabs[0].folder_reads, reads,
        "no read without new output"
    );
}
