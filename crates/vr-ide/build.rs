//! Embeds the team tree (`assets/team/vr-team`) into vr-ide: one blob per file under
//! `OUT_DIR/team/`, a table of (path, mode, bytes) and the manifest hash in
//! `OUT_DIR/team_content.rs` (included by `src/ai/team.rs`). With a git index the embedded set
//! is exactly the tracked set and modes come from git (the exec bit of `100755`), never from
//! the disk at run time. The build fails on a symlink, a special file, a non-UTF-8 name or an
//! untracked file git does not ignore.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[path = "src/ai/team_manifest.rs"]
mod team_manifest;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let tree = manifest_dir.join("../../assets/team/vr-team");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ai/team_manifest.rs");
    println!("cargo:rerun-if-changed={}", tree.display());

    let git = match team_manifest::git_index(&tree) {
        Ok(Some(g)) => {
            // An exec-bit change touches only the index, not the file's mtime.
            if let Some(index) = team_manifest::git_index_file(&tree) {
                println!("cargo:rerun-if-changed={}", index.display());
            }
            Some(g)
        }
        Ok(None) => {
            println!(
                "cargo:warning=assets/team/vr-team: no git index; file modes come from the disk"
            );
            None
        }
        Err(e) => panic!("assets/team/vr-team: {e}"),
    };
    let walk = match team_manifest::walk(&tree, git.as_ref()) {
        Ok(w) => w,
        Err(e) => panic!("assets/team/vr-team: {e}"),
    };
    if walk.files.is_empty() {
        panic!("assets/team/vr-team: the team tree is empty");
    }
    for s in &walk.skipped {
        println!("cargo:warning=assets/team/vr-team: left out (ignored): {s}");
    }
    let files = &walk.files;
    let hash = team_manifest::hash(
        files
            .iter()
            .map(|w| (w.path.as_str(), w.mode, &w.bytes[..])),
    );

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let blobs = out.join("team");
    std::fs::create_dir_all(&blobs).expect("create OUT_DIR/team");
    let mut src = String::from("pub(super) static CONTENT: &[(&str, u32, &[u8])] = &[\n");
    for (i, w) in files.iter().enumerate() {
        write_if_changed(&blobs.join(format!("{i}.bin")), &w.bytes);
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
    // Blobs of a longer earlier tree; unchanged ones stay untouched so rustc sees no change.
    for e in std::fs::read_dir(&blobs)
        .expect("list OUT_DIR/team")
        .flatten()
    {
        let name = e.file_name();
        let index = name
            .to_str()
            .and_then(|n| n.strip_suffix(".bin")?.parse::<usize>().ok());
        if index.is_none_or(|i| i >= files.len()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        std::fs::write(path, bytes).expect("write OUT_DIR file");
    }
}
