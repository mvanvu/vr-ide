//! The ai-dev-team commands in vr-ide (AW-4, AW-5; D202, D203): "AI: Hang Up (ai-dev-team)" and
//! "AI: I'm Back (ai-dev-team)" only type the plugin's command and Enter into the active claude
//! tab; vr-ide has no away mode of its own, so nothing types into a session by itself and a typed
//! `/hangs-up` is an ordinary line; `/ai-dev-team:update` runs vr-ide's plugin update. Fake
//! claude scripts, fake PTYs, temp state and a local plugin origin only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::ai::plugin_src::Update;
use crate::ai::spawn::StartMode;
use crate::ai::team_cmds::{self, Cmd, Refused};
use crate::ai_tests::{CHECK_WAIT, ai_app, canonical, pass, press, script, tool, wait_for};
use crate::app::App;
use crate::commands::CmdArgs;
use crate::i18n::Lang;

const HANGS_UP: &str = "/ai-dev-team:hangs-up\r";
const IAM_BACK: &str = "/ai-dev-team:iam-back\r";
/// claude's rule above and under its input box.
const RULE: &str = "\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200";
/// The AskUserQuestion widget, as printf text.
const WIDGET: &str = " Which approach should we take?\\n\\n \\342\\235\\257 1. Small patch\\n   \
    2. Rewrite\\n   3. Type something.\\n\\n Enter to select \\302\\267 Esc to cancel\\n";

/// An app with a private state folder and a stand-in statusLine helper.
fn team_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    // The production check wants 0700; the machine's umask must not decide it.
    std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    app.ai.state_dir = Some(state);
    app.ai.usage_exe = Some(script(
        &d.path().join(".bin"),
        "helper",
        "#!/bin/sh\nexit 0\n",
    ));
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
    start_script(
        app,
        d,
        sub,
        "claude",
        &agent_text(above, input),
        team,
        "for shortcuts",
    )
}

/// Starts the script `text` as the tool `name` (its own script folder `sub`), waits until its
/// screen shows `shown`, marks whether its run is a team run, and returns the file of its input.
fn start_script(
    app: &mut App,
    d: &tempfile::TempDir,
    sub: &str,
    name: &str,
    text: &str,
    team: bool,
    shown: &str,
) -> PathBuf {
    let dir = d.path().join(".bin").join(sub);
    std::fs::create_dir_all(&dir).unwrap();
    let agent = script(&dir, "claude", text);
    app.settings.ai_tools[0] = tool(name, &agent, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(app, &t, None, StartMode::New, &canonical(d), None).unwrap();
    let i = app.ai.sessions.len() - 1;
    wait_for(app, i, |s| s.contains(shown));
    if let Some(f) = app.ai.sessions[i].usage_files.as_mut() {
        f.team_run = team;
    }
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

/// What the fake program got, once it stopped growing (or the wait is over).
fn got(p: &Path) -> String {
    let read = || String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned();
    let mut last = read();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        let now = read();
        if now == last {
            break;
        }
        last = now;
    }
    last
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

/// The fake program got `want` (polled up to the check wait: the PTY delivers it a little later).
fn got_eventually(p: &Path, want: &str) -> String {
    let deadline = Instant::now() + CHECK_WAIT;
    loop {
        let now = got(p);
        if now == want || Instant::now() > deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---- the shortcuts -----------------------------------------------------------------------------

/// Each command types exactly its plugin line and Enter into the active claude tab, an
/// ordinary tab or a team run alike; the other tab gets nothing. `/team hangs-up` and
/// `/team iam-back` do the same.
#[test]
fn each_shortcut_types_exactly_its_line_into_the_active_claude_tab() {
    let (d, mut app) = team_app();
    let plain = start_agent(&mut app, &d, "plain", "", "", false);
    let team = start_agent(&mut app, &d, "team", "", "", true);
    focus(&mut app, 0);
    assert!(app.run_command(team_cmds::HANGS_UP_COMMAND, CmdArgs::None));
    assert_eq!(got_eventually(&plain, HANGS_UP), HANGS_UP);
    assert!(app.run_command(team_cmds::IAM_BACK_COMMAND, CmdArgs::None));
    let both = format!("{HANGS_UP}{IAM_BACK}");
    assert_eq!(got_eventually(&plain, &both), both);
    assert_eq!(got(&team), "", "not the active tab");
    focus(&mut app, 1);
    for (line, want) in [
        ("/team hangs-up", HANGS_UP),
        ("/team iam-back", both.as_str()),
    ] {
        let (c, arg) = crate::commands::slash::parse(Lang::En, line).unwrap();
        (c.run)(&mut app, &arg).unwrap();
        assert_eq!(got_eventually(&team, want), want, "{line}");
    }
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
    assert_eq!(got(&plain), both, "the first tab got nothing more");
}

/// No active claude session on this machine (no session, another tool, an SSH workspace's
/// session): one notice each, nothing typed.
#[test]
fn a_tab_that_is_no_local_claude_session_gets_a_notice_and_nothing() {
    let (d, mut app) = team_app();
    let not_claude = |app: &App| {
        notices(app)
            .iter()
            .filter(|n| n.contains("is not a running claude session on this machine"))
            .count()
    };
    assert!(app.run_command(team_cmds::HANGS_UP_COMMAND, CmdArgs::None));
    assert_eq!(not_claude(&app), 1, "no session: {:?}", notices(&app));
    let titled = |n: &String| n.starts_with("AI: Hang Up (ai-dev-team): ");
    assert!(notices(&app).iter().any(titled), "{:?}", notices(&app));
    let other = start_script(
        &mut app,
        &d,
        "other",
        "aider",
        &agent_text("", ""),
        false,
        "for shortcuts",
    );
    focus(&mut app, 0);
    assert_eq!(team_cmds::check(&app), Err(Refused::NotClaude));
    assert!(app.run_command(team_cmds::IAM_BACK_COMMAND, CmdArgs::None));
    assert_eq!(not_claude(&app), 2, "{:?}", notices(&app));
    let remote = start_agent(&mut app, &d, "remote", "", "", true);
    let server = app.places.test_add("devbox");
    let _guards = app.places.test_set_live(server);
    app.ai.sessions[1].tab.set_place(server);
    focus(&mut app, 1);
    assert_eq!(team_cmds::check(&app), Err(Refused::NotClaude));
    assert!(!team_cmds::send(&mut app, Cmd::HangsUp));
    assert_eq!(not_claude(&app), 3, "{:?}", notices(&app));
    assert_eq!(got(&other), "");
    assert_eq!(got(&remote), "");
}

/// A draft in claude's input line is never typed over, and a dialog on screen (the line would
/// answer it) gets nothing either: one notice each.
#[test]
fn a_draft_or_a_dialog_gets_a_notice_and_nothing() {
    let (d, mut app) = team_app();
    let draft = start_agent(&mut app, &d, "draft", "", "half typed", false);
    focus(&mut app, 0);
    assert_eq!(team_cmds::check(&app), Err(Refused::Draft));
    assert!(app.run_command(team_cmds::HANGS_UP_COMMAND, CmdArgs::None));
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.contains("input line holds a draft")),
        "{:?}",
        notices(&app)
    );
    let widget = format!("#!/bin/sh\nprintf '{WIDGET}'\nstty raw -echo\nexec cat >> \"$0.in\"\n");
    let dialog = start_script(
        &mut app,
        &d,
        "dialog",
        "claude",
        &widget,
        false,
        "Type something.",
    );
    focus(&mut app, 1);
    assert_eq!(team_cmds::check(&app), Err(Refused::NoInput));
    assert!(app.run_command(team_cmds::IAM_BACK_COMMAND, CmdArgs::None));
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.contains("input line is not on screen")),
        "{:?}",
        notices(&app)
    );
    // A draft whose first line is empty: its text goes on below the prompt row, so the box is
    // not empty and nothing is typed into it.
    let multi = start_agent(&mut app, &d, "multi", "", "\\n  fix the login test", false);
    focus(&mut app, 2);
    assert_eq!(team_cmds::check(&app), Err(Refused::Draft));
    assert!(app.run_command(team_cmds::HANGS_UP_COMMAND, CmdArgs::None));
    assert_eq!(got(&draft), "");
    assert_eq!(got(&dialog), "");
    assert_eq!(got(&multi), "");
}

/// vr-ide has no away mode: `/hangs-up` or `/ai-dev-team:iam-back` typed into a tab goes to
/// claude like any other line, with no notice and nothing typed into another tab; and with
/// idle team sessions and minutes of loop passes nothing is ever typed into a session by itself.
#[test]
fn typed_plugin_lines_are_ordinary_and_nothing_types_by_itself() {
    let (d, mut app) = team_app();
    let mine = start_agent(&mut app, &d, "mine", "", "", true);
    let other = start_agent(&mut app, &d, "other", "", "", true);
    let mut clock = Instant::now();
    drive(&mut app, &mut clock, 30);
    assert_eq!(got(&mine), "");
    assert_eq!(got(&other), "");
    focus(&mut app, 0);
    type_line(&mut app, "/hangs-up");
    assert_eq!(got_eventually(&mine, "/hangs-up\r"), "/hangs-up\r");
    drive(&mut app, &mut clock, 30);
    type_line(&mut app, "/ai-dev-team:iam-back");
    let want = format!("/hangs-up\r{IAM_BACK}");
    assert_eq!(got_eventually(&mine, &want), want);
    drive(&mut app, &mut clock, 30);
    assert_eq!(got(&mine), want, "nothing typed back");
    assert_eq!(got(&other), "", "nothing told to the other tab");
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
}

/// D203: vr-ide's own away mode is gone: no module, command, setting, hook, status mark or
/// catalog text of it is left in the crate; the old hook flags only exit (a claude run an older
/// vr-ide started may still call them).
#[test]
fn no_away_mode_is_left_in_vr_ide() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for gone in ["ai/away.rs", "ai/away_stop.rs", "ai/away_team.rs"] {
        assert!(!src.join(gone).exists(), "{gone}");
    }
    assert!(!src.join("../tests/away_hook.rs").exists());
    let mut files = Vec::new();
    let mut dirs = vec![src.clone()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs" || x == "toml") {
                files.push(p);
            }
        }
    }
    let me = file!().rsplit('/').next().unwrap();
    for f in files {
        if f.ends_with(me) {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        let mut words = vec![
            "ai::away",
            "mod away",
            "app.away",
            "\"ai.away\"",
            "ai_auto_away",
            "[away]",
            "[away_place]",
        ];
        if !f.ends_with("cli.rs") {
            words.push("--ai-away");
        }
        for w in words {
            assert!(!text.contains(w), "{} names {w}", f.display());
        }
    }
    let commands = crate::commands::registry::all_commands();
    assert!(commands.iter().all(|c| c.name != "ai.away"));
    for name in [team_cmds::HANGS_UP_COMMAND, team_cmds::IAM_BACK_COMMAND] {
        assert!(commands.iter().any(|c| c.name == name), "{name}");
    }
    assert!(
        crate::i18n::keys(Lang::En)
            .iter()
            .all(|k| !k.starts_with("away.")
                && !k.starts_with("away_place.")
                && *k != "away_team.remote")
    );
    let os = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    assert!(crate::cli::retired_hook(&os(&[
        "--ai-away-hook",
        "/s/ai-away"
    ])));
    assert!(crate::cli::retired_hook(&os(&[
        "--ai-away-stop-hook",
        "/s/ai-away"
    ])));
    assert!(!crate::cli::retired_hook(&os(&["--ai-away-hook", "rel"])));
    assert!(!crate::cli::retired_hook(&os(&["--ai-away-hook"])));
}

/// The update line is read from whole lines only; only a team start hears it as vr-ide's.
#[test]
fn the_update_line_and_team_starts() {
    use crate::ai::spawn::Kind;
    assert!(team_cmds::is_update("/ai-dev-team:update"));
    assert!(team_cmds::is_update(" /ai-dev-team:update "));
    assert!(team_cmds::is_update("/update"));
    assert!(!team_cmds::is_update("/ai-dev-team:update now"));
    assert!(!team_cmds::is_update("/updates"));
    let dir = Path::new("/state/team/snap/abc");
    assert!(team_cmds::hears(Kind::Team { plugin_dir: dir }));
    assert!(!team_cmds::hears(Kind::Plugin { plugin_dir: dir }));
    assert!(!team_cmds::hears(Kind::Ordinary));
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
