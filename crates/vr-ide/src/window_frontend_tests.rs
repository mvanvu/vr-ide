//! The window frontend (feature `window`): what `step` gives the window, the close button and
//! SIGTERM through the ctrl+q path, font settings, the menu entry migration and the PTY cell
//! size. The window itself is replaced by a recording [`WindowOps`]; drawing uses the real
//! pixel backend over the system fonts.

use std::sync::atomic::Ordering;
use std::time::Instant;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::layout::Rect;
use vr_window::app::{WindowHandler, WindowOps};
use vr_window::{CursorShape as Drawn, FontConfig, FontSet, Palette, PixelBackend, rgb};

use crate::app::App;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::frontend::{CursorShape, Frontend};
use crate::window_frontend::{
    WindowApp, WindowFrontend, apply_fonts, drawn_cursor, font_config, font_notice,
    migrate_menu_entry, palette, request_quit,
};

/// Records what the app asks of the window.
#[derive(Default)]
struct FakeOps {
    titles: Vec<String>,
    cursors: Vec<(Drawn, bool)>,
    ime: Vec<Option<(u16, u16)>>,
    pointers: Vec<vr_window::app::Pointer>,
}

impl WindowOps for FakeOps {
    fn set_title(&mut self, title: &str) {
        self.titles.push(title.to_string());
    }

    fn set_cursor(&mut self, shape: Drawn, blinking: bool) {
        self.cursors.push((shape, blinking));
    }

    fn set_ime_cell(&mut self, cell: Option<(u16, u16)>) {
        self.ime.push(cell);
    }

    fn set_pointer(&mut self, pointer: vr_window::app::Pointer) {
        self.pointers.push(pointer);
    }
}

fn window_terminal() -> Terminal<PixelBackend> {
    let (fonts, warning) = FontSet::new(&FontConfig::default());
    assert_eq!(warning, None);
    Terminal::new(PixelBackend::new(fonts, Palette::default(), 800, 400)).unwrap()
}

fn step(w: &mut WindowApp<'_>, t: &mut Terminal<PixelBackend>, ops: &mut FakeOps) -> bool {
    w.step(t, ops, Vec::new(), Instant::now()).quit
}

fn typed(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn the_window_frontend_passes_each_call_to_the_window() {
    let mut ops = FakeOps::default();
    let mut f = WindowFrontend::new(&mut ops);
    assert!(f.keyboard_enhanced(), "every chord arrives in the window");
    f.set_title("vr-ide — x").unwrap();
    f.set_cursor_shape(CursorShape::BlinkingBar).unwrap();
    f.set_cursor_shape(CursorShape::SteadyBlock).unwrap();
    f.set_ime_area(Some(Rect::new(3, 4, 1, 1)));
    f.set_ime_area(None);
    assert_eq!(ops.titles, ["vr-ide — x"]);
    assert_eq!(ops.cursors, [(Drawn::Bar, true), (Drawn::Block, false)]);
    assert_eq!(ops.ime, [Some((3, 4)), None]);

    let all = [
        (CursorShape::SteadyBlock, (Drawn::Block, false)),
        (CursorShape::BlinkingBlock, (Drawn::Block, true)),
        (CursorShape::SteadyBar, (Drawn::Bar, false)),
        (CursorShape::BlinkingBar, (Drawn::Bar, true)),
        (CursorShape::SteadyUnderline, (Drawn::Underline, false)),
        (CursorShape::BlinkingUnderline, (Drawn::Underline, true)),
    ];
    for (shape, want) in all {
        assert_eq!(drawn_cursor(shape), want, "{shape:?}");
    }
}

/// The first frame gives title, cursor and IME cell once; a redraw with nothing changed gives
/// nothing; the keyboard counts as enhanced (no "cannot send" notice) and the PTY cell size is
/// the backend's.
#[test]
fn the_window_gets_only_changed_values_and_no_terminal_key_notice() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let mut w = WindowApp::new(&mut app);
    assert!(!step(&mut w, &mut t, &mut ops));
    assert_eq!(ops.titles.len(), 1);
    assert_eq!(ops.cursors, [(Drawn::Bar, true)], "typing goes into text");
    let cursor = t.backend().cursor_position();
    assert_eq!(ops.ime, [Some((cursor.x, cursor.y))]);

    // Moving the cursor: only the IME cell follows.
    let right = Event::Key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    w.step(&mut t, &mut ops, vec![right], Instant::now());
    assert_eq!((ops.titles.len(), ops.cursors.len()), (1, 1));
    assert_eq!(ops.ime.last(), Some(&Some((cursor.x + 1, cursor.y))));
    assert!(!step(&mut w, &mut t, &mut ops));
    assert_eq!(ops.ime.len(), 2, "nothing new without a change");
    drop(w);

    assert!(app.keyboard_enhanced);
    let text = notices(&app);
    assert!(!text.contains("cannot send"), "{text}");
    let cell = t.backend().layout().cell;
    assert_eq!(app.cell_px, (cell.width as u16, cell.height as u16));
}

/// Review focus 5: the close button with nothing unsaved quits at once; with an unsaved file it
/// asks as ctrl+q does, after closing the dialog that was open; SIGTERM does the same.
#[test]
fn closing_the_window_or_sigterm_takes_the_ctrl_q_path() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    {
        let mut w = WindowApp::new(&mut app);
        assert!(!step(&mut w, &mut t, &mut ops));
        w.close_requested();
        assert!(step(&mut w, &mut t, &mut ops), "nothing unsaved: quits");
    }

    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    typed(&mut app, 'x');
    app.run_command("nav.goto_line", CmdArgs::None);
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::GotoLine)
    ));
    {
        let mut w = WindowApp::new(&mut app);
        w.close_requested();
        assert!(!step(&mut w, &mut t, &mut ops), "unsaved: asks first");
    }
    assert!(!app.quit);
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::Quit)
        ),
        "the open dialog was closed and the quit question shown"
    );
    assert_eq!(
        app.docs[0].buffer.text().to_string(),
        "xa\n",
        "nothing lost"
    );

    // SIGTERM: the same question (the flag is what the signal handler sets).
    app.dialog = None;
    {
        let mut w = WindowApp::new(&mut app);
        w.sigterm_flag().store(true, Ordering::SeqCst);
        assert!(!step(&mut w, &mut t, &mut ops));
        assert!(!w.sigterm_flag().load(Ordering::SeqCst), "handled once");
    }
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::Quit)
    ));
}

/// A running terminal asks before the window closes, as for ctrl+q.
#[test]
fn closing_the_window_with_a_running_terminal_asks() {
    let (_d, mut app, _) = crate::terminal_tests::term_app();
    crate::terminal_tests::ctrl_backtick(&mut app);
    assert_eq!(app.terminal.running(), 1);
    request_quit(&mut app);
    assert!(!app.quit);
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::QuitTerminals)
    ));
    crate::commands::terminal::shutdown(&mut app);
}

#[test]
fn font_settings_feed_the_font_set_and_a_missing_family_warns() {
    let mut settings = vr_config::Settings::default();
    let c = font_config(&settings, 2.0);
    assert_eq!(c.family, None, "empty: the platform's monospace");
    assert_eq!((c.size_pt, c.line_height, c.scale), (11.0, 1.2, 2.0));
    settings.font_family = "  DejaVu Sans Mono ".into();
    assert_eq!(
        font_config(&settings, 1.0).family.as_deref(),
        Some("DejaVu Sans Mono")
    );

    let mut t = window_terminal();
    let default_family = t.backend().fonts().family().to_string();
    let small = t.backend().layout().cell;
    settings.font_family = String::new();
    settings.font_size = 20.0;
    assert_eq!(apply_fonts(t.backend_mut(), &settings), None);
    let big = t.backend().layout().cell;
    assert!(
        big.width > small.width && big.height > small.height,
        "{small:?} → {big:?}"
    );

    settings.font_family = "No Such Font Family 42".into();
    settings.font_size = 14.0;
    let warning = apply_fonts(t.backend_mut(), &settings).expect("a warning");
    assert_eq!(
        warning,
        "settings: font_family \"No Such Font Family 42\" is not installed; using the built-in \
         font at 14 pt"
    );
    assert_eq!(t.backend().fonts().family(), default_family);
    assert_eq!(
        t.backend().fonts().config().size_pt,
        14.0,
        "the asked size stays"
    );
}

#[test]
fn a_settings_reload_relays_the_grid_and_warns_for_a_missing_family() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let mut w = WindowApp::new(&mut app);
    step(&mut w, &mut t, &mut ops);
    let before = t.backend().layout().cell;
    // What a reload of settings.toml does to `app.settings` between two steps.
    w.app_mut().settings.font_size = 20.0;
    w.app_mut().settings.font_family = "Missing Family 42".into();
    step(&mut w, &mut t, &mut ops);
    let after = t.backend().layout().cell;
    assert!(after.height > before.height, "{before:?} → {after:?}");
    drop(w);
    assert_eq!(app.cell_px, (after.width as u16, after.height as u16));
    let text = notices(&app);
    assert!(text.contains("Missing Family 42"), "{text}");
}

#[test]
fn the_window_palette_is_the_themes_text_colours() {
    use crate::theme::{ColorDepth, Theme, contrast, to_rgb};
    use ratatui::style::Color;
    let t = Theme::with_depth(ColorDepth::TrueColor);
    let p = palette();
    let Some(Color::Rgb(r, g, b)) = t.text.bg else {
        panic!("the theme paints its own background");
    };
    assert_eq!(p.background, rgb(r, g, b));
    let Some(Color::Rgb(r, g, b)) = t.text.fg else {
        panic!("the theme paints its own text");
    };
    assert_eq!(p.foreground, rgb(r, g, b));
    let split = |c: u32| ((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let (fg, bg) = (split(p.foreground), split(p.background));
    assert!(contrast(fg, bg) >= 4.5, "text");
    let sel = to_rgb(t.terminal_selection).expect("selection rgb");
    assert!(contrast(fg, sel) >= 3.0, "text on selection");
}

/// AC-W7: the first window start rewrites a vr-ide menu entry of the GNOME Terminal form and
/// says so; the next start says nothing.
#[test]
fn the_first_window_start_migrates_an_old_menu_entry() {
    use crate::desktop::{EntryForm, install};
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("bin/vr-ide");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    let data = tmp.path().join("data");
    install(&data, &exe, EntryForm::GnomeTerminal).unwrap();

    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    migrate_menu_entry(&mut app, Some(&data), Some(&exe));
    let text = notices(&app);
    assert!(text.contains("own window"), "{text}");
    let desktop = std::fs::read_to_string(data.join("applications/vr-ide.desktop")).unwrap();
    assert!(desktop.contains("Terminal=false"), "{desktop}");

    let count = app.notices.len();
    migrate_menu_entry(&mut app, Some(&data), Some(&exe));
    assert_eq!(app.notices.len(), count, "nothing to say the second time");
    migrate_menu_entry(&mut app, None, Some(&exe));
    assert_eq!(app.notices.len(), count);
}

/// AC-W6: embedded terminals get the window's cell size in pixels with the grid; the terminal
/// UI gives 0 x 0.
#[test]
fn embedded_terminals_get_the_window_cell_size() {
    let (_d, mut app, _) = crate::terminal_tests::term_app();
    crate::terminal_tests::ctrl_backtick(&mut app);
    crate::terminal_tests::draw(&mut app, 80, 24);
    let (grid, cell) = crate::terminal_tests::tab(&app).pty_size().unwrap();
    assert_eq!(cell, (0, 0), "terminal UI");
    app.cell_px = (9, 19);
    crate::terminal_tests::draw(&mut app, 80, 24);
    assert_eq!(
        crate::terminal_tests::tab(&app).pty_size(),
        Some((grid, (9, 19))),
        "same grid, the cell size given"
    );
    crate::commands::terminal::shutdown(&mut app);
}

/// Review blocker 1, the app side: a display lost after the start ends as a failed loop, which
/// `event_loop::exit` turns into the recovery write (session save and child shutdown follow).
#[test]
fn a_lost_display_ends_through_the_exit_path_with_unsaved_work_written() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    typed(&mut app, 'x');
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let result = {
        let mut w = WindowApp::new(&mut app);
        assert!(!step(&mut w, &mut t, &mut ops));
        w.failed("the connection to the display was lost: Exit Failure: 1".into());
        w.take_result()
    };
    let err = result.expect_err("the loop failed");
    assert!(err.to_string().contains("display was lost"), "{err:#}");
    let recovery = tempfile::tempdir().unwrap();
    let out = crate::event_loop::finish(Err(err), &app, recovery.path()).unwrap_err();
    assert!(
        format!("{out:#}").contains("unsaved buffers written"),
        "{out:#}"
    );
}

/// What a signal does to a window with an unsaved buffer, in a child process (the signal may end
/// it): while the window is up, then after the window is gone but before recovery is written,
/// then after the switch (`SigtermDefault`). Returns the child's stdout and how it ended.
#[cfg(unix)]
fn signal_child(test: &str, sig: i32) -> (String, std::process::ExitStatus) {
    use std::io::Write;
    const CHILD: &str = "VR_IDE_TEST_SIGNAL_CHILD";
    if std::env::var(CHILD).ok() == Some(sig.to_string()) {
        let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
        typed(&mut app, 'x');
        let mut t = window_terminal();
        let mut ops = FakeOps::default();
        let mut out = std::io::stdout();
        let switch = {
            let mut w = WindowApp::new(&mut app);
            w.catch_signals();
            step(&mut w, &mut t, &mut ops);
            signal_hook::low_level::raise(sig).unwrap();
            let quit = step(&mut w, &mut t, &mut ops);
            let asked = matches!(
                w.app_mut().dialog.as_ref().map(|d| &d.action),
                Some(DialogAction::Quit)
            );
            let _ = writeln!(out, "window: quit={quit} asked={asked}");
            w.sigterm_default()
        };
        // The window is gone, recovery not written yet.
        signal_hook::low_level::raise(sig).unwrap();
        let _ = writeln!(out, "survived before recovery");
        let _ = out.flush();
        switch.enable();
        signal_hook::low_level::raise(sig).unwrap();
        let _ = writeln!(out, "survived after the switch");
        let _ = out.flush();
        return (String::new(), std::process::ExitStatus::default());
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("window_frontend_tests::{test}"),
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CHILD, sig.to_string())
        .stderr(std::process::Stdio::null())
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status,
    )
}

#[cfg(unix)]
fn in_child() -> bool {
    std::env::var_os("VR_IDE_TEST_SIGNAL_CHILD").is_some()
}

/// Asserts the parent's view: the window asked before quitting (`asked`), the signal before the
/// recovery write did not end the process, and after the switch the signal did.
#[cfg(unix)]
fn assert_signal_path(test: &str, sig: i32, asked: bool) {
    use std::os::unix::process::ExitStatusExt;
    let (stdout, status) = signal_child(test, sig);
    if in_child() {
        return;
    }
    assert!(
        stdout.contains(&format!("window: quit=false asked={asked}")),
        "signal {sig} in the window: {stdout:?} {status:?}"
    );
    assert!(
        stdout.contains("survived before recovery"),
        "signal {sig} before the recovery write must not end the process: {stdout:?} {status:?}"
    );
    assert!(!stdout.contains("survived after the switch"), "{stdout:?}");
    assert_eq!(
        status.signal(),
        Some(sig),
        "after the switch the child must end by signal {sig}, got {status:?}"
    );
}

/// Review minor 3 (rounds 1 and 2): SIGTERM takes the quit path (the unsaved buffer asks), and
/// after the window is gone still only sets the flag until recovery is written (the switch),
/// then ends the process (default action), never left ignored.
#[cfg(unix)]
#[test]
fn sigterm_ends_the_process_once_recovery_is_written_after_the_window() {
    assert_signal_path(
        "sigterm_ends_the_process_once_recovery_is_written_after_the_window",
        signal_hook::consts::SIGTERM,
        true,
    );
}

/// SIGINT (`kill -INT`, or ctrl+c under `--foreground`) takes the same quit path as SIGTERM.
/// D95 replaced FR-1 C1: a window started from a shell has left that terminal, so the shell's
/// ctrl+c never reaches it
/// (`detach_tests::the_shown_window_runs_on_in_its_own_session_off_the_terminal`).
#[cfg(unix)]
#[test]
fn sigint_takes_the_quit_path_and_ends_only_after_recovery() {
    assert_signal_path(
        "sigint_takes_the_quit_path_and_ends_only_after_recovery",
        signal_hook::consts::SIGINT,
        true,
    );
}

/// SIGHUP (a `--foreground` launching terminal closed) leaves the window as it is (no question, no
/// quit); after the window it ends the process only once recovery is written.
#[cfg(unix)]
#[test]
fn sighup_is_ignored_by_the_window_and_ends_only_after_recovery() {
    assert_signal_path(
        "sighup_is_ignored_by_the_window_and_ends_only_after_recovery",
        signal_hook::consts::SIGHUP,
        false,
    );
}

/// Review (round 2): a lost X11 server ends the process inside libX11; its hook writes what the
/// loop published for a crash, as the panic hook does, without the app.
#[test]
fn display_loss_writes_the_published_unsaved_buffers() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    typed(&mut app, 'x');
    let state = crate::recovery::RecoveryState::new();
    state.publish_in(&app.docs, &app.workspace);
    let recovery = tempfile::tempdir().unwrap();
    let dir = recovery.path().join("recovery");
    let written = crate::window_frontend::write_recovery_on_display_loss(&state, &dir);
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(std::fs::read_to_string(&written[0]).unwrap(), "xa\n");
}

/// Review minor 3 (round 2): the window's exit gives SIGTERM its default back only after the
/// unsaved buffers are in recovery.
#[test]
fn the_exit_switches_sigterm_back_only_after_recovery_is_written() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    typed(&mut app, 'x');
    let state = tempfile::tempdir().unwrap();
    let dir = state.path().join("recovery");
    let mut files_at_switch = None;
    let r = crate::event_loop::exit_with(
        Err(anyhow::anyhow!("the connection to the display was lost")),
        &mut app,
        &dir,
        &mut || {},
        &mut || files_at_switch = Some(std::fs::read_dir(&dir).map_or(0, |d| d.count())),
        std::time::Duration::from_millis(100),
    );
    assert_eq!(
        files_at_switch,
        Some(1),
        "recovery written before the switch"
    );
    assert!(format!("{:#}", r.unwrap_err()).contains("unsaved buffers written"));
}

/// FR-1 U7: the start's font notice reads like the reload's and the other settings notices,
/// with the size the window really uses (the start keeps the asked size, U2).
#[test]
fn the_start_font_notice_names_the_setting_and_the_size_used() {
    let settings = vr_config::Settings {
        font_family: "No Such Font Family 42".into(),
        font_size: 16.0,
        ..Default::default()
    };
    let (set, err) = FontSet::new(&font_config(&settings, 1.0));
    let err = err.expect("a missing family");
    assert_eq!(
        font_notice(&err, set.config()),
        "settings: font_family \"No Such Font Family 42\" is not installed; using the built-in \
         font at 16 pt"
    );
    let invalid = vr_window::FontError::InvalidSize(0.0);
    assert!(
        font_notice(&invalid, &FontConfig::default()).starts_with("settings: font size 0 "),
        "{}",
        font_notice(&invalid, &FontConfig::default())
    );
}

/// AC-TM1 through the window's own path (user report: a drag in the window never selected):
/// the mouse events the window makes of a press, a motion with the button held and the release
/// (`vr_window::input::MouseInput`, its `motion_reports_only_cell_changes_and_drag_while_a_button_is_held`)
/// go through the window handler's step, its wake pass and its frames, while a shell program
/// streams output. The selection follows its text through the output and the release copies it
/// to the clipboard and the primary selection. A focus loss mid-drag (the release goes to
/// another window) ends the drag.
#[test]
fn a_window_drag_selects_and_copies_while_a_shell_streams() {
    use crate::terminal_tests::{ctrl_backtick, emit, fifo_program, tab};
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (d, mut app, clip) = crate::terminal_tests::term_app();
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let mut w = WindowApp::new(&mut app);
    let now = Instant::now;
    w.step(&mut t, &mut ops, Vec::new(), now());
    ctrl_backtick(w.app_mut());
    w.step(&mut t, &mut ops, Vec::new(), now());
    let fifo = fifo_program(w.app_mut(), d.path(), 30);
    w.step(&mut t, &mut ops, Vec::new(), now());
    let area = w.app_mut().layout.terminal;
    let (x, y) = (area.x, area.y + 1);
    let ev = |kind, column, row| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let output = |w: &mut WindowApp<'_>, t: &mut Terminal<PixelBackend>, ops: &mut FakeOps| {
        emit(w.app_mut(), &fifo, b"more 1\nmore 2\n", 2);
        w.step(t, ops, Vec::new(), now());
    };
    let left = MouseButton::Left;
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Moved, x, y)],
        now(),
    );
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Down(left), x, y)],
        now(),
    );
    output(&mut w, &mut t, &mut ops);
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Drag(left), x + 2, y + 1)],
        now(),
    );
    assert!(tab(w.app_mut()).grid.selection.is_some());
    let dragged = tab(w.app_mut()).selection_text();
    assert!(dragged.is_some());
    output(&mut w, &mut t, &mut ops);
    assert_eq!(
        tab(w.app_mut()).selection_text(),
        dragged,
        "the selection keeps its text while output scrolls it"
    );
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Up(left), x + 2, y + 1)],
        now(),
    );
    let want = tab(w.app_mut())
        .selection_text()
        .expect("a selection after the release");
    assert!(want.contains('\n'), "{want:?}");
    assert_eq!(clip.contents().as_deref(), Some(want.as_str()));
    assert_eq!(clip.primary().as_deref(), Some(want.as_str()));

    // The window loses the focus mid-drag: the release never comes, the drag ends.
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Down(left), x, y)],
        now(),
    );
    w.step(
        &mut t,
        &mut ops,
        vec![ev(MouseEventKind::Drag(left), x + 3, y)],
        now(),
    );
    assert!(w.app_mut().terminal.selecting());
    w.step(&mut t, &mut ops, vec![Event::FocusLost], now());
    output(&mut w, &mut t, &mut ops);
    assert!(
        !w.app_mut().terminal.selecting(),
        "no drag left after the focus loss"
    );
    crate::commands::terminal::shutdown(w.app_mut());
}

/// SP1: the window draws the panels as cards: the top-left corner of the editor part is cut by
/// the corner radius (the window's colour), the pixel inside it is the card's own.
#[test]
fn the_window_draws_the_panels_as_rounded_cards() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let mut w = WindowApp::new(&mut app);
    assert!(!step(&mut w, &mut t, &mut ops));
    drop(w);
    assert!(!app.cards.is_empty());
    let first = app.cards[0].rect;
    let grid = t.backend().layout();
    let r = grid.cell_rect(first.x, first.y, 1);
    let window = palette().background;
    assert_eq!(
        t.backend().canvas().pixel(r.x, r.y),
        window,
        "corner cut away"
    );
    let inside = t.backend().canvas().pixel(r.x + 20, r.y + 10);
    assert_ne!(inside, window, "the card's own colour inside");
}

/// SP1: the pointer shape goes to the window once, then only when it changes.
#[test]
fn the_window_gets_a_pointer_shape_only_when_it_changes() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let mut t = window_terminal();
    let mut ops = FakeOps::default();
    let mut w = WindowApp::new(&mut app);
    step(&mut w, &mut t, &mut ops);
    let first = ops.pointers.len();
    assert!(first <= 1, "{:?}", ops.pointers);
    step(&mut w, &mut t, &mut ops);
    step(&mut w, &mut t, &mut ops);
    assert_eq!(ops.pointers.len(), first, "nothing new without a change");
}

/// An input method's composing and committing counts as input, and the app knows while a
/// composition is open (its keys reach the app only once committed).
#[test]
fn ime_activity_counts_as_input() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    let before = app.input_count;
    WindowApp::new(&mut app).ime_input(true);
    assert_eq!(app.input_count, before + 1);
    assert!(app.composing);
    WindowApp::new(&mut app).ime_input(false);
    assert_eq!(app.input_count, before + 2);
    assert!(!app.composing);
}
