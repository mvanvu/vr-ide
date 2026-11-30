//! End-to-end: the real binary as claude's PreToolUse hook in away mode (AW-1), on temp folders
//! only. No claude runs: the hook gets the JSON claude would send on stdin.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const REASON: &str = "The user is away (away mode). Do not ask; decide yourself, record the \
    choice, and list anything only the user can do in the return report.";

fn hook(home: &Path, state: &Path, stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg("--ai-away-hook")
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
