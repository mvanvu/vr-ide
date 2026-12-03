//! P2-9 launch wiring (AC-O10, AC-O11, AC-O12, SEC-O4, SEC-O9, SEC-O13): a team leader gets
//! `--mcp-config`, the allow-list and `AI_DEV_TEAM_NATIVE=1` only from the orchestrator of its
//! repo, with a fresh token on every start, restart, switch and restore; otherwise the prose
//! path with one notice. The leader is a fake claude that logs its argv, its environment and
//! the two files its argv names, then waits on its input (never a real claude).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use serde_json::Value;

use super::Grant;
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
    /// `.ai-dev-team/` folder; `orch`: the runtime runs (its sockets under `<tmp>/run`).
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
        std::fs::create_dir(d.path().join(".ai-dev-team")).unwrap();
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
        parse(&self.raw_log(n))
    }

    /// The log text once `n` starts completed, unparsed (a multi-line argv such as the
    /// overrides system prompt spans several lines).
    fn raw_log(&self, n: usize) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = std::fs::read_to_string(&self.log).unwrap_or_default();
            // A start is complete once its `END` line is there (the lines are several writes).
            if text.lines().filter(|l| *l == "END").count() >= n {
                return text;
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
    // M7b (SEC-M7): no overrides here, so no snapshot read; writes under `<state>/team` denied.
    let team = e.state.join("team");
    let team = team.display();
    assert_eq!(
        settings["permissions"],
        serde_json::json!({
            "allow": [spawn::TEAM_ALLOW],
            "deny": [format!("Edit(/{team}/**)"), format!("Write(/{team}/**)")],
        })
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

/// SEC-S1 per session (S10a2: no window-level remote check is left): the one way every AI
/// program starts on this machine (`ai::start_program`, used by a start, a restart and an
/// account switch) refuses a place other than LOCAL before anything runs: the fake claude logs
/// no start, and LOCAL's start right after runs.
#[test]
fn start_program_refuses_an_ssh_place_and_starts_nothing_on_this_machine() {
    let mut e = Env::new(false);
    let ssh = e.app.places.test_add("devbox");
    let tool = e.app.settings.ai_tools[0].clone();
    let root = e.root.clone();
    let got = crate::ai::start_program(
        &mut e.app,
        ssh,
        &tool,
        None,
        Start::Mode(StartMode::New),
        &root,
        Kind::Ordinary,
    );
    let want = e.app.t("ai_place.not_local").to_string();
    assert_eq!(got.err(), Some(want));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!e.log.exists(), "nothing ran on this machine");
    // The same start on LOCAL runs: the refusal above is the place's, not the setup's.
    let started = crate::ai::start_program(
        &mut e.app,
        crate::places::PlaceId::LOCAL,
        &tool,
        None,
        Start::Mode(StartMode::New),
        &root,
        Kind::Ordinary,
    );
    let (term, program, output, ..) = started.expect("LOCAL starts");
    e.starts(1);
    crate::commands::terminal::TermTab::new(term, program, output).hang_up();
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

/// AC-O11, SEC-O13: with an SSH place active a team start is refused, and no config is made
/// and nothing runs.
#[test]
fn team_start_with_an_ssh_place_active_is_refused_and_grants_nothing() {
    let mut e = Env::new(true);
    ssh_active(&mut e.app);
    e.step();
    assert!(super::start(&mut e.app, "").is_err());
    e.step();
    assert!(e.configs().is_empty());
    assert!(!e.log.exists(), "nothing ran locally");
}

/// SSH place `devbox` made the active place (the AI panel focused, no session).
fn ssh_active(app: &mut crate::app::App) {
    let ssh = app.places.test_add("devbox");
    app.focus = crate::app::Focus::Ai;
    app.places.last = ssh;
    assert_eq!(app.active_place(), ssh);
}

/// S8b, plan ssh-ws §3, USER-13: the team runs on this machine only. While an SSH workspace
/// beside the local window is the active place, a team start is refused with the place table's
/// notice before any picker or check, and nothing runs; the local team's runtime keeps running.
/// With this machine active again the start goes on.
#[test]
fn team_refused_when_ssh_active() {
    use crate::app::Focus;
    use crate::places::PlaceId;
    let mut e = Env::new(true);
    assert!(e.app.orch.get().is_some());
    let ssh = e.app.places.test_add("bob@devbox");
    e.app.focus = Focus::Ai;
    e.app.places.last = ssh;
    assert_eq!(e.app.active_place(), ssh);
    let got = super::start(&mut e.app, "");
    let want = crate::place::not_available(e.app.lang(), "The AI team");
    assert_eq!(got, Err(want));
    assert!(e.app.ai.team_start.is_empty(), "no check waits");
    assert!(e.app.ai.picker.is_none(), "no picker opened");
    e.step();
    assert!(
        e.app.orch.get().is_some(),
        "an SSH place beside the window never stops the local team's runtime"
    );
    assert!(e.configs().is_empty());
    assert!(!e.log.exists(), "nothing ran");
    // This machine active again: the same start runs.
    e.app.places.last = PlaceId::LOCAL;
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert_eq!(e.starts(1).len(), 1);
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

/// D-WS2-6, AC-T2 (TM review M4): Start Team with a plain claude tab focused gives the team run
/// that replaces it in the same tab a leader grant of its own, bound to that run's process (the
/// plain run had none), with the native argv, on the same conversation. An ended plain run has
/// no turn to wait for, so the promote starts at once.
#[test]
fn team_start_in_a_plain_tab_binds_a_new_leader_grant_to_its_team_run() {
    const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
    let mut e = Env::new(true);
    let root = e.root.clone();
    crate::ai::start_new_in(&mut e.app, "claude", None, &root, false);
    e.settle();
    e.starts(1);
    assert!(e.app.ai.sessions[0].team_grant.is_none());
    e.app.ai.sessions[0].usage = Some(crate::ai::usage::Usage {
        session_id: Some(ID.into()),
        ..Default::default()
    });
    let old_pid = e.app.ai.sessions[0].tab.pid();
    e.end(0);
    e.app.ai.visible = true;
    e.app.ai.active = 0;
    e.app.focus = crate::app::Focus::Ai;
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let l = e.starts(2);
    assert_eq!(e.app.ai.sessions.len(), 1, "no new tab");
    let s = &e.app.ai.sessions[0];
    assert!(s.team && s.tab.running());
    assert_ne!(s.tab.pid(), old_pid);
    let g = e.grant(0);
    assert!(g.bound, "the team run's tree has the leader role");
    assert_native(&e, &l[1], g.token(), g.config());
    assert!(
        l[1].argv.contains(&format!("--resume {ID}")),
        "{}",
        l[1].argv
    );
    assert!(!l[1].argv.contains(spawn::TEAM_PROMPT), "{}", l[1].argv);
    assert_eq!(e.configs(), [g.config().to_path_buf()]);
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

// ---------------------------------------------------------------- state folder move (P4-3)

impl Env {
    /// The legacy state folder (with a board) instead of `.ai-dev-team/`; `orch`: a runtime is
    /// set up (it finds no state folder yet).
    fn legacy(orch: bool) -> Env {
        let mut e = Env::new(false);
        std::fs::remove_dir(e.d.path().join(crate::orch::STATE_DIR)).unwrap();
        let ws =
            e.d.path()
                .join(crate::orch::LEGACY_STATE_DIR)
                .join("workspace");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("02_tasks.md"), "board\n").unwrap();
        if orch {
            e.app.orch = Runtime::for_test(Paths {
                run_dir: e.run.clone(),
                log_dir: e.d.path().join("logs"),
                state_dir: e.d.path().join("state"),
            });
        }
        e.step();
        e
    }

    fn state_dirs(&self) -> (bool, bool) {
        (
            self.d.path().join(crate::orch::LEGACY_STATE_DIR).exists(),
            self.d.path().join(crate::orch::STATE_DIR).exists(),
        )
    }
}

/// AC-T6: Start Team moves the legacy folder before the leader starts; the runtime starts on
/// the moved folder at once, so the first leader is already native.
#[test]
fn team_start_moves_the_legacy_state_folder_before_the_leader_starts() {
    let mut e = Env::legacy(true);
    assert!(e.app.orch.get().is_none(), "no state folder yet");
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert_eq!(e.state_dirs(), (false, true));
    assert_eq!(
        std::fs::read_to_string(e.d.path().join(".ai-dev-team/workspace/02_tasks.md")).unwrap(),
        "board\n"
    );
    assert!(
        e.app.orch.orchestrates(e.d.path()),
        "runtime on the new folder"
    );
    let l = e.starts(1);
    let g = e.grant(0);
    assert_native(&e, &l[0], g.token(), g.config());
    let said = e.team_notices();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("renamed"), "{said:?}");
}

/// AC-T6: while a team tab of the folder runs in this window, nothing moves (one notice).
#[test]
fn team_start_with_a_run_active_leaves_the_legacy_folder() {
    let mut e = Env::new(false);
    std::fs::remove_dir(e.d.path().join(crate::orch::STATE_DIR)).unwrap();
    super::start(&mut e.app, "").unwrap();
    e.settle();
    e.starts(1);
    assert!(e.app.ai.sessions[0].team && e.app.ai.sessions[0].running());
    std::fs::create_dir(e.d.path().join(crate::orch::LEGACY_STATE_DIR)).unwrap();
    let before = e.team_notices().len();
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert_eq!(e.state_dirs(), (true, false));
    // The new notices: the move's one, and the prose-path notice of this runtime-less window.
    let said = e.team_notices();
    let new: Vec<&String> = said[before..].iter().collect();
    assert_eq!(new.len(), 2, "{said:?}");
    assert_eq!(
        new.iter().filter(|t| t.contains("active")).count(),
        1,
        "{said:?}"
    );
}

/// AC-T6, SEC-O13: with an SSH place active nothing migrates (the start is refused first).
#[test]
fn team_start_with_an_ssh_place_active_never_moves_the_legacy_folder() {
    let mut e = Env::legacy(false);
    ssh_active(&mut e.app);
    e.step();
    assert!(super::start(&mut e.app, "").is_err());
    // S10a2: the window's own folder stays LOCAL's (`local_repo` names it); the refused start
    // is what keeps the legacy folder where it is.
    e.settle();
    assert_eq!(e.state_dirs(), (true, false));
}

/// The (number, proposal hash) of the overrides listed in `state` now.
fn override_keys(state: &Path) -> crate::orch::tools::OverrideKeys {
    crate::orch::mon_override::list(state)
        .unwrap()
        .kept
        .into_iter()
        .map(|e| (e.n, e.proposal_hash))
        .collect()
}

/// Hands the monitor tools a store and the state dir, so a baseline taken by a later read would
/// see the overrides appended after the prompt was built.
fn give_monitor_state(e: &Env) {
    let store = crate::orch::mon_store::MonitorStore::open(
        &e.state,
        &e.root,
        crate::orch::store::Access::ReadOnly,
    )
    .unwrap();
    let o = e.app.orch.get().unwrap();
    o.tools().unwrap().set_monitor(
        std::sync::Arc::new(std::sync::Mutex::new(store)),
        e.state.clone(),
    );
}

fn add_override(e: &Env, id: &str, text: &str) {
    crate::orch::mon_override::tests::add(&e.state, id, text);
}

/// F4 (AC-M12): a native start hands the keys of its prompt's override listing to the leader's
/// monitor view as its baseline; an override appended after that listing (another instance,
/// before the pin) is not part of it, so monitor_status still lists it.
#[test]
fn team_start_native_leader_override_baseline_is_its_prompt_listing() {
    let mut e = Env::new(true);
    add_override(&e, "P-1", "Read the board twice.");
    let in_prompt = override_keys(&e.state);
    assert_eq!(in_prompt.len(), 1);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert!(e.raw_log(1).contains("Read the board twice."));
    let token = e.grant(0).token().clone();
    let o = e.app.orch.get().unwrap();
    assert!(o.pinned_run(&token).is_some());
    assert_eq!(o.override_baseline(&token), Some(in_prompt.clone()));

    // Between the listing and the pin another instance appends P-2.
    give_monitor_state(&e);
    add_override(&e, "P-2", "Name the stall cause in the brief.");
    assert_eq!(override_keys(&e.state).len(), 2);
    let head = crate::ai::plugin_fixture::head(&e.state);
    let snap = Path::new("/snap").join(head.as_str());
    crate::ai::pin_workers(
        &mut e.app,
        &token,
        Kind::Team { plugin_dir: &snap },
        in_prompt.clone(),
    );
    let o = e.app.orch.get().unwrap();
    assert_eq!(o.pinned_run(&token).map(|p| p.commit), Some(head));
    assert_eq!(o.override_baseline(&token), Some(in_prompt));
}

/// F4: without a pinned run (the snapshot folder names no commit) the leader's monitor view
/// still starts, with the prompt's keys; an empty listing stays an empty baseline, so the
/// overrides already in the file are listed rather than taken as known.
#[test]
fn team_leader_view_starts_on_the_early_return_path_with_the_prompt_keys() {
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let token = e.grant(0).token().clone();
    add_override(&e, "P-1", "Read the board twice.");
    give_monitor_state(&e);
    crate::ai::pin_workers(
        &mut e.app,
        &token,
        Kind::Team {
            plugin_dir: Path::new("/snap/not-a-commit"),
        },
        crate::orch::tools::OverrideKeys::new(),
    );
    let o = e.app.orch.get().unwrap();
    assert_eq!(
        o.override_baseline(&token),
        Some(crate::orch::tools::OverrideKeys::new())
    );
}

/// F4: a listing that cannot be read at the start gives no overrides in the prompt and an empty
/// baseline (not none), so an override approved meanwhile is shown to this leader once readable.
#[test]
fn team_start_with_an_unreadable_override_listing_keeps_an_empty_baseline() {
    use crate::orch::mon_override::{MAX_BYTES, OVERRIDES_FILE, TEAM_DIR};
    let mut e = Env::new(true);
    add_override(&e, "P-1", "Read the board twice.");
    // A file grown past the cap is not read at all.
    let file = e.state.join(TEAM_DIR).join(OVERRIDES_FILE);
    let good = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{good}{}", "y".repeat(MAX_BYTES))).unwrap();
    assert!(crate::orch::mon_override::list(&e.state).is_err());
    super::start(&mut e.app, "").unwrap();
    e.settle();
    assert!(!e.raw_log(1).contains("Read the board twice."));
    std::fs::write(&file, good).unwrap();
    assert_eq!(override_keys(&e.state).len(), 1);
    give_monitor_state(&e);
    let token = e.grant(0).token().clone();
    let o = e.app.orch.get().unwrap();
    assert!(o.pinned_run(&token).is_some());
    assert_eq!(
        o.override_baseline(&token),
        Some(crate::orch::tools::OverrideKeys::new())
    );
}

/// AC-T6 through the app in throwaway git repos (adopted from QC P4-3). Git, here and in the
/// migration, starts from a scratch HOME, so the user's git config stays out.
mod legacy_move {
    use super::*;
    use crate::orch::{LEGACY_STATE_DIR as OLD, STATE_DIR as NEW};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    /// The environment git starts from: PATH and a scratch HOME under the env's folder.
    fn git_env(root: &Path) -> Vec<(OsString, OsString)> {
        let home = root.join(".git-home");
        std::fs::create_dir_all(&home).unwrap();
        vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("HOME".into(), home.clone().into()),
            ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
        ]
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .env_clear()
            .envs(git_env(dir))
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
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// The harness's own files (fake claude, logs, state, git home) are never part of a check.
    const NOISE: [&str; 7] = [
        ".state",
        "leader",
        "helper",
        "leader.log",
        "run",
        "logs",
        ".git-home",
    ];

    /// The legacy folder with tracked files and an ignored `local.md`, committed in a git repo
    /// of the env's folder (only the named paths are added); `dirty`: then changes inside and
    /// outside the folder, staged and not.
    fn tracked(e: &Env, dirty: bool) {
        let r = &e.root;
        let _ = std::fs::remove_dir(r.join(NEW));
        put(r, "a.txt", "a\n");
        put(r, &format!("{OLD}/.gitignore"), "/local.md\n");
        put(r, &format!("{OLD}/project-profile.md"), "profile\n");
        put(r, &format!("{OLD}/workspace/02_tasks.md"), "board\n");
        git(r, &["init", "-q", "-b", "master"]);
        git(r, &["config", "user.name", "Repo Owner"]);
        git(r, &["config", "user.email", "owner@example.invalid"]);
        git(r, &["add", "a.txt", OLD]);
        git(r, &["commit", "-q", "-m", "init"]);
        put(r, &format!("{OLD}/local.md"), "leader_guard: on\n");
        if dirty {
            put(r, "a.txt", "a changed\n");
            put(r, "staged.txt", "s\n");
            git(r, &["add", "staged.txt"]);
            put(r, &format!("{OLD}/project-profile.md"), "profile changed\n");
            put(r, &format!("{OLD}/workspace/02_tasks.md"), "board staged\n");
            git(r, &["add", &format!("{OLD}/workspace/02_tasks.md")]);
            put(r, &format!("{OLD}/untracked-inside.md"), "u\n");
            put(r, "untracked-outside.md", "u\n");
        }
    }

    /// Porcelain status without the harness's own files, the old folder name mapped to the new.
    fn status(r: &Path) -> Vec<String> {
        let mut v: Vec<String> = git(r, &["status", "--porcelain=v1", "--untracked-files=all"])
            .lines()
            .filter(|l| !NOISE.iter().any(|n| l[3..].starts_with(n)))
            .map(|l| l.replace(OLD, NEW))
            .collect();
        v.sort();
        v
    }

    fn start(e: &mut Env) {
        let env = git_env(&e.root);
        super::super::SEAM_MIGRATE_GIT_ENV.with(|s| *s.borrow_mut() = Some(env));
        super::super::start(&mut e.app, "").unwrap();
        e.settle();
    }

    /// Every file below `dir` with its text and modification time, sorted.
    fn files_below(dir: &Path) -> Vec<(String, String)> {
        fn walk(base: &Path, d: &Path, out: &mut Vec<(String, String)>) {
            for x in std::fs::read_dir(d).unwrap().flatten() {
                let p = x.path();
                if x.file_type().unwrap().is_dir() {
                    walk(base, &p, out);
                } else {
                    let m = std::fs::metadata(&p).unwrap();
                    out.push((
                        p.strip_prefix(base).unwrap().display().to_string(),
                        format!(
                            "{:?}|{:?}",
                            std::fs::read_to_string(&p).unwrap_or_default(),
                            m.modified().unwrap()
                        ),
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// A tracked folder on a dirty tree: one commit with only the moved paths, every other
    /// change kept, history followed across the move.
    #[test]
    fn team_start_commits_only_the_moved_paths_and_keeps_other_changes() {
        let mut e = Env::legacy(false);
        tracked(&e, true);
        let r = e.root.clone();
        let before_status = status(&r);
        let before_head = git(&r, &["rev-parse", "HEAD"]).trim().to_string();
        start(&mut e);
        assert_eq!(git(&r, &["rev-parse", "HEAD^"]).trim(), before_head);
        assert_eq!(
            git(&r, &["log", "-1", "--format=%B"]).trim_end(),
            "Move team state to .ai-dev-team"
        );
        assert_eq!(git(&r, &["rev-list", "--count", "HEAD"]).trim(), "2");
        let names = git(
            &r,
            &["show", "--no-renames", "--name-status", "--format=", "HEAD"],
        );
        let mut got: Vec<&str> = names.lines().collect();
        got.sort();
        let mut want: Vec<String> = [".gitignore", "project-profile.md", "workspace/02_tasks.md"]
            .iter()
            .flat_map(|f| [format!("A\t{NEW}/{f}"), format!("D\t{OLD}/{f}")])
            .collect();
        want.sort();
        assert_eq!(got, want);
        // HEAD's content, not the dirty content.
        assert_eq!(
            git(&r, &["show", &format!("HEAD:{NEW}/project-profile.md")]),
            "profile\n"
        );
        assert_eq!(
            git(&r, &["show", &format!("HEAD:{NEW}/workspace/02_tasks.md")]),
            "board\n"
        );
        assert_eq!(status(&r), before_status, "other changes stay as they were");
        assert!(!r.join(OLD).exists());
        assert_eq!(
            std::fs::read_to_string(r.join(NEW).join("project-profile.md")).unwrap(),
            "profile changed\n"
        );
        assert_eq!(
            std::fs::read_to_string(r.join(NEW).join("local.md")).unwrap(),
            "leader_guard: on\n"
        );
        assert_eq!(
            std::fs::read_to_string(r.join("a.txt")).unwrap(),
            "a changed\n"
        );
        // The index still holds the staged edits, the one in the folder at its new path.
        let staged = git(&r, &["diff", "--cached", "--name-only"]);
        assert!(
            staged.contains("staged.txt")
                && staged.contains(&format!("{NEW}/workspace/02_tasks.md")),
            "{staged}"
        );
        let follow = git(
            &r,
            &[
                "log",
                "--follow",
                "--format=%s",
                "--",
                &format!("{NEW}/project-profile.md"),
            ],
        );
        assert_eq!(
            follow.lines().collect::<Vec<_>>(),
            ["Move team state to .ai-dev-team", "init"]
        );
        let said = e.team_notices();
        assert!(said.iter().any(|t| t.contains("moved to")), "{said:?}");
    }

    /// An untracked folder in a repo, and a folder with no git at all: renamed, no commit.
    #[test]
    fn team_start_renames_an_untracked_folder_without_a_commit() {
        let mut e = Env::legacy(false);
        tracked(&e, false);
        let r = e.root.clone();
        git(&r, &["rm", "-r", "-q", "--cached", OLD]);
        git(&r, &["commit", "-q", "-m", "untrack"]);
        let head = git(&r, &["rev-parse", "HEAD"]);
        let count = git(&r, &["rev-list", "--count", "HEAD"]);
        start(&mut e);
        assert_eq!(git(&r, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&r, &["rev-list", "--count", "HEAD"]), count);
        assert!(!r.join(OLD).exists() && r.join(NEW).join("workspace/02_tasks.md").exists());
        assert!(e.team_notices().iter().any(|t| t.contains("renamed")));
        // No git.
        let mut p = Env::legacy(false);
        assert!(!p.root.join(".git").exists());
        start(&mut p);
        assert!(!p.root.join(OLD).exists());
        assert_eq!(
            std::fs::read_to_string(p.root.join(NEW).join("workspace/02_tasks.md")).unwrap(),
            "board\n"
        );
        assert!(p.team_notices().iter().any(|t| t.contains("renamed")));
    }

    /// Both folders present: nothing moves, exactly one notice about it.
    #[test]
    fn team_start_with_both_folders_moves_nothing_with_one_notice() {
        let mut e = Env::legacy(false);
        tracked(&e, false);
        put(&e.root, &format!("{NEW}/keep.md"), "k\n");
        let old_before = files_below(&e.root.join(OLD));
        let new_before = files_below(&e.root.join(NEW));
        let head = git(&e.root, &["rev-parse", "HEAD"]);
        start(&mut e);
        assert_eq!(files_below(&e.root.join(OLD)), old_before);
        assert_eq!(files_below(&e.root.join(NEW)), new_before);
        assert_eq!(git(&e.root, &["rev-parse", "HEAD"]), head);
        let said = e.team_notices();
        assert_eq!(
            said.iter().filter(|t| t.contains("both")).count(),
            1,
            "{said:?}"
        );
        assert_eq!(
            said.iter()
                .filter(|t| t.contains("moved") || t.contains("renamed"))
                .count(),
            1,
            "{said:?}"
        );
    }

    /// Another process (an older vr-ide) holds the legacy orchestrator lock: nothing moves.
    #[test]
    fn team_start_with_the_legacy_lock_held_moves_nothing() {
        let mut e = Env::legacy(false);
        tracked(&e, false);
        let lock = e.root.join(OLD).join("orchestrator.lock");
        std::fs::write(&lock, "").unwrap();
        let held = std::fs::File::open(&lock).unwrap();
        rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();
        let head = git(&e.root, &["rev-parse", "HEAD"]);
        start(&mut e);
        assert!(e.root.join(OLD).join("workspace/02_tasks.md").exists());
        assert!(!e.root.join(NEW).exists());
        assert_eq!(git(&e.root, &["rev-parse", "HEAD"]), head);
        let said = e.team_notices();
        assert_eq!(
            said.iter().filter(|t| t.contains("active")).count(),
            1,
            "{said:?}"
        );
        drop(held);
    }

    /// A running team tab of the folder, in a git repo with a tracked folder: nothing moves.
    #[test]
    fn team_start_with_a_running_team_tab_moves_nothing_in_a_git_repo() {
        let mut e = Env::new(false);
        start(&mut e);
        e.starts(1);
        assert!(e.app.ai.sessions[0].team && e.app.ai.sessions[0].running());
        tracked(&e, false);
        let head = git(&e.root, &["rev-parse", "HEAD"]);
        start(&mut e);
        assert!(e.root.join(OLD).join("workspace/02_tasks.md").exists());
        assert!(!e.root.join(NEW).exists());
        assert_eq!(git(&e.root, &["rev-parse", "HEAD"]), head);
        let said = e.team_notices();
        assert_eq!(
            said.iter().filter(|t| t.contains("active")).count(),
            1,
            "{said:?}"
        );
    }

    /// A legacy folder that is a symlink to a folder outside the repo (or a dangling one) is
    /// never followed or moved, and its target is untouched; the same for a tracked link.
    #[test]
    fn team_start_never_follows_or_moves_a_symlinked_legacy_folder() {
        for dangling in [false, true] {
            let mut e = Env::new(false);
            let outside = tempfile::tempdir().unwrap();
            let target = outside.path().join("elsewhere");
            if !dangling {
                put(&target, "workspace/02_tasks.md", "board\n");
                put(&target, "local.md", "x\n");
            }
            std::fs::remove_dir(e.root.join(NEW)).unwrap();
            std::os::unix::fs::symlink(&target, e.root.join(OLD)).unwrap();
            let before = if dangling {
                vec![]
            } else {
                files_below(&target)
            };
            let meta = std::fs::symlink_metadata(&target)
                .ok()
                .map(|m| m.modified().unwrap());
            start(&mut e);
            assert!(
                std::fs::symlink_metadata(e.root.join(OLD))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(std::fs::read_link(e.root.join(OLD)).unwrap(), target);
            assert!(!e.root.join(NEW).exists());
            if dangling {
                assert!(!target.exists());
            } else {
                assert_eq!(files_below(&target), before);
            }
            assert_eq!(
                std::fs::symlink_metadata(&target)
                    .ok()
                    .map(|m| m.modified().unwrap()),
                meta
            );
            let said = e.team_notices();
            assert!(said.iter().any(|t| t.contains("symlink")), "{said:?}");
        }
        // A tracked symlink inside a git repo, pointing outside.
        let mut e = Env::legacy(false);
        tracked(&e, false);
        let outside = tempfile::tempdir().unwrap();
        let away = outside.path().join("away");
        git(&e.root, &["rm", "-r", "-q", "--cached", OLD]);
        std::fs::rename(e.root.join(OLD), &away).unwrap();
        std::os::unix::fs::symlink(&away, e.root.join(OLD)).unwrap();
        git(&e.root, &["add", OLD]);
        git(&e.root, &["commit", "-q", "-m", "link"]);
        let before = files_below(&away);
        let head = git(&e.root, &["rev-parse", "HEAD"]);
        start(&mut e);
        assert!(
            std::fs::symlink_metadata(e.root.join(OLD))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!e.root.join(NEW).exists());
        assert_eq!(git(&e.root, &["rev-parse", "HEAD"]), head);
        assert_eq!(files_below(&away), before);
    }

    /// An SSH place active: the start is refused and nothing moves locally.
    #[test]
    fn team_start_with_an_ssh_place_active_leaves_the_git_repo_alone() {
        let mut e = Env::legacy(false);
        tracked(&e, false);
        super::ssh_active(&mut e.app);
        e.step();
        let head = git(&e.root, &["rev-parse", "HEAD"]);
        let r = super::super::start(&mut e.app, "");
        e.settle();
        assert!(r.is_err());
        assert!(e.root.join(OLD).join("workspace/02_tasks.md").exists());
        assert!(!e.root.join(NEW).exists());
        assert_eq!(git(&e.root, &["rev-parse", "HEAD"]), head);
    }

    /// D138: a pre-commit or commit-msg hook that would refuse never runs; the move commits,
    /// every other change is kept, and the hook's marker file is never written.
    #[test]
    fn team_start_moves_with_no_commit_hook_run() {
        for hook in ["pre-commit", "commit-msg"] {
            let mut e = Env::legacy(false);
            tracked(&e, true);
            let r = e.root.clone();
            let marker = e.d.path().join(format!("{hook}-ran"));
            let h = r.join(".git/hooks").join(hook);
            std::fs::write(
                &h,
                format!(
                    "#!/bin/sh\ntouch '{}'\necho rejected >&2\nexit 1\n",
                    marker.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&h, std::fs::Permissions::from_mode(0o755)).unwrap();
            let before_status = status(&r);
            let before_head = git(&r, &["rev-parse", "HEAD"]).trim().to_string();
            start(&mut e);
            assert!(!marker.exists(), "{hook} ran");
            assert_eq!(
                git(&r, &["rev-parse", "HEAD^"]).trim(),
                before_head,
                "{hook}"
            );
            assert!(!r.join(OLD).exists(), "{hook}");
            assert!(r.join(NEW).join("workspace/02_tasks.md").exists(), "{hook}");
            assert_eq!(status(&r), before_status, "{hook}: other changes kept");
            let said = e.team_notices();
            assert!(said.iter().any(|t| t.contains("moved to")), "{said:?}");
            assert!(
                !said.iter().any(|t| t.contains("was not moved")),
                "{said:?}"
            );
        }
    }
}

fn status_new(e: &Env, token: &crate::orch::mcp::Token) -> Vec<String> {
    let o = e.app.orch.get().unwrap();
    let ctx = crate::orch::mcp::CallCtx {
        role: crate::orch::mcp::Role::Leader,
        peer_pid: 0,
        session: o.server().unwrap().key_of(token).unwrap(),
    };
    let r = o.tools().unwrap().monitor_status(&ctx).unwrap();
    r["overrides"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["entry"].as_str().unwrap().to_owned())
        .collect()
}

/// QC probe: an override appended between the prompt listing and the pin is listed as NEW.
#[test]
fn qc_override_appended_before_pin_is_new_in_monitor_status() {
    let mut e = Env::new(true);
    add_override(&e, "P-1", "Read the board twice.");
    let in_prompt = override_keys(&e.state);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let token = e.grant(0).token().clone();
    give_monitor_state(&e);
    add_override(&e, "P-2", "Name the stall cause in the brief.");
    let head = crate::ai::plugin_fixture::head(&e.state);
    let snap = Path::new("/snap").join(head.as_str());
    crate::ai::pin_workers(
        &mut e.app,
        &token,
        Kind::Team { plugin_dir: &snap },
        in_prompt,
    );
    let new = status_new(&e, &token);
    assert_eq!(new.len(), 1, "{new:?}");
}

/// QC probe: the unreadable listing -> after it is readable the whole file is NEW (P-1).
#[test]
fn qc_unreadable_listing_lists_override_once_readable() {
    use crate::orch::mon_override::{MAX_BYTES, OVERRIDES_FILE, TEAM_DIR};
    let mut e = Env::new(true);
    add_override(&e, "P-1", "Read the board twice.");
    let file = e.state.join(TEAM_DIR).join(OVERRIDES_FILE);
    let good = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{good}{}", "y".repeat(MAX_BYTES))).unwrap();
    super::start(&mut e.app, "").unwrap();
    e.settle();
    std::fs::write(&file, good).unwrap();
    give_monitor_state(&e);
    let token = e.grant(0).token().clone();
    assert_eq!(status_new(&e, &token).len(), 1);
}

/// QC probe: early-return path starts the view with the prompt keys (P-1 known, P-2 new).
#[test]
fn qc_early_return_view_has_prompt_keys_and_lists_new() {
    let mut e = Env::new(true);
    add_override(&e, "P-1", "Read the board twice.");
    let keys = override_keys(&e.state);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let token = e.grant(0).token().clone();
    give_monitor_state(&e);
    add_override(&e, "P-2", "Name the stall cause in the brief.");
    crate::ai::pin_workers(
        &mut e.app,
        &token,
        Kind::Team {
            plugin_dir: Path::new("/snap/not-a-commit"),
        },
        keys.clone(),
    );
    assert_eq!(
        e.app.orch.get().unwrap().override_baseline(&token),
        Some(keys)
    );
    assert_eq!(status_new(&e, &token).len(), 1);
}

/// QC probe: unknown/revoked token -> false, nothing started.
#[test]
fn qc_start_leader_view_unknown_or_revoked_token_is_false() {
    let mut e = Env::new(true);
    super::start(&mut e.app, "").unwrap();
    e.settle();
    let token = e.grant(0).token().clone();
    let o = e.app.orch.get().unwrap();
    assert!(o.start_leader_view(&token, Some(Default::default())));
    let key = o.server().unwrap().key_of(&token).unwrap();
    o.server().unwrap().revoke(&token);
    assert!(o.override_baseline(&token).is_none());
    add_override(&e, "P-1", "Read the board twice.");
    let keys = override_keys(&e.state);
    assert_eq!(keys.len(), 1);
    assert!(!o.start_leader_view(&token, Some(keys.clone())));
    // The refused start left the session's view as it was: its baseline is not the new keys.
    assert_ne!(o.tools().unwrap().override_baseline(key), Some(keys));
}
