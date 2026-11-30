//! AC-T5 (P4-2b, P4-3): the team is the ai-dev-team plugin and its state folder is the plugin's
//! `.ai-dev-team` (D120); the old embedded name appears nowhere in vr-ide's code, assets or docs,
//! with or without a leading dot. One line is exempt, by name: the definition of
//! `orch::LEGACY_STATE_DIR`, the folder the state-folder migration moves. Everything else
//! (the migration, its tests, its notices) names the folder through that constant.

use std::path::{Path, PathBuf};

/// Spelled in two pieces so this file does not match itself.
const NAME: &str = concat!("vr", "-team");

/// The one exempt place: (repo-relative file, the start of the line).
const EXEMPT: (&str, &str) = (
    "crates/vr-ide/src/orch/mod.rs",
    "pub const LEGACY_STATE_DIR: &str = ",
);

/// The repository root (this crate is `crates/vr-ide`).
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every file below `dir`, build output and version-control folders left out.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if name == ".git" || name.starts_with("target") {
                continue;
            }
            files(&p, out);
        } else if t.is_file() {
            out.push(p);
        }
    }
}

/// The lines of `text` (1-based) that name the old team or its state folder; in the file `rel`,
/// the exempt line is left out.
fn hits(rel: &str, text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if !line.contains(NAME) {
            continue;
        }
        let exempt = rel == EXEMPT.0 && line == format!("{}\".{NAME}\";", EXEMPT.1);
        if !exempt {
            out.push(i + 1);
        }
    }
    out
}

#[test]
fn the_old_team_name_is_gone_from_code_assets_and_docs() {
    let root = root();
    let mut all = Vec::new();
    for dir in ["crates", "assets", "docs", "scripts"] {
        files(&root.join(dir), &mut all);
    }
    for f in ["README.md", "Cargo.toml", "CLAUDE.md"] {
        let p = root.join(f);
        if p.is_file() {
            all.push(p);
        }
    }
    assert!(
        all.iter().any(|p| p.ends_with("src/orch/worker.rs")),
        "the walk reaches the code"
    );
    assert!(
        all.iter().any(|p| p.ends_with("assets/monitor/monitor.md")),
        "the walk reaches the assets"
    );
    let mut found = Vec::new();
    let mut exempt_seen = false;
    for p in &all {
        // Binary files (icons, fixtures) cannot hold the name as text.
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        let rel = p.strip_prefix(&root).unwrap_or(p).to_string_lossy();
        exempt_seen |= rel == EXEMPT.0 && text.lines().any(|l| l.contains(NAME));
        for line in hits(&rel, &text) {
            found.push(format!("{rel}:{line}"));
        }
    }
    assert!(
        found.is_empty(),
        "{NAME} is still named in:\n{}",
        found.join("\n")
    );
    assert!(exempt_seen, "the legacy folder is still defined once");
    assert!(
        !root.join("assets").join("team").exists(),
        "assets/team is gone"
    );
}

#[test]
fn the_match_counts_the_name_and_the_dotted_folder_except_the_one_definition() {
    let plain = format!("a {NAME}:developer b");
    let path = format!("assets/team/{NAME}/x");
    let state = format!("the .{NAME}/workspace folder");
    let def = format!("{}\".{NAME}\";", EXEMPT.1);
    assert_eq!(hits("x.rs", &plain), [1]);
    assert_eq!(hits("x.rs", &path), [1]);
    assert_eq!(hits("x.rs", &state), [1]);
    assert_eq!(hits("x.rs", &format!("ok\n.{NAME} and {NAME}\n")), [2]);
    // The definition is exempt only in its own file, and only as the bare definition.
    assert!(hits(EXEMPT.0, &def).is_empty());
    assert_eq!(hits("crates/vr-ide/src/orch/store.rs", &def), [1]);
    assert_eq!(hits(EXEMPT.0, &format!("{def} // .{NAME}/x")), [1]);
    assert_eq!(hits(EXEMPT.0, &format!("/// see .{NAME}/")), [1]);
}
