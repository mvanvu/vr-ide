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
    ACCEPT_EDITS, BROKEN, Decision, MATCHER, PROTECTED, REVOKED, Roots, allow_rules, answer,
    decide, for_session, parse, read_roots, render,
};
use crate::ai::spawn::StartMode;
use crate::ai_tests::{WAIT, ai_app, script, tool};
use crate::app::App;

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
    }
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

/// `.claude/**` inside a root is never pre-approved: the hook asks (AC-T13: it still prompts),
/// also through a link and `..`; the team's worktrees under `.claude/worktrees/<name>/` are
/// ordinary folders.
#[test]
fn dot_claude_inside_a_root_asks() {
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
            assert_eq!(
                decide(&input, Some(&r)),
                Decision::Ask(PROTECTED),
                "{tool} {}",
                p.display()
            );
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
    // No roots file: every file tool is refused; another tool is not this hook's business.
    for (tool, input) in each_tool(&f) {
        assert_eq!(decide(&input, None), Decision::Deny(BROKEN), "{tool}");
    }
    let bash = call("Bash", json!({ "command": "ls" }), Some(&a));
    assert_eq!(decide(&bash, None), Decision::Silent);
    assert_eq!(decide(&bash, Some(&r)), Decision::Silent);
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

/// Logs `START`, its argv (`\x1f` between words), `SET|<settings>` and `END`, then waits.
const CLAUDE: &str = "#!/bin/sh\n\
set=; prev=\n\
for a in \"$@\"; do\n\
  [ \"$prev\" = --settings ] && set=$a\n\
  prev=$a\n\
done\n\
{\n\
printf 'ARGV|'; printf '%s\\037' \"$@\"; echo\n\
if [ -n \"$set\" ]; then printf 'SET|'; tr -d '\\n' < \"$set\"; echo; fi\n\
echo END\n\
} >> \"$LOG\"\n\
exec cat\n";

struct Env {
    d: tempfile::TempDir,
    /// Holds the roots added after the project.
    other: tempfile::TempDir,
    app: App,
    log: PathBuf,
    /// The first root (the project folder).
    a: PathBuf,
}

#[derive(Debug)]
struct Logged {
    argv: Vec<String>,
    settings: Value,
}

impl Env {
    fn new() -> Env {
        let (d, mut app) = ai_app();
        // The product default (test_app turns it off for the older tests).
        app.settings.ai_edit_all_workspaces = vr_config::Settings::default().ai_edit_all_workspaces;
        let state = d.path().join(".state");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .unwrap();
        app.ai.state_dir = Some(state);
        let log = d.path().join("claude.log");
        let claude = script(
            d.path(),
            "claude",
            &CLAUDE.replace("\"$LOG\"", &format!("'{}'", log.display())),
        );
        app.settings.ai_tools[0] = tool("claude", &claude, true);
        app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
        let a = canon(d.path());
        let other = tempfile::tempdir().unwrap();
        Env {
            d,
            app,
            log,
            a,
            other,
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
            .find(|r| r.path == p)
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
            });
        } else if let Some(rest) = line.strip_prefix("SET|") {
            out.last_mut().unwrap().settings = serde_json::from_str(rest).unwrap();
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

/// AC-T13: with two local roots, a new claude tab gets both as `--add-dir`, acceptEdits, Read
/// and Edit allows for both (no Bash, nothing under `.claude`) and the hook, all in the one
/// settings file next to its statusLine; the roots file is private.
#[test]
fn a_new_claude_tab_gets_every_local_root() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let l = &e.starts(1)[0];
    let settings_path = &l.argv[1];
    assert_eq!(l.argv[0], "--settings");
    assert_eq!(
        l.argv[2..9],
        [
            "--add-dir",
            e.a.to_str().unwrap(),
            "--add-dir",
            b.to_str().unwrap(),
            "--permission-mode",
            ACCEPT_EDITS,
            "--base",
        ],
        "{:?}",
        l.argv
    );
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
    assert_eq!(
        read_roots(&file),
        Some(roots(&[&e.a, &b], &[])),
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

/// AC-T14 and D132: a running session loses a root the moment it leaves the workspace, keeps
/// the others, gets it back when it is added again; a root added while it runs is current too
/// and is taken back the same way.
#[test]
fn removing_a_root_revokes_it_at_once_and_adding_it_back_restores_it() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let file = hook_file(&e.starts(1)[0].settings);
    let in_b = b.join("f.txt");
    let in_a = e.a.join("f.txt");
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);

    e.remove(&b);
    for tool in ["Read", "Edit", "Write", "MultiEdit", "Glob", "Grep"] {
        assert_eq!(hook(&file, tool, &in_b), Decision::Deny(REVOKED), "{tool}");
    }
    assert_eq!(hook(&file, "Edit", &in_a), Decision::Silent);
    assert_eq!(read_roots(&file), Some(roots(&[&e.a], &[&b])));

    let b_again = e.add("b");
    assert_eq!(b_again, b);
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    assert_eq!(read_roots(&file), Some(roots(&[&e.a, &b], &[])));

    let c = e.add("c");
    assert_eq!(hook(&file, "Write", &c.join("n.txt")), Decision::Silent);
    e.remove(&c);
    assert_eq!(
        hook(&file, "Write", &c.join("n.txt")),
        Decision::Deny(REVOKED)
    );
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    // The session's start set is fixed: no new process, argv as it was.
    assert_eq!(e.starts(1).len(), 1);
}

/// Every session's roots file follows the workspace, each with its own revoked set.
#[test]
fn every_running_session_follows_the_workspace() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    e.start(0);
    let files: Vec<PathBuf> = e.starts(2).iter().map(|l| hook_file(&l.settings)).collect();
    assert_ne!(files[0], files[1]);
    e.remove(&b);
    for f in &files {
        assert_eq!(hook(f, "Read", &b.join("f.txt")), Decision::Deny(REVOKED));
    }
}

/// With `ai_edit_all_workspaces = false` claude starts as before: no acceptEdits, no
/// `--add-dir`, no allows, no hook, no roots file.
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
    assert_eq!(for_session(&e.app, &e.app.settings.ai_tools[0]), None);
}

/// A session started with away mode's settings (`defaultMode: dontAsk`) gets `dontAsk` on its
/// argv too, so the grant never overrides away mode; the allows stay.
#[test]
fn a_session_started_while_away_keeps_dont_ask() {
    let mut e = Env::new();
    crate::ai::away::set(&mut e.app, true);
    assert!(crate::ai::away::is_on(&mut e.app));
    e.start(0);
    let l = &e.starts(1)[0];
    let at = l
        .argv
        .iter()
        .position(|w| w == "--permission-mode")
        .unwrap();
    assert_eq!(l.argv[at + 1], crate::ai::away::AWAY_MODE, "{:?}", l.argv);
    assert_eq!(l.settings["permissions"]["defaultMode"], "dontAsk");
    assert!(!allows(&l.settings).is_empty());
    // Away's hook and ours sit side by side.
    hook_file(&l.settings);
    assert_eq!(
        l.settings["hooks"]["PreToolUse"].as_array().unwrap().len(),
        2
    );
}

/// Away mode rewriting a running session's settings keeps the roots hook and the allows.
#[test]
fn away_mode_edits_keep_the_roots_hook() {
    let mut e = Env::new();
    e.start(0);
    let settings = e.starts(1)[0].settings.clone();
    let on = crate::ai::away::edit_settings(&settings, Some("'x' --ai-away-hook '/s'")).unwrap();
    let off = crate::ai::away::edit_settings(&on, None).unwrap();
    for v in [&on, &off] {
        hook_file(v);
        assert_eq!(allows(v), allows(&settings));
    }
    assert_eq!(off, settings);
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
