//! SP1: split dividers. Where each can be grabbed, the hover and drag accent, the pointer shape
//! and its changes, the pointer leaving the window, and the rendered accent at the review sizes.

use crossterm::event::{Event, KeyModifiers, MouseButton as MB, MouseEvent, MouseEventKind as MK};
use ratatui::layout::Rect;
use vr_config::TerminalPosition;

use crate::app::{App, Focus};
use crate::divider::{self, Divider, OFF_WINDOW};
use crate::frontend::{self, Pointer, osc22_supported};
use crate::terminal_tests::{draw, fake_tab, frame_text, snapshot_app, term_app};
use crate::ui::layout::AppLayout;
use vr_term::TermStatus;

fn mouse(app: &mut App, kind: MK, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

fn mv(app: &mut App, column: u16, row: u16) {
    mouse(app, MK::Moved, column, row);
}

/// The pointer has rested on what it hovers for the sash's delay.
fn rest(app: &mut App) {
    app.tick_divider_hover(std::time::Instant::now() + divider::HOVER_DELAY);
}

/// A panel with one fake terminal on the right, drawn at `w` x `h` so the layout is known.
fn right_app(w: u16, h: u16) -> (tempfile::TempDir, App) {
    let (d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.terminal.position = TerminalPosition::Right;
    draw(&mut app, w, h);
    (d, app)
}

/// The same panel at the bottom.
fn bottom_app(w: u16, h: u16) -> (tempfile::TempDir, App) {
    let (d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app, w, h);
    (d, app)
}

// ---- hit test -------------------------------------------------------------------------------

#[test]
fn a_right_panels_line_grabs_only_on_the_line() {
    let layout = AppLayout {
        terminal: Rect::new(72, 1, 48, 38),
        terminal_sep: Rect::new(71, 1, 1, 38),
        editor: Rect::new(0, 1, 71, 38),
        ..AppLayout::default()
    };
    let at = |c, r| divider::hit(&layout, c, r, |_| true);
    assert_eq!(at(71, 1), Some(Divider::Vertical));
    assert_eq!(at(71, 38), Some(Divider::Vertical));
    // One cell either side is the editor's and the terminal's text: not a grab.
    assert_eq!(at(70, 10), None);
    assert_eq!(at(72, 10), None);
    // Beyond the line's rows.
    assert_eq!(at(71, 39), None);
    assert_eq!(at(71, 0), None);
}

#[test]
fn a_bottom_panels_line_grabs_with_the_empty_tab_bar_but_not_the_text_around_it() {
    let layout = AppLayout {
        editor: Rect::new(0, 1, 120, 20),
        terminal_top: Rect::new(0, 21, 120, 1),
        terminal: Rect::new(0, 22, 120, 17),
        ..AppLayout::default()
    };
    let empty = |off: u16| off >= 20;
    let at = |c, r| divider::hit(&layout, c, r, empty);
    assert_eq!(at(5, 21), Some(Divider::Horizontal), "on the line");
    assert_eq!(
        at(60, 22),
        Some(Divider::Horizontal),
        "empty tab bar, one cell under"
    );
    assert_eq!(at(5, 22), None, "a tab is not a grab");
    assert_eq!(at(5, 20), None, "editor text above the line");
    assert_eq!(at(60, 23), None, "terminal text under the bar");
}

// ---- hover and drag -----------------------------------------------------------------------

#[test]
fn hover_is_set_on_the_line_and_cleared_when_the_pointer_leaves_it() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    assert!(sep.width == 1);
    assert_eq!(app.divider_active(), None);
    assert_eq!(app.pointer(), Pointer::Text);
    mv(&mut app, sep.x, 10);
    assert_eq!(
        app.pointer(),
        Pointer::EwResize,
        "the pointer shape needs no delay"
    );
    assert_eq!(app.divider_active(), None, "the accent waits for the delay");
    rest(&mut app);
    assert_eq!(app.divider_active(), Some(Divider::Vertical));
    assert_eq!(app.pointer(), Pointer::EwResize);
    mv(&mut app, sep.x - 1, 10);
    assert_eq!(app.divider_active(), None);
    assert_eq!(app.pointer(), Pointer::Text);
}

#[test]
fn the_bottom_divider_shows_the_up_down_pointer() {
    let (_d, mut app) = bottom_app(120, 40);
    let top = app.layout.terminal_top;
    mv(&mut app, 3, top.y);
    rest(&mut app);
    assert_eq!(app.divider_active(), Some(Divider::Horizontal));
    assert_eq!(app.pointer(), Pointer::NsResize);
}

#[test]
fn a_drag_keeps_the_accent_and_the_pointer_wherever_it_goes_and_the_release_ends_it() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mv(&mut app, sep.x, 10);
    mouse(&mut app, MK::Down(MB::Left), sep.x, 10);
    assert_eq!(app.divider_active(), Some(Divider::Vertical));
    mouse(&mut app, MK::Drag(MB::Left), sep.x - 20, 12);
    assert_eq!(
        app.divider_active(),
        Some(Divider::Vertical),
        "dragged far off the line"
    );
    assert_eq!(app.pointer(), Pointer::EwResize);
    // The release lands away from the new line: no accent is left behind.
    mouse(&mut app, MK::Up(MB::Left), 5, 12);
    assert!(!app.terminal.resizing);
    assert_eq!(app.divider_active(), None);
    assert_eq!(app.pointer(), Pointer::Text);
}

#[test]
fn a_release_on_the_divider_leaves_it_hovered() {
    let (_d, mut app) = bottom_app(120, 40);
    let top = app.layout.terminal_top;
    mouse(&mut app, MK::Down(MB::Left), 3, top.y);
    mouse(&mut app, MK::Up(MB::Left), 3, top.y);
    rest(&mut app);
    assert_eq!(app.divider_active(), Some(Divider::Horizontal));
}

#[test]
fn leaving_the_window_or_losing_focus_clears_the_hover() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mv(&mut app, sep.x, 10);
    rest(&mut app);
    assert!(app.divider_active().is_some());
    mv(&mut app, OFF_WINDOW, OFF_WINDOW);
    assert_eq!(app.divider_active(), None);
    assert!(app.dirty, "the line is drawn thin again");

    mv(&mut app, sep.x, 10);
    rest(&mut app);
    assert!(app.divider_active().is_some());
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    let mut f = frontend::tests::FakeFrontend::default();
    crate::event_loop::step(
        &mut t,
        &mut f,
        &mut Default::default(),
        &mut app,
        [Event::FocusLost],
        std::time::Instant::now(),
    )
    .unwrap();
    assert_eq!(app.divider_active(), None);
}

/// A press in the editor that drags over the divider keeps selecting there: the divider is not
/// taken, nothing is hovered.
#[test]
fn a_text_drag_over_the_divider_does_not_grab_it() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mouse(&mut app, MK::Down(MB::Left), 5, 5);
    mouse(&mut app, MK::Drag(MB::Left), sep.x, 5);
    assert!(!app.terminal.resizing);
    assert_eq!(app.divider_active(), None);
    assert_eq!(app.pointer(), Pointer::Text);
}

#[test]
fn a_hidden_panel_has_no_divider_and_the_palette_hides_the_hover() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mv(&mut app, sep.x, 10);
    rest(&mut app);
    assert!(app.divider_active().is_some());
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    assert!(app.palette.is_some());
    assert_eq!(app.divider_active(), None, "the palette has the pointer");
    app.palette = None;
    app.terminal.visible = false;
    assert_eq!(app.divider_at(sep.x, 10), None);
}

/// A motion within the line does not redraw (the hover target did not change); entering or
/// leaving does.
#[test]
fn motion_along_the_line_does_not_redraw() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mv(&mut app, sep.x, 10);
    app.dirty = false;
    // `route_mouse` marks every event dirty; the hover itself changes only on a new target.
    app.divider_hover = Some(Divider::Vertical);
    app.update_divider_hover(&MouseEvent {
        kind: MK::Moved,
        column: sep.x,
        row: 11,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.dirty);
}

// ---- pointer shape requests ---------------------------------------------------------------

#[test]
fn step_asks_for_a_pointer_shape_only_when_it_changes() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    let mut f = frontend::tests::FakeFrontend::default();
    let mut s = crate::event_loop::StepState::default();
    let ev = |kind, column, row| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let mut go = |events: Vec<Event>| {
        crate::event_loop::step(
            &mut t,
            &mut f,
            &mut s,
            &mut app,
            events,
            std::time::Instant::now(),
        )
        .unwrap();
    };
    go(vec![]);
    go(vec![ev(MK::Moved, sep.x, 10)]);
    go(vec![ev(MK::Moved, sep.x, 11)]);
    go(vec![ev(MK::Moved, sep.x, 12)]);
    go(vec![ev(MK::Moved, 3, 12)]);
    go(vec![ev(MK::Moved, 4, 12)]);
    assert_eq!(
        f.pointers,
        [Pointer::Text, Pointer::EwResize, Pointer::Text]
    );
}

// ---- terminal pointer shapes (OSC 22) -----------------------------------------------------

#[test]
fn osc22_is_sent_only_to_terminals_that_take_it() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    };
    assert!(osc22_supported(env(&[("KITTY_WINDOW_ID", "3")])));
    assert!(osc22_supported(env(&[("TERM", "foot")])));
    assert!(osc22_supported(env(&[("TERM_PROGRAM", "ghostty")])));
    assert!(osc22_supported(env(&[("XTERM_VERSION", "XTerm(390)")])));
    assert!(!osc22_supported(env(&[("TERM", "xterm-256color")])));
    assert!(!osc22_supported(env(&[
        ("TERM", "screen"),
        ("TERM_PROGRAM", "tmux")
    ])));
    assert!(!osc22_supported(env(&[("KITTY_WINDOW_ID", "")])));
    assert!(!osc22_supported(env(&[])));
}

#[test]
fn the_terminal_frontend_writes_osc22_only_when_enabled() {
    use crate::frontend::{Crossterm, Frontend};
    let mut on = Crossterm::new(Vec::new(), false).with_pointer_shapes(true);
    on.set_pointer(Pointer::EwResize).unwrap();
    on.set_pointer(Pointer::NsResize).unwrap();
    on.set_pointer(Pointer::Text).unwrap();
    assert_eq!(
        String::from_utf8(on.into_inner()).unwrap(),
        "\x1b]22;ew-resize\x1b\\\x1b]22;ns-resize\x1b\\\x1b]22;\x1b\\"
    );
    let mut off = Crossterm::new(Vec::new(), false);
    off.set_pointer(Pointer::EwResize).unwrap();
    assert!(off.into_inner().is_empty());
}

// ---- rendering ----------------------------------------------------------------------------

#[test]
fn a_hovered_divider_draws_heavy_in_the_accent_and_a_resting_one_thin() {
    for (w, h) in [(80u16, 24u16), (120, 40)] {
        let (_d, mut app) = right_app(w, h);
        let sep = app.layout.terminal_sep;
        let theme = crate::theme::Theme::default();
        let at_rest = draw(&mut app, w, h);
        let cell = |t: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            t.backend().buffer()[(sep.x, 5)].clone()
        };
        assert_eq!(cell(&at_rest).symbol(), " ", "{w}x{h}");
        mv(&mut app, sep.x, 5);
        rest(&mut app);
        let hot = draw(&mut app, w, h);
        assert_eq!(cell(&hot).symbol(), "┃", "{w}x{h}");
        assert_eq!(cell(&hot).fg, theme.sash.fg.unwrap());
        assert!(!frame_text(&at_rest).contains('┃'));
    }
}

#[test]
fn render_hovered_divider_snapshots() {
    for (w, h) in [(80u16, 24u16), (120, 40)] {
        let (_d, mut app) = snapshot_app();
        app.focus = Focus::Editor;
        draw(&mut app, w, h);
        let top = app.layout.terminal_top;
        mv(&mut app, 3, top.y);
        rest(&mut app);
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("divider_hover_bottom_{w}x{h}"), t.backend());

        let (d, mut app, _) = term_app();
        app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
        app.terminal.visible = true;
        app.terminal.position = TerminalPosition::Right;
        draw(&mut app, w, h);
        let sep = app.layout.terminal_sep;
        mv(&mut app, sep.x, 5);
        rest(&mut app);
        let t = draw(&mut app, w, h);
        // The folder name is random; the snapshot keeps its width with a fixed name.
        let name = d.path().file_name().unwrap().to_string_lossy().into_owned();
        let text = t.backend().to_string().replace(&name, ".tmpXXXXXX");
        insta::assert_snapshot!(format!("divider_hover_right_{w}x{h}"), text);
    }
}

// ---- tab bar beside a right panel -----------------------------------------------------------

/// Many documents open, a panel on the right: the tab bar is drawn only as wide as the editor.
fn overflowing_tabs_app() -> (tempfile::TempDir, App) {
    overflowing_tabs_with(false)
}

fn overflowing_tabs_with(explorer: bool) -> (tempfile::TempDir, App) {
    let (d, mut app, _) = term_app();
    for i in 0..14 {
        let path = d.path().join(format!("d{i}.txt"));
        std::fs::write(&path, "x\n").unwrap();
        app.open_path(&path).unwrap();
    }
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.terminal.position = TerminalPosition::Right;
    app.explorer.visible = explorer;
    draw(&mut app, 120, 30);
    (d, app)
}

#[test]
fn a_tab_click_hits_the_tab_drawn_under_the_pointer_beside_a_right_panel() {
    let (_d, mut app) = overflowing_tabs_app();
    let strip = app.layout.tabs_strip();
    assert!(strip.width < app.layout.tabs.width, "the bar is narrowed");
    assert!(
        crate::ui::tabs::positions(&app, strip.width).len() < 14,
        "the bar scrolls"
    );
    // Clicking a tab moves the bar, so the drawn tabs are read again before every click.
    for round in 0..6 {
        let t = draw(&mut app, 120, 30);
        let others: Vec<_> = crate::ui::tabs::positions(&app, strip.width)
            .into_iter()
            .filter(|p| p.0 != app.active)
            .collect();
        let (i, start, _) = others[round % others.len()];
        let x = strip.x + start + 1;
        let first = t.backend().buffer()[(x, strip.y)].symbol().to_string();
        assert!(!first.trim().is_empty(), "a label is drawn at tab {i}");
        mouse(&mut app, MK::Down(MB::Left), x, strip.y);
        mouse(&mut app, MK::Up(MB::Left), x, strip.y);
        assert_eq!(app.active, i, "clicked the drawn tab {i}");
    }
}

#[test]
fn a_click_on_a_drawn_close_mark_closes_that_tab_beside_a_right_panel() {
    let (_d, mut app) = overflowing_tabs_app();
    let strip = app.layout.tabs_strip();
    let (i, ..) = *crate::ui::tabs::positions(&app, strip.width)
        .iter()
        .find(|(i, ..)| {
            crate::ui::tabs::close_offset(&app, *i, strip.width).is_some() && *i != app.active
        })
        .unwrap();
    let x = crate::ui::tabs::close_offset(&app, i, strip.width).unwrap();
    let name = app.docs[i].path.clone();
    mouse(&mut app, MK::Down(MB::Left), strip.x + x, strip.y);
    assert!(app.docs.iter().all(|d| d.path != name), "tab {i} closed");
    assert_eq!(app.docs.len(), 13);
}

#[test]
fn the_accent_lights_after_exactly_the_sash_delay() {
    let (_d, mut app) = right_app(120, 40);
    let sep = app.layout.terminal_sep;
    mv(&mut app, sep.x, 10);
    let since = app.divider_since.expect("hover started");
    let ms = std::time::Duration::from_millis;
    app.tick_divider_hover(since + ms(299));
    assert_eq!(app.divider_active(), None, "299 ms: still waiting");
    app.tick_divider_hover(since + ms(300));
    assert_eq!(app.divider_active(), Some(Divider::Vertical), "300 ms: lit");
}

#[test]
fn a_click_on_any_drawn_close_mark_closes_that_tab_with_the_explorer_open() {
    for panel_right in [true, false] {
        let (_d, mut app) = overflowing_tabs_with(true);
        app.terminal.visible = panel_right;
        app.focus = crate::app::Focus::Explorer;
        let mut closed = 0;
        for _ in 0..30 {
            let t = draw(&mut app, 120, 30);
            let strip = app.layout.tabs_strip();
            if strip.is_empty() {
                break;
            }
            assert!(strip.x > 0, "the explorer shifts the tab strip");
            let buf = t.backend().buffer();
            let sym = |c: u16| buf[(c, strip.y)].symbol().to_string();
            // A mark is the close glyph between two blanks (not a letter of a file name).
            let mark = (strip.x + 1..strip.x + strip.width - 1).find(|&c| {
                sym(c) == crate::ui::tabs::CLOSE && sym(c - 1) == " " && sym(c + 1) == " "
            });
            let Some(col) = mark else { break };
            let before = app.docs.len();
            mouse(&mut app, MK::Down(MB::Left), col, strip.y);
            mouse(&mut app, MK::Up(MB::Left), col, strip.y);
            assert_eq!(
                app.docs.len(),
                before - 1,
                "mark at column {col} closes its tab"
            );
            closed += 1;
        }
        assert!(closed >= 5, "closed {closed} tabs by their drawn mark");
    }
}
