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
    // No editor: the panel's tab bar on the first row (AC-TM3), the grid right under it.
    assert!(
        row_text(&t2, 0).starts_with(" >_ sh x "),
        "{}",
        frame_text(&t2)
    );
    assert!(
        row_text(&t2, 1).starts_with("$ ls --color"),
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

/// AC-F3: a window resize while full resizes the PTY (every row but the tab bar and the status
/// row); back in the panel the PTY takes the panel's grid again.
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
        assert_eq!(tab.size(), (w, h - 2), "{w}x{h}");
        typ(&mut app, "clear; stty size\n");
        wait_text(&app, &format!("{} {w}", h - 2));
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
    // Row 0 is the tab bar of every terminal tab (AC-TM3); the grid is under it.
    assert!(
        row_text(&t, 1).starts_with("$ ls --color"),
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

use crate::commands::explorer_ssh::{SshConn, SshView};
use crate::i18n::Lang;
use crate::places::PlaceId;
use crate::ssh_conn::model::{AuthKind, Busy, ConnId, ConnState, Fail, SavedConnection, TermId};
use vr_term::{Cell, Cursor, CursorShape, Grid};

const SSH_CONN: ConnId = ConnId([5; 16]);
const SSH_PLACE: PlaceId = PlaceId(7);
const SIZES: [(u16, u16); 2] = [(80, 24), (160, 48)];
const LANGS: [(Lang, &str); 2] = [(Lang::En, "en"), (Lang::Vi, "vi")];

/// A remote shell screen of `cols`×`rows`: `lines` from row 0, the cursor after the last one.
/// Only documentation names (`example` host, user `deploy`) appear (SEC-S2-27).
fn shell_grid(cols: usize, rows: usize, lines: &[&str]) -> Grid {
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

/// One drawn size: the app plus the size of a grid that fills the editor area.
struct Snap {
    _dir: tempfile::TempDir,
    app: App,
    w: u16,
    h: u16,
    cols: usize,
    rows: usize,
}

impl Snap {
    /// An app under a fixed folder name with one open document and the explorer shown, the
    /// saved connection `name` in `state`, language `lang`; no terminal yet.
    fn new(lang: Lang, name: &str, state: ConnState, (w, h): (u16, u16)) -> Snap {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project-a");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
        let (mut app, _) = test_app(&root);
        app.open_path(&root.join("main.rs")).unwrap();
        app.keyboard_enhanced = true;
        app.explorer.visible = true;
        app.settings.language = lang;
        register_snap(&mut app, name, state);
        draw(&mut app, w, h);
        let e = app.layout.editor;
        let (cols, rows) = (usize::from(e.width), usize::from(e.height));
        Snap {
            _dir: dir,
            app,
            w,
            h,
            cols,
            rows,
        }
    }

    fn prompt(&self) -> Grid {
        shell_grid(
            self.cols,
            self.rows,
            &[
                "deploy@app-01:/srv/project-a$ ls",
                "app  docker-compose.yml  logs",
                "deploy@app-01:/srv/project-a$ ",
            ],
        )
    }

    /// Opens an SSH tab named `name` (full screen with the keys) showing `grid`.
    fn open(&mut self, name: &str, grid: Grid, status: TermStatus) -> usize {
        let tab = crate::commands::terminal::TermTab::fake(grid, "remote-title", status);
        let id = term::open_editor_tab(&mut self.app, tab, SSH_CONN, SSH_PLACE, name);
        self.app.terminal.editor_index(id).unwrap()
    }

    fn open_prompt(&mut self, name: &str) -> usize {
        let g = self.prompt();
        self.open(name, g, TermStatus::Running)
    }

    fn draw(&mut self) -> ratatui::Terminal<ratatui::backend::TestBackend> {
        draw(&mut self.app, self.w, self.h)
    }

    /// The last screen row (the full-screen status row).
    fn status_row(&mut self) -> String {
        let t = self.draw();
        row_text(&t, self.h - 1)
    }

    fn strip_row(&mut self) -> String {
        let t = self.draw();
        row_text(&t, self.app.layout.tabs.y)
    }

    /// Snapshots the current screen as `<name>_<lang>_<w>x<h>`.
    fn snap(&mut self, name: &str, lang: &str) {
        let t = self.draw();
        insta::assert_snapshot!(format!("{name}_{lang}_{}x{}", self.w, self.h), t.backend());
    }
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
    app.ssh.registry.get_mut(&SSH_CONN).unwrap().state = state.clone();
    // The explorer's SSH section the registry would feed (S6-b: `SSH` / `● <name>`).
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: SSH_CONN,
            name: name.into(),
            user: Some("deploy".into()),
            host: "host.example".into(),
            state,
            place: None,
        }],
    }));
}

fn up() -> ConnState {
    ConnState::Connected { place: SSH_PLACE }
}

fn exit_hint(tag: &str) -> &'static str {
    if tag == "en" {
        "f11 exit"
    } else {
        "f11 thoát"
    }
}

/// S6-a: the grid takes every row but the last; the status row is the name, `user@host` from the
/// saved fields, and `f11 exit` (nothing the server sent).
#[test]
fn snapshot_ssh_full_screen() {
    for size in SIZES {
        for (lang, tag) in LANGS {
            let mut s = Snap::new(lang, "web-prod", up(), size);
            s.open_prompt("web-prod");
            let row = s.status_row();
            assert!(
                row.starts_with(" SSH  web-prod  deploy@host.example "),
                "{row:?}"
            );
            assert!(row.trim_end().ends_with(exit_hint(tag)), "{row:?}");
            s.snap("ssh_full", tag);
        }
    }
}

/// S6-b: after f11 the tabs `>_ web-prod x` and `>_ web-prod (2) x` sit in the editor strip
/// beside the document, the active one's grid in the editor area, the explorer's SSH section
/// beside them, and the status bar names the grid's real size.
#[test]
fn snapshot_ssh_editor_strip() {
    for size in SIZES {
        for (lang, tag) in LANGS {
            let mut s = Snap::new(lang, "web-prod", up(), size);
            s.open_prompt("web-prod");
            s.open_prompt("web-prod");
            f11(&mut s.app);
            let strip = s.strip_row();
            assert!(strip.contains(">_ web-prod x"), "{strip:?}");
            assert!(strip.contains(">_ web-prod (2) x"), "{strip:?}");
            let screen = frame_text(&s.draw());
            assert!(screen.contains("SSH"), "{screen}");
            assert!(screen.contains("● web-prod"), "{screen}");
            let bar = row_text(&s.draw(), s.h - 1);
            assert!(
                bar.contains(&format!("{}×{}", s.cols, s.rows)),
                "{bar:?} want {}×{}",
                s.cols,
                s.rows
            );
            s.snap("ssh_strip", tag);
        }
    }
}

/// S6-c: a name over 16 cells is cut with `…` in the strip and keeps its ` (2)`; the full-screen
/// status row keeps the whole name.
#[test]
fn snapshot_ssh_long_name() {
    let long = "customer-portal-production";
    for size in SIZES {
        for (lang, tag) in LANGS {
            let mut s = Snap::new(lang, long, up(), size);
            s.open_prompt(long);
            s.open_prompt(long);
            let row = s.status_row();
            assert!(row.starts_with(&format!(" SSH  {long}  ")), "{row:?}");
            s.snap("ssh_long_name_full", tag);
            f11(&mut s.app);
            let strip = s.strip_row();
            assert!(strip.contains(">_ customer-portal… x"), "{strip:?}");
            assert!(strip.contains(">_ customer-portal… (2) x"), "{strip:?}");
            s.snap("ssh_long_name_strip", tag);
        }
    }
}

/// S6-a: when the row is too narrow the name is kept whole and `user@host` is cut first.
#[test]
fn ssh_status_row_cuts_user_host_before_the_name() {
    let long = "customer-portal-production";
    for (lang, tag) in LANGS {
        let mut s = Snap::new(lang, long, up(), (50, 24));
        s.open_prompt(long);
        let row = s.status_row();
        assert!(row.starts_with(&format!(" SSH  {long}")), "{row:?}");
        assert!(!row.contains("deploy@host.example"), "{row:?}");
        assert!(row.contains('…'), "{row:?}");
        assert!(row.trim_end().ends_with(exit_hint(tag)), "{row:?}");
    }
}

/// S6-a: until the shell shows something the grid is one dim line and the tab says
/// ` [starting]`; a tab whose shell already drew its first line carries no marker beside it.
#[test]
fn snapshot_ssh_starting_and_first_line() {
    for size in SIZES {
        for (lang, tag) in LANGS {
            let mut s = Snap::new(lang, "web-prod", up(), size);
            let blank = shell_grid(s.cols, s.rows, &[]);
            let k = s.open("web-prod", blank, TermStatus::Running);
            s.app.terminal.editor[k].set_starting();
            assert!(s.app.terminal.editor[k].starting());
            let t = s.draw();
            assert!(row_text(&t, 0).contains("web-prod"), "{}", frame_text(&t));
            s.snap("ssh_starting_full", tag);
            f11(&mut s.app);
            let want = if tag == "en" {
                "[starting]"
            } else {
                "[đang khởi động]"
            };
            let strip = s.strip_row();
            assert!(
                strip.contains(&format!(">_ web-prod {want} x")),
                "{strip:?}"
            );
            s.snap("ssh_starting_strip", tag);
            // The same tab's shell draws its first line: the marker goes away.
            let first = s.prompt();
            s.app.terminal.editor[k].show_grid(first);
            assert!(!s.app.terminal.editor[k].starting());
            let strip = s.strip_row();
            assert!(!strip.contains(want), "{strip:?}");
            s.app.terminal.editor[k].set_starting();
            // The second tab's shell has drawn its first line: only the first tab is starting.
            let k2 = s.open_prompt("web-prod");
            assert!(!s.app.terminal.editor[k2].starting());
            assert!(s.app.terminal.editor[k].starting());
            f11(&mut s.app);
            let strip = s.strip_row();
            assert_eq!(strip.matches(want).count(), 1, "{strip:?}");
            assert!(
                strip.contains(&format!(">_ web-prod {want} x  >_ web-prod (2) x")),
                "{strip:?}"
            );
            s.snap("ssh_first_line_strip", tag);
        }
    }
}

/// AC-10: a dropped connection shows the lost banner on the grid, `[connection lost]` in the
/// strip and, in the status row, `reconnecting (n/3)` then `offline`.
#[test]
fn snapshot_ssh_lost_banner_and_reconnect_status() {
    for size in SIZES {
        for (lang, tag) in LANGS {
            let mut s = Snap::new(
                lang,
                "web-prod",
                ConnState::Busy(Busy::Reconnecting { n: 2 }),
                size,
            );
            let g = s.prompt();
            s.open("web-prod", g, TermStatus::ConnectionLost);
            let t = s.draw();
            let banner = row_text(&t, s.h - 2);
            assert!(banner.contains("Enter"), "{banner:?}");
            let row = row_text(&t, s.h - 1);
            let state = if tag == "en" {
                "reconnecting (2/3)"
            } else {
                "đang kết nối lại (2/3)"
            };
            assert!(row.contains(state), "{row:?}");
            assert!(row.trim_end().ends_with(exit_hint(tag)), "{row:?}");
            s.snap("ssh_lost_reconnecting_full", tag);
            register_snap(
                &mut s.app,
                "web-prod",
                ConnState::Failed {
                    fail: Fail::Offline,
                    details: None,
                },
            );
            let row = s.status_row();
            let off = if tag == "en" {
                "offline"
            } else {
                "mất kết nối"
            };
            assert!(row.contains(off), "{row:?}");
            s.snap("ssh_lost_offline_full", tag);
            f11(&mut s.app);
            let strip = s.strip_row();
            assert!(strip.contains(">_ web-prod"), "{strip:?}");
            s.snap("ssh_lost_strip", tag);
        }
    }
}

// ---- U6: the tab bar in full screen (AC-TM3), snapshots and terminal renders -----------------

/// Three fake panel tabs started in `shop`, `shop` and `api` (the first two share a folder), the
/// second one active, the panel shown with the keys.
fn three_tabs() -> App {
    let (mut app, _) = test_app(std::path::Path::new("/home/user/DEV/shop"));
    for dir in [
        "/home/user/DEV/shop",
        "/home/user/DEV/shop",
        "/home/user/DEV/api",
    ] {
        let mut tab = fake_tab("sh", TermStatus::Running);
        tab.cwd = Some(std::path::PathBuf::from(dir));
        app.terminal.tabs.push(tab);
    }
    app.terminal.active = 1;
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app.keyboard_enhanced = true;
    app
}

fn mouse_at(app: &mut App, kind: crossterm::event::MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

/// Screen column of the middle of panel tab `i`'s label as the bar is laid out now.
fn tab_col(app: &App, i: usize) -> u16 {
    let bar = crate::ui::terminal_view::tab_bar(app, app.layout.terminal.width);
    let t = bar.tabs.iter().find(|t| t.index == i).expect("tab drawn");
    app.layout.terminal.x + t.x + 4
}

/// AC-TM3: f11 on a panel tab keeps every panel tab in a bar on the first row, above the grid;
/// a click there switches tabs and stays full screen; a press on the empty bar resizes nothing;
/// the right-click menu opens there too.
#[test]
fn f11_shows_the_tab_bar_and_its_tabs_are_clickable() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let mut app = three_tabs();
    f11(&mut app);
    assert!(term::full_screen(&app));
    let t = draw(&mut app, 80, 24);
    let bar = row_text(&t, 0);
    assert!(
        bar.starts_with(" >_ shop x  >_ shop 2 x  >_ api x  + "),
        "{bar}"
    );
    // The way out is on the status row; the panel's hide hint is not repeated in the bar.
    assert!(!bar.contains("hide"), "{bar}");
    assert!(row_text(&t, 23).trim_end().ends_with("f11 exit"));
    // The grid starts under the bar.
    assert!(
        row_text(&t, 1).starts_with("$ ls --color"),
        "{}",
        frame_text(&t)
    );
    let col = tab_col(&app, 2);
    crate::terminal_tests::click(&mut app, col, 0);
    assert_eq!(app.terminal.active, 2);
    assert!(term::full_screen(&app), "a tab click keeps full screen");
    let t = draw(&mut app, 80, 24);
    assert!(
        row_text(&t, 23).starts_with(" TERM  api "),
        "{}",
        row_text(&t, 23)
    );
    // The empty part of the bar is no panel edge in full screen.
    let height = app.terminal.height_percent;
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 0);
    mouse_at(&mut app, MouseEventKind::Drag(MouseButton::Left), 70, 5);
    mouse_at(&mut app, MouseEventKind::Up(MouseButton::Left), 70, 5);
    assert_eq!(app.terminal.height_percent, height);
    assert!(term::full_screen(&app));
    // Right-click on a tab: its menu, drawn over full screen.
    let col = tab_col(&app, 0);
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Right), col, 0);
    let t = draw(&mut app, 80, 24);
    assert!(frame_text(&t).contains("Rename"), "{}", frame_text(&t));
    assert!(term::full_screen(&app));
}

/// The full-screen bar's tab of `slot`: its offset and its 'x' offset, as laid out now.
fn slot_tab(app: &App, slot: term::Slot) -> (u16, Option<u16>) {
    let bar = crate::ui::terminal_view::tab_bar(app, app.layout.terminal.width);
    let t = bar.tabs.iter().find(|t| t.slot == slot).expect("tab drawn");
    (app.layout.terminal.x + t.x, t.close)
}

/// Screen column of the middle of `slot`'s tab label in the bar.
fn slot_col(app: &App, slot: term::Slot) -> u16 {
    slot_tab(app, slot).0 + 4
}

/// [`three_tabs`] with the panel hidden and the keys in the editor, then two SSH tabs of one
/// connection opened from the explorer (full screen on the second); `exited`: the second SSH
/// tab's program has ended (its 'x' closes it without a question).
fn panel_and_ssh_tabs(exited: bool) -> (App, TermId, TermId) {
    let mut app = three_tabs();
    app.terminal.visible = false;
    app.focus = Focus::Editor;
    let a = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    let status = if exited {
        TermStatus::Exited(0)
    } else {
        TermStatus::Running
    };
    let b = crate::terminal_tests::open_ssh(&mut app, "web-prod", status);
    assert!(term::full_screen(&app));
    (app, a, b)
}

/// AC-TM3, D-UI3-11: f11 on an SSH (editor-strip) tab shows the bar of every terminal tab, the
/// panel's then the strip's, with the SSH tab in view marked; a click moves full screen to the
/// clicked tab (a panel tab gets the panel and its keys, an SSH tab the editor's), and f11 then
/// gives back the layout of before full screen.
#[test]
fn f11_on_an_ssh_tab_shows_every_terminal_tab_and_switches() {
    use term::Slot;
    let (mut app, a, b) = panel_and_ssh_tabs(false);
    let t = draw(&mut app, 100, 24);
    let bar = row_text(&t, 0);
    assert!(
        bar.starts_with(" >_ shop x  >_ shop 2 x  >_ api x  >_ web-prod x  >_ web-prod (2) x  + "),
        "{bar}"
    );
    let marked: Vec<Slot> = crate::ui::terminal_view::tab_bar(&app, 100)
        .tabs
        .iter()
        .filter(|t| t.active)
        .map(|t| t.slot)
        .collect();
    assert_eq!(marked, [Slot::Editor(1)]);
    // The SSH tab's grid is under the bar, its status row last.
    assert!(
        row_text(&t, 1).starts_with("$ ls --color"),
        "{}",
        frame_text(&t)
    );
    assert!(row_text(&t, 23).starts_with(" SSH  web-prod"));
    // The other SSH tab.
    let col = slot_col(&app, Slot::Editor(0));
    crate::terminal_tests::click(&mut app, col, 0);
    assert!(term::full_screen(&app));
    assert_eq!(app.editor_term, Some(a));
    assert!(term::editor_has_keys(&app));
    // A panel tab: the panel and its keys, still full screen; the bar still lists the SSH tabs.
    draw(&mut app, 100, 24);
    let col = slot_col(&app, Slot::Panel(2));
    crate::terminal_tests::click(&mut app, col, 0);
    assert!(
        term::full_screen(&app),
        "a panel tab click keeps full screen"
    );
    assert_eq!(app.terminal.active, 2);
    assert_eq!(app.focus, Focus::Terminal);
    assert!(app.terminal.visible);
    let t = draw(&mut app, 100, 24);
    assert!(
        row_text(&t, 23).starts_with(" TERM  api "),
        "{}",
        row_text(&t, 23)
    );
    assert!(row_text(&t, 0).contains(">_ web-prod (2) x"));
    // Back to an SSH tab from the panel tab's full screen.
    let col = slot_col(&app, Slot::Editor(1));
    crate::terminal_tests::click(&mut app, col, 0);
    assert!(term::full_screen(&app));
    assert_eq!(app.editor_term, Some(b));
    assert!(term::editor_has_keys(&app));
    // f11: the layout of before full screen (the panel hidden, the SSH tab in the strip with
    // the keys).
    f11(&mut app);
    assert!(!term::full_screen(&app));
    assert!(!app.terminal.visible);
    assert_eq!(app.editor_term, Some(b));
    assert!(term::editor_has_keys(&app));
}

/// The full-screen bar maps each click to the tab drawn there, panel and SSH tabs alike: the
/// right-click menu's Rename opens on the clicked SSH tab; an SSH tab's 'x' closes that SSH tab
/// (full screen goes on with the other one); a panel tab's 'x' closes that panel tab; the '+'
/// adds a panel shell and full screen goes on with it.
#[test]
fn the_full_screen_bar_hits_map_to_the_right_tab_kind() {
    use crossterm::event::{MouseButton, MouseEventKind};
    use term::Slot;
    let (mut app, a, b) = panel_and_ssh_tabs(true);
    // Panel tab 1 has ended too: its 'x' closes it without a question.
    let mut ended = fake_tab("sh", TermStatus::Exited(0));
    ended.cwd = Some(std::path::PathBuf::from("/home/user/DEV/shop"));
    app.terminal.tabs[1] = ended;
    draw(&mut app, 100, 24);
    // Right-click on the first SSH tab (bar place 3): its own menu.
    let col = slot_col(&app, Slot::Editor(0));
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Right), col, 0);
    draw(&mut app, 100, 24);
    let area = app.explorer.menu.as_ref().expect("the tab menu").area;
    mouse_at(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y + 1,
    );
    assert!(
        app.terminal.rename_field(a).is_some(),
        "Rename on SSH tab a"
    );
    for i in 0..3 {
        let id = app.terminal.tabs[i].id();
        assert!(app.terminal.rename_field(id).is_none());
    }
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(term::full_screen(&app));
    // The 'x' of SSH tab b (in view, ended): b closes, full screen goes on with a.
    draw(&mut app, 100, 24);
    let (x, close) = slot_tab(&app, Slot::Editor(1));
    crate::terminal_tests::click(&mut app, x + close.expect("x drawn"), 0);
    assert!(app.terminal.editor_index(b).is_none());
    assert_eq!(app.terminal.tabs.len(), 3, "no panel tab closed");
    assert!(term::full_screen(&app));
    assert_eq!(app.editor_term, Some(a));
    // The 'x' of panel tab 1 (ended): that panel tab closes; the SSH tab stays in full screen.
    draw(&mut app, 100, 24);
    let gone = app.terminal.tabs[1].id();
    let (x, close) = slot_tab(&app, Slot::Panel(1));
    crate::terminal_tests::click(&mut app, x + close.expect("x drawn"), 0);
    assert!(app.terminal.slot_of(gone).is_none());
    assert_eq!(app.terminal.tabs.len(), 2);
    assert!(app.terminal.editor_index(a).is_some(), "the SSH tab stays");
    assert!(term::full_screen(&app));
    assert_eq!(app.editor_term, Some(a));
    // The '+': a new panel shell, which full screen goes on with, keys on it.
    let t = draw(&mut app, 100, 24);
    let plus = row_text(&t, 0).find(" + ").expect("the '+'") as u16 + 1;
    crate::terminal_tests::click(&mut app, plus, 0);
    assert_eq!(app.terminal.tabs.len(), 3);
    assert_eq!(app.terminal.active, 2);
    assert!(term::full_screen(&app));
    assert_eq!(app.focus, Focus::Terminal);
    assert!(!term::editor_has_keys(&app));
    // f11: the panel is hidden again, as before full screen.
    f11(&mut app);
    assert!(!term::full_screen(&app));
    assert!(!app.terminal.visible);
}

/// The terminal tab bar with three tabs (two in one folder) in the panel and in full screen.
#[test]
fn snapshot_terminal_tab_bar_normal_and_full() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = three_tabs();
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("terminal_tab_bar_normal_{w}x{h}"), t.backend());
        f11(&mut app);
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("terminal_tab_bar_full_{w}x{h}"), t.backend());
    }
}

/// SGR colour parameters of `c` as foreground (`fg`) or background.
fn sgr_colour(c: ratatui::style::Color, fg: bool) -> String {
    use ratatui::style::Color as C;
    let base = if fg { 30 } else { 40 };
    let named = |n: u8, bright: bool| (if bright { base + 60 } else { base } + n).to_string();
    match c {
        C::Reset => (base + 9).to_string(),
        C::Black => named(0, false),
        C::Red => named(1, false),
        C::Green => named(2, false),
        C::Yellow => named(3, false),
        C::Blue => named(4, false),
        C::Magenta => named(5, false),
        C::Cyan => named(6, false),
        C::Gray => named(7, false),
        C::DarkGray => named(0, true),
        C::LightRed => named(1, true),
        C::LightGreen => named(2, true),
        C::LightYellow => named(3, true),
        C::LightBlue => named(4, true),
        C::LightMagenta => named(5, true),
        C::LightCyan => named(6, true),
        C::White => named(7, true),
        C::Indexed(i) => format!("{};5;{i}", base + 8),
        C::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
    }
}

/// The frame as ANSI text (USER-2: printed with `cat` in a truecolor terminal).
fn ansi(t: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
    use ratatui::style::Modifier;
    let buf = t.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        // Cells covered by the previous wide symbol are not printed.
        let mut hidden = 0;
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            hidden = ratatui::text::Span::raw(c.symbol())
                .width()
                .saturating_sub(1);
            let mut sgr = vec![
                "0".to_string(),
                sgr_colour(c.fg, true),
                sgr_colour(c.bg, false),
            ];
            for (m, code) in [
                (Modifier::BOLD, "1"),
                (Modifier::DIM, "2"),
                (Modifier::ITALIC, "3"),
                (Modifier::UNDERLINED, "4"),
                (Modifier::REVERSED, "7"),
            ] {
                if c.modifier.contains(m) {
                    sgr.push(code.to_string());
                }
            }
            out.push_str(&format!("\x1b[{}m{}", sgr.join(";"), c.symbol()));
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

/// Writes the U6 renders (tab bar, full screen, right-click menu, rename in progress) as
/// `.ans` files into `$TERMINAL_TABS_RENDER_DIR`.
#[test]
#[ignore = "writes review renders; run with TERMINAL_TABS_RENDER_DIR set"]
fn render_terminal_tab_ans_files() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let dir = std::path::PathBuf::from(
        std::env::var("TERMINAL_TABS_RENDER_DIR").expect("TERMINAL_TABS_RENDER_DIR"),
    );
    let (w, h) = (100, 30);
    let write = |name: &str, t: &ratatui::Terminal<ratatui::backend::TestBackend>| {
        std::fs::write(dir.join(format!("{name}_{w}x{h}.ans")), ansi(t)).unwrap();
    };
    let mut app = three_tabs();
    write("tab_bar_three_tabs", &draw(&mut app, w, h));
    let col = tab_col(&app, 0);
    let y = app.layout.terminal.y;
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Right), col, y);
    write("tab_menu", &draw(&mut app, w, h));
    let id = app.terminal.tabs[0].id();
    crate::commands::explorer_menu::close(&mut app);
    term::start_rename(&mut app, id);
    for _ in 0..4 {
        app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    }
    crate::terminal_tests::typ(&mut app, "build");
    write("tab_rename_in_progress", &draw(&mut app, w, h));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    f11(&mut app);
    write("full_screen_tab_bar", &draw(&mut app, w, h));
    // An SSH tab in full screen: the bar of every terminal tab (AC-TM3, D-UI3-11), then the
    // same full screen after a click on a panel tab.
    let (mut app, _, _) = panel_and_ssh_tabs(false);
    write("ssh_full_screen_tab_bar", &draw(&mut app, w, h));
    let col = slot_col(&app, term::Slot::Panel(2));
    crate::terminal_tests::click(&mut app, col, 0);
    write("ssh_full_screen_to_panel_tab", &draw(&mut app, w, h));
}

/// A full-screen SSH tab with the panel shown under it: its frame lays out no editor area, yet
/// the typed key stays with the tab and full screen stays on; the same for a key typed after
/// f11 left full screen and before the next frame.
#[test]
fn a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown() {
    let mut app = two_tabs(true);
    let id = crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert!(term::full_screen(&app));
    draw(&mut app, 80, 24);
    assert!(app.layout.editor.is_empty(), "{:?}", app.layout);
    app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    assert!(term::full_screen(&app));
    assert_eq!(app.focus, Focus::Editor);
    assert!(term::editor_has_keys(&app));
    assert_eq!(app.unseen_focus, None);
    f11(&mut app);
    assert!(!term::full_screen(&app));
    app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.editor_term, Some(id));
    assert!(term::editor_has_keys(&app));
    assert_eq!(app.unseen_focus, None);
}

/// A one-row window draws no full screen: the panel shown under a full-screen SSH tab takes the
/// row, so the key goes to the drawn panel, never to the undrawn tab.
#[test]
fn a_one_row_window_gives_the_keys_of_a_full_screen_ssh_tab_to_the_drawn_panel() {
    let mut app = two_tabs(true);
    crate::terminal_tests::open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert!(term::full_screen(&app));
    draw(&mut app, 80, 1);
    assert!(app.layout.editor.is_empty(), "{:?}", app.layout);
    assert!(!app.layout.terminal.is_empty(), "{:?}", app.layout);
    app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(app.unseen_focus, Some((Focus::Editor, Focus::Terminal)));
}
