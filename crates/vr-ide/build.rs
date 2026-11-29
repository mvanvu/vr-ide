//! Embeds the team tree (`assets/team/vr-team`) into vr-ide: one blob per file under
//! `OUT_DIR/team/`, a table of (path, mode, bytes) and the manifest hash in
//! `OUT_DIR/team_content.rs` (included by `src/ai/team.rs`). Modes come from the git index
//! (the exec bit of `100755`), never from the disk at run time. The build fails on a symlink,
//! a special file, a non-UTF-8 name or an untracked file in the tree.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/ai/team_manifest.rs"]
mod team_manifest;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let tree = manifest_dir.join("../../assets/team/vr-team");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ai/team_manifest.rs");
    println!("cargo:rerun-if-changed={}", tree.display());

    let git = git_modes(&tree);
    let walked = match team_manifest::walk(&tree, git.as_ref()) {
        Ok(w) => w,
        Err(e) => panic!("assets/team/vr-team: {e}"),
    };
    if walked.is_empty() {
        panic!("assets/team/vr-team: the team tree is empty");
    }
    let hash = team_manifest::hash(
        walked
            .iter()
            .map(|w| (w.path.as_str(), w.mode, &w.bytes[..])),
    );

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let blobs = out.join("team");
    let _ = std::fs::remove_dir_all(&blobs);
    std::fs::create_dir_all(&blobs).expect("create OUT_DIR/team");
    let mut src = String::from("pub(super) static CONTENT: &[(&str, u32, &[u8])] = &[\n");
    for (i, w) in walked.iter().enumerate() {
        std::fs::write(blobs.join(format!("{i}.bin")), &w.bytes).expect("write blob");
        writeln!(
            src,
            "    ({:?}, 0o{:o}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/team/{i}.bin\"))),",
            w.path, w.mode
        )
        .unwrap();
    }
    src.push_str("];\n");
    writeln!(src, "pub(super) const HASH: [u8; 32] = {hash:?};").unwrap();
    write_if_changed(&out.join("team_content.rs"), src.as_bytes());
}

/// The exec bits of the tracked files, or `None` when git or the repository is not there
/// (a source tarball): then the walk takes the exec bit from the checked-out files.
fn git_modes(tree: &Path) -> Option<std::collections::BTreeMap<String, bool>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(tree)
        .args(["ls-files", "-s", "-z", "--", "."])
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .output();
    match out {
        Ok(o) if o.status.success() && !o.stdout.is_empty() => {
            match team_manifest::parse_ls_files(&o.stdout) {
                Ok(m) => Some(m),
                Err(e) => panic!("assets/team/vr-team: {e}"),
            }
        }
        _ => {
            println!(
                "cargo:warning=assets/team/vr-team: no git index; file modes come from the disk"
            );
            None
        }
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        std::fs::write(path, bytes).expect("write team_content.rs");
    }
}
