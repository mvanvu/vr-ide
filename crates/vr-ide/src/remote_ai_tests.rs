//! R25: AI sessions of an SSH workspace (AC-R5, AC-R10, AC-R15, SEC-R8, SEC-R18, SEC-R19,
//! SEC-R21). The server is vr-remote's testkit helper running in this process, so the server's
//! `PATH` is the test process's own: every test that starts an agent runs in a child process of
//! this test binary whose `PATH` holds only a fake `claude` and the system folders (never a real
//! claude). The tests of this process inject the server's tool lookup and start nothing.
//! Every test name starts with `remote_ai_`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::AiTool;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{LinkState, Remote};
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};
use vr_term::{Grid, TermStatus};

use crate::ai::picker::Row;
use crate::ai::spawn::StartMode;
use crate::ai::{AiSession, BarHit, remote as rai};
use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::terminal::TermTab;
use crate::folder_picker::PickFor;
use crate::i18n::Lang;
use crate::places::{Live, PlaceId, SshState, SshWorkspace};
use crate::slash_tests::notices;
use vr_fs::PlaceFs;

const WAIT: Duration = Duration::from_secs(10);
/// The ssh target the test windows connected to (what notices name).
const TARGET: &str = "devbox";
/// Set in a child process: the folders the parent made.
const ENV_STATE: &str = "VR_R25_STATE";
const ENV_ROOT: &str = "VR_R25_ROOT";
const ENV_BIN: &str = "VR_R25_BIN";

/// A fake `claude` for the server: prints its arguments, folder and the account variables it
/// got, then echoes lines until `bye` (exit 3).
const FAKE_CLAUDE: &str = "#!/bin/sh\n\
printf 'FAKE args:%s|\\n' \"$*\"\n\
printf 'FAKE pwd:%s|\\n' \"$PWD\"\n\
printf 'FAKE acct:%s%s|\\n' \"${CLAUDE_CONFIG_DIR:-}\" \"${CODEX_HOME:-}\"\n\
echo 'FAKE ready'\n\
while read -r l; do [ \"$l\" = bye ] && exit 3; echo \"got:$l\"; done\n";

struct Server {
    install: tempfile::TempDir,
    handle: ServerHandle,
    remote: Remote,
    fs: RemoteFs,
}

fn tools() -> Vec<AiTool> {
    vec![
        AiTool {
            name: "claude".into(),
            command: "claude".into(),
            args: vec!["--base".into()],
            continue_args: vec!["--continue".into()],
            resume_args: vec!["--resume".into()],
        },
        AiTool {
            name: "codex".into(),
            command: "codex".into(),
            args: vec![],
            continue_args: vec!["resume".into(), "--last".into()],
            resume_args: vec!["resume".into()],
        },
        AiTool {
            name: "gemini".into(),
            command: "gemini".into(),
            args: vec![],
            continue_args: vec![],
            resume_args: vec![],
        },
    ]
}

/// A remote window (target [`TARGET`]) whose workspace folder is `root` on the server, with
/// `claude`, `codex` and `gemini` in `ai_tools`.
fn remote_ai_app(root: &Path) -> (App, Server) {
    remote_ai_app_after(root, |_| {})
}

fn remote_ai_app_after(root: &Path, before: impl FnOnce(&mut App)) -> (App, Server) {
    let (mut app, _) = test_app(root);
    app.settings.ai_tools = tools();
    // Wide enough that the picker's notes and the exited line fit on one row each.
    app.ai.width_percent = crate::ai::WIDTH_MAX;
    before(&mut app);
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    // The folders `before` left in LOCAL become the SSH place's (the testkit server serves this
    // machine's paths); LOCAL keeps none.
    let roots = std::mem::replace(&mut app.workspace, crate::workspace::Workspace::empty()).paths();
    app.roots_changed();
    for r in &roots {
        fs.open_root(r).expect("the helper opens the folder");
    }
    crate::app_tests::ssh_place(&mut app, TARGET, remote.clone(), fs.clone(), roots);
    (
        app,
        Server {
            install,
            handle,
            remote,
            fs,
        },
    )
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

/// A local state folder holding claude accounts `work` and `alt` (what a remote window must
/// never read).
fn local_accounts() -> tempfile::TempDir {
    let state = tempfile::tempdir().unwrap();
    crate::ai::accounts::create(state.path(), "claude", "work").unwrap();
    crate::ai::accounts::create(state.path(), "claude", "alt").unwrap();
    state
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn typ_line(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
    press(app, KeyCode::Enter);
}

/// Runs the loop's background pass until `ok` (the lookup's answer, a started session).
fn settle(app: &mut App, what: &str, ok: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + WAIT;
    loop {
        crate::event_loop::background_pass(app, Instant::now());
        if ok(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {what}; notices:\n{}",
            notices(app)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_screen(app: &App, i: usize, needle: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = app.ai.sessions[i].tab.screen_text();
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {needle:?}; screen:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_until(what: &str, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ok() {
        assert!(Instant::now() < deadline, "waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A session tab without a process, as a remote window would hold one.
fn fake_session(app: &mut App, root: &Path, status: TermStatus) {
    let grid = Grid {
        rows: 10,
        cols: 80,
        ..Grid::default()
    };
    let tab = TermTab::fake(grid, "claude", status);
    let s = AiSession::new(tab, "claude", None, root.to_path_buf(), StartMode::New);
    app.ai.sessions.push(s);
    app.ai.active = app.ai.sessions.len() - 1;
    app.ai.visible = true;
    app.focus = Focus::Ai;
}

fn count(app: &App, text: &str) -> usize {
    app.notices.iter().filter(|n| n.text.contains(text)).count()
}

/// The SSH place of [`remote_ai_app`] (the first one of the window).
fn server_place(app: &App) -> PlaceId {
    app.places.all().first().expect("an SSH place").id()
}

/// A fake session of the SSH place of [`remote_ai_app`].
fn fake_server_session(app: &mut App, root: &Path, status: TermStatus) {
    let place = server_place(app);
    fake_session(app, root, status);
    let i = app.ai.sessions.len() - 1;
    app.ai.sessions[i].tab.set_place(place);
}

/// The server lookup of the SSH place answers `l` (never asked).
fn fix(app: &mut App, l: rai::Lookup) {
    let place = server_place(app);
    app.ai.remote_tools.insert(place, l);
}

// ---- AC-R10: the picker lists the server's tools --------------------------------------------

/// The picker shows the tools the server has (one row each, the server's own login: no account
/// rows even though this machine has claude accounts, no `+ Add account…`), names the missing
/// one with the host once, and says accounts, usage, history and change review are not
/// available.
#[test]
fn remote_ai_picker_lists_the_servers_tools_without_accounts() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    fix(&mut app, rai::Lookup::fixed(true, false));
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the picker");
    assert_eq!(
        p.rows,
        [Row::Choice {
            tool: "claude".into(),
            account: None,
            open: 0,
            single: true
        }],
        "only the server's claude, never the local accounts"
    );
    assert_eq!(p.missing, ["codex", "gemini"]);
    let t = crate::terminal_tests::draw(&mut app, 120, 40);
    let text = crate::terminal_tests::frame_text(&t);
    assert!(
        text.contains("Not installed on devbox: codex"),
        "the missing tool names the host:\n{text}"
    );
    assert!(
        text.contains("not available in an SSH workspace"),
        "accounts / usage / history / changes say so:\n{text}"
    );
    assert!(!text.contains("Add account"), "{text}");
    assert_eq!(count(&app, "codex is not installed on devbox"), 1);
    assert_eq!(count(&app, "gemini does not run in an SSH workspace"), 1);
    // Opening the picker again says it no more.
    press(&mut app, KeyCode::Esc);
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    assert_eq!(count(&app, "codex is not installed on devbox"), 1);
}

/// While the server has not answered, the picker says it is looking; a lookup that failed
/// says why.
#[test]
fn remote_ai_picker_waits_for_the_lookup_and_names_a_failure() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    fix(&mut app, rai::Lookup::fixed_pending());
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    assert!(app.ai.picker.as_ref().unwrap().rows.is_empty());
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(text.contains("Looking up AI tools on devbox"), "{text}");
    fix(&mut app, rai::Lookup::fixed_failed("not connected"));
    app.ai.picker = None;
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(
        text.contains("AI tools could not be looked up on devbox: not connected"),
        "{text}"
    );
}

/// The second step offers New and Continue last only.
#[test]
fn remote_ai_second_step_offers_new_and_continue() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    fix(&mut app, rai::Lookup::fixed(true, true));
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    press(&mut app, KeyCode::Enter);
    let second = app.ai.picker.as_ref().and_then(|p| p.second.clone());
    assert_eq!(
        second.map(|s| s.modes),
        Some(vec![StartMode::New, StartMode::Continue])
    );
}

/// `/ai <tool>` of a tool the server cannot run, or one the server lacks, is one notice naming
/// it (and the host); with local claude accounts, `/ai claude` names no account.
#[test]
fn remote_ai_slash_ai_names_tools_the_server_cannot_run() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    fix(&mut app, rai::Lookup::fixed(false, false));
    let e = crate::ai::open_tool(&mut app, "gemini").unwrap_err();
    assert!(e.contains("gemini does not run in an SSH workspace"), "{e}");
    // A known answer is acted on at once.
    let e = crate::ai::open_tool(&mut app, "claude").unwrap_err();
    assert_eq!(e, "claude is not installed on devbox");
    assert!(app.ai.sessions.is_empty());
}

/// The completion of `/ai claude @` lists no local account while an SSH place is active (D36
/// Q4); with LOCAL active it does. S10a2: the window's own welcome panel (LOCAL's) may still
/// name LOCAL's accounts, so the completion rows are what is checked.
#[test]
fn remote_ai_completion_offers_no_local_account() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    // The argument rows show only after Tab; before it the window lists the command row.
    crate::slash_tests::slash(&mut app, "/ai claude @");
    press(&mut app, KeyCode::Tab);
    let rows = crate::slash_tests::titles(&app);
    assert!(
        !rows
            .iter()
            .any(|t| t.contains("@work") || t.contains("@alt")),
        "{rows:?}"
    );
    assert_eq!(crate::slash_tests::input(&app), "/ai claude @");
    press(&mut app, KeyCode::Esc);
    app.places.last = PlaceId::LOCAL;
    assert!(app.active_place().is_local());
    crate::slash_tests::slash(&mut app, "/ai claude @");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    let rows = crate::slash_tests::titles(&app);
    assert_eq!(rows, ["@alt", "@work"], "LOCAL offers them");
}

// ---- SEC-R19: nothing local crosses the wire -------------------------------------------------

/// The start request names a known agent with the tool's own words, and of a local environment
/// full of account, key and path values only the plain locale goes.
#[test]
fn remote_ai_request_carries_no_local_env_account_or_path() {
    let t = &tools()[0];
    let program = rai::program(t, StartMode::Continue).expect("claude runs on the server");
    assert_eq!(
        program,
        vr_remote::pty::Program::Agent {
            tool: vr_remote::pty::AgentTool::Claude,
            args: vec![b"--base".to_vec(), b"--continue".to_vec()],
        }
    );
    assert_eq!(rai::program(&tools()[2], StartMode::New), None);
    let local: Vec<(OsString, OsString)> = [
        (
            "CLAUDE_CONFIG_DIR",
            "/home/u/.local/state/vr-ide/accounts/work",
        ),
        ("CODEX_HOME", "/home/u/.local/state/vr-ide/accounts/cx"),
        ("BROWSER", "/usr/bin/firefox"),
        ("SSH_AUTH_SOCK", "/run/user/1000/ssh"),
        ("ANTHROPIC_API_KEY", "sk-canary"),
        ("GH_TOKEN", "ghp-canary"),
        ("VR_IDE", "1"),
        ("VR_IDE_STATE", "/home/u/.local/state/vr-ide"),
        ("HOME", "/home/u"),
        ("LC_ALL", "/home/u/locale"),
        ("LANG", "en_US.UTF-8"),
    ]
    .iter()
    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
    .collect();
    let sent = rai::wire_env(local.into_iter());
    assert_eq!(
        sent,
        [(OsString::from("LANG"), OsString::from("en_US.UTF-8"))]
    );
}

// ---- SEC-R8: entry points that reach local account and change data --------------------------

/// The AI bar's `±N` click is the change review: refused in a remote window like `ai.changes`.
#[test]
fn remote_ai_changes_click_is_refused() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    fake_server_session(&mut app, &root, TermStatus::Running);
    crate::ai::bar_action(&mut app, BarHit::Changes);
    assert!(app.ai.list.is_none(), "no change list opens");
    assert!(
        notices(&app).contains(&crate::place::not_available(Lang::En, "AI change review")),
        "{}",
        notices(&app)
    );
}

/// The tab menu lists no account, no remove and no usage of this machine: one row says they
/// are not available; Rename and Close stay.
#[test]
fn remote_ai_tab_menu_says_accounts_are_not_available() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    fake_server_session(&mut app, &root, TermStatus::Running);
    crate::ai::tab_menu::open(&mut app, 0, (2, 1));
    let menu = app.ai.menu.as_ref().expect("the menu");
    use crate::ai::tab_menu::Row as M;
    assert!(
        !menu
            .rows
            .iter()
            .any(|r| matches!(r, M::Account { .. } | M::Remove | M::RemoveAccount(_))),
        "{:?}",
        menu.rows
    );
    assert_eq!(
        menu.rows.first(),
        Some(&M::Info(
            "Accounts and usage: not available in an SSH workspace".into()
        ))
    );
    assert!(menu.rows.contains(&M::Rename) && menu.rows.contains(&M::Close));
}

// ---- AC-R15: a dropped session ------------------------------------------------------------------

/// A session whose link dropped says so with the restart it will run; Enter while the link is
/// down is one notice and starts nothing.
#[test]
fn remote_ai_lost_session_says_so_and_enter_waits_for_the_link() {
    let (_d, root) = project();
    let (mut app, s) = remote_ai_app(&root);
    fake_server_session(&mut app, &root, TermStatus::ConnectionLost);
    let lines = crate::ui::ai_view::exited_lines(&app, &app.ai.sessions[0], 200).join(" ");
    assert!(
        lines.contains("[ended: connection lost] — Enter to restart (claude --base --continue)"),
        "{lines}"
    );
    s.handle.kill();
    wait_until("the link down", || s.remote.state() != LinkState::Connected);
    press(&mut app, KeyCode::Enter);
    assert!(
        notices(&app).contains("not connected to devbox: press Enter again"),
        "{}",
        notices(&app)
    );
    assert_eq!(app.ai.sessions.len(), 1);
    assert_eq!(app.ai.sessions[0].tab.status(), TermStatus::ConnectionLost);
}

// ---- AC-T11 (P4-2a): no ai-dev-team snapshot for a session on a server -----------------------

/// AC-T11 with an SSH place active (the per-session model is
/// `remote_ai_sessions_get_no_plugin_dir`): Enter on an exited server claude tab goes straight
/// to the server's restart, with no snapshot check, and Start Team there is refused with the
/// translated place notice, also without one.
#[test]
fn remote_ai_ssh_place_sessions_get_no_plugin_dir() {
    let (_d, root) = project();
    let local = tempfile::tempdir().unwrap();
    let state = local.path().canonicalize().unwrap().join("state");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&state)
        .unwrap();
    let (mut app, s) = remote_ai_app_after(&root, |app| {
        app.ai.state_dir = Some(state.clone());
        crate::ai::plugin_fixture::install(app, &state);
        assert!(crate::ai::team_start::needs_check(app, "claude", false));
    });
    fake_server_session(&mut app, &root, TermStatus::ConnectionLost);
    s.handle.kill();
    wait_until("the link down", || s.remote.state() != LinkState::Connected);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    assert!(
        notices(&app).contains("not connected to devbox"),
        "the server's restart path: {}",
        notices(&app)
    );
    // Start Team on the server, from the palette and as `/team`: the translated place notice,
    // no snapshot check (review_P4-2a #5).
    let want = crate::place::not_available(app.lang(), "The AI team");
    app.notices.clear();
    app.run_command("ai.start_team", crate::commands::CmdArgs::None);
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    assert!(notices(&app).contains(&want), "{}", notices(&app));
    app.notices.clear();
    crate::slash_tests::slash(&mut app, "/team");
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    let said = format!(
        "{} {}",
        notices(&app),
        crate::slash_tests::error(&app).unwrap_or_default()
    );
    assert!(said.contains(&want), "{said}");
    // Nothing was cloned or exported for the server session.
    assert!(!state.join("team").exists());
}

/// P4-6, D131: a session of an SSH workspace gets no workspace grant (no `--add-dir`, allows,
/// hook or roots file), with the setting on and a local state folder there; a root change in
/// that window writes no roots file either.
#[test]
fn remote_ai_sessions_get_no_workspace_grant() {
    let (_d, root) = project();
    let local = tempfile::tempdir().unwrap();
    let state = local.path().canonicalize().unwrap().join("state");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&state)
        .unwrap();
    let (mut app, _s) = remote_ai_app_after(&root, |app| {
        app.ai.state_dir = Some(state.clone());
        // The product default (test_app turns it off for the older tests).
        app.settings.ai_edit_all_workspaces = true;
    });
    // S10a2: the window is LOCAL's, so `roots::for_session` answers for LOCAL starts only;
    // an SSH place's session never asks it (`ai::start_program` refuses the place, the server
    // start is `ai::remote::spawn`). The server folders are never LOCAL's roots.
    assert!(crate::ai::roots::local_roots(&app).is_empty());
    fake_server_session(&mut app, &root, TermStatus::Running);
    app.notices.clear();
    crate::ai::roots::sync(&mut app);
    assert!(app.notices.is_empty());
    let usage = state.join(crate::ai::usage::DIR);
    let roots_files = std::fs::read_dir(&usage)
        .map(|d| {
            d.filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".roots"))
            })
            .count()
        })
        .unwrap_or(0);
    assert_eq!(roots_files, 0);
}

// ---- AC-R5: `+ Add folder…` ---------------------------------------------------------------------

/// With two server folders the picker asks for the folder; `+ Add folder…` opens the server's
/// folder picker, never this disk's.
#[test]
fn remote_ai_add_folder_opens_the_server_picker() {
    let (_d, root) = project();
    let (_o, other) = project();
    let (mut app, _s) = remote_ai_app_after(&root, |app| {
        app.workspace.add_checked(other.clone()).unwrap();
    });
    fix(&mut app, rai::Lookup::fixed(true, false));
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    press(&mut app, KeyCode::Enter);
    let step = app.ai.picker.as_ref().and_then(|p| p.folders.clone());
    assert_eq!(
        step.as_ref().map(|f| f.roots.len()),
        Some(2),
        "the folder step"
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let (picker, why) = app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(
        *why,
        PickFor::AiAddFolder {
            tool: "claude".into(),
            account: None,
            place: server_place(&app),
        }
    );
    assert_eq!(picker.title(), "Add Folder on devbox");
}

// ---- agents on the server (child processes with a fake claude) ---------------------------------

/// Where the child finds the folders the parent made.
fn child_env(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} not set")))
}

/// Never a real claude: the child's `PATH` must find the fake one, and no codex.
fn assert_fake_claude() {
    let path = std::env::var_os("PATH").expect("PATH");
    let found = crate::ssh::find_in_path(&path, "claude");
    assert_eq!(
        found,
        Some(child_env(ENV_BIN).join("claude")),
        "the child's PATH must hold only the fake claude"
    );
    assert_eq!(crate::ssh::find_in_path(&path, "codex"), None);
}

/// What the parent of a child run made: the fake `claude`, a project folder, a home with
/// `.claude` / `.codex`, and a state folder with claude accounts.
struct ChildDirs {
    _tmp: tempfile::TempDir,
    bin: PathBuf,
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
    /// The system programs without any agent tool the host has (`codex`, `gemini`).
    sys: PathBuf,
}

fn child_dirs() -> ChildDirs {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let bin = base.join("fakebin");
    let root = base.join("proj");
    let home = base.join("home");
    let state = base.join("state");
    for d in [
        &bin,
        &root,
        &home,
        &home.join(".claude"),
        &home.join(".codex"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    crate::ai_tests::script(&bin, "claude", FAKE_CLAUDE);
    // 0700 like a real state folder: a local claude start gets its snapshot only from one.
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&state)
        .unwrap();
    let sys = base.join("sysbin");
    std::fs::create_dir_all(&sys).unwrap();
    for dir in ["/usr/bin", "/bin"] {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let n = e.file_name();
            if ["claude", "codex", "gemini"].iter().any(|t| n == *t) {
                continue;
            }
            let _ = std::os::unix::fs::symlink(e.path(), sys.join(&n));
        }
    }
    crate::ai::accounts::create(&state, "claude", "work").unwrap();
    std::fs::create_dir_all(state.join("ai-login")).unwrap();
    ChildDirs {
        _tmp: tmp,
        bin,
        root,
        home,
        state,
        sys,
    }
}

/// Runs ignored test `name` of this binary in a child process with the fake `PATH`, under
/// `strace` writing to `trace` when given; returns its output. Fails when it fails.
fn run_child(name: &str, dirs: &ChildDirs, trace: Option<&Path>) -> String {
    let exe = std::env::current_exe().unwrap();
    let test = format!("remote_ai_tests::{name}");
    let mut cmd = match trace {
        Some(log) => {
            let strace =
                crate::ssh::find_in_path(&std::env::var_os("PATH").unwrap_or_default(), "strace")
                    .expect("strace is required for the local-fs spy (SEC-R19); install strace");
            let mut c = Command::new(strace);
            c.args(["-f", "-qq", "-s", "4096", "-e", "trace=%file", "-o"])
                .arg(log)
                .arg(&exe);
            c
        }
        None => Command::new(&exe),
    };
    cmd.args([
        "--exact",
        &test,
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ])
    .env_clear()
    .env(
        "PATH",
        format!("{}:{}", dirs.bin.display(), dirs.sys.display()),
    )
    .env("HOME", &dirs.home)
    .env(ENV_STATE, &dirs.state)
    .env(ENV_ROOT, &dirs.root)
    .env(ENV_BIN, &dirs.bin);
    let out = cmd.output().expect("the child test runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success() && text.contains("test result: ok. 1 passed"),
        "child {name} failed:\n{text}"
    );
    text
}

/// SEC-R19 / P-17 spy: a whole remote AI flow (picker, New, `/ai claude`, Enter-restart, the
/// tab menu, the changes click, frames and the loop's background passes) reads and writes
/// nothing under the local state folder (accounts, ai-login, usage files) or the home's
/// `.claude` / `.codex`, seen by `strace` on every thread of the child process.
#[test]
fn remote_ai_server_session_reads_no_local_account_state() {
    let dirs = child_dirs();
    let log = dirs.home.parent().unwrap().join("trace.log");
    let out = run_child("remote_ai_child_server_session_flow", &dirs, Some(&log));
    assert!(out.contains("R25-CHILD-OK"), "{out}");
    let trace = std::fs::read_to_string(&log).unwrap();
    // The spy saw the flow: the fake claude was started by the server.
    let fake = dirs.bin.join("claude");
    assert!(
        trace.contains(&format!("execve(\"{}\"", fake.display())),
        "strace saw no agent start"
    );
    let state = dirs.state.display().to_string();
    let claude_home = dirs.home.join(".claude").display().to_string();
    let codex_home = dirs.home.join(".codex").display().to_string();
    // The one state path a remote window may use is away mode's input mark (AW-2): an empty
    // local file whose mtime says the user typed; nothing of it goes to the server.
    let mark = format!("\"{state}/ai-away.input\"");
    let hits: Vec<&str> = trace
        .lines()
        .filter(|l| {
            l.replace(&mark, "").contains(&state)
                || l.contains(&claude_home)
                || l.contains(&codex_home)
        })
        .collect();
    assert!(
        hits.is_empty(),
        "local account state touched in a remote window:\n{}",
        hits.join("\n")
    );
}

/// D159, SEC-R19: a window whose only session is an SSH place's never reads the local away
/// state file; the first LOCAL session makes the next pass read it.
#[test]
fn remote_ai_away_check_skips_the_state_file_without_a_local_session() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = tempfile::tempdir().unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    let file = state.path().join(crate::ai::away::STATE_FILE);
    crate::ai::away::write_state(&file, true, 0).unwrap();
    // Ended sessions: the away fallback reads no screen of these fake tabs.
    fake_server_session(&mut app, &root, TermStatus::Exited(0));
    crate::ai::away::tick(&mut app, Instant::now());
    assert!(!app.away.on, "an SSH-only window read the file");
    fake_session(&mut app, &root, TermStatus::Exited(0));
    crate::ai::away::tick(&mut app, Instant::now());
    assert!(app.away.on, "a LOCAL session reads the away state");
}

/// D160, SEC-R19: away mode toggled in a window that holds an SSH place and no LOCAL session
/// lives in its memory only: nothing under the local state folder is written.
#[test]
fn remote_ai_away_toggle_writes_no_state_file_without_a_local_session() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = tempfile::tempdir().unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    app.run_command("ai.away", crate::commands::CmdArgs::None);
    assert!(app.away.on, "the toggle holds in this window");
    let left: Vec<_> = std::fs::read_dir(state.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "an SSH-only window wrote {left:?}");
}

/// USER-13, D160: away mode turned on in an SSH-only window is the user's decision. It waits in
/// memory, and the first pass with a LOCAL session writes it; the older file value never
/// replaces it.
#[test]
fn remote_ai_away_toggle_in_an_ssh_only_window_survives_until_a_local_session() {
    use crate::ai::away::{STATE_FILE, StateRead, state_of, tick, write_state};
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = tempfile::tempdir().unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    let file = state.path().join(STATE_FILE);
    write_state(&file, false, 0).unwrap();
    fake_server_session(&mut app, &root, TermStatus::Exited(0));
    app.run_command("ai.away", crate::commands::CmdArgs::None);
    assert!(app.away.on, "the toggle holds in this window");
    tick(&mut app, Instant::now());
    assert_eq!(state_of(&file), StateRead::Read(false, 0), "no write yet");
    fake_session(&mut app, &root, TermStatus::Exited(0));
    tick(&mut app, Instant::now());
    assert!(app.away.on, "the file's older value replaced the toggle");
    assert!(
        matches!(state_of(&file), StateRead::Read(true, _)),
        "the toggle was never written: {:?}",
        state_of(&file)
    );
}

/// An OFF toggle made in an SSH-only window also waits across several passes and lands once a
/// LOCAL session is there, over an older file value of on.
#[test]
fn remote_ai_away_off_toggle_waits_across_passes_then_lands() {
    use crate::ai::away::{STATE_FILE, StateRead, state_of, tick, write_state};
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = tempfile::tempdir().unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    let file = state.path().join(STATE_FILE);
    write_state(&file, true, 0).unwrap();
    fake_server_session(&mut app, &root, TermStatus::Exited(0));
    app.away.on = true;
    app.run_command("ai.away", crate::commands::CmdArgs::None);
    assert!(!app.away.on);
    for _ in 0..3 {
        tick(&mut app, Instant::now());
        assert_eq!(state_of(&file), StateRead::Read(true, 0), "written early");
        assert!(!app.away.on);
    }
    fake_session(&mut app, &root, TermStatus::Exited(0));
    tick(&mut app, Instant::now());
    assert!(!app.away.on, "the older file value replaced the toggle");
    assert!(matches!(state_of(&file), StateRead::Read(false, _)));
}

/// D160: the plugin's start cleanup and prefetch wait while the window holds an SSH place and
/// no LOCAL session (no local state work); the first pass with a LOCAL session runs both.
#[test]
fn remote_ai_plugin_tick_waits_for_a_local_session() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    let state = tempfile::tempdir().unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    crate::ai::plugin_fixture::install(&mut app, state.path());
    app.ai.plugin.started = false;
    fake_server_session(&mut app, &root, TermStatus::Exited(0));
    crate::ai::team_start::poll(&mut app);
    assert!(
        !app.ai.plugin.started,
        "an SSH-only window ran the start cleanup"
    );
    assert!(
        app.ai.plugin.next_prefetch.is_none(),
        "an SSH-only window prefetched the plugin"
    );
    fake_session(&mut app, &root, TermStatus::Exited(0));
    crate::ai::team_start::poll(&mut app);
    assert!(
        app.ai.plugin.started,
        "a LOCAL session runs the start cleanup"
    );
    assert!(
        app.ai.plugin.next_prefetch.is_some(),
        "a LOCAL session prefetches the plugin"
    );
}

/// AC-R10, AC-R15: the agent runs on the server and restarts with its continue arguments after
/// the link dropped and came back.
#[test]
fn remote_ai_drop_then_enter_restarts_with_the_continue_arguments() {
    let dirs = child_dirs();
    let out = run_child("remote_ai_child_drop_and_restart", &dirs, None);
    assert!(out.contains("R25-CHILD-OK"), "{out}");
}

#[test]
#[ignore = "run in a child process by remote_ai_server_session_reads_no_local_account_state"]
fn remote_ai_child_server_session_flow() {
    assert_fake_claude();
    let root = child_env(ENV_ROOT);
    let state = child_env(ENV_STATE);
    let (mut app, _s) = remote_ai_app(&root);
    app.ai.state_dir = Some(state.clone());
    // The server is asked which tools it has (claude yes, codex no).
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    settle(&mut app, "the server's tools", |a| {
        a.ai.picker.as_ref().is_some_and(|p| !p.rows.is_empty())
    });
    let p = app.ai.picker.as_ref().unwrap();
    assert_eq!(p.choice(), Some(("claude", None)));
    assert_eq!(p.missing, ["codex", "gemini"]);
    assert_eq!(count(&app, "codex is not installed on devbox"), 1);
    // New from the second step.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 1, "{}", notices(&app));
    let screen = wait_screen(&app, 0, "FAKE ready");
    assert!(screen.contains("FAKE args:--base|"), "{screen}");
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", root.display())),
        "{screen}"
    );
    assert!(
        screen.contains("FAKE acct:|"),
        "no account variable: {screen}"
    );
    let s = &app.ai.sessions[0];
    assert!(s.tab.is_remote(), "a server PTY");
    assert_eq!(s.account, None);
    assert!(s.changes.is_none() && s.usage_file.is_none());
    assert!(!s.auto_switch, "no account switch in an SSH workspace");
    // `/ai claude` asks the server again, then starts.
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app, "the second session", |a| a.ai.sessions.len() == 2);
    wait_screen(&app, 1, "FAKE ready");
    // `/ai codex`: the server has none: one notice naming it and the host.
    crate::ai::open_tool(&mut app, "codex").unwrap();
    settle(&mut app, "the codex answer", |a| {
        count(a, "codex is not installed on devbox") == 2
    });
    assert_eq!(app.ai.sessions.len(), 2);
    // The second ends; Enter starts it again with the continue arguments.
    typ_line(&mut app, "bye");
    wait_until("the agent's exit", || !app.ai.sessions[1].running());
    press(&mut app, KeyCode::Enter);
    let screen = wait_screen(&app, 1, "FAKE ready");
    assert!(screen.contains("FAKE args:--base --continue|"), "{screen}");
    // Everything else a window does with its AI panel, while the spy watches.
    crate::ai::tab_menu::open(&mut app, 0, (2, 1));
    crate::ai::tab_menu::close(&mut app);
    crate::ai::bar_action(&mut app, BarHit::Changes);
    for _ in 0..5 {
        crate::event_loop::background_pass(&mut app, Instant::now());
        crate::terminal_tests::draw(&mut app, 120, 40);
        std::thread::sleep(Duration::from_millis(50));
    }
    // S10a2: the welcome screen and its accounts block are LOCAL's (the window is always
    // local, D151), so they are no part of the SSH place's flow and are not drawn here.
    crate::ai::shutdown(&mut app);
    println!("R25-CHILD-OK");
}

/// Reconnects by serving a fresh testkit helper on the same install folder (same install id).
struct Again {
    dir: PathBuf,
    kept: Vec<(Remote, ServerHandle)>,
}

impl Connector for Again {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _may_install: bool, _stop: &Stop) -> Attempt {
        let (remote, handle) = testkit::remote(&self.dir);
        let result = remote
            .session()
            .map(|s| (s, remote.info().clone()))
            .map_err(|_| vr_remote::error::ConnectError::MasterGone);
        self.kept.push((remote, handle));
        Attempt {
            result,
            installed: false,
        }
    }
}

struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

#[test]
#[ignore = "run in a child process by remote_ai_drop_then_enter_restarts_with_the_continue_arguments"]
fn remote_ai_child_drop_and_restart() {
    assert_fake_claude();
    let root = child_env(ENV_ROOT);
    let (mut app, s) = remote_ai_app(&root);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    settle(&mut app, "the session", |a| a.ai.sessions.len() == 1);
    app.ai.visible = true;
    app.focus = Focus::Ai;
    let screen = wait_screen(&app, 0, "FAKE ready");
    assert!(
        screen.contains("FAKE args:--base|"),
        "a New start: {screen}"
    );

    s.handle.kill();
    wait_until("connection lost", || {
        app.ai.sessions[0].tab.status() == TermStatus::ConnectionLost
    });
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(
        text.contains("[ended: connection lost] — Enter to restart"),
        "{text}"
    );
    assert!(
        text.contains("FAKE ready"),
        "the last screen stays:\n{text}"
    );
    press(&mut app, KeyCode::Enter);
    assert!(
        notices(&app).contains("not connected to devbox: press Enter again"),
        "{}",
        notices(&app)
    );
    assert_eq!(app.ai.sessions[0].tab.status(), TermStatus::ConnectionLost);

    let sup = Supervisor::start(
        s.fs.clone(),
        Box::new(Again {
            dir: s.install.path().to_path_buf(),
            kept: Vec::new(),
        }),
        Box::new(NoWait),
    );
    wait_until("reconnected", || s.remote.state() == LinkState::Connected);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.sessions[0].running(), "{}", notices(&app));
    // "FAKE ready" comes after the args and pwd lines, so both are on screen once it shows.
    let screen = wait_screen(&app, 0, "FAKE ready");
    assert!(screen.contains("FAKE args:--base --continue|"), "{screen}");
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", root.display())),
        "{screen}"
    );
    crate::ai::shutdown(&mut app);
    drop(sup);
    println!("R25-CHILD-OK");
}

// ---- quick pass (review_R25) ---------------------------------------------------------------------

/// SEC-R9: the session file keeps no remote AI session (its folder is a server path); a local
/// one left from before the switch is still kept.
#[test]
fn remote_ai_session_file_keeps_no_server_session() {
    let (_d, root) = project();
    let (mut app, _s) = remote_ai_app(&root);
    fake_session(&mut app, &root, TermStatus::Running);
    fake_server_session(&mut app, Path::new("/srv/u/proj"), TermStatus::Running);
    let section = crate::ai::restore::capture(&app);
    let folders: Vec<PathBuf> = section.sessions.iter().map(|s| s.folder.clone()).collect();
    assert_eq!(
        folders,
        std::slice::from_ref(&root),
        "the server session is not written"
    );
}

/// A server folder is shortened by the server's home, never this machine's; the restart line
/// names the tool, never a local command path.
#[test]
fn remote_ai_status_uses_the_server_home_and_hides_local_paths() {
    let (_d, root) = project();
    let (mut app, _) = test_app(&root);
    let mut t = tools();
    t[0].command = "/opt/local-only/bin/claude".into();
    app.settings.ai_tools = t;
    app.ai.width_percent = crate::ai::WIDTH_MAX;
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) =
        testkit::remote_with_info(install.path(), None, testkit::session_options(), |i| {
            i.home = PathBuf::from("/srv/u")
        });
    let fs = RemoteFs::new(remote.clone());
    crate::app_tests::ssh_place(&mut app, TARGET, remote, fs, Vec::new());
    fake_server_session(
        &mut app,
        Path::new("/srv/u/proj"),
        TermStatus::ConnectionLost,
    );
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(text.contains("~/proj"), "{text}");
    assert!(!text.contains("/srv/u/proj"), "{text}");
    let lines = crate::ui::ai_view::exited_lines(&app, &app.ai.sessions[0], 200).join(" ");
    assert!(lines.contains("(claude --base --continue)"), "{lines}");
    assert!(!lines.contains("/opt/local-only"), "{lines}");
    // A local folder is not shortened by this machine's home in a remote window.
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
    app.ai.sessions[0].root = home.join("r25-local-proj");
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(!text.contains("~/r25-local-proj"), "{text}");
}

// ---- S8a: AI sessions per place (USER-13, AC-S1, AC-T11, SEC-S1, SEC-S6, D131) ----------------

/// The validated target of the SSH place beside a local window.
const PLACE_TARGET: &str = "bob@devbox";

/// A local window on `local` with SSH place [`PLACE_TARGET`] beside it over the testkit helper,
/// whose folders are `folders` (server paths; the testkit server is this machine), with
/// `claude`, `codex` and `gemini` in `ai_tools`. The window itself stays local.
fn local_ai_app_with_place(local: &Path, folders: &[&Path]) -> (App, Server, PlaceId) {
    let (mut app, _) = test_app(local);
    app.settings.ai_tools = tools();
    app.ai.width_percent = crate::ai::WIDTH_MAX;
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    let id = app.places.reserve_id();
    let live = Live {
        remote: remote.clone(),
        fs: PlaceFs::remote(id, Arc::new(fs.clone())).expect("a server file system"),
        server: Some(fs.clone()),
        link: None,
        life: None,
    };
    let info = remote.info().clone();
    let mut ws = SshWorkspace::new(
        id,
        PLACE_TARGET,
        info.host,
        info.install_id,
        SshState::Live(Box::new(live)),
    );
    for f in folders {
        ws.ws.add_checked(f.to_path_buf()).unwrap();
    }
    app.places.insert(ws).unwrap();
    let s = Server {
        install,
        handle,
        remote,
        fs,
    };
    (app, s, id)
}

/// Opens `path` (written first) as a document of `place`, focused in the editor.
fn open_doc_in_place(app: &mut App, path: &Path, place: PlaceId) {
    std::fs::write(path, "x\n").unwrap();
    app.open_path(path).unwrap();
    let a = app.active;
    app.views[a].place = place;
    app.focus = Focus::Editor;
}

/// A session tab without a process on `place`.
fn fake_session_on(app: &mut App, root: &Path, status: TermStatus, place: PlaceId) {
    fake_session(app, root, status);
    let i = app.ai.sessions.len() - 1;
    app.ai.sessions[i].tab.set_place(place);
}

/// USER-13, AC-S1, SEC-S6, AC-T11: code decides each session's place. With a document of the
/// SSH place active, `/ai claude` runs on that server in the place's folder, with no local
/// account, snapshot, settings or grant; Enter after it ended starts it again there; with a
/// LOCAL document active the next one starts on this machine with the snapshot. The AI focus
/// then acts on the active session's place. (A child process: agents are started.)
#[test]
fn remote_ai_starts_in_session_place() {
    let dirs = child_dirs();
    let out = run_child("remote_ai_child_session_place", &dirs, None);
    assert!(out.contains("R25-CHILD-OK"), "{out}");
}

#[test]
#[ignore = "run in a child process by remote_ai_starts_in_session_place"]
fn remote_ai_child_session_place() {
    assert_fake_claude();
    let server = child_env(ENV_ROOT);
    let state = child_env(ENV_STATE);
    let local = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap()
        .join("lp");
    std::fs::create_dir_all(&local).unwrap();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    app.ai.state_dir = Some(state.clone());
    crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(
        crate::ai::team_start::needs_check(&mut app, "claude", false),
        "a local claude start would wait for the snapshot"
    );

    // An SSH document active: the session runs on that server, in the place's folder.
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    app.places.last = PlaceId::LOCAL;
    crate::ai::open_tool(&mut app, "claude").unwrap();
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    settle(&mut app, "the server session", |a| a.ai.sessions.len() == 1);
    let screen = wait_screen(&app, 0, "FAKE ready");
    assert!(screen.contains("FAKE args:--base|"), "{screen}");
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", server.display())),
        "{screen}"
    );
    assert!(screen.contains("FAKE acct:|"), "{screen}");
    let s = &app.ai.sessions[0];
    assert_eq!(s.tab.place(), id, "the session's tab is the place's");
    assert!(s.tab.is_remote());
    assert_eq!(s.account, None);
    assert!(s.usage_file.is_none() && s.changes.is_none() && s.team_grant.is_none());
    assert!(!s.auto_switch);
    assert_eq!(
        app.ai.remote_tools.keys().copied().collect::<Vec<_>>(),
        [id],
        "only that place's server was asked"
    );

    // Enter after it ended: again on its own place, whatever is active elsewhere.
    app.places.last = PlaceId::LOCAL;
    typ_line(&mut app, "bye");
    wait_until("the agent's exit", || !app.ai.sessions[0].running());
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    let screen = wait_screen(&app, 0, "FAKE args:--base --continue|");
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", server.display())),
        "{screen}"
    );
    assert_eq!(app.ai.sessions[0].tab.place(), id);

    // The AI focus acts on the active session's place: the picker opened from it is that
    // place's, listing the server's tools only.
    assert_eq!(app.focus, Focus::Ai);
    assert_eq!(app.active_place(), id);
    crate::ai::open_picker(&mut app);
    let p = app.ai.picker.as_ref().expect("the picker");
    assert_eq!(p.place, id);
    assert_eq!(p.choice(), Some(("claude", None)), "the server's claude");
    // New from its second step: again on that server, in the place's folder.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.ai.sessions.len(), 2, "{}", notices(&app));
    let screen = wait_screen(&app, 1, "FAKE ready");
    assert!(screen.contains("FAKE args:--base|"), "{screen}");
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", server.display())),
        "{screen}"
    );
    assert_eq!(app.ai.sessions[1].tab.place(), id);
    assert!(app.ai.sessions[1].tab.is_remote());

    // A LOCAL document active: this machine, with the snapshot.
    open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
    app.places.last = id;
    // This machine has claude accounts (child_dirs), so a local start names one (D63).
    crate::ai::open_tool(&mut app, "claude @work").unwrap();
    settle(&mut app, "the local session", |a| a.ai.sessions.len() == 3);
    let screen = wait_screen(&app, 2, "FAKE ready");
    assert!(
        screen.contains("--plugin-dir"),
        "{screen}\nnotices: {}",
        notices(&app)
    );
    assert!(
        screen.contains(&format!("FAKE pwd:{}|", local.display())),
        "{screen}"
    );
    assert_eq!(app.ai.sessions[2].tab.place(), PlaceId::LOCAL);
    assert!(!app.ai.sessions[2].tab.is_remote());
    app.ai.active = 2;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    app.ai.active = 0;
    assert_eq!(app.active_place(), id);
    crate::ai::shutdown(&mut app);
    println!("R25-CHILD-OK");
}

/// AC-T11 (P4-2a, rewritten for the place model): with a local plugin source in the window, a
/// session of an SSH place never waits for a snapshot nor gets `--plugin-dir`: Enter on it and
/// `/ai claude` from that place go straight to its server (here gone: "not connected to" the
/// place's target), while a LOCAL claude start still checks the snapshot.
#[test]
fn remote_ai_sessions_get_no_plugin_dir() {
    let (_l, local) = project();
    let (_d, server) = project();
    let base = tempfile::tempdir().unwrap();
    let state = base.path().canonicalize().unwrap().join("state");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&state)
        .unwrap();
    let (mut app, s, id) = local_ai_app_with_place(&local, &[&server]);
    app.ai.state_dir = Some(state.clone());
    crate::ai::plugin_fixture::install(&mut app, &state);
    assert!(crate::ai::team_start::needs_check(
        &mut app, "claude", false
    ));
    // The server goes away first: nothing may start in this process (no real claude).
    s.handle.kill();
    wait_until("the link down", || s.remote.state() != LinkState::Connected);

    // Enter on an ended session of the place: its server's restart, no check.
    fake_session_on(&mut app, &server, TermStatus::ConnectionLost, id);
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    let want = format!("not connected to {PLACE_TARGET}");
    assert!(notices(&app).contains(&want), "{}", notices(&app));

    // `/ai claude` from a document of the place: the server's start, no check.
    app.notices.clear();
    app.ai
        .remote_tools
        .insert(id, rai::Lookup::fixed(true, false));
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    let e = crate::ai::open_tool(&mut app, "claude").unwrap_err();
    assert!(e.contains(&want), "{e}");
    assert!(app.ai.team_start.is_empty(), "no snapshot check");
    assert_eq!(app.ai.sessions.len(), 1, "nothing started");
}

/// The picker is the place's: opened with a document of the SSH place active it lists that
/// server's tools (no local account rows, notices naming the place's target); with a LOCAL
/// document active the local tools and accounts. Each place's server is asked on its own.
#[test]
fn remote_ai_picker_follows_the_place() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    // A local claude this machine always has (the server answers from its lookup).
    app.settings.ai_tools[0].command = "/bin/sh".into();
    app.ai
        .remote_tools
        .insert(id, rai::Lookup::fixed(true, false));

    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the picker");
    assert_eq!(p.place, id);
    assert_eq!(p.folder, server);
    assert_eq!(
        p.rows,
        [Row::Choice {
            tool: "claude".into(),
            account: None,
            open: 0,
            single: true
        }],
        "the server's claude, never the local accounts"
    );
    assert_eq!(p.missing, ["codex", "gemini"]);
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(
        text.contains("Not installed on bob@devbox: codex"),
        "{text}"
    );
    assert_eq!(count(&app, "codex is not installed on bob@devbox"), 1);
    press(&mut app, KeyCode::Esc);
    assert!(app.ai.picker.is_none());

    open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the picker");
    assert_eq!(p.place, PlaceId::LOCAL);
    assert_eq!(p.folder, local);
    assert!(
        p.rows
            .iter()
            .any(|r| matches!(r, Row::Choice { account: Some(a), .. } if a == "work")),
        "the local accounts: {:?}",
        p.rows
    );
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(!text.contains("Not installed on"), "{text}");
    assert!(!app.ai.remote_tools.contains_key(&PlaceId::LOCAL));
}

/// Each SSH place has its own server lookup: a place without a connection says so for its own
/// target, while another place's answer stays that place's.
#[test]
fn remote_ai_lookup_is_per_place() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    let other = app.places.test_add("alice@other");
    app.ai
        .remote_tools
        .insert(id, rai::Lookup::fixed(true, false));
    app.focus = Focus::Editor;
    app.places.last = other;
    assert_eq!(app.active_place(), other);
    app.run_command("ai.toggle", crate::commands::CmdArgs::None);
    let p = app.ai.picker.as_ref().expect("the picker");
    assert_eq!(p.place, other);
    assert!(p.rows.is_empty(), "{:?}", p.rows);
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(
        text.contains("AI tools could not be looked up on alice@other: not connected"),
        "{text}"
    );
    assert!(!text.contains("on bob@devbox"), "{text}");
    let found = rai::lookup(&app, id).found(&tools()[0]);
    assert_eq!(
        found,
        rai::Found::Yes,
        "the other place's answer is its own"
    );
}

/// The AI focus acts on the active session's place (the picker on the place last active); a
/// session's status and restart line follow its own place; no account switch runs for a
/// session of an SSH place.
#[test]
fn remote_ai_active_place_is_the_session_place() {
    let (_l, local) = project();
    let (mut app, _) = test_app(&local);
    let mut t = tools();
    t[0].command = "/opt/local-only/bin/claude".into();
    app.settings.ai_tools = t;
    app.ai.width_percent = crate::ai::WIDTH_MAX;
    let id = app.places.test_add("bob@devbox");
    fake_session(&mut app, &local, TermStatus::Exited(0));
    fake_session_on(
        &mut app,
        Path::new("/srv/u/proj"),
        TermStatus::Exited(0),
        id,
    );
    app.places.last = PlaceId::LOCAL;
    assert_eq!(app.focus, Focus::Ai);
    assert_eq!(app.active_place(), id, "the active session's place");
    app.ai.active = 0;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    app.ai.active = 1;

    let server = crate::ui::ai_view::exited_lines(&app, &app.ai.sessions[1], 200).join(" ");
    assert!(server.contains("(claude --base --continue)"), "{server}");
    assert!(!server.contains("/opt/local-only"), "{server}");
    let here = crate::ui::ai_view::exited_lines(&app, &app.ai.sessions[0], 200).join(" ");
    assert!(here.contains("/opt/local-only/bin/claude"), "{here}");

    // The status shows a server folder whole (no connection, so no server home), never
    // shortened by this machine's home, even where the path looks like one under it.
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let server_root = home.join("s8a-server-proj");
    app.ai.sessions[1].root = server_root.clone();
    let text = crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
    assert!(text.contains(&server_root.display().to_string()), "{text}");
    assert!(!text.contains("~/s8a-server-proj"), "{text}");

    // A limit on the server session: no switch is acted on (nothing changed).
    app.ai.sessions[0].limit_seen = false;
    app.ai.sessions[1].limit_seen = true;
    assert!(!crate::ai::switch::tick(&mut app, Instant::now()));

    // The picker has no place of its own: the place last active answers.
    app.places.last = id;
    crate::ai::open_picker(&mut app);
    assert_eq!(app.ai.picker.as_ref().map(|p| p.place), Some(id));
    app.places.last = PlaceId::LOCAL;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
}

#[test]
fn remote_ai_team_refusal_is_translated() {
    let vi = crate::place::not_available(Lang::Vi, "The AI team");
    assert!(vi.contains("Nhóm AI"), "{vi}");
}

// ---- S8b: the rest of the AI features per place (USER-13, SEC-S3) -----------------------------

/// S8b, USER-13: the tab menu follows the session's own place. Beside a local window, a session
/// of the SSH workspace lists none of this machine's accounts or usage (one row says so); a local
/// session of the same window lists them.
#[test]
fn remote_ai_tab_menu_follows_the_session_place() {
    use crate::ai::tab_menu::Row as M;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    let state = local_accounts();
    app.ai.state_dir = Some(state.path().to_path_buf());
    fake_session(&mut app, &local, TermStatus::Running);
    fake_session_on(&mut app, &server, TermStatus::Running, id);
    let not_here = M::Info("Accounts and usage: not available in an SSH workspace".into());
    crate::ai::tab_menu::open(&mut app, 1, (2, 1));
    let rows = app.ai.menu.take().expect("the menu").rows;
    assert_eq!(rows.first(), Some(&not_here), "{rows:?}");
    assert!(
        !rows
            .iter()
            .any(|r| matches!(r, M::Account { .. } | M::Remove | M::RemoveAccount(_))),
        "{rows:?}"
    );
    crate::ai::tab_menu::open(&mut app, 0, (2, 1));
    let rows = app.ai.menu.take().expect("the menu").rows;
    assert!(!rows.contains(&not_here), "{rows:?}");
    assert!(
        rows.iter()
            .any(|r| matches!(r, M::Account { name, .. } if name == "work")),
        "{rows:?}"
    );
}

/// S8b, SEC-S3: the team board is this machine's. With a document of the SSH workspace active
/// beside a local window, `Team: Show Board` is refused with the table's notice and no view
/// opens; with a local document active it opens.
#[test]
fn remote_ai_board_refused_while_ssh_place_active() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    assert_eq!(app.active_place(), id);
    app.run_command("team.board", crate::commands::CmdArgs::None);
    assert!(app.ai.board.is_none());
    let want = crate::place::not_available(Lang::En, "The team board");
    assert_eq!(count(&app, &want), 1, "{}", notices(&app));
    open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    app.run_command("team.board", crate::commands::CmdArgs::None);
    assert!(app.ai.board.is_some(), "{}", notices(&app));
    assert_eq!(count(&app, &want), 1, "{}", notices(&app));
}

/// S8b review: `Team: Show Agent` is refused the same way while an SSH place is active (the
/// refusal sits in the command, so session restore is not affected), and opens with a local
/// document active.
#[test]
fn remote_ai_agent_refused_while_ssh_place_active() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    assert_eq!(app.active_place(), id);
    app.run_command("team.agent", crate::commands::CmdArgs::None);
    assert!(app.ai.board.is_none());
    let want = crate::place::not_available(Lang::En, "The team agent view");
    assert_eq!(count(&app, &want), 1, "{}", notices(&app));
    open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
    app.run_command("team.agent", crate::commands::CmdArgs::None);
    assert!(app.ai.board.is_some(), "{}", notices(&app));
    assert_eq!(count(&app, &want), 1, "{}", notices(&app));
}

const QC_BOARD: &str = "# Task board\n\n| ID | Title | Owner | Status | Rounds |\n|---|---|---|---|---|\n| T1 | a | be | done | 1 |\n";

/// QC R1 AC6: an all-done board in an SSH place root gets no report (neither by the tick nor by
/// `/team report` and Team: Run Report while the SSH place is active); the local root's board is
/// the control and does get one.
#[test]
fn ssh_place_gets_no_report() {
    use std::time::Instant;
    let (_l, local) = project();
    let (_d, server) = project();
    for r in [&local, &server] {
        std::fs::create_dir_all(r.join(".ai-dev-team/workspace")).unwrap();
        std::fs::write(r.join(".ai-dev-team/workspace/02_tasks.md"), QC_BOARD).unwrap();
    }
    let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
    // Control: the tick writes the local one.
    let mut t = Instant::now();
    for _ in 0..3 {
        t += crate::ai::run_report::POLL;
        crate::event_loop::background_pass(&mut app, t);
    }
    assert!(local.join(".ai-dev-team/workspace/run-report.md").exists());
    assert!(!server.join(".ai-dev-team/workspace/run-report.md").exists());
    // Only the SSH board: remove the local report and board.
    std::fs::remove_file(local.join(".ai-dev-team/workspace/run-report.md")).unwrap();
    std::fs::remove_file(local.join(".ai-dev-team/workspace/02_tasks.md")).unwrap();
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    assert_eq!(app.active_place(), id);
    for _ in 0..3 {
        t += crate::ai::run_report::POLL;
        crate::event_loop::background_pass(&mut app, t);
    }
    app.run_command("team.report", crate::commands::CmdArgs::None);
    let (c, arg) = crate::commands::slash::parse(Lang::En, "/team report").unwrap();
    let _ = (c.run)(&mut app, &arg);
    assert!(!server.join(".ai-dev-team/workspace/run-report.md").exists());
    assert!(!local.join(".ai-dev-team/workspace/run-report.md").exists());
}

/// QC R1 AC6: a window that is itself remote does nothing for the report.
#[test]
fn remote_window_gets_no_report() {
    use std::time::Instant;
    let (_d, root) = project();
    std::fs::create_dir_all(root.join(".ai-dev-team/workspace")).unwrap();
    std::fs::write(root.join(".ai-dev-team/workspace/02_tasks.md"), QC_BOARD).unwrap();
    let (mut app, _s) = remote_ai_app(&root);
    let mut t = Instant::now();
    for _ in 0..3 {
        t += crate::ai::run_report::POLL;
        crate::event_loop::background_pass(&mut app, t);
    }
    app.run_command("team.report", crate::commands::CmdArgs::None);
    let (c, arg) = crate::commands::slash::parse(Lang::En, "/team report").unwrap();
    let _ = (c.run)(&mut app, &arg);
    assert!(!root.join(".ai-dev-team/workspace/run-report.md").exists());
}

// ---- QC S8a: argv/cwd/env logger helpers --------------------------------------------------------

/// A fake claude that appends its argv, cwd and whole environment to `<bin>/claude.log`.
fn qc_logger(bin: &Path) -> String {
    format!(
        "#!/bin/sh\n\
{{ echo START; printf 'ARGV:%s|\\n' \"$*\"; printf 'PWD:%s|\\n' \"$PWD\"; env; echo END; }} >>\"{}/claude.log\"\n\
echo 'FAKE ready'\n\
while read -r l; do [ \"$l\" = bye ] && exit 3; echo \"got:$l\"; done\n",
        bin.display()
    )
}

struct QcBlock {
    argv: String,
    pwd: String,
    env: Vec<String>,
}

fn qc_blocks(log: &Path) -> Vec<QcBlock> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut out: Vec<QcBlock> = Vec::new();
    let mut open = false;
    for l in text.lines() {
        if l == "START" {
            out.push(QcBlock {
                argv: String::new(),
                pwd: String::new(),
                env: Vec::new(),
            });
            open = true;
        } else if l == "END" {
            open = false;
        } else if open {
            let b = out.last_mut().unwrap();
            if let Some(a) = l.strip_prefix("ARGV:") {
                b.argv = a.trim_end_matches('|').to_string();
            } else if let Some(p) = l.strip_prefix("PWD:") {
                b.pwd = p.trim_end_matches('|').to_string();
            } else if !l.starts_with("VR_R25_") {
                b.env.push(l.to_string());
            }
        }
    }
    out
}

fn qc_starts(log: &Path) -> usize {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| *l == "START")
        .count()
}

fn qc_dirs() -> ChildDirs {
    let dirs = child_dirs();
    std::fs::write(dirs.bin.join("claude"), qc_logger(&dirs.bin)).unwrap();
    dirs
}

/// QC S8a: the places flow (child process, fake agent, `strace` spy), the picker's folders and a
/// disconnected place.
mod qc_s8a {
    use super::*;

    const MARK_SSH: &str = "MARK-SSH-START";
    const MARK_LOCAL: &str = "MARK-LOCAL-START";

    fn mark(name: &str) {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let _ = std::fs::metadata(home.join(name));
    }

    /// A local window with a live SSH place. Under `strace`: no local state file is touched
    /// while the SSH session starts; the local start after it does touch it. Without `strace`
    /// on PATH the child runs unspied and only the spy assertions are skipped.
    #[test]
    fn remote_ai_qc_s8a_places_flow() {
        let dirs = qc_dirs();
        let have_strace =
            crate::ssh::find_in_path(&std::env::var_os("PATH").unwrap_or_default(), "strace")
                .is_some();
        let trace = dirs.home.parent().unwrap().join("trace.log");
        let spy = have_strace.then_some(trace.as_path());
        let out = run_child("qc_s8a::remote_ai_qc_s8a_places_child", &dirs, spy);
        assert!(out.contains("R25-CHILD-OK"), "{out}");
        let blocks = qc_blocks(&dirs.bin.join("claude.log"));
        assert_eq!(
            blocks.len(),
            4,
            "SSH start, local start, SSH restart, local restart"
        );
        let root = dirs.root.display().to_string();
        let state = dirs.state.display().to_string();
        let local = dirs.home.join("lp").display().to_string();
        for i in [0, 2] {
            let b = &blocks[i];
            println!("S8A|{i}|argv={}|pwd={}", b.argv, b.pwd);
            assert_eq!(b.pwd, root, "the server's folder");
            assert!(!b.argv.contains("--plugin-dir"), "{}", b.argv);
            assert!(!b.argv.contains("--settings"), "{}", b.argv);
            assert!(!b.argv.contains("--add-dir"), "{}", b.argv);
            let bad: Vec<&String> = b
                .env
                .iter()
                .filter(|l| {
                    l.starts_with("CLAUDE_") || l.starts_with("CODEX_") || l.contains(&state)
                })
                .collect();
            assert!(bad.is_empty(), "account env on a server session: {bad:?}");
        }
        assert_eq!(blocks[0].argv, "--base");
        assert_eq!(blocks[2].argv, "--base --continue");
        for i in [1, 3] {
            let b = &blocks[i];
            println!("S8A|{i}|argv={}|pwd={}", b.argv, b.pwd);
            assert_eq!(b.pwd, local, "this machine's folder");
            assert!(b.argv.contains("--plugin-dir"), "{}", b.argv);
            assert!(b.argv.contains("--settings"), "{}", b.argv);
            assert!(
                b.env.iter().any(|l| l.starts_with("CLAUDE_CONFIG_DIR=")),
                "the account env"
            );
        }
        if !have_strace {
            eprintln!("strace is not on PATH: the local-state spy assertions were skipped");
            return;
        }
        // The spy: between the two marks (the SSH start) nothing of the local state.
        let trace = std::fs::read_to_string(&trace).unwrap();
        let lines: Vec<&str> = trace.lines().collect();
        let at = |m: &str| lines.iter().position(|l| l.contains(m)).expect(m);
        let (a, b) = (at(MARK_SSH), at(MARK_LOCAL));
        assert!(a < b);
        let claude_home = dirs.home.join(".claude").display().to_string();
        let codex_home = dirs.home.join(".codex").display().to_string();
        let hits = |range: &[&str]| -> Vec<String> {
            range
                .iter()
                .filter(|l| {
                    l.contains(&state)
                        || l.contains(&claude_home)
                        || l.contains(&codex_home)
                        || l.contains(".roots")
                        || l.contains("ai-usage")
                })
                .map(|l| l.to_string())
                .collect()
        };
        // The window's own background (the plugin snapshot refresh the fixture started, the
        // away poll and its input mark) touches `team`, `ai-away` and `ai-away.input`, and
        // nothing else of away mode (no lock, block record or temp file); a server session must
        // add nothing else: no settings file, roots file, account or login folder, `.claude` or
        // `.codex`.
        let prefix = format!("{state}/");
        let mut subs = std::collections::BTreeSet::new();
        for l in &lines[a..b] {
            for part in l.split('"').filter(|p| p.starts_with(&prefix)) {
                let rest = &part[prefix.len()..];
                subs.insert(rest.split('/').next().unwrap_or("").to_string());
            }
        }
        println!(
            "S8A|ssh window: {} lines; state subfolders seen: {subs:?}",
            b - a
        );
        let ours = hits(&lines[a..b])
            .into_iter()
            .filter(|l| {
                l.contains(".roots")
                    || l.contains("ai-usage")
                    || l.contains(&claude_home)
                    || l.contains(&codex_home)
                    || l.contains("ai-login")
                    || l.contains("accounts")
            })
            .collect::<Vec<_>>();
        assert!(
            ours.is_empty(),
            "a server session touched local state:\n{}",
            ours.join("\n")
        );
        // `cleanup` is the local janitor's own folder: the window is local and its janitor serves
        // local roots only (D153), so its folder is expected here.
        subs.retain(|s| {
            !s.is_empty()
                && s != "team"
                && s != "ai-away"
                && s != "ai-away.input"
                && s != "cleanup"
                && !s.starts_with(".tmp")
        });
        assert!(
            subs.is_empty(),
            "unexpected state subfolders in the SSH window: {subs:?}"
        );
        let local_window = hits(&lines[b..]);
        println!(
            "S8A|local window: {} state hits (the spy works)",
            local_window.len()
        );
        assert!(
            local_window.iter().any(|l| l.contains("ai-usage")),
            "the local start writes its settings/roots under the state folder"
        );
    }

    #[test]
    #[ignore = "child of remote_ai_qc_s8a_places_flow"]
    fn remote_ai_qc_s8a_places_child() {
        assert_fake_claude();
        let server = child_env(ENV_ROOT);
        let state = child_env(ENV_STATE);
        let log = child_env(ENV_BIN).join("claude.log");
        let local = PathBuf::from(std::env::var_os("HOME").unwrap()).join("lp");
        std::fs::create_dir_all(&local).unwrap();
        let (mut app, _s, id) = local_ai_app_with_place(&local, &[&server]);
        app.ai.state_dir = Some(state.clone());
        crate::ai::plugin_fixture::install(&mut app, &state);

        // 1. an SSH document active: the session is the place's.
        open_doc_in_place(&mut app, &server.join("a.txt"), id);
        app.places.last = PlaceId::LOCAL;
        mark(MARK_SSH);
        crate::ai::open_tool(&mut app, "claude").unwrap();
        settle(&mut app, "the server session", |a| a.ai.sessions.len() == 1);
        wait_until("the SSH start", || qc_starts(&log) == 1);
        wait_screen(&app, 0, "FAKE ready");
        // Let the loop's background passes run while the spy watches the SSH-only window.
        for _ in 0..5 {
            crate::event_loop::background_pass(&mut app, Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        // 2. a LOCAL document active: the next session is local.
        open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
        mark(MARK_LOCAL);
        crate::ai::open_tool(&mut app, "claude @work").unwrap();
        settle(&mut app, "the local session", |a| a.ai.sessions.len() == 2);
        wait_until("the local start", || qc_starts(&log) == 2);
        wait_screen(&app, 1, "FAKE ready");

        // 3. switching the focus keeps each tab's place; each restarts in its own place.
        for (i, want_place, n) in [(0, id, 3), (1, PlaceId::LOCAL, 4)] {
            app.ai.active = 1 - i;
            app.ai.active = i;
            app.ai.visible = true;
            app.focus = Focus::Ai;
            assert_eq!(app.active_place(), want_place);
            typ_line(&mut app, "bye");
            wait_until("the exit", || !app.ai.sessions[i].running());
            press(&mut app, KeyCode::Enter);
            settle(&mut app, "the restart", |_| qc_starts(&log) == n);
            wait_screen(&app, i, "FAKE ready");
            assert_eq!(app.ai.sessions[i].tab.place(), want_place);
        }
        assert_eq!(app.ai.sessions[0].tab.place(), id);
        assert_eq!(app.ai.sessions[1].tab.place(), PlaceId::LOCAL);
        crate::ai::shutdown(&mut app);
        println!("R25-CHILD-OK");
    }

    /// Decoys. The same folder `shared` is a root locally and on the server; each place also has
    /// a root of its own. The picker of the SSH place lists the server's roots only, the local
    /// picker the local ones only, whatever focus moves in between.
    #[test]
    fn remote_ai_qc_s8a_picker_lists_server_folders_only() {
        let (_l, shared) = project();
        let (_a, local_only) = project();
        let (_b, server_only) = project();
        let (mut app, _s, id) = local_ai_app_with_place(&shared, &[&shared, &server_only]);
        app.workspace.add_checked(local_only.clone()).unwrap();
        // Never a real claude: the local command is /bin/sh, nothing is started here.
        app.settings.ai_tools[0].command = "/bin/sh".into();
        app.ai
            .remote_tools
            .insert(id, rai::Lookup::fixed(true, false));
        open_doc_in_place(&mut app, &server_only.join("a.txt"), id);
        app.run_command("ai.toggle", crate::commands::CmdArgs::None);
        // The focus moves to a local document before the choice: the picker stays the place's.
        open_doc_in_place(&mut app, &local_only.join("b.txt"), PlaceId::LOCAL);
        app.places.last = PlaceId::LOCAL;
        app.focus = Focus::Ai;
        press(&mut app, KeyCode::Enter);
        let p = app.ai.picker.as_ref().expect("the picker");
        assert_eq!(p.place, id);
        let step = p.folders.as_ref().expect("the folder step");
        let paths: Vec<&PathBuf> = step.roots.iter().map(|(_, p)| p).collect();
        assert_eq!(paths, [&shared, &server_only], "the server's folders");
        assert!(!paths.contains(&&local_only), "a decoy of this machine");
        let text =
            crate::terminal_tests::frame_text(&crate::terminal_tests::draw(&mut app, 120, 40));
        assert!(!text.contains(&local_only.display().to_string()), "{text}");
        assert!(app.ai.sessions.is_empty(), "nothing started");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);

        // The local picker: this machine's roots only.
        open_doc_in_place(&mut app, &local_only.join("b.txt"), PlaceId::LOCAL);
        app.run_command("ai.toggle", crate::commands::CmdArgs::None);
        let p = app.ai.picker.as_ref().expect("the picker");
        assert_eq!(p.place, PlaceId::LOCAL);
        press(&mut app, KeyCode::Enter);
        let p = app.ai.picker.as_ref().expect("the picker");
        let step = p.folders.as_ref().expect("the folder step");
        let paths: Vec<&PathBuf> = step.roots.iter().map(|(_, p)| p).collect();
        assert_eq!(paths, [&shared, &local_only], "this machine's folders");
        assert!(!paths.contains(&&server_only), "a decoy of the server");
    }

    /// A disconnected SSH place: one notice, nothing started (the local command is a path that
    /// does not exist, so a wrong local start would show as a session or a process).
    #[test]
    fn remote_ai_qc_s8a_disconnected_place_one_notice_starts_nothing() {
        let (_l, local) = project();
        let (_d, server) = project();
        let (mut app, s, id) = local_ai_app_with_place(&local, &[&server]);
        app.settings.ai_tools[0].command = "/nonexistent/claude".into();
        s.handle.kill();
        wait_until("the link down", || s.remote.state() != LinkState::Connected);
        app.ai
            .remote_tools
            .insert(id, rai::Lookup::fixed(true, false));
        open_doc_in_place(&mut app, &server.join("a.txt"), id);
        let want = format!("not connected to {PLACE_TARGET}");
        let e = crate::ai::open_tool(&mut app, "claude").unwrap_err();
        assert!(e.contains(&want), "{e}");
        assert!(app.ai.sessions.is_empty(), "nothing started");
        assert_eq!(
            count(&app, &want),
            0,
            "the refusal is returned once, not also pushed"
        );
        // The picker path and a restart on an ended session of the place: one notice each.
        fake_session_on(&mut app, &server, TermStatus::ConnectionLost, id);
        press(&mut app, KeyCode::Enter);
        assert_eq!(count(&app, &want), 1, "{}", notices(&app));
        assert_eq!(app.ai.sessions.len(), 1);
        assert!(!app.ai.sessions[0].running());
        assert_eq!(app.ai.sessions[0].tab.status(), TermStatus::ConnectionLost);
    }
}

#[path = "remote_ai_install_tests.rs"]
mod installs;
