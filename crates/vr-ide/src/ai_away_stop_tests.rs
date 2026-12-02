//! Away mode's end-of-turn check (AW-2, D174): the detector in English and Vietnamese, the
//! transcript and screen readers, the loop cap and the Stop hook's answer. Temp folders only.

use std::path::Path;

use serde_json::{Value, json};

use crate::ai::away::{self, Saved};
use crate::ai::away_stop::{self, Verdict, Why};

// ---- the detector -------------------------------------------------------------------------------

#[test]
fn turns_that_ask_the_user_are_found_in_english() {
    for (text, why) in [
        (
            "I fixed the build. Should I also bump the version?",
            Why::Question,
        ),
        ("Done.\n\nWhich approach do you prefer?**", Why::Question),
        ("Ready to merge?)", Why::Question),
        ("All green. Should I merge it now.", Why::Phrase("should i")),
        ("Let me know how to go on.", Why::Phrase("let me know")),
        (
            "I can also update the docs if you want me to",
            Why::Phrase("want me to"),
        ),
        (
            "Waiting for your confirmation before I push.",
            Why::Phrase("waiting for your"),
        ),
        (
            "Please confirm the target branch.",
            Why::Phrase("please confirm"),
        ),
        ("Two ways forward, your call.", Why::Phrase("your call")),
        (
            "Would you like the tests split as well.",
            Why::Phrase("would you like"),
        ),
        (
            "There are two options:\n1. Keep the old API\n2. Remove it\nPick one.",
            Why::Options,
        ),
        (
            "Options:\n- A) Patch the parser\n- B) Rewrite it",
            Why::Options,
        ),
        // A direct request to reply, with the options in the sentence.
        ("Reply with 1, 2 or 3.", Why::Phrase("reply with")),
        // Closers that wait on a step of the user's (review AW-2 round 2).
        (
            "Ready to merge once you confirm.",
            Why::Phrase("once you confirm"),
        ),
        (
            "Waiting on your review before merging.",
            Why::Phrase("waiting on your"),
        ),
        (
            "I need your decision on the schema before I continue.",
            Why::Phrase("your decision"),
        ),
        // A decision or approval that closes its clause, or follows a waiting word, waits.
        (
            "The branch is merged into staging and ready for your approval.",
            Why::Phrase("your approval"),
        ),
        (
            "Deploy is on hold until your decision on the region.",
            Why::Phrase("your decision"),
        ),
        ("Ready for your approval.", Why::Phrase("your approval")),
        (
            "Blocked until your decision on X.",
            Why::Phrase("your decision"),
        ),
        (
            "The PR needs your approval before merge.",
            Why::Phrase("your approval"),
        ),
        // A clause that waits still waits after a citing word.
        (
            "Given that I need your decision, I paused here.",
            Why::Phrase("your decision"),
        ),
        (
            "With the migration pending your approval, I stopped here.",
            Why::Phrase("your approval"),
        ),
        (
            "Tell me if you want the old behaviour back.",
            Why::Phrase("tell me if"),
        ),
        ("Please advise.", Why::Phrase("please advise")),
        (
            "What would you like me to do next",
            Why::Phrase("would you like"),
        ),
        (
            "Merged it. Waiting for your go-ahead to deploy.",
            Why::Phrase("waiting for your"),
        ),
        // A statement before the closing question does not hide it.
        (
            "All done. I checked it twice.\nShould I also tag the release?",
            Why::Question,
        ),
    ] {
        assert_eq!(away_stop::asks_the_user(text), Some(why), "{text}");
    }
}

#[test]
fn turns_that_ask_the_user_are_found_in_vietnamese() {
    for (text, why) in [
        (
            "Tôi đã sửa xong. Bạn muốn tôi làm tiếp không?",
            Why::Question,
        ),
        ("Bạn muốn tôi sửa luôn file kia.", Why::Phrase("bạn muốn")),
        ("Làm tiếp không ?", Why::Question),
        ("Tôi chờ bạn duyệt rồi mới đẩy lên.", Why::Phrase("chờ bạn")),
        ("Tôi sẽ đợi bạn trả lời.", Why::Phrase("đợi bạn")),
        (
            "Bạn chọn phương án nào thì báo tôi.",
            Why::Phrase("bạn chọn"),
        ),
        (
            "Cần xác nhận nhánh đích trước khi merge.",
            Why::Phrase("xác nhận"),
        ),
        (
            "Tôi muốn hỏi bạn một việc trước khi xoá.",
            Why::Phrase("hỏi bạn"),
        ),
        ("Việc này để bạn quyết.", Why::Phrase("bạn quyết")),
        ("Bạn có đồng ý với cách này", Why::Phrase("bạn có đồng ý")),
        ("Bạn có muốn tách test", Why::Phrase("có muốn")),
        (
            "Có hai phương án:\n1. Giữ API cũ\n2. Bỏ API cũ",
            Why::Options,
        ),
        ("Cho tôi biết nếu cần sửa gì.", Why::Phrase("cho tôi biết")),
        ("Bạn xem rồi báo lại giúp mình nhé.", Why::Phrase("báo lại")),
        // "đã" in the line above the list is no report of a pick.
        (
            "Hai phương án đã sẵn sàng, bạn chọn một:\n1. Giữ\n2. Bỏ",
            Why::Options,
        ),
        // Upper case reads the same.
        ("BẠN MUỐN tôi làm gì tiếp", Why::Phrase("bạn muốn")),
    ] {
        assert_eq!(away_stop::asks_the_user(text), Some(why), "{text}");
    }
}

#[test]
fn turns_that_only_report_are_let_end() {
    for text in [
        "",
        "Done. All tests pass.",
        "I fixed the bug and pushed the branch.",
        // A question inside code, a quote, a heading or inline code is not one to the user.
        "Fixed the check:\n```rust\nlet ok = x?;\nif ready? {}\n```\nAll green.",
        "The log said \"is the port set?\" and I set it.",
        "> Should I keep this?\nKept it as the spec says.",
        "## Open questions?\nNone left; all decided.",
        "Ran `cargo test -- --list?` and it passed.",
        // Statements around the Vietnamese phrases.
        "Đã sửa như bạn muốn.",
        "Đã xác nhận: build xanh.",
        "Đã làm như bạn chọn.",
        "Đã làm theo điều bạn đã quyết.",
        // A list of what was done, with no cue to pick.
        "Changes:\n1. Added the hook\n2. Added the tests",
        "Các bước đã làm:\n1. Thêm hook\n2. Thêm test",
        // An ask phrase far above the end of a long report.
        "Should I worry? It was fine.\nl1\nl2\nl3\nl4\nl5\nl6\nAll done.",
        // A question the text goes on past: only the closing sentence counts.
        "Should I continue? I checked the logs. All done.",
        // Plain reports that hold ask words (review AW-2): past tense, negation, a phrase that
        // is not a request, a list of what was picked.
        "Tôi đã chạy lại test và xác nhận build xanh.",
        "Test xác nhận lỗi đã hết.",
        "Đã thêm tính năng bạn muốn vào màn hình chính.",
        "Không cần chờ bạn, tôi đã merge.",
        "I updated your call to parse() and all tests pass.",
        "I was not sure which one to use, so I picked the newer API.",
        "Done. I picked option 2:\n1. Faster\n2. Simpler",
        "I am not waiting for your review; it is merged.",
        "Tôi đã hỏi bạn hôm qua.",
        "Tôi đã chọn phương án 2:\n1. Nhanh hơn\n2. Gọn hơn",
        // A past decision or approval of the user's, cited mid-clause (review AW-2 round 3).
        "Implemented as per your decision in D174.",
        "Recorded your decision in decisions.md and merged.",
        "Merged after your approval this morning.",
        // A past decision or approval cited by a lead word in a clause before the last one.
        "Based on your decision, I kept the old API.",
        "Per your approval, I merged.",
        "Following your decision, the schema stays.",
    ] {
        assert_eq!(away_stop::asks_the_user(text), None, "{text}");
    }
}

#[test]
fn the_nudge_cannot_pick_a_choice_and_reads_as_away_mode() {
    let n = away_stop::NUDGE_STOP;
    assert!(
        !n.bytes()
            .any(|b| b.is_ascii_digit() || b.is_ascii_control())
    );
    assert!(n.starts_with("The user is away (away mode)."));
    assert!(n.contains("decide open points by the recorded rules"));
    assert!(n.contains("Continue the work you were already given"));
    // A session with no task board is not pushed into new work.
    assert!(n.contains("do not start new work"));
    assert!(!n.contains("next ready task") && !n.contains("decisions file"));
    // The nudge itself never reads as a question.
    assert_eq!(away_stop::asks_the_user(n), None);
}

// ---- the transcript and the screen --------------------------------------------------------------

fn line(v: Value) -> String {
    format!("{v}\n")
}

fn assistant(text: &str) -> String {
    line(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}))
}

#[test]
fn the_last_assistant_text_is_read_from_the_transcript() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("t.jsonl");
    let body = [
        line(json!({"type": "user", "message": {"content": "fix it"}})),
        assistant("Looking."),
        line(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Bash"}]}})),
        line(json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}})),
        assistant("Fixed. Should I push?"),
        // A subagent's line and a broken line after it change nothing.
        line(json!({"type": "assistant", "isSidechain": true,
                    "message": {"content": [{"type": "text", "text": "sub"}]}})),
        "{broken\n".to_string(),
        line(json!({"type": "assistant", "message": {"content": [{"type": "tool_use"}]}})),
    ]
    .concat();
    std::fs::write(&p, body).unwrap();
    assert_eq!(
        away_stop::last_assistant_text(&p).as_deref(),
        Some("Fixed. Should I push?")
    );
    // The user's prompt below every reply: this turn has no text yet.
    let mut more = std::fs::read_to_string(&p).unwrap();
    more.push_str(&line(
        json!({"type": "user", "message": {"content": "go on"}}),
    ));
    std::fs::write(&p, more).unwrap();
    assert_eq!(away_stop::last_assistant_text(&p), None);
    // Only the tail of a big transcript is read; a cut first line is skipped.
    let big = d.path().join("big.jsonl");
    let pad = assistant(&"x".repeat(1000)).repeat(800);
    std::fs::write(&big, format!("{pad}{}", assistant("Last one?"))).unwrap();
    assert_eq!(
        away_stop::last_assistant_text(&big).as_deref(),
        Some("Last one?")
    );
    // No relative path, no folder, no link.
    assert_eq!(away_stop::last_assistant_text(Path::new("t.jsonl")), None);
    assert_eq!(away_stop::last_assistant_text(d.path()), None);
    let link = d.path().join("link.jsonl");
    std::os::unix::fs::symlink(&big, &link).unwrap();
    assert_eq!(away_stop::last_assistant_text(&link), None);
}

#[test]
fn the_last_turn_is_read_from_an_idle_screen() {
    let screen = "\
> deploy it
● Built the image.
  Should I deploy to production
  now?

────────
❯ \n────────
  ? for shortcuts
";
    let rows: Vec<&str> = screen.lines().collect();
    assert_eq!(
        away_stop::screen_turn(&rows).as_deref(),
        Some("Built the image.\nShould I deploy to production\nnow?")
    );
    // The user's prompt under the last reply: the turn is the user's.
    let typed = "● Done?\n> go on\n────────\n❯ \n────────\n";
    assert_eq!(
        away_stop::screen_turn(&typed.lines().collect::<Vec<_>>()),
        None
    );
    // No input box: no turn.
    assert_eq!(away_stop::screen_turn(&["● Should I?"]), None);
}

// ---- the cap ------------------------------------------------------------------------------------

#[test]
fn the_cap_lets_a_session_stop_after_three_blocks_in_ten_minutes() {
    let mut stops = away_stop::Stops::new();
    let t = 1_000_000;
    for k in 0..3 {
        assert_eq!(
            away_stop::decide(&mut stops, "a", k, t + 10 * k),
            Verdict::Block
        );
    }
    assert_eq!(away_stop::decide(&mut stops, "a", 9, t + 30), Verdict::Pass);
    // Another session has its own count.
    assert_eq!(
        away_stop::decide(&mut stops, "b", 9, t + 30),
        Verdict::Block
    );
    // Ten minutes after the first block it may be blocked again.
    assert_eq!(
        away_stop::decide(&mut stops, "a", 8, t + 600),
        Verdict::Block
    );
    // A time from the future (a clock set back) is dropped.
    let mut stops = away_stop::Stops::new();
    stops.insert(
        "a".into(),
        away_stop::Record {
            times: vec![t + 5000; 3],
            ..Default::default()
        },
    );
    assert_eq!(away_stop::decide(&mut stops, "a", 1, t), Verdict::Block);
    // At most 64 sessions are kept; the one blocked longest ago goes.
    let mut stops = away_stop::Stops::new();
    for k in 0..70u64 {
        away_stop::decide(&mut stops, &format!("s{k}"), 1, t + k);
    }
    assert_eq!(stops.len(), 64);
    assert!(!stops.contains_key("s0") && stops.contains_key("s69"));
}

/// The cap counts per claude session id, not per run of the hook: claude running the hook twice
/// for one stop blocks twice but counts once, and a stop the hook let through is not counted
/// again by the screen fallback that then sees the same idle turn.
#[test]
fn the_cap_counts_each_session_once_whoever_acts() {
    let mut stops = away_stop::Stops::new();
    let t = 2_000_000;
    let turn = away_stop::turn_key("Should I merge?");
    assert_eq!(away_stop::decide(&mut stops, "a", turn, t), Verdict::Block);
    assert_eq!(
        away_stop::decide(&mut stops, "a", turn, t + 1),
        Verdict::Again
    );
    assert_eq!(stops["a"].times.len(), 1, "one block counted");
    // The same text as a new turn later is a new block.
    assert_eq!(
        away_stop::decide(&mut stops, "a", turn, t + 60),
        Verdict::Block
    );
    assert_eq!(
        away_stop::decide(&mut stops, "a", 7, t + 70),
        Verdict::Block
    );
    assert_eq!(away_stop::decide(&mut stops, "a", 8, t + 80), Verdict::Pass);
    // The screen fallback sees the turn let through: no second count.
    assert_eq!(
        away_stop::decide(&mut stops, "a", 9, t + 85),
        Verdict::Passed
    );
    assert_eq!(away_stop::turn_key("x"), away_stop::turn_key("x"));
    assert_ne!(away_stop::turn_key("x"), away_stop::turn_key("y"));
}

/// The screen path's decision as later ticks reach it: it tries the lock once, and a process
/// forked by a parallel test may hold a copy of the lock for an instant.
fn screen_decide(state: &Path, id: &str, turn: u64, now: u64) -> Option<Verdict> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match away_stop::shared_decide(state, id, turn, now, false) {
            Ok(v) => return v,
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => panic!("the state lock stayed busy"),
        }
    }
}

/// The hook and a window's screen fallback share one record per session id in the state folder.
#[test]
fn the_hook_and_the_screen_share_one_cap_per_session() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    on(&state);
    let ask = stop_input("Tests pass. Should I merge?");
    let id = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
    // Same stop, hook run twice: two blocks, one count.
    assert!(away_stop::stop_answer(&ask, &state, 100).is_some());
    assert!(away_stop::stop_answer(&ask, &state, 101).is_some());
    assert_eq!(away::read_saved(&state).unwrap().stopped, 1);
    // Two screen nudges for the same session reach the cap the hook started.
    for k in 0..2 {
        assert_eq!(
            screen_decide(&state, id, 50 + k, 200 + k),
            Some(Verdict::Block)
        );
    }
    let next = stop_input("Merged? No, should I merge now?");
    assert_eq!(away_stop::stop_answer(&next, &state, 300), None, "cap");
    let s = away::read_saved(&state).unwrap();
    assert_eq!(
        (s.stopped, s.passed),
        (1, 1),
        "the screen counts its own nudges"
    );
    assert_eq!(screen_decide(&state, id, 60, 310), Some(Verdict::Passed));
    // No usable id: no shared record.
    assert_eq!(screen_decide(&state, "../x", 1, 1), None);
    // The screen path tries the lock once: held by another process, it decides nothing.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(d.path().join(format!("{}.lock", away::STATE_FILE)))
        .unwrap();
    rustix::fs::flock(&held, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let t = std::time::Instant::now();
    assert_eq!(
        away_stop::shared_decide(&state, id, 70, 320, false),
        Err(away_stop::Busy)
    );
    assert!(
        t.elapsed() < std::time::Duration::from_millis(100),
        "no wait"
    );
    drop(held);
}

/// Holds the state lock of `state` on another thread for `hold`; joined by the caller.
fn hold_lock(state: &Path, hold: std::time::Duration) -> std::thread::JoinHandle<()> {
    let path = state.with_file_name(format!("{}.lock", away::STATE_FILE));
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .unwrap();
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
        tx.send(()).unwrap();
        std::thread::sleep(hold);
    });
    rx.recv().unwrap();
    t
}

/// Two hook runs for one session contend for the state lock: one that cannot get it within
/// [`away_stop::LOCK_WAIT`] fails closed (blocks with the nudge, counts nothing); one whose
/// holder lets go within it decides and counts as usual.
#[test]
fn the_hook_blocks_uncounted_when_the_lock_stays_busy() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    on(&state);
    let ask = stop_input("Tests pass. Should I merge?");
    let holder = hold_lock(
        &state,
        away_stop::LOCK_WAIT + std::time::Duration::from_secs(2),
    );
    let t = std::time::Instant::now();
    let out = away_stop::stop_answer(&ask, &state, 100).expect("a busy lock blocks");
    assert!(
        t.elapsed() >= away_stop::LOCK_WAIT,
        "it waited for the lock"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({"decision": "block", "reason": away_stop::NUDGE_STOP})
    );
    holder.join().unwrap();
    let s = away::read_saved(&state).unwrap();
    assert_eq!((s.stopped, s.passed), (0, 0), "not counted");
    assert!(!d.path().join(away_stop::STOPS_FILE).exists(), "no record");
    // The holder lets go after a second: the hook waits it out, then blocks and counts.
    let holder = hold_lock(&state, std::time::Duration::from_secs(1));
    assert!(away_stop::stop_answer(&ask, &state, 200).is_some());
    holder.join().unwrap();
    assert_eq!(away::read_saved(&state).unwrap().stopped, 1);
}

/// A stop that follows a block (`stop_hook_active: true`) is let through, uncounted and
/// unrecorded, when the lock stays busy: a lock held for good costs at most one block per stop.
#[test]
fn the_hook_lets_a_stop_after_a_block_through_when_the_lock_stays_busy() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    on(&state);
    let again = stop_input_after_block("Tests pass. Should I merge?");
    let holder = hold_lock(
        &state,
        away_stop::LOCK_WAIT + std::time::Duration::from_secs(2),
    );
    assert_eq!(away_stop::stop_answer(&again, &state, 100), None);
    holder.join().unwrap();
    let s = away::read_saved(&state).unwrap();
    assert_eq!((s.stopped, s.passed), (0, 0), "not counted");
    assert!(!d.path().join(away_stop::STOPS_FILE).exists(), "no record");
    // With the lock free, a stop after a block still gets the cap as usual.
    assert!(away_stop::stop_answer(&again, &state, 200).is_some());
    assert_eq!(away::read_saved(&state).unwrap().stopped, 1);
}

// ---- the hook's answer --------------------------------------------------------------------------

fn stop_input(message: &str) -> Vec<u8> {
    stop_input_with(message, false)
}

fn stop_input_after_block(message: &str) -> Vec<u8> {
    stop_input_with(message, true)
}

fn stop_input_with(message: &str, after_block: bool) -> Vec<u8> {
    json!({
        "session_id": "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b",
        "transcript_path": "/nonexistent/t.jsonl",
        "hook_event_name": "Stop",
        "stop_hook_active": after_block,
        "last_assistant_message": message,
    })
    .to_string()
    .into_bytes()
}

fn on(state: &Path) {
    away::write_saved(
        state,
        &Saved {
            on: true,
            ..Saved::default()
        },
    )
    .unwrap();
}

#[test]
fn the_hook_blocks_a_question_while_away_and_counts_it() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    let ask = stop_input("Tests pass. Should I merge?");
    // No state file: away mode was never on.
    assert_eq!(away_stop::stop_answer(&ask, &state, 100), None);
    away::write_state(&state, false, 0).unwrap();
    assert_eq!(away_stop::stop_answer(&ask, &state, 100), None, "off");
    on(&state);
    let out: Value =
        serde_json::from_str(&away_stop::stop_answer(&ask, &state, 100).unwrap()).unwrap();
    assert_eq!(
        out,
        json!({"decision": "block", "reason": away_stop::NUDGE_STOP})
    );
    let s = away::read_saved(&state).unwrap();
    assert_eq!((s.on, s.stopped, s.passed), (true, 1, 0));
    // A report is let end and not counted.
    let done = stop_input("Merged. All green.");
    assert_eq!(away_stop::stop_answer(&done, &state, 101), None);
    assert_eq!(away::read_saved(&state).unwrap().stopped, 1);
    // `stop_hook_active` (right after a block) counts toward the same cap; the fourth ask
    // within ten minutes is let end and counted as let through.
    let mut again: Value = serde_json::from_slice(&ask).unwrap();
    again["stop_hook_active"] = json!(true);
    let again = again.to_string().into_bytes();
    assert!(away_stop::stop_answer(&again, &state, 110).is_some());
    assert!(away_stop::stop_answer(&again, &state, 120).is_some());
    assert_eq!(away_stop::stop_answer(&again, &state, 130), None, "cap");
    let s = away::read_saved(&state).unwrap();
    assert_eq!((s.stopped, s.passed), (3, 1));
    // The record of blocks is private and next to the state.
    use std::os::unix::fs::MetadataExt;
    let stops = d.path().join(away_stop::STOPS_FILE);
    assert_eq!(std::fs::metadata(&stops).unwrap().mode() & 0o777, 0o600);
}

#[test]
fn the_hook_reads_the_transcript_when_the_message_is_missing() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    on(&state);
    let t = d.path().join("t.jsonl");
    std::fs::write(&t, assistant("Bạn muốn tôi làm tiếp không?")).unwrap();
    let input = json!({"session_id": "s", "transcript_path": t, "hook_event_name": "Stop"});
    assert!(away_stop::stop_answer(input.to_string().as_bytes(), &state, 5).is_some());
}

#[test]
fn the_hook_has_no_opinion_on_input_it_cannot_read() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    on(&state);
    for bad in [
        b"not json".to_vec(),
        b"{}".to_vec(),
        json!({"hook_event_name": "PreToolUse", "last_assistant_message": "Should I?"})
            .to_string()
            .into_bytes(),
        // Over the input bound.
        stop_input(&format!("{}?", "x".repeat(1024 * 1024))),
    ] {
        assert_eq!(away_stop::stop_answer(&bad, &state, 1), None);
    }
    assert_eq!(away::read_saved(&state).unwrap().stopped, 0);
}

/// An unreadable state file (bad JSON, a link) fails closed like the PreToolUse hook: the turn
/// is blocked, the file is left as it is, and the cap still ends any loop.
#[test]
fn an_unreadable_state_file_still_blocks_within_the_cap() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(away::STATE_FILE);
    std::fs::write(&state, "{broken").unwrap();
    let ask = stop_input("Should I go on?");
    for k in 0..3 {
        assert!(away_stop::stop_answer(&ask, &state, 10 + 10 * k).is_some());
    }
    assert_eq!(away_stop::stop_answer(&ask, &state, 40), None);
    assert_eq!(std::fs::read_to_string(&state).unwrap(), "{broken");
}

#[test]
fn the_stop_hook_flag_takes_one_absolute_path() {
    use std::ffi::OsString;
    let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        crate::cli::ai_away_stop_hook(&args(&["--ai-away-stop-hook", "/s/ai-away"])),
        Some("/s/ai-away".into())
    );
    for bad in [
        args(&["--ai-away-stop-hook", "s/ai-away"]),
        args(&["--ai-away-stop-hook"]),
        args(&["--ai-away-stop-hook", "/s", "x"]),
        args(&["--ai-away-hook", "/s/ai-away"]),
    ] {
        assert_eq!(crate::cli::ai_away_stop_hook(&bad), None, "{bad:?}");
    }
}
