//! Editor settings: built-in `defaults/settings.toml` overridden key by key by the user file.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{ConfigWarning, read_user_file, toml_error_message};

/// The built-in `settings.toml` text.
pub const DEFAULT_SETTINGS: &str = include_str!("../defaults/settings.toml");

/// Keys of features vr-ide no longer has, read from a user's settings.toml without a warning:
/// `ai_auto_away` and `ai_auto_away_minutes` served vr-ide's own away mode (D203: away mode is
/// the ai-dev-team plugin's).
pub const RETIRED_SETTINGS: &[&str] = &["ai_auto_away", "ai_auto_away_minutes"];

/// An AI agent CLI of the AI panel (D7, D14). Started as argv, never through a shell (SEC-8).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiTool {
    /// What the panel shows and a saved session names (`[A-Za-z0-9][A-Za-z0-9._-]{0,31}`).
    pub name: String,
    /// A bare name looked up in the absolute `PATH` entries, or an absolute path.
    pub command: String,
    /// Passed on every start.
    #[serde(default)]
    pub args: Vec<String>,
    /// Added to continue the last conversation (picker, restore, restart); empty: none.
    #[serde(default)]
    pub continue_args: Vec<String>,
    /// Added to choose an earlier conversation in the tool's own list; empty: none.
    #[serde(default)]
    pub resume_args: Vec<String>,
}

/// The language of the interface text (AC-19, D55). Key names, file paths and program output
/// are never translated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLanguage {
    /// English: the source text and the fallback of every other language.
    #[default]
    En,
    /// Vietnamese.
    Vi,
}

impl UiLanguage {
    /// Every language, in the order `/lang` lists them.
    pub const ALL: [UiLanguage; 2] = [UiLanguage::En, UiLanguage::Vi];

    /// The id settings.toml and `/lang` take (`en`, `vi`).
    pub fn id(self) -> &'static str {
        match self {
            UiLanguage::En => "en",
            UiLanguage::Vi => "vi",
        }
    }

    /// The language whose id is `id`.
    pub fn from_id(id: &str) -> Option<UiLanguage> {
        UiLanguage::ALL.into_iter().find(|l| l.id() == id)
    }

    /// Its own name for itself, the same in every interface language.
    pub fn native_name(self) -> &'static str {
        match self {
            UiLanguage::En => "English",
            UiLanguage::Vi => "Tiếng Việt",
        }
    }
}

/// Where the terminal panel sits (D227).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalPosition {
    /// Under the editor, across the editor column.
    #[default]
    Bottom,
    /// Right of the editor, the editor's full height under the tab bar.
    Right,
}

// No Eq: the font settings are floats.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub tab_width: usize,
    pub insert_spaces: bool,
    pub theme: String,
    pub show_hidden: bool,
    pub show_ignored: bool,
    pub max_highlight_bytes: u64,
    pub scrollback: usize,
    /// Height of the terminal panel in percent of the screen, 10..=90 (M5).
    pub terminal_height_percent: u16,
    /// Where the terminal panel sits (T19).
    pub terminal_position: TerminalPosition,
    /// Width of the panel on the right in percent of the editor column, 10..=90 (T19).
    pub terminal_width_percent: u16,
    /// Without the kitty protocol, NUL (what ctrl+` sends) in a focused terminal goes to the
    /// program instead of giving the keys back to the editor (D214, D230).
    pub terminal_pass_nul: bool,
    /// A logged-in SSH session takes the whole window (FR-25, D320).
    pub ssh_fullscreen: bool,
    /// Inline blame of the cursor line (M7-4a).
    pub git_inline_blame: bool,
    /// The most recently installed vr-ide runs: the start, IDE: Reload and a notice follow a
    /// newer package or source install (D-WS2-25).
    pub prefer_newest_install: bool,
    /// Width of the AI panel in percent of the screen right of the explorer, 10..=90 (D7).
    pub ai_width_percent: u16,
    /// Switch a rate-limited AI session to another logged-in account and resume it.
    pub ai_auto_switch: bool,
    /// One line typed into the resumed session after an automatic switch, 1..=200 characters.
    pub ai_auto_switch_prompt: String,
    /// Clear a local claude session's context at a clean stop point and resume it with the
    /// hand-off line it wrote to `$VR_IDE_HANDOFF` (HU-0).
    pub ai_auto_clear: bool,
    /// At or under this percent of context left (claude's own indicator), an idle session is
    /// asked to write its hand-off; 0..=50, 0 never asks.
    pub ai_auto_clear_context_left: u8,
    /// A local claude session may read and edit every open local workspace root without a
    /// prompt (P4-6, D130); it may write only in the folder it was started in, in the roots the
    /// workspace lists at that moment and in vr-ide's state folder, never in vr-ide's config
    /// folder; reads are never refused (D-WS2-35, D-WS2-38).
    pub ai_edit_all_workspaces: bool,
    /// Font family of the window frontend; empty = the system monospace font. One line, at most
    /// 100 characters.
    pub font_family: String,
    /// Font size in points, 6..=72.
    pub font_size: f32,
    /// Line height as a multiple of the font size (1.2 at 11 pt: rows of about 18 px at scale
    /// 1), 1.0..=2.0.
    pub line_height: f32,
    /// Language of the interface text: "en" or "vi" (AC-19).
    pub language: UiLanguage,
    /// SSH workspaces: the helper's folder on the server and the helper download.
    pub remote: RemoteSettings,
    /// The ai-dev-team plugin source (P4-1).
    pub team: TeamSettings,
    /// Disk cleanup categories and age limits (02_plan-cleanup.md §3).
    pub cleanup: crate::cleanup::CleanupSettings,
    pub ai_tools: Vec<AiTool>,
}

/// The `[team]` table (02_plan-p4.md P4-1, D119-6). Missing keys take their defaults.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct TeamSettings {
    /// `https://` address without credentials, or an absolute local path ([`valid_plugin_repo`]).
    pub plugin_repo: String,
    /// The branch followed ([`valid_plugin_branch`]).
    pub plugin_branch: String,
    /// vr-ide's working clone for monitor proposals: empty = `<state>/team/work`, else an
    /// absolute path. A user-level key only, never read from a project file.
    pub plugin_work: String,
    /// Free GiB below which the janitor cleans the team's output even when the machine is
    /// busy or on battery (USER-14).
    pub disk_floor_gb: u64,
}

impl Default for TeamSettings {
    fn default() -> Self {
        TeamSettings {
            plugin_repo: DEFAULT_PLUGIN_REPO.to_string(),
            plugin_branch: DEFAULT_PLUGIN_BRANCH.to_string(),
            plugin_work: String::new(),
            disk_floor_gb: 20,
        }
    }
}

/// `team.plugin_repo` when the user sets none.
pub const DEFAULT_PLUGIN_REPO: &str = "https://github.com/mvanvu/ai-dev-team";
/// `team.plugin_branch` when the user sets none.
pub const DEFAULT_PLUGIN_BRANCH: &str = "master";

/// Whether `url` may be `team.plugin_repo`: `https://<host>/...` without `user@` credentials,
/// or an absolute path of plain components; no blank or control character. vr-git-write's
/// `PluginUrl::new` applies the same rule again before git runs.
pub fn valid_plugin_repo(url: &str) -> bool {
    if url.is_empty() || url.len() > 2048 || url.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return false;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let authority = rest.split('/').next().unwrap_or("");
        return !authority.is_empty() && !authority.contains('@') && !url.contains('\\');
    }
    valid_abs_path(url) && !url.contains(':')
}

/// Whether `name` may be `team.plugin_branch`: a plain branch name.
pub fn valid_plugin_branch(name: &str) -> bool {
    let ok_chars = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b));
    !(name.is_empty()
        || name.len() > 100
        || !ok_chars
        || name.starts_with(['-', '.', '/'])
        || name.ends_with(['.', '/'])
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("/."))
}

fn valid_abs_path(p: &str) -> bool {
    p.starts_with('/')
        && p.len() <= 4096
        && !p.bytes().any(|b| b < b' ' || b == 0x7f)
        && p[1..]
            .trim_end_matches('/')
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// The `[remote]` table (02_plan-remote.md, R28). Missing keys take their defaults.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct RemoteSettings {
    /// The helper's install folder on the server: `~/<folder>` or an absolute path, checked by
    /// [`valid_install_dir`] when the file is read (SEC-R1). vr-ide checks it again before it
    /// starts anything and never falls back to another folder.
    pub install_dir: String,
    /// An app without a local helper file may download the helper of its own version (D34).
    pub helper_download: bool,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        RemoteSettings {
            install_dir: DEFAULT_INSTALL_DIR.to_string(),
            helper_download: true,
        }
    }
}

/// `remote.install_dir` when the user sets none.
pub const DEFAULT_INSTALL_DIR: &str = "~/.vr-ide-server";

/// The message of a refused `remote.install_dir`: fixed, the value is never echoed.
pub const INSTALL_DIR_RULE: &str = "remote.install_dir must be ~/<folder> or an absolute path \
     made of letters, digits and . _ / - without an empty, . or .. part, outside /tmp, /var/tmp, \
     /dev/shm and /run/user";

/// Folders an install dir must not be in, nor be (D19).
const REFUSED_INSTALL_ROOTS: [&str; 4] = ["/tmp", "/var/tmp", "/dev/shm", "/run/user"];

/// Longest `remote.install_dir` accepted (the remote script arguments stop at 256 bytes).
const INSTALL_DIR_MAX: usize = 200;

/// Whether `dir` may be `remote.install_dir` (SEC-R1): `~/<rel>` or `/<abs>` of
/// `[A-Za-z0-9._/-]`, every part non-empty and neither `.` nor `..` (trailing `/` ignored), not
/// `/tmp`, `/var/tmp`, `/dev/shm`, `/run/user` or below them, at most [`INSTALL_DIR_MAX`] bytes.
/// vr-remote's `InstallDir::parse` (crates/vr-remote/src/ssh/scripts.rs) is the other copy of this
/// rule and applies it again before any spawn; the vr-ide test `remote_setting_tests` keeps both in
/// step (D98). The length cap here is the stricter one.
pub fn valid_install_dir(dir: &str) -> bool {
    let rest = if let Some(rel) = dir.strip_prefix("~/") {
        rel
    } else if let Some(abs) = dir.strip_prefix('/') {
        let full = format!("/{}", abs.trim_end_matches('/'));
        if REFUSED_INSTALL_ROOTS
            .iter()
            .any(|r| full == *r || full.starts_with(&format!("{r}/")))
        {
            return false;
        }
        abs
    } else {
        return false;
    };
    let rest = rest.trim_end_matches('/');
    dir.len() <= INSTALL_DIR_MAX
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        && rest
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

impl Default for Settings {
    fn default() -> Self {
        // The embedded file is fixed at compile time and covered by `settings_defaults_and_override`.
        toml::from_str(DEFAULT_SETTINGS).expect("built-in defaults/settings.toml is valid")
    }
}

impl Settings {
    /// Built-in defaults overridden by `user` (if it exists). Unknown keys, values of the wrong type
    /// and invalid TOML are reported and skipped; the default value stays for each of them.
    pub fn load(user: Option<&Path>) -> (Settings, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let mut merged: toml::Table =
            toml::from_str(DEFAULT_SETTINGS).expect("built-in defaults/settings.toml is valid");
        if let Some(path) = user
            && let Some(text) = read_user_file(path, &mut warnings)
        {
            match toml::from_str::<toml::Table>(&text) {
                Err(e) => warnings.push(ConfigWarning::Malformed {
                    file: path.to_owned(),
                    message: toml_error_message(&text, &e),
                }),
                Ok(user_table) => {
                    for (key, value) in user_table {
                        // Legacy key: ai_presets is read as ai_tools.
                        let key = if key == "ai_presets" {
                            "ai_tools".to_string()
                        } else {
                            key
                        };
                        if RETIRED_SETTINGS.contains(&key.as_str()) {
                            continue;
                        }
                        if !merged.contains_key(&key) {
                            warnings.push(ConfigWarning::UnknownSetting {
                                file: path.to_owned(),
                                key,
                            });
                            continue;
                        }
                        // The [remote] table is applied key by key: a bad or unknown sub-key
                        // warns and only that key keeps its default.
                        if key == "remote" || key == "team" || key == "cleanup" {
                            match value {
                                toml::Value::Table(sub) => {
                                    apply_table(&mut merged, &key, sub, path, &mut warnings)
                                }
                                other => {
                                    let mut candidate = merged.clone();
                                    candidate.insert(key.clone(), other);
                                    if let Err(message) = parse(candidate) {
                                        warnings.push(ConfigWarning::InvalidValue {
                                            file: path.to_owned(),
                                            key,
                                            message,
                                        });
                                    }
                                }
                            }
                            continue;
                        }
                        // Try each key alone so one bad value does not discard the others.
                        let mut candidate = merged.clone();
                        candidate.insert(key.clone(), value);
                        match parse(candidate.clone()) {
                            Ok(_) => merged = candidate,
                            Err(message) => warnings.push(ConfigWarning::InvalidValue {
                                file: path.to_owned(),
                                key,
                                message,
                            }),
                        }
                    }
                }
            }
        }
        let settings = parse(merged).unwrap_or_default();
        (settings, warnings)
    }

    /// The settings `/set` can change: every key of the built-in file with a single value
    /// (lists such as `ai_tools` are edited in the file), in file order.
    pub fn names() -> Vec<String> {
        // Read from the text, not a parsed table: the table does not keep the file's order.
        DEFAULT_SETTINGS
            .lines()
            .take_while(|l| !l.starts_with('['))
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = ").map(|(k, _)| k.trim().to_string()))
            .collect()
    }

    /// The value of setting `key` as TOML text (`4`, `true`, `"dark"`); `None` for an unknown
    /// key.
    pub fn value_text(&self, key: &str) -> Option<String> {
        if !Settings::names().iter().any(|n| n == key) {
            return None;
        }
        Some(self.table().get(key)?.to_string())
    }

    /// A copy with setting `key` set to `raw`, checked as when the file is loaded (type and
    /// range); `raw` is TOML (`4`, `true`) or, for a text setting, plain text too.
    pub fn with_value(&self, key: &str, raw: &str) -> Result<Settings, String> {
        let raw = raw.trim();
        if !Settings::names().iter().any(|n| n == key) {
            return Err(if key == "ai_tools" {
                "ai_tools is a list: change it in settings.toml (/config)".to_string()
            } else {
                format!("unknown setting {key}")
            });
        }
        if raw.is_empty() {
            return Err(format!("{key} needs a value"));
        }
        let mut table = self.table();
        let typed = toml::from_str::<toml::Table>(&format!("v = {raw}"))
            .ok()
            .and_then(|mut t| t.remove("v"));
        let value = match (table.get(key), typed) {
            (Some(toml::Value::String(_)), Some(v @ toml::Value::String(_))) => v,
            // Text settings take the word as typed: `/set theme dark`.
            (Some(toml::Value::String(_)), _) => toml::Value::String(raw.to_string()),
            (_, Some(v)) => v,
            (_, None) => return Err(format!("{key}: {raw} is not a valid value")),
        };
        table.insert(key.to_string(), value);
        parse(table).map_err(|e| {
            if e.contains(key) {
                e
            } else {
                format!("{key}: {e}")
            }
        })
    }

    /// Writes this value of setting `key` into the user file `path` (made, with its folder,
    /// when missing): the key's own top-level line is replaced, else a line is added before the
    /// first `[table]`. Every other line, comments included, stays as it was; a symlink is
    /// written through. A file that does not parse, or an edit that would not read back as
    /// this value, leaves the file untouched and is an error.
    pub fn save_value(&self, path: &Path, key: &str) -> Result<(), SaveError> {
        let value = self
            .value_text(key)
            .ok_or_else(|| SaveError::UnknownSetting(key.to_string()))?;
        let shown = path.display().to_string();
        // Write to the file a symlink names, so a link into a dotfiles folder stays a link.
        let target = link_target(path);
        let text = match std::fs::read_to_string(&target) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Err(SaveError::Io {
                    path: shown,
                    error: e.to_string(),
                });
            }
        };
        if let Err(e) = toml::from_str::<toml::Table>(&text) {
            return Err(SaveError::Broken {
                path: shown,
                detail: toml_error_message(&text, &e),
            });
        }
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let is_key_line = |l: &str| {
            l.trim_start()
                .strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        };
        let lines: Vec<&str> = text.lines().collect();
        let first_table = lines
            .iter()
            .position(|l| l.trim_start().starts_with('['))
            .unwrap_or(lines.len());
        let mut lines: Vec<String> = lines.into_iter().map(str::to_string).collect();
        match lines[..first_table].iter().position(|l| is_key_line(l)) {
            // The comment after the old value stays.
            Some(i) => lines[i] = format!("{key} = {value}{}", trailing_comment(&lines[i])),
            None => lines.insert(first_table, format!("{key} = {value}")),
        }
        let mut out = lines.join(eol);
        out.push_str(eol);
        let reads_back = toml::from_str::<toml::Table>(&out)
            .ok()
            .and_then(|t| t.get(key).map(toml::Value::to_string))
            .is_some_and(|v| v == value);
        if !reads_back {
            return Err(SaveError::CouldNotPlace {
                path: shown,
                key: key.to_string(),
            });
        }
        let mode = std::fs::metadata(&target).map(|m| m.permissions()).ok();
        crate::write_atomic(&target, out.as_bytes()).map_err(|e| SaveError::Io {
            path: shown,
            error: e.to_string(),
        })?;
        if let Some(mode) = mode {
            let _ = std::fs::set_permissions(&target, mode);
        }
        Ok(())
    }

    fn table(&self) -> toml::Table {
        match toml::Value::try_from(self) {
            Ok(toml::Value::Table(t)) => t,
            _ => toml::Table::new(),
        }
    }
}

/// Why `Settings::save_value` did not write. The program shows the reason in the interface
/// language, so the parts are kept apart; `Display` is the English text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    UnknownSetting(String),
    Io {
        path: String,
        error: String,
    },
    /// The user file does not parse; `detail` says where.
    Broken {
        path: String,
        detail: String,
    },
    /// The edit would not read back as the value.
    CouldNotPlace {
        path: String,
        key: String,
    },
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSetting(key) => write!(f, "unknown setting {key}"),
            Self::Io { path, error } => write!(f, "{path}: {error}"),
            Self::Broken { path, detail } => {
                write!(f, "{path} has an error ({detail}); fix it first")
            }
            Self::CouldNotPlace { path, key } => {
                write!(f, "{path}: could not place {key} in the file")
            }
        }
    }
}

impl std::error::Error for SaveError {}

/// The file a write to `path` must reach: what a symlink names (also one whose target does not
/// exist yet), so a link into a dotfiles folder stays a link.
fn link_target(path: &Path) -> std::path::PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    match std::fs::read_link(path) {
        Ok(to) if to.is_relative() => path.parent().map_or(to.clone(), |dir| dir.join(&to)),
        Ok(to) => to,
        Err(_) => path.to_owned(),
    }
}

/// The text of `line` after its value when that is a `# comment` (with the blanks before it).
fn trailing_comment(line: &str) -> &str {
    let Some(eq) = line.find('=') else { return "" };
    let value = line[eq + 1..].trim_start();
    let offset = line.len() - value.len();
    let end = match value.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let mut escaped = false;
            let mut end = value.len();
            for (i, c) in value.char_indices().skip(1) {
                if q == '"' && c == '\\' && !escaped {
                    escaped = true;
                    continue;
                }
                if c == q && !escaped {
                    end = i + 1;
                    break;
                }
                escaped = false;
            }
            end
        }
        _ => value.find('#').unwrap_or(value.len()),
    };
    let rest = &line[offset + end..];
    let comment_at = rest.find('#');
    match comment_at {
        Some(at) if rest[..at].trim().is_empty() => {
            let blanks = rest[..at].len();
            &rest[..blanks + rest[at..].len()]
        }
        _ => "",
    }
}

/// Applies the keys of a user `[remote]`, `[team]` or `[cleanup]` table one at a time onto
/// `merged`; the keys the built-in file has in that table are the known ones.
fn apply_table(
    merged: &mut toml::Table,
    table: &str,
    sub: toml::Table,
    file: &Path,
    warnings: &mut Vec<ConfigWarning>,
) {
    for (k, v) in sub {
        let full = format!("{table}.{k}");
        let known = matches!(merged.get(table), Some(toml::Value::Table(t)) if t.contains_key(&k));
        if !known {
            warnings.push(ConfigWarning::UnknownSetting {
                file: file.to_owned(),
                key: full,
            });
            continue;
        }
        let mut candidate = merged.clone();
        if let Some(toml::Value::Table(t)) = candidate.get_mut(table) {
            t.insert(k, v);
        }
        match parse(candidate.clone()) {
            Ok(_) => *merged = candidate,
            Err(message) => warnings.push(ConfigWarning::InvalidValue {
                file: file.to_owned(),
                key: full,
                message,
            }),
        }
    }
}

fn parse(table: toml::Table) -> Result<Settings, String> {
    let s: Settings = toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| e.message().to_owned())?;
    if s.tab_width == 0 || s.tab_width > 16 {
        return Err("tab_width must be between 1 and 16".into());
    }
    if !(10..=90).contains(&s.terminal_height_percent) {
        return Err("terminal_height_percent must be between 10 and 90".into());
    }
    if !(10..=90).contains(&s.terminal_width_percent) {
        return Err("terminal_width_percent must be between 10 and 90".into());
    }
    if !(10..=90).contains(&s.ai_width_percent) {
        return Err("ai_width_percent must be between 10 and 90".into());
    }
    let prompt = &s.ai_auto_switch_prompt;
    if prompt.is_empty() || prompt.chars().count() > 200 || prompt.chars().any(char::is_control) {
        return Err("ai_auto_switch_prompt must be one line of 1 to 200 characters".into());
    }
    if s.ai_auto_clear_context_left > 50 {
        return Err("ai_auto_clear_context_left must be between 0 and 50".into());
    }
    let family = &s.font_family;
    if family.chars().count() > 100 || family.chars().any(char::is_control) {
        return Err("font_family must be one line of at most 100 characters".into());
    }
    if !(6.0..=72.0).contains(&s.font_size) {
        return Err("font_size must be between 6 and 72".into());
    }
    if !(1.0..=2.0).contains(&s.line_height) {
        return Err("line_height must be between 1.0 and 2.0".into());
    }
    if !valid_install_dir(&s.remote.install_dir) {
        return Err(INSTALL_DIR_RULE.into());
    }
    if !valid_plugin_repo(&s.team.plugin_repo) {
        return Err(
            "team.plugin_repo must be an https:// address without credentials or an absolute \
             local path"
                .into(),
        );
    }
    if !valid_plugin_branch(&s.team.plugin_branch) {
        return Err("team.plugin_branch must be a plain branch name".into());
    }
    if !s.team.plugin_work.is_empty() && !valid_abs_path(&s.team.plugin_work) {
        return Err("team.plugin_work must be empty or an absolute path".into());
    }
    crate::cleanup::check(&s.cleanup, s.team.disk_floor_gb)?;
    for (i, t) in s.ai_tools.iter().enumerate() {
        if !valid_tool_name(&t.name) {
            return Err(format!(
                "ai tool {:?}: a name is 1 to 32 of A-Z a-z 0-9 . _ - (letter or digit first)",
                t.name
            ));
        }
        if t.command.trim().is_empty() {
            return Err(format!("ai tool {:?} has an empty command", t.name));
        }
        if s.ai_tools[..i].iter().any(|o| o.name == t.name) {
            return Err(format!("ai tool {:?} is listed twice", t.name));
        }
    }
    Ok(s)
}

/// A tool name as `ai_tools` and a saved session hold it: shown in tab labels and matched on
/// restore, so no spaces, control or direction characters (SEC-8).
pub fn valid_tool_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_single_value_keys_in_file_order() {
        let names = Settings::names();
        assert_eq!(names[0], "tab_width");
        assert!(names.contains(&"theme".to_string()));
        assert!(names.contains(&"terminal_pass_nul".to_string()));
        assert!(!names.contains(&"ai_tools".to_string()));
        assert!(names.contains(&"ai_width_percent".to_string()));
    }

    #[test]
    fn value_text_shows_toml() {
        let s = Settings::default();
        assert_eq!(s.value_text("tab_width").as_deref(), Some("4"));
        assert_eq!(s.value_text("insert_spaces").as_deref(), Some("true"));
        assert_eq!(s.value_text("theme").as_deref(), Some("\"synthwave\""));
        assert_eq!(s.value_text("nope"), None);
    }

    #[test]
    fn with_value_checks_name_type_and_range() {
        let s = Settings::default();
        assert_eq!(s.with_value("tab_width", "2").unwrap().tab_width, 2);
        assert!(
            !s.with_value("insert_spaces", "false")
                .unwrap()
                .insert_spaces
        );
        assert_eq!(s.with_value("theme", "dark").unwrap().theme, "dark");
        assert_eq!(s.with_value("theme", "\"light\"").unwrap().theme, "light");
        assert_eq!(
            s.with_value("nope", "1").unwrap_err(),
            "unknown setting nope"
        );
        assert!(s.with_value("tab_width", "abc").is_err());
        assert!(s.with_value("tab_width", "true").is_err());
        assert_eq!(
            s.with_value("tab_width", "0").unwrap_err(),
            "tab_width must be between 1 and 16"
        );
        assert!(s.with_value("insert_spaces", "yes").is_err());
        assert!(s.with_value("ai_tools", "[]").is_err());
        assert!(s.with_value("tab_width", "").is_err());
        // The original is untouched.
        assert_eq!(s, Settings::default());
    }
}

#[cfg(test)]
mod language_tests {
    use super::*;

    fn user(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        (d, p)
    }

    #[test]
    fn language_defaults_to_english_and_takes_vi() {
        assert_eq!(Settings::default().language, UiLanguage::En);
        let (_d, p) = user("language = \"vi\"\n");
        let (s, w) = Settings::load(Some(&p));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.language, UiLanguage::Vi);
        assert!(Settings::names().contains(&"language".to_string()));
        assert_eq!(
            Settings::default()
                .with_value("language", "vi")
                .unwrap()
                .language,
            UiLanguage::Vi
        );
    }

    #[test]
    fn an_unknown_language_is_a_warning_and_english_stays() {
        let (_d, p) = user("language = \"fr\"\ntab_width = 2\n");
        let (s, w) = Settings::load(Some(&p));
        assert_eq!(s.language, UiLanguage::En);
        assert_eq!(s.tab_width, 2, "the other keys still apply");
        assert!(
            matches!(&w[..], [ConfigWarning::InvalidValue { key, .. }] if key == "language"),
            "{w:?}"
        );
        assert!(Settings::default().with_value("language", "fr").is_err());
    }

    #[test]
    fn save_value_replaces_the_line_and_keeps_comments_and_tables() {
        let (_d, p) = user(
            "# my settings\ntab_width = 2\nlanguage = \"en\" # was en\n\n[[ai_tools]]\nname = \"x\"\ncommand = \"x\"\n",
        );
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "# my settings\ntab_width = 2\nlanguage = \"vi\" # was en\n\n[[ai_tools]]\nname = \"x\"\ncommand = \"x\"\n"
        );
        assert_eq!(Settings::load(Some(&p)).0.language, UiLanguage::Vi);
    }

    #[test]
    fn save_value_adds_the_key_before_the_first_table() {
        let (_d, p) = user(
            "# language = \"en\"\ntab_width = 2\n[[ai_tools]]\nname = \"x\"\ncommand = \"x\"\n",
        );
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "# language = \"en\"\ntab_width = 2\nlanguage = \"vi\"\n[[ai_tools]]\nname = \"x\"\ncommand = \"x\"\n"
        );
        let (loaded, w) = Settings::load(Some(&p));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(loaded.language, UiLanguage::Vi);
        assert_eq!(loaded.ai_tools.len(), 1, "the table keeps its entry");
    }

    #[test]
    fn save_value_makes_a_missing_file_and_its_folder() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("cfg").join("settings.toml");
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "language = \"vi\"\n");
    }

    #[test]
    fn save_value_refuses_a_broken_file_and_leaves_it_alone() {
        let (_d, p) = user("tab_width = = 2\n");
        let s = Settings::default().with_value("language", "vi").unwrap();
        let e = s.save_value(&p, "language").unwrap_err();
        assert!(e.to_string().contains("settings.toml"), "{e}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "tab_width = = 2\n");
        assert!(s.save_value(&p, "nope").is_err());
    }

    #[test]
    fn save_value_keeps_crlf_line_breaks() {
        let (_d, p) = user("tab_width = 2\r\nlanguage = \"en\"\r\n");
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "tab_width = 2\r\nlanguage = \"vi\"\r\n"
        );
        let (_d, p) = user("tab_width = 2\r\n[x]\r\n");
        s.save_value(&p, "language").unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "tab_width = 2\r\nlanguage = \"vi\"\r\n[x]\r\n"
        );
    }

    #[test]
    fn save_value_keeps_a_comment_after_a_value_with_a_hash() {
        let (_d, p) = user("language = \"en\"#tight\n");
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "language = \"vi\"#tight\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_value_writes_through_a_dangling_symlink() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("dotfiles").join("settings.toml");
        std::fs::create_dir(d.path().join("dotfiles")).unwrap();
        let link = d.path().join("settings.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&link, "language").unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "language = \"vi\"\n"
        );
        // A relative link resolves against the link's own folder.
        let rel = d.path().join("rel.toml");
        std::os::unix::fs::symlink("dotfiles/rel-target.toml", &rel).unwrap();
        s.save_value(&rel, "language").unwrap();
        assert!(d.path().join("dotfiles/rel-target.toml").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn save_value_writes_through_a_symlink() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("dotfiles-settings.toml");
        std::fs::write(&real, "tab_width = 2\n").unwrap();
        let link = d.path().join("settings.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&link, "language").unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "tab_width = 2\nlanguage = \"vi\"\n"
        );
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;

    fn user(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        (d, p)
    }

    #[test]
    fn remote_defaults_are_the_home_folder_and_download_on() {
        let s = Settings::default();
        assert_eq!(s.remote.install_dir, "~/.vr-ide-server");
        assert_eq!(s.remote.install_dir, DEFAULT_INSTALL_DIR);
        assert!(s.remote.helper_download);
        // A table, not a `/set` name: `/set` changes single top-level values only.
        assert!(!Settings::names().iter().any(|n| n.starts_with("remote")));
    }

    #[test]
    fn remote_user_table_sets_one_key_and_keeps_the_other() {
        let (_d, p) = user("[remote]\nhelper_download = false\n");
        let (s, w) = Settings::load(Some(&p));
        assert!(w.is_empty(), "{w:?}");
        assert!(!s.remote.helper_download);
        assert_eq!(s.remote.install_dir, DEFAULT_INSTALL_DIR);
        let (_d, p) = user("[remote]\ninstall_dir = \"/srv/me/vr\"\n");
        let (s, w) = Settings::load(Some(&p));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.remote.install_dir, "/srv/me/vr");
        assert!(s.remote.helper_download);
    }

    /// SEC-R1 (setting): a refused folder is a warning with the fixed rule (the value is not
    /// echoed) and the default stays; nothing under /tmp is ever taken.
    #[test]
    fn remote_install_dir_refused_values_keep_the_default() {
        for bad in [
            "/tmp/x",
            "/tmp",
            "/var/tmp/v",
            "/dev/shm/v",
            "/run/user/1/x",
            "/run/user",
            "/tmp/",
            "//tmp/x",
            "/opt/../tmp/x",
            "~/a/../b",
            "~/a;b",
            "~/a b",
            "~/",
            "~",
            "relative/dir",
            "~/./x",
            "~/a//b",
            "~/$HOME",
            "~/$(id)",
            "~/`id`",
            "~/a\nb",
            "~/a\0b",
            "~root/x",
            "~/\u{ff0f}x",
            "/run/user/",
            "~/ä",
            "",
        ] {
            assert!(!valid_install_dir(bad), "{bad:?} must be refused");
            let text = format!("[remote]\ninstall_dir = {}\n", toml::Value::from(bad));
            let (_d, p) = user(&text);
            let (s, w) = Settings::load(Some(&p));
            assert_eq!(s.remote.install_dir, DEFAULT_INSTALL_DIR, "{bad:?}");
            match w.as_slice() {
                [ConfigWarning::InvalidValue { key, message, .. }] => {
                    assert_eq!(key, "remote.install_dir");
                    assert_eq!(message, INSTALL_DIR_RULE);
                }
                other => panic!("{bad:?}: {other:?}"),
            }
        }
        let long = format!("~/{}", "a".repeat(INSTALL_DIR_MAX));
        assert!(!valid_install_dir(&long));
        assert!(valid_install_dir(&format!(
            "~/{}",
            "a".repeat(INSTALL_DIR_MAX - 2)
        )));
    }

    #[test]
    fn remote_install_dir_accepted_values() {
        for good in [
            "~/.vr-ide-server",
            "~/tools/vr",
            "~/tools/vr/",
            "/opt/vr-ide",
            "/srv/u_1/vr.d",
            "/tmpx/vr",
            "/run/users/vr",
        ] {
            assert!(valid_install_dir(good), "{good:?} must be accepted");
        }
    }

    #[test]
    fn remote_unknown_key_in_the_table_is_refused() {
        let (_d, p) = user("[remote]\ninstal_dir = \"~/x\"\n");
        let (s, w) = Settings::load(Some(&p));
        assert_eq!(s.remote, RemoteSettings::default());
        assert_eq!(w.len(), 1, "{w:?}");
    }
}

#[cfg(test)]
mod remote_keys_tests {
    use super::*;

    fn load(text: &str) -> (Settings, Vec<ConfigWarning>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        Settings::load(Some(&p))
    }

    #[test]
    fn bad_install_dir_does_not_undo_a_valid_helper_download() {
        let (s, w) = load("[remote]\ninstall_dir = \"/tmp/x\"\nhelper_download = false\n");
        assert!(!s.remote.helper_download);
        assert_eq!(s.remote.install_dir, DEFAULT_INSTALL_DIR);
        assert_eq!(w.len(), 1, "{w:?}");
    }

    #[test]
    fn unknown_sibling_key_does_not_lose_a_valid_install_dir() {
        let (s, w) =
            load("[remote]\ninstal = 1\ninstall_dir = \"/srv/me/vr\"\nhelper_download = false\n");
        assert_eq!(s.remote.install_dir, "/srv/me/vr");
        assert!(!s.remote.helper_download);
        assert!(
            matches!(&w[..], [ConfigWarning::UnknownSetting { key, .. }] if key == "remote.instal"),
            "{w:?}"
        );
    }

    #[test]
    fn wrong_type_in_one_key_keeps_the_other() {
        let (s, w) = load("[remote]\nhelper_download = \"no\"\ninstall_dir = \"/srv/me/vr\"\n");
        assert!(s.remote.helper_download);
        assert_eq!(s.remote.install_dir, "/srv/me/vr");
        assert_eq!(w.len(), 1, "{w:?}");
    }

    #[test]
    fn remote_that_is_not_a_table_warns_and_keeps_defaults() {
        let (s, w) = load("remote = 3\n");
        assert_eq!(s.remote, RemoteSettings::default());
        assert_eq!(w.len(), 1, "{w:?}");
    }
}

#[cfg(test)]
mod team_tests {
    use super::*;

    fn load(text: &str) -> (Settings, Vec<ConfigWarning>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        Settings::load(Some(&p))
    }

    #[test]
    fn team_defaults_follow_master_of_the_github_repo() {
        let s = Settings::default();
        assert_eq!(s.team.plugin_repo, "https://github.com/mvanvu/ai-dev-team");
        assert_eq!(s.team.plugin_branch, "master");
        assert_eq!(s.team.plugin_work, "");
        assert_eq!(s.team, TeamSettings::default());
        // A table: not offered by /set.
        assert!(!Settings::names().iter().any(|n| n.starts_with("plugin")));
    }

    #[test]
    fn team_keys_are_read_one_by_one() {
        let (s, w) = load(
            "[team]\nplugin_repo = \"/home/me/ai-dev-team\"\nplugin_branch = \"dev\"\n\
             plugin_work = \"/home/me/work\"\n",
        );
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.team.plugin_repo, "/home/me/ai-dev-team");
        assert_eq!(s.team.plugin_branch, "dev");
        assert_eq!(s.team.plugin_work, "/home/me/work");
        let (s, w) = load("[team]\nplugin_repo = \"ssh://git@x/y\"\nplugin_branch = \"dev\"\n");
        assert_eq!(s.team.plugin_repo, DEFAULT_PLUGIN_REPO);
        assert_eq!(s.team.plugin_branch, "dev");
        assert!(
            matches!(&w[..], [ConfigWarning::InvalidValue { key, .. }] if key == "team.plugin_repo"),
            "{w:?}"
        );
        let (_, w) = load("[team]\nplugin_rep = \"x\"\n");
        assert!(
            matches!(&w[..], [ConfigWarning::UnknownSetting { key, .. }] if key == "team.plugin_rep"),
            "{w:?}"
        );
    }

    #[test]
    fn plugin_repo_branch_and_work_rules() {
        for good in [
            "https://github.com/mvanvu/ai-dev-team",
            "https://example.org/x.git",
            "/srv/ai-dev-team",
        ] {
            assert!(valid_plugin_repo(good), "{good}");
        }
        for bad in [
            "",
            "http://github.com/x",
            "git@github.com:x/y",
            "file:///srv/x",
            "https://u:p@github.com/x",
            "https://",
            "relative",
            "/srv/../x",
            "/srv/a b",
        ] {
            assert!(!valid_plugin_repo(bad), "{bad}");
        }
        for good in ["main", "release/v1", "dev-2"] {
            assert!(valid_plugin_branch(good), "{good}");
        }
        for bad in ["", "-x", "a..b", "a.lock", "/a", "a b"] {
            assert!(!valid_plugin_branch(bad), "{bad}");
        }
        let (s, w) = load("[team]\nplugin_work = \"rel/work\"\n");
        assert_eq!(s.team.plugin_work, "");
        assert_eq!(w.len(), 1, "{w:?}");
    }
}
