//! Away mode (AW-1): the toggle and its phrases, the state file, the settings JSON, the hook's
//! answer, dialog detection and the screen fallback. Fake claude scripts and fake PTYs only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ai::away::{self, Dialog, Send, Step, Watch};
use crate::ai::spawn::StartMode;
use crate::ai_tests::{WAIT, ai_app, canonical, pass, script, tool, wait_for};
use crate::app::App;
use crate::commands::CmdArgs;
use crate::places::SshState;

/// An app on a temp project with a private state folder and a stand-in statusLine helper.
fn away_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    let helper = script(&d.path().join(".bin"), "helper", "#!/bin/sh\nexit 0\n");
    app.ai.usage_exe = Some(helper);
    (d, app)
}

fn state_file(app: &App) -> PathBuf {
    app.ai.state_dir.as_ref().unwrap().join(away::STATE_FILE)
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn settings_of(app: &App, i: usize) -> (PathBuf, Value) {
    let path = app.ai.sessions[i]
        .usage_files
        .as_ref()
        .expect("settings file")
        .settings
        .clone();
    let v = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    (path, v)
}

fn start(app: &mut App, d: &tempfile::TempDir, t: &vr_config::AiTool) {
    crate::ai::spawn_session(app, t, None, StartMode::New, &canonical(d), None).unwrap();
}

// ---- phrases and the toggle --------------------------------------------------------------------

#[test]
fn phrases_turn_away_on_and_off_whatever_the_case_and_marks() {
    for on in [
        "treo máy",
        "TREO MÁY",
        "Treo may",
        "  treo  máy!  ",
        "Treo máy.",
        // Marks typed as combining characters.
        "treo ma\u{301}y",
    ] {
        assert_eq!(away::phrase(on), Some(true), "{on}");
    }
    for off in [
        "ngưng treo máy",
        "Ngừng treo máy",
        "NGUNG TREO MAY",
        "tôi quay lại",
        "Tôi quay lại!",
        "tôi ở máy",
        "TOI O MAY",
    ] {
        assert_eq!(away::phrase(off), Some(false), "{off}");
    }
    // Only the whole line counts, never a phrase inside a longer one.
    for none in [
        "",
        "treo",
        "máy treo",
        "treomay",
        "hello there",
        "quay lại",
        "đừng treo máy",
        "máy bị treo",
        "làm treo máy",
        "ok, treo máy nhé",
        "tôi quay lại rồi",
        "sao ngưng treo máy vậy",
    ] {
        assert_eq!(away::phrase(none), None, "{none}");
    }
    assert_eq!(away::fold("Đường  Tôi-Ở"), "duong toi o");
}

#[test]
fn typed_lines_toggle_away_and_the_state_survives_a_restart() {
    let (d, mut app) = away_app();
    assert!(!away::is_on(&mut app));
    // Backspace and an arrow key are applied like the input box does.
    away::typed(&mut app, "treo mXX\u{7f}\u{7f}\u{1b}[Dáy".as_bytes());
    assert!(!app.away.on, "no line ended yet");
    away::typed(&mut app, b"\r");
    assert!(app.away.on);
    assert!(
        notices(&app)[0].starts_with("Away mode on"),
        "{:?}",
        notices(&app)
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(state_file(&app)).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"on": true, "denied": 0, "stopped": 0, "passed": 0, "auto": false})
    );
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        std::fs::metadata(state_file(&app)).unwrap().mode() & 0o777,
        0o600
    );
    // Anything else the user writes keeps away on (USER-9).
    away::typed(&mut app, "sửa lỗi này giúp tôi\r".as_bytes());
    assert!(app.away.on);

    // A restart: a new vr-ide on the same state folder is away.
    let (mut again, _) = crate::app_tests::test_app(d.path());
    again.ai.state_dir = app.ai.state_dir.clone();
    assert!(away::is_on(&mut again));

    away::typed(&mut app, "tôi quay lại\r".as_bytes());
    assert!(!app.away.on);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n == "Away mode off: 0 prompts were refused while you were away"),
        "{:?}",
        notices(&app)
    );
    // The other window follows the file at its next sync.
    pass(&mut again, Instant::now());
    assert!(!again.away.on);
}

#[test]
fn the_command_toggles_and_the_status_bar_shows_it() {
    let (_d, mut app) = away_app();
    assert_eq!(away::status_text(&app), None);
    app.run_command("ai.away", CmdArgs::None);
    assert!(app.away.on);
    assert_eq!(away::status_text(&app).as_deref(), Some(" AWAY "));
    app.run_command("ai.away", CmdArgs::None);
    assert!(!app.away.on);
    assert_eq!(away::status_text(&app), None);
}

#[test]
fn the_phrase_typed_into_an_ai_tab_turns_away_on() {
    let (d, mut app) = away_app();
    let t = app.settings.ai_tools[1].clone();
    start(&mut app, &d, &t);
    wait_for(&app, 0, |s| s.contains("ARGV:"));
    app.ai.visible = true;
    app.ai.active = 0;
    app.focus = crate::app::Focus::Ai;
    crate::ai::paste(&mut app, "làm treo máy");
    crate::ai_tests::press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(!app.away.on, "a longer line is not the phrase");
    crate::ai::paste(&mut app, "Treo máy.");
    crate::ai_tests::press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(app.away.on);
    crate::ai::paste(&mut app, "tôi ở máy");
    crate::ai_tests::press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(!app.away.on);
}

// ---- settings and the hook ---------------------------------------------------------------------

#[test]
fn the_settings_carry_dont_ask_and_the_hook_only_while_away() {
    let base = json!({
        "statusLine": {"type": "command", "command": "'/x/vr-ide' --ai-statusline '/s/r'"},
        "permissions": {"allow": ["mcp__vr-ide-team__*"]},
    });
    let cmd = "'/x/vr-ide' --ai-away-hook '/s/ai-away'";
    let stop = "'/x/vr-ide' --ai-away-stop-hook '/s/ai-away'";
    let hooks = Some((cmd, stop));
    let on = away::edit_settings(&base, hooks).expect("changed");
    assert_eq!(on["permissions"]["defaultMode"], "dontAsk");
    assert_eq!(on["permissions"]["allow"], base["permissions"]["allow"]);
    assert_eq!(on["statusLine"], base["statusLine"]);
    assert_eq!(
        on["hooks"]["PreToolUse"],
        json!([{"matcher": "AskUserQuestion|ExitPlanMode",
                "hooks": [{"type": "command", "command": cmd}]}])
    );
    // AW-2: the Stop hook, no matcher (claude runs Stop hooks at every end of turn).
    assert_eq!(
        on["hooks"]["Stop"],
        json!([{"hooks": [{"type": "command", "command": stop}]}])
    );
    assert_eq!(away::edit_settings(&on, hooks), None, "already away");
    let off = away::edit_settings(&on, None).expect("changed");
    assert_eq!(off, base);
    assert_eq!(away::edit_settings(&base, None), None);
    // A plain session's settings (no allow list) come back to the statusLine alone.
    let plain = json!({"statusLine": base["statusLine"].clone()});
    let back = away::edit_settings(&away::edit_settings(&plain, hooks).unwrap(), None);
    assert_eq!(back, Some(plain));
    // Another Stop hook in the file (not ours) is kept on and off.
    let theirs = json!({"hooks": [{"type": "command", "command": "/usr/bin/true"}]});
    let mut with_other = base.clone();
    with_other["hooks"] = json!({"Stop": [theirs.clone()]});
    let on = away::edit_settings(&with_other, hooks).unwrap();
    assert_eq!(on["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(away::edit_settings(&on, None).unwrap(), with_other);
}

#[test]
fn new_and_running_sessions_get_the_away_settings_and_lose_them_again() {
    let (d, mut app) = away_app();
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    let (_, before) = settings_of(&app, 0);
    assert!(before.get("permissions").is_none() && before.get("hooks").is_none());

    away::set(&mut app, true);
    // The running session's file is rewritten in place.
    let (path, running) = settings_of(&app, 0);
    assert_eq!(running["permissions"]["defaultMode"], "dontAsk");
    let state = state_file(&app);
    let helper = app.ai.usage_exe.clone().unwrap();
    assert_eq!(
        running["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        format!(
            "'{}' --ai-away-hook '{}'",
            helper.display(),
            state.display()
        )
    );
    assert_eq!(
        running["hooks"]["Stop"][0]["hooks"][0]["command"],
        format!(
            "'{}' --ai-away-stop-hook '{}'",
            helper.display(),
            state.display()
        )
    );
    assert!(running.get("statusLine").is_some());

    // A session started while away has them before its tool reads the file.
    start(&mut app, &d, &t);
    let (_, fresh) = settings_of(&app, 1);
    assert_eq!(fresh["permissions"]["defaultMode"], "dontAsk");

    away::set(&mut app, false);
    for i in 0..2 {
        let (_, v) = settings_of(&app, i);
        assert!(
            v.get("permissions").is_none() && v.get("hooks").is_none(),
            "{v}"
        );
    }
    use std::os::unix::fs::MetadataExt;
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    // A session started now has none.
    start(&mut app, &d, &t);
    let (_, later) = settings_of(&app, 2);
    assert!(later.get("hooks").is_none());
}

#[test]
fn the_hook_denies_questions_with_the_reason_and_allows_other_tools() {
    for tool in ["AskUserQuestion", "ExitPlanMode"] {
        let input = json!({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {}});
        let out: Value =
            serde_json::from_str(&away::hook_answer(input.to_string().as_bytes()).unwrap())
                .unwrap();
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(
            out["hookSpecificOutput"]["permissionDecisionReason"],
            "The user is away (away mode). Do not ask; decide yourself, record the choice, and \
             list anything only the user can do in the return report."
        );
    }
    for tool in ["Bash", "Edit", "Write", "WebFetch"] {
        let input = json!({"tool_name": tool});
        assert_eq!(
            away::hook_answer(input.to_string().as_bytes()),
            None,
            "{tool}"
        );
    }
    assert_eq!(away::hook_answer(b"{"), None);
    assert_eq!(away::hook_answer(b"{}"), None);
}

#[test]
fn the_state_file_is_read_without_following_links_and_bounded() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(away::STATE_FILE);
    away::write_state(&p, true, 7).unwrap();
    assert_eq!(away::read_state(&p), Some((true, 7)));
    std::fs::write(&p, "x".repeat(5000)).unwrap();
    assert_eq!(away::read_state(&p), None);
    std::fs::remove_file(&p).unwrap();
    let target = d.path().join("elsewhere");
    std::fs::write(&target, r#"{"on":true}"#).unwrap();
    std::os::unix::fs::symlink(&target, &p).unwrap();
    assert_eq!(away::read_state(&p), None, "a link is not followed");
}

// ---- dialogs ------------------------------------------------------------------------------------

/// claude 2.1.332's permission prompt for a command, boxed.
const BASH_BOX: &str = "\
╭──────────────────────────────────────────────╮
│ Bash command                                 │
│                                              │
│   cargo build                                │
│   Build the project                          │
│                                              │
│ Do you want to proceed?                      │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for cargo build commands in /w │
│   3. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// The same prompt drawn under a rule, for an edit.
const EDIT_RULE: &str = "\
────────────────────────────────────────────────
 Edit file
 src/main.rs

 Do you want to make this edit to main.rs?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// The plan prompt.
const PLAN: &str = "\
 Ready to code?

 Would you like to proceed?

 ❯ 1. Yes, and auto-accept edits
   2. Yes, and manually approve edits
   3. No, keep planning
";

/// The AskUserQuestion widget.
const QUESTION: &str = "\
 ☐ Approach

 Which approach should we take?

 ❯ 1. Small patch
      Touch one file
   2. Rewrite
      Replace the module
   3. Type something.
 ──────────
   4. Chat about this

 Enter to select · ↑/↓ to navigate · Esc to cancel
";

/// Not ours: the limit dialog, a reply that mentions a question, the idle input box.
const NOT_DIALOGS: &[&str] = &[
    "  ⎿  You've hit your 5-hour limit · resets 3pm\n───\n What do you want to do?\n\n ❯ 1. Stop and wait for limit to reset\n   2. Upgrade your plan\n",
    "● Do you want to proceed? I can also:\n  1. Yes do it\n",
    "● Done.\n───────\n❯ \n───────\n  ? for shortcuts\n",
    "● Here are the options:\n  1. Yes\n  2. No\n",
    // A reply asking the user in its own words, numbered choices, the input box under it.
    "  Do you want to keep the old API?\n  1. Yes\n  2. No\n",
    "● Two ways:\n  Do you want to keep the old API?\n  1. Yes\n  2. No\n\n───────\n❯ \n───────\n  ? for shortcuts\n",
    // The same with a cursor-like mark in the reply: the input box below says it is no dialog.
    "  Do you want to keep the old API?\n  ❯ 1. Yes\n    2. No\n───────\n> \n───────\n",
];

fn rows(text: &str) -> Vec<&str> {
    text.lines().collect()
}

#[test]
fn dialogs_are_found_on_captured_screens() {
    for s in [BASH_BOX, EDIT_RULE, PLAN] {
        assert_eq!(away::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    assert_eq!(away::dialog(&rows(QUESTION)), Some(Dialog::Question));
    // Under earlier output, at the bottom of a tall screen.
    let mut tall: Vec<&str> = vec!["● earlier output"; 80];
    tall.extend(rows(BASH_BOX));
    assert_eq!(away::dialog(&tall), Some(Dialog::Permission));
    // Scrolled far above the bottom it is not the current screen.
    let mut old = rows(BASH_BOX);
    old.extend(vec!["● later output"; 60]);
    assert_eq!(away::dialog(&old), None);
    for s in NOT_DIALOGS {
        assert_eq!(away::dialog(&rows(s)), None, "{s}");
    }
    for s in [UNDER_A_LIST, MD_EDIT, AFTER_AN_ECHOED_PROMPT] {
        assert_eq!(away::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    // A narrow panel wraps the question over rows (a long path), boxed or not.
    for s in [NARROW_EDIT, NARROW_BOX] {
        assert_eq!(away::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    let question_under_list = format!("● Options:\n  1. Build\n  2. Test\n\n{QUESTION}");
    assert_eq!(
        away::dialog(&rows(&question_under_list)),
        Some(Dialog::Question)
    );
}

/// A real dialog under a reply that listed numbered steps.
const UNDER_A_LIST: &str = "\
● Next steps:
  1. Build
  2. Test

● Bash(cargo build)

 Bash command

   cargo build
   Build the project

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for cargo build commands in /w
   3. No, and tell Claude what to do differently (esc)
";

/// The Edit dialog of a markdown file: its diff shows numbered list rows.
const MD_EDIT: &str = "\
 Edit file
 docs/notes.md
╭──────────────────────────────────────╮
│ 1. First item                         │
│ 2. Second item                        │
│ 3. Third item, changed                │
╰──────────────────────────────────────╯
 Do you want to make this edit to notes.md?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// The Edit dialog of a markdown file with a long path in a 40-column panel: the question
/// wraps over three rows, under a diff with numbered rows.
const NARROW_EDIT: &str = "\
 Edit file
 crates/vr-ide/docs/design/notes.md
╭──────────────────────────────────────╮
│ 1. First item                         │
│ 2. Second item, changed               │
╰──────────────────────────────────────╯
 Do you want to make this edit to
 very_long_design_notes_file_name_for_
 the_away_mode_review.md?
 ❯ 1. Yes
   2. Yes, allow all edits during this
 session (shift+tab)
   3. No, and tell Claude what to do
 differently (esc)
";

/// The same question wrapped inside a box.
const NARROW_BOX: &str = "\
╭──────────────────────────────────╮
│ Bash command                     │
│                                  │
│   cat /very/long/path/to/a/file  │
│                                  │
│ Do you want to                   │
│ proceed?                         │
│ ❯ 1. Yes                         │
│   2. No, and tell Claude what to │
│ do differently (esc)             │
╰──────────────────────────────────╯";

/// A dialog after a list and the user's prompt echoed in the conversation.
const AFTER_AN_ECHOED_PROMPT: &str = "\
● Plan:
  1. Build
  2. Test

> go on with the build

● Bash(cargo build)

 Do you want to proceed?
 ❯ 1. Yes
   2. No, and tell Claude what to do differently (esc)
";

#[test]
fn the_fallback_never_picks_yes() {
    // Every byte it can send: Esc, the line (no digit, so no numbered choice), Enter.
    assert_eq!(Send::Esc.bytes(), b"\x1b");
    assert_eq!(Send::Enter.bytes(), b"\r");
    assert!(
        !away::NUDGE
            .bytes()
            .any(|b| b.is_ascii_digit() || b.is_ascii_control())
    );
    // Any sequence of screens: while a dialog shows, only Esc or nothing goes out.
    let t0 = Instant::now();
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..200 {
        let mut w = Watch::default();
        let mut now = t0;
        for _ in 0..200 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let shown = !seed.is_multiple_of(3);
            now += Duration::from_millis(seed % 900);
            let sent = away::next(&mut w, shown, now);
            if shown {
                assert!(
                    matches!(sent, None | Some(Send::Esc)),
                    "{sent:?} over a dialog"
                );
            }
        }
    }
    // The usual run: Esc, the dialog goes, the line, Enter; then a pause before the next one.
    let mut w = Watch::default();
    assert_eq!(away::next(&mut w, true, t0), Some(Send::Esc));
    assert_eq!(away::next(&mut w, false, t0 + ms(100)), None);
    assert_eq!(away::next(&mut w, false, t0 + ms(400)), Some(Send::Nudge));
    assert_eq!(away::next(&mut w, false, t0 + ms(500)), None);
    assert_eq!(away::next(&mut w, false, t0 + ms(800)), Some(Send::Enter));
    assert_eq!(w.step, Step::Idle);
    assert_eq!(
        away::next(&mut w, true, t0 + ms(1000)),
        None,
        "rate-limited"
    );
    assert_eq!(away::next(&mut w, true, t0 + ms(2900)), Some(Send::Esc));
    // A dialog that stays gets three Esc presses, then is left alone until it goes.
    let mut w = Watch::default();
    let mut sent = 0;
    for k in 0..20 {
        if away::next(&mut w, true, t0 + ms(2100 * k)) == Some(Send::Esc) {
            sent += 1;
        }
    }
    assert_eq!((sent, w.step), (3, Step::Stuck));
    assert_eq!(away::next(&mut w, false, t0 + ms(50_000)), None);
    assert_eq!(w.step, Step::Idle);
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ---- the screen fallback on a fake claude ------------------------------------------------------

/// A claude that shows the permission prompt, takes the terminal raw, keeps every byte it gets
/// in `<script>.in`, and clears the prompt on the first one.
const PROMPT_AGENT: &str = r#"#!/bin/sh
stty raw -echo
printf ' Bash command\r\n\r\n   rm -rf target\r\n\r\n Do you want to proceed?\r\n'
printf ' \342\235\257 1. Yes\r\n   2. Yes, and do not ask again\r\n'
printf '   3. No, and tell Claude what to do differently (esc)\r\n'
dd bs=1 count=1 of="$0.in" 2>/dev/null
printf '\033[2J\033[H  Interrupted. What should Claude do instead?\r\n'
exec cat >> "$0.in"
"#;

fn prompt_app() -> (tempfile::TempDir, App, PathBuf) {
    let (d, mut app) = away_app();
    let agent = script(&d.path().join(".bin"), "claude", PROMPT_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, false);
    (d, app, PathBuf::from(format!("{}.in", agent.display())))
}

/// Loop passes until `<agent>.in` holds `want` (or the wait is over).
fn pass_until(app: &mut App, input: &Path, want: &[u8]) -> Vec<u8> {
    let deadline = Instant::now() + WAIT;
    loop {
        pass(app, Instant::now());
        let got = std::fs::read(input).unwrap_or_default();
        if got == want || Instant::now() > deadline {
            return got;
        }
        std::thread::sleep(ms(20));
    }
}

fn answer() -> Vec<u8> {
    [b"\x1b".as_slice(), away::NUDGE.as_bytes(), b"\r"].concat()
}

#[test]
fn the_fallback_refuses_the_prompt_and_tells_the_agent_to_go_on() {
    let (d, mut app, input) = prompt_app();
    away::set(&mut app, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    wait_for(&app, 0, |s| s.contains("Do you want to proceed?"));
    let got = pass_until(&mut app, &input, &answer());
    assert_eq!(
        String::from_utf8_lossy(&got),
        String::from_utf8_lossy(&answer())
    );
    assert_eq!(app.away.denied, 1);
    let said: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| n.starts_with("Away mode: claude"))
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    // The count is kept for the summary.
    assert_eq!(away::read_state(&state_file(&app)), Some((true, 1)));
    away::set(&mut app, false);
    assert!(
        notices(&app)
            .iter()
            // The session started away: the notice also says it restarts.
            .any(|n| n.starts_with("Away mode off: 1 prompts were refused while you were away"))
    );
}

#[test]
fn without_away_the_prompt_is_left_to_the_user() {
    let (d, mut app, input) = prompt_app();
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    wait_for(&app, 0, |s| s.contains("Do you want to proceed?"));
    let t0 = Instant::now();
    for k in 0..20 {
        pass(&mut app, t0 + ms(300 * k));
        std::thread::sleep(ms(10));
    }
    assert!(std::fs::read(&input).unwrap_or_default().is_empty());
    assert_eq!(app.away.denied, 0);
}

/// A session of a live SSH workspace (the tab runs on the server): no settings file can be
/// reached, the screen fallback still answers, and one notice says so.
#[test]
fn a_remote_session_gets_the_screen_fallback_and_a_place_notice() {
    let (d, mut app, input) = prompt_app();
    away::set(&mut app, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    let server = app.places.test_add("devbox");
    let _guards = app.places.test_set_live(server);
    let s = &mut app.ai.sessions[0];
    s.tab.set_place(server);
    // As remote::spawn makes them: no usage files.
    s.usage_files = None;
    wait_for(&app, 0, |s| s.contains("Do you want to proceed?"));
    let got = pass_until(&mut app, &input, &answer());
    assert_eq!(got, answer());
    let remote: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| n.contains("on the server"))
        .collect();
    assert_eq!(remote.len(), 1, "{:?}", notices(&app));
}

/// Plan ssh-ws m5, USER-13: away mode sends nothing to a session whose SSH workspace is not live
/// (restored, or the reconnects gave up); one notice lists it as waiting for the reconnect, and
/// once the place is live again the prompt on its screen is refused as usual. Code decides this
/// from the tab's own place, while a local window stays local.
#[test]
fn away_skips_place_not_live() {
    let (d, mut app, input) = prompt_app();
    away::set(&mut app, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    let server = app.places.test_add("devbox");
    assert!(!app.is_remote(), "the window itself stays local");
    let s = &mut app.ai.sessions[0];
    s.tab.set_place(server);
    s.usage_files = None;
    let label = app.ai.label(0);
    wait_for(&app, 0, |s| s.contains("Do you want to proceed?"));
    let t0 = Instant::now();
    for k in 0..20 {
        pass(&mut app, t0 + ms(300 * k));
        std::thread::sleep(ms(10));
    }
    assert!(
        std::fs::read(&input).unwrap_or_default().is_empty(),
        "nothing is sent to a session of a place that is not live"
    );
    assert_eq!(app.away.denied, 0);
    let waiting = app.tf("away_place.waiting", &[("sessions", &label)]);
    let said: Vec<String> = notices(&app)
        .into_iter()
        .filter(|n| n.contains("reconnect"))
        .collect();
    assert_eq!(
        said,
        std::slice::from_ref(&waiting),
        "listed once, by its label"
    );
    // Live again: the fallback answers the prompt still on its screen.
    let first = app.places.test_set_live(server);
    let got = pass_until(&mut app, &input, &answer());
    assert_eq!(
        String::from_utf8_lossy(&got),
        String::from_utf8_lossy(&answer())
    );
    assert_eq!(app.away.denied, 1);
    assert_eq!(
        notices(&app).iter().filter(|n| **n == waiting).count(),
        1,
        "not listed again while live"
    );
    // A later drop is said again, once: the session left the waiting set when it was live.
    app.places.ssh_mut(server).unwrap().state = SshState::Disconnected { gave_up: false };
    drop(first);
    let t1 = Instant::now();
    for k in 0..10 {
        pass(&mut app, t1 + ms(300 * k));
    }
    assert_eq!(
        notices(&app).iter().filter(|n| **n == waiting).count(),
        2,
        "the second drop is listed once more, not once per pass"
    );
    // Live again: the session is watched and answered as usual (the answer already given is not
    // sent twice), and nothing more is said.
    let _second = app.places.test_set_live(server);
    let t2 = Instant::now();
    for k in 0..10 {
        pass(&mut app, t2 + ms(300 * k));
    }
    assert_eq!(std::fs::read(&input).unwrap_or_default(), answer());
    assert_eq!(app.away.denied, 1);
    assert_eq!(
        notices(&app).iter().filter(|n| **n == waiting).count(),
        2,
        "nothing listed while live again"
    );
}

/// A remote window (SEC-R19): away mode lives in its memory only; the state file is neither
/// read nor written.
#[test]
fn a_remote_window_keeps_away_mode_in_memory_only() {
    let (_d, mut app) = away_app();
    let file = state_file(&app);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs: std::sync::Arc<dyn vr_fs::WorkspaceFs> =
        std::sync::Arc::new(crate::place_tests::ServerFs(vr_fs::LocalFs::new()));
    app.become_remote(crate::place::RemotePlace::new(remote, fs))
        .expect("the window turns remote");
    assert!(app.is_remote());
    app.run_command("ai.away", CmdArgs::None);
    assert!(app.away.on);
    assert_eq!(away::status_text(&app).as_deref(), Some(" AWAY "));
    pass(&mut app, Instant::now());
    assert!(app.away.on, "no file to follow");
    assert!(
        !file.exists(),
        "nothing written under the local state folder"
    );
    away::typed(&mut app, "tôi ở máy\r".as_bytes());
    assert!(!app.away.on);
    assert!(!file.exists());
}

/// Two windows on one state folder: a refusal only adds to the file's count and never writes
/// `on`; a window that missed the other's toggle follows the file at its next sync.
#[test]
fn two_windows_share_the_count_and_never_undo_a_toggle() {
    let (d, mut a) = away_app();
    let (mut b, _) = crate::app_tests::test_app(d.path());
    b.ai.state_dir = a.ai.state_dir.clone();
    away::set(&mut a, true);
    assert!(away::is_on(&mut b));
    away::add_denied(&mut a, 1);
    away::add_denied(&mut b, 2);
    // A write that finds the lock busy (a process forked by a parallel test holds a copy of
    // it for an instant) waits for a later tick: tick until the file has both counts.
    let deadline = Instant::now() + WAIT;
    while away::read_state(&state_file(&a)) != Some((true, 3)) && Instant::now() < deadline {
        pass(&mut a, Instant::now());
        pass(&mut b, Instant::now());
        std::thread::sleep(ms(5));
    }
    assert_eq!(away::read_state(&state_file(&a)), Some((true, 3)));
    // A turns it off: the summary counts both windows.
    away::set(&mut a, false);
    let deadline = Instant::now() + WAIT;
    while away::read_state(&state_file(&a)).is_some_and(|(on, _)| on) && Instant::now() < deadline {
        pass(&mut a, Instant::now());
        std::thread::sleep(ms(5));
    }
    assert!(
        notices(&a)
            .iter()
            .any(|n| n == "Away mode off: 3 prompts were refused while you were away"),
        "{:?}",
        notices(&a)
    );
    // B has not synced yet and refuses one more: the file stays off.
    assert!(b.away.on);
    away::add_denied(&mut b, 1);
    let (on, _) = away::read_state(&state_file(&a)).unwrap();
    assert!(!on, "a refusal never writes `on`");
    // B's next file sync (B already ticked above, within the sync gap).
    pass(&mut b, Instant::now() + away::SYNC_GAP * 2);
    assert!(!b.away.on, "B follows the file");
}

/// A refusal never writes `on`: with an unreadable state file its count waits and the file is
/// left alone; once readable the count is added and `on` stays the file's. A busy lock (another
/// window writing) is never waited for: the toggle is written on a later tick and the window
/// follows its own toggle meanwhile.
#[test]
fn a_refusal_never_writes_on_and_a_busy_lock_waits_for_a_later_tick() {
    let (_d, mut app) = away_app();
    away::set(&mut app, true);
    let file = state_file(&app);
    std::fs::write(&file, "{not json").unwrap();
    away::add_denied(&mut app, 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{not json");
    assert!(app.away.on);
    away::write_state(&file, true, 5).unwrap();
    let deadline = Instant::now() + WAIT;
    while away::read_state(&file) != Some((true, 7)) && Instant::now() < deadline {
        pass(&mut app, Instant::now());
        std::thread::sleep(ms(5));
    }
    assert_eq!(away::read_state(&file), Some((true, 7)));

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file.with_file_name("ai-away.lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let t0 = Instant::now();
    away::set(&mut app, false);
    assert!(
        t0.elapsed() < ms(100),
        "the UI thread does not wait for the lock"
    );
    assert!(!app.away.on);
    assert_eq!(away::read_state(&file), Some((true, 7)), "not written yet");
    pass(&mut app, Instant::now());
    assert!(!app.away.on, "its own toggle wins until it is written");
    drop(lock);
    // The write may meet a lock another test's forked child still holds for an instant.
    let deadline = Instant::now() + WAIT;
    while away::read_state(&file) != Some((false, 7)) && Instant::now() < deadline {
        pass(&mut app, Instant::now());
        std::thread::sleep(ms(5));
    }
    assert_eq!(away::read_state(&file), Some((false, 7)));
    assert!(!app.away.on);
}

/// The off notice counts every window even when the lock is busy and the toggle waits: the
/// count is read from the file without the lock, plus what this window still owes.
#[test]
fn the_off_summary_counts_the_file_when_the_lock_is_busy() {
    let (d, mut a) = away_app();
    let (mut b, _) = crate::app_tests::test_app(d.path());
    b.ai.state_dir = a.ai.state_dir.clone();
    away::set(&mut a, true);
    away::add_denied(&mut a, 1);
    assert!(away::is_on(&mut b));
    away::add_denied(&mut b, 2);
    let file = state_file(&a);
    // A write that finds the lock busy waits for a later tick: tick until both counts are in.
    let deadline = Instant::now() + WAIT;
    while away::read_state(&file) != Some((true, 3)) && Instant::now() < deadline {
        pass(&mut a, Instant::now());
        pass(&mut b, Instant::now());
        std::thread::sleep(ms(5));
    }
    assert_eq!(away::read_state(&file), Some((true, 3)));
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file.with_file_name("ai-away.lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    away::set(&mut a, false);
    assert!(
        notices(&a)
            .iter()
            .any(|n| n == "Away mode off: 3 prompts were refused while you were away"),
        "{:?}",
        notices(&a)
    );
    drop(lock);
}

/// A state write that fails is retried every tick but said at most once per ten minutes.
#[test]
fn a_failed_state_write_warns_at_most_once_per_ten_minutes() {
    let (_d, mut app) = away_app();
    let file = state_file(&app);
    // The lock cannot be opened: every write fails.
    std::fs::create_dir(file.with_file_name("ai-away.lock")).unwrap();
    let said = |app: &App| {
        notices(app)
            .iter()
            .filter(|n| n.contains("could not be saved"))
            .count()
    };
    away::set(&mut app, true);
    assert!(app.away.on, "the window follows its own toggle");
    for _ in 0..5 {
        pass(&mut app, Instant::now());
    }
    away::set(&mut app, false);
    away::set(&mut app, true);
    away::add_denied(&mut app, 1);
    assert_eq!(said(&app), 1, "{:?}", notices(&app));
    assert!(!file.exists());
}

/// An unreadable state file (bad JSON) is not taken as off by a window: it keeps what it had.
#[test]
fn an_unreadable_state_file_leaves_a_window_as_it_was() {
    let (_d, mut app) = away_app();
    away::set(&mut app, true);
    std::fs::write(state_file(&app), "{not json").unwrap();
    pass(&mut app, Instant::now());
    assert!(app.away.on);
    assert_eq!(
        away::state_of(&state_file(&app)),
        away::StateRead::Unreadable
    );
}

#[test]
fn the_input_box_text_is_read() {
    let idle = "● Done.\n────────\n❯ \n────────\n  ? for shortcuts\n";
    assert_eq!(away::input_text(&rows(idle)), Some(""));
    let typed = format!(
        "● Interrupted\n────────\n❯ {}\n────────\n",
        &away::NUDGE[..60]
    );
    let typed_rows = rows(&typed);
    assert!(
        away::input_text(&typed_rows)
            .unwrap()
            .starts_with("The user is away (away mode).")
    );
    // The submitted line above, in the conversation, is not the input box.
    let sent = format!("> {}\n● Ok.\n────────\n❯ \n────────\n", &away::NUDGE[..60]);
    assert_eq!(away::input_text(&rows(&sent)), Some(""));
    assert_eq!(away::input_text(&rows(BASH_BOX)), None);
}

/// claude at its idle input box: prints its arguments and the box, then waits.
const IDLE_AGENT: &str = "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$(printf '%s|' \"$@\")\"\n\
    printf '\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n\\342\\235\\257 \\n\
\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n  ? for shortcuts\\n'\nexec cat\n";

const IDLE_ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";

/// Away turned off: a session started while away (claude keeps `dontAsk` for its run) is
/// restarted by vr-ide on its conversation at its idle point, without the away settings; one
/// started before away is left running; the off notice says how many restart.
#[test]
fn sessions_started_away_restart_on_their_conversation_once_away_is_off() {
    let (d, mut app) = away_app();
    let agent = script(&d.path().join(".bin"), "claude", IDLE_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    away::set(&mut app, true);
    start(&mut app, &d, &t);
    for i in 0..2 {
        wait_for(&app, i, |s| s.contains("for shortcuts"));
        app.ai.sessions[i]
            .usage
            .get_or_insert_with(Default::default)
            .session_id = Some(IDLE_ID.to_string());
    }
    let (_, started) = settings_of(&app, 1);
    assert_eq!(started["permissions"]["defaultMode"], "dontAsk");
    let (pid_a, pid_b) = (app.ai.sessions[0].tab.pid(), app.ai.sessions[1].tab.pid());
    away::set(&mut app, false);
    assert!(
        notices(&app)
            .iter()
            .any(|n| n.contains("; 1 AI sessions started while away restart")),
        "{:?}",
        notices(&app)
    );
    let deadline = Instant::now() + WAIT;
    loop {
        pass(&mut app, Instant::now());
        let s = &app.ai.sessions[1];
        if s.tab.pid() != pid_b && s.running() && s.tab.screen_text().contains("for shortcuts") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "not restarted: {}",
            s.tab.screen_text()
        );
        std::thread::sleep(ms(50));
    }
    let text = app.ai.sessions[1].tab.screen_text().replace('\n', "");
    assert!(text.contains(IDLE_ID), "resumed by id: {text}");
    let (_, now) = settings_of(&app, 1);
    assert!(
        now.get("permissions").is_none() && now.get("hooks").is_none(),
        "{now}"
    );
    assert_eq!(
        app.ai.sessions[0].tab.pid(),
        pid_a,
        "started before away: left alone"
    );
    assert!(app.away.restarts.is_empty());
}

/// A session whose footer shows background work (a shell, a subagent) is never restarted: the
/// restart would end that work. claude 2.1.332's pill: `1 background task`.
#[test]
fn a_restart_waits_while_background_work_runs() {
    for footer in [
        "1 background task \\302\\267 \\342\\206\\223 to view",
        // Wordings vr-ide has never seen: unknown, so not idle.
        "2 subagents running",
        "1 job",
        // A narrow panel dropped the pill; the row left is still unknown.
        "? for shortcuts\\n  \\342\\206\\223 2 more",
    ] {
        let (d, mut app) = away_app();
        let busy = IDLE_AGENT.replace("? for shortcuts", footer);
        let agent = script(&d.path().join(".bin"), "claude", &busy);
        app.settings.ai_tools[0] = tool("claude", &agent, true);
        let t = app.settings.ai_tools[0].clone();
        away::set(&mut app, true);
        start(&mut app, &d, &t);
        wait_for(&app, 0, |s| s.contains("\u{276f}"));
        app.ai.sessions[0]
            .usage
            .get_or_insert_with(Default::default)
            .session_id = Some(IDLE_ID.to_string());
        let pid = app.ai.sessions[0].tab.pid();
        away::set(&mut app, false);
        assert_eq!(app.away.restarts.len(), 1);
        let t0 = Instant::now();
        for _ in 0..12 {
            pass(&mut app, Instant::now());
            std::thread::sleep(ms(200));
        }
        assert!(t0.elapsed() > ms(2000));
        assert_eq!(app.ai.sessions[0].tab.pid(), pid, "{footer}");
        assert_eq!(app.away.restarts.len(), 1, "still planned: {footer}");
        // Ten minutes on, one notice asks the user to restart it; no second one.
        let stuck = |app: &App| {
            notices(app)
                .iter()
                .filter(|n| n.contains("still runs with the away settings"))
                .count()
        };
        assert_eq!(stuck(&app), 0);
        pass(&mut app, Instant::now() + away::RESTART_NOTICE + ms(1000));
        assert_eq!(stuck(&app), 1, "{footer}: {:?}", notices(&app));
        pass(&mut app, Instant::now() + away::RESTART_NOTICE * 2);
        assert_eq!(stuck(&app), 1);
        assert_eq!(app.ai.sessions[0].tab.pid(), pid);
    }
}

/// The footer allow-list: what an idle claude shows under its input box passes, anything else
/// does not.
#[test]
fn only_a_known_idle_footer_allows_a_restart() {
    let usage = crate::ai::usage::Usage {
        model: Some("Opus 5.5".into()),
        ..Default::default()
    };
    let screen = |footer: &str| format!("● Done.\n────────\n❯ \n────────\n{footer}\n");
    for idle in [
        "  ? for shortcuts",
        "",
        "  ⏵⏵ accept edits on (shift+tab to cycle)",
        "  ⏸ plan mode on (shift+tab to cycle)",
        "  don't ask on",
        "  ⏵⏵ bypass permissions on",
        "  Opus 5.5 · 5h 63%",
        "  Opus 5.5 · 5h 63%\n  ? for shortcuts",
        "  5h 100%",
    ] {
        let s = screen(idle);
        assert!(away::footer_idle(&rows(&s), Some(&usage)), "{idle:?}");
    }
    for busy in [
        "  1 background task · ↓ to view",
        "  2 subagents running",
        "  1 job",
        "  ? for shortcuts\n  ↓ 2 more",
        "  ? for shortcuts · 1 shell",
        "  Sonnet 4 · 5h 63%",
        "  Context left until auto-compact: 8%",
        // Words ending in ` on` that are no mode indicator.
        "  ultracode on",
        "  command on",
        "  runs on",
    ] {
        let s = screen(busy);
        assert!(!away::footer_idle(&rows(&s), Some(&usage)), "{busy:?}");
    }
    // No input box: never idle.
    assert!(!away::footer_idle(&rows(BASH_BOX), Some(&usage)));
}

/// A restart waits for the conversation id: without it the run is never hung up (a restart
/// would lose the conversation).
#[test]
fn a_restart_waits_for_the_conversation_id() {
    let (d, mut app) = away_app();
    let agent = script(&d.path().join(".bin"), "claude", IDLE_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    away::set(&mut app, true);
    start(&mut app, &d, &t);
    wait_for(&app, 0, |s| s.contains("for shortcuts"));
    let pid = app.ai.sessions[0].tab.pid();
    away::set(&mut app, false);
    assert_eq!(app.away.restarts.len(), 1);
    let t0 = Instant::now();
    for k in 0..15 {
        pass(&mut app, t0 + ms(200 * k));
        std::thread::sleep(ms(20));
    }
    assert_eq!(app.ai.sessions[0].tab.pid(), pid);
    assert!(app.ai.sessions[0].running());
}

/// QC S8b (task 1): a local and an SSH session both show the permission prompt, the SSH place
/// drops; the local one is answered, the SSH one gets nothing and one waiting notice, and after
/// the reconnect it is answered too.
#[test]
fn s8b_away_drop_and_reconnect_beside_a_local_session() {
    let (d, mut app, input_local) = prompt_app();
    away::set(&mut app, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    let agent2 = script(&d.path().join(".bin"), "claude2", PROMPT_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent2, false);
    let input_ssh = PathBuf::from(format!("{}.in", agent2.display()));
    let t2 = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t2);
    let server = app.places.test_add("devbox");
    // A place added by the test is not live: the same state as after a drop.
    assert!(!matches!(
        app.places.ssh_mut(server).unwrap().state,
        SshState::Live(_)
    ));
    let s = &mut app.ai.sessions[1];
    s.tab.set_place(server);
    s.usage_files = None;
    let label = app.ai.label(1);
    wait_for(&app, 0, |s| s.contains("Do you want to proceed?"));
    wait_for(&app, 1, |s| s.contains("Do you want to proceed?"));
    let got = pass_until(&mut app, &input_local, &answer());
    assert_eq!(got, answer(), "the local session is still answered");
    let t0 = Instant::now();
    for k in 0..20 {
        pass(&mut app, t0 + ms(300 * k));
        std::thread::sleep(ms(10));
    }
    assert!(
        std::fs::read(&input_ssh).unwrap_or_default().is_empty(),
        "nothing is sent to the dropped SSH session"
    );
    let waiting = app.tf("away_place.waiting", &[("sessions", &label)]);
    assert_eq!(notices(&app).iter().filter(|n| **n == waiting).count(), 1);
    let _guards = app.places.test_set_live(server);
    let got = pass_until(&mut app, &input_ssh, &answer());
    assert_eq!(got, answer(), "answered after the reconnect");
    assert_eq!(app.away.denied, 2);
}
