//! End-to-end: the real binary as claude's PreToolUse hook for the workspace grant (P4-6,
//! D141–D143, D-WS2-35, D-WS2-38), on temp folders only. No claude runs: the hook gets the JSON
//! claude would send on stdin and answers the way claude's docs say it reads (exit 2 + stderr:
//! deny; JSON "ask"). The session tests (adopted from QC) run the settings file's own hook
//! command through `sh -c`, as claude does.
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vr_ide::ai::roots::{self, Grant, MATCHER};
use vr_ide::ai::usage;

const BIN: &str = env!("CARGO_BIN_EXE_vr-ide");

/// Longest wait for one hook run: well past the hook's own watchdog, so a hook that never
/// answers fails its test instead of hanging the binary.
const RUN_LIMIT: Duration = Duration::from_secs(20);

/// `child`'s output once it exits, its stdin already given or held by the caller; killed and
/// the test failed when it has not exited within [`RUN_LIMIT`].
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

fn hook(home: &Path, roots: &Path, stdin: &str) -> Output {
    let mut child = Command::new(BIN)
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
    // not this test's failure. The pipe is closed as the statement ends.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    bounded(child)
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

/// The text of a refused write outside (it names the state folder).
const OUTSIDE: &str = "may write only in the folder it was started in";

/// AC-1, AC-3 through the real binary: a write outside the writable folders is refused (exit 2,
/// the reason naming the state folder), a read is not, a write in a writable folder gets no
/// answer, a `.claude` edit asks; fail closed for the edit and shell tools only.
#[test]
fn the_hook_refuses_a_write_outside_and_leaves_the_rest_to_claude() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (a, b, state) = (base.join("a"), base.join("b"), base.join("state"));
    std::fs::create_dir_all(a.join(".claude")).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let roots = base.join("s.roots");
    std::fs::write(
        &roots,
        format!(
            "vr-ide-roots 1\n+{}\n>{}\nend\n",
            a.display(),
            state.display()
        ),
    )
    .unwrap();

    let out = hook(&base, &roots, &edit(&b.join("f.txt")));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    let reason = String::from_utf8(out.stderr).unwrap();
    assert!(reason.contains(OUTSIDE), "{reason}");
    assert!(
        reason.contains(&format!("{}/", state.display())),
        "{reason}"
    );
    assert!(!reason.contains("removed"), "{reason}");
    let read = json!({ "tool_name": "Read", "tool_input": { "file_path": b.join("f.txt") } });
    let out = hook(&base, &roots, &read.to_string());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty());

    for p in [a.join("f.txt"), state.join("notes.txt")] {
        let out = hook(&base, &roots, &edit(&p));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }

    let out = hook(&base, &roots, &edit(&a.join(".claude/settings.json")));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "ask");
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");

    // A shell command writing outside; one that only reads there, or writes in `a`, is not.
    let bash = |cmd: String| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": a }).to_string()
    };
    let out = hook(&base, &roots, &bash(format!("rm -rf {}/x", b.display())));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(OUTSIDE));
    for cmd in [
        "ls".to_string(),
        format!("cat {}/f.txt", b.display()),
        "echo x > f.txt".to_string(),
    ] {
        let out = hook(&base, &roots, &bash(cmd.clone()));
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{cmd}");
    }

    // Fail closed: garbage in, or no roots file for an edit or a shell command; a read and a
    // tool the hook does not check are not refused.
    let out = hook(&base, &roots, "not json");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let gone = base.join("gone.roots");
    let out = hook(&base, &gone, &edit(&a.join("f.txt")));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &gone, &bash("ls".into()));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &gone, &read.to_string());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let fetch = r#"{"tool_name":"WebFetch","tool_input":{"url":"https://x"}}"#;
    let out = hook(&base, &gone, fetch);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// D-WS2-38 (AC-4): the session may write vr-ide's state folder, the roots file it lives in
/// included (the user's decision), and may not write vr-ide's config folder; both stay readable.
#[test]
fn the_hook_lets_a_session_write_the_state_folder_but_not_the_config_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (a, state, config) = (base.join("a"), base.join("state"), base.join("config"));
    let usage_dir = state.join("ai-usage");
    for d in [&a, &usage_dir, &config] {
        std::fs::create_dir_all(d).unwrap();
    }
    let roots = usage_dir.join("s.roots");
    std::fs::write(
        &roots,
        format!(
            "vr-ide-roots 1\n+{}\n>{}\n={}\nend\n",
            a.display(),
            state.display(),
            config.display()
        ),
    )
    .unwrap();
    for p in [
        roots.clone(),
        state.join("accounts/w/projects/p/memory/m.md"),
        state.join("ai-state"),
    ] {
        let out = hook(&base, &roots, &edit(&p));
        assert_eq!(out.status.code(), Some(0), "{p:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{p:?}");
    }
    let settings = config.join("settings.toml");
    let out = hook(&base, &roots, &edit(&settings));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("own settings folder"));
    let read = json!({ "tool_name": "Read", "tool_input": { "file_path": settings } });
    let out = hook(&base, &roots, &read.to_string());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let bash = |cmd: String| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": a }).to_string()
    };
    let out = hook(
        &base,
        &roots,
        &bash(format!("echo x > {}", settings.display())),
    );
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &roots, &bash(format!("cat {}", settings.display())));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// Review finding 4 (b): a hook that gets no answer out (here: stdin never closes) refuses the
/// call itself at about 5 s, before claude's 10 s timeout, which an older claude would let
/// through.
#[test]
fn a_hook_that_hangs_refuses_the_call_before_claudes_timeout() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut child = Command::new(BIN)
        .arg("hook-roots")
        .arg(tmp.path().join("s.roots"))
        .env("HOME", tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Held open, never written: the hook waits on it.
    let stdin = child.stdin.take().unwrap();
    let out = bounded(child);
    let took = start.elapsed();
    drop(stdin);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("refused"));
    assert!(
        took >= roots::WATCHDOG - Duration::from_millis(200)
            && took < Duration::from_secs(roots::HOOK_TIMEOUT),
        "{took:?}"
    );
}

// ---- a session's files with the real binary (QC P4-6) ---------------------------------------

struct Out {
    code: i32,
    out: String,
    err: String,
}

struct Session {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    state: PathBuf,
    a: PathBuf,
    b: PathBuf,
    files: Option<usage::SessionFiles>,
    settings: Value,
}

impl Session {
    /// A session granted roots `a` and `b`, its files made by vr-ide with this binary as the
    /// helper.
    fn new() -> Session {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let state = home.join("state");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .unwrap();
        let (a, b) = (home.join("w/a"), home.join("w/b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("f.txt"), "x").unwrap();
        }
        let grant = Grant {
            roots: vec![a.clone(), b.clone()],
            start_dir: None,
            state: Some(state.clone()),
            config: None,
        };
        let files =
            usage::prepare_claude_granted(&state, Path::new(BIN), &[], &[], Some(&grant)).unwrap();
        let settings = serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
        Session {
            _tmp: tmp,
            home,
            state,
            a,
            b,
            files: Some(files),
            settings,
        }
    }

    fn files(&mut self) -> &mut usage::SessionFiles {
        self.files.as_mut().unwrap()
    }

    fn roots_file(&self) -> PathBuf {
        self.files
            .as_ref()
            .unwrap()
            .roots
            .as_ref()
            .unwrap()
            .path
            .clone()
    }

    /// The settings' hook command for the grant.
    fn cmd(&self) -> String {
        let pre = self.settings["hooks"]["PreToolUse"].as_array().unwrap();
        let ours = pre.iter().find(|e| e["matcher"] == MATCHER).unwrap();
        assert_eq!(ours["hooks"][0]["onFailure"], "block");
        ours["hooks"][0]["command"].as_str().unwrap().to_string()
    }

    fn run(&self, cmd: &str, stdin: &[u8]) -> Out {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .env("HOME", &self.home)
            .env("VR_IDE_STATE_DIR", &self.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin);
        let o = bounded(child);
        Out {
            code: o.status.code().unwrap(),
            out: String::from_utf8(o.stdout).unwrap(),
            err: String::from_utf8(o.stderr).unwrap(),
        }
    }
}

fn call(tool: &str, input: Value, cwd: Option<&Path>) -> Vec<u8> {
    let mut v = json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input });
    if let Some(c) = cwd {
        v["cwd"] = json!(c);
    }
    v.to_string().into_bytes()
}

fn each_tool(p: &Path) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Read", call("Read", json!({ "file_path": p }), None)),
        (
            "Write",
            call("Write", json!({ "file_path": p, "content": "x" }), None),
        ),
        (
            "Edit",
            call(
                "Edit",
                json!({ "file_path": p, "old_string": "a", "new_string": "b" }),
                None,
            ),
        ),
        (
            "MultiEdit",
            call("MultiEdit", json!({ "file_path": p, "edits": [] }), None),
        ),
        (
            "NotebookEdit",
            call("NotebookEdit", json!({ "notebook_path": p }), None),
        ),
        (
            "Glob",
            call("Glob", json!({ "pattern": "**/*", "path": p }), None),
        ),
        (
            "Grep",
            call("Grep", json!({ "pattern": "x", "path": p }), None),
        ),
        (
            "Bash",
            call(
                "Bash",
                json!({ "command": format!("cat {}", p.display()) }),
                None,
            ),
        ),
    ]
}

fn silent(o: &Out, what: &str) {
    assert_eq!(
        (o.code, o.out.as_str(), o.err.as_str()),
        (0, "", ""),
        "{what}"
    );
}

fn denied(o: &Out, what: &str) {
    assert_eq!(o.code, 2, "{what}: {} / {}", o.out, o.err);
    assert!(o.out.is_empty(), "{what}");
    assert!(!o.err.is_empty(), "{what}");
}

fn asked(o: &Out, what: &str) {
    assert_eq!(o.code, 0, "{what}: {}", o.err);
    let v: Value = serde_json::from_str(&o.out).expect(what);
    assert_eq!(
        v["hookSpecificOutput"]["permissionDecision"], "ask",
        "{what}"
    );
}

const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// QC P4-6, AC-1 (D-WS2-35): the settings' own hook command, run through `sh -c` with the real
/// binary, follows the session's roots file as vr-ide rewrites it. A root that leaves the
/// workspace stays readable and is no longer writable; nothing is "taken back".
#[test]
fn the_real_hook_follows_a_running_session() {
    let mut s = Session::new();
    let cmd = s.cmd();
    assert!(cmd.contains(BIN), "{cmd}");
    let file = s.roots_file();
    assert_eq!(s.files().args[0], "--settings");
    assert_eq!(
        s.settings["permissions"]["allow"].as_array().unwrap().len(),
        4
    );
    assert!(s.settings["permissions"].get("defaultMode").is_none());
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    let (a, b) = (s.a.clone(), s.b.clone());
    let (in_a, in_b) = (a.join("f.txt"), b.join("f.txt"));
    // Inside both roots, every tool: no answer.
    for f in [&in_a, &in_b] {
        for (tool, input) in each_tool(f) {
            silent(&s.run(&cmd, &input), &format!("{tool} {}", f.display()));
        }
    }
    // `.claude`: the edit tools ask, reads pass.
    for (tool, input) in each_tool(&a.join(".claude/settings.json")) {
        let o = s.run(&cmd, &input);
        if EDITS.contains(&tool) {
            asked(&o, tool);
        } else {
            silent(&o, tool);
        }
    }
    // The state folder, the session's own roots file included, is writable (D-WS2-38).
    for (tool, input) in each_tool(&file) {
        silent(&s.run(&cmd, &input), tool);
    }
    symlink(&b, a.join("to_b")).unwrap();
    let via_link = call("Edit", json!({ "file_path": a.join("to_b/f.txt") }), None);
    silent(&s.run(&cmd, &via_link), "link while b is a root");

    // b leaves the workspace while the session runs: the file is replaced by a rename.
    let ino = std::fs::metadata(&file).unwrap().ino();
    s.files()
        .roots
        .as_mut()
        .unwrap()
        .update(std::slice::from_ref(&a))
        .unwrap();
    assert_ne!(
        std::fs::metadata(&file).unwrap().ino(),
        ino,
        "replaced by rename"
    );
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    let names: Vec<String> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|d| d.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.contains(".tmp")), "{names:?}");
    // Reads (the `cat` of each_tool too) pass; writes are refused as any write outside.
    std::fs::create_dir_all(a.join("x")).unwrap();
    for p in [
        in_b.clone(),
        b.clone(),
        a.join("to_b/f.txt"),
        a.join("../b/f.txt"),
        a.join("x/../../b/f.txt"),
    ] {
        for (tool, input) in each_tool(&p) {
            let o = s.run(&cmd, &input);
            if EDITS.contains(&tool) {
                denied(&o, &format!("{tool} {}", p.display()));
                assert!(o.err.contains(OUTSIDE), "{}", o.err);
                assert!(o.err.contains(&s.state.display().to_string()), "{}", o.err);
            } else {
                silent(&o, &format!("{tool} {}", p.display()));
            }
        }
    }
    for (tool, input) in each_tool(&in_a) {
        silent(&s.run(&cmd, &input), tool);
    }
    // Shell commands (D141): writes into b refused; reads and a working folder in b are not.
    for c in [
        format!("rm -rf {}/x", b.display()),
        format!("sed -i 's/x/y/' {}", in_b.display()),
        format!("echo x > {}", in_b.display()),
        format!("cp {} {}/", in_a.display(), b.display()),
    ] {
        let input = call("Bash", json!({ "command": c }), Some(&a));
        denied(&s.run(&cmd, &input), &c);
    }
    for (c, cwd) in [
        ("ls -la".to_string(), &a),
        (format!("cd {} && ls", b.display()), &a),
        (format!("cp {} {}/", in_b.display(), a.display()), &a),
        ("ls".to_string(), &b),
    ] {
        let input = call("Bash", json!({ "command": c }), Some(cwd));
        silent(&s.run(&cmd, &input), &c);
    }
    // A relative path is read from the working folder.
    denied(
        &s.run(
            &cmd,
            &call("Write", json!({ "file_path": "f.txt" }), Some(&b)),
        ),
        "relative write under a removed cwd",
    );
    silent(
        &s.run(
            &cmd,
            &call("Read", json!({ "file_path": "f.txt" }), Some(&b)),
        ),
        "relative read under a removed cwd",
    );
    silent(
        &s.run(&cmd, &call("Glob", json!({ "pattern": "**/*" }), Some(&b))),
        "Glob, cwd in b",
    );

    // Fail closed for a write: malformed or empty input; an unreadable, missing or linked roots
    // file. A read is never refused.
    denied(&s.run(&cmd, b"{not json"), "malformed JSON");
    denied(&s.run(&cmd, b""), "empty stdin");
    let copy = s.home.join("copy.roots");
    std::fs::copy(&file, &copy).unwrap();
    let other = format!("'{BIN}' hook-roots '{}'", copy.display());
    let write = call("Edit", json!({ "file_path": in_a }), None);
    let read = call("Read", json!({ "file_path": in_a }), None);
    silent(&s.run(&other, &write), "copy readable");
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o000)).unwrap();
    denied(&s.run(&other, &write), "unreadable roots file");
    silent(&s.run(&other, &read), "unreadable roots file, a read");
    std::fs::remove_file(&copy).unwrap();
    denied(&s.run(&other, &write), "missing roots file");
    symlink(&file, &copy).unwrap();
    denied(&s.run(&other, &write), "roots file is a link");
    std::fs::remove_file(&copy).unwrap();

    // b back in the workspace: writable again.
    s.files()
        .roots
        .as_mut()
        .unwrap()
        .update(&[a.clone(), b.clone()])
        .unwrap();
    silent(&s.run(&cmd, &each_tool(&in_b)[1].1), "back");

    // The file goes with the session.
    assert!(file.exists());
    s.files = None;
    assert!(!file.exists(), "removed with the session's files");
}

/// QC P4-6: a reader polling the roots file while vr-ide rewrites it never sees a torn file.
#[test]
fn the_roots_file_is_never_torn_while_rewritten() {
    let mut s = Session::new();
    let file = s.roots_file();
    let c = s.home.join("w/c");
    std::fs::create_dir_all(&c).unwrap();
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let reads = std::sync::Arc::new(AtomicU32::new(0));
    let (s2, r2, f2) = (stop.clone(), reads.clone(), file.clone());
    let reader = std::thread::spawn(move || {
        let (mut ok, mut bad) = (0u32, 0u32);
        while !s2.load(Relaxed) {
            match std::fs::read(&f2) {
                Ok(bytes) if roots::parse(&bytes).is_some() => ok += 1,
                Ok(_) => bad += 1,
                // A rename never leaves the path empty.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => bad += 1,
                // The machine ran out of descriptors or memory for a moment (a loaded
                // run): no file was seen, so none was torn.
                Err(_) => {}
            }
            r2.store(ok, Relaxed);
            std::thread::yield_now();
        }
        (ok, bad)
    });
    // The rewrites start once the reader has seen the file, so they are never all over
    // before it ran.
    let from = Instant::now();
    while reads.load(Relaxed) == 0 && from.elapsed() < Duration::from_secs(10) {
        std::thread::yield_now();
    }
    let a = s.a.clone();
    let f = s.files().roots.as_mut().unwrap();
    for _ in 0..60 {
        f.update(&[a.clone(), c.clone()]).unwrap();
        f.update(std::slice::from_ref(&a)).unwrap();
    }
    stop.store(true, Relaxed);
    let (ok, bad) = reader.join().unwrap();
    assert!(ok > 0);
    assert_eq!(bad, 0, "torn reads");
}

/// QC P4-6: without a grant the settings file has no hook and no allows, and no roots file is
/// made.
#[test]
fn no_grant_gives_none_of_it() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let files = usage::prepare_claude_granted(&state, Path::new(BIN), &[], &[], None).unwrap();
    assert!(files.roots.is_none() && !files.grant_failed);
    assert_eq!(files.args.len(), 2, "--settings <file> only");
    let v: Value = serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
    assert!(
        v.get("hooks").is_none() && v.get("permissions").is_none(),
        "{v}"
    );
    for d in std::fs::read_dir(files.settings.parent().unwrap()).unwrap() {
        let n = d.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!n.contains(".roots"), "{n}");
    }
}

// ---- QC P4-6 re-check (D141-D143) -------------------------------------------------------------

fn sh(tool: &str, cmd: &str, cwd: &Path) -> Vec<u8> {
    call(tool, json!({ "command": cmd }), Some(cwd))
}

/// A session in `state` granted `roots` and started in `start`; returns its files and its
/// settings' hook command.
fn granted(
    state: &Path,
    roots: &[PathBuf],
    start: Option<&Path>,
    config: Option<&Path>,
) -> (usage::SessionFiles, String) {
    let grant = Grant {
        roots: roots.to_vec(),
        start_dir: start.map(Path::to_path_buf),
        state: Some(state.to_path_buf()),
        config: config.map(Path::to_path_buf),
    };
    let files =
        usage::prepare_claude_granted(state, Path::new(BIN), &[], &[], Some(&grant)).unwrap();
    let settings: Value = serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
    let pre = settings["hooks"]["PreToolUse"].as_array().unwrap();
    let ours = pre.iter().find(|e| e["matcher"] == MATCHER).unwrap();
    let cmd = ours["hooks"][0]["command"].as_str().unwrap().to_string();
    (files, cmd)
}

/// D141, AC-3 through the real binary: shell commands writing into a root that left the
/// workspace, or anywhere outside, are refused (Bash, PowerShell, Monitor); before it left they
/// get no answer; writes in a live root and in the state folder (every session's hand-off file
/// included, D-WS2-38) get none either.
#[test]
fn the_real_hook_guards_shell_writes() {
    let s = Session::new();
    let outside = tempfile::tempdir().unwrap();
    let out_dir = outside.path().canonicalize().unwrap();
    let (a, b) = (s.a.clone(), s.b.clone());
    let (mut files, cmd) = granted(&s.state, &[a.clone(), b.clone()], None, None);
    let (da, db) = (a.display(), b.display());
    let cmds = [
        format!("rm -rf {db}/f.txt"),
        format!("sed -i s/x/y/ {db}/f.txt"),
        format!("echo hi > {db}/f.txt"),
        format!("cp {da}/f.txt {db}/g.txt"),
        format!("cd {db} && rm f.txt"),
        format!("cd {db}\nrm f.txt"),
        format!("echo hi >> '{db}/f.txt'"),
    ];
    for c in &cmds {
        silent(&s.run(&cmd, &sh("Bash", c, &a)), &format!("before: {c}"));
    }
    files
        .roots
        .as_mut()
        .unwrap()
        .update(std::slice::from_ref(&a))
        .unwrap();
    for c in &cmds {
        let o = s.run(&cmd, &sh("Bash", c, &a));
        denied(&o, &format!("after: {c}"));
        assert!(o.err.contains(OUTSIDE), "{c}: {}", o.err);
    }
    for t in ["PowerShell", "Monitor"] {
        denied(&s.run(&cmd, &sh(t, &format!("rm {db}/f.txt"), &a)), t);
    }
    denied(
        &s.run(&cmd, &sh("Bash", "rm f.txt", &b)),
        "cwd in b, a write",
    );
    denied(
        &s.run(
            &cmd,
            &sh(
                "Bash",
                &format!("cp {da}/f.txt {}/g.txt", out_dir.display()),
                &a,
            ),
        ),
        "a copy outside",
    );
    for (c, cwd) in [
        (format!("rm {da}/f.txt"), &a),
        (format!("echo hi > {da}/new.txt"), &a),
        (format!("sed -i s/x/y/ {da}/f.txt"), &a),
        (format!("cd {db} && ls"), &a),
        ("ls".to_string(), &b),
    ] {
        silent(&s.run(&cmd, &sh("Bash", &c, cwd)), &format!("live: {c}"));
    }
    for p in [
        s.state.join("ai/handoff/1-aaaa"),
        s.state.join("ai/handoff/2-bbbb"),
        s.state.join("ai-state"),
    ] {
        let echo = sh("Bash", &format!("echo done > {}", p.display()), &a);
        silent(&s.run(&cmd, &echo), &format!("shell {}", p.display()));
        for t in EDITS {
            let key = if t == "NotebookEdit" {
                "notebook_path"
            } else {
                "file_path"
            };
            let input = call(t, json!({ key: p }), None);
            silent(&s.run(&cmd, &input), &format!("{t} {}", p.display()));
        }
    }
}

/// A run granted one root may read another folder and may not write it (no answer for the
/// read, a refusal for the write).
#[test]
fn a_run_may_not_write_a_root_it_was_not_given() {
    let s = Session::new();
    let (_files, cmd) = granted(&s.state, std::slice::from_ref(&s.a), None, None);
    let b = s.b.display();
    denied(
        &s.run(&cmd, &sh("Bash", &format!("rm {b}/f.txt"), &s.a)),
        "rm in b",
    );
    silent(
        &s.run(&cmd, &sh("Bash", &format!("cat {b}/f.txt"), &s.a)),
        "cat in b",
    );
}

/// A glob or brace word is judged by every path it can expand to (finding 1, FU-HOOKGAPS):
/// one in a writable folder gets no answer; one whose folder lies outside, that braces make
/// absolute, or that can match vr-ide's config folder is refused; one that can match a
/// `.claude` folder asks. A hard link to the config folder and a script handed to a shell as a
/// here-string or after `-c --` are refused too (findings 2, 3).
#[test]
fn a_glob_is_judged_by_every_path_it_can_match() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (x, y) = (base.join("x"), base.join("y"));
    let config = x.join(".config/vr-ide");
    for d in [
        &x.join(".worktrees/a"),
        &y.join("b"),
        &x.join("docs"),
        &x.join(".claude"),
        &config,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let roots = base.join("s.roots");
    std::fs::write(
        &roots,
        format!(
            "vr-ide-roots 1\n+{}\n={}\nend\n",
            x.display(),
            config.display()
        ),
    )
    .unwrap();
    let bash = |cmd: &str| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": x }).to_string()
    };
    let (xs, ys, cs) = (x.display(), y.display(), config.display());
    for cmd in [
        "rm -rf .worktrees/*".to_string(),
        "rm docs/*.md".to_string(),
        "touch docs/x{1..3}.md".to_string(),
        format!("rm -rf {xs}/.worktrees/*"),
        format!("ls {ys}/*"),
        format!("ln -s {cs}/settings.toml s"),
    ] {
        let out = hook(&base, &roots, &bash(&cmd));
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{cmd}: {out:?}"
        );
    }
    for cmd in [
        "echo '{}' > .clau*/settings.json",
        "rm -rf .cl*",
        "touch {.claude,docs}/settings.json",
        "ln .claude/settings.json s",
    ] {
        let out = hook(&base, &roots, &bash(cmd));
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            v["hookSpecificOutput"]["permissionDecision"], "ask",
            "{cmd}"
        );
    }
    for cmd in [
        format!("rm -rf {ys}/*"),
        format!("rm -rf {xs}/{{a,../y}}"),
        format!("cp f {{{ys}/b/f,}}"),
        format!("rm {{{cs}/settings.toml,}}"),
        "echo x > .config/vr-id?/settings.toml".to_string(),
        "rm -rf .config/*".to_string(),
        "rm -rf .c*".to_string(),
        // The user's shell may set `dotglob`.
        "rm -rf *".to_string(),
        format!("ln {cs}/settings.toml s"),
        format!("bash <<< 'rm -rf {ys}/b'"),
        format!("bash -c -- 'rm -rf {ys}/b'"),
    ] {
        let out = hook(&base, &roots, &bash(&cmd));
        assert_eq!(out.status.code(), Some(2), "{cmd}: {out:?}");
    }
}

/// Round-3 findings 1 and 5 through the real binary: a session started in a folder whose name
/// holds glob and brace characters writes there through the shell like anywhere else (only that
/// folder writable, so a path split at its `[` would land outside); with home writable,
/// removing, moving or changing the permissions of a folder holding vr-ide's config folder is
/// refused (D-WS2-46, a `find -delete` and `rsync --delete` too), creating in or copying into it
/// is not, and `mv` is judged by its sources (D-WS2-48). A home holding a stand-in character is
/// refused (FU-HOOKLOW AC-2).
#[test]
fn the_real_hook_takes_a_folder_name_literally_and_guards_the_config_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let w = home.join("app[v2]{x,y}*");
    let config = home.join(".config/vr-ide");
    let marked_home = home.join("h\u{10002A}");
    for d in [&w, &config, &marked_home] {
        std::fs::create_dir_all(d).unwrap();
    }
    let roots_file = |name: &str, writable: &[&Path]| {
        let path = home.join(name);
        let plus: String = writable
            .iter()
            .map(|p| format!("+{}\n", p.display()))
            .collect();
        std::fs::write(
            &path,
            format!("vr-ide-roots 1\n{plus}={}\nend\n", config.display()),
        )
        .unwrap();
        path
    };
    let only_w = roots_file("w.roots", &[w.as_path()]);
    let with_home = roots_file("home.roots", &[w.as_path(), home.as_path()]);
    let bash = |cmd: &str| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": w }).to_string()
    };
    let quiet = |roots: &Path, cmd: &str| {
        let out = hook(&home, roots, &bash(cmd));
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{cmd}: {out:?}"
        );
    };
    let ws = w.display();
    for cmd in [
        "echo x > out.txt".to_string(),
        "git commit -m x".to_string(),
        "rm *.o".to_string(),
        format!("echo x > \"{ws}/f\""),
    ] {
        quiet(only_w.as_path(), cmd.as_str());
    }
    for cmd in [
        "cp out.txt ~/",
        "mkdir -p ~/.config/other",
        "mv out.txt ~/",
        "find ~/x -delete",
    ] {
        quiet(with_home.as_path(), cmd);
    }
    for cmd in [
        "rm -rf ~/.config",
        "mv ~/.config ~/x",
        "chmod -R 000 ~",
        "find ~ -name x -delete",
        "rsync -a --delete out/ ~/",
    ] {
        let out = hook(&home, &with_home, &bash(cmd));
        assert_eq!(out.status.code(), Some(2), "{cmd}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("own settings folder"),
            "{cmd}"
        );
    }
    let out = hook(&marked_home, &only_w, &bash("echo x > out.txt"));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("could not read"),
        "{out:?}"
    );
}

/// D-WS2-35 AC-2, AC-4 through the real binary and the roots file vr-ide writes: a session
/// started in `x` (a root at start, or not while a worktree below it is one) writes
/// `x/.worktrees/a` with Edit and the shell after that worktree, and `x` itself, left the
/// workspace; `y/b`, which left too and lies outside `x`, is readable and not writable; vr-ide's
/// config folder inside `x` stays unwritable; a `.claude` edit in `x` asks.
#[test]
fn the_real_hook_lets_a_session_write_its_start_folder_whatever_the_workspace_lists() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let x = home.join("x");
    let wt = x.join(".worktrees/a");
    let (b, other) = (home.join("y/b"), home.join("other"));
    let config = x.join("config");
    let state = home.join("state");
    for d in [&wt, &b, &other, &config] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("f.txt"), "x").unwrap();
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let s = Session::new();
    for (start_roots, steps) in [
        (
            vec![x.clone(), other.clone(), b.clone()],
            vec![vec![other.clone(), b.clone()], vec![other.clone()]],
        ),
        (
            vec![wt.clone(), other.clone(), b.clone()],
            vec![vec![other.clone()]],
        ),
    ] {
        let (mut files, cmd) = granted(&state, &start_roots, Some(&x), Some(&config));
        let f = files.roots.as_mut().unwrap();
        for step in &steps {
            f.update(step).unwrap();
        }
        let now = roots::read_roots(&f.path).unwrap();
        assert!(now.writable.contains(&x), "{now:?}");
        assert!(!now.writable.contains(&b), "{now:?}");
        let what = format!("{start_roots:?}");
        let in_wt = wt.join("f.txt");
        let edit_wt = call(
            "Edit",
            json!({ "file_path": in_wt, "old_string": "x", "new_string": "y" }),
            None,
        );
        silent(
            &s.run(&cmd, &edit_wt),
            &format!("Edit in the worktree, {what}"),
        );
        for c in [
            format!("echo y > {}", in_wt.display()),
            format!("rm -rf {}", wt.display()),
        ] {
            silent(&s.run(&cmd, &sh("Bash", &c, &x)), &format!("{c}, {what}"));
        }
        silent(
            &s.run(&cmd, &sh("Bash", "rm f.txt", &wt)),
            &format!("cwd in the worktree, {what}"),
        );
        let in_b = b.join("f.txt");
        let o = s.run(&cmd, &call("Edit", json!({ "file_path": in_b }), None));
        denied(&o, &format!("Edit in y/b, {what}"));
        assert!(o.err.contains(OUTSIDE), "{}", o.err);
        silent(
            &s.run(&cmd, &call("Read", json!({ "file_path": in_b }), None)),
            &format!("Read in y/b, {what}"),
        );
        denied(
            &s.run(&cmd, &sh("Bash", &format!("rm {}", in_b.display()), &x)),
            &format!("rm in y/b, {what}"),
        );
        denied(
            &s.run(&cmd, &sh("Bash", "rm f.txt", &b)),
            &format!("cwd in y/b, a write, {what}"),
        );
        silent(
            &s.run(&cmd, &sh("Bash", "cat f.txt", &b)),
            &format!("cwd in y/b, a read, {what}"),
        );
        let own = call(
            "Write",
            json!({ "file_path": config.join("settings.toml") }),
            None,
        );
        let o = s.run(&cmd, &own);
        denied(&o, &format!("config inside x, {what}"));
        assert!(o.err.contains("own settings folder"), "{}", o.err);
        let dot = call(
            "Edit",
            json!({ "file_path": x.join(".claude/settings.json") }),
            None,
        );
        asked(&s.run(&cmd, &dot), &format!(".claude in x, {what}"));
        let st = call("Write", json!({ "file_path": state.join("n.txt") }), None);
        silent(&s.run(&cmd, &st), &format!("state folder, {what}"));
    }
}

/// A hook that hangs (stdin never closes) is refused (exit 2) by its own watchdog, well before
/// claude's 10 s timeout: here on a session's real roots file, within 3 to 8 s.
#[test]
fn a_hung_hook_is_refused_within_about_five_seconds() {
    let s = Session::new();
    let file = s.roots_file();
    let t = Instant::now();
    let mut child = Command::new(BIN)
        .arg("hook-roots")
        .arg(&file)
        .env("HOME", &s.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap(); // held open, nothing written
    let out = bounded(child);
    let took = t.elapsed();
    drop(stdin);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        took >= Duration::from_secs(3) && took <= Duration::from_secs(8),
        "{took:?}"
    );
}
