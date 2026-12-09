//! P4-6 (spec Track T item 12, AC-T13; D130, D131, D-WS2-35, D-WS2-37 rev, D-WS2-38): every
//! open local workspace root is granted to a local claude session (argv, allow rules in the one
//! settings file); the session may write only in the folder it was started in, in the roots the
//! workspace lists at that moment and in vr-ide's state folder, never in vr-ide's config folder;
//! reads are never refused. The claude here is a script that logs its argv and settings file;
//! the tests play claude's part for the hook: they take the roots file from the settings' hook
//! command and ask [`decide`] what claude would be told.

use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    BROKEN, Decision, MATCHER, OWN, PROTECTED, Roots, allow_rules, answer, braces, claude_version,
    decide, for_session, glob_match, grantable, outside_text, own_folders, parse, read_roots,
    render,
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

/// The edit tools: the only file tools the hook may refuse or ask about.
const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The read tools: never refused.
const READS: [&str; 3] = ["Read", "Glob", "Grep"];
/// The shell tools.
const SHELLS: [&str; 3] = ["Bash", "PowerShell", "Monitor"];

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap()
}

fn dir(p: &Path) -> PathBuf {
    std::fs::create_dir_all(p).unwrap();
    canon(p)
}

/// A session that may write in `writable`.
fn roots(writable: &[&Path]) -> Roots {
    Roots {
        writable: writable.iter().map(|p| p.to_path_buf()).collect(),
        ..Roots::default()
    }
}

/// `r` with vr-ide's state folder `state` (writable) and config folder `config` (no writes).
fn with_state(mut r: Roots, state: &Path, config: Option<&Path>) -> Roots {
    r.state = vec![state.to_path_buf()];
    r.own = config.iter().map(|c| c.to_path_buf()).collect();
    r
}

/// The refusal of a write outside, naming the state folder `state`.
fn outside(state: &Path) -> Decision {
    Decision::Outside(Some(state.to_path_buf()))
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

/// Every file tool on `p`: the read tools silent, the edit tools `write`.
fn check_tools(r: &Roots, p: &Path, write: &Decision) {
    for (tool, input) in each_tool(p) {
        let want = if EDITS.contains(&tool) {
            write.clone()
        } else {
            Decision::Silent
        };
        assert_eq!(decide(&input, Some(r)), want, "{tool} {}", p.display());
    }
}

/// `cmd` run in `cwd` by every shell tool gets `want`.
fn check_shell(r: &Roots, cmd: &str, cwd: &Path, want: &Decision) {
    for tool in SHELLS {
        assert_eq!(
            decide(&sh(tool, cmd, cwd), Some(r)),
            *want,
            "{tool} in {}: {cmd}",
            cwd.display()
        );
    }
}

/// Two folders `a` and `b` (with a file each), a folder `out` and vr-ide's state folder
/// `state`; a session that may write `a` and `state`.
fn three() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf, Roots) {
    let t = tempfile::tempdir().unwrap();
    let a = dir(&t.path().join("a"));
    let b = dir(&t.path().join("b"));
    let out = dir(&t.path().join("out"));
    let state = dir(&t.path().join("state"));
    for d in [&a, &b, &out] {
        std::fs::write(d.join("f.txt"), "x").unwrap();
    }
    let r = with_state(roots(&[&a]), &state, None);
    (t, a, b, out, state, r)
}

// ---- the roots file --------------------------------------------------------------------------

#[test]
fn the_roots_file_reads_back_what_was_written() {
    let r = Roots {
        writable: vec![PathBuf::from("/w/a"), PathBuf::from("/w/b c")],
        state: vec![PathBuf::from("/s")],
        own: vec![PathBuf::from("/c")],
    };
    let text = render(&r);
    assert_eq!(
        String::from_utf8(text.clone()).unwrap(),
        "vr-ide-roots 1\n+/w/a\n+/w/b c\n>/s\n=/c\nend\n"
    );
    assert_eq!(parse(&text), Some(r));
    // A path with a line break is never written (it was never granted either).
    let odd = roots(&[Path::new("/w/a"), Path::new("/w/x\ny")]);
    assert_eq!(parse(&render(&odd)), Some(roots(&[Path::new("/w/a")])));
    // A file an older vr-ide wrote: its start folder (`@`) is writable and its taken-back roots
    // (`-`) mean nothing now; the parts of its own folders its sessions could write (`%`, the
    // auto-clear hand-off file) stay writable, so the own folder holding them is no longer
    // refused as a whole, while one holding none (the config folder) still is.
    let old =
        "vr-ide-roots 1\n+/w/a\n-/w/old\n=/s\n=/c\n%/s/ai/handoff/1-ab\n%/s/accounts\n@/w/x\nend\n";
    let r = parse(old.as_bytes()).unwrap();
    assert_eq!(
        r,
        Roots {
            writable: vec![
                PathBuf::from("/w/a"),
                PathBuf::from("/w/x"),
                PathBuf::from("/s/ai/handoff/1-ab"),
                PathBuf::from("/s/accounts"),
            ],
            state: vec![],
            own: vec![PathBuf::from("/c")],
        }
    );
    let write = |p: &str| {
        let input = call("Write", json!({ "file_path": p, "content": "x" }), None);
        decide(&input, Some(&r))
    };
    assert_eq!(write("/s/ai/handoff/1-ab"), Decision::Silent);
    assert_eq!(write("/s/ai/handoff/2-cd"), Decision::Outside(None));
    assert_eq!(write("/c/settings.toml"), Decision::Deny(OWN));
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
        "vr-ide-roots 1\n>s\nend\n",
        "vr-ide-roots 1\n=\nend\n",
    ] {
        assert_eq!(parse(bad.as_bytes()), None, "{bad:?}");
    }
    assert_eq!(parse(b"vr-ide-roots 1\nend\n"), Some(Roots::default()));
}

#[test]
fn only_a_small_regular_file_is_read_as_the_roots_file() {
    let t = tempfile::tempdir().unwrap();
    let good = t.path().join("s.roots");
    std::fs::write(&good, render(&roots(&[Path::new("/w/a")]))).unwrap();
    assert_eq!(read_roots(&good), Some(roots(&[Path::new("/w/a")])));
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

/// D-WS2-38 (AC-3): no read is refused, anywhere: outside every writable folder, in vr-ide's
/// config and state folders, through a link loop, or with no roots file at all; nor a shell
/// command that only reads.
#[test]
fn reads_are_never_refused() {
    let (t, a, b, out, state, r) = three();
    let config = dir(&t.path().join("config"));
    let r = with_state(r, &state, Some(&config));
    symlink(a.join("loop2"), a.join("loop1")).unwrap();
    symlink(a.join("loop1"), a.join("loop2")).unwrap();
    for p in [
        b.join("f.txt"),
        out.clone(),
        config.join("settings.toml"),
        state.join("accounts/w/.credentials.json"),
        a.join("loop1/f.txt"),
        a.join("../b/f.txt"),
    ] {
        for (tool, input) in each_tool(&p) {
            if READS.contains(&tool) {
                assert_eq!(decide(&input, Some(&r)), Decision::Silent, "{tool} {p:?}");
                assert_eq!(decide(&input, None), Decision::Silent, "{tool} {p:?}");
            }
        }
    }
    // A search without a path reads claude's working folder.
    let glob = call("Glob", json!({ "pattern": "**/*.rs" }), Some(&b));
    assert_eq!(decide(&glob, Some(&r)), Decision::Silent);
    let (bs, os, cs) = (b.display(), out.display(), config.display());
    for cmd in [
        format!("cat {bs}/f.txt"),
        format!("ls -la {bs} {os}"),
        format!("grep -rn x {cs} {}", state.display()),
        format!("cd {bs} && ls"),
        format!("diff {bs}/f.txt {os}/f.txt"),
        format!("find {bs} -name '*.rs'"),
        format!("find {bs} -exec grep -l x {{}} \\;"),
        format!("sed -n 1,5p {bs}/f.txt"),
        format!("perl -ne 'print' {bs}/f.txt"),
        format!("tar -tzf {os}/z.tgz"),
        format!("git -C {bs} status"),
        "curl -s https://x | jq .".to_string(),
    ] {
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
    for cwd in [&b, &out, &config] {
        check_shell(&r, "ls", cwd, &Decision::Silent);
    }
}

/// D-WS2-35 (AC-2, AC-3): the edit tools may write in a writable folder (a new file in a new
/// folder too) and in vr-ide's state folder; anywhere else the write is refused and the reason
/// names the state folder.
#[test]
fn a_write_lands_only_in_the_writable_folders_and_the_state_folder() {
    let (_t, a, b, out, state, r) = three();
    for p in [
        a.join("f.txt"),
        a.join("new/deeper/g.txt"),
        state.join("notes/n.txt"),
        state.clone(),
    ] {
        check_tools(&r, &p, &Decision::Silent);
    }
    for p in [b.join("f.txt"), b.clone(), out.join("new.txt")] {
        check_tools(&r, &p, &outside(&state));
    }
    // A relative path is read from the working folder.
    let rel = call("Write", json!({ "file_path": "f.txt" }), Some(&b));
    assert_eq!(decide(&rel, Some(&r)), outside(&state));
    let rel = call("Write", json!({ "file_path": "f.txt" }), Some(&a));
    assert_eq!(decide(&rel, Some(&r)), Decision::Silent);
    // The reason names the state folder; a file without one still names its kind.
    let text = outside_text(Some(&state));
    assert!(
        text.contains(&format!("{}/", state.display())) && text.contains("may write only"),
        "{text}"
    );
    assert!(outside_text(None).contains("vr-ide's state folder"));
    let no_state = roots(&[&a]);
    let input = call("Write", json!({ "file_path": b.join("f.txt") }), None);
    assert_eq!(decide(&input, Some(&no_state)), Decision::Outside(None));
}

/// A write is checked as written, with `..` folded and with every link resolved: a way out of
/// a writable folder by `..` or a link (to a folder, a file, a chain, a dangling or relative
/// link) is refused; `..` that stays inside is not.
#[test]
fn dot_dot_and_links_out_of_a_writable_folder_are_refused() {
    let (_t, a, b, _, state, r) = three();
    symlink(&b, a.join("to_b")).unwrap();
    symlink(b.join("f.txt"), a.join("file_link")).unwrap();
    symlink(a.join("to_b"), a.join("chain")).unwrap();
    symlink(b.join("new.txt"), a.join("dangling")).unwrap();
    symlink("../b", a.join("relative")).unwrap();
    let sub = dir(&b.join("sub"));
    symlink(&sub, a.join("to_sub")).unwrap();
    // claude folds `..` as text before it opens the file: a link in `b` back into `a` does not
    // make `b/back/../f.txt` (= b/f.txt) writable.
    symlink(&a, b.join("back")).unwrap();
    for p in [
        a.join("../b/f.txt"),
        a.join("x/../../b/f.txt"),
        a.join("to_b/f.txt"),
        a.join("to_b"),
        a.join("file_link"),
        a.join("chain/f.txt"),
        a.join("dangling"),
        a.join("relative/f.txt"),
        a.join("to_sub/../f.txt"),
        b.join("back/../f.txt"),
    ] {
        check_tools(&r, &p, &outside(&state));
    }
    check_tools(&r, &a.join("x/../f.txt"), &Decision::Silent);
    // A link loop cannot be worked out: the write is refused.
    symlink(a.join("loop2"), a.join("loop1")).unwrap();
    symlink(a.join("loop1"), a.join("loop2")).unwrap();
    check_tools(&r, &a.join("loop1/f.txt"), &Decision::Deny(BROKEN));
}

/// Review finding 3: a writable folder is the place the roots file recorded; swapped for a link
/// later (the start folder, a root, the state folder), it does not carry the link's target along.
#[test]
fn a_writable_folder_swapped_for_a_link_later_does_not_carry_its_target() {
    let t = tempfile::tempdir().unwrap();
    let base = canon(t.path());
    let (x, state) = (dir(&base.join("x")), dir(&base.join("state")));
    let y = dir(&base.join("y"));
    std::fs::write(y.join("f.txt"), "x").unwrap();
    let r = with_state(roots(&[&x]), &state, None);
    check_tools(&r, &x.join("f.txt"), &Decision::Silent);
    for p in [&x, &state] {
        std::fs::rename(p, p.with_extension("old")).unwrap();
        symlink(&y, p).unwrap();
        check_tools(&r, &p.join("f.txt"), &outside(&state));
        let rm = format!("rm {}/f.txt", p.display());
        check_shell(&r, &rm, &base, &outside(&state));
    }
}

/// AC-4: an edit under a `.claude` folder is put to the user in every writable folder (also
/// through a link and `..`, from the shell too); reads pass; the team's worktrees under
/// `.claude/worktrees/<name>/` are ordinary folders; outside the writable folders the write is
/// refused as any other.
#[test]
fn dot_claude_in_a_writable_folder_asks_before_an_edit() {
    let (_t, a, _, out, state, r) = three();
    let claude = dir(&a.join(".claude"));
    std::fs::write(claude.join("settings.json"), "{}").unwrap();
    symlink(&claude, a.join("cfg")).unwrap();
    let ask = Decision::Ask(PROTECTED);
    for p in [
        claude.join("settings.json"),
        claude.join("settings.local.json"),
        claude.clone(),
        a.join("sub/.claude/agents/x.md"),
        a.join("cfg/settings.json"),
        a.join("src/../.claude/settings.json"),
        a.join(".claude/worktrees"),
        a.join(".claude/worktrees/w/.claude/settings.json"),
        state.join("x/.claude/settings.json"),
    ] {
        check_tools(&r, &p, &ask);
    }
    for p in [
        a.join(".claude/worktrees/w"),
        a.join(".claude/worktrees/w/src/main.rs"),
        a.join("not.claude/x"),
    ] {
        check_tools(&r, &p, &Decision::Silent);
    }
    check_tools(&r, &out.join(".claude/x"), &outside(&state));
    check_shell(&r, "echo '{}' > .claude/settings.json", &a, &ask);
    check_shell(&r, "rm -rf .claude/worktrees/w", &a, &Decision::Silent);
    // A refusal wins over a question.
    let both = format!("echo x > .claude/k; rm {}/f.txt", out.display());
    check_shell(&r, &both, &a, &outside(&state));
}

/// D143, D-WS2-38 (AC-4): no write reaches vr-ide's config folder, also inside a writable folder
/// and through `..` or a link; vr-ide's state folder is writable as a whole (its roots, settings
/// and account files included: the user's decision); both are readable.
#[test]
fn vr_ides_config_folder_is_never_written_and_its_state_folder_is() {
    let (t, a, _, _, state, r) = three();
    let config = dir(&t.path().join("config"));
    let inner = dir(&a.join("cfg"));
    let mut r = with_state(r, &state, Some(&config));
    r.own.push(inner.clone());
    symlink(&config, a.join("to_config")).unwrap();
    for p in [
        config.join("settings.toml"),
        config.clone(),
        inner.join("k.toml"),
        a.join("../config/x"),
        a.join("to_config/settings.toml"),
    ] {
        check_tools(&r, &p, &Decision::Deny(OWN));
        let cmd = format!("echo + > {}", p.display());
        check_shell(&r, &cmd, &a, &Decision::Deny(OWN));
        let cmd = format!("cat {}", p.display());
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
    check_shell(&r, "rm -rf cfg", &a, &Decision::Deny(OWN));
    for p in [
        state.join("ai-usage/x.roots"),
        state.join("ai-usage/x.json"),
        state.join("accounts/work/settings.json"),
        state.join("accounts/work/projects/p/memory/m.md"),
        state.join("ai-state"),
        a.join("../state/team/snap/s/run.sh"),
    ] {
        check_tools(&r, &p, &Decision::Silent);
        let cmd = format!("echo + > {}", p.display());
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
}

/// Anything the hook cannot read is refused (fail closed) for the edit and shell tools; a read
/// tool or a tool the hook does not check is left alone even then.
#[test]
fn a_malformed_hook_input_fails_closed() {
    let (_t, a, _, _, _, r) = three();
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
        call("Write", json!(null), None),
        call("Edit", json!({}), None),
        call("Write", json!({ "file_path": 7 }), None),
        call("Edit", json!({ "path": f }), None),
        call("NotebookEdit", json!({ "file_path": f }), None),
        call("Write", json!({ "file_path": "relative.txt" }), None),
        call(
            "Edit",
            json!({ "file_path": "f.txt" }),
            Some(Path::new("relative")),
        ),
        call("Write", json!({ "file_path": "~someone/x" }), Some(&a)),
        call("Write", json!({ "file_path": "/w/a\u{0}b" }), None),
        call("Bash", json!(null), Some(&a)),
        call("Bash", json!({ "command": 3 }), Some(&a)),
        call(
            "PowerShell",
            json!({ "command": "ls" }),
            Some(Path::new("rel")),
        ),
        // A relative write with no working folder to read it from.
        call("Bash", json!({ "command": "echo x > f.txt" }), None),
    ];
    for input in &bad {
        assert_eq!(
            decide(input, Some(&r)),
            Decision::Deny(BROKEN),
            "{}",
            String::from_utf8_lossy(input)
        );
    }
    // No roots file: every edit and shell call is refused; a read is not.
    for (tool, input) in each_tool(&f) {
        let want = if EDITS.contains(&tool) {
            Decision::Deny(BROKEN)
        } else {
            Decision::Silent
        };
        assert_eq!(decide(&input, None), want, "{tool}");
    }
    let bash = sh("Bash", "ls", &a);
    assert_eq!(decide(&bash, None), Decision::Deny(BROKEN));
    assert_eq!(decide(&bash, Some(&r)), Decision::Silent);
    let abs = call(
        "Bash",
        json!({ "command": format!("echo x > {}", f.display()) }),
        None,
    );
    assert_eq!(decide(&abs, Some(&r)), Decision::Silent);
    let fetch = call("WebFetch", json!({ "url": "https://x" }), Some(&a));
    assert_eq!(decide(&fetch, None), Decision::Silent);
    // A Monitor WebSocket watch runs no command.
    let ws = call("Monitor", json!({ "ws": { "url": "wss://x" } }), Some(&a));
    assert_eq!(decide(&ws, Some(&r)), Decision::Silent);
}

// ---- shell commands (D141, D-WS2-35) ---------------------------------------------------------

/// AC-3 for the shell: what a command writes, as far as the hook can tell, must land in a
/// writable folder or the state folder; every such write outside is refused in every spelling
/// the hook reads (redirections, commands that change their arguments, copy destinations,
/// output options, in-place edits, `find -delete`, nested shells, wrappers, PowerShell
/// cmdlets), from every folder the command changes to.
#[test]
fn a_shell_write_outside_the_writable_folders_is_refused() {
    let (t, a, b, _, state, r) = three();
    let parent = canon(t.path());
    symlink(&b, a.join("to_b")).unwrap();
    let (bs, as_) = (b.display(), a.display());
    for cmd in [
        format!("rm -rf {bs}/x"),
        format!("rm -- {bs}/-x"),
        format!("sed -i 's/a/b/' {bs}/f.txt"),
        format!("sed -i.bak -e 's/a/b/' {bs}/f.txt"),
        format!("perl -pi -e 's/a/b/' {bs}/f.txt"),
        format!("echo x > {bs}/f.txt"),
        format!("echo x >{bs}/f.txt"),
        format!("echo x >> '{bs}'/f.txt"),
        format!("echo x 2> \"{bs}/err.txt\""),
        format!("echo x &> {bs}/all.txt"),
        format!("echo x >& {bs}/all.txt"),
        format!("echo x >| {bs}/f.txt"),
        format!("cat <> {bs}/f.txt"),
        format!("cp f.txt {bs}/"),
        format!("cp -t {bs} f.txt"),
        format!("cp -rt {bs} f.txt"),
        format!("cp --target-directory={bs} f.txt"),
        format!("mv f.txt {bs}/"),
        format!("mv {bs}/f.txt ."),
        format!("ln -s f.txt {bs}/l"),
        format!("install -m 644 f.txt {bs}/g"),
        format!("rsync -a ./ {bs}/"),
        format!("mkdir -p {bs}/new"),
        format!("touch {bs}/new.txt"),
        format!("tee -a {bs}/log < f.txt"),
        format!("chmod 600 {bs}/f.txt"),
        format!("dd if=f.txt of={bs}/g"),
        format!("curl -o {bs}/page https://x"),
        format!("curl -so {bs}/page https://x"),
        format!("wget -O {bs}/page https://x"),
        format!("sort -o {bs}/s f.txt"),
        format!("unzip z.zip -d {bs}"),
        format!("tar -xzf z.tgz -C {bs}"),
        format!("tar -czf {bs}/z.tgz ."),
        format!("git clone https://x/r {bs}/r"),
        format!("git -C {bs} init"),
        format!("git worktree add {bs}/w"),
        format!("find {bs} -name '*.o' -delete"),
        format!("find {bs} -type f -exec rm {{}} \\;"),
        format!("cd {bs} && rm f.txt"),
        format!("cd {bs}; echo x > g"),
        format!("cd {bs}\nrm f.txt"),
        "cd .. && rm f.txt".to_string(),
        "rm ../b/f.txt".to_string(),
        "rm to_b/f.txt".to_string(),
        "rm $PWD/../b/f.txt".to_string(),
        format!("rm -rf {}/*", parent.display()),
        format!("rm -rf {as_}/{{x,../b}}"),
        format!("bash -c 'rm -rf {bs}/x'"),
        format!("sh -ec \"echo x > {bs}/f\""),
        format!("eval \"rm {bs}/f.txt\""),
        format!("bash <<EOF\nrm {bs}/f.txt\nEOF"),
        format!("cat <<'EOF' | sh\nrm {bs}/f.txt\nEOF"),
        format!("sudo -u root rm {bs}/f.txt"),
        format!("env X=1 rm {bs}/f.txt"),
        format!("timeout 10 rm {bs}/f.txt"),
        format!("X=1 /bin/rm {bs}/f.txt"),
        format!("if true; then rm {bs}/f.txt; fi"),
        format!("{{ rm {bs}/f.txt; }}"),
        format!("(rm {bs}/f.txt)"),
        format!("echo $(rm {bs}/f.txt)"),
        format!("echo `rm {bs}/f.txt`"),
        "mktemp".to_string(),
        "mktemp -d".to_string(),
        format!("mktemp -p {bs}"),
        format!("mktemp --tmpdir={bs} x.XXXX"),
        format!("Remove-Item -Path {bs}/f.txt"),
        format!("Set-Content -Path {bs}/f.txt -Value x"),
        format!("Copy-Item f.txt -Destination {bs}/g"),
    ] {
        check_shell(&r, &cmd, &a, &outside(&state));
    }
    // Run in `b`, a relative write lands there.
    check_shell(&r, "rm f.txt", &b, &outside(&state));
    check_shell(&r, "echo x > g", &b, &outside(&state));
    // A command that writes too many paths to check is refused.
    let many: String = (0..super::SHELL_PATHS_MAX + 1)
        .map(|i| format!("w{i} "))
        .collect();
    check_shell(&r, &format!("rm {many}"), &a, &Decision::Deny(BROKEN));
}

/// AC-2 for the shell: writes inside a writable folder or the state folder, to a null device
/// or a standard stream, to another machine, inside quotes, comments and here-document text,
/// and commands that write nothing the hook can see, get no answer (claude's own prompt
/// decides).
#[test]
fn a_shell_write_inside_the_writable_folders_is_left_to_claude() {
    let (_t, a, b, out, state, r) = three();
    let (bs, os, as_, ss) = (b.display(), out.display(), a.display(), state.display());
    for cmd in [
        "echo x > f.txt".to_string(),
        format!("echo x > {as_}/new/g.txt"),
        "echo x >> sub/log 2>&1".to_string(),
        "echo x 2>/dev/null >/dev/stderr".to_string(),
        "echo x > /dev/null; echo y &>/dev/null; echo z >/dev/fd/2; echo w >&2".to_string(),
        format!("rm -rf {as_}/*"),
        "rm -rf docs/*.md".to_string(),
        "cd sub && rm -rf build".to_string(),
        "cargo test 2>&1 | tail -3".to_string(),
        format!("git commit -m \"x > {os}/f\""),
        format!("echo '> {os}/f'"),
        format!("# rm -rf {os}"),
        format!("cat <<EOF > notes.txt\nrm -rf {os}\nEOF"),
        format!("cp {bs}/f.txt ."),
        format!("cp {bs}/f.txt {os}/f.txt {as_}/"),
        format!("ln -s {bs}/f.txt link"),
        format!("tar -xzf {os}/z.tgz"),
        format!("sed 's/a/b/' {bs}/f.txt > out.txt"),
        format!("mktemp -p {ss}"),
        format!("echo x > {ss}/scratch/n.txt"),
        format!("mv {as_}/f.txt {ss}/f.txt"),
        format!("rsync -a {as_}/ host:/srv/x"),
        format!("scp f.txt host:{os}/f"),
        "git clone https://x/r".to_string(),
        "find . -name '*.o' -delete".to_string(),
        "for f in *.txt; do mv \"$f\" \"${f%.txt}.md\"; done".to_string(),
        "Remove-Item -Path f.txt".to_string(),
        "Get-Content f.txt > $null".to_string(),
    ] {
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
}

/// Braces expand and globs match one path component the way bash does; a character class the
/// hook does not spell out matches anything (it errs towards matching).
#[test]
fn braces_and_globs_expand_as_bash_does() {
    let exp = |w: &str| {
        let mut out = Vec::new();
        assert!(braces(w, &mut out), "{w}");
        out
    };
    assert_eq!(exp("a{b,c}d"), ["abd", "acd"]);
    assert_eq!(exp("{/x,}"), ["/x", ""]);
    assert_eq!(exp("a{b,{c,d}}"), ["ab", "ac", "ad"]);
    assert_eq!(exp("{a{b,c}}"), ["{ab}", "{ac}"]);
    assert_eq!(exp("x{1..3}.md"), ["x*.md"]);
    assert_eq!(exp("{a..e}"), ["*"]);
    for same in ["${HOME}/x", "{abc}", "\\{a,b}", "{a,b", "x}"] {
        assert_eq!(exp(same), [same]);
    }
    let many = "{a,b}".repeat(15);
    assert!(!braces(&many, &mut Vec::new()), "2^15 words");

    for (pat, name, dotglob, hit) in [
        (".clau*", ".claude", false, true),
        ("*", ".claude", false, false),
        ("?claude", ".claude", false, false),
        ("[.]claude", ".claude", false, false),
        ("*", ".claude", true, true),
        (".*", ".claude", false, true),
        ("\\.c*", ".claude", false, true),
        ("vr-id?", "vr-ide", false, true),
        ("vr-id[a-f]", "vr-ide", false, true),
        ("vr-id[!e]", "vr-ide", false, false),
        ("vr-id[^a-d]", "vr-ide", false, true),
        ("[[:alpha:]]r-ide", "vr-ide", false, true),
        ("[]x]", "]", false, true),
        ("*.md", "x.rs", false, false),
        ("a*b*c", "axxbyyc", false, true),
        ("a*b*c", "axxbyy", false, false),
        ("\\*", "*", false, true),
        ("[", "[", false, true),
        ("**", "", false, true),
        // An extglob group matches anything; an escaped `\(` is a literal parenthesis.
        ("@(x)", ".claude", false, true),
        ("r\\(1\\)*", "r(1).md", false, true),
        ("\\(*", ".claude", true, false),
    ] {
        assert_eq!(
            glob_match(pat.as_bytes(), name.as_bytes(), dotglob),
            hit,
            "{pat} {name} {dotglob}"
        );
    }
}

/// Finding 1 (FU-HOOKGAPS), 2 and 3: a glob or brace word is judged by every path it can
/// expand to; a hard link counts its source as written; a script handed to a shell as a
/// here-string or after `-c --` is read; the programs added to the table are seen.
#[test]
fn every_path_a_shell_word_can_expand_to_is_judged() {
    let (_t, a, b, _, state, r) = three();
    dir(&a.join(".claude"));
    let config = dir(&a.join(".config/vr-ide"));
    let rc = with_state(r.clone(), &state, Some(&config));
    let (bs, cs) = (b.display(), config.display());
    let ask = Decision::Ask(PROTECTED);
    for cmd in [
        "echo '{}' > .clau*/settings.json",
        "rm -rf .cl*",
        "rm -rf .c*",
        "touch {.claude,y}/f",
        "rm -rf */.claude",
        "shopt -s dotglob; rm -rf *",
        "ln .claude/settings.json s",
    ] {
        check_shell(&r, cmd, &a, &ask);
    }
    for cmd in [
        format!("rm {{{cs}/settings.toml,}}"),
        format!("echo x > {}/.config/vr-id?/settings.toml", a.display()),
        "echo x > .config/vr-id[a-z]/settings.toml".to_string(),
        "rm -rf .config/*/settings.toml".to_string(),
        "rm -rf .config/{vr-ide,x}".to_string(),
        "rm -rf .c*".to_string(),
        "rm -rf .*".to_string(),
        "shopt -s dotglob; rm -rf *".to_string(),
        // The user's shell may set `dotglob`.
        "rm -rf *".to_string(),
        format!("ln {cs}/settings.toml s"),
        format!("ln -f {cs}/settings.toml s"),
    ] {
        check_shell(&rc, &cmd, &a, &Decision::Deny(OWN));
    }
    for cmd in [
        format!("cp f.txt {{{bs}/g,}}"),
        format!("rm {{{bs}/f.txt,}}"),
        format!("rm {{x,{bs}/f.txt}}"),
        format!("ln {bs}/f.txt s"),
        format!("link {bs}/f.txt s"),
        format!("bash <<< 'rm {bs}/f.txt'"),
        format!("sh <<<\"echo x > {bs}/f\""),
        format!("bash -c -- 'rm {bs}/f.txt'"),
        format!("gzip {bs}/f.txt"),
        format!("xz -d {bs}/f.txt.xz"),
        format!("git rm {bs}/f.txt"),
        format!("git -C {bs} checkout ."),
        format!("cd {bs} && git pull"),
        format!("patch -d {bs} -p1 < x.diff"),
        format!("patch {bs}/f.txt < x.diff"),
    ] {
        check_shell(&r, &cmd, &a, &outside(&state));
    }
    for cmd in [
        "rm -rf .config2*".to_string(),
        "touch x{1..3}.txt {a,b}/f".to_string(),
        "rm build/*".to_string(),
        format!("ln -s {cs}/settings.toml s"),
        format!("cat <<< 'rm {bs}/f.txt'"),
        "git checkout -- f.txt".to_string(),
        "patch -p1 < x.diff".to_string(),
        "gzip f.txt".to_string(),
    ] {
        check_shell(&rc, &cmd, &a, &Decision::Silent);
    }
}

/// Round-3 finding 1 (AC-2): glob and brace characters in the working folder's own name, and
/// quoted ones in a word, are literal; a session in such a folder writes there like anywhere.
#[test]
fn a_folder_with_glob_characters_in_its_name_is_written_as_any_other() {
    let (t, _, b, _, state, _) = three();
    let a = dir(&t.path().join("app[v2]{x,y}*"));
    std::fs::write(a.join("f.txt"), "x").unwrap();
    let r = with_state(roots(&[&a]), &state, None);
    let as_ = a.display();
    for cmd in [
        "echo x > out.txt".to_string(),
        "mkdir d && rm f.txt".to_string(),
        "git commit -m x".to_string(),
        "git checkout -- f.txt".to_string(),
        "rm *.o".to_string(),
        "touch {c,d}.txt".to_string(),
        format!("echo x > \"{as_}/f.txt\""),
        format!("rm '{as_}'/f.txt"),
        format!("cd \"{as_}\" && rm f.txt"),
        "echo x > \"a*b\" && touch 'c[1]' \"{e,f}\"".to_string(),
    ] {
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
    // Still refused: a write outside, also when its quoted name looks like a glob of `a`.
    let bs = b.display();
    check_shell(&r, &format!("rm '{bs}'/f.txt"), &a, &outside(&state));
    check_shell(&r, "rm '../*'", &a, &outside(&state));
    // Round-4 item 2 (FU-HOOKLOW AC-2): the stand-ins are plane-16 private-use characters. One
    // in the command, or in the working folder a write is read from, is refused; icon-font
    // characters (the BMP's private-use area, plane 15) are ordinary text.
    for cmd in [
        "echo x > \u{E02A}",
        "echo \u{E0A0} main > out.txt",
        "touch \u{F0001}.txt",
    ] {
        check_shell(&r, cmd, &a, &Decision::Silent);
    }
    check_shell(&r, "echo x > \u{10002A}", &a, &Decision::Deny(BROKEN));
    let marked = a.join("\u{10002E}\u{10002E}");
    check_shell(&r, "echo x > f.txt", &marked, &Decision::Deny(BROKEN));
    check_shell(&r, "ls", &marked, &Decision::Silent);
}

/// Round-3 findings 2–5: shell options the command does not set may be on in the user's shell;
/// `cp -l` makes hard links; more ways to hand a script to a shell; removing, moving or
/// changing the permissions of a folder holding vr-ide's config folder is refused (D-WS2-46),
/// creating or copying into it is not.
#[test]
fn shell_options_hard_link_copies_scripts_and_config_parents() {
    let (_t, a, b, _, state, r) = three();
    let claude = dir(&a.join(".claude"));
    std::fs::write(claude.join("settings.json"), "{}").unwrap();
    let config = dir(&a.join(".config/vr-ide"));
    let rc = with_state(r.clone(), &state, Some(&config));
    let (as_, bs, cs) = (a.display(), b.display(), config.display());
    let ask = Decision::Ask(PROTECTED);
    let own = Decision::Deny(OWN);
    // dotglob, extglob, globstar.
    for cmd in [
        "rm -rf *",
        "rm -rf **",
        "rm -rf */*",
        "rm -rf .cl@(aude)",
        "rm -rf !(src)",
        "cp -al .claude x",
        // `**` may cross a `.claude` folder at any depth.
        "rm -rf src/**/*.o",
    ] {
        check_shell(&r, cmd, &a, &ask);
    }
    for cmd in ["rm -rf build/*", "rm -rf *.o", "rm -rf src/x*/*.o"] {
        check_shell(&r, cmd, &a, &Decision::Silent);
    }
    for cmd in [
        "rm -rf *".to_string(),
        "rm -rf **/settings.toml".to_string(),
        "rm -rf .config/@(vr-ide|x)".to_string(),
        format!("cp -l {cs}/settings.toml s"),
        format!("cp --link {cs}/settings.toml s"),
    ] {
        check_shell(&rc, &cmd, &a, &own);
    }
    // Scripts handed to a shell.
    for cmd in [
        format!("cp -l {bs}/f.txt s"),
        format!("bash -c -e 'rm {bs}/f.txt'"),
        format!("bash -c -o pipefail 'rm {bs}/f.txt'"),
        format!("bash -ce 'rm {bs}/f.txt'"),
        format!("bash /dev/stdin <<< 'rm {bs}/f.txt'"),
        format!("bash - <<< 'rm {bs}/f.txt'"),
        format!("bash -s <<< 'rm {bs}/f.txt'"),
        format!(". /dev/stdin <<< 'rm {bs}/f.txt'"),
        format!("source /dev/stdin <<EOF\nrm {bs}/f.txt\nEOF"),
    ] {
        check_shell(&r, &cmd, &a, &outside(&state));
    }
    for cmd in [
        format!("bash run.sh <<< 'rm {bs}/f.txt'"),
        ". ./env.sh".to_string(),
        "cp f.txt g.txt".to_string(),
    ] {
        check_shell(&r, &cmd, &a, &Decision::Silent);
    }
    // D-WS2-46: the config folder's parents.
    for cmd in [
        "rm -rf .config".to_string(),
        format!("rm -rf {as_}"),
        "rm -rf .".to_string(),
        "rmdir .config".to_string(),
        "mv .config x".to_string(),
        "chmod -R 000 .config".to_string(),
        "chown -R u .".to_string(),
        "Remove-Item -Recurse .config".to_string(),
    ] {
        check_shell(&rc, &cmd, &a, &own);
    }
    for cmd in [
        format!("cp f.txt {as_}/"),
        "cp -r d .config".to_string(),
        "touch .config/x".to_string(),
        "mkdir -p .config/other".to_string(),
        "tar -xf z.tar".to_string(),
        "rm -rf .config/other".to_string(),
        "mv f.txt g.txt".to_string(),
        // D-WS2-48: `mv` is judged by its sources.
        "mv x .config".to_string(),
    ] {
        check_shell(&rc, &cmd, &a, &Decision::Silent);
    }
}

/// Round-4 items 1, 3, 4, 5 and 8 (FU-HOOKLOW AC-1): a subshell glued to a keyword or in a
/// command word's place, `~+` / `~user`, `$(…)` and backquotes inside double quotes, the
/// option values of `bash -O` / `+O`, `bash +x` reading stdin, and an escaped `\(` in a glob
/// are read as bash reads them.
#[test]
fn keywords_tildes_and_quoted_substitutions_hide_no_write() {
    let (_t, a, b, _, state, r) = three();
    let claude = dir(&a.join(".claude"));
    std::fs::write(claude.join("settings.json"), "{}").unwrap();
    let config = dir(&a.join(".config/vr-ide"));
    let rc = with_state(r.clone(), &state, Some(&config));
    let bs = b.display();
    let own = Decision::Deny(OWN);
    for cmd in [
        "if(rm -rf .config/vr-ide);then :;fi",
        "if true;then(rm -rf .config/vr-ide);fi",
        "if false;then :;else(rm -rf .config/vr-ide);fi",
        "while(rm -rf .config/vr-ide);do :;done",
        "until true;do(rm .config/vr-ide/x);done",
        "time(rm .config/vr-ide/x)",
        "!(rm .config/vr-ide/x)",
        "if !(rm .config/vr-ide/x);then :;fi",
        "f() { rm .config/vr-ide/x; }",
        "echo x > ~+/.config/vr-ide/settings.toml",
        "x=\"$(rm -rf .config/vr-ide)\"",
        "echo \"a `rm .config/vr-ide/x` b\"",
        "echo \"$(echo \"$(rm .config/vr-ide/x)\")\"",
        "echo \"$(cat ')' \"(\"; rm .config/vr-ide/x)\"",
        // An extglob group in an argument is still a glob.
        "rm -rf .config/@(vr-ide|x)",
        "echo x > .config/vr-id@(e|x)/settings.toml",
    ] {
        check_shell(&rc, cmd, &a, &own);
    }
    for cmd in [
        format!("x=\"$(rm {bs}/f.txt)\""),
        format!("echo \"`rm {bs}/f.txt`\""),
        format!("bash -c -O extglob 'rm {bs}/f.txt'"),
        format!("bash -c +O extglob 'rm {bs}/f.txt'"),
        format!("bash -O extglob -c 'rm {bs}/f.txt'"),
        format!("bash +x <<< 'rm {bs}/f.txt'"),
        format!("bash +O extglob <<< 'rm {bs}/f.txt'"),
        format!("bash --rcfile x.rc <<< 'rm {bs}/f.txt'"),
    ] {
        check_shell(&r, &cmd, &a, &outside(&state));
    }
    // `~root` is root's home from the passwd database, judged as that path written out (a
    // folder this user may not look into is refused as unreadable, else as outside).
    let root = super::user_home("root").expect("root has a passwd entry");
    let spelled = sh("Bash", &format!("echo x > {}/f.txt", root.display()), &a);
    let want = decide(&spelled, Some(&r));
    assert!(
        matches!(want, Decision::Outside(_) | Decision::Deny(BROKEN)),
        "{want:?}"
    );
    check_shell(&r, "echo x > ~root/f.txt", &a, &want);
    for cmd in [
        "echo x > ~no-such-user-fu-hooklow/f.txt",
        "cd ~no-such-user-fu-hooklow && rm f.txt",
        "echo x > ~-/f.txt",
    ] {
        check_shell(&r, cmd, &a, &Decision::Deny(BROKEN));
    }
    for cmd in [
        "echo x > ~+/out.txt",
        "touch '~root' \\~nobody-fu-hooklow \"~x\"",
        "echo \"$(date)\" > out.txt",
        "echo \"`date`\" > out.txt",
        "rm \"report (1)\"*",
        "bash run.sh -O extglob <<< 'rm /x'",
    ] {
        check_shell(&r, cmd, &a, &Decision::Silent);
    }
    // An extglob group in an argument can match `.claude`.
    check_shell(&r, "rm -rf !(src)", &a, &Decision::Ask(PROTECTED));
}

/// Round-4 items 6 and 7 (FU-HOOKLOW AC-1, AC-2; D-WS2-46, D-WS2-48): a `find` that deletes or
/// runs a removing program counts its start folders as removed, `rsync --delete` its
/// destination; `mv` counts only what it moves away.
#[test]
fn find_rsync_and_mv_remove_what_they_remove() {
    let (_t, a, _, _, state, r) = three();
    let config = dir(&a.join(".config/vr-ide"));
    let rc = with_state(r, &state, Some(&config));
    for cmd in [
        "find . -delete",
        "find -name x -delete",
        "find . -name .config -exec rm -rf {} +",
        "find . -type d -execdir rm -rf {} \\;",
        "find . -name x -ok chmod 000 {} \\;",
        "find . -name x -exec mv {} y \\;",
        "rsync -a --delete src/ .",
        "rsync -a --delete-after src/ ./",
        "rsync -at --del src/ .",
        "mv -t x .config",
        "mv -ft x .config",
        "Move-Item -Destination x -Path .config",
    ] {
        check_shell(&rc, cmd, &a, &Decision::Deny(OWN));
    }
    for cmd in [
        "find build -delete",
        "find . -name '*.o' -exec ls {} \\;",
        "find . -name '*.tmp' -exec touch {} +",
        "rsync -a src/ .",
        "rsync -at src/ .",
        "mv f.txt .",
        "mv -t . f.txt",
        "mv -t. f.txt",
        "Move-Item -Path f.txt -Destination .",
    ] {
        check_shell(&rc, cmd, &a, &Decision::Silent);
    }
}

// ---- vr-ide's own folders and grantable roots (D143) -----------------------------------------

/// D143: `$HOME`, a root holding vr-ide's state or config folder, and a root with a line
/// break are never granted; any other root is.
#[test]
fn home_and_roots_holding_vr_ides_folders_are_not_granted() {
    let t = tempfile::tempdir().unwrap();
    let home = dir(&t.path().join("home"));
    let state = dir(&home.join(".local/state/vr-ide"));
    let config = dir(&home.join(".config/vr-ide"));
    let proj = dir(&home.join("proj"));
    let own = own_folders(Some(&state), Some(&config));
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

/// A refusal: exit 2 with the reason on stderr (claude's documented blocking exit); ask:
/// claude's JSON on stdout; silent: nothing.
#[test]
fn the_answer_is_what_claude_reads() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(answer(&Decision::Deny(OWN), &mut out, &mut err), 2);
    assert!(out.is_empty());
    assert_eq!(String::from_utf8(err).unwrap(), OWN);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let state = PathBuf::from("/s/vr-ide");
    let refused = Decision::Outside(Some(state.clone()));
    assert_eq!(answer(&refused, &mut out, &mut err), 2);
    assert!(out.is_empty());
    assert_eq!(String::from_utf8(err).unwrap(), outside_text(Some(&state)));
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
    /// The first root (the project folder), where sessions start.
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

    fn state(&self) -> PathBuf {
        self.app.ai.state_dir.clone().unwrap()
    }

    /// The roots file a session started in `a` holds while the workspace lists `listed`:
    /// `a`, then each listed root, each as written and resolved; the state folder; the config
    /// folder.
    fn expected(&self, listed: &[&Path]) -> Roots {
        let forms = |p: &Path| {
            let mut v = vec![p.to_path_buf()];
            let real = canon(p);
            if real != p {
                v.push(real);
            }
            v
        };
        let mut writable = forms(&self.a);
        for r in listed {
            for f in forms(r) {
                if !writable.contains(&f) {
                    writable.push(f);
                }
            }
        }
        Roots {
            writable,
            state: forms(&self.state()),
            own: self.app.config_dir.iter().cloned().collect(),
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
/// its statusLine; the roots file is private and names the start folder, the roots and vr-ide's
/// state folder.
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
    assert_eq!(
        read_roots(&file),
        Some(e.expected(&[&e.a, &b])),
        "{}",
        std::fs::read_to_string(&file).unwrap()
    );
    // Each root is silent to the hook (claude's allows decide); a write outside is refused.
    for root in [&e.a, &b] {
        assert_eq!(hook(&file, "Edit", &root.join("f.txt")), Decision::Silent);
    }
    let elsewhere = e.d.path().join("../elsewhere.txt");
    assert_eq!(hook(&file, "Edit", &elsewhere), outside(&e.state()));
    assert_eq!(hook(&file, "Read", &elsewhere), Decision::Silent);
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
    let state = e.state();
    let holder = canon(state.parent().unwrap());
    e.app.add_root(&holder).unwrap();
    e.start(0);
    let l = &e.starts(1)[0];
    let h = holder.to_str().unwrap();
    assert!(!l.argv.iter().any(|w| w == h), "{:?}", l.argv);
    assert!(!allows(&l.settings).iter().any(|r| r.contains(h)));
    assert!(l.argv.iter().any(|w| w == e.a.to_str().unwrap()));
    let file = hook_file(&l.settings);
    assert_eq!(read_roots(&file), Some(e.expected(&[])));
    assert_eq!(hook(&file, "Write", &holder.join("f.txt")), outside(&state));
}

/// D-WS2-38 with two sessions and auto-clear (HU-0): each may write vr-ide's state folder as a
/// whole (its own and the other session's hand-off file, the state files), with the edit tools
/// and from the shell, also after the roots file is rewritten; vr-ide's config folder stays
/// unwritable.
#[test]
fn a_session_may_write_vr_ides_state_folder_but_not_its_config_folder() {
    let mut e = Env::new();
    let config = dir(&e.other.path().join("config"));
    e.app.config_dir = Some(config.clone());
    let b = e.add("b");
    e.start(0);
    e.start(0);
    let l = e.starts(2);
    let (file, own) = (hook_file(&l[0].settings), PathBuf::from(&l[0].handoff));
    let other = PathBuf::from(&l[1].handoff);
    let state = e.state();
    assert!(
        own.starts_with(&state) && other.starts_with(&state),
        "{l:?}"
    );
    assert_ne!(own, other);
    assert_eq!(read_roots(&file), Some(e.expected(&[&e.a, &b])));
    let a = e.a.clone();
    let check = |file: &Path| {
        let r = read_roots(file);
        for p in [&own, &other, &state.join("ai-state"), &file.to_path_buf()] {
            for tool in EDITS {
                assert_eq!(hook(file, tool, p), Decision::Silent, "{tool} {p:?}");
            }
            let echo = sh("Bash", &format!("echo done > {}", p.display()), &a);
            assert_eq!(decide(&echo, r.as_ref()), Decision::Silent, "{p:?}");
        }
        let settings = config.join("settings.toml");
        for tool in EDITS {
            assert_eq!(hook(file, tool, &settings), Decision::Deny(OWN), "{tool}");
        }
        let echo = sh("Bash", &format!("echo x > {}", settings.display()), &a);
        assert_eq!(decide(&echo, r.as_ref()), Decision::Deny(OWN));
        assert_eq!(hook(file, "Read", &settings), Decision::Silent);
    };
    check(&file);
    check(&hook_file(&l[1].settings));
    // A root change rewrites the file; nothing changes for the state and config folders.
    e.remove(&b);
    check(&file);
}

/// AC-1 (D-WS2-35): a root that leaves the workspace is not taken back: the running session may
/// still read it and run shell commands in it, may no longer write it (refused as any write
/// outside, naming the state folder), keeps every other folder, and is not restarted; added
/// again, the root is writable again; a root added while it runs is writable until removed.
#[test]
fn a_root_leaving_the_workspace_stays_readable_and_is_no_longer_writable() {
    let mut e = Env::new();
    let b = e.add("b");
    e.start(0);
    let started = e.starts(1).remove(0);
    let file = hook_file(&started.settings);
    std::fs::write(b.join("f.txt"), "x").unwrap();
    let (in_b, in_a) = (b.join("f.txt"), e.a.join("f.txt"));
    let state = e.state();
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    e.idle(0);
    let pid = e.app.ai.sessions[0].tab.pid();

    e.remove(&b);
    assert_eq!(read_roots(&file), Some(e.expected(&[&e.a])));
    let r = read_roots(&file).unwrap();
    check_tools(&r, &in_b, &outside(&state));
    check_tools(&r, &in_a, &Decision::Silent);
    let rm = format!("rm -rf {}", in_b.display());
    check_shell(&r, &rm, &e.a, &outside(&state));
    for (cmd, cwd) in [
        (format!("cat {}", in_b.display()), &e.a),
        ("ls -la".to_string(), &b),
        ("grep -rn x .".to_string(), &b),
    ] {
        check_shell(&r, &cmd, cwd, &Decision::Silent);
    }
    assert!(
        e.app.ai.restarts.is_empty(),
        "no restart for a removed root"
    );
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(1500) {
        pass(&mut e.app, Instant::now());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(e.app.ai.sessions[0].tab.pid(), pid, "still the same run");
    assert_eq!(e.starts(1).len(), 1);

    let b_again = e.add("b");
    assert_eq!(b_again, b);
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    assert_eq!(read_roots(&file), Some(e.expected(&[&e.a, &b])));
    let c = e.add("c");
    assert_eq!(hook(&file, "Write", &c.join("n.txt")), Decision::Silent);
    e.remove(&c);
    assert_eq!(hook(&file, "Write", &c.join("n.txt")), outside(&state));
    assert_eq!(hook(&file, "Read", &c.join("n.txt")), Decision::Silent);
    assert_eq!(hook(&file, "Edit", &in_b), Decision::Silent);
    assert!(e.app.ai.restarts.is_empty());
}

/// A draft whose first line is empty (its text on the row below the prompt) is a draft: the
/// restart planned after the roots file broke waits and the run is never hung up over it.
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
    let file = hook_file(&e.starts(1)[0].settings);
    e.idle(0);
    crate::ai_tests::wait_for(&e.app, 0, |s| s.contains("fix the login test"));
    let (serial, pid) = (e.app.ai.sessions[0].serial, e.app.ai.sessions[0].tab.pid());
    // The usage folder refuses the rewrite: the file breaks and a restart is planned.
    let usage = file.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.remove(&b);
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o700)).unwrap();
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
    let file = hook_file(&second.settings);
    assert_eq!(read_roots(&file), Some(e.expected(&[&e.a, &c])));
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

/// Every session's roots file follows the workspace.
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
        assert_eq!(hook(f, "Edit", &b.join("f.txt")), outside(&e.state()));
        assert_eq!(hook(f, "Read", &b.join("f.txt")), Decision::Silent);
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
/// rewrite is removed, so every edit and shell call is refused (fail closed; reads still
/// pass), with one notice, and the session is restarted at its next idle point.
#[test]
fn a_roots_file_that_cannot_be_kept_current_fails_closed() {
    let mut e = Env::new();
    let b = e.add("b");
    let c = e.add("c");
    e.start(0);
    let l = &e.starts(1)[0];
    let file = hook_file(&l.settings);
    let serial = e.app.ai.sessions[0].serial;
    let usage = file.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.remove(&b);
    std::fs::set_permissions(&usage, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!file.exists(), "removed rather than left stale");
    for p in [b.join("f.txt"), e.a.join("f.txt")] {
        assert_eq!(hook(&file, "Edit", &p), Decision::Deny(BROKEN));
        assert_eq!(hook(&file, "Read", &p), Decision::Silent);
    }
    assert_eq!(
        decide(&sh("Bash", "ls", &e.a), read_roots(&file).as_ref()),
        Decision::Deny(BROKEN)
    );
    assert!(e.app.ai.restarts.contains_key(&serial), "restart planned");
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

// ---- the session's start folder (D-WS2-34, D-WS2-35) -----------------------------------------

/// AC-2 (and AC-1, AC-3, AC-4) with the real sequence: a session started in `a` may write
/// everything under `a` for its whole run, also after `a` leaves the workspace and a worktree
/// below it comes and goes (a folder and one nested in it are never roots together); and every
/// root the workspace lists at that moment. A root that left, and a folder never listed, are
/// readable but not writable, also through a link or `cd` from `a`; `.claude` under `a` still
/// asks; vr-ide's config folder under `a` stays unwritable.
#[test]
fn a_session_writes_its_start_folder_and_every_listed_root_and_nothing_else() {
    let mut e = Env::new();
    let a = e.a.clone();
    let config = dir(&a.join("cfg"));
    e.app.config_dir = Some(config.clone());
    let b = e.add("b");
    e.start(0);
    let file = hook_file(&e.starts(1)[0].settings);
    let wt = dir(&a.join(".worktrees/w"));
    std::fs::write(wt.join("f.txt"), "x").unwrap();
    e.remove(&a);
    e.app.add_root(&wt).unwrap();
    e.remove(&wt);
    let c = e.add("c");
    let d = e.add("d");
    e.remove(&d);
    let out = dir(&e.other.path().join("out"));
    for p in [&c, &d, &out] {
        std::fs::write(p.join("f.txt"), "x").unwrap();
    }
    let state = e.state();
    assert_eq!(read_roots(&file), Some(e.expected(&[&b, &c])));
    let r = read_roots(&file).unwrap();
    for p in [
        wt.join("f.txt"),
        wt.clone(),
        a.join("f.txt"),
        a.join("new/g.txt"),
        b.join("f.txt"),
        c.join("f.txt"),
    ] {
        check_tools(&r, &p, &Decision::Silent);
        for cmd in [
            format!("echo x > {}", p.display()),
            format!("rm -rf {}", p.display()),
        ] {
            check_shell(&r, &cmd, &a, &Decision::Silent);
        }
    }
    for cmd in ["rm -rf .worktrees/*", "cd .worktrees/w && rm f.txt", "ls"] {
        check_shell(&r, cmd, &a, &Decision::Silent);
    }
    check_shell(&r, "rm f.txt", &wt, &Decision::Silent);
    // Not listed now, or never: readable, not writable, whatever the working folder.
    symlink(&d, a.join("to_d")).unwrap();
    for p in [d.join("f.txt"), out.join("f.txt"), a.join("to_d/f.txt")] {
        check_tools(&r, &p, &outside(&state));
    }
    for (cmd, cwd) in [
        (format!("rm {}/f.txt", d.display()), &a),
        (format!("cd {} && rm f.txt", d.display()), &a),
        ("rm to_d/f.txt".to_string(), &a),
        ("rm f.txt".to_string(), &d),
    ] {
        check_shell(&r, &cmd, cwd, &outside(&state));
    }
    check_shell(&r, "cat f.txt", &d, &Decision::Silent);
    // AC-4 inside the start folder, which is no root any more.
    check_tools(
        &r,
        &a.join(".claude/settings.json"),
        &Decision::Ask(PROTECTED),
    );
    check_tools(&r, &config.join("settings.toml"), &Decision::Deny(OWN));
    check_shell(&r, "echo x > cfg/k", &a, &Decision::Deny(OWN));
}
