//! Argument validation: every value that reaches git's argv passes one of these first.

use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::{Result, WriteError};

fn refuse<T>(what: impl Into<String>) -> Result<T> {
    Err(WriteError::Refused(what.into()))
}

/// A task branch: `team/[A-Za-z0-9._-]{1,40}` that git also accepts as a ref name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch(String);

impl Branch {
    pub const PREFIX: &'static str = "team/";

    pub fn new(name: &str) -> Result<Branch> {
        let Some(rest) = name.strip_prefix(Self::PREFIX) else {
            return refuse(format!("branch {name:?} is not under team/"));
        };
        let ok_chars = rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if rest.is_empty() || rest.len() > 40 || !ok_chars {
            return refuse(format!(
                "branch {name:?} must match team/[A-Za-z0-9._-]{{1,40}}"
            ));
        }
        // The rest of git's ref-name rules for one component.
        if rest.starts_with('.') || rest.ends_with('.') || rest.contains("..") {
            return refuse(format!("branch {name:?} has a misplaced '.'"));
        }
        if rest.ends_with(".lock") {
            return refuse(format!("branch {name:?} ends with .lock"));
        }
        Ok(Branch(name.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn full_ref(&self) -> String {
        format!("refs/heads/{}", self.0)
    }
}

impl fmt::Display for Branch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The main branch name for `ff_only` (e.g. `master`): a plain ref name, never an option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainBranch(String);

impl MainBranch {
    pub fn new(name: &str) -> Result<MainBranch> {
        let ok_chars = name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b));
        let bad = name.is_empty()
            || name.len() > 100
            || !ok_chars
            || name.starts_with(['-', '.', '/'])
            || name.ends_with(['.', '/'])
            || name.ends_with(".lock")
            || name.contains("..")
            || name.contains("//")
            || name.contains("/.");
        if bad {
            return refuse(format!("main branch {name:?} is not a plain branch name"));
        }
        Ok(MainBranch(name.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A full commit id (40 hex for SHA-1, 64 for SHA-256), lower case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Oid(String);

impl Oid {
    pub fn new(hex: &str) -> Result<Oid> {
        let ok = (hex.len() == 40 || hex.len() == 64)
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !ok {
            return refuse(format!("{hex:?} is not a full lower-case commit id"));
        }
        Ok(Oid(hex.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Name of a worktree directory under `.claude/worktrees/`.
pub(crate) fn worktree_name(name: &OsStr) -> Result<&str> {
    let s = name.to_str().unwrap_or("");
    let ok = !s.is_empty()
        && s.len() <= 64
        && !s.starts_with(['-', '.'])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if !ok {
        return refuse(format!(
            "worktree name {name:?} must match [A-Za-z0-9_][A-Za-z0-9._-]{{0,63}}"
        ));
    }
    Ok(s)
}

/// A repo-relative path given to `commit_files`: relative, no `.`/`..` components, no leading
/// `-`, no `.git` component, and no symlinked directory between `root` and the file.
pub(crate) fn rel_path(root: &Path, path: &Path) -> Result<PathBuf> {
    rel_parts(root, path)?;
    // A directory would make `git add -- dir` stage every file below it.
    if let Ok(m) = std::fs::symlink_metadata(root.join(path)) {
        if m.is_dir() {
            return refuse(format!("path {path:?} is a directory; name its files"));
        }
        if !m.is_file() && !m.file_type().is_symlink() {
            return refuse(format!("path {path:?} is not a regular file or symlink"));
        }
    }
    Ok(path.to_path_buf())
}

/// A repo-relative directory given to `move_dir` / `tracked_files`: the checks of [`rel_path`]
/// on its text and parents, and the directory itself, when it exists, is a real directory
/// (never a symlink, which would lead out of the worktree).
pub(crate) fn dir_path(root: &Path, path: &Path) -> Result<PathBuf> {
    rel_parts(root, path)?;
    if let Ok(m) = std::fs::symlink_metadata(root.join(path)) {
        if m.file_type().is_symlink() {
            return refuse(format!("path {path:?} is a symlink; it is never followed"));
        }
        if !m.is_dir() {
            return refuse(format!("path {path:?} is not a directory"));
        }
    }
    Ok(path.to_path_buf())
}

/// The text and parent checks shared by [`rel_path`] and [`dir_path`].
fn rel_parts(root: &Path, path: &Path) -> Result<()> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return refuse("empty path");
    }
    if bytes.contains(&0) || bytes.contains(&b'\n') {
        return refuse(format!("path {path:?} has a NUL or newline"));
    }
    if bytes[0] == b'-' {
        return refuse(format!("path {path:?} starts with '-'"));
    }
    if path.is_absolute() {
        return refuse(format!("path {path:?} is absolute"));
    }
    // Component::CurDir is only reported for a leading "./"; a "/./" inside is folded, so
    // check the raw text too.
    if bytes.ends_with(b"/") || bytes.windows(3).any(|w| w == b"/./") || bytes.starts_with(b"./") {
        return refuse(format!("path {path:?} is not in normal form"));
    }
    let mut parts = Vec::new();
    for c in path.components() {
        match c {
            Component::Normal(p) => {
                if p.as_bytes().eq_ignore_ascii_case(b".git") {
                    return refuse(format!("path {path:?} reaches into .git"));
                }
                parts.push(p);
            }
            _ => return refuse(format!("path {path:?} has '.', '..' or a root")),
        }
    }
    // Every parent directory must be a real directory (not a symlink) inside the worktree.
    let mut dir = root.to_path_buf();
    for p in &parts[..parts.len().saturating_sub(1)] {
        dir.push(p);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_symlink() => {
                return refuse(format!("path {path:?} has a symlinked parent {dir:?}"));
            }
            Ok(m) if !m.is_dir() => {
                return refuse(format!(
                    "path {path:?} has a parent that is not a directory"
                ));
            }
            Ok(_) => {}
            // A deleted directory: git stages the removal of the files under it.
            Err(_) => break,
        }
    }
    Ok(())
}

/// A commit message: non-empty, no NUL, bounded.
pub(crate) fn message(msg: &str) -> Result<&str> {
    if msg.trim().is_empty() {
        return refuse("empty commit message");
    }
    if msg.contains('\0') {
        return refuse("commit message has a NUL");
    }
    if msg.len() > 64 << 10 {
        return refuse("commit message over 64 KiB");
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_accepts_only_team_names() {
        for ok in [
            "team/P2-4",
            "team/a",
            "team/x.y_z-1",
            &format!("team/{}", "a".repeat(40)),
        ] {
            assert!(Branch::new(ok).is_ok(), "{ok}");
        }
        for bad in [
            "master",
            "team/",
            "team",
            "Team/x",
            "team/a/b",
            "team/-x/../y",
            "team/a b",
            "team/a..b",
            "team/.x",
            "team/x.",
            "team/x.lock",
            "team/ä",
            "team/a:b",
            "team/a~1",
            "team/a^",
            "team/@{u}",
            "refs/heads/team/x",
            &format!("team/{}", "a".repeat(41)),
        ] {
            assert!(
                matches!(Branch::new(bad), Err(WriteError::Refused(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn main_branch_refuses_options_and_odd_refs() {
        assert!(MainBranch::new("master").is_ok());
        assert!(MainBranch::new("release/1.2").is_ok());
        for bad in [
            "", "-f", "--force", "a..b", "a b", "/x", "x/", "x.lock", "a//b", "a/.b", "HEAD@{1}",
        ] {
            assert!(MainBranch::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn oid_needs_full_lower_hex() {
        assert!(Oid::new(&"a".repeat(40)).is_ok());
        assert!(Oid::new(&"0".repeat(64)).is_ok());
        for bad in [
            "HEAD",
            "master",
            "abc",
            &"A".repeat(40),
            &"g".repeat(40),
            &format!("-{}", "a".repeat(39)),
        ] {
            assert!(Oid::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rel_path_refusals() {
        let dir = tempfile::Builder::new()
            .prefix("vr-git-write-p2-4-unit-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("real")).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("link")).unwrap();
        assert!(rel_path(root, Path::new("a.txt")).is_ok());
        assert!(rel_path(root, Path::new("real/a.txt")).is_ok());
        assert!(rel_path(root, Path::new("gone/a.txt")).is_ok());
        assert!(
            rel_path(root, Path::new("link")).is_ok(),
            "a symlink file itself is content"
        );
        assert!(
            matches!(
                rel_path(root, Path::new("real")),
                Err(WriteError::Refused(_))
            ),
            "a directory would stage everything below it"
        );
        for bad in [
            "",
            "-a",
            "--all",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "./a",
            "a/./b",
            "a/",
            ".git/config",
            "sub/.GIT/hooks/pre-commit",
            "link/passwd",
            "a\nb",
        ] {
            assert!(
                matches!(rel_path(root, Path::new(bad)), Err(WriteError::Refused(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn message_refusals() {
        assert!(message("Add x").is_ok());
        assert!(message("-starts with dash is fine via -F").is_ok());
        assert!(message("  \n").is_err());
        assert!(message("a\0b").is_err());
        assert!(message(&"x".repeat((64 << 10) + 1)).is_err());
    }

    #[test]
    fn worktree_names() {
        assert!(worktree_name(OsStr::new("P2-4")).is_ok());
        assert!(worktree_name(OsStr::new("_integration")).is_ok());
        for bad in ["", ".x", "-x", "a/b", "a b", ".."] {
            assert!(worktree_name(OsStr::new(bad)).is_err(), "{bad}");
        }
    }
}
