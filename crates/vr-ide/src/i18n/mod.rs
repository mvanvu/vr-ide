//! The interface text catalog (AC-19, D55): every user-visible string a migrated call site shows
//! is looked up by a stable key (`area.name`) in the catalog of the language in use.
//!
//! - `en.toml` is the source text and the fallback: a key missing in another language shows in
//!   English, and a key missing everywhere shows as the key itself (never a panic). The
//!   `i18n_tests` source scan fails when a call site names a key `en.toml` lacks.
//! - `vi.toml` is Vietnamese; `i18n_tests::vi_missing_keys_report` lists what it lacks.
//! - Key names, file paths, key chords and program output are never put in the catalog.
//!
//! Call sites with an `App` use [`App::t`](crate::app::App::t) / [`App::tf`]; others take the
//! language as an argument and call [`t`] / [`tf`]. Keys are always string literals, so the
//! source scan can see them. The language in use is `settings.language`: read at start, on a
//! settings reload, by `/set language` and by `/lang en|vi`; every frame reads it again, so a
//! change shows at once.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::sync::OnceLock;

pub use vr_config::UiLanguage as Lang;

const EN_TOML: &str = include_str!("en.toml");
const VI_TOML: &str = include_str!("vi.toml");

/// The files of the saved-SSH feature, one set per language, loaded after the main file. A key in
/// two files of one language is a load error (it would silently override).
const EN_SSH: [&str; 6] = [
    include_str!("ssh/en_explorer.toml"),
    include_str!("ssh/en_form.toml"),
    include_str!("ssh/en_dialogs.toml"),
    include_str!("ssh/en_tab.toml"),
    include_str!("ssh/en_session.toml"),
    include_str!("ssh/en_attempt.toml"),
];
const VI_SSH: [&str; 6] = [
    include_str!("ssh/vi_explorer.toml"),
    include_str!("ssh/vi_form.toml"),
    include_str!("ssh/vi_dialogs.toml"),
    include_str!("ssh/vi_tab.toml"),
    include_str!("ssh/vi_session.toml"),
    include_str!("ssh/vi_attempt.toml"),
];

/// One language's text by key (`[area]` tables flattened to `area.name`).
#[derive(Debug, Default)]
pub struct Catalog {
    text: HashMap<String, String>,
}

impl Catalog {
    /// Reads a catalog file: tables of text values, any depth.
    pub fn parse(toml_text: &str) -> Result<Catalog, String> {
        let table: toml::Table = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        let mut text = HashMap::new();
        flatten("", &table, &mut text)?;
        Ok(Catalog { text })
    }

    /// Reads several files as one catalog; a key defined in two of them is an error.
    pub fn parse_all(files: &[&str]) -> Result<Catalog, String> {
        let mut text = HashMap::new();
        for file in files {
            let one = Catalog::parse(file)?;
            for (k, v) in one.text {
                if text.insert(k.clone(), v).is_some() {
                    return Err(format!("{k}: defined in two catalog files"));
                }
            }
        }
        Ok(Catalog { text })
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.text.get(key).map(String::as_str)
    }
}

fn flatten(
    prefix: &str,
    table: &toml::Table,
    out: &mut HashMap<String, String>,
) -> Result<(), String> {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            toml::Value::String(s) => {
                if out.insert(key.clone(), s.clone()).is_some() {
                    return Err(format!("{key}: defined twice"));
                }
            }
            toml::Value::Table(t) => flatten(&key, t, out)?,
            other => return Err(format!("{key}: {} is not text", other.type_str())),
        }
    }
    Ok(())
}

fn catalog(lang: Lang) -> &'static Catalog {
    static EN: OnceLock<Catalog> = OnceLock::new();
    static VI: OnceLock<Catalog> = OnceLock::new();
    // The files are compiled in and parsed by `i18n_tests`; a broken one fails every test.
    let (cell, main, ssh) = match lang {
        Lang::En => (&EN, EN_TOML, &EN_SSH),
        Lang::Vi => (&VI, VI_TOML, &VI_SSH),
    };
    cell.get_or_init(|| {
        let files: Vec<&str> = std::iter::once(main).chain(ssh.iter().copied()).collect();
        Catalog::parse_all(&files).expect("built-in i18n catalog is valid")
    })
}

/// `key` in `primary`, else in `english`, else the key itself (a visible, harmless miss).
pub fn lookup<'a>(primary: Option<&'a Catalog>, english: &'a Catalog, key: &'a str) -> &'a str {
    primary
        .and_then(|c| c.get(key))
        .or_else(|| english.get(key))
        .unwrap_or(key)
}

/// The text of `key` in `lang` (English when `lang` has none). Keys are literals, so a key no
/// catalog has can show as itself.
pub fn t(lang: Lang, key: &'static str) -> &'static str {
    let primary = (lang != Lang::En).then(|| catalog(lang));
    lookup(primary, catalog(Lang::En), key)
}

/// The palette title of command `name` in `lang`: the `cmd.<name>` entry of that language, else
/// `english` (the title in the command table). The key is built from the name, so the source scan
/// does not see it; `i18n_tests` checks that every registered command has an entry.
pub fn command_title(lang: Lang, name: &str, english: &'static str) -> &'static str {
    if lang == Lang::En {
        return english;
    }
    catalog(lang).get(&format!("cmd.{name}")).unwrap_or(english)
}

/// `text` with each `{name}` of `args` replaced; other braces stay as they are.
pub fn fill(text: &str, args: &[(&str, &dyn Display)]) -> String {
    // One pass: a value that itself holds `{name}` (a file name) is not filled again.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let arg = after
            .find('}')
            .and_then(|close| Some((close, args.iter().find(|(n, _)| *n == &after[..close])?)));
        match arg {
            Some((close, (_, value))) => {
                out.push_str(&value.to_string());
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The description of slash command `name` in `lang`: its `slash.<name>` entry, else `english`.
pub fn slash_description(lang: Lang, name: &str, english: &'static str) -> &'static str {
    if lang == Lang::En {
        return english;
    }
    catalog(lang)
        .get(&format!("slash.{name}"))
        .unwrap_or(english)
}

/// A configuration warning as shown in `lang`; the warning's own `Display` stays English for logs.
pub fn config_warning(lang: Lang, w: &vr_config::ConfigWarning) -> String {
    use vr_config::ConfigWarning as W;
    match w {
        W::Io { file, message } => crate::i18n::tf(
            lang,
            "cfgw.io",
            &[("file", &file.display()), ("message", message)],
        ),
        W::Malformed { file, message } => crate::i18n::tf(
            lang,
            "cfgw.malformed",
            &[("file", &file.display()), ("message", message)],
        ),
        W::UnknownContext { file, name } => crate::i18n::tf(
            lang,
            "cfgw.unknown_context",
            &[("file", &file.display()), ("name", name)],
        ),
        W::InvalidKey { file, key, reason } => crate::i18n::tf(
            lang,
            "cfgw.invalid_key",
            &[
                ("file", &file.display()),
                ("key", &format!("{key:?}")),
                ("reason", reason),
            ],
        ),
        W::InvalidValue { file, key, message } => crate::i18n::tf(
            lang,
            "cfgw.invalid_value",
            &[
                ("file", &file.display()),
                ("key", key),
                ("message", message),
            ],
        ),
        W::UnknownSetting { file, key } => crate::i18n::tf(
            lang,
            "cfgw.unknown_setting",
            &[("file", &file.display()), ("key", &format!("{key:?}"))],
        ),
        W::DuplicateKey {
            file,
            context,
            first,
            second,
        } => crate::i18n::tf(
            lang,
            "cfgw.duplicate_key",
            &[
                ("file", &file.display()),
                ("context", context),
                ("first", &format!("{first:?}")),
                ("second", &format!("{second:?}")),
            ],
        ),
        W::UnknownCommand {
            context,
            key,
            command,
        } => crate::i18n::tf(
            lang,
            "cfgw.unknown_command",
            &[
                ("context", context),
                ("key", key),
                ("command", &format!("{command:?}")),
            ],
        ),
    }
}

/// A document error as shown: the file-state errors in `lang`, an OS error as the system words it.
pub fn doc_error(lang: Lang, e: &vr_core::DocError) -> String {
    use vr_core::DocError;
    match e {
        DocError::Io(e) => e.to_string(),
        DocError::Binary => crate::i18n::t(lang, "doc.binary").into(),
        DocError::PermissionDenied(p) => {
            crate::i18n::tf(lang, "doc.permission_denied", &[("path", &p.display())])
        }
        DocError::NotUtf8ReadOnly => crate::i18n::t(lang, "doc.not_utf8").into(),
        DocError::ChangedOnDisk => crate::i18n::t(lang, "doc.changed").into(),
        DocError::NoPath => crate::i18n::t(lang, "doc.no_path").into(),
        DocError::NotLocal => crate::i18n::t(lang, "doc.not_local").into(),
    }
}

/// A sort key for a title: lowercase, with the Vietnamese accents and the stroke of đ removed,
/// so "Đóng" sorts among the D's as a reader of that language expects (a plain byte order puts
/// every accented first letter after Z). Other characters keep their lowercase form.
pub fn sort_key(title: &str) -> String {
    const FROM: &str = "àáảãạăằắẳẵặâầấẩẫậèéẻẽẹêềếểễệìíỉĩịòóỏõọôồốổỗộơờớởỡợùúủũụưừứửữựỳýỷỹỵđ";
    const TO: &str = "aaaaaaaaaaaaaaaaaeeeeeeeeeeeiiiiiooooooooooooooooouuuuuuuuuuuyyyyyd";
    let map: Vec<(char, char)> = FROM.chars().zip(TO.chars()).collect();
    title
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| map.iter().find(|(f, _)| *f == c).map_or(c, |&(_, t)| t))
        .collect()
}

/// `one` for a count of 1, else `other`; the caller builds both with literal keys, so the source
/// scan sees each key (the languages without plural forms hold the same text twice).
pub fn pick(n: usize, one: String, other: String) -> String {
    if n == 1 { one } else { other }
}

/// The text of `key` in `lang` with its `{name}` placeholders filled from `args`.
pub fn tf(lang: Lang, key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    fill(t(lang, key), args)
}

/// The `{name}` placeholders of `text`.
pub fn placeholders(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        rest = &rest[open + 1..];
        if let Some(close) = rest.find('}') {
            let name = &rest[..close];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.insert(name.to_string());
            }
            rest = &rest[close + 1..];
        }
    }
    out
}

/// Every key `lang`'s own catalog holds, sorted.
pub fn keys(lang: Lang) -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = catalog(lang).text.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

/// The English keys `lang` has no text for (shown in English), sorted.
pub fn missing(lang: Lang) -> Vec<&'static str> {
    let own = catalog(lang);
    keys(Lang::En)
        .into_iter()
        .filter(|k| own.get(k).is_none())
        .collect()
}
