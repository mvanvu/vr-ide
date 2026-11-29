//! Temp-repo tests of the typed write API (SEC-O1, SEC-O2, SEC-O3). Every repo lives in a
//! scratch dir named after the task (`vr-git-write-p2-4-*`); the user's git config is kept out
//! by a fresh HOME.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use vr_git_write::{Branch, GitWriter, MainBranch, Oid, Options, WriteError};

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
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-git-write-p2-4-")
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
        fx.git(&fx.repo, &["init", "-q", "-b", "master"]);
        fx.git(&fx.repo, &["config", "user.name", "Repo Owner"]);
        fx.git(&fx.repo, &["config", "user.email", "owner@example.invalid"]);
        fx.write("a.txt", "a\n");
        fx.write("b.txt", "b\n");
        fx.git(&fx.repo, &["add", "."]);
        fx.git(&fx.repo, &["commit", "-q", "-m", "init"]);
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

    /// Test-side git (setup and checks), hermetic like the runner.
    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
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
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        self.write_in(&self.repo, rel, text);
    }

    fn write_in(&self, root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn oid(&self, cwd: &Path, rev: &str) -> Oid {
        Oid::new(&self.git(cwd, &["rev-parse", rev])).unwrap()
    }

    fn task(&self, name: &str) -> PathBuf {
        self.repo.join(".claude/worktrees").join(name)
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let p = self.scratch.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// A task worktree `name` on `team/<name>` from master.
    fn add_task(&self, w: &GitWriter, name: &str) -> PathBuf {
        let path = self.task(name);
        let base = self.oid(&self.repo, "master");
        w.worktree_add(&path, &branch(name), &base).unwrap();
        path
    }
}

fn branch(name: &str) -> Branch {
    Branch::new(&format!("team/{name}")).unwrap()
}

fn refused<T: std::fmt::Debug>(r: Result<T, WriteError>) -> String {
    match r {
        Err(WriteError::Refused(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn open_refuses_relative_subdir_and_linked_worktree() {
    let fx = Fx::new();
    refused(GitWriter::open(Path::new("repo"), fx.opts()));
    std::fs::create_dir(fx.repo.join("sub")).unwrap();
    refused(GitWriter::open(&fx.repo.join("sub"), fx.opts()));
    let linked = fx.scratch.join("linked");
    fx.git(
        &fx.repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ],
    );
    refused(GitWriter::open(&linked, fx.opts()));
    refused(GitWriter::open(&fx.scratch, fx.opts()));
}

#[test]
fn every_verb_refuses_bad_arguments_without_touching_the_repo() {
    let fx = Fx::new();
    let w = fx.writer();
    let master = fx.oid(&fx.repo, "master");
    let unknown = Oid::new(&"1".repeat(40)).unwrap();
    let refs_before = fx.git(&fx.repo, &["for-each-ref"]);

    // worktree_add: only <repo>/.claude/worktrees/<name>, never the integration one.
    let b = branch("x");
    refused(w.worktree_add(&fx.scratch.join("elsewhere"), &b, &master));
    refused(w.worktree_add(Path::new(".claude/worktrees/x"), &b, &master));
    refused(w.worktree_add(&fx.task("../../../escape"), &b, &master));
    refused(w.worktree_add(&fx.task("_integration"), &b, &master));
    refused(w.worktree_add(&fx.task("-x"), &b, &master));
    refused(w.worktree_add(&fx.task(".hidden"), &b, &master));
    refused(w.worktree_add(&fx.repo, &b, &master));
    refused(w.worktree_add(&fx.task("x"), &b, &unknown));
    std::fs::create_dir_all(fx.task("exists")).unwrap();
    refused(w.worktree_add(&fx.task("exists"), &b, &master));

    // worktree_remove / checkout_detach / merge verbs.
    refused(w.worktree_remove(&fx.scratch.join("elsewhere")));
    refused(w.worktree_remove(&fx.task("missing")));
    refused(w.worktree_remove(&fx.repo));
    refused(w.checkout_detach(&unknown));
    refused(w.merge_no_ff(&b, "m"));
    refused(w.merge_abort());
    refused(w.ff_only(&MainBranch::new("master").unwrap(), &unknown));

    // commit_files: only a task worktree, only clean repo-relative paths, a real message.
    let wt = fx.add_task(&w, "c");
    refused(w.commit_files(&fx.repo, &["a.txt"], "m"));
    refused(w.commit_files(
        &fx.repo.join(".claude/worktrees/_integration"),
        &["a.txt"],
        "m",
    ));
    refused(w.commit_files::<&str>(&wt, &[], "m"));
    refused(w.commit_files(&wt, &["a.txt"], "  "));
    std::os::unix::fs::symlink(&fx.scratch, wt.join("out")).unwrap();
    for bad in [
        "-A",
        "--all",
        "/etc/passwd",
        "../repo/a.txt",
        "x/../../a.txt",
        ".git/config",
        "out/home",
        "./a.txt",
    ] {
        refused(w.commit_files(&wt, &[bad], "m"));
    }

    // Typed values refuse before any verb.
    for bad in ["master", "team/../x", "team/a b", "-D"] {
        assert!(Branch::new(bad).is_err(), "{bad}");
    }
    for bad in ["HEAD", "master", "--force", "-c"] {
        assert!(Oid::new(bad).is_err(), "{bad}");
    }
    for bad in ["--force", "-c", "a..b", "HEAD@{1}"] {
        assert!(MainBranch::new(bad).is_err(), "{bad}");
    }

    let refs_after = fx.git(&fx.repo, &["for-each-ref"]);
    let added = format!("{refs_before}\n{} commit\trefs/heads/team/c", master);
    assert_eq!(
        refs_after, added,
        "only the one valid worktree_add made a ref"
    );
    assert_eq!(fx.git(&wt, &["status", "--porcelain"]), "?? out");
}

#[test]
fn symlinked_worktrees_dir_is_refused() {
    let fx = Fx::new();
    let w = fx.writer();
    let master = fx.oid(&fx.repo, "master");
    let outside = fx.scratch.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(fx.repo.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.repo.join(".claude/worktrees")).unwrap();
    refused(w.worktree_add(&fx.task("x"), &branch("x"), &master));
    refused(w.checkout_detach(&master));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn worktree_add_and_remove() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "P2-4");
    assert_eq!(
        fx.git(&wt, &["symbolic-ref", "HEAD"]),
        "refs/heads/team/P2-4"
    );
    assert_eq!(fx.oid(&wt, "HEAD"), fx.oid(&fx.repo, "master"));
    // The branch exists already: git's refusal is surfaced.
    let again = fx.task("other");
    let err = w
        .worktree_add(&again, &branch("P2-4"), &fx.oid(&fx.repo, "master"))
        .unwrap_err();
    assert!(matches!(err, WriteError::Failed { .. }), "{err:?}");

    // A worktree with local changes is not removed (no --force).
    fx.write_in(&wt, "a.txt", "changed\n");
    let err = w.worktree_remove(&wt).unwrap_err();
    assert!(matches!(err, WriteError::Failed { .. }), "{err:?}");
    assert!(wt.exists());
    fx.git(&wt, &["checkout", "--", "a.txt"]);
    w.worktree_remove(&wt).unwrap();
    assert!(!wt.exists());
    assert!(!fx.git(&fx.repo, &["worktree", "list"]).contains("P2-4"));
}

#[test]
fn named_file_commit_leaves_other_changes_uncommitted() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "t");
    fx.write_in(&wt, "a.txt", "a2\n");
    fx.write_in(&wt, "b.txt", "b2\n");
    fx.write_in(&wt, "dir/new.txt", "new\n");
    fx.write_in(&wt, "extra.txt", "extra\n");
    // Already staged elsewhere: must stay staged, not committed.
    fx.git(&wt, &["add", "b.txt"]);
    let head = w
        .commit_files(&wt, &["a.txt", "dir/new.txt"], "Add the named files")
        .unwrap();
    assert_eq!(head, fx.oid(&wt, "HEAD"));
    let files = fx.git(&wt, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(files, "a.txt\ndir/new.txt");
    assert_eq!(
        fx.git(&wt, &["log", "-1", "--format=%s%n%an <%ae>"]),
        "Add the named files\nRepo Owner <owner@example.invalid>"
    );
    let status = fx.git(&wt, &["status", "--porcelain"]);
    assert_eq!(status, "M  b.txt\n?? extra.txt");

    // A deletion is committed by name too.
    std::fs::remove_file(wt.join("a.txt")).unwrap();
    w.commit_files(&wt, &["a.txt"], "Remove a").unwrap();
    assert_eq!(
        fx.git(&wt, &["show", "--name-status", "--format=", "HEAD"]),
        "D\ta.txt"
    );
}

#[test]
fn outer_git_environment_is_ignored_and_identity_comes_from_repo_config() {
    let fx = Fx::new();
    let mut env = base_env(&fx.home);
    env.push(("GIT_DIR".into(), fx.scratch.join("nowhere").into()));
    env.push(("GIT_INDEX_FILE".into(), fx.scratch.join("idx").into()));
    env.push(("GIT_AUTHOR_NAME".into(), "Outer".into()));
    env.push(("GIT_COMMITTER_EMAIL".into(), "outer@x.invalid".into()));
    env.push((
        "GIT_CONFIG_PARAMETERS".into(),
        "'core.hookspath'='/nonexistent'".into(),
    ));
    let w = GitWriter::open(
        &fx.repo,
        Options {
            env: Some(env),
            ..Options::default()
        },
    )
    .unwrap();
    let wt = fx.add_task(&w, "env");
    fx.write_in(&wt, "a.txt", "env\n");
    w.commit_files(&wt, &["a.txt"], "Env").unwrap();
    assert_eq!(
        fx.git(&wt, &["log", "-1", "--format=%an <%ae>|%cn <%ce>"]),
        "Repo Owner <owner@example.invalid>|Repo Owner <owner@example.invalid>"
    );
    assert!(!fx.scratch.join("idx").exists());
}

#[test]
fn pre_commit_hook_runs_and_can_stop_the_commit() {
    let fx = Fx::new();
    let w = fx.writer();
    let marker = fx.scratch.join("hook-ran");
    let hooks = fx.repo.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho ran >> '{}'\n[ -e \"$(git rev-parse --show-toplevel)/block\" ] && exit 1\nexit 0\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let wt = fx.add_task(&w, "hook");
    fx.write_in(&wt, "a.txt", "h\n");
    w.commit_files(&wt, &["a.txt"], "Hooked").unwrap();
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\n");

    let before = fx.oid(&wt, "HEAD");
    fx.write_in(&wt, "block", "");
    fx.write_in(&wt, "b.txt", "blocked\n");
    let err = w.commit_files(&wt, &["b.txt"], "Blocked").unwrap_err();
    assert!(
        matches!(err, WriteError::Failed { ref cmd, .. } if cmd == "commit"),
        "{err:?}"
    );
    assert_eq!(fx.oid(&wt, "HEAD"), before);
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\nran\n");
}

#[test]
fn lfs_style_clean_filter_runs() {
    let fx = Fx::new();
    let w = fx.writer();
    let filter = fx.script("clean.sh", "tr a-z A-Z");
    fx.git(
        &fx.repo,
        &["config", "filter.lfsish.clean", filter.to_str().unwrap()],
    );
    fx.git(&fx.repo, &["config", "filter.lfsish.smudge", "cat"]);
    fx.git(&fx.repo, &["config", "filter.lfsish.required", "true"]);
    let wt = fx.add_task(&w, "lfs");
    fx.write_in(&wt, ".gitattributes", "*.dat filter=lfsish\n");
    fx.write_in(&wt, "big.dat", "hello blob\n");
    w.commit_files(&wt, &[".gitattributes", "big.dat"], "Add data")
        .unwrap();
    assert_eq!(fx.git(&wt, &["show", "HEAD:big.dat"]), "HELLO BLOB");
}

#[test]
fn planted_fsmonitor_never_runs() {
    let fx = Fx::new();
    let marker = fx.scratch.join("fsmonitor-ran");
    let monitor = fx.script(
        "fsmonitor.sh",
        &format!("echo ran >> '{}'\nexit 1", marker.display()),
    );
    fx.git(
        &fx.repo,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );
    // The plant is live: a plain git status runs it.
    fx.git(&fx.repo, &["status", "--porcelain"]);
    assert!(
        marker.exists(),
        "sanity: plain git runs the planted fsmonitor"
    );
    std::fs::remove_file(&marker).unwrap();

    let w = fx.writer();
    let wt = fx.add_task(&w, "fsm");
    fx.write_in(&wt, "a.txt", "fsm\n");
    w.commit_files(&wt, &["a.txt"], "Fsm").unwrap();
    w.checkout_detach(&fx.oid(&fx.repo, "master")).unwrap();
    let merged = w.merge_no_ff(&branch("fsm"), "Merge fsm").unwrap();
    w.ff_only(&MainBranch::new("master").unwrap(), &merged)
        .unwrap();
    w.worktree_remove(&wt).unwrap();
    w.branch_delete(&branch("fsm")).unwrap();
    assert!(
        !marker.exists(),
        "the write runner must never run core.fsmonitor"
    );
}

#[test]
fn merge_no_ff_then_ff_only_moves_master() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "m");
    fx.write_in(&wt, "a.txt", "merged\n");
    let task_head = w.commit_files(&wt, &["a.txt"], "Task work").unwrap();
    let master = fx.oid(&fx.repo, "master");
    w.checkout_detach(&master).unwrap();
    let integ = w.integration_path();
    assert!(
        fx.git(&integ, &["status", "--porcelain=v2", "--branch"])
            .contains("# branch.head (detached)")
    );
    let merge = w.merge_no_ff(&branch("m"), "Merge team/m").unwrap();
    assert_eq!(
        fx.git(&integ, &["log", "-1", "--format=%P|%s"]),
        format!("{master} {task_head}|Merge team/m")
    );
    // checkout_detach again re-uses the integration worktree.
    w.checkout_detach(&master).unwrap();
    assert_eq!(fx.oid(&integ, "HEAD"), master);

    w.ff_only(&MainBranch::new("master").unwrap(), &merge)
        .unwrap();
    assert_eq!(fx.oid(&fx.repo, "master"), merge);
    assert_eq!(
        std::fs::read_to_string(fx.repo.join("a.txt")).unwrap(),
        "merged\n"
    );

    // branch_delete: refused while checked out, fine once the worktree is gone and merged.
    assert!(w.branch_delete(&branch("m")).is_err());
    w.worktree_remove(&wt).unwrap();
    w.branch_delete(&branch("m")).unwrap();
    assert_eq!(fx.git(&fx.repo, &["branch", "--list", "team/*"]), "");
}

#[test]
fn branch_delete_refuses_an_unmerged_branch() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "u");
    fx.write_in(&wt, "a.txt", "unmerged\n");
    w.commit_files(&wt, &["a.txt"], "Unmerged").unwrap();
    w.worktree_remove(&wt).unwrap();
    let err = w.branch_delete(&branch("u")).unwrap_err();
    assert!(matches!(err, WriteError::Failed { .. }), "{err:?}");
    assert_eq!(fx.git(&fx.repo, &["branch", "--list", "team/u"]), "team/u");
}

#[test]
fn merge_conflict_then_abort() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "c");
    fx.write_in(&wt, "a.txt", "task side\n");
    w.commit_files(&wt, &["a.txt"], "Task side").unwrap();
    fx.write("a.txt", "master side\n");
    fx.git(&fx.repo, &["commit", "-q", "-am", "Master side"]);
    let master = fx.oid(&fx.repo, "master");
    w.checkout_detach(&master).unwrap();
    let err = w.merge_no_ff(&branch("c"), "Merge c").unwrap_err();
    assert!(matches!(err, WriteError::Conflict(_)), "{err:?}");
    let integ = w.integration_path();
    assert!(integ.join(".git").exists());
    w.merge_abort().unwrap();
    assert_eq!(fx.git(&integ, &["status", "--porcelain"]), "");
    assert_eq!(fx.oid(&integ, "HEAD"), master);
    // Nothing to abort now: git's refusal is surfaced.
    assert!(matches!(w.merge_abort(), Err(WriteError::Failed { .. })));
}

/// A merged integration commit that changes a.txt, ready to fast-forward master.
fn gated_merge(fx: &Fx, w: &GitWriter, name: &str) -> Oid {
    let wt = fx.add_task(w, name);
    fx.write_in(&wt, "a.txt", &format!("{name}\n"));
    w.commit_files(&wt, &["a.txt"], name).unwrap();
    w.checkout_detach(&fx.oid(&fx.repo, "master")).unwrap();
    w.merge_no_ff(&branch(name), "Merge").unwrap()
}

#[test]
fn ff_only_refused_over_dirty_files() {
    let fx = Fx::new();
    let w = fx.writer();
    let merge = gated_merge(&fx, &w, "d");
    let master = fx.oid(&fx.repo, "master");
    fx.write("a.txt", "uncommitted user edit\n");
    let err = w
        .ff_only(&MainBranch::new("master").unwrap(), &merge)
        .unwrap_err();
    assert!(matches!(err, WriteError::Dirty(_)), "{err:?}");
    assert_eq!(fx.oid(&fx.repo, "master"), master);
    assert_eq!(
        std::fs::read_to_string(fx.repo.join("a.txt")).unwrap(),
        "uncommitted user edit\n"
    );
}

#[test]
fn ff_only_refused_on_another_branch_or_detached_head() {
    let fx = Fx::new();
    let w = fx.writer();
    let merge = gated_merge(&fx, &w, "h");
    let master = fx.oid(&fx.repo, "master");
    let main = MainBranch::new("master").unwrap();
    fx.git(&fx.repo, &["checkout", "-q", "-b", "feature"]);
    let err = w.ff_only(&main, &merge).unwrap_err();
    assert_eq!(
        err,
        WriteError::WrongHead {
            expected: "master".into(),
            found: "refs/heads/feature".into()
        }
    );
    fx.git(&fx.repo, &["checkout", "-q", "--detach", "master"]);
    let err = w.ff_only(&main, &merge).unwrap_err();
    assert!(matches!(err, WriteError::WrongHead { .. }), "{err:?}");
    assert_eq!(fx.oid(&fx.repo, "master"), master);
    assert_eq!(fx.oid(&fx.repo, "feature"), master);
}

#[test]
fn ff_only_refused_when_master_moved() {
    let fx = Fx::new();
    let w = fx.writer();
    let merge = gated_merge(&fx, &w, "r");
    fx.write("b.txt", "leader commit\n");
    fx.git(&fx.repo, &["commit", "-q", "-am", "Team files"]);
    let moved = fx.oid(&fx.repo, "master");
    let err = w
        .ff_only(&MainBranch::new("master").unwrap(), &merge)
        .unwrap_err();
    assert!(matches!(err, WriteError::NotFastForward(_)), "{err:?}");
    assert_eq!(fx.oid(&fx.repo, "master"), moved);
}

fn signing_fx(signer_body: &str) -> (Fx, PathBuf) {
    let fx = Fx::new();
    let signer = fx.script("signer.sh", signer_body);
    fx.git(&fx.repo, &["config", "commit.gpgSign", "true"]);
    fx.git(
        &fx.repo,
        &["config", "gpg.program", signer.to_str().unwrap()],
    );
    (fx, signer)
}

#[test]
fn signing_that_needs_a_prompt_fails_fast_before_any_write() {
    // A locked key under --pinentry-mode error: gpg exits at once.
    let (fx, _) = signing_fx("cat >/dev/null\necho 'gpg: signing failed: No pinentry' >&2\nexit 2");
    let w = fx.writer();
    let wt = fx.add_task(&w, "s");
    fx.write_in(&wt, "a.txt", "signed?\n");
    let before = fx.oid(&wt, "HEAD");
    let started = Instant::now();
    let err = w.commit_files(&wt, &["a.txt"], "Sign me").unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    match &err {
        WriteError::Signing(why) => assert!(why.contains("No pinentry"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(err.to_string().contains("commit.gpgSign"));
    assert_eq!(fx.oid(&wt, "HEAD"), before);
    assert_eq!(
        fx.git(&wt, &["diff", "--cached", "--name-only"]),
        "",
        "nothing staged"
    );

    // A merge commit is signed too, so it is checked the same way.
    w.checkout_detach(&fx.oid(&fx.repo, "master")).unwrap();
    assert!(matches!(
        w.merge_no_ff(&branch("s"), "m"),
        Err(WriteError::Signing(_))
    ));
}

#[test]
fn signer_that_would_wait_for_a_prompt_is_cut_off() {
    let (fx, _) = signing_fx("exec sleep 30");
    let w = GitWriter::open(
        &fx.repo,
        Options {
            sign_probe_timeout: Duration::from_millis(500),
            ..fx.opts()
        },
    )
    .unwrap();
    let wt = fx.add_task(&w, "hang");
    fx.write_in(&wt, "a.txt", "x\n");
    let started = Instant::now();
    let err = w.commit_files(&wt, &["a.txt"], "Hang").unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(err, WriteError::Signing(_)), "{err:?}");
}

#[test]
fn signing_that_works_unattended_signs_the_commit() {
    let (fx, _) = signing_fx(
        "cat >/dev/null\necho '[GNUPG:] KEY_CONSIDERED X 0' >&2\necho '[GNUPG:] SIG_CREATED D 1 8 00 0 X' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nZmFrZQ==\\n-----END PGP SIGNATURE-----\\n'",
    );
    let w = fx.writer();
    let wt = fx.add_task(&w, "ok");
    fx.write_in(&wt, "a.txt", "signed\n");
    w.commit_files(&wt, &["a.txt"], "Signed").unwrap();
    assert!(
        fx.git(&wt, &["cat-file", "commit", "HEAD"])
            .contains("gpgsig -----BEGIN PGP SIGNATURE-----")
    );
}

// ---- Round 1 (review_P2-4.md) ----

fn wait_until(mut cond: impl FnMut() -> bool, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    cond()
}

fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
        !s.rsplit(')')
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with('Z')
    })
}

fn kill_own(pid: &str) {
    let _ = Command::new("kill").args(["-9", pid]).status();
}

fn hook(fx: &Fx, name: &str, body: &str) {
    let hooks = fx.repo.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let p = hooks.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// M1: a plain `_integration` directory never lets git fall through to the main worktree.
#[test]
fn plain_integration_directory_is_refused_by_every_verb() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "p");
    fx.write_in(&wt, "a.txt", "p\n");
    w.commit_files(&wt, &["a.txt"], "P").unwrap();
    let master = fx.oid(&fx.repo, "master");
    std::fs::create_dir_all(w.integration_path()).unwrap();
    refused(w.checkout_detach(&master));
    refused(w.merge_no_ff(&branch("p"), "Merge p"));
    refused(w.merge_abort());
    refused(w.worktree_remove(&w.integration_path()));
    assert_eq!(
        fx.git(&fx.repo, &["symbolic-ref", "HEAD"]),
        "refs/heads/master"
    );
    assert_eq!(fx.oid(&fx.repo, "master"), master);
}

/// M1: a task directory whose `.git` file was removed, or one off a team/ branch, is refused.
#[test]
fn task_directory_without_its_git_file_is_refused() {
    let fx = Fx::new();
    let w = fx.writer();
    let master = fx.oid(&fx.repo, "master");
    let wt = fx.add_task(&w, "g");
    std::fs::remove_file(wt.join(".git")).unwrap();
    fx.write_in(&wt, "a.txt", "onto master?\n");
    refused(w.commit_files(&wt, &["a.txt"], "Escape"));
    refused(w.worktree_remove(&wt));
    assert_eq!(fx.oid(&fx.repo, "master"), master);
    assert_eq!(fx.git(&fx.repo, &["diff", "--cached", "--name-only"]), "");

    let wt2 = fx.add_task(&w, "d");
    fx.git(&wt2, &["checkout", "-q", "--detach"]);
    fx.write_in(&wt2, "a.txt", "detached\n");
    refused(w.commit_files(&wt2, &["a.txt"], "Detached"));
}

/// M2: a directory path is refused, so unnamed files under it are never staged.
#[test]
fn directory_path_is_refused_and_nothing_is_staged() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "dir");
    fx.write_in(&wt, "src/new/one.txt", "1\n");
    fx.write_in(&wt, "src/new/two.txt", "2\n");
    refused(w.commit_files(&wt, &["src"], "All of src"));
    refused(w.commit_files(&wt, &["src/new"], "All of new"));
    assert_eq!(fx.git(&wt, &["diff", "--cached", "--name-only"]), "");
    w.commit_files(&wt, &["src/new/one.txt"], "One").unwrap();
    assert_eq!(
        fx.git(&wt, &["show", "--name-only", "--format=", "HEAD"]),
        "src/new/one.txt"
    );
}

fn vi_env(fx: &Fx) -> Options {
    let mut env = base_env(&fx.home);
    env.push(("LANG".into(), "vi_VN.UTF-8".into()));
    env.push(("LC_ALL".into(), "vi_VN.UTF-8".into()));
    env.push(("LANGUAGE".into(), "vi".into()));
    Options {
        env: Some(env),
        ..Options::default()
    }
}

/// M3: every git call (and so every hook) runs with LC_ALL=C and no LANGUAGE.
#[test]
fn git_runs_in_the_c_locale_whatever_the_user_locale() {
    let fx = Fx::new();
    let seen = fx.scratch.join("locale");
    hook(
        &fx,
        "pre-commit",
        &format!(
            "echo \"$LC_ALL|${{LANGUAGE-unset}}\" > '{}'",
            seen.display()
        ),
    );
    let w = GitWriter::open(&fx.repo, vi_env(&fx)).unwrap();
    let wt = fx.add_task(&w, "loc");
    fx.write_in(&wt, "a.txt", "loc\n");
    w.commit_files(&wt, &["a.txt"], "Locale").unwrap();
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), "C|unset\n");
}

/// M3: a conflict is read from the worktree state, under any locale.
#[test]
fn conflict_is_detected_from_state_under_a_non_c_locale() {
    let fx = Fx::new();
    let w = GitWriter::open(&fx.repo, vi_env(&fx)).unwrap();
    let wt = fx.add_task(&w, "vc");
    fx.write_in(&wt, "a.txt", "task\n");
    w.commit_files(&wt, &["a.txt"], "Task").unwrap();
    fx.write("a.txt", "master\n");
    fx.git(&fx.repo, &["commit", "-q", "-am", "Master"]);
    w.checkout_detach(&fx.oid(&fx.repo, "master")).unwrap();
    let err = w.merge_no_ff(&branch("vc"), "Merge").unwrap_err();
    assert!(matches!(err, WriteError::Conflict(_)), "{err:?}");
    w.merge_abort().unwrap();
}

/// M4: a daemon a hook leaves holding git's stderr does not hold the call.
#[test]
fn hook_daemon_holding_stderr_does_not_block_the_call() {
    let fx = Fx::new();
    let pid_file = fx.scratch.join("daemon.pid");
    hook(
        &fx,
        "post-commit",
        &format!(
            "setsid sh -c 'echo $$ > \"{}\"; exec sleep 30' &\nexit 0",
            pid_file.display()
        ),
    );
    let w = fx.writer();
    let wt = fx.add_task(&w, "daemon");
    fx.write_in(&wt, "a.txt", "d\n");
    let started = Instant::now();
    let res = w.commit_files(&wt, &["a.txt"], "Daemon");
    let took = started.elapsed();
    assert!(wait_until(|| pid_file.exists(), Duration::from_secs(5)));
    let pid = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .to_string();
    kill_own(&pid);
    res.unwrap();
    assert!(took < Duration::from_secs(6), "{took:?}");
}

/// M4: a hook past the wall limit is killed with git's group and the call ends on time.
#[test]
fn hung_hook_is_killed_at_the_deadline() {
    let fx = Fx::new();
    let pid_file = fx.scratch.join("hook.pid");
    hook(
        &fx,
        "pre-commit",
        &format!("echo $$ > '{}'\nexec sleep 30", pid_file.display()),
    );
    let w = GitWriter::open(
        &fx.repo,
        Options {
            timeout: Duration::from_secs(2),
            ..fx.opts()
        },
    )
    .unwrap();
    let wt = fx.add_task(&w, "hung");
    fx.write_in(&wt, "a.txt", "h\n");
    let started = Instant::now();
    let err = w.commit_files(&wt, &["a.txt"], "Hung").unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(err, WriteError::Timeout(_)), "{err:?}");
    let pid = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .to_string();
    let gone = wait_until(|| !alive(&pid), Duration::from_secs(3));
    if !gone {
        kill_own(&pid);
    }
    assert!(gone, "the hook's sleep must die with git's group");
}

/// m6: background work a hook starts on purpose keeps running after the call.
#[test]
fn hook_background_work_is_left_running() {
    let fx = Fx::new();
    let marker = fx.scratch.join("bg-done");
    hook(
        &fx,
        "post-commit",
        &format!(
            "(sleep 0.5; touch '{}') >/dev/null 2>&1 </dev/null &\nexit 0",
            marker.display()
        ),
    );
    let w = fx.writer();
    let wt = fx.add_task(&w, "bg");
    fx.write_in(&wt, "a.txt", "bg\n");
    w.commit_files(&wt, &["a.txt"], "Bg").unwrap();
    assert!(wait_until(|| marker.exists(), Duration::from_secs(5)));
}

/// m7: a HEAD switch in the main worktree during the fast-forward is reported.
#[test]
fn ff_only_reports_a_head_switch_during_the_merge() {
    let fx = Fx::new();
    let w = fx.writer();
    let merge = gated_merge(&fx, &w, "sw");
    fx.git(&fx.repo, &["branch", "feature"]);
    let flag = fx.scratch.join("switch-now");
    hook(
        &fx,
        "post-merge",
        &format!(
            "[ -e '{}' ] && git checkout -q feature\nexit 0",
            flag.display()
        ),
    );
    std::fs::write(&flag, "").unwrap();
    let err = w
        .ff_only(&MainBranch::new("master").unwrap(), &merge)
        .unwrap_err();
    assert_eq!(
        err,
        WriteError::HeadMoved {
            expected: "master".into(),
            found: "refs/heads/feature".into()
        }
    );
}

/// m5: the probe passes --pinentry-mode error to an openpgp signer.
#[test]
fn openpgp_probe_passes_pinentry_mode_error() {
    let fx = Fx::new();
    let log = fx.scratch.join("argv");
    let signer = fx.script(
        "logsigner.sh",
        &format!("printf '%s\\n' \"$@\" >> '{}'\nexit 2", log.display()),
    );
    fx.git(&fx.repo, &["config", "commit.gpgSign", "true"]);
    fx.git(
        &fx.repo,
        &["config", "gpg.program", signer.to_str().unwrap()],
    );
    let w = fx.writer();
    let wt = fx.add_task(&w, "pgp");
    fx.write_in(&wt, "a.txt", "x\n");
    assert!(matches!(
        w.commit_files(&wt, &["a.txt"], "x"),
        Err(WriteError::Signing(_))
    ));
    let argv = std::fs::read_to_string(&log).unwrap();
    assert!(argv.contains("--pinentry-mode\nerror\n"), "{argv}");
    assert!(argv.contains("--batch\n"), "{argv}");
    assert!(
        argv.contains("-bsau\nRepo Owner <owner@example.invalid>\n"),
        "{argv}"
    );
}

/// m5: an ssh key path with `~/` is expanded from HOME; a literal key is probed through a
/// temp file with -U.
#[test]
fn ssh_probe_expands_home_and_probes_literal_keys() {
    let fx = Fx::new();
    let log = fx.scratch.join("ssh-argv");
    // Logs argv and the key file content, then fails like a locked key.
    let signer = fx.script(
        "sshsigner.sh",
        &format!(
            "printf '%s\\n' \"$@\" >> '{log}'\nwhile [ $# -gt 0 ]; do [ \"$1\" = -f ] && cat \"$2\" >> '{log}'; shift; done\nexit 1",
            log = log.display()
        ),
    );
    std::fs::write(fx.home.join("id.pub"), "ssh-ed25519 AAAAFILE file\n").unwrap();
    fx.git(&fx.repo, &["config", "commit.gpgSign", "true"]);
    fx.git(&fx.repo, &["config", "gpg.format", "ssh"]);
    fx.git(
        &fx.repo,
        &["config", "gpg.ssh.program", signer.to_str().unwrap()],
    );
    fx.git(&fx.repo, &["config", "user.signingkey", "~/id.pub"]);
    let w = fx.writer();
    let wt = fx.add_task(&w, "ssh");
    fx.write_in(&wt, "a.txt", "x\n");
    assert!(matches!(
        w.commit_files(&wt, &["a.txt"], "x"),
        Err(WriteError::Signing(_))
    ));
    let argv = std::fs::read_to_string(&log).unwrap();
    let expanded = format!("-f\n{}\n", fx.home.join("id.pub").display());
    assert!(argv.contains(&expanded), "{argv}");
    assert!(argv.contains("ssh-ed25519 AAAAFILE file"), "{argv}");

    std::fs::remove_file(&log).unwrap();
    fx.git(
        &fx.repo,
        &["config", "user.signingkey", "key::ssh-ed25519 AAAALIT lit"],
    );
    assert!(matches!(
        w.commit_files(&wt, &["a.txt"], "x"),
        Err(WriteError::Signing(_))
    ));
    let argv = std::fs::read_to_string(&log).unwrap();
    assert!(argv.contains("-U\n-f\n"), "{argv}");
    assert!(argv.contains("ssh-ed25519 AAAALIT lit"), "{argv}");
}

/// m8: a bare signer name is looked up only in absolute PATH entries, never in the worktree.
#[test]
fn bare_signer_name_never_runs_from_the_worktree() {
    let fx = Fx::new();
    let marker = fx.scratch.join("planted-gpg-ran");
    fx.git(&fx.repo, &["config", "commit.gpgSign", "true"]);
    fx.git(&fx.repo, &["config", "gpg.program", "planted-gpg"]);
    let mut env = base_env(&fx.home);
    let path = std::env::var("PATH").unwrap_or_default();
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), format!(".::{path}").into()));
    let w = GitWriter::open(
        &fx.repo,
        Options {
            env: Some(env),
            ..Options::default()
        },
    )
    .unwrap();
    let wt = fx.add_task(&w, "bare");
    let planted = wt.join("planted-gpg");
    std::fs::write(
        &planted,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    fx.write_in(&wt, "a.txt", "x\n");
    let err = w.commit_files(&wt, &["a.txt"], "x").unwrap_err();
    match err {
        WriteError::Signing(why) => assert!(why.contains("not found in PATH"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(!marker.exists());
}

// ---- Quick pass (review_P2-4.md Round 1, #9 and #10) ----

/// #9: a clean merge a hook rejects is `Failed`, not `Conflict`, and the worktree is clean.
#[test]
fn merge_stopped_by_a_hook_is_failed_not_conflict() {
    let fx = Fx::new();
    let w = fx.writer();
    let wt = fx.add_task(&w, "hk");
    fx.write_in(&wt, "a.txt", "clean\n");
    w.commit_files(&wt, &["a.txt"], "Clean").unwrap();
    let master = fx.oid(&fx.repo, "master");
    w.checkout_detach(&master).unwrap();
    // The hook records that MERGE_HEAD is already written when it refuses: the state the
    // round-1 code misread as a conflict.
    let seen = fx.scratch.join("merge-head-seen");
    hook(
        &fx,
        "commit-msg",
        &format!(
            "[ -e \"$(git rev-parse --git-dir)/MERGE_HEAD\" ] && touch '{}'\necho 'no merges today' >&2\nexit 1",
            seen.display()
        ),
    );
    let err = w.merge_no_ff(&branch("hk"), "Merge").unwrap_err();
    assert!(
        seen.exists(),
        "MERGE_HEAD was present when the hook refused"
    );
    assert!(
        matches!(err, WriteError::Failed { ref cmd, .. } if cmd == "merge"),
        "{err:?}"
    );
    let integ = w.integration_path();
    assert_eq!(fx.oid(&integ, "HEAD"), master);
    assert_eq!(fx.git(&integ, &["status", "--porcelain"]), "");
    assert!(
        !fx.repo
            .join(".git/worktrees/_integration/MERGE_HEAD")
            .exists()
    );
    std::fs::remove_file(fx.repo.join(".git/hooks/commit-msg")).unwrap();
    w.merge_no_ff(&branch("hk"), "Merge").unwrap();
}

/// #9: signing that fails on the merge commit after the probe passed is `Signing`.
#[test]
fn merge_signing_failure_after_the_probe_is_signing_not_conflict() {
    // The probe (with --pinentry-mode) works; the real signing call fails, as when the agent
    // cache expires in between.
    let (fx, _) = signing_fx(
        "case \"$*\" in *--pinentry-mode*) cat >/dev/null; exit 0;; esac\ncat >/dev/null\n[ -e \"$(git rev-parse --git-dir)/MERGE_HEAD\" ] && touch \"$(git rev-parse --git-common-dir)/merge-head-seen\"\necho 'gpg: signing failed: Timeout' >&2\nexit 2",
    );
    let seen = fx.repo.join(".git/merge-head-seen");
    let w = fx.writer();
    let master = fx.oid(&fx.repo, "master");
    // The task commit is made by the test (unsigned) so only the merge signs.
    let wt = fx.task("sg");
    fx.git(
        &fx.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "team/sg",
            wt.to_str().unwrap(),
            "master",
        ],
    );
    fx.write_in(&wt, "a.txt", "sg\n");
    fx.git(
        &wt,
        &["-c", "commit.gpgSign=false", "commit", "-q", "-am", "Sg"],
    );
    w.checkout_detach(&master).unwrap();
    let err = w.merge_no_ff(&branch("sg"), "Merge").unwrap_err();
    assert!(matches!(err, WriteError::Signing(_)), "{err:?}");
    assert!(seen.exists(), "MERGE_HEAD was present when signing failed");
    let integ = w.integration_path();
    assert_eq!(fx.oid(&integ, "HEAD"), master);
    assert_eq!(fx.git(&integ, &["status", "--porcelain"]), "");
    assert!(
        !fx.repo
            .join(".git/worktrees/_integration/MERGE_HEAD")
            .exists()
    );
}

/// #10: a deleted directory or an unknown path is refused; a tracked file's deletion is
/// committed only by its own name.
#[test]
fn deleted_directory_and_unknown_paths_are_refused() {
    let fx = Fx::new();
    fx.write("old/x.txt", "x\n");
    fx.write("old/y.txt", "y\n");
    fx.git(&fx.repo, &["add", "old"]);
    fx.git(&fx.repo, &["commit", "-q", "-m", "Old dir"]);
    let w = fx.writer();
    let wt = fx.add_task(&w, "del");
    std::fs::remove_dir_all(wt.join("old")).unwrap();
    refused(w.commit_files(&wt, &["old"], "Drop old"));
    refused(w.commit_files(&wt, &["ghost.txt"], "Ghost"));
    refused(w.commit_files(&wt, &["old/x.txt", "old"], "Mixed"));
    assert_eq!(fx.git(&wt, &["diff", "--cached", "--name-only"]), "");
    w.commit_files(&wt, &["old/x.txt"], "Drop x").unwrap();
    assert_eq!(
        fx.git(&wt, &["show", "--name-status", "--format=", "HEAD"]),
        "D\told/x.txt"
    );
    assert_eq!(fx.git(&wt, &["status", "--porcelain"]), "D old/y.txt");
}

#[test]
fn reads_for_the_task_lifecycle_name_the_main_commit_and_the_changed_files() {
    let fx = Fx::new();
    let w = fx.writer();
    let master = MainBranch::new("master").unwrap();
    assert_eq!(w.branch_oid(&master).unwrap(), fx.oid(&fx.repo, "master"));
    assert!(refused(w.branch_oid(&MainBranch::new("nope").unwrap())).contains("nope"));

    let wt = fx.add_task(&w, "t");
    assert!(w.changed_files(&wt).unwrap().is_empty());
    fx.write_in(&wt, "a.txt", "a2\n");
    fx.write_in(&wt, "dir/sub/new.txt", "new\n");
    fx.write_in(&wt, "staged.txt", "s\n");
    fx.git(&wt, &["add", "staged.txt"]);
    fx.write_in(&wt, "ignored.log", "x\n");
    fx.write_in(&wt, ".gitignore", "*.log\n");
    std::fs::remove_file(wt.join("b.txt")).unwrap();
    fx.git(&wt, &["mv", "a.txt", "moved.txt"]);
    let names: Vec<String> = w
        .changed_files(&wt)
        .unwrap()
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    // Untracked files are listed one by one; a rename is a deletion plus a new file; ignored
    // files are left out.
    assert_eq!(
        names,
        [
            ".gitignore",
            "a.txt",
            "b.txt",
            "dir/sub/new.txt",
            "moved.txt",
            "staged.txt"
        ]
    );

    // Only a task worktree: the main one, the integration one and a plain folder are refused.
    refused(w.changed_files(&fx.repo));
    let plain = fx.task("plain");
    std::fs::create_dir_all(&plain).unwrap();
    refused(w.changed_files(&plain));
    refused(w.changed_files(Path::new("relative")));
}

#[test]
fn task_head_and_changed_between_read_the_branch() {
    let fx = Fx::new();
    let w = fx.writer();
    let base = fx.oid(&fx.repo, "master");
    let wt = fx.add_task(&w, "t");
    assert_eq!(
        w.task_head(&wt).unwrap(),
        ("refs/heads/team/t".to_string(), base.clone())
    );
    let (tip, files) = w.changed_between(&base, &branch("t")).unwrap();
    assert_eq!(tip, base);
    assert!(files.is_empty());
    fx.write_in(&wt, "a.txt", "a2\n");
    fx.write_in(&wt, "d/n.txt", "n\n");
    fx.git(&wt, &["add", "a.txt", "d/n.txt"]);
    fx.git(&wt, &["commit", "-q", "-m", "c1"]);
    fx.git(&wt, &["mv", "b.txt", "c.txt"]);
    fx.git(&wt, &["commit", "-q", "-m", "c2"]);
    let (tip, files) = w.changed_between(&base, &branch("t")).unwrap();
    assert_eq!(tip, fx.oid(&wt, "HEAD"));
    let names: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt", "d/n.txt"]);
    // Not an ancestor, or no such branch: refused.
    let side = fx.add_task(&w, "side");
    fx.write_in(&side, "s.txt", "s\n");
    fx.git(&side, &["add", "s.txt"]);
    fx.git(&side, &["commit", "-q", "-m", "s"]);
    let s_oid = fx.oid(&side, "HEAD");
    assert!(refused(w.changed_between(&s_oid, &branch("t"))).contains("ancestor"));
    assert!(refused(w.changed_between(&base, &branch("none"))).contains("does not exist"));
    // A worktree on a switched branch reports that branch.
    fx.git(&wt, &["switch", "-q", "-c", "team/other"]);
    assert_eq!(w.task_head(&wt).unwrap().0, "refs/heads/team/other");
    refused(w.task_head(&fx.repo));
}

#[test]
fn parents_names_both_sides_of_a_merge() {
    let fx = Fx::new();
    let w = fx.writer();
    let base = fx.oid(&fx.repo, "master");
    assert!(w.parents(&base).unwrap().is_empty());
    let wt = fx.add_task(&w, "p");
    fx.write_in(&wt, "a.txt", "a2\n");
    fx.git(&wt, &["add", "a.txt"]);
    fx.git(&wt, &["commit", "-q", "-m", "c1"]);
    let tip = fx.oid(&wt, "HEAD");
    assert_eq!(w.parents(&tip).unwrap(), vec![base.clone()]);
    w.checkout_detach(&base).unwrap();
    let merged = w.merge_no_ff(&branch("p"), "merge p").unwrap();
    assert_eq!(w.parents(&merged).unwrap(), vec![base, tip]);
    let missing = Oid::new(&"0".repeat(40)).unwrap();
    assert!(refused(w.parents(&missing)).contains("not a commit"));
}

#[test]
fn integration_status_and_restore_recover_a_dirty_integration_worktree() {
    let fx = Fx::new();
    let w = fx.writer();
    assert!(w.integration_status().unwrap().is_empty());
    let base = fx.oid(&fx.repo, "master");
    w.checkout_detach(&base).unwrap();
    let integ = w.integration_path();
    assert!(w.integration_status().unwrap().is_empty());
    // A gate rewrote a tracked file and left an untracked one; ignored output stays.
    fx.write_in(&integ, "a.txt", "rewritten\n");
    fx.write_in(&integ, "new/gen.txt", "g\n");
    fx.write_in(&fx.repo, ".git/info/exclude", "target/\n");
    fx.write_in(&integ, "target/keep", "k\n");
    let st = w.integration_status().unwrap();
    assert_eq!(st, [" M a.txt", "?? new/gen.txt"]);
    w.integration_restore(&base).unwrap();
    assert!(w.integration_status().unwrap().is_empty());
    assert!(integ.join("target/keep").exists());
    assert_eq!(fx.oid(&integ, "HEAD"), base);
    // The main worktree is never touched by it, and its own reads see local changes.
    fx.write("a.txt", "main edit\n");
    assert_eq!(w.main_changes().unwrap(), [PathBuf::from("a.txt")]);
    assert_eq!(w.main_head().unwrap().as_deref(), Some("refs/heads/master"));
    fx.git(&fx.repo, &["checkout", "-q", "--", "a.txt"]);
    fx.git(&fx.repo, &["switch", "-q", "--detach", "master"]);
    assert_eq!(w.main_head().unwrap(), None);
    // A plain folder at the integration path is refused, not cleaned.
    let fx2 = Fx::new();
    let w2 = fx2.writer();
    std::fs::create_dir_all(w2.integration_path()).unwrap();
    std::fs::write(w2.integration_path().join("x"), "x").unwrap();
    let b2 = fx2.oid(&fx2.repo, "master");
    assert!(refused(w2.integration_restore(&b2)).contains("worktree"));
    assert!(w2.integration_path().join("x").exists());
}

#[test]
fn is_ancestor_and_diff_files_read_commits() {
    let fx = Fx::new();
    let w = fx.writer();
    let base = fx.oid(&fx.repo, "master");
    let wt = fx.add_task(&w, "d");
    fx.write_in(&wt, "a.txt", "a2\n");
    fx.write_in(&wt, "z/n.txt", "n\n");
    fx.git(&wt, &["add", "a.txt", "z/n.txt"]);
    fx.git(&wt, &["commit", "-q", "-m", "c"]);
    let tip = fx.oid(&wt, "HEAD");
    assert!(w.is_ancestor(&base, &tip).unwrap());
    assert!(w.is_ancestor(&tip, &tip).unwrap());
    assert!(!w.is_ancestor(&tip, &base).unwrap());
    let names: Vec<PathBuf> = w.diff_files(&base, &tip).unwrap();
    assert_eq!(names, [PathBuf::from("a.txt"), PathBuf::from("z/n.txt")]);
    let missing = Oid::new(&"0".repeat(40)).unwrap();
    assert!(refused(w.is_ancestor(&missing, &tip)).contains("not a commit"));
}
