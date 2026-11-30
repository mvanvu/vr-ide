//! End-to-end: the real binary as claude's PreToolUse hook for the workspace grant (P4-6,
//! AC-T14), on temp folders only. No claude runs: the hook gets the JSON claude would send on
//! stdin and answers the way claude's docs say it reads (exit 2 + stderr: deny; JSON "ask").
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn hook(home: &Path, roots: &Path, stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg("hook-roots")
        .arg(roots)
        .env("HOME", home)
        .env("VR_IDE_STATE_DIR", home.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The hook may answer before reading everything (it never does today); a closed pipe is
    // not this test's failure.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn edit(p: &Path) -> String {
    serde_json::json!({
        "session_id": "s",
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": { "file_path": p, "old_string": "a", "new_string": "b" },
    })
    .to_string()
}

#[test]
fn the_hook_denies_a_removed_root_and_leaves_the_rest_to_claude() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (a, b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(a.join(".claude")).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let roots = base.join("s.roots");
    std::fs::write(
        &roots,
        format!("vr-ide-roots 1\n+{}\n-{}\nend\n", a.display(), b.display()),
    )
    .unwrap();

    let out = hook(&base, &roots, &edit(&b.join("f.txt")));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    let reason = String::from_utf8(out.stderr).unwrap();
    assert!(reason.contains("removed from the workspace"), "{reason}");

    let out = hook(&base, &roots, &edit(&a.join("f.txt")));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty());

    let out = hook(&base, &roots, &edit(&a.join(".claude/settings.json")));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "ask");
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");

    // Fail closed: garbage in, or no roots file.
    let out = hook(&base, &roots, "not json");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &base.join("gone.roots"), &edit(&a.join("f.txt")));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    // A tool the hook does not check is not refused.
    let bash = r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#;
    let out = hook(&base, &base.join("gone.roots"), bash);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}
