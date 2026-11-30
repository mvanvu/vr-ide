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

    /// Whether `git args` succeeds (for commands expected to fail, such as a conflicted merge).
    fn git_ok(&self, args: &[&str]) -> bool {
        Command::new("git")
            .current_dir(&self.repo)
            .env_clear()
            .envs(base_env(&self.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    }

    /// A writer whose git is a wrapper that runs `act` (shell, cwd = the repo, `$REAL` = the
    /// real git) once, just before the first git call whose arguments hold the word `verb`,
    /// then runs the real git: a stand-in for another program acting between two steps.
    fn writer_acting_before(&self, verb: &str, act: &str) -> GitWriter {
        let real = std::env::var_os("PATH")
            .and_then(|p| {
                std::env::split_paths(&p)
                    .map(|d| d.join("git"))
                    .find(|g| g.is_file())
            })
            .expect("git in PATH");
        let bin = self.scratch.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let mark = self.scratch.join("acted");
        let script = format!(
            "#!/bin/sh\nREAL='{}'\ncase \" $* \" in *' {verb} '*)\n  if [ ! -e '{}' ]; then\n    : > '{}'\n    {act}\n  fi;;\nesac\nexec \"$REAL\" \"$@\"\n",
            real.display(),
            mark.display(),
            mark.display(),
        );
        let wrapper = bin.join("git");
        std::fs::write(&wrapper, script).unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut env = base_env(&self.home);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut joined = OsString::from(bin.as_os_str());
        joined.push(":");
        joined.push(path);
        env[0].1 = joined;
        GitWriter::open(
            &self.repo,
            Options {
                env: Some(env),
                ..Options::default()
            },
        )
        .unwrap()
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
        .unwrap()
        .expect("a commit");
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

/// D138: the move commit is built with commit-tree, so no hook runs, and a hook that would
/// refuse or stage more files cannot stop or widen it.
#[test]
fn move_dir_runs_no_hooks() {
    let fx = Fx::new();
    let ran = fx.scratch.join("hook-ran");
    for hook in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ] {
        let path = fx.repo.join(".git/hooks").join(hook);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\necho {hook} >> '{}'\necho x > a.txt\ngit add a.txt\nexit 1\n",
                ran.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let before = fx.head();
    let w = fx.writer();
    let oid = w
        .move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap()
        .expect("a commit");
    assert_eq!(oid.as_str(), fx.head());
    assert_eq!(fx.git(&["rev-parse", "HEAD^"]).trim(), before);
    assert!(!ran.exists(), "a hook ran");
    assert_eq!(fx.git(&["show", "HEAD:a.txt"]), "a\n");
    assert_eq!(fx.read("a.txt"), "a\n");
}

/// The reference-transaction hook guards refs, not content: it still runs, and its refusal
/// puts the folder back.
#[test]
fn a_ref_guard_hook_that_refuses_puts_the_folder_back() {
    let fx = Fx::new();
    let path = fx.repo.join(".git/hooks/reference-transaction");
    std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let head = fx.head();
    let status = fx.status();
    let w = fx.writer();
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("back at"), "{m}");
    assert_eq!(fx.head(), head);
    assert_eq!(fx.status(), status);
    assert!(!fx.repo.join(".ai-dev-team").exists());
    assert_eq!(fx.read(".old-team/local.md"), "leader_guard: on\n");
}

/// Review F1: HEAD moving between the build of the commit and the ref update (another program
/// commits meanwhile) is refused: HEAD keeps the other commit and the folder is put back.
#[test]
fn a_head_moved_during_the_move_is_refused_and_the_folder_put_back() {
    let fx = Fx::new();
    fx.write(".old-team/workspace/02_tasks.md", "board staged\n");
    fx.git(&["add", ".old-team/workspace/02_tasks.md"]);
    let status = fx.status();
    let other = fx.scratch.join("other-commit");
    let w = fx.writer_acting_before(
        "update-ref",
        &format!(
            "c=$(\"$REAL\" commit-tree 'HEAD^{{tree}}' -p HEAD -m other) && \"$REAL\" update-ref HEAD \"$c\" && echo \"$c\" > '{}'",
            other.display()
        ),
    );
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("HEAD"), "{m}");
    let other = std::fs::read_to_string(&other).expect("the other commit was made");
    assert_eq!(fx.head(), other.trim(), "the other commit stays");
    assert_eq!(
        fx.git(&["log", "--format=%s"]).lines().collect::<Vec<_>>(),
        ["other", "init"]
    );
    assert_eq!(fx.status(), status);
    assert!(!fx.repo.join(".ai-dev-team").exists());
    assert_eq!(fx.read(".old-team/local.md"), "leader_guard: on\n");
    assert_eq!(fx.read(".old-team/workspace/02_tasks.md"), "board staged\n");
}

/// Review F3: a target that appears after the absence check (another program made it) would
/// take the folder inside it; that is undone and refused.
#[test]
fn a_target_made_meanwhile_is_never_moved_into() {
    let fx = Fx::new();
    let head = fx.head();
    let status = fx.status();
    let w = fx.writer_acting_before(
        "mv",
        "mkdir -p .ai-dev-team && echo k > .ai-dev-team/keep.md",
    );
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("exists"), "{m}");
    assert_eq!(fx.head(), head);
    assert!(!fx.repo.join(".ai-dev-team/.old-team").exists());
    assert_eq!(fx.read(".old-team/project-profile.md"), "profile\n");
    assert_eq!(fx.read(".old-team/local.md"), "leader_guard: on\n");
    assert_eq!(fx.read(".ai-dev-team/keep.md"), "k\n");
    let mut want = status.clone();
    want.push("?? .ai-dev-team/keep.md".into());
    want.sort();
    assert_eq!(fx.status(), want);
}

/// Re-check R1: a folder holding a child of its own name moves whole; the child is not taken
/// for a sign that the folder went inside an existing target.
#[test]
fn a_child_named_like_the_folder_moves_with_it() {
    let fx = Fx::new();
    fx.write(".old-team/.old-team/inner.md", "inner\n");
    fx.git(&["add", ".old-team/.old-team/inner.md"]);
    fx.git(&["commit", "-q", "-m", "nested"]);
    fx.write(".old-team/.old-team/loose.md", "loose\n");
    let before = fx.head();
    let w = fx.writer();
    let oid = w
        .move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap()
        .expect("a commit");
    assert_eq!(oid.as_str(), fx.head());
    assert_eq!(fx.git(&["rev-parse", "HEAD^"]).trim(), before);
    assert!(!fx.repo.join(".old-team").exists());
    assert_eq!(fx.read(".ai-dev-team/.old-team/inner.md"), "inner\n");
    assert_eq!(fx.read(".ai-dev-team/.old-team/loose.md"), "loose\n");
    assert_eq!(fx.read(".ai-dev-team/project-profile.md"), "profile\n");
    assert_eq!(
        fx.git(&["show", "HEAD:.ai-dev-team/.old-team/inner.md"]),
        "inner\n"
    );
}

/// Re-check R2: a folder that is not there when the move starts is `Missing`, not a refusal,
/// and nothing changes.
#[test]
fn a_folder_gone_before_the_move_is_missing() {
    let fx = Fx::new();
    let head = fx.head();
    let w = fx.writer();
    let e = w
        .move_dir(Path::new(".gone-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap_err();
    assert!(matches!(e, WriteError::Missing(_)), "{e:?}");
    assert_eq!(fx.head(), head);
    assert!(!fx.repo.join(".ai-dev-team").exists());
}

/// Review F4: a folder that is staged but has never been committed moves in the index only,
/// with no commit.
#[test]
fn a_staged_never_committed_folder_moves_without_a_commit() {
    let fx = Fx::new();
    fx.write(".new-team/workspace/02_tasks.md", "board\n");
    fx.git(&["add", ".new-team"]);
    fx.write(".new-team/notes.md", "u\n");
    let head = fx.head();
    let w = fx.writer();
    let got = w
        .move_dir(Path::new(".new-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap();
    assert_eq!(got, None);
    assert_eq!(fx.head(), head);
    assert!(!fx.repo.join(".new-team").exists());
    assert_eq!(fx.read(".ai-dev-team/notes.md"), "u\n");
    assert_eq!(
        fx.status(),
        [
            "?? .ai-dev-team/notes.md",
            "?? .old-team/workspace/notes-untracked.md",
            "A  .ai-dev-team/workspace/02_tasks.md",
        ]
    );
}

/// Review F6: an index with unmerged entries is refused before anything moves.
#[test]
fn move_dir_refuses_an_unmerged_index() {
    let fx = Fx::new();
    fx.git(&["checkout", "-q", "-b", "side"]);
    fx.write("a.txt", "side\n");
    fx.git(&["commit", "-q", "-am", "side"]);
    fx.git(&["checkout", "-q", "master"]);
    fx.write("a.txt", "main\n");
    fx.git(&["commit", "-q", "-am", "main"]);
    assert!(!fx.git_ok(&["merge", "-q", "side"]), "a conflict");
    let head = fx.head();
    let w = fx.writer();
    let m = refused(w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG));
    assert!(m.contains("unmerged"), "{m}");
    assert_eq!(fx.head(), head);
    assert!(fx.repo.join(".old-team/project-profile.md").is_file());
    assert!(!fx.repo.join(".ai-dev-team").exists());
}

/// D138: with commit.gpgSign on, the move commit is signed (commit-tree -S).
#[test]
fn move_dir_signs_when_the_repo_asks() {
    let fx = Fx::new();
    let signer = fx.scratch.join("signer.sh");
    std::fs::write(
        &signer,
        "#!/bin/sh\ncat >/dev/null\necho '[GNUPG:] KEY_CONSIDERED X 0' >&2\necho '[GNUPG:] SIG_CREATED D 1 8 00 0 X' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nZmFrZQ==\\n-----END PGP SIGNATURE-----\\n'\n",
    )
    .unwrap();
    std::fs::set_permissions(&signer, std::fs::Permissions::from_mode(0o755)).unwrap();
    fx.git(&["config", "commit.gpgSign", "true"]);
    fx.git(&["config", "gpg.program", signer.to_str().unwrap()]);
    let w = fx.writer();
    w.move_dir(Path::new(".old-team"), Path::new(".ai-dev-team"), MSG)
        .unwrap()
        .expect("a commit");
    assert!(
        fx.git(&["cat-file", "commit", "HEAD"])
            .contains("gpgsig -----BEGIN PGP SIGNATURE-----")
    );
}
