//! Typed git writes for the team orchestrator (threat model SEC-O1, SEC-O2, SEC-O3).
//!
//! The only API that changes a repo: a fixed set of verbs, each building its own argv from
//! validated values. There is no way to pass git options, `-c` config or environment from a
//! caller, and nothing here resets a project repo or adds everything. The one push is
//! [`WorkClone::push_rules_branch`] (D-WS2-8): a `team-rules/<n>` pull request branch of the
//! ai-dev-team work clone to the configured plugin URL, never forced; it and the clone's
//! `reset --keep` touch only that clone. Hooks
//! run as configured, except for the state folder move ([`GitWriter::move_dir`], D138), whose commit renames blobs HEAD
//! already has and is built with plumbing that runs none. vr-git stays the read-only side and
//! does not depend on this crate.
//!
//! Layout the verbs enforce (plan "Git writes"): task worktrees live at
//! `<repo>/.claude/worktrees/<name>` on a `team/...` branch; the one integration worktree is
//! `<repo>/.claude/worktrees/_integration`, always detached; the main worktree (`<repo>`) only
//! ever moves by `merge --ff-only`. Every verb that runs git inside a worktree first proves the
//! directory is a linked worktree of this repo, so a plain folder never falls through to the
//! main worktree.
//!
//! How hooks run: as configured, in the C locale (`LC_ALL=C`, no `LANGUAGE`), with
//! `GIT_LITERAL_PATHSPECS=1`, no network transport, and no terminal. Background work a hook
//! starts (`ctags &`) is left running as in a terminal commit; only a timeout kills git's
//! process group.

mod cmd;
mod plugin;
mod sign;
mod validate;
mod work;

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub use cmd::Options;
pub use plugin::{Fetched, PluginRepo, PluginUrl, TreeEntry};
pub use validate::{Branch, MainBranch, Oid};
pub use work::{RULES_BRANCH_PREFIX, WorkClone, WorkStatus};

use cmd::{Output, Runner};

/// Errors of a git write. A refusal never ran a writing git command.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WriteError {
    #[error("git was not found in PATH")]
    GitNotFound,
    #[error("refused: {0}")]
    Refused(String),
    /// [`GitWriter::move_dir`]: the folder to move was not there when the move started (moved
    /// or removed by someone else); nothing was changed.
    #[error("{0} does not exist; nothing was moved")]
    Missing(String),
    #[error("the main worktree is on {found}, not refs/heads/{expected}; nothing was changed")]
    WrongHead { expected: String, found: String },
    #[error(
        "the main worktree switched to {found} while refs/heads/{expected} was fast-forwarded; \
         check the reflog of the branch that moved"
    )]
    HeadMoved { expected: String, found: String },
    #[error("local changes in the main worktree would be overwritten; nothing was forced: {0}")]
    Dirty(String),
    #[error("not a fast-forward of the main branch (it moved); rebuild from it: {0}")]
    NotFastForward(String),
    #[error("merge conflict: {0}")]
    Conflict(String),
    /// The remote's branch holds commits the pushed one does not contain: the push was
    /// rejected as not a fast-forward and nothing was forced.
    #[error(
        "the remote's branch has commits this one does not (rejected, not a fast-forward): {0}"
    )]
    PushRejected(String),
    #[error(
        "commit.gpgSign is set but signing cannot run without a prompt ({0}); unlock the key in \
         its agent or turn off commit.gpgSign for this repo"
    )]
    Signing(String),
    #[error("git {cmd} failed (exit {code}): {stderr}")]
    Failed {
        cmd: String,
        code: i32,
        stderr: String,
    },
    #[error("git {0} timed out")]
    Timeout(String),
    #[error("{0}")]
    Io(String),
}

pub type Result<T> = std::result::Result<T, WriteError>;

/// Directory name of the integration worktree.
pub const INTEGRATION: &str = "_integration";

fn os(s: &str) -> &OsStr {
    OsStr::new(s)
}

/// Which worktree a verb may run in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A task worktree: its HEAD must be a `team/` branch.
    Task,
    /// The integration worktree.
    Integration,
    /// Either (worktree_remove).
    Any,
}

/// Git writes on one repo, opened at its main worktree.
#[derive(Debug, Clone)]
pub struct GitWriter {
    root: PathBuf,
    /// Canonical common git dir of the repo.
    common: PathBuf,
    runner: Runner,
}

impl GitWriter {
    /// Open the repo whose main worktree top is `root` (absolute). A linked worktree, a
    /// subdirectory or a bare repo is refused.
    pub fn open(root: &Path, opts: Options) -> Result<GitWriter> {
        if !root.is_absolute() {
            return Err(WriteError::Refused(format!("{root:?} is not absolute")));
        }
        let runner = Runner::new(opts)?;
        let root = root
            .canonicalize()
            .map_err(|e| WriteError::Refused(format!("{root:?}: {e}")))?;
        let dirs = git_dirs(&runner, &root)?;
        if dirs.top != root {
            return Err(WriteError::Refused(format!(
                "{root:?} is not the top of its work tree"
            )));
        }
        if dirs.git_dir != dirs.common {
            return Err(WriteError::Refused(format!(
                "{root:?} is a linked worktree, not the main one"
            )));
        }
        Ok(GitWriter {
            root,
            common: dirs.common,
            runner,
        })
    }

    /// The main worktree (canonical).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/.claude/worktrees`.
    pub fn worktrees_dir(&self) -> PathBuf {
        self.root.join(".claude").join("worktrees")
    }

    /// `<root>/.claude/worktrees/_integration`.
    pub fn integration_path(&self) -> PathBuf {
        self.worktrees_dir().join(INTEGRATION)
    }

    /// `git worktree add -b <branch> <path> <base>`: a new task worktree on a new branch.
    pub fn worktree_add(&self, path: &Path, branch: &Branch, base: &Oid) -> Result<()> {
        let path = self.worktree_path(path, false)?;
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(WriteError::Refused(format!("{path:?} already exists")));
        }
        self.commit_exists(base)?;
        let out = self.runner.git(
            &self.root,
            &[
                os("worktree"),
                os("add"),
                os("-b"),
                os(branch.as_str()),
                os("--"),
                path.as_os_str(),
                os(base.as_str()),
            ],
        )?;
        ok(out, "worktree add").map(drop)
    }

    /// `git worktree remove <path>` without `--force`: git refuses a dirty worktree.
    pub fn worktree_remove(&self, path: &Path) -> Result<()> {
        let path = self.worktree_path(path, true)?;
        self.linked_worktree(&path, Kind::Any)?;
        let out = self.runner.git(
            &self.root,
            &[os("worktree"), os("remove"), os("--"), path.as_os_str()],
        )?;
        ok(out, "worktree remove").map(drop)
    }

    /// Put the integration worktree on `oid`, detached (created on first use). Never forced: a
    /// leftover merge must be aborted first.
    pub fn checkout_detach(&self, oid: &Oid) -> Result<()> {
        self.commit_exists(oid)?;
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        let out = if std::fs::symlink_metadata(&path).is_err() {
            self.runner.git(
                &self.root,
                &[
                    os("worktree"),
                    os("add"),
                    os("--detach"),
                    os("--"),
                    path.as_os_str(),
                    os(oid.as_str()),
                ],
            )?
        } else {
            self.linked_worktree(&path, Kind::Integration)?;
            self.runner
                .git(&path, &[os("checkout"), os("--detach"), os(oid.as_str())])?
        };
        ok(out, "checkout").map(drop)
    }

    /// Commit exactly `paths` (repo-relative files, never directories) in the task worktree
    /// `worktree`: `git add -- paths` then `git commit --only -- paths`. Other changed or
    /// staged files stay uncommitted. Hooks and filters run as configured. Returns the new
    /// HEAD.
    pub fn commit_files<P: AsRef<Path>>(
        &self,
        worktree: &Path,
        paths: &[P],
        message: &str,
    ) -> Result<Oid> {
        let wt = self.worktree_path(worktree, false)?;
        let message = validate::message(message)?;
        if paths.is_empty() {
            return Err(WriteError::Refused("no files to commit".into()));
        }
        if paths.len() > 4096 {
            return Err(WriteError::Refused("over 4096 files in one commit".into()));
        }
        let paths: Vec<PathBuf> = paths
            .iter()
            .map(|p| validate::rel_path(&wt, p.as_ref()))
            .collect::<Result<_>>()?;
        self.linked_worktree(&wt, Kind::Task)?;
        self.check_missing_paths(&wt, &paths)?;
        let signing = sign::enabled(&self.runner, &wt)?;
        if signing {
            sign::probe(&self.runner, &wt)?;
        }
        let mut add: Vec<&OsStr> = vec![os("add"), os("--")];
        add.extend(paths.iter().map(|p| p.as_os_str()));
        ok(self.runner.git(&wt, &add)?, "add")?;
        let msg = message_file(message)?;
        let mut commit: Vec<&OsStr> = vec![
            os("commit"),
            os("--only"),
            os("-F"),
            msg.path().as_os_str(),
            os("--"),
        ];
        commit.extend(paths.iter().map(|p| p.as_os_str()));
        let out = self.runner.git(&wt, &commit)?;
        if out.code != 0 && signing && sign::is_sign_failure(&out.stderr) {
            return Err(WriteError::Signing(out.stderr));
        }
        ok(out, "commit")?;
        self.head(&wt)
    }

    /// Read only: the files the index of the main worktree tracks under the directory `dir`
    /// (repo-relative), sorted. A `dir` that is a symlink is refused, never followed.
    pub fn tracked_files(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        use std::os::unix::ffi::OsStrExt;
        let dir = validate::dir_path(&self.root, dir)?;
        let out = ok(
            self.runner.git(
                &self.root,
                &[os("ls-files"), os("-z"), os("--"), dir.as_os_str()],
            )?,
            "ls-files",
        )?;
        let mut files: Vec<PathBuf> = out
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect();
        files.sort();
        Ok(files)
    }

    /// Moves the directory `from` to `to` (repo-relative, `to` absent) in the main worktree
    /// with `git mv`, then commits the rename and nothing else: the commit is HEAD's tree with
    /// HEAD's entries under `from` renamed under `to`, built in a private index, so other
    /// staged or unstaged changes (inside the folder too) stay as they were, at their new
    /// paths. Untracked and ignored files move with the folder.
    ///
    /// The commit is made with `write-tree` and `commit-tree -p <HEAD>` (signed with `-S` when
    /// `commit.gpgSign` is on) and lands with `update-ref HEAD <new> <old>`, which fails when
    /// HEAD moved meanwhile. No commit hook runs (D138): the commit only renames blobs HEAD
    /// already has. The `reference-transaction` hook, a guard on refs rather than on content,
    /// still runs with the ref update. A move that took the folder inside a `to` made
    /// meanwhile, or a refused ref update, moves the folder back and is refused.
    ///
    /// Returns the new HEAD, or `None` when HEAD has nothing under `from` but the index does
    /// (a folder staged and never committed): it is moved in the index only, with no commit.
    pub fn move_dir(&self, from: &Path, to: &Path, message: &str) -> Result<Option<Oid>> {
        use std::os::unix::ffi::OsStrExt;
        let message = validate::message(message)?;
        let from = validate::dir_path(&self.root, from)?;
        let to = validate::dir_path(&self.root, to)?;
        match std::fs::symlink_metadata(self.root.join(&from)) {
            Ok(m) if m.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(WriteError::Missing(format!("{from:?}")));
            }
            _ => {
                return Err(WriteError::Refused(format!(
                    "{from:?} is not a directory here"
                )));
            }
        }
        if std::fs::symlink_metadata(self.root.join(&to)).is_ok() {
            return Err(WriteError::Refused(format!("{to:?} already exists")));
        }
        if self.has_unmerged(&self.root)? {
            return Err(WriteError::Refused(
                "the index has unmerged entries; nothing was moved".into(),
            ));
        }
        let head = self.head(&self.root)?;
        let listed = ok(
            self.runner.git(
                &self.root,
                &[
                    os("ls-tree"),
                    os("-r"),
                    os("-z"),
                    os("--full-tree"),
                    os(head.as_str()),
                    os("--"),
                    from.as_os_str(),
                ],
            )?,
            "ls-tree",
        )?;
        // Each entry is `<mode> <type> <oid>\t<path>`; the paths all start with `from/`.
        let prefix = from.as_os_str().as_bytes();
        let mut info = Vec::new();
        for entry in listed.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                return Err(WriteError::Io("ls-tree: entry without a path".into()));
            };
            let (meta, path) = (&entry[..tab], &entry[tab + 1..]);
            let mut fields = meta.split(|&b| b == b' ');
            let (Some(mode), Some(_), Some(oid)) = (fields.next(), fields.next(), fields.next())
            else {
                return Err(WriteError::Io("ls-tree: short entry".into()));
            };
            let Some(rest) = path
                .strip_prefix(prefix)
                .filter(|r| r.first() == Some(&b'/'))
            else {
                return Err(WriteError::Io("ls-tree: entry outside the folder".into()));
            };
            // Mode 0 removes the old path from the private index; the second line adds it
            // under the new name with the blob HEAD has.
            info.extend_from_slice(b"0 ");
            info.extend(std::iter::repeat_n(b'0', oid.len()));
            info.push(b'\t');
            info.extend_from_slice(path);
            info.push(0);
            info.extend_from_slice(mode);
            info.push(b' ');
            info.extend_from_slice(oid);
            info.push(b'\t');
            info.extend_from_slice(to.as_os_str().as_bytes());
            info.extend_from_slice(rest);
            info.push(0);
        }
        if info.is_empty() {
            if self.tracked_files(&from)?.is_empty() {
                return Err(WriteError::Refused(format!(
                    "nothing under {from:?} is tracked; nothing was moved"
                )));
            }
            self.mv_checked(&from, &to)?;
            return Ok(None);
        }
        let signing = sign::enabled(&self.runner, &self.root)?;
        if signing {
            sign::probe(&self.runner, &self.root)?;
        }
        let scratch = tempfile::Builder::new()
            .prefix("vr-git-write-index-")
            .tempdir()
            .map_err(|e| WriteError::Io(format!("index dir: {e}")))?;
        let index = scratch.path().join("index");
        ok(
            self.runner.git_index(
                &self.root,
                Some(&index),
                &[os("read-tree"), os(head.as_str())],
                None,
            )?,
            "read-tree",
        )?;
        ok(
            self.runner.git_index(
                &self.root,
                Some(&index),
                &[os("update-index"), os("-z"), os("--index-info")],
                Some(&info),
            )?,
            "update-index",
        )?;
        let tree = ok(
            self.runner
                .git_index(&self.root, Some(&index), &[os("write-tree")], None)?,
            "write-tree",
        )?;
        // A tree id has the same form as a commit id.
        let tree = Oid::new(String::from_utf8_lossy(&tree).trim())?;
        // commit-tree keeps the message as given; end it with one newline as `git commit` does.
        let msg = message_file(&format!("{}\n", message.trim_end()))?;
        let mut commit: Vec<&OsStr> = vec![
            os("commit-tree"),
            os("-p"),
            os(head.as_str()),
            os("-F"),
            msg.path().as_os_str(),
        ];
        // commit-tree ignores commit.gpgSign, so the repo's choice is passed on explicitly.
        if signing {
            commit.push(os("-S"));
        }
        commit.push(os(tree.as_str()));
        let out = self.runner.git(&self.root, &commit)?;
        if out.code != 0 && signing && sign::is_sign_failure(&out.stderr) {
            return Err(WriteError::Signing(out.stderr));
        }
        let new = Oid::new(String::from_utf8_lossy(&ok(out, "commit-tree")?).trim())?;
        self.mv_checked(&from, &to)?;
        let reason = format!("commit: {}", message.lines().next().unwrap_or_default());
        // Compare-and-swap: refused by git when HEAD is no longer `head`.
        let out = self.runner.git(
            &self.root,
            &[
                os("update-ref"),
                os("-m"),
                os(&reason),
                os("HEAD"),
                os(new.as_str()),
                os(head.as_str()),
            ],
        )?;
        if out.code != 0 {
            let back = self.mv_back(&to, &from);
            return Err(WriteError::Refused(format!(
                "the update of HEAD was refused (HEAD changed meanwhile, or a \
                 reference-transaction hook said no); nothing was committed and {back}: {}",
                out.stderr
            )));
        }
        Ok(Some(new))
    }

    /// `git mv from to`, then proof that the folder landed at `to` itself: the directory at
    /// `to` must be the one that was at `from` (same device and inode). A `to` made after the
    /// caller's absence check takes the folder inside it, which is moved back and refused.
    fn mv_checked(&self, from: &Path, to: &Path) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| {
            std::fs::symlink_metadata(self.root.join(p))
                .ok()
                .map(|m| (m.dev(), m.ino()))
        };
        let Some(folder) = id(from) else {
            return Err(WriteError::Missing(format!("{from:?}")));
        };
        let out = self.runner.git(
            &self.root,
            &[os("mv"), os("--"), from.as_os_str(), to.as_os_str()],
        )?;
        if out.code != 0 && id(from).is_none() {
            return Err(WriteError::Missing(format!("{from:?}")));
        }
        ok(out, "mv")?;
        if id(to) == Some(folder) {
            return Ok(());
        }
        if let Some(name) = from.file_name() {
            let inside = to.join(name);
            if id(&inside) == Some(folder) {
                let back = self.mv_back(&inside, from);
                return Err(WriteError::Refused(format!(
                    "{to:?} already exists (made meanwhile); {back}"
                )));
            }
        }
        Err(WriteError::Refused(format!(
            "{from:?} is not at {to:?} after git mv; check both"
        )))
    }

    /// Undoes a move with `git mv now back`; says where the folder is.
    fn mv_back(&self, now: &Path, back: &Path) -> String {
        match self.runner.git(
            &self.root,
            &[os("mv"), os("--"), now.as_os_str(), back.as_os_str()],
        ) {
            Ok(o) if o.code == 0 => format!("the folder is back at {back:?}"),
            _ => format!("the folder could not be moved back from {now:?} to {back:?}"),
        }
    }

    /// `git merge --no-ff <branch>` in the integration worktree. A conflict (unmerged index
    /// entries) is [`WriteError::Conflict`]; call [`GitWriter::merge_abort`] next. A merge a
    /// hook or the signer stopped is [`WriteError::Failed`] / [`WriteError::Signing`], with the
    /// worktree already cleaned up. Returns the merge commit.
    pub fn merge_no_ff(&self, branch: &Branch, message: &str) -> Result<Oid> {
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        let message = validate::message(message)?;
        self.linked_worktree(&path, Kind::Integration)?;
        let signing = sign::enabled(&self.runner, &path)?;
        if signing {
            sign::probe(&self.runner, &path)?;
        }
        let full = branch.full_ref();
        let msg = message_file(message)?;
        let out = self.runner.git(
            &path,
            &[
                os("merge"),
                os("--no-ff"),
                os("-F"),
                msg.path().as_os_str(),
                os("--end-of-options"),
                os(&full),
            ],
        )?;
        if out.code != 0 {
            if self.has_unmerged(&path)? {
                let all = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), out.stderr);
                return Err(WriteError::Conflict(all.trim().to_string()));
            }
            // Stopped without a conflict (a hook said no, or signing failed after the probe):
            // git may have left MERGE_HEAD; clear it so the worktree is ready for the next run.
            if self.merge_head_present(&path)? {
                let _ = self.runner.git(&path, &[os("merge"), os("--abort")])?;
            }
            if signing && sign::is_sign_failure(&out.stderr) {
                return Err(WriteError::Signing(out.stderr));
            }
        }
        ok(out, "merge")?;
        self.head(&path)
    }

    /// `git merge --abort` in the integration worktree.
    pub fn merge_abort(&self) -> Result<()> {
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        self.linked_worktree(&path, Kind::Integration)?;
        ok(
            self.runner.git(&path, &[os("merge"), os("--abort")])?,
            "merge --abort",
        )
        .map(drop)
    }

    /// Fast-forward the main worktree to `oid`: refused unless its HEAD is
    /// `refs/heads/<main>`; git's refusal over local changes is [`WriteError::Dirty`] and a
    /// moved main branch is [`WriteError::NotFastForward`]. Never forced.
    ///
    /// The HEAD check and the merge are two git calls. HEAD is read again afterwards: a switch
    /// in between is reported as [`WriteError::HeadMoved`] (the branch it switched to was the
    /// one fast-forwarded; its reflog has the old value).
    pub fn ff_only(&self, main: &MainBranch, oid: &Oid) -> Result<()> {
        self.commit_exists(oid)?;
        let expected = format!("refs/heads/{}", main.as_str());
        if let Some(found) = self.main_head_other_than(&expected)? {
            return Err(WriteError::WrongHead {
                expected: main.as_str().to_string(),
                found,
            });
        }
        let out = self.runner.git(
            &self.root,
            &[
                os("merge"),
                os("--ff-only"),
                os("--end-of-options"),
                os(oid.as_str()),
            ],
        )?;
        if out.code != 0 {
            // Messages are in the C locale (cmd::FIXED_ENV).
            let all = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), out.stderr);
            let msg = all.trim().to_string();
            if all.contains("would be overwritten") || all.contains("Please commit your changes") {
                return Err(WriteError::Dirty(msg));
            }
            if all.contains("Not possible to fast-forward") {
                return Err(WriteError::NotFastForward(msg));
            }
        }
        ok(out, "merge --ff-only")?;
        if let Some(found) = self.main_head_other_than(&expected)? {
            return Err(WriteError::HeadMoved {
                expected: main.as_str().to_string(),
                found,
            });
        }
        Ok(())
    }

    /// `git branch -d <branch>` (never `-D`): git refuses an unmerged branch or one checked out
    /// in a worktree.
    pub fn branch_delete(&self, branch: &Branch) -> Result<()> {
        ok(
            self.runner.git(
                &self.root,
                &[os("branch"), os("-d"), os("--"), os(branch.as_str())],
            )?,
            "branch -d",
        )
        .map(drop)
    }

    /// Read only: the commit `refs/heads/<main>` points at (the base of a new task worktree).
    pub fn branch_oid(&self, main: &MainBranch) -> Result<Oid> {
        let spec = format!("refs/heads/{}^{{commit}}", main.as_str());
        let out = self.runner.git(
            &self.root,
            &[
                os("rev-parse"),
                os("--verify"),
                os("--quiet"),
                os("--end-of-options"),
                os(&spec),
            ],
        )?;
        if out.code != 0 {
            return Err(WriteError::Refused(format!(
                "branch {} has no commit here",
                main.as_str()
            )));
        }
        Oid::new(String::from_utf8_lossy(&out.stdout).trim())
    }

    /// Read only: the files of the task worktree `worktree` that differ from its HEAD, staged
    /// or not, untracked ones included one by one, repo-relative and sorted. Ignored files and
    /// submodules are left out; a rename is its deletion plus its new file. These are the
    /// candidates of [`GitWriter::commit_files`]; the caller picks the ones in its scope.
    pub fn changed_files(&self, worktree: &Path) -> Result<Vec<PathBuf>> {
        use std::os::unix::ffi::OsStrExt;
        let wt = self.worktree_path(worktree, false)?;
        self.linked_worktree(&wt, Kind::Task)?;
        let out = ok(
            self.runner.git(
                &wt,
                &[
                    // A read: never take index.lock to refresh the index, so a worker's own git
                    // command in the worktree does not fail on the lock.
                    os("--no-optional-locks"),
                    os("status"),
                    os("--porcelain=v1"),
                    os("-z"),
                    os("--untracked-files=all"),
                    os("--no-renames"),
                    os("--ignore-submodules=all"),
                ],
            )?,
            "status",
        )?;
        // Each entry is `XY <path>`; with --no-renames no entry carries a second path.
        let mut files: Vec<PathBuf> = out
            .split(|&b| b == 0)
            .filter_map(|e| e.get(3..))
            .filter(|p| !p.is_empty() && !p.ends_with(b"/"))
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Read only: the branch the task worktree `worktree` is on (`refs/heads/team/...`) and the
    /// commit its HEAD names.
    pub fn task_head(&self, worktree: &Path) -> Result<(String, Oid)> {
        let wt = self.worktree_path(worktree, false)?;
        self.linked_worktree(&wt, Kind::Task)?;
        let out = ok(
            self.runner
                .git(&wt, &[os("symbolic-ref"), os("-q"), os("HEAD")])?,
            "symbolic-ref",
        )?;
        let head_ref = String::from_utf8_lossy(&out).trim().to_string();
        Ok((head_ref, self.head(&wt)?))
    }

    /// Read only: the files that differ between `base` and the tip of `branch`, repo-relative
    /// and sorted (a rename is its deletion plus its new file). Refused unless `base` is an
    /// ancestor of the tip, so the list is everything the branch would bring on top of `base`.
    pub fn changed_between(&self, base: &Oid, branch: &Branch) -> Result<(Oid, Vec<PathBuf>)> {
        use std::os::unix::ffi::OsStrExt;
        self.commit_exists(base)?;
        let tip_spec = format!("{}^{{commit}}", branch.full_ref());
        let out = self.runner.git(
            &self.root,
            &[
                os("rev-parse"),
                os("--verify"),
                os("--quiet"),
                os("--end-of-options"),
                os(&tip_spec),
            ],
        )?;
        if out.code != 0 {
            return Err(WriteError::Refused(format!(
                "branch {branch} does not exist"
            )));
        }
        let tip = Oid::new(String::from_utf8_lossy(&out.stdout).trim())?;
        let anc = self.runner.git(
            &self.root,
            &[
                os("merge-base"),
                os("--is-ancestor"),
                os(base.as_str()),
                os(tip.as_str()),
            ],
        )?;
        if anc.code != 0 {
            return Err(WriteError::Refused(format!(
                "{base} is not an ancestor of {branch}"
            )));
        }
        let out = ok(
            self.runner.git(
                &self.root,
                &[
                    os("diff"),
                    os("--name-only"),
                    os("-z"),
                    os("--no-renames"),
                    os("--no-ext-diff"),
                    os("--no-textconv"),
                    os(base.as_str()),
                    os(tip.as_str()),
                    os("--"),
                ],
            )?,
            "diff",
        )?;
        let mut files: Vec<PathBuf> = out
            .split(|&b| b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect();
        files.sort();
        files.dedup();
        Ok((tip, files))
    }

    /// Put the integration worktree on `oid`, discarding whatever is in it: `checkout --force
    /// --detach <oid>` then `clean -f -d` (ignored files such as its reused `target/` stay).
    /// Only the integration worktree, which vr-ide owns and where nobody works by hand; a
    /// leftover merge is aborted first. Used when [`GitWriter::checkout_detach`] cannot run
    /// because a gate left changes behind, so that one bad run never blocks later merges.
    pub fn integration_restore(&self, oid: &Oid) -> Result<()> {
        self.commit_exists(oid)?;
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        if std::fs::symlink_metadata(&path).is_err() {
            return self.checkout_detach(oid);
        }
        self.linked_worktree(&path, Kind::Integration)?;
        if self.merge_head_present(&path)? {
            let _ = self.runner.git(&path, &[os("merge"), os("--abort")])?;
        }
        ok(
            self.runner.git(
                &path,
                &[
                    os("checkout"),
                    os("--force"),
                    os("--detach"),
                    os(oid.as_str()),
                ],
            )?,
            "checkout --force",
        )?;
        ok(
            self.runner
                .git(&path, &[os("clean"), os("-f"), os("-d"), os("--")])?,
            "clean",
        )
        .map(drop)
    }

    /// Read only: what differs from HEAD in the integration worktree (tracked changes and
    /// untracked files, ignored ones left out), as `XY path` lines. Empty when it is clean or
    /// does not exist yet.
    pub fn integration_status(&self) -> Result<Vec<String>> {
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(Vec::new());
        }
        self.linked_worktree(&path, Kind::Integration)?;
        self.status_lines(&path)
    }

    /// Read only: the commit the integration worktree's HEAD is on, or `None` when it does not
    /// exist yet or HEAD names no commit.
    pub fn integration_head(&self) -> Result<Option<Oid>> {
        let path = self.integration_path();
        self.check_worktrees_dir()?;
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(None);
        }
        self.linked_worktree(&path, Kind::Integration)?;
        let out = self.runner.git(
            &path,
            &[
                os("rev-parse"),
                os("--verify"),
                os("--quiet"),
                os("--end-of-options"),
                os("HEAD^{commit}"),
            ],
        )?;
        if out.code != 0 {
            return Ok(None);
        }
        Oid::new(String::from_utf8_lossy(&out.stdout).trim()).map(Some)
    }

    /// Read only: what differs from HEAD in the main worktree (tracked changes and untracked
    /// files, ignored ones left out), as repo-relative paths.
    pub fn main_changes(&self) -> Result<Vec<PathBuf>> {
        Ok(self
            .status_lines(&self.root)?
            .iter()
            .filter_map(|l| l.get(3..))
            // A nested repository or linked worktree inside it is listed as `dir/`; not a file.
            .filter(|p| !p.is_empty() && !p.ends_with('/'))
            .map(PathBuf::from)
            .collect())
    }

    /// Read only: the main worktree's HEAD ref (`refs/heads/...`), or `None` when detached.
    pub fn main_head(&self) -> Result<Option<String>> {
        let out = self
            .runner
            .git(&self.root, &[os("symbolic-ref"), os("-q"), os("HEAD")])?;
        Ok((out.code == 0).then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()))
    }

    /// Read only: whether commit `ancestor` is `descendant` or one of its ancestors.
    pub fn is_ancestor(&self, ancestor: &Oid, descendant: &Oid) -> Result<bool> {
        self.commit_exists(ancestor)?;
        self.commit_exists(descendant)?;
        let out = self.runner.git(
            &self.root,
            &[
                os("merge-base"),
                os("--is-ancestor"),
                os(ancestor.as_str()),
                os(descendant.as_str()),
            ],
        )?;
        match out.code {
            0 => Ok(true),
            1 => Ok(false),
            _ => ok(out, "merge-base").map(|_| false),
        }
    }

    /// Read only: the files that differ between commits `a` and `b` (trees only), sorted.
    pub fn diff_files(&self, a: &Oid, b: &Oid) -> Result<Vec<PathBuf>> {
        use std::os::unix::ffi::OsStrExt;
        self.commit_exists(a)?;
        self.commit_exists(b)?;
        let out = ok(
            self.runner.git(
                &self.root,
                &[
                    os("diff"),
                    os("--name-only"),
                    os("-z"),
                    os("--no-renames"),
                    os("--no-ext-diff"),
                    os("--no-textconv"),
                    os(a.as_str()),
                    os(b.as_str()),
                    os("--"),
                ],
            )?,
            "diff",
        )?;
        let mut files: Vec<PathBuf> = out
            .split(|&b| b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// `status --porcelain -z` lines of the worktree at `path` (no index refresh).
    fn status_lines(&self, path: &Path) -> Result<Vec<String>> {
        let out = ok(
            self.runner.git(
                path,
                &[
                    os("--no-optional-locks"),
                    os("status"),
                    os("--porcelain=v1"),
                    os("-z"),
                    os("--untracked-files=all"),
                    os("--no-renames"),
                    os("--ignore-submodules=all"),
                ],
            )?,
            "status",
        )?;
        Ok(out
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect())
    }

    /// Read only: the parents of commit `oid`, in order (a merge commit's second parent is the
    /// branch it merged).
    pub fn parents(&self, oid: &Oid) -> Result<Vec<Oid>> {
        self.commit_exists(oid)?;
        let out = ok(
            self.runner.git(
                &self.root,
                &[
                    os("rev-list"),
                    os("--parents"),
                    os("--max-count=1"),
                    os("--end-of-options"),
                    os(oid.as_str()),
                ],
            )?,
            "rev-list",
        )?;
        String::from_utf8_lossy(&out)
            .split_whitespace()
            .skip(1)
            .map(Oid::new)
            .collect()
    }

    /// `None` when the main worktree's HEAD is `expected`, else what it is.
    fn main_head_other_than(&self, expected: &str) -> Result<Option<String>> {
        let out = self
            .runner
            .git(&self.root, &[os("symbolic-ref"), os("-q"), os("HEAD")])?;
        let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(if out.code != 0 {
            Some("a detached HEAD".into())
        } else if head != expected {
            Some(head)
        } else {
            None
        })
    }

    /// Whether the index of `path` has unmerged entries (a real conflict).
    fn has_unmerged(&self, path: &Path) -> Result<bool> {
        let unmerged = self
            .runner
            .git(path, &[os("ls-files"), os("-u"), os("-z")])?;
        Ok(unmerged.code == 0 && !unmerged.stdout.is_empty())
    }

    fn merge_head_present(&self, path: &Path) -> Result<bool> {
        let out = self.runner.git(
            path,
            &[os("rev-parse"), os("-q"), os("--verify"), os("MERGE_HEAD")],
        )?;
        Ok(out.code == 0)
    }

    /// Paths missing from the worktree may only be single files git tracks (a deletion is
    /// committed by naming the file). A missing path that is a tracked directory, or that git
    /// does not know, is refused: `git add -- <dir>` would stage every deletion under it.
    fn check_missing_paths(&self, wt: &Path, paths: &[PathBuf]) -> Result<()> {
        let missing: Vec<&PathBuf> = paths
            .iter()
            .filter(|p| std::fs::symlink_metadata(wt.join(p)).is_err())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let mut args: Vec<&OsStr> = vec![os("ls-files"), os("-z"), os("--")];
        args.extend(missing.iter().map(|p| p.as_os_str()));
        let tracked = ok(self.runner.git(wt, &args)?, "ls-files")?;
        let entries: Vec<&[u8]> = tracked
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .collect();
        for p in missing {
            let name = p.as_os_str().as_encoded_bytes();
            let mut under = name.to_vec();
            under.push(b'/');
            if entries.iter().any(|e| e.starts_with(&under)) {
                return Err(WriteError::Refused(format!(
                    "path {p:?} is a deleted directory; name its files"
                )));
            }
            if !entries.contains(&name) {
                return Err(WriteError::Refused(format!(
                    "path {p:?} is neither in the worktree nor a tracked file"
                )));
            }
        }
        Ok(())
    }

    fn head(&self, cwd: &Path) -> Result<Oid> {
        let out = ok(
            self.runner
                .git(cwd, &[os("rev-parse"), os("--verify"), os("HEAD")])?,
            "rev-parse",
        )?;
        Oid::new(String::from_utf8_lossy(&out).trim())
    }

    fn commit_exists(&self, oid: &Oid) -> Result<()> {
        let spec = format!("{}^{{commit}}", oid.as_str());
        let out = self.runner.git(
            &self.root,
            &[
                os("rev-parse"),
                os("--verify"),
                os("--quiet"),
                os("--end-of-options"),
                os(&spec),
            ],
        )?;
        if out.code != 0 {
            return Err(WriteError::Refused(format!("{oid} is not a commit here")));
        }
        Ok(())
    }

    /// `path` must be a linked worktree of this repo, at its own top: git, run there, must not
    /// find the main worktree (a plain directory, or one whose `.git` file is gone, would).
    /// A task worktree must also be on a `team/` branch; the integration one must be the
    /// integration path.
    fn linked_worktree(&self, path: &Path, kind: Kind) -> Result<()> {
        self.existing_dir(path)?;
        let refuse = |why: &str| Err(WriteError::Refused(format!("{path:?} {why}")));
        let Ok(canon) = path.canonicalize() else {
            return refuse("cannot be resolved");
        };
        let dirs = git_dirs(&self.runner, path)?;
        if dirs.top != canon {
            return refuse("is not a worktree of its own (git would run in an outer one)");
        }
        if dirs.common != self.common {
            return refuse("belongs to another repository");
        }
        if dirs.git_dir == dirs.common {
            return refuse("is the main worktree, not a linked one");
        }
        let is_integration = canon.file_name() == Some(OsStr::new(INTEGRATION));
        match kind {
            Kind::Integration if !is_integration => refuse("is not the integration worktree"),
            Kind::Task => {
                if is_integration {
                    return refuse("is the integration worktree, not a task worktree");
                }
                let out = self
                    .runner
                    .git(path, &[os("symbolic-ref"), os("-q"), os("HEAD")])?;
                let head = String::from_utf8_lossy(&out.stdout);
                if out.code != 0 || !head.trim().starts_with("refs/heads/team/") {
                    return refuse("is not on a team/ branch");
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `.claude` and `.claude/worktrees` are real directories when present (no symlink that
    /// would move a worktree out of the repo).
    fn check_worktrees_dir(&self) -> Result<()> {
        for dir in [self.root.join(".claude"), self.worktrees_dir()] {
            if let Ok(m) = std::fs::symlink_metadata(&dir)
                && (m.file_type().is_symlink() || !m.is_dir())
            {
                return Err(WriteError::Refused(format!(
                    "{dir:?} is not a real directory"
                )));
            }
        }
        Ok(())
    }

    /// `path` must be exactly `<root>/.claude/worktrees/<name>`; the integration worktree only
    /// when `allow_integration`.
    fn worktree_path(&self, path: &Path, allow_integration: bool) -> Result<PathBuf> {
        let refuse = || {
            WriteError::Refused(format!(
                "{path:?} is not a task worktree under {:?}",
                self.worktrees_dir()
            ))
        };
        if !path.is_absolute()
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::RootDir))
        {
            return Err(refuse());
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(refuse());
        };
        // The parent may be given through a symlinked root (/tmp vs /private/tmp style), so
        // compare canonical parents when it exists.
        let parent_ok = parent == self.worktrees_dir()
            || parent.canonicalize().ok().as_deref() == Some(self.worktrees_dir().as_path());
        if !parent_ok {
            return Err(refuse());
        }
        let name = validate::worktree_name(name)?;
        if name == INTEGRATION && !allow_integration {
            return Err(WriteError::Refused(format!(
                "{INTEGRATION} is the integration worktree, not a task worktree"
            )));
        }
        self.check_worktrees_dir()?;
        Ok(self.worktrees_dir().join(name))
    }

    fn existing_dir(&self, path: &Path) -> Result<()> {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => Ok(()),
            Ok(_) => Err(WriteError::Refused(format!("{path:?} is not a directory"))),
            Err(_) => Err(WriteError::Refused(format!("{path:?} does not exist"))),
        }
    }
}

/// Canonical toplevel, git dir and common dir of the work tree git finds from `cwd`.
struct GitDirs {
    top: PathBuf,
    git_dir: PathBuf,
    common: PathBuf,
}

fn git_dirs(runner: &Runner, cwd: &Path) -> Result<GitDirs> {
    let out = runner.git(
        cwd,
        &[
            os("rev-parse"),
            os("--path-format=absolute"),
            os("--show-toplevel"),
            os("--git-dir"),
            os("--git-common-dir"),
        ],
    )?;
    let refuse = || WriteError::Refused(format!("{cwd:?} is not a git work tree"));
    if out.code != 0 {
        return Err(refuse());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let canon: Vec<PathBuf> = text
        .lines()
        .map(|l| Path::new(l).canonicalize())
        .collect::<std::io::Result<_>>()
        .map_err(|_| refuse())?;
    let [top, git_dir, common] = <[PathBuf; 3]>::try_from(canon).map_err(|_| refuse())?;
    Ok(GitDirs {
        top,
        git_dir,
        common,
    })
}

/// The message in a private (0600, O_EXCL) temp file, removed when dropped. The path is
/// absolute, so `-F` never reads it as an option or as `-` (stdin).
fn message_file(message: &str) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix("vr-git-write-msg-")
        .tempfile()
        .map_err(|e| WriteError::Io(format!("message file: {e}")))?;
    std::io::Write::write_all(&mut file, message.as_bytes())
        .map_err(|e| WriteError::Io(format!("message file: {e}")))?;
    Ok(file)
}

fn ok(out: Output, cmd: &str) -> Result<Vec<u8>> {
    if out.code != 0 {
        return Err(WriteError::Failed {
            cmd: cmd.into(),
            code: out.code,
            stderr: out.stderr,
        });
    }
    Ok(out.stdout)
}
