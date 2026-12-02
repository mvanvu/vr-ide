//! End-to-end: the real binary as claude's PreToolUse hook (AW-1) and Stop hook (AW-2) in away
//! mode, on temp folders only. No claude runs: the hook gets the JSON claude would send on stdin.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const REASON: &str = "The user is away (away mode). Do not ask; decide yourself, record the \
    choice, and list anything only the user can do in the return report.";

fn hook(home: &Path, state: &Path, stdin: &str) -> std::process::Output {
    run("--ai-away-hook", home, state, stdin)
}

fn run(flag: &str, home: &Path, state: &Path, stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg(flag)
        .arg(state)
        .env("HOME", home)
        .env("VR_IDE_STATE_DIR", home.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn call(tool: &str) -> String {
    format!(
        r#"{{"session_id":"x","hook_event_name":"PreToolUse","tool_name":"{tool}","tool_input":{{}}}}"#
    )
}

#[test]
fn the_hook_denies_questions_while_away_and_allows_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("ai-away");
    std::fs::write(&state, r#"{"on":true,"denied":0}"#).unwrap();
    for tool in ["AskUserQuestion", "ExitPlanMode"] {
        let out = hook(tmp.path(), &state, &call(tool));
        assert!(out.status.success(), "{tool}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let h = &v["hookSpecificOutput"];
        assert_eq!(h["hookEventName"], "PreToolUse");
        assert_eq!(h["permissionDecision"], "deny", "{tool}");
        assert_eq!(h["permissionDecisionReason"], REASON);
        assert!(out.stderr.is_empty());
    }
    for tool in ["Bash", "Edit", "Read"] {
        let out = hook(tmp.path(), &state, &call(tool));
        assert!(out.status.success());
        assert!(out.stdout.is_empty(), "{tool} has no opinion");
    }
    // Garbage in: no opinion, exit 0.
    let out = hook(tmp.path(), &state, "not json");
    assert!(out.status.success() && out.stdout.is_empty());
}

/// A state file that is there but cannot be read fails closed: questions are denied.
#[test]
fn the_hook_denies_questions_when_the_state_file_is_unreadable() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("elsewhere");
    std::fs::write(&target, r#"{"on":false,"denied":0}"#).unwrap();
    type Make = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Make)> = vec![
        (
            "bad json",
            Box::new(|p: &Path| std::fs::write(p, "{not json").unwrap()),
        ),
        (
            "over 4 KiB",
            Box::new(|p: &Path| {
                let pad = "x".repeat(5000);
                std::fs::write(p, format!(r#"{{"on":false,"denied":0,"pad":"{pad}"}}"#)).unwrap()
            }),
        ),
        (
            "a link (even to an off state)",
            Box::new(move |p: &Path| std::os::unix::fs::symlink(&target, p).unwrap()),
        ),
        (
            "no `on` key",
            Box::new(|p: &Path| std::fs::write(p, r#"{"denied":1}"#).unwrap()),
        ),
    ];
    for (i, (what, make)) in cases.iter().enumerate() {
        let state = tmp.path().join(format!("ai-away-{i}"));
        make(&state);
        let out = hook(tmp.path(), &state, &call("AskUserQuestion"));
        assert!(out.status.success(), "{what}");
        let v: serde_json::Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{what}: no deny"));
        assert_eq!(
            v["hookSpecificOutput"]["permissionDecision"], "deny",
            "{what}"
        );
        // Other tools still get no opinion.
        let out = hook(tmp.path(), &state, &call("Bash"));
        assert!(out.stdout.is_empty(), "{what}");
    }
}

#[test]
fn the_hook_allows_everything_once_the_user_is_back() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("ai-away");
    std::fs::write(&state, r#"{"on":false,"denied":3}"#).unwrap();
    let out = hook(tmp.path(), &state, &call("AskUserQuestion"));
    assert!(out.status.success() && out.stdout.is_empty());
    // No state file at all: not away.
    let out = hook(
        tmp.path(),
        &tmp.path().join("missing"),
        &call("AskUserQuestion"),
    );
    assert!(out.status.success() && out.stdout.is_empty());
}

const NUDGE_STOP: &str = "The user is away (away mode). Do not ask the user and do not wait for \
    an answer. Continue the work you were already given: decide open points by the recorded rules \
    and write each decision where that work keeps its notes. If that work is finished, end your \
    turn with a short report and no question; do not start new work.";

fn stop(message: &str) -> String {
    serde_json::json!({
        "session_id": "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b",
        "transcript_path": "/nonexistent/t.jsonl",
        "hook_event_name": "Stop",
        "stop_hook_active": false,
        "last_assistant_message": message,
    })
    .to_string()
}

/// AW-2: the Stop hook blocks a turn that ends with a question while away (claude 2.1.334's hook
/// output: `decision: "block"` with a `reason`), lets a report end, and has no opinion once the
/// user is back.
#[test]
fn the_stop_hook_blocks_a_question_while_away_only() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("ai-away");
    std::fs::write(&state, r#"{"on":true,"denied":0}"#).unwrap();
    let out = run(
        "--ai-away-stop-hook",
        tmp.path(),
        &state,
        &stop("Xong rồi. Bạn muốn tôi merge luôn không?"),
    );
    assert!(out.status.success() && out.stderr.is_empty());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"decision": "block", "reason": NUDGE_STOP})
    );
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(saved["stopped"], 1);
    let out = run(
        "--ai-away-stop-hook",
        tmp.path(),
        &state,
        &stop("Merged. All tests pass."),
    );
    assert!(out.status.success() && out.stdout.is_empty());
    std::fs::write(&state, r#"{"on":false,"denied":0}"#).unwrap();
    let out = run(
        "--ai-away-stop-hook",
        tmp.path(),
        &state,
        &stop("Should I merge?"),
    );
    assert!(out.status.success() && out.stdout.is_empty(), "back");
    let out = run("--ai-away-stop-hook", tmp.path(), &state, "not json");
    assert!(out.status.success() && out.stdout.is_empty());
}

/// The Stop hook process cannot get the state lock another process holds: it fails closed with
/// the block JSON after its own wait (well under claude's hook timeout) and counts nothing.
#[test]
fn the_stop_hook_blocks_uncounted_while_another_process_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("ai-away");
    std::fs::write(&state, r#"{"on":true,"denied":0}"#).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(tmp.path().join("ai-away.lock"))
        .unwrap();
    rustix::fs::flock(&held, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let t = std::time::Instant::now();
    let out = run(
        "--ai-away-stop-hook",
        tmp.path(),
        &state,
        &stop("Tests pass. Should I merge?"),
    );
    let took = t.elapsed();
    drop(held);
    assert!(out.status.success() && out.stderr.is_empty());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a block");
    assert_eq!(
        v,
        serde_json::json!({"decision": "block", "reason": NUDGE_STOP})
    );
    assert!(took < std::time::Duration::from_secs(30), "{took:?}");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(saved["stopped"].as_u64().unwrap_or(0), 0, "not counted");
    assert!(!tmp.path().join("ai-away.stops").exists(), "no record");
}
