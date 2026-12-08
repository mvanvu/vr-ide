//! M6b: the monitor runtime wiring through a real orchestrator, the real monitor spawner and a
//! fake claude (never a real one): a temp repo, run and state folders, a local plugin origin,
//! and a fake clock for the cadence.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::monitor::{MonitorSetup, reconcile_at_start};
use super::{Orchestrator, Paths, Role, ServerSessions};
use crate::ai::monitor_tab_tests::finding;
use crate::orch::mcp::{self, Token};
use crate::orch::mon_apply::{self, WorkConfig};
use crate::orch::mon_collect::Outcome;
use crate::orch::mon_model::{
    ChangesRow, Destination, Edit, FindingClass, MrPhase, MrRecord, Proposal, ProposalKind,
    ProposalRecord, ProposalState, PushState,
};
use crate::orch::mon_pr::PrConfig;
use crate::orch::mon_run::{Clock, SCAN_EVERY};
use crate::orch::mon_store::MonitorStore;
use crate::orch::store::{Access, OrchestratorLock};
use crate::orch::tools::{CHECKPOINT_NUDGE, MonitorFeed};
use crate::orch::worker::{self, WorkerEnv};

const T0: i64 = 1_764_600_000;

const BOARD_MD: &str = "# Tasks\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T1 | one | be | — | — | BASE | `src/acme_shop.rs` | `cargo test` | S | sonnet | queued | 0 |\n";

/// The fake claude. Logs its argv, cwd and digest; prints the monitor's init event (tools from
/// `FAKE_TOOLS`); then, by `FAKE_MODE`: `report` calls report_findings over the team socket the
/// way the bridge does (a scan: one rules finding quoting line L1; a draft: an empty report) and
/// exits 0; `hang` writes its pid and waits to be killed.
const FAKE_CLAUDE: &str = r##"#!/usr/bin/python3
import json, os, socket, sys, time
args = sys.argv[1:]
if args[:1] == ["--probe"]:
    sys.exit(0)
d = os.environ["FAKE_DIR"]
cwd = os.getcwd()
stage = "draft" if cwd.endswith("-draft") else "scan"
scan = os.path.basename(cwd).rsplit("-", 1)[0]
digest = open("digest.md").read()
with open(os.path.join(d, "run.%d.tmp" % os.getpid()), "w") as f:
    json.dump({"args": args, "cwd": cwd, "digest": digest, "pid": os.getpid()}, f)
os.rename(os.path.join(d, "run.%d.tmp" % os.getpid()), os.path.join(d, "run.%d" % os.getpid()))
sys.stdin.readline()
tools = json.loads(os.environ.get("FAKE_TOOLS", '["Read","Grep","Glob","mcp__vr-ide-team__report_findings"]'))
print(json.dumps({"type": "system", "subtype": "init", "session_id": "x", "model": "m",
                  "tools": tools, "plugins": [], "agents": ["general-purpose"]}), flush=True)
if os.environ.get("FAKE_MODE") == "hang":
    while True:
        time.sleep(0.05)
time.sleep(0.3)
cfg = json.load(open(args[args.index("--mcp-config") + 1]))
srv = list(cfg["mcpServers"].values())[0]
path = srv["args"][srv["args"].index("--socket") + 1]
token = srv["env"]["VR_IDE_TEAM_TOKEN"]
findings = []
if stage == "scan":
    line = next(l for l in digest.splitlines() if l.startswith("L1 "))
    findings = [{"line_id": "L1", "quote": line.split(": ", 1)[1], "class": "rules",
                 "rule_ref": "gap: fake rule", "text": "A gap in the rules.", "effect": "none"}]
s = socket.socket(socket.AF_UNIX)
s.connect(path)
f = s.makefile("rwb")
def send(o):
    f.write((json.dumps(o) + "\n").encode())
    f.flush()
def recv():
    return json.loads(f.readline())
send({"vr_ide_auth": token})
auth = recv()
send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})
recv()
send({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "report_findings",
      "arguments": {"scan_id": scan, "stage": stage, "findings": findings, "proposals": []}}})
reply = recv()
with open(os.path.join(d, "report.%s.json" % stage), "w") as out:
    json.dump({"auth": auth, "reply": reply}, out)
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "done"}), flush=True)
"##;

#[derive(Clone)]
struct FakeClock(Arc<AtomicI64>);

impl FakeClock {
    fn at(t: i64) -> FakeClock {
        FakeClock(Arc::new(AtomicI64::new(t)))
    }
    fn set(&self, t: i64) {
        self.0.store(t, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Fx {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    paths: Paths,
    fake: PathBuf,
    claude: PathBuf,
}

/// A repo with a board, run/log/state folders and the fake claude, in one short temp folder
/// (a socket path must stay short).
fn fx() -> Fx {
    let tmp = tempfile::Builder::new()
        .prefix("m6b")
        .tempdir_in("/tmp")
        .unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
    fs::write(repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
    let paths = Paths {
        run_dir: root.join("run"),
        log_dir: root.join("logs"),
        state_dir: root.join("state"),
    };
    fs::create_dir_all(&paths.state_dir).unwrap();
    fs::set_permissions(&paths.state_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let fake = root.join("fake");
    fs::create_dir_all(root.join("home")).unwrap();
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
    let claude = crate::ai_tests::script(&root.join("bin"), "claude", FAKE_CLAUDE);
    Fx {
        _tmp: tmp,
        root,
        repo,
        paths,
        fake,
        claude,
    }
}

fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An orchestrating start, retried while a child another test thread forked holds a copy of
/// an old lock fd.
fn owner(fx: &Fx) -> Orchestrator {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let o = Orchestrator::start(&fx.repo, &fx.paths, Instant::now()).unwrap();
        if o.role() == Role::Orchestrator {
            return o;
        }
        assert!(Instant::now() < deadline, "the lock was never free");
        drop(o);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The worker environment of `o` with the fake claude in mode `mode`.
fn workers(o: &Orchestrator, fx: &Fx, mode: &str) -> WorkerEnv {
    let server = o.server.clone().unwrap();
    WorkerEnv {
        repo: fx.repo.clone(),
        claude: fx.claude.clone(),
        vr_ide: std::env::current_exe().unwrap(),
        state_dir: fx.paths.state_dir.clone(),
        run: Default::default(),
        run_dir: fx.paths.run_dir.clone(),
        base_env: [
            ("PATH", "/usr/bin:/bin".to_owned()),
            ("HOME", fx.root.join("home").to_string_lossy().into_owned()),
            ("FAKE_DIR", fx.fake.to_string_lossy().into_owned()),
            ("FAKE_MODE", mode.to_owned()),
            ("LANG", "C".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect(),
        sessions: Arc::new(ServerSessions {
            socket: server.socket_path().to_path_buf(),
            server: Arc::downgrade(&server),
        }),
        dog: Arc::clone(o.watchdog()),
        limits: worker::Limits::default(),
        live: Arc::default(),
    }
}

/// Binds a leader grant and pins its team run to the fixture's snapshot (as start_run does).
fn pin_leader(o: &Orchestrator, fx: &Fx) -> Token {
    let server = o.server.clone().unwrap();
    let token = server.issue(mcp::Role::Leader).unwrap();
    assert!(server.bind_root(&token, std::process::id()));
    assert!(o.pin_run(
        &token,
        crate::ai::plugin_fixture::pinned(&fx.paths.state_dir)
    ));
    token
}

fn setup(
    o: &Orchestrator,
    fx: &Fx,
    mode: &str,
    clock: &FakeClock,
    work: Option<WorkConfig>,
) -> MonitorSetup {
    MonitorSetup {
        workers: workers(o, fx, mode),
        work,
        pr: None,
        state: fx.paths.state_dir.clone(),
        lang: crate::i18n::Lang::En,
        tick: Duration::from_millis(40),
        clock: Box::new(clock.clone()),
    }
}

/// The published store handle, once the start reconcile ended.
fn store_of(o: &Orchestrator) -> Arc<Mutex<MonitorStore>> {
    let mut got = None;
    until("the monitor store", 20, || {
        got = o.monitor_store();
        got.is_some()
    });
    got.unwrap()
}

/// Monitoring on with a scan already due (the last one long ago) and one heavy outcome as new
/// input.
fn turn_on_due(o: &Orchestrator, store: &Arc<Mutex<MonitorStore>>, now: i64) {
    lock_within(store, 15)
        .update(|f| {
            f.state.on = true;
            f.state.last_scan = Some(now - SCAN_EVERY - 1);
        })
        .unwrap();
    o.monitor.as_ref().unwrap().shared().outcome(
        "T1",
        Outcome::Heavy {
            exit: 101,
            command: "cargo test".into(),
        },
    );
}

/// The store handle's guard, or a failed test when it stays taken (a deadlocked monitor thread
/// holds it forever).
fn lock_within(
    store: &Arc<Mutex<MonitorStore>>,
    secs: u64,
) -> std::sync::MutexGuard<'_, MonitorStore> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(g) = store.try_lock() {
            return g;
        }
        assert!(Instant::now() < end, "the monitor store stayed locked");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The fake's runs, by the stage of their folder.
fn runs(fx: &Fx, stage: &str) -> Vec<Value> {
    let mut v: Vec<Value> = fs::read_dir(&fx.fake)
        .unwrap()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("run.") && !n.ends_with(".tmp")
        })
        .filter_map(|e| serde_json::from_str::<Value>(&fs::read_to_string(e.path()).ok()?).ok())
        .filter(|r| {
            r["cwd"]
                .as_str()
                .is_some_and(|c| c.ends_with(&format!("-{stage}")))
        })
        .collect();
    v.sort_by_key(|r| r["cwd"].as_str().unwrap_or("").to_owned());
    v
}

fn args_of(run: &Value) -> Vec<String> {
    run["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect()
}

fn alive(pid: u64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && !fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
            s.rsplit(')')
                .next()
                .is_some_and(|r| r.trim_start().starts_with('Z'))
        })
}

fn monitor_folders(fx: &Fx) -> Vec<String> {
    fs::read_dir(fx.paths.run_dir.join("monitor"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_full_scan_runs_the_real_spawner_then_the_draft_on_the_runs_snapshot() {
    let fx = fx();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let clock = FakeClock::at(T0);
    assert!(o.start_monitor_with(setup(&o, &fx, "report", &clock, None)));
    let store = store_of(&o);
    turn_on_due(&o, &store, T0);

    let scan_id = format!("s{T0}");
    until("the draft's report", 30, || {
        fx.fake.join("report.draft.json").exists()
    });
    until("the draft to end", 20, || {
        !o.monitor_running() && monitor_folders(&fx).is_empty()
    });

    // The scan: sonnet, Read/Grep/Glob only, cwd its digest folder under the run dir; its report
    // was taken (the session's init passed the check) and stored.
    let scan = runs(&fx, "scan");
    assert_eq!(scan.len(), 1, "{scan:?}");
    let a = args_of(&scan[0]);
    let model = |a: &[String]| a[a.iter().position(|x| x == "--model").unwrap() + 1].clone();
    assert_eq!(model(&a), "sonnet");
    assert!(
        a.windows(2).any(|w| w == ["--tools", "Read,Grep,Glob"]),
        "{a:?}"
    );
    assert_eq!(
        scan[0]["cwd"],
        json!(fx.paths.run_dir.join(format!("monitor/{scan_id}-scan")))
    );
    assert!(scan[0]["digest"].as_str().unwrap().contains("cargo test"));
    let report: Value =
        serde_json::from_str(&fs::read_to_string(fx.fake.join("report.scan.json")).unwrap())
            .unwrap();
    assert_eq!(report["auth"], json!({"vr_ide_auth": "ok"}));
    let text = report["reply"]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("\"accepted\":1"), "{report}");
    let file = store.lock().unwrap().data().clone();
    assert!(
        file.findings
            .iter()
            .any(|r| r.scan_id == scan_id && r.finding.class == FindingClass::Rules),
        "{:?}",
        file.findings
    );
    // The draft: opus, and the code-chosen target's text from the pinned snapshot in its digest.
    let draft = runs(&fx, "draft");
    assert_eq!(draft.len(), 1);
    assert_eq!(model(&args_of(&draft[0])), "opus");
    assert!(
        draft[0]["digest"]
            .as_str()
            .unwrap()
            .contains("dev-team skill")
    );
    // The cursor is committed, nothing is pending, the folders are gone.
    let file = store.lock().unwrap().data().clone();
    assert_eq!(file.state.last_scan, Some(T0));
    assert!(!file.state.cursors.sources.contains_key("mon_run:pending"));
    assert!(
        o.take_notices().iter().all(|n| !n.contains("monitor")),
        "no failure notice"
    );
    drop(o);
}

#[test]
fn the_verifier_cap_drops_only_while_a_stage_runs_and_off_kills_its_group() {
    let fx = fx();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let env = o.tools().unwrap().clone();
    let cap = env.configured_caps().max_verifiers;
    assert_eq!(env.caps().max_verifiers, cap);
    let clock = FakeClock::at(T0);
    assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, None)));
    let store = store_of(&o);
    turn_on_due(&o, &store, T0);
    until("the stage", 30, || runs(&fx, "scan").len() == 1);
    until("the running flag", 10, || o.monitor_running());
    assert_eq!(
        env.caps().max_verifiers,
        cap - 1,
        "one slot is the monitor's"
    );
    let pid = runs(&fx, "scan")[0]["pid"].as_u64().unwrap();
    assert!(alive(pid));

    // Team: Monitor Off (the store's switch): the stage's group is killed, its folder removed,
    // and the scheduler gets its slot back.
    store.lock().unwrap().set_on(false).unwrap();
    until("the stage to stop", 10, || !o.monitor_running());
    until("the fake to die", 10, || !alive(pid));
    assert_eq!(env.caps().max_verifiers, cap);
    until("the folder to go", 10, || monitor_folders(&fx).is_empty());
    let file = store.lock().unwrap().data().clone();
    assert!(!file.state.cursors.sources.contains_key("mon_run:pending"));
}

/// Review M6b (blocker): the tools' monitor desk is taken before the store by leader views, so
/// the monitor thread never takes the desk while it holds the store: stages stopped by off (and
/// ended ones, the same close path) are closed after the tick let the store go.
#[test]
fn leader_views_starting_while_stages_stop_never_deadlock_the_monitor() {
    use std::sync::atomic::AtomicBool;
    let fx = fx();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let env = Arc::clone(o.tools().unwrap());
    let clock = FakeClock::at(T0);
    assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, None)));
    let store = store_of(&o);

    // A leader tab starting over and over: desk, then the store (a new grant's baseline).
    let quit = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let views = {
        let (env, quit) = (Arc::clone(&env), Arc::clone(&quit));
        std::thread::spawn(move || {
            // A few tab numbers over and over: each start inserts a fresh grant (so its baseline
            // takes the store again) without growing the grant map; a yield per round leaves
            // the monitor thread its turn at the desk.
            let mut n = 0;
            while !quit.load(Ordering::SeqCst) {
                env.start_leader_view(1000 + n, None);
                n = (n + 1) % 8;
                std::thread::yield_now();
            }
            let _ = done_tx.send(());
        })
    };
    for k in 1..=4 {
        // An hour apart: the hourly cap and the probe gap never hold a cycle back.
        let now = T0 + k * 3600;
        clock.set(now);
        turn_on_due(&o, &store, now);
        until("the stage", 30, || o.monitor_running());
        lock_within(&store, 15).set_on(false).unwrap();
        until("the stage to stop (no deadlock)", 15, || {
            !o.monitor_running()
        });
    }
    quit.store(true, Ordering::SeqCst);
    done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("the leader views deadlocked with the monitor thread");
    views.join().unwrap();
    until("the folders to go", 10, || monitor_folders(&fx).is_empty());
}

/// Review M6b (minor): the verifier slot is the monitor's as soon as its state machine asks
/// for a stage, before the launch; a stage that does not start gives it back.
#[test]
fn the_verifier_slot_is_reserved_when_a_stage_is_asked_for_and_freed_when_it_fails_to_start() {
    use crate::orch::mon_run::{Spawner, StageRequest};
    let fx = fx();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let env = Arc::clone(o.tools().unwrap());
    let cap = env.configured_caps().max_verifiers;
    let mut spawner = super::monitor::StageSpawner::new(Arc::clone(&env));
    let req = StageRequest {
        scan_id: format!("s{T0}"),
        stage: crate::orch::mon_model::Stage::Scan,
        digest: fx.paths.run_dir.join(format!("monitor/s{T0}-scan")),
        brief: "brief".into(),
        lines: Vec::new(),
    };
    let stage = spawner.spawn(&req).unwrap();
    assert_eq!(
        env.caps().max_verifiers,
        cap - 1,
        "reserved before any launch"
    );
    drop(stage);
    env.set_monitor_flags(false, false);

    // A stage whose session cannot be spawned (no claude there): the slot comes back.
    let clock = FakeClock::at(T0);
    let mut s = setup(&o, &fx, "hang", &clock, None);
    s.workers.claude = fx.root.join("bin/missing-claude");
    // Slow ticks: the counted failure stays readable until a retry could run.
    s.tick = Duration::from_millis(400);
    assert!(o.start_monitor_with(s));
    let store = store_of(&o);
    turn_on_due(&o, &store, T0);
    // The failed attempt is counted (a launch refused or a session that died at once).
    until("the counted failure", 30, || {
        let g = store.lock().unwrap();
        g.data().state.cursors.sources.get("mon_run:failures") == Some(&1)
    });
    until("the slot back", 10, || env.caps().max_verifiers == cap);
    assert!(runs(&fx, "scan").is_empty());
}

/// Review M6b (minor): a panic in a tick resets what the monitor published (one verifier slot
/// less, the checkpoint nudge) and says so.
#[test]
fn a_panicking_tick_gives_the_slot_back_and_posts_a_notice() {
    let fx = fx();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let env = Arc::clone(o.tools().unwrap());
    let cap = env.configured_caps().max_verifiers;
    let clock = FakeClock::at(T0);
    assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, None)));
    let store = store_of(&o);
    turn_on_due(&o, &store, T0);
    until("the stage", 30, || runs(&fx, "scan").len() == 1);
    until("the running flag", 10, || o.monitor_running());
    assert_eq!(env.caps().max_verifiers, cap - 1);
    let pid = runs(&fx, "scan")[0]["pid"].as_u64().unwrap();

    let m = o.monitor.as_ref().unwrap();
    m.shared().panic_next.store(true, Ordering::SeqCst);
    until("the slot back", 10, || env.caps().max_verifiers == cap);
    assert!(!o.monitor_running());
    let notes = m.take_notices();
    assert!(
        notes.iter().any(|n| n.contains("internal error")),
        "{notes:?}"
    );
    // The unwound state machine took its stage down with it.
    until("the fake to die", 10, || !alive(pid));
}

#[test]
fn draft_targets_match_the_rule_id_as_a_word_and_put_its_definition_first() {
    use super::monitor::pick_targets;
    let files = [
        ("agents/a.md", "See BASE-12 and BASE-10 here.\n"),
        ("agents/b.md", "Mentions BASE-1, nothing more.\n"),
        ("agents/c.md", "x BASE-1x y\n"),
        ("skills/d.md", "Uses BASE-1.\n"),
        ("skills/e.md", "also BASE-1\n"),
        (
            "skills/rules.md",
            "| ID | Rule |\n|---|---|\n| BASE-1 | the rule |\n",
        ),
    ];
    let got = pick_targets(files.iter().copied(), &["BASE-1"]);
    assert_eq!(got, ["skills/rules.md", "agents/b.md", "skills/d.md"]);
    // A heading or a list item defines the rule too.
    let got = pick_targets(
        [("a.md", "mention BASE-1"), ("b.md", "## BASE-1 Scope\n")].into_iter(),
        &["BASE-1"],
    );
    assert_eq!(got, ["b.md", "a.md"]);
    let got = pick_targets(
        [
            ("a.md", "mention BASE-1"),
            ("b.md", "- **BASE-1**: scope\n"),
        ]
        .into_iter(),
        &["BASE-1"],
    );
    assert_eq!(got, ["b.md", "a.md"]);
    assert!(pick_targets([("a.md", "BASE-12 only")].into_iter(), &["BASE-1"]).is_empty());
}

#[test]
fn the_leaders_checkpoint_replies_name_monitor_status_while_monitoring_is_on() {
    let fx = fx();
    let mut o = owner(&fx);
    let env = o.tools().unwrap().clone();
    let clock = FakeClock::at(T0);
    assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, None)));
    let store = store_of(&o);
    let server = o.server.clone().unwrap();
    let token = server.issue(mcp::Role::Leader).unwrap();
    assert!(server.bind_root(&token, std::process::id()));
    let mut c = Client::connect(server.socket_path(), &token);
    let checkpoint = |c: &mut Client, tool: &str| {
        let v = c.call(tool, json!({}));
        v.get("checkpoint")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    assert_eq!(
        checkpoint(&mut c, "agent_status"),
        None,
        "monitoring is off"
    );
    store.lock().unwrap().set_on(true).unwrap();
    until("the nudge", 10, || {
        checkpoint(&mut c, "agent_status").is_some()
    });
    let nudge = checkpoint(&mut c, "agent_status").unwrap_or_default();
    assert_eq!(nudge, CHECKPOINT_NUDGE);
    assert!(nudge.contains("monitor_status") && nudge.contains("monitor_ack"));
    store.lock().unwrap().set_on(false).unwrap();
    until("no nudge", 10, || {
        checkpoint(&mut c, "agent_status").is_none()
    });
    drop(env);
}

#[test]
fn a_viewer_runs_no_monitor_and_spawns_nothing() {
    let fx = fx();
    let lock = acquired(&fx.repo);
    let mut v = Orchestrator::start(&fx.repo, &fx.paths, Instant::now()).unwrap();
    assert_eq!(v.role(), Role::Viewer);
    let clock = FakeClock::at(T0);
    // Even with every input given and monitoring on in the store, a viewer starts nothing.
    {
        let mut s =
            MonitorStore::open(&fx.paths.state_dir, &fx.repo, Access::Owner(lock.clone())).unwrap();
        s.set_on(true).unwrap();
    }
    let setup = MonitorSetup {
        workers: WorkerEnv {
            claude: fx.claude.clone(),
            ..worker_env_without_server(&fx)
        },
        work: None,
        pr: None,
        state: fx.paths.state_dir.clone(),
        lang: crate::i18n::Lang::En,
        tick: Duration::from_millis(40),
        clock: Box::new(clock),
    };
    assert!(!v.start_monitor_with(setup));
    assert!(!v.start_monitor(&vr_config::TeamSettings::default(), crate::i18n::Lang::En));
    assert!(v.monitor.is_none() && v.monitor_store().is_none() && !v.monitor_running());
    std::thread::sleep(Duration::from_millis(300));
    assert!(runs(&fx, "scan").is_empty());
    assert!(monitor_folders(&fx).is_empty());
}

/// The orchestrator lock of `repo`, retried (see [`owner`]).
fn acquired(repo: &Path) -> Arc<OrchestratorLock> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(l) = OrchestratorLock::try_acquire(repo).unwrap() {
            return Arc::new(l);
        }
        assert!(Instant::now() < deadline, "the lock was never free");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A worker environment with no server behind it (a viewer has none).
fn worker_env_without_server(fx: &Fx) -> WorkerEnv {
    struct NoServer;
    impl worker::Sessions for NoServer {
        fn socket_path(&self) -> PathBuf {
            PathBuf::from("/nonexistent.sock")
        }
        fn issue(&self, _: mcp::Role) -> std::io::Result<Token> {
            Err(std::io::Error::other("no server"))
        }
        fn bind_root(&self, _: &Token, _: u32) -> bool {
            false
        }
        fn revoke(&self, _: &Token) {}
    }
    WorkerEnv {
        repo: fx.repo.clone(),
        claude: fx.claude.clone(),
        vr_ide: std::env::current_exe().unwrap(),
        state_dir: fx.paths.state_dir.clone(),
        run: Default::default(),
        run_dir: fx.paths.run_dir.clone(),
        base_env: Vec::new(),
        sessions: Arc::new(NoServer),
        dog: crate::orch::watchdog::Watchdog::new(),
        limits: worker::Limits::default(),
        live: Arc::default(),
    }
}

// ---- the start reconcile (AC-M9)

const SKILL: &str = "skills/dev-team/SKILL.md";

/// A bare origin with one commit and vr-ide's work clone of it under `<state>/team/work`; git
/// with a temp HOME, local paths only.
fn work_fixture(fx: &Fx) -> WorkConfig {
    let home = fx.root.join("githome");
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join(".gitconfig"),
        "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
    )
    .unwrap();
    let env: Vec<(OsString, OsString)> = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.clone().into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ];
    let git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter().cloned())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let seed = fx.root.join("seed");
    let origin = fx.root.join("origin.git");
    fs::create_dir_all(seed.join("skills/dev-team")).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    fs::write(seed.join(SKILL), "# Dev team\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-q", "-m", "first"]);
    git(
        &fx.root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    git(
        &seed,
        &["push", "-q", origin.to_str().unwrap(), "main:main"],
    );
    fs::create_dir_all(fx.paths.state_dir.join("team")).unwrap();
    WorkConfig {
        dir: fx.paths.state_dir.join("team/work"),
        repo: origin.to_str().unwrap().to_owned(),
        branch: "main".into(),
        timeout: Duration::from_secs(30),
        git_env: Some(env),
    }
}

/// A landing left at `committed` by an earlier instance: its commit on `team-rules/3` in the
/// work clone and its record in the monitor store.
fn interrupted_landing(fx: &Fx, cfg: &WorkConfig) {
    let w = mon_apply::open_work(cfg).unwrap();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(
            &base,
            &[(SKILL.to_owned(), b"# Dev team\nmore\n".to_vec())],
            "three",
        )
        .unwrap();
    w.set_rules_branch("team-rules/3", &c, None).unwrap();
    let lock = acquired(&fx.repo);
    let mut s = MonitorStore::open(&fx.paths.state_dir, &fx.repo, Access::Owner(lock)).unwrap();
    s.update(|f| {
        f.mrs.push(MrRecord {
            n: 3,
            proposal: "P-7".into(),
            branch: "team-rules/3".into(),
            phase: MrPhase::Committed,
            gate_log: String::new(),
            commit: Some(c.to_string()),
        })
    })
    .unwrap();
}

fn rules_branch(cfg: &WorkConfig) -> bool {
    let w = vr_git_write::WorkClone::open(
        &cfg.dir,
        vr_git_write::PluginUrl::new(&cfg.repo).unwrap(),
        vr_git_write::MainBranch::new(&cfg.branch).unwrap(),
        vr_git_write::Options {
            timeout: cfg.timeout,
            env: cfg.git_env.clone(),
            ..vr_git_write::Options::default()
        },
    )
    .unwrap();
    w.branch_oid("team-rules/3").unwrap().is_some()
}

fn phase_on_disk(fx: &Fx) -> MrPhase {
    let s = MonitorStore::open(&fx.paths.state_dir, &fx.repo, Access::ReadOnly).unwrap();
    s.data().mrs[0].phase
}

#[test]
fn the_orchestrator_settles_an_interrupted_landing_before_it_hands_out_the_store() {
    let fx = fx();
    let cfg = work_fixture(&fx);
    interrupted_landing(&fx, &cfg);
    assert!(rules_branch(&cfg));
    let mut o = owner(&fx);
    let clock = FakeClock::at(T0);
    // Every git call of the start reconcile takes a while, so a handle handed out before the
    // reconcile ends would still show the interrupted record.
    let slow = fx.root.join("slowbin");
    fs::create_dir_all(&slow).unwrap();
    let real = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("git"))
                .find(|g| g.is_file())
        })
        .unwrap();
    crate::ai_tests::script(
        &slow,
        "git",
        &format!("#!/bin/sh\nsleep 0.3\nexec '{}' \"$@\"\n", real.display()),
    );
    let mut slow_cfg = cfg.clone();
    for (k, v) in slow_cfg.git_env.as_mut().unwrap() {
        if k == "PATH" {
            *v = OsString::from(format!("{}:{}", slow.display(), v.to_string_lossy()));
        }
    }
    assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, Some(slow_cfg))));
    // The handle comes out only after the reconcile: the record is settled by then.
    let store = store_of(&o);
    let rec = store.lock().unwrap().data().mrs[0].clone();
    assert_eq!(rec.phase, MrPhase::Aborted, "{rec:?}");
    assert!(!rules_branch(&cfg), "the landing's branch was removed");
    assert_eq!(phase_on_disk(&fx), MrPhase::Aborted);
    // Once: a second reconcile finds nothing left.
    assert!(
        reconcile_at_start(
            &store,
            Some(&cfg),
            &fx.paths.state_dir,
            crate::i18n::Lang::En
        )
        .is_empty()
    );
}

#[test]
fn a_viewer_start_leaves_an_interrupted_landing_and_its_branch_untouched() {
    let fx = fx();
    let cfg = work_fixture(&fx);
    interrupted_landing(&fx, &cfg);
    // Another vr-ide orchestrates the repo: this one is a viewer.
    let _lock = acquired(&fx.repo);
    let mut v = Orchestrator::start(&fx.repo, &fx.paths, Instant::now()).unwrap();
    assert_eq!(v.role(), Role::Viewer);
    let clock = FakeClock::at(T0);
    let setup = MonitorSetup {
        workers: worker_env_without_server(&fx),
        work: Some(cfg.clone()),
        pr: None,
        state: fx.paths.state_dir.clone(),
        lang: crate::i18n::Lang::En,
        tick: Duration::from_millis(40),
        clock: Box::new(clock),
    };
    assert!(!v.start_monitor_with(setup));
    let team = vr_config::TeamSettings {
        plugin_repo: cfg.repo.clone(),
        plugin_branch: cfg.branch.clone(),
        plugin_work: cfg.dir.to_string_lossy().into_owned(),
        ..Default::default()
    };
    assert!(!v.start_monitor(&team, crate::i18n::Lang::En));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(phase_on_disk(&fx), MrPhase::Committed);
    assert!(rules_branch(&cfg), "the viewer removed nothing");
}

// ---------------------------------------------------------------- the PR lane (D-WS2-8)

/// A text proposal for the plugin repository on [`SKILL`] (rules finding F-1 of scan S-1).
fn repo_text(id: &str, state: ProposalState) -> ProposalRecord {
    ProposalRecord {
        proposal: Proposal {
            id: id.into(),
            findings: vec!["F-1".into()],
            kind: ProposalKind::Text,
            destination: Destination::Repo,
            targets: vec![SKILL.into()],
            edits: vec![Edit {
                target: SKILL.into(),
                old: "# Dev team".into(),
                new: "# Dev team, dated".into(),
            }],
            changes_row: ChangesRow {
                change: "Date the skill title".into(),
                target: "dev-team/SKILL.md".into(),
                reason: "F-1".into(),
            },
            commit_message: "Date the skill title".into(),
            rationale: "The skill title was undated.".into(),
            content_hash: String::new(),
            target_blobs: BTreeMap::new(),
            safety: false,
        },
        scan_id: "S-1".into(),
        state,
        reject_reason: None,
    }
}

/// The PR setup of [`work_fixture`]'s clone: a local-path plugin repository, so the branch is
/// pushed and no pull request is asked for (gh is never run).
fn pr_setup(cfg: &WorkConfig) -> PrConfig {
    PrConfig {
        work: cfg.clone(),
        github: None,
        gh: None,
        env: None,
        timeout: Duration::from_secs(30),
    }
}

/// `spec` (`<ref>:<path>`) in [`work_fixture`]'s bare origin; None when it is not there.
fn origin_show(fx: &Fx, spec: &str) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(fx.root.join("origin.git"))
        .args(["show", spec])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", fx.root.join("githome"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn state_of(store: &Arc<Mutex<MonitorStore>>, id: &str) -> ProposalState {
    lock_within(store, 15)
        .data()
        .proposals
        .iter()
        .find(|p| p.proposal.id == id)
        .unwrap_or_else(|| panic!("no proposal {id}"))
        .state
}

#[test]
fn while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch() {
    let fx = fx();
    let cfg = work_fixture(&fx);
    let mut o = owner(&fx);
    let clock = FakeClock::at(T0);
    let mut s = setup(&o, &fx, "hang", &clock, Some(cfg.clone()));
    s.pr = Some(pr_setup(&cfg));
    assert!(o.start_monitor_with(s));
    let store = store_of(&o);
    lock_within(&store, 15)
        .update(|f| {
            f.state.on = true;
            f.findings.push(finding("F-1", FindingClass::Rules));
            f.proposals.push(repo_text("P-1", ProposalState::Waiting));
        })
        .unwrap();
    // Review MPR: before the watched leader is known (a restart, before `set_leader`) the lane
    // takes nothing, so one team run never gets a second, runtime-keyed branch (D-WS2-8).
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state_of(&store, "P-1"), ProposalState::Waiting);
    {
        let f = lock_within(&store, 15).data().clone();
        assert!(f.pr.runs.is_empty() && f.pr.tried.is_empty(), "{:?}", f.pr);
    }
    // The view's approve has no run either (`mon_pr::NO_RUN`: its commit is refused).
    assert_eq!(
        o.monitor_run_key().as_deref(),
        Some(crate::orch::mon_pr::NO_RUN)
    );
    o.monitor
        .as_ref()
        .expect("a monitor runs")
        .set_leader(Some("lead-1".into()), Some(TEAM_RUN.into()));
    // No `a`: the monitor thread commits it by itself while monitoring is on (D-WS2-8).
    until("P-1 in PR", 60, || {
        state_of(&store, "P-1") == ProposalState::InPr
    });
    // `in PR` is recorded before the push (nothing unrecorded is ever pushed): the branch is on
    // origin once the run's push state is settled.
    until("the run's push", 60, || {
        lock_within(&store, 15)
            .data()
            .pr
            .runs
            .first()
            .is_some_and(|r| r.push != PushState::Untried)
    });
    assert_eq!(
        lock_within(&store, 15).data().pr.runs[0].push,
        PushState::Pushed
    );
    // AC-M1: the run's branch carries the edit; the plugin branch never moves (AC-M5).
    assert_eq!(
        origin_show(&fx, &format!("team-rules/1:{SKILL}")).as_deref(),
        Some("# Dev team, dated\n")
    );
    assert_eq!(
        origin_show(&fx, &format!("main:{SKILL}")).as_deref(),
        Some("# Dev team\n")
    );
    let f = lock_within(&store, 15).data().clone();
    assert_eq!(f.pr.runs.len(), 1, "{:?}", f.pr.runs);
    // The run is the key the view's approve and revert use too.
    let key = o.monitor_run_key().expect("a monitor runs");
    assert_eq!(key, format!("team:{TEAM_RUN}"), "the leader tab's team run");
    assert_eq!(f.pr.runs[0].run, key);
    assert!(f.pr.tried.iter().any(|t| t == "P-1"), "taken once");
}

/// The leader tab's team run id in these tests (the form of `ai::run_record::RunId`).
const TEAM_RUN: &str = "00c0ffee00c0ffee";

/// P-2: an edit on top of P-1's, so it validates only on a base that holds P-1.
fn repo_text_on_p1() -> ProposalRecord {
    let mut r = repo_text("P-2", ProposalState::Waiting);
    r.proposal.edits = vec![Edit {
        target: SKILL.into(),
        old: "# Dev team, dated".into(),
        new: "# Dev team, dated and kept".into(),
    }];
    r.proposal.changes_row.change = "Keep the dated skill title".into();
    r.proposal.commit_message = "Keep the dated skill title".into();
    r
}

#[test]
fn a_new_leader_session_of_the_same_team_run_commits_onto_the_same_branch() {
    let fx = fx();
    let cfg = work_fixture(&fx);
    let mut o = owner(&fx);
    let clock = FakeClock::at(T0);
    let mut s = setup(&o, &fx, "hang", &clock, Some(cfg.clone()));
    s.pr = Some(pr_setup(&cfg));
    assert!(o.start_monitor_with(s));
    let store = store_of(&o);
    lock_within(&store, 15)
        .update(|f| {
            f.state.on = true;
            f.findings.push(finding("F-1", FindingClass::Rules));
            f.proposals.push(repo_text("P-1", ProposalState::Waiting));
        })
        .unwrap();
    let monitor = o.monitor.as_ref().expect("a monitor runs");
    monitor.set_leader(Some("lead-1".into()), Some(TEAM_RUN.into()));
    until("P-1 in PR", 60, || {
        state_of(&store, "P-1") == ProposalState::InPr
    });
    until("P-1 on origin", 60, || {
        origin_show(&fx, &format!("team-rules/1:{SKILL}")).as_deref() == Some("# Dev team, dated\n")
    });
    // `/clear` (auto-clear types it into team leaders), an account switch, a restart or a
    // promote in place: the leader's claude session is new, its tab's team run is the same.
    monitor.set_leader(Some("lead-2".into()), Some(TEAM_RUN.into()));
    lock_within(&store, 15)
        .update(|f| f.proposals.push(repo_text_on_p1()))
        .unwrap();
    until("P-2 taken and settled", 60, || {
        let f = lock_within(&store, 15).data().clone();
        f.pr.tried.iter().any(|t| t == "P-2")
            && !matches!(
                state_of(&store, "P-2"),
                ProposalState::Waiting | ProposalState::Applying
            )
    });
    let f = lock_within(&store, 15).data().clone();
    // AC-M2 / D-WS2-8: P-2 is one more commit of the same run, on a base that holds P-1.
    assert_eq!(state_of(&store, "P-2"), ProposalState::InPr, "{:?}", f.pr);
    assert_eq!(
        f.pr.runs.len(),
        1,
        "one branch per team run: {:?}",
        f.pr.runs
    );
    let run = &f.pr.runs[0];
    assert_eq!(run.run, format!("team:{TEAM_RUN}"));
    assert_eq!(run.branch, "team-rules/1");
    let committed: Vec<&str> = run.commits.iter().map(|c| c.proposal.as_str()).collect();
    assert_eq!(committed, ["P-1", "P-2"]);
    until("P-2 on origin", 60, || {
        origin_show(&fx, &format!("team-rules/1:{SKILL}")).as_deref()
            == Some("# Dev team, dated and kept\n")
    });
    assert_eq!(
        origin_show(&fx, &format!("team-rules/1^:{SKILL}")).as_deref(),
        Some("# Dev team, dated\n"),
        "P-2's parent is P-1's commit"
    );
    assert!(origin_show(&fx, &format!("team-rules/2:{SKILL}")).is_none());
    assert_eq!(
        o.monitor_run_key().as_deref(),
        Some(format!("team:{TEAM_RUN}").as_str())
    );
}

#[test]
fn with_the_monitor_off_nothing_is_committed_and_an_interrupted_commit_waits_again() {
    let fx = fx();
    let cfg = work_fixture(&fx);
    // An earlier instance quit during a commit: P-1 stayed `applying`; P-2 waits.
    {
        let lock = acquired(&fx.repo);
        let mut s = MonitorStore::open(&fx.paths.state_dir, &fx.repo, Access::Owner(lock)).unwrap();
        s.update(|f| {
            f.findings.push(finding("F-1", FindingClass::Rules));
            f.proposals.push(repo_text("P-1", ProposalState::Applying));
            f.proposals.push(repo_text("P-2", ProposalState::Waiting));
        })
        .unwrap();
    }
    let mut o = owner(&fx);
    let clock = FakeClock::at(T0);
    let mut s = setup(&o, &fx, "hang", &clock, Some(cfg.clone()));
    s.pr = Some(pr_setup(&cfg));
    assert!(o.start_monitor_with(s));
    let store = store_of(&o);
    // The monitor's Owner store open gives every `applying` back (AC-M9) before the store is
    // handed out; it stays waiting and untaken below.
    assert_eq!(
        state_of(&store, "P-1"),
        ProposalState::Waiting,
        "given back before the store is handed out"
    );
    // AC-M3: monitoring is off, so ten ticks later nothing was taken or committed.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state_of(&store, "P-1"), ProposalState::Waiting);
    assert_eq!(state_of(&store, "P-2"), ProposalState::Waiting);
    let f = lock_within(&store, 15).data().clone();
    assert!(f.pr.runs.is_empty() && f.pr.tried.is_empty(), "{:?}", f.pr);
    assert!(origin_show(&fx, &format!("team-rules/1:{SKILL}")).is_none());
}

#[test]
fn a_restart_resumes_the_pending_scan_and_shutdown_stops_the_stage() {
    let fx = fx();
    let clock = FakeClock::at(T0);
    let pid = {
        let mut o = owner(&fx);
        let _leader = pin_leader(&o, &fx);
        assert!(o.start_monitor_with(setup(&o, &fx, "hang", &clock, None)));
        let store = store_of(&o);
        turn_on_due(&o, &store, T0);
        until("the stage", 30, || runs(&fx, "scan").len() == 1);
        let pid = runs(&fx, "scan")[0]["pid"].as_u64().unwrap();
        assert!(alive(pid));
        pid
        // Shutdown (and a re-exec, which drops the runtime the same way).
    };
    until("the fake to die", 10, || !alive(pid));
    assert!(monitor_folders(&fx).is_empty(), "the stage's folder went");
    // The input stays pending with no failure counted; the cursor was not committed.
    {
        let s = MonitorStore::open(&fx.paths.state_dir, &fx.repo, Access::ReadOnly).unwrap();
        let c = &s.data().state.cursors.sources;
        assert_eq!(c.get("mon_run:pending"), Some(&1));
        assert_eq!(c.get("mon_run:failures"), Some(&0));
    }

    // The next start resumes it at the next due slot, from the same stored cursor.
    fs::remove_dir_all(&fx.fake).unwrap();
    fs::create_dir_all(&fx.fake).unwrap();
    let mut o = owner(&fx);
    let _leader = pin_leader(&o, &fx);
    let later = T0 + SCAN_EVERY + 1;
    clock.set(later);
    let mut s = setup(&o, &fx, "report", &clock, None);
    // A slower tick: the in-memory sources are fed again below before the first one.
    s.tick = Duration::from_millis(400);
    assert!(o.start_monitor_with(s));
    let store = store_of(&o);
    {
        // Under the store's guard no tick runs: the pending scan is still there, uncounted.
        let g = store.lock().unwrap();
        let c = &g.data().state.cursors.sources;
        assert_eq!(c.get("mon_run:pending"), Some(&1));
        assert_eq!(c.get("mon_run:failures"), Some(&0));
        // The taps live in memory: the source shows the same input to the new instance.
        o.monitor.as_ref().unwrap().shared().outcome(
            "T1",
            Outcome::Heavy {
                exit: 101,
                command: "cargo test".into(),
            },
        );
    }
    until("the resumed scan's report", 30, || {
        fx.fake.join("report.scan.json").exists()
    });
    let scan = runs(&fx, "scan");
    assert_eq!(scan.len(), 1);
    assert!(
        scan[0]["digest"].as_str().unwrap().contains("cargo test"),
        "same input"
    );
    until("the stages to end", 30, || {
        !o.monitor_running()
            && store.lock().unwrap().data().state.last_scan == Some(later)
            && monitor_folders(&fx).is_empty()
            && fx.fake.join("report.draft.json").exists()
    });
    assert!(o.take_notices().iter().all(|n| !n.contains("skipped")));
}

// ---- a minimal client over the real bridge

struct Client {
    w: std::os::unix::net::UnixStream,
    r: std::io::BufReader<std::os::unix::net::UnixStream>,
    id: i64,
}

impl Client {
    fn connect(socket: &Path, token: &Token) -> Client {
        use std::os::unix::net::UnixStream;
        let (w, bridge_in) = UnixStream::pair().unwrap();
        let (bridge_out, r) = UnixStream::pair().unwrap();
        r.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let (socket, token) = (socket.to_path_buf(), token.clone());
        std::thread::spawn(move || mcp::bridge(&socket, &token, bridge_in, bridge_out));
        let mut c = Client {
            w,
            r: std::io::BufReader::new(r),
            id: 0,
        };
        let v = c.rpc("initialize", json!({"protocolVersion": "2025-06-18"}));
        assert!(v.get("result").is_some(), "{v}");
        c
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
        crate::orch::mcp_proto::write_frame(&mut self.w, &msg).unwrap();
        let f = crate::orch::mcp_proto::read_frame(&mut self.r)
            .unwrap()
            .expect("a reply frame");
        serde_json::from_slice(&f).unwrap()
    }

    /// The JSON a tool answered.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let v = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        assert!(
            v.get("error").is_none() && v["result"]["isError"] != json!(true),
            "{name}: {v}"
        );
        let text = v["result"]["content"][0]["text"].as_str().unwrap_or("{}");
        serde_json::from_str(text).unwrap_or(Value::Null)
    }
}
