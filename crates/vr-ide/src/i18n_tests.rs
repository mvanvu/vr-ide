//! I1 (AC-19, D55): the string catalog. Every key a call site names has an English entry (the
//! source and the fallback); a key missing in another language is reported and shown in
//! English, never a failure; translations keep their placeholders.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::i18n::{self, Lang};

/// The catalog keys named in Rust source `src`: the first argument of `.t(` / `.tf(` (an
/// `App` method) and the second of `i18n::t(` / `i18n::tf(`. A key that is not a string literal
/// is an error: the test could not see it.
fn call_site_keys(src: &str) -> Result<Vec<String>, String> {
    let mut keys = Vec::new();
    for (n, line) in src.lines().enumerate() {
        // A forwarding helper (`App::t`) marks its line; its key comes from its caller.
        if line.trim_start().starts_with("//") || line.contains("// i18n-scan: forwards") {
            continue;
        }
        for (pattern, skip_args) in [(".t(", 0), (".tf(", 0), ("i18n::t(", 1), ("i18n::tf(", 1)] {
            let mut rest = line;
            while let Some(at) = rest.find(pattern) {
                let mut args = &rest[at + pattern.len()..];
                rest = args;
                for _ in 0..skip_args {
                    match args.find(',') {
                        Some(c) => args = &args[c + 1..],
                        None => return Err(format!("line {}: {}", n + 1, line.trim())),
                    }
                }
                let args = args.trim_start();
                let Some(body) = args.strip_prefix('"') else {
                    return Err(format!(
                        "line {}: the key is not a string literal: {}",
                        n + 1,
                        line.trim()
                    ));
                };
                let Some(end) = body.find('"') else {
                    return Err(format!("line {}: {}", n + 1, line.trim()));
                };
                keys.push(body[..end].to_string());
            }
        }
    }
    Ok(keys)
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every (file, key) the crate's source names, this file left out.
fn crate_keys() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        if f.ends_with("i18n_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        let name = f.strip_prefix(&src).unwrap().display().to_string();
        match call_site_keys(&text) {
            Ok(keys) => out.extend(keys.into_iter().map(|k| (name.clone(), k))),
            Err(e) => panic!("{name}: {e}"),
        }
    }
    out
}

#[test]
fn the_scanner_finds_literal_keys_and_refuses_others() {
    let src = r#"
        let a = app.t("welcome.start");
        let b = self.tf("status.position", &[("line", &1)]);
        // app.t("commented.out")
        let c = i18n::t(lang, "palette.title_commands"); let d = i18n::tf(app.lang(), "x.y", &[]);
    "#;
    assert_eq!(
        call_site_keys(src).unwrap(),
        [
            "welcome.start",
            "status.position",
            "palette.title_commands",
            "x.y"
        ]
    );
    assert!(call_site_keys("app.t(key)").is_err());
    assert!(call_site_keys("i18n::t(lang, format!(\"a.{b}\"))").is_err());
}

/// The missing-string test: a migrated call site whose key has no English entry fails here.
#[test]
fn every_key_a_call_site_names_has_an_english_entry() {
    let found = crate_keys();
    // The I1 slice alone names more than this; fewer means the scanner lost its way.
    assert!(found.len() >= 40, "only {} call sites found", found.len());
    let english: BTreeSet<&str> = i18n::keys(Lang::En).into_iter().collect();
    let missing: Vec<String> = found
        .iter()
        .filter(|(_, k)| !english.contains(k.as_str()))
        .map(|(f, k)| format!("{f}: {k}"))
        .collect();
    assert!(
        missing.is_empty(),
        "keys without an English entry in i18n/en.toml:\n{}",
        missing.join("\n")
    );
}

/// A key the catalog holds but no call site names is dead text (or a typo at the call site).
#[test]
fn every_english_entry_is_used() {
    let used: BTreeSet<String> = crate_keys().into_iter().map(|(_, k)| k).collect();
    let unused: Vec<&str> = i18n::keys(Lang::En)
        .into_iter()
        .filter(|k| !used.contains(*k))
        .collect();
    assert!(unused.is_empty(), "unused catalog keys: {unused:?}");
}

/// Keys missing in Vietnamese are listed (they show in English); this is a report, not a failure.
/// `cargo test -p vr-ide vi_missing_keys_report -- --nocapture` prints it.
#[test]
fn vi_missing_keys_report() {
    let missing = i18n::missing(Lang::Vi);
    println!(
        "vi: {} of {} keys missing (shown in English){}",
        missing.len(),
        i18n::keys(Lang::En).len(),
        missing
            .iter()
            .map(|k| format!("\n  {k}"))
            .collect::<String>()
    );
    // The I1 slice is translated in full; I2 keeps it that way area by area.
    for k in &missing {
        assert!(
            !k.starts_with("welcome.")
                && !k.starts_with("status.")
                && !k.starts_with("palette.")
                && !k.starts_with("lang."),
            "{k}: the I1 slice must stay translated"
        );
    }
}

#[test]
fn translations_hold_only_english_keys_and_the_same_placeholders() {
    let english: BTreeSet<&str> = i18n::keys(Lang::En).into_iter().collect();
    for lang in Lang::ALL {
        for key in i18n::keys(lang) {
            assert!(english.contains(key), "{}: {key} is not in en", lang.id());
            assert_eq!(
                i18n::placeholders(i18n::t(lang, key)),
                i18n::placeholders(i18n::t(Lang::En, key)),
                "{}: {key}",
                lang.id()
            );
        }
    }
}

/// Composed (NFC) Vietnamese: a combining mark would be a zero-width cell of its own in some
/// terminals and throw the layout's widths off.
#[test]
fn catalog_text_has_no_combining_marks() {
    for lang in Lang::ALL {
        for key in i18n::keys(lang) {
            let text = i18n::t(lang, key);
            assert!(
                !text.chars().any(|c| ('\u{300}'..='\u{36f}').contains(&c)),
                "{}: {key} = {text:?}",
                lang.id()
            );
        }
    }
}

#[test]
fn a_missing_translation_falls_back_to_english_and_an_unknown_key_shows_itself() {
    let en = i18n::Catalog::parse("[a]\nx = \"one\"\ny = \"two\"\n").unwrap();
    let vi = i18n::Catalog::parse("[a]\nx = \"một\"\n").unwrap();
    assert_eq!(i18n::lookup(Some(&vi), &en, "a.x"), "một");
    assert_eq!(i18n::lookup(Some(&vi), &en, "a.y"), "two");
    assert_eq!(i18n::lookup(None, &en, "a.y"), "two");
    assert_eq!(i18n::lookup(Some(&vi), &en, "a.nope"), "a.nope");
    assert_eq!(i18n::t(Lang::Vi, "no.such.key"), "no.such.key");
}

#[test]
fn a_catalog_with_a_non_text_value_is_refused() {
    assert!(i18n::Catalog::parse("[a]\nx = 1\n").is_err());
    assert!(i18n::Catalog::parse("x = = 1").is_err());
}

#[test]
fn tf_fills_named_placeholders() {
    assert_eq!(
        i18n::fill(
            "Ln {line}, Col {col} ({line})",
            &[("line", &3), ("col", &"7")]
        ),
        "Ln 3, Col 7 (3)"
    );
    assert_eq!(i18n::fill("{n} {unknown}", &[("n", &1)]), "1 {unknown}");
    // A value holding a placeholder is not filled again.
    assert_eq!(
        i18n::fill("{a} {b}", &[("a", &"{b}"), ("b", &"x")]),
        "{b} x"
    );
    assert_eq!(
        i18n::placeholders("a {x} b {y} {x}"),
        ["x".to_string(), "y".to_string()].into_iter().collect()
    );
}

#[test]
fn both_languages_load_and_differ() {
    assert_eq!(
        i18n::t(Lang::En, "palette.title_commands"),
        "Command Palette"
    );
    assert_eq!(i18n::t(Lang::Vi, "palette.title_commands"), "Bảng lệnh");
}
