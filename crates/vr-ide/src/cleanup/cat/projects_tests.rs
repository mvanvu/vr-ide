//! DC5 tests: project build output (AC-C1' cargo, AC-C3, D128, D129, SEC-C1, SEC-C4). Temp
//! dirs and temp git repos only; the process scan and the open-window list are fakes unless a
//! test says otherwise. Nothing here runs cargo, npm or the real cleanup on a real folder.

use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use vr_config::{CleanupMode, CleanupSettings};

use super::*;
use crate::cleanup::cat::{ToolEnv, view_categories};
use crate::cleanup::probe::{Psi, RealClock};
use crate::cleanup::tests::FakeProbes;
use crate::cleanup::{Ctx, DIR, SCAN_BOX};
use crate::supervise::watchdog::Watchdog;

// ---- fixtures -------------------------------------------------------------------------------

/// The empty home folder of the fixtures' git (and of the scan's children).
const HOME: &str = "home";
/// The binary of a fixture target (both layouts).
const BIN: &str = "debug/x";
/// A fingerprint file of the current cargo layout.
const NEW_FP: &str = "debug/build/x/0a1b2c3d/fingerprint/lib-x";

/// Runs git for a fixture (never in a real repo of this machine); the user's own git config is
/// never read. Auto maintenance and gc are off so no detached git process outlives a call and
/// creates or removes files (`objects/maintenance.lock`) while a test snapshots the tree.
fn git(dir: &Path, args: &[&str]) -> String {
    let home = dir
        .ancestors()
        .map(|a| a.join(HOME))
        .find(|h| h.is_dir())
        .expect("git runs only inside a fixture");
    let mut cmd = std::process::Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") || k == "XDG_CONFIG_HOME" {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .env("HOME", &home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
            "-c",
            "gc.autoDetach=false",
            "-C",
        ])
        .arg(dir)
        .args(args)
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

/// Sets the mtime of `p` itself (a link's own, never what it points to).
fn set_mtime(p: &Path, t: SystemTime) {
    use rustix::fs::{AtFlags, Timespec, Timestamps, UTIME_OMIT};
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    let ts = Timestamps {
        last_access: Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_OMIT,
        },
        last_modification: Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: 0,
        },
    };
    rustix::fs::utimensat(rustix::fs::CWD, p, &ts, AtFlags::SYMLINK_NOFOLLOW).unwrap();
}

fn days_ago(d: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(d * 86_400)
}

/// `root` and everything below it (links left alone) get the mtime `t`.
fn age_tree(root: &Path, t: SystemTime) {
    let mut stack = vec![root.to_path_buf()];
    let mut dirs = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                set_mtime(&e.path(), t);
            }
        }
        dirs.push(d);
    }
    for d in dirs.iter().rev() {
        set_mtime(d, t);
    }
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Every path below `root` (links not followed), sorted.
fn tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            out.push(
                e.path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            }
        }
    }
    out.sort();
    out
}

struct Rig {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    code: PathBuf,
    ctx: Ctx,
    env: ToolEnv,
    probes: Arc<FakeProbes>,
    in_use: Mutex<InUse>,
    open: Mutex<OpenRoots>,
    /// How many times the process scan and the window list were read.
    reads: Mutex<(usize, usize)>,
}

fn free() -> InUse {
    InUse {
        complete: true,
        ..InUse::default()
    }
}

fn none_open() -> OpenRoots {
    OpenRoots {
        roots: Vec::new(),
        complete: true,
    }
}

impl Rig {
    fn new() -> Rig {
        let tmp = crate::tmp_tests::short_dir(".tmp");
        let base = tmp.path().canonicalize().unwrap();
        let code = base.join("code");
        std::fs::create_dir_all(base.join(HOME)).unwrap();
        std::fs::create_dir_all(&code).unwrap();
        let dir = base.join("state").join(DIR);
        fsx::ensure_state_dir(&dir).unwrap();
        let probes = Arc::new(FakeProbes::default());
        let settings = CleanupSettings {
            code_roots: vec![code.to_string_lossy().into_owned()],
            ..CleanupSettings::default()
        };
        let ctx = Ctx {
            dir,
            clock: Arc::new(RealClock),
            probes: probes.clone(),
            input: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            last_input: None,
            settings,
            floor: 20 << 30,
            roots: Vec::new(),
            dog: Watchdog::new(),
        };
        let home = base.join(HOME);
        let env = ToolEnv::from_vars([
            ("PATH", "/usr/bin:/bin"),
            ("HOME", home.to_str().unwrap()),
            ("GIT_DIR", "/elsewhere/.git"),
            ("GIT_WORK_TREE", "/elsewhere"),
            ("CARGO_TARGET_DIR", "/elsewhere/target"),
        ]);
        Rig {
            _tmp: tmp,
            base,
            code,
            ctx,
            env,
            probes,
            in_use: Mutex::new(free()),
            open: Mutex::new(none_open()),
            reads: Mutex::new((0, 0)),
        }
    }

    /// A cargo project `code/<rel>` (its own git repo ignoring `/target`) with a target last
    /// built 30 days ago, in the layout cargo writes today: `build/<pkg>/<hash>/{fingerprint,
    /// out}`, `incremental/` and the binary; no `deps/`, no `.fingerprint/`.
    fn cargo(&self, rel: &str) -> PathBuf {
        let t = self.cargo_project(rel);
        write(&t.join(BIN), &"x".repeat(8192));
        write(&t.join(NEW_FP), "fp");
        write(&t.join("debug/build/x/0a1b2c3d/out/gen.rs"), "// gen");
        write(&t.join("debug/incremental/x-1/s-1/query-cache.bin"), "q");
        age_tree(&t, days_ago(30));
        t
    }

    /// The same in the layout of older cargo: `deps/`, `.fingerprint/<pkg>-<hash>/` and
    /// `build/<pkg>-<hash>/out`.
    fn cargo_old(&self, rel: &str) -> PathBuf {
        let t = self.cargo_project(rel);
        write(&t.join(BIN), &"x".repeat(8192));
        write(&t.join("debug/deps/libx-1.rlib"), &"x".repeat(8192));
        write(&t.join("debug/.fingerprint/x-1/lib-x"), "fp");
        write(&t.join("debug/build/x-1/out/gen.rs"), "// gen");
        age_tree(&t, days_ago(30));
        t
    }

    /// The repo of [`Rig::cargo`] with a `target/` holding only its `CACHEDIR.TAG`.
    fn cargo_project(&self, rel: &str) -> PathBuf {
        let dir = self.code.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        write(&dir.join("Cargo.toml"), "[package]\nname = \"x\"\n");
        write(&dir.join("src/main.rs"), "fn main() {}\n");
        write(&dir.join(".gitignore"), "/target\n");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        let t = dir.join("target");
        write(
            &t.join(CACHEDIR_TAG),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        );
        t
    }

    /// A git repo `code/<repo>` ignoring `node_modules/` with a node project in `<sub>` whose
    /// install is 40 days old.
    fn node(&self, repo: &str, sub: &str) -> PathBuf {
        let r = self.code.join(repo);
        std::fs::create_dir_all(&r).unwrap();
        git(&r, &["init", "-q", "-b", "main"]);
        write(&r.join(".gitignore"), "node_modules/\n");
        let p = if sub.is_empty() {
            r.clone()
        } else {
            r.join(sub)
        };
        write(&p.join("package.json"), "{}\n");
        write(&p.join("package-lock.json"), "{}\n");
        git(&r, &["add", "-A"]);
        git(&r, &["commit", "-q", "-m", "init"]);
        let nm = p.join(NODE);
        write(&nm.join("left-pad/index.js"), &"y".repeat(4096));
        write(&nm.join(".package-lock.json"), "{}\n");
        age_tree(&nm, days_ago(40));
        for f in ["package.json", "package-lock.json"] {
            set_mtime(&p.join(f), days_ago(40));
        }
        set_mtime(&r.join(".git/index"), days_ago(40));
        nm
    }

    fn cx(&self) -> Cx<'_> {
        Cx {
            ctx: &self.ctx,
            env: &self.env,
        }
    }

    fn throttle(&self, deadline: Instant) -> Throttle {
        Throttle::with_baseline(
            Arc::new(RealClock),
            self.probes.clone(),
            Arc::clone(&self.ctx.input),
            Arc::clone(&self.ctx.stop),
            deadline,
            Psi {
                io: Some(1.0),
                cpu: Some(5.0),
            },
        )
    }

    fn log(&self) -> Log {
        Log::open(&self.ctx.dir, now_secs(), 0).unwrap()
    }

    fn with_env<R>(&self, f: impl FnOnce(&Env) -> R) -> R {
        let in_use = || {
            self.reads.lock().unwrap().0 += 1;
            self.in_use.lock().unwrap().clone()
        };
        let open = || {
            self.reads.lock().unwrap().1 += 1;
            self.open.lock().unwrap().clone()
        };
        let env = Env {
            in_use: &in_use,
            open_roots: &open,
            recent: Vec::new(),
            home: Some(self.base.join(HOME)),
        };
        f(&env)
    }

    fn scan_until(&self, deadline: Instant) -> Vec<Listing> {
        let mut th = self.throttle(deadline);
        let mut log = self.log();
        self.with_env(|env| scan_with(&self.cx(), &mut th, &mut log, env))
    }

    fn scan(&self) -> Vec<Listing> {
        self.scan_until(Instant::now() + SCAN_BOX)
    }

    fn clean(&self, item: &Item) -> Outcome {
        let mut th = self.throttle(Instant::now() + Duration::from_secs(120));
        let mut log = self.log();
        self.with_env(|env| clean_with(&self.cx(), item, &mut th, &mut log, env))
    }

    fn log_text(&self) -> String {
        let mut s = String::new();
        for e in std::fs::read_dir(&self.ctx.dir).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("log-") {
                s += &std::fs::read_to_string(e.path()).unwrap();
            }
        }
        s
    }

    fn trash(&self) -> Vec<fsx::TrashEntry> {
        fsx::trash_read(&self.ctx.dir).unwrap()
    }
}

fn items<'a>(l: &'a [Listing], id: &str) -> &'a [Item] {
    match &l
        .iter()
        .find(|x| x.id == id)
        .unwrap_or_else(|| panic!("{id}: {l:?}"))
        .row
    {
        Row::Items(v) => v,
        other => panic!("{id}: {other:?}"),
    }
}

fn one<'a>(l: &'a [Listing], id: &str, path: &Path) -> &'a Item {
    let want = path.to_string_lossy();
    items(l, id)
        .iter()
        .find(|i| i.key.ends_with(&format!(":{want}")))
        .unwrap_or_else(|| panic!("{} not listed in {l:?}", path.display()))
}

fn listed_paths(l: &[Listing], id: &str) -> Vec<String> {
    items(l, id)
        .iter()
        .map(|i| i.key.splitn(3, ':').nth(2).unwrap().to_owned())
        .collect()
}

fn blocked_why(l: &[Listing], id: &str, path: &Path) -> String {
    one(l, id, path)
        .blocked
        .clone()
        .unwrap_or_else(|| panic!("{} is not blocked", path.display()))
}

// ---- AC-C1' (cargo) -------------------------------------------------------------------------

/// D218 (the view's age column): a listed target carries its age, the newest change under it
/// (the rig dates the whole tree 30 days back).
#[test]
fn a_listed_target_carries_its_age() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let l = rig.scan();
    let age = one(&l, CARGO, &t).age.expect("a listed target has an age");
    assert_eq!(age / 86_400, 30, "age {age} s");
}

/// AC-D3: a project item's reading is the free space where its folder is, read the same way
/// before and after (the folder's parent survives the removal); an item of another category
/// or with a broken key is not measured.
#[test]
fn the_reading_of_a_project_item_is_the_free_space_at_its_parent() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let l = rig.scan();
    let it = one(&l, CARGO, &t).clone();
    let now = Instant::now();
    let projects = Projects;
    *rig.probes.free.lock().unwrap() = Some(7 << 30);
    assert_eq!(
        projects.reading(&rig.cx(), &it, now, Moment::Before),
        Some(Reading::Free(7 << 30))
    );
    // Review DC re-check nit: the reading before asks for no commit (the cap bounds what an
    // uncommitted earlier deletion adds).
    assert!(rig.probes.commits.lock().unwrap().is_empty());
    assert_eq!(rig.clean(&it), Outcome::Done);
    *rig.probes.free.lock().unwrap() = Some(8 << 30);
    assert_eq!(
        projects.reading(&rig.cx(), &it, now, Moment::After),
        Some(Reading::Free(8 << 30)),
        "read again after the folder is gone"
    );
    // Review DC M2: after the removal the file system is asked to commit first (btrfs, ZFS),
    // at the parent: one commit per item.
    assert_eq!(
        *rig.probes.commits.lock().unwrap(),
        [t.parent().unwrap().to_path_buf()]
    );
    *rig.probes.free.lock().unwrap() = None;
    assert_eq!(projects.reading(&rig.cx(), &it, now, Moment::After), None);
    *rig.probes.free.lock().unwrap() = Some(1);
    let mut other = it.clone();
    other.category = "pip_cache";
    assert_eq!(
        projects.reading(&rig.cx(), &other, now, Moment::After),
        None
    );
    let mut broken = it.clone();
    broken.key = "not-a-key".into();
    assert_eq!(
        projects.reading(&rig.cx(), &broken, now, Moment::After),
        None
    );
}

/// Review DC re-check: after Stop a reading neither commits nor reads; it measures nothing,
/// so Stop and quit never wait for a file system.
#[test]
fn a_reading_after_stop_commits_and_reads_nothing() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let l = rig.scan();
    let it = one(&l, CARGO, &t).clone();
    rig.ctx
        .stop
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let calls = rig.probes.calls.lock().unwrap().len();
    for when in [Moment::Before, Moment::After] {
        assert_eq!(
            Projects.reading(&rig.cx(), &it, Instant::now(), when),
            None,
            "{when:?}"
        );
    }
    assert!(rig.probes.commits.lock().unwrap().is_empty());
    assert_eq!(
        rig.probes.calls.lock().unwrap().len(),
        calls,
        "no free-space read"
    );
}

#[test]
fn a_stale_target_of_a_closed_repo_is_listed_checked_and_removed_only_after_confirm() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let l = rig.scan();
    let it = one(&l, CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    assert!(
        it.selected,
        "cargo targets default to auto: preselected (D128)"
    );
    assert!(it.bytes >= 8192, "{}", it.bytes);
    assert!(
        it.argv.is_empty(),
        "vr-ide removes it itself, no tool command"
    );
    assert_eq!(it.label, t.to_string_lossy());
    assert!(t.join(BIN).exists(), "a scan removes nothing");
    assert_eq!(rig.clean(&it), Outcome::Done);
    assert!(!t.exists());
    let app = t.parent().unwrap();
    assert!(app.join("Cargo.toml").exists() && app.join("src/main.rs").exists());
    assert_eq!(
        tree(app)
            .iter()
            .filter(|p| p.contains(".vr-ide-trash"))
            .count(),
        0
    );
    assert!(
        rig.trash().is_empty(),
        "the drained entry left the trash list"
    );
    let log = rig.log_text();
    assert!(log.contains("cargo_targets: plan: "), "{log}");
    assert!(log.contains("move aside, then remove"), "{log}");
    assert!(log.contains("cargo_targets: result: "), "{log}");
}

#[test]
fn a_target_of_an_open_workspace_is_never_listed_both_ways() {
    let rig = Rig::new();
    let t = rig.cargo("open");
    let other = rig.cargo("closed");
    let app = t.parent().unwrap().to_path_buf();
    // The repo is open; a folder inside the target is open; a parent of the repo is open.
    for root in [app.clone(), t.join("debug"), rig.code.clone()] {
        *rig.open.lock().unwrap() = OpenRoots {
            roots: vec![root.clone()],
            complete: true,
        };
        let l = rig.scan();
        let paths = listed_paths(&l, CARGO);
        assert!(
            !paths.contains(&t.to_string_lossy().into_owned()),
            "{root:?}: {paths:?}"
        );
        if root != rig.code {
            assert!(paths.contains(&other.to_string_lossy().into_owned()));
        }
    }
    // A window list that could not be read in full lists no project item at all.
    *rig.open.lock().unwrap() = OpenRoots {
        roots: Vec::new(),
        complete: false,
    };
    assert!(items(&rig.scan(), CARGO).is_empty());
    // A root opened between the scan and the confirm keeps it.
    *rig.open.lock().unwrap() = none_open();
    let it = one(&rig.scan(), CARGO, &t).clone();
    *rig.open.lock().unwrap() = OpenRoots {
        roots: vec![app],
        complete: true,
    };
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("open in a vr-ide window")));
    assert!(t.join(BIN).exists());
}

#[test]
fn a_target_in_use_is_kept_at_the_scan_and_at_the_confirm() {
    let rig = Rig::new();
    let t = rig.cargo("busy");
    *rig.in_use.lock().unwrap() = InUse {
        complete: true,
        paths: vec![t.join("debug/.cargo-lock")],
        ..InUse::default()
    };
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &t), "in use by a running process");
    assert!(!one(&l, CARGO, &t).selected);
    // Free at the scan, in use at the confirm (a build started meanwhile).
    *rig.in_use.lock().unwrap() = free();
    let it = one(&rig.scan(), CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    *rig.in_use.lock().unwrap() = InUse {
        complete: true,
        cmdlines: vec![vec![
            "rustc".into(),
            format!("--out-dir={}/debug/deps", t.display()).into(),
        ]],
        ..InUse::default()
    };
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("in use")));
    assert!(t.join(BIN).exists());
    // An incomplete process scan keeps every item.
    *rig.in_use.lock().unwrap() = InUse::default();
    assert!(blocked_why(&rig.scan(), CARGO, &t).contains("incomplete"));
    assert!(matches!(rig.clean(&it), Outcome::Refused(_)));
    assert!(t.exists());
    let reads = rig.reads.lock().unwrap().0;
    assert!(
        reads >= 5,
        "the process scan is read anew for every check: {reads}"
    );
}

#[test]
fn a_real_process_working_in_a_target_keeps_it() {
    let rig = Rig::new();
    let t = rig.cargo("live");
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(t.join("debug"))
        .spawn()
        .unwrap();
    let real = || procscan::scan(Path::new("/proc"), fsx::euid(), procscan::DEADLINE);
    let open = || none_open();
    let env = Env {
        in_use: &real,
        open_roots: &open,
        recent: Vec::new(),
        home: Some(rig.base.join(HOME)),
    };
    let mut th = rig.throttle(Instant::now() + SCAN_BOX);
    let l = scan_with(&rig.cx(), &mut th, &mut rig.log(), &env);
    let why = blocked_why(&l, CARGO, &t);
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        why.contains("in use") || why.contains("incomplete"),
        "{why}"
    );
    assert!(t.join(BIN).exists());
}

fn working(names: &[&str], cwd: Option<&Path>) -> InUse {
    InUse {
        complete: true,
        workdirs: vec![procscan::Workdir {
            names: names.iter().map(|n| n.to_string()).collect(),
            cwd: cwd.map(Path::to_path_buf),
        }],
        ..InUse::default()
    }
}

#[test]
fn a_build_tool_working_in_the_project_keeps_its_items() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let app = t.parent().unwrap().to_path_buf();
    let nm = rig.node("web", "packages/ui");
    let ui = nm.parent().unwrap().to_path_buf();
    const WHY: &str = "a build tool works in its project (or hides where it works)";
    // `cargo build` started at the project root, nothing open in target/ yet.
    for (names, cwd) in [
        (&["cargo", "cargo"][..], app.clone()),
        (&["rustc"][..], app.join("src")),
        (&[][..], app.clone()),
    ] {
        *rig.in_use.lock().unwrap() = working(names, Some(&cwd));
        assert_eq!(blocked_why(&rig.scan(), CARGO, &t), WHY, "{names:?}");
    }
    for tool in ["npm", "pnpm", "node", "yarn"] {
        *rig.in_use.lock().unwrap() = working(&[tool], Some(&ui));
        assert_eq!(blocked_why(&rig.scan(), NODE, &nm), WHY, "{tool}");
    }
    // A build tool whose cwd cannot be read (a kernel-marked process): fail closed.
    *rig.in_use.lock().unwrap() = working(&["node"], None);
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &t), WHY);
    assert_eq!(blocked_why(&l, NODE, &nm), WHY);
    // Another program in the project, or a build tool elsewhere: no effect.
    for (names, cwd) in [
        (&["bash"][..], app.clone()),
        (&["cargo"][..], rig.base.clone()),
        (&["npm"][..], rig.code.join("web")),
        (&["bash"][..], ui.clone()),
    ] {
        *rig.in_use.lock().unwrap() = working(names, Some(&cwd));
        let l = rig.scan();
        assert_eq!(one(&l, CARGO, &t).blocked, None, "{names:?} {cwd:?}");
        assert_eq!(one(&l, NODE, &nm).blocked, None, "{names:?} {cwd:?}");
    }
    // Free at the scan, `cargo build` started in the project before the confirm.
    *rig.in_use.lock().unwrap() = free();
    let it = one(&rig.scan(), CARGO, &t).clone();
    *rig.in_use.lock().unwrap() = working(&["cargo"], Some(&app));
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("build tool")));
    assert!(t.join(BIN).exists());
}

#[test]
fn the_process_scan_records_each_process_name_and_cwd() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let app = t.parent().unwrap().to_path_buf();
    // A fake /proc/<pid> of ours: `cargo build` in the project root.
    let proc_root = rig.base.join("proc");
    let p = proc_root.join("300");
    std::fs::create_dir_all(p.join("fd")).unwrap();
    symlink(&app, p.join("cwd")).unwrap();
    symlink("/", p.join("root")).unwrap();
    symlink("/usr/bin/cargo", p.join("exe")).unwrap();
    std::fs::write(p.join("cmdline"), "/opt/rust/bin/cargo\0build\0").unwrap();
    std::fs::write(p.join("comm"), "cargo\n").unwrap();
    std::fs::write(p.join("maps"), "").unwrap();
    let seen = procscan::scan_in(
        &proc_root,
        fsx::euid(),
        procscan::FD_CAP,
        &procscan::Origin::default(),
    );
    assert!(seen.complete, "{:?}", seen.unread);
    assert_eq!(
        seen.workdirs,
        [procscan::Workdir {
            names: vec!["cargo".into(), "cargo".into()],
            cwd: Some(app.clone()),
        }]
    );
    assert!(!seen.uses(&t), "nothing in target/ is open");
    assert!(seen.tool_in(&app, &BUILD_TOOLS));
    assert!(!seen.tool_in(&rig.code.join("other"), &BUILD_TOOLS));
    *rig.in_use.lock().unwrap() = seen;
    assert_eq!(
        blocked_why(&rig.scan(), CARGO, &t),
        "a build tool works in its project (or hides where it works)"
    );
}

#[test]
fn links_are_never_followed() {
    let rig = Rig::new();
    // Outside every project: a folder that looks like a target, with data.
    let outside = rig.base.join("outside");
    write(&outside.join(CACHEDIR_TAG), "Signature: x\n");
    write(&outside.join("debug/deps/keep.rlib"), "precious");
    write(&outside.join("data/keep.txt"), "precious");
    age_tree(&outside, days_ago(30));
    // (a) A project whose `target` is a link out: never listed.
    let linked = rig.cargo("linked");
    std::fs::remove_dir_all(&linked).unwrap();
    symlink(&outside, &linked).unwrap();
    // (b) A real target holding a link out: the link goes, what it points to stays.
    let t = rig.cargo("holder");
    symlink(outside.join("data"), t.join("debug/data-link")).unwrap();
    age_tree(&t, days_ago(30));
    let l = rig.scan();
    let paths = listed_paths(&l, CARGO);
    assert!(
        !paths.contains(&linked.to_string_lossy().into_owned()),
        "{paths:?}"
    );
    let it = one(&l, CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    assert_eq!(rig.clean(&it), Outcome::Done);
    assert!(!t.exists());
    assert_eq!(
        tree(&outside),
        [
            "CACHEDIR.TAG",
            "data",
            "data/keep.txt",
            "debug",
            "debug/deps",
            "debug/deps/keep.rlib"
        ]
    );
    // (c) The target swapped for a link between the scan and the confirm: refused.
    let s = rig.cargo("swapped");
    let it = one(&rig.scan(), CARGO, &s).clone();
    std::fs::rename(&s, s.with_file_name("target.moved")).unwrap();
    symlink(&outside, &s).unwrap();
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("link")));
    assert!(
        outside.join("data/keep.txt").exists() && outside.join("debug/deps/keep.rlib").exists()
    );
    // (d) A start folder below which projects are reached only through a link: not searched.
    let elsewhere = rig.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::rename(s.with_file_name("target.moved"), elsewhere.join("t")).unwrap();
    symlink(rig.code.join("holder"), rig.code.join("via-link")).unwrap();
    let l = rig.scan();
    assert!(
        listed_paths(&l, CARGO)
            .iter()
            .all(|p| !p.contains("via-link"))
    );
    assert!(outside.join("data/keep.txt").exists());
}

#[test]
fn a_target_changed_within_the_quiet_window_is_kept() {
    let rig = Rig::new();
    let t = rig.cargo("quiet");
    // A file written now: the quiet window answers before the age rule.
    write(&t.join("debug/build/x/0a1b2c3d/out/new.rs"), "// now");
    let l = rig.scan();
    assert_eq!(
        blocked_why(&l, CARGO, &t),
        "something in it changed within 24 h"
    );
    // Quiet at the scan, written to between the scan and the confirm.
    age_tree(&t, days_ago(30));
    let it = one(&rig.scan(), CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    write(&t.join("debug/incremental/x-1/s-new"), "now");
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("24 h")));
    assert!(t.join(BIN).exists());
}

#[test]
fn a_project_copied_with_its_times_kept_does_not_look_old() {
    // `cp -a` / `rsync -a` set every mtime back; the ctime of each copy is now. Fixtures can
    // only do the first, so the ctime counts here as it does outside tests.
    fsx::seam::real_ctime(true);
    let rig = Rig::new();
    let t = rig.cargo("copied");
    let nm = rig.node("web", "");
    let l = rig.scan();
    assert_eq!(
        blocked_why(&l, CARGO, &t),
        "something in it changed within 24 h"
    );
    assert_eq!(
        blocked_why(&l, NODE, &nm),
        "something in it changed within 24 h"
    );
    // The same targets with the ctime left out (as before the fix) would be listed: proof
    // that the ctime decides above, not something else.
    fsx::seam::real_ctime(false);
    let l = rig.scan();
    assert_eq!(one(&l, CARGO, &t).blocked, None);
    assert_eq!(one(&l, NODE, &nm).blocked, None);
    fsx::seam::clear();
}

#[test]
fn targets_of_both_cargo_layouts_are_dated_from_everything_in_them() {
    let rig = Rig::new();
    // Old enough, either layout: listed and checkable.
    let new = rig.cargo("new");
    let old = rig.cargo_old("old");
    // An old-layout target with more entries in deps/ than the former 5k age budget: the
    // size walk dates it like any other.
    let many = rig.cargo_old("many");
    for i in 0..=5_000 {
        std::fs::write(many.join(format!("debug/deps/f{i}")), "").unwrap();
    }
    age_tree(&many, days_ago(30));
    // Used 3 days ago, seen only in a file of the current layout.
    let young = rig.cargo("young");
    set_mtime(&young.join(NEW_FP), days_ago(3));
    let young_old = rig.cargo_old("young-old");
    set_mtime(&young_old.join("debug/deps/libx-1.rlib"), days_ago(3));
    // Built in its incremental folder just now.
    let touched = rig.cargo("touched");
    write(
        &touched.join("debug/incremental/x-1/s-2/dep-graph.bin"),
        "now",
    );
    // Deeper than the walk goes: it cannot be dated, so it is never checkable.
    let deep = rig.cargo("deep");
    let mut d = deep.join("debug/build");
    for _ in 0..=fsx::MAX_DEPTH {
        d.push("d");
    }
    write(&d.join("f"), "x");
    age_tree(&deep, days_ago(30));
    let l = rig.scan();
    for p in [&new, &old, &many] {
        assert_eq!(one(&l, CARGO, p).blocked, None, "{}", p.display());
        assert!(one(&l, CARGO, p).selected);
    }
    for p in [&young, &young_old] {
        assert_eq!(blocked_why(&l, CARGO, p), "used 3 d ago; stale after 14 d");
    }
    assert_eq!(
        blocked_why(&l, CARGO, &touched),
        "something in it changed within 24 h"
    );
    assert_eq!(blocked_why(&l, CARGO, &deep), "too large to check");
    for p in [&young, &young_old, &touched, &deep] {
        assert!(!one(&l, CARGO, p).selected);
    }
    // A new-layout target written to between the scan and the confirm is kept.
    let it = one(&l, CARGO, &new).clone();
    write(
        &new.join("debug/build/x/0a1b2c3d/fingerprint/dep-lib-x"),
        "now",
    );
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("24 h")));
    assert!(new.join(BIN).exists());
    // The age setting decides.
    let mut rig2 = Rig::new();
    rig2.ctx.settings.target_age_days = 40;
    let t = rig2.cargo("thirty");
    assert_eq!(
        blocked_why(&rig2.scan(), CARGO, &t),
        "used 30 d ago; stale after 40 d"
    );
}

#[test]
fn a_target_git_does_not_ignore_or_that_holds_tracked_files_is_blocked() {
    let rig = Rig::new();
    let plain = rig.cargo("plain");
    std::fs::write(plain.parent().unwrap().join(".gitignore"), "").unwrap();
    let tracked = rig.cargo("tracked");
    let repo = tracked.parent().unwrap();
    git(repo, &["add", "-f", "target/debug/x"]);
    git(repo, &["commit", "-q", "-m", "oops"]);
    age_tree(&tracked, days_ago(30));
    // Other ignore spellings still count as ignored.
    let slash = rig.cargo("slash");
    std::fs::write(slash.parent().unwrap().join(".gitignore"), "target/\n").unwrap();
    let bare = rig.cargo("bare-name");
    std::fs::write(bare.parent().unwrap().join(".gitignore"), "target\n").unwrap();
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &plain), "not ignored by git");
    // git itself reports a folder holding tracked files as not ignored; the ls-files look
    // stays as a second guard.
    let why = blocked_why(&l, CARGO, &tracked);
    assert!(
        ["not ignored by git", "git tracks files inside it"].contains(&why.as_str()),
        "{why}"
    );
    assert_eq!(one(&l, CARGO, &slash).blocked, None);
    assert_eq!(one(&l, CARGO, &bare).blocked, None);
    // No git program: nothing can be proven ignored.
    let mut rig2 = Rig::new();
    rig2.env = ToolEnv::from_vars([("PATH", "/nonexistent")]);
    let t = rig2.cargo("nogit");
    assert!(blocked_why(&rig2.scan(), CARGO, &t).contains("cannot ask git"));
}

#[test]
fn a_target_git_calls_ignored_but_that_holds_tracked_files_is_blocked() {
    // Real git answers "not ignored" for such a folder first; a git that says "ignored" (an
    // older or odd one) must still be stopped by the ls-files look.
    let mut rig = Rig::new();
    let bin = rig.base.join("fakebin");
    write(
        &bin.join("git"),
        "#!/bin/sh\nfor a in \"$@\"; do\n  case \"$a\" in\n    check-ignore) exit 0 ;;\n    \
         ls-files) printf 'target/debug/x\\0'; exit 0 ;;\n  esac\ndone\nexit 2\n",
    );
    std::fs::set_permissions(
        bin.join("git"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    rig.env = ToolEnv::from_vars([("PATH", path.as_str())]);
    let t = rig.cargo("tracked");
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &t), "git tracks files inside it");
    let it = Item {
        blocked: None,
        ..one(&l, CARGO, &t).clone()
    };
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("git tracks files")));
    assert!(t.join(BIN).exists());
}

#[test]
fn a_target_of_another_user_or_on_another_mount_is_blocked() {
    let rig = Rig::new();
    let mine = rig.cargo("theirs");
    fsx::seam::fake_owner(std::fs::metadata(&mine).unwrap().ino(), fsx::euid() + 1);
    let inner = rig.cargo("inner");
    let f = inner.join(BIN);
    fsx::seam::fake_owner(std::fs::metadata(&f).unwrap().ino(), fsx::euid() + 1);
    let mounted = rig.cargo("mounted");
    fsx::seam::fake_mount(std::fs::metadata(&mounted).unwrap().ino(), 999_999);
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &mine), "owned by another user");
    assert_eq!(
        blocked_why(&l, CARGO, &inner),
        "holds files of another user"
    );
    assert_eq!(
        blocked_why(&l, CARGO, &mounted),
        "on another mount than its project"
    );
    fsx::seam::clear();
}

// ---- node_modules -----------------------------------------------------------------------------

#[test]
fn a_stale_node_modules_in_a_repo_starts_unchecked_and_goes_after_confirm() {
    let rig = Rig::new();
    let nm = rig.node("web", "packages/ui");
    // A node project outside any git repo: listed, never checkable.
    let loose = rig.code.join("loose");
    write(&loose.join("package.json"), "{}\n");
    write(&loose.join("node_modules/a/i.js"), "z");
    age_tree(&loose, days_ago(60));
    let l = rig.scan();
    let it = one(&l, NODE, &nm).clone();
    assert_eq!(it.blocked, None);
    assert!(
        !it.selected,
        "node_modules defaults to ask: unchecked (D128)"
    );
    assert_eq!(
        blocked_why(&l, NODE, &loose.join(NODE)),
        "not in a git repository"
    );
    assert_eq!(rig.clean(&it), Outcome::Done);
    assert!(!nm.exists());
    assert!(nm.with_file_name("package.json").exists());
    assert!(loose.join("node_modules/a/i.js").exists());
}

#[test]
fn the_age_of_node_modules_follows_its_lockfiles_records_and_git_index() {
    for (what, file) in [
        ("lockfile", "web/package-lock.json"),
        ("record", "web/node_modules/.package-lock.json"),
        ("git index", "web/.git/index"),
        ("package.json", "web/package.json"),
    ] {
        let rig = Rig::new();
        let nm = rig.node("web", "");
        set_mtime(&rig.code.join(file), days_ago(2));
        let why = blocked_why(&rig.scan(), NODE, &nm);
        assert_eq!(why, "used 2 d ago; stale after 30 d", "{what}");
    }
}

// ---- modes, tampering, Stop ---------------------------------------------------------------

#[test]
fn modes_decide_what_is_listed_and_what_starts_checked() {
    let mut rig = Rig::new();
    let t = rig.cargo("app");
    let nm = rig.node("web", "");
    rig.ctx.settings.cargo_targets = CleanupMode::Ask;
    rig.ctx.settings.node_modules = CleanupMode::Auto;
    let l = rig.scan();
    assert!(!one(&l, CARGO, &t).selected);
    assert!(one(&l, NODE, &nm).selected);
    rig.ctx.settings.cargo_targets = CleanupMode::Off;
    let l = rig.scan();
    assert_eq!(
        l.iter().map(|x| x.id).collect::<Vec<_>>(),
        [NODE],
        "off is never listed"
    );
    rig.ctx.settings.node_modules = CleanupMode::Off;
    assert!(rig.scan().is_empty());
    // An item of a category turned off since the scan is refused.
    rig.ctx.settings.node_modules = CleanupMode::Auto;
    let it = one(&rig.scan(), NODE, &nm).clone();
    rig.ctx.settings.node_modules = CleanupMode::Off;
    assert!(matches!(rig.clean(&it), Outcome::Refused(_)));
    assert!(nm.exists());
}

#[test]
fn tampered_or_blocked_items_are_refused_and_nothing_moves() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let docs = rig.base.join(HOME).join("Documents");
    write(&docs.join("letter.txt"), "precious");
    age_tree(&docs, days_ago(90));
    let good = one(&rig.scan(), CARGO, &t).clone();
    let st = std::fs::metadata(&docs).unwrap();
    let doc_key = format!("{}:{}:{}", st.dev(), st.ino(), docs.display());
    let dotdot = format!(
        "{}:{}:{}/../../home/Documents",
        st.dev(),
        st.ino(),
        t.display()
    );
    let cases: Vec<(&str, Item)> = vec![
        (
            "other category",
            Item {
                category: "docker_dangling",
                ..good.clone()
            },
        ),
        (
            "unknown category",
            Item {
                category: "no_such_category",
                ..good.clone()
            },
        ),
        (
            "blocked",
            Item {
                blocked: Some("young".into()),
                ..good.clone()
            },
        ),
        (
            "not a target",
            Item {
                key: doc_key,
                ..good.clone()
            },
        ),
        (
            "dot-dot",
            Item {
                key: dotdot,
                ..good.clone()
            },
        ),
        (
            "bad key",
            Item {
                key: "x".into(),
                ..good.clone()
            },
        ),
        (
            "argv",
            Item {
                argv: vec!["/bin/rm".into()],
                ..good.clone()
            },
        ),
    ];
    for (what, it) in cases {
        assert!(matches!(rig.clean(&it), Outcome::Refused(_)), "{what}");
    }
    assert!(docs.join("letter.txt").exists());
    assert!(t.join(BIN).exists());
    // The same path holding another folder since the scan (rebuilt): refused.
    let moved = t.with_file_name("old-target");
    std::fs::rename(&t, &moved).unwrap();
    std::fs::create_dir(&t).unwrap();
    for e in std::fs::read_dir(&moved).unwrap().flatten() {
        std::fs::rename(e.path(), t.join(e.file_name())).unwrap();
    }
    age_tree(&t, days_ago(30));
    assert!(
        matches!(rig.clean(&good), Outcome::Refused(w) if w.contains("changed since the scan"))
    );
    assert!(t.join(BIN).exists());
    assert!(rig.trash().is_empty());
    assert_eq!(
        rig.clean(&Item {
            blocked: None,
            ..one(&rig.scan(), CARGO, &t).clone()
        }),
        Outcome::Done
    );
}

#[test]
fn stop_before_or_during_a_confirmed_item_and_the_scan_box_are_honoured() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let it = one(&rig.scan(), CARGO, &t).clone();
    rig.ctx
        .stop
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(rig.clean(&it), Outcome::Stopped);
    assert!(t.join(BIN).exists());
    assert!(rig.scan().iter().all(|l| l.row == Row::NotMeasured));
    rig.ctx
        .stop
        .store(false, std::sync::atomic::Ordering::Relaxed);
    // A box already gone: not measured, nothing run.
    let l = rig.scan_until(Instant::now());
    assert!(l.iter().all(|l| l.row == Row::NotMeasured), "{l:?}");
    assert_eq!(rig.clean(&it), Outcome::Done);
}

// ---- start folders and the search -----------------------------------------------------------

#[test]
fn start_folders_are_the_recent_and_open_folders_and_parents_never_home_or_root() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let a = home.join("dev/a");
    let b = base.join("work/b");
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
    }
    let got = starts(
        &[],
        &[a.clone(), PathBuf::from("/")],
        std::slice::from_ref(&b),
        Some(&home),
    );
    let mut want = vec![home.join("dev"), a.clone(), base.join("work"), b.clone()];
    want.sort();
    assert_eq!(got, want, "each folder and its parent; / never");
    // A recent folder right below home: home itself is never a start.
    let top = home.join("top");
    std::fs::create_dir_all(&top).unwrap();
    assert_eq!(
        starts(&[], std::slice::from_ref(&top), &[], Some(&home)),
        std::slice::from_ref(&top)
    );
    // code_roots replace the default; home and / are dropped there too.
    let roots = vec![
        b.to_string_lossy().into_owned(),
        home.to_string_lossy().into_owned(),
        "/".into(),
        "relative".into(),
        base.join("missing").to_string_lossy().into_owned(),
    ];
    assert_eq!(
        starts(&roots, std::slice::from_ref(&a), &[], Some(&home)),
        [b]
    );
    // Home opened as a workspace: neither home nor its parent (`/home` on a real machine)
    // is searched; nor is any folder above home named in code_roots.
    assert_eq!(
        starts(&[], &[], std::slice::from_ref(&home), Some(&home)),
        Vec::<PathBuf>::new()
    );
    let above: Vec<String> = base
        .ancestors()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        starts(&above, &[a], &[], Some(&home)),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn the_search_goes_four_levels_down_and_never_into_hidden_target_or_node_modules() {
    let rig = Rig::new();
    let near = rig.cargo("a/b/c/near");
    let far = rig.cargo("a/b/c/d/far");
    let hidden = rig.cargo(".cache/hidden");
    let nested = rig.cargo("near-holder/node_modules/pkg");
    let in_target = rig.cargo("a/target/x");
    let found = find(
        std::slice::from_ref(&rig.code),
        &mut crate::cleanup::throttle::Unpaced,
        &mut rig.log(),
    )
    .unwrap();
    assert!(found.cargo.contains(&near), "{found:?}");
    for p in [&far, &hidden, &nested, &in_target] {
        assert!(!found.cargo.contains(p), "{}", p.display());
    }
    assert!(!found.over_budget);
}

#[test]
fn the_projects_category_owns_its_ids_and_runs_through_the_view_registry() {
    assert_eq!(IDS, ["cargo_targets", "node_modules"]);
    let c = crate::cleanup::cat::category_of(CARGO).unwrap();
    assert_eq!(c.ids(), IDS);
    assert!(view_categories().iter().any(|c| c.ids() == IDS));
}

// ---- QC (DC5) -------------------------------------------------------------------------------

/// An item for `p` with the dev/ino `p` has right now (what a forged or stale key looks like).
fn forge(good: &Item, p: &Path) -> Item {
    let st = std::fs::metadata(p).unwrap();
    Item {
        key: format!("{}:{}:{}", st.dev(), st.ino(), p.display()),
        blocked: None,
        ..good.clone()
    }
}

#[test]
fn a_target_that_is_a_link_to_outside_or_to_home_is_refused() {
    let rig = Rig::new();
    let home = rig.base.join(HOME);
    write(&home.join("Documents/letter.txt"), "precious");
    write(&home.join(CACHEDIR_TAG), "Signature: x\n");
    write(&home.join("debug/deps/a.rlib"), "precious");
    age_tree(&home, days_ago(60));
    let outside = rig.base.join("outside");
    write(&outside.join(CACHEDIR_TAG), "Signature: x\n");
    write(&outside.join("debug/deps/b.rlib"), "precious");
    age_tree(&outside, days_ago(60));
    let g = rig.cargo("good");
    let good = one(&rig.scan(), CARGO, &g).clone();
    for (name, dest) in [("to-home", &home), ("to-outside", &outside)] {
        let t = rig.cargo(name);
        std::fs::remove_dir_all(&t).unwrap();
        symlink(dest, &t).unwrap();
        // Never offered.
        let l = rig.scan();
        assert!(
            !listed_paths(&l, CARGO).contains(&t.to_string_lossy().into_owned()),
            "{name}: {:?}",
            listed_paths(&l, CARGO)
        );
        // A forged item (key of the link's destination, path of the link) is refused too.
        let forged = forge(&good, dest);
        let forged = Item {
            key: format!(
                "{}:{}:{}",
                forged.key.split(':').next().unwrap(),
                forged.key.split(':').nth(1).unwrap(),
                t.display()
            ),
            ..forged
        };
        assert!(
            matches!(rig.clean(&forged), Outcome::Refused(_)),
            "{name}: {:?}",
            rig.clean(&forged)
        );
        // And the destination itself named directly.
        assert!(matches!(
            rig.clean(&forge(&good, dest)),
            Outcome::Refused(_)
        ));
        assert!(
            std::fs::symlink_metadata(&t)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{name}: the link is untouched"
        );
    }
    assert!(home.join("Documents/letter.txt").exists() && home.join("debug/deps/a.rlib").exists());
    assert!(outside.join("debug/deps/b.rlib").exists());
    assert!(rig.trash().is_empty());
}

#[test]
fn a_target_swapped_for_another_inode_between_scan_and_confirm_is_refused() {
    let rig = Rig::new();
    let t = rig.cargo("swap");
    let it = one(&rig.scan(), CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    // A complete copy with new inodes, the original removed.
    let copy = t.with_file_name("target.copy");
    std::fs::create_dir(&copy).unwrap();
    for rel in tree(&t) {
        let (from, to) = (t.join(&rel), copy.join(&rel));
        if from.is_dir() {
            std::fs::create_dir_all(&to).unwrap();
        } else {
            std::fs::copy(&from, &to).unwrap();
        }
    }
    std::fs::remove_dir_all(&t).unwrap();
    std::fs::rename(&copy, &t).unwrap();
    age_tree(&t, days_ago(30));
    let r = rig.clean(&it);
    assert!(
        matches!(&r, Outcome::Refused(w) if w.contains("changed since the scan")),
        "{r:?}"
    );
    assert!(t.join(BIN).exists());
    assert!(rig.trash().is_empty());
    assert_eq!(
        tree(t.parent().unwrap())
            .iter()
            .filter(|p| p.contains(".vr-ide-trash"))
            .count(),
        0
    );
}

#[test]
fn a_target_with_a_git_tracked_file_is_refused_at_the_scan_and_at_the_confirm() {
    let rig = Rig::new();
    // Tracked from the start.
    let t = rig.cargo("tracked-first");
    let repo = t.parent().unwrap();
    git(
        repo,
        &["add", "-f", "target/debug/build/x/0a1b2c3d/out/gen.rs"],
    );
    git(repo, &["commit", "-q", "-m", "oops"]);
    age_tree(&t, days_ago(30));
    // Tracked after the scan (listed, then a file is added to the index).
    let late = rig.cargo("tracked-late");
    let l = rig.scan();
    assert!(blocked_why(&l, CARGO, &t).contains("git"), "{l:?}");
    let it = one(&l, CARGO, &late).clone();
    assert_eq!(it.blocked, None);
    git(late.parent().unwrap(), &["add", "-f", "target/debug/x"]);
    let r = rig.clean(&it);
    assert!(matches!(&r, Outcome::Refused(_)), "{r:?}");
    assert!(late.join(BIN).exists());
    assert!(t.join("debug/build/x/0a1b2c3d/out/gen.rs").exists());
    // node_modules with a tracked file.
    let nm = rig.node("webrepo", "");
    git(
        nm.parent().unwrap(),
        &["add", "-f", "node_modules/left-pad/index.js"],
    );
    // The add touched .git/index (a node age input); put it back so git alone decides.
    set_mtime(&nm.parent().unwrap().join(".git/index"), days_ago(40));
    let l = rig.scan();
    assert!(blocked_why(&l, NODE, &nm).contains("git"));
}

#[test]
fn the_project_root_and_source_folders_are_never_offered_or_removed() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let app = t.parent().unwrap().to_path_buf();
    let nm = rig.node("web", "packages/ui");
    let l = rig.scan();
    for p in listed_paths(&l, CARGO) {
        assert!(p.ends_with("/target"), "{p}");
    }
    for p in listed_paths(&l, NODE) {
        assert!(p.ends_with("/node_modules"), "{p}");
    }
    let good = one(&l, CARGO, &t).clone();
    let good_node = Item {
        blocked: None,
        ..one(&l, NODE, &nm).clone()
    };
    let web = rig.code.join("web");
    for p in [
        app.clone(),
        app.join("src"),
        rig.code.clone(),
        rig.base.join(HOME),
        web.clone(),
        web.join("packages/ui"),
        nm.parent().unwrap().to_path_buf(),
    ] {
        for base in [&good, &good_node] {
            let forged = forge(base, &p);
            let r = rig.clean(&forged);
            assert!(matches!(r, Outcome::Refused(_)), "{}: {r:?}", p.display());
        }
        assert!(p.exists(), "{}", p.display());
    }
    assert!(app.join("src/main.rs").exists() && app.join("Cargo.toml").exists());
    assert!(web.join("packages/ui/package.json").exists());
    assert!(rig.trash().is_empty());
}

#[test]
fn a_build_running_in_the_project_blocks_it() {
    let rig = Rig::new();
    let t = rig.cargo("building");
    let app = t.parent().unwrap().to_path_buf();
    // A cargo build holds the target's lock file open.
    *rig.in_use.lock().unwrap() = InUse {
        complete: true,
        paths: vec![app.clone(), t.join("debug/.cargo-lock")],
        comms: vec!["cargo".into()],
        cmdlines: vec![vec!["cargo".into(), "build".into()]],
        ..InUse::default()
    };
    let l = rig.scan();
    assert_eq!(blocked_why(&l, CARGO, &t), "in use by a running process");
    *rig.in_use.lock().unwrap() = free();
    let it = one(&rig.scan(), CARGO, &t).clone();
    assert_eq!(it.blocked, None);
    *rig.in_use.lock().unwrap() = InUse {
        complete: true,
        paths: vec![app.clone(), t.join("debug/.cargo-lock")],
        comms: vec!["cargo".into()],
        ..InUse::default()
    };
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("in use")));
    assert!(t.join(BIN).exists());
}

/// A cargo process whose only trace is its cwd in the project root (nothing open in target yet).
#[test]
fn a_cargo_process_with_cwd_in_the_project_root_only_blocks_it() {
    let rig = Rig::new();
    let t = rig.cargo("starting");
    let app = t.parent().unwrap().to_path_buf();
    *rig.in_use.lock().unwrap() = InUse {
        complete: true,
        paths: vec![app.clone()],
        comms: vec!["cargo".into()],
        cmdlines: vec![vec!["cargo".into(), "build".into()]],
        workdirs: vec![procscan::Workdir {
            names: vec!["cargo".into()],
            cwd: Some(app.clone()),
        }],
        ..InUse::default()
    };
    let l = rig.scan();
    let why = one(&l, CARGO, &t).blocked.clone();
    assert!(
        why.is_some(),
        "a cargo process in the project root is not noticed"
    );
}

#[test]
fn a_target_modified_within_the_quiet_window_is_kept_and_an_older_change_is_not() {
    let rig = Rig::new();
    let t = rig.cargo("quiet");
    let f = t.join("debug/build/x/0a1b2c3d/out/gen.rs");
    set_mtime(&f, SystemTime::now() - Duration::from_secs(23 * 3600));
    let l = rig.scan();
    assert_eq!(
        blocked_why(&l, CARGO, &t),
        "something in it changed within 24 h"
    );
    let it = Item {
        blocked: None,
        ..one(&l, CARGO, &t).clone()
    };
    assert!(matches!(rig.clean(&it), Outcome::Refused(w) if w.contains("24 h")));
    assert!(f.exists());
    // 25 h ago (and the dirs older still): the quiet window lets go; the age rule (the file
    // is now the newest thing in the target) is what keeps it, not the quiet window.
    set_mtime(&f, SystemTime::now() - Duration::from_secs(25 * 3600));
    let l = rig.scan();
    assert_eq!(
        one(&l, CARGO, &t).blocked.as_deref(),
        Some("used 1 d ago; stale after 14 d")
    );
    // Same for node_modules: a fresh file blocks.
    let nm = rig.node("web", "");
    write(&nm.join("left-pad/new.js"), "now");
    let l = rig.scan();
    assert_eq!(
        blocked_why(&l, NODE, &nm),
        "something in it changed within 24 h"
    );
}

#[test]
fn the_aside_move_stays_in_the_parent_and_drain_removes_only_the_aside() {
    let rig = Rig::new();
    let t = rig.cargo("aside");
    let app = t.parent().unwrap().to_path_buf();
    let sibling = app.join("keepme");
    write(&sibling.join("a.txt"), "keep");
    write(&rig.code.join("neighbour.txt"), "keep");
    let exp = fsx::Expect::of(&t).unwrap();
    // aside alone: a rename inside the parent, same device, name is the trash prefix.
    let aside = fsx::aside(&rig.ctx.dir, &app, std::ffi::OsStr::new("target"), exp).unwrap();
    assert_eq!(aside.parent().unwrap(), app);
    assert!(
        aside
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".vr-ide-trash-")
    );
    assert_eq!(std::fs::metadata(&aside).unwrap().dev(), exp.dev);
    assert_eq!(std::fs::metadata(&aside).unwrap().ino(), exp.ino);
    assert!(!t.exists());
    assert_eq!(rig.trash().len(), 1);
    // drain with the wrong inode removes nothing.
    let mut th = rig.throttle(Instant::now() + Duration::from_secs(60));
    let r = fsx::drain(&aside, exp.dev, exp.ino + 1, &mut th);
    assert!(!matches!(r, fsx::Drained::Done { .. }), "{r:?}");
    assert!(aside.join(BIN).exists());
    // drain with the right inode removes the aside and nothing else.
    let r = fsx::drain(&aside, exp.dev, exp.ino, &mut th);
    assert!(matches!(r, fsx::Drained::Done { .. }), "{r:?}");
    assert!(!aside.exists());
    fsx::unlist(&rig.ctx.dir, &aside).unwrap();
    assert!(rig.trash().is_empty());
    for keep in [
        app.join("Cargo.toml"),
        app.join("src/main.rs"),
        app.join(".gitignore"),
        sibling.join("a.txt"),
        rig.code.join("neighbour.txt"),
    ] {
        assert!(keep.exists(), "{}", keep.display());
    }
    // End to end through the category: the only change below code/ is the target going away.
    let t2 = rig.cargo("e2e");
    let before = tree(&rig.code);
    let it = one(&rig.scan(), CARGO, &t2).clone();
    assert_eq!(rig.clean(&it), Outcome::Done);
    let after = tree(&rig.code);
    let gone: Vec<&String> = before.iter().filter(|p| !after.contains(p)).collect();
    assert!(gone.iter().all(|p| p.starts_with("e2e/target")), "{gone:?}");
    assert!(
        after.iter().all(|p| before.contains(p)),
        "nothing new is left"
    );
    assert!(rig.trash().is_empty());
}

#[test]
fn a_process_retitled_by_node_still_counts_as_the_build_tool() {
    let rig = Rig::new();
    let t = rig.cargo("app");
    let app = t.parent().unwrap().to_path_buf();
    // node sets the title of `npm install` to its own words: comm and argv[0] both read so.
    let proc_root = rig.base.join("proc");
    let p = proc_root.join("301");
    std::fs::create_dir_all(p.join("fd")).unwrap();
    symlink(&app, p.join("cwd")).unwrap();
    symlink("/", p.join("root")).unwrap();
    symlink("/usr/bin/node", p.join("exe")).unwrap();
    std::fs::write(p.join("cmdline"), "npm install\0").unwrap();
    std::fs::write(p.join("comm"), "npm install\n").unwrap();
    std::fs::write(p.join("maps"), "").unwrap();
    let seen = procscan::scan_in(
        &proc_root,
        fsx::euid(),
        procscan::FD_CAP,
        &procscan::Origin::default(),
    );
    assert!(seen.complete, "{:?}", seen.unread);
    assert_eq!(
        seen.workdirs,
        [procscan::Workdir {
            names: vec!["npm".into(), "npm".into()],
            cwd: Some(app.clone()),
        }]
    );
    assert!(seen.tool_in(&app, &BUILD_TOOLS));
    *rig.in_use.lock().unwrap() = seen;
    assert_eq!(
        blocked_why(&rig.scan(), CARGO, &t),
        "a build tool works in its project (or hides where it works)"
    );
}
