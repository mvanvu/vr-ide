//! End-to-end: the real binary called with the statusLine and notify forms an older vr-ide
//! wrote into the settings of the claude and codex runs it started (D-NOAI-1), on temp folders
//! only. Each reads what its caller writes on stdin, prints nothing, writes nothing and exits
//! 0; a caller that never closes stdin does not keep it running.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const STEM: &str = "4242-1-0123456789abcdef0123456789abcdef";

fn report_path(tmp: &Path) -> PathBuf {
    let dir = tmp.join("state/ai-usage");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{STEM}.json")), "{}").unwrap();
    dir.join(format!("{STEM}.report"))
}

const STATUS: &str = r#"{"session_id":"0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b","cwd":"/w","model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":63,"resets_at":1}}}"#;

fn helper(home: &Path, report: &Path, stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg("--ai-statusline")
        .arg(report)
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

#[test]
fn statusline_reads_stdin_and_exits_0_silently() {
    let tmp = tempfile::tempdir().unwrap();
    let report = report_path(tmp.path());
    std::fs::write(tmp.path().join(".bashrc"), "rc").unwrap();
    for (target, stdin) in [
        (report.clone(), STATUS),
        (report.clone(), ""),
        (tmp.path().join(".bashrc"), STATUS),
    ] {
        let out = helper(tmp.path(), &target, stdin);
        assert_eq!(out.status.code(), Some(0));
        assert!(
            out.stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(!report.exists(), "nothing written");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(".bashrc")).unwrap(),
        "rc"
    );
    assert!(!tmp.path().join("state/recovery").exists());
}

/// claude never closing stdin: the helper gives up after its stdin wait.
#[test]
fn statusline_gives_up_on_open_stdin() {
    let tmp = tempfile::tempdir().unwrap();
    let report = report_path(tmp.path());
    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
        .arg("--ai-statusline")
        .arg(&report)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"{\"session_id\":").unwrap();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("helper still running after 10 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(stdin);
    assert!(status.success());
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "{:?}",
        start.elapsed()
    );
    assert!(!report.exists());
}

/// codex's notify form, as codex runs it (argv, the payload last, stdin closed): exit 0,
/// silent, nothing written.
#[test]
fn codex_notify_exits_0_silently() {
    let tmp = tempfile::tempdir().unwrap();
    let report = report_path(tmp.path());
    let payload = r#"{"type":"agent-turn-complete","thread-id":"t","turn-id":"t","cwd":"/w","input-messages":["my secret"]}"#;
    for body in [payload, "not json"] {
        let out = Command::new(env!("CARGO_BIN_EXE_vr-ide"))
            .arg("--ai-codex-notify")
            .arg(&report)
            .arg(body)
            .env("HOME", tmp.path())
            .env("VR_IDE_STATE_DIR", tmp.path().join("state"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }
    assert!(!report.exists());
    assert!(!tmp.path().join("state/recovery").exists());
}
