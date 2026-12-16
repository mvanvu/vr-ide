//! Repository discovery, HEAD, upstream.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::cmd::Options;
use crate::exec::{Git, PathProbe, canonicalize_with, probe_with};
use crate::parse::{as_bytes, fields, is_oid, lossy, os, parse_err, path_from};
use crate::{GitError, Result};

/// One git work tree, found by [`Repo::discover`]. Cheap to clone.
#[derive(Clone)]
pub struct Repo {
    workdir: PathBuf,
    /// The canonical folder discovery started from (the path, or its parent for a file).
    start: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    pub(crate) git: Git,
}

impl std::fmt::Debug for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repo")
            .field("workdir", &self.workdir)
            .field("git_dir", &self.git_dir)
            .finish()
    }
}

/// What HEAD points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// On a branch; `oid` is `None` while the branch has no commit yet (unborn).
    Branch { name: String, oid: Option<String> },
    /// Detached at a commit.
    Detached { oid: String, short: String },
}

/// Commits ahead of and behind the upstream of the current branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AheadBehind {
    /// Short upstream name, e.g. `origin/main`.
    pub upstream: String,
    pub ahead: u32,
    pub behind: u32,
}

/// One index entry of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub oid: String,
    pub stage: u8,
}

impl Repo {
    /// The work tree containing `path` (a file or directory), or `None` when there is no git, the
    /// repo is bare, `path` is inside `.git`, git refuses the repo (owned by another user and not
    /// allowed by `safe.directory`), or the work tree is not an ancestor of `path`
    /// (`core.worktree` elsewhere). An error when git or a lookup of a path could not be run
    /// (a remote exec's link down, a call that timed out): what is there is then unknown.
    pub fn discover(path: &Path) -> Result<Option<Repo>> {
        Self::discover_with(path, Options::default())
    }

    pub fn discover_with(path: &Path, opts: Options) -> Result<Option<Repo>> {
        // Through the exec: the repo may be on another machine.
        let is_dir = probe_with(&opts, &[path])?
            .first()
            .is_some_and(|p| p.as_ref().is_some_and(|p| p.is_dir));
        let start = if is_dir {
            path.to_path_buf()
        } else {
            path.parent().unwrap_or(path).to_path_buf()
        };
        let Some(start) = canonicalize_with(&opts, &start)? else {
            return Ok(None);
        };
        let git = Git::new(opts)?;
        let args = [
            "rev-parse",
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ]
        .map(os);
        let out = git.run(&start, &args, None, git.auto())?;
        if out.code != 0 {
            return Ok(None);
        }
        let lines: Vec<&[u8]> = out
            .stdout
            .strip_suffix(b"\n")
            .unwrap_or(&out.stdout)
            .split(|&b| b == b'\n')
            .collect();
        if lines.len() != 5 || lines[0] != b"false" || lines[1] != b"true" {
            return Ok(None);
        }
        let (git_dir, common_dir, top) = (
            path_from(lines[2]),
            path_from(lines[3]),
            path_from(lines[4]),
        );
        let Some(top) = git.canonicalize(&top)? else {
            return Ok(None);
        };
        if !start.starts_with(&top) {
            return Ok(None);
        }
        git.watch_config(&git_dir, &common_dir);
        Ok(Some(Repo {
            workdir: top,
            start,
            git_dir,
            common_dir,
            git,
        }))
    }

    /// The work tree root (canonical).
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// Kill every git this repo (and every clone of it) is running, with its children, and
    /// refuse later reads with [`GitError::ShutDown`]. Call it on exit; dropping a
    /// [`crate::GitWorker`] calls it for the worker's repo.
    pub fn shutdown(&self) {
        self.git.shutdown();
    }

    /// The canonical folder discovery started from.
    pub(crate) fn start(&self) -> &Path {
        &self.start
    }

    /// True when this repo was found above the folder discovery started from (e.g. a dotfiles
    /// repo at `$HOME` for a workspace root without its own `.git`); the UI labels it "parent
    /// repo". Discovery resolved that folder already, so no lookup is made here.
    pub fn is_parent_repo(&self) -> bool {
        // Discovery keeps only repos whose work tree holds the start folder.
        self.start != self.workdir
    }

    /// The repo-relative form of `path` (absolute, or relative to the work tree). An error when
    /// the lookup of one of its folders could not be made: where the path leads is then unknown.
    pub fn relative(&self, path: &Path) -> Result<PathBuf> {
        let rel = if path.is_absolute() {
            let abs = canonical_lenient(&self.git, path)?;
            abs.strip_prefix(&self.workdir)
                .map(Path::to_path_buf)
                .map_err(|_| GitError::OutsideRepo(path.into()))?
        } else {
            path.to_path_buf()
        };
        let clean = rel.components().all(|c| matches!(c, Component::Normal(_)));
        if rel.as_os_str().is_empty() || !clean {
            return Err(GitError::OutsideRepo(path.into()));
        }
        Ok(rel)
    }

    /// Metadata of `paths` through the exec (the cache stamps of [`crate::GitWorker`]).
    pub(crate) fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        self.git.probe(paths)
    }

    pub(crate) fn run(&self, args: &[&OsStr]) -> Result<Vec<u8>> {
        self.git.run_ok(&self.workdir, args, None, self.git.auto())
    }

    pub(crate) fn run_code(&self, args: &[&OsStr]) -> Result<crate::cmd::Output> {
        self.git.run(&self.workdir, args, None, self.git.auto())
    }

    /// The branch HEAD is on (also when unborn) or the detached commit.
    pub fn head(&self) -> Result<Head> {
        let sym = self.run_code(&["symbolic-ref", "-q", "HEAD"].map(os))?;
        let oid = self.head_oid()?;
        if sym.code == 0 {
            let full = lossy(sym.stdout.trim_ascii_end());
            let name = full
                .strip_prefix("refs/heads/")
                .map(str::to_string)
                .unwrap_or(full);
            return Ok(Head::Branch { name, oid });
        }
        let oid = oid.ok_or_else(|| parse_err("rev-parse", "detached HEAD without a commit"))?;
        let short = self.run(&["rev-parse", "--short", "--verify", "-q", "HEAD"].map(os))?;
        Ok(Head::Detached {
            oid,
            short: lossy(short.trim_ascii_end()),
        })
    }

    pub(crate) fn head_oid(&self) -> Result<Option<String>> {
        let out = self.run_code(&["rev-parse", "--verify", "-q", "HEAD^{commit}"].map(os))?;
        let oid = lossy(out.stdout.trim_ascii_end());
        Ok((out.code == 0 && is_oid(&oid)).then_some(oid))
    }

    /// Ahead/behind of the current branch against its upstream; `None` when detached, unborn or
    /// without an upstream (or the upstream ref is missing). HEAD is not read here: git fails
    /// `@{upstream}` on a detached HEAD and `rev-list` on an unborn branch, so a `.git` change
    /// that asks [`Repo::head`] as well runs HEAD's reads once.
    pub fn ahead_behind(&self) -> Result<Option<AheadBehind>> {
        let up = self.run_code(
            &[
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{upstream}",
            ]
            .map(os),
        )?;
        if up.code != 0 {
            return Ok(None);
        }
        let upstream = lossy(up.stdout.trim_ascii_end());
        let counts = self.run_code(
            &[
                "rev-list",
                "--left-right",
                "--count",
                "HEAD...@{upstream}",
                "--",
            ]
            .map(os),
        )?;
        if counts.code != 0 {
            return Ok(None);
        }
        let text = lossy(counts.stdout.trim_ascii_end());
        let mut it = text.split('\t').map(str::parse::<u32>);
        match (it.next(), it.next()) {
            (Some(Ok(ahead)), Some(Ok(behind))) => Ok(Some(AheadBehind {
                upstream,
                ahead,
                behind,
            })),
            _ => Err(parse_err("rev-list", text)),
        }
    }

    /// Index entries of exactly `rel` (several stages when conflicted).
    pub(crate) fn index_entries(&self, rel: &Path) -> Result<Vec<IndexEntry>> {
        let out = self.run(&[
            os("ls-files"),
            os("-z"),
            os("--stage"),
            os("--"),
            rel.as_os_str(),
        ])?;
        let mut v = Vec::new();
        for rec in fields(&out) {
            // "<mode> <oid> <stage>\t<path>"
            let Some(tab) = rec.iter().position(|&b| b == b'\t') else {
                continue;
            };
            if &rec[tab + 1..] != as_bytes(rel) {
                continue;
            }
            let meta = lossy(&rec[..tab]);
            let mut parts = meta.split(' ');
            let (_, oid, stage) = (parts.next(), parts.next(), parts.next());
            if let (Some(oid), Some(Ok(stage))) = (oid, stage.map(str::parse::<u8>)) {
                v.push(IndexEntry {
                    oid: oid.to_string(),
                    stage,
                });
            }
        }
        Ok(v)
    }

    /// Raw bytes of a blob, bounded by the per-file cap.
    pub(crate) fn blob(&self, oid: &str) -> Result<Vec<u8>> {
        if !is_oid(oid) {
            return Err(GitError::NotACommit(oid.to_string()));
        }
        let lim = crate::cmd::Limits::new(self.git.opts().timeout, self.git.opts().max_file);
        self.git.run_ok(
            &self.workdir,
            &[os("cat-file"), os("blob"), os(oid)],
            None,
            lim,
        )
    }
}

/// Canonicalize what exists of `path`: a deleted file keeps its name under the canonical parent.
/// A folder that does not exist keeps the names it was given; a lookup that could not be made
/// is the error.
fn canonical_lenient(git: &Git, path: &Path) -> Result<PathBuf> {
    // The last component is kept as is: a tracked symlink names itself, not its target.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = match git.canonicalize(parent)? {
                Some(real) => real,
                None => canonical_lenient(git, parent)?,
            };
            Ok(parent.join(name))
        }
        _ => Ok(git
            .canonicalize(path)?
            .unwrap_or_else(|| path.to_path_buf())),
    }
}
