//! Auto-switch (AC-6, AC-7, SEC-28..SEC-31): a limited claude session moves to the next working
//! account in the same tab, resumes its own conversation by id and gets the continue prompt once.
//! The agents are scripts; the loop's time is given to each pass, so no test waits for a timer.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::ai::limits::{self, AccountState, Zone};
use crate::ai::spawn::StartMode;
use crate::ai::{accounts, switch, usage};
use crate::ai_tests::{
    CHECK_WAIT, WAIT, ai_app, canonical, pass, press, say, script, tool, wait_exit, wait_for,
};
use crate::app::{App, Focus};
use crate::session::{AiSection, AiSession};

const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
const ID2: &str = "11111111-2222-4333-8444-555555555555";
const PROMPT: &str = "Continue where you left off.";

/// A claude for the switch: names its account (from `CLAUDE_CONFIG_DIR`) and arguments, logs its
/// start, its end and every line it is sent in `log`, shows the idle input box (or a login
/// screen for the accounts listed in `login`; for those in `trust` the text of the file
/// `dialog.txt` above the input box), prints the limit line
/// on `limit` (for the accounts in `limited`: after the continue prompt too). On `dialog` the
/// limit line comes with claude 2.1.332's limit dialog under it (USER-7); on `agents` only a
/// background agent's 429 row, then the input box again (AC-20). Accounts in `slow` end
/// a second after the hang-up; those in `deaf` ignore it; those in `long` print 60 lines first
/// (something to scroll back to). Accounts in `stale` draw like claude does, the whole screen
/// each time with the transcript above the input box: started with `--resume`, the transcript
/// shows the earlier run's request and its limit line again; each line sent adds its request row
/// and the answer (`limit`: a limit line of its own). On `esc` the limit dialog stays until one key is
/// read (logged as `key`, in hex), then the input box shows. Accounts in `again` answer the
/// continue prompt with a cleared screen: `AGAIN:<n>`, the request, a limit line with no reset and
/// the input box (the run is limited again). On `relogin` the login screen shows mid-run; on `draft`
/// an input box with text left in it (a draft).
const AGENT: &str = r#"#!/bin/sh
dir=${0%/*}
case $CLAUDE_CONFIG_DIR in */.state/accounts/*) acct=${CLAUDE_CONFIG_DIR##*/};; *) acct=default;; esac
has() { grep -qx "$acct" "$dir/$1" 2>/dev/null; }
limit() { printf "  \342\216\277  You've hit your 5-hour limit \302\267 resets 3pm\n"; }
rule() { printf '\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\n'; }
echo "start $acct" >> "$dir/log"
if has slow; then trap 'sleep 1; echo "end $acct" >> "$dir/log"; exit 0' HUP; fi
if has deaf; then trap '' HUP; fi
tr="$dir/tr.$acct"
draw() { printf '\033[H\033[2J'; cat "$tr"; echo; rule; printf '\342\235\257 \n'; rule; }
if has stale; then
  { printf 'ARGV:'; printf '%s|' "$@"; echo; printf 'ACCT:%s\n' "$acct"; } > "$tr"
  case " $* " in *" --resume "*) printf '\342\235\257 do the task\n' >> "$tr"; limit >> "$tr";; esac
  draw
  while read cmd; do
    echo "got $acct $cmd" >> "$dir/log"
    printf '\n\342\235\257 %s\n' "$cmd" >> "$tr"
    case $cmd in limit) limit >> "$tr";; *) printf '\342\217\272 GOT:%s\n' "$cmd" >> "$tr";; esac
    draw
  done
  exit 0
fi
printf 'ARGV:'; printf '%s|' "$@"; echo
printf 'ACCT:%s\n' "$acct"
if has long; then n=0; while [ $n -lt 60 ]; do n=$((n+1)); echo "line $n"; done; fi
if has login; then printf ' Select login method:\n'
elif has trust; then cat "$dir/dialog.txt"; rule; printf '\342\235\257 \n'; rule
else rule; printf '\342\235\257 \n'; rule; fi
while read cmd; do
  echo "got $acct $cmd" >> "$dir/log"
  case $cmd in
    limit) limit;;
    busy) printf "  \342\216\277  You've hit your 5-hour limit \302\267 resets 9:30pm (Asia/Ho_Chi_Minh)\n"
      printf "     /upgrade to increase your usage limit.\n\n"; rule; printf " What do you want to do?\n\n"
      printf " \342\235\257 1. Stop and wait for limit to reset\n   2. Upgrade your plan\n\n Enter to confirm\n"
      ( n=0; while kill -0 $$ 2>/dev/null; do n=$((n+1)); printf '\r \342\234\273 2 background tasks %s' "$n"; sleep 0.1; done ) & ;;
    bare) printf "  \342\216\277  You've hit your 5-hour limit\n"; rule; printf '\342\235\257 \n'; rule;;
    esc) printf "  \342\216\277  You've hit your 5-hour limit\n     /upgrade to increase your usage limit.\n\n"; rule
      printf " What do you want to do?\n\n \342\235\257 1. Stop and wait for limit to reset\n   2. Upgrade your plan\n\n Enter to confirm\n"
      stty -icanon -echo min 1 time 0; k=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n'); stty icanon echo
      echo "key $acct $k" >> "$dir/log"; printf '\033[H\033[2J'; rule; printf '\342\235\257 \n'; rule;;
    dialog) limit; printf "     /upgrade to increase your usage limit.\n\n"; rule; printf " What do you want to do?\n\n"
      printf " \342\235\257 1. Stop and wait for limit to reset\n   2. Upgrade your plan\n\n Enter to confirm\n";;
    agents) printf "  \342\216\277  Error: API Error: 429 You've hit your 5-hour limit \302\267 resets 3pm\n"
      printf "\342\217\272 Both review agents failed.\n"; rule; printf "\342\235\257 \n"; rule;;
    relogin) printf ' Select login method:\n';;
    draft) rule; printf '\342\235\257 half a message\n'; rule;;
    Continue*) printf 'GOT:%s\n' "$cmd"; if has limited; then limit; fi
      if has again; then again=$((${again:-0}+1))
        printf "\033[H\033[2JAGAIN:%s\n\342\235\257 %s\n  \342\216\277  You've hit your 5-hour limit\n\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\n\342\235\257 \n\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\342\224\200\n" "$again" "$cmd"; fi;;
    *) printf 'GOT:%s\n' "$cmd";;
  esac
done
"#;

struct Env {
    d: tempfile::TempDir,
    app: App,
    state: PathBuf,
    bin: PathBuf,
    /// The loop's clock.
    t: Instant,
}

impl Env {
    fn step(&mut self, ms: u64) {
        self.t += Duration::from_millis(ms);
        pass(&mut self.app, self.t);
    }

    /// Passes at the current time until `done` (real processes need real time).
    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        self.until_within(WAIT, what, done);
    }

    /// [`Env::until`] with its own bound, for a step that includes a team copy check.
    fn until_within(&mut self, wait: Duration, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + wait;
        loop {
            pass(&mut self.app, self.t);
            if done(&self.app) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out: {what}; notices {:?}; log {:?}; shared {:?}; seen {:?}",
                self.notices(),
                self.log(),
                self.app
                    .ai
                    .sessions
                    .iter()
                    .map(|s| s.shared)
                    .collect::<Vec<_>>(),
                self.app
                    .ai
                    .sessions
                    .iter()
                    .map(|s| s.limit_seen)
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// [`Env::until_within`] that also lets the loop's clock go on, a quiet second at a time, while
    /// the state stands still for 100 ms real time (at most twice, well inside the five seconds a
    /// run gets to end): the limit event waits for a
    /// quiet second of the output as a pass saw it, and a pass that saw the output late (a loaded
    /// machine) leaves nothing else to move the clock. A stuck run still fails at the deadline.
    fn until_ticking(&mut self, wait: Duration, what: &str, done: impl Fn(&App) -> bool) {
        let mut moves = 0;
        let mut moved = Instant::now();
        let deadline = Instant::now() + wait;
        loop {
            pass(&mut self.app, self.t);
            if done(&self.app) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out: {what}; notices {:?}; log {:?}",
                self.notices(),
                self.log()
            );
            if moves < 2 && moved.elapsed() >= Duration::from_millis(100) {
                self.step(1100);
                moves += 1;
                moved = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Session `i` printed `want`; the loop sees it and then a quiet second.
    fn settle(&mut self, i: usize, want: &str) {
        wait_for(&self.app, i, |s| s.contains(want));
        self.step(0);
        self.step(1100);
    }

    /// Session `i`'s screen shows `want`, the loop's passes going on meanwhile: a prompt the
    /// loop types waits for a quiet second of the run's output as the loop's pass saw it, and a
    /// pass that saw the output late (a loaded machine) needs another second to go by. The
    /// time moves on only while the screen stands still; a stuck run still fails at the deadline.
    fn until_screen(&mut self, i: usize, want: &str) -> String {
        let deadline = Instant::now() + WAIT;
        let mut last = String::new();
        let mut moved = Instant::now();
        loop {
            pass(&mut self.app, self.t);
            let text = self.app.ai.sessions[i].tab.screen_text();
            if text.contains(want) {
                return text;
            }
            assert!(Instant::now() < deadline, "timed out; screen:\n{text}");
            if text == last && moved.elapsed() >= Duration::from_millis(100) {
                self.step(1100);
                moved = Instant::now();
            }
            last = text;
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Session `i` shows its limit line for a quiet second: the limit event.
    fn limit(&mut self, i: usize) {
        let before = self.app.ai.sessions[i]
            .tab
            .screen_text()
            .matches("hit your")
            .count();
        say(&self.app, i, "limit");
        wait_for(&self.app, i, |s| s.matches("hit your").count() > before);
        self.step(0);
        self.step(1100);
    }

    /// The user types `line` and Enter into session `i`; its answer is seen, then a quiet second.
    fn user_says(&mut self, i: usize, line: &str) {
        self.app.ai.visible = true;
        self.app.ai.active = i;
        self.app.focus = Focus::Ai;
        for c in line.chars() {
            press(&mut self.app, KeyCode::Char(c));
        }
        press(&mut self.app, KeyCode::Enter);
        self.settle(i, &format!("GOT:{line}"));
    }

    fn flag(&self, file: &str, account: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.bin.join(file))
            .unwrap();
        writeln!(f, "{account}").unwrap();
    }

    /// `account` starts with `text` above its input box.
    fn dialog(&self, account: &str, text: &str) {
        std::fs::write(self.bin.join("dialog.txt"), text).unwrap();
        self.flag("trust", account);
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.bin.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A session on `account` whose conversation id is `id`.
    fn open(&mut self, account: Option<&str>, id: Option<&str>) -> usize {
        let t = self.app.settings.ai_tools[0].clone();
        let root = canonical(&self.d);
        crate::ai::spawn_session(
            &mut self.app,
            &t,
            account.map(str::to_string),
            StartMode::New,
            &root,
            None,
        )
        .unwrap();
        let i = self.app.ai.sessions.len() - 1;
        self.app.ai.sessions[i].usage = id.map(|id| usage::Usage {
            session_id: Some(id.to_string()),
            ..Default::default()
        });
        // A conversation under way has its transcript in the account's history, as claude
        // keeps it.
        if let Some(id) = id {
            self.transcript(id, true);
        }
        wait_for(&self.app, i, |s| s.contains("ACCT:"));
        i
    }

    /// Conversation `id`'s transcript in the shared claude history (`there`) or gone, where
    /// claude keeps it: `<history>/<project folder>/<id>.jsonl`.
    fn transcript(&self, id: &str, there: bool) {
        let Some(history) = self.app.ai.history_dirs.get("claude") else {
            return;
        };
        let project = history.join("-proj");
        let file = project.join(format!("{id}.jsonl"));
        if there {
            std::fs::create_dir_all(&project).unwrap();
            std::fs::write(&file, "{}\n").unwrap();
        } else {
            let _ = std::fs::remove_file(&file);
        }
    }

    fn account(&self, i: usize) -> Option<&str> {
        self.app.ai.sessions[i].account.as_deref()
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    fn known(&self) -> BTreeMap<String, AccountState> {
        limits::load_state(&self.state)
    }

    /// The switch of session `i` to `account` happened and its program printed.
    fn switched(&mut self, i: usize, account: Option<&str>) -> String {
        let want = account.map(str::to_string);
        // A team tab's switch first waits for its copy check (a local git run).
        let wait = if self.app.ai.sessions[i].team {
            CHECK_WAIT
        } else {
            WAIT
        };
        self.until_within(wait, "switch", |app| app.ai.sessions[i].account == want);
        let name = account.unwrap_or("default");
        wait_for(&self.app, i, |s| s.contains(&format!("ACCT:{name}")))
    }

    /// [`Env::switched`] for a switch whose limit event may still wait for a quiet second (see
    /// [`Env::until_ticking`]). Not for a run that takes long to end: the clock it moves would
    /// count against that run's own end deadline.
    fn switched_late(&mut self, i: usize, account: Option<&str>) -> String {
        let want = account.map(str::to_string);
        self.until_ticking(WAIT, "switch", |app| app.ai.sessions[i].account == want);
        let name = account.unwrap_or("default");
        wait_for(&self.app, i, |s| s.contains(&format!("ACCT:{name}")))
    }
}

/// Nobody holds account `name` (an exclusive hold can be taken now). Retried until [`WAIT`]: a
/// child that another test thread forks keeps a copy of a just-dropped hold's fd until its
/// exec, so a released account can look held for a moment under the parallel suite.
fn freed(state: &std::path::Path, name: &str) -> bool {
    let deadline = Instant::now() + WAIT;
    loop {
        if accounts::hold_exclusive(state, name).is_ok() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// claude with the accounts `named` (known to work, sharing the default history; the default
/// account itself was never used: the order after the last named one wraps to it), and a
/// state folder.
fn setup(named: &[&str]) -> Env {
    let reset = crate::ai_tests::screen_reset().0;
    setup_tool(
        "claude",
        &crate::ai_tests::with_screen_reset(AGENT, &reset),
        named,
    )
}

/// [`setup`] for `tool` (claude or codex) played by the script `agent`.
fn setup_tool(name: &str, agent: &str, named: &[&str]) -> Env {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state.clone());
    let bin = d.path().join(".bin");
    let agent = script(&bin, name, agent);
    app.settings.ai_tools[0] = tool(name, &agent, true);
    let history = if name == "codex" {
        ".home/.codex/sessions"
    } else {
        ".home/.claude/projects"
    };
    let shared = d.path().join(history);
    std::fs::create_dir_all(&shared).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700)).unwrap();
    app.ai
        .history_dirs
        .insert(name.into(), shared.canonicalize().unwrap());
    let mut known = BTreeMap::new();
    for account in named.iter().copied().chain(["default"]) {
        if account != "default" {
            accounts::create(&state, name, account).unwrap();
        }
        known.insert(
            format!("{name}/{account}"),
            AccountState {
                works: account != "default",
                ..Default::default()
            },
        );
    }
    limits::save_state(&state, &known).unwrap();
    switch::WALL_SKEW.with(|s| s.set(0));
    Env {
        d,
        app,
        state,
        bin,
        t: Instant::now(),
    }
}

fn clock(at: i64) -> String {
    usage::reset_clock(at, usage::now_secs(), Zone::local())
}

fn count(text: &str, what: &str) -> usize {
    text.matches(what).count()
}

/// QC S8b (task 2): the same as below on a LIVE SSH place with a local window, so the place being
/// reachable never lets a local account switch happen for a server session.
#[test]
fn s8b_limit_on_a_live_ssh_place_switches_nothing_local() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let server = e.app.places.test_add("bob@devbox");
    let _guards = e.app.places.test_set_live(server);
    e.app.ai.sessions[i].tab.set_place(server);
    let before = e.known();
    e.limit(i);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(i), Some("work"), "no switch");
    assert!(!e.app.ai.sessions[i].limit_seen);
    assert!(!e.notices().iter().any(|n| n.contains("limit")));
    assert_eq!(e.known(), before, "nothing recorded");
    assert!(!e.log().iter().any(|l| l == "start personal"));
}

/// S8b, USER-13: limits follow the session's own place. A session of an SSH workspace beside
/// this local window that shows a limit is never switched, recorded or noticed from here (it
/// runs on its server's own login); back on this machine the same tab switches as usual.
#[test]
fn limits_skip_a_session_of_an_ssh_place() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let server = e.app.places.test_add("bob@devbox");
    e.app.ai.sessions[i].tab.set_place(server);
    let before = e.known();
    e.limit(i);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(i), Some("work"), "no switch");
    assert!(!e.app.ai.sessions[i].limit_seen);
    assert!(
        !e.notices().iter().any(|n| n.contains("limit")),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.known(), before, "nothing recorded");
    assert!(
        !e.log().iter().any(|l| l == "start personal"),
        "{:?}",
        e.log()
    );
    // The same tab on this machine: the limit switches it.
    e.app.ai.sessions[i]
        .tab
        .set_place(crate::places::PlaceId::LOCAL);
    e.limit(i);
    e.switched(i, Some("personal"));
}

/// AC-6: the limit screen ends the run on `work`, the same tab runs `personal` with `--resume`
/// and the session's own id, the notice names both, and the continue prompt is typed once.
#[test]
fn switches_to_next_working_account_and_resumes() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let serial = e.app.ai.sessions[i].serial;
    e.app.ai.sessions[i].name = Some("fix".into());
    // Its 90 % warning was shown on `work`.
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 95.0,
            resets_at: Some(usage::now_secs() + 3600),
        }),
        ..Default::default()
    });
    usage::warn_high(&mut e.app, i, usage::now_secs(), Instant::now());
    assert!(!e.app.ai.sessions[i].high_warned.none());

    e.limit(i);
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(!text.contains("--continue"), "{text}");
    assert_eq!(e.app.ai.sessions.len(), 1, "the same tab");
    assert_eq!(e.app.ai.sessions[i].serial, serial);
    assert_eq!(e.app.ai.label(i), "fix@personal");
    assert_eq!(e.app.ai.sessions[i].root, canonical(&e.d));
    let until = e.known()["claude/work"].limited_until.unwrap();
    let want = format!(
        "switched from claude@work to claude@personal (claude@work limited until {})",
        clock(until)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    // The new account's windows are not the old one's (D36).
    let s = &e.app.ai.sessions[i];
    assert!(s.high_warned.none());
    let u = s.usage.as_ref().unwrap();
    assert_eq!(u.session_id.as_deref(), Some(ID));
    assert!(u.five_hour.is_none(), "work's usage is not personal's");
    assert!(!s.limit_seen);
    // The locks follow the account: `work` is free, `personal` is held.
    assert!(freed(&e.state, "work"));
    assert!(accounts::hold_exclusive(&e.state, "personal").is_err());

    // Not before the input box has been there for a quiet second.
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(900);
    assert_eq!(count(&e.log().join("\n"), "got personal"), 0);
    e.step(200);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    for _ in 0..5 {
        e.step(1100);
    }
    let log = e.log();
    assert_eq!(
        log,
        [
            "start work".to_string(),
            "got work limit".into(),
            "start personal".into(),
            format!("got personal {PROMPT}"),
        ],
        "one run after the other, the prompt once"
    );
}

/// P4-6 with the grant on (the product default): the run on the new account gets the workspace
/// roots open at the switch, `--add-dir` before `--settings`, on the same conversation.
#[test]
fn a_switch_carries_the_workspace_grant() {
    let mut e = setup(&["work", "personal"]);
    e.app.settings.ai_edit_all_workspaces = true;
    crate::ai::roots::tests::versioned(&e.bin.join("claude"));
    // Roots outside the project (the project holds the state folder: never granted, D143).
    let (t1, t2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (r1, r2) = (canonical(&t1), canonical(&t2));
    e.app.add_root(&r1).unwrap();
    let i = e.open(Some("work"), Some(ID));
    let first = e.app.ai.sessions[i].tab.screen_text().replace('\n', "");
    assert!(
        first.contains(&format!("ARGV:--add-dir|{}|--settings|", r1.display())),
        "{first}"
    );
    e.app.add_root(&r2).unwrap();
    e.limit(i);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    assert!(
        text.contains(&format!(
            "ARGV:--add-dir|{}|--add-dir|{}|--settings|",
            r1.display(),
            r2.display()
        )),
        "{text}"
    );
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
}

/// The switch from session `i` on `work` to `personal` happened by itself: the same
/// conversation resumed by id, and the continue prompt typed once with no key from the user.
fn resumed_and_continued(e: &mut Env, i: usize, first: &str) {
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(!text.contains("--continue"), "{text}");
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            format!("got work {first}"),
            "start personal".into(),
            format!("got personal {PROMPT}"),
        ]
    );
}

/// USER-7, D79: claude 2.1.332 at a subscription limit puts its limit dialog (`What do you want
/// to do?`, numbered choices) under the limit line in place of the input box; that screen is
/// the limit event and the session moves on by itself.
#[test]
fn the_limit_dialog_switches_and_continues() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    say(&e.app, i, "dialog");
    wait_for(&e.app, i, |s| s.contains("Enter to confirm"));
    e.step(0);
    e.step(1100);
    resumed_and_continued(&mut e, i, "dialog");
    let until = e.known()["claude/work"].limited_until;
    assert!(until.is_some_and(|t| t > usage::now_secs()), "{until:?}");
}

/// AC-20: only a background agent met the limit and the main session is back at its input box;
/// with its own report at 100 % that is the limit event, until the report's reset.
#[test]
fn background_agents_at_the_limit_switch_and_continue() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 3600;
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(reset),
        }),
        ..Default::default()
    });
    say(&e.app, i, "agents");
    wait_for(&e.app, i, |s| s.contains("agents failed"));
    e.step(0);
    e.step(1100);
    resumed_and_continued(&mut e, i, "agents");
    assert_eq!(e.known()["claude/work"].limited_until, Some(reset));
}

/// AC-20 without the report at 100 %: a background agent's 429 row is the agent's text and
/// switches nothing.
#[test]
fn background_agents_rows_alone_switch_nothing() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let pid = e.app.ai.sessions[i].tab.pid();
    say(&e.app, i, "agents");
    wait_for(&e.app, i, |s| s.contains("agents failed"));
    e.step(0);
    for _ in 0..4 {
        e.step(1100);
    }
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid);
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(e.log(), ["start work", "got work agents"]);
}

/// The screen ends with the empty input box (rule, `❯`, rule): the program has drawn all of it.
/// The continue prompt is typed after a quiet second of a finished screen; a test that steps
/// the clock while the box is half drawn (under load the reader can lag between its lines)
/// would see that second restart.
fn boxed(s: &str) -> bool {
    let rows: Vec<&str> = s
        .lines()
        .map(str::trim_end)
        .filter(|r| !r.is_empty())
        .collect();
    matches!(rows[..], [.., prompt, rule] if prompt == "❯" && rule.starts_with('─'))
}

/// A `stale` account's whole screen is drawn (the redraw is several writes): the old limit line
/// and, last, the empty input box.
fn redrawn(s: &str) -> bool {
    let rows: Vec<&str> = s
        .lines()
        .map(str::trim_end)
        .filter(|r| !r.is_empty())
        .collect();
    s.contains("hit your")
        && matches!(rows[..], [.., prompt, rule] if prompt == "❯" && rule.starts_with('─'))
}

/// USER-7 (QC A2 round 1): the account switched to resumes the conversation and draws its old
/// limit line again above the input box; after the continue prompt and its answer that line is
/// still there, above the new request. It is the old account's limit, not the new one's: one
/// switch, the new account keeps the session and is not recorded as limited.
#[test]
fn the_old_limit_line_redrawn_after_the_switch_is_no_new_limit() {
    let mut e = setup(&["work", "personal", "third"]);
    e.flag("stale", "personal");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("personal"));
    // The new run reports with the id: a limit of its own would count at once.
    e.app.ai.sessions[i].limit_watch.works_marked = true;
    // The whole redraw (it ends with the empty input box), then a quiet second.
    wait_for(&e.app, i, redrawn);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    for _ in 0..4 {
        e.step(1100);
    }
    assert_eq!(e.account(i), Some("personal"));
    assert!(!e.app.ai.sessions[i].limit_seen);
    assert_eq!(e.known()["claude/personal"].limited_until, None);
    assert!(
        !e.notices().iter().any(|n| n.starts_with("claude@personal")
            || n.contains("from claude@personal")
            || n.contains("accounts are limited")),
        "{:?}",
        e.notices()
    );
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work limit".into(),
            "start personal".into(),
            format!("got personal {PROMPT}"),
        ]
    );
}

/// USER-7: after the redrawn old limit line, a limit the new account meets later (its own line
/// under a later request) is a new event: the session moves on to the next account.
#[test]
fn a_later_limit_of_the_new_account_still_switches() {
    let mut e = setup(&["work", "personal", "third"]);
    e.flag("stale", "personal");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("personal"));
    e.app.ai.sessions[i].limit_watch.works_marked = true;
    // The whole redraw (it ends with the empty input box), then a quiet second.
    wait_for(&e.app, i, redrawn);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    // The answer's redraw ends with the input box; the next line is typed only once it is
    // there (the program reads it after drawing), not while the draw is half on the screen.
    wait_for(&e.app, i, redrawn);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(i), Some("personal"));
    e.limit(i);
    let text = e.switched(i, Some("third"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    let until = e.known()["claude/personal"].limited_until;
    assert!(until.is_some_and(|t| t > usage::now_secs()), "{until:?}");
}

/// USER-7 (live, 2026-11-28 20:20): claude at its limit (the exact live line) keeps drawing
/// under its limit dialog (a running timer), so the session is never quiet for a second; the
/// limit is still read (the same message on two reads while it draws) and the session moves on
/// by itself.
#[test]
fn a_limit_screen_that_keeps_drawing_still_switches() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    say(&e.app, i, "busy");
    wait_for(&e.app, i, |s| s.contains("background tasks"));
    // Every pass sees new output: never a quiet second.
    for _ in 0..20 {
        let before = e.app.ai.sessions[i].tab.screen_text();
        wait_for(&e.app, i, |s| s != before);
        e.step(700);
        if e.app.ai.sessions[i].switch.busy() {
            break;
        }
    }
    assert!(
        e.app.ai.sessions[i].switch.busy(),
        "no switch; notices {:?}",
        e.notices()
    );
    resumed_and_continued(&mut e, i, "busy");
}

/// D90: `account` is limited until `until` (a reset shown by the tool, or a guessed one).
fn seed_limit(e: &Env, account: &str, until: i64, guessed: bool) {
    let mut known = e.known();
    known.insert(
        format!("claude/{account}"),
        AccountState {
            works: true,
            limited_until: Some(until),
            sticky: false,
            guessed,
            ..Default::default()
        },
    );
    limits::save_state(&e.state, &known).unwrap();
}

/// D90: session `i` on `work` meets its limit (a line with no reset; its own report says the
/// window is full until `reset`, or nothing when `None`), read after a quiet second.
fn limit_until(e: &mut Env, i: usize, reset: Option<i64>) {
    if let Some(reset) = reset {
        e.app.ai.sessions[i].usage = Some(usage::Usage {
            session_id: Some(ID.into()),
            five_hour: Some(usage::Window {
                used_percentage: 100.0,
                resets_at: Some(reset),
            }),
            ..Default::default()
        });
    }
    say(&e.app, i, "bare");
    wait_for(&e.app, i, |s| s.matches('❯').count() >= 2);
    e.step(0);
    e.step(1100);
    assert!(e.app.ai.sessions[i].limit_seen);
}

/// D90: every other account is limited and the session's own reset is the earliest: the
/// session waits for it on the loop's clock, then its live run gets the continue prompt once
/// (no new run, no other account).
#[test]
fn all_limited_waits_for_the_reset_then_continues() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open(Some("work"), Some(ID));
    let pid = e.app.ai.sessions[i].tab.pid();
    let reset = usage::now_secs() + 120;
    limit_until(&mut e, i, Some(reset));
    assert!(e.app.ai.sessions[i].switch.waiting());
    let want = format!(
        "all claude accounts are limited — continuing at {} on claude@work",
        clock(reset)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    // Hidden panel: the wait goes on.
    e.app.ai.visible = false;
    e.step(100_000);
    assert_eq!(
        e.log(),
        ["start work", "got work bare"],
        "not before the reset"
    );
    e.step(60_000);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid, "the live run");
    assert_eq!(e.account(i), Some("work"));
    assert!(!e.app.ai.sessions[i].switch.waiting());
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
        ]
    );
}

/// D90: the earliest known reset is waited for, here another account's (the session's own and
/// a third one reset later); then the conversation is resumed there by id and continued.
#[test]
fn all_limited_waits_for_the_earliest_reset() {
    let mut e = setup(&["work", "personal", "third"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let soon = usage::now_secs() + 120;
    seed_limit(&e, "third", soon, false);
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 1800));
    let want = format!(
        "all claude accounts are limited — continuing at {} on claude@third",
        clock(soon)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    e.step(100_000);
    assert_eq!(e.account(i), Some("work"));
    e.step(60_000);
    let text = e.switched(i, Some("third"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            "start third".into(),
            format!("got third {PROMPT}"),
        ]
    );
}

/// A4a review (D90 after SEC-29): the account switched to was limited outside vr-ide and shows
/// its limit before its first report. No second switch at once, but the session waits for the
/// earliest known reset, here of the account it left, and resumes there by id when it passes.
#[test]
fn a_limit_right_after_the_switch_waits_for_the_left_accounts_reset() {
    let mut e = setup(&["work", "personal"]);
    e.flag("limited", "personal");
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 60;
    limit_until(&mut e, i, Some(reset));
    e.switched(i, Some("personal"));
    // Limited outside vr-ide until well after work's reset: whatever the time of day makes of
    // its screen's reset, the later reset is kept, so work's reset is the earliest.
    let theirs = usage::now_secs() + 7200;
    limits::update_state(&e.state, |m| {
        m.get_mut("claude/personal").unwrap().limited_until = Some(theirs);
    })
    .unwrap();
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| {
        s.contains("GOT:Continue") && s.contains("hit your")
    });
    e.step(0);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(i), Some("personal"));
    let notices = e.notices();
    assert!(
        notices.contains(
            &"claude@personal hit its limit right after the switch; not switching again".into()
        ),
        "{notices:?}"
    );
    assert!(
        e.app.ai.state_writes.load(&e.state)["claude/personal"]
            .limited_until
            .is_some_and(|t| t >= theirs)
    );
    assert_eq!(
        e.app.ai.sessions[i].switch.waits_until(),
        Some(reset),
        "{notices:?}"
    );
    let want = format!("continuing at {} on claude@work", clock(reset));
    assert!(notices.contains(&want), "{notices:?}");
    // Not before the reset; then back on work, the conversation resumed by id.
    e.step(30_000);
    assert_eq!(e.account(i), Some("personal"));
    e.asleep(60 + 31);
    let text = e.switched(i, Some("work"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert!(!e.app.ai.sessions[i].switch.waiting());
}

/// D90: the user typing into the waiting session ends the wait: nothing is typed or started
/// at the reset.
#[test]
fn the_wait_for_a_reset_ends_when_the_user_types() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 120));
    assert!(e.app.ai.sessions[i].switch.waiting());
    e.user_says(i, "hello");
    assert!(!e.app.ai.sessions[i].switch.waiting());
    e.step(200_000);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.log(), ["start work", "got work bare", "got work hello"]);
    assert_eq!(e.account(i), Some("work"));
}

/// D90: no reset is known for any account (all guessed): the notice only, no wait.
#[test]
fn all_limited_without_a_known_reset_does_not_wait() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, true);
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, None);
    assert!(!e.app.ai.sessions[i].switch.waiting());
    assert!(
        e.notices()
            .contains(&"all claude accounts are limited".to_string()),
        "{:?}",
        e.notices()
    );
    assert!(!e.notices().iter().any(|n| n.contains("continuing at")));
}

/// USER-7 (review, round 2): claude draws for over two seconds without a quiet one, then shows
/// its limit screen and goes still. The read that falls in the first second after the last
/// frame sees the limit once only; the still screen is read again after its quiet second and
/// the session moves on.
#[test]
fn a_limit_screen_that_goes_still_after_a_busy_spell_still_switches() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    e.settle(i, "ACCT:work");
    // Output on every pass, 0.7 s apart: 0, 0.7, 1.4 s.
    for (n, word) in ["one", "two", "three"].into_iter().enumerate() {
        say(&e.app, i, word);
        wait_for(&e.app, i, |s| s.contains(&format!("GOT:{word}")));
        e.step(if n == 0 { 0 } else { 700 });
    }
    // The limit screen, whole, then nothing more: the read at 2.1 s is 0 s after its frame.
    say(&e.app, i, "dialog");
    wait_for(&e.app, i, |s| s.contains("Enter to confirm"));
    e.step(700);
    assert!(!e.app.ai.sessions[i].limit_seen, "one read mid-drawing");
    e.step(1100);
    assert!(
        e.app.ai.sessions[i].limit_seen,
        "the still screen was not read again; notices {:?}",
        e.notices()
    );
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(e.log().iter().filter(|l| l.starts_with("start")).count(), 2);
}

/// D90: session 0 on `work` waits for its own reset `reset` seconds ahead; `personal` is
/// limited for an hour, `third` (when named) for two.
fn waiting_here(named: &[&str], reset: i64) -> (Env, usize) {
    let mut e = setup(named);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    if named.contains(&"third") {
        seed_limit(&e, "third", usage::now_secs() + 7200, false);
    }
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + reset));
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    (e, i)
}

impl Env {
    /// The machine sleeps for `secs`: the wall clock moves on, the loop's clock does not.
    fn asleep(&mut self, secs: i64) {
        switch::WALL_SKEW.with(|s| s.set(s.get() + secs));
        self.step(0);
    }
}

/// D90 (review, round 2): the wait is over when the wall clock passes the reset, however
/// little the loop's clock moved (it stops while the machine sleeps): the live run goes on at
/// the first pass after the sleep.
#[test]
fn the_wait_for_a_reset_follows_the_wall_clock() {
    let (mut e, i) = waiting_here(&["work", "personal"], 1800);
    // Asleep until just before the reset: not yet.
    e.asleep(1800 - 5);
    e.step(1100);
    assert!(e.app.ai.sessions[i].switch.waiting());
    assert_eq!(e.log(), ["start work", "got work bare"]);
    // Asleep past it (and the margin): the loop's clock has moved 1.1 s in all.
    e.asleep(5 + 31);
    assert!(!e.app.ai.sessions[i].switch.waiting());
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
        ]
    );
}

/// D90: the same for another account's reset: after the sleep its limit is over by the wall
/// clock, and the conversation is resumed there.
#[test]
fn the_wait_for_another_accounts_reset_follows_the_wall_clock() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 7200));
    assert!(e.app.ai.sessions[i].switch.waiting());
    e.asleep(3600 + 31);
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert_eq!(e.log(), ["start work", "got work bare", "start personal"]);
}

/// D90: claude shows the reset to the minute; the session's own report has it to the second
/// and that one is waited for.
#[test]
fn the_exact_reset_of_the_report_is_preferred() {
    let report = |at: Option<i64>| usage::Usage {
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: at,
        }),
        seven_day: Some(usage::Window {
            used_percentage: 40.0,
            resets_at: Some(900_000),
        }),
        ..Default::default()
    };
    assert_eq!(
        switch::exact(600_000, Some(&report(Some(600_045)))),
        600_045
    );
    assert_eq!(
        switch::exact(600_000, Some(&report(Some(599_970)))),
        599_970
    );
    // Another window's reset, or none: the shown one.
    assert_eq!(
        switch::exact(600_000, Some(&report(Some(600_060)))),
        600_000
    );
    assert_eq!(switch::exact(600_000, Some(&report(None))), 600_000);
    assert_eq!(switch::exact(600_000, None), 600_000);
}

/// D90: the reset shown on the screen (40 minutes away) is waited for; with the run's report
/// naming the same window's reset 45 s later, that second is.
#[test]
fn the_wait_uses_the_reports_second_of_the_shown_reset() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3 * 86_400, false);
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    let shown = e.app.ai.sessions[i].switch.waits_until().expect("waiting");
    assert_eq!(shown % 60, 0, "to the minute");
    e.user_says(i, "go");
    assert!(!e.app.ai.sessions[i].switch.waiting());
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(shown + 45),
        }),
        ..Default::default()
    });
    e.limit(i);
    assert_eq!(
        e.app.ai.sessions[i].switch.waits_until(),
        Some(shown + 45),
        "{:?}",
        e.notices()
    );
}

/// D90: claude's limit dialog is still open at the session's own reset: Esc closes it first,
/// then the input box gets the continue prompt.
#[test]
fn the_limit_dialog_is_closed_with_esc_at_the_reset() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 120;
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(reset),
        }),
        ..Default::default()
    });
    say(&e.app, i, "esc");
    wait_for(&e.app, i, |s| s.contains("Enter to confirm"));
    e.step(0);
    e.step(1100);
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    assert_eq!(e.log(), ["start work", "got work esc"], "no key yet");
    e.asleep(151);
    let bin = e.bin.clone();
    e.until("Esc read", |_| e_log(&bin).contains("key work 1b"));
    wait_for(&e.app, i, |s| {
        !s.contains("Enter to confirm") && s.contains('❯')
    });
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work esc".into(),
            "key work 1b".into(),
            format!("got work {PROMPT}"),
        ]
    );
}

fn e_log(bin: &std::path::Path) -> String {
    std::fs::read_to_string(bin.join("log")).unwrap_or_default()
}

/// The wait of session `i` is over and nothing happens at the reset.
fn no_wait_and_nothing_at_the_reset(e: &mut Env, i: usize) {
    assert!(!e.app.ai.sessions[i].switch.waiting());
    let before = e.log();
    e.asleep(200);
    e.step(200_000);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.log(), before, "nothing typed or started at the reset");
    assert!(
        !e.notices().iter().any(|n| n.contains("has reset")),
        "{:?}",
        e.notices()
    );
}

/// D90: a switch chosen by hand ends the wait.
#[test]
fn the_wait_for_a_reset_ends_at_a_manual_switch() {
    let (mut e, i) = waiting_here(&["work", "personal", "third"], 120);
    menu_choose(&mut e, i, Some("third"));
    e.switched(i, Some("third"));
    e.step(0);
    assert_eq!(e.log(), ["start work", "got work bare", "start third"]);
    no_wait_and_nothing_at_the_reset(&mut e, i);
    assert_eq!(e.account(i), Some("third"));
}

/// D90: turning auto-switch off for the session ends the wait.
#[test]
fn the_wait_for_a_reset_ends_when_auto_switch_is_turned_off() {
    let (mut e, i) = waiting_here(&["work", "personal"], 120);
    e.app.ai.active = i;
    slash(&mut e.app, "/ai autoswitch off").unwrap();
    e.step(0);
    no_wait_and_nothing_at_the_reset(&mut e, i);
    assert_eq!(e.log(), ["start work", "got work bare"]);
}

/// D90: the limited run ending ends the wait: an exited session is never started or typed to.
#[test]
fn the_wait_for_a_reset_ends_when_the_run_exits() {
    let (mut e, i) = waiting_here(&["work", "personal"], 120);
    e.app.ai.sessions[i].tab.hang_up();
    wait_exit(&e.app, i);
    e.step(0);
    no_wait_and_nothing_at_the_reset(&mut e, i);
    assert!(!e.app.ai.sessions[i].running());
}

/// D90: another run in the tab (started again by hand) ends the wait of the run before it.
#[test]
fn the_wait_for_a_reset_ends_when_the_run_is_replaced() {
    let (mut e, i) = waiting_here(&["work", "personal"], 120);
    rerun(&mut e, i);
    e.step(0);
    let bin = e.bin.clone();
    e.until("started again", |_| {
        e_log(&bin).matches("start work").count() == 2
    });
    no_wait_and_nothing_at_the_reset(&mut e, i);
    assert_eq!(e.log(), ["start work", "got work bare", "start work"]);
}

/// D90, SEC-29: going on at another account's reset is a start by a switch: it counts towards
/// the cap, and the limit after the third start in the window turns auto-switch off.
#[test]
fn a_resume_at_another_accounts_reset_counts_towards_the_cap() {
    let mut e = setup(&["work", "personal", "third"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    seed_limit(&e, "third", usage::now_secs() + 120, false);
    let i = e.open(Some("work"), Some(ID));
    // Two starts by a switch already in this window.
    let t = e.t;
    e.app.ai.sessions[i].switch.count_start(t);
    e.app.ai.sessions[i].switch.count_start(t);
    e.step(61_000);
    limit_until(&mut e, i, Some(usage::now_secs() + 1800));
    assert!(e.app.ai.sessions[i].switch.waiting());
    e.asleep(151);
    e.switched(i, Some("third"));
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    // A later limit there: the cap, no fourth start and no new wait.
    e.user_says(i, "go");
    e.step(61_000);
    e.limit(i);
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(e.account(i), Some("third"));
    assert!(!e.app.ai.sessions[i].auto_switch);
    assert!(!e.app.ai.sessions[i].switch.waiting());
    let off = "claude@third: 3 account switches in 30 minutes; auto-switch is off for this session (/ai autoswitch on turns it back on)";
    assert_eq!(count(&e.notices().join("\n"), off), 1, "{:?}", e.notices());
    assert_eq!(e.log().iter().filter(|l| l.starts_with("start")).count(), 2);
}

/// D94: an account passed over as busy (held by a window removing or setting it up) does not
/// stop the wait: the earliest known reset among the limited accounts, the session's own
/// included, is waited for.
#[test]
fn all_limited_but_a_busy_account_still_waits_for_the_earliest_reset() {
    let mut e = setup(&["work", "personal", "third"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let other_window = accounts::hold_exclusive(&e.state, "third").unwrap();
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 120;
    limit_until(&mut e, i, Some(reset));
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    let want = format!(
        "no other claude account is free — continuing at {} on claude@work",
        clock(reset)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    e.asleep(151);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
        ]
    );
    drop(other_window);
}

/// D94: an account passed over for another reason than its limit or a hold (never used here)
/// leaves the session to the user, as before: the notice names each reason, no wait.
#[test]
fn an_unused_account_among_the_limited_ones_does_not_wait() {
    let mut e = setup(&["work", "personal", "third"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    limits::update_state(&e.state, |m| {
        m.remove("claude/third");
    })
    .unwrap();
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 120));
    assert!(!e.app.ai.sessions[i].switch.waiting());
    assert!(
        e.notices()
            .iter()
            .any(|n| n.starts_with("no other claude account can be used now")),
        "{:?}",
        e.notices()
    );
}

/// D90: the live run of session `i`, continued on its own account, answers the prompt for the
/// `n`th time with its limit screen; that screen is read after a quiet second.
fn limited_again(e: &mut Env, i: usize, n: usize) {
    e.step(1100);
    wait_for(&e.app, i, |s| {
        s.contains(&format!("AGAIN:{n}")) && s.contains('❯') && s.trim_end().ends_with('─')
    });
    e.step(0);
    e.step(1100);
}

fn full_until(reset: i64) -> usage::Usage {
    usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(reset),
        }),
        ..Default::default()
    }
}

/// D90, USER-7 (review, round 3): the wall clock ran ahead, so the wait ended while the account
/// was still limited, and the continued run shows its limit again. That is a new limit event,
/// never a silent stop: with nothing left to wait for, the notice says every account is
/// limited, and nothing more is typed.
#[test]
fn a_limit_after_the_continue_on_the_own_account_is_a_new_event() {
    let mut e = setup(&["work", "personal"]);
    // No reset is known for the other account: after the session's own there is none to wait for.
    seed_limit(&e, "personal", usage::now_secs() + 3600, true);
    e.flag("again", "work");
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 1800));
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    let all = "all claude accounts are limited".to_string();
    assert!(!e.notices().contains(&all), "{:?}", e.notices());
    // The wall clock jumps past the reset; the account's window has not reset.
    e.asleep(1800 + 31);
    limited_again(&mut e, i, 1);
    assert!(
        e.notices().contains(&all),
        "the second limit went unsaid; notices {:?}",
        e.notices()
    );
    assert!(e.app.ai.sessions[i].limit_seen);
    assert!(!e.app.ai.sessions[i].switch.waiting());
    // No loop: without a new wait nothing is typed again, whatever the clocks do.
    e.asleep(86_400);
    e.step(200_000);
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
        ]
    );
}

/// D90, USER-7 (review, round 3): the window shown has reset, but a longer one (seven days) is
/// full: the continued run is limited again. The new event leads to a new wait, for the
/// earliest reset now known (another account's), and the session goes on there.
#[test]
fn a_longer_window_still_blocking_after_the_reset_gives_a_new_wait() {
    let mut e = setup(&["work", "personal"]);
    let other = usage::now_secs() + 3600;
    seed_limit(&e, "personal", other, false);
    e.flag("again", "work");
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 120));
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    // The run's report by the reset: the five-hour window is new, the seven-day one is full.
    let week = usage::now_secs() + 3 * 86_400;
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 0.0,
            resets_at: Some(usage::now_secs() + 5 * 3600),
        }),
        seven_day: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(week),
        }),
        ..Default::default()
    });
    e.asleep(151);
    limited_again(&mut e, i, 1);
    assert_eq!(
        e.app.ai.sessions[i].switch.waits_until(),
        Some(other),
        "no new wait after the second limit; notices {:?}",
        e.notices()
    );
    let waits: Vec<String> = e
        .notices()
        .into_iter()
        .filter(|n| n.contains("continuing at"))
        .collect();
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert!(waits[1].ends_with("on claude@personal"), "{waits:?}");
    assert_eq!(e.known()["claude/work"].limited_until, Some(week));
    assert_eq!(e.log().len(), 3, "one prompt: {:?}", e.log());
    // The other account's reset: the conversation is resumed there.
    e.asleep(3600);
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
            "start personal".into(),
        ]
    );
}

/// D90, SEC-29: no endless round of waits. Each new wait needs a new limit after a typed
/// prompt, and each continue typed at a reset counts as a start: the limit after the third
/// one in the window turns auto-switch off, with its notice, and nothing more is typed.
#[test]
fn continues_on_the_own_account_count_towards_the_cap() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3 * 86_400, false);
    e.flag("again", "work");
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 120));
    let mut slept = 0;
    for n in 1..=3 {
        assert!(
            e.app.ai.sessions[i].switch.waiting(),
            "before continue {n}: {:?}",
            e.notices()
        );
        // The run's next limit lasts two minutes from the time it wakes at.
        slept += 151;
        e.app.ai.sessions[i].usage = Some(full_until(usage::now_secs() + slept + 120));
        e.asleep(151);
        limited_again(&mut e, i, n);
    }
    assert!(!e.app.ai.sessions[i].auto_switch, "{:?}", e.notices());
    assert!(!e.app.ai.sessions[i].switch.waiting());
    let off = "claude@work: 3 account switches in 30 minutes; auto-switch is off for this session (/ai autoswitch on turns it back on)";
    assert_eq!(count(&e.notices().join("\n"), off), 1, "{:?}", e.notices());
    e.asleep(86_400);
    for _ in 0..3 {
        e.step(1100);
    }
    let prompts = e.log().iter().filter(|l| l.ends_with(PROMPT)).count();
    assert_eq!(prompts, 3, "{:?}", e.log());
    assert_eq!(e.log().iter().filter(|l| l.starts_with("start")).count(), 1);
}

/// D90 (review, round 3): the wall clock was set back during the wait, so it never reaches the
/// reset: the loop's clock ends the wait once it has counted the time to the reset and the
/// margin.
#[test]
fn the_wait_for_a_reset_ends_by_the_loops_clock_when_the_wall_clock_was_set_back() {
    let (mut e, i) = waiting_here(&["work", "personal"], 120);
    e.asleep(-3600);
    e.step(100_000);
    assert!(e.app.ai.sessions[i].switch.waiting());
    assert_eq!(
        e.log(),
        ["start work", "got work bare"],
        "not before the reset"
    );
    e.step(51_000);
    assert!(
        !e.app.ai.sessions[i].switch.waiting(),
        "151 s on the loop's clock, the reset was 120 s ahead"
    );
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work bare".into(),
            format!("got work {PROMPT}"),
        ]
    );
}

/// D90: the same for another account's reset: by the loop's clock its limit is over, whatever
/// the wall clock set back says, and the conversation is resumed there.
#[test]
fn the_wait_for_another_accounts_reset_ends_by_the_loops_clock_too() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 120, false);
    let i = e.open(Some("work"), Some(ID));
    limit_until(&mut e, i, Some(usage::now_secs() + 7200));
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    e.asleep(-3600);
    e.step(100_000);
    assert_eq!(e.account(i), Some("work"));
    e.step(51_000);
    let text = e.switched(i, Some("personal"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert_eq!(e.log(), ["start work", "got work bare", "start personal"]);
}

/// D64 (review, round 3): the tool draws for over two seconds without a quiet one, then shows
/// its login screen and goes still. The read mid-drawing acts on no login screen; the still
/// screen is read again after its quiet second and the account is marked as not working.
#[test]
fn a_login_screen_that_goes_still_after_a_busy_spell_is_read() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    e.settle(i, "ACCT:work");
    // Output on every pass, 0.7 s apart: 0, 0.7, 1.4 s.
    for (n, word) in ["one", "two", "three"].into_iter().enumerate() {
        say(&e.app, i, word);
        wait_for(&e.app, i, |s| s.contains(&format!("GOT:{word}")));
        e.step(if n == 0 { 0 } else { 700 });
    }
    // The login screen, then nothing more: the read at 2.1 s is 0 s after its frame.
    say(&e.app, i, "relogin");
    wait_for(&e.app, i, |s| s.contains("Select login method"));
    e.step(700);
    let works = |e: &Env| e.known().get("claude/work").is_some_and(|a| a.works);
    assert!(works(&e), "one read mid-drawing");
    e.step(1100);
    e.step(0);
    assert!(!works(&e), "the still login screen was not read again");
}

/// D94 (review, round 3): the wait notice is in the language in use, and says what is true:
/// with another account passed over as busy, not every account is limited.
#[test]
fn the_wait_notice_is_translated_and_true_for_a_busy_account() {
    let mut e = setup(&["work", "personal", "third"]);
    e.app.settings.language = crate::i18n::Lang::Vi;
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let other_window = accounts::hold_exclusive(&e.state, "third").unwrap();
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 120;
    limit_until(&mut e, i, Some(reset));
    let want = format!(
        "không còn tài khoản claude nào dùng được — tiếp tục lúc {} trên claude@work",
        clock(reset)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    drop(other_window);
    // Every other account limited: the notice may say so.
    let mut e = setup(&["work", "personal"]);
    e.app.settings.language = crate::i18n::Lang::Vi;
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open(Some("work"), Some(ID));
    let reset = usage::now_secs() + 120;
    limit_until(&mut e, i, Some(reset));
    let want = format!(
        "mọi tài khoản claude đều đã chạm giới hạn — tiếp tục lúc {} trên claude@work",
        clock(reset)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
}

/// Review focus 2 (SEC-31): two tabs of one account in one folder; the limited one resumes its
/// own id, the other one is not touched.
#[test]
fn switch_resumes_own_session_id_with_two_tabs() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    let b = e.open(Some("work"), Some(ID2));
    let pid_a = e.app.ai.sessions[a].tab.pid();
    e.limit(b);
    let text = e.switched(b, Some("personal"));
    assert!(text.contains(&format!("--resume|{ID2}|")), "{text}");
    assert!(!text.contains(ID), "{text}");
    assert_eq!(
        e.app.ai.sessions[a].tab.pid(),
        pid_a,
        "the other tab runs on"
    );
    assert_eq!(e.account(a), Some("work"));
    e.settle(b, "❯");
    wait_for(&e.app, b, |s| s.contains(&format!("GOT:{PROMPT}")));
    let other = e.app.ai.sessions[a].tab.screen_text();
    assert!(
        !other.contains("GOT:") && !other.contains("--resume"),
        "{other}"
    );
    assert!(!e.log().iter().any(|l| l.starts_with("got work Continue")));
}

/// Review focus 1 (AC-5): 100 % in the report without the limit screen (extra usage) is no limit
/// event: nothing is ended, nothing switched.
#[test]
fn no_switch_at_100_percent_without_limit_screen() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    let pid = e.app.ai.sessions[i].tab.pid();
    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(usage::now_secs() + 3600),
        }),
        ..Default::default()
    });
    say(&e.app, i, "work on");
    e.settle(i, "GOT:work on");
    for _ in 0..5 {
        e.step(1100);
    }
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid);
    assert!(e.app.ai.sessions[i].running());
    assert_eq!(e.account(i), Some("work"));
    assert!(!e.notices().iter().any(|n| n.contains("switched")));
    assert_eq!(e.log(), ["start work", "got work work on"]);
}

/// Review focus 3 (SEC-30 c): a key that reached the session after the limit — here while the
/// switch runs — and no prompt is typed.
#[test]
fn no_continue_prompt_after_user_input() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.app.ai.visible = true;
    e.app.ai.active = i;
    e.app.focus = Focus::Ai;
    press(&mut e.app, KeyCode::Char('x'));
    e.switched(i, Some("personal"));
    e.settle(i, "❯");
    for _ in 0..3 {
        e.step(1100);
    }
    e.step(30_000);
    assert!(
        !e.log().iter().any(|l| l.contains("Continue")),
        "{:?}",
        e.log()
    );
    assert!(!e.notices().iter().any(|n| n.contains("type to continue")));
}

/// A new run's screen seen while scrolled back is not read; back at the bottom it is read again
/// without waiting for more output, and the ready box gets the prompt.
#[test]
fn a_screen_skipped_while_scrolled_back_is_read_again() {
    let mut e = setup(&["work", "personal"]);
    e.flag("long", "personal");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    // Its `ACCT:` line has scrolled off: wait for the box under the 60 lines instead.
    e.until("switch", |app| {
        app.ai.sessions[i].account.as_deref() == Some("personal")
    });
    wait_for(&e.app, i, |s| s.contains("line 60") && s.contains("❯"));
    e.app.ai.sessions[i].tab.scroll_by(10);
    e.step(0);
    e.step(1100);
    e.step(1100);
    assert!(
        e.app.ai.sessions[i].switch.busy(),
        "nothing read while scrolled"
    );
    assert!(!e.log().iter().any(|l| l.starts_with("got personal")));
    e.app.ai.sessions[i].tab.scroll_to_bottom();
    // The view change may count as output: a quiet second after it, no new output from the run.
    e.step(1100);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
}

/// The same with the switch alone (no limit check in front of it to re-arm the quiet spell):
/// the scrolled-back rows are never read as the screen, and the screen is read once back at
/// the bottom although nothing new was printed.
#[test]
fn the_switch_alone_never_reads_a_scrolled_back_screen() {
    let mut e = setup(&["work", "personal"]);
    e.flag("long", "personal");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.until("switch", |app| {
        app.ai.sessions[i].account.as_deref() == Some("personal")
    });
    wait_for(&e.app, i, |s| s.contains("line 60") && s.contains("❯"));
    assert!(e.app.ai.sessions[i].switch.busy());
    e.app.ai.sessions[i].tab.scroll_by(10);
    let t = e.t;
    switch::tick(&mut e.app, t + Duration::from_millis(1100));
    switch::tick(&mut e.app, t + Duration::from_millis(2200));
    assert!(
        e.app.ai.sessions[i].switch.busy(),
        "not read while scrolled"
    );
    assert!(!e.log().iter().any(|l| l.starts_with("got personal")));
    e.app.ai.sessions[i].tab.scroll_to_bottom();
    switch::tick(&mut e.app, t + Duration::from_millis(3300));
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
}

/// A limit of the new run while its start is still watched (the user typed into it before the
/// continue prompt) is an event like any other: it is acted on, not used up silently.
#[test]
fn a_limit_while_the_new_run_starts_is_acted_on() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("personal"));
    assert!(e.app.ai.sessions[i].switch.busy(), "the start is watched");
    e.app.ai.visible = true;
    e.app.ai.active = i;
    e.app.focus = Focus::Ai;
    let before = e.app.ai.sessions[i]
        .tab
        .screen_text()
        .matches("hit your")
        .count();
    for c in "limit".chars() {
        press(&mut e.app, KeyCode::Char(c));
    }
    press(&mut e.app, KeyCode::Enter);
    wait_for(&e.app, i, |s| s.matches("hit your").count() > before);
    e.step(0);
    e.step(1100);
    let again = "claude@personal hit its limit right after the switch; not switching again";
    assert_eq!(
        count(&e.notices().join("\n"), again),
        1,
        "{:?}",
        e.notices()
    );
    assert!(!e.app.ai.sessions[i].switch.busy());
}

/// Review focus 4 (AC-7): the other accounts are limited or were never used: one notice naming
/// each with its reason (FR-1 F2: not "all limited", one was never used), the session stays as
/// it is.
#[test]
fn all_limited_notifies_and_keeps_session() {
    let mut e = setup(&["work", "personal", "fresh"]);
    let now = usage::now_secs();
    limits::update_state(&e.state, |m| {
        m.get_mut("claude/personal").unwrap().limited_until = Some(now + 600);
        let d = m.entry("claude/default".into()).or_default();
        d.works = true;
        d.limited_until = Some(now + 7200);
        m.remove("claude/fresh");
    })
    .unwrap();
    let i = e.open(Some("work"), Some(ID));
    let pid = e.app.ai.sessions[i].tab.pid();
    e.limit(i);
    for _ in 0..3 {
        e.step(1100);
    }
    let want = format!(
        "no other claude account can be used now (claude@fresh: not used in vr-ide yet; \
         claude@personal: limited until {})",
        clock(now + 600)
    );
    assert_eq!(
        count(&e.notices().join("\n"), &want),
        1,
        "{:?}",
        e.notices()
    );
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid);
    assert!(e.app.ai.sessions[i].running());
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(e.log(), ["start work", "got work limit"]);
    assert!(freed(&e.state, "personal"), "no hold left");
}

/// FR-1 F2, D90: with every account limited the notice names the earliest known reset and the
/// account it is on; the session's own reset counts (work: 40 minutes away; personal: two
/// days away).
#[test]
fn all_limited_names_the_earliest_reset() {
    let mut e = setup(&["work", "personal"]);
    let now = usage::now_secs();
    let later = now + 2 * 86_400;
    limits::update_state(&e.state, |m| {
        m.get_mut("claude/personal").unwrap().limited_until = Some(later);
        let d = m.entry("claude/default".into()).or_default();
        d.works = true;
        d.limited_until = Some(later + 60);
    })
    .unwrap();
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.step(1100);
    let own = e.known()["claude/work"].limited_until.unwrap();
    assert!(own < later);
    let want = format!(
        "all claude accounts are limited — continuing at {} on claude@work",
        clock(own)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    assert_eq!(e.account(i), Some("work"));
}

/// FR-1 F2: when the other accounts are skipped for other reasons than a limit, the notice
/// names each one with its reason instead of "all … limited".
#[test]
fn no_usable_account_names_each_reason() {
    let mut e = setup(&["work", "personal", "third", "fourth"]);
    let now = usage::now_secs();
    limits::update_state(&e.state, |m| {
        m.remove("claude/personal");
        m.get_mut("claude/fourth").unwrap().limited_until = Some(now + 600);
    })
    .unwrap();
    let other_window = accounts::hold_exclusive(&e.state, "third").unwrap();
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.step(1100);
    let want = format!(
        "no other claude account can be used now (claude@fourth: limited until {}; claude@personal: not used in vr-ide yet; \
         claude@third: busy (being removed or set up))",
        clock(now + 600)
    );
    assert!(e.notices().contains(&want), "{:?}", e.notices());
    assert!(
        !e.notices().iter().any(|n| n.starts_with("all claude")),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(e.log(), ["start work", "got work limit"]);
    drop(other_window);
}

/// AC-20 (revises AC-7), SEC-24: without an id, or with one that is not a canonical UUID, the
/// next account still takes over, on a new conversation: the id is never passed on, neither are
/// the continue arguments, a warning after the limit warning says the old conversation stays
/// on the account left, and nothing is typed into the new run.
#[test]
fn no_session_id_switches_to_a_new_conversation() {
    for id in [
        None,
        Some("--dangerously-skip-permissions"),
        Some("-x"),
        Some("abc-123"),
        Some("0F8E2C1A-7B3D-4E5F-9A1B-2C3D4E5F6A7B"),
        Some("0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b\n"),
    ] {
        let mut e = setup(&["work", "personal"]);
        let i = e.open(Some("work"), id);
        e.limit(i);
        let text = e.switched_late(i, Some("personal"));
        assert!(!text.contains("--resume"), "{id:?}: {text}");
        assert!(!text.contains("--continue"), "{id:?}: {text}");
        if let Some(id) = id {
            assert!(!text.contains(id.trim()), "{text}");
        }
        // FR-1 QP1: a warning after the limit warning it follows from.
        let notices = e.notices();
        let limit = notices
            .iter()
            .position(|n| n.contains("hit its usage limit"));
        let at = notices.iter().position(|n| {
            n.starts_with("switched from claude@work to claude@personal")
                && n.ends_with("; new conversation, the old one stays on claude@work")
        });
        assert!(limit.is_some() && at.is_some() && limit < at, "{notices:?}");
        assert_eq!(
            e.app.notices[at.unwrap()].level,
            crate::app::NoticeLevel::Warning
        );
        wait_for(&e.app, i, boxed);
        for _ in 0..4 {
            e.step(1100);
        }
        assert_eq!(
            e.log(),
            ["start work", "got work limit", "start personal"],
            "nothing typed into the new conversation"
        );
    }
}

/// FU-AUTOSW AC-1, AC-2: the switch at a limit takes the conversation along whenever the account
/// taken can open it (its history holds the transcript), whatever the tab's first start found
/// about its own history: that start may have found it unshared for a moment, and a later
/// start linked it. Same tab, name, folder and place; resumed by id; the continue prompt once.
#[test]
fn a_limit_switch_keeps_the_conversation_the_new_account_can_open() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    e.app.ai.sessions[i].shared = false;
    e.app.ai.sessions[i].name = Some("fix".into());
    let (serial, root) = (
        e.app.ai.sessions[i].serial,
        e.app.ai.sessions[i].root.clone(),
    );
    let place = e.app.ai.sessions[i].tab.place();
    e.limit(i);
    let text = e.switched(i, Some("personal"));
    // The argument row may wrap on the screen.
    let argv = squeeze(&text);
    assert!(argv.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(!argv.contains("--continue"), "{text}");
    assert_eq!(e.app.ai.sessions.len(), 1, "the same tab");
    let s = &e.app.ai.sessions[i];
    assert_eq!(s.serial, serial);
    assert_eq!(s.root, root);
    assert_eq!(s.tab.place(), place);
    assert_eq!(s.session_id(), Some(ID));
    assert_eq!(e.app.ai.label(i), "fix@personal", "its name kept");
    let notices = e.notices();
    assert!(
        notices
            .iter()
            .any(|n| n.starts_with("switched from claude@work to claude@personal")),
        "{notices:?}"
    );
    assert!(
        !notices.iter().any(|n| n.contains("new conversation")),
        "{notices:?}"
    );
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
}

/// FU-AUTOSW AC-3: a known id whose transcript the account taken cannot reach (not written yet,
/// or kept elsewhere) is never passed to `--resume`, where claude would only exit with "No
/// conversation found" and leave a dead tab: the run on the next account starts a new
/// conversation, one warning says the old one stays on the account left, nothing is typed.
#[test]
fn a_limit_switch_without_a_reachable_transcript_starts_new_with_one_notice() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open(Some("work"), Some(ID));
    assert!(
        e.app.ai.sessions[i].shared,
        "its start found the history shared"
    );
    e.transcript(ID, false);
    let (serial, root) = (
        e.app.ai.sessions[i].serial,
        e.app.ai.sessions[i].root.clone(),
    );
    e.limit(i);
    let text = e.switched_late(i, Some("personal"));
    let argv = squeeze(&text);
    assert!(!argv.contains("--resume"), "{text}");
    assert!(!argv.contains("--continue"), "{text}");
    assert!(!argv.contains(ID), "{text}");
    let s = &e.app.ai.sessions[i];
    assert!(s.running(), "a live run, not a dead tab");
    assert_eq!(s.mode, StartMode::New);
    assert_eq!(
        (s.serial, &s.root),
        (serial, &root),
        "the same tab and folder"
    );
    let notices = e.notices();
    let said: Vec<&String> = notices
        .iter()
        .filter(|n| n.contains("new conversation"))
        .collect();
    assert_eq!(said.len(), 1, "{notices:?}");
    assert!(
        said[0].starts_with("switched from claude@work to claude@personal")
            && said[0].ends_with("; new conversation, the old one stays on claude@work"),
        "{notices:?}"
    );
    wait_for(&e.app, i, boxed);
    for _ in 0..4 {
        e.step(1100);
    }
    assert_eq!(
        e.log(),
        ["start work", "got work limit", "start personal"],
        "nothing typed into the new conversation"
    );
}

/// AC-7: `/ai autoswitch off` for the session, or the setting, leaves the limit a notice; the
/// tab's label carries the mark while it is off.
#[test]
fn autoswitch_off_per_session() {
    for by_setting in [false, true] {
        let mut e = setup(&["work", "personal"]);
        e.app.settings.ai_auto_switch = !by_setting;
        let i = e.open(Some("work"), Some(ID));
        e.app.ai.active = i;
        assert_eq!(e.app.ai.sessions[i].auto_switch, !by_setting);
        if !by_setting {
            assert_eq!(switch::off_mark(&e.app.ai.sessions[i]), "");
            slash(&mut e.app, "/ai autoswitch off").unwrap();
            assert!(
                e.notices()
                    .contains(&"auto-switch off for claude@work".into())
            );
        }
        assert_eq!(switch::off_mark(&e.app.ai.sessions[i]), " ⊘");
        let pid = e.app.ai.sessions[i].tab.pid();
        e.limit(i);
        for _ in 0..3 {
            e.step(1100);
        }
        assert_eq!(e.app.ai.sessions[i].tab.pid(), pid);
        assert_eq!(e.account(i), Some("work"));
        assert!(
            e.notices()
                .iter()
                .any(|n| n.contains("hit its usage limit")),
            "{:?}",
            e.notices()
        );
        assert!(!e.notices().iter().any(|n| n.contains("switched")));
        // On again: the next limit event switches.
        slash(&mut e.app, "/ai autoswitch on").unwrap();
        assert_eq!(switch::off_mark(&e.app.ai.sessions[i]), "");
        e.user_says(i, "go");
        assert!(
            !e.app.ai.sessions[i].limit_seen,
            "answered: the event is over"
        );
        e.limit(i);
        e.switched(i, Some("personal"));
    }
    let mut e = setup(&[]);
    assert_eq!(
        slash(&mut e.app, "/ai autoswitch off").unwrap_err(),
        "/ai autoswitch: no AI session is active"
    );
    let i = e.open(None, None);
    e.app.ai.active = i;
    assert_eq!(
        slash(&mut e.app, "/ai autoswitch maybe").unwrap_err(),
        "/ai autoswitch takes on or off"
    );
}

/// AC-7, SEC-29: the target shows its login screen: it is marked not working, nothing is typed
/// into it, and the next account takes over.
#[test]
fn login_screen_target_is_skipped() {
    let mut e = setup(&["work", "personal", "third"]);
    e.flag("login", "personal");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("personal"));
    e.settle(i, "Select login method:");
    let text = e.switched(i, Some("third"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert!(!e.known().get("claude/personal").is_some_and(|a| a.works));
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    let log = e.log();
    assert!(
        !log.iter().any(|l| l.starts_with("got personal")),
        "{log:?}"
    );
    assert_eq!(count(&log.join("\n"), "got third"), 1, "{log:?}");
    let notices = e.notices();
    assert!(
        notices.contains(&"claude@personal is not logged in; trying the next account".into()),
        "{notices:?}"
    );
    assert!(
        notices.contains(&"switched from claude@personal to claude@third".into()),
        "{notices:?}"
    );
    assert!(freed(&e.state, "personal"));
    assert!(accounts::hold_exclusive(&e.state, "third").is_err());
}

/// SEC-28: the old run has ended before the new one starts, however long it takes to end.
#[test]
fn the_old_run_ends_before_the_new_one_starts() {
    let mut e = setup(&["work", "personal"]);
    e.flag("slow", "work");
    let i = e.open(Some("work"), Some(ID));
    let pid = e.app.ai.sessions[i].tab.pid();
    e.limit(i);
    // Hung up, still ending: nothing else runs, the account has not changed, Enter starts
    // nothing.
    e.step(100);
    assert_eq!(e.account(i), Some("work"));
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid);
    assert_eq!(e.log(), ["start work", "got work limit"]);
    e.switched(i, Some("personal"));
    assert_eq!(
        e.log(),
        ["start work", "got work limit", "end work", "start personal"]
    );
}

/// SEC-28: a run that ignores the hang-up is ended by force after five seconds, then the new one
/// starts.
#[test]
fn a_run_ignoring_the_hang_up_is_killed_after_five_seconds() {
    let mut e = setup(&["work", "personal"]);
    e.flag("deaf", "work");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    std::thread::sleep(Duration::from_millis(300));
    e.step(4800);
    assert!(
        e.app.ai.sessions[i].running(),
        "its five seconds are not over"
    );
    assert_eq!(e.account(i), Some("work"));
    e.step(300);
    e.switched(i, Some("personal"));
    assert_eq!(e.log(), ["start work", "got work limit", "start personal"]);
}

/// SEC-28: a run still there two seconds after the kill (a process the kill cannot reach, here
/// a tab whose kill does nothing) is not replaced: the switch is given up with a notice, the
/// session stays on its account and the target's hold is dropped.
#[test]
fn a_run_that_outlives_the_kill_is_not_switched() {
    use crate::commands::terminal::TermTab;
    use vr_term::{Grid, TermStatus};
    let mut e = setup(&["work", "personal"]);
    e.flag("deaf", "work");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    assert!(e.app.ai.sessions[i].switch.busy(), "switching");
    let fake = TermTab::fake(Grid::default(), "claude", TermStatus::Running);
    let real = std::mem::replace(&mut e.app.ai.sessions[i].tab, fake);
    e.step(5000);
    e.step(1900);
    assert!(e.app.ai.sessions[i].switch.busy(), "two seconds not over");
    e.step(100);
    assert!(!e.app.ai.sessions[i].switch.busy());
    assert_eq!(e.account(i), Some("work"));
    let gone = "claude@work did not end; not switched";
    assert_eq!(count(&e.notices().join("\n"), gone), 1, "{:?}", e.notices());
    assert!(freed(&e.state, "personal"), "the target's hold is dropped");
    e.step(60_000);
    assert_eq!(e.account(i), Some("work"), "no second attempt");
    assert!(
        !e.log().iter().any(|l| l.contains("personal")),
        "{:?}",
        e.log()
    );
    real.force_kill();
}

/// SEC-28: an account another window is removing (or setting up) cannot be held: the next one is
/// used; when the new run cannot start, the tab stays exited with a notice and no hold is left.
#[test]
fn a_target_that_cannot_be_held_is_skipped_and_a_failed_start_leaves_no_lock() {
    let mut e = setup(&["work", "personal", "third"]);
    let other_window = accounts::hold_exclusive(&e.state, "personal").unwrap();
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("third"));
    drop(other_window);

    let mut e = setup(&["work", "personal"]);
    e.flag("slow", "work");
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    // The program is gone when the old run has ended.
    std::fs::remove_file(e.bin.join("claude")).unwrap();
    e.until("old run over", |app| !app.ai.sessions[0].running());
    e.step(10);
    e.step(10);
    assert!(!e.app.ai.sessions[i].running(), "nothing started");
    assert_eq!(e.account(i), Some("work"));
    let notices = e.notices();
    assert!(
        notices
            .iter()
            .any(|n| n.starts_with("AI: switch to claude@personal failed: ")),
        "{notices:?}"
    );
    assert!(freed(&e.state, "personal"));
    assert!(freed(&e.state, "work"), "no hold left");
    assert_eq!(e.log().iter().filter(|l| l.starts_with("start")).count(), 1);
    // Enter starts it again by hand, on its account and conversation, with the hold back.
    script(&e.bin, "claude", AGENT);
    e.app.ai.visible = true;
    e.app.ai.active = i;
    e.app.focus = Focus::Ai;
    press(&mut e.app, KeyCode::Enter);
    let text = wait_for(&e.app, i, |s| s.contains("ACCT:work"));
    assert!(text.contains(&format!("--resume|{ID}|")), "{text}");
    assert!(
        accounts::hold_exclusive(&e.state, "work").is_err(),
        "held again"
    );
    crate::ai::close(&mut e.app, i);
    assert!(accounts::remove(&e.state, "personal").is_ok());
    assert!(
        accounts::remove(&e.state, "work").is_ok(),
        "a closed session holds nothing"
    );
}

/// SEC-29: limits on every account: three switches in thirty minutes, then auto-switch is off
/// for the session, with its mark and one notice; a limit right after a switch, before the new
/// account has reported, is not a new event.
#[test]
fn three_switches_in_thirty_minutes_then_notice_only() {
    let mut e = setup(&["work", "a", "b", "c", "d"]);
    for name in ["a", "b", "c", "d"] {
        e.flag("limited", name);
    }
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched_late(i, Some("a"));
    // The prompt is answered with the limit line at once: within a minute of the switch and
    // without a report from `a`, it does not count.
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| {
        s.contains("GOT:Continue") && s.contains("hit your")
    });
    e.step(0);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(i), Some("a"));
    assert!(
        e.notices()
            .contains(&"claude@a hit its limit right after the switch; not switching again".into()),
        "{:?}",
        e.notices()
    );
    // A later one counts: b.
    e.user_says(i, "go");
    e.step(61_000);
    e.limit(i);
    e.switched_late(i, Some("b"));
    // `b` has reported: its limit right after the prompt is a new event at once: c.
    e.app.ai.sessions[i].limit_watch.works_marked = true;
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| {
        s.contains("GOT:Continue") && s.contains("hit your")
    });
    e.step(0);
    e.step(1100);
    e.switched(i, Some("c"));
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| {
        s.contains("GOT:Continue") && s.contains("hit your")
    });
    e.step(0);
    e.step(1100);
    // And then no more.
    e.user_says(i, "go");
    e.step(61_000);
    e.limit(i);
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(e.account(i), Some("c"), "no fourth switch");
    assert!(e.app.ai.sessions[i].running());
    assert!(!e.app.ai.sessions[i].auto_switch);
    assert_eq!(switch::off_mark(&e.app.ai.sessions[i]), " ⊘");
    let off = "claude@c: 3 account switches in 30 minutes; auto-switch is off for this session (/ai autoswitch on turns it back on)";
    assert_eq!(count(&e.notices().join("\n"), off), 1, "{:?}", e.notices());
    assert_eq!(e.log().iter().filter(|l| l.starts_with("start")).count(), 4);
}

/// SEC-30: a folder trust question on the new account: nothing is typed, a notice says to.
/// With a tab of another agent active meanwhile, the prompt still lands only in the switched
/// session.
#[test]
fn the_prompt_goes_only_to_a_ready_input_box_of_that_session() {
    no_prompt_under(TRUST, "Quick safety");

    let mut e = setup(&["work", "personal"]);
    let other = e.open(None, None);
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    // The user looks at the other tab while the switch runs.
    e.app.ai.visible = true;
    e.app.ai.active = other;
    e.app.focus = Focus::Ai;
    e.switched(i, Some("personal"));
    e.settle(i, "❯");
    wait_for(&e.app, i, |s| s.contains(&format!("GOT:{PROMPT}")));
    let log = e.log();
    assert!(!log.iter().any(|l| l.starts_with("got default")), "{log:?}");
}

/// The folder trust dialog of claude 2.1.332.
const TRUST: &str = " Accessing workspace:\n\n /home/me/project\n\n Quick safety check: Is this a \
                     project you created or one you trust?\n\n \u{276f} 1. Yes, I trust this \
                     folder\n   2. No, exit\n";

/// The switch target starts with `dialog` (seen once `seen` is on screen) above its input box:
/// the continue prompt is never typed and one notice asks the user to.
fn no_prompt_under(dialog: &str, seen: &str) {
    let mut e = setup(&["work", "personal"]);
    e.dialog("personal", dialog);
    let i = e.open(Some("work"), Some(ID));
    e.limit(i);
    e.switched(i, Some("personal"));
    // The whole screen first: the dialog, then the input box under it (the program prints
    // them one after the other, and under load the reader can lag between the two). Only
    // then is the quiet second a quiet second of a finished screen.
    wait_for(&e.app, i, |s| boxed(s) && s.contains(seen));
    e.settle(i, seen);
    e.step(1100);
    e.step(30_000);
    let log = e.log();
    assert!(
        !log.iter().any(|l| l.starts_with("got personal")),
        "{dialog}: {log:?}"
    );
    let wait = "claude@personal is waiting: type to continue";
    let notices = e.notices().join("\n");
    assert_eq!(count(&notices, wait), 1, "{dialog}: {notices}");
}

/// SEC-30: the dialogs claude 2.1.332 can draw where its input box is (wording from its
/// strings), shown with no numbered choice: none of them gets the continue prompt.
#[test]
fn no_continue_prompt_while_a_dialog_is_on_screen() {
    for (dialog, seen) in [
        (
            " Quick safety check: Is this a project you created or one you trust?\n",
            "Quick safety",
        ),
        (" Accessing workspace:\n\n /home/me/project\n", "Accessing"),
        (
            " Security notes:\n  Claude can make mistakes.\n",
            "Security notes",
        ),
        (
            " WARNING: Claude Code running in Bypass Permissions mode\n",
            "WARNING",
        ),
        ("   No, exit\n \u{276f} Yes, I accept\n", "I accept"),
        (
            " Allow external CLAUDE.md file imports?\n",
            "Allow external",
        ),
        (" Use Claude Code's terminal setup?\n", "terminal setup"),
        (" New MCP server found in this project: db\n", "New MCP"),
    ] {
        no_prompt_under(dialog, seen);
    }
}

/// The resumed conversation shows its tail again, the old limit line included: that is no new
/// limit event until something was sent to the new run.
#[test]
fn a_replayed_limit_line_is_no_event_before_input() {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state.clone());
    let agent = script(
        &d.path().join(".bin"),
        "replay",
        "#!/bin/sh\nprintf \"  \\342\\216\\277  You've hit your 5-hour limit \\302\\267 resets 3pm\\n\"\n\
         while read l; do printf \"GOT\\n  \\342\\216\\277  You've hit your 5-hour limit \\302\\267 resets 3pm\\n\"; done\n",
    );
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(
        &mut app,
        &t,
        None,
        StartMode::Continue,
        &canonical(&d),
        None,
    )
    .unwrap();
    wait_for(&app, 0, |s| s.contains("hit your"));
    let t0 = Instant::now();
    pass(&mut app, t0);
    pass(&mut app, t0 + Duration::from_millis(1100));
    assert!(!app.ai.sessions[0].limit_seen, "the earlier run's line");
    assert!(limits::load_state(&state).is_empty());
    // After the user's own line it is the tool's answer.
    app.ai.visible = true;
    app.focus = Focus::Ai;
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| s.contains("GOT"));
    pass(&mut app, t0 + Duration::from_millis(2000));
    pass(&mut app, t0 + Duration::from_millis(3100));
    assert!(app.ai.sessions[0].limit_seen);
}

/// A start on "Choose earlier" opens the tool's own list: the keys and the Enter that pick a
/// conversation are no line sent to it, so the replayed tail's limit line is still no event;
/// a limit after the user's first own line is.
#[test]
fn a_replayed_limit_line_after_the_resume_list_is_no_event() {
    let (d, mut app) = ai_app();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state.clone());
    let agent = script(
        &d.path().join(".bin"),
        "picker",
        "#!/bin/sh\nlimit() { printf \"  \\342\\216\\277  You've hit your 5-hour limit \\302\\267 resets 3pm\\n\"; }\n\
         printf ' Resume a conversation\\n\\n \\342\\235\\257 earlier work\\n   other work\\n'\n\
         read pick\nprintf 'PICKED\\n'; limit\n\
         while read l; do [ -z \"$l\" ] && continue; printf 'GOT\\n'; limit; done\n",
    );
    app.settings.ai_tools[0] = tool("claude", &agent, true);
    let t = app.settings.ai_tools[0].clone();
    crate::ai::spawn_session(&mut app, &t, None, StartMode::Resume, &canonical(&d), None).unwrap();
    wait_for(&app, 0, |s| s.contains("other work"));
    // claude ignores an empty line, as this agent does: a second Enter in the list is no line.
    app.ai.visible = true;
    app.focus = Focus::Ai;
    let t0 = Instant::now();
    // Moving in the list, then a quiet read of it.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Up);
    pass(&mut app, t0);
    pass(&mut app, t0 + Duration::from_millis(1100));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| s.contains("PICKED") && s.contains("hit your"));
    pass(&mut app, t0 + Duration::from_millis(2000));
    pass(&mut app, t0 + Duration::from_millis(3100));
    pass(&mut app, t0 + Duration::from_millis(5000));
    assert!(!app.ai.sessions[0].limit_seen, "the earlier run's line");
    assert!(limits::load_state(&state).is_empty());
    assert!(
        app.notices.is_empty(),
        "{:?}",
        app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
    );
    // The user's own line: what follows is this run's.
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| s.contains("GOT"));
    pass(&mut app, t0 + Duration::from_millis(6000));
    pass(&mut app, t0 + Duration::from_millis(7100));
    assert!(app.ai.sessions[0].limit_seen);
}

// ---- codex (AC-8, SEC-32) ---------------------------------------------------------------------

/// A codex for the switch: names its account (from `CODEX_HOME`) and arguments, logs its start
/// and every line it is sent in `log`; on `turn <id>` it runs the `-c notify=[…]` program it was
/// given the way codex 0.144.1 does (argv, the JSON as the last item) with `<id>` as the
/// thread id; on `limit` it prints codex's limit line; on `quit` it ends. Accounts in `login`
/// show the sign-in screen. Resumed with an id listed in `missing`, it prints codex 0.144.1's
/// not-found sentence (as its binary holds it, no prefix) and exits; with one listed in `tail`, the conversation it shows again ends
/// with that line as text, then its input box follows.
const CODEX: &str = r#"#!/bin/sh
dir=${0%/*}
case $CODEX_HOME in */.state/accounts/*) acct=${CODEX_HOME##*/};; *) acct=default;; esac
has() { grep -qx "$acct" "$dir/$1" 2>/dev/null; }
echo "start $acct" >> "$dir/log"
printf 'ARGV:'; printf '%s|' "$@"; echo
printf 'ACCT:%s\n' "$acct"
notify=; prev=; resumed=
for a in "$@"; do
  if [ "$prev" = -c ]; then case $a in notify=*) notify=${a#notify=};; esac; fi
  if [ "$prev" = resume ]; then resumed=$a; fi
  prev=$a
done
item() { printf '%s' "$notify" | grep -o '"[^"]*"' | sed -n "$1p" | tr -d '"'; }
if [ -n "$resumed" ] && grep -qx "$resumed" "$dir/missing" 2>/dev/null; then
  printf 'No saved session found with ID %s. Run `codex resume` without an ID to choose from existing sessions.\n' "$resumed"
  exit 1
fi
if [ -n "$resumed" ] && grep -qx "$resumed" "$dir/tail" 2>/dev/null; then
  printf 'Error: No saved session found with ID %s. Run `codex resume` without an ID to choose from existing sessions.\n\n' "$resumed"
fi
if has login; then printf '  Sign in with ChatGPT to use Codex as part of your paid plan\n'
else printf '\342\200\272 Ask Codex to do anything\n'; fi
while read cmd; do
  echo "got $acct $cmd" >> "$dir/log"
  case $cmd in
    limit) printf "\342\226\240 You've hit your usage limit. Try again at 3:00 PM.\n";;
    quit) exit 0;;
    turn\ *) id=${cmd#turn }
      "$(item 1)" "$(item 2)" "$(item 3)" "{\"type\":\"agent-turn-complete\",\"thread-id\":\"$id\",\"cwd\":\"/w\",\"input-messages\":[\"secret\"]}"
      printf 'TURN:%s\n' "$id";;
    *) printf 'GOT:%s\n' "$cmd";;
  esac
done
"#;

/// Stands in for `vr-ide --ai-codex-notify <report> <json>` (the real one runs in
/// tests/statusline_helper.rs): writes the thread id, whatever it is, as the report's
/// `session_id`, so vr-ide's own checks on reading are what is tested here.
const CODEX_NOTIFY_STAND_IN: &str = r#"#!/bin/sh
[ $# -eq 3 ] && [ "$1" = --ai-codex-notify ] || exit 0
id=$(printf '%s' "$3" | sed -n 's/.*"thread-id":"\([^"]*\)".*/\1/p')
printf '{"session_id":"%s"}' "$id" > "$2"
"#;

fn setup_codex(named: &[&str]) -> Env {
    let mut e = setup_tool("codex", CODEX, named);
    let t = &mut e.app.settings.ai_tools[0];
    t.continue_args = vec!["resume".into(), "--last".into()];
    t.resume_args = vec!["resume".into()];
    e.app.ai.usage_exe = Some(script(&e.bin, "helper", CODEX_NOTIFY_STAND_IN));
    e
}

impl Env {
    /// Session `i` completes a turn whose notify payload names `id`; the loop reads the report.
    fn codex_turn(&mut self, i: usize, id: &str) {
        let reads = self.app.ai.usage_reads;
        say(&self.app, i, &format!("turn {id}"));
        wait_for(&self.app, i, |s| s.contains(&format!("TURN:{id}")));
        for _ in 0..20 {
            self.step(1100);
            if self.app.ai.usage_reads > reads {
                return;
            }
        }
        panic!("no report read; notices {:?}", self.notices());
    }

    /// Enter on session `i` (exited: its tool starts again), once no switch owns the tab.
    fn enter(&mut self, i: usize) {
        self.step(0);
        self.app.ai.visible = true;
        self.app.ai.active = i;
        self.app.focus = Focus::Ai;
        press(&mut self.app, KeyCode::Enter);
    }
}

/// AC-8, SEC-32: codex's id comes from the notify program vr-ide names in `-c notify=[…]`
/// (argv, the report under `ai-usage/`); a limit moves the tab to the next account with
/// `resume <id>` — never `resume --last` — and, codex's input box not being known, nothing is
/// typed: a notice says to type.
#[test]
fn codex_switch_resumes_by_id() {
    let mut e = setup_codex(&["work", "personal"]);
    let i = e.open(Some("work"), None);
    let first = e.app.ai.sessions[i].tab.screen_text().replace('\n', "");
    let report = e.app.ai.sessions[i]
        .usage_file
        .clone()
        .expect("a report path");
    assert!(report.starts_with(e.state.join(usage::DIR)), "{report:?}");
    let helper = e.app.ai.usage_exe.clone().unwrap();
    assert!(
        first.contains(&format!(
            "ARGV:-c|notify=[\"{}\", \"--ai-codex-notify\", \"{}\"]|--base|",
            helper.display(),
            report.display()
        )),
        "{first}"
    );
    assert_eq!(e.app.ai.sessions[i].session_id(), None);
    e.codex_turn(i, ID);
    assert_eq!(e.app.ai.sessions[i].session_id(), Some(ID));
    assert!(e.known()["codex/work"].works);

    e.limit(i);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    assert!(text.contains(&format!("|--base|resume|{ID}|")), "{text}");
    assert!(!text.contains("--last"), "{text}");
    let new_report = e.app.ai.sessions[i].usage_file.clone().unwrap();
    assert_ne!(new_report, report, "each run has its own report");
    assert!(!report.exists(), "the old run's files are gone");
    assert!(
        text.contains(&format!("\"{}\"]|", new_report.display())),
        "{text}"
    );
    let notices = e.notices();
    assert!(
        notices
            .iter()
            .any(|n| n.starts_with("switched from codex@work to codex@personal")),
        "{notices:?}"
    );
    assert_eq!(e.app.ai.sessions[i].session_id(), Some(ID));
    for _ in 0..30 {
        e.step(1100);
    }
    assert!(
        e.notices()
            .contains(&"codex@personal is waiting: type to continue".into()),
        "{:?}",
        e.notices()
    );
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            format!("got work turn {ID}"),
            "got work limit".into(),
            "start personal".into(),
        ],
        "nothing typed into the new run"
    );
}

/// SEC-24, SEC-32: a thread id that is no canonical UUID (here an option codex would obey) is
/// never kept nor passed on: the next account takes over on a new conversation (AC-20), without
/// `resume` and its continue arguments.
#[test]
fn codex_forged_thread_id_is_not_resumed() {
    const FORGED: &str = "--dangerously-bypass-approvals-and-sandbox";
    let mut e = setup_codex(&["work", "personal"]);
    let i = e.open(Some("work"), None);
    e.codex_turn(i, FORGED);
    assert_eq!(e.app.ai.sessions[i].session_id(), None);
    e.limit(i);
    e.until("switch", |app| {
        app.ai.sessions[i].account.as_deref() == Some("personal")
    });
    let text = wait_for(&e.app, i, |s| s.contains("ACCT:personal"));
    let argv = text
        .lines()
        .rfind(|l| l.starts_with("ARGV:"))
        .unwrap_or_default();
    assert!(!argv.contains(FORGED), "{argv}");
    assert!(!argv.contains("resume"), "{argv}");
    assert!(
        e.notices()
            .iter()
            .any(|n| n.ends_with("; new conversation, the old one stays on codex@work")),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.log().last().map(String::as_str), Some("start personal"));
}

/// A codex target showing its sign-in screen is not working: the next account is taken.
#[test]
fn codex_login_screen_target_is_skipped() {
    let mut e = setup_codex(&["work", "personal", "third"]);
    e.flag("login", "personal");
    let i = e.open(Some("work"), None);
    e.codex_turn(i, ID);
    e.limit(i);
    e.switched(i, Some("personal"));
    e.settle(i, "Sign in with ChatGPT");
    let text = e.switched(i, Some("third")).replace('\n', "");
    assert!(text.contains(&format!("|resume|{ID}|")), "{text}");
    assert!(!e.known().get("codex/personal").is_some_and(|a| a.works));
}

/// D62: codex reports only after a finished turn, so a run resumed by id that ends before one is
/// no sign the conversation is missing: Enter and the session file keep the id.
#[test]
fn codex_keeps_its_id_when_a_resumed_run_ends_without_a_turn() {
    let mut e = setup_codex(&["work", "personal"]);
    let i = e.open(Some("work"), None);
    e.codex_turn(i, ID);
    e.limit(i);
    e.switched(i, Some("personal"));
    say(&e.app, i, "quit");
    wait_exit(&e.app, i);
    e.step(0);
    assert_eq!(
        crate::ai::restore::capture(&e.app).sessions[i].session_id,
        ID
    );
    e.enter(i);
    let text = wait_for(&e.app, i, |s| s.contains("ACCT:")).replace('\n', "");
    assert!(text.contains(&format!("|--base|resume|{ID}|")), "{text}");
    assert!(!text.contains("--last"), "{text}");
    assert_eq!(count(&e.log().join("\n"), "start personal"), 2);
}

/// D62: codex's own not-found line drops the id; the next start is a new conversation, never
/// `resume --last` (which could pick another tab's conversation). The line is recognised at
/// every panel width, also where a wrap falls on one of its spaces (a row loses its trailing
/// blanks).
#[test]
fn codex_drops_an_id_it_did_not_find_and_starts_new() {
    for width in [10, 16, 24, 30, 35, 80] {
        let mut e = setup_codex(&["work", "personal"]);
        let i = e.open(Some("work"), None);
        e.codex_turn(i, ID);
        e.flag("missing", ID);
        // The limit is read on the wide screen; the run on `personal` starts `width` wide.
        say(&e.app, i, "limit");
        wait_for(&e.app, i, |s| s.contains("hit your"));
        e.app.layout.ai = ratatui::layout::Rect::new(0, 0, width, 81);
        e.step(0);
        e.step(1100);
        e.until("switch", |app| {
            app.ai.sessions[i].account.as_deref() == Some("personal")
        });
        wait_for(&e.app, i, |s| {
            squeeze(s).contains(&squeeze(&format!("No saved session found with ID {ID}.")))
        });
        wait_exit(&e.app, i);
        e.step(0);
        assert_eq!(
            crate::ai::restore::capture(&e.app).sessions[i].session_id,
            "",
            "width {width}"
        );
        e.enter(i);
        let text = wait_for(&e.app, i, |s| s.contains("ACCT:")).replace('\n', "");
        assert!(text.contains("|--base|"), "width {width}: {text}");
        assert!(
            !text.contains("resume"),
            "width {width}, neither the id nor --last: {text}"
        );
        assert_eq!(e.app.ai.sessions[i].session_id(), None, "width {width}");
        assert_eq!(e.app.ai.sessions[i].mode, StartMode::New, "width {width}");
    }
}

/// D62: only codex's exit message counts. A resumed conversation whose tail merely shows the
/// not-found line, quit before an answer, keeps its id.
#[test]
fn codex_keeps_its_id_when_only_the_conversation_mentions_not_found() {
    let mut e = setup_codex(&["work", "personal"]);
    let i = e.open(Some("work"), None);
    e.codex_turn(i, ID);
    e.flag("tail", ID);
    e.limit(i);
    e.switched(i, Some("personal"));
    say(&e.app, i, "quit");
    wait_exit(&e.app, i);
    e.step(0);
    assert!(
        e.app.ai.sessions[i]
            .tab
            .screen_text()
            .contains("No saved session found with ID"),
        "the tail is on screen"
    );
    assert_eq!(
        crate::ai::restore::capture(&e.app).sessions[i].session_id,
        ID
    );
    e.enter(i);
    let text = wait_for(&e.app, i, |s| s.contains("ACCT:")).replace('\n', "");
    assert!(text.contains(&format!("|--base|resume|{ID}|")), "{text}");
}

/// FR-1 C1 (b): a codex tab that never reported an id (quit before its first turn) is never
/// started again with `resume --last`, which could open another tab's conversation: Enter and a
/// restored tab start a new conversation, with an info notice.
#[test]
fn codex_without_an_id_starts_new_never_resume_last() {
    let mut e = setup_codex(&["work"]);
    let i = e.open(Some("work"), None);
    say(&e.app, i, "quit");
    wait_exit(&e.app, i);
    e.enter(i);
    let notice = "codex@work: conversation id not known; started a new conversation";
    assert!(e.notices().contains(&notice.into()), "{:?}", e.notices());
    let text = wait_for(&e.app, i, |s| s.contains("ACCT:")).replace('\n', "");
    assert!(!text.contains("resume"), "{text}");
    assert_eq!(e.app.ai.sessions[i].mode, StartMode::New);

    let root = canonical(&e.d);
    let entry = AiSession {
        tool: "codex".into(),
        account: "work".into(),
        folder: root,
        ..Default::default()
    };
    let state = AiSection {
        shown: true,
        width: None,
        sessions: vec![entry],
    };
    e.app.notices.clear();
    crate::ai::restore::restore(&mut e.app, &state);
    let j = e.app.ai.sessions.len() - 1;
    let text = wait_for(&e.app, j, |s| s.contains("ACCT:")).replace('\n', "");
    assert!(!text.contains("resume"), "{text}");
    assert!(e.notices().contains(&notice.into()), "{:?}", e.notices());
}

/// FR-1 C2: a codex run started by id (here by a switch) whose first report carries that same id
/// still counts as this run's first report: it marks the run and the account working.
#[test]
fn codex_first_report_of_a_run_started_by_id_marks_it_working() {
    let mut e = setup_codex(&["work", "personal"]);
    let i = e.open(Some("work"), None);
    e.codex_turn(i, ID);
    e.limit(i);
    e.switched(i, Some("personal"));
    // What was known of `personal` is gone meanwhile (another window removed and re-added it).
    limits::update_state(&e.state, |m| {
        m.remove("codex/personal");
    })
    .unwrap();
    assert!(!e.app.ai.sessions[i].limit_watch.works_marked);
    e.codex_turn(i, ID);
    assert!(e.app.ai.sessions[i].limit_watch.works_marked);
    assert!(
        e.known().get("codex/personal").is_some_and(|a| a.works),
        "{:?}",
        e.known()
    );
}

/// `text` with every blank removed.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

// ---- restart and restore by id (SEC-31, D5) ---------------------------------------------------

const QUICK: &str = "#!/bin/sh\nprintf RAN:; printf '%s|' \"$@\"; echo\n";

/// Enter on an exited session whose id is known resumes that conversation, not the folder's
/// latest; a run started by id that ended without reporting (it had a report channel) is not
/// tried by id again.
#[test]
fn restart_resumes_by_the_known_id_and_falls_back_after_a_failed_resume() {
    let (d, mut app) = ai_app();
    let quick = script(d.path(), "quick", QUICK);
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    app.ai.state_dir = Some(state);
    app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_exit(&app, 0);
    wait_for(&app, 0, |s| s.contains("|--base|"));
    assert!(app.ai.sessions[0].usage_file.is_some(), "a report channel");
    app.ai.sessions[0].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        ..Default::default()
    });
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 0, |s| s.contains("|--base|--"));
    assert!(text.contains(&format!("|--base|--resume|{ID}|")), "{text}");
    assert!(!text.contains("--continue"), "{text}");
    assert_eq!(app.ai.sessions[0].mode, StartMode::Continue);
    // That run ended without a report (claude: "No conversation found"): the id is given up,
    // and the next start is a new conversation: `--continue` could open another tab's (FR-1
    // QP2, D88).
    wait_exit(&app, 0);
    // The session file keeps it (D89): reopened, it is tried and refused again, never
    // `--continue`.
    assert_eq!(crate::ai::restore::capture(&app).sessions[0].session_id, ID);
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 0, |s| s.contains("|--base|"));
    assert!(
        !text.contains("--continue") && !text.contains("--resume"),
        "{text}"
    );
    assert_eq!(app.ai.sessions[0].mode, StartMode::New);
    assert_eq!(app.ai.sessions[0].usage.as_ref().unwrap().session_id, None);
    let notice = "claude: conversation id not known; started a new conversation";
    assert!(
        app.notices.iter().any(|n| n.text == notice),
        "{:?}",
        app.notices
    );

    // FR-1 C1 (a): a run with no report channel (no state folder here) never reports, so its
    // exit is no sign the id was refused: the id stays for Enter and the session file.
    let (d, mut app) = ai_app();
    let quick = script(d.path(), "quick", QUICK);
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_exit(&app, 0);
    assert!(app.ai.sessions[0].usage_file.is_none());
    app.ai.sessions[0].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        ..Default::default()
    });
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| {
        s.contains(&format!("RAN:--base|--resume|{ID}|"))
    });
    wait_exit(&app, 0);
    assert_eq!(crate::ai::restore::capture(&app).sessions[0].session_id, ID);
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 0, |s| {
        s.contains(&format!("RAN:--base|--resume|{ID}|"))
    });
    assert!(!text.contains("--continue"), "{text}");

    // An id that is no canonical UUID never reaches the arguments.
    let (d, mut app) = ai_app();
    let quick = script(d.path(), "quick", QUICK);
    app.settings.ai_tools[0] = tool("claude", &quick, true);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_exit(&app, 0);
    app.ai.sessions[0].usage = Some(usage::Usage {
        session_id: Some("--dangerously-skip-permissions".into()),
        ..Default::default()
    });
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 0, |s| s.contains("RAN:--base|--"));
    assert!(text.contains("RAN:--base|--continue|"), "{text}");
    assert!(!text.contains("dangerously"), "{text}");
}

/// Prints its arguments; resumed by id, it then ends with claude's own not-found message
/// (the sentence as claude's binary holds it).
const MISSING: &str = "#!/bin/sh\nprintf RAN:; printf '%s|' \"$@\"; echo\n\
    if [ \"$2\" = --resume ]; then echo \"No conversation found with session ID: $3\"; fi\n";

/// FR-1 QP1 (D85): a claude run with no report channel, started by id, that exited on claude's
/// own not-found message for that id gives the id up: Enter and the session file no longer use
/// it. (An exit without that message keeps the id: the test above.)
#[test]
fn claude_without_a_report_channel_drops_an_id_it_did_not_find() {
    let (d, mut app) = ai_app();
    let missing = script(d.path(), "missing", MISSING);
    app.settings.ai_tools[0] = tool("claude", &missing, true);
    crate::ai::open_tool(&mut app, "claude").unwrap();
    wait_exit(&app, 0);
    assert!(app.ai.sessions[0].usage_file.is_none(), "no report channel");
    app.ai.sessions[0].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        ..Default::default()
    });
    press(&mut app, KeyCode::Enter);
    wait_for(&app, 0, |s| {
        squeeze(s).contains(&squeeze(&format!(
            "No conversation found with session ID: {ID}"
        )))
    });
    wait_exit(&app, 0);
    // FR-1 R1 (D89): the session file keeps the refused id: an empty one would reopen with
    // `--continue`, which could be another tab's conversation.
    let saved = crate::ai::restore::capture(&app);
    assert_eq!(saved.sessions[0].session_id, ID);
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, 0, |s| s.contains("RAN:--base|"));
    assert!(
        !text.contains("--resume") && !text.contains("--continue"),
        "{text}"
    );
    assert_eq!(app.ai.sessions[0].session_id(), None);
    assert_eq!(app.ai.sessions[0].mode, StartMode::New);
    let notice = "claude: conversation id not known; started a new conversation";
    assert!(
        app.notices.iter().any(|n| n.text == notice),
        "{:?}",
        app.notices
    );

    // Reopened from that file: the id is tried (and refused again), never `--continue`; Enter
    // then starts a new conversation (D88).
    wait_exit(&app, 0);
    crate::ai::restore::restore(&mut app, &saved);
    let j = app.ai.sessions.len() - 1;
    let text = wait_for(&app, j, |s| {
        squeeze(s).contains(&squeeze(&format!(
            "No conversation found with session ID: {ID}"
        )))
    });
    assert!(
        text.contains(&format!("RAN:--base|--resume|{ID}|")),
        "{text}"
    );
    assert!(!text.contains("--continue"), "{text}");
    wait_exit(&app, j);
    app.ai.active = j;
    press(&mut app, KeyCode::Enter);
    let text = wait_for(&app, j, |s| s.contains("RAN:--base|"));
    assert!(
        !text.contains("--resume") && !text.contains("--continue"),
        "{text}"
    );
    assert_eq!(app.ai.sessions[j].mode, StartMode::New);
}

/// FR-1 QP1 (D86): while another program holds the account-state lock, the first report waits
/// for it (at most 150 ms) and the next ones within the back-off do not wait at all; the run's
/// unsaved `works` is written by the first report after it.
#[test]
fn a_busy_state_lock_is_waited_for_once() {
    use rustix::fs::{FlockOperation, Mode, OFlags};
    let mut e = setup(&["work"]);
    let i = e.open(Some("work"), Some(ID));
    limits::update_state(&e.state, |m| {
        m.get_mut("claude/work").unwrap().works = false;
    })
    .unwrap();
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC;
    let other = rustix::fs::open(
        e.state.join(limits::STATE_LOCK),
        flags,
        Mode::RUSR | Mode::WUSR,
    )
    .unwrap();
    rustix::fs::flock(&other, FlockOperation::LockExclusive).unwrap();
    let t0 = Instant::now();
    limits::on_report(&mut e.app, i);
    assert!(
        t0.elapsed() >= Duration::from_millis(150),
        "{:?}",
        t0.elapsed()
    );
    let t1 = Instant::now();
    limits::on_report(&mut e.app, i);
    limits::on_report(&mut e.app, i);
    assert!(
        t1.elapsed() < Duration::from_millis(50),
        "{:?}",
        t1.elapsed()
    );
    drop(other);
    limits::on_report(&mut e.app, i);
    let works = |e: &Env| e.known().get("claude/work").is_some_and(|a| a.works);
    assert!(!works(&e), "within the back-off");
    // The back-off is over: the run's `works` was kept unsaved and is written now.
    e.app.ai.state_writes.busy_until = Some(Instant::now());
    limits::on_report(&mut e.app, i);
    assert!(works(&e));
    assert_eq!(e.app.ai.state_writes.busy_until, None);
}

/// FR-1 R1 (D90): a limit seen while state writes are backed off (another program held the
/// lock) is kept pending: another session's switch skips that account meanwhile, and the record
/// is written by the first state update after the back-off.
#[test]
fn a_limit_during_the_back_off_is_kept_and_written_after() {
    use rustix::fs::{FlockOperation, Mode, OFlags};
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    e.app.ai.sessions[a].auto_switch = false;
    let b = e.open(Some("personal"), Some(ID2));
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC;
    let other = rustix::fs::open(
        e.state.join(limits::STATE_LOCK),
        flags,
        Mode::RUSR | Mode::WUSR,
    )
    .unwrap();
    rustix::fs::flock(&other, FlockOperation::LockExclusive).unwrap();
    e.limit(a);
    // The limit event can still wait for a quiet second on a loaded machine; the lock must be
    // held until a pass has acted on it.
    e.until_ticking(WAIT, "the limit met the held lock", |app| {
        app.ai.state_writes.busy_until.is_some()
    });
    drop(other);
    assert!(e.app.ai.state_writes.busy_until.is_some());
    let limited = |e: &Env, key: &str| {
        e.known()
            .get(key)
            .is_some_and(|s| s.limited_until.is_some())
    };
    assert!(!limited(&e, "claude/work"), "not written yet");
    // The back-off is still on: `personal`'s limit is kept too, and `work` is not chosen.
    e.limit(b);
    e.step(1100);
    e.step(1100);
    assert_eq!(e.account(b), Some("personal"), "{:?}", e.notices());
    assert!(
        !e.notices().iter().any(|n| n.contains("switched")),
        "{:?}",
        e.notices()
    );
    assert!(!limited(&e, "claude/work") && !limited(&e, "claude/personal"));
    // The back-off is over: both records land at the next pass.
    e.app.ai.state_writes.busy_until = Some(Instant::now());
    e.step(0);
    assert!(limited(&e, "claude/work"), "{:?}", e.known());
    assert!(limited(&e, "claude/personal"), "{:?}", e.known());
    assert_eq!(e.app.ai.state_writes.busy_until, None);
}

/// SEC-31 verify: two tabs in one folder with ids X and Y come back each on its own
/// conversation; the id is kept in the session file's section and dropped when it is not a
/// canonical UUID.
#[test]
fn restore_resumes_each_tab_by_its_stored_id() {
    let (d, mut app) = ai_app();
    let root = canonical(&d);
    let entry = |id: &str, label: &str| AiSession {
        tool: "claude".into(),
        folder: root.clone(),
        label: label.into(),
        session_id: id.into(),
        ..Default::default()
    };
    let state = AiSection {
        shown: true,
        width: None,
        sessions: vec![entry(ID, "x"), entry(ID2, "y"), entry("", "z")],
    };
    crate::ai::restore::restore(&mut app, &state);
    assert_eq!(app.ai.sessions.len(), 3);
    for (i, want) in [
        format!("ARGV:--base|--resume|{ID}|"),
        format!("ARGV:--base|--resume|{ID2}|"),
        "ARGV:--base|--continue|".to_string(),
    ]
    .iter()
    .enumerate()
    {
        let text = wait_for(&app, i, |s| s.contains("VRIDE:"));
        assert!(text.contains(want), "{text}");
    }
    // Until a run reports, the id it was started with is what the file keeps.
    let saved = crate::ai::restore::capture(&app);
    let ids: Vec<&str> = saved
        .sessions
        .iter()
        .map(|s| s.session_id.as_str())
        .collect();
    assert_eq!(ids, [ID, ID2, ""]);
}

// ---- switch chosen in the tab menu (AC-12, D14) -----------------------------------------------

/// Chooses `account` in the tab menu of session `i` with Enter, at the loop's time.
fn menu_choose(e: &mut Env, i: usize, account: Option<&str>) {
    use crate::ai::tab_menu::Row;
    e.app.ai.visible = true;
    e.app.focus = Focus::Ai;
    crate::ai::tab_menu::open(&mut e.app, i, (0, 0));
    let m = e.app.ai.menu.as_mut().expect("menu open");
    m.selected = m
        .rows
        .iter()
        .position(|r| matches!(r, Row::Account { name, .. } if Some(name.as_str()) == account))
        .expect("account row");
    let enter =
        crossterm::event::KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
    e.app.handle_key_at(enter, e.t);
}

/// R1, AC-T15: a fake run with two switches, one at a limit and one by the user. Each goes into
/// vr-ide's run log with its time, from, to and reason (the limit one with the account's reset
/// and last usage), and the report written once the board is all done lists both.
#[test]
fn both_switches_of_a_run_reach_the_run_log_and_the_report() {
    use crate::ai::run_log::{self, Event, Reason};
    let mut e = setup(&["work", "personal"]);
    // vr-ide's own state folder is private (as `recovery::create_private_dir` makes it).
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&e.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let i = e.open(Some("work"), Some(ID));
    e.app.ai.account_usage.insert(
        "claude/work".into(),
        usage::Usage {
            five_hour: Some(usage::Window {
                used_percentage: 97.0,
                resets_at: Some(usage::now_secs() + 3600),
            }),
            ..Default::default()
        },
    );
    let before = usage::now_secs();
    e.limit(i);
    e.switched(i, Some("personal"));
    // The first switch is over once the new run got its continue prompt; a menu choice before
    // that would land on a switch still under way.
    e.until_screen(i, &format!("GOT:{PROMPT}"));
    menu_choose(&mut e, i, Some("work"));
    e.switched(i, Some("work"));
    let after = usage::now_secs();

    let log = run_log::read(&e.state).unwrap();
    let switches: Vec<&Event> = log
        .events
        .iter()
        .filter(|ev| matches!(ev, Event::Switch { .. }))
        .collect();
    assert_eq!(switches.len(), 2, "{:?}", log.events);
    let until = e.known()["claude/work"].limited_until;
    let Event::Switch {
        at,
        tool,
        from,
        to,
        reason,
        limited_until,
        from_five_hour,
        ..
    } = switches[0]
    else {
        unreachable!()
    };
    assert!((before..=after).contains(at));
    assert_eq!(
        (tool.as_str(), from.as_deref(), to.as_deref(), *reason),
        ("claude", Some("work"), Some("personal"), Reason::Limit)
    );
    assert_eq!(*limited_until, until);
    assert_eq!(*from_five_hour, Some(97.0));
    let Event::Switch {
        from, to, reason, ..
    } = switches[1]
    else {
        unreachable!()
    };
    assert_eq!(
        (from.as_deref(), to.as_deref(), *reason),
        (Some("personal"), Some("work"), Reason::User)
    );

    let ws = canonical(&e.d).join(".ai-dev-team/workspace");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("02_tasks.md"),
        "| ID | Title | Status |\n|---|---|---|\n| T1 | the run | done |\n",
    )
    .unwrap();
    e.step(10_000);
    let report = std::fs::read_to_string(ws.join("run-report.md")).unwrap();
    for want in [
        "| T1 | the run | done |",
        "| claude@work | claude@personal | usage limit (until ",
        "| claude@personal | claude@work | chosen by the user |",
    ] {
        assert!(report.contains(want), "missing {want:?} in\n{report}");
    }
}

/// AC-12: an idle tab moves to the chosen account through the switch's steps: the old run ends,
/// the same tab resumes its own conversation by id on the new account, the label names it, the
/// holds follow; the other tab is untouched and nothing is typed into the new run.
#[test]
fn menu_switch_restarts_the_tab_on_the_chosen_account() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    let b = e.open(Some("work"), Some(ID2));
    let other = e.app.ai.sessions[b].tab.pid();
    e.settle(a, "ACCT:work");
    menu_choose(&mut e, a, Some("personal"));
    assert!(e.app.ai.menu.is_none());
    assert!(e.app.dialog.is_none(), "an idle agent is not asked about");
    let text = e.switched(a, Some("personal"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(!text.contains("--continue"), "{text}");
    assert_eq!(e.app.ai.sessions.len(), 2, "the same tab");
    assert_eq!(e.app.ai.label(a), "claude@personal");
    let bar = crate::ui::ai_view::tab_bar(&e.app, 120);
    assert!(
        bar.tabs[0].label.starts_with(" 1 claude@personal"),
        "{}",
        bar.tabs[0].label
    );
    assert_eq!(
        e.app.ai.sessions[b].tab.pid(),
        other,
        "the other tab keeps its run"
    );
    assert_eq!(e.account(b), Some("work"));
    assert!(
        e.notices()
            .contains(&"switched from claude@work to claude@personal".to_string()),
        "{:?}",
        e.notices()
    );
    // `personal` is held by the tab now, `work` still by the other tab.
    assert!(accounts::hold_exclusive(&e.state, "personal").is_err());
    assert!(accounts::hold_exclusive(&e.state, "work").is_err());
    wait_for(&e.app, a, boxed);
    for _ in 0..5 {
        e.step(1100);
    }
    let log = e.log();
    assert_eq!(
        log,
        ["start work", "start work", "start personal"],
        "one run after the other, nothing typed"
    );
    assert!(
        e.app.ai.sessions[a].auto_switch,
        "a chosen switch leaves auto-switch alone"
    );
    // Back to work the same way.
    e.settle(a, "ACCT:personal");
    menu_choose(&mut e, a, Some("work"));
    let text = e.switched(a, Some("work"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert_eq!(e.app.ai.label(a), "claude@work");
    assert!(freed(&e.state, "personal"));
}

/// D65 (A1): a busy agent (it printed within the last second) is switched at once, like an idle
/// one: no question, the run ends and the same conversation goes on on the chosen account.
#[test]
fn menu_switch_of_a_busy_agent_switches_at_once() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    say(&e.app, a, "hello");
    wait_for(&e.app, a, |s| s.contains("GOT:hello"));
    e.step(0);
    assert!(
        !e.app.ai.sessions[a].limit_watch.quiet(e.t),
        "the agent counts as busy"
    );
    menu_choose(&mut e, a, Some("personal"));
    assert!(e.app.dialog.is_none(), "no question");
    let text = e.switched(a, Some("personal"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(text.contains("ACCT:personal"), "{text}");
    assert_eq!(e.app.ai.label(a), "claude@personal");
}

/// D65 (A1): without a conversation id the tab cannot take its conversation along: the chosen
/// account starts a new one (never `--continue`, which would pick the folder's latest
/// conversation of any tab and account) and one notice says the old one stays where it was.
#[test]
fn menu_switch_without_an_id_starts_new_on_the_chosen_account() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), None);
    e.settle(a, "ACCT:work");
    menu_choose(&mut e, a, Some("personal"));
    let text = e.switched(a, Some("personal"));
    let argv = text.lines().find(|l| l.starts_with("ARGV:")).unwrap_or("");
    assert!(!argv.contains("--continue"), "{text}");
    assert!(!argv.contains("--resume"), "{text}");
    assert!(
        e.notices().contains(
            &"claude@personal: new conversation; the old one stays on claude@work".to_string()
        ),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.app.ai.sessions[a].mode, StartMode::New);

    // An id known but with no transcript in any history (this tab was opened without one, so
    // none was written) is not resumed elsewhere either: a new conversation, not a refusal.
    e.app.ai.sessions[a].usage = Some(usage::Usage {
        session_id: Some(ID.to_string()),
        ..Default::default()
    });
    e.settle(a, "ACCT:personal");
    menu_choose(&mut e, a, Some("work"));
    let text = e.switched(a, Some("work"));
    let argv = text
        .lines()
        .rev()
        .find(|l| l.starts_with("ARGV:"))
        .unwrap_or("");
    assert!(!argv.contains("--resume"), "{text}");
    assert!(
        e.notices().contains(
            &"claude@work: new conversation; the old one stays on claude@personal".to_string()
        ),
        "{:?}",
        e.notices()
    );
}

/// BUG-ACCSW AC-1, AC-2: the conversation goes along whenever the chosen account can open it,
/// whatever the tab's start once found about its history (the flag is set at the first start
/// only; a later start of the account linked it and moved its transcripts to the shared
/// history). The tab keeps its name and folder.
#[test]
fn menu_switch_keeps_the_conversation_the_new_account_can_open() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    e.app.ai.sessions[a].shared = false;
    e.app.ai.sessions[a].name = Some("mine".into());
    let root = e.app.ai.sessions[a].root.clone();
    e.settle(a, "ACCT:work");
    menu_choose(&mut e, a, Some("personal"));
    let text = e.switched(a, Some("personal"));
    // The argument row wraps on the screen.
    let argv = squeeze(&text);
    assert!(argv.contains(&format!("--resume|{ID}|")), "{text}");
    assert_eq!(e.app.ai.sessions.len(), 1, "the same tab");
    assert_eq!(e.app.ai.label(a), "mine@personal", "its name kept");
    assert_eq!(e.app.ai.sessions[a].root, root);
    assert_eq!(e.app.ai.sessions[a].session_id(), Some(ID));
    assert!(
        e.notices()
            .contains(&"switched from claude@work to claude@personal".to_string()),
        "{:?}",
        e.notices()
    );
}

/// BUG-ACCSW AC-3: a known id whose transcript the chosen account cannot reach (not written
/// yet, or kept elsewhere) is not passed to `--resume`, where claude would only exit with "No
/// conversation found" and leave a dead tab: the run starts a new conversation and one notice
/// says the old one stays on the account left.
#[test]
fn menu_switch_without_a_reachable_transcript_starts_new_with_one_notice() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    e.transcript(ID, false);
    e.settle(a, "ACCT:work");
    menu_choose(&mut e, a, Some("personal"));
    let text = e.switched(a, Some("personal"));
    let argv = squeeze(&text);
    assert!(!argv.contains("--resume"), "{text}");
    assert!(!argv.contains("--continue"), "{text}");
    assert!(e.app.ai.sessions[a].running(), "a live run, not a dead tab");
    assert_eq!(e.app.ai.sessions[a].mode, StartMode::New);
    let said = "claude@personal: new conversation; the old one stays on claude@work";
    assert_eq!(
        e.notices().iter().filter(|n| n.as_str() == said).count(),
        1,
        "{:?}",
        e.notices()
    );
}

/// BUG-ACCSW AC-3: the chosen account opens only what its own history entry holds. Its entry is
/// linked to another folder (left as found: "links elsewhere"), so the transcript in the shared
/// history is out of its reach: no `--resume` (claude would refuse the id), no `--continue`, a
/// new conversation and exactly one notice.
#[test]
fn menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    let entry = accounts::path_of(&e.state, "personal")
        .unwrap()
        .join("projects");
    if entry.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        std::fs::remove_dir_all(&entry).unwrap();
    } else {
        let _ = std::fs::remove_file(&entry);
    }
    let elsewhere = e.d.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &entry).unwrap();
    let kept = e.app.ai.history_dirs["claude"]
        .join("-proj")
        .join(format!("{ID}.jsonl"));
    assert!(kept.is_file(), "the shared history holds the transcript");
    e.settle(a, "ACCT:work");
    menu_choose(&mut e, a, Some("personal"));
    let text = e.switched(a, Some("personal"));
    let argv = squeeze(&text);
    assert!(!argv.contains("--resume"), "{text}");
    assert!(!argv.contains("--continue"), "{text}");
    assert!(e.app.ai.sessions[a].running(), "a live run, not a dead tab");
    assert_eq!(e.app.ai.sessions[a].mode, StartMode::New);
    let said = "claude@personal: new conversation; the old one stays on claude@work";
    assert_eq!(
        e.notices().iter().filter(|n| n.as_str() == said).count(),
        1,
        "{:?}",
        e.notices()
    );
    assert_eq!(
        std::fs::read_link(&entry).unwrap(),
        elsewhere,
        "left as found"
    );
    assert!(kept.is_file(), "the old conversation stays");
}

/// D63 (A1): the tab menu lists the tool's named accounts only (no `default`), so a tab can
/// never be moved onto the tool's own config by the menu.
#[test]
fn menu_lists_named_accounts_only() {
    use crate::ai::tab_menu::Row;
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    crate::ai::tab_menu::open(&mut e.app, a, (0, 0));
    let names: Vec<String> = e
        .app
        .ai
        .menu
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Account { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["personal", "work"]);
}

/// An exited tab starts on the chosen account at once; a target that cannot be held is refused
/// before the run is touched (SEC-28) and the tab stays as it was.
#[test]
fn menu_switch_of_an_exited_tab_and_a_refused_target() {
    let mut e = setup(&["work", "personal"]);
    let a = e.open(Some("work"), Some(ID));
    e.settle(a, "ACCT:work");
    let lock = accounts::hold_exclusive(&e.state, "personal").unwrap();
    let pid = e.app.ai.sessions[a].tab.pid();
    menu_choose(&mut e, a, Some("personal"));
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("claude@personal: busy")),
        "{:?}",
        e.notices()
    );
    e.step(6000);
    assert_eq!(e.account(a), Some("work"));
    assert_eq!(e.app.ai.sessions[a].tab.pid(), pid, "not hung up");
    drop(lock);

    e.app.ai.sessions[a].tab.hang_up();
    wait_exit(&e.app, a);
    e.step(0);
    menu_choose(&mut e, a, Some("personal"));
    assert!(e.app.dialog.is_none());
    let text = e.switched(a, Some("personal"));
    assert!(text.contains(&format!("--base|--resume|{ID}|")), "{text}");
    assert!(e.app.ai.sessions[a].running());
    assert!(freed(&e.state, "work"), "work is let go");
}

/// Ends session `i`'s run and starts it again with Enter (a new run, a new pid).
fn rerun(e: &mut Env, i: usize) {
    let old = e.app.ai.sessions[i].tab.pid();
    e.app.ai.sessions[i].tab.hang_up();
    wait_exit(&e.app, i);
    e.step(0);
    e.app.ai.visible = true;
    e.app.ai.active = i;
    e.app.focus = Focus::Ai;
    let enter =
        crossterm::event::KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
    e.app.handle_key_at(enter, e.t);
    assert!(e.app.ai.sessions[i].running(), "started again");
    assert_ne!(e.app.ai.sessions[i].tab.pid(), old, "a new run");
}

/// Close answered after the asked-about run changed: a replaced run stays with a notice; a run
/// that simply ended is closed (an exited tab needs no asking).
#[test]
fn menu_close_answered_after_the_run_changed() {
    let mut e = setup(&["work"]);
    let a = e.open(None, Some(ID));
    crate::ai::close_asking(&mut e.app, a);
    let d = e.app.dialog.take().expect("a running session asks");
    rerun(&mut e, a);
    crate::commands::dialog::answer(&mut e.app, d, crate::ui::dialog::Outcome::Chosen(0));
    assert_eq!(e.app.ai.sessions.len(), 1, "the new run is not closed");
    assert!(
        e.notices()
            .contains(&"claude: its run changed; not closed".to_string()),
        "{:?}",
        e.notices()
    );

    crate::ai::close_asking(&mut e.app, a);
    let d = e.app.dialog.take().expect("running again: asks");
    e.app.ai.sessions[a].tab.hang_up();
    wait_exit(&e.app, a);
    e.step(0);
    crate::commands::dialog::answer(&mut e.app, d, crate::ui::dialog::Outcome::Chosen(0));
    assert!(e.app.ai.sessions.is_empty(), "the ended run is closed");
}

/// Runs a slash command as the palette's Enter does.
fn slash(app: &mut App, input: &str) -> Result<(), String> {
    let (c, arg) = crate::commands::slash::parse(crate::i18n::Lang::En, input)?;
    (c.run)(app, &arg)
}

/// A6 (user, 13:50): `personal` hit its limit long ago (the 5-hour one, then the weekly one),
/// and that reset passed while vr-ide was closed: the earlier run's record, its used-up usage
/// and this run's last report on it all still say 100 %. A limit on `work` switches to
/// `personal` by itself, and its tab menu row does not show the stale 100 %.
#[test]
fn an_account_whose_limit_reset_is_switched_to() {
    for (window, sticky) in [("five_hour", false), ("seven_day", true)] {
        let mut e = setup(&["work", "personal"]);
        let now = usage::now_secs();
        let reset = now - 600;
        let text = serde_json::json!({
            "claude/work": {"works": true},
            "claude/personal": {
                "works": true,
                "limited_until": reset,
                "sticky": sticky,
                "usage": {window: {"used_percentage": 100, "resets_at": reset}, "as_of": reset - 3600},
            },
        });
        std::fs::write(e.state.join(limits::STATE_FILE), text.to_string()).unwrap();
        let full = usage::Window {
            used_percentage: 100.0,
            resets_at: Some(reset),
        };
        let mut stale = usage::Usage::default();
        match window {
            "five_hour" => stale.five_hour = Some(full),
            _ => stale.seven_day = Some(full),
        }
        e.app
            .ai
            .account_usage
            .insert("claude/personal".into(), stale);
        let i = e.open(Some("work"), Some(ID));
        e.limit(i);
        e.switched(i, Some("personal"));
        let row = e.app.ai.account_usage["claude/personal"].clone();
        assert!(
            [row.five_hour, row.seven_day]
                .into_iter()
                .flatten()
                .all(|w| w.used_percentage == 0.0),
            "{window}: {row:?}"
        );
        let kept = e.known()["claude/personal"];
        assert_eq!(kept.limited_until, None, "{window}");
        assert!(
            kept.usage.is_some_and(|u| u
                .at(now)
                .usage()
                .five_hour
                .is_none_or(|w| w.used_percentage == 0.0)
                && u.at(now)
                    .usage()
                    .seven_day
                    .is_none_or(|w| w.used_percentage == 0.0)),
            "{window}: {kept:?}"
        );
    }
}

// ---- the team kind across a switch (T4b, AC-T3, SEC-T8, SEC-T11) -------------------------------

impl Env {
    /// A team session ("AI: Start Team") on `account` whose conversation id is `id`. The state
    /// folder is made 0700 first, as vr-ide makes it (the team's copy refuses a looser one).
    fn open_team(&mut self, account: Option<&str>, id: Option<&str>) -> usize {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&self.state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let t = self.app.settings.ai_tools[0].clone();
        let root = canonical(&self.d);
        // P4-2a: the team run on the fixture's snapshot, pinned in a run record.
        let src = crate::ai::plugin_fixture::install(&mut self.app, &self.state);
        let snap = src
            .wait_first(std::time::Duration::from_secs(20))
            .snapshot
            .expect("the fixture's snapshot");
        let run = crate::ai::run_record::RunId::fresh();
        crate::ai::run_record::write(&self.state, &run, &snap.commit).unwrap();
        crate::ai::spawn_kind(
            &mut self.app,
            &t,
            account.map(str::to_string),
            crate::ai::spawn::Start::Mode(StartMode::New),
            &root,
            Some("team".into()),
            crate::ai::spawn::Kind::Team {
                plugin_dir: &snap.path,
            },
        )
        .unwrap();
        drop(snap);
        let i = self.app.ai.sessions.len() - 1;
        self.app.ai.sessions[i].run = Some(run);
        self.app.ai.sessions[i].usage = id.map(|id| usage::Usage {
            session_id: Some(id.to_string()),
            ..Default::default()
        });
        // As in `open`: a conversation under way has its transcript in the account's history.
        if let Some(id) = id {
            self.transcript(id, true);
        }
        wait_for(&self.app, i, |s| s.contains("ACCT:"));
        i
    }

    fn team_pair(&self) -> String {
        let dir = crate::ai::plugin_fixture::snap_dir(&self.state);
        format!("--plugin-dir|{}|", dir.display())
    }
}

/// AC-T3, SEC-T8, SEC-T11 (USER-7 A2 flow): a team tab at its limit moves to the next account
/// as a team tab: the copy is checked off the UI thread, the run resumes the conversation by id
/// with `--plugin-dir` and without the first prompt; the continue prompt is typed once as for
/// any switch.
#[test]
fn a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let first = wait_for(&e.app, i, |s| s.contains("ACCT:work")).replace('\n', "");
    assert!(first.contains(&e.team_pair()), "{first}");
    assert!(
        first.contains(&format!("|--|{}|", crate::ai::spawn::TEAM_PROMPT)),
        "{first}"
    );

    e.limit(i);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    let line = &text[text.rfind("ARGV:").unwrap()..];
    assert!(
        line.contains(&format!("{}--base|--resume|{ID}|", e.team_pair())),
        "{line}"
    );
    assert!(!line.contains(crate::ai::spawn::TEAM_PROMPT), "{line}");
    assert_eq!(line.matches("--plugin-dir").count(), 1, "{line}");
    let s = &e.app.ai.sessions[i];
    assert!(s.team, "still a team tab");
    assert_eq!(e.app.ai.label(i), "team@personal");
    assert!(e.app.ai.team_start.is_empty());
    assert_eq!(crate::ai::restore::capture(&e.app).sessions[i].kind, "team");

    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    e.until_screen(i, &format!("GOT:{PROMPT}"));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work limit".into(),
            "start personal".into(),
            format!("got personal {PROMPT}"),
        ],
        "the first prompt is never typed; the continue prompt once"
    );
}

/// SEC-T11: a team tab whose conversation cannot go along (no id) falls back to a new team
/// conversation on the next account: `--plugin-dir` and the first prompt again, nothing typed.
#[test]
fn a_team_tab_switching_without_an_id_starts_a_new_team_conversation_with_the_prompt() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), None);
    e.limit(i);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    let line = &text[text.rfind("ARGV:").unwrap()..];
    let line = &line[..line.find("ACCT:").unwrap_or(line.len())];
    assert!(line.contains(&e.team_pair()), "{line}");
    assert!(
        line.ends_with(&format!("|--|{}|", crate::ai::spawn::TEAM_PROMPT)),
        "{line}"
    );
    assert!(
        !line.contains("--resume") && !line.contains("--continue"),
        "{line}"
    );
    assert!(e.app.ai.sessions[i].team);
    wait_for(&e.app, i, boxed);
    for _ in 0..4 {
        e.step(1100);
    }
    assert_eq!(e.log(), ["start work", "got work limit", "start personal"]);
}

/// A team tab whose copy check fails at the switch: one notice, no run on the next account,
/// and both holds go as for any failed switch start.
#[test]
fn a_team_tab_switch_with_an_unsafe_copy_fails_with_one_notice() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let real = e.d.path().join("team-real");
    std::fs::rename(e.state.join("team"), &real).unwrap();
    std::os::unix::fs::symlink(&real, e.state.join("team")).unwrap();
    e.app.notices.clear();
    e.limit(i);
    e.until("the switch ends", |app| {
        !app.ai.sessions[i].switch.busy() && app.ai.team_start.is_empty()
    });
    let failed: Vec<String> = e
        .notices()
        .into_iter()
        .filter(|n| n.starts_with("AI: switch to"))
        .collect();
    assert_eq!(failed.len(), 1, "{:?}", e.notices());
    assert!(
        failed[0].starts_with("AI: switch to claude@personal failed: ")
            && failed[0].contains("symbolic link"),
        "{failed:?}"
    );
    assert!(
        !e.log().contains(&"start personal".to_string()),
        "{:?}",
        e.log()
    );
    assert!(freed(&e.state, "work"));
    assert!(freed(&e.state, "personal"));
}

/// Review T4b (major): the team tab is closed while its switch check waits. The answer finds
/// no tab: nothing starts on the next account, both holds are free, the team lock too.
#[test]
fn closing_a_team_tab_while_its_switch_check_waits_starts_nothing() {
    use std::os::unix::fs::OpenOptionsExt;
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .open(e.state.join("team").join(".lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    e.limit(i);
    e.until("the switch waits for its check", |app| {
        !app.ai.team_start.is_empty()
    });
    crate::ai::close(&mut e.app, i);
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock).unwrap();
    e.until_within(CHECK_WAIT, "the check answered", |app| {
        app.ai.team_start.is_empty()
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(e.log(), ["start work", "got work limit"]);
    assert!(e.app.ai.sessions.is_empty());
    assert!(freed(&e.state, "work"));
    assert!(freed(&e.state, "personal"));
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .expect("the team lock is free");
}

/// Review T4b (major): a switch answer that arrives when the tab's switch is in another phase
/// (here: its new run is starting and waits for the continue prompt) changes nothing: no
/// second run, and the continue prompt is still typed once.
#[test]
fn a_late_switch_answer_leaves_a_switch_in_another_phase_alone() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let serial = e.app.ai.sessions[i].serial;
    e.limit(i);
    e.switched(i, Some("personal"));
    assert!(e.app.ai.sessions[i].switch.busy(), "the new run is watched");
    let dir = crate::ai::plugin_fixture::snap_dir(&e.state);
    let ready = crate::ai::team_start::Ready {
        plugin_dir: Some(&dir),
        run: None,
    };
    switch::ensured(&mut e.app, serial, e.t, Ok(ready), false);
    assert!(e.app.ai.sessions[i].switch.busy(), "the watch goes on");
    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    e.until_screen(i, &format!("GOT:{PROMPT}"));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "got work limit".into(),
            "start personal".into(),
            format!("got personal {PROMPT}"),
        ]
    );
}

// ---- a busy team copy check at a switch (T4c, AC-T3, USER-7) ------------------------------------

impl Env {
    /// The team lock held exclusive, as another vr-ide's cleanup holds it; the copy checks of
    /// this thread wait `wait` for it before they answer busy.
    fn team_cleanup(&self, wait: Duration) -> std::fs::File {
        use std::os::unix::fs::OpenOptionsExt;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .mode(0o600)
            .open(self.state.join("team").join(".lock"))
            .unwrap();
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
        crate::ai::team::seam_set_lock_wait(Some(wait));
        lock
    }

    /// The limit of team tab `i` was met and its switch now waits for the copy check.
    fn team_switch_waits(&mut self, i: usize) {
        self.limit(i);
        self.until("the switch waits for its check", |app| {
            !app.ai.team_start.is_empty()
        });
        assert_eq!(self.app.ai.sessions[i].switch.ensure_tries(), Some(0));
    }

    fn switch_notices(&self) -> Vec<String> {
        self.notices()
            .into_iter()
            .filter(|n| n.starts_with("AI: switch to"))
            .collect()
    }
}

fn unlock(lock: &std::fs::File) {
    rustix::fs::flock(lock, rustix::fs::FlockOperation::Unlock).unwrap();
}

/// Finding T4c: a busy answer (another vr-ide's cleanup holds the team lock) is retried once
/// with the Ensuring phase and both account holds kept; once the cleanup is over the switch
/// completes on the next account as a team tab, resuming the conversation by id.
#[test]
fn a_busy_team_copy_check_at_a_switch_is_retried_and_the_switch_completes() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let lock = e.team_cleanup(Duration::from_millis(50));
    e.app.notices.clear();
    e.team_switch_waits(i);
    // The retry waits long enough for the cleanup to end while it waits.
    crate::ai::team::seam_set_lock_wait(Some(Duration::from_secs(10)));
    crate::ai::team_start::finish_first(&mut e.app);

    let s = &e.app.ai.sessions[i];
    assert_eq!(s.switch.ensure_tries(), Some(1), "checked once more");
    assert_eq!(e.app.ai.team_start.len(), 1);
    assert!(e.switch_notices().is_empty(), "{:?}", e.notices());
    assert!(
        accounts::hold_exclusive(&e.state, "work").is_err(),
        "work held"
    );
    assert!(
        accounts::hold_exclusive(&e.state, "personal").is_err(),
        "personal held"
    );

    unlock(&lock);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    let line = &text[text.rfind("ARGV:").unwrap()..];
    assert!(
        line.contains(&format!("{}--base|--resume|{ID}|", e.team_pair())),
        "{line}"
    );
    assert!(e.app.ai.sessions[i].team);
    assert!(e.app.ai.team_start.is_empty());
    assert!(e.switch_notices().is_empty(), "{:?}", e.notices());
    assert_eq!(e.log(), ["start work", "got work limit", "start personal"]);
    crate::ai::team::seam_set_lock_wait(None);
}

/// Finding T4c: a second busy answer fails the switch with a notice worded for a switch (in
/// English and Vietnamese, not the nested "AI: Start Team" text), and both holds go.
#[test]
fn a_second_busy_answer_fails_the_team_switch_with_a_switch_notice_and_frees_both_holds() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let mut e = setup(&["work", "personal"]);
        e.app.settings.language = lang;
        let i = e.open_team(Some("work"), Some(ID));
        let lock = e.team_cleanup(Duration::from_millis(50));
        e.team_switch_waits(i);
        e.app.notices.clear();
        crate::ai::team_start::finish_first(&mut e.app);
        assert_eq!(e.app.ai.sessions[i].switch.ensure_tries(), Some(1));
        crate::ai::team_start::finish_first(&mut e.app);

        let want = e
            .app
            .tf("team.switch_busy", &[("target", &"claude@personal")]);
        let failed: Vec<String> = e
            .notices()
            .into_iter()
            .filter(|n| n.contains("claude@personal"))
            .collect();
        assert_eq!(failed, std::slice::from_ref(&want), "{:?}", e.notices());
        let start_team = e.app.t("team.picker_title").to_string();
        assert!(!want.contains(&start_team), "{want}");
        match lang {
            crate::i18n::Lang::Vi => assert!(want.starts_with("AI: chuyển sang"), "{want}"),
            _ => assert!(want.starts_with("AI: switch to"), "{want}"),
        }
        assert!(!e.app.ai.sessions[i].switch.busy());
        assert!(e.app.ai.team_start.is_empty());
        assert!(freed(&e.state, "work"));
        assert!(freed(&e.state, "personal"));
        unlock(&lock);
        std::thread::sleep(Duration::from_millis(200));
        e.step(0);
        assert_eq!(e.log(), ["start work", "got work limit"], "nothing started");
        crate::ai::team::seam_set_lock_wait(None);
    }
}

/// Finding T4c with the T4b guard: the team tab is closed while the busy retry waits. Its
/// answer finds no tab: nothing starts, both holds and the team lock are free.
#[test]
fn closing_a_team_tab_during_its_busy_retry_starts_nothing() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_team(Some("work"), Some(ID));
    let lock = e.team_cleanup(Duration::from_millis(50));
    e.team_switch_waits(i);
    crate::ai::team::seam_set_lock_wait(Some(Duration::from_secs(10)));
    crate::ai::team_start::finish_first(&mut e.app);
    assert_eq!(e.app.ai.sessions[i].switch.ensure_tries(), Some(1));

    crate::ai::close(&mut e.app, i);
    unlock(&lock);
    e.until_within(CHECK_WAIT, "the retry answered", |app| {
        app.ai.team_start.is_empty()
    });
    std::thread::sleep(Duration::from_millis(200));
    e.step(0);
    assert_eq!(e.log(), ["start work", "got work limit"]);
    assert!(e.app.ai.sessions.is_empty());
    assert!(freed(&e.state, "work"));
    assert!(freed(&e.state, "personal"));
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .expect("the team lock is free");
    crate::ai::team::seam_set_lock_wait(None);
}

// ---- AI: Start Team in the focused plain claude tab (TM, D-WS2-6, AC-T2) ----------------------

impl Env {
    /// A plain claude session on `account` (conversation `id`), shown and focused in the panel,
    /// with the team's copy available (the state folder 0700, as vr-ide makes it).
    fn open_plain_focused(&mut self, account: Option<&str>, id: Option<&str>) -> usize {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&self.state, std::fs::Permissions::from_mode(0o700)).unwrap();
        crate::ai::plugin_fixture::install(&mut self.app, &self.state);
        let i = self.open(account, id);
        self.app.ai.visible = true;
        self.app.ai.active = i;
        self.app.focus = Focus::Ai;
        i
    }

    /// Session `i` sits at its idle input box for a quiet second (on the loop's clock): no turn
    /// runs, so a promote ends it at once.
    fn idle_now(&mut self, i: usize) {
        wait_for(&self.app, i, boxed);
        self.step(0);
        self.step(1100);
    }

    /// "AI: Start Team" on the loop's clock, the one [`Env::idle_now`] made the tab idle on.
    fn start_team(&mut self) {
        crate::ai::team_start::start_at(&mut self.app, "", self.t).unwrap();
    }

    /// The user types `line` into session `i` and its run answers with a limit line (with
    /// `then_box`, the input box drawn again under it), then a quiet second. Typed through
    /// vr-ide, the line counts as sent: a run resumed by id shows its conversation's tail, and
    /// only a limit after a line sent is this run's own (`Watch::resumed`).
    fn user_limit(&mut self, i: usize, line: &str, then_box: bool) {
        let before = self.app.ai.sessions[i]
            .tab
            .screen_text()
            .matches("hit your")
            .count();
        self.app.ai.visible = true;
        self.app.ai.active = i;
        self.app.focus = Focus::Ai;
        for c in line.chars() {
            press(&mut self.app, KeyCode::Char(c));
        }
        press(&mut self.app, KeyCode::Enter);
        wait_for(&self.app, i, |s| {
            s.matches("hit your").count() > before && (!then_box || boxed(s))
        });
        self.step(0);
        self.step(1100);
    }

    /// The promote of tab `i` started its team run.
    fn team_runs(&mut self, i: usize) {
        self.until_within(CHECK_WAIT, "the team run", |app| {
            app.ai.team_start.is_empty()
                && app.ai.sessions[i].team
                && app.ai.sessions[i].tab.running()
        });
        wait_for(&self.app, i, |s| s.contains("--plugin-dir"));
    }

    /// The argv line of the last run in tab `i`.
    fn last_argv(&self, i: usize) -> String {
        let text = self.app.ai.sessions[i].tab.screen_text().replace('\n', "");
        let line = &text[text.rfind("ARGV:").unwrap()..];
        line[..line.find("ACCT:").unwrap_or(line.len())].to_string()
    }
}

/// AC-T2: Start Team with a plain claude tab focused opens no tab: the same tab, account and
/// conversation start again as a team run (`--plugin-dir`, `--resume <id>`, no first prompt in
/// the argv), the team prompt is typed once at its input box, and the tab stays a team tab (the
/// session file says so; a later switch keeps it one: see
/// `a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run`). A second Start Team
/// meanwhile says the team is already starting.
#[test]
fn start_team_makes_the_focused_plain_claude_tab_the_leader_on_its_own_conversation() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    let serial = e.app.ai.sessions[i].serial;
    e.start_team();
    assert!(e.app.ai.sessions[i].switch.promoting());
    assert!(
        e.app.ai.picker.is_none(),
        "no account picker: the tab's own account"
    );
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("this claude session becomes the team leader")),
        "{:?}",
        e.notices()
    );
    e.app.notices.clear();
    e.start_team();
    assert!(
        e.notices().iter().any(|n| n.contains("already starting")),
        "{:?}",
        e.notices()
    );
    e.until_within(CHECK_WAIT, "the team run", |app| {
        app.ai.team_start.is_empty()
            && app.ai.sessions[i].run.is_some()
            && app.ai.sessions[i].tab.running()
    });
    wait_for(&e.app, i, |s| {
        s.contains("ACCT:work") && s.contains("--plugin-dir")
    });
    let line = e.last_argv(i);
    assert!(
        line.contains(&format!("{}--base|--resume|{ID}|", e.team_pair())),
        "{line}"
    );
    assert!(!line.contains(crate::ai::spawn::TEAM_PROMPT), "{line}");
    assert_eq!(e.app.ai.sessions.len(), 1, "no new tab");
    let s = &e.app.ai.sessions[i];
    assert_eq!(s.serial, serial);
    assert!(s.team);
    assert_eq!(s.account.as_deref(), Some("work"));
    assert!(s.account_lock.is_some(), "the hold stays");
    assert_eq!(e.app.ai.label(i), "team@work");
    // Not a team tab in the session file before its prompt (see
    // `a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was`).
    assert_ne!(crate::ai::restore::capture(&e.app).sessions[i].kind, "team");

    wait_for(&e.app, i, boxed);
    e.step(0);
    e.step(1100);
    e.until_screen(i, &format!("GOT:{}", crate::ai::spawn::TEAM_PROMPT));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(crate::ai::restore::capture(&e.app).sessions[i].kind, "team");
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "start work".into(),
            format!("got work {}", crate::ai::spawn::TEAM_PROMPT),
        ],
        "the plain run ended first; the team prompt once"
    );
    assert!(!e.app.ai.sessions[i].switch.busy());
}

/// AC-T2: without a known conversation id the tab starts a new team conversation in place,
/// with the prompt as its first argument; nothing is typed and the notice says so.
#[test]
fn start_team_in_a_plain_tab_without_an_id_starts_a_new_team_conversation_in_place() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), None);
    e.idle_now(i);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.until_within(CHECK_WAIT, "the team run", |app| {
        app.ai.team_start.is_empty() && app.ai.sessions[i].run.is_some()
    });
    wait_for(&e.app, i, |s| s.contains("--plugin-dir"));
    let line = e.last_argv(i);
    assert!(line.contains(&e.team_pair()), "{line}");
    assert!(
        line.ends_with(&format!("|--|{}|", crate::ai::spawn::TEAM_PROMPT)),
        "{line}"
    );
    assert!(
        !line.contains("--resume") && !line.contains("--continue"),
        "{line}"
    );
    assert_eq!(e.app.ai.sessions.len(), 1);
    assert!(e.app.ai.sessions[i].team);
    assert!(
        e.notices()
            .iter()
            .any(|n| n.contains("on a new conversation")),
        "{:?}",
        e.notices()
    );
    wait_for(&e.app, i, boxed);
    for _ in 0..4 {
        e.step(1100);
    }
    assert_eq!(e.log(), ["start work", "start work"]);
}

/// D-WS2-6: anything but a focused plain claude tab of a workspace folder keeps today's flow (a
/// new team tab): a team tab focused, `/team @account` naming another account, the panel
/// without the focus, a tool other than claude.
#[test]
fn start_team_keeps_the_new_tab_flow_when_the_focused_tab_cannot_become_the_leader() {
    let starts_new = |app: &crate::app::App| {
        crate::ai::team_start::starting_new(app) || app.ai.picker.as_ref().is_some_and(|p| p.team)
    };
    // Another account named.
    let mut e = setup(&["work", "personal"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    crate::ai::team_start::start(&mut e.app, "@personal").unwrap();
    assert!(!e.app.ai.sessions[i].switch.busy());
    assert!(starts_new(&e.app));
    e.until_within(CHECK_WAIT, "the new team tab", |app| {
        app.ai.team_start.is_empty()
    });
    assert_eq!(e.app.ai.sessions.len(), 2, "{:?}", e.notices());
    assert!(!e.app.ai.sessions[i].team);
    // The team tab is now focused: a second Start Team does not take it over either.
    let team = e.app.ai.active;
    assert!(e.app.ai.sessions[team].team);

    // The panel without the focus.
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.app.focus = Focus::Editor;
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    assert!(!e.app.ai.sessions[i].switch.busy());
    assert!(starts_new(&e.app));

    // A tool other than claude focused.
    let mut e = setup(&["work"]);
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&e.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    crate::ai::plugin_fixture::install(&mut e.app, &e.state);
    let gemini = e.app.settings.ai_tools[1].clone();
    let root = canonical(&e.d);
    crate::ai::spawn_session(&mut e.app, &gemini, None, StartMode::New, &root, None).unwrap();
    let g = e.app.ai.sessions.len() - 1;
    e.app.ai.visible = true;
    e.app.ai.active = g;
    e.app.focus = Focus::Ai;
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    assert!(!e.app.ai.sessions[g].switch.busy());
    assert!(starts_new(&e.app));
}

/// D-WS2-6, USER-13: Start Team never cuts a turn short. While the plain run still prints (its
/// output not quiet for a second) it is not hung up and nothing new starts; once it sits quiet at
/// its idle input box it is hung up and the team run follows.
#[test]
fn start_team_waits_for_the_idle_point_before_it_ends_the_plain_run() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    wait_for(&e.app, i, boxed);
    // The pass sees the output: on the loop's clock claude printed just now.
    e.step(0);
    let pid = e.app.ai.sessions[i].tab.pid();
    crate::ai::switch::to_team(&mut e.app, i, e.t).unwrap();
    assert!(e.app.ai.sessions[i].switch.waits_for_idle());
    assert!(e.app.ai.sessions[i].switch.promoting());
    let wait = e.app.t("team.in_place_wait").to_string();
    assert_eq!(
        count(&e.notices().join("\n"), &wait),
        1,
        "{:?}",
        e.notices()
    );
    for _ in 0..3 {
        e.step(300);
        assert!(
            e.app.ai.sessions[i].switch.waits_for_idle(),
            "not quiet yet"
        );
    }
    std::thread::sleep(Duration::from_millis(200));
    e.step(0);
    assert_eq!(e.app.ai.sessions[i].tab.pid(), pid, "not hung up");
    assert!(e.app.ai.sessions[i].running());
    assert_eq!(e.log(), ["start work"]);
    e.step(300);
    assert!(!e.app.ai.sessions[i].switch.waits_for_idle(), "hung up");
    e.team_runs(i);
    assert_ne!(e.app.ai.sessions[i].tab.pid(), pid);
    assert_eq!(e.log(), ["start work", "start work"]);
}

/// AC-T2: what can fail before the start is checked before the user's run is touched: with no
/// plugin source Start Team says so and the plain session runs on as it was.
#[test]
fn start_team_without_a_plugin_source_leaves_the_plain_session_untouched() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.app.ai.plugin.source = None;
    e.idle_now(i);
    let pid = e.app.ai.sessions[i].tab.pid();
    let err = crate::ai::team_start::start(&mut e.app, "").unwrap_err();
    assert!(err.contains("ai-dev-team is not available here"), "{err}");
    assert!(
        !e.notices()
            .iter()
            .any(|n| n.contains("becomes the team leader")),
        "{:?}",
        e.notices()
    );
    for _ in 0..3 {
        e.step(1100);
    }
    std::thread::sleep(Duration::from_millis(200));
    e.step(0);
    let s = &e.app.ai.sessions[i];
    assert!(!s.switch.busy() && !s.team && s.running());
    assert_eq!(s.tab.pid(), pid);
    assert_eq!(e.log(), ["start work"]);
}

/// AC-T2 (no silent half-mode): the team's copy check fails after the plain run ended (the last
/// busy answer). The tab stays an ordinary session (no team flag, no pinned run, its hold kept),
/// the notice is Start Team's own, and its run starts again on its conversation as an ordinary
/// one: never a team tab whose leader did not get its prompt.
#[test]
fn a_failed_team_check_leaves_an_ordinary_session_that_goes_on_on_its_conversation() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    // The first clone is there (and with it the team lock file), as for a team tab.
    let src = e.app.ai.plugin.source.clone().expect("the fixture source");
    drop(src.wait_first(Duration::from_secs(20)));
    e.idle_now(i);
    let lock = e.team_cleanup(Duration::from_millis(50));
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.until_within(CHECK_WAIT, "the promote's copy check", |app| {
        !app.ai.team_start.is_empty()
    });
    assert_eq!(e.app.ai.sessions[i].switch.ensure_tries(), Some(0));
    crate::ai::team_start::finish_first(&mut e.app);
    assert_eq!(e.app.ai.sessions[i].switch.ensure_tries(), Some(1));
    // The ordinary restart's check waits long enough for the cleanup to end.
    crate::ai::team::seam_set_lock_wait(Some(Duration::from_secs(10)));
    e.app.notices.clear();
    crate::ai::team_start::finish_first(&mut e.app);

    let busy = e.app.t("team.promote_busy").to_string();
    let notices = e.notices().join("\n");
    assert_eq!(count(&notices, &busy), 1, "{notices}");
    assert!(!notices.contains("AI: switch to"), "{notices}");
    assert!(
        notices.contains("goes on as an ordinary session"),
        "{notices}"
    );
    let s = &e.app.ai.sessions[i];
    assert!(!s.team && s.run.is_none() && !s.switch.busy());
    assert!(s.account_lock.is_some(), "the session's own hold stays");
    assert_ne!(crate::ai::restore::capture(&e.app).sessions[i].kind, "team");

    unlock(&lock);
    e.until_within(CHECK_WAIT, "the plain run again", |app| {
        app.ai.team_start.is_empty() && app.ai.sessions[i].tab.running()
    });
    wait_for(&e.app, i, |s| s.contains("--resume"));
    let line = e.last_argv(i);
    assert!(line.contains(&format!("--resume|{ID}|")), "{line}");
    assert!(!line.contains(crate::ai::spawn::TEAM_PROMPT), "{line}");
    assert!(!e.app.ai.sessions[i].team);
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(e.log(), ["start work", "start work"], "nothing typed");
    crate::ai::team::seam_set_lock_wait(None);
}

/// AC-T2: a plain run still there two seconds after the kill is not replaced: the promote is
/// given up with its own notice and the tab stays the ordinary session it was.
#[test]
fn a_plain_run_that_outlives_the_kill_stays_an_ordinary_session() {
    use crate::commands::terminal::TermTab;
    use vr_term::{Grid, TermStatus};
    let mut e = setup(&["work"]);
    e.flag("deaf", "work");
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    crate::ai::switch::to_team(&mut e.app, i, e.t).unwrap();
    assert!(e.app.ai.sessions[i].switch.promoting());
    assert!(
        !e.app.ai.sessions[i].switch.waits_for_idle(),
        "hung up at once"
    );
    let fake = TermTab::fake(Grid::default(), "claude", TermStatus::Running);
    let real = std::mem::replace(&mut e.app.ai.sessions[i].tab, fake);
    e.step(5000);
    e.step(1900);
    assert!(e.app.ai.sessions[i].switch.busy(), "two seconds not over");
    e.step(100);
    let s = &e.app.ai.sessions[i];
    assert!(!s.switch.busy() && !s.team && s.run.is_none());
    assert!(s.account_lock.is_some());
    let gone = e
        .app
        .tf("team.in_place_not_ended", &[("who", &"claude@work")]);
    assert_eq!(
        count(&e.notices().join("\n"), &gone),
        1,
        "{:?}",
        e.notices()
    );
    e.step(60_000);
    assert!(e.app.ai.team_start.is_empty(), "no copy check, no start");
    assert_eq!(e.log(), ["start work"]);
    real.force_kill();
}

/// AC-T2: the user typed into the team run before its input box was read: the team prompt is
/// not typed after it, and one notice asks the user to type it.
#[test]
fn start_team_types_no_prompt_after_the_user_typed_and_says_so() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.team_runs(i);
    press(&mut e.app, KeyCode::Char('x'));
    assert!(e.app.ai.sessions[i].switch.typed);
    for _ in 0..3 {
        e.step(1100);
    }
    e.step(30_000);
    let want = e.app.t("team.in_place_type").to_string();
    assert_eq!(
        count(&e.notices().join("\n"), &want),
        1,
        "{:?}",
        e.notices()
    );
    let prompt = crate::ai::spawn::TEAM_PROMPT;
    assert!(!e.log().iter().any(|l| l.contains(prompt)), "{:?}", e.log());
    assert!(!e.app.ai.sessions[i].switch.busy());
    assert!(e.app.ai.sessions[i].team);
}

/// AC-T2: the team run starts under a dialog (the folder trust question): nothing is typed into
/// it, no other account is tried, and one notice asks the user to type the team prompt.
#[test]
fn start_team_types_no_prompt_under_a_dialog_and_says_so() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    // Only the run started from now on shows the dialog.
    e.dialog("work", TRUST);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.team_runs(i);
    wait_for(&e.app, i, |s| boxed(s) && s.contains("Quick safety"));
    e.settle(i, "Quick safety");
    e.step(1100);
    e.step(30_000);
    let want = e.app.t("team.in_place_type").to_string();
    assert_eq!(
        count(&e.notices().join("\n"), &want),
        1,
        "{:?}",
        e.notices()
    );
    assert_eq!(e.log(), ["start work", "start work"], "nothing typed");
    assert_eq!(e.account(i), Some("work"), "no other account tried");
    assert!(e.app.ai.sessions[i].team);
}

/// USER-7, USER-13: the promoted run meets a usage limit before its team prompt was typed (the
/// user typed a line into it first, which the account answered with its limit). The switch to
/// the next account carries the prompt: that account's team run (still `--plugin-dir`, same
/// conversation) gets `/ai-dev-team:dev-team` typed once, never the continue prompt.
#[test]
fn a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run() {
    let mut e = setup(&["work", "personal"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    e.start_team();
    e.team_runs(i);
    e.user_limit(i, "limit", false);
    let text = e.switched(i, Some("personal")).replace('\n', "");
    let line = &text[text.rfind("ARGV:").unwrap()..];
    assert!(
        line.contains(&format!("{}--base|--resume|{ID}|", e.team_pair())),
        "{line}"
    );
    assert!(e.app.ai.sessions[i].team, "still a team tab");
    let prompt = crate::ai::spawn::TEAM_PROMPT;
    e.until_screen(i, &format!("GOT:{prompt}"));
    for _ in 0..3 {
        e.step(1100);
    }
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "start work".into(),
            "got work limit".into(),
            "start personal".into(),
            format!("got personal {prompt}"),
        ],
        "the team prompt once, on the account that took over"
    );
    assert!(!e.notices().iter().any(|n| n.contains("was not typed")));
    assert!(!e.app.ai.sessions[i].switch.busy());
}

/// D-WS2-6 ("if there is no team yet"): with a team tab of the same folder running, Start Team
/// in a focused plain claude tab keeps today's flow (the account picker of a new team tab) and
/// leaves the plain tab alone.
#[test]
fn start_team_keeps_the_new_tab_flow_while_a_team_tab_of_the_folder_runs() {
    let mut e = setup(&["work"]);
    let team = e.open_team(Some("work"), Some(ID2));
    let i = e.open(Some("work"), Some(ID));
    e.app.ai.visible = true;
    e.app.ai.active = i;
    e.app.focus = Focus::Ai;
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    let s = &e.app.ai.sessions[i];
    assert!(!s.switch.busy() && !s.team && s.running());
    assert!(
        e.app.ai.picker.as_ref().is_some_and(|p| p.team),
        "the new team tab's picker"
    );
    assert!(e.app.ai.sessions[team].team);
}

/// The notice of a Start Team held back by the promote of tab `i` waiting for its idle point
/// (`waiting`), or of that promote given up after `IDLE_WAIT`.
fn idle_notice(e: &Env, i: usize, gave_up: bool) -> String {
    let who = e.app.ai.label(i);
    let minutes = switch::IDLE_WAIT.as_secs() / 60;
    let args = [
        ("who", &who as &dyn std::fmt::Display),
        ("minutes", &minutes),
    ];
    if gave_up {
        e.app.tf("team.in_place_gave_up", &args)
    } else {
        e.app.tf("team.in_place_waiting", &args)
    }
}

/// USER-13, AC-T2: a draft left in the input box keeps claude from its idle point. Start Team
/// waits for one at most `IDLE_WAIT`, then gives up with one notice: nothing was hung up, typed
/// or started, the tab stays the plain session it was, and Start Team works again. While it
/// waits, Start Team again on that tab says it is waiting, not that the team is starting.
#[test]
fn start_team_gives_up_after_the_idle_wait_when_a_draft_stays_in_the_input_box() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    say(&e.app, i, "draft");
    e.settle(i, "half a message");
    let pid = e.app.ai.sessions[i].tab.pid();
    crate::ai::switch::to_team(&mut e.app, i, e.t).unwrap();
    assert!(e.app.ai.sessions[i].switch.waits_for_idle());
    assert!(
        !crate::ai::team_start::starting_new(&e.app),
        "a wait for the idle point holds back only its own folder"
    );
    e.step(60_000);
    assert!(
        e.app.ai.sessions[i].switch.waits_for_idle(),
        "the draft is still there"
    );

    e.app.notices.clear();
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    let waiting = idle_notice(&e, i, false);
    assert_eq!(e.notices(), [waiting]);
    assert!(e.app.ai.sessions[i].switch.waits_for_idle());

    e.step(59_000);
    assert!(
        e.app.ai.sessions[i].switch.waits_for_idle(),
        "not two minutes yet"
    );
    e.step(1_000);
    let s = &e.app.ai.sessions[i];
    assert!(!s.switch.busy() && !s.team && s.running());
    assert_eq!(s.tab.pid(), pid, "nothing hung up");
    assert!(s.account_lock.is_some());
    let gave_up = idle_notice(&e, i, true);
    assert_eq!(
        count(&e.notices().join("\n"), &gave_up),
        1,
        "{:?}",
        e.notices()
    );
    e.step(60_000);
    assert!(e.app.ai.team_start.is_empty(), "no copy check");
    assert_eq!(
        e.log(),
        ["start work", "got work draft"],
        "nothing typed, nothing started"
    );
    assert_ne!(crate::ai::restore::capture(&e.app).sessions[i].kind, "team");

    // Start Team is usable again: the tab, still not idle, waits again.
    e.app.notices.clear();
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    assert!(
        e.app.ai.sessions[i].switch.waits_for_idle(),
        "{:?}",
        e.notices()
    );
    assert!(!e.notices().iter().any(|n| n.contains("already starting")));
}

/// D-WS2-6: a promote waiting for its tab's idle point holds back a team of its own folder only:
/// a new team tab for that folder says it is waiting and starts nothing, one for another folder
/// starts as usual while the plain tab goes on waiting.
#[test]
fn a_promote_waiting_for_idle_does_not_block_a_team_of_another_folder() {
    let mut e = setup(&["work"]);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    say(&e.app, i, "draft");
    e.settle(i, "half a message");
    crate::ai::switch::to_team(&mut e.app, i, e.t).unwrap();
    assert!(e.app.ai.sessions[i].switch.waits_for_idle());

    let root = e.app.ai.sessions[i].root.clone();
    e.app.notices.clear();
    crate::ai::team_start::launch(&mut e.app, Some("work".into()), root);
    assert!(
        e.app.ai.team_start.is_empty(),
        "no second leader of the folder"
    );
    let waiting = idle_notice(&e, i, false);
    assert_eq!(e.notices(), [waiting]);

    let other = e.d.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = other.canonicalize().unwrap();
    crate::ai::team_start::launch(&mut e.app, Some("work".into()), other.clone());
    assert!(
        crate::ai::team_start::starting_new(&e.app),
        "the other folder's team starts: {:?}",
        e.notices()
    );
    e.until_within(CHECK_WAIT, "the other folder's team tab", |app| {
        app.ai.team_start.is_empty()
    });
    let team = e.app.ai.sessions.iter().position(|s| s.team);
    assert!(
        team.is_some_and(|t| e.app.ai.sessions[t].root == other),
        "{:?}",
        e.notices()
    );
    assert_eq!(e.app.ai.sessions.len(), 2);
    assert!(
        e.app.ai.sessions[i].switch.waits_for_idle(),
        "the plain tab still waits"
    );
    assert!(!e.app.ai.sessions[i].team);
}

/// AC-T2 (no silent half-mode across a restart of vr-ide): until its team prompt is typed, a
/// promoted tab is saved as the ordinary claude session it was (same conversation and account,
/// unnamed, no run): while its team run waits for its input box, and while every account is
/// limited (a line the user typed into the team run met the limit) and it waits for its own
/// reset. At the reset the prompt is typed, and from then on the session file keeps it as a team
/// tab.
#[test]
fn a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was() {
    let mut e = setup(&["work", "personal"]);
    seed_limit(&e, "personal", usage::now_secs() + 3600, false);
    let i = e.open_plain_focused(Some("work"), Some(ID));
    e.idle_now(i);
    e.start_team();
    e.team_runs(i);
    let plain = |e: &Env| {
        let saved = crate::ai::restore::capture(&e.app).sessions[i].clone();
        assert_eq!(saved.kind, "", "{saved:?}");
        assert_eq!(saved.label, "", "{saved:?}");
        assert_eq!(saved.run, "", "{saved:?}");
        assert_eq!(saved.session_id, ID, "{saved:?}");
        assert_eq!(saved.account, "work", "{saved:?}");
    };
    assert!(e.app.ai.sessions[i].team);
    assert!(e.app.ai.sessions[i].switch.owes_prompt());
    plain(&e);

    e.app.ai.sessions[i].usage = Some(usage::Usage {
        session_id: Some(ID.into()),
        five_hour: Some(usage::Window {
            used_percentage: 100.0,
            resets_at: Some(usage::now_secs() + 120),
        }),
        ..Default::default()
    });
    e.user_limit(i, "bare", true);
    assert!(e.app.ai.sessions[i].limit_seen);
    assert!(e.app.ai.sessions[i].switch.waiting(), "{:?}", e.notices());
    assert!(e.app.ai.sessions[i].switch.owes_prompt());
    plain(&e);

    e.step(160_000);
    let prompt = crate::ai::spawn::TEAM_PROMPT;
    e.until_screen(i, &format!("GOT:{prompt}"));
    for _ in 0..3 {
        e.step(1100);
    }
    assert!(!e.app.ai.sessions[i].switch.owes_prompt());
    let saved = crate::ai::restore::capture(&e.app).sessions[i].clone();
    assert_eq!(saved.kind, "team", "{saved:?}");
    assert_eq!(saved.label, "team", "{saved:?}");
    assert!(!saved.run.is_empty(), "{saved:?}");
    assert_eq!(saved.session_id, ID, "{saved:?}");
    assert_eq!(
        e.log(),
        [
            "start work".to_string(),
            "start work".into(),
            "got work bare".into(),
            format!("got work {prompt}"),
        ],
        "the team prompt once, at the reset, into the live team run"
    );
}
