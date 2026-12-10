//! AI panel behaviour (D7, D12 L1-A, D14, SEC-8): showing and hiding without stopping agents,
//! several sessions of one tool, the picker and its second step, the keys a focused session
//! keeps, `/ai`, closing, restarting, and restore. Agents are small shell scripts named by an
//! absolute path in `ai_tools`; the rendering tests use fake sessions.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{AiTool, TerminalPosition};

use crate::ai::spawn::StartMode;
use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::session::{AiSection, AiSession};

pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// Prints its arguments and folder, then echoes what it is sent (an agent waiting for input).
/// The `ARGV:` line is one write, so a test that sees `ARGV:` sees the whole line.
const ECHO_AGENT: &str = "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$(printf '%s|' \"$@\")\"; printf 'CWD:%s\\n' \"$PWD\"; \
                          printf 'VRIDE:%s\\n' \"$(env | grep -c '^VR_IDE_')\"; exec cat\n";
/// Prints its arguments and exits.
const QUICK_AGENT: &str = "#!/bin/sh\nprintf RAN:; printf '%s|' \"$@\"; echo\n";

pub(crate) fn script(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

pub(crate) fn tool(name: &str, command: &Path, resumes: bool) -> AiTool {
    AiTool {
        name: name.into(),
        command: command.display().to_string(),
        args: vec!["--base".into()],
        continue_args: if resumes {
            vec!["--continue".into()]
        } else {
            vec![]
        },
        resume_args: if resumes {
            vec!["--resume".into()]
        } else {
            vec![]
        },
    }
}

/// A project with `claude` (resumes) and `gemini` (does not) as echo agents, and `aider`
/// missing.
pub(crate) fn ai_app() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join(".bin");
    std::fs::create_dir(&bin).unwrap();
    let echo = script(&bin, "agent", ECHO_AGENT);
    let (mut app, _) = test_app(dir.path());
    app.settings.ai_tools = vec![
        tool("claude", &echo, true),
        tool("gemini", &echo, false),
        tool("aider", &bin.join("missing"), false),
    ];
    (dir, app)
}

fn key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, mods));
}

pub(crate) fn press(app: &mut App, code: KeyCode) {
    key(app, code, KeyModifiers::NONE);
}

pub(crate) fn wait_for(app: &App, i: usize, want: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = app.ai.sessions[i].tab.screen_text();
        if want(&text) {
            return text;
        }
        assert!(Instant::now() < deadline, "timed out; screen:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn wait_exit(app: &App, i: usize) {
    let deadline = Instant::now() + WAIT;
    while app.ai.sessions[i].running() {
        assert!(Instant::now() < deadline, "agent did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn canonical(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().canonicalize().unwrap()
}

#[test]
fn f12_opens_the_empty_picker_with_installed_tools_and_hides_again() {
    let (_d, mut app) = ai_app();
    press(&mut app, KeyCode::F(12));
    assert!(app.ai.visible);
    assert_eq!(app.focus, Focus::Ai);
    let p = app.ai.picker.as_ref().expect("empty state");
    assert_eq!(p.back, None);
    assert_eq!(p.missing, ["aider"]);
    assert_eq!(p.choice(), Some("claude"), "the first tool");
    assert_eq!(p.rows.len(), 2, "claude and gemini");
    // Esc in the empty state hides the panel; f12 hides it too once shown and focused.
    press(&mut app, KeyCode::Esc);
    assert!(!app.ai.visible);
    assert_eq!(app.focus, Focus::Editor);
    press(&mut app, KeyCode::F(12));
    press(&mut app, KeyCode::F(12));
    assert!(!app.ai.visible);
}

/// D14: a tool that resumes asks New / Continue last / Choose earlier; each starts it with its
/// arguments from settings, as argv, in the active file's workspace folder (canonical), without
/// vr-ide's own variables (SEC-8). A tool without resume starts at once.
#[test]
fn picker_second_step_starts_each_mode_with_its_arguments() {
    let (d, mut app) = ai_app();
    press(&mut app, KeyCode::F(12));
    press(&mut app, KeyCode::Enter);
    let second = app.ai.picker.as_ref().unwrap().second.clone().unwrap();
    assert_eq!(
        second.modes,
        [StartMode::New, StartMode::Continue, StartMode::Resume]
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(app.ai.picker.is_none());
    let text = wait_for(&app, 0, |s| s.contains("VRIDE:"));
    assert!(text.contains("ARGV:--base|--continue|"), "{text}");
    assert!(
        text.contains(&format!("CWD:{}", canonical(&d).display())),
        "{text}"
    );
    assert!(text.contains("VRIDE:0"), "{text}");
    assert_eq!(app.ai.sessions[0].mode, StartMode::Continue);

    // Choose earlier.
    press(&mut app, KeyCode::F(12)); // focused: hides
    key(&mut app, KeyCode::F(12), KeyModifiers::CONTROL);
    assert!(app.ai.picker_active());
    assert_eq!(app.ai.picker.as_ref().unwrap().back, Some(0));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 1, |s| s.contains("CWD:"));
    assert!(text.contains("ARGV:--base|--resume|"), "{text}");

    // gemini: no second step.
    key(&mut app, KeyCode::F(12), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 3);
    let text = wait_for(&app, 2, |s| s.contains("CWD:"));
    assert!(text.contains("ARGV:--base|\n"), "{text}");
    assert_eq!(app.ai.label(0), "claude");
    assert_eq!(app.ai.label(1), "claude·2");
    assert_eq!(app.ai.label(2), "gemini");
}

#[test]
fn esc_steps_back_through_the_picker() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    key(&mut app, KeyCode::F(12), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.picker.as_ref().unwrap().second.is_some());
    press(&mut app, KeyCode::Esc);
    assert!(app.ai.picker.as_ref().unwrap().second.is_none());
    press(&mut app, KeyCode::Esc);
    assert!(app.ai.picker.is_none());
    assert_eq!(app.ai.active, 0);
    assert!(app.ai.visible, "back on the session");
}

/// Agents keep running while hidden; f12 from the editor gives the shown panel the keys; f3
/// gives them back; f7 / shift+f7 step; ctrl+f8 / ctrl+f9 change the width only in the panel.
#[test]
fn hide_show_step_focus_and_width() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    assert_eq!(app.ai.active, 1);
    wait_for(&app, 0, |s| s.contains("CWD:"));
    press(&mut app, KeyCode::F(12));
    assert!(!app.ai.visible);
    assert!(app.ai.sessions.iter().all(|s| s.running()), "still running");
    press(&mut app, KeyCode::F(12));
    assert_eq!(app.focus, Focus::Ai);
    press(&mut app, KeyCode::F(3));
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.ai.visible);
    press(&mut app, KeyCode::F(12));
    assert_eq!(app.focus, Focus::Ai, "shown elsewhere: the keys");
    press(&mut app, KeyCode::F(7));
    assert_eq!(app.ai.active, 0);
    key(&mut app, KeyCode::F(7), KeyModifiers::SHIFT);
    assert_eq!(app.ai.active, 1);
    let w = app.ai.width_percent;
    key(&mut app, KeyCode::F(8), KeyModifiers::CONTROL);
    assert_eq!(app.ai.width_percent, w + 5);
    key(&mut app, KeyCode::F(9), KeyModifiers::CONTROL);
    assert_eq!(app.ai.width_percent, w);
    let h = app.terminal.height_percent;
    press(&mut app, KeyCode::F(3));
    key(&mut app, KeyCode::F(8), KeyModifiers::CONTROL);
    assert_eq!(
        app.ai.width_percent, w,
        "from the editor: the terminal's size"
    );
    assert_eq!(app.terminal.height_percent, h + 5);
}

/// A focused session keeps only the `[ai]` keys: ctrl+w, ctrl+n, f5 and shift+f5 reach the agent.
#[test]
fn a_focused_session_gives_other_keys_to_the_agent() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    // The last startup line: the tty echoes typed keys as they arrive, so keys sent while the agent
    // is still printing would split "hello" across lines.
    wait_for(&app, 0, |s| s.contains("VRIDE:"));
    app.ran.clear();
    for (code, mods) in [
        (KeyCode::Char('w'), KeyModifiers::CONTROL),
        (KeyCode::Char('n'), KeyModifiers::CONTROL),
        (KeyCode::F(5), KeyModifiers::NONE),
        (KeyCode::F(5), KeyModifiers::SHIFT),
    ] {
        key(&mut app, code, mods);
    }
    assert!(app.ran.is_empty(), "{:?}", app.ran);
    assert_eq!(app.ai.sessions.len(), 1);
    for c in "hello".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| s.matches("hello").count() >= 2);
}

#[test]
fn close_asks_while_running_and_the_last_leaves_the_empty_state() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    app.run_command("ai.close", CmdArgs::None);
    assert!(app.dialog.is_some(), "asks while the agent runs");
    // Close is the first button; Cancel is selected.
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.sessions.is_empty());
    assert!(app.ai.visible);
    assert!(app.ai.picker_active(), "empty state");
}

/// Draws on the alternate screen and, on ctrl+c (SIGINT), leaves it and exits without printing
/// on the main screen, as claude does on its second ctrl+c.
const ALT_AGENT: &str = "#!/bin/sh\ntrap 'printf \"\\033[?1049l\"; exit 0' INT\n\
                         printf '\\033[?1049h\\033[2J\\033[HAGENT SCREEN\\r\\n> prompt line'\n\
                         stty -echo\nwhile :; do read x; done\n";

/// AC-6: ending an agent with ctrl+c keeps its last screen above the exited line (never a blank
/// tab), at every panel size; Enter then restarts it.
#[test]
fn ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen() {
    let (d, mut app) = ai_app();
    let agent = script(d.path(), "alt", ALT_AGENT);
    app.settings.ai_tools.push(tool("codex", &agent, true));
    for (w, h) in [(80, 24), (120, 40), (40, 12)] {
        crate::terminal_tests::draw(&mut app, w, h);
        crate::ai::open_tool(&mut app, "codex").unwrap();
        let i = app.ai.sessions.len() - 1;
        crate::terminal_tests::draw(&mut app, w, h);
        wait_for(&app, i, |s| s.contains("> prompt line"));
        key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        wait_exit(&app, i);
        wait_for(&app, i, |s| s.contains("> prompt line"));
        crate::terminal_tests::draw(&mut app, w, h);
        let t = crate::terminal_tests::draw(&mut app, w, h);
        let rows: Vec<String> = (0..h)
            .map(|y| crate::terminal_tests::row_text(&t, y))
            .collect();
        let screen = rows.join("\n");
        let agent_row = rows.iter().position(|r| r.contains("AGENT SCREEN"));
        let prompt = rows.iter().position(|r| r.contains("> prompt line"));
        let exited = rows.iter().position(|r| r.contains("[exited 0]"));
        assert!(
            matches!((agent_row, prompt, exited), (Some(a), Some(p), Some(e)) if a < p && p < e),
            "{w}x{h}:\n{screen}"
        );
    }
    press(&mut app, KeyCode::Enter);
    let last = app.ai.sessions.len() - 1;
    wait_for(&app, last, |s| s.contains("> prompt line"));
    assert!(app.ai.sessions[last].running(), "restarted");
    crate::ai::shutdown(&mut app);
}

/// An exited session keeps its screen; Enter starts it again with the continue arguments.
#[test]
fn enter_restarts_an_exited_session_with_continue_args() {
    let (d, mut app) = ai_app();
    let quick = script(d.path(), "quick", QUICK_AGENT);
    // Not codex: codex without an id starts new (FR-1 C1, ai_switch_tests).
    app.settings
        .ai_tools
        .push(tool("cursor-agent", &quick, true));
    crate::ai::open_tool(&mut app, "cursor-agent").unwrap();
    wait_exit(&app, 0);
    wait_for(&app, 0, |s| s.contains("RAN:--base|"));
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| s.contains("RAN:--base|--continue|"));
    assert_eq!(app.ai.sessions[0].mode, StartMode::Continue);
}

#[test]
fn slash_ai_opens_in_the_panel_and_renames() {
    let (_d, mut app) = ai_app();
    assert_eq!(
        crate::ai::open_tool(&mut app, "echo hi").unwrap_err(),
        "/ai takes <tool>"
    );
    assert!(
        crate::ai::open_tool(&mut app, "bash")
            .unwrap_err()
            .contains("bash is not in ai_tools (claude, gemini, aider)")
    );
    assert!(
        crate::ai::open_tool(&mut app, "aider")
            .unwrap_err()
            .contains("aider not on PATH")
    );
    assert!(crate::ai::open_tool(&mut app, "claude @work").is_err());
    assert!(app.ai.sessions.is_empty());
    assert!(app.terminal.tabs.is_empty(), "never a terminal tab");
    app.run_command("app.palette", CmdArgs::None);
    for c in "/ai claude".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1);
    assert_eq!(app.focus, Focus::Ai);
    let text = wait_for(&app, 0, |s| s.contains("CWD:"));
    assert!(text.contains("ARGV:--base|\n"), "New: {text}");
    app.run_command("ai.rename", CmdArgs::None);
    for c in "review".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.label(0), "review");
    assert!(crate::ai::rename(&mut app, "a\u{202e}b").is_err());
    assert!(crate::ai::rename(&mut app, "").is_err());
}

/// L1-A (D12): a right terminal is drawn at the bottom while the panel shows, back on the right
/// once it hides; ctrl+f7 while it shows says so.
#[test]
fn right_terminal_goes_below_the_editor_while_the_panel_shows() {
    let (_d, mut app) = ai_app();
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut app);
    app.run_command("terminal.toggle_position", CmdArgs::None);
    assert_eq!(app.terminal.position, TerminalPosition::Right);
    crate::terminal_tests::draw(&mut app, 120, 40);
    assert!(app.layout.terminal_sep.width > 0, "on the right");
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    crate::terminal_tests::draw(&mut app, 120, 40);
    assert_eq!(app.layout.terminal_sep.width, 0, "at the bottom");
    assert!(app.layout.terminal.y > app.layout.editor.y);
    assert!(app.layout.terminal.x + app.layout.terminal.width <= app.layout.ai_sep.x);
    assert_eq!(
        app.terminal.position,
        TerminalPosition::Right,
        "setting kept"
    );
    app.run_command("terminal.toggle_position", CmdArgs::None);
    app.run_command("terminal.toggle_position", CmdArgs::None);
    assert!(
        app.notices
            .iter()
            .any(|n| n.text == "Terminal goes to the right when the AI panel hides (f12)"),
        "{:?}",
        app.notices
    );
    press(&mut app, KeyCode::F(12));
    crate::terminal_tests::draw(&mut app, 120, 40);
    assert!(app.layout.terminal_sep.width > 0, "back on the right");
}

#[test]
fn quit_counts_running_sessions() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    app.run_command("app.quit", CmdArgs::None);
    let d = app.dialog.as_ref().expect("asks");
    let text = format!("{:?}", d.widget);
    assert!(
        text.contains("2 AI sessions still running; quitting ends them."),
        "{text}"
    );
}

/// Restore (D7, SEC-8, SEC-18): each saved session reopens with its tool's continue arguments,
/// no input sent, the keys left where they were; a tool not in `ai_tools` by name or not on
/// `PATH`, or a folder outside the workspace is not reopened, with one notice each,
/// and nothing runs.
#[test]
fn restore_reopens_with_continue_args_and_refuses_the_rest() {
    let (d, mut app) = ai_app();
    let marker = d.path().join("p");
    let root = canonical(&d);
    let other = tempfile::tempdir().unwrap();
    let entry = |tool: &str, folder: &Path, label: &str| AiSession {
        tool: tool.into(),
        folder: folder.to_path_buf(),
        label: label.into(),
        ..Default::default()
    };
    let state = AiSection {
        shown: true,
        width: Some(55),
        sessions: vec![
            entry(
                &format!("claude; touch {}", marker.display()),
                &root,
                "",
            ),
            entry("gemini", other.path(), ""),
            entry("aider", &root, ""),
            entry("claude", &root, "review"),
        ],
    };
    crate::ai::restore::restore(&mut app, &state);
    assert_eq!(app.ai.sessions.len(), 1);
    assert_eq!(app.ai.label(0), "review");
    assert_eq!(app.ai.width_percent, 55);
    assert!(app.ai.visible);
    assert_eq!(app.focus, Focus::Editor, "keys stay");
    let text = wait_for(&app, 0, |s| s.contains("VRIDE:"));
    assert!(text.contains("ARGV:--base|--continue|"), "{text}");
    let errors: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors[0].contains("is not in ai_tools"), "{errors:?}");
    assert!(errors[1].ends_with("(folder missing)"), "{errors:?}");
    assert!(errors[2].ends_with("aider not on PATH"), "{errors:?}");
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "nothing ran");
    let screen = app.ai.sessions[0].tab.screen_text();
    assert_eq!(
        screen.trim_end().lines().count(),
        3,
        "no input sent: {screen}"
    );
    // What a session file keeps: names, folders and the layout.
    let saved = crate::ai::restore::capture(&app);
    assert_eq!(
        saved,
        AiSection {
            shown: true,
            width: Some(55),
            sessions: vec![entry("claude", &root, "review")],
        }
    );
}

/// A `--session` window as `main` starts it (lock, workspace, session restore, then the AI
/// panel's restore), with the test agents in `ai_tools`.
fn session_window(state: &Path, home: &Path, tools: &[AiTool]) -> App {
    // Without a saved folder the window gets `home`, as if the user added it at once.
    let mut started = crate::session::start(state);
    if started.workspace.is_empty() {
        started.workspace = crate::workspace::Workspace::single(home.to_path_buf());
    }
    let mut app = App::with_workspace(
        started.workspace,
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.settings.ai_tools = tools.to_vec();
    // As in `test_app`: the workspace grant (P4-6) is tested in ai/roots_tests.rs; the fake
    // agent here has no claude version, which would add the grant's own notice.
    app.settings.ai_edit_all_workspaces = false;
    crate::session::restore(&mut app, started.restore);
    crate::ai::restore::from_session(&mut app);
    app
}

fn quit_window(mut app: App) {
    crate::commands::terminal::shutdown(&mut app);
    crate::ai::shutdown(&mut app);
}

struct SessionDirs {
    _dir: tempfile::TempDir,
    state: PathBuf,
    home: PathBuf,
    tools: Vec<AiTool>,
}

fn session_dirs() -> SessionDirs {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let bin = base.join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let echo = script(&bin, "agent", ECHO_AGENT);
    SessionDirs {
        state: base.join("state"),
        tools: vec![tool("claude", &echo, true), tool("gemini", &echo, false)],
        _dir: dir,
        home,
    }
}

/// The panel goes into `session.toml` as it changes and comes back on the next `--session`
/// launch: shown, width, every session with its name, each started with its continue
/// arguments; the file holds no command line.
#[test]
fn the_panel_round_trips_through_the_session_file() {
    let t = session_dirs();
    let mut app = session_window(&t.state, &t.home, &t.tools);
    assert!(app.ai.sessions.is_empty());
    crate::ai::open_tool(&mut app, "claude").unwrap();
    crate::ai::rename(&mut app, "review").unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    app.run_command("ai.grow", CmdArgs::None);
    let width = app.ai.width_percent;
    assert_ne!(width, app.settings.ai_width_percent);
    // The debounced save sees the change (CHECK_EVERY + SAVE_DELAY later).
    let now = Instant::now();
    app.tick(now);
    app.tick(now + Duration::from_secs(1));
    app.tick(now + Duration::from_secs(2));
    crate::session::flush(&mut app);
    let body = std::fs::read_to_string(crate::session::file_for_tests(&app)).unwrap();
    assert!(body.contains("label = \"review\""), "{body}");
    assert!(body.contains("tool = \"gemini\""), "{body}");
    assert!(
        !body.contains("--base") && !body.contains("agent"),
        "{body}"
    );
    crate::session::save_on_quit(&mut app);
    quit_window(app);

    let mut app = session_window(&t.state, &t.home, &t.tools);
    assert_eq!(app.ai.sessions.len(), 2);
    assert!(app.ai.visible);
    assert_eq!(app.ai.width_percent, width);
    assert_eq!(app.ai.label(0), "review");
    assert_eq!(app.focus, Focus::Editor, "keys stay");
    let claude = wait_for(&app, 0, |s| s.contains("VRIDE:"));
    assert!(claude.contains("ARGV:--base|--continue|"), "{claude}");
    assert!(
        claude.contains(&format!("CWD:{}", t.home.display())),
        "{claude}"
    );
    let gemini = wait_for(&app, 1, |s| s.contains("VRIDE:"));
    assert!(gemini.contains("ARGV:--base|\n"), "{gemini}");
    // Hidden and one session closed: the next save says so.
    press(&mut app, KeyCode::F(12));
    crate::ai::close(&mut app, 1);
    crate::session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(crate::session::file_for_tests(&app)).unwrap();
    assert!(body.contains("shown = false"), "{body}");
    assert!(!body.contains("gemini"), "{body}");
    quit_window(app);
}

/// Two `--session` windows (the launcher clicked twice): only the one that keeps the session
/// resumes the saved agents; the second starts none, so no conversation runs twice.
#[test]
fn a_second_session_window_resumes_no_agent() {
    let t = session_dirs();
    let mut app = session_window(&t.state, &t.home, &t.tools);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    crate::session::save_on_quit(&mut app);
    quit_window(app);

    let keeper = session_window(&t.state, &t.home, &t.tools);
    assert_eq!(keeper.ai.sessions.len(), 1);
    let claude = wait_for(&keeper, 0, |s| s.contains("VRIDE:"));
    assert!(claude.contains("ARGV:--base|--continue|"), "{claude}");

    let mut second = session_window(&t.state, &t.home, &t.tools);
    assert!(second.ai.sessions.is_empty(), "nothing resumed twice");
    assert!(!second.ai.visible);
    let notices: Vec<&str> = second.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        notices,
        [
            "Another vr-ide --session window keeps the session; this one is not saved",
            "AI sessions not reopened: they run in the other vr-ide --session window",
        ]
    );
    // Agents opened by hand in the second window still work; the file is not touched.
    crate::ai::open_tool(&mut second, "gemini").unwrap();
    crate::session::save_on_quit(&mut second);
    quit_window(second);
    let mut keeper = keeper;
    crate::session::save_on_quit(&mut keeper);
    let body = std::fs::read_to_string(crate::session::file_for_tests(&keeper)).unwrap();
    assert!(
        body.contains("tool = \"claude\"") && !body.contains("gemini"),
        "{body}"
    );
    quit_window(keeper);
}

/// A session that cannot be reopened is left out of the file from then on; the others stay.
#[test]
fn a_refused_session_is_not_written_back() {
    let t = session_dirs();
    let mut app = session_window(&t.state, &t.home, &t.tools);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    crate::session::save_on_quit(&mut app);
    quit_window(app);
    // gemini is gone from ai_tools at the next launch.
    let app = session_window(&t.state, &t.home, &t.tools[..1]);
    assert_eq!(app.ai.sessions.len(), 1);
    let notices: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        notices,
        [format!(
            "Not reopened: gemini in {}, gemini is not in ai_tools",
            crate::git::home_relative(&t.home)
        )]
    );
    let mut app = app;
    crate::session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(crate::session::file_for_tests(&app)).unwrap();
    assert!(
        body.contains("claude") && !body.contains("gemini"),
        "{body}"
    );
    quit_window(app);
}

/// The AI sessions' quit question answers like the other quit questions: Quit anyway quits,
/// and the session keeps the edit mode the file tab had before the question.
#[test]
fn the_ai_quit_question_keeps_the_edit_mode() {
    let t = session_dirs();
    std::fs::write(t.home.join("notes.txt"), "a\n").unwrap();
    let mut app = session_window(&t.state, &t.home, &t.tools);
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    app.open_path(&t.home.join("notes.txt")).unwrap();
    app.focus = Focus::Editor;
    app.sync_mode();
    app.enter_edit_mode();
    assert!(app.edit_mode());
    let now = Instant::now();
    app.tick(now);
    app.run_command("app.quit", CmdArgs::None);
    let d = app.dialog.take().expect("a running AI session asks");
    assert!(
        format!("{:?}", d.widget).contains("1 AI session still running"),
        "{:?}",
        d.widget
    );
    crate::commands::dialog::answer(&mut app, d, crate::ui::dialog::Outcome::Chosen(0));
    app.sync_mode();
    assert!(app.quit, "Quit anyway quits");
    app.tick(now + Duration::from_secs(3));
    crate::session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(crate::session::file_for_tests(&app)).unwrap();
    assert!(body.contains("edit = true"), "{body}");
    quit_window(app);
}

/// An agent that printed `n` numbered lines and exits without a final newline.
fn lines_agent(dir: &Path, n: usize) -> PathBuf {
    script(
        dir,
        "lines",
        &format!(
            "#!/bin/sh\ni=1\nwhile [ $i -le {n} ]; do echo L$i; i=$((i+1)); done\nprintf LAST\n"
        ),
    )
}

#[test]
fn an_exited_session_scrolls_back() {
    let (d, mut app) = ai_app();
    let agent = lines_agent(d.path(), 200);
    app.settings.ai_tools.push(tool("codex", &agent, true));
    crate::ai::open_tool(&mut app, "codex").unwrap();
    wait_exit(&app, 0);
    wait_for(&app, 0, |s| s.contains("LAST"));
    key(&mut app, KeyCode::PageUp, KeyModifiers::SHIFT);
    assert!(app.ai.sessions[0].tab.scroll > 0, "scrolled back");
    key(&mut app, KeyCode::PageDown, KeyModifiers::SHIFT);
    assert_eq!(app.ai.sessions[0].tab.scroll, 0);
    assert_eq!(app.ai.sessions[0].mode, StartMode::New, "not restarted");
}

/// D15: the exited line has rows of its own below the agent's grid; nothing the agent printed
/// is drawn over.
#[test]
fn the_exited_line_is_drawn_below_the_agent_output() {
    let (d, mut app) = ai_app();
    let agent = lines_agent(d.path(), 60);
    app.settings.ai_tools.push(tool("codex", &agent, true));
    crate::terminal_tests::draw(&mut app, 120, 40);
    crate::ai::open_tool(&mut app, "codex").unwrap();
    wait_exit(&app, 0);
    wait_for(&app, 0, |s| s.contains("LAST"));
    crate::terminal_tests::draw(&mut app, 120, 40);
    let t = crate::terminal_tests::draw(&mut app, 120, 40);
    let rows: Vec<String> = (0..40)
        .map(|y| crate::terminal_tests::row_text(&t, y))
        .collect();
    let last = rows.iter().position(|r| r.contains("LAST"));
    let exited = rows.iter().position(|r| r.contains("[exited 0]"));
    assert!(
        matches!((last, exited), (Some(l), Some(e)) if l < e),
        "{}",
        rows.join("\n")
    );
    assert!(
        rows.iter().any(|r| r.contains("L60")),
        "{}",
        rows.join("\n")
    );
}

#[test]
fn tab_cycle_reaches_the_panel() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    press(&mut app, KeyCode::F(3));
    app.run_command("focus.cycle", CmdArgs::None);
    assert_eq!(app.focus, Focus::Ai);
}

// ---- D9 notify (AC-10, SEC-14) ----------------------------------------------------------------

/// Reads commands from the terminal: `bell`, `osc <text>`, `big` (10 KiB OSC 9 with an escape)
/// and `flood` (a thousand bells); `ready` once it listens.
const NOTIFY_AGENT: &str = "#!/bin/sh\nprintf 'ready\\n'\nwhile read cmd arg; do\n  case $cmd in\n    bell) printf '\\007';;\n    osc) printf '\\033]9;%s\\007' \"$arg\";;\n    big) printf '\\033]9;\\033[2J'; head -c 10240 /dev/zero | tr '\\0' 'a'; printf '\\007';;\n    flood) i=0; while [ $i -lt 1000 ]; do printf '\\007'; i=$((i+1)); done;;\n  esac\ndone\n";

fn notify_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let agent = script(&d.path().join(".bin"), "notify", NOTIFY_AGENT);
    app.settings.ai_tools = vec![tool("claude", &agent, false)];
    app.layout.status.width = 120;
    (d, app)
}

pub(crate) fn say(app: &App, i: usize, line: &str) {
    app.ai.sessions[i]
        .tab
        .write(format!("{line}\n").as_bytes())
        .unwrap();
}

fn wait_marked(app: &mut App, i: usize) {
    let deadline = Instant::now() + WAIT;
    while app.ai.sessions[i].attention.is_none() {
        crate::ai::refresh(app);
        assert!(Instant::now() < deadline, "session {i} was not marked");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_hidden_session_is_marked_noticed_and_f12_shows_it_and_clears() {
    let (_d, mut app) = notify_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_for(&app, 0, |s| s.contains("ready"));
    wait_for(&app, 1, |s| s.contains("ready"));
    press(&mut app, KeyCode::F(12));
    assert!(!app.ai.visible);
    say(&app, 0, "osc Allow Bash(cargo test)?");
    wait_marked(&mut app, 0);
    assert_eq!(app.ai.sessions[1].attention, None);
    let notice = app.notices.front().expect("a notice").text.clone();
    assert!(
        notice.starts_with("◆ claude (")
            && notice.contains("): Allow Bash(cargo test)?  f12 shows it"),
        "{notice}"
    );
    assert_eq!(
        app.notices.front().unwrap().expires,
        None,
        "stays until viewed"
    );
    // f12 opens the marked session, not the active one; viewing it clears mark and notice.
    app.ai.active = 1;
    press(&mut app, KeyCode::F(12));
    assert_eq!(app.ai.active, 0);
    crate::ai::attention::clear_viewed(&mut app);
    assert_eq!(app.ai.sessions[0].attention, None);
    assert!(app.notices.is_empty());
}

#[test]
fn the_bell_marks_with_its_own_words_and_a_viewed_tab_is_not_marked() {
    let (_d, mut app) = notify_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_for(&app, 0, |s| s.contains("ready"));
    assert!(app.ai.visible, "starting a session shows the panel");
    say(&app, 0, "bell");
    // Shown and active: the program's request is seen, nothing is marked.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        crate::ai::refresh(&mut app);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.ai.sessions[0].attention, None);
    assert!(app.notices.is_empty());
    press(&mut app, KeyCode::F(12));
    say(&app, 0, "bell");
    wait_marked(&mut app, 0);
    assert!(app.notices.front().unwrap().text.contains("rang the bell"));
}

/// SEC-14: escape bytes, 10 KiB and a flood become one sanitized, capped notice.
#[test]
fn notification_text_is_sanitized_capped_and_rate_limited() {
    let (_d, mut app) = notify_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_for(&app, 0, |s| s.contains("ready"));
    press(&mut app, KeyCode::F(12));
    say(&app, 0, "big");
    wait_marked(&mut app, 0);
    let text = app.notices.front().unwrap().text.clone();
    assert!(!text.chars().any(|c| c.is_control()), "{text:?}");
    assert!(
        text.starts_with("◆ claude"),
        "prefixed with the label: {text}"
    );
    assert!(
        text.chars().count() < 400,
        "capped: {}",
        text.chars().count()
    );
    // A flood after the tab was viewed: still one notice.
    app.ai.active = 0;
    app.ai.visible = true;
    crate::ai::attention::clear_viewed(&mut app);
    app.ai.visible = false;
    app.notices.clear();
    // A second notice inside the gap is withheld; after it one comes.
    std::thread::sleep(Duration::from_millis(1100));
    say(&app, 0, "flood");
    wait_marked(&mut app, 0);
    std::thread::sleep(Duration::from_millis(300));
    crate::ai::refresh(&mut app);
    assert_eq!(app.notices.len(), 1, "one notice for a thousand bells");
}

// ---- workspace switch --------------------------------------------------------------------------

/// The message of the open confirm dialog, if one is open.
fn confirm_message(app: &App) -> Option<String> {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(crate::ui::dialog::DialogWidget::Confirm(c)) => Some(c.message.clone()),
        _ => None,
    }
}

/// Waits until process `pid` is gone (ended and reaped).
fn wait_gone(pid: u32) {
    let deadline = Instant::now() + WAIT;
    while Path::new(&format!("/proc/{pid}")).exists() {
        assert!(Instant::now() < deadline, "process {pid} still there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `ai_app` with two shells in the terminal panel and one `gemini` session; the pids of all
/// three, and another folder to switch to.
fn busy_app() -> (tempfile::TempDir, tempfile::TempDir, App, Vec<u32>) {
    let (d, mut app) = ai_app();
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut app);
    crate::commands::terminal::new_terminal(&mut app);
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    let mut pids: Vec<u32> = app.terminal.tabs.iter().filter_map(|t| t.pid()).collect();
    pids.extend(app.ai.sessions.iter().filter_map(|s| s.tab.pid()));
    assert_eq!(pids.len(), 3, "every program started");
    let other = tempfile::tempdir().unwrap();
    (d, other, app, pids)
}

fn other_ws(other: &tempfile::TempDir) -> crate::workspace::Workspace {
    crate::workspace::Workspace::single(canonical(other))
}

/// Terminals and AI sessions run in the old folders: the switch asks first, naming how many
/// close, Cancel selected; Continue ends them all (no process left) and switches, and the
/// session store no longer holds them.
#[test]
fn switching_workspace_asks_then_closes_terminals_and_ai_sessions() {
    let (d, other, mut app, pids) = busy_app();
    app.open_workspace(other_ws(&other));
    let msg = confirm_message(&app).expect("the switch asks first");
    assert!(
        msg.contains("Switching workspace closes 2 terminals and 1 AI session."),
        "{msg}"
    );
    assert_eq!(
        app.workspace.paths(),
        [canonical(&d)],
        "nothing switched yet"
    );
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.ai.sessions.len(), 1);
    // Continue is the first button; Cancel is selected.
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), [canonical(&other)], "switched");
    assert!(app.terminal.tabs.is_empty(), "terminals closed");
    assert!(app.ai.sessions.is_empty(), "AI sessions closed");
    assert!(app.ai.picker.is_none(), "no picker on the old folder");
    assert!(!app.terminal.visible && !app.ai.visible);
    for pid in pids {
        wait_gone(pid);
    }
    assert!(crate::ai::restore::capture(&app).sessions.is_empty());
    assert!(crate::session::snapshot(&app).terminal.folders.is_empty());
}

#[test]
fn cancel_keeps_the_workspace_terminals_and_ai_sessions() {
    let (d, other, mut app, pids) = busy_app();
    app.open_workspace(other_ws(&other));
    assert!(app.dialog.is_some());
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), [canonical(&d)]);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(app.terminal.tabs.iter().all(|t| t.running()));
    assert!(app.ai.sessions[0].running());
    for pid in pids {
        assert!(Path::new(&format!("/proc/{pid}")).exists(), "{pid} runs");
    }
    // Esc cancels too.
    app.open_workspace(other_ws(&other));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.workspace.paths(), [canonical(&d)]);
    assert_eq!(app.ai.sessions.len(), 1);
}

/// Nothing open in the panels: the switch does not ask.
#[test]
fn switching_with_no_terminal_or_ai_session_does_not_ask() {
    let (_d, mut app) = ai_app();
    let other = tempfile::tempdir().unwrap();
    app.open_workspace(other_ws(&other));
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), [canonical(&other)]);
}

/// An exited session or terminal is still open (its output shows) and is counted.
#[test]
fn exited_sessions_and_terminals_count_as_open() {
    let (d, mut app) = ai_app();
    let quick = script(d.path(), "quick", QUICK_AGENT);
    app.settings.ai_tools.push(tool("codex", &quick, true));
    crate::ai::open_tool(&mut app, "codex").unwrap();
    crate::ai::open_tool(&mut app, "codex").unwrap();
    wait_exit(&app, 0);
    wait_exit(&app, 1);
    app.terminal
        .tabs
        .push(crate::commands::terminal::TermTab::fake(
            Default::default(),
            "sh",
            vr_term::TermStatus::Exited(0),
        ));
    let other = tempfile::tempdir().unwrap();
    app.open_workspace(other_ws(&other));
    let msg = confirm_message(&app).expect("asks");
    assert!(
        msg.contains("Switching workspace closes 1 terminal and 2 AI sessions."),
        "{msg}"
    );
}

/// The open-sessions question comes first and closes nothing; the unsaved-files question
/// follows, and Cancel there still leaves the terminals, sessions and edits as they were.
/// Discard then switches and closes them.
#[test]
fn the_sessions_question_comes_before_the_unsaved_files_one() {
    let (d, other, mut app, _) = busy_app();
    app.recovery_dir = Some(d.path().join(".recovery"));
    std::fs::write(d.path().join("a.txt"), "a\n").unwrap();
    app.open_path(&d.path().join("a.txt")).unwrap();
    app.focus = Focus::Editor;
    crate::app_tests::ctrl_i(&mut app);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Esc);
    assert!(app.docs[0].is_modified());
    app.open_workspace(other_ws(&other));
    let msg = confirm_message(&app).expect("asks");
    assert!(msg.contains("closes 2 terminals and 1 AI session"), "{msg}");
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    let msg = confirm_message(&app).expect("then asks about the unsaved file");
    assert!(msg.contains("unsaved file(s): a.txt"), "{msg}");
    assert_eq!(app.terminal.tabs.len(), 2, "nothing closed yet");
    assert_eq!(app.ai.sessions.len(), 1);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.workspace.paths(), [canonical(&d)]);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(app.docs[0].is_modified(), "the edit is kept");
    // Again: Continue, then Discard.
    app.open_workspace(other_ws(&other));
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(confirm_message(&app).is_some_and(|m| m.contains("unsaved")));
    let Some(crate::ui::dialog::DialogWidget::Confirm(c)) =
        app.dialog.as_mut().map(|d| &mut d.widget)
    else {
        unreachable!()
    };
    c.selected = 1;
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.workspace.paths(), [canonical(&other)]);
    assert!(app.terminal.tabs.is_empty() && app.ai.sessions.is_empty());
    assert!(app.docs.iter().all(|d| !d.is_modified()));
}

/// `/ws open` of the folder already open changes nothing and asks nothing.
#[test]
fn reopening_the_open_folder_asks_nothing() {
    let (_d, _other, mut app, _) = busy_app();
    crate::slash_tests::set_input_and_enter(&mut app, "/ws open .");
    assert!(app.dialog.is_none());
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(
        crate::slash_tests::notices(&app).contains("is already the open workspace"),
        "{}",
        crate::slash_tests::notices(&app)
    );
}

/// One pass of the event loop at `now`.
pub(crate) fn pass(app: &mut App, now: Instant) {
    crate::event_loop::background_pass(app, now);
}

// ---- no login window (A1, D63, D64, SEC-38) ---------------------------------------------------

/// Prints the `BROWSER` it was started with, as claude would read it.
const BROWSER_AGENT: &str = "#!/bin/sh\nprintf 'BROWSER=[%s]\\n' \"${BROWSER-unset}\"\nexec cat\n";

/// What session `i` got as `BROWSER` (the screen wraps a long path).
fn browser_of(app: &App, i: usize) -> String {
    let text = wait_for(app, i, |s| s.contains("BROWSER=[") && s.contains(']'));
    let flat = text.replace('\n', "");
    let rest = flat.split_once("BROWSER=[").unwrap().1;
    rest.split_once(']').unwrap().0.to_string()
}

/// D64 (A1): vr-ide no longer points claude's `BROWSER` anywhere: every session sees the
/// caller's value, so the tool's own login
/// opens the system browser.
#[test]
fn claude_gets_no_browser_from_vr_ide() {
    let (d, mut app) = ai_app();
    let fake = script(&d.path().join(".bin"), "browser-agent", BROWSER_AGENT);
    app.settings.ai_tools[0] = tool("claude", &fake, true);
    let inherited = match std::env::var_os("BROWSER") {
        Some(v) => v.to_string_lossy().into_owned(),
        None => "unset".into(),
    };
    let claude = app.settings.ai_tools[0].clone();
    let root = canonical(&d);
    crate::ai::spawn_session(&mut app, &claude, StartMode::New, &root, None).unwrap();
    assert_eq!(browser_of(&app, 0), inherited);
}

/// A new attention mark during a loop step asks the frontend for attention (the window's
/// taskbar hint); the terminal frontend ignores it.
#[test]
fn a_new_mark_asks_the_frontend_for_attention() {
    use crate::event_loop::{StepState, step};
    use crate::frontend::tests::FakeFrontend;
    let (_d, mut app) = notify_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_for(&app, 0, |s| s.contains("ready"));
    press(&mut app, KeyCode::F(12));
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
    let (mut f, mut s) = (FakeFrontend::default(), StepState::default());
    step(&mut t, &mut f, &mut s, &mut app, [], Instant::now()).unwrap();
    assert_eq!(f.attention, 0);
    say(&app, 0, "bell");
    let deadline = Instant::now() + WAIT;
    while app.ai.sessions[0].attention.is_none() {
        assert!(Instant::now() < deadline, "session 0 was not marked");
        step(&mut t, &mut f, &mut s, &mut app, [], Instant::now()).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(f.attention, 1);
    // The same mark again asks nothing more.
    step(&mut t, &mut f, &mut s, &mut app, [], Instant::now()).unwrap();
    assert_eq!(f.attention, 1);
}
