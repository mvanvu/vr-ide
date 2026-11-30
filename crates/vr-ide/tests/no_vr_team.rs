//! AC-T5 (P4-2b): the team is the ai-dev-team plugin; its old embedded name appears nowhere in
//! vr-ide's code, assets or docs. The project state folder spelled with a leading dot is not the
//! plugin name: it is the legacy state folder that the state-folder migration renames and keeps
//! as its legacy name.

use std::path::{Path, PathBuf};

/// Spelled in two pieces so this file does not match itself.
const NAME: &str = concat!("vr", "-team");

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

/// The places of the plugin name in `text` (1-based line numbers): every match not directly
/// after a `.`.
fn hits(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let found = line
            .match_indices(NAME)
            .any(|(at, _)| !line[..at].ends_with('.'));
        if found {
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
    for p in &all {
        // Binary files (icons, fixtures) cannot hold the name as text.
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        for line in hits(&text) {
            let rel = p.strip_prefix(&root).unwrap_or(p);
            found.push(format!("{}:{line}", rel.display()));
        }
    }
    assert!(
        found.is_empty(),
        "{NAME} is still named in:\n{}",
        found.join("\n")
    );
    assert!(
        !root.join("assets").join("team").exists(),
        "assets/team is gone"
    );
}

#[test]
fn the_match_counts_the_plugin_name_and_not_the_state_folder() {
    let plain = format!("a {NAME}:developer b");
    let path = format!("assets/team/{NAME}/x");
    let state = format!("the .{NAME}/workspace folder");
    assert_eq!(hits(&plain), [1]);
    assert_eq!(hits(&path), [1]);
    assert!(hits(&state).is_empty());
    assert_eq!(hits(&format!("ok\n.{NAME} and {NAME}\n")), [2]);
}
