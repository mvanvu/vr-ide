//! End-to-end: the real binary as claude's PreToolUse hook for the workspace grant (P4-6,
//! AC-T14, D141–D143), on temp folders only. No claude runs: the hook gets the JSON claude would
//! send on stdin and answers the way claude's docs say it reads (exit 2 + stderr: deny; JSON
//! "ask"). The session tests (adopted from QC) run the settings file's own hook command through
//! `sh -c`, as claude does.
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

    // A shell command into the removed root (D141); one in the live root gets no answer.
    let bash = |cmd: String| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": a }).to_string()
    };
    let out = hook(&base, &roots, &bash(format!("rm -rf {}/x", b.display())));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &roots, &bash("ls".into()));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty());

    // Fail closed: garbage in, or no roots file (shell commands too).
    let out = hook(&base, &roots, "not json");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &base.join("gone.roots"), &edit(&a.join("f.txt")));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let out = hook(&base, &base.join("gone.roots"), &bash("ls".into()));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    // A tool the hook does not check is not refused.
    let fetch = r#"{"tool_name":"WebFetch","tool_input":{"url":"https://x"}}"#;
    let out = hook(&base, &base.join("gone.roots"), fetch);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// D143: the state folder holding the roots file is vr-ide's own, even when the file does not
/// name it: a session cannot write its roots file back.
#[test]
fn the_hook_refuses_writes_to_the_state_folder_it_lives_in() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let a = base.join("a");
    let usage_dir = base.join("state/ai-usage");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&usage_dir).unwrap();
    let roots = usage_dir.join("s.roots");
    std::fs::write(&roots, format!("vr-ide-roots 1\n+{}\nend\n", a.display())).unwrap();
    let out = hook(&base, &roots, &edit(&roots));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("own state"));
    let read = json!({ "tool_name": "Read", "tool_input": { "file_path": roots } }).to_string();
    let out = hook(&base, &roots, &read);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    // Claude's account folders under the state folder stay writable.
    let memory = base.join("state/accounts/w/projects/p/memory/m.md");
    let out = hook(&base, &roots, &edit(&memory));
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
        let (own, exempt) = roots::own_folders(Some(&state), None);
        let grant = Grant {
            roots: vec![a.clone(), b.clone()],
            own,
            exempt,
            start_dir: None,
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

/// QC P4-6: the settings' own hook command, run through `sh -c` with the real binary, follows
/// the session's roots file as vr-ide rewrites it.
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
        if ["Edit", "Write", "MultiEdit", "NotebookEdit"].contains(&tool) {
            asked(&o, tool);
        } else {
            silent(&o, tool);
        }
    }
    // The session's own roots file: no writes.
    for (tool, input) in each_tool(&file) {
        let o = s.run(&cmd, &input);
        if ["Read", "Glob", "Grep"].contains(&tool) {
            silent(&o, tool);
        } else {
            denied(&o, tool);
        }
    }
    symlink(&b, a.join("to_b")).unwrap();
    let via_link = call("Read", json!({ "file_path": a.join("to_b/f.txt") }), None);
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
    for (tool, input) in each_tool(&in_b) {
        let o = s.run(&cmd, &input);
        denied(&o, tool);
        assert!(o.err.contains("removed from the workspace"), "{}", o.err);
    }
    for (tool, input) in each_tool(&b) {
        denied(&s.run(&cmd, &input), &format!("{tool} on the folder"));
    }
    for (tool, input) in each_tool(&in_a) {
        silent(&s.run(&cmd, &input), tool);
    }
    // Link and `..` escapes into the removed root.
    std::fs::create_dir_all(a.join("x")).unwrap();
    for p in [
        a.join("to_b/f.txt"),
        a.join("../b/f.txt"),
        a.join("x/../../b/f.txt"),
    ] {
        for (tool, input) in each_tool(&p) {
            denied(&s.run(&cmd, &input), &format!("{tool} {}", p.display()));
        }
    }
    // Shell commands (D141).
    for c in [
        format!("rm -rf {}/x", b.display()),
        format!("sed -i 's/x/y/' {}", in_b.display()),
        format!("echo x > {}", in_b.display()),
        format!("cp {} {}/", in_b.display(), a.display()),
        format!("cd {} && ls", b.display()),
    ] {
        let input = call("Bash", json!({ "command": c }), Some(&a));
        denied(&s.run(&cmd, &input), &c);
    }
    let live = call("Bash", json!({ "command": "ls -la" }), Some(&a));
    silent(&s.run(&cmd, &live), "a command in a live root");
    // A relative path, or a search without a path, is read from the working folder.
    denied(
        &s.run(
            &cmd,
            &call("Read", json!({ "file_path": "f.txt" }), Some(&b)),
        ),
        "relative path under a removed cwd",
    );
    denied(
        &s.run(&cmd, &call("Glob", json!({ "pattern": "**/*" }), Some(&b))),
        "Glob, cwd in the removed root",
    );
    denied(
        &s.run(&cmd, &call("Grep", json!({ "pattern": "x" }), Some(&b))),
        "Grep, cwd in the removed root",
    );
    silent(
        &s.run(&cmd, &call("Glob", json!({ "pattern": "**/*" }), Some(&a))),
        "Glob, cwd in a",
    );

    // Fail closed: malformed or empty input; an unreadable, missing or linked roots file.
    denied(&s.run(&cmd, b"{not json"), "malformed JSON");
    denied(&s.run(&cmd, b""), "empty stdin");
    let copy = s.home.join("copy.roots");
    std::fs::copy(&file, &copy).unwrap();
    let other = format!("'{BIN}' hook-roots '{}'", copy.display());
    let input = &each_tool(&in_a)[0].1;
    silent(&s.run(&other, input), "copy readable");
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o000)).unwrap();
    denied(&s.run(&other, input), "unreadable roots file");
    std::fs::remove_file(&copy).unwrap();
    denied(&s.run(&other, input), "missing roots file");
    symlink(&file, &copy).unwrap();
    denied(&s.run(&other, input), "roots file is a link");
    std::fs::remove_file(&copy).unwrap();

    // b back in the workspace: allowed again.
    s.files()
        .roots
        .as_mut()
        .unwrap()
        .update(&[a.clone(), b.clone()])
        .unwrap();
    silent(&s.run(&cmd, &each_tool(&in_b)[1].1), "restored");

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

/// A session in `state` granted `roots`, its own hand-off file (when given) exempt as `start_run`
/// does; returns its files and its settings' hook command.
fn granted(
    state: &Path,
    roots: &[PathBuf],
    handoff: Option<&Path>,
) -> (usage::SessionFiles, String) {
    let (own, mut exempt) = roots::own_folders(Some(state), None);
    exempt.extend(handoff.map(Path::to_path_buf));
    let grant = Grant {
        roots: roots.to_vec(),
        own,
        exempt,
        start_dir: None,
    };
    let files =
        usage::prepare_claude_granted(state, Path::new(BIN), &[], &[], Some(&grant)).unwrap();
    let settings: Value = serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
    let pre = settings["hooks"]["PreToolUse"].as_array().unwrap();
    let ours = pre.iter().find(|e| e["matcher"] == MATCHER).unwrap();
    let cmd = ours["hooks"][0]["command"].as_str().unwrap().to_string();
    (files, cmd)
}

/// D141 / D143 through the real binary: shell commands naming a removed root are denied (Bash,
/// PowerShell, Monitor), live roots and outside paths are not, a session may write its own
/// hand-off file and no other session's.
#[test]
fn the_real_hook_guards_shell_commands_and_hand_off_files() {
    let s = Session::new();
    let outside = tempfile::tempdir().unwrap();
    let out_dir = outside.path().canonicalize().unwrap();
    let (a, b) = (s.a.clone(), s.b.clone());
    let handoffs = [
        s.state.join("ai/handoff/1-aaaa"),
        s.state.join("ai/handoff/2-bbbb"),
    ];
    let mut sessions: Vec<_> = handoffs
        .iter()
        .map(|h| granted(&s.state, &[a.clone(), b.clone()], Some(h)))
        .collect();
    let cmd = sessions[0].1.clone();
    let (own, other) = (handoffs[0].clone(), handoffs[1].clone());
    let (da, db) = (a.display(), b.display());
    let cmds = [
        format!("rm -rf {db}/f.txt"),
        format!("sed -i s/x/y/ {db}/f.txt"),
        format!("echo hi > {db}/f.txt"),
        format!("cp {da}/f.txt {db}/g.txt"),
        format!("cd {db} && ls"),
        format!("cd {db} && rm f.txt"),
        format!("cd {db}\nrm f.txt"),
        format!("echo hi >> '{db}/f.txt'"),
    ];
    // While b is a root: the hook has no opinion on any of them.
    for c in &cmds {
        silent(&s.run(&cmd, &sh("Bash", c, &a)), &format!("before: {c}"));
    }
    for (files, _) in &mut sessions {
        files
            .roots
            .as_mut()
            .unwrap()
            .update(std::slice::from_ref(&a))
            .unwrap();
    }
    for c in &cmds {
        let o = s.run(&cmd, &sh("Bash", c, &a));
        denied(&o, &format!("after: {c}"));
        assert!(
            o.err.contains("removed from the workspace"),
            "{c}: {}",
            o.err
        );
    }
    for t in ["PowerShell", "Monitor"] {
        denied(&s.run(&cmd, &sh(t, &format!("rm {db}/f.txt"), &a)), t);
    }
    // cwd inside the removed root
    denied(&s.run(&cmd, &sh("Bash", "ls", &b)), "cwd in removed root");
    // live root and outside paths stay silent
    for c in [
        format!("rm {da}/f.txt"),
        format!("echo hi > {da}/new.txt"),
        format!("sed -i s/x/y/ {da}/f.txt"),
        format!("cp {da}/f.txt {}/g.txt", out_dir.display()),
        "ls".to_string(),
    ] {
        silent(&s.run(&cmd, &sh("Bash", &c, &a)), &format!("live: {c}"));
    }
    // own hand-off file: writable; another session's and vr-ide's state: denied
    let echo = |p: &Path| sh("Bash", &format!("echo done > {}", p.display()), &a);
    silent(&s.run(&cmd, &echo(&own)), "own hand-off, shell");
    denied(&s.run(&cmd, &echo(&other)), "other hand-off, shell");
    denied(
        &s.run(&cmd, &echo(&s.state.join("ai-state"))),
        "ai-state, shell",
    );
    for t in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        let key = if t == "NotebookEdit" {
            "notebook_path"
        } else {
            "file_path"
        };
        let call_on = |p: &Path| call(t, json!({ key: p }), None);
        silent(&s.run(&cmd, &call_on(&own)), &format!("own via {t}"));
        denied(&s.run(&cmd, &call_on(&other)), &format!("other via {t}"));
        denied(
            &s.run(&cmd, &call_on(&s.state.join("ai-usage/x.roots"))),
            &format!("state via {t}"),
        );
    }
    // the Read tool may read the other session's file (only shell reads are refused)
    silent(
        &s.run(&cmd, &call("Read", json!({ "file_path": other }), None)),
        "Read tool on other hand-off",
    );
}

/// D141: the run restarted after a removal is not told about the removed root at all (its roots
/// file names only `a`; the App-side half of the restart is `the_session_restarts_without_the_
/// removed_root` in src/ai/roots_tests.rs): the real hook is silent, claude's own prompt applies.
#[test]
fn a_restarted_run_is_silent_about_the_removed_root() {
    let s = Session::new();
    let (files, cmd) = granted(&s.state, std::slice::from_ref(&s.a), None);
    let roots_file = files.roots.as_ref().unwrap().path.clone();
    let now = roots::read_roots(&roots_file).unwrap();
    assert_eq!((now.current, now.revoked), (vec![s.a.clone()], vec![]));
    silent(
        &s.run(
            &cmd,
            &sh("Bash", &format!("rm {}/f.txt", s.b.display()), &s.a),
        ),
        "restarted run, removed root: hook silent",
    );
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

/// D-WS2-34 through the real binary: a command with a glob run in a live root is not refused
/// because a taken-back folder lies below that root; a glob that can reach a taken-back root
/// outside every live one still is.
#[test]
fn a_glob_in_a_live_root_is_not_refused_for_a_taken_back_folder_below_it() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (x, y) = (base.join("x"), base.join("y"));
    let wt = x.join(".worktrees/a");
    let b = y.join("b");
    for d in [&wt, &b, &x.join("docs")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let roots = base.join("s.roots");
    std::fs::write(
        &roots,
        format!(
            "vr-ide-roots 1\n+{}\n-{}\n-{}\nend\n",
            x.display(),
            wt.display(),
            b.display()
        ),
    )
    .unwrap();
    let bash = |cmd: &str| {
        json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": x }).to_string()
    };
    for cmd in [
        "ls .worktrees/*".to_string(),
        "grep -n x docs/*.md".to_string(),
        format!("ls {}/.worktrees/*", x.display()),
    ] {
        let out = hook(&base, &roots, &bash(&cmd));
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        assert!(out.stderr.is_empty(), "{cmd}: {out:?}");
    }
    let out = hook(&base, &roots, &bash(&format!("rm -rf {}/*", y.display())));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}

/// D-WS2-34 AC-4 through the real binary and the roots file vr-ide writes: a session started in
/// `x` (a root, or no root while a worktree below it is one) keeps `x/.worktrees/a` for Edit and
/// a shell command after that worktree, and `x` itself, are taken back; a taken-back `y/b`
/// outside `x` is still refused, and so are writes into vr-ide's state folder inside `x`.
#[test]
fn the_real_hook_keeps_the_start_folder_after_a_worktree_below_it_is_taken_back() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let x = home.join("x");
    let wt = x.join(".worktrees/a");
    let (b, other) = (home.join("y/b"), home.join("other"));
    let state = x.join("state");
    for d in [&wt, &b, &other] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("f.txt"), "x").unwrap();
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let s = Session::new();
    // The start folder a root at start, or not (a worktree below it is one instead).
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
        let (own, exempt) = roots::own_folders(Some(&state), None);
        let grant = Grant {
            roots: start_roots.clone(),
            own,
            exempt,
            start_dir: Some(x.clone()),
        };
        let mut files =
            usage::prepare_claude_granted(&state, Path::new(BIN), &[], &[], Some(&grant)).unwrap();
        let settings: Value =
            serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
        let pre = settings["hooks"]["PreToolUse"].as_array().unwrap();
        let ours = pre.iter().find(|e| e["matcher"] == MATCHER).unwrap();
        let cmd = ours["hooks"][0]["command"].as_str().unwrap().to_string();
        let f = files.roots.as_mut().unwrap();
        for step in &steps {
            f.update(step).unwrap();
        }
        let now = roots::read_roots(&f.path).unwrap();
        assert_eq!(now.start_dir.as_ref(), Some(&x));
        assert!(now.revoked.contains(&b), "{now:?}");
        let what = format!("{start_roots:?}");
        let in_wt = wt.join("f.txt");
        let edit = call(
            "Edit",
            json!({ "file_path": in_wt, "old_string": "x", "new_string": "y" }),
            None,
        );
        silent(
            &s.run(&cmd, &edit),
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
        let edit_b = call("Edit", json!({ "file_path": in_b }), None);
        let o = s.run(&cmd, &edit_b);
        denied(&o, &format!("Edit in y/b, {what}"));
        assert!(o.err.contains("removed from the workspace"), "{}", o.err);
        denied(
            &s.run(&cmd, &sh("Bash", &format!("rm {}", in_b.display()), &x)),
            &format!("rm in y/b, {what}"),
        );
        denied(
            &s.run(&cmd, &sh("Bash", "rm f.txt", &b)),
            &format!("cwd in y/b, {what}"),
        );
        let own = call(
            "Write",
            json!({ "file_path": state.join("ai-state") }),
            None,
        );
        let o = s.run(&cmd, &own);
        denied(&o, &format!("state inside x, {what}"));
        assert!(o.err.contains("own state"), "{}", o.err);
    }
}
