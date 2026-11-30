//! Tests of the team folder: roots (SEC-T1, SEC-T2), the team lock and the start-time removal
//! of the copies older builds wrote (SEC-T7).

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::*;

/// Test seams: a fake effective uid, the lock wait and the scan deadline.
pub(crate) mod seam {
    use std::cell::Cell;

    thread_local! {
        static EUID: Cell<Option<u32>> = const { Cell::new(None) };
        static LOCK_WAIT: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
        static SCAN_DEADLINE: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
    }

    pub fn euid() -> Option<u32> {
        EUID.with(|c| c.get())
    }
    pub fn set_euid(uid: Option<u32>) {
        EUID.with(|c| c.set(uid));
    }
    pub fn lock_wait() -> Option<std::time::Duration> {
        LOCK_WAIT.with(|c| c.get())
    }
    pub fn set_lock_wait(w: Option<std::time::Duration>) {
        LOCK_WAIT.with(|c| c.set(w));
    }
    pub fn scan_deadline() -> Option<std::time::Duration> {
        SCAN_DEADLINE.with(|c| c.get())
    }
    pub fn set_scan_deadline(d: Option<std::time::Duration>) {
        SCAN_DEADLINE.with(|c| c.set(d));
    }
}

fn state() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn team_dir(state: &Path) -> PathBuf {
    state.join(TEAM_DIR)
}

fn names(dir: &Path) -> Vec<String> {
    // The team lock file is not a copy; the lock tests check it on their own.
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != LOCK_NAME)
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn marker_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("marker"), b"untouched").unwrap();
    d
}

fn assert_marker(d: &tempfile::TempDir) {
    assert_eq!(names(d.path()), vec!["marker".to_string()]);
    assert_eq!(
        std::fs::read(d.path().join("marker")).unwrap(),
        b"untouched"
    );
}

/// A launch: the team folder opened (created) and its lock held shared, as `plugin_src` does
/// for a snapshot until claude is spawned.
fn launch(state: &Path) -> Result<TeamLock, TeamError> {
    let s = open_state(state, true)?;
    let team = open_team(&s, state, true)?.expect("created");
    TeamLock::shared(team.as_fd(), &team_dir(state))
}

/// A copy as an older build wrote it: `<team>/<name>/plugin/…`, read-only (dirs 0500, files
/// 0400, a script 0500).
fn old_copy(state: &Path, name: &str) {
    let root = team_dir(state).join(name);
    let plugin = root.join("plugin");
    std::fs::create_dir_all(plugin.join("agents")).unwrap();
    std::fs::write(plugin.join("agents/qc.md"), b"qc\n").unwrap();
    std::fs::write(plugin.join("run.sh"), b"#!/bin/sh\n").unwrap();
    let mode = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
    mode(&plugin.join("agents/qc.md"), 0o400).unwrap();
    mode(&plugin.join("run.sh"), 0o500).unwrap();
    for d in [plugin.join("agents"), plugin, root] {
        mode(&d, 0o500).unwrap();
    }
}

// ---------------------------------------------------------------------------------------------
// SEC-T1

#[test]
fn team_module_makes_no_path_based_fs_call_below_the_state_root() {
    // SEC-T1 grep check: the only std::fs calls are the /proc reader; nothing builds a path
    // below the state dir for std::fs.
    let src = include_str!("team.rs");
    for (i, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if code.contains("std::fs::") {
            let ok = code.contains("std::fs::read_dir(proc_root)")
                || code.contains("std::fs::read(dir.join(\"cmdline\"))")
                || code.contains("std::fs::metadata(&dir)");
            assert!(ok, "team.rs:{}: {line}", i + 1);
        }
        assert!(
            !code.contains("accounts"),
            "team.rs:{}: SEC-T14/SEC-16",
            i + 1
        );
        assert!(
            !code.contains("CLAUDE_CONFIG_DIR"),
            "team.rs:{}: SEC-16",
            i + 1
        );
    }
}

// ---------------------------------------------------------------------------------------------
// SEC-T2 roots

#[test]
fn team_relative_state_dir_is_refused() {
    let err = open_state(Path::new("./.vr-ide"), true).unwrap_err();
    assert!(matches!(err, TeamError::StateDir(_)), "{err:?}");
    assert!(!Path::new("./.vr-ide").exists());
}

#[test]
fn team_group_writable_team_dir_is_refused() {
    let s = state();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o770)).unwrap();
    let err = launch(s.path()).unwrap_err();
    assert!(
        matches!(err, TeamError::TeamDir(ref m) if m.contains("group")),
        "{err:?}"
    );
    assert!(names(&team_dir(s.path())).is_empty());
}

#[test]
fn team_group_writable_or_symlinked_state_dir_is_refused() {
    let s = state();
    std::fs::set_permissions(s.path(), std::fs::Permissions::from_mode(0o775)).unwrap();
    assert!(matches!(launch(s.path()), Err(TeamError::StateDir(_))));
    assert!(!team_dir(s.path()).exists());
    let real = state();
    let holder = tempfile::tempdir().unwrap();
    let link = holder.path().join("state");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    assert!(matches!(launch(&link), Err(TeamError::StateDir(_))));
    assert!(!team_dir(real.path()).exists());
}

#[test]
fn team_symlink_as_team_dir_is_refused_and_target_untouched() {
    let s = state();
    let target = marker_dir();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path())).unwrap();
    let err = launch(s.path()).unwrap_err();
    assert_eq!(
        err,
        TeamError::Symlink(team_dir(s.path()).display().to_string())
    );
    assert_marker(&target);
}

#[test]
fn team_root_owned_by_another_user_is_refused() {
    // Not reproducible unprivileged: the decision function with fake values, then the seam.
    assert_eq!(check_root(1000, 0o40700, 1000), Ok(()));
    assert_eq!(
        check_root(1001, 0o40700, 1000),
        Err("is not owned by this user")
    );
    assert_eq!(
        check_root(1000, 0o40770, 1000),
        Err("is writable by group or others")
    );
    assert_eq!(
        check_root(1000, 0o40702, 1000),
        Err("is writable by group or others")
    );
    assert_eq!(check_root(1000, 0o40750, 1000), Ok(()));
    let s = state();
    seam::set_euid(Some(rustix::process::geteuid().as_raw() + 1));
    let err = launch(s.path()).unwrap_err();
    seam::set_euid(None);
    assert!(
        matches!(err, TeamError::StateDir(ref m) if m.contains("not owned")),
        "{err:?}"
    );
    assert!(!team_dir(s.path()).exists());
}

// ---------------------------------------------------------------------------------------------
// SEC-T7 cleanup of the copies older builds wrote

/// A scan that returns `running` as it is now.
fn given(running: &RunningDirs) -> Scan {
    let running = running.clone();
    Box::new(move || running)
}

/// [`cleanup_with`] repeated until a pass removed something (or 20 s went by). A pass that
/// finds the team lock taken removes nothing, and a lock fd dropped just before can still be
/// held for a moment by a child that another test thread forked and has not exec'd yet (its
/// copy closes at the exec), so a test expecting a removal retries instead of assuming the
/// lock is free the instant it was dropped.
fn cleanup_until_removed(
    state: &Path,
    running: &RunningDirs,
    alive: &dyn Fn(i32) -> bool,
) -> Cleaned {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let done = cleanup_with(state, given(running), now_secs(), alive);
        if !done.removed.is_empty() || std::time::Instant::now() > deadline {
            return done;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Runs `f` until it returns `Some` or `secs` went by. A lock that another test thread's forked
/// child still holds a copy of (until its exec) frees within a moment, so a test that expects a
/// free lock waits on that condition instead of assuming it at once. The hung-scan test passes
/// 5 s, below the scan's own 10 s hold, so a lock kept by the scan thread still fails it.
fn wait_for<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what}: not met in {secs} s"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

const OLD: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";
const NEWEST: &str = "00000000000000aa";

/// Three old copies, two aside dirs, two temp dirs, a user file and the folders of the
/// ai-dev-team snapshots (`src`, `snap`, `runs`), which this cleanup never touches.
fn seeded() -> tempfile::TempDir {
    let s = state();
    drop(launch(s.path()).unwrap());
    for n in [NEWEST, OLD, OTHER] {
        old_copy(s.path(), n);
    }
    let t = team_dir(s.path());
    let now = now_secs();
    std::fs::create_dir(t.join(format!("{OLD}.bad-{}-1-aa", now - 8 * 24 * 3600))).unwrap();
    std::fs::create_dir(t.join(format!("{OLD}.bad-{}-1-bb", now - 3600))).unwrap();
    std::fs::create_dir(t.join(format!(".tmp-{}-live", std::process::id()))).unwrap();
    std::fs::create_dir(t.join(".tmp-999999999-gone")).unwrap();
    std::fs::write(t.join("notes.txt"), b"user file").unwrap();
    for d in ["src", "snap", "runs"] {
        std::fs::create_dir(t.join(d)).unwrap();
    }
    s
}

#[test]
fn team_cleanup_removes_every_unused_old_copy_and_keeps_used_ones_and_snapshots() {
    let s = seeded();
    let used = s.path().join("team").join(OTHER).join("plugin");
    let running = RunningDirs {
        values: vec![used.into_os_string()],
        complete: true,
    };
    let done = cleanup_until_removed(s.path(), &running, &|p| p == std::process::id() as i32);
    let mut removed = done.removed.clone();
    removed.sort();
    assert_eq!(removed.len(), 4, "{done:?}");
    // No copy is current any more: vr-ide writes none.
    assert!(removed.contains(&OLD.to_string()));
    assert!(removed.contains(&NEWEST.to_string()));
    assert!(removed.iter().any(|n| n.ends_with("-1-aa")));
    assert!(removed.contains(&".tmp-999999999-gone".to_string()));
    let left = names(&team_dir(s.path()));
    for keep in [OTHER, "notes.txt", "src", "snap", "runs"] {
        assert!(left.contains(&keep.to_string()), "{keep} gone: {left:?}");
    }
    assert!(left.iter().any(|n| n.ends_with("-1-bb")));
    assert!(
        left.iter()
            .any(|n| n.starts_with(&format!(".tmp-{}-", std::process::id())))
    );
    assert!(
        team_dir(s.path())
            .join(OTHER)
            .join("plugin/agents/qc.md")
            .exists()
    );
}

#[test]
fn team_cleanup_with_an_unreadable_process_keeps_everything() {
    let s = seeded();
    let before = names(&team_dir(s.path()));
    let running = RunningDirs {
        values: vec![],
        complete: false,
    };
    let done = cleanup_with(s.path(), given(&running), now_secs(), &|_| false);
    assert!(done.removed.is_empty());
    assert_eq!(names(&team_dir(s.path())), before);
}

#[test]
fn team_cleanup_unlinks_a_symlink_and_leaves_its_target() {
    let s = state();
    drop(launch(s.path()).unwrap());
    let target = marker_dir();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path()).join(OLD)).unwrap();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    let done = cleanup_until_removed(s.path(), &running, &|_| true);
    assert_eq!(done.removed, vec![OLD.to_string()]);
    assert_marker(&target);
    assert!(names(&team_dir(s.path())).is_empty());
}

#[test]
fn team_cleanup_refuses_a_bad_team_dir_and_a_missing_one() {
    let s = state();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    assert_eq!(cleanup(s.path(), &running), Cleaned::default());
    assert!(!team_dir(s.path()).exists());
    let target = marker_dir();
    std::fs::create_dir(target.path().join(OLD)).unwrap();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path())).unwrap();
    assert_eq!(cleanup(s.path(), &running), Cleaned::default());
    assert!(target.path().join(OLD).exists());
    let done = cleanup_at_start(s.path()).unwrap().join().unwrap();
    assert_eq!(done, Cleaned::default());
    assert!(target.path().join(OLD).exists());
}

#[test]
fn team_plugin_dir_args_are_read_from_a_cmdline() {
    let cmd = b"claude\0--settings\0x.json\0--plugin-dir\0/s/team/0123456789abcdef/plugin\0--resume\0id\0";
    assert_eq!(
        plugin_dir_args(cmd),
        vec![OsString::from("/s/team/0123456789abcdef/plugin")]
    );
    assert_eq!(
        plugin_dir_args(b"claude\0--plugin-dir=/a/b\0"),
        vec![OsString::from("/a/b")]
    );
    assert!(plugin_dir_args(b"claude\0--plugin-dir\0").is_empty());
    assert!(plugin_dir_args(b"vim\0plugin-dir\0").is_empty());
    let r = RunningDirs {
        values: plugin_dir_args(cmd),
        complete: true,
    };
    assert!(r.uses(OLD));
    assert!(!r.uses(OTHER));
    assert!(!r.uses("0123456789abcde"));
}

/// P4-2b: the monitor reads its run's snapshot through `--add-dir` (no `--plugin-dir`), so
/// that value protects the snapshot as well; `--add-dir` is variadic up to the next flag.
#[test]
fn team_add_dir_values_count_as_used_like_plugin_dirs() {
    let cmd = b"claude\0-p\0--system-prompt\0# Monitor\0--tools\0Read,Grep,Glob\0--add-dir\0/s/team/snap/abc\0/s/other\0--model\0sonnet\0";
    assert_eq!(
        plugin_dir_args(cmd),
        vec![
            OsString::from("/s/team/snap/abc"),
            OsString::from("/s/other")
        ]
    );
    assert_eq!(
        plugin_dir_args(b"claude\0--add-dir=/s/team/snap/def\0"),
        vec![OsString::from("/s/team/snap/def")]
    );
    assert!(plugin_dir_args(b"claude\0--add-dir\0--model\0x\0").is_empty());
    let r = RunningDirs {
        values: plugin_dir_args(cmd),
        complete: true,
    };
    assert!(r.uses("abc"));
    assert!(!r.uses("sonnet"));
}

#[test]
fn team_proc_reader_marks_an_unreadable_own_process_as_unknown() {
    let fake = tempfile::tempdir().unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let p = |pid: &str, cmd: &[u8]| {
        std::fs::create_dir(fake.path().join(pid)).unwrap();
        std::fs::write(fake.path().join(pid).join("cmdline"), cmd).unwrap();
    };
    p(
        "100",
        b"claude\0--plugin-dir\0/s/team/0123456789abcdef/plugin\0",
    );
    p("101", b"bash\0");
    std::fs::create_dir(fake.path().join("self-not-a-pid")).unwrap();
    let r = plugin_dirs_in(fake.path(), uid);
    assert!(r.complete);
    assert_eq!(
        r.values,
        vec![OsString::from("/s/team/0123456789abcdef/plugin")]
    );
    // An own process whose cmdline cannot be read: any dir may be in use.
    p("102", b"claude\0");
    std::fs::set_permissions(
        fake.path().join("102/cmdline"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let r = plugin_dirs_in(fake.path(), uid);
    assert!(!r.complete);
    // The same entry under another owner does not count (it cannot reach a 0700 dir).
    let r = plugin_dirs_in(fake.path(), uid + 1);
    assert!(r.complete);
    // The real /proc reads without error for this process.
    let me = running_plugin_dirs();
    let _ = me.complete;
}

// ---------------------------------------------------------------------------------------------
// SEC-T7 team lock (review T3 finding 4) and the start thread (finding 2)

fn lock_fd(state: &Path) -> OwnedFd {
    rustix::fs::open(
        team_dir(state).join(LOCK_NAME),
        OFlags::RDWR | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap()
}

#[test]
fn team_cleanup_skips_while_a_launch_holds_the_lock() {
    let s = state();
    let lock = launch(s.path()).unwrap();
    old_copy(s.path(), OLD);
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    let done = cleanup_with(s.path(), given(&running), now_secs(), &|_| false);
    assert!(done.removed.is_empty(), "{done:?}");
    assert!(team_dir(s.path()).join(OLD).exists());
    drop(lock);
    let done = cleanup_until_removed(s.path(), &running, &|_| false);
    assert_eq!(done.removed, vec![OLD.to_string()]);
    assert!(
        team_dir(s.path()).join(LOCK_NAME).exists(),
        "the lock file stays"
    );
}

#[test]
fn team_cleanup_reads_processes_only_under_the_exclusive_lock() {
    let s = state();
    drop(launch(s.path()).unwrap());
    let probe = std::sync::Arc::new(lock_fd(s.path()));
    let (tx, rx) = std::sync::mpsc::channel();
    // A pass that finds the lock held (a forked child's copy of a dropped fd) skips without a
    // scan: repeat until one pass scanned, within a deadline.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let seen = loop {
        let (probe, tx) = (probe.clone(), tx.clone());
        let running: Scan = Box::new(move || {
            // A launch trying to start now must wait: the lock is held exclusive.
            let r = rustix::fs::flock(&*probe, rustix::fs::FlockOperation::NonBlockingLockShared);
            tx.send(r).unwrap();
            RunningDirs {
                values: vec![],
                complete: true,
            }
        });
        cleanup_with(s.path(), running, now_secs(), &|_| false);
        if let Ok(r) = rx.try_recv() {
            break r;
        }
        assert!(std::time::Instant::now() < deadline, "no pass scanned");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(seen, Err(Errno::WOULDBLOCK));
}

#[test]
fn team_cleanup_gives_up_a_hung_scan_and_frees_the_lock() {
    let s = state();
    drop(launch(s.path()).unwrap());
    old_copy(s.path(), OLD);
    // A cmdline read stuck on a process in D state: the scan returns only when released,
    // and then claims nothing runs, which would remove OLD if the pass still used it.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (finished, ended) = std::sync::mpsc::channel::<()>();
    let running: Scan = Box::new(move || {
        let _ = held.recv_timeout(std::time::Duration::from_secs(10));
        let _ = finished.send(());
        RunningDirs {
            values: vec![],
            complete: true,
        }
    });
    seam::set_scan_deadline(Some(std::time::Duration::from_millis(100)));
    let started = std::time::Instant::now();
    let done = cleanup_with(s.path(), running, now_secs(), &|_| false);
    seam::set_scan_deadline(None);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(done, Cleaned::default(), "a partial scan removes nothing");
    assert!(team_dir(s.path()).join(OLD).exists());
    // The scan still hangs, yet the lock is free: a cleanup-style exclusive lock and a launch
    // both get it at once.
    assert!(ended.try_recv().is_err(), "the scan is still stuck");
    let probe = lock_fd(s.path());
    wait_for("exclusive lock free", 5, || {
        rustix::fs::flock(&probe, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()
    });
    drop(probe);
    seam::set_lock_wait(Some(std::time::Duration::from_millis(30)));
    let launched = wait_for("launch not Busy", 5, || launch(s.path()).ok());
    seam::set_lock_wait(None);
    drop(launched);
    // Its late answer changes nothing.
    release.send(()).unwrap();
    ended
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(team_dir(s.path()).join(OLD).exists());
}

#[test]
fn team_launch_reports_busy_while_cleanup_holds_the_lock() {
    let s = state();
    drop(launch(s.path()).unwrap());
    let held = lock_fd(s.path());
    rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();
    seam::set_lock_wait(Some(std::time::Duration::from_millis(30)));
    let err = launch(s.path()).unwrap_err();
    seam::set_lock_wait(None);
    assert_eq!(err, TeamError::Busy);
    assert!(!err.to_string().is_empty());
    drop(held);
    drop(wait_for("launch after cleanup", 20, || {
        launch(s.path()).ok()
    }));
}

#[test]
fn team_lock_is_shared_between_launches_and_not_inherited() {
    let s = state();
    let la = launch(s.path()).unwrap();
    let lb = launch(s.path()).unwrap();
    for l in [&la, &lb] {
        let flags = rustix::io::fcntl_getfd(l).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    }
    let meta = std::fs::symlink_metadata(team_dir(s.path()).join(LOCK_NAME)).unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o777, 0o600);
}

#[test]
fn team_symlink_as_lock_file_is_refused_with_its_path() {
    let s = state();
    let target = marker_dir();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = team_dir(s.path()).join(LOCK_NAME);
    std::os::unix::fs::symlink(target.path().join("marker"), &link).unwrap();
    let err = launch(s.path()).unwrap_err();
    assert_eq!(err, TeamError::Symlink(link.display().to_string()));
    assert_marker(&target);
}

#[test]
fn team_cleanup_at_start_runs_on_its_own_thread() {
    let s = state();
    drop(launch(s.path()).unwrap());
    old_copy(s.path(), OLD);
    // A pass skips while the lock is held, and a child another test thread forks may hold a
    // copy of the lock fd for a moment: start passes until one removed OLD, within a deadline.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let handle = cleanup_at_start(s.path()).expect("thread started");
        assert_eq!(handle.thread().name(), Some("team-cleanup"));
        let done = handle.join().unwrap();
        if done.removed.contains(&OLD.to_string()) {
            break;
        }
        // No process names OLD, unless some own process cannot be read (everything stays).
        if !running_plugin_dirs().complete {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no start pass removed the old copy: {done:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!team_dir(s.path()).join(OLD).exists());
}
