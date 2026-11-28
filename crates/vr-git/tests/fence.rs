//! Decoy tests for the remote fence (SEC-R8) in vr-git: with the fence armed, a repository
//! beneath a local decoy folder is never discovered, probed or run in, relative and `..` paths
//! are refused, no git process starts (a shim `git` first in `PATH` records every start), and
//! the decoy is unchanged.
//!
//! The fence is process-global, so it is armed only here, in this test binary of its own; the
//! tests take `LOCK` so that only one of them has it armed at a time.

mod common;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use common::Fixture;
use vr_core::fence;
use vr_git::{GitError, GitExec, GitWorker, Limits, LocalRunner, Options, Repo, Request};

static LOCK: Mutex<()> = Mutex::new(());

/// Leaves the fence off and out of trap mode however the test ends. Declared after the
/// fixture, so it drops first, while the fixture still holds `LOCK`.
struct Armed;

impl Drop for Armed {
    fn drop(&mut self) {
        fence::set_trap(false);
        fence::disarm();
    }
}

/// Holds `LOCK` for the whole test, setup included.
struct Fx {
    _lock: MutexGuard<'static, ()>,
    /// The decoy repo is `f.dir`.
    f: Fixture,
    /// vr-ide's own state dir: the one place that stays usable.
    allowed: PathBuf,
    /// Created by the shim `git` on every start.
    spawned: PathBuf,
    shim_dir: PathBuf,
}

impl Fx {
    /// Options whose `PATH` finds the shim before the real git.
    fn options(&self) -> Options {
        let mut env = self.f.env();
        for (k, v) in &mut env {
            if k == "PATH" {
                let mut p = OsString::from(&self.shim_dir);
                p.push(":");
                p.push(&*v);
                *v = p;
            }
        }
        Options {
            env: Some(env),
            ..Options::default()
        }
    }

    fn spawns(&self) -> usize {
        fs::read_to_string(&self.spawned)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }
}

fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git in PATH")
}

fn fixture() -> Fx {
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    f.write("a.txt", "one\n");
    f.commit_all("first");
    f.write("a.txt", "one\ntwo\n");
    let root = f.tmp.path().canonicalize().unwrap();
    let allowed = root.join("state");
    fs::create_dir_all(&allowed).unwrap();
    let shim_dir = root.join("shim");
    fs::create_dir_all(&shim_dir).unwrap();
    let spawned = root.join("spawned.log");
    let shim = shim_dir.join("git");
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\necho run >> '{}'\nexec '{}' \"$@\"\n",
            spawned.display(),
            real_git().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    Fx {
        _lock: lock,
        f,
        allowed,
        spawned,
        shim_dir,
    }
}

fn arm(fx: &Fx) -> Armed {
    fence::arm(vec![fx.allowed.clone()]);
    Armed
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// Paths, sizes, mtimes and contents of everything under `root`, `.git` included.
fn snapshot(root: &Path) -> Snapshot {
    fn walk(dir: &Path, out: &mut Snapshot) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            let content = if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            out.insert(p.clone(), (m.len(), m.modified().unwrap(), content));
            if m.is_dir() {
                walk(&p, out);
            }
        }
    }
    let mut out = Snapshot::new();
    walk(root, &mut out);
    out
}

fn read_everything(r: &Repo) -> Vec<vr_git::Result<String>> {
    let a = Path::new("a.txt");
    vec![
        r.head().map(|h| format!("{h:?}")),
        r.ahead_behind().map(|h| format!("{h:?}")),
        r.inline_blame(a, "x\n").map(|h| format!("{h:?}")),
        r.file_blame(a, "x\n").map(|h| format!("{h:?}")),
        r.line_changes(a, "x\n").map(|h| format!("{h:?}")),
    ]
}

fn is_fence_error(e: &GitError) -> bool {
    matches!(e, GitError::Io(m) if m.contains(fence::VIOLATION))
}

fn lim() -> Limits {
    Limits::new(Duration::from_secs(10), 1 << 20)
}

fn args(words: &[&'static str]) -> Vec<&'static OsStr> {
    words.iter().map(|w| OsStr::new(*w)).collect()
}

#[test]
fn a_decoy_repo_is_never_discovered() {
    let fx = fixture();
    let before = snapshot(&fx.f.dir);
    let _armed = arm(&fx);
    for p in [fx.f.dir.clone(), fx.f.dir.join("a.txt")] {
        let r = Repo::discover_with(&p, fx.options());
        assert!(matches!(r, Ok(None)), "{p:?}: {r:?}");
    }
    assert_eq!(fx.spawns(), 0, "no git started for a decoy path");
    assert_eq!(snapshot(&fx.f.dir), before);
}

#[test]
fn a_repo_found_before_arming_cannot_run_or_probe() {
    let fx = fixture();
    let repo = Repo::discover_with(&fx.f.dir, fx.options())
        .unwrap()
        .expect("repo while unarmed");
    let started = fx.spawns();
    assert!(started > 0, "control: the shim records starts");
    let before = snapshot(&fx.f.dir);
    let _armed = arm(&fx);
    for res in read_everything(&repo) {
        let e = res.expect_err("every read refused");
        assert!(
            is_fence_error(&e) || matches!(e, GitError::OutsideRepo(_)),
            "{e:?}"
        );
    }
    assert!(is_fence_error(&repo.head().unwrap_err()));
    // The worker's cache stamp probes HEAD, the index and refs: refused, answered, no panic.
    let (tx, rx) = mpsc::channel();
    let w = GitWorker::start(repo.clone(), move || {
        let _ = tx.send(());
    });
    let id = w.request(Request::Head);
    rx.recv_timeout(Duration::from_secs(20)).expect("answer");
    let resp = w.try_recv().expect("response");
    assert_eq!(resp.id, id);
    assert!(is_fence_error(&resp.result.unwrap_err()));
    drop(w);
    assert_eq!(fx.spawns(), started, "no git started once armed");
    assert_eq!(snapshot(&fx.f.dir), before);
}

#[test]
fn local_runner_refuses_decoy_relative_and_parent_paths() {
    let fx = fixture();
    let runner = LocalRunner::new(fx.options()).unwrap();
    let before = snapshot(&fx.f.dir);
    let _armed = arm(&fx);
    let head = args(&["symbolic-ref", "-q", "HEAD"]);
    let up = fx.allowed.join("..").join("repo");
    for cwd in [
        fx.f.dir.clone(),
        PathBuf::from("repo"),
        PathBuf::from(""),
        up.clone(),
    ] {
        let e = runner.run(&cwd, &head, None, &lim()).unwrap_err();
        assert!(is_fence_error(&e), "{cwd:?}: {e:?}");
    }
    let git_dir = fx.f.dir.join(".git");
    let paths = [
        fx.f.dir.as_path(),
        git_dir.join("HEAD").as_path(),
        Path::new("relative"),
        up.as_path(),
    ]
    .map(Path::to_path_buf);
    let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    assert_eq!(runner.probe(&refs), vec![None, None, None, None]);
    for p in &paths {
        assert_eq!(runner.canonicalize(p), None, "{p:?}");
    }
    assert_eq!(fx.spawns(), 0);
    assert_eq!(snapshot(&fx.f.dir), before);
}

#[test]
fn trap_mode_panics_before_git_starts() {
    let fx = fixture();
    let runner = LocalRunner::new(fx.options()).unwrap();
    let _armed = arm(&fx);
    fence::set_trap(true);
    let head = args(&["symbolic-ref", "-q", "HEAD"]);
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let r = panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = runner.run(&fx.f.dir, &head, None, &lim());
    }));
    panic::set_hook(hook);
    assert!(r.is_err(), "trap mode must panic");
    assert_eq!(fx.spawns(), 0);
}

#[test]
fn a_repo_in_an_allowed_dir_keeps_working_while_armed() {
    let fx = fixture();
    let own = fx.allowed.join("own");
    fs::create_dir_all(&own).unwrap();
    fx.f.git_in(&own, &["init", "-q", "-b", "main"]);
    fs::write(own.join("x.txt"), "x\n").unwrap();
    fx.f.git_in(&own, &["add", "x.txt"]);
    fx.f.git_in(&own, &["commit", "-q", "-m", "x"]);
    let _armed = arm(&fx);
    let repo = Repo::discover_with(&own, fx.options())
        .unwrap()
        .expect("allowed repo");
    assert!(matches!(repo.head(), Ok(vr_git::Head::Branch { .. })));
    assert_eq!(
        repo.line_changes(&own.join("x.txt"), "x\ny\n")
            .unwrap()
            .map(|v| v.len()),
        Some(1)
    );
}
