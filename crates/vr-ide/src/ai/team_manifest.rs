//! The team tree's manifest: the walk over `assets/team/vr-team` and the content hash.
//!
//! Shared by `build.rs` (which generates the embedded table from it) and the tests of
//! `ai/team.rs` (which check that one changed byte or mode changes the hash), so both use the
//! same rules and the same encoding.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// What git knows about the tree: the tracked files with their exec bit, and the untracked
/// files git ignores (caches, editor swap files), which the walk leaves out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitIndex {
    pub tracked: BTreeMap<String, bool>,
    pub ignored: BTreeSet<String>,
}

/// The walk's result: the embedded files, sorted by path, and the paths it left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    pub files: Vec<Walked>,
    pub skipped: Vec<String>,
}

fn git(tree: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(tree)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE");
    c
}

/// The git index of `tree`, or `None` when git or the repository is not there or tracks
/// nothing in it (a source tarball): then the walk takes the exec bit from the disk.
pub fn git_index(tree: &Path) -> Result<Option<GitIndex>, String> {
    let tracked = match git(tree).args(["ls-files", "-s", "-z", "--", "."]).output() {
        Ok(o) if o.status.success() && !o.stdout.is_empty() => parse_ls_files(&o.stdout)?,
        _ => return Ok(None),
    };
    let ignored = git(tree)
        .args([
            "ls-files",
            "-o",
            "-i",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ])
        .output()
        .map_err(|e| format!("git ls-files -o -i: {e}"))?;
    if !ignored.status.success() {
        return Err("git ls-files -o -i failed".into());
    }
    Ok(Some(GitIndex {
        tracked,
        ignored: parse_paths(&ignored.stdout)?,
    }))
}

/// The git index file of the repository holding `tree` (the exec bits live there), so the
/// build re-runs on `git update-index --chmod` too.
pub fn git_index_file(tree: &Path) -> Option<PathBuf> {
    let o = git(tree)
        .args(["rev-parse", "--git-path", "index"])
        .output()
        .ok()?;
    if !o.status.success() {
        return None;
    }
    let p = PathBuf::from(String::from_utf8(o.stdout).ok()?.trim_end());
    Some(if p.is_absolute() { p } else { tree.join(p) })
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

/// Parses a NUL-separated path list (`git ls-files -z` without `-s`).
pub fn parse_paths(out: &[u8]) -> Result<BTreeSet<String>, String> {
    out.split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|r| {
            std::str::from_utf8(r)
                .map(str::to_string)
                .map_err(|_| "git ls-files: a path is not UTF-8".to_string())
        })
        .collect()
}

/// Walks `root` and returns its files sorted by path.
///
/// With `git`, the embedded set is exactly the tracked set: an untracked file git ignores is
/// left out (listed in `skipped`), an untracked file it does not ignore fails the build (a
/// forgotten `git add`), and so does a tracked file missing on disk; modes come from git.
/// Without git (a source tarball), `__pycache__/` dirs and `*.pyc` files are left out and the
/// exec bit on disk is used. Either way a symlink, a special file or a non-UTF-8 name that is
/// not left out fails, and so does a root that is not a real directory.
pub fn walk(root: &Path, git: Option<&GitIndex>) -> Result<Walk, String> {
    let meta = std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !meta.is_dir() {
        return Err(format!("{}: not a directory", root.display()));
    }
    let mut out = Walk::default();
    walk_dir(root, "", git, &mut out)?;
    out.files.sort_by(|a, b| a.path.cmp(&b.path));
    out.skipped.sort();
    if let Some(git) = git {
        let walked: Vec<&str> = out.files.iter().map(|w| w.path.as_str()).collect();
        if let Some(missing) = git
            .tracked
            .keys()
            .find(|p| walked.binary_search(&p.as_str()).is_err())
        {
            return Err(format!("{missing}: tracked by git but missing on disk"));
        }
    }
    Ok(out)
}

/// Left out without git: Python's caches.
fn cache_name(name: &str, is_dir: bool) -> bool {
    if is_dir {
        name == "__pycache__"
    } else {
        name.ends_with(".pyc")
    }
}

fn walk_dir(
    dir: &Path,
    prefix: &str,
    git: Option<&GitIndex>,
    out: &mut Walk,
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
        // An ignored untracked entry is skipped whatever it is (a swap file, a cache link).
        if git.is_some_and(|g| g.ignored.contains(&rel) && !g.tracked.contains_key(&rel))
            || (git.is_none() && cache_name(&name, ft.is_dir()))
        {
            out.skipped.push(rel);
            continue;
        }
        if ft.is_symlink() {
            return Err(format!(
                "{rel}: symbolic links are not allowed in the team tree"
            ));
        } else if ft.is_dir() {
            walk_dir(&path, &rel, git, out)?;
        } else if ft.is_file() {
            let exec = match git {
                Some(g) => *g.tracked.get(&rel).ok_or_else(|| {
                    format!("{rel}: not tracked by git (git add it, delete it or ignore it)")
                })?,
                None => {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o100 != 0
                }
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
            out.files.push(Walked {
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
