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
//! is there but cannot be used gives one notice per account that names it and the uninstall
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
/// At most this many installs are turned off per session; one more is a problem (the notice)
/// and is not written.
pub const MAX_KEYS: usize = 64;
/// The longest marketplace name put into the settings file.
const MAX_MARKETPLACE: usize = 128;
/// The longest key a notice quotes; a longer one is not shown.
const MAX_SHOWN_KEY: usize = 200;

/// Why a file that is there could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Unreadable,
    NotFile,
    TooLarge,
    NotJson,
    Shape,
    /// A marketplace name that could make claude drop the whole settings file (P4-S1 (b)).
    Marketplace,
    /// More than [`MAX_KEYS`] installs.
    TooMany,
}

/// The first file that could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// [`SETTINGS`] or [`INSTALLED`].
    pub file: &'static str,
    pub reason: Reason,
    /// The one install the problem is about, when known (an unusable marketplace name, the
    /// first install past the cap): never one that was turned off. Without control characters
    /// and at most [`MAX_SHOWN_KEY`] long, else `None`.
    pub key: Option<String>,
}

/// What one scan of a config folder found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Found {
    /// `ai-dev-team@<marketplace>`, each once, sorted, at most [`MAX_KEYS`].
    pub keys: BTreeSet<String>,
    pub problem: Option<Problem>,
}

/// A character that must not appear in a shown key: a control character, a zero-width or
/// direction mark (U+200B-U+200F), a bidi embedding or override (U+202A-U+202E) or an
/// isolate (U+2066-U+2069), which could make the displayed text read differently.
fn hides_text(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

impl Found {
    fn fail(&mut self, file: &'static str, reason: Reason, key: Option<&str>) {
        if self.problem.is_none() {
            let key = key
                .filter(|k| k.len() <= MAX_SHOWN_KEY && !k.chars().any(hides_text))
                .map(str::to_string);
            self.problem = Some(Problem { file, reason, key });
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
            _ => found.fail(SETTINGS, Reason::Shape, None),
        }
    }
    if let Some(v) = read_json(&config.join(INSTALLED), INSTALLED, &mut found) {
        match v.get("plugins") {
            Some(Value::Object(map)) => add_keys(map.keys(), INSTALLED, &mut found),
            _ => found.fail(INSTALLED, Reason::Shape, None),
        }
    }
    found
}

/// The keys of ai-dev-team in `keys`, up to [`MAX_KEYS`]; one whose marketplace could make
/// claude drop the whole settings file (P4-S1 (b): one invalid value and `-p` ignores the file)
/// is left out.
fn add_keys<'a>(keys: impl Iterator<Item = &'a String>, file: &'static str, found: &mut Found) {
    let prefix = format!("{PLUGIN_NAME}@");
    for key in keys {
        let Some(marketplace) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !usable_marketplace(marketplace) {
            found.fail(file, Reason::Marketplace, Some(key));
        } else if !found.keys.contains(key) {
            if found.keys.len() < MAX_KEYS {
                found.keys.insert(key.clone());
            } else {
                found.fail(file, Reason::TooMany, Some(key));
            }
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
/// Only a regular file is ever opened (links are followed: a settings file linked from a
/// dotfiles folder is read; a link to a device or a FIFO is never opened); it is opened
/// read-only and non-blocking, checked again on the open file and read up to [`MAX_BYTES`].
fn read_json(path: &Path, file: &'static str, found: &mut Found) -> Option<Value> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => {}
        Ok(_) => {
            found.fail(file, Reason::NotFile, None);
            return None;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => {
            found.fail(file, Reason::Unreadable, None);
            return None;
        }
    }
    let f = match File::options()
        .read(true)
        .custom_flags(open_flags())
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => {
            found.fail(file, Reason::Unreadable, None);
            return None;
        }
    };
    // Replaced between the check and the open: the open file decides.
    let meta = match f.metadata() {
        Ok(m) => m,
        Err(_) => {
            found.fail(file, Reason::Unreadable, None);
            return None;
        }
    };
    if !meta.is_file() {
        found.fail(file, Reason::NotFile, None);
        return None;
    }
    if meta.len() > MAX_BYTES {
        found.fail(file, Reason::TooLarge, None);
        return None;
    }
    let mut text = Vec::new();
    if f.take(MAX_BYTES + 1).read_to_end(&mut text).is_err() {
        found.fail(file, Reason::Unreadable, None);
        return None;
    }
    if text.len() as u64 > MAX_BYTES {
        found.fail(file, Reason::TooLarge, None);
        return None;
    }
    match serde_json::from_slice(&text) {
        Ok(v) => Some(v),
        Err(_) => {
            found.fail(file, Reason::NotJson, None);
            None
        }
    }
}

fn open_flags() -> i32 {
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
    // Only a local session gets here (`ai::start_program` refuses another place first), so the
    // local config read is this machine's own session's (SEC-R19).
    if tool.name != spawn::TEAM_TOOL || kind.plugin_dir().is_none() {
        return Vec::new();
    }
    let Some(config) = config_dir(app, account) else {
        return Vec::new();
    };
    let found = scan(&config);
    if let Some(problem) = &found.problem {
        let who = account.unwrap_or("default").to_string();
        if app.ai.plugin_install_warned.insert(who.clone()) {
            // The command acts on the folder that was scanned: a named account's, and the
            // default one's when vr-ide itself runs with CLAUDE_CONFIG_DIR (the user's shell
            // may not).
            let env = (account.is_some() || app.ai.claude_config_env).then_some(config.as_path());
            let text = notice(app, &who, env, problem);
            app.warn(text);
        }
    }
    found.keys.into_iter().collect()
}

/// `claude plugin uninstall <target>` for the install `key` (quoted) or, when it is unknown,
/// the plugin name; with `CLAUDE_CONFIG_DIR=<config>` first when given. `None` when `config`
/// is not valid UTF-8: a command without the prefix would act on another folder.
pub fn command(config: Option<&Path>, key: Option<&str>) -> Option<String> {
    let target = key.map_or_else(|| PLUGIN_NAME.to_string(), usage::shell_quote);
    match config.map(Path::to_str) {
        Some(Some(dir)) => Some(format!(
            "CLAUDE_CONFIG_DIR={} claude plugin uninstall {target}",
            usage::shell_quote(dir)
        )),
        Some(None) => None,
        None => Some(format!("claude plugin uninstall {target}")),
    }
}

/// The text of `reason` in the window's language.
fn reason_text(app: &App, reason: Reason) -> String {
    match reason {
        Reason::Unreadable => app.t("ai.plugin_install_reason_unreadable").into(),
        Reason::NotFile => app.t("ai.plugin_install_reason_not_file").into(),
        Reason::TooLarge => app.t("ai.plugin_install_reason_too_large").into(),
        Reason::NotJson => app.t("ai.plugin_install_reason_not_json").into(),
        Reason::Shape => app.t("ai.plugin_install_reason_shape").into(),
        Reason::Marketplace => app.t("ai.plugin_install_reason_marketplace").into(),
        Reason::TooMany => app.tf("ai.plugin_install_reason_too_many", &[("max", &MAX_KEYS)]),
    }
}

/// The fallback notice: the account, the file and why, and the command that removes the
/// install the problem is about from the scanned folder (`config`: see [`command`]).
pub(crate) fn notice(app: &App, who: &str, config: Option<&Path>, problem: &Problem) -> String {
    let reason = reason_text(app, problem.reason);
    match command(config, problem.key.as_deref()) {
        Some(command) => app.tf(
            "ai.plugin_install_unchecked",
            &[
                ("who", &who),
                ("file", &problem.file),
                ("reason", &reason),
                ("command", &command),
            ],
        ),
        None => app.tf(
            "ai.plugin_install_unchecked_no_command",
            &[("who", &who), ("file", &problem.file), ("reason", &reason)],
        ),
    }
}

#[cfg(test)]
#[path = "plugin_installs_tests.rs"]
mod tests;
