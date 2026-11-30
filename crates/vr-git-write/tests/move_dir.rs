//! Temp-repo tests of `GitWriter::move_dir` (P4-3): the team state folder moves in the main
//! worktree with a commit that names only the moved paths, whatever else is staged or changed.
//! Every repo lives in a scratch dir named after the task; a fresh HOME keeps the user's git
//! config out.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use vr_git_write::{GitWriter, Options, WriteError};

const MSG: &str = "Move team state to .ai-dev-team";

struct Fx {
    _dir: tempfile::TempDir,
    scratch: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

fn base_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

impl Fx {
    /// A repo whose first commit holds `a.txt` and a tracked `.old-team/` (with its own
    /// `.gitignore` that ignores `local.md`).
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-git-write-p4-3-")
            .tempdir()
            .unwrap();
        let scratch = dir.path().canonicalize().unwrap();
        let home = scratch.join("home");
        let repo = scratch.join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let fx = Fx {
            _dir: dir,
            scratch,
            home,
            repo,
        };
        fx.git(&["init", "-q", "-b", "master"]);
        fx.git(&["config", "user.name", "Repo Owner"]);
        fx.git(&["config", "user.email", "owner@example.invalid"]);
        fx.write("a.txt", "a\n");
        fx.write(".old-team/.gitignore", "/local.md\n");
        fx.write(".old-team/project-profile.md", "profile\n");
        fx.write(".old-team/workspace/02_tasks.md", "board\n");
        fx.git(&["add", "."]);
        fx.git(&["commit", "-q", "-m", "init"]);
        fx.write(".old-team/local.md", "leader_guard: on\n");
        fx.write(".old-team/workspace/notes-untracked.md", "u\n");
        fx
    }

    fn opts(&self) -> Options {
        Options {
            env: Some(base_env(&self.home)),
            ..Options::default()
        }
    }

    fn writer(&self) -> GitWriter {
        GitWriter::open(&self.repo, self.opts()).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.repo)
            .env_clear()
            .envs(base_env(&self.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.repo.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.repo.join(rel)).unwrap()
    }

    fn status(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .git(&["status", "--porcelain=v1", "--untracked-files=all"])
            .lines()
            .map(str::to_string)
            .collect();
        v.sort();
        v
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }
}

fn refused<T: std::fmt::Debug>(r: Result<T, WriteError>) -> String {
    match r {
        Err(WriteError::Refused(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn tracked_files_lists_only_files_git_tracks_under_the_dir() {
    let fx = Fx::new();
    let w = fx.writer();
    let got = w.tracked_files(Path::new(".old-team")).unwrap();
    assert_eq!(
        got,
        [
            ".old-team/.gitignore",
            ".old-team/project-profile.md",
            ".old-team/workspace/02_tasks.md"
        ]
        .map(PathBuf::from)
    );
    std::fs::create_dir(fx.repo.join("plain")).unwrap();
    fx.write("plain/x.md", "x\n");
    assert!(w.tracked_files(Path::new("plain")).unwrap().is_empty());
    assert!(w.tracked_files(Path::new("absent")).unwrap().is_empty());
}

#[test]
fn move_dir_commits_only_the_moved_paths_with_the_message() {
    let fx = Fx::new();
    let before = fx.head();
    let w = fx.writer();
    let oid = w
        .move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap();
    assert_eq!(oid.as_str(), fx.head());
    assert_eq!(fx.git(&["log", "-1", "--format=%B"]).trim_end(), MSG);
    assert_eq!(
        fx.git(&["rev-parse", "HEAD^"]).trim(),
        before,
        "one commit on top"
    );
    let names = fx.git(&["show", "--no-renames", "--name-status", "--format=", "HEAD"]);
    let mut names: Vec<&str> = names.lines().collect();
    names.sort();
    assert_eq!(
        names,
        [
            "A\t.ai-dev-team/.gitignore",
            "A\t.ai-dev-team/project-profile.md",
            "A\t.ai-dev-team/workspace/02_tasks.md",
            "D\t.old-team/.gitignore",
            "D\t.old-team/project-profile.md",
            "D\t.old-team/workspace/02_tasks.md",
        ]
    );
    // History is kept: git follows the rename.
    let log = fx.git(&[
        "log",
        "--follow",
        "--format=%s",
        "--",
        ".ai-dev-team/project-profile.md",
    ]);
    assert_eq!(log.lines().collect::<Vec<_>>(), [MSG, "init"]);
    // Ignored and untracked files moved with the folder; nothing is left behind.
    assert!(!fx.repo.join(".old-team").exists());
    assert_eq!(fx.read(".ai-dev-team/local.md"), "leader_guard: on\n");
    assert_eq!(fx.read(".ai-dev-team/workspace/notes-untracked.md"), "u\n");
    assert_eq!(
        fx.status(),
        ["?? .ai-dev-team/workspace/notes-untracked.md"]
    );
}

#[test]
fn move_dir_on_a_dirty_tree_commits_nothing_else() {
    let fx = Fx::new();
    // Unstaged outside and inside the folder; staged outside and inside the folder.
    fx.write("a.txt", "a changed\n");
    fx.write("staged.txt", "s\n");
    fx.git(&["add", "staged.txt"]);
    fx.write(".old-team/project-profile.md", "profile changed\n");
    fx.write(".old-team/workspace/02_tasks.md", "board staged\n");
    fx.git(&["add", ".old-team/workspace/02_tasks.md"]);
    let w = fx.writer();
    w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap();
    // The commit holds the files as HEAD had them, renamed; no other path.
    assert_eq!(
        fx.git(&["show", "HEAD:.ai-dev-team/project-profile.md"]),
        "profile\n"
    );
    assert_eq!(
        fx.git(&["show", "HEAD:.ai-dev-team/workspace/02_tasks.md"]),
        "board\n"
    );
    assert_eq!(fx.git(&["show", "HEAD:a.txt"]), "a\n");
    assert!(
        !fx.git(&["ls-tree", "-r", "--name-only", "HEAD"])
            .lines()
            .any(|l| l == "staged.txt")
    );
    // Every change is still there, staged or not as before, at its new path.
    assert_eq!(
        fx.status(),
        [
            " M .ai-dev-team/project-profile.md",
            "?? .ai-dev-team/workspace/notes-untracked.md",
            " M a.txt",
            "A  staged.txt",
            "M  .ai-dev-team/workspace/02_tasks.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    assert_eq!(
        fx.read(".ai-dev-team/project-profile.md"),
        "profile changed\n"
    );
    assert_eq!(fx.read("a.txt"), "a changed\n");
}

#[test]
fn move_dir_never_follows_a_symlinked_folder() {
    let fx = Fx::new();
    let outside = fx.scratch.join("outside");
    std::fs::create_dir_all(outside.join("workspace")).unwrap();
    std::fs::write(outside.join("workspace/x.md"), "x\n").unwrap();
    fx.git(&["rm", "-r", "-q", "--cached", ".old-team"]);
    std::fs::rename(fx.repo.join(".old-team"), fx.scratch.join("old")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.repo.join(".old-team")).unwrap();
    fx.git(&["add", ".old-team"]);
    fx.git(&["commit", "-q", "-m", "link"]);
    let head = fx.head();
    let w = fx.writer();
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("symlink"), "{m}");
    assert_eq!(fx.head(), head);
    assert!(
        std::fs::symlink_metadata(fx.repo.join(".old-team"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!fx.repo.join(".ai-dev-team").exists());
    assert_eq!(
        std::fs::read_to_string(outside.join("workspace/x.md")).unwrap(),
        "x\n"
    );
    assert!(w.tracked_files(Path::new(".old-team")).is_err());
}

#[test]
fn move_dir_refuses_an_existing_target_and_bad_paths() {
    let fx = Fx::new();
    fx.write(".ai-dev-team/keep.md", "k\n");
    let head = fx.head();
    let w = fx.writer();
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("exists"), "{m}");
    for (from, to) in [
        ("../x", ".ai-dev-team2"),
        (".old-team", "/tmp/abs"),
        (".git", "x"),
        (".old-team", "-x"),
        (".old-team", "./y"),
    ] {
        refused(w.move_dir(Path::new(from), Path::new(to), MSG));
    }
    refused(w.move_dir(Path::new(".old-team"), Path::new("other"), " "));
    assert_eq!(fx.head(), head);
    assert!(fx.repo.join(".old-team/project-profile.md").is_file());
    assert_eq!(fx.read(".ai-dev-team/keep.md"), "k\n");
}

#[test]
fn move_dir_with_nothing_tracked_is_refused_and_moves_nothing() {
    let fx = Fx::new();
    fx.write("plain/x.md", "x\n");
    let w = fx.writer();
    refused(w.move_dir(Path::new("plain"), Path::new("other"), MSG));
    assert!(fx.repo.join("plain/x.md").is_file());
    assert!(!fx.repo.join("other").exists());
}

#[test]
fn a_failed_commit_puts_the_folder_back() {
    let fx = Fx::new();
    fx.write(".old-team/workspace/02_tasks.md", "board staged\n");
    fx.git(&["add", ".old-team/workspace/02_tasks.md"]);
    let hook = fx.repo.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho no >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let head = fx.head();
    let status = fx.status();
    let w = fx.writer();
    let e = w
        .move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap_err();
    assert!(matches!(e, WriteError::Failed { .. }), "{e:?}");
    assert_eq!(fx.head(), head);
    assert_eq!(fx.status(), status);
    assert!(!fx.repo.join(".ai-dev-team").exists());
    assert_eq!(fx.read(".old-team/local.md"), "leader_guard: on\n");
}
