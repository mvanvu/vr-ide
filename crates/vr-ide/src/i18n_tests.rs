//! I1 (AC-19, D55): the string catalog. Every key a call site names has an English entry (the
//! source and the fallback); a key missing in another language is reported and shown in
//! English, never a failure; translations keep their placeholders.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::i18n::{self, Lang};

/// `src` with every `//` comment removed (not one inside a string literal); a line carrying the
/// `i18n-scan: forwards` marker is blanked whole: a forwarding helper's key comes from its
/// caller (a marked line holding a string literal is an error).
fn strip_comments(src: &str) -> Result<String, String> {
    let mut out = String::with_capacity(src.len());
    for line in src.split_inclusive('\n') {
        let (body, eol) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        if body.contains("// i18n-scan: forwards") {
            if body.contains('"') {
                return Err(format!(
                    "the forwards marker on a line with a literal: {}",
                    body.trim()
                ));
            }
            out.push_str(eol);
            continue;
        }
        let bytes = body.as_bytes();
        let (mut i, mut in_str) = (0, false);
        let mut end = body.len();
        while i < bytes.len() {
            match bytes[i] {
                b'\\' if in_str => i += 1,
                b'"' => in_str = !in_str,
                b'/' if !in_str && bytes.get(i + 1) == Some(&b'/') => {
                    end = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&body[..end]);
        out.push_str(eol);
    }
    Ok(out)
}

/// Whether a `use` statement of `text` brings `t` or `tf` out of the `i18n` module, so a bare
/// `t(lang, "key")` is a catalog call. Every `use` is looked at, wherever it stands (after an
/// attribute, inside a block); a rename of `t` / `tf` hides the calls, so it is an error.
fn imports_bare_t(text: &str) -> Result<bool, String> {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = false;
    let mut from = 0;
    while let Some(rel) = text[from..].find("use ") {
        let at = from + rel;
        from = at + 4;
        if text[..at].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let stmt = text[from..].split(';').next().unwrap_or("");
        if !stmt.contains("i18n::") {
            continue;
        }
        let words: Vec<&str> = stmt
            .split(|c: char| !is_ident(c))
            .filter(|w| !w.is_empty())
            .collect();
        for (i, w) in words.iter().enumerate() {
            if *w == "t" || *w == "tf" {
                if words.get(i + 1) == Some(&"as") {
                    return Err(format!("`use` renames {w}: {}", stmt.trim()));
                }
                found = true;
            }
        }
    }
    Ok(found)
}

/// The catalog keys named in Rust source `src`: the first argument of `.t(` / `.tf(` (an
/// `App` method) and the second of `i18n::t(` / `i18n::tf(` or of a bare `t(` / `tf(` (after a
/// `use` of the function). Calls may be wrapped over lines. A key that is not a string literal
/// is an error: the test could not see it.
fn call_site_keys(src: &str) -> Result<Vec<String>, String> {
    let text = strip_comments(src)?;
    let line_of = |at: usize| text[..at].matches('\n').count() + 1;
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let bare_imported = imports_bare_t(&text)?;
    let mut keys = Vec::new();
    for (pattern, skip_args, bare) in [
        (".t(", 0, false),
        (".tf(", 0, false),
        ("i18n::t(", 1, false),
        ("i18n::tf(", 1, false),
        ("t(", 1, true),
        ("tf(", 1, true),
    ] {
        let mut from = 0;
        while let Some(rel) = text[from..].find(pattern) {
            let at = from + rel;
            from = at + pattern.len();
            if bare {
                if !bare_imported {
                    continue;
                }
                let before = &text[..at];
                let prev = before.chars().next_back();
                // Only a free call: not `x.t(`, `a::t(`, `format(` or the `fn t(` definition.
                if prev.is_some_and(|c| is_ident(c) || c == '.' || c == ':')
                    || before.trim_end().ends_with("fn") && before.trim_end().len() < before.len()
                {
                    continue;
                }
            }
            let mut args = &text[from..];
            for _ in 0..skip_args {
                match args.find(',') {
                    Some(c) => args = &args[c + 1..],
                    None => return Err(format!("line {}: no key argument", line_of(at))),
                }
            }
            let args = args.trim_start();
            let Some(body) = args.strip_prefix('"') else {
                return Err(format!(
                    "line {}: the key is not a string literal",
                    line_of(at)
                ));
            };
            let Some(end) = body.find('"') else {
                return Err(format!("line {}: unterminated key", line_of(at)));
            };
            keys.push(body[..end].to_string());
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

#[test]
fn the_scanner_reads_wrapped_calls_comments_and_bare_calls() {
    let src = "let a = app.tf(\n    \"status.x\",\n    &[(\"n\", &1)],\n);\nlet b = i18n::tf(\n    lang,\n    \"x.y\",\n    &[],\n);\nuse crate::i18n::t;\nlet c = t(lang, \"bare.key\");\nlet d = 1; // app.t(\"trailing.comment\")\nlet e = \"a // b\"; let f = app.t(\"after.slashes\");\n";
    assert_eq!(
        call_site_keys(src).unwrap(),
        ["after.slashes", "status.x", "x.y", "bare.key"]
    );
    assert!(
        call_site_keys("fn t(&self, key: &str) {}\nlet a = format(1);")
            .unwrap()
            .is_empty()
    );
    // No import of `t`: a local function of that name is not a catalog call.
    assert!(call_site_keys("let a = t(lang, key);").unwrap().is_empty());
    assert!(call_site_keys("use crate::i18n::{self, t};\nlet a = t(lang, key);").is_err());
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
    // `cmd.*` titles and `slash.<name>` descriptions are looked up by command name (see
    // `command_titles_match_the_registry`, `slash_descriptions_match_the_command_table`).
    let unused: Vec<&str> = i18n::keys(Lang::En)
        .into_iter()
        .filter(|k| {
            let by_name = k.starts_with("cmd.")
                || k.strip_prefix("slash.").is_some_and(|n| {
                    crate::commands::slash::SLASH_COMMANDS
                        .iter()
                        .any(|c| c.name == n)
                });
            !by_name && !used.contains(*k)
        })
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

#[test]
fn the_scanner_sees_every_import_of_the_bare_functions() {
    let bare = "let a = t(lang, \"bare.key\");\n";
    for import in [
        "use crate::i18n::t;",
        "#[cfg(test)]\nuse crate::i18n::t;",
        "fn f() { use crate::i18n::tf; }",
        "mod m {\n    use crate::i18n::{\n        self,\n        t,\n    };\n}",
        "pub use crate::i18n::{tf, Lang};",
    ] {
        let src = format!("{import}\n{bare}");
        assert_eq!(call_site_keys(&src).unwrap(), ["bare.key"], "{import}");
    }
    assert!(call_site_keys("use crate::i18n::t as tr;\n").is_err());
    assert!(call_site_keys("use crate::i18n::{self, tf as tr};\n").is_err());
    // `t` named in another module's import is not the catalog function.
    assert!(
        call_site_keys(&format!("use crate::other::t;\n{bare}"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_forwards_marker_never_hides_a_literal_key() {
    assert!(call_site_keys("app.t(\"area.typo\") // i18n-scan: forwards\n").is_err());
    assert!(
        call_site_keys("i18n::t(lang, key) // i18n-scan: forwards\n")
            .unwrap()
            .is_empty()
    );
}

/// The marker is for the forwarding helpers only: it may stand in these files, this often.
#[test]
fn the_forwards_marker_stands_only_on_the_forwarding_helpers() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    for f in files {
        if f.ends_with("i18n_tests.rs") {
            continue;
        }
        let name = f.strip_prefix(&src).unwrap().display().to_string();
        let n = std::fs::read_to_string(&f)
            .unwrap()
            .lines()
            .filter(|l| l.contains("// i18n-scan: forwards"))
            .count();
        let allowed = if name == "app.rs" { 2 } else { 0 };
        assert_eq!(n, allowed, "{name}: the i18n-scan marker count");
    }
}

/// AC-19: the Vietnamese catalog is complete (a gap would show English text in a Vietnamese UI).
#[test]
fn the_vietnamese_catalog_is_complete() {
    let missing = i18n::missing(Lang::Vi);
    assert!(missing.is_empty(), "keys without a vi entry: {missing:?}");
}

/// Palette titles are catalog entries by command name: one per registered command, equal to the
/// title in the command table in English, and none for a command that does not exist.
#[test]
fn command_titles_match_the_registry() {
    let commands = crate::commands::registry::all_commands();
    for c in commands {
        let key = format!("cmd.{}", c.name);
        assert!(
            i18n::keys(Lang::En).contains(&key.as_str()),
            "{}: no English title entry",
            c.name
        );
        assert_eq!(i18n::command_title(Lang::En, c.name, c.title), c.title);
        assert_ne!(
            i18n::command_title(Lang::Vi, c.name, c.title),
            c.title,
            "{}: the vi title is missing or equals English",
            c.name
        );
    }
    for key in i18n::keys(Lang::En)
        .into_iter()
        .filter(|k| k.starts_with("cmd."))
    {
        let name = &key["cmd.".len()..];
        let c = commands.iter().find(|c| c.name == name);
        assert!(c.is_some(), "{key}: no such command");
        assert_eq!(i18n::t(Lang::En, key), c.unwrap().title, "{key}");
    }
}

/// The constants other tests compare notices against are the English catalog text.
#[test]
fn test_reference_constants_equal_their_catalog_entries() {
    assert_eq!(i18n::t(Lang::En, "app.no_folder"), crate::app::NO_FOLDER);
    assert_eq!(i18n::t(Lang::En, "app.space_hint"), crate::app::SPACE_HINT);
}

/// Slash command descriptions are catalog entries by command name, like the palette titles.
#[test]
fn slash_descriptions_match_the_command_table() {
    for c in crate::commands::slash::SLASH_COMMANDS {
        let key = format!("slash.{}", c.name);
        assert_eq!(
            i18n::slash_description(Lang::En, c.name, c.description),
            c.description
        );
        assert!(
            i18n::keys(Lang::En).contains(&key.as_str()),
            "{}: no English description entry",
            c.name
        );
        assert_ne!(
            i18n::slash_description(Lang::Vi, c.name, c.description),
            c.description,
            "{}: the vi description is missing or equals English",
            c.name
        );
    }
}

#[test]
fn a_key_defined_in_two_catalog_files_is_refused() {
    let err = i18n::Catalog::parse_all(&["[a]\nx = \"one\"\n", "[a]\nx = \"two\"\n"]).unwrap_err();
    assert!(err.contains("a.x"), "{err}");
    // A dotted key in one file and a table in the other name the same key.
    let err = i18n::Catalog::parse_all(&["\"a.x\" = \"one\"\n", "[a]\nx = \"two\"\n"]).unwrap_err();
    assert!(err.contains("a.x"), "{err}");
}

#[test]
fn a_key_colliding_inside_one_file_is_refused() {
    let err = i18n::Catalog::parse("\"a.x\" = \"one\"\n[a]\nx = \"two\"\n").unwrap_err();
    assert!(err.contains("a.x"), "{err}");
}

#[test]
fn catalog_files_with_disjoint_keys_or_an_empty_file_load() {
    let c = i18n::Catalog::parse_all(&["[a]\nx = \"one\"\n", "[a]\ny = \"two\"\n[b]\nz = \"3\"\n"])
        .unwrap();
    assert_eq!(i18n::lookup(Some(&c), &c, "a.y"), "two");
    assert_eq!(i18n::lookup(Some(&c), &c, "b.z"), "3");
    let c = i18n::Catalog::parse_all(&["[a]\nx = \"one\"\n", ""]).unwrap();
    assert_eq!(i18n::lookup(Some(&c), &c, "a.x"), "one");
}

#[test]
fn the_ssh_catalog_files_load_without_a_duplicate_key() {
    // Forces both languages through the loader; a key in two files would panic here.
    for lang in [Lang::En, Lang::Vi] {
        assert!(!i18n::keys(lang).is_empty());
    }
}
