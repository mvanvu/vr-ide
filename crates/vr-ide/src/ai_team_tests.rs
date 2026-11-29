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
        os(&["--plugin-dir", DIR, "--base", "--", spawn::TEAM_PROMPT])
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
    while !app.ai.team_start.is_empty() {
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
        !app.ai.team_start.is_empty(),
        "the check runs off the UI thread"
    );
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let argv = argv_of(&app, 0);
    let dir = copy_dir(&state);
    let pair = format!("--plugin-dir|{}|--base|", dir.display());
    assert!(argv.contains(&pair), "{argv}");
    assert!(
        argv.ends_with(&format!("|--|{}|", spawn::TEAM_PROMPT)),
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
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_empty());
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
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_empty());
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
            "AI: Start Team: checking the team copy…",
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
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_empty());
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

// ---- T4b: the team kind across restart, restore and the pickers (AC-T3, SEC-T8, SEC-T9, SEC-T11)

const ID: &str = "0b0c3a52-6f0e-4a8e-9f61-2d7e2f6c1a11";

/// Rider of the T4a review: an option of the user's `args` that takes several values
/// (claude's `--add-dir <directories...>`) must not take the first prompt as one more value:
/// `--` ends the options right before it.
#[test]
fn team_argv_puts_the_prompt_after_a_double_dash_so_a_variadic_option_cannot_take_it() {
    let mut args = os(&["--add-dir", "/data", "--allowedTools", "Bash"]);
    spawn::kind_args(
        "claude",
        team_kind(Path::new(DIR)),
        Start::Mode(StartMode::New),
        &mut args,
    );
    assert_eq!(
        args,
        os(&[
            "--plugin-dir",
            DIR,
            "--add-dir",
            "/data",
            "--allowedTools",
            "Bash",
            "--",
            spawn::TEAM_PROMPT
        ])
    );
    // A start by id has no prompt, so no `--` either.
    let mut args = os(&["--add-dir", "/data", "--resume", ID]);
    spawn::kind_args(
        "claude",
        team_kind(Path::new(DIR)),
        Start::Id(ID),
        &mut args,
    );
    assert!(!args.contains(&OsString::from("--")), "{args:?}");
}

/// A claude that prints its arguments (`RAN:a|b|`) and exits at once; with a statusLine helper
/// so that a run by id that ends without a report counts as refused (the fresh restart).
fn quick_team_app() -> (tempfile::TempDir, App, PathBuf) {
    let (d, mut app, state) = team_app();
    let quick = crate::ai_tests::script(
        d.path(),
        "quick",
        "#!/bin/sh\nprintf RAN:; printf '%s|' \"$@\"; echo\n",
    );
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    app.ai.usage_exe = Some(crate::ai_tests::script(
        d.path(),
        "helper",
        "#!/bin/sh\nexit 0\n",
    ));
    (d, app, state)
}

/// The `RAN:` line of session `i` once its run has exited, joined across the wrapping.
fn ran(app: &App, i: usize) -> String {
    crate::ai_tests::wait_exit(app, i);
    let text = wait_for(app, i, |s| s.contains("RAN:")).replace('\n', "");
    let at = text.find("RAN:").unwrap();
    text[at..].trim_end().to_string()
}

/// AC-T3, SEC-T8, SEC-T11: Enter on an exited team tab checks the copy off the UI thread and
/// starts again with `--plugin-dir`: on the known conversation by id without the prompt; after
/// that resume was refused (fresh restart) on a new conversation with the prompt again.
#[test]
fn enter_restart_of_a_team_tab_keeps_the_plugin_dir_and_sends_the_prompt_only_when_fresh() {
    let (_d, mut app, state) = quick_team_app();
    let dir = copy_dir(&state);
    let pair = format!("--plugin-dir|{}|", dir.display());
    let prompt = format!("|--|{}|", spawn::TEAM_PROMPT);
    typed(&mut app, "/team");
    settle(&mut app);
    let first = ran(&app, 0);
    assert!(first.contains(&pair) && first.ends_with(&prompt), "{first}");
    assert!(app.ai.sessions[0].team);

    // Its conversation id is known: Enter resumes it by id, the prompt is not sent again.
    app.ai.sessions[0].usage = Some(crate::ai::usage::Usage {
        session_id: Some(ID.into()),
        ..Default::default()
    });
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.team_start.len(), 1, "checked off the UI thread");
    // A second Enter while the check waits starts nothing more.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.team_start.len(), 1);
    settle(&mut app);
    let resumed = ran(&app, 0);
    assert!(resumed.contains(&pair), "{resumed}");
    assert!(resumed.ends_with(&format!("|--resume|{ID}|")), "{resumed}");
    assert!(!resumed.contains(spawn::TEAM_PROMPT), "{resumed}");
    assert_eq!(resumed.matches("--plugin-dir").count(), 1, "{resumed}");
    assert!(lock_free(&state));

    // That run ended without a report: the resume was refused, the next start is fresh.
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    let fresh = ran(&app, 0);
    assert!(fresh.contains(&pair) && fresh.ends_with(&prompt), "{fresh}");
    assert!(!fresh.contains("--resume") && !fresh.contains("--continue"));
    let s = &app.ai.sessions[0];
    assert!(s.team && s.mode == StartMode::New);
    assert_eq!(app.ai.sessions.len(), 1, "the same tab");
    assert!(lock_free(&state));
}

/// AC-T7, SEC-T10: Enter on an ordinary tab with the same state folder gets neither, and no
/// copy check runs for it.
#[test]
fn enter_restart_of_an_ordinary_tab_gets_no_plugin_dir() {
    let (_d, mut app, _state) = quick_team_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    ran(&app, 0);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.team_start.is_empty());
    let again = ran(&app, 0);
    assert!(
        !again.contains("--plugin-dir") && !again.contains("vr-team"),
        "{again}"
    );
    assert!(!app.ai.sessions[0].team);
}

/// One copy check failing on Enter-restart gives its one notice; the tab stays exited.
#[test]
fn enter_restart_of_a_team_tab_with_an_unsafe_copy_gives_one_notice() {
    let (d, mut app, state) = quick_team_app();
    typed(&mut app, "/team");
    settle(&mut app);
    ran(&app, 0);
    // The team folder is now a symbolic link (SEC-T1): the check refuses it.
    let real = d.path().join("team-real");
    std::fs::rename(state.join("team"), &real).unwrap();
    std::os::unix::fs::symlink(&real, state.join("team")).unwrap();
    app.notices.clear();
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    let said = notices(&app);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("symbolic link"), "{said:?}");
    assert!(!app.ai.sessions[0].running());
}

/// A saved tab.
fn saved(
    root: &Path,
    kind: &str,
    id: &str,
    tool: &str,
    account: &str,
) -> crate::session::AiSession {
    crate::session::AiSession {
        tool: tool.into(),
        account: account.into(),
        folder: root.to_path_buf(),
        label: if kind == "team" {
            "team".into()
        } else {
            String::new()
        },
        session_id: id.into(),
        kind: kind.into(),
    }
}

/// AC-T3, SEC-T8, SEC-T9, SEC-T11: a saved team tab reopens as a team tab at its place, after
/// a copy check off the UI thread (meanwhile the session file still holds it): by id without
/// the prompt. Ordinary tabs and a tab whose kind is not "team" get no `--plugin-dir`.
#[test]
fn restore_reopens_a_team_tab_with_the_plugin_dir_and_by_id_without_the_prompt() {
    let (d, mut app, state) = team_app();
    let root = canonical(&d);
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![
            saved(&root, "", "", "claude", ""),
            saved(&root, "team", ID, "claude", ""),
            saved(&root, "x", "", "claude", ""),
            // Only claude runs as the team (SEC-T12).
            saved(&root, "team", "", "gemini", ""),
        ],
    };
    crate::ai::restore::restore(&mut app, &section);
    assert_eq!(app.ai.sessions.len(), 3, "{:?}", notices(&app));
    assert_eq!(app.ai.team_start.len(), 1, "checked off the UI thread");
    assert!(app.ai.visible);
    // While it waits, the session file keeps it at its place, as read.
    let now = crate::ai::restore::capture(&app);
    assert_eq!(now.sessions.len(), 4);
    assert_eq!(now.sessions[1], section.sessions[1]);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 4, "{:?}", notices(&app));
    let dir = copy_dir(&state);
    for i in [0, 2, 3] {
        let argv = argv_of(&app, i);
        assert!(
            !argv.contains("--plugin-dir") && !argv.contains("vr-team"),
            "{i}: {argv}"
        );
        assert!(!app.ai.sessions[i].team);
    }
    let argv = argv_of(&app, 1);
    assert!(app.ai.sessions[1].team);
    assert!(
        argv.contains(&format!(
            "--plugin-dir|{}|--base|--resume|{ID}|",
            dir.display()
        )),
        "{argv}"
    );
    assert!(!argv.contains(spawn::TEAM_PROMPT), "{argv}");
    assert_eq!(app.ai.label(1), "team");
    assert!(lock_free(&state));
    // Written back: the team tab as a team tab, the others ordinary.
    let kinds: Vec<String> = crate::ai::restore::capture(&app)
        .sessions
        .iter()
        .map(|s| s.kind.clone())
        .collect();
    assert_eq!(kinds, ["", "team", "", ""]);
}

/// SEC-T11: a saved team tab whose conversation cannot be resumed (no id, and claude has named
/// accounts, so `--continue` could open another account's) starts a new team conversation with
/// the first prompt again.
#[test]
fn restore_of_a_team_tab_without_an_id_falls_back_to_new_with_the_prompt() {
    let (d, mut app, state) = team_app();
    crate::ai::accounts::create(&state, "claude", "work").unwrap();
    let root = canonical(&d);
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![saved(&root, "team", "", "claude", "work")],
    };
    crate::ai::restore::restore(&mut app, &section);
    assert!(app.ai.sessions.is_empty() && app.ai.visible);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let argv = argv_of(&app, 0);
    assert!(
        argv.contains(&format!("--plugin-dir|{}|", copy_dir(&state).display())),
        "{argv}"
    );
    assert!(
        argv.ends_with(&format!("|--|{}|", spawn::TEAM_PROMPT)),
        "{argv}"
    );
    assert!(!argv.contains("--continue"), "{argv}");
    assert_eq!(app.ai.label(0), "team@work");
    assert!(
        notices(&app).contains(
            &"claude@work: conversation id not known; started a new conversation".to_string()
        ),
        "{:?}",
        notices(&app)
    );
}

/// A saved team tab whose copy check fails is not reopened (one notice) and not written back.
#[test]
fn restore_of_a_team_tab_with_an_unsafe_copy_gives_one_notice() {
    let (d, mut app, state) = team_app();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, state.join("team")).unwrap();
    let root = canonical(&d);
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![saved(&root, "team", ID, "claude", "")],
    };
    app.notices.clear();
    crate::ai::restore::restore(&mut app, &section);
    settle(&mut app);
    let said = notices(&app);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("Not reopened: claude (") && said[0].contains("symbolic link"),
        "{said:?}"
    );
    assert!(app.ai.sessions.is_empty());
    assert!(crate::ai::restore::capture(&app).sessions.is_empty());
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing written there"
    );
}

/// Rider of the T4a review: a workspace replace that removes the team picker's folder rebuilds
/// it as a team picker (Enter there still starts the team).
#[test]
fn a_rebuilt_team_picker_stays_a_team_picker() {
    let (d, mut app, state) = team_app();
    crate::ai::accounts::create(&state, "claude", "work").unwrap();
    let root = canonical(&d);
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    app.run_command("ai.start_team", CmdArgs::None);
    assert_eq!(
        app.ai.picker.as_ref().expect("the team picker").folder,
        root
    );
    // Its folder `sub` replaces the root (D31): the picker's folder leaves the workspace.
    app.answer_replace_nested(sub.clone());
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&sub));
    let p = app.ai.picker.as_ref().expect("rebuilt");
    assert_eq!(p.folder, sub, "rebuilt for the new roots");
    assert!(p.team, "still the team picker");
    assert!(p.rows.iter().all(|r| match r {
        crate::ai::picker::Row::Header { tool }
        | crate::ai::picker::Row::Add { tool }
        | crate::ai::picker::Row::Choice { tool, .. } => tool == "claude",
    }));
}

/// Rider of the T4a review: `+ Add account…` in the team picker makes the account and opens
/// its sign-in; the notice says to start the team on it by name.
#[test]
fn add_account_from_the_team_picker_says_how_to_start_the_team_on_it() {
    let (d, mut app, state) = team_app();
    crate::ai::accounts::create(&state, "claude", "work").unwrap();
    // The login runs claude's own sign-in: the quick agent stands in for it.
    let quick = crate::ai_tests::script(d.path(), "quick", "#!/bin/sh\nexit 0\n");
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    app.run_command("ai.start_team", CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the team picker");
    let add = p
        .rows
        .iter()
        .position(|r| matches!(r, crate::ai::picker::Row::Add { .. }))
        .expect("+ Add account…");
    while app.ai.picker.as_ref().unwrap().selected != add {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    for c in "home".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    app.notices.clear();
    press(&mut app, KeyCode::Enter);
    let said = notices(&app);
    assert!(
        said.iter()
            .any(|n| n.starts_with("Account home created: ")
                && n.ends_with(", then run /team @home")),
        "{said:?}"
    );
    assert!(app.ai.sessions.is_empty() && app.ai.team_start.is_empty());
}

// ---- T4b fix round 1: waiting checks, restore order, busy at restore -----------------------

/// Holds the team lock exclusive, as another vr-ide's cleanup does; a check then waits.
fn hold_lock(state: &Path) -> std::fs::File {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let _ = std::fs::DirBuilder::new()
        .mode(0o700)
        .create(state.join("team"));
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(state.join("team").join(".lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    lock
}

fn release(lock: &std::fs::File) {
    rustix::fs::flock(lock, rustix::fs::FlockOperation::Unlock).unwrap();
}

/// `quick_team_app` whose claude also logs each start's arguments in the returned file.
fn logged_team_app() -> (tempfile::TempDir, App, PathBuf, PathBuf) {
    let (d, mut app, state) = quick_team_app();
    let log = d.path().join("starts.log");
    let quick = crate::ai_tests::script(
        d.path(),
        "logged",
        &format!(
            "#!/bin/sh\necho \"$*\" >> {}\nprintf RAN:; printf '%s|' \"$@\"; echo\n",
            log.display()
        ),
    );
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    (d, app, state, log)
}

fn starts(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Review T4b (major): the team tab is closed while its Enter-restart check waits. The answer
/// finds no tab with that serial: nothing starts, in particular not the tab that now sits where
/// it was, and the team lock is free.
#[test]
fn closing_a_team_tab_while_its_restart_check_waits_starts_nothing() {
    let (_d, mut app, state, log) = logged_team_app();
    typed(&mut app, "/team");
    settle(&mut app);
    ran(&app, 0);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    ran(&app, 1);
    assert_eq!(starts(&log).len(), 2);
    app.ai.active = 0;
    app.focus = crate::app::Focus::Ai;
    let lock = hold_lock(&state);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.team_start.len(), 1, "the check waits");
    crate::ai::close(&mut app, 0);
    assert_eq!(
        app.ai.active, 0,
        "the ordinary tab now sits at the closed tab's place"
    );
    release(&lock);
    settle(&mut app);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(starts(&log).len(), 2, "{:?}", starts(&log));
    assert_eq!(app.ai.sessions.len(), 1);
    assert!(!app.ai.sessions[0].team && !app.ai.sessions[0].running());
    assert!(lock_free(&state));
}

/// Review T4b (major): a restart answer that comes after the tab got a run of its own starts
/// nothing over it.
#[test]
fn a_late_restart_answer_never_replaces_a_running_team_run() {
    let (_d, mut app, state) = team_app();
    typed(&mut app, "/team");
    settle(&mut app);
    argv_of(&app, 0);
    let (serial, pid) = (app.ai.sessions[0].serial, app.ai.sessions[0].tab.pid());
    let dir = copy_dir(&state);
    crate::ai::restart_team(&mut app, serial, Ok(&dir));
    let s = &app.ai.sessions[0];
    assert!(s.running());
    assert_eq!(s.tab.pid(), pid, "the same run");
}

/// Review T4b (major): the window stops waiting (quit drops the waiting checks): the worker's
/// answer goes nowhere and its lock is dropped with it; nothing starts.
#[test]
fn dropping_the_waiting_checks_frees_the_team_lock() {
    let (_d, mut app, state) = team_app();
    let lock = hold_lock(&state);
    typed(&mut app, "/team");
    assert_eq!(app.ai.team_start.len(), 1);
    app.ai.team_start.clear();
    release(&lock);
    drop(lock);
    let deadline = Instant::now() + WAIT;
    // The copy is written under the lock; once it is there and the lock is free, the worker
    // has let it go.
    while !(copy_dir(&state).join(".claude-plugin").is_dir() && lock_free(&state)) {
        assert!(Instant::now() < deadline, "the worker kept the team lock");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    pass(&mut app, Instant::now());
    assert!(app.ai.sessions.is_empty());
}

/// Review T4b (minor): two saved team tabs whose checks answer in reverse order come back in
/// their saved order, and a save while one still waits writes that order too.
#[test]
fn restored_team_tabs_keep_their_saved_order_whatever_order_their_checks_answer_in() {
    let (d, mut app, _state) = team_app();
    let root = canonical(&d);
    let tab = |kind: &str, label: &str| crate::session::AiSession {
        label: label.into(),
        ..saved(&root, kind, ID, "claude", "")
    };
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![tab("team", "a"), tab("team", "b"), tab("", "c")],
    };
    crate::ai::restore::restore(&mut app, &section);
    assert_eq!(app.ai.team_start.len(), 2);
    let labels = |app: &App| -> Vec<String> {
        (0..app.ai.sessions.len())
            .map(|i| app.ai.label(i))
            .collect()
    };
    let saved_labels = |app: &App| -> Vec<String> {
        crate::ai::restore::capture(app)
            .sessions
            .iter()
            .map(|s| s.label.clone())
            .collect()
    };
    assert_eq!(saved_labels(&app), ["a", "b", "c"]);
    // b answers first.
    app.ai.team_start.reverse();
    crate::ai::team_start::finish_first(&mut app);
    assert_eq!(labels(&app), ["b", "c"]);
    assert_eq!(
        saved_labels(&app),
        ["a", "b", "c"],
        "a still waits at its place"
    );
    crate::ai::team_start::finish_first(&mut app);
    assert_eq!(labels(&app), ["a", "b", "c"]);
    assert_eq!(saved_labels(&app), ["a", "b", "c"]);
    assert!(app.ai.sessions[0].team && app.ai.sessions[1].team && !app.ai.sessions[2].team);
}

/// Review T4b (minor): a check that stays busy at reopen (the cleanup holds the lock past both
/// waits) does not lose the saved team tab: one warning says it is kept, and the session file
/// still holds it for the next start.
#[test]
fn a_saved_team_tab_whose_check_stays_busy_is_kept_for_the_next_start() {
    let (d, mut app, state) = team_app();
    let root = canonical(&d);
    let entry = saved(&root, "team", ID, "claude", "");
    let lock = hold_lock(&state);
    app.notices.clear();
    crate::ai::restore::restore(
        &mut app,
        &crate::session::AiSection {
            shown: true,
            width: None,
            sessions: vec![entry.clone()],
        },
    );
    let deadline = Instant::now() + WAIT;
    while !app.ai.team_start.is_empty() {
        assert!(Instant::now() < deadline, "the checks never answered");
        pass(&mut app, Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    release(&lock);
    let said: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| !n.contains("checking the team copy"))
        .collect();
    assert_eq!(
        said,
        [
            "Not reopened: claude (old team copies are being removed); kept in the session for the next start"
        ]
    );
    assert!(app.ai.sessions.is_empty());
    assert_eq!(crate::ai::restore::capture(&app).sessions, [entry]);
}

/// Review T4b (minor): a busy answer at reopen is tried once more; when the lock is free by
/// then, the team tab reopens as usual.
#[test]
fn a_saved_team_tab_reopens_when_its_second_check_is_no_longer_busy() {
    let (d, mut app, state) = team_app();
    let root = canonical(&d);
    let lock = hold_lock(&state);
    app.notices.clear();
    crate::ai::restore::restore(
        &mut app,
        &crate::session::AiSection {
            shown: true,
            width: None,
            sessions: vec![saved(&root, "team", ID, "claude", "")],
        },
    );
    let retried = |app: &App| {
        app.ai
            .team_start
            .iter()
            .any(|p| matches!(&p.then, crate::ai::team_start::Then::Restore(j) if j.tries == 1))
    };
    let deadline = Instant::now() + WAIT;
    while !retried(&app) {
        assert!(Instant::now() < deadline, "no second check");
        pass(&mut app, Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    release(&lock);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert!(app.ai.sessions[0].team);
    let argv = argv_of(&app, 0);
    assert!(
        argv.contains(&format!("--plugin-dir|{}|", copy_dir(&state).display())),
        "{argv}"
    );
    assert!(
        notices(&app).iter().all(|n| !n.starts_with("Not reopened")),
        "{:?}",
        notices(&app)
    );
}
