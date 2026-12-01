//! P2-9 launch wiring (AC-O10, AC-O11, AC-O12, SEC-O4, SEC-O9, SEC-O13): a team leader gets
//! `--mcp-config`, the allow-list and `AI_DEV_TEAM_NATIVE=1` only from the orchestrator of its
//! repo, with a fresh token on every start, restart, switch and restore; otherwise the prose
//! path with one notice. The leader is a fake claude that logs its argv, its environment and
//! the two files its argv names, then waits on its input (never a real claude).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use serde_json::Value;

use super::{Grant, Prose};
use crate::ai::spawn::{self, Kind, Start, StartMode};
use crate::ai_tests::{WAIT, ai_app, canonical, pass, press, script, tool, wait_exit};
use crate::app::App;
use crate::orch::mcp::{TOKEN_ENV, Token};
use crate::orch::runtime::{Paths, Role, Runtime};

/// How long a team start (Start Team, a switch of a team tab) may take before it answers: its
/// check waits up to [`super::FIRST_WAIT`] for the plugin's first clone, then starts claude like
/// every other start here ([`WAIT`]). A shorter wait fails on a loaded machine while the start
/// is still within its own limit.
const START_WAIT: Duration = super::FIRST_WAIT.saturating_add(WAIT);

/// Logs one `START|<argv>|native=<v>|token=<v>` line per start, then `CFG|<mode>|<json>` and
/// `SET|<json>` for the files after `--mcp-config` and `--settings`, then `END`; then waits on
/// its input.
const LEADER: &str = "#!/bin/sh\n\
cfg=; set=; prev=\n\
for a in \"$@\"; do\n\
  case \"$prev\" in --mcp-config) cfg=$a;; --settings) set=$a;; esac\n\
  prev=$a\n\
done\n\
{\n\
printf 'START|%s|native=%s|token=%s\\n' \"$*\" \"${AI_DEV_TEAM_NATIVE-unset}\" \"${VR_IDE_TEAM_TOKEN-unset}\"\n\
if [ -n \"$cfg\" ]; then printf 'CFG|%s|' \"$(stat -c %a \"$cfg\")\"; tr -d '\\n' < \"$cfg\"; echo; fi\n\
if [ -n \"$set\" ]; then printf 'SET|'; tr -d '\\n' < \"$set\"; echo; fi\n\
echo END\n\
} >> \"$LEADER_LOG\"\n\
echo READY\n\
exec cat\n";

struct Env {
    d: tempfile::TempDir,
    app: App,
    state: PathBuf,
    root: PathBuf,
    log: PathBuf,
    run: PathBuf,
}

/// One start as the fake claude logged it.
#[derive(Debug)]
struct Logged {
    argv: String,
    native: String,
    token_env: String,
    cfg: Option<(String, Value)>,
    settings: Option<Value>,
}

impl Env {
    /// An app whose claude is [`LEADER`], with a 0700 state folder, a statusLine helper and a
    /// `.vr-team/` folder; `orch`: the runtime runs (its sockets under `<tmp>/run`).
    fn new(orch: bool) -> Env {
        let (d, mut app) = ai_app();
        let state = d.path().join(".state");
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
        std::fs::create_dir(d.path().join(".vr-team")).unwrap();
        let run = d.path().join("run");
        if orch {
            app.orch = Runtime::for_test(Paths {
                run_dir: run.clone(),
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
            run,
        };
        e.step();
        e
    }

    fn step(&mut self) {
        pass(&mut self.app, Instant::now());
    }

    /// Loop passes until no team start waits, for as long as a start may take ([`START_WAIT`]).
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

    /// Every start the fake claude logged, once there are `n`.
    fn starts(&self, n: usize) -> Vec<Logged> {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = std::fs::read_to_string(&self.log).unwrap_or_default();
            // A start is complete once its `END` line is there (the lines are several writes).
            if text.lines().filter(|l| *l == "END").count() >= n {
                return parse(&text);
            }
            assert!(
                Instant::now() < deadline,
                "{n} starts never logged:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn team_notices(&self) -> Vec<String> {
        self.app
            .notices
            .iter()
            .map(|n| n.text.clone())
            .filter(|t| t.starts_with("AI team:"))
            .collect()
    }

    fn socket(&self) -> PathBuf {
        let o = self.app.orch.get().expect("runtime");
        o.server().expect("server").socket_path().to_path_buf()
    }

    fn grant(&self, i: usize) -> &Grant {
        self.app.ai.sessions[i].team_grant.as_ref().expect("grant")
    }

    /// Leader config files in the run folder.
    fn configs(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.run)
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.to_string_lossy().contains(".leader-"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// The token is unknown to the server (revoked): it cannot be bound any more.
    fn revoked(&self, token: &Token) -> bool {
        let o = self.app.orch.get().unwrap();
        !o.server().unwrap().bind_root(token, std::process::id())
    }

    /// Ends session `i`'s run (hang-up) and waits for the exit.
    fn end(&mut self, i: usize) {
        self.app.ai.sessions[i].tab.hang_up();
        wait_exit(&self.app, i);
        self.step();
    }
}

/// A run killed while it wrote (team_start_unbound) leaves a partial `CFG|` / `SET|` line, and
/// the next run's `START|` may follow it on the same line: a line is read from its last
/// `START|`, and a record whose JSON is cut off is left out (that run was killed anyway).
fn parse(text: &str) -> Vec<Logged> {
    let mut out: Vec<Logged> = Vec::new();
    for line in text.lines() {
        let line = line.rfind("START|").map_or(line, |at| &line[at..]);
        if let Some(rest) = line.strip_prefix("START|") {
            let (argv, tail) = rest.rsplit_once("|native=").unwrap();
            let (native, token) = tail.split_once("|token=").unwrap();
            out.push(Logged {
                argv: argv.into(),
                native: native.into(),
                token_env: token.into(),
                cfg: None,
                settings: None,
            });
        } else if let Some(rest) = line.strip_prefix("CFG|") {
            if let (Some((mode, json)), Some(last)) = (rest.split_once('|'), out.last_mut())
                && let Ok(v) = serde_json::from_str(json)
            {
                last.cfg = Some((mode.into(), v));
            }
        } else if let Some(rest) = line.strip_prefix("SET|")
            && let (Ok(v), Some(last)) = (serde_json::from_str(rest), out.last_mut())
        {
            last.settings = Some(v);
        }
    }
    out
}

/// The checks every native start passes: argv order, env, config and settings.
fn assert_native(e: &Env, l: &Logged, token: &Token, config: &Path) {
    let words: Vec<&str> = l.argv.split(' ').collect();
    let at = |w: &str| words.iter().position(|x| *x == w).unwrap_or(usize::MAX);
    assert_eq!(words[0], "--settings", "{}", l.argv);
    assert_eq!(words[2], "--mcp-config", "{}", l.argv);
    assert_eq!(words[3], config.to_str().unwrap(), "{}", l.argv);
    // `--plugin-dir` follows: claude's variadic `--mcp-config <configs...>` takes one file.
    assert_eq!(words[4], "--plugin-dir", "{}", l.argv);
    assert_eq!(l.argv.matches("--mcp-config").count(), 1, "{}", l.argv);
    assert!(at("--base") > 5, "{}", l.argv);
    assert_eq!(l.native, "1");
    assert_eq!(
        l.token_env, "unset",
        "the leader itself never gets the token"
    );
    assert!(!l.argv.contains(&token.hex()), "never in argv");
    let (mode, cfg) = l.cfg.as_ref().expect("config read");
    assert_eq!(mode, "600");
    let servers = cfg["mcpServers"].as_object().unwrap();
    assert_eq!(servers.len(), 1);
    let s = &servers[spawn::TEAM_SERVER];
    assert_eq!(s["type"], "stdio");
    assert_eq!(
        s["command"],
        e.app.ai.usage_exe.as_ref().unwrap().to_str().unwrap()
    );
    assert_eq!(
        s["args"],
        serde_json::json!(["mcp-bridge", "--socket", e.socket().to_str().unwrap()])
    );
    assert_eq!(s["env"], serde_json::json!({ TOKEN_ENV: token.hex() }));
    let settings = l.settings.as_ref().expect("settings read");
    assert_eq!(
        settings["permissions"],
        serde_json::json!({ "allow": [spawn::TEAM_ALLOW] })
    );
    assert!(settings["statusLine"]["command"].is_string());
}

fn assert_prose(l: &Logged) {
    assert!(!l.argv.contains("--mcp-config"), "{}", l.argv);
    assert!(
        l.argv.contains("--plugin-dir"),
        "still the team: {}",
        l.argv
    );
    assert_eq!(l.native, "unset");
    assert_eq!(l.token_env, "unset");
    assert!(l.cfg.is_none());
    let settings = l.settings.as_ref().expect("settings read");
    assert!(settings.get("permissions").is_none(), "{settings}");
}

/// A new team start: native argv, env, config 0600 with the token in the bridge's env only,
/// allow-list; the leader's process is the token's root; no notice. With the workspace grant on
/// (the product default, P4-6) the leader still gets exactly the team allow-list and no
/// `--add-dir` or roots hook (D142, SEC-O9); an ordinary claude next to it gets the grant.
#[test]
fn team_start_native_leader_gets_config_allow_and_env() {
    let mut e = Env::new(true);
    e.app.settings.ai_edit_all_workspaces = true;
    let leader = std::path::PathBuf::from(&e.app.settings.ai_tools[0].command);
    crate::ai::roots::tests::versioned(&leader);
    assert!(
        e.app.orch.orchestrates(e.d.path()),
        "runtime holds the lock"
    );
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert_eq!(e.app.ai.sessions.len(), 1);
    let l = e.starts(1);
    assert_eq!(l.len(), 1);
    let g = e.grant(0);
    assert!(g.bound, "the leader's tree has the leader role");
    assert_native(&e, &l[0], g.token(), g.config());
    assert!(!l[0].argv.contains("--add-dir"), "{}", l[0].argv);
    assert!(
        l[0].settings.as_ref().unwrap().get("hooks").is_none(),
        "no roots hook"
    );
    assert_eq!(e.configs(), [g.config().to_path_buf()]);
    assert!(e.team_notices().is_empty(), "{:?}", e.team_notices());
    // P4-2a: the workers of this run use the leader's pinned snapshot.
    let pinned = e.app.orch.get().unwrap().pinned_run(g.token());
    assert_eq!(
        pinned.map(|p| p.commit),
        Some(crate::ai::plugin_fixture::head(&e.state))
    );
    // A root outside the project (the project holds the state folder: never granted, D143).
    // Added after the team start: with two folders `/team` and `/ai` open the folder picker,
    // so the ordinary claude starts as the picker's folder choice does.
    let other = tempfile::tempdir().unwrap();
    let r2 = canonical(&other);
    e.app.add_root(&r2).unwrap();
    // An ordinary claude in the same window gets none of it but the current snapshot.
    let root = e.root.clone();
    crate::ai::start_new_in(&mut e.app, "claude", None, &root, false);
    e.settle();
    let l = e.starts(2);
    assert!(!l[1].argv.contains("--mcp-config") && l[1].argv.contains("--plugin-dir"));
    assert!(!l[1].argv.contains("dev-team"), "{}", l[1].argv);
    assert_eq!(l[1].native, "unset");
    let r2 = r2.display();
    assert!(
        l[1].argv
            .starts_with(&format!("--add-dir {r2} --settings ")),
        "{}",
        l[1].argv
    );
    assert_eq!(
        l[1].settings.as_ref().unwrap()["permissions"],
        serde_json::json!({ "allow": [format!("Read(/{r2}/**)"), format!("Edit(/{r2}/**)")] })
    );
    assert!(e.app.ai.sessions[1].team_grant.is_none());
    // Closing the team tab revokes its token and removes its config.
    let token = e.grant(0).token().clone();
    crate::ai::close(&mut e.app, 0);
    assert!(e.revoked(&token));
    assert!(e.configs().is_empty());
}

/// Enter-restart: a new token and a new config file; the old token is revoked, its file gone.
#[test]
fn team_start_restart_reissues_the_token_and_rewrites_the_config() {
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    e.starts(1);
    let (old, old_cfg) = (
        e.grant(0).token().clone(),
        e.grant(0).config().to_path_buf(),
    );
    e.end(0);
    press(&mut e.app, KeyCode::Enter);
    e.settle();
    let l = e.starts(2);
    let g = e.grant(0);
    assert!(g.bound);
    assert_ne!(g.token(), &old, "fresh token");
    assert_ne!(g.config(), old_cfg.as_path());
    assert_native(&e, &l[1], g.token(), g.config());
    assert!(e.revoked(&old), "the old run's token is revoked");
    assert!(!old_cfg.exists());
    assert_eq!(e.configs(), [e.grant(0).config().to_path_buf()]);
}

/// D118-6, AC-T9: a native leader on an account with ai-dev-team installed gets the `false`
/// entry in the same settings file as its allow-list and statusLine (one file, merged); the
/// account's files stay as they were.
#[test]
fn team_start_native_leader_turns_the_accounts_install_off_in_the_same_settings() {
    let mut e = Env::new(true);
    let history = e.d.path().join(".home/.claude/projects");
    std::fs::create_dir_all(&history).unwrap();
    let installed =
        e.d.path()
            .join(".home/.claude/plugins/installed_plugins.json");
    std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
    let text = r#"{"version":2,"plugins":{"ai-dev-team@mvanvu":[{"scope":"user"}]}}"#;
    std::fs::write(&installed, text).unwrap();
    e.app
        .ai
        .history_dirs
        .insert("claude".into(), history.canonicalize().unwrap());
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    let g = e.grant(0);
    assert_native(&e, &l[0], g.token(), g.config());
    let settings = l[0].settings.as_ref().expect("settings read");
    assert_eq!(
        settings["enabledPlugins"],
        serde_json::json!({ "ai-dev-team@mvanvu": false })
    );
    assert_eq!(std::fs::read_to_string(&installed).unwrap(), text);
}

/// An account switch of the team tab: a new token for the new account's run, the old revoked.
#[test]
fn team_start_account_switch_reissues_the_token() {
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    e.starts(1);
    let old = e.grant(0).token().clone();
    crate::ai::accounts::create(&e.state, "claude", "b").unwrap();
    crate::ai::switch::to_account(&mut e.app, 0, Some("b".into()), Instant::now()).unwrap();
    let deadline = Instant::now() + START_WAIT;
    while e.app.ai.sessions[0].account.as_deref() != Some("b") {
        assert!(Instant::now() < deadline, "never switched");
        e.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    let l = e.starts(2);
    let g = e.grant(0);
    assert!(g.bound);
    assert_ne!(g.token(), &old);
    assert_native(&e, &l[1], g.token(), g.config());
    assert!(e.revoked(&old));
    assert_eq!(e.configs().len(), 1);
}

/// A saved team tab reopens natively with a fresh token; the session file holds no token, no
/// config path and nothing of the grant.
#[test]
fn team_start_restore_reissues_the_token_and_the_session_file_keeps_no_secret() {
    let mut e = Env::new(true);
    let section = crate::session::AiSection {
        shown: true,
        width: None,
        sessions: vec![crate::session::AiSession {
            tool: "claude".into(),
            account: String::new(),
            folder: e.root.clone(),
            label: "team".into(),
            session_id: "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b".into(),
            kind: "team".into(),
            run: String::new(),
        }],
    };
    crate::ai::restore::restore(&mut e.app, &section);
    e.settle();
    let l = e.starts(1);
    let g = e.grant(0);
    assert!(g.bound);
    assert_native(&e, &l[0], g.token(), g.config());
    let saved = crate::ai::restore::capture(&e.app);
    let text = format!(
        "{}{}",
        toml::to_string(&saved).unwrap(),
        serde_json::to_string(&saved).unwrap()
    );
    assert!(!text.contains(&g.token().hex()), "{text}");
    assert!(
        !text.contains(".leader-") && !text.contains("mcp"),
        "{text}"
    );
    assert!(!text.contains(e.run.to_str().unwrap()), "{text}");
    assert_eq!(saved.sessions[0].kind, "team");
}

/// AC-O12: another vr-ide holds the lock: no env, no config, no allow-list, one notice.
#[test]
fn team_start_without_the_lock_runs_the_prose_path_with_one_notice() {
    let mut e = Env::new(false);
    let other = crate::orch::store::OrchestratorLock::try_acquire(e.d.path())
        .unwrap()
        .expect("the other vr-ide's lock");
    e.app.orch = Runtime::for_test(Paths {
        run_dir: e.run.clone(),
        log_dir: e.d.path().join("logs"),
        state_dir: e.d.path().join("state"),
    });
    e.step();
    assert_eq!(e.app.orch.get().unwrap().role(), Role::Viewer);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    assert_prose(&l[0]);
    assert!(e.app.ai.sessions[0].team_grant.is_none());
    assert!(e.configs().is_empty());
    let said = e.team_notices();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("another vr-ide"), "{said:?}");
    drop(other);
}

/// AC-O10: no runtime here (no team tools for this folder): prose path, one notice.
#[test]
fn team_start_without_a_runtime_runs_the_prose_path_with_one_notice() {
    let mut e = Env::new(false);
    assert!(e.app.orch.get().is_none());
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(1);
    assert_prose(&l[0]);
    let said = e.team_notices();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("not running"), "{said:?}");
}

/// AC-O11, SEC-O13: a window that turned remote stops the runtime; a team start there is
/// refused, and no grant or config is made.
#[test]
fn team_start_in_a_remote_window_is_refused_and_grants_nothing() {
    use crate::place::RemotePlace;
    use vr_remote::fs::RemoteFs;
    use vr_remote::testkit;
    let mut e = Env::new(true);
    assert!(e.app.orch.get().is_some());
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    let place = RemotePlace::new(remote, Arc::new(fs.clone()))
        .with_target("devbox")
        .with_server(fs);
    e.app.become_remote(place).expect("turns remote");
    e.step();
    assert!(e.app.orch.get().is_none(), "the runtime stopped");
    assert_eq!(super::leader_grant(&e.app, &e.root).err(), Some(Prose::Off));
    let dir = e.d.path().join("copy");
    let t = e.app.settings.ai_tools[0].clone();
    let got = crate::ai::spawn_kind(
        &mut e.app,
        &t,
        None,
        Start::Mode(StartMode::New),
        &e.root,
        None,
        Kind::Team { plugin_dir: &dir },
    );
    assert!(got.is_err(), "the team is not available in an SSH window");
    assert!(e.configs().is_empty());
    assert!(!e.log.exists(), "nothing ran locally");
}

/// `--mcp-config` goes in front of `--plugin-dir`, for a claude team session only.
#[test]
fn team_start_native_args_only_for_a_claude_team_session() {
    let os = |w: &[&str]| w.iter().map(OsString::from).collect::<Vec<_>>();
    let dir = Path::new("/state/team/snap/x");
    let cfg = Path::new("/run/vr-ide/1.leader-1.json");
    let team = Kind::Team { plugin_dir: dir };
    let mut args = os(&["--base"]);
    spawn::kind_args("claude", team, Start::Mode(StartMode::New), &mut args);
    spawn::native_args("claude", team, cfg, &mut args);
    assert_eq!(
        args,
        os(&[
            "--mcp-config",
            cfg.to_str().unwrap(),
            "--plugin-dir",
            dir.to_str().unwrap(),
            "--base",
            "--",
            spawn::TEAM_PROMPT,
        ])
    );
    for (tool, kind) in [("claude", Kind::Ordinary), ("codex", team)] {
        let mut args = os(&["--base"]);
        spawn::native_args(tool, kind, cfg, &mut args);
        assert_eq!(args, os(&["--base"]), "{tool}");
    }
}

/// The config names the bridge as argv and puts the token only in the entry's env.
#[test]
fn team_start_config_body_keeps_the_token_out_of_argv() {
    let token = Token::generate().unwrap();
    let body = crate::orch::runtime::leader_config_body(
        Path::new("/opt/vr-ide"),
        Path::new("/run/user/1/vr-ide/7.sock"),
        &token,
    );
    let v: Value = serde_json::from_str(&body).unwrap();
    let s = &v["mcpServers"]["vr-ide-team"];
    assert_eq!(s["command"], "/opt/vr-ide");
    assert_eq!(
        s["args"],
        serde_json::json!(["mcp-bridge", "--socket", "/run/user/1/vr-ide/7.sock"])
    );
    assert!(!s["args"].to_string().contains(&token.hex()));
    assert_eq!(s["env"][TOKEN_ENV], token.hex());
    assert_eq!(s["timeout"], 120_000);
}

/// Quick pass Low 1: the leader's process cannot be bound: that run ends at once, its token is
/// revoked and its config removed, and the leader starts again on the prose path (no env, no
/// `--mcp-config`, no allow-list) with one notice.
#[test]
fn team_start_unbound_leader_restarts_on_the_prose_path_with_one_notice() {
    let mut e = Env::new(true);
    super::FAIL_BIND.with(|f| f.set(true));
    super::start(&mut e.app, "").unwrap();
    e.settle();
    super::FAIL_BIND.with(|f| f.set(false));
    assert_eq!(e.app.ai.sessions.len(), 1);
    assert!(e.app.ai.sessions[0].team_grant.is_none());
    // The native run may or may not have logged before it was killed; the run kept is prose.
    let deadline = Instant::now() + WAIT;
    let last = loop {
        let text = std::fs::read_to_string(&e.log).unwrap_or_default();
        // The killed run may have stopped before its `END`; the kept run ends the log with one.
        // Parsed only then: a half-written line is not JSON yet.
        if text.ends_with("END\n") {
            let got = parse(&text);
            if got
                .last()
                .is_some_and(|l| l.cfg.is_none() && l.settings.is_some())
            {
                break got.into_iter().last().unwrap();
            }
        }
        assert!(Instant::now() < deadline, "no prose start logged:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_prose(&last);
    assert!(
        e.app.ai.sessions[0].running(),
        "the prose run is the one kept"
    );
    assert!(e.configs().is_empty(), "the unbound config is gone");
    let said = e.team_notices();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("could not be bound"), "{said:?}");
}

/// Quick pass Low 3 (USER-7): the automatic switch at a limit (not the manual one) gives the
/// team leader's run on the next account a new token and revokes the old one.
#[test]
fn team_start_automatic_switch_at_a_limit_reissues_the_token() {
    use crate::ai::limits::{self, AccountState};
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    e.starts(1);
    let old = e.grant(0).token().clone();
    crate::ai::accounts::create(&e.state, "claude", "b").unwrap();
    // An automatic switch goes only to an account sharing the history (as in the switch tests).
    let shared = e.d.path().join(".home/.claude/projects");
    std::fs::create_dir_all(&shared).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700)).unwrap();
    e.app
        .ai
        .history_dirs
        .insert("claude".into(), shared.canonicalize().unwrap());
    let known = [("claude/b", true), ("claude/default", true)]
        .into_iter()
        .map(|(k, works)| {
            (
                k.to_string(),
                AccountState {
                    works,
                    ..Default::default()
                },
            )
        })
        .collect();
    limits::save_state(&e.state, &known).unwrap();
    assert!(e.app.ai.sessions[0].auto_switch);
    // What the limit check sets on a new limit screen; the switch tick then acts on it.
    e.app.ai.sessions[0].limit_seen = true;
    let deadline = Instant::now() + START_WAIT;
    while e.app.ai.sessions[0].account.as_deref() != Some("b") {
        assert!(
            Instant::now() < deadline,
            "never switched: {:?}",
            e.app.notices
        );
        e.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    let l = e.starts(2);
    let g = e.grant(0);
    assert!(g.bound);
    assert_ne!(g.token(), &old);
    assert_native(&e, &l[1], g.token(), g.config());
    assert!(e.revoked(&old));
    assert_eq!(e.configs(), [e.grant(0).config().to_path_buf()]);
}

/// review_P2-final M3: the runtime that issued a running native leader's grant stops (the first
/// root changed and changed back, the window turned remote): the leader's token died with that
/// server. Its grant is retired (config gone, token unknown to the new server), one notice
/// tells the user to restart the leader, and that restart gets a fresh grant from the runtime
/// running now.
#[test]
fn team_start_runtime_restart_retires_native_grants_with_one_notice() {
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    e.starts(1);
    let (old, old_cfg) = (
        e.grant(0).token().clone(),
        e.grant(0).config().to_path_buf(),
    );
    let first = e.app.orch.get().unwrap().serial();
    // The runtime stops (what a root change does) and the next passes start a new one.
    e.app.orch.stop();
    e.step();
    let deadline = Instant::now() + WAIT;
    while !e.app.orch.orchestrates(e.d.path()) {
        assert!(Instant::now() < deadline, "the runtime never started again");
        e.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(e.app.orch.get().unwrap().serial(), first);
    assert!(e.app.ai.sessions[0].team_grant.is_none(), "grant retired");
    assert!(!old_cfg.exists(), "its config is gone");
    assert!(
        e.revoked(&old),
        "the new server does not know the old token"
    );
    let restarted = |e: &Env| {
        e.team_notices()
            .iter()
            .filter(|n| n.contains("team tools restarted"))
            .count()
    };
    assert_eq!(restarted(&e), 1, "{:?}", e.team_notices());
    e.step();
    e.step();
    assert_eq!(restarted(&e), 1, "one notice only");
    // The user ends the leader and restarts it: native again, on the new runtime.
    e.end(0);
    press(&mut e.app, KeyCode::Enter);
    e.settle();
    let l = e.starts(2);
    let g = e.grant(0);
    assert!(g.bound);
    assert_native(&e, &l[1], g.token(), g.config());
    assert_eq!(restarted(&e), 1);
}
