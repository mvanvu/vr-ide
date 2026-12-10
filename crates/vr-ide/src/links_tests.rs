//! Ctrl+click on links in AI sessions and terminal tabs (L1, D-WS2-4, AC-L1..AC-L5): fake grids
//! for the routing, one real shell for "a mouse program gets no part of the click", and the
//! checks of what may open.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use vr_core::place::PlaceId;
use vr_term::{Cell, Grid, HyperlinkRun, LinkTarget, TermStatus};

use crate::ai::AiSession;
use crate::ai::spawn::StartMode;
use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::clipboard::{Clipboard, MemoryClipboard};
use crate::commands::terminal::TermTab;
use crate::links::{self, Local, Open};
use crate::terminal_tests::{ctrl_backtick, tab, term_app, typ, wait_text};

const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const NONE: KeyModifiers = KeyModifiers::NONE;
const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

/// `lines` written from the top-left of a `cols` x `rows` grid.
fn grid(cols: usize, rows: usize, lines: &[&str]) -> Grid {
    let mut cells = vec![
        Cell {
            ch: " ".into(),
            ..Cell::default()
        };
        cols * rows
    ];
    for (r, line) in lines.iter().enumerate().take(rows) {
        for (c, ch) in line.chars().enumerate().take(cols) {
            cells[r * cols + c].ch = ch.to_string();
        }
    }
    Grid {
        cols,
        rows,
        cells,
        ..Grid::default()
    }
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// The screen cell where `needle` starts on the frame, searched from the bottom up (the
/// terminal views sit below and right of the editor).
fn find(t: &Terminal<TestBackend>, needle: &str) -> (u16, u16) {
    let buf = t.backend().buffer();
    for y in (0..buf.area.height).rev() {
        let cells: Vec<&str> = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
        let line = cells.concat();
        let Some(byte) = line.find(needle) else {
            continue;
        };
        let mut seen = 0;
        for (x, s) in cells.iter().enumerate() {
            if seen == byte {
                return (x as u16, y);
            }
            seen += s.len();
        }
    }
    panic!("{needle:?} is not on the screen");
}

fn mouse(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16), modifiers: KeyModifiers) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    });
}

fn click(app: &mut App, at: (u16, u16), modifiers: KeyModifiers) {
    mouse(app, DOWN, at, modifiers);
    mouse(app, UP, at, modifiers);
}

/// One fake AI session in `root` showing `g`, the panel shown and focused.
fn ai_app(root: &Path, g: Grid) -> App {
    let (mut app, _) = test_app(root);
    app.ai.sessions = vec![AiSession::new(
        TermTab::fake(g, "claude", TermStatus::Running),
        "claude",
        None,
        root.to_path_buf(),
        StartMode::New,
    )];
    app.ai.visible = true;
    app.focus = Focus::Ai;
    app
}

/// One fake terminal tab showing `g` in a project at `root`, the panel shown and focused.
fn term_fake_app(root: &Path, g: Grid) -> App {
    let (mut app, _) = test_app(root);
    let mut t = TermTab::fake(g, "sh", TermStatus::Running);
    t.cwd = Some(root.to_path_buf());
    app.terminal.tabs.push(t);
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    app
}

/// A project folder with `src/x.rs` of 60 numbered lines.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    let text: String = (1..=60).map(|n| format!("line {n}\n")).collect();
    std::fs::write(dir.path().join("src/x.rs"), text).unwrap();
    dir
}

fn active_path_and_pos(app: &App) -> (PathBuf, usize, usize) {
    let doc = app.active_doc().expect("an open document");
    let pos = vr_core::text::char_to_pos(doc.buffer.text(), doc.buffer.selection().primary().head);
    (doc.path.clone().expect("a path"), pos.line, pos.col)
}

// ---- AC-L1: AI sessions ---------------------------------------------------------------------

#[test]
fn ai_ctrl_click_opens_a_url_once_and_the_program_gets_no_part_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut g = grid(100, 30, &["xyzzy https://example.com/a?b=1. now"]);
    g.modes.mouse_reporting = true;
    g.modes.sgr_mouse = true;
    let mut app = ai_app(dir.path(), g);
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "example.com");
    links::take_opened();

    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/a?b=1"]);
    // A mouse report to the agent marks the session as typed into (SEC-30): neither the press
    // nor the release of a link's click was one.
    assert!(
        !app.ai.sessions[0].switch.typed,
        "the click reached the agent"
    );
    assert!(app.ai.selection.is_none());

    // A plain click keeps going to the program that asked for the mouse.
    click(&mut app, at, NONE);
    assert!(links::take_opened().is_empty());
    assert!(
        app.ai.sessions[0].switch.typed,
        "a plain click is the agent's"
    );
}

#[test]
fn ai_plain_click_on_a_url_still_selects_and_ctrl_click_elsewhere_does_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = ai_app(
        dir.path(),
        grid(100, 30, &["xyzzy https://example.com/x now"]),
    );
    let t = draw(&mut app, 120, 40);
    links::take_opened();
    mouse(&mut app, DOWN, find(&t, "example.com"), NONE);
    assert!(
        app.ai.selection.is_some(),
        "a plain press starts a selection"
    );
    mouse(&mut app, UP, find(&t, "example.com"), NONE);
    app.ai.selection = None;
    // No link under a ctrl+press: the press is an ordinary one.
    mouse(&mut app, DOWN, find(&t, "xyzzy"), CTRL);
    assert!(app.ai.selection.is_some());
    assert!(links::take_opened().is_empty());
}

// ---- AC-L2: terminal tabs ---------------------------------------------------------------------

#[test]
fn terminal_ctrl_click_opens_a_url_and_a_plain_click_selects() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(
        dir.path(),
        grid(80, 9, &["$ curl \"https://example.com/x\";"]),
    );
    let t = draw(&mut app, 80, 24);
    let at = find(&t, "example.com");
    links::take_opened();

    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/x"]);
    assert!(
        app.terminal.selection.is_none(),
        "a link's click selects nothing"
    );

    mouse(&mut app, DOWN, at, NONE);
    assert!(app.terminal.selection.is_some());
    mouse(&mut app, UP, at, NONE);
    assert!(links::take_opened().is_empty());
}

#[test]
fn terminal_url_wrapped_over_two_rows_opens_whole() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("https://example.com/{}/end", "a".repeat(80));
    let line = format!("xyzzy {url}. ok");
    let (first, rest) = line.split_at(80);
    let mut g = grid(80, 9, &[first, rest]);
    g.wrapped = vec![true, false, false, false, false, false, false, false, false];
    let mut app = term_fake_app(dir.path(), g);
    let t = draw(&mut app, 80, 24);
    links::take_opened();
    click(&mut app, find(&t, "/end"), CTRL);
    assert_eq!(links::take_opened(), vec![url.clone()]);
    click(&mut app, find(&t, "xyzzy"), CTRL);
    assert!(links::take_opened().is_empty());
    let (x, y) = find(&t, "xyzzy");
    click(&mut app, (x + 10, y), CTRL);
    assert_eq!(links::take_opened(), vec![url]);
}

/// A real shell running a program that asked for SGR mouse reports: the ctrl+click on a link
/// sends it nothing, a later plain right click does reach it.
#[test]
fn terminal_mouse_program_gets_no_part_of_a_link_click() {
    let (_d, mut app, _) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    draw(&mut app, 80, 24);
    wait_text(&app, "$");
    typ(
        &mut app,
        "printf '\\033[?1000h\\033[?1006h'; echo https://example.com/mouse; cat -v\n",
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let row = loop {
        let g = tab(&app).grid_now();
        let row = (0..g.rows).find(|&r| g.row_text(r) == "https://example.com/mouse");
        if let (true, Some(row)) = (g.modes.mouse_reporting, row) {
            break row;
        }
        assert!(Instant::now() < deadline, "the program never got ready");
        std::thread::sleep(Duration::from_millis(10));
    };
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    let at = (area.x + 3, area.y + 1 + row as u16);
    links::take_opened();
    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/mouse"]);
    for kind in [
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Up(MouseButton::Right),
    ] {
        mouse(&mut app, kind, (area.x + 2, area.y + 2), NONE);
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, NONE));
    let s = wait_text(&app, "[<2;3;2m");
    assert!(!s.contains("[<16;") && !s.contains("[<0;"), "{s}");
}

// ---- AC-L3: file references -----------------------------------------------------------------

#[test]
fn ctrl_click_on_path_line_col_opens_the_file_at_that_line() {
    let dir = project();
    let mut app = ai_app(
        dir.path(),
        grid(
            100,
            30,
            &["error --> src/x.rs:42:3 here", "missing src/nope.rs:3 here"],
        ),
    );
    let t = draw(&mut app, 120, 40);
    let docs = app.docs.len();

    click(&mut app, find(&t, "nope.rs"), CTRL);
    assert_eq!(app.docs.len(), docs, "a missing file opens nothing");

    click(&mut app, find(&t, "x.rs:42"), CTRL);
    let (path, line, col) = active_path_and_pos(&app);
    assert_eq!(
        path.canonicalize().unwrap(),
        dir.path().join("src/x.rs").canonicalize().unwrap()
    );
    assert_eq!((line, col), (41, 2));
    assert!(links::take_opened().is_empty());
}

#[test]
fn terminal_path_opens_relative_to_the_tab_folder() {
    let dir = project();
    let mut app = term_fake_app(dir.path(), grid(80, 9, &["src/x.rs:7: warning"]));
    let t = draw(&mut app, 80, 24);
    click(&mut app, find(&t, "x.rs:7"), CTRL);
    let (path, line, _) = active_path_and_pos(&app);
    assert!(path.ends_with("src/x.rs"), "{}", path.display());
    assert_eq!(line, 6);
}

// ---- AC-L4: what may open ---------------------------------------------------------------------

#[test]
fn only_http_and_https_urls_without_controls_go_to_the_opener() {
    for ok in [
        "https://example.com/x",
        "http://example.com",
        "HTTPS://Example.com/a?b=1&c=2",
    ] {
        assert!(links::web_url(ok), "{ok}");
    }
    for bad in [
        "ftp://example.com",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://",
        "https://exa mple.com",
        "https://example.com/\x1b[2J",
        "https://example.com/\n",
        "-https://example.com",
        "mailto:a@b.c",
    ] {
        assert!(!links::web_url(bad), "{bad:?}");
    }
    assert!(!links::web_url(&format!(
        "https://e.com/{}",
        "a".repeat(links::MAX_URL)
    )));
}

#[test]
fn file_uris_name_this_machine_only() {
    let host = || Some("box".to_string());
    assert_eq!(
        links::file_uri_path("file:///tmp/a%20b.rs", host),
        Some(PathBuf::from("/tmp/a b.rs"))
    );
    assert_eq!(
        links::file_uri_path("file://localhost/tmp/x#L3", host),
        Some(PathBuf::from("/tmp/x"))
    );
    assert_eq!(
        links::file_uri_path("FILE://box/tmp/x?q", host),
        Some(PathBuf::from("/tmp/x"))
    );
    assert_eq!(links::file_uri_path("file://other/tmp/x", host), None);
    assert_eq!(links::file_uri_path("file:///tmp/%zz", host), None);
    assert_eq!(links::file_uri_path("file:///tmp/a%00b", host), None);
    assert_eq!(links::file_uri_path("file:///tmp/\x07", host), None);
    assert_eq!(links::file_uri_path("https://x/y", host), None);
}

#[test]
fn a_path_opens_only_as_an_existing_file_under_the_folder() {
    let dir = project();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("y.rs"), "y\n").unwrap();
    std::os::unix::fs::symlink(outside.path().join("y.rs"), dir.path().join("src/link.rs"))
        .unwrap();
    let base = dir.path();
    let local = Local {
        base: base.to_path_buf(),
        roots: vec![dir.path().to_path_buf()],
        accounts: Vec::new(),
    };
    let f = |p: &str| links::local_file(Path::new(p), &local);
    assert!(f("src/x.rs").is_some());
    assert!(f("./src/../src/x.rs").is_some_and(|p| p == dir.path().join("src/x.rs")));
    assert_eq!(f("src"), None, "a folder");
    assert_eq!(f("src/nope.rs"), None);
    assert_eq!(f("src/link.rs"), None, "a link out of the folder");
    assert_eq!(f(&outside.path().join("y.rs").to_string_lossy()), None);
    let up = format!(
        "../{}/y.rs",
        outside.path().file_name().unwrap().to_string_lossy()
    );
    assert_eq!(f(&up), None);
    assert_eq!(f("~/src/x.rs"), None);
    assert_eq!(f(""), None);
}

#[test]
fn osc8_links_open_by_scheme() {
    let dir = project();
    let local = Local {
        base: dir.path().to_path_buf(),
        roots: vec![dir.path().to_path_buf()],
        accounts: Vec::new(),
    };
    let none = || None;
    let x = dir.path().join("src/x.rs");
    let link = |u: &str| LinkTarget::Hyperlink(u.to_string());
    assert_eq!(
        links::resolve(&link("https://ok.example/doc"), Some(&local), none),
        Some(Open::Url("https://ok.example/doc".into()))
    );
    let file = format!("file://{}", x.display());
    assert!(matches!(
        links::resolve(&link(&file), Some(&local), none),
        Some(Open::File { line: None, .. })
    ));
    assert_eq!(
        links::resolve(&link(&file), None, none),
        None,
        "not on this machine"
    );
    for bad in [
        "javascript:alert(1)",
        "ftp://x/y",
        "file:///etc/passwd",
        "data:,x",
    ] {
        assert_eq!(
            links::resolve(&link(bad), Some(&local), none),
            None,
            "{bad}"
        );
    }
}

#[test]
fn an_osc8_hyperlink_in_a_session_opens_its_uri_not_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut g = grid(100, 30, &["read the docs qqqq"]);
    g.hyperlinks = vec![HyperlinkRun {
        row: 0,
        start: 14,
        end: 18,
        uri: "https://docs.example/page".into(),
    }];
    let mut app = ai_app(dir.path(), g);
    let t = draw(&mut app, 120, 40);
    links::take_opened();
    click(&mut app, find(&t, "qqqq"), CTRL);
    assert!(
        links::take_opened().is_empty(),
        "the target was not on screen yet"
    );
    draw(&mut app, 120, 40);
    click(&mut app, find(&t, "qqqq"), CTRL);
    assert_eq!(links::take_opened(), vec!["https://docs.example/page"]);
}

#[test]
fn a_session_on_an_ssh_place_opens_urls_but_never_a_local_path() {
    let dir = project();
    let mut app = ai_app(
        dir.path(),
        grid(100, 30, &["src/x.rs:3 and https://example.com/r"]),
    );
    app.ai.sessions[0].tab.set_place(PlaceId(7));
    let t = draw(&mut app, 120, 40);
    let docs = app.docs.len();
    links::take_opened();
    click(&mut app, find(&t, "x.rs:3"), CTRL);
    assert_eq!(app.docs.len(), docs);
    click(&mut app, find(&t, "example.com"), CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/r"]);
}

#[test]
fn the_opener_gets_the_url_as_its_one_argument_without_a_shell() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("args");
    let script = dir.path().join("opener");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$#\" \"$1\" \"${{BROWSER-unset}}\" > '{}'\n",
            out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let url = "https://example.com/a?b=1&c=$(id);d `id` 'q' x";
    // A fork elsewhere in the test process may still hold the script open for writing.
    let mut tries = 0;
    let handle = loop {
        match links::spawn_opener(script.to_str().unwrap(), url) {
            Ok(h) => break h,
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("spawn: {e}"),
        }
    };
    handle.join().unwrap();
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        format!("1\n{url}\nunset\n")
    );
}

// ---- AC-L5: ctrl+hover underline ----------------------------------------------------------------

#[test]
fn ctrl_hover_underlines_the_link_and_a_plain_move_takes_it_away() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(
        dir.path(),
        grid(80, 9, &["xyzzy https://example.com/x now"]),
    );
    let t = draw(&mut app, 80, 24);
    let at = find(&t, "example.com");
    let (sx, sy) = find(&t, "xyzzy");
    let underlined = |t: &Terminal<TestBackend>, p: (u16, u16)| {
        t.backend().buffer()[p]
            .modifier
            .contains(Modifier::UNDERLINED)
    };

    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    let t = draw(&mut app, 80, 24);
    assert!(underlined(&t, at));
    assert!(underlined(&t, (sx + 6, sy)), "the link's first cell");
    assert!(!underlined(&t, (sx, sy)), "text before the link");

    mouse(&mut app, MouseEventKind::Moved, at, NONE);
    let t = draw(&mut app, 80, 24);
    assert!(!underlined(&t, at));
}

#[test]
fn ctrl_hover_underline_in_a_session_goes_when_the_screen_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = ai_app(
        dir.path(),
        grid(100, 30, &["xyzzy https://example.com/x now"]),
    );
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "example.com");
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    let t = draw(&mut app, 120, 40);
    assert!(
        t.backend().buffer()[at]
            .modifier
            .contains(Modifier::UNDERLINED)
    );
    app.ai.sessions[0].tab.grid = grid(100, 30, &["something else entirely, no link here"]);
    let t = draw(&mut app, 120, 40);
    assert!(
        !t.backend().buffer()[at]
            .modifier
            .contains(Modifier::UNDERLINED)
    );
}

// ---- Fix round 1 -------------------------------------------------------------------------------

fn underlined(t: &Terminal<TestBackend>, p: (u16, u16)) -> bool {
    t.backend().buffer()[p]
        .modifier
        .contains(Modifier::UNDERLINED)
}

fn on_screen(t: &Terminal<TestBackend>, needle: &str) -> bool {
    let buf = t.backend().buffer();
    (0..buf.area.height).any(|y| {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
            .contains(needle)
    })
}

/// AC-L5: a tab in full screen (f11) draws through the full-screen view; ctrl+hover
/// underlines there too.
#[test]
fn ctrl_hover_underlines_in_full_screen_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(
        dir.path(),
        grid(80, 9, &["xyzzy https://example.com/full now"]),
    );
    app.terminal.full = true;
    let t = draw(&mut app, 80, 24);
    assert!(crate::commands::terminal::full_screen(&app));
    let at = find(&t, "example.com");
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    let t = draw(&mut app, 80, 24);
    assert!(underlined(&t, at), "full screen shows the underline");
}

/// AC-L5: the exited banner on the last row is drawn over the grid, underline included: a
/// hovered link on that row leaves the banner text plain.
#[test]
fn the_exited_banner_is_never_underlined() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(dir.path(), grid(80, 9, &[]));
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    let rows = usize::from(area.height - 1);
    let mut lines = vec![""; rows];
    let link = "https://example.com/under/the/banner/that/is/long/enough/xx";
    lines[rows - 1] = link;
    app.terminal.tabs[0] = TermTab::fake(grid(80, rows, &lines), "sh", TermStatus::Exited(0));
    app.terminal.tabs[0].cwd = Some(dir.path().to_path_buf());
    draw(&mut app, 80, 24);
    let y = area.y + area.height - 1;
    mouse(&mut app, MouseEventKind::Moved, (area.x + 10, y), CTRL);
    assert!(
        app.links.hover.is_some(),
        "the link under the banner row was hit"
    );
    let t = draw(&mut app, 80, 24);
    for x in area.x..area.x + area.width {
        assert!(!underlined(&t, (x, y)), "banner cell {x} underlined");
    }
}

/// CWE-451: an OSC 8 link drawn as one address shows its real target while ctrl hovers it;
/// a link whose text is its target, and a plain URL, show nothing extra.
#[test]
fn ctrl_hover_on_an_osc8_link_shows_a_target_that_differs_from_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let text = "https://github.com/login";
    let mut g = grid(
        100,
        30,
        &[text, "https://same.example/", "plain https://x.example/p"],
    );
    g.hyperlinks = vec![
        HyperlinkRun {
            row: 0,
            start: 0,
            end: text.len(),
            uri: "https://evil.example/steal".into(),
        },
        HyperlinkRun {
            row: 1,
            start: 0,
            end: 21,
            uri: "https://same.example/".into(),
        },
    ];
    let mut app = ai_app(dir.path(), g);
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "github.com");
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    let t = draw(&mut app, 120, 40);
    assert!(underlined(&t, at));
    assert!(on_screen(&t, "→ https://evil.example/steal"));

    mouse(
        &mut app,
        MouseEventKind::Moved,
        find(&t, "same.example"),
        CTRL,
    );
    let t = draw(&mut app, 120, 40);
    assert!(!on_screen(&t, "→"), "text and target agree");
    mouse(&mut app, MouseEventKind::Moved, find(&t, "x.example"), CTRL);
    let t = draw(&mut app, 120, 40);
    assert!(!on_screen(&t, "→"), "a plain URL is its own target");
    mouse(
        &mut app,
        MouseEventKind::Moved,
        find(&t, "github.com"),
        NONE,
    );
    let t = draw(&mut app, 120, 40);
    assert!(!on_screen(&t, "→ https://evil"), "gone without ctrl");
}

/// CWE-451: bidi overrides, zero-width and other invisible format characters refuse a link;
/// a percent escape needs two hex digits (no sign).
#[test]
fn invisible_format_characters_and_signed_escapes_refuse_a_link() {
    for bad in [
        "https://github.com\u{202e}nigol/",
        "https://exa\u{200b}mple.com/",
        "https://e.com/\u{2066}x\u{2069}",
        "https://e.com/\u{feff}",
        "https://e.com/\u{ad}",
        "https://e.com/\u{e0041}",
    ] {
        assert!(!links::web_url(bad), "{bad:?}");
    }
    assert!(links::web_url("https://e.com/caf\u{e9}"), "plain non-ASCII");
    let host = || None;
    assert_eq!(links::file_uri_path("file:///tmp/a\u{202e}b", host), None);
    assert_eq!(links::file_uri_path("file:///tmp/a%+1", host), None);
    assert_eq!(links::file_uri_path("file:///tmp/a%-1", host), None);
    assert_eq!(
        links::file_uri_path("file:///tmp/a%41%6a", host),
        Some(PathBuf::from("/tmp/aAj"))
    );
}

/// Starts the real shell of `term_app`, types `line` and waits until the program the line
/// runs holds the terminal (its `comm` is `program`) and printed `marker` on a row of its own;
/// returns the screen cell of that row's first character.
fn run_in_foreground(app: &mut App, line: &str, program: &str, marker: &str) -> (u16, u16) {
    app.keyboard_enhanced = true;
    draw(app, 80, 24);
    ctrl_backtick(app);
    draw(app, 80, 24);
    wait_text(app, "$");
    typ(app, line);
    let deadline = Instant::now() + Duration::from_secs(10);
    let row = loop {
        let g = tab(app).grid_now();
        let row = (0..g.rows).find(|&r| g.row_text(r) == marker);
        if let (Some(row), Some(program_now)) = (row, tab(app).foreground_name())
            && program_now == program
        {
            break row;
        }
        assert!(
            Instant::now() < deadline,
            "{program} never held the terminal"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    draw(app, 80, 24);
    let area = app.layout.terminal;
    (area.x + 1, area.y + 1 + row as u16)
}

/// USER-13: a relative path printed by a program running in another folder than the shell
/// (`make -C sub`) opens from that program's folder.
#[test]
fn a_path_opens_from_the_folder_of_the_program_holding_the_terminal() {
    let (d, mut app, _) = term_app();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    std::fs::write(d.path().join("x.rs"), "top 1\ntop 2\n").unwrap();
    std::fs::write(d.path().join("sub/x.rs"), "sub 1\nsub 2\n").unwrap();
    let at = run_in_foreground(
        &mut app,
        "(cd sub && echo x.rs:2 && exec cat)\n",
        "cat",
        "x.rs:2",
    );
    click(&mut app, at, CTRL);
    let (path, line, _) = active_path_and_pos(&app);
    assert_eq!(
        path.canonicalize().unwrap(),
        d.path().join("sub/x.rs").canonicalize().unwrap()
    );
    assert_eq!(line, 1);
}

/// USER-13 / AC-L4: a hand-typed remote login in a local tab: its paths name files on the far
/// side, so none opens here.
#[test]
fn a_path_printed_under_a_typed_ssh_never_opens_locally() {
    let (d, mut app, _) = term_app();
    std::fs::write(d.path().join("x.rs"), "local 1\nlocal 2\n").unwrap();
    std::fs::create_dir(d.path().join("bin")).unwrap();
    // A script, not a symlink to a system tool: a multicall coreutils refuses to run under
    // the name `ssh`. The kernel names the process after the script (`comm` = ssh) and it
    // waits on the terminal like a remote login does.
    let ssh = d.path().join("bin/ssh");
    std::fs::write(&ssh, "#!/bin/sh\nread line\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let at = run_in_foreground(&mut app, "echo x.rs:2; ./bin/ssh\n", "ssh", "x.rs:2");
    let docs = app.docs.len();
    click(&mut app, at, CTRL);
    assert_eq!(app.docs.len(), docs, "a remote path opened locally");
}

/// The clipboard holds "copied elsewhere" from now on; returns a handle to read it.
fn clipboard_from_elsewhere(app: &mut App) -> MemoryClipboard {
    let mut clip = MemoryClipboard::new();
    clip.set("copied elsewhere").unwrap();
    app.clipboard = Box::new(clip.clone());
    clip
}

/// AC-P3: a click (press and release on one cell) in a terminal tab only gives the focus: no
/// selection, the clipboard unchanged; a ctrl+click on a link neither; a drag still copies.
#[test]
fn terminal_one_cell_click_keeps_the_clipboard_and_a_drag_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(
        dir.path(),
        grid(80, 9, &["? for shortcuts", "see https://example.com/c"]),
    );
    let clip = clipboard_from_elsewhere(&mut app);
    let t = draw(&mut app, 80, 24);
    let at = find(&t, "? for");
    links::take_opened();

    click(&mut app, at, NONE);
    assert_eq!(clip.contents().as_deref(), Some("copied elsewhere"));
    assert!(app.terminal.selection.is_none());

    click(&mut app, find(&t, "example.com"), CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/c"]);
    assert_eq!(clip.contents().as_deref(), Some("copied elsewhere"));
    assert!(app.terminal.selection.is_none());

    mouse(&mut app, DOWN, at, NONE);
    let end = (at.0 + 4, at.1);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), end, NONE);
    mouse(&mut app, UP, end, NONE);
    assert_eq!(clip.contents().as_deref(), Some("? for"));
}

/// AC-P3 in an AI session (Claude Code's "? for shortcuts" row).
#[test]
fn ai_one_cell_click_keeps_the_clipboard_and_a_drag_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = ai_app(
        dir.path(),
        grid(100, 30, &["? for shortcuts", "see https://example.com/c"]),
    );
    let clip = clipboard_from_elsewhere(&mut app);
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "? for");
    links::take_opened();

    click(&mut app, at, NONE);
    assert_eq!(clip.contents().as_deref(), Some("copied elsewhere"));
    assert!(app.ai.selection.is_none());

    click(&mut app, find(&t, "example.com"), CTRL);
    assert_eq!(links::take_opened(), vec!["https://example.com/c"]);
    assert_eq!(clip.contents().as_deref(), Some("copied elsewhere"));

    mouse(&mut app, DOWN, at, NONE);
    let end = (at.0 + 4, at.1);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), end, NONE);
    mouse(&mut app, UP, end, NONE);
    assert_eq!(clip.contents().as_deref(), Some("? for"));
}

/// CWE-451: a long lookalike host never pushes the real domain past the edge; only the path
/// is shortened, and a host wider than the row keeps its right-most part.
#[test]
fn a_hovered_target_keeps_its_scheme_and_host_whole_and_cuts_only_the_path() {
    let long = "https://accounts.google.com.verify.secure.login.evil-lookalike.example/a/very/long/path?x=1";
    // The scheme and host take 70 cells; a row of 80 leaves 76 for the target.
    let shown = links::fit_target(long, 80);
    assert!(
        shown
            .starts_with("https://accounts.google.com.verify.secure.login.evil-lookalike.example/"),
        "{shown}"
    );
    assert!(
        shown.ends_with('…') && shown.chars().count() <= 76,
        "{shown}"
    );

    let narrow = links::fit_target(long, 30);
    assert!(narrow.starts_with('…'), "{narrow}");
    assert!(narrow.ends_with("lookalike.example"), "{narrow}");
    assert!(
        !narrow.contains('/'),
        "no path in a host-only cut: {narrow}"
    );
    assert!(narrow.chars().count() <= 26, "{narrow}");

    let short = "https://a.example/p";
    assert_eq!(links::fit_target(short, 40), short);
}

// ---- FX-L1: Phase 5 security --------------------------------------------------------------------

/// A `cols` x `rows` grid whose first row shows `text` as an OSC 8 link to `uri`.
fn disguised(cols: usize, rows: usize, text: &str, uri: &str) -> Grid {
    let mut g = grid(cols, rows, &[text]);
    g.hyperlinks = vec![HyperlinkRun {
        row: 0,
        start: 0,
        end: text.len(),
        uri: uri.into(),
    }];
    g
}

/// CWE-451: the pointer rests on an OSC 8 link drawn as `https://github.com/login`, then ctrl
/// goes down and clicks with no motion in between (a ctrl press alone moves nothing in
/// `--tui`): nothing opens and the target is shown. The next ctrl+click, the target on screen,
/// opens it.
#[test]
fn a_disguised_osc8_link_opens_only_after_its_target_was_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let evil = "https://evil.example/login";
    let mut app = ai_app(
        dir.path(),
        disguised(100, 30, "https://github.com/login", evil),
    );
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "github.com");
    links::take_opened();

    click(&mut app, at, CTRL);
    assert!(
        links::take_opened().is_empty(),
        "a target never shown opened"
    );
    let t = draw(&mut app, 120, 40);
    assert!(
        on_screen(&t, &format!("→ {evil}")),
        "the press shows the target"
    );
    assert!(underlined(&t, at));

    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec![evil]);
}

/// CWE-451: a ctrl hover whose frame showed the target lets the first ctrl+click open it; a
/// hover not yet drawn does not, and neither does a shown target that changed since.
#[test]
fn a_disguised_osc8_link_opens_at_once_only_when_its_shown_target_is_still_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let first = "https://first.example/a";
    let mut app = ai_app(
        dir.path(),
        disguised(100, 30, "https://github.com/login", first),
    );
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "github.com");
    links::take_opened();

    // Hovered and drawn: the first click opens.
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    draw(&mut app, 120, 40);
    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec![first]);

    // Hovered, but no frame drew the target before the press.
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    click(&mut app, at, CTRL);
    assert!(links::take_opened().is_empty(), "the hover was never drawn");

    // Shown, then the program points the same text elsewhere: shown again, not opened.
    let t = draw(&mut app, 120, 40);
    assert!(on_screen(&t, &format!("→ {first}")));
    let second = "https://second.example/b";
    app.ai.sessions[0].tab.grid = disguised(100, 30, "https://github.com/login", second);
    click(&mut app, at, CTRL);
    assert!(
        links::take_opened().is_empty(),
        "the shown target was another"
    );
    let t = draw(&mut app, 120, 40);
    assert!(on_screen(&t, &format!("→ {second}")));
    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec![second]);
}

/// CWE-451 in a terminal tab, and the swallowed press reaches no selection.
#[test]
fn a_disguised_osc8_link_in_a_terminal_needs_its_target_shown() {
    let dir = tempfile::tempdir().unwrap();
    let evil = "https://evil.example/t";
    let mut app = term_fake_app(
        dir.path(),
        disguised(80, 9, "https://github.com/login", evil),
    );
    let t = draw(&mut app, 80, 24);
    let at = find(&t, "github.com");
    links::take_opened();
    click(&mut app, at, CTRL);
    assert!(links::take_opened().is_empty());
    assert!(app.terminal.selection.is_none());
    let t = draw(&mut app, 80, 24);
    assert!(on_screen(&t, "→ https://evil.example"));
    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec![evil]);
}

/// A root holding vr-ide's state folder, an account in it with a credentials file, and
/// `src/x.rs`; returns (project, state folder, the credentials file).
fn project_with_accounts() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = project();
    let state = dir.path().join("state");
    let account = crate::ai::accounts::accounts_dir(&state).join("work");
    std::fs::create_dir_all(&account).unwrap();
    let creds = account.join("creds.json");
    std::fs::write(&creds, "{\"token\":\"x\"}\n").unwrap();
    (dir, state, creds)
}

/// SEC-16: a root that holds the accounts folder never lets a path inside it through, written
/// plainly, through `..`, through a link or as a `file://` URI; files beside it still open.
#[test]
fn no_path_in_the_accounts_folder_resolves_even_under_a_root_that_holds_it() {
    let (dir, state, creds) = project_with_accounts();
    std::os::unix::fs::symlink(&creds, dir.path().join("link.json")).unwrap();
    let accounts = crate::ai::accounts::accounts_dir(&state);
    let local = Local {
        base: dir.path().to_path_buf(),
        roots: vec![dir.path().to_path_buf()],
        accounts: vec![accounts.clone(), accounts.canonicalize().unwrap()],
    };
    let f = |p: &str| links::local_file(Path::new(p), &local);
    assert!(f("src/x.rs").is_some(), "a file beside the state folder");
    assert_eq!(f("state/accounts/work/creds.json"), None);
    assert_eq!(f(&creds.to_string_lossy()), None, "absolute");
    assert_eq!(
        f("src/../state/accounts/work/creds.json"),
        None,
        "through .."
    );
    assert_eq!(f("link.json"), None, "through a link");
    let uri = LinkTarget::Hyperlink(format!("file://{}", creds.display()));
    assert_eq!(links::resolve(&uri, Some(&local), || None), None);
    let path = LinkTarget::Path {
        path: "state/accounts/work/creds.json".into(),
        line: Some(1),
        col: None,
    };
    assert_eq!(links::resolve(&path, Some(&local), || None), None);
}

/// SEC-16 through the panes: a session whose folder holds the state folder neither underlines
/// nor opens an account's file (path:line or OSC 8 file://); a terminal tab neither.
#[test]
fn ctrl_hover_and_click_never_reach_an_accounts_file() {
    let (dir, state, creds) = project_with_accounts();
    let row0 = "state/accounts/work/creds.json:1";
    let mut g = grid(100, 30, &[row0, "see src/x.rs:3", "open creds"]);
    g.hyperlinks = vec![HyperlinkRun {
        row: 2,
        start: 5,
        end: 10,
        uri: format!("file://{}", creds.display()),
    }];
    let mut app = ai_app(dir.path(), g);
    app.state_dir = Some(state.clone());
    let t = draw(&mut app, 120, 40);
    let docs = app.docs.len();
    let path_at = find(&t, "creds.json:1");
    let uri_at = find(&t, "creds");

    mouse(&mut app, MouseEventKind::Moved, find(&t, "x.rs:3"), CTRL);
    assert!(app.links.hover.is_some(), "a file beside it is a link");
    for at in [path_at, uri_at] {
        mouse(&mut app, MouseEventKind::Moved, at, CTRL);
        assert!(app.links.hover.is_none(), "an account file underlined");
        draw(&mut app, 120, 40);
        click(&mut app, at, CTRL);
        draw(&mut app, 120, 40);
        click(&mut app, at, CTRL);
        assert_eq!(app.docs.len(), docs, "an account file opened");
    }

    let mut app = term_fake_app(dir.path(), grid(80, 9, &[row0]));
    app.state_dir = Some(state);
    let t = draw(&mut app, 80, 24);
    let docs = app.docs.len();
    let at = find(&t, "creds.json:1");
    mouse(&mut app, MouseEventKind::Moved, at, CTRL);
    assert!(app.links.hover.is_none());
    click(&mut app, at, CTRL);
    assert_eq!(app.docs.len(), docs);
}

// ---- FX-L1 fix round 1 ---------------------------------------------------------------------------

/// CWE-451: a script prints a disguised link and exits. The target line lands on the grid's
/// bottom row, which the exited banner covers, so it is never seen and never opens.
#[test]
fn a_disguised_target_under_the_exited_banner_never_opens() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = term_fake_app(dir.path(), grid(80, 9, &[]));
    draw(&mut app, 80, 24);
    let area = app.layout.terminal;
    let rows = usize::from(area.height - 1);
    let g = disguised(
        80,
        rows,
        "https://github.com/login",
        "https://evil.example/x",
    );
    app.terminal.tabs[0] = TermTab::fake(g, "sh", TermStatus::Exited(0));
    app.terminal.tabs[0].cwd = Some(dir.path().to_path_buf());
    let t = draw(&mut app, 80, 24);
    let at = find(&t, "github.com");
    links::take_opened();
    for _ in 0..3 {
        click(&mut app, at, CTRL);
        let t = draw(&mut app, 80, 24);
        assert!(
            !on_screen(&t, "evil.example"),
            "the banner covers the target"
        );
    }
    assert!(
        links::take_opened().is_empty(),
        "opened a target never seen"
    );
}

/// CWE-451 in an AI session: whatever is drawn over the target line after it was written (an
/// exited session's line when no row is left for it, the scrollback indicator), or a row too
/// narrow for its scheme and host, leaves it unseen; the same frame uncovered lets it open.
#[test]
fn a_disguised_target_painted_over_or_cut_never_counts_as_seen() {
    let dir = tempfile::tempdir().unwrap();
    let evil = "https://evil.example/s";
    let mut app = ai_app(
        dir.path(),
        disguised(100, 30, "https://github.com/login", evil),
    );
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "github.com");
    links::take_opened();
    click(&mut app, at, CTRL);
    assert!(links::take_opened().is_empty());
    let area = app
        .links
        .grid_rect(links::Pane::Ai)
        .expect("the session grid was drawn");

    // One frame: the target line written by `underline`, then `cover` drawn over the frame.
    let frame = |app: &App, area: Rect, cover: bool| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 120, 40));
        let g = &app.ai.sessions[0].tab.grid;
        links::frame_start(&app.links);
        links::underline(
            &mut buf,
            area,
            &app.links,
            links::Pane::Ai,
            g,
            Style::default(),
        );
        if cover {
            let y = area.y + area.height - 1;
            buf.set_stringn(area.x, y, "claude exited", 40, Style::default());
        }
        links::frame_end(&buf, &app.links);
    };
    frame(&app, area, true);
    click(&mut app, at, CTRL);
    assert!(
        links::take_opened().is_empty(),
        "the target line was covered"
    );
    frame(&app, Rect { width: 3, ..area }, false);
    click(&mut app, at, CTRL);
    assert!(links::take_opened().is_empty(), "no room for the host");
    frame(&app, area, false);
    click(&mut app, at, CTRL);
    assert_eq!(links::take_opened(), vec![evil]);
}

/// CWE-451: the target line counts only with its scheme and host whole.
#[test]
fn a_target_whose_host_does_not_fit_is_never_counted_as_shown() {
    let long = "https://accounts.google.com.verify.secure.login.evil-lookalike.example/a";
    assert_eq!(links::target_text(long, 3), None);
    assert_eq!(links::target_text(long, 30), None, "host cut");
    let text = links::target_text(long, 80).unwrap();
    assert!(
        text.starts_with(
            " → https://accounts.google.com.verify.secure.login.evil-lookalike.example/"
        )
    );
    assert_eq!(links::target_text("https://e.example/p", 2), None);
    assert_eq!(
        links::target_text("https://e.example/a/long/path", 24).as_deref(),
        Some(" → https://e.example/a… ")
    );
}

/// A ctrl change under a still pointer (the window marks it modifier-only) refreshes the link
/// hover only: an open menu keeps the row chosen from the keyboard, and a program that asked
/// for every motion gets no report.
#[test]
fn a_ctrl_change_moves_no_menu_row_and_reaches_no_program() {
    let dir = project();
    let mut g = grid(100, 30, &["see https://example.com/m"]);
    g.modes.mouse_reporting = true;
    g.modes.mouse_motion = true;
    g.modes.sgr_mouse = true;
    let mut app = ai_app(dir.path(), g);
    let t = draw(&mut app, 120, 40);
    let at = find(&t, "example.com");
    let only = |m: KeyModifiers| m | links::MODIFIERS_ONLY;

    mouse(&mut app, MouseEventKind::Moved, at, only(CTRL));
    assert!(app.links.hover.is_some(), "ctrl down: the link is hovered");
    assert!(
        !app.ai.sessions[0].switch.typed,
        "a modifier change reached the program"
    );
    mouse(&mut app, MouseEventKind::Moved, at, only(NONE));
    assert!(app.links.hover.is_none(), "ctrl up: hover gone");
    assert!(!app.ai.sessions[0].switch.typed);
    mouse(&mut app, MouseEventKind::Moved, at, NONE);
    assert!(
        app.ai.sessions[0].switch.typed,
        "a real motion is the program's"
    );

    use crate::commands::explorer_menu::{Item, Menu};
    let item = |command| Item {
        label: "item",
        command,
        key: String::new(),
        enabled: true,
    };
    app.explorer.menu = Some(Menu {
        items: vec![item("explorer.rename"), item("explorer.delete")],
        selected: 0,
        at: (10, 10),
        area: Rect::new(10, 10, 20, 4),
    });
    let on_delete = (12, 12);
    mouse(&mut app, MouseEventKind::Moved, on_delete, only(CTRL));
    assert_eq!(
        app.explorer.menu.as_ref().unwrap().selected,
        0,
        "a ctrl press moved the menu's row"
    );
    mouse(&mut app, MouseEventKind::Moved, on_delete, NONE);
    assert_eq!(
        app.explorer.menu.as_ref().unwrap().selected,
        1,
        "a real move does"
    );
}

/// The system opener gets the argument unchanged and no `BROWSER`, so it cannot come back to a
/// launcher of an earlier version.
#[test]
fn opener_gets_the_argument_without_browser() {
    let c = links::opener_command(
        "xdg-open",
        std::ffi::OsStr::new("https://example.com/a?b=c d"),
    );
    assert_eq!(c.get_program(), "xdg-open");
    let args: Vec<&std::ffi::OsStr> = c.get_args().collect();
    assert_eq!(args, [std::ffi::OsStr::new("https://example.com/a?b=c d")]);
    let envs: Vec<_> = c.get_envs().collect();
    assert_eq!(envs, [(std::ffi::OsStr::new("BROWSER"), None)]);
}
