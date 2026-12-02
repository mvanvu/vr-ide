//! Away mode and the ai-dev-team commands (AW-4, D187, D195): vr-ide types
//! `/ai-dev-team:hangs-up` and `/ai-dev-team:iam-back` into its local team sessions at their idle
//! prompt, the user's own typed commands toggle away mode, and `/ai-dev-team:update` runs
//! vr-ide's plugin update. Fake claude scripts, fake PTYs, temp state and a local plugin origin
//! only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::ai::away;
use crate::ai::away_team::{self, Book, Cmd, Facts, Wait};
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
/// claude's rule above and under its input box.
const RULE: &str = "\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200";
/// The AskUserQuestion widget, as printf text.
const WIDGET: &str = " Which approach should we take?\\n\\n \\342\\235\\257 1. Small patch\\n   \
    2. Rewrite\\n   3. Type something.\\n\\n Enter to select \\302\\267 Esc to cancel\\n";
/// claude's idle footer.
const SHORTCUTS: &str = "? for shortcuts";
/// A footer row an idle claude shows while a background agent runs (not on the idle allow-list).
const PILL: &str = "1 background task \\302\\267 \\342\\206\\223 to view";
/// A reply drawn without claude's input box (the turn-over test cannot see its end).
const NO_BOX: &str = "\\342\\227\\217 Done, still drawing\\n";
/// Two claude conversation ids.
const ID_A: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
const ID_B: &str = "1f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";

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
    format!(
        "#!/bin/sh\nprintf '{above}\\n{RULE}\\n\\342\\235\\257 {input}\\n{RULE}\\n  ? for shortcuts\\n'\n\
         stty raw -echo\nexec cat >> \"$0.in\"\n"
    )
}

/// The shell line that clears the screen and draws claude's input box with `footer` under it.
fn redraw(footer: &str) -> String {
    format!("printf '\\033[2J\\033[H\\n{RULE}\\n\\342\\235\\257 \\n{RULE}\\n  {footer}\\n'")
}

/// A claude that runs a turn for each line it gets: the line goes to `<script>.in` (with `\r`),
/// then it draws its input box again with `footer` under it, or `first` (a widget, a reply
/// without the box) after the first line. It starts at the idle box with `? for shortcuts`.
fn turn_agent(first: &str, footer: &str) -> String {
    let (start, after) = (redraw(SHORTCUTS), redraw(footer));
    format!(
        "#!/bin/sh\nstty -echo\n{start}\nn=0\nwhile IFS= read -r line; do\n\
         printf '%s\\r' \"$line\" >> \"$0.in\"\nn=$((n+1))\n\
         if [ $n -eq 1 ] && [ -n '{first}' ]; then printf '\\033[2J\\033[H{first}'; else {after}; fi\n\
         done\n"
    )
}

/// Starts a claude session on the agent above (its own script folder `sub`), marks whether
/// its run is a team run, and returns the file of its input.
fn start_agent(
    app: &mut App,
    d: &tempfile::TempDir,
    sub: &str,
    above: &str,
    input: &str,
    team: bool,
) -> PathBuf {
    start_script(app, d, sub, &agent_text(above, input), team)
}

/// [`start_agent`] on the script `text`.
fn start_script(
    app: &mut App,
    d: &tempfile::TempDir,
    sub: &str,
    text: &str,
    team: bool,
) -> PathBuf {
    let dir = d.path().join(".bin").join(sub);
    std::fs::create_dir_all(&dir).unwrap();
    let agent = script(&dir, "claude", text);
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(app, &t, None, StartMode::New, &canonical(d), None).unwrap();
    let i = app.ai.sessions.len() - 1;
    wait_for(app, i, |s| s.contains("for shortcuts"));
    app.ai.sessions[i]
        .usage_files
        .as_mut()
        .expect("settings file")
        .team_run = team;
    PathBuf::from(format!("{}.in", agent.display()))
}

fn set_id(app: &mut App, i: usize, id: &str) {
    app.ai.sessions[i]
        .usage
        .get_or_insert_with(Default::default)
        .session_id = Some(id.to_string());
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
    assert!(away_team::is_update("/update"));
    assert!(!away_team::is_update("/ai-dev-team:update now"));
    assert!(!away_team::is_update("/updates"));
}

/// Only a team start ("AI: Start Team", `/team`) is told about away mode; an ordinary tab that
/// loads the plugin is not.
#[test]
fn only_team_starts_are_told() {
    use crate::ai::spawn::Kind;
    let dir = Path::new("/state/team/snap/abc");
    assert!(away_team::hears(Kind::Team { plugin_dir: dir }));
    assert!(!away_team::hears(Kind::Plugin { plugin_dir: dir }));
    assert!(!away_team::hears(Kind::Ordinary));
}

/// Each guard holds the command on its own; with none and an idle prompt it may be typed.
#[test]
fn each_ready_guard_holds_the_command() {
    let idle = Facts {
        idle: true,
        ..Facts::default()
    };
    assert_eq!(away_team::wait(&idle), None);
    for (f, want) in [
        (
            Facts {
                switching: true,
                ..idle
            },
            Wait::Switch,
        ),
        (
            Facts {
                restarting: true,
                ..idle
            },
            Wait::Restart,
        ),
        (
            Facts {
                fallback: true,
                ..idle
            },
            Wait::Fallback,
        ),
        (
            Facts {
                clearing: true,
                ..idle
            },
            Wait::Clearing,
        ),
        (
            Facts {
                asked: true,
                ..idle
            },
            Wait::Asked,
        ),
        (
            Facts {
                typed: true,
                ..idle
            },
            Wait::Typed,
        ),
        (Facts::default(), Wait::NotIdle),
    ] {
        assert_eq!(away_team::wait(&f), Some(want), "{f:?}");
    }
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
    b.typed(1, Cmd::HangsUp, None);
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
    b.typed(1, Cmd::IamBack, None);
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
    b.user_typed(4, true, None);
    assert_eq!(b.want(4), None);
    b.follow(false);
    assert_eq!(b.want(4), Some(Cmd::IamBack));
    b.user_typed(4, false, None);
    assert_eq!(b.want(4), None);
}

/// The told state belongs to one claude conversation: a new one while away is told again,
/// while back the tab is forgotten (nothing to take back); an id learned late is kept.
#[test]
fn the_book_follows_the_session_id() {
    let mut b = Book::default();
    b.follow(true);
    b.track(1, true);
    b.typed(1, Cmd::HangsUp, Some("a"));
    b.seen_id(1, Some("a"));
    b.seen_id(1, None);
    assert_eq!(b.want(1), None, "same conversation");
    b.seen_id(1, Some("b"));
    assert_eq!(
        b.want(1),
        Some(Cmd::HangsUp),
        "a new conversation while away"
    );
    b.typed(1, Cmd::HangsUp, Some("b"));
    b.follow(false);
    assert_eq!(b.want(1), Some(Cmd::IamBack));
    b.seen_id(1, Some("c"));
    assert_eq!(b.want(1), None, "while back: forgotten, no iam-back");
    b.track(1, false);
    assert_eq!(b.want(1), None);
    // Told before its id was known: the first id seen is taken as its own.
    b.follow(true);
    b.track(2, true);
    b.user_typed(2, true, None);
    b.seen_id(2, Some("x"));
    assert_eq!(b.want(2), None);
    b.seen_id(2, Some("y"));
    assert_eq!(b.want(2), Some(Cmd::HangsUp));
    // Away on by any path ends a typed hang-up's wait.
    assert_eq!(b.pending(), None);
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

/// A tab that is no team run (an ordinary tab, with or without the plugin) gets nothing.
#[test]
fn an_ordinary_tab_is_left_alone() {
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

/// A user key in the tab within `auto_clear::IDLE` holds the command (it would be mixed into
/// what the user types); once the tab is quiet that long it is typed.
#[test]
fn a_recent_key_in_the_tab_holds_iam_back() {
    let (d, mut app) = team_app();
    let a = start_agent(&mut app, &d, "a", "", "", true);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), HANGS_UP);
    // The user's first key on return, in the same pass as away going off.
    let serial = app.ai.sessions[0].serial;
    app.ai.auto_clear.typed(serial, clock);
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), HANGS_UP, "nothing typed into the user's typing");
    drive(&mut app, &mut clock, 16);
    assert_eq!(got(&a), format!("{HANGS_UP}{IAM_BACK}"));
}

/// A restart planned for the session (a removed workspace root) holds the command.
#[test]
fn a_planned_restart_holds_hangs_up() {
    let (d, mut app) = team_app();
    let a = start_agent(&mut app, &d, "a", "", "", true);
    let serial = app.ai.sessions[0].serial;
    away::plan_roots_restart(&mut app, serial);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), "");
}

/// A new conversation in the tab (`/clear`, a new run) while away is not in hang-up mode: it
/// is told again; the iam-back then goes to it.
#[test]
fn a_new_conversation_while_away_is_told_again() {
    let (d, mut app) = team_app();
    let a = start_agent(&mut app, &d, "a", "", "", true);
    set_id(&mut app, 0, ID_A);
    let mut clock = Instant::now();
    away::set(&mut app, true);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), HANGS_UP);
    drive(&mut app, &mut clock, 6);
    assert_eq!(got(&a), HANGS_UP, "same conversation: once");
    set_id(&mut app, 0, ID_B);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), format!("{HANGS_UP}{HANGS_UP}"));
    away::set(&mut app, false);
    drive(&mut app, &mut clock, 8);
    assert_eq!(got(&a), format!("{HANGS_UP}{HANGS_UP}{IAM_BACK}"));
}

/// D195: a typed `/hangs-up` leaves away off while its hand-off turn asks the user (no Esc, no
/// nudge on the question widget); away goes on once that session is idle again, and the tab is
/// not told again.
#[test]
fn a_typed_hangs_up_waits_for_the_hand_off_turn() {
    let (d, mut app) = team_app();
    let mine = start_script(&mut app, &d, "mine", &turn_agent(WIDGET, SHORTCUTS), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    assert!(!app.away.on, "pending on the hand-off turn");
    assert_eq!(app.away.team.pending(), Some(app.ai.sessions[0].serial));
    wait_for(&app, 0, |s| s.contains("Type something."));
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 6);
    assert!(!app.away.on, "the question round is the user's");
    assert_eq!(got(&mine), "/hangs-up\r", "no Esc, no nudge");
    // The user answers; the turn ends at the idle prompt.
    let _ = app.ai.sessions[0].tab.write(b"1\r");
    wait_for(&app, 0, |s| !s.contains("Type something."));
    drive(&mut app, &mut clock, 4);
    assert!(app.away.on, "on once the hand-off turn ended");
    drive(&mut app, &mut clock, 8);
    assert_eq!(
        got(&mine),
        "/hangs-up\r1\r",
        "told already: nothing typed back"
    );
}

/// D195 amended: the hand-off turn's end is judged without the footer, so a background agent's
/// pill under the input box after the turn does not keep away off.
#[test]
fn a_footer_pill_after_the_hand_off_turn_still_turns_away_on() {
    let (d, mut app) = team_app();
    start_script(&mut app, &d, "mine", &turn_agent("", PILL), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    assert!(!app.away.on);
    wait_for(&app, 0, |s| s.contains("background task"));
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 4);
    assert!(app.away.on, "the turn is over though the footer shows a pill");
}

/// An open dialog keeps a typed hang-up pending, also past [`away_team::PENDING_MAX`].
#[test]
fn an_open_dialog_keeps_the_typed_hang_up_pending_past_the_timer() {
    let (d, mut app) = team_app();
    start_script(&mut app, &d, "mine", &turn_agent(WIDGET, SHORTCUTS), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    wait_for(&app, 0, |s| s.contains("Type something."));
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 2);
    clock += away_team::PENDING_MAX;
    drive(&mut app, &mut clock, 2);
    assert!(!app.away.on, "the question waits for the user");
    assert!(app.away.team.pending().is_some());
}

/// A turn whose end the screen test cannot see (no input box drawn) still turns away on
/// [`away_team::PENDING_MAX`] after the line, once there was output and no dialog is open.
#[test]
fn the_typed_hang_up_turns_away_on_by_the_timer() {
    let (d, mut app) = team_app();
    start_script(&mut app, &d, "mine", &turn_agent(NO_BOX, SHORTCUTS), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    wait_for(&app, 0, |s| s.contains("still drawing"));
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 4);
    assert!(!app.away.on, "no input box: not judged over yet");
    clock += away_team::PENDING_MAX;
    drive(&mut app, &mut clock, 2);
    assert!(app.away.on, "on by the timer");
}

/// D198: past [`away_team::PENDING_MAX`] a turn still running (`esc to interrupt`, as between
/// two questions of the hand-off round) keeps the typed hang-up pending: the next question
/// must not meet a refusal.
#[test]
fn a_running_turn_keeps_the_typed_hang_up_pending_past_the_timer() {
    let (d, mut app) = team_app();
    let working = format!("{WORKING}\\n");
    start_script(&mut app, &d, "mine", &turn_agent(&working, SHORTCUTS), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    wait_for(&app, 0, |s| s.contains("esc to interrupt"));
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 2);
    clock += away_team::PENDING_MAX;
    drive(&mut app, &mut clock, 2);
    assert!(!app.away.on, "the hand-off turn still runs");
    assert!(app.away.team.pending().is_some());
}

/// The user's own `/hangs-up` and `/ai-dev-team:iam-back` toggle away mode (the first after its
/// turn); the line still goes to claude, and that tab is not told again by vr-ide.
#[test]
fn the_typed_commands_toggle_away_and_are_not_echoed() {
    let (d, mut app) = team_app();
    let mine = start_script(&mut app, &d, "mine", &turn_agent("", SHORTCUTS), true);
    let other = start_script(&mut app, &d, "other", &turn_agent("", SHORTCUTS), true);
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    assert!(!app.away.on, "pending on the hand-off turn");
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 4);
    assert!(app.away.on, "the turn ended");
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

/// Enter while a team tab's input box shows `/ai-dev-team:update` (or `/update`; recalled from
/// history counts too) runs vr-ide's update instead: the line is cleared (ctrl+e, ctrl+u) and
/// Enter never reaches claude. A tab that is no team run, or whose box does not show the line
/// (only vr-ide's key buffer has it), gets the Enter.
#[test]
fn a_typed_update_runs_the_command_instead_of_being_sent() {
    let (d, mut app) = team_app();
    let team = start_agent(&mut app, &d, "team", "", "/ai-dev-team:update", true);
    let short_form = start_agent(&mut app, &d, "short", "", "/update", true);
    let plain = start_agent(&mut app, &d, "plain", "", "/ai-dev-team:update", false);
    let blank = start_agent(&mut app, &d, "blank", "", "", true);
    install(&mut app);
    focus(&mut app, 0);
    press(&mut app, KeyCode::Enter);
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert!(n.contains('→'), "{n}");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(got(&team), "\u{5}\u{15}");
    app.notices.clear();
    focus(&mut app, 1);
    press(&mut app, KeyCode::Enter);
    let n = notice_until(&mut app, |n| n.starts_with("ai-dev-team:"));
    assert!(n.ends_with("is the newest"), "{n}");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(got(&short_form), "\u{5}\u{15}");
    focus(&mut app, 2);
    press(&mut app, KeyCode::Enter);
    focus(&mut app, 3);
    type_line(&mut app, "/ai-dev-team:update");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(got(&plain), "\r");
    assert_eq!(got(&blank), "/ai-dev-team:update\r");
}
