//! Editor settings: built-in `defaults/settings.toml` overridden key by key by the user file.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{ConfigWarning, read_user_file, toml_error_message};

/// The built-in `settings.toml` text.
pub const DEFAULT_SETTINGS: &str = include_str!("../defaults/settings.toml");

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

/// How the explorer draws the icon before a file name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExplorerIcons {
    /// A file-type glyph in the window, a coloured dot in the terminal.
    #[default]
    Auto,
    /// A file-type glyph everywhere (the terminal font needs the Nerd Font symbols).
    Glyphs,
    /// A coloured dot everywhere.
    Dots,
}

// No Eq: the font settings are floats.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub tab_width: usize,
    pub insert_spaces: bool,
    pub show_hidden: bool,
    pub show_ignored: bool,
    /// A chain of folders that each hold only the next one is one explorer row `a/b/c`, like
    /// VS Code's `explorer.compactFolders`.
    pub explorer_compact_folders: bool,
    /// The explorer reveals and selects the active file, like VS Code's `explorer.autoReveal`.
    pub explorer_auto_reveal: bool,
    /// Icon before a file name in the explorer: "auto", "glyphs" or "dots".
    pub explorer_icons: ExplorerIcons,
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
    /// Inline blame of the cursor line (M7-4a).
    pub git_inline_blame: bool,
    /// The most recently installed vr-ide runs: the start, IDE: Reload and a notice follow a
    /// newer package or source install (D-WS2-25).
    pub prefer_newest_install: bool,
    /// Font family of the window frontend; empty = the built-in JetBrains Mono. One line, at most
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
    /// The agent terminal tab.
    pub agent: AgentSettings,
}

/// The `[agent]` table: the command the agent terminal tab runs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentSettings {
    /// Run through the user's shell in the workspace folder; its first word names the tab.
    pub command: String,
}

impl Default for AgentSettings {
    fn default() -> Self {
        AgentSettings {
            command: "claude".to_string(),
        }
    }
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
                        if !merged.contains_key(&key) {
                            warnings.push(ConfigWarning::UnknownSetting {
                                file: path.to_owned(),
                                key,
                            });
                            continue;
                        }
                        // The [remote] table is applied key by key: a bad or unknown sub-key
                        // warns and only that key keeps its default.
                        if key == "remote" || key == "agent" {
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
    /// (tables such as `[remote]` are edited in the file), in file order.
    pub fn names() -> Vec<String> {
        // Read from the text, not a parsed table: the table does not keep the file's order.
        DEFAULT_SETTINGS
            .lines()
            .take_while(|l| !l.starts_with('['))
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = ").map(|(k, _)| k.trim().to_string()))
            .collect()
    }

    /// The value of setting `key` as TOML text (`4`, `true`, `"vi"`); `None` for an unknown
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
            return Err(format!("unknown setting {key}"));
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
            // Text settings take the word as typed: `/set language vi`.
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

/// Applies the keys of a user `[remote]` table one at a time onto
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
    let command = s.agent.command.trim();
    if command.is_empty() || command.chars().count() > 200 || command.chars().any(char::is_control)
    {
        return Err("agent.command must be one line of 1 to 200 characters".into());
    }
    if !valid_install_dir(&s.remote.install_dir) {
        return Err(INSTALL_DIR_RULE.into());
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_single_value_keys_in_file_order() {
        let names = Settings::names();
        assert_eq!(names[0], "tab_width");
        assert!(names.contains(&"terminal_pass_nul".to_string()));
        assert!(!names.contains(&"remote".to_string()));
    }

    #[test]
    fn explorer_compact_folders_and_auto_reveal_default_on_like_vs_code() {
        let s = Settings::default();
        assert!(s.explorer_compact_folders);
        assert!(s.explorer_auto_reveal);
        let names = Settings::names();
        assert!(names.contains(&"explorer_compact_folders".to_string()));
        assert!(names.contains(&"explorer_auto_reveal".to_string()));
        let off = s.with_value("explorer_auto_reveal", "false").unwrap();
        assert!(!off.explorer_auto_reveal);
        assert!(
            !s.with_value("explorer_compact_folders", "false")
                .unwrap()
                .explorer_compact_folders
        );
    }

    #[test]
    fn explorer_icons_default_to_auto_and_take_three_words() {
        let s = Settings::default();
        assert_eq!(s.explorer_icons, ExplorerIcons::Auto);
        assert!(Settings::names().contains(&"explorer_icons".to_string()));
        for (word, want) in [
            ("glyphs", ExplorerIcons::Glyphs),
            ("dots", ExplorerIcons::Dots),
            ("auto", ExplorerIcons::Auto),
        ] {
            assert_eq!(
                s.with_value("explorer_icons", word).unwrap().explorer_icons,
                want
            );
        }
        assert!(s.with_value("explorer_icons", "fancy").is_err());
    }

    #[test]
    fn value_text_shows_toml() {
        let s = Settings::default();
        assert_eq!(s.value_text("tab_width").as_deref(), Some("4"));
        assert_eq!(s.value_text("insert_spaces").as_deref(), Some("true"));
        assert_eq!(s.value_text("show_hidden").as_deref(), Some("true"));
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
        assert!(!s.with_value("show_hidden", "false").unwrap().show_hidden);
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
            "# my settings\ntab_width = 2\nlanguage = \"en\" # was en\n\n[remote]\nhelper_download = false\n",
        );
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "# my settings\ntab_width = 2\nlanguage = \"vi\" # was en\n\n[remote]\nhelper_download = false\n"
        );
        assert_eq!(Settings::load(Some(&p)).0.language, UiLanguage::Vi);
    }

    #[test]
    fn save_value_adds_the_key_before_the_first_table() {
        let (_d, p) =
            user("# language = \"en\"\ntab_width = 2\n[remote]\nhelper_download = false\n");
        let s = Settings::default().with_value("language", "vi").unwrap();
        s.save_value(&p, "language").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "# language = \"en\"\ntab_width = 2\nlanguage = \"vi\"\n[remote]\nhelper_download = false\n"
        );
        let (loaded, w) = Settings::load(Some(&p));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(loaded.language, UiLanguage::Vi);
        assert!(!loaded.remote.helper_download, "the table keeps its entry");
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
mod agent_tests {
    use super::*;

    fn load(text: &str) -> (Settings, Vec<ConfigWarning>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        Settings::load(Some(&p))
    }

    #[test]
    fn agent_command_defaults_to_claude() {
        assert_eq!(Settings::default().agent.command, "claude");
        assert_eq!(AgentSettings::default().command, "claude");
        assert!(!Settings::names().iter().any(|n| n.starts_with("agent")));
    }

    #[test]
    fn agent_command_is_read_from_the_user_table() {
        let (s, w) = load("[agent]\ncommand = \"claude --resume\"\n");
        assert_eq!(s.agent.command, "claude --resume");
        assert!(w.is_empty(), "{w:?}");
    }

    #[test]
    fn agent_command_refuses_empty_and_multi_line_values() {
        for bad in ["", "   ", "a\nb"] {
            let text = format!("[agent]\ncommand = {}\n", toml::Value::from(bad));
            let (s, w) = load(&text);
            assert_eq!(s.agent.command, "claude", "{bad:?}");
            assert!(
                matches!(&w[..], [ConfigWarning::InvalidValue { key, .. }] if key == "agent.command"),
                "{w:?}"
            );
        }
    }

    #[test]
    fn agent_unknown_key_warns() {
        let (s, w) = load("[agent]\ncmd = \"x\"\n");
        assert_eq!(s.agent, AgentSettings::default());
        assert!(
            matches!(&w[..], [ConfigWarning::UnknownSetting { key, .. }] if key == "agent.cmd"),
            "{w:?}"
        );
    }
}

#[cfg(test)]
mod agent_limit_tests {
    use super::*;

    fn load(command: &str) -> (Settings, Vec<ConfigWarning>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, format!("[agent]\ncommand = \"{command}\"\n")).unwrap();
        Settings::load(Some(&p))
    }

    #[test]
    fn agent_command_of_200_characters_is_accepted_and_201_refused() {
        let ok = "a".repeat(200);
        let (s, w) = load(&ok);
        assert_eq!(s.agent.command, ok);
        assert!(w.is_empty(), "{w:?}");
        let (s, w) = load(&"a".repeat(201));
        assert_eq!(s.agent.command, "claude");
        assert!(
            matches!(&w[..], [ConfigWarning::InvalidValue { key, .. }] if key == "agent.command"),
            "{w:?}"
        );
    }
}
