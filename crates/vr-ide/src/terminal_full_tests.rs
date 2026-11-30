//! Terminal full screen on f11 (phase 4 Track F, AC-F1..F4): any terminal tab takes the whole
//! window with one status row, f11 again gives the previous layout back; tab switches, closing
//! the last tab, window resizes and the no-terminal case. The FR-25 path (`ssh_view`) draws it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Context, KeyChord};
use vr_term::TermStatus;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::terminal as term;
use crate::terminal_tests::{
    ctrl_backtick, draw, fake_tab, frame_text, row_text, term_app, typ, wait_text,
};

fn f11(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
}

/// Two fake tabs (nothing spawned) under a fixed root; `shown`: the panel is shown with the
/// keys, else hidden with the editor focused.
fn two_tabs(shown: bool) -> App {
    let (mut app, _) = test_app(std::path::Path::new("/home/user/DEV/shop"));
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal
        .tabs
        .push(fake_tab("htop", TermStatus::Running));
    app.keyboard_enhanced = true;
    if shown {
        app.terminal.visible = true;
        app.focus = Focus::Terminal;
    }
    app
}

#[test]
fn f11_is_the_one_key_of_terminal_full_screen_in_global_and_terminal() {
    let (app, _) = test_app(std::path::Path::new("/p"));
    let k: KeyChord = "f11".parse().unwrap();
    assert_eq!(
        app.keymap.command_for_in(Context::Global, &k),
        Some("terminal.full_screen")
    );
    assert_eq!(
        app.keymap.command_for_in(Context::Terminal, &k),
        Some("terminal.full_screen")
    );
    assert_eq!(app.keymap.keys_for("terminal.full_screen"), [k]);
    assert_eq!(
        app.display_key("terminal.full_screen").as_deref(),
        Some("f11")
    );
}

/// AC-F1: a plain tab goes full screen: the grid takes every row but the last, the status row
/// names the tab and the way out; f11 again gives the panel its old place and size.
#[test]
fn ac_f1_f11_toggles_full_screen_of_a_plain_tab_and_restores_the_layout() {
    let mut app = two_tabs(true);
    let t = draw(&mut app, 80, 24);
    let panel = app.layout.terminal;
    assert!(panel.height < 23, "{panel:?}");
    f11(&mut app);
    assert!(term::full_screen(&app));
    let t2 = draw(&mut app, 80, 24);
    assert_eq!(
        app.layout.terminal,
        ratatui::layout::Rect::new(0, 0, 80, 23)
    );
    let status = row_text(&t2, 23);
    assert!(status.starts_with(" TERM  sh "), "{status}");
    assert!(status.trim_end().ends_with("f11 exit"), "{status}");
    // No tab bar, no editor: the grid starts on the first row.
    assert!(
        frame_text(&t2).starts_with("$ ls --color"),
        "{}",
        frame_text(&t2)
    );
    f11(&mut app);
    assert!(!term::full_screen(&app) && !app.terminal.full);
    assert!(app.terminal.visible && app.focus == Focus::Terminal);
    let t3 = draw(&mut app, 80, 24);
    assert_eq!(app.layout.terminal, panel);
    assert_eq!(frame_text(&t3), frame_text(&t));
}

/// AC-F1: from the editor with the panel hidden, f11 shows the active tab full screen with the
/// keys; f11 again hides the panel and gives the editor the keys back.
#[test]
fn ac_f1_f11_from_the_editor_restores_the_hidden_panel() {
    let mut app = two_tabs(false);
    assert_eq!(app.focus, Focus::Editor);
    f11(&mut app);
    assert!(term::full_screen(&app));
    assert!(term::has_keys(&app));
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, 23).starts_with(" TERM  sh "));
    f11(&mut app);
    assert!(!term::full_screen(&app));
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
}

/// AC-F3: switching tabs while full shows the new active tab full.
#[test]
fn ac_f3_switching_tabs_keeps_full_screen() {
    let mut app = two_tabs(true);
    f11(&mut app);
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(app.terminal.active, 1);
    assert!(term::full_screen(&app));
    let t = draw(&mut app, 80, 24);
    assert!(
        row_text(&t, 23).starts_with(" TERM  htop "),
        "{}",
        row_text(&t, 23)
    );
    app.run_command("terminal.prev", CmdArgs::None);
    assert!(term::full_screen(&app) && app.terminal.active == 0);
}

/// AC-F3: closing a tab while full keeps the next one full; closing the last one leaves full
/// screen (the panel hides, the editor gets the keys).
#[test]
fn ac_f3_closing_the_last_tab_leaves_full_screen() {
    let mut app = two_tabs(true);
    f11(&mut app);
    term::close_tab(&mut app, 0);
    assert!(term::full_screen(&app));
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, 23).starts_with(" TERM  htop "));
    term::close_tab(&mut app, 0);
    assert!(!term::full_screen(&app) && !app.terminal.full);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
    let t = draw(&mut app, 80, 24);
    assert!(app.layout.editor.height > 0);
    assert!(!row_text(&t, 23).contains("f11 exit"));
}

/// AC-F4: no terminal tab: nothing starts, one notice (repeated presses do not stack copies).
#[test]
fn ac_f4_f11_without_a_terminal_is_a_no_op_with_one_notice() {
    let (mut app, _) = test_app(std::path::Path::new("/p"));
    app.keyboard_enhanced = true;
    f11(&mut app);
    f11(&mut app);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible && !app.terminal.full);
    assert_eq!(app.focus, Focus::Editor);
    let text = crate::i18n::t(crate::i18n::Lang::En, "terminal.no_full_screen");
    let n = app.notices.iter().filter(|n| n.text == text).count();
    assert_eq!(
        n,
        1,
        "{:?}",
        app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
    );
}

/// AC-F3: a window resize while full resizes the PTY (every row but the status row); back in
/// the panel the PTY takes the panel's grid again.
#[test]
fn ac_f3_resize_while_full_resizes_the_pty() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    f11(&mut app);
    for (w, h) in [(100, 30), (120, 40)] {
        draw(&mut app, w, h);
        let tab = &app.terminal.tabs[0];
        assert_eq!(tab.size(), (w, h - 1), "{w}x{h}");
        typ(&mut app, "clear; stty size\n");
        wait_text(&app, &format!("{} {w}", h - 1));
    }
    f11(&mut app);
    draw(&mut app, 120, 40);
    let grid = app.layout.terminal;
    assert_eq!(app.terminal.tabs[0].size(), (grid.width, grid.height - 1));
}

/// The palette reaches the command too (a `--tui` host terminal that takes F11 itself).
#[test]
fn the_palette_runs_terminal_full_screen() {
    let mut app = two_tabs(true);
    app.run_command("terminal.full_screen", CmdArgs::None);
    assert!(term::full_screen(&app));
    app.run_command("terminal.full_screen", CmdArgs::None);
    assert!(!term::full_screen(&app));
    app.run_command("app.palette", CmdArgs::None);
    let items = &app.palette.as_ref().unwrap().items;
    let item = items
        .iter()
        .find(|i| i.name == "terminal.full_screen")
        .expect("listed in the palette");
    assert_eq!(item.keys, "f11");
}

#[test]
fn render_full_screen_plain_tab() {
    for (w, h) in [(120, 40), (80, 24)] {
        let mut app = two_tabs(true);
        f11(&mut app);
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("terminal_full_screen_{w}x{h}"), t.backend());
    }
}

/// A `--tui` host that eats F11: full screen is left through the palette (F1, the title,
/// Enter) and the earlier layout comes back.
#[test]
fn the_palette_leaves_terminal_full_screen() {
    let mut app = two_tabs(true);
    draw(&mut app, 80, 24);
    let panel = app.layout.terminal;
    f11(&mut app);
    assert!(term::full_screen(&app));
    draw(&mut app, 80, 24);
    app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
    for c in "terminal: toggle full".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let p = app.palette.as_ref().expect("palette open in full screen");
    assert_eq!(
        p.items.get(p.selected).map(|i| i.name),
        Some("terminal.full_screen")
    );
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!term::full_screen(&app));
    draw(&mut app, 80, 24);
    assert_eq!(app.layout.terminal, panel);
}
