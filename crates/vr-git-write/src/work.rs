//! The monitor work clone (M7a, D-WS2-8): a non-bare clone of the configured ai-dev-team
//! repository where vr-ide commits accepted monitor proposals on a `team-rules/<n>` pull request
//! branch and pushes that branch.
//!
//! Every call goes through the plugin runner ([`crate::cmd::Runner::git_plugin`]): the user's
//! global and system git config are not read, hooks are off, and the only transport is the
//! configured URL's, passed on the command line (never a remote name, never `remote.*` of the
//! clone). The clone's own config is checked before each fetch, checkout and push: a key that
//! could redirect or weaken a transfer, or run a program on checkout, refuses the call.
//!
//! [`WorkClone::push_rules_branch`] is the only push of this crate and the only call that uses
//! the user's git config at all: it adds the user's `credential.*` entries (system, then global)
//! and nothing else (its `_via_gh` form uses `gh auth git-credential` alone instead, for that
//! call only), and pushes one `team-rules/<n>` refspec without `+` or `--force` to the
//! configured URL; nothing here pushes `<branch>`. Commits are built with plumbing in a private
//! index from bytes the caller passes, so nothing is written through the work tree and no path
//! in it is followed.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::cmd::Output;
use crate::plugin::{CallSpec, PluginRepo, PluginUrl, TreeEntry, rename_noreplace, split_dir};
use crate::validate::{MainBranch, Oid};
use crate::{Options, Result, WriteError, ok, os};

/// Local config keys (or key prefixes, lower case) of the work clone that refuse a fetch,
/// checkout or push: they could redirect or proxy a transfer, change TLS, add a credential
/// helper, pull in another file, or run a program (filters, ssh, proxies, askpass).
const FOREIGN_PREFIXES: &[&str] = &[
    "url.",
    "http.",
    "include.",
    "includeif.",
    "credential.",
    "filter.",
    "core.sshcommand",
    "core.gitproxy",
    "core.askpass",
    "core.worktree",
    "core.fsmonitor",
    "core.hookspath",
    // Run by a fetch when the repository has alternates.
    "core.alternaterefscommand",
    // A signing program (`gpg.program`, `gpg.<format>.program`) and the switch that runs it
    // on push.
    "gpg.",
    "push.gpgsign",
];
/// `remote.<name>.<key>` keys refused for any remote name.
const FOREIGN_REMOTE_KEYS: &[&str] = &[".proxy", ".uploadpack", ".receivepack", ".vcs"];

/// Whether the clone's config key `key` (lower case) refuses a transfer.
fn foreign_key(key: &str) -> bool {
    if FOREIGN_PREFIXES.iter().any(|p| key.starts_with(p)) {
        return true;
    }
    let Some(rest) = key.strip_prefix("remote.") else {
        return false;
    };
    // Git takes a remote named by the exact URL string, so `remote."<url>".url` (or any key
    // of a remote whose name looks like a URL or a path) would redirect a fetch or push
    // given an explicit URL. A plain nickname has no `:`, `/` or `\`.
    let sub = rest.rsplit_once('.').map_or("", |(sub, _)| sub);
    sub.contains([':', '/', '\\']) || FOREIGN_REMOTE_KEYS.iter().any(|s| key.ends_with(s))
}
/// Prefix of the folder [`WorkClone::with_checkout`] makes for the check.
const GATE_PREFIX: &str = ".vr-ide-gate-";
/// Prefix of the branch a proposal is committed on (`team-rules/<n>`).
pub const RULES_BRANCH_PREFIX: &str = "team-rules/";

/// What [`WorkClone::status`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkStatus {
    /// The checked-out branch (`None` when HEAD is detached).
    pub branch: Option<String>,
    /// Tracked changes or untracked files (ignored files do not count).
    pub dirty: bool,
}

/// The work clone at `<state>/team/work` or `team.plugin_work`.
#[derive(Debug, Clone)]
pub struct WorkClone {
    top: PathBuf,
    git: PluginRepo,
}

impl WorkClone {
    /// `git clone --single-branch --no-tags --branch <branch> <url>` into `dir` (absolute,
    /// missing, its parent a real folder), made in a `.tmp-<pid>-work-*` sibling and renamed into
    /// place; hooks off, the user's config not read.
    pub fn clone_into(
        dir: &Path,
        url: PluginUrl,
        branch: MainBranch,
        opts: Options,
    ) -> Result<WorkClone> {
        let (parent, name) = split_dir(dir)?;
        if std::fs::symlink_metadata(dir).is_ok() {
            return Err(WriteError::Refused(format!("{dir:?} already exists")));
        }
        match std::fs::symlink_metadata(&parent) {
            Ok(m) if m.is_dir() => {}
            _ => {
                return Err(WriteError::Refused(format!(
                    "{parent:?} is not a real folder"
                )));
            }
        }
        let tmp = tempfile::Builder::new()
            .prefix(&format!(".tmp-{}-work-", std::process::id()))
            .tempdir_in(&parent)
            .map_err(|e| WriteError::Io(format!("{parent:?}: {e}")))?;
        let git = PluginRepo::for_git_dir(tmp.path().join(".git"), url, branch, opts.clone())?;
        let out = git.call_with(
            CallSpec {
                cwd: &parent,
                in_repo: false,
                protocol: git.url().protocol(),
                index: None,
                extra: &[],
            },
            &[
                os("clone"),
                os("--quiet"),
                os("--single-branch"),
                os("--no-tags"),
                os("--no-local"),
                os("--branch"),
                os(git.branch().as_str()),
                os("--"),
                os(git.url().as_str()),
                tmp.path().as_os_str(),
            ],
            None,
            git.deadline_now(),
        )?;
        ok(out, "clone")?;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|e| WriteError::Io(format!("{:?}: {e}", tmp.path())))?;
        let tmp = tmp.keep();
        if let Err(e) = rename_noreplace(&parent, &tmp, &name) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(WriteError::Io(format!("moving the clone to {dir:?}: {e}")));
        }
        WorkClone::open(dir, git.url().clone(), git.branch().clone(), opts)
    }

    /// The existing work clone at `dir`: an absolute plain path, a real folder whose `.git` is a
    /// real folder (not a linked worktree, not bare), and the top of its work tree.
    pub fn open(dir: &Path, url: PluginUrl, branch: MainBranch, opts: Options) -> Result<Self> {
        split_dir(dir)?;
        let refuse = || WriteError::Refused(format!("{dir:?} is not a work clone"));
        match std::fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(refuse()),
        }
        match std::fs::symlink_metadata(dir.join(".git")) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(refuse()),
        }
        let git = PluginRepo::for_git_dir(dir.join(".git"), url, branch, opts)?;
        let out = git.call_with(
            CallSpec {
                cwd: dir,
                in_repo: false,
                protocol: "none",
                index: None,
                extra: &[],
            },
            &[
                os("rev-parse"),
                os("--is-bare-repository"),
                os("--show-toplevel"),
                os("--absolute-git-dir"),
            ],
            None,
            git.deadline_now(),
        )?;
        if out.code != 0 {
            return Err(refuse());
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<&str> = text.lines().collect();
        let canon = dir.canonicalize().map_err(|_| refuse())?;
        let same = |p: &str| Path::new(p).canonicalize().ok().as_ref() == Some(&canon);
        let same_git =
            |p: &str| Path::new(p).canonicalize().ok().as_ref() == Some(&canon.join(".git"));
        match lines[..] {
            ["false", top, git_dir] if same(top) && same_git(git_dir) => Ok(WorkClone {
                top: dir.to_path_buf(),
                git,
            }),
            _ => Err(refuse()),
        }
    }

    /// The work tree's top folder.
    pub fn dir(&self) -> &Path {
        &self.top
    }

    /// The branch the clone follows (`team.plugin_branch`).
    pub fn branch(&self) -> &MainBranch {
        self.git.branch()
    }

    /// The checked-out branch and whether the tree has changes or untracked files.
    pub fn status(&self) -> Result<WorkStatus> {
        let deadline = self.git.deadline_now();
        let head = self.local(&[os("symbolic-ref"), os("-q"), os("HEAD")], deadline)?;
        let branch = match head.code {
            0 => {
                let r = String::from_utf8_lossy(&head.stdout).trim().to_string();
                Some(r.strip_prefix("refs/heads/").unwrap_or(&r).to_string())
            }
            _ => None,
        };
        let out = self.local(
            &[
                os("status"),
                os("--porcelain=v1"),
                os("-z"),
                os("--untracked-files=all"),
                os("--ignore-submodules=none"),
                os("--no-renames"),
            ],
            deadline,
        )?;
        let out = ok(out, "status")?;
        Ok(WorkStatus {
            branch,
            dirty: !out.is_empty(),
        })
    }

    /// The first key of the clone's own config that could redirect a transfer or run a
    /// program ([`FOREIGN_PREFIXES`], `remote.*.proxy`, a remote named like a URL, …); `None`
    /// when there is none.
    pub fn foreign_config(&self) -> Result<Option<String>> {
        Ok(self.config_keys()?.into_iter().find(|k| foreign_key(k)))
    }

    /// Every config key a git call in the clone sees, lower case, except the runner's own
    /// command-line entries. `--local` would miss `.git/config.worktree` (applied when
    /// `extensions.worktreeConfig` is on), so every scope is listed; the runner already keeps
    /// the user's global and system files out.
    fn config_keys(&self) -> Result<Vec<String>> {
        let out = self.local(
            &[
                os("config"),
                os("--no-includes"),
                os("--list"),
                os("--show-scope"),
                os("--name-only"),
                os("-z"),
            ],
            self.git.deadline_now(),
        )?;
        let out = ok(out, "config")?;
        // `-z` gives `<scope> NUL <name> NUL` per entry.
        let fields: Vec<&[u8]> = out.split(|&b| b == 0).collect();
        let mut keys = Vec::new();
        for pair in fields.chunks(2) {
            match pair {
                [scope, name] if *scope != b"command" => {
                    keys.push(String::from_utf8_lossy(name).to_ascii_lowercase());
                }
                [_, _] | [b""] => {}
                _ => {
                    return Err(WriteError::Refused(
                        "the work clone's config list could not be read".into(),
                    ));
                }
            }
        }
        Ok(keys)
    }

    fn refuse_foreign(&self) -> Result<()> {
        match self.foreign_config()? {
            Some(key) => Err(WriteError::Refused(format!(
                "the work clone's config has {key:?}, which could redirect or run a program"
            ))),
            None => Ok(()),
        }
    }

    /// `git fetch <url> +refs/heads/<branch>:refs/remotes/origin/<branch>` (the configured URL
    /// only); returns the commit `origin/<branch>` now names. No branch or work tree changes.
    pub fn fetch(&self) -> Result<Oid> {
        self.refuse_foreign()?;
        let b = self.git.branch().as_str();
        let refspec = format!("+refs/heads/{b}:refs/remotes/origin/{b}");
        let out = self.git.call_with(
            self.spec(self.git.url().protocol(), None, &[]),
            &[
                os("fetch"),
                os("--quiet"),
                os("--no-tags"),
                os("--no-write-fetch-head"),
                os("--no-recurse-submodules"),
                os("--no-auto-gc"),
                os("--no-auto-maintenance"),
                os(self.git.url().as_str()),
                os(&refspec),
            ],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "fetch")?;
        self.origin()
    }

    /// The commit `origin/<branch>` names (as of the last fetch).
    pub fn origin(&self) -> Result<Oid> {
        self.git.resolve_ref(&format!(
            "refs/remotes/origin/{}",
            self.git.branch().as_str()
        ))
    }

    /// The commit the local `<branch>` names.
    pub fn local_head(&self) -> Result<Oid> {
        self.git.head()
    }

    /// Whether the history of `tip` contains `commit` (equal or an ancestor); `false` when
    /// either is not a commit here.
    pub fn contains(&self, tip: &Oid, commit: &Oid) -> Result<bool> {
        if !self.git.has_commit(commit)? || !self.git.has_commit(tip)? {
            return Ok(false);
        }
        self.git.is_ancestor(commit, tip)
    }

    /// The first parent of `commit` (`None` for a root commit).
    pub fn parent(&self, commit: &Oid) -> Result<Option<Oid>> {
        let out = self.local(
            &[
                os("rev-list"),
                os("--parents"),
                os("-n"),
                os("1"),
                os("--end-of-options"),
                os(commit.as_str()),
            ],
            self.git.deadline_now(),
        )?;
        let out = ok(out, "rev-list")?;
        let text = String::from_utf8_lossy(&out);
        match text.split_whitespace().nth(1) {
            Some(p) => Oid::new(p).map(Some),
            None => Ok(None),
        }
    }

    /// Every file of `commit`; a symbolic link, a submodule or a path that is not plain
    /// components refuses the whole commit (same rule as the plugin clone).
    pub fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>> {
        self.git.tree(commit)
    }

    /// The bytes of each blob, in order; refused when they total more than `max_total`.
    pub fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>> {
        self.git.blobs(oids, max_total)
    }

    /// The commit `refs/heads/<name>` names, if the branch exists.
    pub fn branch_oid(&self, name: &str) -> Result<Option<Oid>> {
        let full = rules_ref(name)?;
        match self.git.resolve_ref(&full) {
            Ok(oid) => Ok(Some(oid)),
            Err(WriteError::Refused(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A commit on `base` (`-p base`) whose tree is `base`'s with each of `files` (a path the
    /// base already holds as a regular file, its new bytes) replaced, mode kept. Built in a
    /// private index with plumbing: no hook, no filter, no checkout, not signed. The author and
    /// committer are the user's `user.name` / `user.email` (read from their git config).
    pub fn commit_files(
        &self,
        base: &Oid,
        files: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<Oid> {
        let message = crate::validate::message(message)?;
        if files.is_empty() {
            return Err(WriteError::Refused("no files to commit".into()));
        }
        let tree = self.tree(base)?;
        let identity = self.identity()?;
        let deadline = self.git.deadline_now();
        let mut info = String::new();
        for (path, bytes) in files {
            let Some(entry) = tree.iter().find(|e| &e.path == path) else {
                return Err(WriteError::Refused(format!(
                    "{path:?} is not a file of {base}"
                )));
            };
            let out = self.git.call_with(
                self.spec("none", None, &[]),
                &[
                    os("hash-object"),
                    os("-w"),
                    os("--no-filters"),
                    os("--stdin"),
                ],
                Some(bytes),
                deadline,
            )?;
            let oid = Oid::new(String::from_utf8_lossy(&ok(out, "hash-object")?).trim())?;
            info.push_str(&format!("{:o} {oid}\t{path}\n", entry.mode));
        }
        let index_dir = tempfile::Builder::new()
            .prefix("vr-ide-index-")
            .tempdir_in(self.git.dir())
            .map_err(|e| WriteError::Io(format!("private index: {e}")))?;
        let index = index_dir.path().join("index");
        let with_index = self.spec("none", Some(&index), &[]);
        ok(
            self.git.call_with(
                with_index,
                &[os("read-tree"), os("--end-of-options"), os(base.as_str())],
                None,
                deadline,
            )?,
            "read-tree",
        )?;
        ok(
            self.git.call_with(
                self.spec("none", Some(&index), &[]),
                &[os("update-index"), os("--index-info")],
                Some(info.as_bytes()),
                deadline,
            )?,
            "update-index",
        )?;
        let out = self.git.call_with(
            self.spec("none", Some(&index), &[]),
            &[os("write-tree")],
            None,
            deadline,
        )?;
        let new_tree = Oid::new(String::from_utf8_lossy(&ok(out, "write-tree")?).trim())?;
        let out = self.git.call_with(
            self.spec("none", None, &identity),
            &[
                os("commit-tree"),
                os("--no-gpg-sign"),
                os("-p"),
                os(base.as_str()),
                os(new_tree.as_str()),
            ],
            Some(message.as_bytes()),
            deadline,
        )?;
        Oid::new(String::from_utf8_lossy(&ok(out, "commit-tree")?).trim())
    }

    /// Points `refs/heads/<name>` (`team-rules/<n>`) at `new`: created when `old` is `None`
    /// (refused if it exists), else moved only while it still names `old`.
    pub fn set_rules_branch(&self, name: &str, new: &Oid, old: Option<&Oid>) -> Result<()> {
        let full = rules_ref(name)?;
        let zero = "0".repeat(new.as_str().len());
        let old = old.map(Oid::as_str).unwrap_or(&zero);
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[
                os("update-ref"),
                os("-m"),
                os("vr-ide monitor proposal"),
                os(&full),
                os(new.as_str()),
                os(old),
            ],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "update-ref").map(drop)
    }

    /// Deletes `refs/heads/<name>` (`team-rules/<n>`) while it still names `old`.
    pub fn delete_rules_branch(&self, name: &str, old: &Oid) -> Result<()> {
        let full = rules_ref(name)?;
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[os("update-ref"), os("-d"), os(&full), os(old.as_str())],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "update-ref").map(drop)
    }

    /// Runs `f` on a detached checkout of `commit` (a linked worktree in a new `.vr-ide-gate-*`
    /// folder under `parent`, for the plugin's check), then removes the checkout and the
    /// folder whatever `f` left there.
    pub fn with_checkout<T>(
        &self,
        parent: &Path,
        commit: &Oid,
        f: impl FnOnce(&Path) -> T,
    ) -> Result<T> {
        let tmp = tempfile::Builder::new()
            .prefix(GATE_PREFIX)
            .tempdir_in(parent)
            .map_err(|e| WriteError::Io(format!("{parent:?}: {e}")))?;
        let dir = tmp.path().join("tree");
        self.checkout_into(&dir, commit)?;
        let out = f(&dir);
        self.remove_checkout(&dir)?;
        Ok(out)
    }

    /// Removes what an interrupted [`WorkClone::with_checkout`] left under `parent`: each
    /// `.vr-ide-gate-*` real folder (never a link) with the checkout inside it, then prunes the
    /// clone's worktree records. Nothing else under `parent` is touched.
    pub fn remove_stale_checkouts(&self, parent: &Path) -> Result<()> {
        let io = |e: std::io::Error| WriteError::Io(format!("{parent:?}: {e}"));
        let entries = match std::fs::read_dir(parent) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io(e)),
        };
        let deadline = self.git.deadline_now();
        for entry in entries {
            let entry = entry.map_err(io)?;
            let ours = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(GATE_PREFIX));
            let path = entry.path();
            let real_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            if !ours || !real_dir {
                continue;
            }
            let tree = path.join("tree");
            if std::fs::symlink_metadata(&tree).is_ok_and(|m| m.is_dir()) {
                // Its failure (a checkout git no longer lists) is fine: the folder goes next
                // and `prune` drops any record left.
                let _ = self.git.call_with(
                    self.spec("none", None, &[]),
                    &[
                        os("worktree"),
                        os("remove"),
                        os("--force"),
                        os("--"),
                        tree.as_os_str(),
                    ],
                    None,
                    deadline,
                )?;
            }
            std::fs::remove_dir_all(&path).map_err(io)?;
        }
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[os("worktree"), os("prune")],
            None,
            deadline,
        )?;
        ok(out, "worktree prune").map(drop)
    }

    /// Checks `commit` out, detached, into the empty or missing folder `dir` as a linked
    /// worktree; undo with [`WorkClone::remove_checkout`].
    pub fn checkout_into(&self, dir: &Path, commit: &Oid) -> Result<()> {
        self.refuse_foreign()?;
        split_dir(dir)?;
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[
                os("worktree"),
                os("add"),
                os("--quiet"),
                os("--detach"),
                os("--"),
                dir.as_os_str(),
                os(commit.as_str()),
            ],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "worktree add").map(drop)
    }

    /// Removes a checkout made by [`WorkClone::checkout_into`] (forced: the check may leave
    /// build output) and prunes its record.
    pub fn remove_checkout(&self, dir: &Path) -> Result<()> {
        let deadline = self.git.deadline_now();
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[
                os("worktree"),
                os("remove"),
                os("--force"),
                os("--"),
                dir.as_os_str(),
            ],
            None,
            deadline,
        )?;
        let removed = ok(out, "worktree remove").map(drop);
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[os("worktree"), os("prune")],
            None,
            deadline,
        )?;
        removed.and(ok(out, "worktree prune").map(drop))
    }

    /// Fast-forwards the checked-out `<branch>` (and its work tree) to `to`. Refused unless the
    /// clone is on `<branch>`, clean, and `to` contains the branch.
    pub fn fast_forward(&self, to: &Oid) -> Result<()> {
        self.on_branch_clean()?;
        self.refuse_foreign()?;
        let head = self.local_head()?;
        if !self.contains(to, &head)? {
            return Err(WriteError::NotFastForward(format!(
                "{to} does not contain {head}"
            )));
        }
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[
                os("merge"),
                os("--ff-only"),
                os("--quiet"),
                os("--no-stat"),
                os(to.as_str()),
            ],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "merge")?;
        self.moved_to(to)
    }

    /// Moves the checked-out `<branch>` (and its work tree) from `from` back to `to` (`git
    /// reset --keep`, which never drops a local change). Refused unless the clone is on
    /// `<branch>`, clean, and the branch still names `from`.
    pub fn reset_branch(&self, from: &Oid, to: &Oid) -> Result<()> {
        self.on_branch_clean()?;
        self.refuse_foreign()?;
        let head = self.local_head()?;
        if &head != from {
            return Err(WriteError::Refused(format!(
                "the branch moved to {head}, not {from}"
            )));
        }
        let out = self.git.call_with(
            self.spec("none", None, &[]),
            &[
                os("reset"),
                os("--quiet"),
                os("--keep"),
                // A validated hex oid: it cannot read as an option (`reset` refuses
                // `--end-of-options` before it).
                os(to.as_str()),
            ],
            None,
            self.git.deadline_now(),
        )?;
        ok(out, "reset")?;
        self.moved_to(to)
    }

    /// `git push <url> refs/heads/team-rules/<n>:refs/heads/team-rules/<n>`: the monitor's pull
    /// request branch `name` (only a `team-rules/<n>` name, and never one that is `<branch>`),
    /// the configured URL, that one refspec, no `+`, no `--force`, no hooks, no submodules. The
    /// only call that uses the user's git config, and only its `credential.*` entries
    /// ([`WorkClone::user_credentials`]). A push the remote refused because
    /// its branch has other commits is [`WriteError::PushRejected`]; any other failed push
    /// (credentials, a hook, the network) is [`WriteError::Failed`].
    pub fn push_rules_branch(&self, name: &str) -> Result<()> {
        self.check_rules_push(name)?;
        let creds = self.user_credentials()?;
        self.push_with(name, &creds)
    }

    /// [`WorkClone::push_rules_branch`] with gh's credentials instead of the user's helper:
    /// for this one call the helper list is reset and `gh auth git-credential` is the only
    /// helper (D-WS2-9: gh signed in counts as access). Nothing is written to any config. `gh`
    /// must be an absolute path of plain characters, since git runs a helper through `sh`.
    pub fn push_rules_branch_via_gh(&self, name: &str, gh: &Path) -> Result<()> {
        self.check_rules_push(name)?;
        let creds = gh_credential_config(gh)?;
        self.push_with(name, &creds)
    }

    /// The `team-rules/<n>` branch names the configured URL has now (`git ls-remote`, no
    /// credentials, like [`WorkClone::fetch`]). Nothing local changes.
    pub fn remote_rules_branches(&self) -> Result<Vec<String>> {
        self.refuse_foreign()?;
        let pattern = format!("refs/heads/{RULES_BRANCH_PREFIX}*");
        let out = self.git.call_with(
            self.spec(self.git.url().protocol(), None, &[]),
            &[
                os("ls-remote"),
                os("--quiet"),
                os("--"),
                os(self.git.url().as_str()),
                os(&pattern),
            ],
            None,
            self.git.deadline_now(),
        )?;
        let out = ok(out, "ls-remote")?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .filter_map(|(_, r)| r.trim().strip_prefix("refs/heads/"))
            .filter(|n| n.starts_with(RULES_BRANCH_PREFIX))
            .map(str::to_owned)
            .collect())
    }

    fn check_rules_push(&self, name: &str) -> Result<()> {
        rules_ref(name)?;
        if name == self.git.branch().as_str() {
            return Err(WriteError::Refused(format!(
                "{name:?} is the plugin branch; it is never pushed"
            )));
        }
        self.refuse_foreign()
    }

    fn push_with(&self, name: &str, creds: &[(String, String)]) -> Result<()> {
        let full = rules_ref(name)?;
        let refspec = format!("{full}:{full}");
        let out = self.git.call_with(
            self.spec(self.git.url().protocol(), None, creds),
            &[
                os("push"),
                os("--quiet"),
                os("--no-verify"),
                os("--recurse-submodules=no"),
                os("--"),
                os(self.git.url().as_str()),
                os(&refspec),
            ],
            None,
            self.git.deadline_now(),
        )?;
        // LC_ALL=C: git's own words for a rejection by the remote's history, never a hook's
        // or the server's refusal (those read `[remote rejected]`).
        if out.code != 0
            && (out.stderr.contains("(non-fast-forward)") || out.stderr.contains("(fetch first)"))
        {
            return Err(WriteError::PushRejected(out.stderr));
        }
        ok(out, "push").map(drop)
    }

    /// The user's `credential.*` config entries, system first, then global (includes
    /// followed), in file order. Read with the ordinary runner; no other key is taken.
    pub fn user_credentials(&self) -> Result<Vec<(String, String)>> {
        let mut entries = Vec::new();
        for scope in ["--system", "--global"] {
            let out = self.git.runner().git(
                Path::new("/"),
                &[
                    os("config"),
                    os(scope),
                    os("--includes"),
                    os("--null"),
                    os("--get-regexp"),
                    os(r"^credential\."),
                ],
            )?;
            // Exit 1: no such key (or no such file).
            if out.code != 0 {
                continue;
            }
            for rec in out.stdout.split(|&b| b == 0).filter(|r| !r.is_empty()) {
                let rec = String::from_utf8_lossy(rec);
                let (key, value) = rec.split_once('\n').unwrap_or((&rec, ""));
                if key.to_ascii_lowercase().starts_with("credential.") {
                    entries.push((key.to_string(), value.to_string()));
                }
            }
        }
        Ok(entries)
    }

    /// `user.name` and `user.email` from the user's config (as `git commit` in the clone would
    /// take them), as config entries for the commit.
    fn identity(&self) -> Result<Vec<(String, String)>> {
        let mut entries = Vec::new();
        for key in ["user.name", "user.email"] {
            let out = self
                .git
                .runner()
                .git(&self.top, &[os("config"), os("--get"), os(key)])?;
            let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.code != 0 || value.is_empty() {
                return Err(WriteError::Refused(format!(
                    "{key} is not set in git config; the work clone's commit needs it"
                )));
            }
            entries.push((key.to_string(), value));
        }
        Ok(entries)
    }

    fn on_branch_clean(&self) -> Result<()> {
        let st = self.status()?;
        if st.branch.as_deref() != Some(self.git.branch().as_str()) {
            return Err(WriteError::WrongHead {
                expected: self.git.branch().as_str().to_string(),
                found: st.branch.unwrap_or_else(|| "a detached HEAD".into()),
            });
        }
        if st.dirty {
            return Err(WriteError::Dirty(format!("{:?}", self.top)));
        }
        Ok(())
    }

    fn moved_to(&self, to: &Oid) -> Result<()> {
        let now = self.local_head()?;
        if &now != to {
            return Err(WriteError::Refused(format!(
                "the branch is at {now}, not {to}"
            )));
        }
        Ok(())
    }

    fn local(&self, args: &[&OsStr], deadline: Instant) -> Result<Output> {
        self.git
            .call_with(self.spec("none", None, &[]), args, None, deadline)
    }

    fn spec<'a>(
        &'a self,
        protocol: &'a str,
        index: Option<&'a Path>,
        extra: &'a [(String, String)],
    ) -> CallSpec<'a> {
        CallSpec {
            cwd: &self.top,
            in_repo: true,
            protocol,
            index,
            extra,
        }
    }
}

/// The per-call config that makes `gh auth git-credential` the only credential helper: the
/// list reset, then gh. `gh` is absolute and of plain path characters only, so the `sh` that
/// runs a `!` helper sees no quote, space, variable or separator.
fn gh_credential_config(gh: &Path) -> Result<Vec<(String, String)>> {
    let text = gh.to_str().unwrap_or("");
    let plain = gh.is_absolute()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+'));
    if !plain {
        return Err(WriteError::Refused(format!(
            "{gh:?} is not a plain absolute path; gh is not used as the credential helper"
        )));
    }
    Ok(vec![
        ("credential.helper".to_owned(), String::new()),
        (
            "credential.helper".to_owned(),
            format!("!{text} auth git-credential"),
        ),
    ])
}

/// `refs/heads/team-rules/<n>` for `name` = `team-rules/<n>` (n: 1 to 9 digits).
fn rules_ref(name: &str) -> Result<String> {
    let n = name.strip_prefix(RULES_BRANCH_PREFIX).unwrap_or("");
    if n.is_empty() || n.len() > 9 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WriteError::Refused(format!(
            "{name:?} is not a team-rules/<n> branch"
        )));
    }
    Ok(format!("refs/heads/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_team_rules_numbers_are_rules_branches() {
        assert_eq!(
            rules_ref("team-rules/12").unwrap(),
            "refs/heads/team-rules/12"
        );
        for bad in [
            "master",
            "team-rules/",
            "team-rules/x",
            "team-rules/1/2",
            "team/rules-1",
        ] {
            assert!(rules_ref(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gh_becomes_the_only_helper_for_one_call_and_only_from_a_plain_absolute_path() {
        assert_eq!(
            gh_credential_config(Path::new("/usr/bin/gh")).unwrap(),
            vec![
                ("credential.helper".to_owned(), String::new()),
                (
                    "credential.helper".to_owned(),
                    "!/usr/bin/gh auth git-credential".to_owned()
                ),
            ]
        );
        for bad in [
            "gh",
            "bin/gh",
            "/opt/my tools/gh",
            "/opt/$HOME/gh",
            "/opt/gh;rm -rf x",
            "/opt/'gh'",
            "/opt/`id`/gh",
        ] {
            assert!(
                matches!(
                    gh_credential_config(Path::new(bad)),
                    Err(WriteError::Refused(_))
                ),
                "{bad}"
            );
        }
    }
}
