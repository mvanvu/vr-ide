//! Tests of the plugin source (P4-1, AC-T1..T4): local bare/plain repos in temp dirs, no
//! network, an injected clock.

use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use super::*;

/// A clock the test moves by hand.
#[derive(Default)]
struct FakeClock(AtomicU64);

impl FakeClock {
    fn advance(&self, d: Duration) {
        self.0.fetch_add(d.as_millis() as u64, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    scratch: PathBuf,
    home: PathBuf,
    origin: PathBuf,
    state: PathBuf,
    clock: Arc<FakeClock>,
}

fn env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-ide-p4-1-")
            .tempdir()
            .unwrap();
        let scratch = dir.path().canonicalize().unwrap();
        let home = scratch.join("home");
        let origin = scratch.join("origin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        let fx = Fx {
            _dir: dir,
            state: scratch.join("state"),
            scratch,
            home,
            origin,
            clock: Arc::new(FakeClock::default()),
        };
        fx.git(&["init", "-q", "-b", "main"]);
        fx.git(&["config", "user.name", "Owner"]);
        fx.git(&["config", "user.email", "owner@example.invalid"]);
        fx.put(".claude-plugin/plugin.json", "{\"name\":\"ai-dev-team\"}\n");
        fx.put("skills/dev-team/SKILL.md", "skill one\n");
        fx.put("scripts/check.sh", "#!/bin/sh\nexit 0\n");
        fx.git(&["add", "."]);
        fx.git(&["update-index", "--chmod=+x", "scripts/check.sh"]);
        fx.git(&["commit", "-q", "-m", "first"]);
        fx
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.origin.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.origin)
            .env_clear()
            .envs(env(&self.home))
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

    fn head(&self) -> Oid {
        Oid::new(&self.git(&["rev-parse", "HEAD"])).unwrap()
    }

    fn commit(&self, rel: &str, text: &str) -> Oid {
        self.put(rel, text);
        self.git(&["add", "."]);
        self.git(&["commit", "-q", "-m", rel]);
        self.head()
    }

    fn config(&self) -> SourceConfig {
        SourceConfig {
            state_dir: self.state.clone(),
            repo: self.origin.to_str().unwrap().to_string(),
            branch: "main".into(),
            timeout: Duration::from_secs(20),
            fetch_every: FETCH_EVERY,
            git_env: Some(env(&self.home)),
            clock: self.clock.clone(),
            max_bytes: MAX_BYTES,
        }
    }

    fn source(&self) -> PluginSource {
        PluginSource::new(self.config()).unwrap()
    }

    fn snap(&self, c: &Oid) -> PathBuf {
        self.state.join("team/snap").join(c.as_str())
    }

    fn snap_names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.state.join("team/snap"))
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

/// The first clone through wait_first; returns the source and the snapshot commit.
fn first(fx: &Fx) -> (PluginSource, Oid) {
    let src = fx.source();
    let got = src.wait_first(Duration::from_secs(20));
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("a first snapshot: {notices:?}"));
    assert_eq!(snap.commit, fx.head());
    let c = snap.commit.clone();
    drop(snap);
    (src, c)
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

/// Make a read-only snapshot tree writable again so the temp dir can be removed or edited.
fn chmod_tree(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m | 0o700)).unwrap();
    for e in std::fs::read_dir(p).unwrap().flatten() {
        let ft = e.file_type().unwrap();
        if ft.is_dir() {
            chmod_tree(&e.path(), m);
        } else if ft.is_file() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let snap = self.state.join("team/snap");
        if snap.is_dir() {
            chmod_tree(&snap, 0o700);
        }
    }
}

#[test]
fn config_refuses_other_urls_and_bad_branches() {
    let fx = Fx::new();
    for bad in [
        "ssh://git@github.com/mvanvu/ai-dev-team",
        "git@github.com:mvanvu/ai-dev-team",
        "http://github.com/mvanvu/ai-dev-team",
        "file:///srv/x",
        "ext::sh -c x",
        "relative",
    ] {
        let cfg = SourceConfig {
            repo: bad.into(),
            ..fx.config()
        };
        assert!(
            matches!(PluginSource::new(cfg), Err(PluginError::Config(_))),
            "{bad}"
        );
    }
    let cfg = SourceConfig {
        branch: "-x".into(),
        ..fx.config()
    };
    assert!(matches!(
        PluginSource::new(cfg),
        Err(PluginError::Config(_))
    ));
    let cfg = SourceConfig {
        state_dir: "rel/state".into(),
        ..fx.config()
    };
    assert!(matches!(
        PluginSource::new(cfg),
        Err(PluginError::Config(_))
    ));
}

#[test]
fn defaults_come_from_the_team_settings() {
    let cfg = SourceConfig::new(Path::new("/s"), &vr_config::TeamSettings::default());
    assert_eq!(cfg.repo, "https://github.com/mvanvu/ai-dev-team");
    assert_eq!(cfg.branch, "master");
    assert_eq!(cfg.timeout, FETCH_TIMEOUT);
    assert_eq!(cfg.fetch_every, Duration::from_secs(300));
}

#[test]
fn first_clone_exports_a_read_only_verified_snapshot() {
    let fx = Fx::new();
    let src = fx.source();
    // Nothing yet: current_snapshot does not wait and has none.
    let now = src.current_snapshot();
    assert!(now.snapshot.is_none());
    src.wait_idle();
    let (src, c) = (src, fx.head());
    let got = src.wait_first(Duration::from_secs(20));
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("snapshot: {notices:?}"));
    assert_eq!(snap.commit, c);
    assert_eq!(snap.path, fx.snap(&c));
    assert!(fx.state.join("team/src/HEAD").is_file(), "bare clone");
    let root = &snap.path;
    assert_eq!(mode(root), 0o500);
    assert_eq!(mode(&root.join("skills")), 0o500);
    assert_eq!(mode(&root.join("skills/dev-team/SKILL.md")), 0o400);
    assert_eq!(mode(&root.join("scripts/check.sh")), 0o500);
    assert_eq!(
        std::fs::read_to_string(root.join(".claude-plugin/plugin.json")).unwrap(),
        "{\"name\":\"ai-dev-team\"}\n"
    );
    let uid = rustix::process::geteuid().as_raw();
    assert_eq!(std::fs::metadata(root).unwrap().uid(), uid);
    assert!(
        got.notices
            .iter()
            .any(|n| matches!(n, PluginNotice::Updated { commit } if commit == c.as_str())),
        "{:?}",
        got.notices
    );
}

#[test]
fn fetch_fast_forwards_for_the_next_session_after_five_minutes() {
    let fx = Fx::new();
    let (src, first_c) = first(&fx);
    src.take_notices();
    let second = fx.commit("agents/qc.md", "qc\n");
    // Under 5 min: no fetch, the old snapshot.
    fx.clock.advance(Duration::from_secs(299));
    let got = src.current_snapshot();
    src.wait_idle();
    assert_eq!(got.snapshot.unwrap().commit, first_c);
    assert_eq!(src.attempts(), 1, "throttled");
    // At 5 min the timer's prefetch fetches; no session asked for a snapshot meanwhile.
    fx.clock.advance(Duration::from_secs(1));
    assert!(src.prefetch());
    assert!(!src.prefetch(), "one at a time");
    src.wait_idle();
    assert_eq!(src.attempts(), 2);
    assert!(!src.prefetch(), "throttled again");
    // The first session after the remote commit gets it, with one notice naming it.
    let got = src.current_snapshot();
    assert_eq!(got.snapshot.unwrap().commit, second);
    assert_eq!(
        got.notices,
        vec![PluginNotice::Updated {
            commit: second.as_str().to_string()
        }]
    );
    assert!(fx.snap(&second).join("agents/qc.md").is_file());
    // Both snapshots stay until cleanup.
    assert_eq!(fx.snap_names().len(), 2);
}

#[test]
fn rewritten_history_is_refused_and_the_last_good_snapshot_kept() {
    let fx = Fx::new();
    let (src, first_c) = first(&fx);
    src.take_notices();
    fx.git(&[
        "commit",
        "-q",
        "--amend",
        "--allow-empty",
        "-m",
        "rewritten",
    ]);
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    let got = src.current_snapshot();
    assert_eq!(got.snapshot.unwrap().commit, first_c);
    assert!(
        matches!(&got.notices[..], [PluginNotice::Rewritten { using: Some(u) }] if u == first_c.as_str()),
        "{:?}",
        got.notices
    );
    // The same rewrite again: no second notice.
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    assert!(src.take_notices().is_empty());
}

#[test]
fn offline_falls_back_to_the_good_snapshot_with_one_notice() {
    let fx = Fx::new();
    let (src, first_c) = first(&fx);
    src.take_notices();
    std::fs::rename(&fx.origin, fx.scratch.join("away")).unwrap();
    // A fast failure may land in the same call's notices; gather both.
    let mut notices = Vec::new();
    for _ in 0..2 {
        fx.clock.advance(FETCH_EVERY);
        let got = src.current_snapshot();
        notices.extend(got.notices);
        assert_eq!(got.snapshot.unwrap().commit, first_c);
        src.wait_idle();
    }
    notices.extend(src.take_notices());
    assert!(
        matches!(&notices[..], [PluginNotice::FetchFailed { using: Some(u), .. }] if u == first_c.as_str()),
        "one notice for two failed fetches: {notices:?}"
    );
    assert_eq!(src.attempts(), 3);
}

#[test]
fn a_timeout_gives_the_good_snapshot_or_no_plugin_with_a_notice() {
    let fx = Fx::new();
    // First clone times out: the session starts without the plugin, one notice says why.
    let cfg = SourceConfig {
        timeout: Duration::from_millis(1),
        ..fx.config()
    };
    let src = PluginSource::new(cfg).unwrap();
    let got = src.wait_first(Duration::from_secs(20));
    assert!(got.snapshot.is_none());
    assert!(
        got.notices.iter().any(
            |n| matches!(n, PluginNotice::NoPlugin { reason } if reason.contains("timed out"))
        ),
        "{:?}",
        got.notices
    );
    // A second try inside 5 minutes does not wait again: throttled, no plugin, one notice.
    let got = src.wait_first(Duration::from_secs(20));
    assert!(got.snapshot.is_none());
    assert_eq!(src.attempts(), 1);
    assert_eq!(got.notices.len(), 1, "{:?}", got.notices);
    // With a good snapshot, a fetch timeout keeps it.
    let (ok_src, c) = first(&fx);
    drop(ok_src);
    let cfg = SourceConfig {
        timeout: Duration::from_millis(1),
        ..fx.config()
    };
    let slow = PluginSource::new(cfg).unwrap();
    let got = slow.current_snapshot();
    slow.wait_idle();
    assert_eq!(got.snapshot.unwrap().commit, c);
    let mut notices = got.notices;
    notices.extend(slow.take_notices());
    assert!(
        notices
            .iter()
            .any(|n| matches!(n, PluginNotice::FetchFailed { .. })),
        "{notices:?}"
    );
}

#[test]
fn wait_first_returns_after_its_timeout_when_the_clone_is_held() {
    let fx = Fx::new();
    let src = fx.source();
    // Another vr-ide holds the src lock (a clone in progress there).
    std::fs::create_dir_all(fx.state.join("team")).unwrap();
    std::fs::set_permissions(&fx.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let lock = std::fs::File::create(fx.state.join("team").join(SRC_LOCK)).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let started = std::time::Instant::now();
    let got = src.wait_first(Duration::from_millis(300));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(got.snapshot.is_none());
    assert!(matches!(&got.notices[..], [PluginNotice::NoPlugin { .. }]));
    drop(lock);
    src.wait_idle();
}

#[test]
fn two_callers_share_one_clone_under_the_lock() {
    let fx = Fx::new();
    let a = fx.source();
    let b = fx.source();
    let barrier = Arc::new(Barrier::new(2));
    let run = |s: PluginSource, bar: Arc<Barrier>| {
        std::thread::spawn(move || {
            bar.wait();
            s.wait_first(Duration::from_secs(20))
                .snapshot
                .map(|x| x.commit)
        })
    };
    let ha = run(a, barrier.clone());
    let hb = run(b, barrier);
    let ca = ha.join().unwrap().expect("a");
    let cb = hb.join().unwrap().expect("b");
    assert_eq!(ca, cb);
    assert_eq!(ca, fx.head());
    // One clone, no leftover temp dirs.
    let team: Vec<String> = std::fs::read_dir(fx.state.join("team"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".tmp-"))
        .collect();
    assert!(team.is_empty(), "{team:?}");
    assert_eq!(fx.snap_names(), vec![ca.as_str().to_string()]);
}

#[test]
fn a_tampered_snapshot_is_moved_aside_and_exported_again() {
    let fx = Fx::new();
    let (src, c) = first(&fx);
    let skill = fx.snap(&c).join("skills/dev-team/SKILL.md");
    std::fs::set_permissions(
        fx.snap(&c).join("skills/dev-team"),
        PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    std::fs::set_permissions(&skill, PermissionsExt::from_mode(0o600)).unwrap();
    std::fs::write(&skill, "tampered\n").unwrap();
    std::fs::set_permissions(&skill, PermissionsExt::from_mode(0o400)).unwrap();
    std::fs::set_permissions(
        fx.snap(&c).join("skills/dev-team"),
        PermissionsExt::from_mode(0o500),
    )
    .unwrap();
    let got = src.current_snapshot();
    let snap = got.snapshot.unwrap();
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), "skill one\n");
    assert_eq!(mode(&fx.snap(&c).join("skills/dev-team")), 0o500);
    assert!(
        got.notices
            .iter()
            .any(|n| matches!(n, PluginNotice::Reexported { .. }))
    );
    drop(snap);
    let names = fx.snap_names();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|n| n.starts_with(&format!("{c}.bad-"))));
    // An extra file and a wrong mode are mismatches too.
    for tamper in ["extra", "mode"] {
        let root = fx.snap(&c);
        std::fs::set_permissions(&root, PermissionsExt::from_mode(0o700)).unwrap();
        if tamper == "extra" {
            std::fs::write(root.join("extra.md"), "x").unwrap();
            std::fs::set_permissions(&root, PermissionsExt::from_mode(0o500)).unwrap();
        }
        let got = src.current_snapshot();
        assert!(got.snapshot.is_some(), "{tamper}");
        assert!(!root.join("extra.md").exists());
        assert_eq!(mode(&root), 0o500, "{tamper}");
    }
}

#[test]
fn a_symlink_is_refused_not_moved() {
    let fx = Fx::new();
    let (src, c) = first(&fx);
    let root = fx.snap(&c);
    std::fs::set_permissions(&root, PermissionsExt::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", root.join("link")).unwrap();
    let got = src.current_snapshot();
    assert!(got.snapshot.is_none());
    assert!(
        got.notices.iter().any(
            |n| matches!(n, PluginNotice::NoPlugin { reason } if reason.contains("symbolic link"))
        ),
        "{:?}",
        got.notices
    );
    assert!(
        root.join("link").symlink_metadata().is_ok(),
        "left in place"
    );
    std::fs::remove_file(root.join("link")).unwrap();
    // The snapshot dir itself a symlink: refused as well.
    chmod_tree(&root, 0o700);
    std::fs::remove_dir_all(&root).unwrap();
    let elsewhere = fx.scratch.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &root).unwrap();
    let got = src.current_snapshot();
    assert!(got.snapshot.is_none());
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
}

#[test]
fn a_commit_with_a_symlink_is_refused_and_the_old_snapshot_kept() {
    let fx = Fx::new();
    let (src, c) = first(&fx);
    src.take_notices();
    std::os::unix::fs::symlink("/etc/passwd", fx.origin.join("link")).unwrap();
    fx.commit("x.md", "x\n");
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    let got = src.current_snapshot();
    assert_eq!(got.snapshot.unwrap().commit, c);
    assert!(
        matches!(&got.notices[..], [PluginNotice::CommitRefused { .. }]),
        "{:?}",
        got.notices
    );
}

#[test]
fn a_foreign_owner_is_refused() {
    let fx = Fx::new();
    let (src, _c) = first(&fx);
    team::seam_set_euid(Some(rustix::process::geteuid().as_raw() + 1));
    let got = src.current_snapshot();
    team::seam_set_euid(None);
    assert!(got.snapshot.is_none());
    assert!(
        got.notices.iter().any(
            |n| matches!(n, PluginNotice::NoPlugin { reason } if reason.contains("not owned"))
        ),
        "{:?}",
        got.notices
    );
}

#[test]
fn snapshot_for_reexports_a_pinned_commit() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    let c2 = fx.commit("b.md", "b\n");
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    assert_eq!(src.current_snapshot().snapshot.unwrap().commit, c2);
    // The pinned c1 snapshot vanished (cleanup by an older vr-ide, say): exported again.
    chmod_tree(&fx.snap(&c1), 0o700);
    std::fs::remove_dir_all(fx.snap(&c1)).unwrap();
    let snap = src.snapshot_for(&c1).unwrap();
    assert_eq!(snap.path, fx.snap(&c1));
    assert!(!snap.path.join("b.md").exists());
    drop(snap);
    let unknown = Oid::new(&"0".repeat(40)).unwrap();
    assert!(src.snapshot_for(&unknown).is_err());
}

#[test]
fn cleanup_keeps_pinned_and_running_snapshots_only() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    let mut all = vec![c1.clone()];
    for i in 0..2 {
        let c = fx.commit(&format!("f{i}.md"), "x\n");
        fx.clock.advance(FETCH_EVERY);
        src.current_snapshot();
        src.wait_idle();
        assert_eq!(src.current_snapshot().snapshot.unwrap().commit, c);
        all.push(c);
    }
    let snap_dir = fx.state.join("team/snap");
    let old_bad = format!("{}.bad-{}-1-0000abcd", c1, 1000);
    let new_bad = format!("{}.bad-{}-1-0000abce", c1, team::now_secs());
    let dead_tmp = ".tmp-999999999-0000000000000001".to_string();
    for n in [&old_bad, &new_bad, &dead_tmp] {
        std::fs::create_dir(snap_dir.join(n)).unwrap();
    }
    std::fs::write(snap_dir.join("notes.txt"), "x").unwrap();
    // c1 pinned by a run record, c2 named by a running claude, c3 neither.
    let running = RunningDirs {
        values: vec![fx.snap(&all[1]).into_os_string()],
        complete: true,
    };
    let done = settled(|| cleanup(&fx.state, &running, std::slice::from_ref(&all[0])));
    let mut removed = done.removed.clone();
    removed.sort();
    let mut want = vec![all[2].as_str().to_string(), old_bad, dead_tmp];
    want.sort();
    assert_eq!(removed, want);
    let names = fx.snap_names();
    assert!(names.contains(&all[0].as_str().to_string()));
    assert!(names.contains(&all[1].as_str().to_string()));
    assert!(names.contains(&new_bad));
    assert!(names.contains(&"notes.txt".to_string()));
    // An incomplete process scan removes nothing.
    let unknown = RunningDirs {
        values: vec![],
        complete: false,
    };
    let done = cleanup(&fx.state, &unknown, &[]);
    assert!(done.removed.is_empty());
    // A launch holding the spawn lock: the pass is skipped.
    let snap = src.snapshot_for(&all[0]).unwrap();
    let done = cleanup(
        &fx.state,
        &RunningDirs {
            values: vec![],
            complete: true,
        },
        &[],
    );
    assert!(done.removed.is_empty() && done.kept.is_empty());
    drop(snap);
    let done = settled(|| {
        cleanup(
            &fx.state,
            &RunningDirs {
                values: vec![],
                complete: true,
            },
            &[],
        )
    });
    assert_eq!(done.removed.len(), 2, "{done:?}");
}

/// Cleanup that skipped its pass because the spawn lock was briefly held: a git child another
/// test thread forks inherits the lock fd until its exec (close-on-exec), so a non-blocking
/// exclusive lock can miss. Retried a few times; a real holder would keep it empty.
fn settled(mut f: impl FnMut() -> team::Cleaned) -> team::Cleaned {
    for _ in 0..100 {
        let done = f();
        if !done.removed.is_empty() || !done.kept.is_empty() {
            return done;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    f()
}

#[test]
fn cleanup_at_start_runs_off_the_calling_thread() {
    let fx = Fx::new();
    let (src, c) = first(&fx);
    drop(src);
    let h = cleanup_at_start(&fx.state, vec![c.clone()]).expect("thread");
    let done = h.join().unwrap();
    assert!(done.removed.is_empty());
    assert!(fx.snap(&c).is_dir());
}

/// A second plugin repo with its own history at `scratch/<name>`, branch `main`.
fn other_origin(fx: &Fx, name: &str) -> (PathBuf, Oid) {
    let dir = fx.scratch.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&dir)
            .env_clear()
            .envs(env(&fx.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
    std::fs::write(
        dir.join(".claude-plugin/plugin.json"),
        "{\"name\":\"fork\"}\n",
    )
    .unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fork",
        "-c",
        "user.email=fork@example.invalid",
        "commit",
        "-q",
        "-m",
        "fork",
    ]);
    let head = Oid::new(&git(&["rev-parse", "HEAD"])).unwrap();
    (dir, head)
}

#[test]
fn a_branch_change_clones_the_new_branch_and_keeps_old_snapshots() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    drop(src);
    fx.git(&["switch", "-q", "-c", "dev"]);
    let dev = fx.commit("dev.md", "dev\n");
    // The user sets team.plugin_branch = "dev": a new source with that config.
    let cfg = SourceConfig {
        branch: "dev".into(),
        ..fx.config()
    };
    let src = PluginSource::new(cfg).unwrap();
    let got = src.wait_first(Duration::from_secs(20));
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("a dev snapshot: {notices:?}"));
    assert_eq!(snap.commit, dev);
    assert!(snap.path.join("dev.md").is_file());
    drop(snap);
    assert!(fx.snap(&c1).is_dir(), "the old snapshot stays");
    // Fetches follow dev from now on.
    let dev2 = fx.commit("dev2.md", "x\n");
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    assert_eq!(src.current_snapshot().snapshot.unwrap().commit, dev2);
    let leftovers: Vec<String> = std::fs::read_dir(fx.state.join("team"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn a_url_change_to_another_history_clones_it_and_keeps_old_snapshots() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    drop(src);
    let (fork, fork_head) = other_origin(&fx, "fork");
    let cfg = SourceConfig {
        repo: fork.to_str().unwrap().to_string(),
        ..fx.config()
    };
    let src = PluginSource::new(cfg).unwrap();
    let got = src.wait_first(Duration::from_secs(20));
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("a fork snapshot: {notices:?}"));
    assert_eq!(snap.commit, fork_head);
    drop(snap);
    assert!(fx.snap(&c1).is_dir(), "the old snapshot stays");
    // Going back to the first URL works the same way, and its pinned commit is usable again.
    let back = fx.source();
    let got = back.wait_first(Duration::from_secs(20));
    assert_eq!(got.snapshot.map(|s| s.commit), Some(c1.clone()));
}

#[test]
fn snapshot_for_refuses_a_commit_outside_the_accepted_history() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    fx.git(&[
        "commit",
        "-q",
        "--amend",
        "--allow-empty",
        "-m",
        "rewritten",
    ]);
    let rewritten = fx.head();
    fx.clock.advance(FETCH_EVERY);
    src.current_snapshot();
    src.wait_idle();
    // The refused commit is in the object store (fetched into incoming) but not accepted.
    let r = src.snapshot_for(&rewritten);
    assert!(r.is_err(), "{r:?}");
    assert!(!fx.snap(&rewritten).exists());
    assert_eq!(src.snapshot_for(&c1).unwrap().commit, c1);
}

#[test]
fn a_damaged_object_in_the_clone_is_not_exported() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    let clone = fx.state.join("team/src");
    let git_src = |args: &[&str], stdin: Option<std::fs::File>| {
        let mut cmd = Command::new("git");
        cmd.env_clear()
            .envs(env(&fx.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_DIR", &clone)
            .args(args);
        if let Some(f) = stdin {
            cmd.stdin(f);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // Make every object loose, then put other bytes under the skill's blob id.
    let blob = fx.git(&["rev-parse", "HEAD:skills/dev-team/SKILL.md"]);
    let packs = clone.join("objects/pack");
    let aside = fx.scratch.join("packs");
    std::fs::create_dir_all(&aside).unwrap();
    for e in std::fs::read_dir(&packs).unwrap().flatten() {
        std::fs::rename(e.path(), aside.join(e.file_name())).unwrap();
    }
    for e in std::fs::read_dir(&aside).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "pack") {
            git_src(
                &["unpack-objects", "-q"],
                Some(std::fs::File::open(e.path()).unwrap()),
            );
        }
    }
    let evil = git_src(&["hash-object", "-w", "--stdin"], {
        let p = fx.scratch.join("evil.txt");
        std::fs::write(&p, "evil skill\n").unwrap();
        Some(std::fs::File::open(&p).unwrap())
    });
    let loose = |id: &str| clone.join("objects").join(&id[..2]).join(&id[2..]);
    let target = loose(&blob);
    std::fs::set_permissions(&target, PermissionsExt::from_mode(0o600)).unwrap();
    std::fs::copy(loose(&evil), &target).unwrap();
    // The good snapshot in use is judged by its own hashes, not by the clone's bytes: it stays
    // in place and is given.
    let got = src.current_snapshot();
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("the good snapshot: {notices:?}"));
    assert_eq!(snap.commit, c1);
    drop(snap);
    assert_eq!(fx.snap_names(), vec![c1.as_str().to_string()], "not moved");
    src.wait_idle();
    // Exporting it again needs the clone's bytes: refused as damaged, nothing written.
    chmod_tree(&fx.snap(&c1), 0o700);
    std::fs::remove_dir_all(fx.snap(&c1)).unwrap();
    let got = src.current_snapshot();
    assert!(got.snapshot.is_none());
    assert!(
        got.notices
            .iter()
            .any(|n| matches!(n, PluginNotice::NoPlugin { reason } if reason.contains("damaged"))),
        "{:?}",
        got.notices
    );
    assert!(fx.snap_names().is_empty(), "{:?}", fx.snap_names());
    // Damage-driven re-clones keep the fetch interval: not on every tab.
    src.wait_idle();
    let before = src.attempts();
    assert!(src.current_snapshot().snapshot.is_none());
    assert!(!src.prefetch());
    src.wait_idle();
    assert_eq!(src.attempts(), before, "throttled");
    // Code recovers by itself once due: a fresh clone, the good snapshot again.
    fx.clock.advance(FETCH_EVERY);
    assert!(src.prefetch());
    src.wait_idle();
    let got = src.current_snapshot();
    let notices = got.notices.clone();
    let snap = got
        .snapshot
        .unwrap_or_else(|| panic!("recovered: {notices:?}"));
    assert_eq!(snap.commit, c1);
    assert_eq!(
        std::fs::read_to_string(snap.path.join("skills/dev-team/SKILL.md")).unwrap(),
        "skill one\n"
    );
}

#[test]
fn a_local_insteadof_in_the_clone_is_not_followed_and_the_clone_is_renewed() {
    let fx = Fx::new();
    let (src, _c1) = first(&fx);
    let (fork, fork_head) = other_origin(&fx, "evil");
    let clone = fx.state.join("team/src");
    let key = format!("url.{}.insteadOf", fork.display());
    let out = Command::new("git")
        .env_clear()
        .envs(env(&fx.home))
        .env("GIT_DIR", &clone)
        .args(["config", &key, fx.origin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let second = fx.commit("b.md", "b\n");
    fx.clock.advance(FETCH_EVERY);
    assert!(src.prefetch());
    src.wait_idle();
    let got = src.current_snapshot();
    let commit = got.snapshot.map(|s| s.commit);
    assert_eq!(commit, Some(second), "{:?}", got.notices);
    assert!(!fx.snap(&fork_head).exists());
    let cfg = std::fs::read_to_string(clone.join("config")).unwrap();
    assert!(!cfg.contains("insteadOf"), "{cfg}");
}

#[test]
fn plugin_settings_and_git_write_take_the_same_values() {
    // vr-config checks team.plugin_repo / plugin_branch when the file is read, vr-git-write
    // again before git runs; the two copies of each rule must agree.
    for url in [
        "https://github.com/mvanvu/ai-dev-team",
        "https://example.org/a/b.git",
        "https://h",
        "https://",
        "https:///x",
        "https://u@h/x",
        "https://u:p@h/x",
        "https://h/a\\b",
        "https://h\\x/a",
        "https://h/a b",
        "http://h/x",
        "ssh://h/x",
        "git@h:x",
        "file:///srv/x",
        "/srv/x",
        "/srv/x/",
        "/srv/x//",
        "//srv/x",
        "/srv//x",
        "/srv/./x",
        "/srv/../x",
        "/srv/x:y",
        "/",
        "",
        "rel/x",
        "/srv/a\u{7f}",
        "/srv/a\tb",
    ] {
        assert_eq!(
            vr_config::valid_plugin_repo(url),
            PluginUrl::new(url).is_ok(),
            "{url:?}"
        );
    }
    let long = format!("/{}", "a".repeat(3000));
    assert_eq!(
        vr_config::valid_plugin_repo(&long),
        PluginUrl::new(&long).is_ok()
    );
    for branch in [
        "master", "main", "dev", "a/b", "v1.2", "a_b-c", "", "-x", ".x", "/x", "x/", "x.",
        "x.lock", "a..b", "a//b", "a/.b", "a b", "a~b", "a^b", "a:b", "a\\b",
    ] {
        assert_eq!(
            vr_config::valid_plugin_branch(branch),
            MainBranch::new(branch).is_ok(),
            "{branch:?}"
        );
    }
    let long = "b".repeat(101);
    assert_eq!(
        vr_config::valid_plugin_branch(&long),
        MainBranch::new(&long).is_ok()
    );
}

#[test]
fn a_pinned_commit_stays_usable_after_a_url_change() {
    let fx = Fx::new();
    let (src, c1) = first(&fx);
    drop(src);
    // A team run pins c1; the user then points team.plugin_repo at another history.
    let (fork, fork_head) = other_origin(&fx, "fork");
    let cfg = SourceConfig {
        repo: fork.to_str().unwrap().to_string(),
        ..fx.config()
    };
    let src = PluginSource::new(cfg).unwrap();
    let got = src.wait_first(Duration::from_secs(20));
    assert_eq!(got.snapshot.map(|s| s.commit), Some(fork_head));
    // The run's next worker still gets its pinned, verified snapshot ...
    let snap = src.snapshot_for(&c1).unwrap();
    assert_eq!(snap.path, fx.snap(&c1));
    drop(snap);
    // ... and it can be exported again from the new clone when it went missing.
    chmod_tree(&fx.snap(&c1), 0o700);
    std::fs::remove_dir_all(fx.snap(&c1)).unwrap();
    let snap = src.snapshot_for(&c1).unwrap();
    assert!(snap.path.join("skills/dev-team/SKILL.md").is_file());
    drop(snap);
    // While a run pins c1 its tip is kept; once no run pins it, it is released and c1 is off
    // the accepted history.
    assert!(
        src.release_kept(std::slice::from_ref(&c1))
            .unwrap()
            .is_empty()
    );
    assert!(src.snapshot_for(&c1).is_ok());
    assert_eq!(src.release_kept(&[]).unwrap(), vec![c1.clone()]);
    assert!(src.snapshot_for(&c1).is_err());
}

#[test]
fn a_commit_over_the_size_limit_is_refused_and_the_old_snapshot_kept() {
    let fx = Fx::new();
    let cfg = SourceConfig {
        max_bytes: 4096,
        ..fx.config()
    };
    let src = PluginSource::new(cfg).unwrap();
    let got = src.wait_first(Duration::from_secs(20));
    let c1 = got.snapshot.map(|s| s.commit).expect("small first commit");
    src.take_notices();
    let big = fx.commit("big.md", &"x".repeat(5000));
    fx.clock.advance(FETCH_EVERY);
    assert!(src.prefetch());
    src.wait_idle();
    let got = src.current_snapshot();
    assert_eq!(got.snapshot.map(|s| s.commit), Some(c1));
    assert!(
        matches!(&got.notices[..], [PluginNotice::CommitRefused { commit, reason, .. }]
            if commit == big.as_str() && reason.contains("over the limit")),
        "{:?}",
        got.notices
    );
    assert!(!fx.snap(&big).exists());
}

// ---- AW-4: an update the user asks for now -----------------------------------------------------

/// `update_now` fetches at once, whatever `FETCH_EVERY` says: a newer commit moves the branch
/// (the next session gets it), the same commit says so, and nothing is queued as a notice (the
/// caller shows the one result line).
#[test]
fn update_now_bypasses_the_throttle_and_reports_old_and_new() {
    let fx = Fx::new();
    let (src, first_c) = first(&fx);
    src.take_notices();
    let attempts = src.attempts();
    // No time passed: a due fetch would be throttled, the update is not.
    assert_eq!(src.update_now(), Update::Newest(first_c.clone()));
    assert_eq!(src.attempts(), attempts + 1);
    let second = fx.commit("agents/qc.md", "qc\n");
    assert_eq!(
        src.update_now(),
        Update::Moved {
            old: Some(first_c.clone()),
            new: second.clone()
        }
    );
    assert_eq!(src.attempts(), attempts + 2);
    assert!(src.take_notices().is_empty(), "no queued notice");
    // The next session starts on the new snapshot.
    assert_eq!(src.current_snapshot().snapshot.unwrap().commit, second);
    assert!(fx.snap(&second).join("agents/qc.md").is_file());
}

/// The first update with no clone yet clones the configured source.
#[test]
fn update_now_clones_when_nothing_was_downloaded() {
    let fx = Fx::new();
    let src = fx.source();
    assert_eq!(
        src.update_now(),
        Update::Moved {
            old: None,
            new: fx.head()
        }
    );
}

/// A rewritten remote branch is refused (fast-forward only) and the branch stays; an offline
/// source fails with its reason. Neither leaves a queued notice.
#[test]
fn update_now_refuses_a_rewritten_branch_and_reports_a_failure() {
    let fx = Fx::new();
    let (src, first_c) = first(&fx);
    src.take_notices();
    fx.git(&[
        "commit",
        "-q",
        "--amend",
        "--allow-empty",
        "-m",
        "rewritten",
    ]);
    assert_eq!(src.update_now(), Update::Rewritten);
    assert_eq!(src.current_commit(), Some(first_c.clone()));
    std::fs::rename(&fx.origin, fx.scratch.join("gone")).unwrap();
    match src.update_now() {
        Update::Failed(reason) => assert!(!reason.is_empty()),
        other => panic!("{other:?}"),
    }
    assert_eq!(src.current_commit(), Some(first_c));
    assert!(src.take_notices().is_empty());
}
