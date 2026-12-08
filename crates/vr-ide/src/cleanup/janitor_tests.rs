//! DC2 tests: the team janitor (AC-T12, B2, M8, m8, m11, m13, SEC-C1, SEC-C6, D127). Temp
//! dirs and temp git repos only; the process scan and the plugin cleanup are fakes unless a
//! test says otherwise.

use std::ffi::OsString;
use std::fs::FileTimes;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::cleanup::fsx;
use crate::cleanup::probe::Clock;
use crate::cleanup::procscan::InUse;
use crate::cleanup::tests::{FakeClock, FakeProbes};
use crate::cleanup::throttle::Throttle;
use crate::cleanup::{Ctx, DIR, log};
use crate::orch::watchdog::Watchdog;

// ---- fixtures -------------------------------------------------------------------------------

/// The empty home folder of a fixture's git, made by [`Fx::new`] next to the repo.
const FIXTURE_HOME: &str = "git-home";

/// Runs git for a fixture (never in a real repo of this machine) and returns its stdout. The
/// user's own git config (global, system, XDG) is never read: a setting there such as
/// `core.logAllRefUpdates=false` or `merge.ff=only` would fail a test or fake a pass.
fn git(dir: &Path, args: &[&str]) -> String {
    let home = dir
        .ancestors()
        .map(|a| a.join(FIXTURE_HOME))
        .find(|h| h.is_dir())
        .expect("git runs only inside a fixture");
    let mut cmd = std::process::Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") || k == "XDG_CONFIG_HOME" {
            cmd.env_remove(k);
        }
    }
    cmd.env("HOME", &home).env("GIT_CONFIG_GLOBAL", "/dev/null");
    let out = cmd
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
        ])
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A team repo (`.ai-dev-team/`, `.git/`) with one commit on `master` that ignores `target*`.
struct Fx {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    repo: PathBuf,
    state: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let repo = base.join("repo");
        std::fs::create_dir_all(base.join(FIXTURE_HOME)).unwrap();
        std::fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
        git(&repo, &["init", "-q", "-b", "master"]);
        std::fs::write(repo.join(".gitignore"), "target*/\n").unwrap();
        std::fs::write(repo.join(".ai-dev-team/workspace/board.md"), "# board\n").unwrap();
        std::fs::write(repo.join("README"), "hello\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        let state = base.join("state").join(DIR);
        fsx::ensure_state_dir(&state).unwrap();
        Fx {
            _tmp: tmp,
            base,
            repo,
            state,
        }
    }

    /// A worktree `.claude/worktrees/<name>` on a new branch `team/<name>` with `commits`
    /// commits of its own.
    fn worktree(&self, name: &str, commits: usize) -> PathBuf {
        self.worktree_on(name, &format!("team/{name}"), commits)
    }

    /// A worktree `.claude/worktrees/<name>` on a new branch `branch`.
    fn worktree_on(&self, name: &str, branch: &str, commits: usize) -> PathBuf {
        let wt = self.repo.join(".claude/worktrees").join(name);
        git(
            &self.repo,
            &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()],
        );
        for i in 0..commits {
            commit_in(&wt, &format!("{name}-{i}.txt"));
        }
        wt
    }

    fn merge(&self, name: &str) {
        self.merge_ref(&format!("team/{name}"));
    }

    fn merge_ref(&self, what: &str) {
        git(&self.repo, &["merge", "-q", "--no-ff", "--no-edit", what]);
    }

    /// Moves master on by one commit (so a zero-commit branch is an ancestor of it).
    fn master_commit(&self) {
        std::fs::write(self.repo.join("more.txt"), "more\n").unwrap();
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-q", "-m", "more"]);
    }

    fn qa(&self, task: &str) -> PathBuf {
        let d = self.repo.join(QA).join(task);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The git admin folder of worktree `name`.
    fn admin(&self, name: &str) -> PathBuf {
        self.repo.join(".git/worktrees").join(name)
    }

    /// The worktree, its admin folder and everything below both, 3 h old.
    fn age_worktree(&self, name: &str) {
        age(&self.repo.join(".claude/worktrees").join(name));
        age(&self.admin(name));
    }

    fn listed(&self) -> String {
        git(&self.repo, &["worktree", "list", "--porcelain"])
    }
}

/// Adds the file `file` in `wt` and commits it; returns the new commit.
fn commit_in(wt: &Path, file: &str) -> String {
    std::fs::write(wt.join(file), format!("{file}\n")).unwrap();
    git(wt, &["add", "-A"]);
    git(wt, &["commit", "-q", "-m", file]);
    git(wt, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// `n` files of `size` bytes below `dir` (created).
fn fill(dir: &Path, n: usize, size: usize) {
    std::fs::create_dir_all(dir.join("debug/deps")).unwrap();
    let data = vec![7u8; size];
    for i in 0..n {
        std::fs::write(dir.join("debug/deps").join(format!("f{i}")), &data).unwrap();
    }
}

fn set_mtime(p: &Path, t: SystemTime) {
    let meta = std::fs::symlink_metadata(p).unwrap();
    if meta.file_type().is_symlink() {
        return;
    }
    let f = std::fs::File::open(p).unwrap();
    f.set_times(FileTimes::new().set_modified(t)).unwrap();
}

/// Everything below `root` (and `root`) gets an mtime 3 h ago; links are left alone.
fn age(root: &Path) {
    let t = SystemTime::now() - Duration::from_secs(3 * 3600);
    let mut stack = vec![root.to_path_buf()];
    let mut dirs = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                stack.push(e.path());
            } else {
                set_mtime(&e.path(), t);
            }
        }
        dirs.push(d);
    }
    // Folders last: setting a file's time does not touch its folder, but be plain about it.
    for d in dirs.iter().rev() {
        set_mtime(d, t);
    }
}

fn ino(p: &Path) -> u64 {
    std::fs::symlink_metadata(p).unwrap().ino()
}

struct Run {
    ctx: Ctx,
    probes: Arc<FakeProbes>,
    clock: Arc<FakeClock>,
}

impl Run {
    fn new(fx: &Fx, roots: Vec<PathBuf>) -> Run {
        let clock = FakeClock::new();
        let probes = Arc::new(FakeProbes::default());
        let ctx = Ctx {
            dir: fx.state.clone(),
            clock: clock.clone(),
            probes: probes.clone(),
            input: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            last_input: None,
            settings: vr_config::CleanupSettings::default(),
            floor: 20 << 30,
            roots,
            dog: Watchdog::new(),
            recheck: false,
        };
        Run { ctx, probes, clock }
    }

    fn free(&self, bytes: u64) {
        *self.probes.free.lock().unwrap() = Some(bytes);
    }

    /// One janitor body run with `in_use` as the process scan; returns what it did and the log.
    fn pass(&self, in_use: InUse) -> (Done, String) {
        let scan = move || in_use.clone();
        let open = || self.ctx.open_roots();
        let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
        self.pass_env(&Env {
            in_use: &scan,
            open_roots: &open,
            plugin_tmp: &tmp,
        })
    }

    /// One janitor body run on `env`.
    fn pass_env(&self, env: &Env) -> (Done, String) {
        self.pass_box(env, crate::cleanup::JANITOR_BOX)
    }

    /// One janitor body run on `env` within a box of `within`.
    fn pass_box(&self, env: &Env, within: Duration) -> (Done, String) {
        let deadline = self.clock.now() + within;
        let mut th = Throttle::with_baseline(
            self.clock.clone(),
            self.probes.clone(),
            Arc::clone(&self.ctx.input),
            Arc::clone(&self.ctx.stop),
            deadline,
            crate::cleanup::probe::Psi::default(),
        );
        let now = 1_800_000_000;
        let mut log = log::Log::open(&self.ctx.dir, now, 0).unwrap();
        let done = run_with(&self.ctx, &mut th, &mut log, env);
        let text = std::fs::read_to_string(log.path()).unwrap();
        (done, text)
    }
}

fn free_of_processes() -> InUse {
    InUse {
        complete: true,
        ..InUse::default()
    }
}

fn using(p: &Path) -> InUse {
    InUse {
        complete: true,
        paths: vec![p.to_path_buf()],
        ..InUse::default()
    }
}

// ---- AC-T12 ---------------------------------------------------------------------------------

#[test]
fn ac_t12_one_pass_removes_the_merged_target_and_the_old_qa_target_and_keeps_the_rest() {
    let fx = Fx::new();
    // A merged worktree with a target.
    let a = fx.worktree("a", 1);
    fill(&a.join("target-a"), 64, 64 << 10);
    fx.merge("a");
    fx.age_worktree("a");
    // A dirty, never merged worktree with a target.
    let b = fx.worktree("b", 1);
    fill(&b.join("target-b"), 4, 1024);
    std::fs::write(b.join("b-0.txt"), "dirty\n").unwrap();
    fx.age_worktree("b");
    // A QA target older than 2 h.
    let qa = fx.qa("T1").join("target-qc");
    fill(&qa, 8, 4096);
    age(&qa);

    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());

    assert!(!a.join("target-a").exists(), "merged target removed\n{log}");
    assert!(!a.exists(), "the merged, clean worktree removed\n{log}");
    assert!(!fx.listed().contains("worktrees/a"), "git forgot it too");
    assert!(!qa.exists(), "old QA target removed\n{log}");
    assert!(
        b.join("target-b/debug/deps/f0").exists(),
        "dirty worktree's target kept"
    );
    assert_eq!(
        std::fs::read_to_string(b.join("b-0.txt")).unwrap(),
        "dirty\n"
    );
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
    assert!(done.freed >= 64 * (64 << 10), "{done:?}");
    assert_eq!(done.left, 0, "{done:?}\n{log}");
    assert!(log.contains("removed") && log.contains("target-a"), "{log}");
    assert!(log.contains("target-qc"), "{log}");
    assert!(log.contains("not merged"), "{log}");
    // Nothing of the removed items is waiting in the trash list.
    assert!(fsx::trash_read(&fx.state).unwrap().is_empty());
}

#[test]
fn a_target_with_a_running_process_inside_is_kept() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 2, 10);
    fx.merge("a");
    fx.age_worktree("a");
    let qa = fx.qa("T1").join("target");
    fill(&qa, 2, 10);
    age(&qa);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let both = InUse {
        complete: true,
        paths: vec![a.join("target/debug"), qa.join("debug/deps/f0")],
        ..InUse::default()
    };
    let (done, log) = run.pass(both);
    assert!(a.join("target/debug/deps/f0").exists(), "{log}");
    assert!(a.exists());
    assert!(qa.join("debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    // An incomplete scan keeps everything.
    let (done, log) = run.pass(InUse::default());
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    assert!(log.contains("process scan"), "{log}");
    assert!(a.join("target").exists() && qa.exists());
    // No process: all three go.
    let (done, log) = run.pass(free_of_processes());
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
    let _ = using;
}

#[test]
fn below_the_floor_the_young_qa_target_goes_too() {
    let fx = Fx::new();
    let young = fx.qa("T2").join("merge").join("target-m");
    fill(&young, 3, 100);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(young.exists(), "young and above the floor: kept\n{log}");
    assert_eq!(done.removed, 0);
    run.free(1 << 30);
    let (done, log) = run.pass(free_of_processes());
    assert!(!young.exists(), "below the floor: removed\n{log}");
    assert_eq!(done.removed, 1);
}

#[test]
fn qa_targets_are_only_target_folders_of_task_qc_and_merge_folders() {
    let fx = Fx::new();
    let task = fx.qa("T3");
    for p in ["target", "target-x", "qc/target", "merge/target-y"] {
        fill(&task.join(p), 1, 10);
    }
    for p in ["targets", "logs", "deep/target", "qc/x/target"] {
        fill(&task.join(p), 1, 10);
    }
    std::fs::write(task.join("target-file"), "x").unwrap();
    age(&task);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert_eq!(done.removed, 4, "{log}");
    for p in [
        "targets",
        "logs",
        "deep/target",
        "qc/x/target",
        "target-file",
    ] {
        assert!(task.join(p).exists(), "{p} kept\n{log}");
    }
}

// ---- B2 / M8 / m8 ---------------------------------------------------------------------------

#[test]
fn a_zero_commit_worktree_is_kept_although_master_contains_its_tip() {
    let fx = Fx::new();
    let z = fx.worktree("z", 0);
    fill(&z.join("target"), 2, 10);
    fx.master_commit();
    fx.age_worktree("z");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(z.join("target/debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
    assert!(log.contains("no commit"), "{log}");
}

#[test]
fn a_never_merged_worktree_with_commits_is_kept() {
    let fx = Fx::new();
    let n = fx.worktree("n", 2);
    fill(&n.join("target-n"), 2, 10);
    fx.age_worktree("n");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(n.join("target-n/debug/deps/f0").exists(), "{log}");
    assert!(n.join("n-1.txt").exists());
    assert_eq!(done.removed, 0, "{log}");
}

#[test]
fn a_merged_worktree_changed_within_2_h_is_kept_but_a_fresh_target_does_not_count() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 2, 10);
    fx.merge("a");
    fx.age_worktree("a");
    std::fs::write(a.join("a-0.txt"), "1\n").unwrap();
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(
        a.join("target/debug/deps/f0").exists(),
        "a source changed now: kept\n{log}"
    );
    assert_eq!(done.removed, 0);
    assert!(log.contains("changed within 2 h"), "{log}");

    // The index of the worktree's git admin folder counts too.
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    fx.age_worktree("a");
    set_mtime(&fx.admin("a").join("index"), SystemTime::now());
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.exists(), "{log}");
    assert_eq!(done.removed, 0);

    // A fresh target and a fresh QA folder inside the worktree do not count (M8).
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    std::fs::create_dir_all(a.join(QA).join("T9")).unwrap();
    fx.age_worktree("a");
    fill(&a.join("target-new"), 2, 10);
    std::fs::write(a.join(QA).join("T9/log.txt"), "x").unwrap();
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.join("target-new").exists(), "{log}");
    assert!(
        a.exists(),
        "the untracked QA file keeps the worktree itself (m8)\n{log}"
    );
    assert_eq!(done.removed, 1, "{log}");
}

#[test]
fn a_merged_worktree_with_a_target_of_more_than_20k_files_is_cleaned() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), QUIET_BUDGET + 100, 0);
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.exists(), "{log}");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
}

#[test]
fn a_worktree_with_more_than_20k_source_entries_counts_as_changed() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    fill(&a.join("gen"), QUIET_BUDGET + 10, 0);
    fill(&a.join("target"), 1, 10);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
}

#[test]
fn a_merged_worktree_with_untracked_files_loses_only_its_target() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 2, 10);
    std::fs::write(a.join("notes.txt"), "mine\n").unwrap();
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.join("target").exists(), "{log}");
    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        "mine\n"
    );
    assert_eq!(done.removed, 1, "{log}");
}

#[test]
fn a_detached_worktree_is_never_the_teams_even_with_a_merged_commit_made_in_it() {
    let fx = Fx::new();
    let d = fx.repo.join(".claude/worktrees/d");
    git(
        &fx.repo,
        &["worktree", "add", "-q", "--detach", d.to_str().unwrap()],
    );
    fill(&d.join("target"), 1, 10);
    let tip = commit_in(&d, "d.txt");
    fx.merge_ref(&tip);
    fx.age_worktree("d");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(d.join("target/debug/deps/f0").exists(), "{log}");
    assert!(d.join("d.txt").exists());
    assert_eq!(done.removed, 0, "{log}");
    assert!(log.contains("detached, not on a team/ branch"), "{log}");
}

/// D157: Claude Code's own worktrees (`worktree-*`, `worktree-agent-*`) and any other branch
/// are the user's, even merged, quiet and clean under `.claude/worktrees/`.
#[test]
fn only_a_worktree_on_a_team_branch_is_team_output() {
    let fx = Fx::new();
    let mut user = Vec::new();
    for (name, branch) in [
        ("feat", "worktree-feat"),
        ("agent-ac23", "worktree-agent-ac23"),
        ("other", "feature/other"),
        ("teamish", "teamwork/x"),
    ] {
        let wt = fx.worktree_on(name, branch, 1);
        fill(&wt.join("target"), 1, 10);
        fx.merge_ref(branch);
        user.push(wt);
    }
    let t = fx.worktree("t", 1);
    fill(&t.join("target"), 1, 10);
    fx.merge("t");
    for name in ["feat", "agent-ac23", "other", "teamish", "t"] {
        fx.age_worktree(name);
    }
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    for wt in &user {
        assert!(wt.join("target/debug/deps/f0").exists(), "{wt:?}\n{log}");
    }
    assert!(!t.exists(), "the team worktree goes\n{log}");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
    assert_eq!(log.matches("not on a team/ branch").count(), 4, "{log}");
}

// ---- the HEAD log (blocker 1) ---------------------------------------------------------------

/// A commit made while detached inside a team worktree, then a switch back to the merged
/// branch: only the worktree's own HEAD log still reaches that commit, so it stays.
#[test]
fn a_commit_left_behind_by_a_detached_head_keeps_the_worktree() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    git(&a, &["switch", "-q", "--detach"]);
    let lost = commit_in(&a, "detached.txt");
    git(&a, &["switch", "-q", "team/a"]);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.exists(), "{log}");
    assert!(a.join("target/debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    assert!(
        log.contains("names a commit no branch or tag holds"),
        "{log}"
    );
    // The commit is still there to be found.
    assert_eq!(git(&a, &["cat-file", "-t", &lost]).trim(), "commit");
}

/// The same, with the left-behind commit then merged: every commit of the HEAD log is held,
/// so the worktree goes.
#[test]
fn a_worktree_whose_head_log_commits_are_all_held_is_removed() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    git(&a, &["switch", "-q", "--detach"]);
    let side = commit_in(&a, "detached.txt");
    git(&a, &["switch", "-q", "team/a"]);
    fx.merge("a");
    fx.merge_ref(&side);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.exists(), "{log}");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
}

/// A tag holds a commit as well as a branch does.
#[test]
fn a_left_behind_commit_held_by_a_tag_does_not_keep_the_worktree() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    git(&a, &["switch", "-q", "--detach"]);
    let side = commit_in(&a, "detached.txt");
    git(&a, &["switch", "-q", "team/a"]);
    git(&fx.repo, &["tag", "keep", &side]);
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.exists(), "{log}");
    assert_eq!(done.removed, 1, "{done:?}\n{log}");
}

/// A HEAD log the janitor cannot read proves nothing: the worktree stays.
#[test]
fn a_worktree_without_a_head_log_is_kept() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    std::fs::remove_file(fx.admin("a").join("logs/HEAD")).unwrap();
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
}

/// A branch only fast-forwarded (no commit made on it) holds no work of its own.
#[test]
fn a_branch_only_fast_forwarded_is_not_own_work() {
    let fx = Fx::new();
    let f = fx.worktree("f", 0);
    fill(&f.join("target"), 1, 10);
    fx.master_commit();
    git(&f, &["merge", "-q", "--ff-only", "master"]);
    fx.age_worktree("f");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(f.join("target/debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
    assert!(log.contains("no commit made on its branch"), "{log}");
}

/// The three git facts the janitor's rules rest on, checked against the git of this machine.
#[test]
fn git_behaves_as_the_janitor_expects() {
    let fx = Fx::new();
    // 1. `worktree add -b` starts the branch reflog with "branch: Created from".
    fx.worktree("a", 0);
    let reflog = git(
        &fx.repo,
        &[
            "reflog",
            "show",
            "--format=%H%x09%gs",
            "refs/heads/team/a",
            "--",
        ],
    );
    let oldest = reflog.lines().last().unwrap_or_default();
    assert!(
        oldest
            .split_once('\t')
            .is_some_and(|(_, s)| s.starts_with("branch: Created from")),
        "{reflog}"
    );
    // 2. `worktree list` names the repo itself first, with the canonical path, also from a
    //    linked worktree.
    let from_wt = git(
        &fx.repo.join(".claude/worktrees/a"),
        &["worktree", "list", "--porcelain", "-z"],
    );
    let first = parse_worktrees(from_wt.as_bytes());
    assert_eq!(first.first().map(|w| w.path.clone()), Some(fx.repo.clone()));
    // 3. A commit made while detached in a linked worktree is named by that worktree's own
    //    HEAD log (in the admin folder) and stays there after a switch back.
    let a = fx.repo.join(".claude/worktrees/a");
    git(&a, &["switch", "-q", "--detach"]);
    let side = commit_in(&a, "side.txt");
    git(&a, &["switch", "-q", "team/a"]);
    assert!(head_log_commits(&fx.admin("a")).unwrap().contains(&side));
    // 4. A commit on a branch shows in the branch's reflog with a subject starting "commit".
    commit_in(&a, "own.txt");
    let reflog = git(
        &fx.repo,
        &["reflog", "show", "--format=%gs", "refs/heads/team/a", "--"],
    );
    assert!(
        reflog.lines().next().unwrap().starts_with("commit"),
        "{reflog}"
    );
}

#[test]
fn an_expired_reflog_keeps_the_worktree() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    git(&fx.repo, &["reflog", "expire", "--expire=now", "--all"]);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done.removed, 0);
    assert!(log.contains("reflog"), "{log}");
}

#[test]
fn a_detached_head_in_the_main_worktree_keeps_every_worktree() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    git(&fx.repo, &["switch", "-q", "--detach", "HEAD"]);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done.removed, 0);
    assert_eq!(log.matches("detached").count(), 1, "logged once\n{log}");
}

#[test]
fn a_worktree_open_in_a_window_is_kept() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone(), a.join("src")]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
}

#[test]
fn a_repo_without_the_team_folder_is_not_looked_at() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    fx.age_worktree("a");
    let qa = fx.qa("T1").join("target");
    fill(&qa, 1, 10);
    age(&qa);
    std::fs::rename(fx.repo.join(".ai-dev-team"), fx.base.join("moved")).unwrap();
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done, Done::default());
}

// ---- foreign uid (DC1 QC notes) -------------------------------------------------------------

#[test]
fn a_target_of_another_user_is_left_and_never_moved() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    fx.age_worktree("a");
    fsx::seam::fake_owner(ino(&a.join("target")), fsx::euid() + 1);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    fsx::seam::clear();
    assert!(a.join("target/debug/deps/f0").exists(), "{log}");
    assert!(a.exists(), "its worktree stays as well");
    assert_eq!(done.left, 1, "{done:?}\n{log}");
    assert_eq!(done.removed, 0);
    assert!(log.contains("another user"), "{log}");
    assert!(
        fsx::trash_read(&fx.state).unwrap().is_empty(),
        "never listed"
    );
}

#[test]
fn a_target_holding_a_file_of_another_user_is_left_whole() {
    let fx = Fx::new();
    let qa = fx.qa("T1").join("target");
    fill(&qa, 3, 10);
    age(&qa);
    fsx::seam::fake_owner(ino(&qa.join("debug/deps/f1")), fsx::euid() + 1);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    fsx::seam::clear();
    for f in ["f0", "f1", "f2"] {
        assert!(qa.join("debug/deps").join(f).exists(), "{f}\n{log}");
    }
    assert_eq!(done.left, 1, "{log}");
    assert!(log.contains("another user"), "{log}");
}

#[test]
fn drain_leaves_a_file_of_another_user_and_reports_the_folder_left() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    fsx::ensure_state_dir(&state).unwrap();
    let item = dir.path().join("target");
    fill(&item, 3, 10);
    let foreign = item.join("debug/deps/f1");
    fsx::seam::fake_owner(ino(&foreign), fsx::euid() + 1);
    let e = fsx::Expect::of(&item).unwrap();
    let aside = fsx::aside(&state, dir.path(), std::ffi::OsStr::new("target"), e).unwrap();
    let d = fsx::drain(&aside, e.dev, e.ino, &mut crate::cleanup::throttle::Unpaced);
    fsx::seam::clear();
    assert!(
        matches!(&d, fsx::Drained::Failed { why, .. } if why.contains("another user")),
        "{d:?}"
    );
    assert!(
        aside.join("debug/deps/f1").exists(),
        "the foreign file stays"
    );
}

#[test]
fn a_worktree_holding_a_file_of_another_user_is_kept() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    fx.age_worktree("a");
    // A tracked, unchanged file: `git status` is clean, `worktree remove` would unlink it.
    fsx::seam::fake_owner(ino(&a.join("a-0.txt")), fsx::euid() + 1);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    fsx::seam::clear();
    assert!(a.join("a-0.txt").exists(), "{log}");
    assert!(a.join("target/debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    assert!(log.contains("files of another user"), "{log}");
}

// ---- fresh process and window checks (major 2) ----------------------------------------------

/// Two merged worktrees `a` and `b` with targets, quiet for 3 h.
fn two_merged(fx: &Fx) -> (PathBuf, PathBuf) {
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 2, 10);
    fx.merge("a");
    let b = fx.worktree("b", 1);
    fill(&b.join("target"), 2, 10);
    fx.merge("b");
    fx.age_worktree("a");
    fx.age_worktree("b");
    (a, b)
}

fn open_with(run: &Run, extra: Option<PathBuf>) -> OpenRoots {
    let mut o = run.ctx.open_roots();
    if let Some(e) = extra {
        o.add(&e);
    }
    o
}

#[test]
fn a_build_started_in_a_second_worktree_while_the_first_is_cleaned_keeps_it() {
    let fx = Fx::new();
    let (a, b) = two_merged(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    // The build starts once `a`'s target is gone.
    let scan = || {
        if a.join("target").exists() {
            free_of_processes()
        } else {
            using(&b.join("target/debug"))
        }
    };
    let open = || open_with(&run, None);
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(!a.exists(), "{log}");
    assert!(b.join("target/debug/deps/f0").exists(), "{log}");
    assert!(b.exists(), "{log}");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
}

#[test]
fn a_process_started_between_the_targets_and_the_worktree_removal_keeps_the_worktree() {
    let fx = Fx::new();
    let (a, b) = two_merged(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    // A shell starts in `b` once `a` itself is gone: both targets went before.
    let scan = || {
        if a.exists() {
            free_of_processes()
        } else {
            using(&b)
        }
    };
    let open = || open_with(&run, None);
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(!a.exists(), "{log}");
    assert!(!b.join("target").exists(), "{log}");
    assert!(b.join("b-0.txt").exists(), "the worktree stays\n{log}");
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
    assert!(log.contains("in use by a running process"), "{log}");
}

#[test]
fn a_window_opened_mid_pass_on_a_second_worktree_keeps_it() {
    let fx = Fx::new();
    let (a, b) = two_merged(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let scan = free_of_processes;
    // A window opens on `b` once `a`'s target is gone.
    let open = || {
        let late = (!a.join("target").exists()).then(|| b.join("src"));
        open_with(&run, late)
    };
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(!a.exists(), "{log}");
    assert!(b.join("target/debug/deps/f0").exists(), "{log}");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");

    // The same window opening between the targets and the worktree removal.
    let fx = Fx::new();
    let (a, b) = two_merged(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let open = || {
        let late = (!a.exists()).then(|| b.join("src"));
        open_with(&run, late)
    };
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(!a.exists(), "{log}");
    assert!(b.join("b-0.txt").exists(), "{log}");
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
    assert!(log.contains("open in a vr-ide window"), "{log}");
}

#[test]
fn an_unreadable_window_list_keeps_everything() {
    let fx = Fx::new();
    let (a, b) = two_merged(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let scan = free_of_processes;
    let open = || OpenRoots::default();
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(
        a.join("target").exists() && b.join("target").exists(),
        "{log}"
    );
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
}

// ---- (c) plugin leftovers (minor 4) ---------------------------------------------------------

/// `<state>/team` with an old copy, a clone of a dead process, one of this process and a name
/// the team's cleanup never touches; returns the team folder.
fn team_leftovers(fx: &Fx) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let state = fx.state.parent().unwrap();
    std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let team = state.join(team::TEAM_DIR);
    std::fs::create_dir(&team).unwrap();
    std::fs::set_permissions(&team, std::fs::Permissions::from_mode(0o700)).unwrap();
    let copy = team.join("0123456789abcdef");
    fill(&copy, 3, 100);
    // Copies are read-only.
    std::fs::set_permissions(copy.join("debug"), std::fs::Permissions::from_mode(0o500)).unwrap();
    fill(&team.join(".tmp-999999999-x"), 1, 100);
    fill(&team.join(format!(".tmp-{}-y", std::process::id())), 1, 10);
    fill(&team.join("src"), 1, 10);
    team
}

fn real_team_cleanup(state: &Path, go: &dyn Fn(Duration) -> bool, remove: &mut RemoveOne) {
    let running = || team::RunningDirs {
        values: Vec::new(),
        complete: true,
    };
    team::cleanup_by(
        state,
        Box::new(running),
        team::now_secs(),
        &team::pid_alive,
        go,
        remove,
    );
}

#[test]
fn plugin_leftovers_are_moved_aside_under_the_lock_and_drained_after_it() {
    let fx = Fx::new();
    let team_dir = team_leftovers(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let scan = free_of_processes;
    let open = || run.ctx.open_roots();
    let lock_free_after = std::cell::Cell::new(None);
    let tmp = |s: &Path, go: &dyn Fn(Duration) -> bool, remove: &mut RemoveOne| {
        real_team_cleanup(s, go, remove);
        // Right after the team's cleanup returns, before any drain, a launch gets the lock.
        let fd = rustix::fs::open(
            &team_dir,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY,
            rustix::fs::Mode::empty(),
        )
        .unwrap();
        let aside_left = std::fs::read_dir(&team_dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".vr-ide-trash"));
        let shared = team::TeamLock::shared(rustix::fd::AsFd::as_fd(&fd), &team_dir).is_ok();
        lock_free_after.set(Some((shared, aside_left)));
    };
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert_eq!(lock_free_after.get(), Some((true, true)), "{log}");
    assert!(!team_dir.join("0123456789abcdef").exists(), "{log}");
    assert!(!team_dir.join(".tmp-999999999-x").exists(), "{log}");
    assert!(team_dir.join("src/debug/deps/f0").exists(), "{log}");
    assert!(
        team_dir
            .join(format!(".tmp-{}-y", std::process::id()))
            .exists()
    );
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
    assert!(done.freed >= 400, "{done:?}");
    assert_eq!(done.left, 0, "{done:?}\n{log}");
    // Plan line first, for each leftover.
    let plan = log.find("remove plugin leftover").expect(&log);
    let removed = log.find("janitor: removed ").expect(&log);
    assert!(plan < removed, "{log}");
    assert!(fsx::trash_read(&fx.state).unwrap().is_empty(), "{log}");
    let only_trash = std::fs::read_dir(&team_dir)
        .unwrap()
        .flatten()
        .all(|e| !e.file_name().to_string_lossy().starts_with(".vr-ide-trash"));
    assert!(only_trash, "every aside folder drained\n{log}");
}

#[test]
fn plugin_leftovers_wait_when_the_pass_has_less_than_3_s_or_the_lock_was_held_too_long() {
    let fx = Fx::new();
    let team_dir = team_leftovers(&fx);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let scan = free_of_processes;
    let open = || run.ctx.open_roots();
    let tmp = |s: &Path, go: &dyn Fn(Duration) -> bool, remove: &mut RemoveOne| {
        real_team_cleanup(s, go, remove)
    };
    let env = Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    };
    let (done, log) = run.pass_box(&env, Duration::from_secs(2));
    assert!(team_dir.join("0123456789abcdef").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
    assert!(log.contains("less than 3 s"), "{log}");

    // The team's cleanup stops removing once `go` says no (lock held too long, or stop): the
    // first removal outlasts the hold, so the second leftover is kept for the next pass.
    let mut calls = 0;
    let mut remove = |_: rustix::fd::BorrowedFd, _: &Path, _: &str| {
        calls += 1;
        std::thread::sleep(team::ASIDE_HOLD + Duration::from_millis(50));
        true
    };
    let cleaned = team::cleanup_by(
        fx.state.parent().unwrap(),
        Box::new(|| team::RunningDirs {
            values: Vec::new(),
            complete: true,
        }),
        team::now_secs(),
        &team::pid_alive,
        &|held| held < team::ASIDE_HOLD,
        &mut remove,
    );
    assert_eq!(calls, 1, "the cutoff stops the second removal");
    assert_eq!(cleaned.removed.len(), 1);
    // This process's own `.tmp-` clone is always kept; the other kept name is the cut-off one.
    assert_eq!(cleaned.kept.len(), 2);
}

// ---- the notice (minor 3) -------------------------------------------------------------------

#[test]
fn the_notice_never_reads_freed_0_b_and_counts_items_properly() {
    use crate::i18n::{Lang, tf};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(dir.path());
    let mut shown = |d: Done| {
        app.cleanup.notice = Some(d);
        assert!(crate::cleanup::show_notice(&mut app));
        app.notices.back().unwrap().text.clone()
    };
    let one_empty = shown(Done {
        removed: 1,
        ..Done::default()
    });
    assert!(!one_empty.contains("0 B"), "{one_empty}");
    assert!(one_empty.contains("(1 item removed)"), "{one_empty}");
    let three = shown(Done {
        freed: 2048,
        removed: 3,
        ..Done::default()
    });
    assert!(three.contains("freed 2.0 KiB"), "{three}");
    assert!(three.contains("(3 items removed)"), "{three}");
    assert_eq!(tf(Lang::Vi, "cleanup.janitor_items_one", &[]), "1 mục");
    let vi = tf(
        Lang::Vi,
        "cleanup.janitor_removed",
        &[("items", &"1 mục"), ("log", &"/l")],
    );
    assert!(!vi.contains("0 B") && vi.contains("(1 mục)"), "{vi}");
    assert_eq!(vi.matches("đã xoá").count(), 1, "{vi}");
}

// ---- never a user folder (D127, SEC-C1, SEC-C6) ---------------------------------------------

#[test]
fn user_folders_are_never_touched() {
    let fx = Fx::new();
    // The main worktree's own target (the user's build).
    fill(&fx.repo.join("target"), 1, 10);
    age(&fx.repo.join("target"));
    // A merged worktree outside `.claude/worktrees/`.
    let out = fx.base.join("outside");
    git(
        &fx.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "team/out",
            out.to_str().unwrap(),
        ],
    );
    std::fs::write(out.join("o.txt"), "o\n").unwrap();
    git(&out, &["add", "-A"]);
    git(&out, &["commit", "-q", "-m", "o"]);
    fx.merge("out");
    fill(&out.join("target"), 1, 10);
    age(&out);
    age(&fx.admin("outside"));
    // A merged worktree whose target is a link to the user's folder.
    let user = fx.base.join("user-data");
    fill(&user, 2, 10);
    let a = fx.worktree("a", 1);
    symlink(&user, a.join("target")).unwrap();
    fx.merge("a");
    fx.age_worktree("a");
    // A QA folder that is a link to the user's folder.
    let user_qa = fx.base.join("user-qa");
    fill(&user_qa.join("T1/target"), 1, 10);
    age(&user_qa);
    std::fs::create_dir_all(fx.repo.join(QA).parent().unwrap()).unwrap();
    symlink(&user_qa, fx.repo.join(QA)).unwrap();
    // A plain project of the user next to the repo, also open in the window.
    let mine = fx.base.join("mine");
    fill(&mine.join("target"), 1, 10);
    age(&mine);

    let run = Run::new(&fx, vec![fx.repo.clone(), mine.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(fx.repo.join("target/debug/deps/f0").exists(), "{log}");
    assert!(out.join("target/debug/deps/f0").exists(), "{log}");
    assert!(out.join("o.txt").exists());
    assert!(user.join("debug/deps/f1").exists(), "{log}");
    assert!(user_qa.join("T1/target/debug/deps/f0").exists(), "{log}");
    assert!(mine.join("target/debug/deps/f0").exists(), "{log}");
    // The linked-target worktree itself: the link is not a target, so `status --ignored`
    // lists it and the worktree stays; nothing behind the link is touched.
    assert!(a.exists(), "{log}");
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    assert!(log.contains("not under"), "{log}");
}

#[test]
fn a_hostile_gitdir_naming_a_home_folder_is_never_a_worktree() {
    let fx = Fx::new();
    fx.worktree("a", 1);
    fx.merge("a");
    // The admin folder now claims the user's home folder is the worktree.
    let home = fx.base.join("home");
    fill(&home.join("target"), 1, 10);
    std::fs::write(
        home.join(".git"),
        format!("gitdir: {}\n", fx.admin("a").display()),
    )
    .unwrap();
    std::fs::write(
        fx.admin("a").join("gitdir"),
        format!("{}\n", home.join(".git").display()),
    )
    .unwrap();
    age(&home);
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(home.join("target/debug/deps/f0").exists(), "{log}");
    assert!(home.join(".git").exists());
    assert_eq!(done.removed, 0, "{log}");
}

/// Copies the folder `from` (files and folders only) to `to`.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

/// SEC-C6: the `.git` file names a full copy of the admin folder outside `.git/worktrees/`,
/// one git itself still works with; the janitor trusts only the real admin folders.
#[test]
fn a_gitdir_outside_the_admin_folders_keeps_the_worktree() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    let other = fx.repo.join(".git/elsewhere/a");
    copy_dir(&fx.admin("a"), &other);
    std::fs::write(a.join(".git"), format!("gitdir: {}\n", other.display())).unwrap();
    assert_eq!(git(&a, &["status", "--porcelain"]), "", "git accepts it");
    fx.age_worktree("a");
    age(&other);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target/debug/deps/f0").exists(), "{log}");
    assert!(a.exists(), "{log}");
    assert_eq!(done.removed, 0, "{done:?}\n{log}");
    assert!(log.contains("is not in"), "{log}");
}

#[test]
fn a_worktree_whose_git_file_points_out_of_the_repo_is_kept() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 1, 10);
    fx.merge("a");
    let elsewhere = fx.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(a.join(".git"), format!("gitdir: {}\n", elsewhere.display())).unwrap();
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(a.join("target").exists(), "{log}");
    assert_eq!(done.removed, 0, "{log}");
}

// ---- pieces ---------------------------------------------------------------------------------

#[test]
fn worktree_list_porcelain_is_parsed_with_odd_paths() {
    let out = b"worktree /r\0HEAD 1111111111111111111111111111111111111111\0branch refs/heads/master\0\0\
worktree /r/.claude/worktrees/a b\nc\0HEAD 2222222222222222222222222222222222222222\0detached\0locked why\0\0\
worktree /r/.claude/worktrees/p\0HEAD 3333333333333333333333333333333333333333\0branch refs/heads/team/p\0prunable gitdir file points to non-existent location\0\0";
    let v = parse_worktrees(out);
    assert_eq!(v.len(), 3);
    assert_eq!(v[0].path, PathBuf::from("/r"));
    assert_eq!(v[0].branch.as_deref(), Some("refs/heads/master"));
    assert_eq!(v[1].path, PathBuf::from("/r/.claude/worktrees/a b\nc"));
    assert!(v[1].detached && v[1].locked && v[1].branch.is_none());
    assert!(v[2].prunable && !v[2].locked);
}

#[test]
fn every_git_call_turns_off_hooks_and_fsmonitor_and_takes_no_optional_lock() {
    let argv = git_argv(Path::new("/usr/bin/git"), &[OsString::from("status")]);
    let s: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        s,
        [
            "/usr/bin/git",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "--no-optional-locks",
            "status"
        ]
    );
    assert!(!s.iter().any(|a| a == "--force" || a == "-f"));
}

#[test]
fn size_labels_are_short() {
    assert_eq!(size_label(0), "0 B");
    assert_eq!(size_label(1536), "1.5 KiB");
    assert_eq!(size_label(5 << 20), "5.0 MiB");
    assert_eq!(size_label(3 << 30), "3.0 GiB");
    assert_eq!(size_label(999 << 30), "999.0 GiB");
    assert_eq!(size_label(1000 << 30), "1.0 TiB");
    assert_eq!(size_label((1 << 40) + (1 << 39)), "1.5 TiB");
    assert_eq!(
        size_label((1 << 30) * 1023 + (1 << 30) * 99 / 100),
        "1.0 TiB"
    );
    assert_eq!(size_label(1000 << 20), "1.0 GiB");
}

// ---- in the event loop ----------------------------------------------------------------------

/// The janitor body with the fake process scan (a real scan may be incomplete on a busy machine).
fn body_without_processes(ctx: &Ctx, th: &mut Throttle, log: &mut log::Log) -> Done {
    let scan = free_of_processes;
    let open = || ctx.open_roots();
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    run_with(
        ctx,
        th,
        log,
        &Env {
            in_use: &scan,
            open_roots: &open,
            plugin_tmp: &tmp,
        },
    )
}

#[test]
fn the_janitor_body_of_every_window_is_this_one() {
    let c = crate::cleanup::Cleanup::default();
    let body: crate::cleanup::JanitorBody = run;
    assert!(std::ptr::fn_addr_eq(c.janitor_body, body));
}

#[test]
fn a_pass_that_freed_something_shows_one_notice() {
    let fx = Fx::new();
    let qa = fx.qa("T1").join("target");
    fill(&qa, 4, 4096);
    age(&qa);
    let state = fx.state.parent().unwrap().to_path_buf();
    let (mut app, _) = crate::app_tests::test_app(&fx.repo);
    app.ai.state_dir = Some(state);
    app.cleanup.probes = Arc::new(FakeProbes::default());
    app.cleanup.clock = FakeClock::new();
    app.cleanup.janitor_body = body_without_processes;
    let before = app.notices.len();
    let t0 = Instant::now();
    crate::cleanup::tick(&mut app, t0);
    let now = t0 + crate::cleanup::JANITOR_IDLE;
    crate::cleanup::tick(&mut app, now);
    let until = Instant::now() + Duration::from_secs(20);
    while app.cleanup.busy() || app.notices.len() == before {
        crate::cleanup::tick(&mut app, now);
        assert!(Instant::now() < until, "the pass ended with a notice");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!qa.exists());
    assert_eq!(app.notices.len(), before + 1);
    let text = app
        .notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("KiB") && text.contains("1"), "{text}");
    // The next pass frees nothing: no notice.
    let later = now + crate::cleanup::JANITOR_EVERY;
    crate::cleanup::tick(&mut app, later);
    let until = Instant::now() + Duration::from_secs(20);
    while app.cleanup.busy() {
        crate::cleanup::tick(&mut app, later);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::cleanup::tick(&mut app, later);
    assert!(app.cleanup.last_report.as_ref().is_some_and(|r| r.ran));
    assert_eq!(app.notices.len(), before + 1, "{text}");
}

#[test]
fn a_worktree_holding_a_ref_of_its_own_is_kept() {
    for refname in ["refs/worktree/keep", "refs/bisect/bad"] {
        let fx = Fx::new();
        let a = fx.worktree("a", 1);
        fx.merge("a");
        git(&a, &["update-ref", refname, "HEAD"]);
        fx.age_worktree("a");
        let run = Run::new(&fx, vec![fx.repo.clone()]);
        let (done, log) = run.pass(free_of_processes());
        assert!(a.join(".git").exists(), "{refname} keeps it\n{log}");
        assert_eq!(done.removed, 0, "{refname}: {done:?}\n{log}");
        assert!(log.contains("ref of its own"), "{log}");
    }
}

// ---- QC's tests -----------------------------------------------------------------------------

fn branch_exists(fx: &Fx, name: &str) -> bool {
    !git(&fx.repo, &["branch", "--list", name]).trim().is_empty()
}

/// Every file below `root` as (path, len, mtime ns), skipping the prefixes in `skip`.
fn snapshot(root: &Path, skip: &[PathBuf]) -> std::collections::BTreeMap<PathBuf, (u64, i64, u32)> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if skip.iter().any(|s| d.starts_with(s)) {
            continue;
        }
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            if m.is_dir() {
                stack.push(e.path());
            } else {
                out.insert(
                    e.path(),
                    (
                        m.len(),
                        m.mtime() * 1_000_000_000 + m.mtime_nsec(),
                        m.mode(),
                    ),
                );
            }
        }
    }
    out
}

#[test]
fn merged_worktree_goes_target_first_then_checkout_without_force_and_the_notice_reads_in_en_and_vi()
{
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target-a"), 8, 8192);
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.exists(), "{log}");
    assert!(!fx.listed().contains("worktrees/a"));
    assert!(branch_exists(&fx, "team/a"), "the branch is never deleted");
    assert_eq!(done.removed, 2, "{done:?}\n{log}");
    let t = log.find("target-a").expect(&log);
    let w = log.find("worktree remove").expect(&log);
    assert!(t < w, "target first, then the checkout\n{log}");
    assert!(!log.contains("--force") && !log.contains(" -f "), "{log}");
    // The notice in both languages (one pass, 2 items, bytes freed).
    use crate::i18n::{Lang, tf};
    let size = size_label(done.freed);
    let items_en = tf(
        Lang::En,
        "cleanup.janitor_items",
        &[("count", &done.removed)],
    );
    let items_vi = tf(
        Lang::Vi,
        "cleanup.janitor_items",
        &[("count", &done.removed)],
    );
    let en = tf(
        Lang::En,
        "cleanup.janitor_freed",
        &[("size", &size), ("items", &items_en), ("log", &"/l")],
    );
    let vi = tf(
        Lang::Vi,
        "cleanup.janitor_freed",
        &[("size", &size), ("items", &items_vi), ("log", &"/l")],
    );
    assert!(
        en.contains("freed")
            && en.contains("2 items removed")
            && en.contains("/l")
            && !en.contains('{'),
        "{en}"
    );
    assert!(
        vi.contains("giải phóng")
            && vi.contains("(2 mục)")
            && vi.contains("/l")
            && !vi.contains('{'),
        "{vi}"
    );
    // And through the real notice path of the window.
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(dir.path());
    app.cleanup.notice = Some(done);
    assert!(crate::cleanup::show_notice(&mut app));
    assert!(app.notices.back().unwrap().text.contains("freed"));
    assert!(!crate::cleanup::show_notice(&mut app), "one notice only");
}

#[test]
fn the_keep_matrix_one_pass_keeps_every_non_team_or_unsafe_worktree_and_removes_only_the_control() {
    let fx = Fx::new();
    // control: merged, quiet, clean, fresh target* does not count
    let ctl = fx.worktree("ctl", 1);
    fill(&ctl.join("target"), 2, 10);
    fill(&ctl.join("target-new"), 1, 10);
    fx.merge("ctl");
    fx.age_worktree("ctl");
    // never merged with commits
    let never = fx.worktree("never", 2);
    // zero commit (master moved on, so its tip is an ancestor)
    let zero = fx.worktree("zero", 0);
    fx.master_commit();
    // fast-forward only
    let ff = fx.worktree("ff", 0);
    fx.master_commit();
    git(&ff, &["merge", "-q", "--ff-only", "master"]);
    // a commit left only in the HEAD reflog from a detached HEAD
    let dr = fx.worktree("dr", 1);
    fx.merge("dr");
    git(&dr, &["checkout", "-q", "--detach"]);
    let lost = commit_in(&dr, "lost.txt");
    git(&dr, &["checkout", "-q", "team/dr"]);
    // changed within 2 h (a source file, fresh)
    let recent = fx.worktree("recent", 1);
    fx.merge("recent");
    fx.age_worktree("recent");
    std::fs::write(recent.join("README2"), "fresh\n").unwrap();
    // a running process inside, and one open in a window
    let proc_ = fx.worktree("proc", 1);
    fx.merge("proc");
    let win = fx.worktree("win", 1);
    fx.merge("win");
    // Claude Code style names and a detached worktree
    let wx = fx.worktree_on("wx", "worktree-wx", 1);
    fx.merge_ref("worktree-wx");
    let wa = fx.worktree_on("wa", "worktree-agent-wa", 1);
    fx.merge_ref("worktree-agent-wa");
    let det = fx.repo.join(".claude/worktrees/det");
    git(
        &fx.repo,
        &["worktree", "add", "-q", "--detach", det.to_str().unwrap()],
    );
    let dsha = commit_in(&det, "det.txt");
    git(&fx.repo, &["merge", "-q", "--no-ff", "--no-edit", &dsha]);
    // foreign uid file (tracked, unchanged)
    let fo = fx.worktree("fo", 1);
    fx.merge("fo");
    for n in [
        "ctl", "dr", "proc", "win", "wx", "wa", "det", "fo", "never", "zero", "ff",
    ] {
        fx.age_worktree(n);
    }
    std::fs::write(ctl.join("target-new/debug/deps/fresh"), "x").unwrap(); // fresh, must not count
    fsx::seam::fake_owner(ino(&fo.join("fo-0.txt")), fsx::euid() + 1);
    let run = Run::new(&fx, vec![fx.repo.clone(), win.join("src")]);
    let (done, log) = run.pass(using(&proc_.join("src/x")));
    fsx::seam::clear();
    for (n, p) in [
        ("never", &never),
        ("zero", &zero),
        ("ff", &ff),
        ("dr", &dr),
        ("recent", &recent),
        ("proc", &proc_),
        ("win", &win),
        ("wx", &wx),
        ("wa", &wa),
        ("det", &det),
        ("fo", &fo),
    ] {
        assert!(p.join(".git").exists(), "{n} must be kept\n{log}");
    }
    assert_eq!(
        git(&dr, &["cat-file", "-t", &lost]).trim(),
        "commit",
        "the reflog-only commit still exists"
    );
    assert!(!ctl.exists(), "only the control goes\n{log}");
    assert!(!ctl.join("target-new").exists());
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
}

#[test]
fn only_target_and_qa_artifact_changes_do_not_count_as_a_change_but_source_does() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    std::fs::create_dir_all(a.join(QA)).unwrap();
    fx.age_worktree("a");
    let qa = a.join(QA).join("T1/target");
    fill(&qa, 1, 10); // fresh QA files inside the worktree
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(
        !log.contains("changed within 2 h"),
        "qa-artifacts changes do not count\n{log}"
    );
    assert!(
        log.contains("untracked or ignored"),
        "kept for its leftovers instead\n{log}"
    );
    let _ = done;
}

#[test]
fn qa_target_in_use_is_kept_then_cleaned_once_the_process_is_gone() {
    let fx = Fx::new();
    let qa = fx.qa("T9").join("qc").join("target-x");
    fill(&qa, 3, 100);
    age(&qa);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(using(&qa.join("debug")));
    assert!(qa.exists() && done.removed == 0, "{log}");
    // process started mid-pass: a second QA target; the process starts once the first is gone
    let first = fx.qa("T8").join("target");
    fill(&first, 3, 100);
    age(&first);
    let scan = || {
        if first.exists() {
            free_of_processes()
        } else {
            using(&qa)
        }
    };
    let open = || run.ctx.open_roots();
    let tmp = |_: &Path, _: &dyn Fn(Duration) -> bool, _: &mut RemoveOne| {};
    let (done, log) = run.pass_env(&Env {
        in_use: &scan,
        open_roots: &open,
        plugin_tmp: &tmp,
    });
    assert!(!first.exists(), "{log}");
    assert!(
        qa.exists() && done.removed == 1,
        "a process that started mid-pass is seen\n{log}"
    );
    let (done, log) = run.pass(free_of_processes());
    assert!(!qa.exists() && done.removed == 1, "{log}");
}

#[test]
fn a_symlinked_worktrees_folder_and_a_hostile_gitdir_leave_home_alone() {
    let fx = Fx::new();
    let home = fx.base.join("home");
    fill(&home.join("target"), 2, 10);
    std::fs::create_dir_all(home.join(".claude/worktrees")).unwrap();
    age(&home);
    // .claude/worktrees is a link into home
    std::fs::create_dir_all(fx.repo.join(".claude")).unwrap();
    symlink(
        home.join(".claude/worktrees"),
        fx.repo.join(".claude/worktrees"),
    )
    .unwrap();
    let w = home.join(".claude/worktrees/x");
    fill(&w.join("target"), 1, 10);
    std::fs::write(w.join(".git"), "gitdir: /nonexistent\n").unwrap();
    age(&w);
    let before = snapshot(&home, &[]);
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert_eq!(snapshot(&home, &[]), before, "{log}");
    assert_eq!(done.removed, 0, "{log}");
}

#[test]
fn user_4_nothing_outside_the_team_output_is_touched() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fill(&a.join("target"), 2, 100);
    fx.merge("a");
    fx.age_worktree("a");
    let qa = fx.qa("T1").join("target");
    fill(&qa, 2, 100);
    age(&qa);
    // user data: user worktree on a feature branch (merged), main target, a docs folder, home
    let user = fx.worktree_on("user", "feature/u", 1);
    fx.merge_ref("feature/u");
    fx.age_worktree("user");
    fill(&fx.repo.join("target"), 1, 10);
    std::fs::create_dir_all(fx.base.join("docs")).unwrap();
    std::fs::write(fx.base.join("docs/notes.txt"), "mine").unwrap();
    std::fs::write(fx.repo.join(".ai-dev-team/workspace/board.md"), "# mine\n").unwrap();
    age(&fx.repo.join("target"));
    let skip = vec![
        a.clone(),
        qa.clone(),
        fx.repo.join(".git/worktrees"),
        fx.repo.join(".git/logs"),
        fx.repo.join(".git/refs"),
        fx.state.clone(),
    ];
    let before = snapshot(&fx.base, &skip);
    let cfg = std::fs::read(fx.repo.join(".git/config")).unwrap();
    let run = Run::new(&fx, vec![fx.repo.clone()]);
    let (done, log) = run.pass(free_of_processes());
    assert!(!a.exists() && !qa.exists(), "{log}");
    assert_eq!(done.removed, 3, "{done:?}\n{log}");
    assert_eq!(snapshot(&fx.base, &skip), before, "{log}");
    assert_eq!(
        std::fs::read(fx.repo.join(".git/config")).unwrap(),
        cfg,
        "git config never edited"
    );
    assert!(
        !fx.repo.join(".git/info/exclude").exists()
            || std::fs::read_to_string(fx.repo.join(".git/info/exclude"))
                .unwrap()
                .lines()
                .all(|l| l.starts_with('#') || l.is_empty())
    );
    assert!(user.join(".git").exists());
    assert!(branch_exists(&fx, "team/a") && branch_exists(&fx, "feature/u"));
}

#[test]
fn roots_that_are_not_local_repos_are_ignored() {
    let fx = Fx::new();
    let a = fx.worktree("a", 1);
    fx.merge("a");
    fx.age_worktree("a");
    let run = Run::new(
        &fx,
        vec![
            PathBuf::from("ssh://user@host/srv/repo"),
            PathBuf::from("user@host:/srv/repo"),
            PathBuf::from("/definitely/not/here"),
        ],
    );
    let (done, log) = run.pass(free_of_processes());
    assert_eq!(done, Done::default(), "{log}");
    assert!(a.exists());
    assert!(!PathBuf::from("ssh:").exists());
}

fn counting_body(_: &Ctx, _: &mut Throttle, _: &mut log::Log) -> Done {
    BODY_RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Done::default()
}
static BODY_RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[test]
fn cleanup_team_off_runs_no_janitor_and_auto_does() {
    let fx = Fx::new();
    let qa = fx.qa("T1").join("target");
    fill(&qa, 2, 100);
    age(&qa);
    let state = fx.state.parent().unwrap().to_path_buf();
    let (mut app, _) = crate::app_tests::test_app(&fx.repo);
    app.ai.state_dir = Some(state);
    app.cleanup.probes = Arc::new(FakeProbes::default());
    app.cleanup.clock = FakeClock::new();
    app.cleanup.janitor_body = counting_body;
    app.settings.cleanup.team = vr_config::CleanupMode::Off;
    let before = BODY_RUNS.load(std::sync::atomic::Ordering::SeqCst);
    let t0 = Instant::now();
    for k in 0..4u64 {
        crate::cleanup::tick(&mut app, t0 + Duration::from_secs(k * 400));
        assert!(!app.cleanup.busy(), "off: nothing started");
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        BODY_RUNS.load(std::sync::atomic::Ordering::SeqCst),
        before,
        "no body ran"
    );
    assert!(qa.exists());
    // the same window, Auto: the body runs
    app.settings.cleanup.team = vr_config::CleanupMode::Auto;
    let now = t0 + Duration::from_secs(2000);
    crate::cleanup::tick(&mut app, now);
    let until = Instant::now() + Duration::from_secs(20);
    while BODY_RUNS.load(std::sync::atomic::Ordering::SeqCst) == before {
        crate::cleanup::tick(&mut app, now);
        assert!(Instant::now() < until, "auto runs the body");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn plugin_leftover_lock_is_held_at_most_about_1_75_s_and_a_launch_gets_it() {
    let fx = Fx::new();
    let team_dir = team_leftovers(&fx);
    for i in 0..30u32 {
        std::fs::create_dir(team_dir.join(format!("{i:016x}"))).unwrap();
    }
    let t0 = Instant::now();
    let launch = {
        let team_dir = team_dir.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let fd = rustix::fs::open(
                &team_dir,
                rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY,
                rustix::fs::Mode::empty(),
            )
            .unwrap();
            let got = team::TeamLock::shared(rustix::fd::AsFd::as_fd(&fd), &team_dir).is_ok();
            (got, t0.elapsed())
        })
    };
    let mut slow = |_: rustix::fd::BorrowedFd, _: &Path, _: &str| {
        std::thread::sleep(Duration::from_millis(100));
        true
    };
    let cleaned = team::cleanup_by(
        fx.state.parent().unwrap(),
        Box::new(|| team::RunningDirs {
            values: Vec::new(),
            complete: true,
        }),
        team::now_secs(),
        &team::pid_alive,
        &|held| held < team::ASIDE_HOLD,
        &mut slow,
    );
    let (got, at) = launch.join().unwrap();
    assert!(got, "the launch got the lock (no Busy failure)");
    assert!(at <= Duration::from_millis(2000), "{at:?}");
    assert!(
        at >= Duration::from_millis(1000),
        "it did wait for the hold: {at:?}"
    );
    assert!(
        !cleaned.kept.is_empty() && !cleaned.removed.is_empty(),
        "cut off, rest for the next pass"
    );
}
