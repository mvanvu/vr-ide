//! Auto away mode and the screen nudge for questions (AW-2, D174 amended): no input while an AI
//! session runs turns away mode on by itself, the next input turns it off; a session without the
//! Stop hook that ends its turn with a question gets the nudge typed, within the loop cap; every
//! count shows when the user returns. Fake claude scripts and temp folders only.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::ai::away;
use crate::ai::spawn::StartMode;
use crate::ai_tests::{WAIT, ai_app, canonical, pass, script, tool, wait_for};
use crate::app::App;

const MIN: Duration = Duration::from_secs(60);

/// An app with a private state folder, a stand-in helper and auto away on (10 minutes).
fn auto_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    app.ai.usage_exe = Some(script(
        &d.path().join(".bin"),
        "helper",
        "#!/bin/sh\nexit 0\n",
    ));
    app.settings.ai_auto_away = true;
    app.settings.ai_auto_away_minutes = 10;
    (d, app)
}

fn start(app: &mut App, d: &tempfile::TempDir, i: usize) {
    let t = app.settings.ai_tools[i].clone();
    crate::ai::spawn_session(app, &t, None, StartMode::New, &canonical(d), None).unwrap();
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn saved(app: &App) -> away::Saved {
    away::read_saved(&app.ai.state_dir.as_ref().unwrap().join(away::STATE_FILE)).unwrap()
}

#[test]
fn no_input_for_ten_minutes_while_a_session_runs_turns_away_on_by_itself() {
    let (d, mut app) = auto_app();
    let t0 = Instant::now();
    // No AI session: nothing waits on the user, away stays off.
    away::tick(&mut app, t0);
    away::tick(&mut app, t0 + 30 * MIN);
    assert!(!app.away.on);

    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("ARGV:"));
    let t1 = t0 + 31 * MIN;
    away::user_input(&mut app, t1);
    away::tick(&mut app, t1 + 9 * MIN);
    assert!(!app.away.on, "nine minutes");
    away::tick(&mut app, t1 + 10 * MIN);
    assert!(app.away.on && app.away.auto);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.starts_with("Away mode on by itself: no input for 10 minutes")),
        "{:?}",
        notices(&app)
    );
    assert_eq!(away::status_text(&app).as_deref(), Some(" AWAY (auto) "));
    let s = saved(&app);
    assert!(s.on && s.auto);
    // The same toggle path as AW-1: the running session's settings carry the away keys.
    let path = app.ai.sessions[0]
        .usage_files
        .as_ref()
        .unwrap()
        .settings
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(v["permissions"]["defaultMode"], "dontAsk");
    assert!(v["hooks"]["Stop"].is_array());

    // The user's next key: off again, with the summary.
    away::user_input(&mut app, t1 + 11 * MIN);
    assert!(!app.away.on && !app.away.auto);
    assert_eq!(away::status_text(&app), None);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.starts_with("Away mode off: 0 prompts were refused"))
    );
    assert!(!saved(&app).on);
}

#[test]
fn input_restarts_the_idle_clock_and_the_users_own_away_stays() {
    let (d, mut app) = auto_app();
    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("ARGV:"));
    let t0 = Instant::now();
    away::tick(&mut app, t0);
    away::user_input(&mut app, t0 + 5 * MIN);
    away::tick(&mut app, t0 + 12 * MIN);
    assert!(!app.away.on, "seven minutes since the input");
    away::tick(&mut app, t0 + 15 * MIN);
    assert!(app.away.on);

    // Away mode the user turned on is not ended by a key (USER-9).
    away::set(&mut app, false);
    away::set(&mut app, true);
    assert!(!app.away.auto);
    away::user_input(&mut app, t0 + 16 * MIN);
    assert!(app.away.on);
    assert_eq!(away::status_text(&app).as_deref(), Some(" AWAY "));
}

#[test]
fn auto_away_off_in_the_settings_never_turns_on() {
    let (d, mut app) = auto_app();
    app.settings.ai_auto_away = false;
    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("ARGV:"));
    let t0 = Instant::now();
    away::tick(&mut app, t0);
    away::tick(&mut app, t0 + 600 * MIN);
    assert!(!app.away.on);
}

/// Two windows on one state folder: input in one keeps the other from going away, and auto away
/// that one window turned on is ended by input in the other.
#[test]
fn input_in_another_window_counts_and_ends_auto_away_there_too() {
    let (d, mut a) = auto_app();
    let (mut b, _) = crate::app_tests::test_app(d.path());
    b.ai.state_dir = a.ai.state_dir.clone();
    b.settings.ai_auto_away = true;
    b.settings.ai_auto_away_minutes = 10;
    start(&mut a, &d, 0);
    wait_for(&a, 0, |s| s.contains("ARGV:"));
    let t0 = Instant::now();
    away::tick(&mut a, t0);
    // Window b's key at minute 8 (its mark file is written).
    std::thread::sleep(Duration::from_millis(20));
    away::user_input(&mut b, t0 + 8 * MIN);
    away::tick(&mut a, t0 + 8 * MIN + Duration::from_secs(2));
    away::tick(&mut a, t0 + 12 * MIN);
    assert!(!a.away.on, "b's input counts for a");
    away::tick(&mut a, t0 + 19 * MIN);
    assert!(a.away.on && a.away.auto);
    // b follows the file, shows the auto mark, and its next key ends it for both.
    away::tick(&mut b, t0 + 19 * MIN + Duration::from_secs(2));
    assert!(b.away.on && b.away.auto);
    assert_eq!(away::status_text(&b).as_deref(), Some(" AWAY (auto) "));
    away::user_input(&mut b, t0 + 20 * MIN);
    assert!(!b.away.on);
    away::tick(&mut a, t0 + 20 * MIN + Duration::from_secs(2));
    assert!(!a.away.on);
}

/// Auto away ended in another window is the user at the machine, even before that window's
/// input mark is seen: this window's own stale clock does not turn auto away straight on again.
#[test]
fn auto_away_ended_elsewhere_is_not_turned_on_again_by_a_stale_clock() {
    let (d, mut a) = auto_app();
    start(&mut a, &d, 0);
    wait_for(&a, 0, |s| s.contains("ARGV:"));
    let t0 = Instant::now();
    away::tick(&mut a, t0);
    away::tick(&mut a, t0 + 10 * MIN);
    assert!(a.away.on && a.away.auto);
    // Another window wrote "off" and its mark is not there (yet).
    let file = a.ai.state_dir.as_ref().unwrap().join(away::STATE_FILE);
    std::thread::sleep(Duration::from_millis(20));
    away::write_saved(&file, &away::Saved::default()).unwrap();
    away::tick(&mut a, t0 + 11 * MIN);
    assert!(!a.away.on);
    away::tick(&mut a, t0 + 11 * MIN + Duration::from_secs(2));
    assert!(!a.away.on, "not on again at once");
    away::tick(&mut a, t0 + 21 * MIN + Duration::from_secs(2));
    assert!(a.away.on, "ten more idle minutes");
}

/// Keys in an SSH workspace window count as the user at the machine: it touches the local
/// input mark (and nothing else under the state folder), so a local window with a running
/// session does not go away meanwhile.
#[test]
fn input_in_a_remote_window_counts_as_presence() {
    let (d, mut a) = auto_app();
    let (mut r, _) = crate::app_tests::test_app(d.path());
    r.ai.state_dir = a.ai.state_dir.clone();
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs: std::sync::Arc<dyn vr_fs::WorkspaceFs> =
        std::sync::Arc::new(crate::place_tests::ServerFs(vr_fs::LocalFs::new()));
    r.become_remote(crate::place::RemotePlace::new(remote, fs))
        .expect("the window turns remote");
    start(&mut a, &d, 0);
    wait_for(&a, 0, |s| s.contains("ARGV:"));
    let t0 = Instant::now();
    away::tick(&mut a, t0);
    std::thread::sleep(Duration::from_millis(20));
    away::user_input(&mut r, t0 + 8 * MIN);
    let state = r.ai.state_dir.clone().unwrap();
    assert!(state.join(away::INPUT_MARK).exists());
    assert!(
        !state.join(away::STATE_FILE).exists(),
        "no state file from r"
    );
    away::tick(&mut a, t0 + 8 * MIN + Duration::from_secs(2));
    away::tick(&mut a, t0 + 12 * MIN);
    assert!(!a.away.on, "r's input counts for a");
    away::tick(&mut a, t0 + 19 * MIN);
    assert!(a.away.on && a.away.auto);
    // r's next key ends a's auto away (r has no state file to write "off" in).
    std::thread::sleep(Duration::from_millis(20));
    away::user_input(&mut r, t0 + 20 * MIN);
    away::tick(&mut a, t0 + 20 * MIN + Duration::from_secs(2));
    assert!(!a.away.on);
    assert!(!saved(&a).on);
}

// ---- the screen nudge ---------------------------------------------------------------------------

/// A claude at its idle prompt under a reply that asks the user; each line it gets is kept in
/// `<script>.in` and answered by a new asking reply.
const ASKING_AGENT: &str = r#"#!/bin/sh
stty -echo
n=0
while :; do
  printf '\033[2J\033[H\342\227\217 Built image %s. Should I deploy it to production?\n\n' "$n"
  printf '\342\224\200\342\224\200\342\224\200\342\224\200\n\342\235\257 \n'
  printf '\342\224\200\342\224\200\342\224\200\342\224\200\n  ? for shortcuts\n'
  IFS= read -r line || exit 0
  printf '%s\n' "$line" >> "$0.in"
  n=$((n+1))
done
"#;

fn asking_app() -> (tempfile::TempDir, App, PathBuf) {
    let (d, mut app) = auto_app();
    app.settings.ai_auto_away = false;
    let agent = script(&d.path().join(".bin"), "claude", ASKING_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, false);
    (d, app, PathBuf::from(format!("{}.in", agent.display())))
}

/// Passes on a clock that runs 2.5 s per pass (the gaps and the idle check see time pass) until
/// `done` holds or the wait is over.
fn run_until(app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + WAIT * 2;
    let mut now = Instant::now();
    while !done(app) && Instant::now() < deadline {
        now += Duration::from_millis(2500);
        pass(app, now);
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[test]
fn a_session_without_the_stop_hook_gets_the_nudge_within_the_cap() {
    let (d, mut app, input) = asking_app();
    // Started before away: claude never read the Stop hook, so the screen carries the rule.
    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("for shortcuts"));
    away::set(&mut app, true);
    run_until(&mut app, |a| a.away.passed >= 1);
    let got = std::fs::read_to_string(&input).unwrap_or_default();
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(lines, vec![crate::ai::away_stop::NUDGE_STOP; 3], "{got}");
    assert_eq!((app.away.stopped, app.away.passed), (3, 1));
    let s = saved(&app);
    assert_eq!((s.stopped, s.passed), (3, 1));
    let said = notices(&app);
    assert_eq!(
        said.iter()
            .filter(|n| n.starts_with("Away mode: claude ended its turn with a question"))
            .count(),
        1,
        "{said:?}"
    );
    assert!(
        said.iter().any(|n| n
            .starts_with("Away mode: an AI session kept asking after 3 nudges within 10 minutes")),
        "{said:?}"
    );
    // Nothing more is typed for the turn let through.
    let before = std::fs::read(&input).unwrap();
    passes(&mut app, 6);
    assert_eq!(std::fs::read(&input).unwrap(), before);
    // The user returns: the summary carries both counts.
    away::set(&mut app, false);
    assert!(
        notices(&app).iter().any(|n| n.contains(
            "; 3 turns that ended with a question to you were sent on; 1 questions were let \
             through after the loop cap"
        )),
        "{:?}",
        notices(&app)
    );
}

#[test]
fn a_session_with_the_stop_hook_is_not_nudged_on_screen() {
    let (d, mut app, input) = asking_app();
    away::set(&mut app, true);
    // Started away: claude read the Stop hook at its start; the hook handles its questions.
    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("for shortcuts"));
    passes(&mut app, 8);
    assert!(std::fs::read(&input).unwrap_or_default().is_empty());
    assert_eq!(app.away.stopped, 0);
}

#[test]
fn without_away_a_question_is_left_to_the_user() {
    let (d, mut app, input) = asking_app();
    start(&mut app, &d, 0);
    wait_for(&app, 0, |s| s.contains("for shortcuts"));
    passes(&mut app, 8);
    assert!(std::fs::read(&input).unwrap_or_default().is_empty());
}

/// `n` passes on a clock that starts an hour ahead (past the loop cap's window) and runs
/// 2.5 s per pass.
fn passes(app: &mut App, n: u32) {
    let mut now = Instant::now() + 60 * MIN;
    for _ in 0..n {
        now += Duration::from_millis(2500);
        pass(app, now);
        std::thread::sleep(Duration::from_millis(30));
    }
}
