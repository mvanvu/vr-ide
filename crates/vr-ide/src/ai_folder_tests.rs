//! The AI picker's folder step (run 7 T2, AC-5, AC-8, D3, D5) and the welcome screen's AI button
//! (AC-9, D6): with two or more workspace folders the folder is asked after the tool, with one
//! it is not, with none only `+ Add folder…` is offered; `+ Add folder…` adds the folder picked
//! in the popup and starts the session there.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::{Keymap, Settings};

use crate::ai::spawn::StartMode;
use crate::ai_tests::{script, tool, wait_for};
use crate::app::{App, Focus, NO_FOLDER};
use crate::clipboard::MemoryClipboard;
use crate::commands::CmdArgs;
use crate::folder_picker::PickFor;
use crate::ui::welcome::WelcomeHit;
use crate::workspace::Workspace;

const SIZES: [(u16, u16); 3] = [(120, 40), (80, 24), (40, 12)];

/// Prints its arguments and folder, then waits for input.
const AGENT: &str = "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$(printf '%s|' \"$@\")\"; printf 'CWD:%s\\n' \"$PWD\"; exec cat\n";

/// A temp dir with `claude` (resumes) and `gemini` (does not) as agents and folders `api`,
/// `web`, `docs`; the app has the folders `roots` (names) as its workspace.
fn app_with(roots: &[&str]) -> (tempfile::TempDir, PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let bin = base.join(".bin");
    std::fs::create_dir(&bin).unwrap();
    let agent = script(&bin, "agent", AGENT);
    for name in ["api", "web", "docs"] {
        std::fs::create_dir(base.join(name)).unwrap();
        std::fs::write(base.join(name).join("a.txt"), "a\n").unwrap();
    }
    let mut app = App::with_workspace(
        Workspace::empty(),
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.keyboard_enhanced = true;
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![(OsString::from("ENV"), OsString::from("/dev/null"))];
    app.settings.ai_tools = vec![tool("claude", &agent, true), tool("gemini", &agent, false)];
    for name in roots {
        app.add_root(&base.join(name)).unwrap();
    }
    (dir, base, app)
}

fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, mods));
}

fn key(app: &mut App, code: KeyCode) {
    press(app, code, KeyModifiers::NONE);
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

fn new_session(app: &mut App) {
    press(app, KeyCode::F(12), KeyModifiers::CONTROL);
}

/// Moves the picker's selection to `tool`'s first start row (the active session's tool is
/// preselected).
fn select(app: &mut App, tool: &str) {
    for code in [KeyCode::Up, KeyCode::Down] {
        for _ in 0..8 {
            if app.ai.picker.as_ref().and_then(|p| p.choice()).map(|c| c.0) == Some(tool) {
                return;
            }
            key(app, code);
        }
    }
    panic!("{tool} not in the picker");
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn lines(app: &mut App, w: u16, h: u16) -> Vec<String> {
    let t = draw(app, w, h);
    let buf = t.backend().buffer();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
        .collect()
}

fn click(app: &mut App, column: u16, row: u16) {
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

/// Clicks the first screen row (from the top) that holds `text`, at that text.
fn click_text(app: &mut App, w: u16, h: u16, text: &str) {
    let rows = lines(app, w, h);
    let (y, line) = rows
        .iter()
        .enumerate()
        // Below the tab bars: a tab label may hold the same text.
        .skip(2)
        .find(|(_, l)| l.contains(text))
        .unwrap_or_else(|| panic!("{text} not drawn:\n{}", rows.join("\n")));
    let x = line[..line.find(text).unwrap()].chars().count();
    click(app, x as u16, y as u16);
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn close(mut app: App) {
    crate::commands::terminal::shutdown(&mut app);
    crate::ai::shutdown(&mut app);
}

fn step_names(app: &App) -> Option<Vec<String>> {
    let f = app.ai.picker.as_ref()?.folders.as_ref()?;
    Some(f.roots.iter().map(|(n, _)| n.clone()).collect())
}

fn cwd_of(app: &App, i: usize) -> String {
    let text = wait_for(app, i, |s| s.contains("CWD:"));
    text.lines()
        .find_map(|l| l.strip_prefix("CWD:"))
        .unwrap()
        .trim()
        .to_string()
}

/// AC-5 regression: one workspace folder, no folder step; the session starts in it.
#[test]
fn one_folder_starts_without_a_folder_step() {
    let (_d, base, mut app) = app_with(&["api"]);
    new_session(&mut app);
    // claude (no accounts) + Add account, then gemini.
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(cwd_of(&app, 0), base.join("api").display().to_string());
    // claude: straight to its second step, no folder step on the way.
    new_session(&mut app);
    select(&mut app, "claude");
    key(&mut app, KeyCode::Enter);
    let p = app.ai.picker.as_ref().unwrap();
    assert!(p.folders.is_none() && p.second.is_some());
    // `/ai gemini` starts at once.
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    assert_eq!(app.ai.sessions.len(), 2);
    close(app);
}

/// AC-5: two folders — the folder step follows the tool, preselects the folder the session
/// would start in, starts in the folder chosen; Esc steps back second → folder → tools.
#[test]
fn two_folders_ask_the_folder_after_the_tool() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    // Before the folder step the title names no folder.
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("Start an AI session"), "{s}");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(step_names(&app), Some(vec!["api".into(), "web".into()]));
    let s = lines(&mut app, 120, 40).join("\n");
    for want in [
        "Choose a folder",
        "gemini",
        "   api",
        "   web",
        "+ Add folder…",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert!(app.ai.picker.is_none());
    assert_eq!(cwd_of(&app, 0), base.join("web").display().to_string());
    // The tab shows its folder while several are open.
    assert_eq!(
        app.ai.folder(0, app.workspace.is_multi()).as_deref(),
        Some("web")
    );
    let s = lines(&mut app, 120, 40);
    assert!(
        s[0].contains("gemini web") || s[1].contains("gemini web"),
        "{}",
        s.join("\n")
    );

    // claude: tool → folder → second step; Esc goes back one step each time.
    new_session(&mut app);
    select(&mut app, "claude");
    key(&mut app, KeyCode::Enter);
    assert!(step_names(&app).is_some());
    key(&mut app, KeyCode::Enter);
    let p = app.ai.picker.as_ref().unwrap();
    assert!(p.second.is_some(), "second step after the folder");
    assert_eq!(p.folder, base.join("api"));
    // The second step names the folder chosen, not "Choose a folder".
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(
        s.contains("New session in") && s.contains("/api") && !s.contains("Choose a folder"),
        "{s}"
    );
    key(&mut app, KeyCode::Esc);
    assert!(step_names(&app).is_some(), "back to the folder step");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    // Continue last in web.
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 2);
    assert_eq!(app.ai.sessions[1].mode, StartMode::Continue);
    assert_eq!(app.ai.sessions[1].root, base.join("web"));
    new_session(&mut app);
    select(&mut app, "claude");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    let p = app.ai.picker.as_ref().unwrap();
    assert!(
        p.folders.is_none() && p.second.is_none(),
        "back to the tools"
    );
    close(app);
}

/// AC-5: `/ai <tool>` with two folders asks the folder and starts New (no second step).
#[test]
fn slash_ai_with_two_folders_asks_the_folder_then_starts_new() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    app.run_command("app.palette", CmdArgs::None);
    typ(&mut app, "/ai claude");
    key(&mut app, KeyCode::Enter);
    assert!(app.ai.sessions.is_empty());
    assert_eq!(app.focus, Focus::Ai);
    assert_eq!(step_names(&app), Some(vec!["api".into(), "web".into()]));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let text = wait_for(&app, 0, |s| s.contains("CWD:"));
    assert!(text.contains("ARGV:--base|\n"), "New: {text}");
    assert_eq!(app.ai.sessions[0].root, base.join("web"));
    close(app);
}

/// AC-5 / AC-8 mouse: a click on a folder row starts there; a click on `+ Add folder…` opens
/// the folder picker popup.
#[test]
fn folder_rows_take_clicks() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    click_text(&mut app, 120, 40, " gemini");
    assert!(step_names(&app).is_some());
    click_text(&mut app, 120, 40, "   web");
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, base.join("web"));
    new_session(&mut app);
    click_text(&mut app, 80, 24, " gemini");
    click_text(&mut app, 80, 24, "+ Add folder…");
    let (p, why) = app.folder_picker.as_ref().expect("the popup");
    assert_eq!(p.title(), "Add Folder");
    assert_eq!(
        why,
        &PickFor::AiAddFolder {
            tool: "gemini".into(),
            account: None,
            place: vr_core::PlaceId::LOCAL,
        }
    );
    // Esc in the popup comes back to the folder step.
    key(&mut app, KeyCode::Esc);
    assert!(app.folder_picker.is_none());
    assert!(step_names(&app).is_some());
    close(app);
}

/// AC-5 / AC-8: no workspace folder — ctrl+f12, `/ai` and `/ai <tool>` open the picker (no
/// "add a folder first" notice); the folder step has only `+ Add folder…`; the folder picked is
/// added as the workspace's folder and the session starts there.
#[test]
fn zero_folders_offer_only_add_folder_and_start_in_the_folder_added() {
    for how in ["key", "/ai", "/ai gemini"] {
        let (_d, base, mut app) = app_with(&[]);
        match how {
            "key" => new_session(&mut app),
            cmd => {
                app.run_command("app.palette", CmdArgs::None);
                typ(&mut app, cmd);
                key(&mut app, KeyCode::Enter);
            }
        }
        assert!(app.ai.visible, "{how}");
        assert!(
            !notices(&app).iter().any(|n| n.contains(NO_FOLDER)),
            "{how}: {:?}",
            notices(&app)
        );
        if how != "/ai gemini" {
            key(&mut app, KeyCode::Down);
            key(&mut app, KeyCode::Down);
            key(&mut app, KeyCode::Enter);
        }
        assert_eq!(step_names(&app), Some(vec![]), "{how}");
        let s = lines(&mut app, 80, 24).join("\n");
        assert!(s.contains("+ Add folder…"), "{s}");
        key(&mut app, KeyCode::Enter);
        assert!(app.folder_picker.is_some(), "{how}");
        app.handle_paste(&base.join("docs").display().to_string());
        press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert!(app.folder_picker.is_none());
        assert_eq!(app.workspace.paths(), vec![base.join("docs")], "{how}");
        assert_eq!(app.ai.sessions.len(), 1, "{how}: {:?}", notices(&app));
        assert_eq!(cwd_of(&app, 0), base.join("docs").display().to_string());
        assert!(app.ai.picker.is_none());
        close(app);
    }
}

/// AC-8: with two folders, `+ Add folder…` adds a third (`/ws add` rules) and starts there; a
/// folder the add refuses says why and starts nothing.
#[test]
fn add_folder_adds_then_starts_and_a_refused_folder_says_why() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    app.handle_paste(&base.join("docs").display().to_string());
    press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert_eq!(app.workspace.len(), 3, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions.len(), 1);
    assert_eq!(app.ai.sessions[0].root, base.join("docs"));
    assert_eq!(app.ai.sessions[0].tool, "gemini");
    // Already a root: refused with the add's reason, nothing starts.
    crate::ai::add_folder_picked(
        &mut app,
        vr_core::PlaceId::LOCAL,
        "gemini".into(),
        None,
        base.join("api"),
    );
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.starts_with("AI: Add Folder:")),
        "{:?}",
        notices(&app)
    );
    assert!(app.ai.pending_add.is_none());
    close(app);
}

/// AC-8 slow path: the add check answers after the UI stopped waiting; the session starts when
/// the folder is added, not before.
#[test]
fn add_folder_waits_for_a_slow_check() {
    let (_d, base, mut app) = app_with(&[]);
    let (tx, rx) = std::sync::mpsc::channel();
    app.ws_check_gate = Some(rx);
    app.ws_job_wait = Duration::from_millis(10);
    crate::ai::add_folder_picked(
        &mut app,
        vr_core::PlaceId::LOCAL,
        "gemini".into(),
        None,
        base.join("docs"),
    );
    assert!(app.ai.sessions.is_empty());
    assert!(app.ai.pending_add.is_some());
    tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.ws_job.is_some() {
        assert!(Instant::now() < deadline, "the check never answered");
        app.drain_ws_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.workspace.paths(), vec![base.join("docs")]);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, base.join("docs"));
    assert!(app.ai.pending_add.is_none());
    close(app);
}

/// AC-8 with D-WS2-2: a folder inside a root is refused with the message naming the root; no
/// question, no session, and no wait left behind, so a later unrelated add starts nothing.
#[test]
fn add_folder_inside_a_root_is_refused_and_starts_nothing() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    let inner = base.join("api").join("inner");
    std::fs::create_dir(&inner).unwrap();
    crate::ai::add_folder_picked(
        &mut app,
        vr_core::PlaceId::LOCAL,
        "gemini".into(),
        None,
        inner.clone(),
    );
    assert!(app.dialog.is_none(), "no question");
    assert!(app.ai.sessions.is_empty());
    assert!(app.ai.pending_add.is_none(), "no wait left behind");
    assert_eq!(app.workspace.paths(), [base.join("api"), base.join("web")]);
    let n = notices(&app);
    assert!(
        n.iter()
            .any(|t| t.contains("AI: Add Folder:") && t.contains("inside the workspace folder api")),
        "{n:?}"
    );
    app.add_root(&base.join("docs")).unwrap();
    assert!(
        app.ai.sessions.is_empty(),
        "an unrelated add starts nothing"
    );
    close(app);
}

/// AC-9 (D6): the welcome screen without a folder has an AI button with its key beside it; a
/// click opens the AI picker, as ctrl+f12 does, at every size.
#[test]
fn the_welcome_ai_button_opens_the_picker() {
    for (w, h) in SIZES {
        let (_d, _base, mut app) = app_with(&[]);
        let s = lines(&mut app, w, h).join("\n");
        assert!(s.contains("+ AI session"), "{w}x{h}:\n{s}");
        if w >= 80 {
            assert!(s.contains("ctrl+f12"), "{w}x{h}:\n{s}");
        }
        let (r, _) = *app
            .welcome_hits
            .iter()
            .find(|(_, hit)| *hit == WelcomeHit::AiSession)
            .unwrap_or_else(|| panic!("{w}x{h}: no AI button"));
        click(&mut app, r.x + r.width - 1, r.y);
        assert!(app.ai.visible && app.ai.picker.is_some(), "{w}x{h}");
        assert_eq!(app.focus, Focus::Ai);
        close(app);
    }
}

/// AC-9: with no `ai_tools` on PATH the button shows what ctrl+f12 shows.
#[test]
fn the_welcome_ai_button_without_tools_says_what_the_key_says() {
    let screen_after = |by_click: bool| {
        let (_d, _base, mut app) = app_with(&[]);
        app.settings.ai_tools = vec![tool("aider", Path::new("/nonexistent/aider"), false)];
        if by_click {
            lines(&mut app, 80, 24);
            let (r, _) = *app
                .welcome_hits
                .iter()
                .find(|(_, hit)| *hit == WelcomeHit::AiSession)
                .unwrap();
            click(&mut app, r.x, r.y);
        } else {
            new_session(&mut app);
        }
        let s = lines(&mut app, 80, 24).join("\n");
        let n = notices(&app);
        close(app);
        (s, n)
    };
    let (clicked, n1) = screen_after(true);
    let (keyed, n2) = screen_after(false);
    assert!(clicked.contains("No AI tool found on PATH"), "{clicked}");
    assert_eq!(clicked, keyed);
    assert_eq!(n1, n2);
}

/// AC-9 (D77): with one or several folders open the welcome START list is headed by the AI
/// button with its key; a click opens the AI picker (not the panel toggle), at every size.
#[test]
fn the_welcome_ai_button_shows_with_folders_too() {
    for roots in [&["api"][..], &["api", "web"][..]] {
        for (w, h) in SIZES {
            let (_d, _base, mut app) = app_with(roots);
            let s = lines(&mut app, w, h).join("\n");
            assert!(s.contains("+ AI session"), "{roots:?} {w}x{h}:\n{s}");
            if w >= 80 {
                assert!(s.contains("ctrl+f12"), "{roots:?} {w}x{h}:\n{s}");
            }
            let (r, _) = *app
                .welcome_hits
                .iter()
                .find(|(_, hit)| *hit == WelcomeHit::AiSession)
                .unwrap_or_else(|| panic!("{roots:?} {w}x{h}: no AI button"));
            click(&mut app, r.x + 1, r.y);
            assert!(
                app.ai.visible && app.ai.picker.is_some(),
                "{roots:?} {w}x{h}"
            );
            assert_eq!(app.focus, Focus::Ai);
            close(app);
        }
    }
}

/// Review finding: a folder removed while the folder step is open leaves the step; a second
/// step on that folder goes back to the folder step. Nothing starts outside the workspace.
#[test]
fn the_folder_step_follows_removed_folders() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    let web = app.workspace.roots()[1].id;
    app.remove_root(web).unwrap();
    assert_eq!(step_names(&app), Some(vec!["api".into()]));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, base.join("api"));

    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    select(&mut app, "claude");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert!(app.ai.picker.as_ref().unwrap().second.is_some());
    let web = app.workspace.roots()[1].id;
    app.remove_root(web).unwrap();
    let p = app.ai.picker.as_ref().unwrap();
    assert!(p.second.is_none(), "back to the folder step");
    assert_eq!(step_names(&app), Some(vec!["api".into()]));
    // `+ Add folder…` stays selected across a change.
    key(&mut app, KeyCode::Down);
    app.add_root(&base.join("docs")).unwrap();
    let f = app.ai.picker.as_ref().unwrap().folders.as_ref().unwrap();
    assert_eq!(f.selected, f.roots.len());
    close(app);
}

/// W1 (D-WS2-3, AC-W3): with a session running on `api`, ctrl+f12 asks for the root (the
/// local roots in workspace order, primary first) and the new session starts in the one
/// chosen; the first keeps running on `api`. Esc in the root step starts nothing.
#[test]
fn ctrl_f12_with_two_roots_starts_the_new_session_in_the_root_chosen() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, base.join("api"));
    let (serial, pid) = (app.ai.sessions[0].serial, app.ai.sessions[0].tab.pid());

    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    assert_eq!(step_names(&app), Some(vec!["api".into(), "web".into()]));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 2, "{:?}", notices(&app));
    assert_eq!(cwd_of(&app, 1), base.join("web").display().to_string());
    assert_eq!(app.ai.sessions[1].root, base.join("web"));
    let first = &app.ai.sessions[0];
    assert_eq!((first.serial, first.tab.pid()), (serial, pid));
    assert_eq!(first.root, base.join("api"));
    assert_eq!(first.tab.status(), vr_term::TermStatus::Running);

    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    assert!(step_names(&app).is_some(), "the root step");
    key(&mut app, KeyCode::Esc);
    assert!(step_names(&app).is_none(), "back to the tools");
    key(&mut app, KeyCode::Esc);
    assert!(app.ai.picker.is_none(), "back to the session");
    assert_eq!(app.ai.sessions.len(), 2, "Esc starts nothing");
    close(app);
}

/// W1 (D-WS2-3): the root of the active document is preselected in the root step.
#[test]
fn the_root_step_preselects_the_active_documents_root() {
    let (_d, base, mut app) = app_with(&["api", "web"]);
    app.open_path(&base.join("web").join("a.txt")).unwrap();
    new_session(&mut app);
    select(&mut app, "gemini");
    key(&mut app, KeyCode::Enter);
    let step = app.ai.picker.as_ref().unwrap().folders.as_ref();
    assert_eq!(
        step.and_then(|f| f.folder()),
        Some(&base.join("web")),
        "the active document's root"
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].root, base.join("web"));
    close(app);
}
