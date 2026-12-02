//! "AI: Start Team" (T4a, AC-T1, AC-T2, AC-T7, SEC-T8, SEC-T10, SEC-T11, SEC-T12): the argv a
//! team session gets and an ordinary one does not, the notices when the team cannot start,
//! and the team picker. Agents are the echo scripts of `ai_tests`; the copy is the real
//! embedded one, written to a throwaway state folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crossterm::event::KeyCode;

use crate::ai::spawn::{self, Kind, Start, StartMode};
use crate::ai_tests::{CHECK_WAIT, WAIT, ai_app, canonical, pass, press, tool, wait_for};
use crate::app::App;
use crate::commands::CmdArgs;

fn os(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn team_kind(dir: &Path) -> Kind<'_> {
    Kind::Team { plugin_dir: dir }
}

const DIR: &str = "/state/team/snap/0123456789abcdef0123456789abcdef01234567";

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
    assert_eq!(spawn::TEAM_PROMPT, "/ai-dev-team:dev-team");
}

/// AC-T1 (P4-2a): an ordinary local claude session with a snapshot gets the `--plugin-dir`
/// pair in front and never the first prompt, whatever its start; no other tool gets it.
#[test]
fn plugin_argv_has_the_plugin_dir_pair_and_never_the_prompt() {
    let id = "0b0c3a52-6f0e-4a8e-9f61-2d7e2f6c1a11";
    let plugin = Kind::Plugin {
        plugin_dir: Path::new(DIR),
    };
    for start in [
        Start::Mode(StartMode::New),
        Start::Mode(StartMode::Continue),
        Start::Id(id),
    ] {
        let mut args = os(&["--base"]);
        spawn::kind_args("claude", plugin, start, &mut args);
        assert_eq!(args, os(&["--plugin-dir", DIR, "--base"]), "{start:?}");
        let mut args = os(&["--base"]);
        spawn::kind_args("codex", plugin, start, &mut args);
        assert_eq!(args, os(&["--base"]), "{start:?}");
    }
    // The native leader's config is never given to an ordinary session.
    let mut args = os(&["--base"]);
    spawn::native_args("claude", plugin, Path::new("/run/cfg.json"), &mut args);
    assert_eq!(args, os(&["--base"]));
    assert_eq!(Kind::of(false, Some(Path::new(DIR))), plugin);
    assert_eq!(Kind::of(false, None), Kind::Ordinary);
    assert_eq!(
        Kind::of(true, Some(Path::new(DIR))),
        team_kind(Path::new(DIR))
    );
}

/// AC-T11: the start of a session on a server drops the snapshot (a local path); a team kind
/// is never started there and is left alone.
#[test]
fn a_server_start_drops_the_plugin() {
    let plugin = Kind::Plugin {
        plugin_dir: Path::new(DIR),
    };
    assert_eq!(plugin.without_plugin(), Kind::Ordinary);
    assert_eq!(Kind::Ordinary.without_plugin(), Kind::Ordinary);
    assert_eq!(plugin.without_plugin().plugin_dir(), None);
}

/// The variadic `--mcp-config <configs...>` of a native leader is closed by `--plugin-dir`
/// (spawn.rs `native_args`): the config pair comes first, then the plugin pair.
#[test]
fn native_leader_argv_keeps_mcp_config_before_the_plugin_dir() {
    let mut args = os(&["--base"]);
    let kind = team_kind(Path::new(DIR));
    spawn::kind_args("claude", kind, Start::Mode(StartMode::New), &mut args);
    spawn::native_args("claude", kind, Path::new("/run/cfg.json"), &mut args);
    assert_eq!(
        args,
        os(&[
            "--mcp-config",
            "/run/cfg.json",
            "--plugin-dir",
            DIR,
            "--base",
            "--",
            spawn::TEAM_PROMPT
        ])
    );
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
    // P4-2a: the ai-dev-team source is a local origin next to the state folder.
    crate::ai::plugin_fixture::install(&mut app, &state);
    (d, app, state)
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// Loop passes until the copy check answered.
fn settle(app: &mut App) {
    let deadline = Instant::now() + CHECK_WAIT;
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

/// The snapshot of the fixture origin's head (`<state>/team/snap/<commit>`).
fn copy_dir(state: &Path) -> PathBuf {
    crate::ai::plugin_fixture::snap_dir(state)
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

/// AC-T1, SEC-T8, SEC-T11: `/team` starts claude with one `--plugin-dir <state>/team/snap/<commit>`
/// pair before the tool's words and the prompt once, last; the lock is gone once it started.
#[test]
fn slash_team_starts_claude_with_the_plugin_dir_and_the_prompt_once() {
    let (d, mut app, state) = team_app();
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
    assert!(dir.join(".claude-plugin").is_dir(), "the verified snapshot");
    let s = &app.ai.sessions[0];
    assert_eq!((s.tool.as_str(), s.mode), ("claude", StartMode::New));
    assert_eq!(app.ai.label(0), "team");
    assert!(app.ai.visible && app.ai.picker.is_none());
    assert!(
        lock_free(&state),
        "the team lock is dropped after the spawn"
    );
    // AC-T2 (pinning): the run record names the snapshot's commit; the tab keeps only its id.
    let run = s.run.clone().expect("a team run");
    assert_eq!(
        crate::ai::run_record::read(&state, &run).unwrap(),
        Some(crate::ai::plugin_fixture::head(&state))
    );
    let saved = crate::ai::restore::capture(&app);
    assert_eq!(saved.sessions[0].run, run.as_str());
    // R1, D154: the start is in vr-ide's run log under the folder's key, for the run report.
    let key = crate::orch::mon_store::repo_key(&canonical(&d)).unwrap();
    let log = crate::ai::run_log::read(&state).unwrap();
    assert!(
        matches!(&log.events[..], [crate::ai::run_log::Event::Run { repo, .. }] if *repo == key),
        "{:?}",
        log.events
    );
}

/// AC-T1, AC-T7, SEC-T10 (P4-2a): `/ai claude` with the same state folder gets the current
/// snapshot as `--plugin-dir`, obtained off the UI thread, and never the first prompt; it is
/// not a team run.
#[test]
fn slash_ai_claude_gets_the_plugin_dir_and_no_prompt() {
    let (_d, mut app, state) = team_app();
    typed(&mut app, "/ai claude");
    assert!(app.ai.sessions.is_empty(), "the snapshot is obtained first");
    assert_eq!(app.ai.team_start.len(), 1);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let argv = argv_of(&app, 0);
    let pair = format!("--plugin-dir|{}|--base|", copy_dir(&state).display());
    assert!(argv.contains(&pair), "{argv}");
    assert!(!argv.contains("dev-team"), "{argv}");
    assert!(argv.ends_with("--base|"), "{argv}");
    let s = &app.ai.sessions[0];
    assert!(!s.team && s.run.is_none());
    assert!(app.ai.picker.is_none() && app.ai.active == 0);
    assert!(lock_free(&state));
    assert!(crate::ai::run_record::pins(&state).is_empty(), "no run");
}

/// AC-T3: before the first download, an ordinary claude tab waits for it (here: no origin at
/// all, so the download fails at once) and then starts without the plugin, with one notice.
#[test]
fn slash_ai_claude_without_any_snapshot_starts_without_the_plugin_and_one_notice() {
    let (d, mut app, _state) = team_app();
    std::fs::remove_dir_all(d.path().join(crate::ai::plugin_fixture::ORIGIN)).unwrap();
    app.notices.clear();
    typed(&mut app, "/ai claude");
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    let argv = argv_of(&app, 0);
    assert!(!argv.contains("--plugin-dir"), "{argv}");
    let said = notices(&app);
    let without: Vec<&String> = said
        .iter()
        .filter(|n| n.contains("starts without the plugin"))
        .collect();
    assert_eq!(without.len(), 1, "{said:?}");
}

/// CWE-150 (review_P4-2a #3): the reason a team start fails with (here git's own error naming
/// a source path with a BIDI override) reaches the notice row only through the display filter.
#[test]
fn a_start_team_refusal_reason_is_shown_sanitized() {
    let (d, mut app, state) = team_app();
    let bad = d.path().join("gone\u{202e}exe.txt");
    let mut cfg = crate::ai::plugin_src::SourceConfig::new(
        &state,
        &vr_config::TeamSettings {
            plugin_repo: bad.to_str().unwrap().to_string(),
            plugin_branch: "main".into(),
            ..Default::default()
        },
    );
    cfg.git_env = Some(vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), d.path().into()),
    ]);
    app.ai.plugin.source = Some(crate::ai::plugin_src::PluginSource::new(cfg).unwrap());
    app.notices.clear();
    app.run_command("ai.start_team", CmdArgs::None);
    settle(&mut app);
    assert!(app.ai.sessions.is_empty());
    let said = notices(&app);
    let failed: Vec<&String> = said.iter().filter(|n| n.contains("not started")).collect();
    assert_eq!(failed.len(), 1, "{said:?}");
    assert!(
        failed[0].contains("gone"),
        "the reason names the source: {said:?}"
    );
    assert!(
        said.iter().all(|n| !n.contains('\u{202e}')),
        "no raw BIDI override: {said:?}"
    );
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
    prime(&mut app);
    // The primed clone already made the team folder.
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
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
            "AI: Start Team: getting the ai-dev-team plugin…",
            "AI: Start Team: another vr-ide is removing old plugin snapshots; try again in a moment",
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

/// AC-T2, AC-T7, SEC-T10 (P4-2a): Enter on an ordinary claude tab obtains the current snapshot
/// off the UI thread and starts again with it, never with the first prompt. After a new commit
/// reached the clone, the restart takes the new one: an ordinary tab is pinned to nothing.
#[test]
fn enter_restart_of_an_ordinary_tab_gets_the_current_snapshot_and_no_prompt() {
    let (_d, mut app, state) = quick_team_app();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app);
    let first = ran(&app, 0);
    let c1 = crate::ai::plugin_fixture::head(&state);
    let pair1 = format!(
        "--plugin-dir|{}|",
        crate::ai::plugin_fixture::snap_of(&state, &c1).display()
    );
    assert!(first.contains(&pair1), "{first}");
    let c2 = crate::ai::plugin_fixture::commit(&state, "skills/dev-team/SKILL.md", "two\n");
    // The next fetch is due only after FETCH_EVERY: a fresh source (as after its timer) takes it.
    let src = crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(src.prefetch());
    src.wait_idle();
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.team_start.len(), 1, "checked off the UI thread");
    settle(&mut app);
    let again = ran(&app, 0);
    let pair2 = format!(
        "--plugin-dir|{}|",
        crate::ai::plugin_fixture::snap_of(&state, &c2).display()
    );
    assert!(again.contains(&pair2), "{again}");
    assert!(
        !again.contains("dev-team|") && !again.contains("|--|"),
        "{again}"
    );
    assert!(!app.ai.sessions[0].team && app.ai.sessions[0].run.is_none());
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
        run: String::new(),
    }
}

/// AC-T3, SEC-T8, SEC-T9, SEC-T11: a saved team tab reopens as a team tab at its place, after
/// a snapshot check off the UI thread (meanwhile the session file still holds it): by id
/// without the prompt. Ordinary claude tabs (and a claude tab whose kind is not "team") reopen
/// with the current snapshot and no prompt; a tool other than claude gets no `--plugin-dir`.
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
    assert_eq!(app.ai.sessions.len(), 1, "{:?}", notices(&app));
    assert_eq!(
        app.ai.team_start.len(),
        3,
        "claude tabs: checked off the UI thread"
    );
    assert!(app.ai.visible);
    // While they wait, the session file keeps them at their place, as read.
    let now = crate::ai::restore::capture(&app);
    assert_eq!(now.sessions.len(), 4);
    assert_eq!(now.sessions[1], section.sessions[1]);
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 4, "{:?}", notices(&app));
    let dir = copy_dir(&state);
    for i in [0, 2] {
        let argv = argv_of(&app, i);
        assert!(
            argv.contains(&format!("--plugin-dir|{}|", dir.display())),
            "{i}: {argv}"
        );
        assert!(!argv.contains("dev-team"), "{i}: {argv}");
        assert!(!app.ai.sessions[i].team);
    }
    let argv = argv_of(&app, 3);
    assert!(!argv.contains("--plugin-dir"), "gemini: {argv}");
    assert!(!app.ai.sessions[3].team);
    let argv = argv_of(&app, 1);
    assert!(app.ai.sessions[1].team);
    // A saved team tab without a run (from before run records) is pinned on reopen.
    assert!(app.ai.sessions[1].run.is_some());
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

/// AC-T2, AC-T3 (P4-2a): a team run keeps its pinned commit. After a newer commit reached the
/// clone, the team tab's Enter-restart and its reopening from the session file still pass the
/// pinned snapshot (re-exported when it was removed), while a new ordinary tab gets the new
/// one; a new "AI: Start Team" pins the new one.
#[test]
fn a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull() {
    let (d, mut app, state) = quick_team_app();
    let c1 = crate::ai::plugin_fixture::head(&state);
    let snap1 = crate::ai::plugin_fixture::snap_of(&state, &c1);
    typed(&mut app, "/team");
    settle(&mut app);
    assert!(ran(&app, 0).contains(&format!("--plugin-dir|{}|", snap1.display())));
    let saved_tab = crate::ai::restore::capture(&app).sessions[0].clone();
    let run = crate::ai::run_record::RunId::new(&saved_tab.run).expect("a run id");

    let c2 = crate::ai::plugin_fixture::commit(&state, "skills/dev-team/SKILL.md", "two\n");
    let src = crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(src.prefetch());
    src.wait_idle();
    let snap2 = crate::ai::plugin_fixture::snap_of(&state, &c2);

    // Enter-restart of the team tab: still c1.
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    let again = ran(&app, 0);
    assert!(
        again.contains(&format!("--plugin-dir|{}|", snap1.display())),
        "{again}"
    );

    // A new ordinary tab: c2.
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app);
    let plain = ran(&app, 1);
    assert!(
        plain.contains(&format!("--plugin-dir|{}|", snap2.display())),
        "{plain}"
    );

    // Reopened from the session file, with its snapshot removed meanwhile: c1, written again.
    let mut perms = std::fs::metadata(&snap1).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o700);
    std::fs::set_permissions(&snap1, perms).unwrap();
    let chmod = std::process::Command::new("chmod")
        .args(["-R", "u+w"])
        .arg(&snap1)
        .status()
        .unwrap();
    assert!(chmod.success());
    std::fs::remove_dir_all(&snap1).unwrap();
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![saved_tab],
    };
    crate::ai::restore::restore(&mut app, &section);
    settle(&mut app);
    // The reopened tab goes back to its saved place (before the unsaved tabs).
    let last = app
        .ai
        .sessions
        .iter()
        .position(|s| s.restore_pos.is_some())
        .expect("the reopened tab");
    let reopened = ran(&app, last);
    assert!(app.ai.sessions[last].team);
    assert_eq!(app.ai.sessions[last].run.as_ref(), Some(&run));
    assert!(
        reopened.contains(&format!("--plugin-dir|{}|", snap1.display())),
        "{reopened}"
    );
    assert!(snap1.join(".claude-plugin").is_dir(), "re-exported");

    // A new team run pins c2.
    typed(&mut app, "/team");
    settle(&mut app);
    let newest = app.ai.sessions.len() - 1;
    let team2 = ran(&app, newest);
    assert!(
        team2.contains(&format!("--plugin-dir|{}|", snap2.display())),
        "{team2}"
    );
    let run2 = app.ai.sessions[newest].run.clone().unwrap();
    assert_ne!(run2, run);
    assert_eq!(
        crate::ai::run_record::read(&state, &run2).unwrap(),
        Some(c2.clone())
    );
    // Every record's commit is kept at the next start.
    let mut pins: Vec<String> = crate::ai::run_record::pins(&state)
        .iter()
        .map(|c| c.as_str().to_string())
        .collect();
    pins.sort();
    let mut want = vec![c1.as_str().to_string(), c2.as_str().to_string()];
    want.sort();
    assert_eq!(pins, want);
    // Closing one of the two tabs of the first run keeps its record; closing the other ends it.
    crate::ai::close(&mut app, last);
    assert_eq!(
        crate::ai::run_record::read(&state, &run).unwrap(),
        Some(c1.clone()),
        "the other tab of the run still holds the pin"
    );
    let other = app
        .ai
        .sessions
        .iter()
        .position(|s| s.run.as_ref() == Some(&run))
        .expect("the first team tab");
    crate::ai::close(&mut app, other);
    let deadline = Instant::now() + WAIT;
    while crate::ai::run_record::read(&state, &run).unwrap().is_some() {
        assert!(Instant::now() < deadline, "the run record stayed");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(d);
}

/// AC-T2, SEC-T7: a pinned commit whose snapshot cannot be given gives one notice and the team
/// tab does not start on another commit.
#[test]
fn a_team_tab_whose_pinned_commit_is_gone_does_not_start_on_another() {
    let (_d, mut app, state) = quick_team_app();
    typed(&mut app, "/team");
    settle(&mut app);
    ran(&app, 0);
    let run = app.ai.sessions[0].run.clone().unwrap();
    // The record now names a commit the clone does not have.
    crate::ai::run_record::remove(&state, &run);
    let gone = vr_git_write::Oid::new("3333333333333333333333333333333333333333").unwrap();
    crate::ai::run_record::write(&state, &run, &gone).unwrap();
    let before = app.ai.sessions[0].tab.pid();
    app.notices.clear();
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    let said: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| !n.contains("getting the ai-dev-team plugin"))
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("333333333333") && said[0].contains("never starts on another commit"),
        "{said:?}"
    );
    assert!(!app.ai.sessions[0].running());
    assert_eq!(app.ai.sessions[0].tab.pid(), before);
}

/// SEC-T7: the first pass of the loop runs the start-time cleanup once, keeping every run
/// record's snapshot, the branch's current one and the ones running processes name; others go.
#[test]
fn the_start_cleanup_keeps_pinned_snapshots_only() {
    let (_d, mut app, state) = quick_team_app();
    typed(&mut app, "/team");
    settle(&mut app);
    ran(&app, 0);
    let c1 = crate::ai::plugin_fixture::head(&state);
    // An unpinned snapshot of a newer commit, exported by an ordinary tab that has exited.
    let c2 = crate::ai::plugin_fixture::commit(&state, "skills/dev-team/SKILL.md", "two\n");
    let src = crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(src.prefetch());
    src.wait_idle();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app);
    ran(&app, 1);
    let snap2 = crate::ai::plugin_fixture::snap_of(&state, &c2);
    assert!(snap2.is_dir());
    // The branch moves on to c3, exported by another ordinary tab: the current snapshot.
    let c3 = crate::ai::plugin_fixture::commit(&state, "skills/dev-team/SKILL.md", "three\n");
    let src = crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(src.prefetch());
    src.wait_idle();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app);
    ran(&app, 2);
    let snap3 = crate::ai::plugin_fixture::snap_of(&state, &c3);
    assert!(snap3.is_dir());
    // The next start of this window.
    app.ai.plugin.started = false;
    pass(&mut app, Instant::now());
    assert!(app.ai.plugin.started);
    let deadline = Instant::now() + WAIT;
    while snap2.exists() {
        assert!(Instant::now() < deadline, "the unpinned snapshot stayed");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        crate::ai::plugin_fixture::snap_of(&state, &c1).is_dir(),
        "pinned: kept"
    );
    // review_P4-2a #7: the branch's current snapshot is kept too.
    assert!(snap3.is_dir(), "current: kept");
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

/// The first download done (and its notice taken), so a test holding the lock sees only the
/// launch's own answer.
fn prime(app: &mut App) {
    let src = app.ai.plugin.source.clone().expect("the fixture source");
    let got = src.wait_first(std::time::Duration::from_secs(20));
    assert!(got.snapshot.is_some(), "{:?}", got.notices);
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
    settle(&mut app);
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

/// review_P4-2a #6: a second claude tab opened while the first one's check waits is not
/// dropped (both open), and Start Team is not told the team is already starting by an
/// ordinary tab's check.
#[test]
fn ordinary_tab_checks_wait_side_by_side_and_never_block_start_team() {
    let (_d, mut app, _state) = quick_team_app();
    app.notices.clear();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    crate::ai::open_tool(&mut app, "claude").unwrap();
    assert_eq!(app.ai.team_start.len(), 2, "both checks wait");
    typed(&mut app, "/team");
    assert_eq!(app.ai.team_start.len(), 3, "the team check waits too");
    settle(&mut app);
    assert_eq!(app.ai.sessions.len(), 3, "{:?}", notices(&app));
    assert_eq!(app.ai.sessions.iter().filter(|s| s.team).count(), 1);
    let said = notices(&app);
    assert!(
        said.iter().all(|n| !n.contains("already starting")),
        "{said:?}"
    );
}

/// review_P4-2a #4: a run made for a start that never happens leaves no record: a team tab
/// without a run id closed while its new-run check waits, and a reopen that fails after its
/// check made a new run.
#[test]
fn a_new_run_whose_tab_never_starts_leaves_no_record() {
    let (_d, mut app, state) = quick_team_app();
    let records = || {
        std::fs::read_dir(state.join("team").join("runs"))
            .map(|d| d.count())
            .unwrap_or(0)
    };
    let until = |want: usize, what: &str| {
        let deadline = Instant::now() + CHECK_WAIT;
        while records() != want {
            assert!(Instant::now() < deadline, "{what}: {} records", records());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    typed(&mut app, "/team");
    settle(&mut app);
    ran(&app, 0);
    let first = app.ai.sessions[0].run.clone().unwrap();
    let saved = crate::ai::restore::capture(&app).sessions[0].clone();
    assert_eq!(records(), 1);

    // The tab lost its run id (an older session file): its Enter-restart makes a new run, and
    // the tab is closed before the answer is taken.
    app.ai.sessions[0].run = None;
    app.ai.active = 0;
    app.focus = crate::app::Focus::Ai;
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.team_start.len(), 1, "the check waits");
    crate::ai::close(&mut app, 0);
    settle(&mut app);
    until(1, "the closed tab's new run stayed");

    // The saved tab's record is gone: its reopen makes a new run, then fails (claude left
    // the settings meanwhile).
    crate::ai::run_record::remove(&state, &first);
    assert_eq!(records(), 0);
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![saved],
    };
    crate::ai::restore::restore(&mut app, &section);
    app.settings.ai_tools.clear();
    settle(&mut app);
    assert!(app.ai.sessions.is_empty(), "{:?}", notices(&app));
    std::thread::sleep(std::time::Duration::from_millis(200));
    until(0, "the failed reopen's new run stayed");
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
    let ready = crate::ai::team_start::Ready {
        plugin_dir: Some(&dir),
        run: None,
    };
    crate::ai::restart_checked(&mut app, serial, Ok(ready));
    let s = &app.ai.sessions[0];
    assert!(s.running());
    assert_eq!(s.tab.pid(), pid, "the same run");
}

/// Review T4b (major): the window stops waiting (quit drops the waiting checks): the worker's
/// answer goes nowhere and its lock is dropped with it; nothing starts.
#[test]
fn dropping_the_waiting_checks_frees_the_team_lock() {
    let (_d, mut app, state) = team_app();
    prime(&mut app);
    let lock = hold_lock(&state);
    typed(&mut app, "/team");
    assert_eq!(app.ai.team_start.len(), 1);
    app.ai.team_start.clear();
    release(&lock);
    drop(lock);
    let deadline = Instant::now() + CHECK_WAIT;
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
    // P4-2a: the ordinary claude tab waits for its snapshot too.
    assert_eq!(app.ai.team_start.len(), 3);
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
    // c answers first, then b.
    app.ai.team_start.reverse();
    crate::ai::team_start::finish_first(&mut app);
    assert_eq!(labels(&app), ["c"]);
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
    prime(&mut app);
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
    let deadline = Instant::now() + CHECK_WAIT;
    while !app.ai.team_start.is_empty() {
        assert!(Instant::now() < deadline, "the checks never answered");
        pass(&mut app, Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    release(&lock);
    let said: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| !n.contains("getting the ai-dev-team plugin"))
        .collect();
    assert_eq!(
        said,
        [
            "Not reopened: claude (old plugin snapshots are being removed); kept in the session for the next start"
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
    prime(&mut app);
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
    let deadline = Instant::now() + CHECK_WAIT;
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
