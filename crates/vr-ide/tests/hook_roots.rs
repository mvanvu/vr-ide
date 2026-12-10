//! End-to-end: the real binary called with the hook forms an older vr-ide wrote into the
//! settings of the claude runs it started (D-NOAI-1), on temp folders only. Such a run can
//! outlive that vr-ide: each form reads what claude writes on stdin, answers nothing and exits
//! 0, so claude goes on as without the hook; nothing is read or written on disk.
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_vr-ide");

/// Longest wait for one hook run: well past the helper's own stdin wait.
const RUN_LIMIT: Duration = Duration::from_secs(20);

/// `child`'s output once it exits; killed and the test failed when it has not exited within
/// [`RUN_LIMIT`].
fn bounded(mut child: Child) -> Output {
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = read(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + RUN_LIMIT;
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the hook did not exit within {RUN_LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Output {
        status,
        stdout: out.join().unwrap(),
        stderr: err.join().unwrap(),
    }
}

fn run(home: &Path, args: &[&OsStr], stdin: &str) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .env("VR_IDE_STATE_DIR", home.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    bounded(child)
}

fn silent(out: &Output) {
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stdout.is_empty() && out.stderr.is_empty(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

const CALL: &str = r#"{"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"/etc/passwd"},"cwd":"/w"}"#;

/// `hook-roots <roots file>`: its roots file gone with the upgrade cleanup or not, exit 0 and
/// silent (a non-zero answer would block the claude session).
#[test]
fn hook_roots_exits_0_silently_with_or_without_its_file() {
    let tmp = tempfile::tempdir().unwrap();
    let usage = tmp.path().join("state/ai-usage");
    std::fs::create_dir_all(&usage).unwrap();
    let present = usage.join("4242-1-0123456789abcdef0123456789abcdef.roots");
    std::fs::write(&present, "vr-ide-roots 1\nend\n").unwrap();
    let missing = usage.join("4242-2-0123456789abcdef0123456789abcdef.roots");
    for roots in [&present, &missing] {
        for stdin in [CALL, "", "not json"] {
            let out = run(
                tmp.path(),
                &[OsStr::new("hook-roots"), roots.as_os_str()],
                stdin,
            );
            silent(&out);
        }
    }
    assert_eq!(
        std::fs::read_to_string(&present).unwrap(),
        "vr-ide-roots 1\nend\n"
    );
    assert!(!missing.exists());
    assert!(
        !tmp.path().join("state/recovery").exists(),
        "the editor never started"
    );
}

/// The away hooks an even older vr-ide wrote: exit 0, silent.
#[test]
fn retired_away_hooks_exit_0_silently() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("away");
    for flag in ["--ai-away-hook", "--ai-away-stop-hook"] {
        let out = run(tmp.path(), &[OsStr::new(flag), file.as_os_str()], CALL);
        silent(&out);
    }
    assert!(!file.exists());
    assert!(!tmp.path().join("state").exists());
}

/// A caller that never closes stdin does not keep the hook running past its stdin wait.
#[test]
fn hook_roots_gives_up_on_open_stdin() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut child = Command::new(BIN)
        .arg("hook-roots")
        .arg(tmp.path().join("x.roots"))
        .env("HOME", tmp.path())
        .env("VR_IDE_STATE_DIR", tmp.path().join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"{\"session_id\":").unwrap();
    let out = bounded(child);
    drop(stdin);
    silent(&out);
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "{:?}",
        start.elapsed()
    );
}
