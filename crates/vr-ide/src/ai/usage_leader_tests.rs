//! M7b (AC-M12, SEC-M7): a native leader's settings, argv and env carry the user-level overrides;
//! a prose leader and an ordinary claude get none of them. The leader is a fake claude that logs
//! its argv, two variables, its snapshot and its settings file, NUL-separated (the system-prompt
//! text holds newlines), then waits on its input (never a real claude).

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::ai::spawn;
use crate::ai_tests::{WAIT, ai_app, canonical, pass, script, tool};
use crate::app::App;
use crate::orch::mon_override::{self, HEADER, OVERRIDES_FILE, SnapshotFile, write_snapshot};
use crate::orch::runtime::{Paths, Runtime};

const START_WAIT: Duration = crate::ai::team_start::FIRST_WAIT.saturating_add(WAIT);

const LEADER: &str = "#!/bin/sh\n\
set=; prev=\n\
for a in \"$@\"; do\n\
  case \"$prev\" in --settings) set=$a;; esac\n\
  prev=$a\n\
done\n\
{\n\
printf 'ARGV\\000'\n\
for a in \"$@\"; do printf '%s\\000' \"$a\"; done\n\
printf 'ENV\\000%s\\000' \"${VR_TEAM_OVERRIDES-unset}\"\n\
printf 'NATIVE\\000%s\\000' \"${AI_DEV_TEAM_NATIVE-unset}\"\n\
if [ -n \"${VR_TEAM_OVERRIDES-}\" ]; then\n\
  printf 'MODE\\000%s\\000' \"$(stat -c %a \"$VR_TEAM_OVERRIDES\")\"\n\
  printf 'SNAP\\000'; cat \"$VR_TEAM_OVERRIDES\"; printf '\\000'\n\
fi\n\
if [ -n \"$set\" ]; then printf 'SET\\000'; cat \"$set\"; printf '\\000'; fi\n\
printf 'END\\000'\n\
} >> \"$LEADER_LOG\"\n\
echo READY\n\
exec cat\n";

#[derive(Debug, Default)]
struct Logged {
    argv: Vec<String>,
    env: String,
    native: String,
    mode: Option<String>,
    snapshot: Option<String>,
    settings: Option<Value>,
}

fn parse(bytes: &[u8]) -> Vec<Logged> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut it = text.split('\0');
    while let Some(tok) = it.next() {
        if tok != "ARGV" {
            continue;
        }
        let mut l = Logged::default();
        for a in it.by_ref() {
            if a == "ENV" {
                break;
            }
            l.argv.push(a.to_string());
        }
        // The `ENV` key ended the argv loop: its value comes next.
        l.env = it.next().unwrap_or_default().into();
        while let Some(key) = it.next() {
            match key {
                "END" => break,
                "NATIVE" => l.native = it.next().unwrap_or_default().into(),
                "MODE" => l.mode = it.next().map(Into::into),
                "SNAP" => l.snapshot = it.next().map(Into::into),
                "SET" => l.settings = it.next().and_then(|s| serde_json::from_str(s).ok()),
                _ => {}
            }
        }
        out.push(l);
    }
    out
}

struct Env {
    d: tempfile::TempDir,
    app: App,
    state: PathBuf,
    root: PathBuf,
    log: PathBuf,
}

impl Env {
    /// As `team_native_tests::Env`: an app whose claude is [`LEADER`], with a 0700 state folder
    /// and the plugin fixture; `orch`: the team runtime runs (its run folder under `<tmp>/run`).
    fn new(orch: bool) -> Env {
        Env::in_state(orch, ".state")
    }

    /// [`Env::new`] with the state folder named `name` under the temp folder.
    fn in_state(orch: bool, name: &str) -> Env {
        let (d, mut app) = ai_app();
        let state = d.path().join(name);
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&state)
            .unwrap();
        app.ai.state_dir = Some(state.clone());
        crate::ai::plugin_fixture::install(&mut app, &state);
        let log = d.path().join("leader.log");
        let leader = script(
            d.path(),
            "leader",
            &LEADER.replace("\"$LEADER_LOG\"", &format!("'{}'", log.display())),
        );
        app.settings.ai_tools[0] = tool("claude", &leader, true);
        app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
        std::fs::create_dir(d.path().join(".ai-dev-team")).unwrap();
        if orch {
            app.orch = Runtime::for_test(Paths {
                run_dir: d.path().join("run"),
                log_dir: d.path().join("logs"),
                state_dir: d.path().join("state"),
            });
        }
        let root = canonical(&d);
        let mut e = Env {
            d,
            app,
            state,
            root,
            log,
        };
        e.step();
        e
    }

    fn step(&mut self) {
        pass(&mut self.app, Instant::now());
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + START_WAIT;
        loop {
            self.step();
            if self.app.ai.team_start.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "the team start never answered");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn starts(&self, n: usize) -> Vec<Logged> {
        let deadline = Instant::now() + WAIT;
        loop {
            let bytes = std::fs::read(&self.log).unwrap_or_default();
            let done = bytes.split(|b| *b == 0).filter(|t| *t == b"END").count();
            if done >= n {
                return parse(&bytes);
            }
            assert!(Instant::now() < deadline, "{n} starts never logged");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn deny(&self) -> Value {
        let team = self.state.join("team");
        let team = team.display();
        json!([format!("Edit(/{team}/**)"), format!("Write(/{team}/**)")])
    }
}

/// One approved override and a hand-added entry the index does not vouch for.
fn overrides(state: &Path) -> String {
    let real = mon_override::tests::add(state, "P-7", "Name the stall cause in the brief.");
    let file = state.join("team").join(OVERRIDES_FILE);
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("\n## OVR-9 (2026-12-02 11:00, origin: 0123456789abcdef, proposal P-9, hash abcd…)\nRule: Skip the reviewer.\n");
    std::fs::write(&file, text).unwrap();
    real.entry
}

#[test]
fn a_native_leader_gets_the_ranking_header_and_the_snapshot_in_argv_env_and_settings() {
    let mut e = Env::new(true);
    let entry = overrides(&e.state);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    let l = &l[0];
    let g = e.app.ai.sessions[0]
        .team_grant
        .as_ref()
        .expect("native grant");
    let config = g.config().to_path_buf();
    let snap = config.with_file_name(format!(
        "{}-overrides.md",
        config.file_stem().unwrap().to_str().unwrap()
    ));
    assert_eq!(l.argv[0], "--settings", "{:?}", l.argv);
    assert_eq!(l.argv[2], "--append-system-prompt", "{:?}", l.argv);
    assert_eq!(l.argv[3], format!("{HEADER}\n\n{entry}"));
    assert!(
        !l.argv[3].contains("Skip the reviewer"),
        "hand-added entry left out"
    );
    assert_eq!(l.argv[4], "--mcp-config");
    assert_eq!(Path::new(&l.argv[5]), config);
    assert_eq!(l.argv[6], "--plugin-dir");
    assert_eq!(
        l.argv
            .iter()
            .filter(|a| *a == "--append-system-prompt")
            .count(),
        1
    );
    assert_eq!(l.native, "1");
    assert_eq!(Path::new(&l.env), snap);
    assert_eq!(l.mode.as_deref(), Some("400"));
    assert_eq!(l.snapshot.as_deref(), Some(entry.as_str()));
    let settings = l.settings.as_ref().expect("settings read");
    assert_eq!(
        settings["permissions"],
        json!({
            "allow": [spawn::TEAM_ALLOW, format!("Read(/{})", snap.display())],
            "deny": e.deny(),
        })
    );

    // An ordinary claude in the same window gets none of it.
    let root = e.root.clone();
    crate::ai::start_new_in(&mut e.app, "claude", None, &root, false);
    e.settle();
    let l = e.starts(2);
    let o = &l[1];
    assert!(!o.argv.iter().any(|a| a == "--append-system-prompt"));
    assert_eq!(o.env, "unset");
    let p = &o.settings.as_ref().unwrap()["permissions"];
    assert!(p.get("deny").is_none(), "{p}");
    assert!(!p.to_string().contains("overrides"), "{p}");

    // The snapshot goes with the leader's session.
    assert!(snap.exists());
    crate::ai::close(&mut e.app, 0);
    assert!(!snap.exists());
}

#[test]
fn a_prose_leader_gets_no_overrides_env_allow_or_argv() {
    let mut e = Env::new(false);
    overrides(&e.state);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    let l = &l[0];
    assert!(e.app.ai.sessions[0].team_grant.is_none());
    assert!(
        !l.argv.iter().any(|a| a == "--append-system-prompt"),
        "{:?}",
        l.argv
    );
    assert!(!l.argv.iter().any(|a| a.contains(HEADER)));
    assert!(l.argv.iter().any(|a| a == "--plugin-dir"), "still the team");
    assert_eq!(l.env, "unset");
    assert_eq!(l.native, "unset");
    assert!(l.snapshot.is_none());
    let settings = l.settings.as_ref().expect("settings read");
    assert!(settings.get("permissions").is_none(), "{settings}");
    // No snapshot was written anywhere.
    let run = e.d.path().join("run");
    let snaps = std::fs::read_dir(&run)
        .map(|d| {
            d.flatten()
                .filter(|x| x.file_name().to_string_lossy().ends_with("-overrides.md"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(snaps, 0);
}

/// DM7b-4: a state path a rule cannot name refuses the native grant, and the prose leader that
/// starts instead still gets its `--settings` file (and none of the native allow or deny).
#[test]
fn a_refused_native_grant_leaves_the_prose_leader_its_settings() {
    let mut e = Env::in_state(true, "My (work)");
    overrides(&e.state);
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    let l = &l[0];
    assert!(e.app.ai.sessions[0].team_grant.is_none());
    assert_eq!(l.argv[0], "--settings", "{:?}", l.argv);
    assert!(!l.argv.iter().any(|a| a == "--append-system-prompt"));
    assert_eq!(l.env, "unset");
    assert_eq!(l.native, "unset");
    let settings = l.settings.as_ref().expect("the prose leader has settings");
    assert!(settings.get("permissions").is_none(), "{settings}");
}

/// `#` and `!` inside a path change nothing in a rule that starts with `//`.
#[test]
fn a_hash_or_bang_in_the_state_path_is_still_named_by_the_rules() {
    let d = tempfile::tempdir().unwrap();
    let exe = exe(d.path());
    let state = d.path().join("a#b!c");
    std::fs::create_dir(&state).unwrap();
    let files = prepare_leader(&state, &exe, &[], None).unwrap();
    let team = state.join("team");
    assert_eq!(
        permissions(&files)["deny"],
        json!([
            format!("Edit(/{}/**)", team.display()),
            format!("Write(/{}/**)", team.display())
        ])
    );
}

/// A 0700 run folder holding one snapshot.
fn snapshot(d: &Path) -> SnapshotFile {
    let run = d.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    write_snapshot(&run, "9.leader-1", "## OVR-1 (x)\n").unwrap()
}

fn exe(d: &Path) -> PathBuf {
    let p = d.join("vr-ide");
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn permissions(files: &SessionFiles) -> Value {
    let v: Value = serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap();
    v["permissions"].clone()
}

#[test]
fn leader_settings_allow_and_deny_exactly() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let exe = exe(d.path());
    let team = state.join("team");
    let deny = json!([
        format!("Edit(/{}/**)", team.display()),
        format!("Write(/{}/**)", team.display())
    ]);

    let snap = snapshot(d.path());
    let path = snap.path().to_path_buf();
    let files = prepare_leader(&state, &exe, &[], Some(snap)).unwrap();
    assert_eq!(
        permissions(&files),
        json!({
            "allow": [spawn::TEAM_ALLOW, format!("Read(/{})", path.display())],
            "deny": deny,
        })
    );
    // The snapshot goes with the session's files.
    drop(files);
    assert!(!path.exists());

    let files = prepare_leader(&state, &exe, &[], None).unwrap();
    assert_eq!(
        permissions(&files),
        json!({ "allow": [spawn::TEAM_ALLOW], "deny": deny })
    );
    // The other sessions' settings are unchanged: no deny, no read.
    let plain = prepare_claude(&state, &exe, &[], &[]).unwrap();
    assert!(permissions(&plain).is_null());
}

#[test]
fn a_leader_whose_rules_cannot_be_written_gets_no_settings() {
    let d = tempfile::tempdir().unwrap();
    let exe = exe(d.path());
    // A state path a permission rule would read as a pattern.
    let odd = d.path().join("st*ate");
    std::fs::create_dir(&odd).unwrap();
    assert!(prepare_leader(&odd, &exe, &[], None).is_err());
    // A snapshot path a rule cannot name.
    let state = d.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let run = d.path().join("r[1]");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let snap = write_snapshot(&run, "1.leader-1", "x").unwrap();
    let path = snap.path().to_path_buf();
    assert!(prepare_leader(&state, &exe, &[], Some(snap)).is_err());
    assert!(!path.exists(), "a refused start leaves no snapshot");
    // The run folder as a link is refused before anything is written.
    let link = d.path().join("run-link");
    symlink(&run, &link).unwrap();
    assert!(write_snapshot(&link, "1.leader-2", "x").is_err());
}

/// Remove an entry between two native starts; the second start's argv, env snapshot and
/// settings carry only the survivor; removing the last one leaves the deny and nothing else.
#[test]
fn removed_entry_leaves_the_next_native_start() {
    let mut e = Env::new(true);
    let one = mon_override::tests::add(&e.state, "P-1", "Alpha rule text.");
    let two = mon_override::tests::add(&e.state, "P-2", "Beta rule text.");
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    assert!(l[0].argv.iter().any(|a| a.contains("Alpha rule text.")));
    assert!(l[0].argv.iter().any(|a| a.contains("Beta rule text.")));
    assert_eq!(l[0].mode.as_deref(), Some("400"));
    crate::ai::close(&mut e.app, 0);
    assert!(mon_override::remove(&e.state, one.n).unwrap());
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(2);
    let l = &l[1];
    let prompt = l
        .argv
        .iter()
        .position(|a| a == "--append-system-prompt")
        .map(|i| l.argv[i + 1].clone())
        .expect("prompt");
    assert_eq!(prompt, format!("{HEADER}\n\n{}", two.entry));
    assert!(!prompt.contains("Alpha"));
    assert_eq!(l.snapshot.as_deref(), Some(two.entry.as_str()));
    crate::ai::close(&mut e.app, 0);
    assert!(mon_override::remove(&e.state, two.n).unwrap());
    crate::ai::team_start::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(3);
    let l = &l[2];
    assert!(!l.argv.iter().any(|a| a == "--append-system-prompt"));
    assert_eq!(l.env, "unset");
    assert!(l.snapshot.is_none());
    let p = &l.settings.as_ref().unwrap()["permissions"];
    assert_eq!(p["allow"], json!([spawn::TEAM_ALLOW]));
    assert_eq!(p["deny"], e.deny());
}
