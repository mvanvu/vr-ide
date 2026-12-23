//! Integrated terminal panel (M5-2): toggling and focus (D8, D185), keys and paste reaching the
//! PTY, resize, the exited state, the quit guard and the panel rendering. Real terminals run
//! `/bin/sh`; the snapshots use a fixed fake grid.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use vr_term::{Cell, CellFlags, Color as TColor, Cursor, CursorShape, Grid, TermStatus};

use crate::app::{App, Focus};
use crate::app_tests::{app_with_file, test_app};
use crate::clipboard::{Clipboard, MemoryClipboard};
use crate::commands::CmdArgs;
use crate::commands::terminal as term;
use crate::commands::terminal::TermTab;
use crate::places::PlaceId;
use crate::ssh_conn::model::{ConnId, TermId};

const WAIT: Duration = Duration::from_secs(10);

/// A test app whose terminals run `/bin/sh` with a short prompt, in a temp project.
pub(crate) fn term_app() -> (tempfile::TempDir, App, MemoryClipboard) {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, clip) = test_app(dir.path());
    use_sh(&mut app);
    (dir, app, clip)
}

fn use_sh(app: &mut App) {
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![
        (OsString::from("PS1"), OsString::from("$ ")),
        (OsString::from("ENV"), OsString::from("/dev/null")),
    ];
}

pub(crate) fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, mods));
}

/// ctrl+` as the kitty protocol reports it.
pub(crate) fn ctrl_backtick(app: &mut App) {
    key(app, KeyCode::Char('`'), KeyModifiers::CONTROL);
}

/// The NUL byte a legacy terminal sends for ctrl+` (crossterm reports it as ctrl+space).
fn nul(app: &mut App) {
    key(app, KeyCode::Char(' '), KeyModifiers::CONTROL);
}

/// The editor gets the keys and the panel stays shown, as a click on the editor does (ctrl+`
/// hides the panel since D280).
fn leave(app: &mut App) {
    app.run_command("focus.editor", CmdArgs::None);
    assert_ne!(app.focus, Focus::Terminal);
}

/// A left click (press and release) at screen cell (`column`, `row`).
pub(crate) fn click(app: &mut App, column: u16, row: u16) {
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }
}

/// Clicks the '+' of the terminal tab bar (D280).
fn click_plus(app: &mut App) {
    let bar = crate::ui::terminal_view::tab_bar(app, app.layout.terminal.width);
    let x = app.layout.terminal.x + bar.plus.expect("the + is drawn");
    click(app, x + 1, app.layout.terminal.y);
}

/// Clicks the 'x' of terminal `i`'s tab (D280).
fn click_close(app: &mut App, i: usize) {
    let bar = crate::ui::terminal_view::tab_bar(app, app.layout.terminal.width);
    let t = bar
        .tabs
        .iter()
        .find(|t| t.index == i)
        .expect("the tab is drawn");
    let x = app.layout.terminal.x + t.x + t.close.expect("its x is drawn");
    click(app, x, app.layout.terminal.y);
}

/// Hides the panel from the editor: shift+f12 (D250, D261).
fn hide_panel(app: &mut App) {
    crate::app_tests::press(app, "shift+f12");
}

pub(crate) fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        if c == '\n' {
            key(app, KeyCode::Enter, KeyModifiers::NONE);
        } else {
            key(app, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }
}

pub(crate) fn tab(app: &App) -> &TermTab {
    &app.terminal.tabs[app.terminal.active]
}

/// Waits until the active terminal's screen satisfies `ok`; returns the screen.
pub(crate) fn wait_screen(app: &App, what: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let s = tab(app).screen_text();
        if ok(&s) {
            return s;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {what}; screen:\n{s}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The screen with its rows joined: a line longer than the terminal is wrapped onto the next row,
/// so a long path (a long temp folder) in the output is split by a newline.
pub(crate) fn unwrapped(screen: &str) -> String {
    screen.replace('\n', "")
}

pub(crate) fn wait_text(app: &App, needle: &str) -> String {
    wait_screen(app, needle, |s| unwrapped(s).contains(needle))
}

fn wait_status(app: &App, want: TermStatus) {
    let deadline = Instant::now() + WAIT;
    while tab(app).status() != want {
        assert!(Instant::now() < deadline, "status {:?}", tab(app).status());
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn frame_text(t: &Terminal<TestBackend>) -> String {
    let buf = t.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

pub(crate) fn row_text(t: &Terminal<TestBackend>, y: u16) -> String {
    frame_text(t)
        .lines()
        .nth(usize::from(y))
        .unwrap_or("")
        .to_string()
}

fn proc_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

// ---- AC-1 -----------------------------------------------------------------------------------

#[test]
fn no_terminal_is_spawned_at_startup() {
    let (_d, mut app, _) = term_app();
    let t = draw(&mut app, 80, 24);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    assert_eq!(app.layout.terminal, Rect::default());
    // The editor keeps every row between the tab bar and the status bar.
    assert_eq!(app.layout.editor.height, 22);
    assert!(!frame_text(&t).contains("TERM"));
}

// ---- toggle state machine (AC-14a, D280) ------------------------------------------------------

/// D280: ctrl+` shows and focuses a hidden panel (a first terminal starts when there is none)
/// and hides a shown one, whatever has the keys; the terminals keep running.
#[test]
fn ctrl_backtick_shows_and_hides_the_panel_wherever_the_keys_are() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    // Hidden → shown, focused, one terminal started.
    ctrl_backtick(&mut app);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(app.terminal.tabs.len(), 1);
    let pid = tab(&app).pid().expect("running shell");
    // Shown and focused → hidden, the editor gets the keys, the shell runs on.
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(tab(&app).pid(), Some(pid));
    // Hidden again → shown and focused, same terminal (none created).
    ctrl_backtick(&mut app);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert_eq!(tab(&app).pid(), Some(pid));
    // Shown with the editor focused → hidden (no focus step first).
    leave(&mut app);
    assert!(app.terminal.visible);
    assert!(panel_bar(&mut app).contains("ctrl+` hide"));
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
    // Shown with the explorer focused → hidden; the explorer keeps the keys.
    ctrl_backtick(&mut app);
    app.explorer.visible = true;
    app.focus = Focus::Explorer;
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Explorer);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert_eq!(tab(&app).pid(), Some(pid));
    // shift+f12 from the editor still hides.
    ctrl_backtick(&mut app);
    leave(&mut app);
    hide_panel(&mut app);
    assert!(!app.terminal.visible);
}

/// The panel's tab bar row as drawn at 80x24.
fn panel_bar(app: &mut App) -> String {
    let t = draw(app, 80, 24);
    row_text(&t, app.layout.terminal.y)
}

/// Legacy terminals send ctrl+` as NUL: the same show / hide from the editor, the explorer and a
/// focused terminal (D214, D280).
#[test]
fn legacy_nul_shows_and_hides_from_everywhere() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = false;
    draw(&mut app, 80, 24);
    nul(&mut app);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    let pid = tab(&app).pid().expect("running shell");
    // The hint promises what NUL does in here.
    let bar = panel_bar(&mut app);
    assert!(bar.contains("ctrl+` hide"), "{bar}");
    // Inside a focused terminal NUL hides the panel; the shell runs.
    nul(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(tab(&app).pid(), Some(pid));
    // From the editor with the panel shown: hidden.
    nul(&mut app);
    leave(&mut app);
    nul(&mut app);
    assert!(!app.terminal.visible);
    // From the explorer: shown, then hidden.
    app.explorer.visible = true;
    app.focus = Focus::Explorer;
    nul(&mut app);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    app.focus = Focus::Explorer;
    nul(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(tab(&app).pid(), Some(pid));
}

/// D280: with every terminal closed, ctrl+` opens a first one again.
#[test]
fn ctrl_backtick_opens_a_first_terminal_after_the_last_was_closed() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    ctrl_backtick(&mut app);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
}

/// D279: F1 opens the command window from a focused terminal (legacy ESC O P and kitty); Esc
/// gives the keys back to the terminal. Other F keys still reach the program.
#[test]
fn f1_opens_the_command_window_from_a_focused_terminal() {
    for enhanced in [false, true] {
        let (_d, mut app, _) = term_app();
        app.keyboard_enhanced = enhanced;
        draw(&mut app, 80, 24);
        ctrl_backtick(&mut app);
        assert_eq!(app.focus, Focus::Terminal);
        let ev = if enhanced {
            crate::app_tests::kitty_event("f1")
        } else {
            let (bytes, ev) = crate::app_tests::legacy_event("f1");
            assert_eq!(bytes, b"\x1bOP");
            ev.unwrap()
        };
        app.ran.clear();
        app.handle_key(ev);
        assert_eq!(app.ran, ["app.palette"], "kitty {enhanced}");
        assert!(app.palette.is_some());
        assert_eq!(app.focus, Focus::Palette);
        key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.palette.is_none());
        assert_eq!(app.focus, Focus::Terminal, "back to the terminal");
        // f2 is the program's.
        app.ran.clear();
        key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
        assert!(app.ran.is_empty(), "{:?}", app.ran);
        assert_eq!(app.focus, Focus::Terminal);
    }
}

#[test]
fn terminal_pass_nul_sends_nul_to_the_program() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = false;
    app.settings.terminal_pass_nul = true;
    draw(&mut app, 80, 24);
    nul(&mut app);
    assert!(app.terminal.visible);
    // Inside a focused terminal it goes to the program: cat -v shows it as ^@.
    wait_text(&app, "$");
    typ(&mut app, "cat -v\n");
    wait_text(&app, "cat -v");
    nul(&mut app);
    typ(&mut app, "x\n");
    wait_text(&app, "^@x");
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    // The hint does not promise a hide key that would not work here.
    let bar = panel_bar(&mut app);
    assert!(bar.contains("click editor"), "{bar}");
    assert!(!bar.contains("hide"), "{bar}");
}

#[test]
fn kitty_ctrl_backtick_leaves_and_ctrl_space_reaches_the_program() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    typ(&mut app, "cat -v\n");
    wait_text(&app, "cat -v");
    // ctrl+space is its own key with the kitty protocol: the program gets it.
    nul(&mut app);
    typ(&mut app, "y\n");
    wait_text(&app, "^@y");
    assert!(app.terminal.visible);
    assert!(panel_bar(&mut app).contains("ctrl+` hide"));
    ctrl_backtick(&mut app);
    assert!(!app.terminal.visible, "ctrl+` hides the panel (D280)");
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn legacy_nul_in_the_palette_does_not_toggle() {
    let (_d, mut app, _) = term_app();
    draw(&mut app, 80, 24);
    app.run_command("app.palette", CmdArgs::None);
    assert_eq!(app.focus, Focus::Palette);
    nul(&mut app);
    assert!(!app.terminal.visible);
    assert!(app.terminal.tabs.is_empty());
}

// ---- keys and paste reach the PTY, never the editor (AC-14a) -----------------------------------

#[test]
fn keys_typed_into_a_focused_terminal_never_reach_the_editor() {
    let (_d, path, mut app, _) = app_with_file("abc\n");
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    typ(&mut app, "echo vr-$((6*7))\n");
    wait_text(&app, "vr-42");
    // Global and editor chords go to the program as well (ctrl+s, Esc, ctrl+z); ctrl+w closes
    // the terminal (D330) and is covered by its own tests.
    for c in ['s', 'z', 'a'] {
        key(&mut app, KeyCode::Char(c), KeyModifiers::CONTROL);
    }
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(app.docs.len(), 1, "ctrl+w closed the file");
    let doc = app.active_doc().unwrap();
    assert_eq!(doc.buffer.text().to_string(), "abc\n");
    assert!(!doc.is_modified());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "abc\n");
    leave(&mut app);
}

#[test]
fn paste_goes_to_the_terminal_bracketed_when_the_program_asks() {
    let (_d, mut app, clip) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    typ(&mut app, "printf '\\033[?2004h'; cat -v\n");
    let deadline = Instant::now() + WAIT;
    while !tab(&app).grid_now().modes.bracketed_paste {
        assert!(Instant::now() < deadline, "bracketed paste never enabled");
        std::thread::sleep(Duration::from_millis(10));
    }
    app.handle_paste("hi");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait_text(&app, "^[[200~hi^[[201~");
    // ctrl+shift+v pastes the clipboard the same way.
    let mut c = clip.clone();
    c.set("yo").unwrap();
    key(
        &mut app,
        KeyCode::Char('V'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait_text(&app, "^[[200~yo^[[201~");
    assert!(app.docs.is_empty());
}

// ---- resize, scrollback --------------------------------------------------------------------

#[test]
fn the_terminal_follows_the_panel_size() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    ctrl_backtick(&mut app);
    for (w, h) in [(80, 24), (120, 40), (40, 12)] {
        draw(&mut app, w, h);
        let area = app.layout.terminal;
        assert!(area.height >= 4, "{area:?}");
        assert_eq!(area.width, w);
        let want = format!("{} {}", area.height - 1, area.width);
        assert_eq!(
            tab(&app).size(),
            (area.width, area.height - 1),
            "pty size at {w}x{h}"
        );
        typ(&mut app, "clear; stty size\n");
        wait_text(&app, &want);
    }
    // Default height: 40 % of the screen, at least 5 rows.
    draw(&mut app, 80, 24);
    assert_eq!(
        app.layout.terminal.height + app.layout.terminal_top.height,
        10
    );
    draw(&mut app, 40, 12);
    assert_eq!(
        app.layout.terminal.height + app.layout.terminal_top.height,
        5
    );
}

#[test]
fn shift_pageup_scrolls_back_and_a_key_returns_to_the_bottom() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    typ(&mut app, "seq 1 300\n");
    wait_screen(&app, "300 then a prompt", |s| s.contains("300\n$"));
    // ... and the emulator holds the lines that scrolled out of the view.
    let deadline = Instant::now() + WAIT;
    while tab(&app).grid_now().scrollback_len == 0 {
        assert!(Instant::now() < deadline, "no history after seq 1 300");
        std::thread::sleep(Duration::from_millis(10));
    }
    key(&mut app, KeyCode::PageUp, KeyModifiers::SHIFT);
    assert!(tab(&app).scroll > 0);
    let t = draw(&mut app, 80, 24);
    let text = frame_text(&t);
    assert!(!text.contains("300"), "{text}");
    assert!(text.contains('↑'), "no scrollback indicator:\n{text}");
    key(&mut app, KeyCode::PageDown, KeyModifiers::SHIFT);
    assert_eq!(tab(&app).scroll, 0);
    key(&mut app, KeyCode::PageUp, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::PageUp, KeyModifiers::SHIFT);
    assert!(tab(&app).scroll > 0);
    // Any key returns to the bottom.
    typ(&mut app, "x");
    assert_eq!(tab(&app).scroll, 0);
}

/// Starts a shell loop in the active terminal that copies whatever the test writes into a FIFO
/// to the screen, so the test controls the program's output byte for byte. Returns the FIFO.
pub(crate) fn fifo_program(app: &mut App, dir: &Path, history: usize) -> PathBuf {
    let fifo = dir.join("out.fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    typ(
        app,
        &format!(
            "seq 1 {history}; while :; do cat {}; done\n",
            fifo.display()
        ),
    );
    let last = history.to_string();
    wait_screen(app, "the history", |s| {
        s.lines().any(|l| l == last.as_str())
    });
    fifo
}

/// Writes `bytes` as the program's output and waits until the emulator has pushed at least
/// `pushed` more lines into the history.
pub(crate) fn emit(app: &App, fifo: &Path, bytes: &[u8], pushed: usize) {
    use std::io::Write;
    let before = tab(app).grid_now().scrollback_len;
    let mut f = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
    f.write_all(bytes).unwrap();
    drop(f);
    let deadline = Instant::now() + WAIT;
    while tab(app).grid_now().scrollback_len < before + pushed {
        assert!(Instant::now() < deadline, "output not seen");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What an Ink-style terminal program writes: per frame a synchronized update that erases the
/// two-line live region (cursor up + erase line), prints one finished line, which scrolls into
/// the history, and redraws the live region; bracketed paste is toggled on the way.
fn ink_frames(frames: usize) -> Vec<u8> {
    let mut out = String::from("\x1b[?2004h\x1b[?25l");
    for f in 0..frames {
        out.push_str("\x1b[?2026h");
        if f > 0 {
            out.push_str(INK_ERASE);
        }
        out.push_str(&format!("done {f}\nspinner {f}\nstatus {f}"));
        out.push_str("\x1b[?2026l");
    }
    out.push_str("\r\n\x1b[?25h");
    out.into_bytes()
}

/// Erases the two lines of the live region of [`ink_frames`].
const INK_ERASE: &str = "\r\x1b[2K\x1b[1A\x1b[2K\r";

/// AC-F2: while a program streams output (an Ink-style redraw loop, then a flood), a view
/// scrolled back with shift+pageup stays on the same lines; new output does not pull it down
/// and the offset grows with the lines pushed into the history. A key returns to the bottom.
#[test]
fn scrolled_view_holds_while_a_program_streams_output() {
    let (d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    let fifo = fifo_program(&mut app, d.path(), 300);
    key(&mut app, KeyCode::PageUp, KeyModifiers::SHIFT);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    let held = tab(&app).screen_text();
    let offset = tab(&app).scroll;
    assert!(offset > 0);

    let history = tab(&app).grid.scrollback_len;
    emit(&app, &fifo, &ink_frames(40), 40);
    crate::commands::terminal::refresh(&mut app);
    let t = draw(&mut app, 80, 24);
    assert_eq!(tab(&app).screen_text(), held, "view moved during redraws");
    assert!(frame_text(&t).contains('↑'), "{}", frame_text(&t));
    let grown = tab(&app).grid.scrollback_len - history;
    assert_eq!(tab(&app).scroll, offset + grown);

    let flood: String = (0..2000).map(|_| "y\n").collect();
    emit(&app, &fifo, flood.as_bytes(), 2000);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).screen_text(), held, "view moved during a flood");

    // Any key returns to the bottom and output is followed again.
    typ(&mut app, "x");
    assert_eq!(tab(&app).scroll, 0);
    emit(&app, &fifo, b"after 1\nafter 2\n", 2);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).scroll, 0);
    assert!(tab(&app).screen_text().contains("after 2"));
}

/// AC-F2 with the mouse wheel: a wheel scroll back holds while output arrives, and wheeling
/// down to the bottom follows the output again.
#[test]
fn wheel_scrolled_view_holds_while_output_arrives() {
    let (d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    let fifo = fifo_program(&mut app, d.path(), 300);
    let area = app.layout.terminal;
    let wheel = |app: &mut App, kind: MouseEventKind| {
        app.handle_mouse(MouseEvent {
            kind,
            column: area.x + 2,
            row: area.y + 2,
            modifiers: KeyModifiers::NONE,
        });
    };
    for _ in 0..3 {
        wheel(&mut app, MouseEventKind::ScrollUp);
    }
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).scroll, 9);
    let held = tab(&app).screen_text();

    emit(&app, &fifo, &ink_frames(25), 25);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).screen_text(), held, "view moved");
    assert!(tab(&app).scroll >= 9 + 25);

    // Wheel down the whole way: back at the bottom, new output is followed.
    for _ in 0..30 {
        wheel(&mut app, MouseEventKind::ScrollDown);
    }
    assert_eq!(tab(&app).scroll, 0);
    emit(&app, &fifo, b"tail line\n", 1);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).scroll, 0);
    assert!(tab(&app).screen_text().contains("tail line"));
}

/// Opens a terminal with `scrollback` lines of history, runs [`fifo_program`] in it and scrolls
/// one page back with shift+pageup. Returns the FIFO.
fn scrolled_fifo_app(app: &mut App, dir: &Path, scrollback: usize) -> PathBuf {
    app.keyboard_enhanced = true;
    app.terminal.scrollback = scrollback;
    draw(app, 80, 24);
    ctrl_backtick(app);
    draw(app, 80, 24);
    let fifo = fifo_program(app, dir, 300);
    key(app, KeyCode::PageUp, KeyModifiers::SHIFT);
    crate::commands::terminal::refresh(app);
    draw(app, 80, 24);
    assert!(tab(app).scroll > 0);
    fifo
}

fn left(kind: fn(MouseButton) -> MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: kind(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// The text from cell `from` to cell `to` of `grid` (rows that end in a newline, both cells
/// included, trailing blanks of each row left out): what copying those cells must give.
pub(crate) fn cells_text(grid: &Grid, from: (usize, usize), to: (usize, usize)) -> String {
    (from.0..=to.0)
        .map(|r| {
            let first = if r == from.0 { from.1 } else { 0 };
            let last = if r == to.0 { to.1 } else { grid.cols - 1 };
            let line: String = (first..=last)
                .filter_map(|c| grid.cell(r, c))
                .filter(|c| !c.flags.wide_spacer)
                .map(|c| c.ch.as_str())
                .collect();
            line.trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// FR-18 QP1: a selection dragged in a scrolled-back view while a program streams stays on its
/// lines and copies them; it stays through later output, and a paste (back to the bottom)
/// drops it.
#[test]
fn selection_in_a_scrolled_view_survives_streaming_output() {
    let (d, mut app, clip) = term_app();
    let fifo = scrolled_fifo_app(&mut app, d.path(), 10_000);
    let shown = tab(&app).grid.clone();
    // Grid row 0 starts below the panel's tab bar.
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    let want = cells_text(&shown, (2, 0), (4, 4));
    assert!(want.lines().count() == 3, "{want:?}");

    app.handle_mouse(left(MouseEventKind::Down, x, y + 2));
    emit(&app, &fifo, &ink_frames(10), 10);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    app.handle_mouse(left(MouseEventKind::Drag, x + 4, y + 4));
    emit(&app, &fifo, &ink_frames(10), 10);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    app.handle_mouse(left(MouseEventKind::Up, x + 4, y + 4));
    assert_eq!(clip.contents().as_deref(), Some(want.as_str()));
    assert_eq!(clip.primary().as_deref(), Some(want.as_str()));

    emit(&app, &fifo, &ink_frames(10), 10);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    let span = vr_term::SelectionSpan {
        start: (2, 0),
        end: (4, 4),
    };
    assert_eq!(tab(&app).grid.selection, Some(span), "drawn on its lines");
    assert_eq!(tab(&app).selection_text().as_deref(), Some(want.as_str()));

    crate::commands::terminal::paste(&mut app, "z");
    assert_eq!(tab(&app).scroll, 0);
    assert_eq!(tab(&app).selection_text(), None);
}

/// FR-18 QP1: at the scrollback cap the oldest lines drop out under the view; a selection whose
/// lines all dropped out is gone instead of covering other text.
#[test]
fn selection_is_dropped_when_its_lines_leave_the_scrollback() {
    let (d, mut app, _clip) = term_app();
    let fifo = scrolled_fifo_app(&mut app, d.path(), 400);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x, y + 2));
    app.handle_mouse(left(MouseEventKind::Up, x + 4, y + 4));
    assert!(tab(&app).selection_text().is_some());
    let flood: String = (0..600).map(|i| format!("flood {i}\n")).collect();
    emit(&app, &fifo, flood.as_bytes(), 0);
    let deadline = Instant::now() + WAIT;
    while !tab(&app).grid_now().row_text(0).starts_with("flood") {
        assert!(Instant::now() < deadline, "the old lines never dropped out");
        std::thread::sleep(Duration::from_millis(10));
    }
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).selection_text(), None);
    assert_eq!(tab(&app).grid.selection, None);
}

// ---- tabs, exited state ----------------------------------------------------------------------

/// D280 / D291: the tab bar's '+' opens a terminal, each tab's 'x' closes that one (its shell
/// hung up, no question); f8 / shift+f8 step; ctrl+f12 and ctrl+f4 do nothing any more.
#[test]
fn plus_and_x_open_and_close_terminals_and_f8_steps() {
    let (d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    for gone in ["ctrl+f12", "ctrl+f4"] {
        crate::app_tests::press(&mut app, gone);
        assert!(app.terminal.tabs.is_empty(), "{gone}");
        assert!(!app.terminal.visible, "{gone}");
    }
    ctrl_backtick(&mut app);
    assert_eq!(app.terminal.tabs.len(), 1);
    let bar = panel_bar(&mut app);
    let folder = d.path().file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        bar.contains(&format!(" >_ {folder} x ")) && bar.contains(" + "),
        "{bar}"
    );
    // '+' from the editor too: a second terminal, active, with the keys.
    leave(&mut app);
    click_plus(&mut app);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.terminal.active, 1);
    assert_eq!(app.focus, Focus::Terminal);
    click_plus(&mut app);
    assert_eq!(app.terminal.tabs.len(), 3);
    assert_eq!(app.terminal.active, 2);
    let bar = panel_bar(&mut app);
    // D-UI3-6: three shells in one folder read `<folder>`, `<folder> 2`, `<folder> 3`.
    assert!(
        bar.contains(&format!(" >_ {folder} x "))
            && bar.contains(&format!(" >_ {folder} 2 x "))
            && bar.contains(&format!(" >_ {folder} 3 x ")),
        "{bar}"
    );
    app.run_command("terminal.prev", CmdArgs::None);
    assert_eq!(app.terminal.active, 1);
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(app.terminal.active, 2);
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(app.terminal.active, 0);
    // The 'x' of an inactive tab closes that one; the active terminal stays active.
    let first = app.terminal.tabs[0].pid().unwrap();
    let second = app.terminal.tabs[1].pid().unwrap();
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(app.terminal.active, 1);
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.terminal.active, 0);
    assert_eq!(
        tab(&app).pid(),
        Some(second),
        "the same terminal stays active"
    );
    let deadline = Instant::now() + WAIT;
    while proc_alive(first) {
        assert!(
            Instant::now() < deadline,
            "closed terminal's shell still alive"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // The 'x' of the active (first) tab: the next one becomes active.
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert_eq!(app.terminal.active, 0);
    assert_ne!(tab(&app).pid(), Some(second));
    // A click on the label (not its 'x') only activates.
    draw(&mut app, 80, 24);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y);
    click(&mut app, x + 2, y);
    assert_eq!(app.terminal.tabs.len(), 1);
    // Closing the last one hides the panel and gives the editor the keys.
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
}

/// Runs `cat` (job control on, so it takes the foreground) in the first terminal and waits for it.
fn start_cat(app: &mut App) {
    app.keyboard_enhanced = true;
    draw(app, 80, 24);
    ctrl_backtick(app);
    typ(app, "set -m; cat\n");
    let deadline = Instant::now() + WAIT;
    while tab(app).shell_in_foreground() {
        assert!(Instant::now() < deadline, "cat never took the terminal");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The foreground group is cat's from the fork on, but the child is still named "sh" until
    // its exec: wait for the name too.
    while tab(app).foreground_name().as_deref() != Some("cat") {
        assert!(Instant::now() < deadline, "cat never took the terminal");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// D296: the 'x' asks "Close terminal?" while a program holds the terminal; Cancel (default,
/// Esc) keeps it running, Close ends it.
#[test]
fn x_asks_while_a_program_holds_the_terminal() {
    let (_d, mut app, _) = term_app();
    start_cat(&mut app);
    let pid = tab(&app).pid().unwrap();
    let id = tab(&app).id();
    assert_eq!(tab(&app).foreground_name().as_deref(), Some("cat"));
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    let d = app.dialog.as_ref().expect("the question");
    assert!(matches!(
        d.action,
        crate::commands::dialog::DialogAction::CloseTerminal(i) if i == id
    ));
    assert_eq!(app.terminal.tabs.len(), 1);
    let t = draw(&mut app, 80, 24);
    let text = frame_text(&t);
    assert!(
        text.contains("Close terminal?") && text.contains("cat is running"),
        "{text}"
    );
    // Esc and n cancel.
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.dialog.is_none());
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(proc_alive(pid));
    click_close(&mut app, 0);
    assert!(app.dialog.is_some());
    key(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
    assert!(app.dialog.is_none());
    assert_eq!(app.terminal.tabs.len(), 1);
    // Enter on the default button closes.
    click_close(&mut app, 0);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    let deadline = Instant::now() + WAIT;
    while proc_alive(pid) {
        assert!(Instant::now() < deadline, "closed terminal's shell alive");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// D296: an idle shell and an exited terminal close at once, with no question.
#[test]
fn x_closes_an_idle_shell_and_an_exited_terminal_at_once() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    leave(&mut app);
    draw(&mut app, 80, 24);
    click_plus(&mut app);
    assert_eq!(app.terminal.tabs.len(), 2);
    typ(&mut app, "exit 2\n");
    wait_status(&app, TermStatus::Exited(2));
    draw(&mut app, 80, 24);
    click_close(&mut app, 1);
    assert!(app.dialog.is_none());
    assert_eq!(app.terminal.tabs.len(), 1);
    // The idle shell (first tab), once it is up.
    let deadline = Instant::now() + WAIT;
    while !tab(&app).shell_in_foreground() {
        assert!(Instant::now() < deadline, "shell never in the foreground");
        std::thread::sleep(Duration::from_millis(10));
    }
    click_close(&mut app, 0);
    assert!(app.dialog.is_none());
    assert!(app.terminal.tabs.is_empty());
}

/// D296: the question at 80x24.
#[test]
fn render_close_terminal_dialog_80x24() {
    let (_d, _p, mut app, _) = app_with_file("fn main() {}\n");
    use_sh(&mut app);
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app, 80, 24);
    click_close(&mut app, 0);
    assert!(
        app.dialog.is_some(),
        "a running tab that cannot be inspected asks"
    );
    let t = draw(&mut app, 80, 24);
    insta::assert_snapshot!("render_close_terminal_dialog_80x24", t.backend());
}

#[test]
fn grow_and_shrink_step_the_panel_height() {
    let (_d, mut app, _) = term_app();
    // Grow / shrink change the height in 5 % steps within 10..=90 %.
    app.run_command("terminal.grow", CmdArgs::None);
    assert_eq!(app.terminal.height_percent, 45);
    for _ in 0..20 {
        app.run_command("terminal.grow", CmdArgs::None);
    }
    assert_eq!(app.terminal.height_percent, 90);
    for _ in 0..20 {
        app.run_command("terminal.shrink", CmdArgs::None);
    }
    assert_eq!(app.terminal.height_percent, 10);
}

#[test]
fn inactive_tab_titles_are_fresh_when_the_panel_is_shown_again() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    // Tab 1 changes its folder a moment later, while tab 2 is active and the panel is hidden
    // (its title is that folder's name, D-UI3-6).
    typ(
        &mut app,
        "sleep 0.3; mkdir late-dir; cd late-dir; echo moved\n",
    );
    crate::commands::terminal::new_terminal(&mut app);
    leave(&mut app);
    hide_panel(&mut app);
    assert!(!app.terminal.visible);
    let pid = app.terminal.tabs[0].pid().expect("a shell");
    let deadline = Instant::now() + WAIT;
    while !std::fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|d| d.ends_with("late-dir")) {
        assert!(Instant::now() < deadline, "folder never changed");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The loop saw the wake while hidden (no snapshot then).
    crate::commands::terminal::refresh(&mut app);
    ctrl_backtick(&mut app);
    let bar = panel_bar(&mut app);
    assert!(bar.contains(" >_ late-dir x "), "{bar}");
}

#[test]
fn an_exited_terminal_shows_the_banner_and_enter_restarts_it() {
    let (dir, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    // AC-14b: the shell starts in the project root.
    typ(&mut app, "pwd\n");
    let root = dir.path().canonicalize().unwrap();
    wait_text(&app, &root.display().to_string());
    let pid = tab(&app).pid().unwrap();
    typ(&mut app, "exit 3\n");
    wait_status(&app, TermStatus::Exited(3));
    let t = draw(&mut app, 80, 24);
    let text = frame_text(&t);
    let exited = crate::i18n::tf(
        crate::i18n::Lang::En,
        "terminal.exit_long",
        &[("code", &3), ("close_key", &"ctrl+w")],
    );
    assert!(text.contains(exited.trim()), "{text}");
    // The Vietnamese screen holds no English.
    app.settings.language = vr_config::UiLanguage::Vi;
    let text = frame_text(&draw(&mut app, 80, 24));
    assert!(
        text.contains("[tiến trình đã thoát 3] — Enter để chạy lại, ctrl+w để đóng"),
        "{text}"
    );
    assert!(
        !text.contains("to restart") && !text.contains("process exited"),
        "{text}"
    );
    app.settings.language = vr_config::UiLanguage::En;
    let t = draw(&mut app, 80, 24);
    let bar = row_text(&t, app.layout.terminal.y);
    assert!(bar.contains("[3]"), "exit marker in the tab bar: {bar}");
    // Other keys do nothing; Enter restarts in the same tab.
    typ(&mut app, "x");
    assert_eq!(tab(&app).status(), TermStatus::Exited(3));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert_eq!(tab(&app).status(), TermStatus::Running);
    assert_ne!(tab(&app).pid(), Some(pid));
    typ(&mut app, "exit\n");
    wait_status(&app, TermStatus::Exited(0));
    // ctrl+w closes the exited terminal.
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
}

// ---- quit guard (AC-14d) ---------------------------------------------------------------------

#[test]
fn quit_asks_while_terminals_run_and_quitting_kills_them() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    // A program running in the foreground (its own job's process group) ends with the shell:
    // the hangup reaches the terminal's foreground group too.
    let pid = tab(&app).pid().unwrap();
    typ(&mut app, "sleep 100\n");
    let child = {
        let deadline = Instant::now() + WAIT;
        loop {
            let kids = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
                .unwrap_or_default();
            if let Some(k) = kids.split_whitespace().next() {
                break k.parse::<u32>().unwrap();
            }
            assert!(Instant::now() < deadline, "sleep never started");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    leave(&mut app);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    let d = app.dialog.as_ref().expect("quit guard");
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("not a confirm dialog");
    };
    assert!(
        c.message.contains("1 terminal still running"),
        "{}",
        c.message
    );
    assert_eq!(c.buttons, ["Quit anyway", "Cancel"]);
    // Default Cancel.
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.dialog.is_none());
    assert!(!app.quit);
    // Quit anyway quits.
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.quit);
    crate::commands::terminal::shutdown(&mut app);
    assert!(app.terminal.tabs.is_empty());
    assert!(!proc_alive(pid), "shell {pid} survived the quit");
    let deadline = Instant::now() + WAIT;
    while proc_alive(child) {
        if Instant::now() > deadline {
            // Do not leave it behind for the next run, then fail.
            let _ = std::process::Command::new("kill")
                .arg(child.to_string())
                .status();
            panic!("foreground program {child} survived the quit");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn quit_guard_then_unsaved_files_still_ask() {
    let (_d, _p, mut app, _) = app_with_file("abc\n");
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    typ(&mut app, "x");
    ctrl_backtick(&mut app);
    leave(&mut app);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    // D199: one question covers the running terminal and the unsaved file.
    assert!(!app.quit);
    let d = app.dialog.as_ref().expect("one quit dialog");
    assert!(matches!(
        d.action,
        crate::commands::dialog::DialogAction::Quit
    ));
    let text = format!("{:?}", d.widget);
    assert!(
        text.contains("terminal still running") && text.contains("unsaved"),
        "{text}"
    );
    // Cancelling it and quitting again asks the same single question.
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    let d = app.dialog.as_ref().expect("quit question again");
    assert!(matches!(
        d.action,
        crate::commands::dialog::DialogAction::Quit
    ));
}

/// USER-13: the one quit question that names a running terminal starts on Cancel, so a single
/// Enter neither saves the files nor quits (which would end the terminal).
#[test]
fn quit_question_naming_a_running_terminal_starts_on_cancel() {
    let (_d, path, mut app, _) = app_with_file("abc\n");
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    typ(&mut app, "x");
    ctrl_backtick(&mut app);
    leave(&mut app);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    let text = format!(
        "{:?}",
        app.dialog.as_ref().expect("the quit question").widget
    );
    assert!(
        text.contains("terminal still running") && text.contains("unsaved"),
        "{text}"
    );
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.quit, "one Enter does not quit");
    assert!(app.dialog.is_none(), "Enter chose Cancel");
    assert!(
        app.docs.iter().any(|d| d.is_modified()),
        "the file stays unsaved"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "abc\n");
    assert!(!app.terminal.tabs.is_empty(), "the terminal is still there");
}

// ---- status bar, mouse -----------------------------------------------------------------------

#[test]
fn the_status_bar_shows_term_while_the_terminal_has_the_keys() {
    let (_d, _p, mut app, _) = app_with_file("abc\n");
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    ctrl_backtick(&mut app);
    let t = draw(&mut app, 80, 24);
    let status = row_text(&t, 23);
    assert!(status.starts_with(" TERM "), "{status}");
    leave(&mut app);
    let t = draw(&mut app, 80, 24);
    assert!(!row_text(&t, 23).starts_with(" TERM "));
}

#[test]
fn a_click_dismisses_a_notice_while_the_terminal_has_the_keys() {
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app.warn("something to read");
    let t = draw(&mut app, 80, 24);
    let notice = app.layout.notice;
    assert!(notice.height > 0);
    // Esc belongs to the program; the notice says how to dismiss it instead.
    let row = row_text(&t, notice.y);
    assert!(row.contains("something to read  (click)"), "{row}");
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: notice.x + 3,
        row: notice.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.notices.is_empty());
    // The keys stay with the terminal.
    assert_eq!(app.focus, Focus::Terminal);
}

#[test]
fn a_program_drag_released_outside_the_panel_still_gets_the_release() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    wait_text(&app, "$");
    typ(&mut app, "printf '\\033[?1002h\\033[?1006h'; cat -v\n");
    let deadline = Instant::now() + WAIT;
    while !tab(&app).grid_now().modes.mouse_reporting {
        assert!(Instant::now() < deadline, "mouse reporting never enabled");
        std::thread::sleep(Duration::from_millis(10));
    }
    let area = app.layout.terminal;
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    // Press on grid cell (row 1, col 2), drag up over the editor and release there.
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y + 2,
    ));
    app.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 2, 3));
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 2, 3));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    // The program sees the press, the drag and the release, clamped to its top row.
    let s = wait_text(&app, "[<0;3;1m");
    assert!(s.contains("[<0;3;2M") && s.contains("[<32;3;1M"), "{s}");
    // The editor did not take the release as a click of its own.
    assert_eq!(app.focus, Focus::Terminal);
    // A release vr-ide never sees (let go outside the window) does not keep the mouse: the
    // next press elsewhere and its drag belong to the editor.
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y + 2,
    ));
    let drag = mouse(MouseEventKind::Drag(MouseButton::Left), 32, 3);
    // Right of the welcome buttons, which a click at the left edge would reach.
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 30, 3));
    assert_eq!(app.focus, Focus::Editor);
    assert!(!crate::commands::terminal::handle_mouse(&mut app, &drag));
}

/// T23 (D211/D218): with the explorer shown, a right press on a terminal whose program asked
/// for the mouse still reaches the program as before; no explorer menu opens.
#[test]
fn a_right_click_in_a_mouse_program_is_forwarded_not_a_menu() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    app.explorer.visible = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    wait_text(&app, "$");
    typ(&mut app, "printf '\\033[?1000h\\033[?1006h'; cat -v\n");
    let deadline = Instant::now() + WAIT;
    while !tab(&app).grid_now().modes.mouse_reporting {
        assert!(Instant::now() < deadline, "mouse reporting never enabled");
        std::thread::sleep(Duration::from_millis(10));
    }
    let area = app.layout.terminal;
    for kind in [
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Up(MouseButton::Right),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column: area.x + 2,
            row: area.y + 2,
            modifiers: KeyModifiers::NONE,
        });
    }
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let s = wait_text(&app, "[<2;3;2m");
    assert!(s.contains("[<2;3;2M"), "{s}");
    assert!(app.explorer.menu.is_none());
    assert_eq!(app.focus, Focus::Terminal);
}

pub(crate) fn fake_tab(title: &str, status: TermStatus) -> TermTab {
    TermTab::fake(fake_grid(80, 9), title, status)
}

/// A real terminal in which `/bin/sh` printed `printf` (a printf format) and waits; returned
/// once its screen shows `until`.
pub(crate) fn printed_term(printf: &str, until: &str) -> vr_term::Terminal {
    let opts = vr_term::SpawnOptions {
        shell: PathBuf::from("/bin/sh"),
        args: vec![
            OsString::from("-c"),
            OsString::from(format!("printf '{printf}'; exec sleep 600")),
        ],
        cwd: PathBuf::from("/"),
        env: Vec::new(),
        cols: 80,
        rows: 9,
        scrollback: 100,
    };
    let t = vr_term::Terminal::spawn(opts, std::sync::Arc::new(|| {})).expect("spawn /bin/sh");
    let deadline = Instant::now() + WAIT;
    while !(0..9).any(|r| t.snapshot().row_text(r).contains(until)) {
        assert!(Instant::now() < deadline, "{until:?} never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
    t
}

/// [`fake_tab`] with a real emulator behind it showing the first two rows of [`fake_grid`],
/// so a selection can be made on it.
pub(crate) fn printed_tab(title: &str) -> TermTab {
    let mut t = fake_tab(title, TermStatus::Running);
    t.set_term(printed_term(
        "$ ls --color\\ndocs  src  README.md  run.sh\\n",
        "run.sh",
    ));
    t
}

#[test]
fn mouse_selection_copies_and_a_click_focuses() {
    let (_d, mut app, clip) = term_app();
    app.terminal.tabs.push(printed_tab("sh"));
    app.terminal.visible = true;
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    // Grid row 0 starts below the panel's tab bar.
    let y = area.y + 1;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        y,
    ));
    assert_eq!(app.focus, Focus::Terminal);
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 3,
        y + 1,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        area.x + 3,
        y + 1,
    ));
    assert_eq!(clip.contents().as_deref(), Some("ls --color\ndocs"));
    assert_eq!(clip.primary().as_deref(), Some("ls --color\ndocs"));
    // A click in the editor area (right of the welcome buttons) gives it the keys back.
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 30, 3));
    assert_eq!(app.focus, Focus::Editor);
}

/// A second click on the same cell selects its word, a third its line, each copied on its
/// release; a second click that comes too late, or on another cell, is a new single click.
#[test]
fn double_and_triple_click_select_a_word_and_a_line() {
    let (_d, mut app, mut clip) = term_app();
    app.terminal.tabs.push(printed_tab("sh"));
    app.terminal.visible = true;
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    // `README.md` on grid row 1 (below the tab bar).
    let (x, y) = (area.x + 13, area.y + 2);
    let t0 = Instant::now();
    let click = |app: &mut App, x: u16, ms: u64| {
        let kinds: [fn(MouseButton) -> MouseEventKind; 2] =
            [MouseEventKind::Down, MouseEventKind::Up];
        for kind in kinds {
            let ev = left(kind, x, y);
            app.handle_mouse_at(ev, t0 + Duration::from_millis(ms));
        }
    };
    click(&mut app, x, 0);
    assert_eq!(clip.contents(), None, "one click copies nothing");
    click(&mut app, x, 150);
    assert_eq!(clip.contents().as_deref(), Some("README.md"));
    click(&mut app, x, 300);
    assert_eq!(
        clip.contents().as_deref(),
        Some("docs  src  README.md  run.sh")
    );
    // A fourth click starts over: a single click, nothing new copied.
    clip.set("kept").unwrap();
    click(&mut app, x, 450);
    assert_eq!(clip.contents().as_deref(), Some("kept"));
    // Too slow for a double click.
    click(&mut app, x, 450 + 1000);
    assert_eq!(clip.contents().as_deref(), Some("kept"));
    // Another cell.
    click(&mut app, x + 1, 450 + 1100);
    assert_eq!(clip.contents().as_deref(), Some("kept"));
    assert_eq!(tab(&app).selection_text(), None);
}

/// Four tabs titled as Ubuntu's bash sets them (`user@host: dir`), the last one active.
fn long_title_app() -> App {
    let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
    for dir in ["alpha", "beta", "gamma", "delta"] {
        let title = format!("user@host-with-a-longer-name: ~/DEV/{dir}");
        app.terminal
            .tabs
            .push(fake_tab(&title, TermStatus::Running));
    }
    app.terminal.active = 3;
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app
}

#[test]
fn long_titles_keep_the_active_tab_the_hint_and_the_status_in_view() {
    let mut app = long_title_app();
    let t = draw(&mut app, 80, 24);
    let bar = row_text(&t, app.layout.terminal.y);
    // Every tab is told apart by the end of its title (the directory).
    for dir in ["alpha", "beta", "gamma", "delta"] {
        assert!(bar.contains(dir), "{dir} missing: {bar}");
    }
    assert!(bar.contains("ctrl+` hide"), "hint dropped: {bar}");
    let status = row_text(&t, 23);
    assert!(status.contains(" 4/4 · 80×9 "), "{status}");
    // A click on a label activates that tab (hit test matches the drawing).
    let col = bar.find("beta").map(|b| bar[..b].chars().count()).unwrap() as u16;
    let area = app.layout.terminal;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + col,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.terminal.active, 1);
    // At 40 columns the active tab stays in view with a marker for the hidden ones.
    app.terminal.active = 3;
    let t = draw(&mut app, 40, 12);
    let bar = row_text(&t, app.layout.terminal.y);
    assert!(bar.contains(" >_ ") && bar.contains("delta"), "{bar}");
    assert!(bar.contains("+"), "no marker for hidden tabs: {bar}");
    let status = row_text(&t, 11);
    assert!(status.contains("4/4"), "{status}");
}

// ---- rendering --------------------------------------------------------------------------------

/// A shell screen: a coloured `ls`, a wide character and Vietnamese text, a bold line.
pub(crate) fn fake_grid(cols: usize, rows: usize) -> Grid {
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
            row: 4,
            col: 2,
            shape: CursorShape::Beam,
            visible: true,
        },
        title: None,
        ..Grid::default()
    };
    let mut put = |row: usize, col: usize, text: &str, fg: TColor, flags: CellFlags| {
        let mut c = col;
        for ch in text.chars() {
            if c >= cols || row >= rows {
                return;
            }
            let wide = matches!(ch, '世' | '界');
            g.cells[row * cols + c] = Cell {
                ch: ch.to_string(),
                fg,
                bg: TColor::Default,
                flags: CellFlags { wide, ..flags },
            };
            if wide && c + 1 < cols {
                g.cells[row * cols + c + 1] = Cell {
                    ch: String::new(),
                    flags: CellFlags {
                        wide_spacer: true,
                        ..CellFlags::default()
                    },
                    ..Cell::default()
                };
                c += 1;
            }
            c += 1;
        }
    };
    let plain = CellFlags::default();
    let bold = CellFlags {
        bold: true,
        ..CellFlags::default()
    };
    put(0, 0, "$ ls --color", TColor::Default, plain);
    put(1, 0, "docs", TColor::Indexed(4), bold);
    put(1, 6, "src", TColor::Indexed(4), bold);
    put(1, 11, "README.md", TColor::Default, plain);
    put(1, 22, "run.sh", TColor::Indexed(2), bold);
    put(2, 0, "$ echo 'xin chào 世界'", TColor::Default, plain);
    put(3, 0, "xin chào 世界", TColor::Rgb(0xff, 0x9d, 0x3c), plain);
    put(4, 0, "$ ", TColor::Default, plain);
    g
}

/// Fake tabs only (nothing is spawned), under a fixed root so the frame is the same on every run.
pub(crate) fn snapshot_app() -> ((), App) {
    let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal
        .tabs
        .push(fake_tab("htop", TermStatus::Exited(0)));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    ((), app)
}

#[test]
fn render_terminal_panel() {
    for (w, h) in [(80, 24), (120, 40), (40, 12)] {
        let (_d, mut app) = snapshot_app();
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("render_terminal_panel_{w}x{h}"), t.backend());
    }
}

#[test]
fn render_exited_terminal() {
    let (_d, mut app) = snapshot_app();
    app.terminal.active = 1;
    let t = draw(&mut app, 80, 24);
    insta::assert_snapshot!("render_exited_terminal_80x24", t.backend());
}

#[test]
fn the_exited_banner_keeps_both_actions_at_40_columns() {
    let (_d, mut app) = snapshot_app();
    app.terminal.tabs[1] = fake_tab("htop", TermStatus::Exited(3));
    app.terminal.active = 1;
    let t = draw(&mut app, 40, 12);
    let area = app.layout.terminal;
    let banner = row_text(&t, area.y + area.height - 1);
    assert!(
        banner.contains("exited 3") && banner.contains("Enter") && banner.contains("ctrl+w"),
        "{banner}"
    );
    insta::assert_snapshot!("render_exited_terminal_40x12", t.backend());
}

#[test]
fn concealed_text_is_not_drawn() {
    {
        let (_d, mut app) = snapshot_app();
        let mut g = fake_grid(80, 9);
        for (i, ch) in "secret".chars().enumerate() {
            g.cells[5 * 80 + i] = Cell {
                ch: ch.to_string(),
                flags: CellFlags {
                    hidden: true,
                    ..CellFlags::default()
                },
                ..Cell::default()
            };
        }
        app.terminal.tabs[0] = TermTab::fake(g, "sh", TermStatus::Running);
        let t = draw(&mut app, 80, 24);
        let text = frame_text(&t);
        assert!(!text.contains("secret"), "{text}");
    }
}

#[test]
fn render_long_titles_80x24() {
    let mut app = long_title_app();
    let t = draw(&mut app, 80, 24);
    insta::assert_snapshot!("render_terminal_long_titles_80x24", t.backend());
}

/// D291: the palette's terminal commands, without New / Close Terminal.
#[test]
fn render_palette_terminal_commands_80x24() {
    let (mut app, _) = test_app(Path::new("/p"));
    app.run_command("app.palette", CmdArgs::None);
    typ(&mut app, "terminal:");
    let t = draw(&mut app, 80, 24);
    let screen = frame_text(&t);
    assert!(!screen.contains("New Terminal") && !screen.contains("Close Terminal"));
    insta::assert_snapshot!("render_palette_terminal_commands_80x24", t.backend());
}

#[test]
fn panel_cursor_shows_only_while_focused() {
    let (_d, mut app) = snapshot_app();
    let mut t = draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    t.backend_mut()
        .assert_cursor_position((area.x + 2, area.y + 1 + 4));
    assert_eq!(
        crate::commands::terminal::cursor_style(&app),
        Some(crossterm::cursor::SetCursorStyle::SteadyBar)
    );
    app.focus = Focus::Editor;
    draw(&mut app, 80, 24);
    assert_eq!(crate::commands::terminal::cursor_style(&app), None);
}

#[test]
fn panel_colours_follow_the_theme() {
    use crate::theme::Theme;
    use crate::ui::terminal_view::cell_style;
    use ratatui::style::{Color, Modifier};
    let synth = Theme::with_depth(crate::theme::ColorDepth::TrueColor);
    let p = synth.ansi_palette().copied();
    let red = Cell {
        ch: "x".into(),
        fg: TColor::Indexed(1),
        bg: TColor::Default,
        flags: CellFlags::default(),
    };
    let s = cell_style(&red, p.as_ref(), crate::theme::ColorDepth::TrueColor);
    assert_eq!(s.fg, Some(p.unwrap().colors[1]));
    assert_eq!(s.bg, Some(p.unwrap().bg));
    // No palette: Reset defaults and raw ANSI indices.
    let s = cell_style(&red, None, crate::theme::ColorDepth::TrueColor);
    assert_eq!(s.fg, Some(Color::Indexed(1)));
    assert_eq!(s.bg, Some(Color::Reset));
    // 256-colour and true-colour cells pass through.
    let cube = Cell {
        fg: TColor::Indexed(200),
        bg: TColor::Rgb(1, 2, 3),
        ..red.clone()
    };
    let s = cell_style(&cube, p.as_ref(), crate::theme::ColorDepth::TrueColor);
    assert_eq!(
        (s.fg, s.bg),
        (Some(Color::Indexed(200)), Some(Color::Rgb(1, 2, 3)))
    );
    // Inverse swaps the resolved colours; attributes map to modifiers.
    let inv = Cell {
        flags: CellFlags {
            inverse: true,
            bold: true,
            italic: true,
            underline: true,
            dim: true,
            ..CellFlags::default()
        },
        ..red.clone()
    };
    let s = cell_style(&inv, p.as_ref(), crate::theme::ColorDepth::TrueColor);
    assert_eq!(s.fg, Some(p.unwrap().bg));
    assert_eq!(s.bg, Some(p.unwrap().colors[1]));
    for m in [
        Modifier::BOLD,
        Modifier::ITALIC,
        Modifier::UNDERLINED,
        Modifier::DIM,
    ] {
        assert!(s.add_modifier.contains(m), "{m:?}");
    }
    // Without a palette inverse is left to the terminal.
    let s = cell_style(&inv, None, crate::theme::ColorDepth::TrueColor);
    assert!(s.add_modifier.contains(Modifier::REVERSED));
}

/// At 256 colours a program's true-colour cells are mapped to the nearest xterm index, as the
/// theme's own colours are; the child is told it may use true colour only when vr-ide can.
#[test]
fn truecolor_cells_follow_the_colour_depth() {
    use crate::theme::ColorDepth;
    use crate::ui::terminal_view::cell_style;
    use ratatui::style::Color;
    let cell = Cell {
        ch: "x".into(),
        fg: TColor::Rgb(255, 0, 0),
        bg: TColor::Rgb(1, 2, 3),
        flags: CellFlags::default(),
    };
    let s = cell_style(&cell, None, ColorDepth::TrueColor);
    assert_eq!(
        (s.fg, s.bg),
        (Some(Color::Rgb(255, 0, 0)), Some(Color::Rgb(1, 2, 3)))
    );
    let s = cell_style(&cell, None, ColorDepth::Indexed256);
    assert_eq!(s.fg, Some(ColorDepth::Indexed256.color(0xff0000)));
    assert!(matches!(s.fg, Some(Color::Indexed(_))), "{s:?}");
    assert!(matches!(s.bg, Some(Color::Indexed(_))), "{s:?}");
    assert_eq!(s.fg, Some(Color::Indexed(196)));

    let get = |env: &[(std::ffi::OsString, std::ffi::OsString)]| {
        env.iter()
            .rev()
            .find(|(k, _)| k == "COLORTERM")
            .map(|(_, v)| v.to_string_lossy().into_owned())
    };
    let user = vec![("VR_X".into(), "1".into())];
    let env = crate::commands::terminal::child_env(&user, ColorDepth::TrueColor);
    assert_eq!(get(&env).as_deref(), Some("truecolor"));
    assert!(env.contains(&user[0]));
    assert_eq!(
        get(&crate::commands::terminal::child_env(
            &user,
            ColorDepth::Indexed256
        )),
        None
    );
    // The user's own setting still wins.
    let own = vec![("COLORTERM".into(), "yes".into())];
    let env = crate::commands::terminal::child_env(&own, ColorDepth::TrueColor);
    assert_eq!(get(&env).as_deref(), Some("yes"));
}

/// A focused terminal always shows the way out in the status bar; the size gives way first.
#[test]
fn the_status_bar_names_the_way_out_before_the_size() {
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    for w in [30, 36, 40, 80] {
        let t = draw(&mut app, w, 12);
        let status = row_text(&t, 11);
        assert!(status.contains("ctrl+` hide"), "{w}: {status}");
        if w <= 36 {
            assert!(!status.contains('×'), "{w}: {status}");
        }
    }
}

/// A 90 % panel still leaves the editor a few rows on a screen that has them.
#[test]
fn a_tall_panel_leaves_the_editor_a_few_rows() {
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.terminal.height_percent = 90;
    for h in [12, 24, 40] {
        draw(&mut app, 80, h);
        assert!(app.layout.editor.height >= 3, "{h}: {:?}", app.layout);
    }
}

/// With no editor row (a tiny screen) the keys stay in the terminal, and the resource monitor
/// is not sampled for a welcome screen nobody can see.
#[test]
fn a_zero_row_editor_never_gets_the_keys_or_a_monitor() {
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    let t = draw(&mut app, 80, 7);
    assert_eq!(app.layout.editor.height, 0, "{:?}", app.layout);
    // No editor row to give the keys to: ctrl+` hides the panel (as everywhere, D280).
    let screen = frame_text(&t);
    assert!(screen.contains("ctrl+` hide"), "{screen}");
    let now = std::time::Instant::now();
    app.tick(now);
    assert!(!app.monitor.running());
    for enhanced in [false, true] {
        app.keyboard_enhanced = enhanced;
        app.terminal.visible = true;
        app.focus = Focus::Terminal;
        draw(&mut app, 80, 7);
        if enhanced {
            ctrl_backtick(&mut app);
        } else {
            nul(&mut app);
        }
        assert!(!app.terminal.visible, "kitty {enhanced}");
        assert_eq!(app.focus, Focus::Editor, "kitty {enhanced}");
    }
    app.keyboard_enhanced = false;
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    draw(&mut app, 80, 7);
    app.tick(now);
    assert!(!app.monitor.running());
    // A panel terminal tab does not hide the welcome (AC-W2): with editor rows the monitor runs.
    draw(&mut app, 80, 24);
    app.tick(now + std::time::Duration::from_secs(2));
    assert!(app.monitor.running());
}

/// terminal_pass_nul = true gives NUL to the program, and a click on the editor leaves the
/// terminal; with no editor row to click, NUL hides the panel so the keyboard can still leave.
#[test]
fn a_zero_row_editor_hides_the_panel_on_nul_even_with_pass_nul() {
    let (_d, mut app, _) = term_app();
    app.settings.terminal_pass_nul = true;
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    let t = draw(&mut app, 80, 7);
    assert_eq!(app.layout.editor.height, 0, "{:?}", app.layout);
    let screen = frame_text(&t);
    assert!(screen.contains("ctrl+` hide"), "{screen}");
    nul(&mut app);
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
    // With editor rows NUL goes to the program again.
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    draw(&mut app, 80, 24);
    nul(&mut app);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
}

/// T22: the find box on the project sits above the editor, never in a full-width side
/// column, so it cannot cover the terminal panel: the terminal keeps its cells and its keys
/// on a narrow screen, and showing the panel leaves the box open.
#[test]
fn the_find_box_never_covers_the_terminal() {
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    crate::commands::find::open_project(&mut app, false);
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    draw(&mut app, 30, 12);
    assert_eq!(app.layout.terminal.width, 30, "{:?}", app.layout);
    key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(app.focus, Focus::Terminal);
    assert!(app.search.visible, "the box stays open");

    // Hidden panel, open box: showing the panel gives it the keys and the box stays.
    let (_d, mut app, _) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    crate::commands::find::open_project(&mut app, false);
    draw(&mut app, 30, 12);
    app.keyboard_enhanced = true;
    ctrl_backtick(&mut app);
    assert!(app.terminal.visible && app.search.visible);
    assert_eq!(app.focus, Focus::Terminal);
    draw(&mut app, 30, 12);
    assert!(app.layout.terminal.width > 0, "{:?}", app.layout);
}

/// The fast poll is for programs that may still print; exited terminals do not need it.
#[test]
fn the_fast_poll_runs_only_while_a_terminal_is_running() {
    use crate::event_loop::poll_interval;
    let (_d, mut app, _) = term_app();
    let idle = poll_interval(&app);
    app.terminal.visible = true;
    assert_eq!(poll_interval(&app), idle);
    app.terminal
        .tabs
        .push(fake_tab("sh", TermStatus::Exited(0)));
    assert_eq!(poll_interval(&app), idle, "only exited terminals");
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    assert!(poll_interval(&app) < idle);
}

#[test]
fn a_new_terminal_starts_in_the_root_of_the_active_file() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let (a, b) = (base.join("rootA"), base.join("rootB"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("f.txt"), "x\n").unwrap();
    let (mut app, _) = test_app(&a);
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    app.add_root(&b).unwrap();
    app.open_path(&b.join("f.txt")).unwrap();
    draw(&mut app, 120, 30);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    typ(&mut app, "pwd\n");
    let screen = wait_screen(&app, "pwd output", |s| s.contains("/root"));
    assert!(screen.contains("rootB"), "{screen}");
    assert!(!screen.contains("rootA"), "{screen}");
}

/// T24 review: the close 'x' is drawn in the muted colour, apart from the title, so
/// " 1 tmux x " does not read as one word; the title keeps the tab's own colour.
#[test]
fn the_close_x_is_styled_apart_from_the_title() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    let t = draw(&mut app, 80, 24);
    let bar = crate::ui::terminal_view::tab_bar(&app, app.layout.terminal.width);
    let tab = &bar.tabs[0];
    let y = app.layout.terminal.y;
    let x0 = app.layout.terminal.x + tab.x;
    let close = x0 + tab.close.expect("its x is drawn");
    let buf = t.backend().buffer();
    assert_eq!(buf[(close, y)].symbol(), "x");
    assert_eq!(buf[(close - 1, y)].symbol(), " ", "a space before the x");
    let dim_fg = crate::theme::Theme::default().dim.fg;
    assert_eq!(buf[(close, y)].fg, dim_fg.unwrap(), "x in the muted colour");
    // The tab number keeps the active tab's colour, which is not the muted one.
    assert_ne!(buf[(x0 + 1, y)].fg, buf[(close, y)].fg, "title vs x");
    // Same background as the rest of the label.
    assert_eq!(buf[(close, y)].bg, buf[(x0 + 1, y)].bg);
}

/// FR-26 (AC-T1): cells a program leaves at the default colour, the unused rows and the right
/// margin all take the theme's terminal background (the editor's own surface).
#[test]
fn panel_default_background_is_the_terminal_token_() {
    use crate::theme::Theme;
    use ratatui::style::Color;
    {
        let (_d, mut app) = snapshot_app();
        let mut g = fake_grid(20, 3);
        g.cells[0] = Cell {
            ch: "$".into(),
            ..Cell::default()
        };
        app.terminal.tabs[0] = TermTab::fake(g, "sh", TermStatus::Running);
        let t = draw(&mut app, 80, 24);
        let theme = Theme::default();
        let editor_bg = theme.text.bg.unwrap_or(Color::Reset);
        let area = app.layout.terminal;
        let buf = t.backend().buffer();
        let (x0, y0) = (area.x, area.y + 1);
        let cell = |x: u16, y: u16| &buf[(x, y)];
        assert_eq!(cell(x0, y0).bg, theme.terminal_bg, "text cell");
        assert_eq!(cell(x0, y0).fg, theme.terminal_fg, "text colour");
        let (far_x, far_y) = (area.x + area.width - 1, area.y + area.height - 1);
        for (x, y, what) in [
            (x0 + 30, y0, "right margin"),
            (x0, y0 + 5, "rows below the last line"),
            (far_x, far_y, "far corner"),
        ] {
            assert_eq!(cell(x, y).bg, theme.terminal_bg, "{what}");
        }
        // The panel shares the sidebar's surface, a step darker than the editor.
        assert_eq!(theme.terminal_bg, theme.panel_bg);
        assert_ne!(theme.terminal_bg, editor_bg);
    }
}

/// D330: ctrl+n in a focused terminal opens a new terminal tab, like the '+'.
#[test]
fn ctrl_n_in_a_focused_terminal_opens_a_new_terminal() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    assert_eq!(app.focus, Focus::Terminal);
    key(&mut app, KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.terminal.active, 1);
    assert_eq!(app.focus, Focus::Terminal);
    assert!(app.dialog.is_none());
}

/// D330: ctrl+w closes an idle shell at once and asks while a program holds the terminal.
#[test]
fn ctrl_w_in_a_focused_terminal_closes_it_like_the_x() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    key(&mut app, KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert_eq!(app.terminal.tabs.len(), 2);
    let deadline = Instant::now() + WAIT;
    while !tab(&app).shell_in_foreground() {
        assert!(Instant::now() < deadline, "shell never in the foreground");
        std::thread::sleep(Duration::from_millis(10));
    }
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.dialog.is_none());
    assert_eq!(app.terminal.tabs.len(), 1);
    // Last tab: closes and hides the panel like the 'x'.
    let deadline = Instant::now() + WAIT;
    while !tab(&app).shell_in_foreground() {
        assert!(Instant::now() < deadline, "shell never in the foreground");
        std::thread::sleep(Duration::from_millis(10));
    }
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.terminal.tabs.is_empty());
    assert!(!app.terminal.visible);
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn ctrl_w_with_a_foreground_program_asks_first() {
    let (_d, mut app, _) = term_app();
    start_cat(&mut app);
    let id = tab(&app).id();
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    let d = app.dialog.as_ref().expect("the question");
    assert!(matches!(
        d.action,
        crate::commands::dialog::DialogAction::CloseTerminal(i) if i == id
    ));
    assert_eq!(app.terminal.tabs.len(), 1);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(app.terminal.tabs.len(), 1, "Esc cancels");
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.terminal.tabs.is_empty());
}

/// D330: outside a terminal ctrl+n and ctrl+w keep their commands.
#[test]
fn ctrl_n_and_ctrl_w_outside_a_terminal_are_unchanged() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.keymap.keys_for("file.close").len(), 1);
    key(&mut app, KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert!(app.terminal.tabs.is_empty());
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.terminal.tabs.is_empty());
}

/// FR-1 C2: a super chord typed into a focused terminal reaches neither the program nor the
/// editor (no terminal encoding exists for it; forwarding the plain letter types it).
#[test]
fn super_chords_are_not_forwarded_to_the_terminal() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    assert_eq!(app.focus, Focus::Terminal);
    // Typed only once the shell is ready, so its prompt cannot land inside the output.
    wait_text(&app, "$");
    // The arithmetic tells the output (`<2AZ>`) from the echoed command line (`<$((1+1))AZ>`).
    typ(&mut app, "echo \"<$((1+1))A");
    for c in ['b', 'c', 'v'] {
        key(&mut app, KeyCode::Char(c), KeyModifiers::SUPER);
    }
    key(&mut app, KeyCode::Enter, KeyModifiers::SUPER);
    typ(&mut app, "Z>\"; echo vr-$((6*7))\n");
    let screen = wait_text(&app, "vr-42");
    assert!(screen.contains("<2AZ>"), "{screen}");
    for forwarded in ["Ab", "Ac", "Av"] {
        assert!(!screen.contains(forwarded), "{forwarded}: {screen}");
    }
    crate::commands::terminal::shutdown(&mut app);
}

// ---- bottom panel top divider (FU-TDIV) ----------------------------------------------------

/// The bottom panel draws a divider row above its tab bar, taken from the panel's rows: the
/// editor keeps its rows and the PTY gets the grid under the tab bar.
#[test]
fn bottom_panel_has_a_top_divider() {
    for (w, h) in [(80u16, 24u16), (120, 40)] {
        let (_d, mut app) = snapshot_app();
        let t = draw(&mut app, w, h);
        let l = app.layout;
        assert_eq!(l.terminal_top.height, 1, "{w}x{h}");
        assert_eq!(l.terminal_top.y + 1, l.terminal.y, "{w}x{h}");
        assert_eq!(l.terminal_top.width, l.terminal.width, "{w}x{h}");
        assert_eq!(l.editor.y + l.editor.height, l.terminal_top.y, "{w}x{h}");
        assert_eq!(l.terminal.y + l.terminal.height, l.status.y, "{w}x{h}");
        let row: Vec<char> = row_text(&t, l.terminal_top.y).chars().collect();
        // The divider row is the gap between the panels: blank, the window's background.
        assert_eq!(row[usize::from(l.terminal_top.x)], ' ', "{w}x{h}");
        assert_eq!(
            row[usize::from(l.terminal_top.x + l.terminal_top.width - 1)],
            ' '
        );
        assert_eq!(l.terminal_sep.width, 0);
    }
}

/// A panel that fills the whole editor area needs no divider.
#[test]
fn bottom_panel_filling_the_editor_has_no_divider() {
    let mut l = crate::ui::layout::compute(
        ratatui::layout::Rect::new(0, 0, 40, 6),
        0,
        crate::ui::layout::Side::None,
    );
    crate::ui::layout::place_terminal(&mut l, 6, 90);
    assert_eq!(l.terminal_top.height, 0);
    assert_eq!(l.terminal.height, l.editor.height + l.terminal.height);
}

/// Dragging the divider resizes the panel like the tab bar's empty part does.
#[test]
fn bottom_divider_is_a_drag_handle() {
    let (_d, mut app) = snapshot_app();
    draw(&mut app, 80, 24);
    let top = app.layout.terminal_top;
    let before = app.terminal.height_percent;
    let ev = |kind, row| crossterm::event::MouseEvent {
        kind,
        column: 5,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    };
    use crossterm::event::{MouseButton as MB, MouseEventKind as MK};
    app.handle_mouse(ev(MK::Down(MB::Left), top.y));
    app.handle_mouse(ev(MK::Drag(MB::Left), top.y - 3));
    app.handle_mouse(ev(MK::Up(MB::Left), top.y - 3));
    assert!(app.terminal.height_percent > before);
    draw(&mut app, 80, 24);
    assert_eq!(app.layout.terminal_top.y, top.y - 3);
}

fn ctrl_shift_c(app: &mut App) {
    key(
        app,
        KeyCode::Char('C'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
}

#[test]
fn ctrl_shift_c_copies_the_selection_and_never_reaches_the_program() {
    let (_d, mut app, clip) = term_app();
    app.keyboard_enhanced = true;
    app.terminal.tabs.push(printed_tab("sh"));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    draw(&mut app, 80, 24);
    let t = &mut app.terminal.tabs[0];
    t.select_start(vr_term::SelectionKind::Simple, 0, 2);
    t.select_to(1, 3);
    ctrl_shift_c(&mut app);
    assert_eq!(clip.contents().as_deref(), Some("ls --color\ndocs"));
    assert_eq!(
        tab(&app).selection_text().as_deref(),
        Some("ls --color\ndocs"),
        "the selection stays"
    );
}

#[test]
fn ctrl_shift_c_without_a_selection_says_so_and_copies_nothing() {
    let (_d, mut app, clip) = term_app();
    app.keyboard_enhanced = true;
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    draw(&mut app, 80, 24);
    ctrl_shift_c(&mut app);
    assert_eq!(clip.contents(), None);
    assert!(
        app.notices
            .iter()
            .any(|n| n.text == app.t("terminal.nothing_to_copy")),
        "{:?}",
        app.notices
    );
}

// ---- editor-strip terminals (D1) ------------------------------------------------------------

const CONN: ConnId = ConnId([1; 16]);

/// The place of [`CONN`] while it is connected.
const CONN_PLACE: PlaceId = PlaceId(7);

/// A fake editor-strip terminal of [`CONN`] named `name`, opened as an SSH tab opens (full
/// screen with the keys).
pub(crate) fn open_ssh(app: &mut App, name: &str, status: TermStatus) -> TermId {
    // The remote title is never shown for an editor-strip tab (SEC-S2-24).
    let tab = fake_tab("remote-title", status);
    term::open_editor_tab(app, tab, CONN, CONN_PLACE, name)
}

/// One open document and one running panel tab (fake), the panel hidden, keys in the editor.
fn strip_app() -> (tempfile::TempDir, App) {
    let (d, _, mut app, _) = crate::app_tests::app_with_file("one\n");
    app.keyboard_enhanced = true;
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    (d, app)
}

/// Leaves full screen with f11: the SSH tab keeps the keys in the strip.
fn f11(app: &mut App) {
    key(app, KeyCode::F(11), KeyModifiers::NONE);
}

/// The strip row of the last drawn frame.
fn strip_row(app: &mut App) -> String {
    let t = draw(app, 80, 24);
    row_text(&t, app.layout.tabs.y)
}

/// The failure cases of the panel walks: an editor-strip terminal is not in the panel's tab
/// bar, its f8 cycle, the quit count, the kept terminals or the session's terminal folders.
#[test]
fn an_editor_strip_terminal_is_skipped_by_every_panel_walk() {
    let (_d, mut app) = strip_app();
    let quit_before = term::running_message(&app);
    let folders_before = crate::session::snapshot(&app).terminal.folders.len();
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert_eq!(app.terminal.editor.len(), 2);
    assert_eq!(app.terminal.tabs.len(), 1);
    // The bar of full screen (an SSH tab is in it now) lists every terminal tab (AC-TM3); the
    // panel's bar is checked below, out of full screen.
    let bar = crate::ui::terminal_view::tab_bar(&app, 80);
    assert_eq!(bar.tabs.len(), 3);
    // Quit count.
    assert_eq!(app.terminal.running(), 1);
    assert_eq!(term::running_message(&app), quit_before);
    // Kept terminals and the session.
    assert_eq!(crate::session::kept_terminals(&app), [0]);
    assert_eq!(
        crate::session::snapshot(&app).terminal.folders.len(),
        folders_before
    );
    // f8 cycle in the panel: one tab, the editor tabs never reached.
    f11(&mut app);
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    // Panel bar: the panel tab only.
    let bar = crate::ui::terminal_view::tab_bar(&app, 80);
    assert_eq!(bar.tabs.len(), 1);
    let shown = app.editor_term;
    app.run_command("terminal.next", CmdArgs::None);
    assert_eq!(app.terminal.active, 0);
    app.run_command("terminal.prev", CmdArgs::None);
    assert_eq!(app.terminal.active, 0);
    assert_eq!(app.editor_term, shown);
}

/// S6-b, S6-c: ` >_ <name> x`, `(2)` for the second tab of a connection, the name cut to 16
/// cells with `…`; the label, hit and close positions match what is drawn.
#[test]
fn strip_labels_hit_and_close_line_up_with_long_names() {
    let (_d, mut app) = strip_app();
    open_ssh(&mut app, "customer-portal-production", TermStatus::Running);
    let second = open_ssh(&mut app, "customer-portal-production", TermStatus::Running);
    f11(&mut app);
    assert_eq!(app.editor_term, Some(second));
    assert_eq!(app.focus, Focus::Editor);
    let row = strip_row(&mut app);
    assert!(
        row.contains(" a.txt x  >_ customer-portal… x  >_ customer-portal… (2) x "),
        "{row}"
    );
    assert!(!row.contains("remote-title"), "{row}");
    let bar = app.layout.tabs;
    for i in 1..3 {
        let x = crate::ui::tabs::close_offset(&app, i, bar.width).expect("x drawn");
        let t = draw(&mut app, 80, 24);
        let cell = t.backend().buffer()[(bar.x + x, bar.y)]
            .symbol()
            .to_string();
        assert_eq!(cell, "x", "entry {i}");
        assert_eq!(
            crate::ui::tabs::hit_part(&app, x, bar.width),
            Some(crate::ui::tabs::Part::Close(i))
        );
        assert_eq!(
            crate::ui::tabs::hit_part(&app, x - 1, bar.width),
            Some(crate::ui::tabs::Part::Label(i))
        );
    }
    // The entry after the last label hits nothing.
    let (_, start, w) = *crate::ui::tabs::positions(&app, bar.width).last().unwrap();
    assert_eq!(crate::ui::tabs::hit(&app, start + w, bar.width), None);
}

/// Row `y` as it reads on screen: the cell hidden behind a wide character is skipped.
fn screen_row(t: &Terminal<TestBackend>, y: u16) -> String {
    let buf = t.backend().buffer();
    let mut out = String::new();
    let mut x = 0;
    while x < buf.area.width {
        let symbol = buf[(x, y)].symbol();
        out.push_str(symbol);
        x += u16::try_from(ratatui::text::Span::raw(symbol).width().max(1)).unwrap();
    }
    out
}

/// S6-b, S6-c with wide names: a CJK name is cut to 16 cells (`…` on the 16th) and an emoji
/// name to 15 when the next character would cross the 16th; each label's start, its `x` and
/// the cell before the `x` hit the right entry and part.
#[test]
fn strip_labels_hit_and_close_line_up_with_wide_names() {
    let (_d, mut app) = strip_app();
    let cjk = "生产服务器-客户门户-主机";
    open_ssh(&mut app, cjk, TermStatus::Running);
    open_ssh(&mut app, cjk, TermStatus::Running);
    term::open_editor_tab(
        &mut app,
        fake_tab("remote-title", TermStatus::Running),
        ConnId([2; 16]),
        CONN_PLACE,
        "deploy🚀🚀🚀🚀🚀🚀🚀",
    );
    f11(&mut app);
    let t = draw(&mut app, 120, 24);
    let bar = app.layout.tabs;
    let row = screen_row(&t, bar.y);
    let want = concat!(
        " a.txt x  >_ 生产服务器-客户… x ",
        " >_ 生产服务器-客户… (2) x  >_ deploy🚀🚀🚀🚀… x ",
    );
    assert!(row.contains(want), "{row}");
    let positions = crate::ui::tabs::positions(&app, bar.width);
    // ` >_ ` + the cut name + ` x `, and ` (2)` on the second tab of the connection.
    let widths: Vec<u16> = positions[1..].iter().map(|p| p.2).collect();
    assert_eq!(widths, [4 + 16 + 3, 4 + 16 + 4 + 3, 4 + 15 + 3]);
    for (i, start, w) in positions.iter().copied().skip(1) {
        assert_eq!(
            crate::ui::tabs::hit_part(&app, start, bar.width),
            Some(crate::ui::tabs::Part::Label(i)),
            "start of entry {i}"
        );
        assert_eq!(
            crate::ui::tabs::hit(&app, start - 1, bar.width),
            Some(i - 1),
            "cell before entry {i}"
        );
        let x = crate::ui::tabs::close_offset(&app, i, bar.width).expect("x drawn");
        assert_eq!(x, start + w - 2, "entry {i}: ` x ` ends the label");
        let cell = t.backend().buffer()[(bar.x + x, bar.y)]
            .symbol()
            .to_string();
        assert_eq!(cell, "x", "entry {i}");
        assert_eq!(
            crate::ui::tabs::hit_part(&app, x, bar.width),
            Some(crate::ui::tabs::Part::Close(i))
        );
        assert_eq!(
            crate::ui::tabs::hit_part(&app, x - 1, bar.width),
            Some(crate::ui::tabs::Part::Label(i))
        );
    }
}

/// At 60 columns, an SSH tab the bar's right edge cuts to 1–3 cells is not drawn as a sliver:
/// the bar ends before it, blank and hitting nothing. Cut to 4 cells it is drawn, with no `x`.
#[test]
fn a_strip_entry_cut_to_a_sliver_at_60_columns_is_left_out() {
    const NAME: &str = "abcdefghijklmnop";
    for left in 1..=4u16 {
        let (_d, mut app) = strip_app();
        draw(&mut app, 60, 24);
        let width = app.layout.tabs.width;
        let doc = crate::ui::tabs::positions(&app, width)[0].2;
        // Full labels (` >_ <name> x `, 8 to 23 cells) fill all but `left` cells.
        let mut fill = width - doc - left;
        let mut lens = Vec::new();
        while fill > 23 + 8 {
            lens.push(16);
            fill -= 23;
        }
        if fill > 23 {
            lens.push(1);
            fill -= 8;
        }
        lens.push(usize::from(fill - 7));
        for (k, len) in lens.iter().enumerate() {
            let conn = ConnId([10 + u8::try_from(k).unwrap(); 16]);
            let tab = fake_tab("remote-title", TermStatus::Running);
            term::open_editor_tab(&mut app, tab, conn, CONN_PLACE, &NAME[..*len]);
        }
        open_ssh(&mut app, "web-prod", TermStatus::Running);
        app.set_active(0);
        let t = draw(&mut app, 60, 24);
        let bar = app.layout.tabs;
        let last = app.docs.len() + app.terminal.editor.len() - 1;
        let positions = crate::ui::tabs::positions(&app, bar.width);
        let row = row_text(&t, bar.y);
        let tail: String = (bar.x + bar.width - left..bar.x + bar.width)
            .map(|x| t.backend().buffer()[(x, bar.y)].symbol().to_string())
            .collect();
        if left < 4 {
            assert!(positions.iter().all(|p| p.0 != last), "{left}: {row}");
            assert_eq!(tail.trim(), "", "{left}: {row}");
            assert_eq!(crate::ui::tabs::hit(&app, bar.width - 1, bar.width), None);
        } else {
            assert_eq!(*positions.last().unwrap(), (last, bar.width - 4, 4));
            assert_eq!(tail, " >_ ", "{row}");
            assert_eq!(crate::ui::tabs::close_offset(&app, last, bar.width), None);
        }
    }
}

/// SEC-S2-24: an editor-strip terminal is a server PTY, so nothing about its program is read
/// from this machine, even when its group id names a local process (here a real local `cat`
/// stands for the server's group id) and even when the opener passed LOCAL as its place: no
/// foreground program or group, nothing handed over by a reload, the close question names no
/// local program and carries the tab's id, and a paste keeps the server terminal's cap.
#[test]
fn an_ssh_tab_never_reads_this_machine_for_its_program() {
    for place in [CONN_PLACE, PlaceId::LOCAL] {
        let (_d, mut app, _) = term_app();
        start_cat(&mut app);
        assert_eq!(tab(&app).foreground_name().as_deref(), Some("cat"));
        let moved = app.terminal.tabs.remove(0);
        let id = term::open_editor_tab(&mut app, moved, CONN, place, "web-prod");
        let ssh = &app.terminal.editor[0];
        assert!(ssh.is_remote(), "{place:?}");
        assert_eq!(ssh.foreground_name(), None, "{place:?}: local /proc read");
        assert_eq!(ssh.foreground_pgid(), None, "{place:?}");
        assert_eq!(
            crate::reload::foreground_command(ssh),
            crate::reload::Foreground::Idle,
            "{place:?}: a server program is never read nor run again"
        );
        if place == CONN_PLACE {
            assert_eq!(app.tab_place(ssh), CONN_PLACE, "the connection's place");
        }

        // A paste over the server cap is refused, as for any server PTY.
        let big = "a".repeat(term::REMOTE_PASTE_MAX + 1);
        term::paste(&mut app, &big);
        let kib = term::REMOTE_PASTE_MAX / 1024;
        let refused = app.tf("remote_term.paste_too_big", &[("kib", &kib)]);
        assert!(
            app.notices.iter().any(|n| n.text == refused),
            "{place:?}: paste not capped"
        );

        // The close question: "A program", never the local name; Close ends that tab by id.
        term::close_editor_asking(&mut app, 0);
        let action = app.dialog.as_ref().map(|d| d.action.clone());
        assert!(
            matches!(action, Some(crate::commands::dialog::DialogAction::CloseTerminal(i)) if i == id),
            "{action:?}"
        );
        let text = frame_text(&draw(&mut app, 80, 24));
        assert!(
            text.contains("Close terminal?")
                && text.contains("A program is running")
                && !text.contains("cat is running"),
            "{place:?}: {text}"
        );
        key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.terminal.editor.is_empty(), "{place:?}");
        term::shutdown(&mut app);
    }
}

/// A lost connection is marked after the name (S6-b).
#[test]
fn a_lost_ssh_tab_is_marked_in_the_strip() {
    let (_d, mut app) = strip_app();
    open_ssh(&mut app, "web-prod", TermStatus::ConnectionLost);
    f11(&mut app);
    let row = strip_row(&mut app);
    let lost = app.t("remote_term.tab_lost").to_string();
    assert!(row.contains(&format!(">_ web-prod{lost} x")), "{row}");
}

/// A click on an SSH tab's label shows its grid in the editor area with the keys; a click on
/// the document's label gives the document back.
#[test]
fn a_strip_click_shows_the_terminal_grid_in_the_editor_area() {
    let (_d, mut app) = strip_app();
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    // The document first.
    app.set_active(0);
    assert_eq!(app.editor_term, None);
    let t = draw(&mut app, 80, 24);
    assert!(!frame_text(&t).contains("$ ls --color"));
    let bar = app.layout.tabs;
    let (_, x, _) = crate::ui::tabs::positions(&app, bar.width)[1];
    click(&mut app, bar.x + x + 2, bar.y);
    assert_eq!(app.editor_term, Some(app.terminal.editor[0].id()));
    assert_eq!(app.focus, Focus::Editor);
    assert!(term::editor_has_keys(&app));
    let t = draw(&mut app, 80, 24);
    let area = app.layout.editor;
    assert!(
        row_text(&t, area.y)[usize::from(area.x)..].starts_with("$ ls --color"),
        "{}",
        frame_text(&t)
    );
    // A click in the editor area keeps the terminal and never moves the document's cursor.
    let head = app.docs[0].buffer.selection().primary().head;
    click(&mut app, area.x + 3, area.y + 2);
    assert!(term::editor_has_keys(&app));
    assert_eq!(app.docs[0].buffer.selection().primary().head, head);
    // The document's label.
    let (_, x, _) = crate::ui::tabs::positions(&app, bar.width)[0];
    click(&mut app, bar.x + x + 2, bar.y);
    assert_eq!(app.editor_term, None);
    assert!(!term::editor_has_keys(&app));
}

/// S6-d: f9 from the editor steps into the SSH tab and gives it the keys; there f9 is the
/// remote program's, so it stays.
#[test]
fn f9_steps_from_a_document_into_an_ssh_tab() {
    let (_d, mut app) = strip_app();
    let id = open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    app.set_active(0);
    key(&mut app, KeyCode::F(9), KeyModifiers::NONE);
    assert_eq!(app.editor_term, Some(id));
    assert!(term::editor_has_keys(&app));
    key(&mut app, KeyCode::F(9), KeyModifiers::NONE);
    assert_eq!(app.editor_term, Some(id), "f9 went to the program");
    // From the explorer f9 steps the strip again: SSH tab → document (wrapping).
    app.focus = Focus::Explorer;
    app.explorer.visible = true;
    key(&mut app, KeyCode::F(9), KeyModifiers::NONE);
    assert_eq!(app.editor_term, None);
    assert_eq!(app.active, 0);
}

/// Typed keys and a paste go to the SSH tab with the keys, never into the document under it;
/// ctrl+n opens no local shell there.
#[test]
fn keys_in_an_ssh_tab_never_reach_the_document_or_open_a_local_shell() {
    let (_d, mut app) = strip_app();
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    let text = app.docs[0].buffer.text().to_string();
    typ(&mut app, "abc\n");
    app.handle_paste("pasted");
    assert_eq!(app.docs[0].buffer.text().to_string(), text);
    key(&mut app, KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert_eq!(app.terminal.tabs.len(), 1);
    assert_eq!(app.terminal.editor.len(), 1);
}

/// D-SSH2-36: in the editor-area grid of an SSH tab (not full screen) a drag selects and copies,
/// ctrl+shift+c copies the same text, the selection is drawn there; a press in the panel makes
/// the next drag the panel grid's, and each terminal keeps its own selection.
#[test]
fn a_drag_in_the_editor_area_grid_selects_and_copies() {
    let (_d, _, mut app, mut clip) = app_with_file("one\n");
    app.keyboard_enhanced = true;
    app.terminal.tabs.push(printed_tab("sh"));
    term::open_editor_tab(
        &mut app,
        printed_tab("remote-title"),
        CONN,
        CONN_PLACE,
        "web-prod",
    );
    f11(&mut app);
    draw(&mut app, 80, 24);
    let area = app.layout.editor;
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x + 2,
        area.y,
    ));
    assert!(term::editor_has_keys(&app));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 3,
        area.y + 1,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        area.x + 3,
        area.y + 1,
    ));
    assert_eq!(clip.contents().as_deref(), Some("ls --color\ndocs"));
    assert_eq!(app.terminal.tabs[0].selection_text(), None);
    // The selection is drawn on the editor-area grid: a selected cell's background differs from
    // an unselected one's on the same grid.
    let t = draw(&mut app, 80, 24);
    let buf = t.backend().buffer();
    let bg = |x: u16, y: u16| buf[(x, y)].bg;
    assert_ne!(bg(area.x + 2, area.y), bg(area.x + 6, area.y + 3));
    assert_eq!(bg(area.x + 2, area.y), bg(area.x + 1, area.y + 1));
    clip.set("other").unwrap();
    key(
        &mut app,
        KeyCode::Char('C'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(clip.contents().as_deref(), Some("ls --color\ndocs"));
    assert_eq!(app.docs[0].buffer.text().to_string(), "one\n");

    // A press in the panel's grid: the drag that follows selects there.
    app.terminal.visible = true;
    draw(&mut app, 80, 24);
    let p = app.layout.terminal;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        p.x + 2,
        p.y + 1,
    ));
    assert_eq!(app.focus, Focus::Terminal);
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        p.x + 3,
        p.y + 1,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        p.x + 3,
        p.y + 1,
    ));
    assert_eq!(clip.contents().as_deref(), Some("ls"));
    assert_eq!(app.terminal.tabs[0].selection_text().as_deref(), Some("ls"));
    assert_eq!(
        app.terminal.editor[0].selection_text().as_deref(),
        Some("ls --color\ndocs")
    );
}

/// SEC-S2-25: while an SSH tab is shown in the editor area, commands (also from the palette)
/// act on its connection's place, never on LOCAL or the document under it, even once that
/// place is gone.
#[test]
fn an_ssh_tab_shown_is_the_place_commands_act_on() {
    let (_d, mut app) = strip_app();
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    assert_eq!(app.active_place(), CONN_PLACE);
    // CONN_PLACE is not in `places` here (a gone place): it is never kept as the last one.
    app.note_active_place();
    assert!(app.places.has(app.places.last), "{:?}", app.places.last);
    f11(&mut app);
    assert_eq!(app.active_place(), CONN_PLACE);
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.palette.is_some());
    assert_eq!(app.active_place(), CONN_PLACE);
    assert!(!app.place_allows(crate::place_table::LOCAL_FOLDER));
    app.palette = None;
    // The document again: its own place.
    app.set_active(0);
    assert_eq!(app.active_place(), PlaceId::LOCAL);
}

/// ctrl+w in an SSH tab closes that tab only (an exited one at once); the strip shows the
/// neighbour, then the document.
#[test]
fn ctrl_w_in_an_ssh_tab_closes_that_tab_only() {
    let (_d, mut app) = strip_app();
    let a = open_ssh(&mut app, "web-prod", TermStatus::Exited(0));
    let b = open_ssh(&mut app, "web-prod", TermStatus::Exited(0));
    f11(&mut app);
    assert_eq!(app.editor_term, Some(b));
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(app.terminal.editor.len(), 1);
    assert_eq!(app.editor_term, Some(a));
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.terminal.tabs.len(), 1);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.terminal.editor.is_empty());
    assert_eq!(app.editor_term, None);
    assert_eq!(app.docs.len(), 1);
}

/// The 'x' of a running SSH tab asks first; Close closes that tab by its id (no pid needed).
#[test]
fn the_close_question_of_an_ssh_tab_closes_it_by_id() {
    let (_d, mut app) = strip_app();
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    let id = app.terminal.editor[0].id();
    term::close_editor_asking(&mut app, 0);
    let d = app.dialog.as_ref().expect("a running program asks");
    assert!(matches!(
        d.action,
        crate::commands::dialog::DialogAction::CloseTerminal(i) if i == id
    ));
    term::answer_close(&mut app, id);
    assert!(app.terminal.editor.is_empty());
    assert_eq!(app.terminal.tabs.len(), 1, "the panel tab stays");
    assert_eq!(app.editor_term, None);
}

/// A workspace switch closes each editor-strip terminal once; a later close of the same id
/// finds nothing. Quitting ends both lists.
#[test]
fn close_all_and_shutdown_end_each_editor_strip_terminal_once() {
    let (_d, mut app) = strip_app();
    let a = open_ssh(&mut app, "web-prod", TermStatus::Running);
    open_ssh(&mut app, "db", TermStatus::Running);
    app.close_sessions();
    assert!(app.terminal.editor.is_empty() && app.terminal.tabs.is_empty());
    assert_eq!(app.editor_term, None);
    assert!(!term::close_by_id(&mut app, a), "already closed");
    assert!(!app.terminal.full);

    let (_d2, mut app) = strip_app();
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    term::shutdown(&mut app);
    assert!(app.terminal.editor.is_empty() && app.terminal.tabs.is_empty());
    assert_eq!(app.editor_term, None);
}

// ---- SSH tab views (S6-a, S6-b, D-SSH2-36) ---------------------------------------------------

/// Saved connection [`CONN`] named `name` on `user@host:port`, in `state`.
fn register(
    app: &mut App,
    name: &str,
    (user, host, port): (&str, &str, u16),
    state: crate::ssh_conn::model::ConnState,
) {
    let entry = crate::ssh_conn::model::SavedConnection {
        id: CONN,
        name: name.into(),
        host: host.into(),
        port,
        user: Some(user.into()),
        auth: crate::ssh_conn::model::AuthKind::Default,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    };
    app.ssh.registry.set_entries(vec![entry]);
    app.ssh.registry.get_mut(&CONN).unwrap().state = state;
}

fn connected() -> crate::ssh_conn::model::ConnState {
    crate::ssh_conn::model::ConnState::Connected { place: CONN_PLACE }
}

/// The full-screen status row at 80×24.
fn full_row(app: &mut App) -> String {
    let t = draw(app, 80, 24);
    row_text(&t, 23)
}

/// S6-a, SEC-S2-24: the status row and the strip label of an SSH tab come from the saved fields
/// only: the OSC 0 title the server set shows nowhere; `:port` only when it is not 22; a long
/// name is kept whole while `user@host` is cut, keeping its end.
#[test]
fn an_ssh_tabs_status_row_and_label_come_from_saved_fields_only() {
    let (_d, mut app) = strip_app();
    register(
        &mut app,
        "web-prod",
        ("deploy", "host.example", 22),
        connected(),
    );
    let id = open_ssh(&mut app, "web-prod", TermStatus::Running);
    let k = app.terminal.editor_index(id).unwrap();
    app.terminal.editor[k].grid.title = Some("evil-osc-title".into());
    let row = full_row(&mut app);
    assert!(
        row.starts_with(" SSH  web-prod  deploy@host.example "),
        "{row:?}"
    );
    assert!(row.trim_end().ends_with("f11 exit"), "{row:?}");
    assert!(
        !row.contains("evil") && !row.contains("remote-title"),
        "{row:?}"
    );

    register(
        &mut app,
        "web-prod",
        ("deploy", "host.example", 2222),
        connected(),
    );
    let row = full_row(&mut app);
    assert!(row.contains("  deploy@host.example:2222 "), "{row:?}");

    let long = "customer-portal-production-eu1";
    let host = "very-long-hostname.internal.example.com";
    register(&mut app, long, ("deploy", host, 22), connected());
    open_ssh(&mut app, long, TermStatus::Running);
    let row = full_row(&mut app);
    assert!(row.starts_with(&format!(" SSH  {long}  …")), "{row:?}");
    assert!(row.contains("example.com "), "{row:?}");
    assert!(row.trim_end().ends_with("f11 exit"), "{row:?}");

    f11(&mut app);
    let strip = strip_row(&mut app);
    assert!(strip.contains(">_ web-prod x"), "{strip:?}");
    assert!(strip.contains(">_ customer-portal… (2) x"), "{strip:?}");
    assert!(
        !strip.contains("evil") && !strip.contains("remote-title"),
        "{strip:?}"
    );
}

/// S6-a: while the connection reconnects the row says which try of how many; offline says so.
#[test]
fn ssh_status_row_shows_reconnecting_and_offline() {
    use crate::ssh_conn::model::{Busy, ConnState, Fail};
    let (_d, mut app) = strip_app();
    let at = ("deploy", "host.example", 22);
    register(
        &mut app,
        "web-prod",
        at,
        ConnState::Busy(Busy::Reconnecting { n: 2 }),
    );
    open_ssh(&mut app, "web-prod", TermStatus::ConnectionLost);
    let row = full_row(&mut app);
    assert!(
        row.starts_with(" SSH  web-prod  deploy@host.example · reconnecting (2/3) "),
        "{row:?}"
    );
    register(
        &mut app,
        "web-prod",
        at,
        ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        },
    );
    let row = full_row(&mut app);
    assert!(
        row.starts_with(" SSH  web-prod  deploy@host.example · offline "),
        "{row:?}"
    );
}

/// D-SSH2-36: with an SSH tab holding the keys in the strip, the status bar shows that
/// terminal's status, never the document hidden under it.
#[test]
fn the_status_bar_shows_the_ssh_tab_in_the_strip() {
    let (_d, mut app) = strip_app();
    let doc_row = {
        let t = draw(&mut app, 80, 24);
        row_text(&t, app.layout.status.y)
    };
    assert!(doc_row.contains("a.txt"), "{doc_row:?}");
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    assert!(term::editor_has_keys(&app));
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, app.layout.status.y);
    assert!(row.starts_with(" TERM  web-prod"), "{row:?}");
    assert!(row.contains(" 1/1 "), "{row:?}");
    assert!(!row.contains("a.txt"), "{row:?}");
    // The explorer has the keys, the SSH tab is still shown: never the hidden document's
    // name or position (D-SSH2-36).
    app.focus = Focus::Explorer;
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, app.layout.status.y);
    assert!(!row.contains("a.txt") && !row.contains("Ln "), "{row:?}");
}

/// S6-a / S6-b: until its shell shows something an SSH tab says ` [starting]` in the strip and
/// draws one dim `Starting the shell on <name>…` line, full screen and in the editor area.
#[test]
fn a_starting_ssh_tab_says_so_in_its_label_and_grid() {
    let (_d, mut app) = strip_app();
    let id = open_ssh(&mut app, "web-prod", TermStatus::Running);
    let k = app.terminal.editor_index(id).unwrap();
    app.terminal.editor[k].set_starting();
    let t = draw(&mut app, 80, 24);
    assert!(
        row_text(&t, 1).starts_with("Starting the shell on web-prod… "),
        "{}",
        frame_text(&t)
    );
    f11(&mut app);
    let t = draw(&mut app, 80, 24);
    let strip = row_text(&t, app.layout.tabs.y);
    assert!(strip.contains(">_ web-prod [starting] x"), "{strip:?}");
    let first = row_text(&t, app.layout.editor.y);
    assert!(
        first.contains("Starting the shell on web-prod… "),
        "{first:?}"
    );
    // A tab whose shell already drew is not starting.
    open_ssh(&mut app, "web-prod", TermStatus::Running);
    f11(&mut app);
    let strip = strip_row(&mut app);
    assert!(strip.contains(">_ web-prod (2) x"), "{strip:?}");
}

/// The vi texts of the SSH tab fit 80×24 whole: the status row while reconnecting, the starting
/// line and the strip label.
#[test]
fn vi_ssh_texts_fit_80x24() {
    use crate::ssh_conn::model::{Busy, ConnState};
    let (_d, mut app) = strip_app();
    app.settings.language = crate::i18n::Lang::Vi;
    register(
        &mut app,
        "web-prod",
        ("deploy", "host.example", 22),
        ConnState::Busy(Busy::Reconnecting { n: 2 }),
    );
    let id = open_ssh(&mut app, "web-prod", TermStatus::Running);
    let k = app.terminal.editor_index(id).unwrap();
    app.terminal.editor[k].set_starting();
    let t = draw(&mut app, 80, 24);
    let row = row_text(&t, 23);
    assert!(
        row.starts_with(" SSH  web-prod  deploy@host.example · đang kết nối lại (2/3) "),
        "{row:?}"
    );
    assert!(row.trim_end().ends_with("f11 thoát"), "{row:?}");
    assert!(
        row_text(&t, 1).starts_with("Đang khởi động shell trên web-prod… "),
        "{}",
        frame_text(&t)
    );
    f11(&mut app);
    let strip = strip_row(&mut app);
    assert!(
        strip.contains(">_ web-prod [đang khởi động] x"),
        "{strip:?}"
    );
    // A 64-cell name is cut to the tab label's 16 cells with `…`, full screen and in the strip.
    let long = "staging-database-cluster-".repeat(3)[..64].to_string();
    let id = open_ssh(&mut app, &long, TermStatus::Running);
    let k = app.terminal.editor_index(id).unwrap();
    app.terminal.editor[k].set_starting();
    let want = format!("Đang khởi động shell trên {}…", &long[..15]);
    let t = draw(&mut app, 80, 24);
    // Row 0 is the full-screen tab bar (AC-TM3): every tab fits, a cut name keeps its number.
    let bar = row_text(&t, 0);
    assert!(bar.contains("… (2) [đang khởi động] x  + "), "{bar}");
    assert_eq!(row_text(&t, 1).trim_end(), want, "{}", frame_text(&t));
    f11(&mut app);
    let t = draw(&mut app, 80, 24);
    let e = app.layout.editor;
    let line: String = row_text(&t, e.y)
        .chars()
        .skip(usize::from(e.x))
        .take(usize::from(e.width))
        .collect();
    assert_eq!(line.trim_end(), want, "{}", frame_text(&t));
}

// ---- AC-TM1: drag selection while output arrives, AC-TM2: URLs ---------------------------------

/// The panel's grid after a draw, with a program at the bottom (no scrollback view) that
/// prints whatever is written to the returned fifo; `history` lines are on screen first.
fn bottom_fifo_app(app: &mut App, dir: &Path) -> PathBuf {
    app.keyboard_enhanced = true;
    draw(app, 80, 24);
    ctrl_backtick(app);
    draw(app, 80, 24);
    let fifo = fifo_program(app, dir, 30);
    crate::commands::terminal::refresh(app);
    draw(app, 80, 24);
    assert_eq!(tab(app).scroll, 0);
    fifo
}

/// One turn of the loop after `lines` more lines of output: the wake pass, then a frame.
fn output_turn(app: &mut App, fifo: &Path, lines: usize) -> Terminal<TestBackend> {
    let text: String = (0..lines).map(|i| format!("more {i}\n")).collect();
    emit(app, fifo, text.as_bytes(), lines);
    crate::commands::terminal::refresh(app);
    draw(app, 80, 24)
}

fn shifted(kind: fn(MouseButton) -> MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        modifiers: KeyModifiers::SHIFT,
        ..left(kind, column, row)
    }
}

/// AC-TM1 (user report: a drag never selected, and could not select over a full-screen
/// program): the selection lives in the emulator, so output arriving while the button is held
/// moves it with its text, row for row, while the grid follows the program. The release copies
/// the text from the press to the pointer to the clipboard and the primary selection; later
/// output keeps it on its text. A click only gives the focus.
#[test]
fn a_drag_selection_survives_streaming_output_and_copies_its_text() {
    let (d, mut app, mut clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x, y + 2));
    let anchor = tab(&app).grid.row_text(2);
    let before = tab(&app).grid.clone();
    output_turn(&mut app, &fifo, 1);
    assert!(tab(&app).grid != before, "the grid follows while dragging");
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 3));
    output_turn(&mut app, &fifo, 1);
    app.handle_mouse(left(MouseEventKind::Up, x + 1, y + 3));
    let g = tab(&app).grid.clone();
    assert_eq!(
        g.row_text(0),
        anchor,
        "two lines moved the press row up two"
    );
    let want = cells_text(&g, (0, 0), (3, 1));
    assert_eq!(want.lines().count(), 4, "{want:?}");
    assert!(want.lines().all(|l| l == l.trim_end()), "{want:?}");
    assert_eq!(clip.contents().as_deref(), Some(want.as_str()));
    assert_eq!(clip.primary().as_deref(), Some(want.as_str()));
    let span = |start, end| Some(vr_term::SelectionSpan { start, end });
    assert_eq!(g.selection, span((0, 0), (3, 1)));

    // More output: the selection moves up with its text by exactly one row.
    output_turn(&mut app, &fifo, 1);
    assert_eq!(tab(&app).grid.selection, span((0, 0), (2, 1)));
    assert_eq!(tab(&app).selection_text().as_deref(), Some(want.as_str()));

    // A click only gives the focus: nothing copied, the selection is gone.
    clip.set("kept").unwrap();
    app.handle_mouse(left(MouseEventKind::Down, x + 2, y + 2));
    app.handle_mouse(left(MouseEventKind::Up, x + 2, y + 2));
    assert_eq!(clip.contents().as_deref(), Some("kept"));
    assert_eq!(tab(&app).selection_text(), None);
    term::shutdown(&mut app);
}

/// D-UX4-3: in a program that took the mouse, shift+drag selects and copies while it streams
/// (the program gets no report), and shift+double click selects a word.
#[test]
fn shift_drag_selects_in_a_mouse_program_while_it_streams() {
    let (d, mut app, mut clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    emit(&app, &fifo, b"\x1b[?1000h\x1b[?1002h\x1b[?1006hready\n", 1);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    assert!(tab(&app).grid.modes.mouse_reporting);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(shifted(MouseEventKind::Down, x, y + 2));
    let anchor = tab(&app).grid.row_text(2);
    output_turn(&mut app, &fifo, 1);
    app.handle_mouse(shifted(MouseEventKind::Drag, x + 4, y + 3));
    output_turn(&mut app, &fifo, 1);
    let g = tab(&app).grid.clone();
    let shown = g.selection.expect("the highlight stays");
    assert_eq!((shown.start.0, shown.end.0), (0, 2), "moved with its text");
    assert_eq!(g.row_text(0), anchor);
    app.handle_mouse(shifted(MouseEventKind::Up, x + 4, y + 3));
    let g = tab(&app).grid.clone();
    let want = cells_text(&g, shown.start, shown.end);
    assert!(want.contains('\n'), "{want:?}");
    assert_eq!(clip.contents().as_deref(), Some(want.as_str()));

    // A seq number on its own row is one word.
    let word = g.row_text(1);
    clip.set("kept").unwrap();
    let t0 = Instant::now();
    let kinds: [fn(MouseButton) -> MouseEventKind; 2] = [MouseEventKind::Down, MouseEventKind::Up];
    for _ in 0..2 {
        for kind in kinds {
            app.handle_mouse_at(shifted(kind, x, y + 1), t0);
        }
    }
    assert_eq!(clip.contents().as_deref(), Some(word.as_str()));
    assert!(
        !tab(&app).screen_text().contains("[<"),
        "the program got no mouse report"
    );
    term::shutdown(&mut app);
}

/// A program that draws its lines again while the button is held (a spinner) drops the
/// emulator's selection; the release still copies the text under the drag.
#[test]
fn a_drag_over_a_program_that_redraws_its_lines_copies_the_text() {
    let (d, mut app, clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let frame = |n| format!("\x1b[H\x1b[2Kframe {n}\r\n\x1b[2Kanswer line\r\n");
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    emit(&app, &fifo, frame(1).as_bytes(), 0);
    wait_now(&app, "frame 1");
    app.handle_mouse(left(MouseEventKind::Down, x, y + 1));
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 1));
    emit(&app, &fifo, frame(2).as_bytes(), 0);
    wait_now(&app, "frame 2");
    draw(&mut app, 80, 24);
    let span = |start, end| Some(vr_term::SelectionSpan { start, end });
    assert_eq!(
        tab(&app).grid.selection,
        span((1, 0), (1, 3)),
        "still shown"
    );
    app.handle_mouse(left(MouseEventKind::Up, x + 5, y + 1));
    assert_eq!(clip.contents().as_deref(), Some("answer"));
    assert_eq!(clip.primary().as_deref(), Some("answer"));
    assert!(app.notices.is_empty(), "{:?}", app.notices);

    // Let go without a release that vr-ide saw, it goes with the next frame.
    app.handle_mouse(left(MouseEventKind::Down, x, y + 1));
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 1));
    app.terminal.end_drag();
    emit(&app, &fifo, frame(3).as_bytes(), 0);
    wait_now(&app, "frame 3");
    draw(&mut app, 80, 24);
    assert_eq!(tab(&app).grid.selection, None);
    term::shutdown(&mut app);
}

/// Prints frame `n` of an Ink-style program: one finished line, which scrolls everything up, and
/// the live region drawn again under it; then a frame of the app.
fn ink_turn(app: &mut App, fifo: &Path, n: usize) {
    let erase = if n > 0 { INK_ERASE } else { "" };
    let live = format!("done {n}\nspinner {n}\nstatus {n}");
    let frame = format!("\x1b[?2026h{erase}{live}\x1b[?2026l");
    emit(app, fifo, frame.as_bytes(), 1);
    wait_now(app, &format!("status {n}"));
    draw(app, 80, 24);
}

/// The screen row of `text` in the active tab.
fn row_of(app: &App, text: &str) -> usize {
    let g = &tab(app).grid;
    let row = (0..g.rows).find(|&r| g.row_text(r) == text);
    row.unwrap_or_else(|| panic!("no {text:?} in\n{}", tab(app).screen_text()))
}

/// The live region of a program scrolls finished lines out above it while the button is held:
/// the highlight stays, and the release copies the text under it, down or up.
#[test]
fn a_drag_over_a_live_region_that_scrolls_copies_the_highlight() {
    let (d, mut app, clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    ink_turn(&mut app, &fifo, 0);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    let y = y + row_of(&app, "spinner 0") as u16;
    let cases = [
        ((x, y), (x + 6, y), "spinner"),
        ((x + 6, y), (x, y - 1), "done 2\ndone 3\ndone 4\nspinner"),
    ];
    for (i, (press, pointer, want)) in cases.into_iter().enumerate() {
        app.handle_mouse(left(MouseEventKind::Down, press.0, press.1));
        app.handle_mouse(left(MouseEventKind::Drag, pointer.0, pointer.1));
        ink_turn(&mut app, &fifo, 2 * i + 1);
        ink_turn(&mut app, &fifo, 2 * i + 2);
        let g = tab(&app).grid.clone();
        let shown = g.selection.expect("the highlight stays");
        assert_eq!(cells_text(&g, shown.start, shown.end), want);
        app.handle_mouse(left(MouseEventKind::Up, pointer.0, pointer.1));
        assert_eq!(clip.contents().as_deref(), Some(want));
        assert_eq!(clip.primary().as_deref(), Some(want));
        assert_eq!(tab(&app).grid.selection, Some(shown));
    }
    assert!(app.notices.is_empty(), "{:?}", app.notices);
    term::shutdown(&mut app);
}

#[test]
fn a_click_keeps_the_clipboard_while_the_lines_under_it_scroll_or_are_drawn_again() {
    let (d, mut app, mut clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    clip.set("kept").unwrap();
    ink_turn(&mut app, &fifo, 0);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    for (n, line) in [(1, "spinner 0"), (2, "done 0")] {
        let y = y + row_of(&app, line) as u16;
        app.handle_mouse(left(MouseEventKind::Down, x + 2, y));
        ink_turn(&mut app, &fifo, n);
        app.handle_mouse(left(MouseEventKind::Up, x + 2, y));
        assert_eq!(clip.contents().as_deref(), Some("kept"), "{line}");
        assert_eq!(clip.primary(), None, "{line}");
        assert_eq!(tab(&app).grid.selection, None, "{line}");
    }
    assert!(app.notices.is_empty(), "{:?}", app.notices);
    term::shutdown(&mut app);
}

/// Waits until the active tab's program shows `text`.
fn wait_now(app: &App, text: &str) {
    let deadline = Instant::now() + WAIT;
    while !(0..24).any(|r| tab(app).grid_now().row_text(r).contains(text)) {
        assert!(Instant::now() < deadline, "{text:?} never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs the loop's wake pass until `ok`, as the event loop does: a refresh only after a wake.
fn wake_until(app: &mut App, what: &str, ok: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ok(app) {
        assert!(Instant::now() < deadline, "waiting for {what}");
        if app.terminal.take_wake() {
            term::refresh(app);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// OSC 52 writes of a program reach the clipboard and the primary selection, also one
/// after the other from a hidden panel, which draws nothing.
#[test]
fn a_program_copies_to_the_clipboard_with_osc_52_also_from_a_hidden_panel() {
    let (d, mut app, clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    emit(&app, &fifo, b"\x1b]52;c;aGVsbG8=\x07", 0);
    wake_until(&mut app, "the copy", |_| {
        clip.contents().as_deref() == Some("hello")
    });
    assert_eq!(clip.primary(), None);

    app.terminal.visible = false;
    for (write, want) in [("c;d29ybGQ=", "world"), ("c;aGVsbG8=", "hello")] {
        emit_blind(&fifo, format!("\x1b]52;{write}\x07").as_bytes());
        wake_until(&mut app, want, |_| clip.contents().as_deref() == Some(want));
    }
    emit_blind(&fifo, b"\x1b]52;p;d29ybGQ=\x07");
    wake_until(&mut app, "the primary selection", |_| {
        clip.primary().as_deref() == Some("world")
    });
    assert_eq!(clip.contents().as_deref(), Some("hello"));
    assert!(app.notices.is_empty(), "{:?}", app.notices);
    term::shutdown(&mut app);
}

/// Writes `bytes` as the program's output and looks at nothing, so no snapshot is taken.
fn emit_blind(fifo: &Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(fifo)
        .and_then(|mut f| std::io::Write::write_all(&mut f, bytes))
        .unwrap();
}

/// A clipboard no copy reaches; it counts the tries.
struct BrokenClipboard(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Clipboard for BrokenClipboard {
    fn set(&mut self, _: &str) -> Result<(), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(crate::clipboard::UNAVAILABLE.into())
    }

    fn set_primary(&mut self, _: &str) -> Result<(), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(crate::clipboard::PRIMARY_UNAVAILABLE.into())
    }

    fn get(&mut self) -> Option<String> {
        None
    }

    fn kind(&self) -> &'static str {
        "broken"
    }
}

/// A copy that fails says so, whoever made it, and the same words never pile up.
#[test]
fn every_copy_that_fails_says_so_once() {
    let (d, mut app, _) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let tries = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    app.clipboard = Box::new(BrokenClipboard(tries.clone()));
    // The errors are the English texts, so only another language shows the mapping.
    app.settings.language = crate::i18n::Lang::Vi;
    let tried = |n| tries.load(std::sync::atomic::Ordering::SeqCst) == n;
    let failed = app.tf(
        "terminal.copy_failed",
        &[("error", &app.t("app.clipboard_unavailable"))],
    );
    let no_primary = app.tf(
        "terminal.copy_failed",
        &[("error", &app.t("app.primary_unavailable"))],
    );
    let said = |app: &App| {
        app.notices
            .iter()
            .map(|n| n.text.clone())
            .collect::<Vec<_>>()
    };
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);

    app.handle_mouse(left(MouseEventKind::Down, x, y + 1));
    app.handle_mouse(left(MouseEventKind::Up, x + 1, y + 1));
    assert!(tried(1));
    assert_eq!(said(&app), [failed.as_str()], "a drag");
    app.notices.clear();

    ctrl_shift_c(&mut app);
    assert!(tried(2));
    assert_eq!(said(&app), [failed.as_str()], "ctrl+shift+c");
    app.notices.clear();

    let mut n = 2;
    for (target, notice) in [("c", &failed), ("p", &no_primary)] {
        for _ in 0..2 {
            n += 1;
            emit_blind(&fifo, format!("\x1b]52;{target};aGVsbG8=\x07").as_bytes());
            wake_until(&mut app, "the program's copy", |_| tried(n));
        }
        // Again and again: said once.
        assert_eq!(said(&app), [notice.as_str()], "{target}");
        app.notices.clear();
    }
    term::shutdown(&mut app);
}

#[test]
fn a_program_copy_that_is_too_long_says_so_once_and_keeps_the_clipboard() {
    let (d, mut app, mut clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    clip.set("kept").unwrap();
    let long = format!("\x1b]52;c;{}\x07", "QUFB".repeat(vr_term::MAX_COPY / 3 + 1));
    emit_blind(&fifo, long.as_bytes());
    wake_until(&mut app, "the notice", |app| !app.notices.is_empty());
    assert_eq!(clip.contents().as_deref(), Some("kept"));
    // The short copy after the second long one tells that both were taken.
    emit_blind(&fifo, format!("{long}\x1b]52;c;aGVsbG8=\x07").as_bytes());
    wake_until(&mut app, "the short copy", |_| {
        clip.contents().as_deref() == Some("hello")
    });
    let said: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, [app.t("terminal.copy_too_long")]);
    term::shutdown(&mut app);
}

/// A clipboard that lists every text set on it and when.
#[derive(Clone, Default)]
struct ListedClipboard {
    sets: std::sync::Arc<std::sync::Mutex<Vec<(Instant, String)>>>,
}

impl ListedClipboard {
    fn texts(&self) -> Vec<String> {
        let sets = self.sets.lock().unwrap();
        sets.iter().map(|(_, t)| t.clone()).collect()
    }

    fn holds(&self, text: &str) -> bool {
        self.texts().last().is_some_and(|t| t == text)
    }
}

impl Clipboard for ListedClipboard {
    fn set(&mut self, text: &str) -> Result<(), String> {
        let entry = (Instant::now(), text.to_string());
        self.sets.lock().unwrap().push(entry);
        Ok(())
    }

    fn get(&mut self) -> Option<String> {
        self.texts().pop()
    }

    fn set_at(&self) -> Option<Instant> {
        self.sets.lock().unwrap().last().map(|s| s.0)
    }

    fn kind(&self) -> &'static str {
        "listed"
    }
}

/// Lets the active tab's program copy `text`, then print a line of its own, and waits until
/// the emulator has both; the app has not looked yet.
fn program_copies(app: &App, fifo: &Path, text: &str) {
    let b64 = crate::clipboard::base64(text.as_bytes());
    emit_blind(fifo, format!("\x1b]52;c;{b64}\x07{text}-sent\n").as_bytes());
    wait_now(app, &format!("{text}-sent"));
}

/// A program that copies in a loop: a text at most every [`term::COPY_PAUSE`], and the last of
/// the burst always arrives, from a hidden panel too.
#[test]
fn a_burst_of_program_copies_is_slowed_down_and_its_last_text_arrives() {
    let (d, mut app, _) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let clip = ListedClipboard::default();
    app.clipboard = Box::new(clip.clone());
    app.terminal.visible = false;
    for n in 0..20 {
        program_copies(&app, &fifo, &format!("text{n}"));
        app.terminal.take_wake();
        term::refresh(&mut app);
    }
    wake_until(&mut app, "the last copy", |_| clip.holds("text19"));
    let sets = clip.sets.lock().unwrap().clone();
    assert!(sets.len() > 1, "{sets:?}");
    for pair in sets.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= term::COPY_PAUSE, "{sets:?}");
    }
    term::shutdown(&mut app);
}

/// What the user copies lands at once and stays: a program's older text does not replace it,
/// whether that waited for its turn or was not looked at yet.
#[test]
fn a_copy_of_the_user_is_never_replaced_by_an_older_one_of_a_program() {
    let (d, mut app, _) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let clip = ListedClipboard::default();
    app.clipboard = Box::new(clip.clone());
    program_copies(&app, &fifo, "first");
    wake_until(&mut app, "the first copy", |_| clip.holds("first"));
    app.terminal
        .set_last_program_copy(Some(Instant::now() + 10 * WAIT));
    program_copies(&app, &fifo, "waiting");
    wake_until(&mut app, "the second copy taken", |app| {
        app.terminal.program_copy_waits()
    });
    program_copies(&app, &fifo, "unseen");
    assert_eq!(clip.texts(), ["first"]);

    draw(&mut app, 80, 24);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    let y = y + row_of(&app, "first-sent") as u16;
    app.handle_mouse(left(MouseEventKind::Down, x, y));
    app.handle_mouse(left(MouseEventKind::Up, x + 9, y));
    assert_eq!(clip.texts(), ["first", "first-sent"], "at once");
    app.terminal.set_last_program_copy(None);
    term::refresh(&mut app);
    wake_until(&mut app, "the older copies dropped", |app| {
        !app.terminal.program_copy_waits()
    });
    assert_eq!(clip.texts(), ["first", "first-sent"]);

    program_copies(&app, &fifo, "later");
    wake_until(&mut app, "the later copy", |_| clip.holds("later"));
    assert_eq!(clip.texts(), ["first", "first-sent", "later"]);
    term::shutdown(&mut app);
}

/// Two terminals copy before the app looks: the later text wins, whichever tab it came from.
#[test]
fn of_two_terminals_that_copy_at_once_the_later_text_wins() {
    let (_d, mut app, clip) = term_app();
    let print = |text: &str| {
        let b64 = crate::clipboard::base64(text.as_bytes());
        let mut tab = fake_tab("sh", TermStatus::Running);
        tab.set_term(printed_term(&format!("\\033]52;c;{b64}\\007{text}"), text));
        tab.mark_output();
        tab
    };
    let early = print("early");
    let late = print("late");
    app.terminal.tabs.extend([late, early]);
    app.terminal.visible = true;
    term::refresh(&mut app);
    assert_eq!(clip.contents().as_deref(), Some("late"));
    term::shutdown(&mut app);
}

/// A drag that has nothing to copy at its release says so; a click stays quiet.
#[test]
fn a_drag_that_selected_nothing_says_so() {
    let (_d, mut app, clip) = term_app();
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app, 80, 24);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x + 2, y));
    app.handle_mouse(left(MouseEventKind::Up, x + 2, y));
    assert!(app.notices.is_empty(), "{:?}", app.notices);
    for _ in 0..3 {
        app.handle_mouse(left(MouseEventKind::Down, x + 2, y + 1));
        app.handle_mouse(left(MouseEventKind::Up, x + 5, y + 1));
        ctrl_shift_c(&mut app);
    }
    let said: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, [app.t("terminal.nothing_to_copy")], "once");
    assert_eq!(clip.contents(), None);
}

/// D-UX4-3: without shift, a program that took the mouse gets the press, the drag and the
/// release (shown here by the line discipline's echo); nothing is selected or copied.
#[test]
fn a_plain_drag_in_a_mouse_program_goes_to_the_program() {
    let (d, mut app, clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    emit(&app, &fifo, b"\x1b[?1000h\x1b[?1002h\x1b[?1006hready\n", 1);
    crate::commands::terminal::refresh(&mut app);
    draw(&mut app, 80, 24);
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x, y + 2));
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 3));
    app.handle_mouse(left(MouseEventKind::Up, x + 3, y + 3));
    assert!(!app.terminal.selecting());
    assert_eq!(tab(&app).selection_text(), None);
    assert_eq!(clip.contents(), None);
    wait_screen(&app, "the mouse reports", |s| {
        s.contains("[<0;1;3M") && s.contains("[<32;4;4M") && s.contains("[<0;4;4m")
    });
    term::shutdown(&mut app);
}

/// AC-TM1 failure case: a release vr-ide never saw (let go over another window) leaves
/// nothing held: the grid follows the program during the drag, and the next motion without a
/// button ends the drag, so a stray release later copies nothing.
#[test]
fn a_drag_whose_release_was_never_seen_holds_nothing() {
    let (d, mut app, clip) = term_app();
    let fifo = bottom_fifo_app(&mut app, d.path());
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x, y + 2));
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 3));
    let before = tab(&app).grid.clone();
    output_turn(&mut app, &fifo, 2);
    assert!(tab(&app).grid != before, "nothing held while dragging");
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: x + 5,
        row: y + 4,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.terminal.selecting());
    app.handle_mouse(left(MouseEventKind::Up, x + 5, y + 4));
    assert_eq!(clip.contents(), None, "a lost release copies nothing");
    term::shutdown(&mut app);
}

/// AC-TM2: http(s) URLs on the screen are underlined in the link colour (`theme.info`)
/// without ctrl or a hover; other text is not. The spans are taken once per new snapshot.
#[test]
fn urls_are_always_underlined_in_the_link_colour() {
    use ratatui::style::Modifier;
    let (_d, mut app, _) = term_app();
    let mut grid = fake_grid(80, 9);
    for (i, ch) in "see https://example.com/a.".chars().enumerate() {
        grid.cells[6 * 80 + i].ch = ch.to_string();
    }
    let mut t = fake_tab("sh", TermStatus::Running);
    t.show_grid(grid.clone());
    assert_eq!(t.urls(), vr_term::url_spans(&grid).as_slice());
    app.terminal.tabs.push(t);
    app.terminal.visible = true;
    let frame = draw(&mut app, 80, 24);
    let theme = crate::theme::Theme::default();
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1 + 6);
    let buf = frame.backend().buffer();
    for c in 4..25 {
        let cell = &buf[(x + c, y)];
        assert!(cell.modifier.contains(Modifier::UNDERLINED), "col {c}");
        assert_eq!(Some(cell.fg), theme.info.fg, "col {c}");
    }
    for c in [0, 3, 25, 26] {
        assert!(
            !buf[(x + c, y)].modifier.contains(Modifier::UNDERLINED),
            "col {c}"
        );
    }
    let docs = &buf[(x, y - 5)];
    assert!(!docs.modifier.contains(Modifier::UNDERLINED));
}

/// Drags over the printed listing of the panel's first grid rows and releases.
fn drag_select(app: &mut App) {
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x + 2, y));
    app.handle_mouse(left(MouseEventKind::Drag, x + 3, y + 1));
    app.handle_mouse(left(MouseEventKind::Up, x + 3, y + 1));
}

fn copied_app() -> (tempfile::TempDir, App, MemoryClipboard) {
    let (d, mut app, clip) = term_app();
    app.settings.language = crate::i18n::Lang::Vi;
    app.terminal.tabs.push(printed_tab("sh"));
    app.terminal.visible = true;
    draw(&mut app, 120, 40);
    (d, app, clip)
}

#[test]
fn a_mouse_selection_says_it_was_copied_without_resizing_the_terminal() {
    let (_d, mut app, clip) = copied_app();
    let size = tab(&app).size();
    let said = |app: &mut App| {
        frame_text(&draw(app, 120, 40))
            .matches("Đã copy vào clipboard")
            .count()
    };

    // A plain click copies nothing and says nothing.
    let (x, y) = (app.layout.terminal.x, app.layout.terminal.y + 1);
    app.handle_mouse(left(MouseEventKind::Down, x + 2, y));
    app.handle_mouse(left(MouseEventKind::Up, x + 2, y));
    assert_eq!(said(&mut app), 0);

    let t0 = Instant::now();
    let copy_at = |app: &mut App, ms: u64| {
        let now = t0 + Duration::from_millis(ms);
        app.handle_mouse_at(left(MouseEventKind::Down, x + 2, y + 1), now);
        app.handle_mouse_at(left(MouseEventKind::Drag, x + 3, y + 1), now);
        app.handle_mouse_at(left(MouseEventKind::Up, x + 6, y + 1), now);
    };
    copy_at(&mut app, 0);
    assert!(clip.contents().is_some());
    assert!(app.notices.is_empty(), "no notice row: {:?}", app.notices);
    assert_eq!(said(&mut app), 1);
    assert_eq!(tab(&app).size(), size);
    assert!(tab(&app).selection_text().is_some(), "still highlighted");

    // A second copy restarts the one message.
    copy_at(&mut app, 1500);
    app.tick(t0 + Duration::from_millis(3000));
    assert_eq!(said(&mut app), 1);

    app.dirty = false;
    app.tick(t0 + Duration::from_millis(3600));
    assert!(app.dirty, "drawn again without input");
    assert_eq!(said(&mut app), 0);
    assert_eq!(tab(&app).size(), size);
}

#[test]
fn the_copied_message_shows_in_full_screen() {
    let (_d, mut app, _) = copied_app();
    f11(&mut app);
    draw(&mut app, 120, 40);
    let size = tab(&app).size();
    drag_select(&mut app);
    let screen = draw(&mut app, 120, 40);
    let status = row_text(&screen, 39);
    assert!(status.contains("Đã copy vào clipboard"), "{status}");
    assert!(
        status.contains(&app.key_hint("terminal.full_screen")),
        "{status}"
    );
    assert_eq!(tab(&app).size(), size);
    app.tick(Instant::now() + Duration::from_millis(2100));
    assert!(!frame_text(&draw(&mut app, 120, 40)).contains("Đã copy vào clipboard"));
}

#[test]
fn a_failed_copy_shows_no_copied_message() {
    let (_d, mut app, _) = copied_app();
    drag_select(&mut app);
    app.clipboard = Box::new(BrokenClipboard(Default::default()));
    drag_select(&mut app);
    assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
    let screen = frame_text(&draw(&mut app, 120, 40));
    assert!(!screen.contains("Đã copy vào clipboard"), "{screen}");
}

#[test]
fn the_copied_message_is_whole_in_a_narrow_remote_window() {
    // The first name fills half of a 40 column row, the second is too long to be named there.
    for server in ["web-prod.lan", "deploy@a-very-long-server-name.example.com"] {
        copied_message_in_remote_window(server);
    }
}

fn copied_message_in_remote_window(server: &str) {
    use vr_remote::{fs::RemoteFs, testkit};
    let (_d, mut app, _) = term_app();
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    let place = crate::app_tests::ssh_place(&mut app, server, remote, fs, Vec::new());
    while !app.terminal.tabs.is_empty() {
        term::close_tab(&mut app, 0);
    }
    let mut shell = printed_tab("sh");
    shell.set_place(place);
    app.terminal.tabs.push(shell);
    app.terminal.visible = true;
    app.focus = Focus::Terminal;

    for (lang, said) in [
        (crate::i18n::Lang::Vi, "Đã copy vào clipboard"),
        (crate::i18n::Lang::En, "Copied to clipboard"),
    ] {
        app.settings.language = lang;
        for full in [false, true] {
            if full {
                f11(&mut app);
            }
            let before = row_text(&draw(&mut app, 40, 24), 23);
            assert_eq!(before.contains("SSH"), !full, "{before}");
            let size = tab(&app).size();
            drag_select(&mut app);
            let status = row_text(&draw(&mut app, 40, 24), 23);
            assert!(
                status.contains(said),
                "{server} {lang:?} full={full}: {status}"
            );
            assert_eq!(tab(&app).size(), size);
            app.tick(Instant::now() + Duration::from_millis(2100));
            assert_eq!(row_text(&draw(&mut app, 40, 24), 23), before);
            if full {
                f11(&mut app);
            }
        }
    }
}
