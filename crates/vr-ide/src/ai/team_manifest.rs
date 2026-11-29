//! The team tree's manifest: the walk over `assets/team/vr-team` and the content hash.
//!
//! Shared by `build.rs` (which generates the embedded table from it) and the tests of
//! `ai/team.rs` (which check that one changed byte or mode changes the hash), so both use the
//! same rules and the same encoding.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Mode of a written file without the exec bit in git.
pub const FILE_MODE: u32 = 0o400;
/// Mode of a written file with the exec bit in git (`100755`).
pub const EXEC_MODE: u32 = 0o500;

/// One file of the tree: path relative to the tree root (`/`-separated), written mode, bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walked {
    pub path: String,
    pub mode: u32,
    pub bytes: Vec<u8>,
}

/// Parses `git ls-files -s -z` output into path → exec bit. A symlink (`120000`), a
/// submodule (`160000`) or any other mode is an error: the tree holds regular files only.
pub fn parse_ls_files(out: &[u8]) -> Result<BTreeMap<String, bool>, String> {
    let mut map = BTreeMap::new();
    for rec in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let rec = std::str::from_utf8(rec).map_err(|_| "git ls-files: a path is not UTF-8")?;
        let (meta, path) = rec
            .split_once('\t')
            .ok_or_else(|| format!("git ls-files: bad record {rec:?}"))?;
        let exec = match meta.split(' ').next() {
            Some("100644") => false,
            Some("100755") => true,
            Some(m) => return Err(format!("{path}: git mode {m} is not a regular file")),
            None => return Err(format!("git ls-files: bad record {rec:?}")),
        };
        map.insert(path.to_string(), exec);
    }
    Ok(map)
}

/// Walks `root` and returns its files sorted by path.
///
/// Fails on a symlink anywhere (the root included), on anything that is neither a regular
/// file nor a directory, and on a name that is not UTF-8. With `git` (the index's exec bits),
/// the mode comes from git and the walked file set must equal the tracked set (an untracked
/// file such as `__pycache__` or a deleted tracked one fails the build); without it (no git
/// at build time) the exec bit on disk is used.
pub fn walk(root: &Path, git: Option<&BTreeMap<String, bool>>) -> Result<Vec<Walked>, String> {
    let meta = std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !meta.is_dir() {
        return Err(format!("{}: not a directory", root.display()));
    }
    let mut out = Vec::new();
    walk_dir(root, "", git, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(git) = git {
        let walked: Vec<&str> = out.iter().map(|w| w.path.as_str()).collect();
        if let Some(missing) = git
            .keys()
            .find(|p| walked.binary_search(&p.as_str()).is_err())
        {
            return Err(format!("{missing}: tracked by git but missing on disk"));
        }
    }
    Ok(out)
}

fn walk_dir(
    dir: &Path,
    prefix: &str,
    git: Option<&BTreeMap<String, bool>>,
    out: &mut Vec<Walked>,
) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{}: name {n:?} is not UTF-8", dir.display()))?;
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("{rel}: {e}"))?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            return Err(format!(
                "{rel}: symbolic links are not allowed in the team tree"
            ));
        } else if ft.is_dir() {
            walk_dir(&path, &rel, git, out)?;
        } else if ft.is_file() {
            let exec = match git {
                Some(g) => *g.get(&rel).ok_or_else(|| {
                    format!("{rel}: not tracked by git (git add it or delete it)")
                })?,
                None => {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o100 != 0
                }
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
            out.push(Walked {
                path: rel,
                mode: if exec { EXEC_MODE } else { FILE_MODE },
                bytes,
            });
        } else {
            return Err(format!("{rel}: not a regular file or directory"));
        }
    }
    Ok(())
}

/// SHA-256 over the manifest: a version line, the entry count, then per entry (sorted by
/// path) the path length and bytes, the mode, the content length and bytes. Lengths are
/// little-endian `u64`, the mode a little-endian `u32`, so no two manifests encode alike.
pub fn hash<'a>(entries: impl IntoIterator<Item = (&'a str, u32, &'a [u8])>) -> [u8; 32] {
    let mut sorted: Vec<(&str, u32, &[u8])> = entries.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut h = Sha256::new();
    h.update(b"vr-team manifest v1\n");
    h.update((sorted.len() as u64).to_le_bytes());
    for (path, mode, bytes) in sorted {
        h.update((path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update(mode.to_le_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    h.finalize().into()
}
