//! Terminal command feedback like VS Code (TC2): the command marks in a one-column gutter left
//! of a shell's cells, their hover, the jump keys, the exited line and bold text in bright
//! colours. Real terminals run `/bin/sh` printing OSC 133 marks; vr-ide's own unit-test shells
//! start without the integration scripts, so their geometry stays as it was.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::style::{Color, Modifier};
use vr_term::{Cell, CellFlags, Color as TColor, CommandMark, CommandState, TermStatus};

use crate::app::{App, Focus};
use crate::clipboard::MemoryClipboard;
use crate::i18n::Lang;
use crate::terminal_tests::{draw, fake_tab, row_text, term_app};
use crate::theme::{ColorDepth, Theme};
use crate::ui::terminal_view::{
    MARK_ERROR, MARK_PENDING, MARK_SUCCESS, cell_style, command_hover, duration_text, from_now,
};

const WAIT: Duration = Duration::from_secs(10);

/// A finished command as the integration scripts mark it: prompt `$ <cmd>`, one output line,
/// then its exit code.
fn command(cmd: &str, code: i32) -> String {
    format!(
        "\\033]133;A\\007$ \\033]133;B\\007{cmd}\\n\\033]133;C\\007{cmd}-out\\n\\033]133;D;{code}\\007"
    )
}

/// A prompt waiting for input.
const PROMPT: &str = "\\033]133;A\\007$ \\033]133;B\\007";

/// Sets the window title once everything before it is on the screen.
const PRINTED: &str = "\\033]2;printed\\007";

/// A real terminal in which `/bin/sh` printed `printf` and waits, `rows` high.
fn marked_term(printf: &str, rows: u16) -> vr_term::Terminal {
    let opts = vr_term::SpawnOptions {
        shell: PathBuf::from("/bin/sh"),
        args: vec![
            OsString::from("-c"),
            OsString::from(format!("printf '{printf}{PRINTED}'; exec sleep 600")),
        ],
        cwd: PathBuf::from("/"),
        env: Vec::new(),
        cols: 80,
        rows,
        scrollback: 1000,
    };
    vr_term::Terminal::spawn(opts, std::sync::Arc::new(|| {})).expect("spawn /bin/sh")
}

/// A shown panel whose one tab marks its commands (as a bash or zsh started through the
/// integration scripts does), drawn at 80x24 once everything was printed: `marks` marks on the
/// view, the last one a waiting prompt.
fn marked_app(printf: &str, marks: usize) -> (tempfile::TempDir, App, MemoryClipboard) {
    let (d, mut app, clip) = term_app();
    let mut tab = fake_tab("sh", TermStatus::Running);
    tab.set_term(marked_term(printf, 9));
    tab.show_commands(Vec::new());
    app.terminal.tabs.push(tab);
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    let deadline = Instant::now() + WAIT;
    loop {
        draw(&mut app, 80, 24);
        let t = &app.terminal.tabs[0];
        // The counts alone also match a half-printed screen.
        if t.grid.title.as_deref() == Some("printed")
            && t.commands.len() == marks
            && t.commands
                .last()
                .is_some_and(|m| m.state == CommandState::Pending)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "title {:?}, marks: {:?}",
            t.grid.title,
            t.commands
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    (d, app, clip)
}

fn grid_top(app: &App) -> u16 {
    app.layout.terminal.y + 1
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// Bold text in a base colour draws in its bright pair (VS Code's default
/// `drawBoldTextInBrightColors`); bright and 256 colours stay; under inverse xterm.js brightens
/// the colour the text is drawn in, the cell's background colour.
#[test]
fn bold_base_colours_draw_in_their_bright_pair() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let p = theme.ansi_palette().copied().unwrap();
    let cell = |fg, bg, bold, inverse| Cell {
        ch: "x".into(),
        fg,
        bg,
        flags: CellFlags {
            bold,
            inverse,
            ..CellFlags::default()
        },
    };
    let style = |c: &Cell| cell_style(c, Some(&p), ColorDepth::TrueColor);
    for i in 0..8u8 {
        let s = style(&cell(TColor::Indexed(i), TColor::Default, true, false));
        assert_eq!(s.fg, Some(p.colors[usize::from(i) + 8]), "bold {i}");
        assert!(s.add_modifier.contains(Modifier::BOLD));
        let s = style(&cell(TColor::Indexed(i), TColor::Default, false, false));
        assert_eq!(s.fg, Some(p.colors[usize::from(i)]), "plain {i}");
    }
    let s = style(&cell(TColor::Indexed(9), TColor::Default, true, false));
    assert_eq!(s.fg, Some(p.colors[9]));
    let s = style(&cell(TColor::Indexed(100), TColor::Default, true, false));
    assert_eq!(s.fg, Some(Color::Indexed(100)));
    // A base background is never brightened by bold.
    let s = style(&cell(TColor::Default, TColor::Indexed(1), true, false));
    assert_eq!(s.bg, Some(p.colors[1]));
    // Inverse: red text on green, bold: the text is green, brightened; the background is red.
    let s = style(&cell(TColor::Indexed(1), TColor::Indexed(2), true, true));
    assert_eq!((s.fg, s.bg), (Some(p.colors[10]), Some(p.colors[1])));
    // Without a palette the indices go to the terminal as they are.
    let s = cell_style(
        &cell(TColor::Indexed(1), TColor::Default, true, false),
        None,
        ColorDepth::TrueColor,
    );
    assert_eq!(s.fg, Some(Color::Indexed(1)));
}

/// Each prompt gets its mark in the gutter column on its first row (success, failure, a prompt
/// waiting), the cells start one column further right and the PTY is one column narrower; the
/// marks stay on their prompt rows after a resize.
#[test]
fn marks_sit_in_a_gutter_left_of_the_cells_on_their_prompt_rows() {
    let script = format!("{}{}{PROMPT}", command("ok", 0), command("bad", 2));
    let (_d, mut app, _) = marked_app(&script, 3);
    let theme = Theme::default();
    for (w, h) in [(80, 24), (100, 30)] {
        let t = draw(&mut app, w, h);
        let area = app.layout.terminal;
        let y = grid_top(&app);
        let tab = &app.terminal.tabs[0];
        assert_eq!(
            tab.size().0,
            area.width - 1,
            "the PTY leaves the gutter column"
        );
        let buf = t.backend().buffer();
        let at = |row: usize| &buf[(area.x, y + row as u16)];
        let rows: Vec<usize> = tab.commands.iter().map(|m| m.row).collect();
        for (m, (symbol, fg, text)) in tab.commands.iter().zip([
            (MARK_SUCCESS, theme.term_mark_success, "$ ok"),
            (MARK_ERROR, theme.term_mark_error, "$ bad"),
            (MARK_PENDING, theme.term_mark_default, "$"),
        ]) {
            assert_eq!(at(m.row).symbol(), symbol, "{rows:?}");
            assert_eq!(at(m.row).fg, fg);
            let line = row_text(&t, y + m.row as u16);
            assert!(
                line.chars()
                    .skip(usize::from(area.x) + 1)
                    .collect::<String>()
                    .starts_with(text),
                "{line:?}"
            );
        }
        assert!(matches!(tab.commands[1].state, CommandState::Failed(2)));
        // Output rows carry no mark.
        assert_eq!(at(rows[0] + 1).symbol(), " ");
        // The program's cursor is right of the gutter, after the waiting prompt's "$ ".
        let cursor = tab.grid.cursor;
        assert_eq!(cursor.col, 2);
        assert_eq!(cursor.row, rows[2]);
    }
}

/// A terminal whose shell was not started through the integration scripts has no gutter: its
/// cells and its PTY keep the whole panel width.
#[test]
fn a_shell_without_integration_keeps_the_whole_width() {
    let (_d, mut app, _) = term_app();
    app.terminal
        .tabs
        .push(crate::terminal_tests::printed_tab("sh"));
    app.terminal.visible = true;
    let t = draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    assert_eq!(app.terminal.tabs[0].gutter(), 0);
    assert_eq!(app.terminal.tabs[0].size().0, area.width);
    assert!(row_text(&t, grid_top(&app)).starts_with("$ ls --color"));
}

/// The pointer on a mark shows VS Code's hover one row under it; anywhere else it goes. A press
/// on the cells selects from the cell under the pointer (the gutter does not shift it), a press
/// in the gutter from the first column.
#[test]
fn a_mark_shows_its_hover_and_the_gutter_never_shifts_the_cells() {
    let script = format!("{}{}{PROMPT}", command("ok", 0), command("bad", 2));
    let (_d, mut app, _) = marked_app(&script, 3);
    let area = app.layout.terminal;
    let y = grid_top(&app);
    let rows: Vec<u16> = app.terminal.tabs[0]
        .commands
        .iter()
        .map(|m| m.row as u16)
        .collect();
    app.handle_mouse(mouse(MouseEventKind::Moved, area.x, y + rows[1]));
    assert_eq!(app.terminal.tabs[0].mark_hover, Some(rows[1] as usize));
    let t = draw(&mut app, 80, 24);
    let hover = row_text(&t, y + rows[1] + 1);
    assert!(
        hover.contains("Command executed now, took ") && hover.contains("and failed (Exit Code 2)"),
        "{hover:?}"
    );
    // On a cell, or on a gutter row without a mark: no hover.
    app.handle_mouse(mouse(MouseEventKind::Moved, area.x + 3, y + rows[1]));
    assert_eq!(app.terminal.tabs[0].mark_hover, None);
    app.handle_mouse(mouse(MouseEventKind::Moved, area.x, y + rows[1] + 1));
    assert_eq!(app.terminal.tabs[0].mark_hover, None);
    let t = draw(&mut app, 80, 24);
    assert!(!row_text(&t, y + rows[1] + 1).contains("Command executed"));
    // The waiting prompt has no hover (VS Code shows none before the command ends).
    app.handle_mouse(mouse(MouseEventKind::Moved, area.x, y + rows[2]));
    let t = draw(&mut app, 80, 24);
    assert!(!crate::terminal_tests::frame_text(&t).contains("Command executed"));
    // A drag from screen column x+3 to x+5 copies grid cells 2..=4 of the "$ bad" row.
    let (_d2, mut app2, clip) = marked_app(&script, 3);
    let row = y + rows[1];
    app2.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x + 3,
        row,
    ));
    app2.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 5,
        row,
    ));
    app2.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        area.x + 5,
        row,
    ));
    assert_eq!(clip.contents().as_deref(), Some("bad"));
    // A press in the gutter starts at the first cell.
    app2.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), area.x, row));
    app2.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 4,
        row,
    ));
    app2.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        area.x + 4,
        row,
    ));
    assert_eq!(clip.contents().as_deref(), Some("$ ba"));
}

/// A mark on the last row shows its hover on the row above, and a narrow panel cuts the hover
/// at its edge instead of drawing past it.
#[test]
fn the_hover_of_a_mark_on_the_last_row_goes_above_and_stays_inside() {
    let (mut app, _) = crate::app_tests::test_app(std::path::Path::new("/p"));
    app.terminal.tabs.push(fake_tab("sh", TermStatus::Running));
    app.terminal.visible = true;
    draw(&mut app, 40, 12);
    let area = app.layout.terminal;
    let rows = usize::from(area.height - 1);
    let tab = &mut app.terminal.tabs[0];
    let last = rows.min(tab.grid.rows) - 1;
    assert!(last > 0, "the panel shows at least two grid rows");
    tab.show_commands(vec![CommandMark {
        row: last,
        state: CommandState::Failed(127),
        started: Some(Instant::now()),
        took: Some(Duration::from_millis(40)),
        current: false,
    }]);
    tab.mark_hover = Some(last);
    let t = draw(&mut app, 40, 12);
    let y = grid_top(&app);
    let above = row_text(&t, y + last as u16 - 1);
    let from = usize::from(area.x) + 1;
    let hover: String = above.chars().skip(from).collect();
    assert!(
        hover.starts_with(" Command executed now, took 40ms"),
        "{above:?}"
    );
    // Cut at the panel's right edge: its last cell is the hover's, nothing wraps.
    let theme = Theme::default();
    let edge = &t.backend().buffer()[(area.x + area.width - 1, y + last as u16 - 1)];
    assert_eq!(edge.bg, theme.popup.bg.unwrap());
    assert!(!row_text(&t, y + last as u16).contains("Exit Code"));
}

/// The hover's words follow VS Code's `fromNow` and `getDurationString` (date.ts).
#[test]
fn hover_words_follow_vs_code() {
    let s = Duration::from_secs;
    let cases = [
        (s(0), "now"),
        (s(29), "now"),
        (s(30), "30 secs ago"),
        (s(59), "59 secs ago"),
        (s(60), "1 min ago"),
        (s(90), "2 mins ago"),
        (s(3600), "1 hr ago"),
        (s(7 * 3600), "7 hrs ago"),
        (s(86_400), "1 day ago"),
        (s(8 * 86_400), "1 wk ago"),
        (s(40 * 86_400), "1 mo ago"),
        (s(800 * 86_400), "2 yrs ago"),
    ];
    for (d, want) in cases {
        assert_eq!(from_now(Lang::En, d), want, "{d:?}");
    }
    let ms = Duration::from_millis;
    for (d, want) in [
        (ms(40), "40ms"),
        (ms(999), "999ms"),
        (ms(1000), "1s"),
        (ms(3040), "3.04s"),
        (ms(60_000), "1 mins"),
        (ms(150_000), "3 mins"),
        (ms(3_600_000), "1 hrs"),
        (ms(90_000_000), "1 days"),
    ] {
        assert_eq!(duration_text(Lang::En, d), want, "{d:?}");
    }
    assert_eq!(from_now(Lang::Vi, s(120)), "2 phút trước");
    assert_eq!(duration_text(Lang::Vi, ms(120_000)), "2 phút");
    let now = Instant::now();
    let mark = |state, took| CommandMark {
        row: 0,
        state,
        started: now.checked_sub(s(45)),
        took,
        current: false,
    };
    let hover = |m: CommandMark| command_hover(Lang::En, &m, now);
    assert_eq!(
        hover(mark(CommandState::Success, Some(ms(40)))).as_deref(),
        Some("Command executed 45 secs ago and took 40ms")
    );
    assert_eq!(
        hover(mark(CommandState::Failed(3), Some(ms(3040)))).as_deref(),
        Some("Command executed 45 secs ago, took 3.04s and failed (Exit Code 3)")
    );
    assert_eq!(
        hover(mark(CommandState::Failed(-1), Some(ms(40)))).as_deref(),
        Some("Command executed 45 secs ago, took 40ms and failed")
    );
    assert_eq!(
        hover(mark(CommandState::Failed(3), None)).as_deref(),
        Some("Command executed 45 secs ago and failed (Exit Code 3)")
    );
    assert_eq!(
        hover(mark(CommandState::Success, None)).as_deref(),
        Some("Command executed 45 secs ago")
    );
    assert_eq!(hover(mark(CommandState::Running, None)), None);
    assert_eq!(hover(mark(CommandState::Pending, None)), None);
    assert_eq!(
        command_hover(Lang::Vi, &mark(CommandState::Failed(3), Some(ms(40))), now).as_deref(),
        Some("Lệnh đã chạy 45 giây trước, mất 40ms và bị lỗi (Mã thoát 3)")
    );
}

/// ctrl+up / ctrl+down in a focused terminal scroll from command to command (VS Code's Scroll
/// to Previous / Next Command); the target's mark is drawn in the focus colour; past the last
/// command the view is back at the bottom.
#[test]
fn ctrl_up_and_ctrl_down_scroll_from_command_to_command() {
    let mut script = String::new();
    for k in 0..6 {
        script.push_str(&command(&format!("c{k}"), 0));
        for _ in 0..6 {
            script.push_str("line\\n");
        }
    }
    script.push_str(PROMPT);
    let (_d, mut app, _) = marked_app(&script, 1);
    assert_eq!(app.terminal.tabs[0].scroll, 0);
    let ctrl = |code| KeyEvent::new(code, KeyModifiers::CONTROL);
    app.handle_key(ctrl(KeyCode::Up));
    let t = draw(&mut app, 80, 24);
    let tab = &app.terminal.tabs[0];
    assert!(tab.scroll > 0, "scrolled back to the last command");
    let current: Vec<&CommandMark> = tab.commands.iter().filter(|m| m.current).collect();
    assert_eq!(current.len(), 1, "{:?}", tab.commands);
    let row = current[0].row;
    assert!(
        tab.grid.row_text(row).starts_with("$ c5"),
        "{}",
        tab.grid.row_text(row)
    );
    let area = app.layout.terminal;
    let cell = &t.backend().buffer()[(area.x, grid_top(&app) + row as u16)];
    assert_eq!(cell.bg, Theme::default().focus.fg.unwrap());
    app.handle_key(ctrl(KeyCode::Up));
    draw(&mut app, 80, 24);
    let tab = &app.terminal.tabs[0];
    let current = tab.commands.iter().find(|m| m.current).unwrap();
    assert!(tab.grid.row_text(current.row).starts_with("$ c4"));
    app.handle_key(ctrl(KeyCode::Down));
    app.handle_key(ctrl(KeyCode::Down));
    draw(&mut app, 80, 24);
    assert_eq!(
        app.terminal.tabs[0].scroll, 0,
        "past the last command: the bottom"
    );
    // The commands run from the palette too, on the terminal with the keys.
    app.run_command(
        "terminal.scroll_to_prev_command",
        crate::commands::CmdArgs::None,
    );
    draw(&mut app, 80, 24);
    assert!(app.terminal.tabs[0].scroll > 0);
}

/// VS Code's `formatMessageForTerminal`: the exited line starts with a reversed ` * ` badge and
/// says the rest in the terminal's own colours, both actions still in view at 40 columns.
#[test]
fn the_exited_line_starts_with_vs_codes_badge() {
    let (_d, mut app) = crate::terminal_tests::snapshot_app();
    app.terminal.tabs[1] = fake_tab("htop", TermStatus::Exited(3));
    app.terminal.active = 1;
    let theme = Theme::default();
    for w in [80, 40] {
        let t = draw(&mut app, w, 12);
        let area = app.layout.terminal;
        let y = area.y + area.height - 1;
        let line = row_text(&t, y);
        let line = &line[area.x as usize..];
        assert!(line.starts_with(" *  "), "{line:?}");
        assert!(line.contains("exited 3") && line.contains("Enter") && line.contains("ctrl+w"));
        // D-UX4-29: the verbs stay while a form with them fits.
        assert!(line.contains("restart"), "{w}: {line:?}");
        let buf = t.backend().buffer();
        let badge = &buf[(area.x + 1, y)];
        assert_eq!((badge.fg, badge.bg), (theme.terminal_bg, theme.terminal_fg));
        let text = &buf[(area.x + 5, y)];
        assert_eq!((text.fg, text.bg), (theme.terminal_fg, theme.terminal_bg));
    }
}

/// D-UX4-28: in a tab whose shell marks no commands (sh, fish, SSH) ctrl+up / ctrl+down go to
/// the program, and the palette commands leave the view where it is.
#[test]
fn without_marks_ctrl_up_and_ctrl_down_go_to_the_program() {
    use crate::terminal_tests::{ctrl_backtick, typ, wait_text};
    let (_d, mut app, _) = term_app();
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    wait_text(&app, "$");
    assert_eq!(app.terminal.tabs[0].gutter(), 0, "/bin/sh marks nothing");
    // Lines in the history: a jump to its top would move the view.
    typ(&mut app, "seq 1 60\n");
    wait_text(&app, "59");
    app.run_command(
        "terminal.scroll_to_prev_command",
        crate::commands::CmdArgs::None,
    );
    draw(&mut app, 80, 24);
    assert_eq!(app.terminal.tabs[0].scroll, 0, "the view stays");
    typ(&mut app, "cat -v\n");
    wait_text(&app, "cat -v");
    app.ran.clear();
    let ctrl = |code| KeyEvent::new(code, KeyModifiers::CONTROL);
    app.handle_key(ctrl(KeyCode::Up));
    app.handle_key(ctrl(KeyCode::Down));
    typ(&mut app, "x\n");
    wait_text(&app, "^[[1;5A^[[1;5Bx");
    assert!(
        !app.ran.iter().any(|c| c.contains("command")),
        "{:?}",
        app.ran
    );
}
