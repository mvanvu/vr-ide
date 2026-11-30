//! Tests (P4-2a): a local ai-dev-team origin repository next to a test's state folder and a
//! plugin source on it, for the tests that start claude sessions on the local place. Local
//! file transport only, never the network.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use vr_git_write::Oid;

use super::plugin_src::{self, PluginSource, SourceConfig};
use crate::app::App;

/// The origin's folder, next to the state folder.
pub(crate) const ORIGIN: &str = ".plugin-origin";
const HOME: &str = ".plugin-home";

/// The agents the fixture's plugin declares (as the real plugin's `agents/<name>.md`).
pub(crate) const AGENTS: &[&str] = &["developer", "reviewer", "qc"];

fn base(state: &Path) -> PathBuf {
    state
        .parent()
        .expect("a state folder inside a test folder")
        .to_path_buf()
}

fn env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

fn git(state: &Path, args: &[&str]) -> String {
    let base = base(state);
    let out = Command::new("git")
        .current_dir(base.join(ORIGIN))
        .env_clear()
        .envs(env(&base.join(HOME)))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn put(state: &Path, rel: &str, text: &str) {
    let p = base(state).join(ORIGIN).join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// The origin (made on first use, one commit) and a source on it for `state`.
pub(crate) fn source(state: &Path) -> PluginSource {
    let base = base(state);
    let origin = base.join(ORIGIN);
    if !origin.exists() {
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(base.join(HOME)).unwrap();
        git(state, &["init", "-q", "-b", "main"]);
        git(state, &["config", "user.name", "Owner"]);
        git(state, &["config", "user.email", "owner@example.invalid"]);
        put(
            state,
            ".claude-plugin/plugin.json",
            "{\"name\":\"ai-dev-team\"}\n",
        );
        put(state, "skills/dev-team/SKILL.md", "dev-team skill\n");
        for a in AGENTS {
            put(
                state,
                &format!("agents/{a}.md"),
                &format!("---\nname: {a}\n---\n{a}\n"),
            );
        }
        git(state, &["add", "."]);
        git(state, &["commit", "-q", "-m", "first"]);
    }
    let mut cfg = SourceConfig::new(
        state,
        &vr_config::TeamSettings {
            plugin_repo: origin.to_str().unwrap().to_string(),
            plugin_branch: "main".into(),
            ..Default::default()
        },
    );
    cfg.git_env = Some(env(&base.join(HOME)));
    PluginSource::new(cfg).expect("the fixture's settings are accepted")
}

/// Gives `app` the fixture's source for its state folder `state`; the start-time cleanup is
/// marked done (a test that wants it clears `started`).
pub(crate) fn install(app: &mut App, state: &Path) -> PluginSource {
    let src = source(state);
    app.ai.plugin.source = Some(src.clone());
    app.ai.plugin.started = true;
    src
}

/// The origin's head commit.
pub(crate) fn head(state: &Path) -> Oid {
    Oid::new(&git(state, &["rev-parse", "HEAD"])).unwrap()
}

/// A new commit on the origin changing `rel`.
pub(crate) fn commit(state: &Path, rel: &str, text: &str) -> Oid {
    put(state, rel, text);
    git(state, &["add", "."]);
    git(state, &["commit", "-q", "-m", rel]);
    head(state)
}

/// Where the snapshot of `commit` lives.
pub(crate) fn snap_of(state: &Path, commit: &Oid) -> PathBuf {
    state
        .join(super::team::TEAM_DIR)
        .join(plugin_src::SNAP)
        .join(commit.as_str())
}

/// Where the snapshot of the origin's head lives.
pub(crate) fn snap_dir(state: &Path) -> PathBuf {
    snap_of(state, &head(state))
}

/// A worker environment's run, pinned to the fixture's head snapshot (exported here) — what a
/// bound native leader gives its task workers.
pub(crate) fn pinned_run(
    state: &Path,
) -> std::sync::Arc<std::sync::Mutex<Option<crate::orch::worker::PinnedRun>>> {
    std::sync::Arc::new(std::sync::Mutex::new(Some(pinned(state))))
}

/// A team run pinned to the fixture's head snapshot (exported here), as a bound leader's.
pub(crate) fn pinned(state: &Path) -> crate::orch::worker::PinnedRun {
    let source = source(state);
    let commit = source
        .wait_first(std::time::Duration::from_secs(20))
        .snapshot
        .expect("the fixture's snapshot")
        .commit;
    crate::orch::worker::PinnedRun { source, commit }
}
