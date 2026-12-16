//! Per-file status of a work tree (`git status --porcelain=v2 -z`), for explorer decorations
//! and the list of changed files.
//!
//! One git call per query: `--untracked-files=all` lists every untracked file (so a folder's
//! roll-up sees each one), `--ignored=matching` lists only the paths an ignore pattern matches
//! (an ignored folder is one row, its contents are never walked), and `--ignore-submodules=dirty`
//! keeps git from running `status` inside a submodule with that submodule's own config: a
//! submodule is reported only when its recorded commit changed. The option on the command line
//! wins over a `submodule.<name>.ignore` a repository sets.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::cmd::Limits;
use crate::parse::{fields, os, parse_err, path_from};
use crate::repo::Repo;
use crate::{GitError, Result};

/// Most entries one status keeps; a work tree with more answers [`Status::truncated`].
pub const STATUS_MAX_ENTRIES: usize = 100_000;

/// The state of one path against HEAD and the index, as the explorer shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FileStatus {
    /// Changed content or type, staged or not.
    ///
    /// Known limit: clean filters (git-lfs, git-crypt) are blanked on every read and the index is
    /// never refreshed (`GIT_OPTIONAL_LOCKS=0`), so a file whose stat changed but whose content
    /// did not (an edit undone and saved, racily clean entries after a clone) is compared raw
    /// against the cleaned blob and reads `Modified` until the user's own git refreshes the
    /// index. Shown as a mark it is harmless; an action that discards changes must not rely on
    /// it alone.
    Modified,
    /// New in the index (staged).
    Added,
    /// Not in the index and not ignored. A nested repository that is not a submodule is one
    /// untracked folder.
    Untracked,
    /// Gone from the index or from the work tree.
    Deleted,
    /// Renamed (or copied) in the index; `from` is the repo-relative path it came from (also
    /// when the new path is then removed from the work tree: see [`StatusEntry::missing`]).
    Renamed { from: PathBuf },
    /// Unmerged: both sides changed it in a merge, rebase or cherry-pick.
    Conflict,
    /// Matched by an ignore pattern (a folder row stands for everything under it).
    Ignored,
    /// A submodule whose checked-out commit differs from the recorded one.
    SubmoduleChanged,
}

/// One path of a [`Status`], repo-relative with its raw bytes (folders without a trailing `/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: PathBuf,
    pub status: FileStatus,
    /// The work tree no longer has the path the index has (git's work-tree letter `D`).
    pub missing: bool,
}

/// The status of one work tree. Entries keep git's order: tracked changes by path, then
/// untracked paths, then ignored ones. A parent-repo read of more than [`STATUS_MAX_FOLDERS`]
/// folders is made in groups: git's order holds within each group (groups follow one another,
/// a path already listed by an earlier group is skipped), and the automatic-read timeout
/// applies to each group on its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    entries: Vec<StatusEntry>,
    truncated: bool,
    /// Entry index by path.
    by_path: HashMap<PathBuf, usize>,
    /// Every folder (root = empty path) holding a change below it.
    changed_dirs: HashSet<PathBuf>,
    /// Ignored paths (files and folders).
    ignored: HashSet<PathBuf>,
}

static IGNORED: FileStatus = FileStatus::Ignored;

impl Status {
    fn new(entries: Vec<StatusEntry>, truncated: bool) -> Status {
        let mut s = Status {
            truncated,
            ..Status::default()
        };
        for (i, e) in entries.iter().enumerate() {
            s.by_path.insert(e.path.clone(), i);
            if e.status == FileStatus::Ignored {
                s.ignored.insert(e.path.clone());
                continue;
            }
            let mut mark = |p: &Path| {
                for dir in p.ancestors().skip(1) {
                    if !s.changed_dirs.insert(dir.to_path_buf()) {
                        break;
                    }
                }
            };
            mark(&e.path);
            if let FileStatus::Renamed { from } = &e.status {
                mark(from);
            }
        }
        s.entries = entries;
        s
    }

    /// Every entry, ignored ones included, in git's order.
    pub fn entries(&self) -> &[StatusEntry] {
        &self.entries
    }

    /// The changed entries (all but [`FileStatus::Ignored`]) in git's order (within each group
    /// of a chunked parent-repo read, see [`Status`]).
    pub fn changes(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries
            .iter()
            .filter(|e| e.status != FileStatus::Ignored)
    }

    /// True when the work tree had more to report than the limits allow (output cap or
    /// [`STATUS_MAX_ENTRIES`]): the entries are then incomplete (empty when the output cap was
    /// hit) and a path missing from them may still be changed.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The status of `rel` (repo-relative): its own entry, else [`FileStatus::Ignored`] when an
    /// ancestor folder is ignored, else `None` (unchanged, or unknown when truncated).
    pub fn get(&self, rel: &Path) -> Option<&FileStatus> {
        match self.by_path.get(rel) {
            Some(&i) => Some(&self.entries[i].status),
            None if self.is_ignored(rel) => Some(&IGNORED),
            None => None,
        }
    }

    /// True when `rel` or one of its ancestor folders is ignored.
    pub fn is_ignored(&self, rel: &Path) -> bool {
        !self.ignored.is_empty()
            && rel
                .ancestors()
                .any(|p| !p.as_os_str().is_empty() && self.ignored.contains(p))
    }

    /// True when folder `rel` (repo-relative, empty for the work tree root) holds a change
    /// anywhere below it, or is itself a changed entry (an untracked nested repository, a
    /// submodule). Ignored paths never count.
    pub fn folder_changed(&self, rel: &Path) -> bool {
        self.changed_dirs.contains(rel)
            || self
                .by_path
                .get(rel)
                .is_some_and(|&i| self.entries[i].status != FileStatus::Ignored)
    }
}

/// Most folders one status names after `--`; more read the whole work tree.
pub const STATUS_MAX_FOLDERS: usize = 32;

impl Repo {
    /// [`Repo::status_in`] with no folders: the folder discovery started from for a parent
    /// repo, else the whole work tree.
    pub fn status(&self) -> Result<Status> {
        self.status_in(&[])
    }

    /// The status of every changed, untracked and ignored path under `folders` (absolute, or
    /// relative to the work tree), an automatic read: short timeout, output cap. Output over the
    /// cap answers an empty [`Status`] with [`Status::truncated`] set, never an error.
    ///
    /// No folders means the folder discovery started from when this is a parent repo (a
    /// dotfiles repo at `$HOME` must not be walked, nor its names listed, beyond the opened
    /// folder), else the whole work tree. A folder that is the work tree root reads the whole
    /// work tree, and so do more than [`STATUS_MAX_FOLDERS`] folders unless this is a parent
    /// repo (then they are read in chunks of that size); a folder outside it is
    /// [`GitError::OutsideRepo`]. Paths in the answer stay relative to the work tree root.
    pub fn status_in(&self, folders: &[PathBuf]) -> Result<Status> {
        self.status_with(folders, self.git.auto())
    }

    /// [`Repo::status_in`], stopped (answered [`GitError::Superseded`]) once `cancel` is set.
    pub fn status_in_cancellable(
        &self,
        folders: &[PathBuf],
        cancel: Arc<AtomicBool>,
    ) -> Result<Status> {
        self.status_with(folders, self.git.auto_cancellable(cancel))
    }

    fn status_with(&self, folders: &[PathBuf], lim: Limits) -> Result<Status> {
        let scope = self.status_scope(folders)?;
        if scope.len() <= STATUS_MAX_FOLDERS {
            return self.status_chunk(&scope, lim);
        }
        // A parent repo never widens past the opened folders: read them in chunks.
        let mut entries: Vec<StatusEntry> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for chunk in scope.chunks(STATUS_MAX_FOLDERS) {
            let part = self.status_chunk(chunk, lim.clone())?;
            if part.truncated() {
                return Ok(Status::new(Vec::new(), true));
            }
            let earlier = seen.clone();
            for e in part.entries() {
                if !earlier.contains(&e.path) {
                    seen.insert(e.path.clone());
                    entries.push(e.clone());
                }
            }
            if entries.len() > STATUS_MAX_ENTRIES {
                return Ok(Status::new(Vec::new(), true));
            }
        }
        Ok(Status::new(entries, false))
    }

    fn status_chunk(&self, scope: &[PathBuf], lim: Limits) -> Result<Status> {
        let mut args: Vec<&OsStr> = [
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=dirty",
        ]
        .map(os)
        .to_vec();
        if !scope.is_empty() {
            args.push(os("--"));
            args.extend(scope.iter().map(|p| p.as_os_str()));
        }
        match self.git.run_ok(self.workdir(), &args, None, lim) {
            Ok(out) => parse_status(&out, STATUS_MAX_ENTRIES),
            Err(GitError::TooLarge { .. }) => Ok(Status::new(Vec::new(), true)),
            Err(e) => Err(e),
        }
    }

    /// The repo-relative folders a status names after `--`; empty = the whole work tree.
    fn status_scope(&self, folders: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let start;
        let folders = if folders.is_empty() && self.is_parent_repo() {
            start = [self.start().to_path_buf()];
            &start[..]
        } else {
            folders
        };
        if folders.len() > STATUS_MAX_FOLDERS && !self.is_parent_repo() {
            return Ok(Vec::new());
        }
        let mut scope: Vec<PathBuf> = Vec::new();
        for f in folders {
            let abs = if f.is_absolute() {
                f.clone()
            } else {
                self.workdir().join(f)
            };
            if abs == self.workdir()
                || self.git.canonicalize(&abs)?.as_deref() == Some(self.workdir())
            {
                return Ok(Vec::new());
            }
            let rel = self.relative(&abs)?;
            if !scope.contains(&rel) {
                scope.push(rel);
            }
        }
        Ok(scope)
    }
}

/// Parse `git status --porcelain=v2 -z` output, keeping at most `max` entries.
pub(crate) fn parse_status(out: &[u8], max: usize) -> Result<Status> {
    let bad = |what: &str| parse_err("status", what);
    let mut entries = Vec::new();
    let mut truncated = false;
    let mut recs = fields(out).into_iter();
    while let Some(rec) = recs.next() {
        let Some(&kind) = rec.first() else {
            return Err(bad("empty record"));
        };
        let entry = match kind {
            b'#' => continue,
            b'1' => {
                let f = split(rec, 9).ok_or_else(|| bad("short changed record"))?;
                let (xy, sub) = (codes(f[1])?, sub_codes(f[2])?);
                StatusEntry {
                    path: path_of(f[8])?,
                    status: ordinary(xy, sub),
                    missing: xy[1] == b'D',
                }
            }
            b'2' => {
                let f = split(rec, 10).ok_or_else(|| bad("short rename record"))?;
                let xy = codes(f[1])?;
                sub_codes(f[2])?;
                let from = recs
                    .next()
                    .ok_or_else(|| bad("rename without its old path"))?;
                StatusEntry {
                    path: path_of(f[9])?,
                    status: FileStatus::Renamed {
                        from: path_of(from)?,
                    },
                    missing: xy[1] == b'D',
                }
            }
            b'u' => {
                let f = split(rec, 11).ok_or_else(|| bad("short unmerged record"))?;
                codes(f[1])?;
                sub_codes(f[2])?;
                StatusEntry {
                    path: path_of(f[10])?,
                    status: FileStatus::Conflict,
                    missing: false,
                }
            }
            b'?' | b'!' => {
                let path = rec
                    .strip_prefix(&[kind, b' '])
                    .ok_or_else(|| bad("short path record"))?;
                // A folder row (nested repository, ignored folder) ends with `/`.
                let path = path.strip_suffix(b"/").unwrap_or(path);
                StatusEntry {
                    path: path_of(path)?,
                    status: if kind == b'?' {
                        FileStatus::Untracked
                    } else {
                        FileStatus::Ignored
                    },
                    missing: false,
                }
            }
            _ => return Err(bad("unknown record type")),
        };
        if entries.len() == max {
            truncated = true;
            break;
        }
        entries.push(entry);
    }
    Ok(Status::new(entries, truncated))
}

/// The first `n - 1` space-separated fields of `rec` and the rest (the path, which may hold
/// spaces) as the last one.
fn split(rec: &[u8], n: usize) -> Option<Vec<&[u8]>> {
    let f: Vec<&[u8]> = rec.splitn(n, |&b| b == b' ').collect();
    (f.len() == n).then_some(f)
}

/// The `XY` field: two status letters.
fn codes(xy: &[u8]) -> Result<[u8; 2]> {
    match xy {
        [x, y] if b".MTADRCU".contains(x) && b".MTADRCU".contains(y) => Ok([*x, *y]),
        _ => Err(parse_err("status", "bad XY field")),
    }
}

/// The submodule field: `N...` for a plain path, `S<c><m><u>` for a submodule. True for a
/// submodule.
fn sub_codes(sub: &[u8]) -> Result<bool> {
    match sub {
        b"N..." => Ok(false),
        [b'S', ..] if sub.len() == 4 => Ok(true),
        _ => Err(parse_err("status", "bad submodule field")),
    }
}

fn path_of(p: &[u8]) -> Result<PathBuf> {
    if p.is_empty() || p[0] == b'/' {
        return Err(parse_err("status", "bad path"));
    }
    Ok(path_from(p))
}

/// The status of a `1` record (index and work tree letters, submodule flag).
fn ordinary([x, y]: [u8; 2], submodule: bool) -> FileStatus {
    if x == b'D' || y == b'D' {
        FileStatus::Deleted
    } else if x == b'A' {
        FileStatus::Added
    } else if submodule {
        FileStatus::SubmoduleChanged
    } else {
        FileStatus::Modified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "0123456789abcdef0123456789abcdef01234567";

    fn one(xy: &str, sub: &str, path: &str) -> String {
        format!("1 {xy} {sub} 100644 100644 100644 {H} {H} {path}\0")
    }

    fn parse(s: &[u8]) -> Status {
        parse_status(s, STATUS_MAX_ENTRIES).unwrap()
    }

    fn st(s: &Status, p: &str) -> Option<FileStatus> {
        s.get(Path::new(p)).cloned()
    }

    #[test]
    fn ordinary_records_map_to_one_status_each() {
        let out = [
            one(".M", "N...", "m.txt"),
            one("M.", "N...", "staged.txt"),
            one(".T", "N...", "type.txt"),
            one("A.", "N...", "new.txt"),
            one("AM", "N...", "new2.txt"),
            one("AD", "N...", "gone_new.txt"),
            one("D.", "N...", "rm.txt"),
            one(".D", "N...", "missing.txt"),
            one(".M", "SC..", "sub"),
            one("A.", "SC..", "sub_new"),
            one("D.", "SC..", "sub_gone"),
        ]
        .concat();
        let s = parse(out.as_bytes());
        use FileStatus::*;
        for (p, want) in [
            ("m.txt", Modified),
            ("staged.txt", Modified),
            ("type.txt", Modified),
            ("new.txt", Added),
            ("new2.txt", Added),
            ("gone_new.txt", Deleted),
            ("rm.txt", Deleted),
            ("missing.txt", Deleted),
            ("sub", SubmoduleChanged),
            ("sub_new", Added),
            ("sub_gone", Deleted),
        ] {
            assert_eq!(st(&s, p), Some(want), "{p}");
        }
        assert!(!s.truncated());
        assert_eq!(s.entries().len(), 11);
    }

    #[test]
    fn rename_record_carries_both_paths_with_spaces_and_newlines() {
        let out = format!(
            "2 R. N... 100644 100644 100644 {H} {H} R100 new dir/a b\nc.txt\0old dir/x y.txt\0{}",
            one(".M", "N...", "z")
        );
        let s = parse(out.as_bytes());
        assert_eq!(
            st(&s, "new dir/a b\nc.txt"),
            Some(FileStatus::Renamed {
                from: PathBuf::from("old dir/x y.txt")
            })
        );
        // The old path is not an entry; the record after it parses normally.
        assert_eq!(st(&s, "old dir/x y.txt"), None);
        assert_eq!(st(&s, "z"), Some(FileStatus::Modified));
        // Both folders the file moved between roll up.
        assert!(s.folder_changed(Path::new("new dir")));
        assert!(s.folder_changed(Path::new("old dir")));
    }

    #[test]
    fn a_rename_gone_from_the_work_tree_keeps_its_old_path() {
        let out = format!("2 RD N... 100644 100644 000000 {H} {H} R100 b/x\0a/x\0");
        let s = parse(out.as_bytes());
        let e = &s.entries()[0];
        assert_eq!(
            e.status,
            FileStatus::Renamed {
                from: PathBuf::from("a/x")
            }
        );
        assert!(e.missing);
        assert!(s.folder_changed(Path::new("a")));
        assert!(s.folder_changed(Path::new("b")));
        let plain = parse(one(".D", "N...", "gone").as_bytes());
        assert!(plain.entries()[0].missing);
        assert!(!parse(one(".M", "N...", "m").as_bytes()).entries()[0].missing);
    }

    #[test]
    fn a_rename_without_its_old_path_is_a_parse_error() {
        let out = format!("2 R. N... 100644 100644 100644 {H} {H} R100 a\0");
        assert!(matches!(
            parse_status(out.as_bytes(), 10),
            Err(GitError::Parse { .. })
        ));
    }

    #[test]
    fn unmerged_untracked_and_ignored_records() {
        let out = format!(
            "u UU N... 100644 100644 100644 100644 {H} {H} {H} c.txt\0? u dir/f\0? nested/\0! target/\0! x.log\0# branch.oid {H}\0"
        );
        let s = parse(out.as_bytes());
        assert_eq!(st(&s, "c.txt"), Some(FileStatus::Conflict));
        assert_eq!(st(&s, "u dir/f"), Some(FileStatus::Untracked));
        // A nested repository is one untracked folder row, without its trailing slash.
        assert_eq!(st(&s, "nested"), Some(FileStatus::Untracked));
        assert!(s.folder_changed(Path::new("nested")));
        assert_eq!(st(&s, "target"), Some(FileStatus::Ignored));
        assert_eq!(st(&s, "target/debug/x"), Some(FileStatus::Ignored));
        assert!(s.is_ignored(Path::new("target/debug")));
        assert!(!s.is_ignored(Path::new("targetx")));
        assert_eq!(st(&s, "x.log"), Some(FileStatus::Ignored));
        assert_eq!(
            s.changes().map(|e| e.path.clone()).collect::<Vec<_>>(),
            ["c.txt", "u dir/f", "nested"].map(PathBuf::from)
        );
    }

    #[test]
    fn non_utf8_paths_keep_their_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let s = parse(b"? caf\xe9/f\xff\0");
        let p = Path::new(std::ffi::OsStr::from_bytes(b"caf\xe9/f\xff"));
        assert_eq!(s.get(p), Some(&FileStatus::Untracked));
        assert!(s.folder_changed(Path::new(std::ffi::OsStr::from_bytes(b"caf\xe9"))));
    }

    #[test]
    fn folder_roll_up_counts_changes_never_ignored_rows() {
        let out = format!(
            "{}! a/ignored.log\0! skip/\0",
            one(".M", "N...", "a/b/c.txt")
        );
        let s = parse(out.as_bytes());
        for dir in ["", "a", "a/b"] {
            assert!(s.folder_changed(Path::new(dir)), "{dir:?}");
        }
        assert!(!s.folder_changed(Path::new("a/b/c")));
        assert!(!s.folder_changed(Path::new("skip")));
        assert!(!s.folder_changed(Path::new("b")));
        let only_ignored = parse(b"! skip/\0");
        assert!(!only_ignored.folder_changed(Path::new("")));
        assert!(!parse(b"").folder_changed(Path::new("")));
    }

    #[test]
    fn entries_over_the_cap_set_truncated() {
        let s = parse_status(b"? a\0? b\0? c\0", 2).unwrap();
        assert!(s.truncated());
        assert_eq!(s.entries().len(), 2);
        let s = parse_status(b"? a\0? b\0", 2).unwrap();
        assert!(!s.truncated());
    }

    #[test]
    fn malformed_records_are_parse_errors() {
        for bad in [
            &b"1 .M N... 100644 a\0"[..],
            b"1 XX N... 100644 100644 100644 h h p\0",
            b"1 .M Q... 100644 100644 100644 h h p\0",
            b"u UU N... 1 2 3\0",
            b"?\0",
            b"? \0",
            b"? /abs\0",
            b"z what\0",
            b"\0\0",
        ] {
            assert!(
                matches!(parse_status(bad, 10), Err(GitError::Parse { .. })),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
