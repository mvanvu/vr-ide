//! Away mode's screen answerer (AW-1) against every permission dialog shape the installed claude
//! shows (AW-2). Each fixture is drawn from claude 2.1.334's own strings (read from its bundle):
//! the question or title, the choice labels and their order. The answerer must find each one,
//! and must leave alone the dialogs whose Esc would do harm (the folder trust dialog exits
//! claude) or that are not permission prompts.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::ai::away::{self, Dialog};
use crate::ai_tests::{WAIT, ai_app, canonical, pass, script, tool, wait_for};
use crate::app::App;

fn rows(text: &str) -> Vec<&str> {
    text.lines().collect()
}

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
        assert_eq!(away::dialog(&rows(s)), Some(Dialog::Permission), "{name}");
        // Under a conversation on a tall screen, as the session draws it.
        let mut tall: Vec<&str> = vec!["● earlier output"; 60];
        tall.extend(["", "● Bash(cargo test)", ""]);
        tall.extend(rows(s));
        assert_eq!(away::dialog(&tall), Some(Dialog::Permission), "{name} tall");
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
        assert_eq!(away::dialog(&rows(s)), None, "{name}");
    }
    // A reply bullet between the title and the choices: the choices are not that dialog's.
    let split = "Enter plan mode?\n● Sure.\n ❯ 1. Yes\n   2. No\n";
    assert_eq!(away::dialog(&rows(split)), None);
}

/// The Claude in Chrome dialog on a fake claude: Esc (Deny), then the away line and Enter;
/// never a choice key.
const CHROME_AGENT: &str = r#"#!/bin/sh
stty raw -echo
printf ' Claude in Chrome wants to navigate on example.com\r\n\r\n   https://example.com/login\r\n\r\n'
printf ' \342\235\257 1. Allow\r\n   2. Always allow on example.com\r\n   3. Deny (esc)\r\n'
dd bs=1 count=1 of="$0.in" 2>/dev/null
printf '\033[2J\033[H  Interrupted. What should Claude do instead?\r\n'
exec cat >> "$0.in"
"#;

#[test]
fn the_chrome_dialog_is_refused_with_esc_on_a_running_session() {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    app.ai.usage_exe = Some(script(
        &d.path().join(".bin"),
        "helper",
        "#!/bin/sh\nexit 0\n",
    ));
    let agent = script(&d.path().join(".bin"), "claude", CHROME_AGENT);
    app.settings.ai_tools[0] = tool("claude", &agent, false);
    let input = PathBuf::from(format!("{}.in", agent.display()));
    away::set(&mut app, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(
        &mut app,
        &t,
        None,
        crate::ai::spawn::StartMode::New,
        &canonical(&d),
        None,
    )
    .unwrap();
    wait_for(&app, 0, |s| s.contains("Deny (esc)"));
    let want = [b"\x1b".as_slice(), away::NUDGE.as_bytes(), b"\r"].concat();
    let got = until(&mut app, &input, &want);
    assert_eq!(
        String::from_utf8_lossy(&got),
        String::from_utf8_lossy(&want)
    );
    assert_eq!(app.away.denied, 1);
}

fn until(app: &mut App, input: &std::path::Path, want: &[u8]) -> Vec<u8> {
    let deadline = Instant::now() + WAIT;
    loop {
        pass(app, Instant::now());
        let got = std::fs::read(input).unwrap_or_default();
        if got == want || Instant::now() > deadline {
            return got;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
