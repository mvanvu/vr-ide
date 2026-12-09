//! P4-6 (spec Track T item 12, AC-T13, AC-T14; D130–D132): every open local workspace root
//! is granted to a local claude session (argv, allow rules in the one settings file) and taken
//! back at once when it leaves the workspace (the roots file the session's PreToolUse hook
//! reads on every call). The claude here is a script that logs its argv and settings file; the
//! tests play claude's part for the hook: they take the roots file from the settings' hook
//! command and ask [`decide`] what claude would be told.

use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    BROKEN, Decision, MATCHER, OWN, PROTECTED, REVOKED, Roots, allow_rules, answer, claude_version,
    decide, for_session, grantable, own_folders, parse, read_roots, render,
};
use crate::ai::spawn::{Kind, StartMode};
use crate::ai_tests::{WAIT, ai_app, pass, script, tool};
use crate::app::App;

/// Moves the script at `path` to `<its folder>/versions/2.1.332` and leaves a link to it at
/// `path`, the way claude's installer lays out a claude new enough for the grant.
pub(crate) fn versioned(path: &Path) -> PathBuf {
    versioned_as(path, "2.1.332")
}

pub(crate) fn versioned_as(path: &Path, version: &str) -> PathBuf {
    let dir = path.parent().unwrap().join("versions");
    std::fs::create_dir_all(&dir).unwrap();
    let real = dir.join(version);
    std::fs::rename(path, &real).unwrap();
    symlink(&real, path).unwrap();
    path.to_path_buf()
}

/// The edit tools: the only ones a `.claude` path or vr-ide's own folders matter to.
const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap()
}

fn dir(p: &Path) -> PathBuf {
    std::fs::create_dir_all(p).unwrap();
    canon(p)
}

fn roots(current: &[&Path], revoked: &[&Path]) -> Roots {
    Roots {
        current: current.iter().map(|p| p.to_path_buf()).collect(),
        revoked: revoked.iter().map(|p| p.to_path_buf()).collect(),
        ..Roots::default()
    }
}

/// `r` with vr-ide's state folder `state` (and its exempt parts) as its own folders.
fn with_state(mut r: Roots, state: &Path) -> Roots {
    let (own, exempt) = own_folders(Some(state), None);
    r.own = own;
    r.exempt = exempt;
    r
}

/// The roots file of a session started as `l` logged in the folder `start`: `r` with vr-ide's
/// state folder `state`, the run's own hand-off file as one more exempt path (auto-clear writes
/// it), and `start` as its start folder.
fn session_roots(r: Roots, state: &Path, l: &Logged, start: &Path) -> Roots {
    let mut r = with_state(r, state);
    assert!(Path::new(&l.handoff).is_absolute(), "{l:?}");
    r.exempt.push(PathBuf::from(&l.handoff));
    r.start_dir = Some(start.to_path_buf());
    r
}

/// A shell call of `tool` running `cmd` in `cwd`.
fn sh(tool: &str, cmd: &str, cwd: &Path) -> Vec<u8> {
    call(tool, json!({ "command": cmd }), Some(cwd))
}

/// The JSON claude sends a PreToolUse hook.
fn call(tool: &str, input: Value, cwd: Option<&Path>) -> Vec<u8> {
    let mut v = json!({
        "session_id": "s",
        "hook_event_name": "PreToolUse",
        "permission_mode": "acceptEdits",
        "tool_name": tool,
        "tool_input": input,
    });
    if let Some(c) = cwd {
        v["cwd"] = json!(c);
    }
    v.to_string().into_bytes()
}

/// One call of each file tool on `p` (as claude names its path field).
fn each_tool(p: &Path) -> Vec<(&'static str, Vec<u8>)> {
    let s = p.to_str().unwrap();
    vec![
        ("Read", call("Read", json!({ "file_path": s }), None)),
        (
            "Write",
            call("Write", json!({ "file_path": s, "content": "x" }), None),
        ),
        (
            "Edit",
            call(
                "Edit",
                json!({ "file_path": s, "old_string": "a", "new_string": "b" }),
                None,
            ),
        ),
        (
            "MultiEdit",
            call("MultiEdit", json!({ "file_path": s, "edits": [] }), None),
        ),
        (
            "NotebookEdit",
            call(
                "NotebookEdit",
                json!({ "notebook_path": s, "new_source": "" }),
                None,
            ),
        ),
        (
            "Glob",
            call("Glob", json!({ "pattern": "**/*", "path": s }), None),
        ),
        (
            "Grep",
            call("Grep", json!({ "pattern": "x", "path": s }), None),
        ),
    ]
}

/// Two roots `a` and `b` (with a file each) and a folder `out` outside both.
fn three() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let a = dir(&t.path().join("a"));
    let b = dir(&t.path().join("b"));
    let out = dir(&t.path().join("out"));
    for d in [&a, &b, &out] {
        std::fs::write(d.join("f.txt"), "x").unwrap();
    }
    (t, a, b, out)
}

// ---- the roots file --------------------------------------------------------------------------

#[test]
fn the_roots_file_reads_back_what_was_written() {
    let r = roots(
        &[Path::new("/w/a"), Path::new("/w/b c")],
        &[Path::new("/w/old")],
    );
    let text = render(&r);
    assert_eq!(
        String::from_utf8(text.clone()).unwrap(),
        "vr-ide-roots 1\n+/w/a\n+/w/b c\n-/w/old\nend\n"
    );
    assert_eq!(parse(&text), Some(r));
    // A path with a line break is never written (it was never granted either).
    let odd = roots(&[Path::new("/w/a"), Path::new("/w/x\ny")], &[]);
    assert_eq!(parse(&render(&odd)), Some(roots(&[Path::new("/w/a")], &[])));
    // vr-ide's own folders and their exempt parts.
    let own = with_state(roots(&[Path::new("/w/a")], &[]), Path::new("/s"));
    assert_eq!(
        String::from_utf8(render(&own)).unwrap(),
        "vr-ide-roots 1\n+/w/a\n=/s\n%/s/accounts\n%/s/team/snap\nend\n"
    );
    assert_eq!(parse(&render(&own)), Some(own));
    // The session's start folder (D-WS2-34): one line, last.
    let mut started = roots(&[Path::new("/w/a")], &[Path::new("/w/x/wt")]);
    started.start_dir = Some(PathBuf::from("/w/x"));
    assert_eq!(
        String::from_utf8(render(&started)).unwrap(),
        "vr-ide-roots 1\n+/w/a\n-/w/x/wt\n@/w/x\nend\n"
    );
    assert_eq!(parse(&render(&started)), Some(started));
    // One that cannot be named is left out: the hook is then only stricter.
    let mut odd = roots(&[Path::new("/w/a")], &[]);
    odd.start_dir = Some(PathBuf::from("/w/x\ny"));
    assert_eq!(parse(&render(&odd)), Some(roots(&[Path::new("/w/a")], &[])));
}

#[test]
fn a_damaged_roots_file_is_not_read() {
    for bad in [
        "",
        "+/w/a\nend\n",
        "vr-ide-roots 2\n+/w/a\nend\n",
        "vr-ide-roots 1\n+/w/a\n",
        "vr-ide-roots 1\n+w/a\nend\n",
        "vr-ide-roots 1\n*/w/a\nend\n",
        "vr-ide-roots 1\n+/w/a\nend\n+/w/b\n",
        "vr-ide-roots 1\n+\nend\n",
        "vr-ide-roots 1\n@/w/x\n@/w/y\nend\n",
        "vr-ide-roots 1\n@w/x\nend\n",
        "vr-ide-roots 1\n@\nend\n",
    ] {
        assert_eq!(parse(bad.as_bytes()), None, "{bad:?}");
    }
    assert_eq!(parse(b"vr-ide-roots 1\nend\n"), Some(roots(&[], &[])));
}

#[test]
fn only_a_small_regular_file_is_read_as_the_roots_file() {
    let t = tempfile::tempdir().unwrap();
    let good = t.path().join("s.roots");
    std::fs::write(&good, render(&roots(&[Path::new("/w/a")], &[]))).unwrap();
    assert_eq!(read_roots(&good), Some(roots(&[Path::new("/w/a")], &[])));
    assert_eq!(read_roots(&t.path().join("missing.roots")), None);
    let link = t.path().join("link.roots");
    symlink(&good, &link).unwrap();
    assert_eq!(read_roots(&link), None, "a link is never followed");
    let fifo = t.path().join("fifo.roots");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    assert_eq!(read_roots(&fifo), None, "a FIFO neither blocks nor counts");
    let big = t.path().join("big.roots");
    let mut text = String::from("vr-ide-roots 1\n");
    while text.len() <= super::FILE_MAX as usize {
        text.push_str(
            "+/w/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
        );
    }
    text.push_str("end\n");
    std::fs::write(&big, text).unwrap();
    assert_eq!(read_roots(&big), None);
}

// ---- the hook's decision ---------------------------------------------------------------------

#[test]
fn a_file_in_a_current_root_is_left_to_claude() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a, &b], &[]);
    for (tool, input) in each_tool(&a.join("f.txt")) {
        assert_eq!(decide(&input, Some(&r)), Decision::Silent, "{tool}");
    }
    // A new file in a new folder of a root.
    for (tool, input) in each_tool(&b.join("new/deeper/g.txt")) {
        assert_eq!(decide(&input, Some(&r)), Decision::Silent, "{tool}");
    }
}

/// AC-T14 at the decision: every file tool on a removed root is denied.
#[test]
fn a_file_in_a_removed_root_is_denied_for_every_file_tool() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    for (tool, input) in each_tool(&b.join("f.txt")) {
        assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED), "{tool}");
    }
    for (tool, input) in each_tool(&b) {
        assert_eq!(
            decide(&input, Some(&r)),
            Decision::Deny(REVOKED),
            "{tool} on the folder"
        );
    }
}

/// Outside every root, current or removed: claude's own rules decide (AC-T13: it still prompts).
#[test]
fn a_file_outside_every_root_is_left_to_claude() {
    let (_t, a, b, out) = three();
    let r = roots(&[&a], &[&b]);
    for (tool, input) in each_tool(&out.join("f.txt")) {
        assert_eq!(decide(&input, Some(&r)), Decision::Silent, "{tool}");
    }
}

#[test]
fn dot_dot_into_a_removed_root_is_denied() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    let up = a.join("../b/f.txt");
    for (tool, input) in each_tool(&up) {
        assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED), "{tool}");
    }
    let nested = a.join("x/../../b/f.txt");
    let input = call("Read", json!({ "file_path": nested }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED));
    // Glob's pattern and Grep's glob are paths too.
    let glob = call("Glob", json!({ "pattern": "../b/**", "path": a }), None);
    assert_eq!(decide(&glob, Some(&r)), Decision::Deny(REVOKED));
    let abs = call(
        "Glob",
        json!({ "pattern": format!("{}/**/*.txt", b.display()) }),
        Some(&a),
    );
    assert_eq!(decide(&abs, Some(&r)), Decision::Deny(REVOKED));
    let grep = call(
        "Grep",
        json!({ "pattern": "x", "path": a, "glob": "../b/*.txt" }),
        None,
    );
    assert_eq!(decide(&grep, Some(&r)), Decision::Deny(REVOKED));
    // claude folds `..` as text before it opens the file: a link in the removed root back into
    // a current one does not make `b/link/../f.txt` (= b/f.txt) reachable.
    let sub = dir(&a.join("sub"));
    symlink(&sub, b.join("back")).unwrap();
    let folded = call(
        "Edit",
        json!({ "file_path": b.join("back/../f.txt") }),
        None,
    );
    assert_eq!(decide(&folded, Some(&r)), Decision::Deny(REVOKED));
    // `..` that stays inside the root is fine.
    let inside = call("Read", json!({ "file_path": a.join("x/../f.txt") }), None);
    assert_eq!(decide(&inside, Some(&r)), Decision::Silent);
}

#[test]
fn a_link_into_a_removed_root_is_denied() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    // A folder link, a file link, a chain of links, and a dangling link a Write would create
    // its target through.
    symlink(&b, a.join("to_b")).unwrap();
    symlink(b.join("f.txt"), a.join("file_link")).unwrap();
    symlink(a.join("to_b"), a.join("chain")).unwrap();
    symlink(b.join("new.txt"), a.join("dangling")).unwrap();
    symlink("../b", a.join("relative")).unwrap();
    for p in [
        a.join("to_b/f.txt"),
        a.join("to_b"),
        a.join("file_link"),
        a.join("chain/f.txt"),
        a.join("dangling"),
        a.join("relative/f.txt"),
    ] {
        for (tool, input) in each_tool(&p) {
            assert_eq!(
                decide(&input, Some(&r)),
                Decision::Deny(REVOKED),
                "{tool} {}",
                p.display()
            );
        }
    }
    // `..` after a link is the link target's parent.
    let sub = dir(&b.join("sub"));
    symlink(&sub, a.join("to_sub")).unwrap();
    let input = call(
        "Read",
        json!({ "file_path": a.join("to_sub/../f.txt") }),
        None,
    );
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED));
}

/// A root opened through a link is the same root as its target.
#[test]
fn a_root_written_through_a_link_matches_its_target() {
    let (t, a, b, _) = three();
    let b_link = t.path().join("b_link");
    symlink(&b, &b_link).unwrap();
    let r = roots(&[&a], &[&b_link]);
    let input = call("Read", json!({ "file_path": b.join("f.txt") }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED));
}

#[test]
fn a_link_loop_fails_closed() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    symlink(a.join("loop2"), a.join("loop1")).unwrap();
    symlink(a.join("loop1"), a.join("loop2")).unwrap();
    let input = call("Read", json!({ "file_path": a.join("loop1/f.txt") }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(BROKEN));
}

/// A root inside a removed one keeps its files; a removed root inside a current one too.
#[test]
fn a_file_still_under_a_current_root_keeps_access() {
    let (_t, a, _, _) = three();
    let inner = dir(&a.join("inner"));
    std::fs::write(inner.join("g.txt"), "x").unwrap();
    let r = roots(&[&a], &[&inner]);
    let input = call("Edit", json!({ "file_path": inner.join("g.txt") }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Silent);
    let r = roots(&[&inner], &[&a]);
    assert_eq!(decide(&input, Some(&r)), Decision::Silent);
    let other = call("Edit", json!({ "file_path": a.join("f.txt") }), None);
    assert_eq!(decide(&other, Some(&r)), Decision::Deny(REVOKED));
}

/// `.claude/**` inside a root is never pre-approved: the hook asks before an edit (AC-T13: it
/// still prompts), also through a link and `..`; reads and searches pass as anywhere else in
/// the root (review finding 5); the team's worktrees under `.claude/worktrees/<name>/` are
/// ordinary folders.
#[test]
fn dot_claude_inside_a_root_asks_before_an_edit() {
    let (_t, a, _, out) = three();
    let r = roots(&[&a], &[]);
    let claude = dir(&a.join(".claude"));
    std::fs::write(claude.join("settings.json"), "{}").unwrap();
    symlink(&claude, a.join("cfg")).unwrap();
    for p in [
        claude.join("settings.json"),
        claude.clone(),
        a.join("sub/.claude/agents/x.md"),
        a.join("cfg/settings.json"),
        a.join("src/../.claude/settings.json"),
        a.join(".claude/worktrees"),
        a.join(".claude/worktrees/w/.claude/settings.json"),
    ] {
        for (tool, input) in each_tool(&p) {
            let want = if EDITS.contains(&tool) {
                Decision::Ask(PROTECTED)
            } else {
                Decision::Silent
            };
            assert_eq!(decide(&input, Some(&r)), want, "{tool} {}", p.display());
        }
    }
    for p in [
        a.join(".claude/worktrees/w"),
        a.join(".claude/worktrees/w/src/main.rs"),
        a.join("not.claude/x"),
    ] {
        for (tool, input) in each_tool(&p) {
            assert_eq!(
                decide(&input, Some(&r)),
                Decision::Silent,
                "{tool} {}",
                p.display()
            );
        }
    }
    // Outside every root claude's own protection applies; vr-ide says nothing.
    let input = call("Read", json!({ "file_path": out.join(".claude/x") }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Silent);
}

/// A removed root wins over `.claude` (deny, not ask).
#[test]
fn a_removed_roots_dot_claude_is_denied() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    let input = call(
        "Read",
        json!({ "file_path": b.join(".claude/settings.json") }),
        None,
    );
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(REVOKED));
}

/// Glob and Grep without a path search claude's working folder.
#[test]
fn a_search_without_a_path_checks_the_working_folder() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    let glob = call("Glob", json!({ "pattern": "**/*.rs" }), Some(&b));
    assert_eq!(decide(&glob, Some(&r)), Decision::Deny(REVOKED));
    let grep = call("Grep", json!({ "pattern": "x" }), Some(&b));
    assert_eq!(decide(&grep, Some(&r)), Decision::Deny(REVOKED));
    let glob = call("Glob", json!({ "pattern": "**/*.rs" }), Some(&a));
    assert_eq!(decide(&glob, Some(&r)), Decision::Silent);
    let rel = call("Read", json!({ "file_path": "f.txt" }), Some(&b));
    assert_eq!(decide(&rel, Some(&r)), Decision::Deny(REVOKED));
}

/// Anything the hook cannot read is refused (fail closed); a tool it does not check is left
/// alone even then.
#[test]
fn a_malformed_hook_input_fails_closed() {
    let (_t, a, b, _) = three();
    let r = roots(&[&a], &[&b]);
    let f = a.join("f.txt");
    let bad: Vec<Vec<u8>> = vec![
        b"not json".to_vec(),
        b"".to_vec(),
        b"[]".to_vec(),
        json!({ "tool_input": { "file_path": f } })
            .to_string()
            .into_bytes(),
        json!({ "tool_name": 3, "tool_input": { "file_path": f } })
            .to_string()
            .into_bytes(),
        call("Read", json!(null), None),
        call("Read", json!({}), None),
        call("Read", json!({ "file_path": 7 }), None),
        call("Edit", json!({ "path": f }), None),
        call("Read", json!({ "file_path": "relative.txt" }), None),
        call(
            "Read",
            json!({ "file_path": "f.txt" }),
            Some(Path::new("relative")),
        ),
        call("Glob", json!({ "pattern": "*" }), None),
        call("Glob", json!({ "path": a }), None),
        call("Grep", json!({ "pattern": "x", "path": 1 }), None),
        call("Read", json!({ "file_path": "~someone/x" }), Some(&a)),
        call("Read", json!({ "file_path": "/w/a\u{0}b" }), None),
    ];
    for input in &bad {
        assert_eq!(
            decide(input, Some(&r)),
            Decision::Deny(BROKEN),
            "{}",
            String::from_utf8_lossy(input)
        );
    }
    // A shell call it cannot read is refused too.
    for input in [
        call("Bash", json!(null), Some(&a)),
        call("Bash", json!({ "command": 3 }), Some(&a)),
        call(
            "PowerShell",
            json!({ "command": "ls" }),
            Some(Path::new("rel")),
        ),
    ] {
        assert_eq!(decide(&input, Some(&r)), Decision::Deny(BROKEN));
    }
    // No roots file: every checked tool is refused (shell commands too); another tool is not
    // this hook's business.
    for (tool, input) in each_tool(&f) {
        assert_eq!(decide(&input, None), Decision::Deny(BROKEN), "{tool}");
    }
    let bash = sh("Bash", "ls", &a);
    assert_eq!(decide(&bash, None), Decision::Deny(BROKEN));
    assert_eq!(decide(&bash, Some(&r)), Decision::Silent);
    let fetch = call("WebFetch", json!({ "url": "https://x" }), Some(&a));
    assert_eq!(decide(&fetch, None), Decision::Silent);
}

// ---- shell commands (D141) -------------------------------------------------------------------

/// AC-T14 for the shell: once a root is removed, a command that names a path in it, in any
/// spelling, or runs in it, is refused; a command in a live root gets no answer (claude's own
/// prompt decides).
#[test]
fn a_shell_command_into_a_removed_root_is_denied() {
    let (t, a, b, out) = three();
    let r = roots(&[&a], &[&b]);
    std::fs::create_dir_all(b.join("sub")).unwrap();
    symlink(&b, a.join("to_b")).unwrap();
    let bs = b.display().to_string();
    let parent = t.path().canonicalize().unwrap();
    let home = std::env::var("HOME").unwrap();
    for cmd in [
        format!("rm -rf {bs}/x"),
        format!("sed -i 's/a/b/' {bs}/f.txt"),
        format!("echo x > {bs}/f.txt"),
        format!("echo x >{bs}/f.txt"),
        format!("cp {bs}/s {}/", a.display()),
        format!("cd {bs} && ls"),
        format!("cat '{bs}'/f.txt"),
        format!("cat \"{bs}/f.txt\""),
        format!("cat {}", bs.replace('/', "\\/")),
        format!("cat {}/../b/f.txt", a.display()),
        "cat to_b/f.txt".to_string(),
        "cat ../b/f.txt".to_string(),
        format!("cd {} && cat b/f.txt", parent.display()),
        format!("cd {} && rm -rf *", parent.display()),
        format!("rm -rf {}/b*", parent.display()),
        format!("ls {}/{{a,b}}", parent.display()),
        format!("tar -C{bs} -cf x.tar ."),
        format!("dd if={bs}/f.txt of=x"),
        format!("make --directory={bs}"),
        format!("X=$(cat {bs}/f.txt); echo $X"),
        format!("grep -r x {bs}"),
    ] {
        for tool in ["Bash", "PowerShell", "Monitor"] {
            assert_eq!(
                decide(&sh(tool, &cmd, &a), Some(&r)),
                Decision::Deny(REVOKED),
                "{tool}: {cmd}"
            );
        }
    }
    // `~` and `$HOME` are the user's home.
    if let Ok(rel) = b.strip_prefix(&home) {
        for cmd in [
            format!("cat ~/{}", rel.display()),
            format!("cat $HOME/{}", rel.display()),
        ] {
            assert_eq!(
                decide(&sh("Bash", &cmd, &a), Some(&r)),
                Decision::Deny(REVOKED)
            );
        }
    }
    // Run in the removed root, or in a folder of it.
    for cwd in [&b, &b.join("sub")] {
        assert_eq!(
            decide(&sh("Bash", "ls", cwd), Some(&r)),
            Decision::Deny(REVOKED)
        );
    }
    // In a live root, or outside every root: no answer.
    for cmd in [
        "ls".to_string(),
        format!("rm -rf {}/x", a.display()),
        format!("cat {}/f.txt", out.display()),
        "cargo test --manifest-path Cargo.toml".to_string(),
        "ls *.rs".to_string(),
        "echo 'a b' | grep -c b".to_string(),
    ] {
        assert_eq!(
            decide(&sh("Bash", &cmd, &a), Some(&r)),
            Decision::Silent,
            "{cmd}"
        );
    }
    // A Monitor WebSocket watch names no path.
    let ws = call("Monitor", json!({ "ws": { "url": "wss://x" } }), Some(&a));
    assert_eq!(decide(&ws, Some(&r)), Decision::Silent);
    // A command that names too many paths to check is refused.
    let many: String = (0..super::SHELL_PATHS_MAX + 1)
        .map(|i| format!("w{i} "))
        .collect();
    assert_eq!(
        decide(&sh("Bash", &many, &a), Some(&r)),
        Decision::Deny(BROKEN)
    );
}

// ---- vr-ide's own folders (D143) -------------------------------------------------------------

/// No session may change vr-ide's state or config folder, its roots file included: the edit
/// tools and every shell command naming them (a read too: code cannot tell a read-only command)
/// are refused; the read tools pass, and so do claude's account folders and the plugin snapshots
/// (claude keeps its memory there, sessions run plugin scripts).
#[test]
fn writes_into_vr_ides_own_folders_are_denied() {
    let (t, a, _, _) = three();
    let state = dir(&t.path().join("state"));
    let config = dir(&t.path().join("config"));
    let roots_file = state.join("ai-usage/x.roots");
    let mut r = with_state(roots(&[&a], &[]), &state);
    r.own.push(config.clone());
    for p in [
        roots_file.clone(),
        state.join("ai-state"),
        config.join("settings.toml"),
        a.join("../state/ai-usage/y.json"),
    ] {
        for (tool, input) in each_tool(&p) {
            let want = if EDITS.contains(&tool) {
                Decision::Deny(OWN)
            } else {
                Decision::Silent
            };
            assert_eq!(decide(&input, Some(&r)), want, "{tool} {}", p.display());
        }
        for cmd in [
            format!("echo + > {}", p.display()),
            format!("cat {}", p.display()),
        ] {
            assert_eq!(
                decide(&sh("Bash", &cmd, &a), Some(&r)),
                Decision::Deny(OWN),
                "{cmd}"
            );
        }
    }
    // Through a link in a root.
    symlink(&state, a.join("st")).unwrap();
    let input = call("Write", json!({ "file_path": a.join("st/ai-state") }), None);
    assert_eq!(decide(&input, Some(&r)), Decision::Deny(OWN));
    // The exempt parts.
    for p in [
        state.join("accounts/work/projects/p/memory/m.md"),
        state.join("team/snap/abc/scripts/run.sh"),
    ] {
        let input = call("Write", json!({ "file_path": p }), None);
        assert_eq!(
            decide(&input, Some(&r)),
            Decision::Silent,
            "{}",
            p.display()
        );
        let cmd = format!("sh {}", p.display());
        assert_eq!(decide(&sh("Bash", &cmd, &a), Some(&r)), Decision::Silent);
    }
}

/// D143: `$HOME`, a root holding vr-ide's state or config folder, and a root with a line
/// break are never granted; any other root is.
#[test]
fn home_and_roots_holding_vr_ides_folders_are_not_granted() {
    let t = tempfile::tempdir().unwrap();
    let home = dir(&t.path().join("home"));
    let state = dir(&home.join(".local/state/vr-ide"));
    let config = dir(&home.join(".config/vr-ide"));
    let proj = dir(&home.join("proj"));
    let (own, _) = own_folders(Some(&state), Some(&config));
    assert!(grantable(&proj, Some(&home), &own));
    for bad in [
        home.clone(),
        home.join("."),
        home.join(".local"),
        home.join(".config"),
        state.clone(),
        PathBuf::from("/"),
        home.join("odd\nname"),
        PathBuf::from("rel"),
    ] {
        assert!(!grantable(&bad, Some(&home), &own), "{}", bad.display());
    }
    // A root that is a link to home is home.
    symlink(&home, t.path().join("h")).unwrap();
    assert!(!grantable(&t.path().join("h"), Some(&home), &own));
}

// ---- the hook's own failures (review finding 4) ----------------------------------------------

/// claude's version comes from its installer's `versions/<x.y.z>` file the command links to.
#[test]
fn the_claude_version_is_read_from_its_versions_folder() {
    let t = tempfile::tempdir().unwrap();
    let c = script(t.path(), "claude", "#!/bin/sh\n");
    assert_eq!(claude_version(&c), None, "not in a versions folder");
    let c = versioned_as(&c, "2.1.295");
    assert_eq!(claude_version(&c), Some((2, 1, 295)));
    for bad in ["2.1", "2.1.x", "2.1.3.4", "v2.1.300", "2..1"] {
        let d = tempfile::tempdir().unwrap();
        let c = versioned_as(&script(d.path(), "claude", "#!/bin/sh\n"), bad);
        assert_eq!(claude_version(&c), None, "{bad}");
    }
}

/// A panic in the hook refuses the call (exit 2, the reason on stderr) instead of crashing
/// with claude's "non-blocking error" (a claude before 2.1.295 lets the call go ahead). Run in
/// a child copy of this test binary, since the guard ends the process.
#[test]
fn a_panic_in_the_hook_refuses_the_call() {
    const CHILD: &str = "VR_IDE_ROOTS_PANIC_CHILD";
    if std::env::var_os(CHILD).is_some() {
        super::guard(Duration::from_secs(60));
        panic!("the hook broke");
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "ai::roots::tests::a_panic_in_the_hook_refuses_the_call",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(BROKEN),
        "{out:?}"
    );
}

/// Deny: exit 2 with the reason on stderr (claude's documented blocking exit); ask: claude's
/// JSON on stdout; silent: nothing.
#[test]
fn the_answer_is_what_claude_reads() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(answer(&Decision::Deny(REVOKED), &mut out, &mut err), 2);
    assert!(out.is_empty());
    assert_eq!(String::from_utf8(err).unwrap(), REVOKED);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(answer(&Decision::Ask(PROTECTED), &mut out, &mut err), 0);
    assert!(err.is_empty());
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        v,
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "ask",
            "permissionDecisionReason": PROTECTED,
        }})
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(answer(&Decision::Silent, &mut out, &mut err), 0);
    assert!(out.is_empty() && err.is_empty());
}

#[test]
fn the_hook_command_is_parsed_from_exactly_its_two_words() {
    let os = |w: &[&str]| w.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        crate::cli::ai_roots_hook(&os(&["hook-roots", "/s/ai-usage/x.roots"])),
        Some(PathBuf::from("/s/ai-usage/x.roots"))
    );
    for bad in [
        os(&["hook-roots"]),
        os(&["hook-roots", "rel.roots"]),
        os(&["hook-roots", "/a", "/b"]),
        os(&["--hook-roots", "/a"]),
    ] {
        assert_eq!(crate::cli::ai_roots_hook(&bad), None, "{bad:?}");
    }
}

// ---- allow rules -----------------------------------------------------------------------------

#[test]
fn allow_rules_cover_each_usable_root_and_never_dot_claude() {
    let list: Vec<PathBuf> = [
        "/w/a",
        "/w/b c",
        "/w/star*",
        "/w/q?",
        "/w/[x]",
        "/w/back\\slash",
        "/w/bang!",
        "/w/hash#",
        "/w/{brace}",
        "/",
        "/home/u/.claude",
        "/home/u/.claude/plugins",
        "/w/repo/.claude/worktrees/p4",
        "/w/tab\there",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    assert_eq!(
        allow_rules(&list),
        vec![
            "Read(//w/a/**)",
            "Edit(//w/a/**)",
            "Read(//w/b c/**)",
            "Edit(//w/b c/**)",
            "Read(//w/repo/.claude/worktrees/p4/**)",
            "Edit(//w/repo/.claude/worktrees/p4/**)",
        ]
    );
}

// ---- sessions --------------------------------------------------------------------------------

/// Logs its argv (`\x1f` between words), `SET|<settings>`, `HANDOFF|<its hand-off file>` and
/// `END`, made in a file of its own
/// and added to the log in one write (two sessions' lines never interleave), then shows
/// claude's idle input box and waits.
const CLAUDE: &str = "#!/bin/sh\n\
set=; prev=\n\
for a in \"$@\"; do\n\
  [ \"$prev\" = --settings ] && set=$a\n\
  prev=$a\n\
done\n\
{\n\
printf 'ARGV|'; printf '%s\\037' \"$@\"; echo\n\
if [ -n \"$set\" ]; then printf 'SET|'; tr -d '\\n' < \"$set\"; echo; fi\n\
printf 'HANDOFF|%s\\n' \"$VR_IDE_HANDOFF\"\n\
echo END\n\
} > \"$LOG.$$\"\n\
cat \"$LOG.$$\" >> \"$LOG\"\n\
rm \"$LOG.$$\"\n\
printf '\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n\\342\\235\\257 \\n\
\\342\\224\\200\\342\\224\\200\\342\\224\\200\\342\\224\\200\\n  ? for shortcuts\\n'\n\
exec cat\n";

/// A conversation id for the sessions here.
const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";

struct Env {
    d: tempfile::TempDir,
    /// Holds the roots added after the project.
    other: tempfile::TempDir,
    /// Holds vr-ide's state folder (outside every root: a root holding it is not granted).
    _state: tempfile::TempDir,
    app: App,
    log: PathBuf,
    /// The first root (the project folder).
    a: PathBuf,
}

#[derive(Debug)]
struct Logged {
    argv: Vec<String>,
    settings: Value,
    /// `VR_IDE_HANDOFF` as the run got it (empty: none).
    handoff: String,
}

impl Env {
    fn new() -> Env {
        let (d, mut app) = ai_app();
        // The product default (test_app turns it off for the older tests).
        app.settings.ai_edit_all_workspaces = vr_config::Settings::default().ai_edit_all_workspaces;
        let state_tmp = tempfile::tempdir().unwrap();
        let state = state_tmp.path().join(".state");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .unwrap();
        app.ai.state_dir = Some(state);
        let log = d.path().join("claude.log");
        let claude = script(
            d.path(),
            "claude",
            &CLAUDE.replace("$LOG", &log.display().to_string()),
        );
        app.settings.ai_tools[0] = tool("claude", &versioned(&claude), true);
        app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
        let a = canon(d.path());
        let other = tempfile::tempdir().unwrap();
        Env {
            d,
            app,
            log,
            a,
            other,
            _state: state_tmp,
        }
    }

    /// Session `i` has its conversation id and is at its idle input box.
    fn idle(&mut self, i: usize) {
        crate::ai_tests::wait_for(&self.app, i, |s| s.contains("for shortcuts"));
        self.app.ai.sessions[i]
            .usage
            .get_or_insert_with(Default::default)
            .session_id = Some(ID.to_string());
    }

    /// Loop passes until `n` starts are logged.
    fn pass_until_starts(&mut self, n: usize) -> Vec<Logged> {
        let deadline = Instant::now() + WAIT;
        loop {
            pass(&mut self.app, Instant::now());
            let text = std::fs::read_to_string(&self.log).unwrap_or_default();
            if text.lines().filter(|l| *l == "END").count() >= n {
                return logged(&text);
            }
            assert!(
                Instant::now() < deadline,
                "{n} starts never logged:\n{text}\n{:?}",
                self.app.notices
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A folder outside the project (a nested root is refused), added as a root.
    fn add(&mut self, name: &str) -> PathBuf {
        let p = dir(&self.other.path().join(name));
        self.app.add_root(&p).unwrap();
        p
    }

    fn remove(&mut self, p: &Path) {
        let id = self
            .app
            .workspace
            .roots()
            .iter()
            .find(|r| r.local_path() == Some(p))
            .unwrap()
            .id;
        self.app.remove_root(id).unwrap();
    }

    fn start(&mut self, i: usize) {
        let t = self.app.settings.ai_tools[i].clone();
        let root = self.a.clone();
        crate::ai::spawn_session(&mut self.app, &t, None, StartMode::New, &root, None).unwrap();
    }

    fn starts(&self, n: usize) -> Vec<Logged> {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = std::fs::read_to_string(&self.log).unwrap_or_default();
            if text.lines().filter(|l| *l == "END").count() >= n {
                return logged(&text);
            }
            assert!(
                Instant::now() < deadline,
                "{n} starts never logged:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn logged(text: &str) -> Vec<Logged> {
    let mut out: Vec<Logged> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("ARGV|") {
            let mut argv: Vec<String> = rest.split('\u{1f}').map(str::to_string).collect();
            argv.pop();
            out.push(Logged {
                argv,
                settings: Value::Null,
                handoff: String::new(),
            });
        } else if let Some(rest) = line.strip_prefix("SET|") {
            out.last_mut().unwrap().settings = serde_json::from_str(rest).unwrap();
        } else if let Some(rest) = line.strip_prefix("HANDOFF|") {
            out.last_mut().unwrap().handoff = rest.to_string();
        }
    }
    out
}

/// The roots file named by the settings' hook command (`'<exe>' hook-roots '<file>'`), after
/// checking the entry is the one claude runs for every file tool.
fn hook_file(settings: &Value) -> PathBuf {
    let pre = settings["hooks"]["PreToolUse"].as_array().unwrap();
    let ours: Vec<&Value> = pre.iter().filter(|e| e["matcher"] == MATCHER).collect();
    assert_eq!(ours.len(), 1, "{settings}");
    let h = &ours[0]["hooks"][0];
    assert_eq!(h["type"], "command");
    assert_eq!(h["onFailure"], "block");
    assert_eq!(h["timeout"], 10);
    let cmd = h["command"].as_str().unwrap();
    let (_, rest) = cmd.split_once("' hook-roots '").expect(cmd);
    PathBuf::from(rest.strip_suffix('\'').unwrap())
}

/// What claude would be told for `tool` on `p` right now.
fn hook(file: &Path, tool: &str, p: &Path) -> Decision {
    let input = each_tool(p)
        .into_iter()
        .find(|(t, _)| *t == tool)
        .unwrap()
        .1;
    decide(&input, read_roots(file).as_ref())
}

fn allows(settings: &Value) -> Vec<String> {
    settings["permissions"]["allow"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

/// AC-T13: with two local roots, a new claude tab gets both as `--add-dir` before
/// `--settings` (which ends the variadic flag), no permission mode (D141: claude's own, so
/// shell commands keep their prompts), Read and Edit allows for both (no Bash, nothing under
/// `.claude`) and the hook on the file and shell tools, all in the one settings file next to
/// its statusLine; the roots file is private and names vr-ide's own folders.
#[test]
fn a_new_claude_tab_gets_every_local_root() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let l = &e.starts(1)[0];
    assert_eq!(
        l.argv[..4],
        [
            "--add-dir",
            e.a.to_str().unwrap(),
            "--add-dir",
            b.to_str().unwrap(),
        ],
        "{:?}",
        l.argv
    );
    assert_eq!(l.argv[4], "--settings");
    let settings_path = &l.argv[5];
    assert_eq!(l.argv[6], "--base", "{:?}", l.argv);
    assert!(!l.argv.iter().any(|w| w == "--permission-mode"));
    assert_eq!(MATCHER.split('|').count(), super::TOOLS.len());
    for t in ["Bash", "PowerShell", "Monitor"] {
        assert!(MATCHER.split('|').any(|m| m == t), "{t}");
    }
    let s = &l.settings;
    assert!(s["statusLine"]["command"].is_string(), "{s}");
    let want = |p: &Path| {
        let p = p.display();
        vec![format!("Read(/{p}/**)"), format!("Edit(/{p}/**)")]
    };
    let mut rules = want(&e.a);
    rules.extend(want(&b));
    assert_eq!(allows(s), rules);
    assert!(
        !allows(s)
            .iter()
            .any(|r| r.contains("Bash") || r.contains(".claude"))
    );
    let file = hook_file(s);
    assert_eq!(
        file.parent(),
        Path::new(settings_path).parent(),
        "next to the settings file"
    );
    use std::os::unix::fs::MetadataExt;
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    let state = e.app.ai.state_dir.clone().unwrap();
    assert_eq!(
        read_roots(&file),
        Some(session_roots(roots(&[&e.a, &b], &[]), &state, l, &e.a)),
        "{}",
        std::fs::read_to_string(&file).unwrap()
    );
    // Each root is silent to the hook (claude's allows decide); a file outside still prompts.
    for root in [&e.a, &b] {
        assert_eq!(hook(&file, "Edit", &root.join("f.txt")), Decision::Silent);
    }
    assert_eq!(
        hook(&file, "Edit", &e.d.path().join("../elsewhere.txt")),
        Decision::Silent
    );
    assert_eq!(
        hook(&file, "Edit", &b.join(".claude/settings.json")),
        Decision::Ask(PROTECTED)
    );
    // The other tool (not claude) gets none of it.
    e.start(1);
    let text = crate::ai_tests::wait_for(&e.app, 1, |s| s.contains("ARGV:"));
    assert!(
        !text.contains("--add-dir") && !text.contains("--permission-mode"),
        "{text}"
    );
}

/// D143: a root holding vr-ide's state folder is not granted (no `--add-dir`, no allow, not in
/// the roots file); the other roots are.
#[test]
fn a_root_holding_vr_ides_state_is_not_granted() {
    let mut e = Env::new();
    let state = e.app.ai.state_dir.clone().unwrap();
    let holder = canon(state.parent().unwrap());
    e.app.add_root(&holder).unwrap();
    e.start(0);
    let l = &e.starts(1)[0];
    let h = holder.to_str().unwrap();
    assert!(!l.argv.iter().any(|w| w == h), "{:?}", l.argv);
    assert!(!allows(&l.settings).iter().any(|r| r.contains(h)));
    assert!(l.argv.iter().any(|w| w == e.a.to_str().unwrap()));
    let file = hook_file(&l.settings);
    assert_eq!(read_roots(&file).unwrap().current, vec![e.a.clone()]);
    // Removing it takes nothing back (it was never given).
    let id = e
        .app
        .workspace
        .roots()
        .iter()
        .find(|r| r.local_path() == Some(holder.as_path()))
        .unwrap()
        .id;
    e.app.remove_root(id).unwrap();
    assert!(read_roots(&file).unwrap().revoked.is_empty());
}

/// Auto-clear (HU-0) with the grant: a session may write its own hand-off file, with the edit
/// tools and from the shell, also after the roots file is rewritten; another session's hand-off
/// file and the rest of vr-ide's state folder stay refused.
#[test]
fn a_session_may_write_only_its_own_hand_off_file() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    e.start(0);
    let l = e.starts(2);
    let (file, own) = (hook_file(&l[0].settings), PathBuf::from(&l[0].handoff));
    let other = PathBuf::from(&l[1].handoff);
    let state = e.app.ai.state_dir.clone().unwrap();
    assert!(
        own.starts_with(&state) && other.starts_with(&state),
        "{l:?}"
    );
    assert_ne!(own, other);
    let a = e.a.clone();
    let check = |file: &Path| {
        let r = read_roots(file);
        for tool in EDITS {
            assert_eq!(hook(file, tool, &own), Decision::Silent, "{tool}");
            assert_eq!(hook(file, tool, &other), Decision::Deny(OWN), "{tool}");
            assert_eq!(
                hook(file, tool, &state.join("ai-state")),
                Decision::Deny(OWN),
                "{tool}"
            );
        }
        let echo = |p: &Path| sh("Bash", &format!("echo done > {}", p.display()), &a);
        assert_eq!(decide(&echo(&own), r.as_ref()), Decision::Silent);
        assert_eq!(decide(&echo(&other), r.as_ref()), Decision::Deny(OWN));
        assert_eq!(
            decide(&echo(&state.join("ai-state")), r.as_ref()),
            Decision::Deny(OWN)
        );
    };
    check(&file);
    // The second session's file names its own hand-off, not the first one's.
    let second = hook_file(&l[1].settings);
    assert_eq!(hook(&second, "Write", &own), Decision::Deny(OWN));
    assert_eq!(hook(&second, "Write", &other), Decision::Silent);
    // A root change rewrites the file; the exception stays.
    e.remove(&b);
    check(&file);
}

/// AC-T14 and D132: a running session loses a root the moment it leaves the workspace, keeps
/// the others, gets it back when it is added again; a root added while it runs is current too
/// and is taken back the same way.
#[test]
fn removing_a_root_revokes_it_at_once_and_adding_it_back_restores_it() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let started = e.starts(1).remove(0);
    let file = hook_file(&started.settings);
    let in_b = b.join("f.txt");
    let in_a = e.a.join("f.txt");
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);

    e.remove(&b);
    for tool in ["Read", "Edit", "Write", "MultiEdit", "Glob", "Grep"] {
        assert_eq!(hook(&file, tool, &in_b), Decision::Deny(REVOKED), "{tool}");
    }
    assert_eq!(hook(&file, "Edit", &in_a), Decision::Silent);
    let state = e.app.ai.state_dir.clone().unwrap();
    assert_eq!(
        read_roots(&file),
        Some(session_roots(roots(&[&e.a], &[&b]), &state, &started, &e.a))
    );
    // The shell too (D141).
    let rm = sh("Bash", &format!("rm -rf {}", in_b.display()), &e.a);
    assert_eq!(
        decide(&rm, read_roots(&file).as_ref()),
        Decision::Deny(REVOKED)
    );

    let b_again = e.add("b");
    assert_eq!(b_again, b);
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    assert_eq!(
        read_roots(&file),
        Some(session_roots(
            roots(&[&e.a, &b], &[]),
            &state,
            &started,
            &e.a
        ))
    );
    assert_eq!(decide(&rm, read_roots(&file).as_ref()), Decision::Silent);

    let c = e.add("c");
    assert_eq!(hook(&file, "Write", &c.join("n.txt")), Decision::Silent);
    e.remove(&c);
    assert_eq!(
        hook(&file, "Write", &c.join("n.txt")),
        Decision::Deny(REVOKED)
    );
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    // Without loop passes nothing restarts: no new process, argv as it was.
    assert_eq!(e.starts(1).len(), 1);
}

/// D141: a session that lost a root it was started with is restarted on its conversation at
/// its next idle point; the new run's argv, allows and roots file no longer name that root.
#[test]
fn a_session_that_lost_a_root_restarts_without_it() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let first = &e.starts(1)[0];
    assert!(first.argv.iter().any(|w| w == b.to_str().unwrap()));
    e.idle(0);
    let (serial, pid) = (e.app.ai.sessions[0].serial, e.app.ai.sessions[0].tab.pid());
    e.remove(&b);
    assert!(e.app.ai.restarts.contains_key(&serial), "planned");
    let l = e.pass_until_starts(2);
    let second = &l[1];
    let bs = b.to_str().unwrap();
    assert!(!second.argv.iter().any(|w| w == bs), "{:?}", second.argv);
    assert!(!allows(&second.settings).iter().any(|r| r.contains(bs)));
    assert_eq!(
        second.argv[..2],
        ["--add-dir", e.a.to_str().unwrap()],
        "{:?}",
        second.argv
    );
    let at = second.argv.iter().position(|w| w == "--resume").unwrap();
    assert_eq!(second.argv[at + 1], ID, "on its conversation");
    let file = hook_file(&second.settings);
    let now = read_roots(&file).unwrap();
    assert_eq!(
        now.start_dir.as_ref(),
        Some(&e.a),
        "the restart keeps its start folder"
    );
    assert_eq!((now.current, now.revoked), (vec![e.a.clone()], vec![]));
    assert_ne!(e.app.ai.sessions[0].tab.pid(), pid);
    assert!(e.app.ai.restarts.is_empty());
    // A root added while it runs needs no restart (the argv never named it).
    e.idle(0);
    let c = e.add("c");
    e.remove(&c);
    assert!(e.app.ai.restarts.is_empty());
}

/// A draft whose first line is empty (its text on the row below the prompt) is a draft: the
/// planned restart waits and the run is never hung up over it.
#[test]
fn a_planned_restart_waits_over_a_draft_below_an_empty_prompt_row() {
    let mut e = Env::new();
    let b = e.add("b");
    let real = e.d.path().join("versions/2.1.332");
    let text = std::fs::read_to_string(&real).unwrap();
    let draft = text.replace(r"\342\235\257 \n", r"\342\235\257 \n  fix the login test\n");
    assert_ne!(draft, text);
    std::fs::write(&real, draft).unwrap();
    e.start(0);
    e.starts(1);
    e.idle(0);
    crate::ai_tests::wait_for(&e.app, 0, |s| s.contains("fix the login test"));
    let (serial, pid) = (e.app.ai.sessions[0].serial, e.app.ai.sessions[0].tab.pid());
    e.remove(&b);
    assert!(e.app.ai.restarts.contains_key(&serial), "planned");
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(2500) {
        pass(&mut e.app, Instant::now());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(e.app.ai.sessions[0].tab.pid(), pid);
    assert!(e.app.ai.sessions[0].running());
    assert!(e.app.ai.restarts.contains_key(&serial), "still planned");
    let log = std::fs::read_to_string(&e.log).unwrap();
    assert_eq!(log.lines().filter(|l| *l == "END").count(), 1, "{log}");
}

/// A restart (Enter on an ended session) gets the roots open now, with the grant on.
#[test]
fn a_restart_gets_the_roots_open_now() {
    let mut e = Env::new();
    e.start(0);
    e.starts(1);
    e.idle(0);
    let c = e.add("c");
    e.app.ai.sessions[0].tab.hang_up();
    crate::ai_tests::wait_exit(&e.app, 0);
    crate::ai::restart_in(&mut e.app, 0, Kind::Ordinary);
    let second = &e.starts(2)[1];
    assert_eq!(
        second.argv[..4],
        [
            "--add-dir",
            e.a.to_str().unwrap(),
            "--add-dir",
            c.to_str().unwrap()
        ],
        "{:?}",
        second.argv
    );
    assert_eq!(second.argv[4], "--settings");
    let mut want = vec![];
    for r in [&e.a, &c] {
        want.push(format!("Read(/{}/**)", r.display()));
        want.push(format!("Edit(/{}/**)", r.display()));
    }
    assert_eq!(allows(&second.settings), want);
}

/// D141, review finding 4 (c): a claude older than 2.1.295, or of no known version, gets no
/// grant (its failed hook would not block); the window is told once.
#[test]
fn an_old_or_unknown_claude_gets_no_grant() {
    for version in [None, Some("2.1.294")] {
        let mut e = Env::new();
        e.add("b");
        let real = e.d.path().join("versions/2.1.332");
        let link = e.d.path().join("claude");
        std::fs::remove_file(&link).unwrap();
        match version {
            None => std::fs::rename(&real, &link).unwrap(),
            Some(v) => {
                let old = e.d.path().join("versions").join(v);
                std::fs::rename(&real, &old).unwrap();
                symlink(&old, &link).unwrap();
            }
        }
        e.start(0);
        e.start(0);
        let l = e.starts(2);
        for s in &l {
            assert_eq!(s.argv[0], "--settings", "{version:?} {:?}", s.argv);
            assert!(!s.argv.iter().any(|w| w == "--add-dir"));
            assert!(s.settings.get("hooks").is_none() && s.settings.get("permissions").is_none());
        }
        let warn = e.app.tf("ai_roots.old_claude", &[("version", &"2.1.295")]);
        assert_eq!(
            e.app.notices.iter().filter(|n| n.text == warn).count(),
            1,
            "{version:?}: {:?}",
            e.app.notices
        );
    }
}

/// Every session's roots file follows the workspace, each with its own revoked set.
#[test]
fn every_running_session_follows_the_workspace() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    // One start at a time: the second is not started before the first is logged.
    e.starts(1);
    e.start(0);
    let files: Vec<PathBuf> = e.starts(2).iter().map(|l| hook_file(&l.settings)).collect();
    assert_ne!(files[0], files[1]);
    e.remove(&b);
    for f in &files {
        assert_eq!(hook(f, "Read", &b.join("f.txt")), Decision::Deny(REVOKED));
    }
}

/// With `ai_edit_all_workspaces = false` claude starts as before: no `--add-dir`, no allows,
/// no hook, no roots file.
#[test]
fn the_setting_off_grants_nothing() {
    let mut e = Env::new();
    e.add("b");
    e.app.settings.ai_edit_all_workspaces = false;
    e.start(0);
    let l = &e.starts(1)[0];
    assert_eq!(l.argv[0], "--settings");
    assert_eq!(l.argv[2], "--base", "{:?}", l.argv);
    assert!(
        !l.argv
            .iter()
            .any(|w| w == "--add-dir" || w == "--permission-mode")
    );
    assert!(l.settings.get("permissions").is_none(), "{}", l.settings);
    assert!(l.settings.get("hooks").is_none(), "{}", l.settings);
    let usage = Path::new(&l.argv[1]).parent().unwrap().to_path_buf();
    let names: Vec<String> = std::fs::read_dir(&usage)
        .unwrap()
        .map(|d| d.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.ends_with(".roots")), "{names:?}");
    assert_eq!(for_session(&e.app, &e.app.settings.ai_tools[0], &e.a), None);
}

/// The roots file goes with the session's other files; one the folder check refuses to
/// rewrite is removed, so every file tool is refused (fail closed), with one notice.
#[test]
fn a_roots_file_that_cannot_be_kept_current_fails_closed() {
    let mut e = Env::new();
    let b = e.add("b");
    let c = e.add("c");
    e.start(0);
    let l = &e.starts(1)[0];
    let file = hook_file(&l.settings);
    let usage = file.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.remove(&b);
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!file.exists(), "removed rather than left stale");
    assert_eq!(
        hook(&file, "Read", &b.join("f.txt")),
        Decision::Deny(BROKEN)
    );
    assert_eq!(
        hook(&file, "Read", &e.a.join("f.txt")),
        Decision::Deny(BROKEN)
    );
    let warn = e.app.t("ai_roots.sync_failed");
    let count = |app: &App| app.notices.iter().filter(|n| n.text == warn).count();
    assert_eq!(count(&e.app), 1, "{:?}", e.app.notices);
    // A later change does not bring the file back, and does not warn again.
    e.remove(&c);
    assert!(!file.exists());
    assert_eq!(count(&e.app), 1);

    // Closing the session removes its roots file with the settings file.
    let mut f = Env::new();
    f.start(0);
    let file = hook_file(&f.starts(1)[0].settings);
    assert!(file.exists());
    let s = f.app.ai.sessions.remove(0);
    drop(s);
    assert!(!file.exists());
}

/// A roots file a dead window left is swept with its other files.
#[test]
fn a_dead_windows_roots_file_is_swept() {
    let t = tempfile::tempdir().unwrap();
    let state = t.path();
    let usage = state.join(crate::ai::usage::DIR);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&usage)
        .unwrap();
    // pid 2^22+1 is above the kernel's pid_max on every default system.
    let stem = format!("4194305-1-{}", "a".repeat(32));
    let names = [
        format!("{stem}.json"),
        format!("{stem}.roots"),
        format!("{stem}.roots.tmp77"),
    ];
    for n in &names {
        std::fs::write(usage.join(n), "x").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(usage.join(n))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    crate::ai::usage::sweep(state);
    for n in &names {
        assert!(!usage.join(n).exists(), "{n}");
    }
}

/// A start whose roots file cannot be made still starts, without the grant, with one notice.
#[test]
fn no_roots_file_means_no_grant() {
    let mut e = Env::new();
    // The roots file's name is made with the settings file's, so its creation is failed from
    // inside (this thread only).
    super::FAIL_NEXT_CREATE.with(|f| f.set(true));
    e.start(0);
    let l = &e.starts(1)[0];
    assert!(
        !super::FAIL_NEXT_CREATE.with(|f| f.get()),
        "the failure was used"
    );
    assert_eq!(l.argv[2], "--base", "{:?}", l.argv);
    assert!(
        !l.argv
            .iter()
            .any(|w| w == "--add-dir" || w == "--permission-mode")
    );
    assert!(l.settings.get("hooks").is_none() && l.settings.get("permissions").is_none());
    assert!(l.settings["statusLine"].is_object(), "{}", l.settings);
    let warn = e.app.t("ai_roots.grant_failed");
    assert_eq!(
        e.app.notices.iter().filter(|n| n.text == warn).count(),
        1,
        "{:?}",
        e.app.notices
    );
}

/// D141: after a root is removed the session restarts without it, on its conversation. (The
/// restarted run's real hook is checked with the built binary in tests/hook_roots.rs,
/// `a_restarted_run_is_silent_about_the_removed_root`: an integration test is the only place
/// cargo provides the binary's path.)
#[test]
fn the_session_restarts_without_the_removed_root() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let first = e.starts(1).remove(0);
    let old_file = hook_file(&first.settings);
    e.idle(0);
    let pid = e.app.ai.sessions[0].tab.pid();
    e.remove(&b);
    let l = e.pass_until_starts(2);
    let second = &l[1];
    let bs = b.to_str().unwrap();
    assert!(first.argv.iter().any(|w| w == bs));
    assert!(!second.argv.iter().any(|w| w == bs), "{:?}", second.argv);
    assert!(!allows(&second.settings).iter().any(|r| r.contains(bs)));
    let at = second.argv.iter().position(|w| w == "--resume").unwrap();
    assert_eq!(second.argv[at + 1], ID);
    assert_ne!(e.app.ai.sessions[0].tab.pid(), pid);
    let new_file = hook_file(&second.settings);
    assert_ne!(new_file, old_file);
    assert!(
        !old_file.exists(),
        "old roots file removed with the old run"
    );
    let now = read_roots(&new_file).unwrap();
    assert_eq!((now.current, now.revoked), (vec![e.a.clone()], vec![]));
}

/// The version gate: older than 2.1.295 or unknown: no grant and one notice; 2.1.295 and
/// newer: granted, no notice.
#[test]
fn the_version_gate_boundaries() {
    for (version, granted) in [
        (Some("2.1.294"), false),
        (Some("2.0.99"), false),
        (None, false),
        (Some("2.1.295"), true),
        (Some("2.1.296"), true),
        (Some("2.2.0"), true),
        (Some("3.0.0"), true),
    ] {
        let mut e = Env::new();
        e.add("b");
        let real = e.d.path().join("versions/2.1.332");
        let link = e.d.path().join("claude");
        std::fs::remove_file(&link).unwrap();
        match version {
            None => std::fs::rename(&real, &link).unwrap(),
            Some(v) => {
                let new = e.d.path().join("versions").join(v);
                std::fs::rename(&real, &new).unwrap();
                symlink(&new, &link).unwrap();
            }
        }
        e.start(0);
        e.start(0);
        let l = e.starts(2);
        for s in &l {
            let has = s.argv.iter().any(|w| w == "--add-dir");
            assert_eq!(has, granted, "{version:?} {:?}", s.argv);
            assert_eq!(s.settings.get("hooks").is_some(), granted, "{version:?}");
        }
        let warn = e.app.tf("ai_roots.old_claude", &[("version", &"2.1.295")]);
        let n = e.app.notices.iter().filter(|n| n.text == warn).count();
        assert_eq!(n, usize::from(!granted), "{version:?}: {:?}", e.app.notices);
    }
}

// ---- the session's own folder (D-WS2-34) -----------------------------------------------------

/// D-WS2-34 (AC-1, AC-3, AC-4): a session keeps every path under the folder it was started in,
/// also after that folder and then a folder below it are taken back (a worktree can be a root
/// only while its parent is not: nested roots are refused), for the file tools and the shell
/// alike; a taken-back root outside that folder stays refused, also through a link from inside
/// it or a `cd` into it.
#[test]
fn a_session_keeps_its_start_folder_after_roots_under_it_are_taken_back() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let file = hook_file(&e.starts(1)[0].settings);
    let a = e.a.clone();
    let wt = dir(&a.join(".worktrees/w"));
    std::fs::write(wt.join("f.txt"), "x").unwrap();
    e.remove(&a);
    e.app.add_root(&wt).unwrap();
    e.remove(&wt);
    let c = e.add("c");
    std::fs::write(c.join("f.txt"), "x").unwrap();
    e.remove(&c);
    let now = read_roots(&file).unwrap();
    assert_eq!(now.current, vec![b.clone()]);
    for p in [
        wt.join("f.txt"),
        a.join("f.txt"),
        a.join("new/g.txt"),
        wt.clone(),
    ] {
        for (tool, _) in each_tool(&p) {
            assert_eq!(
                hook(&file, tool, &p),
                Decision::Silent,
                "{tool} {}",
                p.display()
            );
        }
        for cmd in [
            format!("echo x > {}", p.display()),
            format!("rm -rf {}", p.display()),
        ] {
            for tool in ["Bash", "PowerShell", "Monitor"] {
                assert_eq!(
                    decide(&sh(tool, &cmd, &a), Some(&now)),
                    Decision::Silent,
                    "{tool}: {cmd}"
                );
            }
        }
    }
    for cmd in ["ls .worktrees/*", "cd .worktrees/w && rm f.txt", "ls"] {
        assert_eq!(
            decide(&sh("Bash", cmd, &a), Some(&now)),
            Decision::Silent,
            "{cmd}"
        );
    }
    assert_eq!(
        decide(&sh("Bash", "rm f.txt", &wt), Some(&now)),
        Decision::Silent
    );
    // Outside the start folder a taken-back root stays refused, whatever the working folder.
    assert_eq!(
        hook(&file, "Edit", &c.join("f.txt")),
        Decision::Deny(REVOKED)
    );
    for (cmd, cwd) in [
        (format!("rm {}/f.txt", c.display()), &a),
        (format!("cd {} && rm f.txt", c.display()), &a),
        ("rm f.txt".to_string(), &c),
    ] {
        assert_eq!(
            decide(&sh("Bash", &cmd, cwd), Some(&now)),
            Decision::Deny(REVOKED),
            "{cmd}"
        );
    }
    symlink(&c, a.join("to_c")).unwrap();
    assert_eq!(
        hook(&file, "Edit", &a.join("to_c/f.txt")),
        Decision::Deny(REVOKED)
    );
    assert_eq!(
        decide(&sh("Bash", "rm to_c/f.txt", &a), Some(&now)),
        Decision::Deny(REVOKED)
    );
}

/// D-WS2-34 at the decision, with the start folder `x` a current root, no root, or beside
/// another root (AC-4): paths in `x` are never taken back, also when `x` itself was (AC-1);
/// writes into vr-ide's own folders inside `x` stay refused (AC-2); a taken-back root outside
/// `x` stays refused, through a link or `..` from `x`, a glob, or a later working folder
/// (AC-3): the hook's `cwd` never widens the start folder.
#[test]
fn the_start_folder_is_never_taken_back_but_its_own_folders_and_the_rest_are() {
    let t = tempfile::tempdir().unwrap();
    let base = canon(t.path());
    let x = dir(&base.join("x"));
    let wt = dir(&x.join(".worktrees/a"));
    let b = dir(&base.join("y/b"));
    let other = dir(&base.join("other"));
    let state = dir(&x.join("state"));
    dir(&x.join("docs"));
    for d in [&x, &wt, &b] {
        std::fs::write(d.join("f.txt"), "x").unwrap();
    }
    symlink(&b, x.join("to_b")).unwrap();
    let mut variants = Vec::new();
    for current in [vec![x.as_path()], vec![], vec![other.as_path()]] {
        let mut r = with_state(roots(&current, &[&wt, &b]), &state);
        r.start_dir = Some(x.clone());
        variants.push(r.clone());
        // `x` itself taken back too.
        r.revoked.push(x.clone());
        variants.push(r);
    }
    let glob = format!("{}/*", wt.parent().unwrap().display());
    for r in &variants {
        let what = format!("{r:?}");
        for p in [
            wt.join("f.txt"),
            wt.join("new/g.txt"),
            x.join("f.txt"),
            wt.clone(),
        ] {
            for (tool, input) in each_tool(&p) {
                assert_eq!(
                    decide(&input, Some(r)),
                    Decision::Silent,
                    "{tool} {p:?} {what}"
                );
            }
        }
        for cmd in [
            format!("rm -rf {}", wt.display()),
            format!("echo x > {}/f.txt", wt.display()),
            format!("ls {glob}"),
            "grep -n x docs/*.md".to_string(),
            "cd .worktrees/a && rm f.txt".to_string(),
        ] {
            for tool in ["Bash", "PowerShell", "Monitor"] {
                assert_eq!(
                    decide(&sh(tool, &cmd, &x), Some(r)),
                    Decision::Silent,
                    "{tool}: {cmd} {what}"
                );
            }
        }
        assert_eq!(
            decide(&sh("Bash", "rm f.txt", &wt), Some(r)),
            Decision::Silent
        );
        // AC-2: vr-ide's own folder inside the start folder.
        for tool in EDITS {
            assert_eq!(
                hook_input(r, tool, &state.join("ai-state")),
                Decision::Deny(OWN),
                "{tool} {what}"
            );
        }
        let echo = format!("echo x > {}/ai-state", state.display());
        assert_eq!(decide(&sh("Bash", &echo, &x), Some(r)), Decision::Deny(OWN));
        // AC-3: outside the start folder.
        for p in [
            b.join("f.txt"),
            x.join("to_b/f.txt"),
            x.join("../y/b/f.txt"),
        ] {
            for (tool, input) in each_tool(&p) {
                assert_eq!(
                    decide(&input, Some(r)),
                    Decision::Deny(REVOKED),
                    "{tool} {p:?} {what}"
                );
            }
        }
        for (cmd, cwd) in [
            (format!("rm {}/f.txt", b.display()), &x),
            ("rm to_b/f.txt".to_string(), &x),
            ("rm ../y/b/f.txt".to_string(), &x),
            (format!("rm -rf {}/*", base.join("y").display()), &x),
            (format!("cd {} && rm f.txt", b.display()), &x),
            ("rm f.txt".to_string(), &b),
            ("ls".to_string(), &b),
        ] {
            assert_eq!(
                decide(&sh("Bash", &cmd, cwd), Some(r)),
                Decision::Deny(REVOKED),
                "{cmd} in {cwd:?} {what}"
            );
        }
        let rel = call("Read", json!({ "file_path": "f.txt" }), Some(&b));
        assert_eq!(decide(&rel, Some(r)), Decision::Deny(REVOKED), "{what}");
    }
    // Without a start folder (a file written before D-WS2-34) a taken-back folder below a
    // folder that is no root is refused as before.
    let old = roots(&[], &[&wt]);
    assert_eq!(
        hook_input(&old, "Edit", &wt.join("f.txt")),
        Decision::Deny(REVOKED)
    );
}

/// What [`decide`] answers for `tool` on `p` with the roots `r`.
fn hook_input(r: &Roots, tool: &str, p: &Path) -> Decision {
    let input = each_tool(p)
        .into_iter()
        .find(|(t, _)| *t == tool)
        .unwrap()
        .1;
    decide(&input, Some(r))
}
