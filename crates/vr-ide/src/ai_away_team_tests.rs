//! Away mode and the ai-dev-team commands (AW-4, D187): vr-ide types `/ai-dev-team:hangs-up`
//! and `/ai-dev-team:iam-back` into its local plugin sessions at their idle prompt, the user's own
//! typed commands toggle away mode, and `/ai-dev-team:update` runs vr-ide's plugin update. Fake
//! claude scripts, fake PTYs, temp state and a local plugin origin only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::ai::away;
use crate::ai::away_team::{self, Book, Cmd};
use crate::ai::plugin_src::Update;
use crate::ai::spawn::StartMode;
use crate::ai_tests::{CHECK_WAIT, ai_app, canonical, pass, press, script, tool, wait_for};
use crate::app::App;
use crate::commands::CmdArgs;
use crate::i18n::Lang;

const HANGS_UP: &str = "/ai-dev-team:hangs-up\r";
const IAM_BACK: &str = "/ai-dev-team:iam-back\r";
/// claude's working row (a turn runs).
const WORKING: &str = "\\342\\234\\273 Working\\342\\200\\246 (esc to interrupt)";

/// An app with a private state folder, a stand-in statusLine helper and auto away off.
fn team_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    app.ai.usage_exe = Some(script(
        &d.path().join(".bin"),
        "helper",
        "#!/bin/sh\nexit 0\n",
    ));
    app.settings.ai_auto_away = false;
    (d, app)
}

/// A claude that draws `above`, its input box holding `input`, and the idle footer, then takes
/// the terminal raw and keeps every byte it gets in `<script>.in`.
fn agent_text(above: &str, input: &str) -> String {
    let rule = "\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200";
    format!(
        "#!/bin/sh\nprintf '{above}\\n{rule}\\n\\342\\235\\257 {input}\\n{rule}\\n  ? for shortcuts\\n'\n\
         stty raw -echo\nexec cat >> \"$0.in\"\n"
    )
}

/// Starts a claude session on the agent above (its own script folder `sub`), marks whether
/// its run loaded vr-ide's plugin snapshot, and returns the file of its input.
fn start_agent(
    app: &mut App,
    d: &tempfile::TempDir,
    sub: &str,
    above: &str,
    input: &str,
    plugin: bool,
) -> PathBuf {
    let dir = d.path().join(".bin").join(sub);
    std::fs::create_dir_all(&dir).unwrap();
    let agent = script(&dir, "claude", &agent_text(above, input));
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(app, &t, None, StartMode::New, &canonical(d), None).unwrap();
    let i = app.ai.sessions.len() - 1;
    wait_for(app, i, |s| s.contains("for shortcuts"));
    app.ai.sessions[i]
        .usage_files
        .as_mut()
        .expect("settings file")
        .plugin = plugin;
    PathBuf::from(format!("{}.in", agent.display()))
}

/// Loop passes over `secs` seconds of a clock that only moves forward, with short real sleeps
/// so what was written reaches the fake programs.
fn drive(app: &mut App, clock: &mut Instant, secs: u64) {
    for _ in 0..secs * 4 {
        *clock += Duration::from_millis(250);
        pass(app, *clock);
        std::thread::sleep(Duration::from_millis(15));
    }
    std::thread::sleep(Duration::from_millis(100));
}

fn got(p: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned()
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn focus(app: &mut App, i: usize) {
    app.ai.visible = true;
    app.ai.active = i;
    app.focus = crate::app::Focus::Ai;
}

fn type_line(app: &mut App, text: &str) {
    crate::ai::paste(app, text);
    press(app, KeyCode::Enter);
}

// ---- the typed lines ---------------------------------------------------------------------------

#[test]
fn the_user_commands_are_read_from_whole_lines_only() {
    for (line, want) in [
        ("/ai-dev-team:hangs-up", Some(true)),
        ("/hangs-up", Some(true)),
        ("  /hangs-up  ", Some(true)),
        ("/ai-dev-team:iam-back", Some(false)),
        ("/iam-back", Some(false)),
        ("/hangs-up now", None),
        ("hangs-up", None),
        ("/ai-dev-team:update", None),
        ("please /iam-back", None),
        ("", None),
    ] {
        assert_eq!(away_team::typed_mode(line), want, "{line:?}");
    }
    assert!(away_team::is_update("/ai-dev-team:update"));
    assert!(away_team::is_update(" /ai-dev-team:update "));
    assert!(!away_team::is_update("/update"));
    assert!(!away_team::is_update("/ai-dev-team:update now"));
}

// ---- the period book ---------------------------------------------------------------------------

/// One hangs-up / iam-back pair per session and period however away flaps: an iam-back only
/// after a hangs-up was really typed, a pending one dropped when away comes back first.
#[test]
fn the_book_bounds_flapping_to_one_pair_per_period() {
    let mut b = Book::default();
    b.follow(false);
    b.track(1, false);
    b.track(2, false);
    assert_eq!((b.want(1), b.want(2)), (None, None));
    b.follow(true);
    assert_eq!(b.want(1), Some(Cmd::HangsUp));
    assert_eq!(b.want(2), Some(Cmd::HangsUp));
    b.typed(1, Cmd::HangsUp);
    assert_eq!(b.want(1), None, "typed once");
    b.follow(false);
    assert_eq!(b.want(1), Some(Cmd::IamBack));
    assert_eq!(b.want(2), None, "never told: no iam-back");
    // Back away before the iam-back was typed: it is dropped, the session stays told.
    b.follow(true);
    assert_eq!(b.want(1), None);
    assert_eq!(b.want(2), Some(Cmd::HangsUp));
    b.follow(false);
    assert_eq!(b.want(1), Some(Cmd::IamBack));
    assert_eq!(b.want(2), None);
    b.typed(1, Cmd::IamBack);
    b.follow(false);
    assert_eq!(b.want(1), None);
    // A new period: told again once.
    b.follow(true);
    assert_eq!(b.want(1), Some(Cmd::HangsUp));
    // A session that appears while away is told; one that appears while back is not.
    b.track(3, true);
    assert_eq!(b.want(3), Some(Cmd::HangsUp));
    b.follow(false);
    b.track(4, false);
    assert_eq!(b.want(4), None);
    // The user typed the command in a tab: it counts as told, nothing is echoed back.
    b.follow(true);
    b.user_typed(4, true);
    assert_eq!(b.want(4), None);
    b.follow(false);
    assert_eq!(b.want(4), Some(Cmd::IamBack));
    b.user_typed(4, false);
    assert_eq!(b.want(4), None);
}

// ---- typing into sessions ----------------------------------------------------------------------

#[test]
fn hangs_up_is_typed_once_at_the_idle_prompt_and_iam_back_after() {
    let (d, mut app) = team_app();
    let a = start_agent(&mut app, &d, "a", "", "", true);
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 3);
    assert_eq!(got(&a), "", "nothing while the user is here");
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 12);
    assert_eq!(got(&a), HANGS_UP, "once per away period");
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 12);
    assert_eq!(got(&a), format!("{HANGS_UP}{IAM_BACK}"));
}

#[test]
fn never_mid_turn_nor_over_a_draft() {
    let (d, mut app) = team_app();
    let busy = start_agent(&mut app, &d, "busy", WORKING, "", true);
    let draft = start_agent(&mut app, &d, "draft", "", "half typed", true);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&busy), "", "a turn runs");
    assert_eq!(got(&draft), "", "the user's draft is in the input");
}

#[test]
fn iam_back_goes_only_to_sessions_that_got_hangs_up() {
    let (d, mut app) = team_app();
    let idle = start_agent(&mut app, &d, "idle", "", "", true);
    let busy = start_agent(&mut app, &d, "busy", WORKING, "", true);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&idle), HANGS_UP);
    assert_eq!(got(&busy), "");
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&idle), format!("{HANGS_UP}{IAM_BACK}"));
    assert_eq!(got(&busy), "", "never told: no iam-back");
}

#[test]
fn a_session_without_the_plugin_is_left_alone() {
    let (d, mut app) = team_app();
    let plain = start_agent(&mut app, &d, "plain", "", "", false);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 4);
    assert_eq!(got(&plain), "");
}

/// A session of an SSH workspace runs on the server, which does not load vr-ide's snapshot: it
/// is never typed into, and one notice per away period says so.
#[test]
fn a_remote_session_is_not_typed_into_and_one_notice_says_so() {
    let (d, mut app) = team_app();
    let remote = start_agent(&mut app, &d, "remote", "", "", true);
    let server = app.places.test_add("devbox");
    let _guards = app.places.test_set_live(server);
    app.ai.sessions[0].tab.set_place(server);
    let told = |app: &App| {
        notices(app)
            .iter()
            .filter(|n| n.contains("/ai-dev-team:hangs-up"))
            .count()
    };
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&remote), "");
    assert_eq!(told(&app), 1, "{:?}", notices(&app));
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 2);
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 2);
    assert_eq!(told(&app), 2, "one per period");
    assert_eq!(got(&remote), "");
}

/// The user's own `/hangs-up` and `/ai-dev-team:iam-back` toggle away mode; the line still goes
/// to claude, and that tab is not told again by vr-ide.
#[test]
fn the_typed_commands_toggle_away_and_are_not_echoed() {
    let (d, mut app) = team_app();
    let mine = start_agent(&mut app, &d, "mine", "", "", true);
    let other = start_agent(&mut app, &d, "other", "", "", true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    assert!(app.away.on);
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&mine), "/hangs-up\r", "sent to claude, not echoed");
    assert_eq!(got(&other), HANGS_UP);
    type_line(&mut app, "/ai-dev-team:iam-back");
    assert!(!app.away.on);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&mine), format!("/hangs-up\r{IAM_BACK}"));
    assert_eq!(got(&other), format!("{HANGS_UP}{IAM_BACK}"));
}

// ---- the plugin update -------------------------------------------------------------------------

fn short(c: &vr_git_write::Oid) -> String {
    c.as_str()[..7].to_string()
}

/// Passes until a notice that `want` accepts shows (or the wait is over); returns it.
fn notice_until(app: &mut App, want: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + CHECK_WAIT;
    loop {
        pass(app, Instant::now());
        if let Some(n) = notices(app).into_iter().find(|n| want(n)) {
            return n;
        }
        assert!(Instant::now() < deadline, "no notice: {:?}", notices(app));
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn state(app: &App) -> PathBuf {
    app.ai.state_dir.clone().unwrap()
}

/// The fixture's plugin source with the loop's timer fetch held off, so only the update the
/// test asks for downloads (its line is the only notice).
fn install(app: &mut App) -> PathBuf {
    let st = state(app);
    crate::ai::plugin_fixture::install(app, &st);
    app.ai.plugin.next_prefetch = Some(Instant::now() + Duration::from_secs(3600));
    st
}

#[test]
fn the_update_command_says_old_and_new_newest_or_failed() {
    let (_d, mut app) = team_app();
    let st = install(&mut app);
    let first = crate::ai::plugin_fixture::head(&st);
    app.run_command("ai.team_update", CmdArgs::None);
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert_eq!(n, format!("ai-dev-team: none → {}", short(&first)));
    app.notices.clear();
    let parsed = crate::commands::slash::parse(Lang::En, "/team update");
    let (c, arg) = parsed.unwrap();
    (c.run)(&mut app, &arg).unwrap();
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert_eq!(n, format!("ai-dev-team: {} is the newest", short(&first)));
    app.notices.clear();
    let second = crate::ai::plugin_fixture::commit(&st, "agents/qc.md", "qc two\n");
    app.run_command("ai.team_update", CmdArgs::None);
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert_eq!(
        n,
        format!("ai-dev-team: {} → {}", short(&first), short(&second))
    );
    assert_eq!(notices(&app).len(), 1, "one notice: {:?}", notices(&app));
    app.notices.clear();
    let origin = st.parent().unwrap().join(crate::ai::plugin_fixture::ORIGIN);
    std::fs::rename(&origin, st.parent().unwrap().join("gone")).unwrap();
    app.run_command("ai.team_update", CmdArgs::None);
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert!(n.starts_with("ai-dev-team: update failed ("), "{n}");
}

#[test]
fn the_update_lines_name_a_rewritten_branch_and_a_missing_source() {
    let (_d, mut app) = team_app();
    let text = crate::ai::team_update::text(&app, &Update::Rewritten);
    assert!(
        text.starts_with("ai-dev-team: update failed (") && text.contains("rewritten"),
        "{text}"
    );
    // No plugin source (none installed): one failure line, nothing runs.
    app.run_command("ai.team_update", CmdArgs::None);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.starts_with("ai-dev-team: update failed (")),
        "{:?}",
        notices(&app)
    );
}

/// `/ai-dev-team:update` typed into a vr-ide plugin tab runs vr-ide's update instead: the input
/// line is cleared (ctrl+u), Enter never reaches claude. In a tab without the plugin the line is
/// sent as typed.
#[test]
fn a_typed_update_runs_the_command_instead_of_being_sent() {
    let (d, mut app) = team_app();
    let plugin = start_agent(&mut app, &d, "plugin", "", "", true);
    let plain = start_agent(&mut app, &d, "plain", "", "", false);
    install(&mut app);
    focus(&mut app, 0);
    type_line(&mut app, "/ai-dev-team:update");
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert!(n.contains('→'), "{n}");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(got(&plugin), "/ai-dev-team:update\u{15}");
    focus(&mut app, 1);
    type_line(&mut app, "/ai-dev-team:update");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(got(&plain), "/ai-dev-team:update\r");
}
