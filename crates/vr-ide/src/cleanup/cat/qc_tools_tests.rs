//! QC tests for DC4 (tools cleanup category). Only fake tool binaries in temp dirs; no real tool
//! is ever found on the PATH. Declared in tools.rs as
//! `#[cfg(test)] #[path = "qc_tools_tests.rs"] mod qc_tools;`

use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

use vr_config::CleanupSettings;

use super::*;
use crate::cleanup::probe::{Psi, RealClock};
use crate::cleanup::tests::FakeProbes;
use crate::cleanup::{Ctx, SCAN_BOX};
use crate::supervise::watchdog::Watchdog;

const FAKE: &str = r#"#!/bin/sh
R='@REC@'
T="${0##*/}"
printf '%s %s\n' "$T" "$*" >> "$R/argv.log"
case "$*" in
  "clean gc --dry-run"|"env GOCACHE"|"cache dir"|"config get cache"|"store path") r=probe ;;
  *) r=action ;;
esac
if [ -f "$R/$T.$r.out" ]; then cat "$R/$T.$r.out"; fi
if [ -f "$R/$T.$r.err" ]; then cat "$R/$T.$r.err" >&2; fi
exit 0
"#;
const FAKE_SUDO: &str = "#!/bin/sh\necho \"$*\" >> '@REC@/sudo.log'\nexit 0\n";
const FAKES: [&str; 6] = ["cargo", "go", "pip", "npm", "pnpm", "yarn"];
const PROBES: [&str; 6] = [
    "cargo clean gc --dry-run",
    "go env GOCACHE",
    "pip cache dir",
    "npm config get cache",
    "pnpm store path",
    "yarn cache dir",
];

fn write_exec(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Q {
    #[allow(dead_code)]
    tmp: tempfile::TempDir,
    bin: PathBuf,
    rec: PathBuf,
    proc_root: PathBuf,
    home: PathBuf,
    caches: PathBuf,
    ctx: Ctx,
    env: ToolEnv,
    probes: Arc<FakeProbes>,
    tools: Caches,
}

impl Q {
    fn new() -> Q {
        let tmp = tempfile::tempdir().unwrap();
        let p = |n: &str| tmp.path().join(n);
        let (bin, rec, utils, proc_root, home, caches) = (
            p("bin"),
            p("rec"),
            p("utils"),
            p("proc"),
            p("home"),
            p("caches"),
        );
        for d in [&bin, &rec, &utils, &proc_root, &home, &caches] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Adapted for clippy (single_element_loop): the one utility is named directly.
        let src = ["/usr/bin", "/bin"]
            .iter()
            .map(|d| Path::new(d).join("cat"))
            .find(|p| p.is_file())
            .unwrap();
        symlink(src, utils.join("cat")).unwrap();
        for f in FAKES {
            write_exec(&bin.join(f), &FAKE.replace("@REC@", rec.to_str().unwrap()));
        }
        let dir = tmp.path().join("state").join(crate::cleanup::DIR);
        fsx::ensure_state_dir(&dir).unwrap();
        let probes = Arc::new(FakeProbes::default());
        let ctx = Ctx {
            dir,
            clock: Arc::new(RealClock),
            probes: probes.clone(),
            input: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            last_input: None,
            settings: CleanupSettings::default(),
            floor: 20 << 30,
            roots: Vec::new(),
            dog: Watchdog::new(),
            recheck: false,
        };
        let path = format!("{}:{}", bin.display(), utils.display());
        let env = ToolEnv::from_vars([("PATH", path.as_str()), ("HOME", home.to_str().unwrap())]);
        let tools = Caches {
            probe_limit: ITEM_PROBE,
            proc_root: proc_root.clone(),
            watch_every: Duration::from_millis(100),
            walk_max: 1_000_000,
        };
        let q = Q {
            tmp,
            bin,
            rec,
            proc_root,
            home,
            caches,
            ctx,
            env,
            probes,
            tools,
        };
        for t in ["go", "pip", "npm", "pnpm", "yarn"] {
            // Adapted: yarn prints its versioned folder (v<n>) and its root must hold only those.
            let printed = if t == "yarn" {
                q.caches.join(t).join("v6")
            } else {
                q.caches.join(t)
            };
            let d = printed.join("_cacache");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("f"), vec![b'x'; 20_000]).unwrap();
            q.set(t, "probe.out", &format!("{}\n", printed.display()));
        }
        q.set(
            "cargo",
            "probe.err",
            "     Summary 12 files, 3.4MiB total\n",
        );
        q
    }
    fn set(&self, tool: &str, what: &str, v: &str) {
        std::fs::write(self.rec.join(format!("{tool}.{what}")), v).unwrap();
    }
    fn lines(&self, f: &str) -> Vec<String> {
        std::fs::read_to_string(self.rec.join(f))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
    fn actions(&self) -> Vec<String> {
        self.lines("argv.log")
            .into_iter()
            .filter(|l| !PROBES.contains(&l.as_str()))
            .collect()
    }
    fn process(&self, pid: u32, comm: &str, args: &[&str]) {
        let d = self.proc_root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        let mut c = Vec::new();
        for a in args {
            c.extend_from_slice(a.as_bytes());
            c.push(0);
        }
        std::fs::write(d.join("cmdline"), c).unwrap();
    }
    fn cx(&self) -> Cx<'_> {
        Cx {
            ctx: &self.ctx,
            env: &self.env,
        }
    }
    fn th(&self, d: Instant) -> Throttle {
        Throttle::with_baseline(
            Arc::new(RealClock),
            self.probes.clone(),
            Arc::clone(&self.ctx.input),
            Arc::clone(&self.ctx.stop),
            d,
            Psi {
                io: Some(1.0),
                cpu: Some(5.0),
            },
        )
    }
    fn log(&self) -> Log {
        Log::open(&self.ctx.dir, now_secs(), 0).unwrap()
    }
    fn scan(&self) -> Vec<Listing> {
        let mut th = self.th(Instant::now() + SCAN_BOX);
        self.tools.scan(&self.cx(), &mut th, &mut self.log())
    }
    fn clean(&self, it: &Item) -> Outcome {
        let mut th = self.th(Instant::now() + Duration::from_secs(60));
        self.tools.clean(&self.cx(), it, &mut th, &mut self.log())
    }
}

fn find<'a>(l: &'a [Listing], id: &str) -> &'a Row {
    &l.iter()
        .find(|x| x.id == id)
        .unwrap_or_else(|| panic!("{id} missing"))
        .row
}
fn one(l: &[Listing], id: &str) -> Item {
    match find(l, id) {
        Row::Items(v) if v.len() == 1 => v[0].clone(),
        o => panic!("{id}: {o:?}"),
    }
}
fn why(l: &[Listing], id: &str) -> String {
    match find(l, id) {
        Row::Unavailable(w) => w.clone(),
        o => panic!("{id}: expected Unavailable, got {o:?}"),
    }
}

#[test]
fn qc_symlink_to_sudo_named_as_a_tool_is_refused_and_never_run() {
    let q = Q::new();
    write_exec(
        &q.bin.join("sudo"),
        &FAKE_SUDO.replace("@REC@", q.rec.to_str().unwrap()),
    );
    // direct link, and a two-step chain through a neutral name
    std::fs::remove_file(q.bin.join("go")).unwrap();
    symlink(q.bin.join("sudo"), q.bin.join("go")).unwrap();
    std::fs::remove_file(q.bin.join("yarn")).unwrap();
    symlink("hop", q.bin.join("yarn")).unwrap();
    symlink("sudo", q.bin.join("hop")).unwrap();
    let l = q.scan();
    assert!(why(&l, GO_CACHE).contains("refused"), "{l:?}");
    assert!(why(&l, YARN_CACHE).contains("refused"), "{l:?}");
    // a forged confirmed item pointing at the linked name is refused as well
    let mut forged = one(&l, NPM_CACHE);
    forged.category = GO_CACHE;
    forged.argv = os(&q.bin.join("go"), &["clean", "-cache"]);
    assert!(matches!(q.clean(&forged), Outcome::Refused(_)));
    assert!(!q.rec.join("sudo.log").exists(), "sudo must never have run");
    assert!(q.actions().is_empty(), "{:?}", q.actions());
    assert!(
        q.lines("argv.log")
            .iter()
            .all(|l| !l.starts_with("go ") && !l.starts_with("yarn "))
    );
}

#[test]
fn qc_argv_tampering_between_scan_and_confirm_is_refused() {
    let q = Q::new();
    let l = q.scan();
    let base = one(&l, NPM_CACHE);
    assert!(base.argv.len() == 3);
    let mut cases: Vec<(&str, Item)> = Vec::new();
    let mut a = base.clone();
    a.argv.push("--force".into());
    cases.push(("extra --force", a));
    let mut a = base.clone();
    a.argv[2] = "clean".into();
    cases.push(("verify -> clean", a));
    let mut a = base.clone();
    a.argv.pop();
    cases.push(("dropped arg", a));
    let mut a = base.clone();
    a.argv.swap(1, 2);
    cases.push(("reordered", a));
    let mut a = base.clone();
    a.argv[0] = q.bin.join("go").into_os_string();
    cases.push(("other program", a));
    let mut a = base.clone();
    a.argv.clear();
    cases.push(("empty argv", a));
    let mut a = base.clone();
    a.argv.insert(0, q.bin.join("go").into_os_string());
    cases.push(("prefixed program", a));
    let mut a = base.clone();
    a.argv = vec![OsString::from("/bin/sh"), "-c".into(), "id".into()];
    cases.push(("shell", a));
    for (what, it) in cases {
        assert!(
            matches!(q.clean(&it), Outcome::Refused(_)),
            "{what} must be refused"
        );
    }
    assert!(q.actions().is_empty(), "{:?}", q.actions());
    // the untouched item still runs exactly the plan command
    assert_eq!(q.clean(&base), Outcome::Done);
    assert_eq!(q.actions(), ["npm cache verify"]);
}

#[test]
fn qc_busy_tool_blocks_at_confirm() {
    let q = Q::new();
    let l = q.scan();
    let table: [(&str, &str, &[&str]); 6] = [
        (CARGO_REGISTRY, "cargo", &["cargo", "build"]),
        (GO_CACHE, "go", &["go", "test", "./..."]),
        (PIP_CACHE, "pip", &["pip", "install", "x"]),
        (NPM_CACHE, "npm", &["npm", "ci"]),
        (PNPM_STORE, "pnpm", &["pnpm", "install"]),
        (YARN_CACHE, "yarn", &["yarn", "add", "x"]),
    ];
    for (i, (id, who, args)) in table.iter().enumerate() {
        let it = one(&l, id);
        assert_eq!(it.blocked, None, "{id} free at scan");
        let pid = 500 + i as u32;
        q.process(pid, who, args);
        assert_eq!(
            q.clean(&it),
            Outcome::Refused(format!("{who} is running")),
            "{id}"
        );
        std::fs::remove_dir_all(q.proc_root.join(pid.to_string())).unwrap();
    }
    assert!(q.actions().is_empty(), "{:?}", q.actions());
    // cargo is also blocked by a running rustc
    q.process(600, "rustc", &["rustc", "--crate-name", "x"]);
    assert_eq!(
        q.clean(&one(&l, CARGO_REGISTRY)),
        Outcome::Refused("rustc is running".into())
    );
    assert!(q.actions().is_empty());
}

#[test]
fn qc_probe_with_relative_two_lines_or_home_path_is_refused() {
    let q = Q::new();
    let home = q.home.display().to_string();
    let parent = q.home.parent().unwrap().display().to_string();
    q.set("go", "probe.out", "relative/cache\n");
    q.set(
        "pip",
        "probe.out",
        &format!("{}/a\n{}/b\n", q.caches.display(), q.caches.display()),
    );
    q.set("npm", "probe.out", "$HOME/.npm\n");
    q.set("pnpm", "probe.out", &format!("{home}\n"));
    // Adapted: a yarn folder must be v<n>; its root is the folder above home.
    q.set("yarn", "probe.out", &format!("{parent}/v6\n"));
    let l = q.scan();
    assert!(why(&l, GO_CACHE).contains("not a cache folder"), "{l:?}");
    assert!(
        why(&l, PIP_CACHE).contains("no single folder line"),
        "{l:?}"
    );
    assert!(why(&l, NPM_CACHE).contains("not a cache folder"), "{l:?}");
    assert!(why(&l, PNPM_STORE).contains("home folder"), "{l:?}");
    assert!(why(&l, YARN_CACHE).contains("home folder"), "{l:?}");
    // a refused probe lists no item, so nothing can be confirmed or run for it
    assert!(q.actions().is_empty());
}

#[test]
fn qc_gradle_has_no_action() {
    let q = Q::new();
    write_exec(
        &q.bin.join("gradle"),
        &FAKE.replace("@REC@", q.rec.to_str().unwrap()),
    );
    let c = q.home.join(".gradle/caches/m");
    std::fs::create_dir_all(&c).unwrap();
    std::fs::write(c.join("f"), vec![b'x'; 20_000]).unwrap();
    assert_eq!(action_argv(&q.bin.join("gradle"), GRADLE, WHOLE), None);
    assert!(
        TOOLS.iter().all(|t| t.id != GRADLE),
        "no tool row for gradle"
    );
    let l = q.scan();
    let g = one(&l, GRADLE);
    assert!(g.argv.is_empty() && !g.selected && g.blocked.is_some());
    // even an item forged to be unblocked with a command is refused
    let mut f = g.clone();
    f.blocked = None;
    f.argv = os(&q.bin.join("gradle"), &["--stop"]);
    assert!(matches!(q.clean(&f), Outcome::Refused(_)));
    assert!(q.lines("argv.log").iter().all(|l| !l.starts_with("gradle")));
    assert!(c.join("f").exists(), "gradle cache untouched");
}
