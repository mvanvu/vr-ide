//! End-to-end: the real binary under the name of a login launcher an older version set as
//! claude's `$BROWSER` (D-NOAI-1), on temp folders only. Under that name, with any arguments,
//! it exits 0 at once and silently: no opener runs, nothing is written, the editor never
//! starts. Every run has no display and a stand-in `xdg-open` that records being called.
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const START: &str = "https://claude.com/cai/oauth/authorize?code=true&client_id=c&redirect_uri=http%3A%2F%2Flocalhost%3A54545%2Fcallback&state=SECRET";

struct Fx {
    tmp: tempfile::TempDir,
    state: PathBuf,
    /// Written by the stand-in opener when it is called.
    opened: PathBuf,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let bin = tmp.path().join("path");
    std::fs::create_dir_all(&bin).unwrap();
    let opened = tmp.path().join("opened");
    for opener in ["xdg-open", "open"] {
        let p = bin.join(opener);
        let text = format!(
            "#!/bin/sh\nprintf 'ARG=%s\\n' \"$@\" > '{}'\nexit 7\n",
            opened.display()
        );
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Fx { tmp, state, opened }
}

fn launcher(f: &Fx, name: &str) -> PathBuf {
    let bin = f.state.join("ai-login/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let link = bin.join(name);
    if std::fs::symlink_metadata(&link).is_err() {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_vr-ide"), &link).unwrap();
    }
    link
}

fn run(f: &Fx, program: &Path, args: &[&str]) -> Output {
    let path = format!("{}:/usr/bin:/bin", f.tmp.path().join("path").display());
    Command::new(program)
        .args(args)
        .env("HOME", f.tmp.path())
        .env("VR_IDE_STATE_DIR", &f.state)
        .env("PATH", path)
        .env("BROWSER", launcher(f, "vr-ide-login.claude.work"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

#[test]
fn a_launcher_name_exits_0_silently_with_any_arguments() {
    let f = fx();
    let work = launcher(&f, "vr-ide-login.claude.work");
    let codex = launcher(&f, "vr-ide-login.codex.work");
    let odd = launcher(&f, "vr-ide-login.claude.Work");
    for (program, args) in [
        (&work, &[START][..]),
        (&work, &["https://example.com/a?b=c d&e"][..]),
        (&work, &["--help"][..]),
        (&work, &[][..]),
        (&work, &[START, "x"][..]),
        (&codex, &[START][..]),
        (&odd, &[START][..]),
    ] {
        let out = run(&f, program, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(!f.opened.exists(), "no opener ran");
    assert!(!f.state.join("ai-login/claude-work").exists());
    assert!(
        !f.state.join("recovery").exists(),
        "the editor never started"
    );
}
