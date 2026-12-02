//! claude's screen as vr-ide reads it ([`crate::ai::claude_screen`]): the dialogs that wait on
//! the user (every permission dialog shape of the installed claude, drawn from claude 2.1.334's
//! own strings), the text in its input box, its idle footer; and the planned restart that waits
//! for the idle point ([`crate::ai::restart`]). Captured screens, fake claude scripts and fake
//! PTYs only.

use std::time::{Duration, Instant};

use crate::ai::claude_screen::{self as screen, Dialog};
use crate::ai::restart;
use crate::ai::spawn::StartMode;
use crate::ai_tests::{ai_app, canonical, pass, script, tool, wait_for};
use crate::app::App;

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
        assert_eq!(screen::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    assert_eq!(screen::dialog(&rows(QUESTION)), Some(Dialog::Question));
    // Under earlier output, at the bottom of a tall screen.
    let mut tall: Vec<&str> = vec!["● earlier output"; 80];
    tall.extend(rows(BASH_BOX));
    assert_eq!(screen::dialog(&tall), Some(Dialog::Permission));
    // Scrolled far above the bottom it is not the current screen.
    let mut old = rows(BASH_BOX);
    old.extend(vec!["● later output"; 60]);
    assert_eq!(screen::dialog(&old), None);
    for s in NOT_DIALOGS {
        assert_eq!(screen::dialog(&rows(s)), None, "{s}");
    }
    for s in [UNDER_A_LIST, MD_EDIT, AFTER_AN_ECHOED_PROMPT] {
        assert_eq!(screen::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    // A narrow panel wraps the question over rows (a long path), boxed or not.
    for s in [NARROW_EDIT, NARROW_BOX] {
        assert_eq!(screen::dialog(&rows(s)), Some(Dialog::Permission), "{s}");
    }
    let question_under_list = format!("● Options:\n  1. Build\n  2. Test\n\n{QUESTION}");
    assert_eq!(
        screen::dialog(&rows(&question_under_list)),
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

/// Write: a new file.
const CREATE_FILE: &str = "\
────────────────────────────────────────────────
 Create file
 src/away_stop.rs
╭──────────────────────────────────────────────╮
│  1 //! The end-of-turn check.                │
│  2 use std::path::Path;                      │
╰──────────────────────────────────────────────╯
 Do you want to create away_stop.rs?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// Write over an existing file.
const OVERWRITE_FILE: &str = "\
────────────────────────────────────────────────
 Overwrite file
 src/main.rs
 Do you want to overwrite main.rs?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// Write to a file whose old content could not be read.
const WRITE_FILE: &str = "\
────────────────────────────────────────────────
 Write file
 notes/today.md
 Do you want to write to today.md?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// NotebookEdit.
const EDIT_NOTEBOOK: &str = "\
────────────────────────────────────────────────
 Edit notebook
 analysis.ipynb
 Do you want to make this edit to analysis.ipynb?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)
";

/// WebFetch.
const FETCH: &str = "\
╭──────────────────────────────────────────────╮
│ Fetch                                        │
│                                              │
│   https://docs.example.com/api               │
│   Claude wants to fetch content from docs.example.com │
│                                              │
│ Do you want to allow Claude to fetch this content? │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for docs.example.com │
│   3. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// A connection the sandbox stopped.
const SANDBOX_NETWORK: &str = "\
╭──────────────────────────────────────────────╮
│ Network request outside of sandbox           │
│                                              │
│   Host: registry.npmjs.org                   │
│                                              │
│ Do you want to allow this connection?        │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for registry.npmjs.org │
│   3. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// An MCP tool.
const MCP_TOOL: &str = "\
╭──────────────────────────────────────────────╮
│ Tool use                                     │
│                                              │
│   github - create_issue(title: \"away\") (MCP) │
│   Create an issue in a repository            │
│                                              │
│ Do you want to proceed?                      │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for github - create_issue commands in /w │
│   3. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// An MCP server's skill: the question starts with how it was called.
const MCP_SKILL: &str = "\
╭──────────────────────────────────────────────╮
│ Skill from the server                        │
│                                              │
│   Text from the server:                      │
│   Reviews a pull request                     │
│                                              │
│ Called as \"review\". Do you want to proceed?  │
│ ❯ 1. Yes                                     │
│   2. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// The same at a narrow width: the question wraps.
const MCP_SKILL_NARROW: &str = "\
│ Called as \"review-pull-request\". Do  │
│ you want to proceed?                 │
│ ❯ 1. Yes                             │
│   2. No, and tell Claude what to do  │
│ differently (esc)                    │
╰──────────────────────────────────────╯";

/// A Skill: its title asks, a description stands between it and the choices.
const SKILL: &str = "\
╭──────────────────────────────────────────────╮
│ Use skill \"deploy\"?                          │
│ Claude may use instructions, code, or files from this Skill. │
│                                              │
│   Deploy the app to staging                  │
│                                              │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for deploy in /w │
│   3. No, and tell Claude what to do differently (esc) │
╰──────────────────────────────────────────────╯";

/// ExitPlanMode as 2.1.334 draws it: the question is one sentence after the plan, whose own
/// numbered steps sit in a box above.
const PLAN_READY: &str = "\
╭──────────────────────────────────────────────╮
│ Ready to code?                               │
│                                              │
│ Here is Claude's plan:                       │
│ ╭──────────────────────────────────────────╮ │
│ │ 1. Add the Stop hook                     │ │
│ │ 2. Test it                               │ │
│ ╰──────────────────────────────────────────╯ │
│                                              │
│ Claude has written up a plan and is ready to execute. Would you like to proceed? │
│                                              │
│ ❯ 1. Yes, clear context and auto-accept edits (shift+tab) │
│   2. Yes, auto-accept edits                  │
│   3. Yes, manually approve edits             │
│   4. No, refine with Ultraplan in a cloud session │
│   5. No, keep planning                       │
╰──────────────────────────────────────────────╯";

/// The same sentence wrapped at a narrow width.
const PLAN_READY_NARROW: &str = "\
 Claude has written up a plan and is
 ready to execute. Would you like to
 proceed?

 ❯ 1. Yes, auto-accept edits
   2. Yes, manually approve edits
   3. No, keep planning
";

/// EnterPlanMode: a title, a description and a list, no question right above the choices.
const ENTER_PLAN: &str = "\
╭──────────────────────────────────────────────╮
│ Enter plan mode?                             │
│                                              │
│ Claude wants to enter plan mode to explore and design an implementation approach. │
│                                              │
│ In plan mode, Claude will:                   │
│  · Explore the codebase thoroughly           │
│  · Identify existing patterns                │
│  · Design an implementation strategy         │
│  · Present a plan for your approval          │
│                                              │
│ No code changes will be made until you approve the plan. │
│                                              │
│ ❯ 1. Yes, enter plan mode                    │
│   2. No, start implementing now              │
╰──────────────────────────────────────────────╯";

/// Claude in Chrome: a title without a question mark, `Allow` / `Deny (esc)`.
pub(crate) const CHROME: &str = "\
╭──────────────────────────────────────────────╮
│ Claude in Chrome wants to navigate on example.com │
│                                              │
│   https://example.com/login                  │
│                                              │
│ ❯ 1. Allow                                   │
│   2. Always allow on example.com             │
│   3. Deny (esc)                              │
╰──────────────────────────────────────────────╯";

/// With feedback input on, the choices are plain `Yes` / `No` input rows.
const FEEDBACK_ROWS: &str = "\
╭──────────────────────────────────────────────╮
│ Bash command                                 │
│                                              │
│   rm -rf build                               │
│                                              │
│ Do you want to proceed?                      │
│ ❯ 1. Yes  and tell Claude what to do next    │
│   2. No                                      │
╰──────────────────────────────────────────────╯";

/// Every permission dialog shape: each is found.
const SHAPES: &[(&str, &str)] = &[
    ("create file", CREATE_FILE),
    ("overwrite file", OVERWRITE_FILE),
    ("write file", WRITE_FILE),
    ("edit notebook", EDIT_NOTEBOOK),
    ("fetch", FETCH),
    ("sandbox network", SANDBOX_NETWORK),
    ("mcp tool", MCP_TOOL),
    ("mcp skill", MCP_SKILL),
    ("mcp skill narrow", MCP_SKILL_NARROW),
    ("skill", SKILL),
    ("plan ready", PLAN_READY),
    ("plan ready narrow", PLAN_READY_NARROW),
    ("enter plan", ENTER_PLAN),
    ("chrome", CHROME),
    ("feedback rows", FEEDBACK_ROWS),
];

#[test]
fn every_permission_dialog_shape_of_the_installed_claude_is_found() {
    for (name, s) in SHAPES {
        assert_eq!(screen::dialog(&rows(s)), Some(Dialog::Permission), "{name}");
        // Under a conversation on a tall screen, as the session draws it.
        let mut tall: Vec<&str> = vec!["● earlier output"; 60];
        tall.extend(["", "● Bash(cargo test)", ""]);
        tall.extend(rows(s));
        assert_eq!(
            screen::dialog(&tall),
            Some(Dialog::Permission),
            "{name} tall"
        );
    }
}

/// Not answered: the folder trust dialog (Esc exits claude), a dialog whose other choice is
/// `Not now` (no declining choice), a reply that quotes a title above the input box, and a
/// title far above the choices.
#[test]
fn dialogs_whose_esc_is_not_a_refusal_are_left_alone() {
    const TRUST: &str = "\
 Accessing workspace:

 /home/u/project

 Quick safety check: Is this a project you created or one you trust?
 These will apply without asking. Only proceed if you trust this configuration.

 ❯ 1. Yes, I trust this folder
   2. No, exit

 Enter to confirm · Esc to cancel
";
    const NOT_NOW: &str = "\
 Do you want to connect to your IDE automatically?

 ❯ 1. Yes
   2. Not now
";
    const QUOTED_TITLE: &str = "\
 Claude in Chrome wants to navigate on example.com
  ❯ 1. Allow
    2. Deny (esc)

────────
❯ \n────────
  ? for shortcuts
";
    let far = format!(
        "Enter plan mode?\n{}\n ❯ 1. Yes, enter plan mode\n   2. No, start implementing now\n",
        " text\n".repeat(20)
    );
    for (name, s) in [
        ("trust", TRUST),
        ("not now", NOT_NOW),
        ("quoted title", QUOTED_TITLE),
        ("far title", far.as_str()),
    ] {
        assert_eq!(screen::dialog(&rows(s)), None, "{name}");
    }
    // A reply bullet between the title and the choices: the choices are not that dialog's.
    let split = "Enter plan mode?\n● Sure.\n ❯ 1. Yes\n   2. No\n";
    assert_eq!(screen::dialog(&rows(split)), None);
}

#[test]
fn the_input_box_text_is_read() {
    let idle = "● Done.\n────────\n❯ \n────────\n  ? for shortcuts\n";
    assert_eq!(screen::input_text(&rows(idle)), Some(""));
    let draft = "● Interrupted\n────────\n❯ half a sentence the user typed\n────────\n";
    assert_eq!(
        screen::input_text(&rows(draft)),
        Some("half a sentence the user typed")
    );
    // The submitted line above, in the conversation, is not the input box.
    let sent = "> a line sent earlier\n● Ok.\n────────\n❯ \n────────\n";
    assert_eq!(screen::input_text(&rows(sent)), Some(""));
    assert_eq!(screen::input_text(&rows(BASH_BOX)), None);
}

/// The input box is empty only when the prompt row and every row down to its lower rule are
/// blank: a draft whose first line is empty still holds text.
#[test]
fn a_draft_below_an_empty_prompt_row_is_not_an_empty_box() {
    let idle = "● Done.\n────────\n❯ \n────────\n  ? for shortcuts\n";
    assert_eq!(screen::input_empty(&rows(idle)), Some(true));
    let sides = "● Done.\n╭────────╮\n│ ❯      │\n│        │\n╰────────╯\n";
    assert_eq!(screen::input_empty(&rows(sides)), Some(true));
    let multi = "● Done.\n────────\n❯ \n  fix the login test\n────────\n  ? for shortcuts\n";
    assert_eq!(screen::input_text(&rows(multi)), Some(""));
    assert_eq!(screen::input_empty(&rows(multi)), Some(false));
    let draft = "● Done.\n────────\n❯ half typed\n────────\n";
    assert_eq!(screen::input_empty(&rows(draft)), Some(false));
    assert_eq!(screen::input_empty(&rows(BASH_BOX)), None);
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
        assert!(screen::footer_idle(&rows(&s), Some(&usage)), "{idle:?}");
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
        assert!(!screen::footer_idle(&rows(&s), Some(&usage)), "{busy:?}");
    }
    // No input box: never idle.
    assert!(!screen::footer_idle(&rows(BASH_BOX), Some(&usage)));
}

// ---- the planned restart ------------------------------------------------------------------------

/// An app on a temp project with a private state folder and a stand-in statusLine helper.
fn restart_app() -> (tempfile::TempDir, App) {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    let helper = script(&d.path().join(".bin"), "helper", "#!/bin/sh\nexit 0\n");
    app.ai.usage_exe = Some(helper);
    (d, app)
}

fn start(app: &mut App, d: &tempfile::TempDir, t: &vr_config::AiTool) {
    crate::ai::spawn_session(app, t, None, StartMode::New, &canonical(d), None).unwrap();
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// claude at its idle input box: prints its arguments and the box, then waits.
const IDLE_AGENT: &str = "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$(printf '%s|' \"$@\")\"\n\
    printf '\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n\\342\\235\\257 \\n\
\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n  ? for shortcuts\\n'\nexec cat\n";

const IDLE_ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";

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
        let (d, mut app) = restart_app();
        let busy = IDLE_AGENT.replace("? for shortcuts", footer);
        let agent = script(&d.path().join(".bin"), "claude", &busy);
        app.settings.ai_tools[0] = tool("claude", &agent, true);
        let t = app.settings.ai_tools[0].clone();
        start(&mut app, &d, &t);
        wait_for(&app, 0, |s| s.contains("\u{276f}"));
        app.ai.sessions[0]
            .usage
            .get_or_insert_with(Default::default)
            .session_id = Some(IDLE_ID.to_string());
        let pid = app.ai.sessions[0].tab.pid();
        let serial = app.ai.sessions[0].serial;
        restart::plan_roots_restart(&mut app, serial);
        assert_eq!(app.ai.restarts.len(), 1);
        let t0 = Instant::now();
        for _ in 0..12 {
            pass(&mut app, Instant::now());
            std::thread::sleep(ms(200));
        }
        assert!(t0.elapsed() > ms(2000));
        assert_eq!(app.ai.sessions[0].tab.pid(), pid, "{footer}");
        assert_eq!(app.ai.restarts.len(), 1, "still planned: {footer}");
        // Ten minutes on, one notice asks the user to restart it; no second one.
        let stuck = |app: &App| {
            notices(app)
                .iter()
                .filter(|n| n.contains("restart it yourself when it is done"))
                .count()
        };
        assert_eq!(stuck(&app), 0);
        pass(
            &mut app,
            Instant::now() + restart::RESTART_NOTICE + ms(1000),
        );
        assert_eq!(stuck(&app), 1, "{footer}: {:?}", notices(&app));
        pass(&mut app, Instant::now() + restart::RESTART_NOTICE * 2);
        assert_eq!(stuck(&app), 1);
        assert_eq!(app.ai.sessions[0].tab.pid(), pid);
    }
}

/// A restart waits for the conversation id: without it the run is never hung up (a restart
/// would lose the conversation).
#[test]
fn a_restart_waits_for_the_conversation_id() {
    let (d, mut app) = restart_app();
    let agent = script(&d.path().join(".bin"), "claude", IDLE_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    start(&mut app, &d, &t);
    wait_for(&app, 0, |s| s.contains("for shortcuts"));
    let pid = app.ai.sessions[0].tab.pid();
    let serial = app.ai.sessions[0].serial;
    restart::plan_roots_restart(&mut app, serial);
    assert_eq!(app.ai.restarts.len(), 1);
    let t0 = Instant::now();
    for k in 0..15 {
        pass(&mut app, t0 + ms(200 * k));
        std::thread::sleep(ms(20));
    }
    assert_eq!(app.ai.sessions[0].tab.pid(), pid);
    assert!(app.ai.sessions[0].running());
}
