//! D118-6, AC-T9: the read-only scan of an account's ai-dev-team installs and the `false`
//! entries in the session's one settings file. Every account folder is a fixture under the
//! test's own temporary folder (a throwaway default config folder and `<state>/accounts/<n>`);
//! the claude is a script that logs its argv, its `CLAUDE_CONFIG_DIR` and the settings file.

use std::collections::BTreeSet;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Found, INSTALLED, MAX_BYTES, SETTINGS, for_session, notice, scan};
use crate::ai::spawn::Kind;
use crate::ai::{accounts, plugin_fixture, usage};
use crate::ai_tests::{WAIT, ai_app, pass, script, tool};
use crate::app::App;

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn installed(keys: &[&str]) -> String {
    let plugins: serde_json::Map<String, Value> = keys
        .iter()
        .map(|k| {
            (
                k.to_string(),
                json!([{ "scope": "user", "installPath": "/x", "version": "1.0.46" }]),
            )
        })
        .collect();
    json!({ "version": 2, "plugins": plugins }).to_string()
}

fn enabled(pairs: &[(&str, bool)]) -> String {
    let map: serde_json::Map<String, Value> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Value::Bool(*v)))
        .collect();
    json!({ "model": "opus", "enabledPlugins": map }).to_string()
}

fn keys(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// Every file below `dir` with its bytes and modification time.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else if m.is_file() {
                out.push((
                    e.path(),
                    std::fs::read(e.path()).unwrap_or_default(),
                    m.modified().unwrap(),
                ));
            } else {
                out.push((e.path(), Vec::new(), m.modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// The account's settings files (AC-T9) with bytes and modification time. A session start
/// also links the account's `projects` to the shared history (AC-2, older code): not a
/// settings file.
fn settings_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    snapshot(dir)
        .into_iter()
        .filter(|(p, ..)| p.ends_with(SETTINGS) || p.ends_with(INSTALLED))
        .collect()
}

// ---- the scan ------------------------------------------------------------------------------

/// An install is found whatever its marketplace is called; other plugins are not.
#[test]
fn an_install_under_any_marketplace_is_found() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        INSTALLED,
        &installed(&[
            "ai-dev-team@mvanvu",
            "ai-dev-team@my-fork.2",
            "other@mvanvu",
        ]),
    );
    let found = scan(d.path());
    assert_eq!(
        found.keys,
        keys(&["ai-dev-team@mvanvu", "ai-dev-team@my-fork.2"])
    );
    assert_eq!(found.problem, None);
}

/// An enabled and a disabled install are both written off (writing `false` again is harmless);
/// a key only in the settings counts too.
#[test]
fn an_enabled_and_a_disabled_install_are_both_turned_off() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        INSTALLED,
        &installed(&["ai-dev-team@on", "ai-dev-team@off"]),
    );
    put(
        d.path(),
        SETTINGS,
        &enabled(&[
            ("ai-dev-team@on", true),
            ("ai-dev-team@off", false),
            ("ai-dev-team@settings-only", true),
            ("other@on", true),
        ]),
    );
    let found = scan(d.path());
    assert_eq!(
        found.keys,
        keys(&[
            "ai-dev-team@off",
            "ai-dev-team@on",
            "ai-dev-team@settings-only"
        ])
    );
    assert_eq!(found.problem, None);
}

/// No folder, an empty folder, settings without `enabledPlugins`, other plugins only: nothing,
/// and no notice.
#[test]
fn nothing_installed_gives_nothing() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(scan(&d.path().join("missing")), Found::default());
    assert_eq!(scan(d.path()), Found::default());
    put(d.path(), SETTINGS, "{\"model\":\"opus\"}");
    put(d.path(), INSTALLED, &installed(&["other@mvanvu"]));
    assert_eq!(scan(d.path()), Found::default());
    put(d.path(), INSTALLED, "{\"version\":2,\"plugins\":{}}");
    assert_eq!(scan(d.path()), Found::default());
}

/// A file that is there but unusable is a problem, never a crash or a stalled start; what the
/// other file names is still found. A marketplace name that could make claude drop the whole
/// settings file is left out.
#[test]
fn an_unusable_file_is_a_problem_not_a_crash() {
    type Make = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Make, &str)> = vec![
        (
            "not JSON",
            Box::new(|p: &Path| put(p, INSTALLED, "{\"plugins\": {")),
            "plugins/installed_plugins.json is not valid JSON",
        ),
        (
            "plugins not an object",
            Box::new(|p: &Path| put(p, INSTALLED, "{\"plugins\": [\"ai-dev-team@x\"]}")),
            "plugins/installed_plugins.json has an unexpected shape",
        ),
        (
            "no plugins",
            Box::new(|p: &Path| put(p, INSTALLED, "[1,2]")),
            "plugins/installed_plugins.json has an unexpected shape",
        ),
        (
            "a folder",
            Box::new(|p: &Path| std::fs::create_dir_all(p.join(INSTALLED)).unwrap()),
            "plugins/installed_plugins.json is not a file",
        ),
        (
            "a FIFO",
            Box::new(|p: &Path| {
                std::fs::create_dir_all(p.join("plugins")).unwrap();
                rustix::fs::mknodat(
                    rustix::fs::CWD,
                    p.join(INSTALLED).as_path(),
                    rustix::fs::FileType::Fifo,
                    rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
                    0,
                )
                .unwrap();
            }),
            "plugins/installed_plugins.json is not a file",
        ),
        (
            "too large",
            Box::new(|p: &Path| {
                let pad = " ".repeat(MAX_BYTES as usize);
                put(p, INSTALLED, &format!("{{\"plugins\":{{}}}}{pad}"));
            }),
            "plugins/installed_plugins.json is too large",
        ),
        (
            "bad marketplace",
            Box::new(|p: &Path| put(p, INSTALLED, &installed(&["ai-dev-team@a b\"c"]))),
            "plugins/installed_plugins.json names a marketplace vr-ide cannot use",
        ),
        (
            "settings enabledPlugins not an object",
            Box::new(|p: &Path| put(p, SETTINGS, "{\"enabledPlugins\": true}")),
            "settings.json has an unexpected shape",
        ),
    ];
    for (name, make, want) in cases {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), SETTINGS, &enabled(&[("ai-dev-team@kept", true)]));
        make(d.path());
        let started = Instant::now();
        let found = scan(d.path());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{name}: stalled"
        );
        assert_eq!(found.problem.as_deref(), Some(want), "{name}");
        if name.starts_with("settings") {
            assert!(found.keys.is_empty(), "{name}: {:?}", found.keys);
        } else {
            assert_eq!(found.keys, keys(&["ai-dev-team@kept"]), "{name}");
        }
    }
}

/// A file this user may not read: a problem (only meaningful when not run as root).
#[test]
fn an_unreadable_installed_list_is_a_problem() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    let p = d.path().join(INSTALLED);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::File::open(&p).is_ok();
    let found = scan(d.path());
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    if readable {
        return; // root reads anyway
    }
    assert_eq!(
        found.problem.as_deref(),
        Some("plugins/installed_plugins.json cannot be read")
    );
    assert!(found.keys.is_empty());
}

/// The scan only reads: every file of the account folder is byte-identical, with the same
/// modification time, and nothing is created.
#[test]
fn the_scan_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    put(
        d.path(),
        SETTINGS,
        &enabled(&[("ai-dev-team@mvanvu", true)]),
    );
    let before = snapshot(d.path());
    let found = scan(d.path());
    assert_eq!(found.keys, keys(&["ai-dev-team@mvanvu"]));
    assert_eq!(snapshot(d.path()), before);
}

// ---- the settings file ---------------------------------------------------------------------

fn helper(dir: &Path) -> (PathBuf, PathBuf) {
    let state = dir.join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let exe = script(dir, "helper", "#!/bin/sh\nexit 0\n");
    (state, exe)
}

fn body(files: &usage::SessionFiles) -> Value {
    serde_json::from_slice(&std::fs::read(&files.settings).unwrap()).unwrap()
}

/// The one settings file holds `false` for each found install next to what it already writes
/// (statusLine, a leader's allow-list); nothing found → no `enabledPlugins` key. The shape is the
/// one claude accepts (P4-S1 (b)): an object of `ai-dev-team@<marketplace>` → `false`, and a key
/// of another shape is never written.
#[test]
fn the_settings_file_turns_each_install_off_next_to_its_own_keys() {
    let d = tempfile::tempdir().unwrap();
    let (state, exe) = helper(d.path());
    let off = vec![
        "ai-dev-team@mvanvu".to_string(),
        "ai-dev-team@fork".to_string(),
        "ai-dev-team@bad name".to_string(),
        "other@mvanvu".to_string(),
    ];
    let leader = usage::prepare_claude(&state, &exe, &["mcp__x__*"], &off).unwrap();
    let v = body(&leader);
    assert!(v["statusLine"]["command"].is_string(), "{v}");
    assert_eq!(v["permissions"], json!({ "allow": ["mcp__x__*"] }));
    assert_eq!(
        v["enabledPlugins"],
        json!({ "ai-dev-team@mvanvu": false, "ai-dev-team@fork": false })
    );
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 3, "{v}");
    let plain = usage::prepare_claude(&state, &exe, &[], &off[..1]).unwrap();
    let v = body(&plain);
    assert_eq!(v["enabledPlugins"], json!({ "ai-dev-team@mvanvu": false }));
    assert!(v.get("permissions").is_none(), "{v}");
    let none = usage::prepare_claude(&state, &exe, &[], &[]).unwrap();
    assert!(body(&none).get("enabledPlugins").is_none());
    let only_bad = usage::prepare_claude(&state, &exe, &[], &off[2..]).unwrap();
    assert!(body(&only_bad).get("enabledPlugins").is_none());
}

/// The fallback notice names the account and the uninstall command for its config folder.
#[test]
fn the_notice_names_the_account_and_the_uninstall_command() {
    let found = Found {
        keys: keys(&["ai-dev-team@mvanvu"]),
        problem: None,
    };
    let text = notice(
        "work",
        Some(Path::new("/s/accounts/work")),
        "settings.json is not valid JSON",
        &found,
    );
    assert_eq!(
        text,
        "ai-dev-team: the copy installed in claude account work could not be checked \
         (settings.json is not valid JSON); this session uses vr-ide's copy. To remove the \
         installed one: CLAUDE_CONFIG_DIR='/s/accounts/work' claude plugin uninstall \
         ai-dev-team@mvanvu"
    );
    let text = notice("default", None, "x", &Found::default());
    assert!(
        text.ends_with("To remove the installed one: claude plugin uninstall ai-dev-team"),
        "{text}"
    );
}

// ---- sessions ------------------------------------------------------------------------------

/// Logs `START|<argv>|cfg=<CLAUDE_CONFIG_DIR>`, `SET|<settings json>` and `END`, then waits.
const CLAUDE: &str = "#!/bin/sh\n\
set=; prev=\n\
for a in \"$@\"; do\n\
  [ \"$prev\" = --settings ] && set=$a\n\
  prev=$a\n\
done\n\
{\n\
printf 'START|%s|cfg=%s\\n' \"$*\" \"${CLAUDE_CONFIG_DIR-unset}\"\n\
if [ -n \"$set\" ]; then printf 'SET|'; tr -d '\\n' < \"$set\"; echo; fi\n\
echo END\n\
} >> \"$LOG\"\n\
echo READY\n\
exec cat\n";

struct Env {
    d: tempfile::TempDir,
    app: App,
    state: PathBuf,
    /// The default account's config folder (`<tmp>/.home/.claude`).
    default: PathBuf,
    log: PathBuf,
}

/// One start as the script logged it.
#[derive(Debug)]
struct Logged {
    argv: String,
    config: String,
    settings: Value,
}

impl Env {
    fn new() -> Env {
        let (d, mut app) = ai_app();
        let state = d.path().join(".state");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .unwrap();
        app.ai.state_dir = Some(state.clone());
        plugin_fixture::install(&mut app, &state);
        let history = d.path().join(".home/.claude/projects");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&history)
            .unwrap();
        let history = history.canonicalize().unwrap();
        let default = history.parent().unwrap().to_path_buf();
        app.ai.history_dirs.insert("claude".into(), history);
        let log = d.path().join("claude.log");
        let claude = script(
            d.path(),
            "claude",
            &CLAUDE.replace("\"$LOG\"", &format!("'{}'", log.display())),
        );
        app.settings.ai_tools[0] = tool("claude", &claude, true);
        app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
        Env {
            d,
            app,
            state,
            default,
            log,
        }
    }

    fn account(&self, name: &str) -> PathBuf {
        accounts::create(&self.state, "claude", name).unwrap()
    }

    /// Loop passes until no snapshot check waits.
    fn settle(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            pass(&mut self.app, Instant::now());
            if self.app.ai.team_start.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "the start never answered");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn open(&mut self, arg: &str) {
        crate::ai::open_tool(&mut self.app, arg).unwrap();
        self.settle();
    }

    fn starts(&self, n: usize) -> Vec<Logged> {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = std::fs::read_to_string(&self.log).unwrap_or_default();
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

    fn plugin_notices(&self) -> Vec<String> {
        self.app
            .notices
            .iter()
            .map(|n| n.text.clone())
            .filter(|t| t.contains("could not be checked"))
            .collect()
    }
}

fn parse(text: &str) -> Vec<Logged> {
    let mut out: Vec<Logged> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("START|") {
            let (argv, config) = rest.rsplit_once("|cfg=").unwrap();
            out.push(Logged {
                argv: argv.into(),
                config: config.into(),
                settings: Value::Null,
            });
        } else if let Some(rest) = line.strip_prefix("SET|") {
            out.last_mut().unwrap().settings = serde_json::from_str(rest).unwrap();
        }
    }
    out
}

/// AC-T9: a local claude tab on a named account with ai-dev-team installed and enabled loads
/// vr-ide's snapshot and turns the installed copy off in its settings file; the account's files
/// are byte-identical before and after.
#[test]
fn a_named_accounts_install_is_turned_off_and_its_files_stay_as_they_were() {
    let mut e = Env::new();
    let work = e.account("work");
    put(&work, INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    put(&work, SETTINGS, &enabled(&[("ai-dev-team@mvanvu", true)]));
    // The default account has its own install: not this session's.
    put(
        &e.default,
        INSTALLED,
        &installed(&["ai-dev-team@elsewhere"]),
    );
    let before = (settings_files(&work), settings_files(&e.default));
    e.open("claude @work");
    let l = e.starts(1);
    assert_eq!(l[0].config, work.to_str().unwrap());
    assert!(l[0].argv.contains("--plugin-dir"), "{}", l[0].argv);
    assert_eq!(
        l[0].settings["enabledPlugins"],
        json!({ "ai-dev-team@mvanvu": false })
    );
    assert!(l[0].settings["statusLine"]["command"].is_string());
    assert!(e.plugin_notices().is_empty(), "{:?}", e.plugin_notices());
    assert_eq!((settings_files(&work), settings_files(&e.default)), before);
}

/// The default account is read in its own config folder (the parent of its shared history).
#[test]
fn the_default_accounts_install_is_turned_off() {
    let mut e = Env::new();
    put(
        &e.default,
        INSTALLED,
        &installed(&["ai-dev-team@mvanvu", "ai-dev-team@local-dev"]),
    );
    let before = settings_files(&e.default);
    e.open("claude");
    let l = e.starts(1);
    // The default account is no folder of vr-ide's (whatever the test runner inherited).
    assert!(!l[0].config.contains(".state/accounts"), "{}", l[0].config);
    assert_eq!(
        l[0].settings["enabledPlugins"],
        json!({ "ai-dev-team@local-dev": false, "ai-dev-team@mvanvu": false })
    );
    assert_eq!(settings_files(&e.default), before);
}

/// No install: the settings file is what it was before this change.
#[test]
fn no_install_writes_no_enabled_plugins() {
    let mut e = Env::new();
    e.open("claude");
    let l = e.starts(1);
    assert!(l[0].argv.contains("--plugin-dir"), "{}", l[0].argv);
    assert!(
        l[0].settings.get("enabledPlugins").is_none(),
        "{}",
        l[0].settings
    );
    assert!(e.plugin_notices().is_empty());
}

/// An account switch scans the new account: the new run's settings name only its installs.
#[test]
fn an_account_switch_scans_the_new_account() {
    let mut e = Env::new();
    put(&e.default, INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    e.open("claude");
    e.starts(1);
    let b = e.account("b");
    put(&b, SETTINGS, &enabled(&[("ai-dev-team@b-market", true)]));
    put(&b, INSTALLED, &installed(&["ai-dev-team@b-market"]));
    crate::ai::switch::to_account(&mut e.app, 0, Some("b".into()), Instant::now()).unwrap();
    let deadline = Instant::now() + WAIT;
    while e.app.ai.sessions[0].account.as_deref() != Some("b") {
        assert!(Instant::now() < deadline, "never switched");
        e.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    let l = e.starts(2);
    assert_eq!(
        l[0].settings["enabledPlugins"],
        json!({ "ai-dev-team@mvanvu": false })
    );
    assert_eq!(l[1].config, b.to_str().unwrap());
    assert!(l[1].argv.contains("--plugin-dir"), "{}", l[1].argv);
    assert_eq!(
        l[1].settings["enabledPlugins"],
        json!({ "ai-dev-team@b-market": false })
    );
}

/// P4-S1 (b) fallback: an installed list that cannot be used never stops the start; the session
/// runs on vr-ide's copy and one notice (per account, not per tab) names the account and the
/// uninstall command. What the readable settings name is still turned off.
#[test]
fn a_malformed_installed_list_starts_on_vr_ides_copy_with_one_notice() {
    let mut e = Env::new();
    let work = e.account("work");
    put(&work, INSTALLED, "{\"plugins\": ");
    put(&work, SETTINGS, &enabled(&[("ai-dev-team@mvanvu", true)]));
    let before = settings_files(&work);
    e.open("claude @work");
    e.open("claude @work");
    let l = e.starts(2);
    for s in &l {
        assert!(s.argv.contains("--plugin-dir"), "{}", s.argv);
        assert_eq!(
            s.settings["enabledPlugins"],
            json!({ "ai-dev-team@mvanvu": false })
        );
    }
    let want = notice(
        "work",
        Some(&work),
        "plugins/installed_plugins.json is not valid JSON",
        &Found {
            keys: keys(&["ai-dev-team@mvanvu"]),
            problem: None,
        },
    );
    assert_eq!(e.plugin_notices(), [want]);
    assert!(
        e.plugin_notices()[0].contains("claude plugin uninstall ai-dev-team@mvanvu"),
        "{:?}",
        e.plugin_notices()
    );
    assert_eq!(settings_files(&work), before);
}

/// Only a local claude start that loads vr-ide's snapshot is scanned: no snapshot, or another
/// tool, reads nothing and says nothing even when the account's files are unusable.
#[test]
fn a_start_without_the_snapshot_or_of_another_tool_is_not_scanned() {
    let mut e = Env::new();
    put(&e.default, INSTALLED, "not json");
    let claude = e.app.settings.ai_tools[0].clone();
    let codex = tool("codex", Path::new(&claude.command), true);
    let snap = e.d.path().join("snap");
    assert!(for_session(&mut e.app, &claude, None, Kind::Ordinary).is_empty());
    assert!(for_session(&mut e.app, &codex, None, Kind::Plugin { plugin_dir: &snap }).is_empty());
    assert!(e.plugin_notices().is_empty());
    // A claude start with the snapshot does read them.
    put(&e.default, INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    assert_eq!(
        for_session(
            &mut e.app,
            &claude,
            None,
            Kind::Plugin { plugin_dir: &snap }
        ),
        ["ai-dev-team@mvanvu"]
    );
}
