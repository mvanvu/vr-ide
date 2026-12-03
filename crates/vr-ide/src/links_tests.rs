//! Ctrl+click on links in AI sessions and terminal tabs (L1, D-WS2-4, AC-L1..AC-L5): fake grids
//! for the routing, one real shell for "a mouse program gets no part of the click", and the
//! checks of what may open.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;
use vr_core::place::PlaceId;
use vr_term::{Cell, Grid, HyperlinkRun, LinkTarget, TermStatus};

use crate::ai::AiSession;
use crate::ai::spawn::StartMode;
use crate::app::{App, Focus};
use crate::app_tests::test_app;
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
    let roots = vec![dir.path().to_path_buf()];
    let f = |p: &str| links::local_file(Path::new(p), base, &roots);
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
