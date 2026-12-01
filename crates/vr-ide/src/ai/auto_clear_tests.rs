//! Auto-clear (HU-0). The claude sessions are a fake claude script (never a real claude); the
//! loop's time is given to each pass, so no test waits 20 seconds or 10 minutes.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use super::*;
use crate::ai::spawn::StartMode;
use crate::ai_tests::{WAIT, ai_app, canonical, pass, press, script, tool, wait_for};
use crate::app::Focus;
use crate::orch::runtime::{Paths, Runtime};

/// A claude for auto-clear: writes `$VR_IDE_HANDOFF` to `handoff_env`, shows its idle input box,
/// logs every line it is sent (and, on `/clear`, whether the hand-off file was still there),
/// clears its screen on `/clear`, and on `ctx` shows the context indicator under its box.
const CLAUDE: &str = r#"#!/bin/sh
dir=${0%/*}
printf '%s' "${VR_IDE_HANDOFF-unset}" > "$dir/handoff_env"
rule() { printf '\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\n'; }
box() { rule; printf '\342\235\257 \n'; rule; }
echo READY
box
while IFS= read -r cmd; do
  printf 'got %s\n' "$cmd" >> "$dir/log"
  case $cmd in
    /clear) if [ -e "$VR_IDE_HANDOFF" ] || [ -L "$VR_IDE_HANDOFF" ]; then echo 'file present' >> "$dir/log"; else echo 'file gone' >> "$dir/log"; fi
      printf '\033[H\033[2J'; echo CLEARED; box;;
    ctx) printf 'GOT:ctx\n'; box; printf '  ? for shortcuts            Context left until auto-compact: 9%%\n';;
    busy) printf '\033[H\033[2J'; echo 'Working on it';;
    draft) printf '\033[H\033[2J'; echo 'DRAFT'; rule; printf '\342\235\257 half-typed idea\n'; rule
      printf '  ? for shortcuts            Context left until auto-compact: 9%%\n';;
    clean) printf '\033[H\033[2J'; echo 'CLEAN'; box;;
    *) printf 'GOT:%s\n' "$cmd"; box;;
  esac
done
"#;

struct Env {
    d: tempfile::TempDir,
    app: App,
    bin: PathBuf,
    state: PathBuf,
    /// The loop's clock.
    t: Instant,
}

impl Env {
    fn new() -> Env {
        let (d, mut app) = ai_app();
        let state = d.path().join(".state");
        std::fs::create_dir(&state).unwrap();
        app.ai.state_dir = Some(state.clone());
        let bin = d.path().join(".bin");
        let claude = script(&bin, "claude", CLAUDE);
        app.settings.ai_tools[0] = tool("claude", &claude, true);
        Env {
            d,
            app,
            bin,
            state,
            t: Instant::now(),
        }
    }

    fn step(&mut self, ms: u64) {
        self.t += Duration::from_millis(ms);
        pass(&mut self.app, self.t);
    }

    /// A claude session in its idle input box, seen by the loop.
    fn open(&mut self) -> usize {
        let t = self.app.settings.ai_tools[0].clone();
        let root = canonical(&self.d);
        crate::ai::spawn_session(&mut self.app, &t, None, StartMode::New, &root, None).unwrap();
        let i = self.app.ai.sessions.len() - 1;
        self.app.ai.active = i;
        wait_for(&self.app, i, |s| {
            s.contains("READY") && s.contains('\u{276f}')
        });
        self.settle_files();
        self.settle(i);
        i
    }

    /// Passes until the loop has seen all of session `i`'s output: its last output time stays
    /// the same over several passes with real time between them (the screen can show output
    /// before the loop's wake flag says so; under load that lag is long). Bounded by [`WAIT`].
    fn settle(&mut self, i: usize) {
        let deadline = Instant::now() + WAIT;
        let mut last = None;
        let mut same = 0;
        while same < 5 {
            assert!(Instant::now() < deadline, "session {i} never went quiet");
            self.step(1);
            let seen = self.app.ai.sessions[i].limit_watch.last_output();
            if seen.is_some() && seen == last {
                same += 1;
            } else {
                same = 0;
                last = seen;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until the script wrote its environment file.
    fn settle_files(&self) {
        let deadline = Instant::now() + WAIT;
        while !self.bin.join("handoff_env").exists() {
            assert!(Instant::now() < deadline, "the script never started");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn handoff(&self, i: usize) -> PathBuf {
        let pid = self.app.ai.sessions[i].tab.pid().unwrap();
        self.app.ai.auto_clear.path_for(pid).unwrap().to_path_buf()
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.bin.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Waits until the log holds `n` lines.
    fn logged(&self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + WAIT;
        loop {
            let log = self.log();
            if log.len() >= n {
                return log;
            }
            assert!(Instant::now() < deadline, "log {log:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    /// Idle: no output and no input for longer than [`IDLE`].
    fn idle(&mut self) {
        self.step(IDLE.as_millis() as u64 + 1_100);
    }

    /// Idle passes until `done` (output the loop saw late makes a pass not idle yet). Bounded by
    /// [`WAIT`] of real time.
    fn idle_until(&mut self, what: &str, done: impl Fn(&Env) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out: {what}; notices {:?}; log {:?}",
                self.notices(),
                self.log()
            );
            self.idle();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A clear typed `/clear`; claude's box is back and the loop types the resume line.
    fn finish_clear(&mut self, i: usize, line: &str) {
        let serial = self.app.ai.sessions[i].serial;
        self.idle_until("the clear starts", |e| e.app.ai.auto_clear.clearing(serial));
        // The script took this `/clear` (its last log line says whether the file was there);
        // the screen already said CLEARED after an earlier clear.
        let deadline = Instant::now() + WAIT;
        while !self.log().last().is_some_and(|l| l.starts_with("file ")) {
            assert!(Instant::now() < deadline, "log {:?}", self.log());
            std::thread::sleep(Duration::from_millis(10));
        }
        wait_for(&self.app, i, |s| s.contains("CLEARED"));
        std::thread::sleep(Duration::from_millis(50));
        // The log, not the screen: a long line wraps there. Loop passes until the line came;
        // each sees the output, then a quiet second.
        let want = format!("got {line}");
        while !self.log().contains(&want) {
            assert!(Instant::now() < deadline, "log {:?}", self.log());
            self.step(400);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!self.app.ai.auto_clear.clearing(serial));
    }
}

// ---- pure parts ------------------------------------------------------------------------------

fn facts() -> Facts {
    Facts {
        on: true,
        local: true,
        claude: true,
        running: true,
        busy: false,
        idle: true,
        ready: true,
        empty: true,
        untouched: true,
        workers: Workers::None,
        rate_ok: true,
    }
}

/// Each condition alone blocks the automatic clear; the command skips the setting, idle time,
/// typing and the rate limit, but not the others.
#[test]
fn every_false_condition_blocks() {
    assert_eq!(blocked(&facts(), Trigger::Auto), None);
    assert_eq!(blocked(&facts(), Trigger::Now), None);
    /// Sets one condition false, the block it gives, and whether the command is blocked too.
    type Case = (fn(&mut Facts), Block, bool);
    let cases: [Case; 12] = [
        (|f| f.on = false, Block::Off, false),
        (|f| f.local = false, Block::Remote, true),
        (|f| f.claude = false, Block::NotClaude, true),
        (|f| f.running = false, Block::Exited, true),
        (|f| f.busy = true, Block::Busy, true),
        (|f| f.idle = false, Block::Output, false),
        (|f| f.untouched = false, Block::Typing, false),
        (|f| f.ready = false, Block::NotReady, true),
        (|f| f.empty = false, Block::Draft, true),
        (|f| f.workers = Workers::Running, Block::Workers, true),
        (|f| f.workers = Workers::Unknown, Block::Viewer, true),
        (|f| f.rate_ok = false, Block::Rate, false),
    ];
    for (set, want, also_now) in cases {
        let mut f = facts();
        set(&mut f);
        assert_eq!(blocked(&f, Trigger::Auto), Some(want), "{f:?}");
        let now = blocked(&f, Trigger::Now);
        if also_now {
            assert_eq!(now, Some(want), "{f:?}");
        } else {
            assert_eq!(now, None, "{f:?}");
        }
    }
}

/// The resume line: one line, control and direction-changing characters dropped, spaces
/// collapsed; empty: the default line (the team one for a leader).
#[test]
fn the_resume_line_is_one_clean_line() {
    assert_eq!(
        resume_line("  Read the plan\nthen\tgo on\r\n", false),
        "Read the plan then go on"
    );
    assert_eq!(
        resume_line("a\u{1b}[2Jb\u{7}c\u{202e}d\u{0}e", false),
        "a [2Jb c d e"
    );
    assert_eq!(resume_line("", false), DEFAULT_RESUME);
    assert_eq!(resume_line(" \n\t\u{1b}", false), DEFAULT_RESUME);
    assert_eq!(resume_line("", true), TEAM_RESUME);
    assert_eq!(resume_line("go", true), "go");
}

fn rows(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// claude's own context indicator, read from captured screens: only the rows under the last
/// rule count (a transcript line quoting it does not).
#[test]
fn the_context_indicator_is_read_from_captured_screens() {
    let rule = "─".repeat(60);
    let auto = format!(
        "● Done. The tests pass.\n\n{rule}\n> \n{rule}\n  ⏵⏵ accept edits on (shift+tab to cycle)        Context left until auto-compact: 9%\n"
    );
    assert_eq!(context_left(&rows(&auto)), Some(9));
    let low = format!(
        "● Done.\n\n{rule}\n❯ \n{rule}\n  ? for shortcuts             Context low (3% remaining) · Run /compact to compact & continue\n"
    );
    assert_eq!(context_left(&rows(&low)), Some(3));
    let short =
        format!("{rule}\n> \n{rule}\n                                      12% context left\n");
    assert_eq!(context_left(&rows(&short)), Some(12));
    let boxed = format!(
        "╭{rule}╮\n│ >                                                          │\n╰{rule}╯\n  Context left until auto-compact: 0%\n"
    );
    assert_eq!(context_left(&rows(&boxed)), Some(0));
    // Quoted in the transcript, above the box: not the indicator.
    let quoted = format!(
        "> what does \"Context left until auto-compact: 5%\" mean?\n● It means...\n{rule}\n> \n{rule}\n  ? for shortcuts\n"
    );
    assert_eq!(context_left(&rows(&quoted)), None);
    // No box at all, a broken number, an impossible percent.
    assert_eq!(
        context_left(&rows("Context left until auto-compact: 9%")),
        None
    );
    let broken = format!("{rule}\n> \n{rule}\n  Context left until auto-compact: %\n");
    assert_eq!(context_left(&rows(&broken)), None);
    let big = format!("{rule}\n> \n{rule}\n  Context left until auto-compact: 300%\n");
    assert_eq!(context_left(&rows(&big)), None);
}

/// The hand-off file: a regular file of this user is read and removed; a link (removed, its
/// target kept), a folder, an over-long file and a missing one are refused.
#[test]
fn the_handoff_file_is_read_only_when_safe_and_always_removed() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h");
    std::fs::write(&p, "go on\n").unwrap();
    assert_eq!(take_handoff(&p).as_deref(), Ok("go on\n"));
    assert!(!p.exists());

    let target = d.path().join("target");
    std::fs::write(&target, "secret").unwrap();
    std::os::unix::fs::symlink(&target, &p).unwrap();
    assert_eq!(take_handoff(&p), Err(Refusal::NotOwnFile));
    assert!(p.symlink_metadata().is_err(), "the link is removed");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret");

    std::fs::write(&p, "x".repeat(MAX as usize + 1)).unwrap();
    assert_eq!(take_handoff(&p), Err(Refusal::TooBig));
    assert!(!p.exists());
    std::fs::write(&p, "y".repeat(MAX as usize)).unwrap();
    assert_eq!(take_handoff(&p).map(|t| t.len()), Ok(MAX as usize));

    std::fs::create_dir(&p).unwrap();
    assert_eq!(take_handoff(&p), Err(Refusal::NotOwnFile));
    std::fs::remove_dir(&p).unwrap();

    assert_eq!(take_handoff(&p), Err(Refusal::Gone));
}

/// The hand-off folder is made 0700, a loose one is tightened, a link in its place is refused;
/// names are new for every run and carry vr-ide's pid; files of ended vr-ide processes go.
#[test]
fn the_handoff_folder_is_private_and_swept() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    let dir = state.join("ai").join(DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let dead = dir.join("999999999-00");
    std::fs::write(&dead, "old").unwrap();
    let own = dir.join(format!("{}-11", std::process::id()));
    std::fs::write(&own, "mine").unwrap();

    let mut book = Book::default();
    let a = book.new_path(&state).unwrap();
    let b = book.new_path(&state).unwrap();
    assert_ne!(a, b);
    assert_eq!(a.parent(), Some(dir.as_path()));
    let name = a.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with(&format!("{}-", std::process::id())),
        "{name}"
    );
    let m = std::fs::symlink_metadata(&dir).unwrap();
    assert_eq!(m.mode() & 0o777, 0o700);
    assert!(!dead.exists(), "an ended vr-ide's file is swept");
    assert!(own.exists(), "this vr-ide's own files stay");

    // A link where the folder should be is never used.
    let state2 = d.path().join("state2");
    std::fs::create_dir_all(state2.join("ai")).unwrap();
    std::os::unix::fs::symlink(d.path(), state2.join("ai").join(DIR)).unwrap();
    assert!(Book::default().new_path(&state2).is_none());
    // A plain file there neither.
    let state3 = d.path().join("state3");
    std::fs::create_dir_all(state3.join("ai")).unwrap();
    std::fs::write(state3.join("ai").join(DIR), "").unwrap();
    assert!(Book::default().new_path(&state3).is_none());
}

// ---- with a fake claude --------------------------------------------------------------------

/// Every local claude run gets its own `VR_IDE_HANDOFF` in the private folder; another tool
/// gets none.
#[test]
fn a_claude_run_gets_its_handoff_path_and_other_tools_none() {
    let mut e = Env::new();
    let i = e.open();
    let path = e.handoff(i);
    let env = std::fs::read_to_string(e.bin.join("handoff_env")).unwrap();
    assert_eq!(Path::new(&env), path);
    assert_eq!(path.parent(), Some(e.state.join("ai").join(DIR).as_path()));
    let m = std::fs::symlink_metadata(path.parent().unwrap()).unwrap();
    assert_eq!(m.mode() & 0o777, 0o700);
    assert_eq!(m.uid(), rustix::process::geteuid().as_raw());

    let gemini = e.app.settings.ai_tools[1].clone();
    let root = canonical(&e.d);
    crate::ai::spawn_session(&mut e.app, &gemini, None, StartMode::New, &root, None).unwrap();
    let text = wait_for(&e.app, 1, |s| s.contains("VRIDE:"));
    assert!(text.contains("VRIDE:0"), "{text}");
    let pid = e.app.ai.sessions[1].tab.pid().unwrap();
    assert!(e.app.ai.auto_clear.path_for(pid).is_none());
}

/// The whole flow: the hand-off is read and removed before `/clear`, `/clear` comes first, the
/// sanitized line once the box is back, one notice.
#[test]
fn a_handoff_clears_then_resumes_in_order() {
    let mut e = Env::new();
    let i = e.open();
    let path = e.handoff(i);
    e.idle();
    assert!(e.log().is_empty(), "nothing without a hand-off");
    std::fs::write(&path, "Resume\tthe\u{1b}[31m task T3\n\nnow").unwrap();
    e.idle_until("the hand-off is taken", |_| {
        path.symlink_metadata().is_err()
    });
    assert!(
        path.symlink_metadata().is_err(),
        "removed before anything is typed"
    );
    let line = "Resume the [31m task T3 now";
    e.finish_clear(i, line);
    assert_eq!(
        e.logged(3),
        ["got /clear", "file gone", &format!("got {line}")]
    );
    let done: Vec<String> = e
        .notices()
        .into_iter()
        .filter(|n| n.contains("context cleared and resumed"))
        .collect();
    assert_eq!(done, ["claude: context cleared and resumed"]);
}

/// Output, the user's input and an exited run each keep the clear from happening; the setting
/// off as well.
#[test]
fn output_typing_and_the_setting_block_the_clear() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    let path = e.handoff(i);
    std::fs::write(&path, "go").unwrap();
    // Not idle yet: the box was just printed.
    e.step(1_100);
    assert!(!e.app.ai.auto_clear.clearing(serial));
    // The user typed in the tab a moment ago.
    e.t += IDLE;
    e.app.ai.auto_clear.typed(serial, e.t);
    e.step(1_100);
    assert!(!e.app.ai.auto_clear.clearing(serial));
    // The setting is off.
    e.app.settings.ai_auto_clear = false;
    e.idle();
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(path.exists(), "the hand-off waits");
    assert!(e.log().is_empty());
    // All clear.
    e.app.settings.ai_auto_clear = true;
    e.step(1_100);
    e.finish_clear(i, "go");
}

/// A key typed into the focused session counts as the user's input.
#[test]
fn typing_in_the_tab_is_recorded() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    e.app.ai.visible = true;
    e.app.focus = Focus::Ai;
    assert!(e.app.ai.auto_clear.typed_at(serial).is_none());
    press(&mut e.app, KeyCode::Char('x'));
    assert!(e.app.ai.auto_clear.typed_at(serial).is_some());
}

/// The user typing after `/clear` leaves the resume line untyped.
#[test]
fn input_after_clear_leaves_the_resume_line_to_the_user() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    e.idle();
    std::fs::write(e.handoff(i), "go").unwrap();
    e.idle_until("the clear starts", |e| e.app.ai.auto_clear.clearing(serial));
    wait_for(&e.app, i, |s| s.contains("CLEARED"));
    e.app
        .ai
        .auto_clear
        .typed(serial, e.t + Duration::from_millis(5));
    e.step(10);
    e.step(1_100);
    assert!(!e.app.ai.auto_clear.clearing(serial));
    e.step(1_100);
    assert_eq!(e.logged(2), ["got /clear", "file gone"]);
}

/// At most one clear per tab in ten minutes: a second hand-off waits for the rest of it.
#[test]
fn the_rate_limit_holds_a_second_handoff() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    let path = e.handoff(i);
    e.idle();
    std::fs::write(&path, "first").unwrap();
    e.step(1_100);
    e.finish_clear(i, "first");
    std::fs::write(&path, "second").unwrap();
    e.idle();
    e.idle();
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(path.exists(), "the hand-off waits for the rate limit");
    e.t += EVERY;
    e.idle_until("the second hand-off is taken", |_| {
        path.symlink_metadata().is_err()
    });
    e.finish_clear(i, "second");
    assert_eq!(
        e.logged(6),
        [
            "got /clear",
            "file gone",
            "got first",
            "got /clear",
            "file gone",
            "got second"
        ]
    );
}

/// A link put where the hand-off goes is removed (its target kept) and nothing is typed.
#[test]
fn a_symlinked_handoff_is_refused() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    let path = e.handoff(i);
    let target = e.d.path().join("elsewhere");
    std::fs::write(&target, "do something else").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    e.idle_until("the link is refused", |_| path.symlink_metadata().is_err());
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "do something else"
    );
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("not a plain file of yours")),
        "{:?}",
        e.notices()
    );
    e.step(1_100);
    assert!(e.log().is_empty(), "nothing typed");
}

/// Context fill: at the threshold an idle session is asked for its hand-off once; the clear
/// follows when it is written.
#[test]
fn context_fill_asks_for_a_handoff_then_clears() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    crate::ai_tests::say(&e.app, i, "ctx");
    wait_for(&e.app, i, |s| s.contains("auto-compact: 9%"));
    e.settle(i);
    // Above the threshold: nothing.
    e.app.settings.ai_auto_clear_context_left = 5;
    e.idle();
    assert!(!e.app.ai.auto_clear.asked(serial));
    e.app.settings.ai_auto_clear_context_left = 15;
    e.idle_until("the request", |e| e.app.ai.auto_clear.asked(serial));
    let log = e.logged(2);
    assert_eq!(log, ["got ctx", &format!("got {ASK_PROMPT}")]);
    assert!(
        e.notices().iter().any(|n| n.contains("9% context left")),
        "{:?}",
        e.notices()
    );
    // Checked first: the loop's clock runs ahead of the info notice's lifetime.
    e.settle(i);
    // Asked once: the indicator still on screen asks nothing more.
    e.idle();
    e.idle();
    assert_eq!(e.log().len(), 2);
    std::fs::write(e.handoff(i), "pick up T4").unwrap();
    e.idle();
    e.finish_clear(i, "pick up T4");
    assert!(!e.app.ai.auto_clear.asked(serial));
}

/// No hand-off within the wait: one notice, no clear, no second request soon after.
#[test]
fn context_fill_without_a_handoff_gives_one_notice() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    crate::ai_tests::say(&e.app, i, "ctx");
    wait_for(&e.app, i, |s| s.contains("auto-compact: 9%"));
    e.settle(i);
    e.idle_until("the request", |e| e.app.ai.auto_clear.asked(serial));
    e.logged(2);
    e.step(ASK_WAIT.as_millis() as u64);
    assert!(!e.app.ai.auto_clear.asked(serial));
    let none: Vec<String> = e
        .notices()
        .into_iter()
        .filter(|n| n.contains("no hand-off written"))
        .collect();
    assert_eq!(
        none,
        ["claude: no hand-off written within 15 minutes; the context was not cleared"]
    );
    e.idle();
    assert!(!e.app.ai.auto_clear.asked(serial));
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert_eq!(e.log().len(), 2, "{:?}", e.log());
}

/// "AI: Clear Context Now" clears at once (no idle wait, setting off), with the default line
/// when there is no hand-off.
#[test]
fn the_command_clears_now_with_the_default_line() {
    let mut e = Env::new();
    let i = e.open();
    e.app.settings.ai_auto_clear = false;
    wait_for(&e.app, i, |s| s.contains('\u{276f}'));
    // The command runs on the wall clock; the loop's clock follows it.
    e.t = Instant::now();
    e.app.run_command("ai.clear_context", CmdArgs::None);
    e.finish_clear(i, DEFAULT_RESUME);
    assert_eq!(
        e.logged(3),
        ["got /clear", "file gone", &format!("got {DEFAULT_RESUME}")]
    );
}

/// The command on a busy screen (no input box) refuses with a notice and types nothing.
#[test]
fn the_command_needs_the_input_box() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    crate::ai_tests::say(&e.app, i, "busy");
    wait_for(&e.app, i, |s| {
        s.contains("Working on it") && !s.contains('\u{276f}')
    });
    e.app.run_command("ai.clear_context", CmdArgs::None);
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("claude is not at its input box")),
        "{:?}",
        e.notices()
    );
    // Another tool is never cleared.
    e.app.ai.sessions[i].tool = "gemini".into();
    e.app.run_command("ai.clear_context", CmdArgs::None);
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("only a claude session can be cleared")),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.logged(1), ["got busy"]);
}

/// A team leader whose team another vr-ide runs is not cleared from here: its workers are not
/// known.
#[test]
fn a_viewer_leader_is_refused() {
    let mut e = Env::new();
    std::fs::create_dir(e.d.path().join(".ai-dev-team")).unwrap();
    let _other = crate::orch::store::OrchestratorLock::try_acquire(e.d.path())
        .unwrap()
        .expect("the other vr-ide's lock");
    e.app.orch = Runtime::for_test(Paths {
        run_dir: e.d.path().join("run"),
        log_dir: e.d.path().join("logs"),
        state_dir: e.d.path().join("orch-state"),
    });
    let i = e.open();
    e.app.ai.sessions[i].team = true;
    assert_eq!(workers(&e.app, &e.app.ai.sessions[i]), Workers::Unknown);
    let path = e.handoff(i);
    std::fs::write(&path, "go").unwrap();
    e.idle();
    assert!(path.exists(), "the hand-off waits");
    wait_for(&e.app, i, |s| s.contains('\u{276f}'));
    e.app.run_command("ai.clear_context", CmdArgs::None);
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("another vr-ide runs this team")),
        "{:?}",
        e.notices()
    );
    assert!(e.log().is_empty());
    // An ordinary session in the same repo is not a leader: its workers are none.
    e.app.ai.sessions[i].team = false;
    assert_eq!(workers(&e.app, &e.app.ai.sessions[i]), Workers::None);
}

/// The orchestrating vr-ide with no worker running lets its leader be cleared.
#[test]
fn an_orchestrator_leader_without_workers_is_cleared() {
    let mut e = Env::new();
    std::fs::create_dir(e.d.path().join(".ai-dev-team")).unwrap();
    e.app.orch = Runtime::for_test(Paths {
        run_dir: e.d.path().join("run"),
        log_dir: e.d.path().join("logs"),
        state_dir: e.d.path().join("orch-state"),
    });
    let i = e.open();
    e.app.ai.sessions[i].team = true;
    assert_eq!(workers(&e.app, &e.app.ai.sessions[i]), Workers::None);
    e.idle();
    std::fs::write(e.handoff(i), "").unwrap();
    e.step(1_100);
    e.finish_clear(i, TEAM_RESUME);
}

/// A native worker running for the leader's team (in the orchestrator's own book, read through
/// `live_agents`) keeps the hand-off waiting and refuses the command; once it ended the leader
/// is cleared.
#[test]
fn a_leader_with_a_running_worker_waits() {
    let mut e = Env::new();
    std::fs::create_dir(e.d.path().join(".ai-dev-team")).unwrap();
    e.app.orch = Runtime::for_test(Paths {
        run_dir: e.d.path().join("run"),
        log_dir: e.d.path().join("logs"),
        state_dir: e.d.path().join("orch-state"),
    });
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    e.app.ai.sessions[i].team = true;
    let tools = e
        .app
        .orch
        .get()
        .and_then(|o| o.tools().cloned())
        .expect("the orchestrator's tools");
    tools.add_live_for_test("T1");
    assert_eq!(workers(&e.app, &e.app.ai.sessions[i]), Workers::Running);
    // An ordinary session in the same repo is not held by the team's workers.
    e.app.ai.sessions[i].team = false;
    assert_eq!(workers(&e.app, &e.app.ai.sessions[i]), Workers::None);
    e.app.ai.sessions[i].team = true;

    let path = e.handoff(i);
    std::fs::write(&path, "go on").unwrap();
    e.idle();
    e.idle();
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(path.exists(), "the hand-off waits for the workers");
    e.app.run_command("ai.clear_context", CmdArgs::None);
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("the team still has workers running")),
        "{:?}",
        e.notices()
    );
    assert!(e.log().is_empty(), "nothing typed");

    tools.clear_live_for_test();
    e.step(1_100);
    e.finish_clear(i, "go on");
}

/// claude's input box: empty, or holding a draft the user has not sent (one or more rows).
#[test]
fn the_input_box_is_empty_only_without_a_draft() {
    let rule = "─".repeat(40);
    let empty = format!("● Done.\n{rule}\n❯ \n{rule}\n  ? for shortcuts\n");
    assert!(input_empty(&rows(&empty)));
    let draft = format!("● Done.\n{rule}\n❯ fix the parser too\n{rule}\n");
    assert!(!input_empty(&rows(&draft)));
    let two = format!("{rule}\n> first line\n  second line\n{rule}\n");
    assert!(!input_empty(&rows(&two)));
    let second_only = format!("{rule}\n> \n  [Pasted text #1 +12 lines]\n{rule}\n");
    assert!(!input_empty(&rows(&second_only)));
    let boxed = format!("╭{rule}╮\n│ >                                      │\n╰{rule}╯\n");
    assert!(input_empty(&rows(&boxed)));
    let boxed_draft = format!("╭{rule}╮\n│ > half a thought                       │\n╰{rule}╯\n");
    assert!(!input_empty(&rows(&boxed_draft)));
    // A prompt quoted in the transcript above the box does not count; no box at all is no
    // empty box.
    let quoted = format!("> old request\n● Done.\n{rule}\n❯ \n{rule}\n");
    assert!(input_empty(&rows(&quoted)));
    assert!(!input_empty(&rows("● Working…\n")));
}

/// An unsent draft in the box: no `/clear` (which would be sent with it), no hand-off request
/// even at the context threshold, the command refused; once the box is empty the clear runs.
#[test]
fn a_draft_in_the_input_box_blocks_clear_and_ask() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    crate::ai_tests::say(&e.app, i, "draft");
    wait_for(&e.app, i, |s| s.contains("half-typed idea"));
    e.settle(i);
    // At the threshold, but the box holds text: no request.
    e.idle();
    e.idle();
    assert!(!e.app.ai.auto_clear.asked(serial));
    // A hand-off: no clear either.
    let path = e.handoff(i);
    std::fs::write(&path, "resume").unwrap();
    e.idle();
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(path.exists());
    e.t = Instant::now().max(e.t);
    e.app.run_command("ai.clear_context", CmdArgs::None);
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("holds text you have not sent")),
        "{:?}",
        e.notices()
    );
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert_eq!(e.logged(1), ["got draft"]);
    // The box is empty again.
    crate::ai_tests::say(&e.app, i, "clean");
    wait_for(&e.app, i, |s| s.contains("CLEAN"));
    e.settle(i);
    e.idle();
    e.finish_clear(i, "resume");
}

/// A folder at the hand-off path is never removed and warned about once per EVERY, not at every
/// poll.
#[test]
fn a_folder_at_the_handoff_path_warns_once_per_period() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    let path = e.handoff(i);
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("inside"), "kept").unwrap();
    let warned = |e: &Env| {
        e.notices()
            .iter()
            .filter(|n| n.contains("not a plain file of yours"))
            .count()
    };
    e.idle_until("the first warning", |e| warned(e) >= 1);
    assert_eq!(warned(&e), 1);
    for _ in 0..10 {
        e.step(1_100);
    }
    assert_eq!(warned(&e), 1, "one warning per period");
    assert!(path.join("inside").exists(), "the session's folder is kept");
    assert!(!e.app.ai.auto_clear.clearing(serial));
    e.t += EVERY;
    e.idle_until("the second warning", |e| warned(e) >= 2);
    assert_eq!(warned(&e), 2, "again after the period");
    assert!(e.log().is_empty(), "nothing typed");
}

/// A run that ends takes its hand-off file with it.
#[test]
fn an_ended_run_loses_its_handoff_file() {
    let mut e = Env::new();
    let i = e.open();
    let path = e.handoff(i);
    std::fs::write(&path, "late").unwrap();
    let pid = e.app.ai.sessions[i].tab.pid().unwrap();
    e.app.ai.sessions[i].tab.hang_up();
    crate::ai_tests::wait_exit(&e.app, i);
    e.step(10);
    e.step(10);
    assert!(!path.exists());
    assert!(e.app.ai.auto_clear.path_for(pid).is_none());
}

/// QC S8b (task 2): a LIVE SSH place, a hand-off file and a notice-free state folder: nothing is
/// read, taken or written by auto-clear for the server session.
#[test]
fn s8b_auto_clear_never_hands_off_a_live_ssh_session() {
    let mut e = Env::new();
    let i = e.open();
    let path = e.handoff(i);
    let server = e.app.places.test_add("bob@devbox");
    let _guards = e.app.places.test_set_live(server);
    e.app.ai.sessions[i].tab.set_place(server);
    std::fs::write(&path, "Resume the task").unwrap();
    for _ in 0..5 {
        e.idle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(e.log().is_empty(), "nothing typed: {:?}", e.log());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "Resume the task",
        "the local hand-off file is untouched"
    );
}

/// S8b, USER-13: auto-clear follows the session's own place. A session of an SSH workspace
/// beside this local window is never looked at (not even its hand-off path), typed into or
/// cleared, and the command refuses it with one notice; the same session back on this machine is
/// cleared as usual.
#[test]
fn auto_clear_follows_the_session_place() {
    let mut e = Env::new();
    let i = e.open();
    let serial = e.app.ai.sessions[i].serial;
    let path = e.handoff(i);
    let server = e.app.places.test_add("bob@devbox");
    e.app.ai.sessions[i].tab.set_place(server);
    assert!(!e.app.is_remote(), "the window itself stays local");
    std::fs::write(&path, "Resume the task").unwrap();
    for _ in 0..3 {
        e.idle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(e.log().is_empty(), "nothing typed: {:?}", e.log());
    assert!(path.exists(), "the hand-off is left alone");
    assert!(
        !e.app.ai.auto_clear.tabs.contains_key(&serial),
        "the session is not looked at"
    );
    e.t = Instant::now();
    e.app.run_command("ai.clear_context", CmdArgs::None);
    let who = who(&e.app.ai.sessions[i]);
    let refused = e.app.tf("auto_clear.cmd_remote", &[("who", &who)]);
    assert!(e.notices().contains(&refused), "{:?}", e.notices());
    assert!(!e.app.ai.auto_clear.clearing(serial));
    assert!(e.log().is_empty(), "nothing typed: {:?}", e.log());
    // Back on this machine: the hand-off is taken and the clear runs.
    e.app.ai.sessions[i]
        .tab
        .set_place(crate::places::PlaceId::LOCAL);
    e.idle_until("the hand-off is taken", |_| {
        path.symlink_metadata().is_err()
    });
    e.finish_clear(i, "Resume the task");
}

/// In a remote window nothing is cleared and the command is refused by the place table.
#[test]
fn a_remote_window_is_refused() {
    use std::sync::Arc;
    use vr_remote::fs::RemoteFs;
    use vr_term::{Grid, TermStatus};

    let (dir, mut app) = ai_app();
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    let place = crate::place::RemotePlace::new(remote, Arc::new(fs.clone()))
        .with_target("devbox")
        .with_server(fs);
    app.become_remote(place)
        .expect("a local window turns remote");
    let grid = Grid {
        rows: 10,
        cols: 80,
        ..Grid::default()
    };
    let tab = crate::commands::terminal::TermTab::fake(grid, "claude", TermStatus::Running);
    let s = AiSession::new(tab, "claude", None, canonical(&dir), StartMode::New);
    app.ai.sessions.push(s);
    app.ai.active = 0;
    assert!(!tick(&mut app, Instant::now()));
    app.run_command("ai.clear_context", CmdArgs::None);
    let texts: Vec<String> = app.notices.iter().map(|n| n.text.clone()).collect();
    assert!(
        texts
            .iter()
            .any(|n| n
                == "Clearing an AI session's context is not available in an SSH workspace yet"),
        "{texts:?}"
    );
    assert!(!app.ai.auto_clear.clearing(app.ai.sessions[0].serial));
}
