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
                out.insert(key, s.clone());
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
    let (cell, text) = match lang {
        Lang::En => (&EN, EN_TOML),
        Lang::Vi => (&VI, VI_TOML),
    };
    cell.get_or_init(|| Catalog::parse(text).expect("built-in i18n catalog is valid"))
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

/// The text of `key` in `lang` with its `{name}` placeholders filled from `args`.
pub fn tf(lang: Lang, key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    fill(t(lang, key), args) // i18n-scan: forwards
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
