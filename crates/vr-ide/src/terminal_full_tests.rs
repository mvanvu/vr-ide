//! Terminal full screen on f11 (phase 4 Track F, AC-F1..F4): any terminal tab takes the whole
//! window with one status row, f11 again gives the previous layout back; tab switches, closing
//! the last tab, window resizes and the no-terminal case. `ui::ssh_view` draws it.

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

// ---- editor-strip terminals (D1, S6-a/b/d) --------------------------------------------------

/// S6-a: an SSH tab opens full screen with the keys, drawing its grid with no strip or panel;
/// f11 leaves full screen and the tab keeps the keys in the strip; f11 again takes the window.
#[test]
fn an_ssh_tab_opens_full_screen_and_f11_moves_it_to_the_strip_with_the_keys() {
    let mut app = two_tabs(false);
    let id = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert!(term::full_screen(&app));
    assert!(term::editor_has_keys(&app));
    let t = draw(&mut app, 80, 24);
    assert!(
        frame_text(&t).starts_with("$ ls --color"),
        "{}",
        frame_text(&t)
    );
    assert!(!app.terminal.visible, "the panel stays hidden");
    f11(&mut app);
    assert!(!term::full_screen(&app));
    assert_eq!(app.editor_term, Some(id));
    assert_eq!(app.focus, Focus::Editor);
    assert!(term::editor_has_keys(&app));
    let t = draw(&mut app, 80, 24);
    assert!(row_text(&t, app.layout.tabs.y).contains(">_ web-prod x"));
    f11(&mut app);
    assert!(term::full_screen(&app));
    assert_eq!(app.editor_term, Some(id));
}

/// Closing the full-screen SSH tab shows the next one full; closing the last ends full screen.
#[test]
fn closing_full_screen_ssh_tabs_moves_to_the_next_then_ends() {
    let mut app = two_tabs(false);
    let a = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    let b = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert!(term::close_by_id(&mut app, b));
    assert_eq!(app.editor_term, Some(a));
    assert!(term::full_screen(&app));
    assert!(term::close_by_id(&mut app, a));
    assert_eq!(app.editor_term, None);
    assert!(!app.terminal.full);
    assert_eq!(app.terminal.tabs.len(), 2, "the panel tabs stay");
}

/// Closing the panel's last tab while an SSH tab is full screen (a place walk, close_by_id)
/// leaves the SSH tab full screen with the keys; f11 then gives it the strip with the panel
/// hidden.
#[test]
fn closing_the_panels_last_tab_keeps_an_ssh_tab_full_screen() {
    let mut app = two_tabs(true);
    let id = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    let panel: Vec<_> = app.terminal.tabs.iter().map(term::TermTab::id).collect();
    for p in panel {
        assert!(term::close_by_id(&mut app, p));
    }
    assert!(app.terminal.tabs.is_empty());
    assert!(term::full_screen(&app), "the SSH tab's full screen stays");
    assert_eq!(app.editor_term, Some(id));
    assert!(term::editor_has_keys(&app));
    f11(&mut app);
    assert!(!term::full_screen(&app));
    assert!(!app.terminal.visible);
    assert_eq!(app.editor_term, Some(id));
    assert!(term::editor_has_keys(&app));
}

/// ctrl+` while an SSH tab has the keys in the strip shows the panel with the keys; hiding it
/// again leaves the editor showing the SSH tab, which has the keys back (S6-d). From full
/// screen ctrl+` ends it.
#[test]
fn ctrl_backtick_from_an_ssh_tab_shows_the_panel_and_gives_the_tab_back() {
    let mut app = two_tabs(false);
    let id = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    assert!(!app.terminal.full, "full screen of the SSH tab ends");
    assert!(app.terminal.visible && app.focus == Focus::Terminal);
    assert_eq!(app.editor_term, Some(id));
    assert!(!term::editor_has_keys(&app));
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.editor_term, Some(id));
    assert!(term::editor_has_keys(&app));
}

// ---- SSH tab snapshots (S6-a, S6-b, S6-c; AC-8, AC-10; SEC-S2-24, SEC-S2-27) -----------------

use crate::i18n::Lang;
use crate::places::PlaceId;
use crate::ssh_conn::model::{AuthKind, Busy, ConnId, ConnState, Fail, SavedConnection};
use vr_term::{Cell, Cursor, CursorShape, Grid};

const SSH_CONN: ConnId = ConnId([5; 16]);
const SSH_PLACE: PlaceId = PlaceId(7);
const SIZES: [(u16, u16); 2] = [(80, 24), (160, 48)];
const LANGS: [(Lang, &str); 2] = [(Lang::En, "en"), (Lang::Vi, "vi")];

/// A remote shell screen: `lines` from row 0, the cursor after the last one. Only documentation
/// names (`example` host, user `deploy`) appear (SEC-S2-27).
fn shell_grid(lines: &[&str]) -> Grid {
    let (cols, rows) = (160, 48);
    let mut g = Grid {
        cols,
        rows,
        cells: vec![
            Cell {
                ch: " ".into(),
                ..Cell::default()
            };
            cols * rows
        ],
        cursor: Cursor {
            row: lines.len().saturating_sub(1),
            col: lines.last().map_or(0, |l| l.chars().count()),
            shape: CursorShape::Block,
            visible: true,
        },
        title: None,
        ..Grid::default()
    };
    for (r, text) in lines.iter().enumerate() {
        for (c, ch) in text.chars().enumerate() {
            g.cells[r * cols + c].ch = ch.to_string();
        }
    }
    g
}

fn prompt_grid() -> Grid {
    shell_grid(&[
        "deploy@app-01:/srv/project-a$ ls",
        "app  docker-compose.yml  logs",
        "deploy@app-01:/srv/project-a$ ",
    ])
}

/// An app under a fixed folder name with one open document, the saved connection `name` in
/// `state`, language `lang`; no terminal yet.
fn ssh_snap_app(lang: Lang, name: &str, state: ConnState) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project-a");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    let (mut app, _) = test_app(&root);
    app.open_path(&root.join("main.rs")).unwrap();
    app.keyboard_enhanced = true;
    app.settings.language = lang;
    register_snap(&mut app, name, state);
    (dir, app)
}

fn register_snap(app: &mut App, name: &str, state: ConnState) {
    let entry = SavedConnection {
        id: SSH_CONN,
        name: name.into(),
        host: "host.example".into(),
        port: 22,
        user: Some("deploy".into()),
        auth: AuthKind::Default,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    };
    app.ssh.registry.set_entries(vec![entry]);
    app.ssh.registry.get_mut(&SSH_CONN).unwrap().state = state;
}

fn up() -> ConnState {
    ConnState::Connected { place: SSH_PLACE }
}

/// Opens an SSH tab named `name` (full screen with the keys) showing `grid`.
fn open_snap_tab(app: &mut App, name: &str, grid: Grid, status: TermStatus) -> usize {
    let tab = crate::commands::terminal::TermTab::fake(grid, "remote-title", status);
    let id = term::open_editor_tab(app, tab, SSH_CONN, SSH_PLACE, name);
    app.terminal.editor_index(id).unwrap()
}

/// Draws `app` at every size and snapshots it as `<name>_<lang>_<w>x<h>`.
fn snap_sizes(app: &mut App, name: &str, lang: &str) {
    for (w, h) in SIZES {
        let t = draw(app, w, h);
        insta::assert_snapshot!(format!("{name}_{lang}_{w}x{h}"), t.backend());
    }
}

/// S6-a: the grid takes every row but the last; the status row is the name, `user@host` from the
/// saved fields, and `f11 exit` (nothing the server sent).
#[test]
fn snapshot_ssh_full_screen() {
    for (lang, tag) in LANGS {
        let (_d, mut app) = ssh_snap_app(lang, "web-prod", up());
        open_snap_tab(&mut app, "web-prod", prompt_grid(), TermStatus::Running);
        let t = draw(&mut app, 80, 24);
        let row = row_text(&t, 23);
        assert!(
            row.starts_with(" SSH  web-prod  deploy@host.example "),
            "{row:?}"
        );
        assert!(
            row.trim_end().ends_with(if tag == "en" {
                "f11 exit"
            } else {
                "f11 thoát"
            }),
            "{row:?}"
        );
        snap_sizes(&mut app, "ssh_full", tag);
    }
}

/// S6-b: after f11 the tabs `>_ web-prod x` and `>_ web-prod (2) x` sit in the editor strip
/// beside the document, the active one's grid in the editor area.
#[test]
fn snapshot_ssh_editor_strip() {
    for (lang, tag) in LANGS {
        let (_d, mut app) = ssh_snap_app(lang, "web-prod", up());
        open_snap_tab(&mut app, "web-prod", prompt_grid(), TermStatus::Running);
        open_snap_tab(&mut app, "web-prod", prompt_grid(), TermStatus::Running);
        app.explorer.visible = true;
        f11(&mut app);
        let t = draw(&mut app, 80, 24);
        let strip = row_text(&t, app.layout.tabs.y);
        assert!(strip.contains(">_ web-prod x"), "{strip:?}");
        assert!(strip.contains(">_ web-prod (2) x"), "{strip:?}");
        snap_sizes(&mut app, "ssh_strip", tag);
    }
}

/// S6-c: a name over 16 cells is cut with `…` in the strip and keeps its ` (2)`; the full-screen
/// status row keeps the whole name and cuts `user@host` first.
#[test]
fn snapshot_ssh_long_name() {
    let long = "customer-portal-production";
    for (lang, tag) in LANGS {
        let (_d, mut app) = ssh_snap_app(lang, long, up());
        open_snap_tab(&mut app, long, prompt_grid(), TermStatus::Running);
        open_snap_tab(&mut app, long, prompt_grid(), TermStatus::Running);
        let t = draw(&mut app, 80, 24);
        let row = row_text(&t, 23);
        assert!(row.starts_with(&format!(" SSH  {long}  ")), "{row:?}");
        snap_sizes(&mut app, "ssh_long_name_full", tag);
        f11(&mut app);
        let t = draw(&mut app, 80, 24);
        let strip = row_text(&t, app.layout.tabs.y);
        assert!(strip.contains(">_ customer-portal… x"), "{strip:?}");
        assert!(strip.contains(">_ customer-portal… (2) x"), "{strip:?}");
        snap_sizes(&mut app, "ssh_long_name_strip", tag);
    }
}

/// S6-a: until the shell shows something the grid is one dim line and the tab says
/// ` [starting]`; once the shell's first line is there the marker is gone.
#[test]
fn snapshot_ssh_starting_and_first_line() {
    for (lang, tag) in LANGS {
        let (_d, mut app) = ssh_snap_app(lang, "web-prod", up());
        let k = open_snap_tab(&mut app, "web-prod", shell_grid(&[]), TermStatus::Running);
        app.terminal.editor[k].set_starting();
        let t = draw(&mut app, 80, 24);
        assert!(row_text(&t, 0).contains("web-prod"), "{}", frame_text(&t));
        snap_sizes(&mut app, "ssh_starting_full", tag);
        f11(&mut app);
        let t = draw(&mut app, 80, 24);
        let strip = row_text(&t, app.layout.tabs.y);
        let want = if tag == "en" {
            "[starting]"
        } else {
            "[đang khởi động]"
        };
        assert!(strip.contains(want), "{strip:?}");
        snap_sizes(&mut app, "ssh_starting_strip", tag);
        // A second tab whose shell has drawn its first line carries no marker beside the one
        // still starting.
        open_snap_tab(&mut app, "web-prod", prompt_grid(), TermStatus::Running);
        f11(&mut app);
        let t = draw(&mut app, 80, 24);
        let strip = row_text(&t, app.layout.tabs.y);
        assert!(strip.contains(want) && strip.contains("(2) x"), "{strip:?}");
        snap_sizes(&mut app, "ssh_first_line_strip", tag);
    }
}

/// AC-10: a dropped connection shows the lost banner on the grid, `[connection lost]` in the
/// strip and, in the status row, `reconnecting (n/3)` then `offline`.
#[test]
fn snapshot_ssh_lost_banner_and_reconnect_status() {
    for (lang, tag) in LANGS {
        let (_d, mut app) = ssh_snap_app(
            lang,
            "web-prod",
            ConnState::Busy(Busy::Reconnecting { n: 2 }),
        );
        open_snap_tab(
            &mut app,
            "web-prod",
            prompt_grid(),
            TermStatus::ConnectionLost,
        );
        let t = draw(&mut app, 80, 24);
        let row = row_text(&t, 23);
        let state = if tag == "en" {
            "reconnecting (2/3)"
        } else {
            "đang kết nối lại (2/3)"
        };
        assert!(row.contains(state), "{row:?}");
        assert!(
            row.trim_end().ends_with(if tag == "en" {
                "f11 exit"
            } else {
                "f11 thoát"
            }),
            "{row:?}"
        );
        let banner = row_text(&t, 22);
        assert!(banner.contains("Enter"), "{banner:?}");
        snap_sizes(&mut app, "ssh_lost_reconnecting_full", tag);
        register_snap(
            &mut app,
            "web-prod",
            ConnState::Failed {
                fail: Fail::Offline,
                details: None,
            },
        );
        let t = draw(&mut app, 80, 24);
        let row = row_text(&t, 23);
        assert!(
            row.contains(if tag == "en" {
                "offline"
            } else {
                "mất kết nối"
            }),
            "{row:?}"
        );
        snap_sizes(&mut app, "ssh_lost_offline_full", tag);
        f11(&mut app);
        let t = draw(&mut app, 80, 24);
        let strip = row_text(&t, app.layout.tabs.y);
        assert!(strip.contains(">_ web-prod"), "{strip:?}");
        snap_sizes(&mut app, "ssh_lost_strip", tag);
    }
}
