//! vr-ide's copy of ai-dev-team wins (D118-6, spec Track T item 9, AC-T9): a local claude
//! session that gets `--plugin-dir <snapshot>` also gets, in its one code-written `--settings`
//! file, `enabledPlugins: {"ai-dev-team@<marketplace>": false}` for every copy the session's
//! account has installed or named in its settings. `--plugin-dir` alone already shadows an
//! installed copy of the same name (P4-S1 (a)); the `false` entries are defence in depth.
//!
//! The scan only reads, on every start (a switch of account is a start on the new account):
//! `<config>/settings.json` and `<config>/plugins/installed_plugins.json` of the account's
//! config folder (`<state>/accounts/<name>`, or the default account's
//! `${CLAUDE_CONFIG_DIR:-$HOME/.claude}`). Nothing in that folder is ever written. A file that
//! is there but cannot be read gives one notice per account that names it and the uninstall
//! command (P4-S1 (b) fallback); the session still starts on vr-ide's copy.
//!
//! Sessions on a server never get the snapshot (AC-T11) and are never scanned.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::spawn::{self, Kind, PLUGIN_NAME};
use super::{AiTool, accounts, usage};
use crate::app::App;

/// The account's user settings, inside its config folder.
pub const SETTINGS: &str = "settings.json";
/// claude's record of installed plugins, inside the config folder.
pub const INSTALLED: &str = "plugins/installed_plugins.json";
/// A larger file is not read (its keys cannot be known): the fallback notice.
pub const MAX_BYTES: u64 = 1 << 20;
/// The longest marketplace name put into the settings file.
const MAX_MARKETPLACE: usize = 128;

/// What one scan of a config folder found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Found {
    /// `ai-dev-team@<marketplace>`, each once, sorted.
    pub keys: BTreeSet<String>,
    /// The first file that is there but could not be used, and why (fixed texts).
    pub problem: Option<String>,
}

impl Found {
    fn fail(&mut self, file: &str, why: &str) {
        if self.problem.is_none() {
            self.problem = Some(format!("{file} {why}"));
        }
    }
}

/// Reads `config`'s settings and installed list (never writes, never creates); a missing
/// folder or file is no install.
pub fn scan(config: &Path) -> Found {
    let mut found = Found::default();
    if let Some(v) = read_json(&config.join(SETTINGS), SETTINGS, &mut found) {
        match v.as_object().map(|o| o.get("enabledPlugins")) {
            Some(None) => {}
            Some(Some(Value::Object(map))) => add_keys(map.keys(), SETTINGS, &mut found),
            _ => found.fail(SETTINGS, "has an unexpected shape"),
        }
    }
    if let Some(v) = read_json(&config.join(INSTALLED), INSTALLED, &mut found) {
        match v.get("plugins") {
            Some(Value::Object(map)) => add_keys(map.keys(), INSTALLED, &mut found),
            _ => found.fail(INSTALLED, "has an unexpected shape"),
        }
    }
    found
}

/// The keys of ai-dev-team in `keys`; one whose marketplace could make claude drop the whole
/// settings file (P4-S1 (b): one invalid value and `-p` ignores the file) is left out.
fn add_keys<'a>(keys: impl Iterator<Item = &'a String>, file: &str, found: &mut Found) {
    let prefix = format!("{PLUGIN_NAME}@");
    for key in keys {
        let Some(marketplace) = key.strip_prefix(&prefix) else {
            continue;
        };
        if usable_marketplace(marketplace) {
            found.keys.insert(key.clone());
        } else {
            found.fail(file, "names a marketplace vr-ide cannot use");
        }
    }
}

/// ASCII letters, digits, `.`, `_` and `-`, starting with a letter or digit, at most
/// [`MAX_MARKETPLACE`] long: the names claude gives marketplaces.
pub fn usable_marketplace(name: &str) -> bool {
    name.len() <= MAX_MARKETPLACE
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The JSON of `path`; `None` when it is absent (no notice) or unusable (`found.problem`).
/// Opened read-only and non-blocking (a FIFO in its place never stalls the start), read only
/// when it is a regular file of at most [`MAX_BYTES`].
fn read_json(path: &Path, file: &str, found: &mut Found) -> Option<Value> {
    let f = match File::options()
        .read(true)
        .custom_flags(libc_flags())
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => {
            found.fail(file, "cannot be read");
            return None;
        }
    };
    let meta = match f.metadata() {
        Ok(m) => m,
        Err(_) => {
            found.fail(file, "cannot be read");
            return None;
        }
    };
    if !meta.is_file() {
        found.fail(file, "is not a file");
        return None;
    }
    if meta.len() > MAX_BYTES {
        found.fail(file, "is too large");
        return None;
    }
    let mut text = Vec::new();
    if f.take(MAX_BYTES + 1).read_to_end(&mut text).is_err() {
        found.fail(file, "cannot be read");
        return None;
    }
    if text.len() as u64 > MAX_BYTES {
        found.fail(file, "is too large");
        return None;
    }
    match serde_json::from_slice(&text) {
        Ok(v) => Some(v),
        Err(_) => {
            found.fail(file, "is not valid JSON");
            None
        }
    }
}

fn libc_flags() -> i32 {
    // The constants rustix and std agree on: no controlling terminal, no wait on a FIFO.
    (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY).bits() as i32
}

/// The config folder claude uses for `account`: a named one's `<state>/accounts/<name>`, the
/// default one's the parent of its shared history folder (`history::shared_dir`, from vr-ide's
/// own environment). `None` when it cannot be known.
pub(crate) fn config_dir(app: &App, account: Option<&str>) -> Option<PathBuf> {
    match account {
        Some(name) => accounts::path_of(app.ai.state_dir.as_deref()?, name).ok(),
        None => app
            .ai
            .history_dirs
            .get(spawn::TEAM_TOOL)
            .and_then(|h| h.parent())
            .map(Path::to_path_buf),
    }
}

/// The `enabledPlugins` keys a start of `tool` on `account` turns off: only a local claude
/// session that loads vr-ide's snapshot is scanned. A file that could not be used gives one
/// notice per account and window.
pub(crate) fn for_session(
    app: &mut App,
    tool: &AiTool,
    account: Option<&str>,
    kind: Kind<'_>,
) -> Vec<String> {
    if app.is_remote() || tool.name != spawn::TEAM_TOOL || kind.plugin_dir().is_none() {
        return Vec::new();
    }
    let Some(config) = config_dir(app, account) else {
        return Vec::new();
    };
    let found = scan(&config);
    if let Some(problem) = &found.problem {
        let who = account.unwrap_or("default").to_string();
        if app.ai.plugin_install_warned.insert(who.clone()) {
            let text = notice(&who, account.map(|_| config.as_path()), problem, &found);
            app.warn(text);
        }
    }
    found.keys.into_iter().collect()
}

/// The fallback notice: the account, what could not be read, and the command that removes the
/// installed copy (with the account's config folder for a named account).
pub fn notice(who: &str, named_config: Option<&Path>, problem: &str, found: &Found) -> String {
    let target = match found.keys.len() {
        1 => found.keys.iter().next().cloned().unwrap_or_default(),
        _ => PLUGIN_NAME.to_string(),
    };
    let command = match named_config.and_then(Path::to_str) {
        Some(dir) => format!(
            "CLAUDE_CONFIG_DIR={} claude plugin uninstall {target}",
            usage::shell_quote(dir)
        ),
        None => format!("claude plugin uninstall {target}"),
    };
    format!(
        "{PLUGIN_NAME}: the copy installed in claude account {who} could not be checked \
         ({problem}); this session uses vr-ide's copy. To remove the installed one: {command}"
    )
}

#[cfg(test)]
#[path = "plugin_installs_tests.rs"]
mod tests;
