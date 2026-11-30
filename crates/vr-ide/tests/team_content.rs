//! T2 (AC-T6, SEC-T4): the shipped team content passes its consistency check, the check fails on
//! seeded defects, and the content embedded in the binary is exactly the tracked tree.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn team_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/team")
}

fn python3_present() -> bool {
    Command::new("python3").arg("--version").output().is_ok()
}

/// Runs the check script of `base` (a copy of `assets/team`, or the real one) over its tree.
fn run_check(base: &Path) -> Output {
    Command::new("python3")
        .arg(base.join("check-team.py"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("spawn python3")
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "__pycache__" {
            continue;
        }
        let dest = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), &dest).unwrap();
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("team_content")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    copy_tree(&team_src(), &dir);
    dir
}

fn append(path: &Path, extra: &str) {
    let mut body = fs::read_to_string(path).unwrap();
    body.push_str(extra);
    fs::write(path, body).unwrap();
}

#[test]
fn real_tree_passes_the_check() {
    if !python3_present() {
        eprintln!("skipped: python3 is not installed");
        return;
    }
    let out = run_check(&team_src());
    assert!(
        out.status.success(),
        "check-team.py failed:\n{}",
        text(&out)
    );
}

/// Each seeded copy must fail, and the output must name the problem.
#[test]
fn seeded_defects_fail_the_check() {
    if !python3_present() {
        eprintln!("skipped: python3 is not installed");
        return;
    }
    type Seed = fn(&Path);
    let cases: [(&str, Seed, &str); 9] = [
        (
            "stale_prefix",
            |b| {
                append(
                    &b.join("vr-team/agents/developer.md"),
                    "\nSee ai-dev-team:implementation.\n",
                )
            },
            "stale prefix ai-dev-team:implementation",
        ),
        (
            "no_description",
            |b| {
                let p = b.join("vr-team/skills/implementation/SKILL.md");
                let body = fs::read_to_string(&p).unwrap();
                let kept: Vec<&str> = body
                    .lines()
                    .filter(|l| !l.starts_with("description:"))
                    .collect();
                fs::write(&p, kept.join("\n") + "\n").unwrap();
            },
            "description",
        ),
        (
            "cache_path",
            |b| {
                append(
                    &b.join("vr-team/skills/implementation/SKILL.md"),
                    "\nRead ~/.claude/plugins/cache/x/y.md\n",
                )
            },
            "plugins/cache",
        ),
        (
            "old_guard_prefix",
            |b| {
                let p = b.join("vr-team/hooks/leader-guard.py");
                let body = fs::read_to_string(&p).unwrap();
                let seeded = body.replacen(
                    "LOAD_SKILLS = ('vr-team:dev-team',",
                    "LOAD_SKILLS = ('ai-dev-team:dev-team',",
                    1,
                );
                assert_ne!(body, seeded, "seed anchor not found in leader-guard.py");
                fs::write(&p, seeded).unwrap();
            },
            "ai-dev-team:dev-team",
        ),
        (
            "no_changes",
            |b| fs::remove_file(b.join("CHANGES.md")).unwrap(),
            "CHANGES.md",
        ),
        // M10a (AC-M5, SEC-M1): the native monitor gets no write tool back.
        (
            "monitor_write_tool",
            |b| {
                let p = b.join("vr-team/agents/monitor.md");
                let body = fs::read_to_string(&p).unwrap();
                let seeded = body.replacen(
                    "tools: Read, Grep, Glob, mcp__vr-ide-team__report_findings",
                    "tools: Read, Grep, Glob, Write, mcp__vr-ide-team__report_findings",
                    1,
                );
                assert_ne!(body, seeded, "seed anchor not found in monitor.md");
                fs::write(&p, seeded).unwrap();
            },
            "tools should be exactly",
        ),
        // M10a review n1: the schema block loses its typed `effect`; the explanation lines keep naming it.
        (
            "monitor_schema_no_effect",
            |b| {
                let p = b.join("vr-team/agents/monitor.md");
                let body = fs::read_to_string(&p).unwrap();
                let seeded = body.replacen(
                    ",\n      \"effect\": \"none | git_history | delete | push | network | settings | scope\"",
                    "",
                    1,
                );
                assert_ne!(body, seeded, "seed anchor not found in monitor.md");
                fs::write(&p, seeded).unwrap();
            },
            "should hold `effect",
        ),
        // M10a (AC-M16, SEC-M1): a guard whose monitor rule no longer matches the agent type.
        (
            "monitor_guard_open",
            |b| {
                let p = b.join("vr-team/hooks/leader-guard.py");
                let body = fs::read_to_string(&p).unwrap();
                let seeded = body.replacen(
                    "MONITOR_AGENTS = ('vr-team:monitor', 'monitor')",
                    "MONITOR_AGENTS = ('vr-team:nobody',)",
                    1,
                );
                assert_ne!(body, seeded, "seed anchor not found in leader-guard.py");
                fs::write(&p, seeded).unwrap();
            },
            "SEC-M1",
        ),
        // M10a (AC-M16): the Stop-hook monitor cadence does not come back.
        (
            "monitor_cadence_back",
            |b| {
                append(
                    &b.join("vr-team/hooks/leader-guard.py"),
                    "\n\ndef monitor_scan_due(*args):\n    return True\n",
                )
            },
            "monitor_scan_due",
        ),
    ];
    for (name, seed, needle) in cases {
        let base = scratch(name);
        seed(&base);
        let out = run_check(&base);
        let log = text(&out);
        assert!(!out.status.success(), "{name}: seeded copy passed:\n{log}");
        assert!(
            log.contains(needle),
            "{name}: output does not name {needle:?}:\n{log}"
        );
    }
}

/// Tracked (plus untracked, not ignored) files of the tree with their exec bit from git.
fn tree_from_git() -> Option<BTreeMap<String, bool>> {
    let base = team_src();
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&base)
            .args(args)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    };
    let cached = run(&["ls-files", "-s", "-z", "--", "vr-team"])?;
    let mut files = BTreeMap::new();
    for rec in cached.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let rec = String::from_utf8_lossy(rec);
        let (meta, path) = rec.split_once('\t')?;
        let path = path.strip_prefix("vr-team/")?.to_string();
        if base.join("vr-team").join(&path).exists() {
            files.insert(path, meta.starts_with("100755"));
        }
    }
    let others = run(&[
        "ls-files",
        "-o",
        "--exclude-standard",
        "-z",
        "--",
        "vr-team",
    ])?;
    for rec in others.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let path = String::from_utf8_lossy(rec);
        let path = path.strip_prefix("vr-team/")?.to_string();
        files.entry(path).or_insert(false);
    }
    Some(files)
}

#[test]
fn embedded_content_matches_the_tree() {
    let Some(tree) = tree_from_git() else {
        eprintln!("skipped: no git checkout to read modes from");
        return;
    };
    let root = team_src().join("vr-team");
    let embedded = vr_ide::ai::team::content();
    let paths: Vec<&str> = embedded.iter().map(|e| e.0).collect();
    let expected: Vec<&str> = tree.keys().map(String::as_str).collect();
    assert_eq!(paths, expected, "embedded file set differs from the tree");
    for (path, mode, bytes) in embedded {
        let disk = fs::read(root.join(path)).unwrap();
        assert_eq!(*bytes, &disk[..], "{path}: bytes differ");
        let want = if tree[*path] { 0o500 } else { 0o400 };
        assert_eq!(*mode, want, "{path}: mode differs");
    }
}
