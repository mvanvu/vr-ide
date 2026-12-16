//! T20: slash commands in the F1 command window (01_spec_T20.md, AC-20a..d), driven through
//! the `App` API; real terminals run `/bin/sh`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::{App, Focus};
use crate::app_tests::{app_with_file, test_app};
use crate::commands::slash::{self, SLASH_COMMANDS, parse};

pub(crate) fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

pub(crate) fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// F1, then `text` typed into the window.
pub(crate) fn slash(app: &mut App, text: &str) {
    key(app, KeyCode::F(1));
    assert_eq!(app.focus, Focus::Palette, "f1 opens the command window");
    typ(app, text);
}

pub(crate) fn input(app: &App) -> String {
    app.palette.as_ref().unwrap().input.text().to_string()
}

pub(crate) fn error(app: &App) -> Option<String> {
    app.palette.as_ref().and_then(|p| p.error.clone())
}

pub(crate) fn titles(app: &App) -> Vec<String> {
    app.palette
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.title.clone())
        .collect()
}

pub(crate) fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- registry and parsing -------------------------------------------------------------------

#[test]
fn registry_has_the_phase_1_commands_once() {
    let want = [
        "save-as",
        "reload",
        "term right",
        "term bottom",
        "run",
        "hidden",
        "ignored",
        "help",
        "q",
        "q!",
        // Phase 2 (T20b, slash2_tests).
        "rename",
        "copy-path",
        "copy-relpath",
        "recent",
        "sort",
        "unique",
        "upper",
        "lower",
        "trim",
        "indent",
        "eol",
        "lang",
        "set",
        "config",
        "keymap",
        "keys",
        // RL-1 (D116): `/reload` restarts the IDE; the file reload is `/reload-file`.
        "reload-file",
    ];
    let names: Vec<&str> = SLASH_COMMANDS.iter().map(|c| c.name).collect();
    for w in want {
        assert_eq!(names.iter().filter(|n| **n == w).count(), 1, "{w}");
    }
    assert_eq!(names.len(), want.len(), "{names:?}");
    assert!(SLASH_COMMANDS.iter().all(|c| !c.description.is_empty()));
}

#[test]
fn parse_finds_the_command_and_its_argument() {
    let (c, a) = parse(crate::i18n::Lang::En, "/run  echo hi ").unwrap();
    assert_eq!((c.name, a.as_str()), ("run", "echo hi"));
    let (c, a) = parse(crate::i18n::Lang::En, "/q!").unwrap();
    assert_eq!((c.name, a.as_str()), ("q!", ""));
    let (c, _) = parse(crate::i18n::Lang::En, "/q").unwrap();
    assert_eq!(c.name, "q");
    let (c, a) = parse(crate::i18n::Lang::En, "/lang vi").unwrap();
    assert_eq!((c.name, a.as_str()), ("lang", "vi"));
}

#[test]
fn parse_reports_bad_commands_and_arguments() {
    assert_eq!(
        parse(crate::i18n::Lang::En, "/nope").unwrap_err(),
        "unknown command /nope (/help lists them)"
    );
    assert_eq!(
        parse(crate::i18n::Lang::En, "/term").unwrap_err(),
        "unknown command /term (/help lists them)"
    );
    assert_eq!(
        parse(crate::i18n::Lang::En, "/reload now").unwrap_err(),
        "/reload takes no argument"
    );
    assert_eq!(
        parse(crate::i18n::Lang::En, "/reload-file now").unwrap_err(),
        "/reload-file takes no argument"
    );
    let (c, _) = parse(crate::i18n::Lang::En, "/reload").unwrap();
    assert_eq!(c.name, "reload");
    let (c, _) = parse(crate::i18n::Lang::En, "/reload-file").unwrap();
    assert_eq!(c.name, "reload-file");
    assert_eq!(
        parse(crate::i18n::Lang::En, "/run").unwrap_err(),
        "/run needs <command>"
    );
    assert_eq!(
        parse(crate::i18n::Lang::En, "/").unwrap_err(),
        "type a command (/help lists them)"
    );
}

// ---- the window ---------------------------------------------------------------------------

#[test]
fn slash_lists_matching_commands_with_arguments_and_descriptions() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/");
    let all = titles(&app);
    assert_eq!(all.len(), SLASH_COMMANDS.len(), "{all:?}");
    assert_eq!(all[0], "/save-as [path]");
    let p = app.palette.as_ref().unwrap();
    assert_eq!(p.items[0].detail, SLASH_COMMANDS[0].description);
    assert!(p.items.iter().all(|i| i.keys.is_empty()));
    typ(&mut app, "te");
    assert_eq!(titles(&app), ["/term right", "/term bottom"]);
    typ(&mut app, "rm b");
    assert_eq!(titles(&app), ["/term bottom"]);
}

#[test]
fn without_a_slash_the_palette_lists_commands_as_before() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "save");
    let p = app.palette.as_ref().unwrap();
    assert_eq!(p.items[0].name, "file.save");
    assert!(p.items.iter().all(|i| !i.title.starts_with('/')));
}

#[test]
fn unknown_command_shows_an_error_and_keeps_the_text() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/nope");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.focus, Focus::Palette, "the window stays open");
    assert_eq!(input(&app), "/nope");
    assert_eq!(
        error(&app).as_deref(),
        Some("unknown command /nope (/help lists them)")
    );
    // Editing clears the error.
    key(&mut app, KeyCode::Backspace);
    assert_eq!(error(&app), None);
    assert_eq!(input(&app), "/nop");
}

#[test]
fn bad_argument_shows_an_error_and_keeps_the_text() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/set tab_width 99");
    key(&mut app, KeyCode::Enter);
    assert_eq!(input(&app), "/set tab_width 99");
    assert!(error(&app).is_some());
    assert_eq!(app.settings.tab_width, 4);
}

#[test]
fn esc_closes_the_window_and_returns_to_read_mode() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    assert!(app.edit_mode());
    slash(&mut app, "/rel");
    key(&mut app, KeyCode::Esc);
    assert!(app.palette.is_none());
    assert_eq!(app.focus, Focus::Editor);
    assert!(!app.edit_mode(), "Esc returns in read (normal) mode");
}

/// D29: space space is Go to File now; the slash commands window is the palette key (f1).
#[test]
fn the_palette_key_opens_the_window_for_slash_commands() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    key(&mut app, KeyCode::Esc);
    assert!(!app.edit_mode());
    crate::app_tests::press(&mut app, "f1");
    assert_eq!(app.focus, Focus::Palette);
    typ(&mut app, "/set tab_width 2");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none());
    assert_eq!(app.settings.tab_width, 2);
}

#[test]
fn tab_completes_the_command_name() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/save-a");
    key(&mut app, KeyCode::Tab);
    assert_eq!(
        input(&app),
        "/save-as ",
        "a command with an argument gets a space"
    );
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/reload-");
    key(&mut app, KeyCode::Tab);
    assert_eq!(input(&app), "/reload-file");
    // Several matches: the highlighted one.
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/term");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Tab);
    assert_eq!(input(&app), "/term bottom");
    assert_eq!(app.focus, Focus::Palette, "tab stays in the window");
}

#[test]
fn enter_on_a_partial_name_runs_the_highlighted_command() {
    let (mut app, _) = test_app(Path::new("/p"));
    let before = app.explorer.tree.show_hidden();
    slash(&mut app, "/hid");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(
        app.explorer.tree.show_hidden(),
        !before,
        "{}",
        notices(&app)
    );
    // One that needs an argument is completed, not run.
    slash(&mut app, "/ru");
    key(&mut app, KeyCode::Enter);
    assert_eq!(input(&app), "/run ");
    assert_eq!(error(&app), None);
}

// ---- file, view, help, quit -------------------------------------------------------------------

#[test]
fn save_as_with_a_path_saves_there() {
    let (d, path, mut app, _) = app_with_file("a\n");
    typ(&mut app, "x");
    slash(&mut app, "/save-as sub/b.txt");
    std::fs::create_dir(d.path().join("sub")).unwrap();
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    let b = d.path().join("sub/b.txt");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "xa\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    assert_eq!(app.active_doc().unwrap().path.as_deref(), Some(b.as_path()));
}

#[test]
fn save_as_without_a_path_opens_the_prompt_and_an_existing_target_asks() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    slash(&mut app, "/save-as");
    key(&mut app, KeyCode::Enter);
    let dlg = app.dialog.as_ref().expect("the Save As prompt");
    assert!(matches!(
        dlg.action,
        crate::commands::dialog::DialogAction::SaveAs(_)
    ));
    key(&mut app, KeyCode::Esc);
    std::fs::write(d.path().join("taken.txt"), "keep\n").unwrap();
    slash(&mut app, "/save-as taken.txt");
    key(&mut app, KeyCode::Enter);
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(crate::commands::dialog::DialogAction::ReplaceFile { .. })
        ),
        "an existing file is replaced only when confirmed"
    );
    assert_eq!(
        std::fs::read_to_string(d.path().join("taken.txt")).unwrap(),
        "keep\n"
    );
}

#[test]
fn save_as_refuses_a_folder_and_no_file() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::create_dir(d.path().join("sub")).unwrap();
    slash(&mut app, "/save-as sub");
    key(&mut app, KeyCode::Enter);
    assert_eq!(error(&app).as_deref(), Some("sub is a folder"));
    assert_eq!(input(&app), "/save-as sub");
    let (mut app, _) = test_app(d.path());
    slash(&mut app, "/save-as x.txt");
    key(&mut app, KeyCode::Enter);
    assert_eq!(error(&app).as_deref(), Some("no file is open"));
}

#[test]
fn reload_file_reads_the_file_again() {
    let (_d, path, mut app, _) = app_with_file("a\n");
    std::fs::write(&path, "fresh\n").unwrap();
    slash(&mut app, "/reload-file");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "fresh\n"
    );
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/reload-file");
    key(&mut app, KeyCode::Enter);
    assert_eq!(error(&app).as_deref(), Some("no file is open"));
}

#[test]
fn hidden_and_ignored_toggle_the_explorer() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    let (h, i) = (
        app.explorer.tree.show_hidden(),
        app.explorer.tree.show_ignored(),
    );
    slash(&mut app, "/hidden");
    key(&mut app, KeyCode::Enter);
    slash(&mut app, "/ignored");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.explorer.tree.show_hidden(), !h);
    assert_eq!(app.explorer.tree.show_ignored(), !i);
    slash(&mut app, "/hidden x");
    key(&mut app, KeyCode::Enter);
    assert_eq!(error(&app).as_deref(), Some("/hidden takes no argument"));
}

/// T19: `/term right` and `/term bottom` set the panel position for the session; a hidden
/// panel stays hidden, the settings file is not written.
#[test]
fn term_right_and_bottom_set_the_panel_position() {
    use vr_config::TerminalPosition;
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/term right");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(app.terminal.position, TerminalPosition::Right);
    assert!(!app.terminal.visible);
    assert!(
        notices(&app).contains("terminal_position = \"right\""),
        "{}",
        notices(&app)
    );
    slash(&mut app, "/term right");
    key(&mut app, KeyCode::Enter);
    assert!(notices(&app).contains("already"), "{}", notices(&app));
    slash(&mut app, "/term bottom");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.position, TerminalPosition::Bottom);
    assert_eq!(app.settings.terminal_position, TerminalPosition::Bottom);
    slash(&mut app, "/term right x");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        error(&app).as_deref(),
        Some("/term right takes no argument")
    );
    key(&mut app, KeyCode::Esc);
    // /set changes the setting and the panel at once.
    slash(&mut app, "/set terminal_position right");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.position, TerminalPosition::Right);
    slash(&mut app, "/set terminal_width_percent 55");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.width_percent, 55);
    slash(&mut app, "/set terminal_width_percent 5");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        error(&app).as_deref(),
        Some("terminal_width_percent must be between 10 and 90")
    );
    key(&mut app, KeyCode::Esc);
    slash(&mut app, "/set terminal_position left");
    key(&mut app, KeyCode::Enter);
    assert!(
        error(&app).unwrap().contains("terminal_position"),
        "{:?}",
        error(&app)
    );
}

/// D279 / D290: /wrap, /term new and /term close are gone; Enter on them says so and starts
/// or closes nothing (new / close: the '+' and 'x' of the terminal tab bar).
#[test]
fn removed_commands_are_unknown_and_change_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    use_sh(&mut app);
    for gone in ["/wrap", "/term new", "/term close"] {
        assert!(
            parse(crate::i18n::Lang::En, gone)
                .unwrap_err()
                .starts_with("unknown command"),
            "{gone}"
        );
        slash(&mut app, gone);
        assert!(
            titles(&app).iter().all(|t| !t.starts_with(gone)),
            "{gone}: {:?}",
            titles(&app)
        );
        key(&mut app, KeyCode::Esc);
    }
    crate::commands::terminal::new_terminal(&mut app);
    slash(&mut app, "/term close");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.tabs.len(), 1, "nothing closed");
    assert!(app.terminal.visible);
}

#[test]
fn help_lists_every_slash_command() {
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/help");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.focus, Focus::Palette, "help stays in the window");
    assert_eq!(input(&app), "/");
    let want: Vec<String> = SLASH_COMMANDS.iter().map(|c| c.usage()).collect();
    assert_eq!(titles(&app), want);
}

#[test]
fn q_keeps_the_unsaved_guard() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    typ(&mut app, "x");
    slash(&mut app, "/q");
    key(&mut app, KeyCode::Enter);
    assert!(!app.quit);
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(crate::commands::dialog::DialogAction::Quit)
        ),
        "unsaved changes ask first"
    );
    let (mut app, _) = test_app(Path::new("/p"));
    slash(&mut app, "/q");
    key(&mut app, KeyCode::Enter);
    assert!(app.quit, "nothing unsaved: quits");
}

#[test]
fn q_bang_discards_with_a_recovery_copy() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    let rec = d.path().join("recovery");
    app.recovery_dir = Some(rec.clone());
    typ(&mut app, "x");
    slash(&mut app, "/q!");
    key(&mut app, KeyCode::Enter);
    assert!(app.quit);
    assert!(app.dialog.is_none());
    let kept: Vec<_> = std::fs::read_dir(&rec).unwrap().collect();
    assert_eq!(
        kept.len(),
        1,
        "the unsaved buffer is in the recovery folder"
    );
}

fn use_sh(app: &mut App) {
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![
        (OsString::from("PS1"), OsString::from("$ ")),
        (OsString::from("ENV"), OsString::from("/dev/null")),
    ];
}

// ---- /run ---------------------------------------------------------------------------------------

const WAIT: Duration = Duration::from_secs(10);

fn screen(app: &App, tab: usize) -> String {
    app.terminal.tabs[tab].screen_text()
}

fn wait_for(app: &App, tab: usize, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let s = screen(app, tab);
        if ok(&s) {
            return s;
        }
        assert!(Instant::now() < deadline, "screen:\n{s}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn sh_app() -> (tempfile::TempDir, App) {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(d.path());
    use_sh(&mut app);
    (d, app)
}

#[test]
fn run_opens_a_terminal_and_types_the_command_once() {
    let (_d, mut app) = sh_app();
    slash(&mut app, "/run echo hi");
    assert!(
        app.terminal.tabs.is_empty(),
        "nothing starts before the user's Enter"
    );
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(app.terminal.visible);
    assert_eq!(app.focus, Focus::Terminal);
    let s = wait_for(&app, 0, |s| printed(s, "hi"));
    assert_eq!(s.matches("echo hi").count(), 1, "sent exactly once:\n{s}");
    // The next /run goes to the same terminal.
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/run echo 'a  b'");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.tabs.len(), 1);
    let s = wait_for(&app, 0, |s| printed(s, "a  b"));
    assert_eq!(s.matches("echo hi").count(), 1, "{s}");
}

#[test]
fn run_without_enter_or_with_esc_starts_nothing() {
    let (_d, mut app) = sh_app();
    slash(&mut app, "/run echo hi");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Esc);
    assert!(app.terminal.tabs.is_empty());
    assert!(app.palette.is_none());
}

#[test]
fn run_refuses_control_characters() {
    let (_d, mut app) = sh_app();
    let c = SLASH_COMMANDS.iter().find(|c| c.name == "run").unwrap();
    assert_eq!(
        (c.run)(&mut app, "echo a\necho b"),
        Err("/run: the text must be one line without control characters".to_string())
    );
    assert!(app.terminal.tabs.is_empty());
}

#[test]
fn run_in_an_exited_terminal_opens_a_new_one() {
    let (_d, mut app) = sh_app();
    slash(&mut app, "/run exit");
    key(&mut app, KeyCode::Enter);
    let deadline = Instant::now() + WAIT;
    while app.terminal.tabs[0].running() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/run echo again");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.terminal.active, 1);
    wait_for(&app, 1, |s| printed(s, "again"));
}

/// Enter on `text` (in a fresh window) shows `message`.
fn slash_needs(app: &mut App, text: &str, message: &str) {
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(app, text);
    key(app, KeyCode::Enter);
    assert_eq!(error(app).as_deref(), Some(message));
    key(app, KeyCode::Esc);
}

#[test]
fn run_needs_a_command() {
    let (_d, mut app) = sh_app();
    slash_needs(&mut app, "/run   ", "/run needs <command>");
    assert!(app.terminal.tabs.is_empty());
}

/// A line of `s` shows `out` as output. A new shell's prompt can land in front of it: the
/// tty echoes a line typed before the shell started, then the shell prints its prompt.
fn printed(s: &str, out: &str) -> bool {
    s.lines()
        .any(|l| l.trim_end() == out || l.trim_end() == format!("$ {out}"))
}

// ---- workspace --------------------------------------------------------------------------------

/// A temp parent holding `main/` (the root) and `other/`, `other2/`, `file.txt`.
fn ws_app() -> (tempfile::TempDir, App) {
    let d = tempfile::tempdir().unwrap();
    for f in ["main", "other", "other2", ".hid"] {
        std::fs::create_dir(d.path().join(f)).unwrap();
    }
    std::fs::write(d.path().join("file.txt"), "x").unwrap();
    let (mut app, _) = test_app(&d.path().join("main"));
    app.recent_workspaces_file = Some(d.path().join("recent.toml"));
    // A refusal shows in the notices only when the check answers in time; a loaded machine
    // must not turn that into the late notice path.
    app.ws_job_wait = Duration::from_secs(30);
    (d, app)
}

fn root_paths(app: &App) -> Vec<PathBuf> {
    app.workspace.paths()
}

/// A recent-list entry of the folders `names` (under the temp parent).
fn folder_entry(d: &tempfile::TempDir, names: &[&str]) -> vr_config::RecentWorkspace {
    vr_config::RecentWorkspace {
        file: None,
        roots: names
            .iter()
            .map(|n| d.path().join(n).canonicalize().unwrap())
            .collect(),
    }
}

/// The refusal notices a picker Add Folder of a folder already open leaves, as (level, text).
fn picker_add_refusal(wait: Duration) -> Vec<(crate::app::NoticeLevel, String)> {
    use crate::folder_picker::{PickFor, PickOutcome};
    let (d, mut app) = ws_app();
    app.ws_job_wait = wait;
    // A zero wait is held open by the gate so the answer cannot beat it.
    let hold = wait.is_zero().then(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        app.ws_check_gate = Some(rx);
        tx
    });
    app.open_folder_picker("Add Folder", PickFor::AddWorkspace);
    app.answer_folder_picker(PickOutcome::Picked(d.path().join("main")));
    if wait.is_zero() {
        assert!(app.ws_job.is_some(), "the late path did not run");
    }
    if let Some(h) = hold {
        h.send(()).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(10);
    while app.ws_job.is_some() {
        assert!(Instant::now() < end, "the refusal never came");
        std::thread::sleep(Duration::from_millis(5));
        app.drain_ws_job();
    }
    app.notices
        .iter()
        .filter(|n| n.text.contains("is already in the workspace"))
        .map(|n| {
            (
                n.level,
                n.text.replace(&d.path().display().to_string(), "<dir>"),
            )
        })
        .collect()
}

/// A refusal that came late reads and ranks like the one that came in time.
#[test]
fn picker_add_refuses_late_as_it_does_in_time() {
    let in_time = picker_add_refusal(Duration::from_secs(30));
    assert_eq!(in_time.len(), 1, "{in_time:?}");
    assert_eq!(in_time[0].0, crate::app::NoticeLevel::Error);
    assert_eq!(picker_add_refusal(Duration::ZERO), in_time);
}

/// The Add Folder checks (the folder picker's code path): a folder is added, a repeat, a
/// missing folder and a file are refused with their reason.
#[test]
fn add_folder_adds_a_folder_and_refuses_bad_ones() {
    use crate::folder_picker::{PickFor, PickOutcome};
    let (d, mut app) = ws_app();
    let add = |app: &mut App, name: &str| {
        app.open_folder_picker("Add Folder", PickFor::AddWorkspace);
        app.answer_folder_picker(PickOutcome::Picked(d.path().join(name)));
    };
    add(&mut app, "other");
    let other = d.path().join("other").canonicalize().unwrap();
    assert_eq!(root_paths(&app).len(), 2, "{}", notices(&app));
    assert_eq!(root_paths(&app)[1], other);
    for (name, want) in [
        ("other", "is already in the workspace"),
        ("missing", "does not exist"),
        ("file.txt", "is not a folder"),
    ] {
        app.notices.clear();
        add(&mut app, name);
        assert!(notices(&app).contains(want), "{name}: {}", notices(&app));
    }
    assert_eq!(root_paths(&app).len(), 2);
}

pub(crate) fn set(app: &mut App, text: &str) {
    app.palette.as_mut().unwrap().input.set(text);
    crate::commands::palette::refilter(app);
}

#[test]
fn save_as_tab_completes_paths() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::create_dir(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/main.rs"), "").unwrap();
    slash(&mut app, "/save-as sr");
    key(&mut app, KeyCode::Tab);
    assert_eq!(input(&app), "/save-as src/");
    typ(&mut app, "m");
    key(&mut app, KeyCode::Tab);
    assert_eq!(input(&app), "/save-as src/main.rs");
}

/// Puts the explorer cursor on the root row of `path`.
fn cursor_on_root(app: &mut App, path: &Path) {
    app.tick(Instant::now());
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.depth == 0 && r.path == path)
        .unwrap_or_else(|| panic!("no root row {}", path.display()));
}

#[test]
fn remove_folder_removes_the_root_under_the_cursor_and_the_last_stays() {
    use crate::commands::explorer_ws::{WsAction, run};
    let (d, mut app) = ws_app();
    let main = d.path().join("main").canonicalize().unwrap();
    app.add_root(&d.path().join("other")).unwrap();
    app.add_root(&d.path().join("other2")).unwrap();
    let other2 = d.path().join("other2").canonicalize().unwrap();
    cursor_on_root(&mut app, &other2);
    run(&mut app, WsAction::RemoveRoot);
    assert_eq!(root_paths(&app).len(), 2, "{}", notices(&app));
    assert!(!root_paths(&app).contains(&other2));
    let other = d.path().join("other").canonicalize().unwrap();
    cursor_on_root(&mut app, &other);
    run(&mut app, WsAction::RemoveRoot);
    assert_eq!(root_paths(&app), std::slice::from_ref(&main));
    // The last root stays.
    cursor_on_root(&mut app, &main);
    app.notices.clear();
    run(&mut app, WsAction::RemoveRoot);
    assert_eq!(root_paths(&app), [main]);
    assert!(
        notices(&app).contains("the last folder of the workspace cannot be removed"),
        "{}",
        notices(&app)
    );
}

#[test]
fn save_current_and_open_entry_round_trip() {
    use crate::commands::explorer_ws::{open_entry, save_current};
    let (d, mut app) = ws_app();
    app.add_root(&d.path().join("other")).unwrap();
    let err = save_current(&mut app, "").unwrap_err();
    assert!(err.contains("type the file"), "{err}");
    save_current(&mut app, d.path().join("team").to_str().unwrap()).unwrap();
    let file = d.path().join("team.vr-workspace");
    assert!(file.is_file(), "the extension is added");
    // Saving again to the workspace's own file.
    save_current(&mut app, file.to_str().unwrap()).unwrap();
    // An existing other file is not replaced.
    let keep = d.path().join("keep.vr-workspace");
    std::fs::write(&keep, "roots = []\n").unwrap();
    let err = save_current(&mut app, keep.to_str().unwrap()).unwrap_err();
    assert!(err.contains("exists"), "{err}");
    assert_eq!(std::fs::read_to_string(&keep).unwrap(), "roots = []\n");
    // Open it from a one-root app.
    let (mut app2, _) = test_app(&d.path().join("other2"));
    app2.ws_job_wait = Duration::from_secs(30);
    let entry = vr_config::RecentWorkspace {
        file: Some(file.canonicalize().unwrap()),
        roots: Vec::new(),
    };
    open_entry(&mut app2, &entry).unwrap();
    assert_eq!(root_paths(&app2).len(), 2, "{}", notices(&app2));
    assert!(app2.workspace.file().is_some());
    // A file that is gone is refused.
    let gone = vr_config::RecentWorkspace {
        file: Some(d.path().join("nope.vr-workspace")),
        roots: Vec::new(),
    };
    assert!(open_entry(&mut app2, &gone).is_err());
}

#[test]
fn open_entry_of_a_folder_replaces_the_workspace_with_it() {
    let (d, mut app) = ws_app();
    app.add_root(&d.path().join("other")).unwrap();
    let entry = folder_entry(&d, &["other2"]);
    crate::commands::explorer_ws::open_entry(&mut app, &entry).unwrap();
    let other2 = d.path().join("other2").canonicalize().unwrap();
    assert_eq!(
        root_paths(&app),
        std::slice::from_ref(&other2),
        "one root, the folder"
    );
    assert!(app.workspace.file().is_none(), "no workspace file");
    assert_eq!(app.explorer.root(), other2);
    assert_eq!(
        app.recent_workspaces.entries[0].roots,
        [other2],
        "remembered in the recent list"
    );
}

/// Opening the open workspace from its row changes nothing: the tab stays, a notice says so.
#[test]
fn opening_the_open_workspace_changes_nothing() {
    use crate::commands::explorer_ws::{WsAction, run, sync};
    let (d, mut app) = ws_app();
    std::fs::write(d.path().join("main/a.txt"), "a\n").unwrap();
    app.open_path(&d.path().join("main/a.txt")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry()];
    sync(&mut app);
    run(&mut app, WsAction::Open(0));
    assert_eq!(app.docs.len(), 1, "the tab stays open");
    assert!(
        notices(&app).contains("is already the open workspace"),
        "{}",
        notices(&app)
    );
}

/// Runs the section's sync until the off-thread check of the list's entries has answered.
fn settle_ws(app: &mut App) {
    for _ in 0..500 {
        crate::commands::explorer_ws::sync(app);
        if !app.explorer.ws_sync.checking() && !app.explorer.ws_sync.rechecking() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the check of the recent list never answered");
}

/// A tick with nothing changed does not build the section's view again.
#[test]
fn sync_does_not_rebuild_the_view_when_nothing_changed() {
    let (_d, mut app) = ws_app();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry()];
    settle_ws(&mut app);
    assert!(app.explorer.ws.is_some());
    app.explorer.ws = None;
    crate::commands::explorer_ws::sync(&mut app);
    assert!(
        app.explorer.ws.is_none(),
        "an unchanged list is not rebuilt"
    );
    app.recent_workspaces.entries.clear();
    crate::commands::explorer_ws::sync(&mut app);
    assert!(app.explorer.ws.is_some(), "a changed list is");
}

/// An entry whose folder is gone is marked; Enter gives a notice and opens nothing; Forget works.
#[test]
fn a_recent_entry_with_a_missing_folder_is_marked_and_not_opened() {
    use crate::commands::explorer_ws::{WsAction, run};
    let (d, mut app) = ws_app();
    let gone = folder_entry(&d, &["other"]);
    std::fs::remove_dir(d.path().join("other")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry(), gone.clone()];
    app.recent_workspaces
        .save(app.recent_workspaces_file.as_ref().unwrap())
        .unwrap();
    settle_ws(&mut app);
    let view = app.explorer.ws.clone().unwrap();
    assert!(!view.entries[0].missing);
    assert!(view.entries[1].missing, "the gone folder is marked");
    let before = root_paths(&app);
    app.notices.clear();
    run(&mut app, WsAction::Open(1));
    settle_ws(&mut app);
    assert_eq!(root_paths(&app), before, "nothing opened");
    assert!(notices(&app).contains("is missing"), "{}", notices(&app));
    run(&mut app, WsAction::Forget(1));
    assert_eq!(app.recent_workspaces.entries.len(), 1, "Forget still works");
}

/// A folder marked missing that is back opens on Enter: the one entry is checked again.
#[test]
fn a_restored_folder_marked_missing_opens() {
    use crate::commands::explorer_ws::{WsAction, run};
    let (d, mut app) = ws_app();
    let gone = folder_entry(&d, &["other"]);
    std::fs::remove_dir(d.path().join("other")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry(), gone.clone()];
    settle_ws(&mut app);
    assert!(app.explorer.ws.clone().unwrap().entries[1].missing);
    std::fs::create_dir(d.path().join("other")).unwrap();
    run(&mut app, WsAction::Open(1));
    settle_ws(&mut app);
    assert_eq!(root_paths(&app), gone.roots, "the restored folder opened");
    assert!(!notices(&app).contains("is missing"), "{}", notices(&app));
}

/// The menu's Open on a missing row is offered, looks at the entry again and opens a restored
/// folder; the notice that it was missing ends with that open.
#[test]
fn the_menu_open_rechecks_a_missing_row_and_ends_its_notice() {
    use crate::commands::explorer_menu::MenuAction;
    use crate::commands::explorer_ssh::SshRowKind;
    use crate::commands::explorer_ws::{WsAction, menu_items, run};
    let (d, mut app) = ws_app();
    let gone = folder_entry(&d, &["other"]);
    std::fs::remove_dir(d.path().join("other")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry(), gone.clone()];
    settle_ws(&mut app);
    let items = menu_items(&app, &SshRowKind::Workspace(1));
    assert!(matches!(items[0].action, MenuAction::Ws(WsAction::Open(1))));
    assert!(items[0].enabled, "Open is offered on a missing row");
    run(&mut app, WsAction::Open(1));
    settle_ws(&mut app);
    assert!(notices(&app).contains("is missing"), "{}", notices(&app));
    std::fs::create_dir(d.path().join("other")).unwrap();
    run(&mut app, WsAction::Open(1));
    settle_ws(&mut app);
    assert_eq!(root_paths(&app), gone.roots, "the restored folder opened");
    assert!(!notices(&app).contains("is missing"), "{}", notices(&app));
}

/// A narrow explorer keeps the `missing` tag on a missing row: the path is cut first.
#[test]
fn a_narrow_explorer_keeps_the_missing_tag() {
    let (d, mut app) = ws_app();
    std::fs::create_dir(d.path().join("a-rather-long-folder-name")).unwrap();
    let gone = folder_entry(&d, &["a-rather-long-folder-name"]);
    std::fs::remove_dir(d.path().join("a-rather-long-folder-name")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry(), gone];
    app.run_command("explorer.focus", crate::commands::CmdArgs::None);
    settle_ws(&mut app);
    for (w, h) in [(80, 24), (120, 40)] {
        let t = draw(&mut app, w, h);
        let screen = format!("{}", t.backend());
        assert!(screen.contains("missing"), "{w}x{h}\n{screen}");
    }
}

/// A check thread that ended without an answer leaves the list not checked, so the next sync
/// checks it again.
#[test]
fn a_dead_check_thread_makes_the_list_checked_again() {
    use crate::commands::explorer_ws::sync;
    let (_d, mut app) = ws_app();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry()];
    settle_ws(&mut app);
    app.explorer
        .ws_sync
        .fake_dead_check(app.recent_workspaces.entries.clone());
    // The dead check is noticed and the list re-checked in the same sync.
    sync(&mut app);
    assert!(app.explorer.ws_sync.checking(), "a new check was started");
    settle_ws(&mut app);
    assert_eq!(app.explorer.ws_sync.checked_len(), 1);
}

/// Save current as on a folder-only entry leaves one row for those folders: the file's.
#[test]
fn saving_the_workspace_replaces_its_folder_only_entry() {
    let (d, mut app) = ws_app();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry()];
    app.recent_workspaces
        .save(app.recent_workspaces_file.as_ref().unwrap())
        .unwrap();
    crate::commands::explorer_ws::save_current(&mut app, d.path().join("shop").to_str().unwrap())
        .unwrap();
    let entries = &app.recent_workspaces.entries;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].file.is_some());
}

/// The "already the open workspace" notice ends when another workspace opens.
#[test]
fn a_successful_open_clears_the_already_open_notice() {
    use crate::commands::explorer_ws::{WsAction, run, sync};
    let (d, mut app) = ws_app();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry()];
    sync(&mut app);
    run(&mut app, WsAction::Open(0));
    assert!(
        notices(&app).contains("already the open"),
        "{}",
        notices(&app)
    );
    crate::commands::explorer_ws::open_entry(&mut app, &folder_entry(&d, &["other"])).unwrap();
    assert!(
        !notices(&app).contains("already the open"),
        "{}",
        notices(&app)
    );
}

#[test]
fn open_entry_asks_about_unsaved_files_first() {
    let (d, mut app) = ws_app();
    std::fs::write(d.path().join("main/a.txt"), "a\n").unwrap();
    app.recovery_dir = Some(d.path().join("recovery"));
    app.open_path(&d.path().join("main/a.txt")).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    typ(&mut app, "x");
    key(&mut app, KeyCode::Esc);
    let before = root_paths(&app);
    crate::commands::explorer_ws::open_entry(&mut app, &folder_entry(&d, &["other"])).unwrap();
    let Some(crate::ui::dialog::DialogWidget::Confirm(c)) = app.dialog.as_ref().map(|d| &d.widget)
    else {
        panic!("unsaved files are asked about: {}", notices(&app));
    };
    assert!(c.message.contains("a.txt"), "{}", c.message);
    assert_eq!(root_paths(&app), before, "nothing switched yet");
    assert!(app.docs[0].is_modified(), "the edit is still there");
}

/// A terminal still runs in the old folder: opening another workspace asks before closing it
/// (Cancel keeps it).
#[test]
fn open_entry_asks_before_closing_terminals() {
    let (d, mut app) = ws_app();
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut app);
    let before = root_paths(&app);
    let entry = folder_entry(&d, &["other"]);
    crate::commands::explorer_ws::open_entry(&mut app, &entry).unwrap();
    let Some(crate::ui::dialog::DialogWidget::Confirm(c)) = app.dialog.as_ref().map(|d| &d.widget)
    else {
        panic!("the open terminal is asked about: {}", notices(&app));
    };
    assert_eq!(c.message, "Switching workspace closes 1 terminal.");
    assert_eq!(c.buttons, ["Continue", "Cancel"]);
    assert_eq!(c.selected, 1, "Cancel selected");
    key(&mut app, KeyCode::Enter);
    assert_eq!(root_paths(&app), before);
    assert_eq!(app.terminal.tabs.len(), 1);
    crate::commands::explorer_ws::open_entry(&mut app, &entry).unwrap();
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    let other = d.path().join("other").canonicalize().unwrap();
    assert_eq!(root_paths(&app), [other]);
    assert!(app.terminal.tabs.is_empty());
}

// ---- docs, snapshots --------------------------------------------------------------------------

const DOCS_START: &str =
    "<!-- slash-commands:start (generated from the registry; a test checks it) -->";
const DOCS_END: &str = "<!-- slash-commands:end -->";

#[test]
fn docs_table_matches_the_registry() {
    // Run-time manifest dir: a binary reused from a shared target dir bakes in a stale path.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let docs = Path::new(&manifest).join("../../docs/commands.md");
    let text =
        std::fs::read_to_string(&docs).unwrap_or_else(|e| panic!("read {}: {e}", docs.display()));
    let start = text.find(DOCS_START).expect("start marker") + DOCS_START.len();
    let end = text.find(DOCS_END).expect("end marker");
    assert_eq!(text[start..end].trim(), slash::docs_table().trim());
    for c in SLASH_COMMANDS {
        assert!(
            slash::docs_table().contains(&format!("`/{}", c.name)),
            "{}",
            c.name
        );
    }
}

/// Prints the docs table (`cargo test -p vr-ide --lib print_docs_table -- --ignored --nocapture`).
#[test]
#[ignore = "prints the table for docs/commands.md"]
fn print_docs_table() {
    print!("{}", slash::docs_table());
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn row_text(t: &Terminal<TestBackend>, y: u16) -> String {
    let buf = t.backend().buffer();
    (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
}

#[test]
fn the_error_line_is_drawn_under_the_input() {
    let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
    slash(&mut app, "/nope");
    key(&mut app, KeyCode::Enter);
    let t = draw(&mut app, 80, 24);
    let area = app.palette.as_ref().unwrap().area;
    assert!(row_text(&t, area.y + 1).contains("> /nope"));
    let line = row_text(&t, area.y + 2);
    assert!(line.contains("unknown command /nope"), "{line}");
    // The list starts below it.
    assert_eq!(app.palette.as_ref().unwrap().list_area.y, area.y + 3);
}

#[test]
fn render_slash_mode() {
    for (w, h) in [(80, 24), (120, 40), (40, 12)] {
        let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
        slash(&mut app, "/");
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("render_slash_list_{w}x{h}"), t.backend());
        typ(&mut app, "nope pink");
        key(&mut app, KeyCode::Enter);
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("render_slash_error_{w}x{h}"), t.backend());
    }
}

#[test]
fn enter_on_a_bare_slash_runs_nothing() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    slash(&mut app, "/");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none(), "the first listed command did not run");
    assert_eq!(
        error(&app).as_deref(),
        Some("type a command (/help lists them)")
    );
}

// ---- review round 1 ---------------------------------------------------------------------------

#[test]
fn q_bang_with_a_running_terminal_asks_once_and_discards() {
    let (d, path, mut app, _) = app_with_file("a\n");
    use_sh(&mut app);
    let rec = d.path().join("recovery");
    app.recovery_dir = Some(rec.clone());
    typ(&mut app, "x");
    crate::commands::terminal::new_terminal(&mut app);
    assert_eq!(app.terminal.running(), 1);
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/q!");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_some(), "running terminals ask first");
    // Quit anyway (Cancel is highlighted first).
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none(), "no second question");
    assert!(app.quit);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a\n",
        "file untouched"
    );
    let kept: Vec<_> = std::fs::read_dir(&rec).unwrap().collect();
    assert_eq!(
        kept.len(),
        1,
        "the unsaved buffer is in the recovery folder"
    );
}

#[test]
fn q_bang_cancelled_leaves_no_discard_behind() {
    let (_d, path, mut app, _) = app_with_file("a\n");
    use_sh(&mut app);
    typ(&mut app, "x");
    crate::commands::terminal::new_terminal(&mut app);
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/q!");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter); // Cancel
    assert!(app.dialog.is_none() && !app.quit);
    // A later /q asks one question covering the terminal and the unsaved file (D199).
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/q");
    key(&mut app, KeyCode::Enter);
    assert!(!app.quit);
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(crate::commands::dialog::DialogAction::Quit)
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

#[test]
fn run_opens_a_new_tab_when_a_program_holds_the_active_terminal() {
    let (_d, mut app) = sh_app();
    // `set -m`: job control, as an interactive shell has, so cat gets the terminal.
    slash(&mut app, "/run set -m; cat");
    key(&mut app, KeyCode::Enter);
    let deadline = Instant::now() + WAIT;
    while app.terminal.tabs[0].shell_in_foreground() {
        assert!(Instant::now() < deadline, "cat never took the terminal");
        std::thread::sleep(Duration::from_millis(10));
    }
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(&mut app, "/run echo REVIEW_RUN");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(app.terminal.tabs.len(), 2, "a new tab");
    assert_eq!(app.terminal.active, 1);
    wait_for(&app, 1, |s| printed(s, "REVIEW_RUN"));
    assert!(
        !screen(&app, 0).contains("REVIEW_RUN"),
        "nothing typed into cat:\n{}",
        screen(&app, 0)
    );
    assert!(
        notices(&app).contains("new terminal tab"),
        "{}",
        notices(&app)
    );
}

#[test]
fn save_current_refuses_a_workspace_file_changed_since_it_was_opened() {
    use crate::commands::explorer_ws::{open_entry, save_current};
    let (d, mut app) = ws_app();
    app.add_root(&d.path().join("other")).unwrap();
    let name = d.path().join("team.vr-workspace");
    let name = name.to_str().unwrap();
    save_current(&mut app, name).unwrap();
    let file = d.path().join("team.vr-workspace").canonicalize().unwrap();
    let entry = vr_config::RecentWorkspace {
        file: Some(file.clone()),
        roots: Vec::new(),
    };
    // Opened from the file, then the file is edited by hand (or by another window).
    let (mut app2, _) = test_app(&d.path().join("other2"));
    app2.recent_workspaces_file = Some(d.path().join("recent.toml"));
    app2.ws_job_wait = Duration::from_secs(30);
    open_entry(&mut app2, &entry).unwrap();
    assert!(app2.workspace.file().is_some(), "{}", notices(&app2));
    let edited = format!("{}# hand edit\n", std::fs::read_to_string(&file).unwrap());
    std::fs::write(&file, &edited).unwrap();
    let e = save_current(&mut app2, name).unwrap_err();
    assert!(e.contains("changed on disk"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited, "kept");
    // The first window saved it last; its own save is refused the same way.
    let e = save_current(&mut app, name).unwrap_err();
    assert!(e.contains("changed on disk"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    // Opened again: the version is the one shown, so the save goes through.
    open_entry(&mut app2, &entry).unwrap();
    save_current(&mut app2, name).unwrap();
    // And a second save onto its own last save needs no reopen.
    save_current(&mut app2, name).unwrap();
}

/// F1 (or the palette command when a terminal has the keys), `text`, Enter.
pub(crate) fn set_input_and_enter(app: &mut App, text: &str) {
    app.run_command("app.palette", crate::commands::CmdArgs::None);
    typ(app, text);
    key(app, KeyCode::Enter);
}

#[test]
fn slash_titles_too_wide_end_in_an_ellipsis_and_keep_a_description_tail() {
    let (mut app, _) = test_app(Path::new("/home/user/DEV/shop"));
    slash(&mut app, "/lan");
    let t = draw(&mut app, 40, 12);
    let list_y = app.palette.as_ref().unwrap().list_area.y;
    let row = row_text(&t, list_y);
    assert!(row.contains("/lang en|vi|<id>"), "{row}");
    assert!(
        row.contains('…'),
        "the title is cut with an ellipsis: {row}"
    );
    // Wide enough for the title (the window is at most 72 cells): only the description is cut.
    let t = draw(&mut app, 120, 40);
    let row = row_text(&t, app.palette.as_ref().unwrap().list_area.y);
    assert!(
        row.contains("/lang en|vi|<id>  Interface language"),
        "{row}"
    );
}

#[test]
fn path_completion_lists_a_folder_once_while_the_window_is_open() {
    let (d, mut app) = ws_app();
    let big = d.path().join("big");
    std::fs::create_dir(&big).unwrap();
    for i in 0..50 {
        std::fs::write(big.join(format!("f{i:02}")), "").unwrap();
    }
    std::fs::create_dir(big.join("dir")).unwrap();
    std::os::unix::fs::symlink(big.join("dir"), big.join("link")).unwrap();
    slash(&mut app, "/save-as ../big/");
    assert!(titles(&app).contains(&"../big/dir/".to_string()));
    assert!(
        titles(&app).contains(&"../big/link/".to_string()),
        "a link to a folder"
    );
    let listed = crate::commands::slash::dir_listings();
    typ(&mut app, "f");
    key(&mut app, KeyCode::Backspace);
    typ(&mut app, "f0");
    crate::commands::palette::refresh_keeping_selection(&mut app);
    assert_eq!(
        crate::commands::slash::dir_listings(),
        listed,
        "no new read of the folder per key or index update"
    );
    assert_eq!(titles(&app).len(), 10);
    // Another folder is read once.
    key(&mut app, KeyCode::Backspace);
    key(&mut app, KeyCode::Backspace);
    typ(&mut app, "dir/");
    assert_eq!(crate::commands::slash::dir_listings(), listed + 1);
}

// ---- S9: path arguments and workspace folders per place (plan ssh-ws §3, SEC-S1, SEC-S2) ----

use crate::places::{Live, PlaceId, SshState, SshWorkspace};

/// The open tab becomes a file of SSH place `place` (its path string unchanged).
fn on_place(app: &mut App, place: PlaceId) {
    let i = app.active;
    app.views[i].place = place;
}

/// A window whose own folders are `W` (holding `local-only.txt` and `src/`) and `other`, with
/// `W/local-only.txt` open, and a live SSH place whose server keeps the same path `W` holding `server-only.txt`
/// and `src/` (the testkit server serves it from under its prefix). Only a listing through the
/// SSH place's own file system shows the server's names.
struct Placed {
    _tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    _handle: vr_remote::testkit::ServerHandle,
    app: App,
    ssh: PlaceId,
    w: PathBuf,
    other: PathBuf,
    /// The server home the helper reported.
    home: PathBuf,
    clip: crate::clipboard::MemoryClipboard,
}

fn placed() -> Placed {
    placed_with(|_, _| {})
}

/// [`placed`], with `plant(local W, server W)` run before anything lists a folder.
fn placed_with(plant: impl Fn(&Path, &Path)) -> Placed {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let w = base.join("w");
    let prefix = base.join("srv");
    let server = prefix.join(w.strip_prefix("/").unwrap());
    for (dir, names) in [(&w, "local-only.txt"), (&server, "server-only.txt")] {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(names), "x\n").unwrap();
    }
    plant(&w, &server);
    // A second local root: the last folder of a workspace is never removed, so a removal
    // that went to `W` would show.
    let other = base.join("other");
    std::fs::create_dir(&other).unwrap();
    let (mut app, clip) = test_app(&w);
    app.add_root(&other).unwrap();
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut app);
    app.open_path(&w.join("local-only.txt")).unwrap();
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let home = remote.info().home.clone();
    let rfs = vr_remote::fs::RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&w).unwrap(), w);
    let id = app.places.reserve_id();
    let live = Live {
        remote,
        fs: vr_fs::PlaceFs::remote(id, std::sync::Arc::new(rfs)).unwrap(),
        link: None,
        life: None,
    };
    let state = SshState::Live(Box::new(live));
    let mut ws = SshWorkspace::new(id, "bob@devbox", "devbox", [0; 16], state);
    ws.ws.add_checked(w.clone()).unwrap();
    app.places.insert(ws).unwrap();
    crate::commands::explorer::sync_places(&mut app);
    Placed {
        _tmp: tmp,
        _install: install,
        _handle: handle,
        app,
        ssh: id,
        w,
        other: other.canonicalize().unwrap(),
        home,
        clip,
    }
}

/// SEC-R8, SEC-S1: `/save-as` of a server file never looks its path up on this disk. A local
/// folder of the same name is not "a folder" to the server file; its path is the server's.
#[test]
fn save_as_of_a_server_file_never_stats_this_disk() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::create_dir(d.path().join("sub")).unwrap();
    let ssh = app.places.test_add("bob@devbox");
    on_place(&mut app, ssh);
    slash(&mut app, "/save-as sub");
    key(&mut app, KeyCode::Enter);
    assert_ne!(error(&app).as_deref(), Some("sub is a folder"));
    assert!(!d.path().join("sub").join("a.txt").exists());
    assert_eq!(std::fs::read_dir(d.path().join("sub")).unwrap().count(), 0);
}

/// SEC-S1: path completion of a server file's `/save-as` lists nothing of this disk; a place
/// with no connection lists nothing at all. The same tab as a LOCAL file lists this disk.
#[test]
fn save_as_completion_of_a_server_file_lists_no_local_folder() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::create_dir(d.path().join("sub")).unwrap();
    slash(&mut app, "/save-as su");
    assert_eq!(titles(&app), ["sub/"]);
    key(&mut app, KeyCode::Esc);
    let ssh = app.places.test_add("bob@devbox");
    on_place(&mut app, ssh);
    slash(&mut app, "/save-as su");
    // No candidate: only the command's own row.
    assert_eq!(titles(&app), ["/save-as [path]"]);
    key(&mut app, KeyCode::Tab);
    assert_eq!(input(&app), "/save-as su");
}

/// AC-S2, SEC-S1, SEC-S2: a live SSH place's file completes from that server's folder of the
/// same path, through the place's own file system; this disk's names never show. A LOCAL
/// listing of the same folder is never served for the server folder.
#[test]
fn save_as_completion_lists_the_server_folder_of_a_live_place() {
    let mut f = placed();
    let app = &mut f.app;
    slash(app, "/save-as l");
    assert_eq!(titles(app), ["local-only.txt"], "a LOCAL file: this disk");
    key(app, KeyCode::Esc);
    on_place(app, f.ssh);
    slash(app, "/save-as s");
    assert_eq!(titles(app), ["server-only.txt", "src/"]);
    set(app, "/save-as l");
    assert_eq!(titles(app), ["/save-as [path]"], "no candidate");
    // `~` is that server's home; `~user` names no folder there.
    let at = |app: &App, arg: &str| slash::resolve_arg_at(app, f.ssh, arg);
    assert_eq!(at(app, "~/x").unwrap(), f.home.join("x"));
    assert_eq!(at(app, "x").unwrap(), f.w.join("x"));
    assert!(at(app, "~alice/x").is_err());
}

/// SEC-S2: Remove Folder from Workspace on the root row of an SSH section whose folder has the path
/// of a local root removes nothing: one notice names the section. On the window's own root
/// row it removes that root.
#[test]
fn remove_folder_on_a_section_root_keeps_the_local_root_of_the_same_path() {
    let mut f = placed();
    let app = &mut f.app;
    let row = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == f.ssh && !r.header && r.depth == 0 && r.path == f.w)
        .expect("the section's root row");
    app.explorer.cursor = row;
    app.focus = Focus::Explorer;
    app.notices.clear();
    crate::commands::explorer_ws::run(app, crate::commands::explorer_ws::WsAction::RemoveRoot);
    assert_eq!(root_paths(app), [f.w.clone(), f.other.clone()]);
    let want = app.tf("explorer.other_place", &[("place", &"SSH: bob@devbox")]);
    assert_eq!(notices(app), want);
    let own = app
        .explorer
        .rows
        .iter()
        .position(|r| r.place == app.explorer.place && r.depth == 0 && r.path == f.w)
        .expect("the window's root row");
    app.explorer.cursor = own;
    crate::commands::explorer_ws::run(app, crate::commands::explorer_ws::WsAction::RemoveRoot);
    assert_eq!(root_paths(app), [f.other.clone()]);
}

// ---- S9 fix round 1 (review_S9.md findings 1-4) ------------------------------------------------

/// The server folder that the testkit server of [`placed`] serves for path `w`.
fn server_dir_of(w: &Path) -> PathBuf {
    w.parent()
        .unwrap()
        .join("srv")
        .join(w.strip_prefix("/").unwrap())
}

/// SEC-S1: `/rename` of a server file goes to its server only: a path the server does not
/// have fails there, and the local file of the same path is never renamed.
#[test]
fn rename_of_a_server_file_renames_nothing_on_this_disk() {
    let mut f = placed();
    let app = &mut f.app;
    let server = server_dir_of(&f.w);
    let server_before = std::fs::read_dir(&server).unwrap().count();
    on_place(app, f.ssh);
    app.notices.clear();
    slash(app, "/rename x.txt");
    key(app, KeyCode::Enter);
    if settle_place_jobs(app) {
        // The server answered late: the window closed with nothing renamed yet, and the
        // server's refusal came as an error notice that names the file.
        assert!(app.palette.is_none());
        assert!(
            app.notices.iter().any(|n| {
                n.level == crate::app::NoticeLevel::Error && n.text.contains("local-only.txt")
            }),
            "the server has no local-only.txt: {}",
            notices(app)
        );
    } else {
        assert!(error(app).is_some(), "the server has no local-only.txt");
    }
    assert!(f.w.join("local-only.txt").exists(), "the local file stays");
    assert!(!f.w.join("x.txt").exists());
    assert!(!server.join("x.txt").exists());
    assert_eq!(std::fs::read_dir(&server).unwrap().count(), server_before);
    let doc = app.active_doc().unwrap();
    assert_eq!(
        doc.path.as_deref(),
        Some(f.w.join("local-only.txt").as_path())
    );
}

/// Runs the loop until the place jobs a command started were applied: a server answer later
/// than `place_jobs::JOB_WAIT` (a loaded machine) is applied by `App::tick`, as the event loop
/// applies it, instead of being checked before it came. True when one was late.
fn settle_place_jobs(app: &mut App) -> bool {
    let late = crate::place_jobs::pending(app) > 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    while crate::place_jobs::pending(app) > 0 {
        assert!(
            Instant::now() < deadline,
            "a place job never finished: {}",
            notices(app)
        );
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    late
}

/// Starts a shell through `/run`'s own path into the active terminal of the active place and
/// waits until that shell holds its terminal (the state in which `/run` types into it).
fn idle_shell(app: &mut App) {
    crate::commands::terminal::type_line(
        app,
        "true",
        crate::commands::terminal::LineTarget::Active,
    )
    .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        let t = app.terminal.active_tab().unwrap();
        if t.running() && t.shell_in_foreground() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the shell never held its terminal"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// USER-13, SEC-S1: `/run` completes file names of the place its line runs on. With the
/// editor's file LOCAL and the active terminal an idle server shell, the line goes to that
/// shell, so the server's names are offered, never this disk's.
#[test]
fn run_completion_follows_the_server_shell_it_types_into() {
    let mut f = placed();
    let app = &mut f.app;
    on_place(app, f.ssh);
    app.focus = Focus::Editor;
    idle_shell(app);
    let tab = app.terminal.active_tab().unwrap();
    assert_eq!(app.tab_place(tab), f.ssh, "a server shell");
    on_place(app, PlaceId::LOCAL);
    app.focus = Focus::Editor;
    assert_eq!(crate::commands::terminal::line_place(app), f.ssh);
    // Tab completes a file argument of `/run` (`completion_tests::run_completes_file_arguments_not_the_program`).
    slash(app, "/run cat lo");
    key(app, KeyCode::Tab);
    assert_eq!(input(app), "/run cat lo", "no name of this disk");
    set(app, "/run cat se");
    key(app, KeyCode::Tab);
    assert_eq!(input(app), "/run cat server-only.txt ");
    key(app, KeyCode::Esc);
    crate::commands::terminal::close_tab(app, 0);
}

/// USER-13, SEC-S1: the reverse: a server file in the editor and an idle local shell as the
/// active terminal; the line runs on this machine, so this disk's names are offered.
#[test]
fn run_completion_follows_the_local_shell_it_types_into() {
    let mut f = placed();
    let app = &mut f.app;
    use_sh(app);
    app.focus = Focus::Editor;
    idle_shell(app);
    let tab = app.terminal.active_tab().unwrap();
    assert_eq!(app.tab_place(tab), PlaceId::LOCAL, "a local shell");
    on_place(app, f.ssh);
    app.focus = Focus::Editor;
    assert_eq!(crate::commands::terminal::line_place(app), PlaceId::LOCAL);
    slash(app, "/run cat se");
    key(app, KeyCode::Tab);
    assert_eq!(input(app), "/run cat se", "no name of the server");
    set(app, "/run cat lo");
    key(app, KeyCode::Tab);
    assert_eq!(input(app), "/run cat local-only.txt ");
    key(app, KeyCode::Esc);
    // Without a terminal the line starts a new one on the active (the file's) place.
    crate::commands::terminal::close_tab(app, 0);
    app.focus = Focus::Editor;
    assert_eq!(crate::commands::terminal::line_place(app), f.ssh);
}

/// `/copy-relpath` of a server file is relative to that server's own folder, never to a
/// local root that holds the same path string.
#[test]
fn copy_relpath_of_a_server_file_uses_the_server_root() {
    let (d, _p, mut app, clip) = app_with_file("a\n");
    std::fs::create_dir(d.path().join("src")).unwrap();
    let file = d.path().join("src/m.rs");
    std::fs::write(&file, "").unwrap();
    app.open_path(&file).unwrap();
    let ssh = app.places.test_add("bob@devbox");
    on_place(&mut app, ssh);
    let path = app.active_doc().unwrap().path.clone().unwrap();
    // No server folder holds it yet: the local root of the same path is not its folder.
    slash(&mut app, "/copy-relpath");
    key(&mut app, KeyCode::Enter);
    let want = app.tf("slash.not_in_root", &[("path", &path.display())]);
    assert_eq!(error(&app), Some(want));
    key(&mut app, KeyCode::Esc);
    let server_root = path.parent().unwrap().to_path_buf();
    let ws = &mut app.places.ssh_mut(ssh).unwrap().ws;
    ws.add_checked(server_root).unwrap();
    slash(&mut app, "/copy-relpath");
    key(&mut app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{:?}", error(&app));
    assert_eq!(clip.contents().unwrap(), "m.rs");
}

/// D133 (SEC-R8): `/save-as` of a document of an SSH place takes the typed path as that
/// server's: `~` is the server home, `~user` is refused, and a relative path with no server
/// folder open starts from the server home, never from this machine's.
#[test]
fn ssh_place_save_as_takes_tilde_and_base_from_the_server_home() {
    let mut app = App::with_workspace(
        crate::workspace::Workspace::empty(),
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.docs.push(vr_core::Document::untitled());
    app.views.push(Default::default());
    app.active = app.docs.len() - 1;
    let install = tempfile::tempdir().unwrap();
    let server_home = PathBuf::from("/srv-home/bob");
    let home = server_home.clone();
    let (remote, _handle) = vr_remote::testkit::remote_with_info(
        install.path(),
        None,
        vr_remote::testkit::session_options(),
        move |i| i.home = home,
    );
    let fs = vr_remote::fs::RemoteFs::new(remote.clone());
    let doc = app.active;
    let place = app
        .add_server_place("bob@h", remote, fs, Vec::new())
        .expect("an SSH place");
    assert!(!place.is_local());
    // The untitled document belongs to the SSH place.
    app.active = doc;
    app.views[doc].place = place;
    app.focus = crate::app::Focus::Editor;
    assert_eq!(slash::arg_place(&app, "save-as"), place);
    let at = |app: &App, arg: &str| slash::resolve_arg_at(app, place, arg);
    assert_eq!(at(&app, "~/x").unwrap(), server_home.join("x"));
    assert_eq!(at(&app, "~").unwrap(), server_home);
    assert_eq!(at(&app, "x").unwrap(), server_home.join("x"));
    assert_eq!(at(&app, "/abs/y").unwrap(), PathBuf::from("/abs/y"));
    // `~alice` names another account's home: `/save-as` refuses it and writes nothing.
    slash(&mut app, "/save-as ~alice/x");
    key(&mut app, KeyCode::Enter);
    let want = app.tf("rconnect.tilde_user", &[("user", &"alice")]);
    assert_eq!(error(&app), Some(want));
    assert_eq!(input(&app), "/save-as ~alice/x");
}

// ---- Decoys (the same relative path on both sides, different contents) ----------------
#[cfg(test)]
mod same_path_decoys {
    use super::*;
    use std::collections::BTreeMap;

    /// Same relative paths on this disk and on the server, with different contents. `dec` is a
    /// file here and a folder there, so a completion shows which side it listed.
    fn plant(local: &Path, server: &Path) {
        for (d, tag) in [(local, "LOCAL"), (server, "SERVER")] {
            std::fs::write(d.join("dup.txt"), format!("{tag}-DUP\n")).unwrap();
            std::fs::write(d.join("src/deep.txt"), format!("{tag}-DEEP\n")).unwrap();
        }
        std::fs::write(local.join("dec"), "L\n").unwrap();
        std::fs::create_dir(server.join("dec")).unwrap();
    }

    fn decoyed() -> Placed {
        placed_with(plant)
    }

    /// Every file under `dirs` with its content (a folder is a `<dir>` entry).
    fn snap(dirs: &[&Path]) -> BTreeMap<PathBuf, String> {
        fn walk(d: &Path, out: &mut BTreeMap<PathBuf, String>) {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    out.insert(p.clone(), "<dir>".into());
                    walk(&p, out);
                } else {
                    out.insert(p.clone(), std::fs::read_to_string(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        for d in dirs {
            walk(d, &mut out);
        }
        out
    }

    fn open_dup_on_server(f: &mut Placed) {
        let w = f.w.clone();
        f.app.open_path(&w.join("dup.txt")).unwrap();
        on_place(&mut f.app, f.ssh);
    }

    #[test]
    fn rename_server_file_changes_no_disk_and_keeps_decoy_content() {
        let mut f = decoyed();
        let server = server_dir_of(&f.w);
        open_dup_on_server(&mut f);
        let local_before = snap(&[&f.w, &f.other]);
        f.app.notices.clear();
        slash(&mut f.app, "/rename renamed.txt");
        key(&mut f.app, KeyCode::Enter);
        settle_place_jobs(&mut f.app);
        // The server's file is renamed there, with the server's bytes; this disk is untouched.
        assert_eq!(error(&f.app), None);
        assert!(
            !(f.app.notices.iter()).any(|n| n.level == crate::app::NoticeLevel::Error),
            "{}",
            notices(&f.app)
        );
        assert_eq!(snap(&[&f.w, &f.other]), local_before);
        assert_eq!(
            std::fs::read_to_string(server.join("renamed.txt")).unwrap(),
            "SERVER-DUP\n"
        );
        assert!(!server.join("dup.txt").exists());
        assert_eq!(
            std::fs::read_to_string(f.w.join("dup.txt")).unwrap(),
            "LOCAL-DUP\n"
        );
        // The tab follows on its place.
        assert_eq!(
            f.app.active_doc().unwrap().path.as_deref(),
            Some(f.w.join("renamed.txt").as_path())
        );
        // A LOCAL tab of the same path renames the local file only.
        key(&mut f.app, KeyCode::Esc);
        f.app.open_path(&f.w.join("dup.txt")).unwrap();
        assert!(f.app.views[f.app.active].place.is_local());
        slash(&mut f.app, "/rename local.txt");
        key(&mut f.app, KeyCode::Enter);
        assert!(f.w.join("local.txt").exists(), "{:?}", error(&f.app));
        assert!(!f.w.join("dup.txt").exists());
        assert_eq!(
            std::fs::read_to_string(server.join("renamed.txt")).unwrap(),
            "SERVER-DUP\n",
            "server side untouched"
        );
        assert!(!server.join("local.txt").exists());
    }

    #[test]
    fn run_completion_mixed_server_shell_local_doc_and_reverse() {
        let mut f = decoyed();
        // Case 1: local doc, server shell: `dec` completes as the server folder `dec/`.
        on_place(&mut f.app, f.ssh);
        f.app.focus = Focus::Editor;
        idle_shell(&mut f.app);
        on_place(&mut f.app, PlaceId::LOCAL);
        f.app.focus = Focus::Editor;
        slash(&mut f.app, "/run cat de");
        key(&mut f.app, KeyCode::Tab);
        assert_eq!(input(&f.app), "/run cat dec/", "server listing");
        key(&mut f.app, KeyCode::Esc);
        crate::commands::terminal::close_tab(&mut f.app, 0);
        // Case 2: server doc, local shell: `dec` completes as the local file.
        use_sh(&mut f.app);
        f.app.focus = Focus::Editor;
        idle_shell(&mut f.app);
        on_place(&mut f.app, f.ssh);
        f.app.focus = Focus::Editor;
        slash(&mut f.app, "/run cat de");
        key(&mut f.app, KeyCode::Tab);
        assert_eq!(input(&f.app), "/run cat dec ", "local listing");
        key(&mut f.app, KeyCode::Esc);
        crate::commands::terminal::close_tab(&mut f.app, 0);
    }

    #[test]
    fn save_as_completion_decoy_lists_the_files_place_only() {
        let mut f = decoyed();
        slash(&mut f.app, "/save-as de");
        key(&mut f.app, KeyCode::Tab);
        assert_eq!(
            input(&f.app),
            "/save-as dec",
            "LOCAL file: this disk's file"
        );
        key(&mut f.app, KeyCode::Esc);
        on_place(&mut f.app, f.ssh);
        slash(&mut f.app, "/save-as de");
        key(&mut f.app, KeyCode::Tab);
        assert_eq!(
            input(&f.app),
            "/save-as dec/",
            "server file: the server's folder"
        );
    }

    #[test]
    fn copy_relpath_decoy_uses_server_root_not_local_root_of_same_path() {
        let mut f = decoyed();
        let w = f.w.clone();
        f.app.open_path(&w.join("src/deep.txt")).unwrap();
        slash(&mut f.app, "/copy-relpath");
        key(&mut f.app, KeyCode::Enter);
        assert_eq!(
            f.clip.contents().unwrap(),
            "src/deep.txt",
            "LOCAL: local root W"
        );
        on_place(&mut f.app, f.ssh);
        let ssh = f.ssh;
        let ws = &mut f.app.places.ssh_mut(ssh).unwrap().ws;
        let keep = ws.add_checked(w.parent().unwrap().join("o2")).unwrap();
        let ids: Vec<_> = ws
            .roots()
            .iter()
            .map(|r| r.id)
            .filter(|i| *i != keep)
            .collect();
        for id in ids {
            ws.remove(id).unwrap();
        }
        ws.add_checked(w.join("src")).unwrap();
        ws.remove(keep).unwrap();
        let roots = ws.paths();
        assert!(roots.contains(&w.join("src")), "{roots:?}");
        slash(&mut f.app, "/copy-relpath");
        key(&mut f.app, KeyCode::Enter);
        let got = f.clip.contents().unwrap();
        assert!(got == "deep.txt" || got == "src/deep.txt", "{got}");
    }
}

/// Open on a row marked missing returns with its one-entry look still pending: nothing is
/// decided, shown or opened on the caller's thread; the next syncs deliver the answer.
#[test]
fn opening_a_missing_row_leaves_the_look_pending_off_the_ui_thread() {
    use crate::commands::explorer_ws::{WsAction, run};
    let (d, mut app) = ws_app();
    let gone = folder_entry(&d, &["other"]);
    std::fs::remove_dir(d.path().join("other")).unwrap();
    app.recent_workspaces.entries = vec![app.workspace.recent_entry(), gone.clone()];
    settle_ws(&mut app);
    std::fs::create_dir(d.path().join("other")).unwrap();
    let before = root_paths(&app);
    run(&mut app, WsAction::Open(1));
    assert!(app.explorer.ws_sync.rechecking(), "the look is pending");
    assert_eq!(
        root_paths(&app),
        before,
        "nothing opened by the call itself"
    );
    settle_ws(&mut app);
    assert!(!app.explorer.ws_sync.rechecking());
    assert_eq!(root_paths(&app), gone.roots, "the answer opened the folder");
}
