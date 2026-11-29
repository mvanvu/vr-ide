//! "AI: Start Team" (T4a, AC-T1, AC-T2, AC-T7, SEC-T8, SEC-T10, SEC-T11, SEC-T12): the argv a
//! team session gets and an ordinary one does not, the notices when the team cannot start,
//! and the team picker. Agents are the echo scripts of `ai_tests`; the copy is the real
//! embedded one, written to a throwaway state folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crossterm::event::KeyCode;

use crate::ai::spawn::{self, Kind, Start, StartMode};
use crate::ai::team;
use crate::ai_tests::{WAIT, ai_app, canonical, pass, press, tool, wait_for};
use crate::app::App;
use crate::commands::CmdArgs;

fn os(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn team_kind(dir: &Path) -> Kind<'_> {
    Kind::Team { plugin_dir: dir }
}

const DIR: &str = "/state/team/0123456789abcdef/vr-team";

#[test]
fn team_argv_new_conversation_has_the_plugin_dir_pair_first_and_the_prompt_last() {
    let mut args = os(&["--base"]);
    spawn::kind_args(
        "claude",
        team_kind(Path::new(DIR)),
        Start::Mode(StartMode::New),
        &mut args,
    );
    assert_eq!(
        args,
        os(&["--plugin-dir", DIR, "--base", spawn::TEAM_PROMPT])
    );
    assert_eq!(spawn::TEAM_PROMPT, "/vr-team:dev-team");
}

/// SEC-T11: a start by id, continue or the tool's own resume list never carries the prompt.
#[test]
fn team_argv_resume_and_continue_keep_the_plugin_dir_but_not_the_prompt() {
    let id = "0b0c3a52-6f0e-4a8e-9f61-2d7e2f6c1a11";
    for (start, words) in [
        (Start::Id(id), vec!["--base", "--resume", id]),
        (
            Start::Mode(StartMode::Continue),
            vec!["--base", "--continue"],
        ),
        (Start::Mode(StartMode::Resume), vec!["--base", "--resume"]),
    ] {
        let mut args = os(&words);
        spawn::kind_args("claude", team_kind(Path::new(DIR)), start, &mut args);
        let mut want = os(&["--plugin-dir", DIR]);
        want.extend(os(&words));
        assert_eq!(args, want, "{start:?}");
    }
}

/// SEC-T10, AC-T7: an ordinary session gets neither, whatever its start.
#[test]
fn ordinary_argv_is_unchanged() {
    for start in [
        Start::Mode(StartMode::New),
        Start::Mode(StartMode::Continue),
        Start::Id("0b0c3a52-6f0e-4a8e-9f61-2d7e2f6c1a11"),
    ] {
        let mut args = os(&["--base"]);
        spawn::kind_args("claude", Kind::Ordinary, start, &mut args);
        assert_eq!(args, os(&["--base"]));
    }
}

/// SEC-T12: no tool other than claude gets the flag or the prompt, even as a team kind.
#[test]
fn team_argv_never_reaches_a_tool_not_named_claude() {
    for name in ["codex", "gemini", "claude-code", "Claude"] {
        let mut args = os(&["--base"]);
        spawn::kind_args(
            name,
            team_kind(Path::new(DIR)),
            Start::Mode(StartMode::New),
            &mut args,
        );
        assert_eq!(args, os(&["--base"]), "{name}");
    }
}

/// `ai_app` with a state folder; returns it.
fn team_app() -> (tempfile::TempDir, App, PathBuf) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    // vr-ide makes its state folder 0700; a group-writable one is refused (SEC-T2).
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&state)
        .unwrap();
    app.ai.state_dir = Some(state.clone());
    (d, app, state)
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// Loop passes until the copy check answered.
fn settle(app: &mut App) {
    let deadline = Instant::now() + WAIT;
    while app.ai.team_start.is_some() {
        assert!(Instant::now() < deadline, "the team start never answered");
        pass(app, Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn typed(app: &mut App, line: &str) {
    app.run_command("app.palette", CmdArgs::None);
    for c in line.chars() {
        press(app, KeyCode::Char(c));
    }
    press(app, KeyCode::Enter);
}

fn copy_dir(state: &Path) -> PathBuf {
    state.join("team").join(team::hash_name()).join("vr-team")
}

/// The argv line of session `i`, joined across the screen's wrapping.
fn argv_of(app: &App, i: usize) -> String {
    let text = wait_for(app, i, |s| s.contains("CWD:")).replace('\n', "");
    let at = text.find("ARGV:").expect("argv line");
    let end = text[at..].find("CWD:").map_or(text.len(), |e| at + e);
    text[at..end].to_string()
}

/// `true` when nobody holds the team lock (an exclusive try-lock succeeds).
fn lock_free(state: &Path) -> bool {
    let f = std::fs::File::open(state.join("team").join(".lock")).unwrap();
    let ok = rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok();
    let _ = rustix::fs::flock(&f, rustix::fs::FlockOperation::Unlock);
    ok
}

/// AC-T1, SEC-T8, SEC-T11: `/team` starts claude with one `--plugin-dir <state>/team/<hash>/vr-team`
/// pair before the tool's words and the prompt once, last; the lock is gone once it started.
#[test]
fn slash_team_starts_claude_with_the_plugin_dir_and_the_prompt_once() {
    let (_d, mut app, state) = team_app();
    typed(&mut app, "/team");
    assert!(
        app.ai.team_start.is_some(),
        "the check runs off the UI thread"
    );
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let argv = argv_of(&app, 0);
    let dir = copy_dir(&state);
    let pair = format!("--plugin-dir|{}|--base|", dir.display());
    assert!(argv.contains(&pair), "{argv}");
    assert!(
        argv.ends_with(&format!("|{}|", spawn::TEAM_PROMPT)),
        "{argv}"
    );
    assert_eq!(argv.matches("--plugin-dir").count(), 1, "{argv}");
    assert_eq!(argv.matches(spawn::TEAM_PROMPT).count(), 1, "{argv}");
    assert!(dir.join(".claude-plugin").is_dir(), "the verified copy");
    let s = &app.ai.sessions[0];
    assert_eq!((s.tool.as_str(), s.mode), ("claude", StartMode::New));
    assert_eq!(app.ai.label(0), "team");
    assert!(app.ai.visible && app.ai.picker.is_none());
    assert!(
        lock_free(&state),
        "the team lock is dropped after the spawn"
    );
}

/// AC-T7, SEC-T10: `/ai claude` with the same state folder gets neither.
#[test]
fn slash_ai_claude_gets_no_plugin_dir_and_no_prompt() {
    let (_d, mut app, _state) = team_app();
    typed(&mut app, "/ai claude");
    assert_eq!(app.ai.sessions.len(), 1);
    let argv = argv_of(&app, 0);
    assert!(!argv.contains("--plugin-dir"), "{argv}");
    assert!(!argv.contains("vr-team"), "{argv}");
    assert!(argv.ends_with("--base|"), "{argv}");
}

/// SEC-T12: no claude entry → one notice, nothing started, no check running.
#[test]
fn start_team_without_claude_gives_one_notice() {
    let (_d, mut app, state) = team_app();
    app.settings.ai_tools.retain(|t| t.name != "claude");
    app.notices.clear();
    app.run_command("ai.start_team", CmdArgs::None);
    assert_eq!(
        notices(&app),
        ["AI: Start Team needs a claude entry in ai_tools (settings.toml); nothing was started"]
    );
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_none());
    assert!(app.terminal.tabs.is_empty());
    assert!(!state.join("team").exists(), "no copy is written");
    assert!(crate::ai::team_start::start(&mut app, "").is_err());
}

/// SEC-T12: claude not on `PATH` → one notice naming it, nothing started.
#[test]
fn start_team_with_claude_not_on_path_gives_one_notice() {
    let (d, mut app, _state) = team_app();
    let missing = d.path().join(".bin").join("no-claude");
    app.settings.ai_tools[0] = tool("claude", &missing, true);
    app.notices.clear();
    app.run_command("ai.start_team", CmdArgs::None);
    assert_eq!(
        notices(&app),
        [format!(
            "AI: Start Team: {} is not on PATH (ai_tools in settings.toml); nothing was started",
            missing.display()
        )]
    );
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_none());
}

/// T3 contract: another vr-ide's cleanup holds the lock → after at most 2 s one Busy notice and
/// no session; once it is released the same command starts the team.
#[test]
fn start_team_while_cleanup_holds_the_lock_gives_one_busy_notice() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let (_d, mut app, state) = team_app();
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(state.join("team"))
        .unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(state.join("team").join(".lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    app.notices.clear();
    app.run_command("ai.start_team", CmdArgs::None);
    // A second request while the first one waits starts nothing more.
    app.run_command("ai.start_team", CmdArgs::None);
    settle(&mut app);
    let said = notices(&app);
    assert_eq!(
        said,
        [
            "AI: Start Team: the team is already starting",
            "AI: Start Team: another vr-ide is removing old team copies; try again in a moment",
        ]
    );
    assert!(app.ai.sessions.is_empty());

    rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock).unwrap();
    app.run_command("ai.start_team", CmdArgs::None);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
}

#[test]
fn slash_team_refuses_extra_words_and_unknown_accounts() {
    let (_d, mut app, state) = team_app();
    let start = crate::ai::team_start::start;
    assert_eq!(
        start(&mut app, "a b").unwrap_err(),
        "/team takes [@account]"
    );
    assert_eq!(
        start(&mut app, "@nobody").unwrap_err(),
        "/team: account nobody not found for claude"
    );
    assert!(
        start(&mut app, "@default")
            .unwrap_err()
            .starts_with("/team: account name: ")
    );
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_none());
    assert!(!state.join("team").exists());
}

/// AC-T2: with accounts, "AI: Start Team" opens the picker on claude's accounts only; Enter
/// starts the team on the chosen account. `/team @work` goes straight there.
#[test]
fn the_team_picker_lists_only_claude_and_starts_the_team_on_the_account() {
    let (_d, mut app, state) = team_app();
    crate::ai::accounts::create(&state, "claude", "work").unwrap();
    crate::ai::accounts::create(&state, "claude", "home").unwrap();
    app.run_command("ai.start_team", CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the team picker");
    assert!(p.team);
    assert!(
        p.rows.iter().all(|r| match r {
            crate::ai::picker::Row::Header { tool }
            | crate::ai::picker::Row::Add { tool }
            | crate::ai::picker::Row::Choice { tool, .. } => tool == "claude",
        }),
        "{:?}",
        p.rows
    );
    let (tool, account) = p.choice().expect("an account row");
    let account = account.map(str::to_string);
    assert_eq!(tool, "claude");
    press(&mut app, KeyCode::Enter);
    assert!(
        app.ai.picker.as_ref().is_none_or(|p| p.second.is_none()),
        "no second step for the team"
    );
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[0].account, account);
    let argv = argv_of(&app, 0);
    assert!(argv.contains(&format!("--plugin-dir|{}|", copy_dir(&state).display())));
    assert!(
        argv.ends_with(&format!("|{}|", spawn::TEAM_PROMPT)),
        "{argv}"
    );

    typed(&mut app, "/team @work");
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 2, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions[1].account.as_deref(), Some("work"));
    assert_eq!(app.ai.label(1), "team@work");
}

/// A workspace with two folders asks for the folder (the `/ai` folder step), then starts the
/// team there.
#[test]
fn two_folders_ask_the_folder_then_start_the_team_there() {
    let (d, mut app, state) = team_app();
    let other = tempfile::tempdir().unwrap();
    app.add_root(other.path()).unwrap();
    app.run_command("ai.start_team", CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the team picker");
    let step = p.folders.as_ref().expect("the folder step");
    assert!(p.team && step.new_only);
    let want = other.path().canonicalize().unwrap();
    let at = step
        .roots
        .iter()
        .position(|(_, r)| *r == want)
        .expect("the second folder");
    while app
        .ai
        .picker
        .as_ref()
        .unwrap()
        .folders
        .as_ref()
        .unwrap()
        .selected
        != at
    {
        let down = app
            .ai
            .picker
            .as_ref()
            .unwrap()
            .folders
            .as_ref()
            .unwrap()
            .selected
            < at;
        press(&mut app, if down { KeyCode::Down } else { KeyCode::Up });
    }
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let text = wait_for(&app, 0, |s| s.contains("CWD:"));
    assert!(text.contains(&format!("CWD:{}", want.display())), "{text}");
    assert_ne!(want, canonical(&d));
    assert!(argv_of(&app, 0).contains(&format!("--plugin-dir|{}|", copy_dir(&state).display())));
}
