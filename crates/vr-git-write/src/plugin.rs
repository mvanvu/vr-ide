//! The plugin source verbs (P4-1): a bare clone of the configured ai-dev-team repository,
//! fetched fast-forward only, and the reads that export one of its commits.
//!
//! Every call goes through [`Runner::git_plugin`]: the user's global and system git config are
//! not read (no `insteadOf`, credential helper or hooks of theirs), and the transport allowed
//! for the call is the one of the configured URL (`https`, or `file` for an absolute local
//! path); every other verb of this crate keeps `protocol.allow=never`. The URL is passed on
//! each command line, never read from the clone's own `remote.*` config. The branch moves only
//! by [`PluginRepo::plugin_advance`], after the caller has accepted the incoming commit.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cmd::{Output, PluginCall, Runner};
use crate::validate::{MainBranch, Oid};
use crate::{Options, Result, WriteError, ok, os};

/// The ref a fetch writes before the caller accepts it (never a branch).
const INCOMING: &str = "refs/vr-ide/incoming";
/// Tips of earlier clones kept so pinned commits stay usable (`<KEPT><oid>`).
const KEPT: &str = "refs/vr-ide/kept/";
/// Keys `git clone --bare --single-branch --no-tags` writes into the clone's own config
/// (lower case, as `git config --list` prints them). Any other key there (`url.*.insteadOf`,
/// `http.*`, `include.*`, `remote.<url>.*`, …) could redirect a fetch or weaken it.
const LOCAL_CONFIG_ALLOWED: &[&str] = &[
    "core.repositoryformatversion",
    "core.filemode",
    "core.bare",
    "core.logallrefupdates",
    "core.ignorecase",
    "core.precomposeunicode",
    "extensions.objectformat",
    "extensions.refstorage",
    "remote.origin.url",
    "remote.origin.fetch",
    "remote.origin.tagopt",
];
/// Largest source record read back.
const SOURCE_MAX: u64 = 8 << 10;
/// Longest URL accepted.
const URL_MAX: usize = 2048;

/// The configured plugin repository: `https://host/...` without credentials, or an absolute
/// local path (plugin development) made of plain components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginUrl {
    raw: String,
    protocol: &'static str,
}

impl PluginUrl {
    pub fn new(url: &str) -> Result<PluginUrl> {
        let refuse = || {
            Err(WriteError::Refused(format!(
                "plugin repository {url:?} must be an https:// address without credentials or \
                 an absolute local path"
            )))
        };
        if url.is_empty() || url.len() > URL_MAX || url.bytes().any(|b| b <= b' ' || b == 0x7f) {
            return refuse();
        }
        if let Some(rest) = url.strip_prefix("https://") {
            let authority = rest.split('/').next().unwrap_or("");
            if authority.is_empty() || authority.contains(['@', '\\']) || url.contains('\\') {
                return refuse();
            }
            return Ok(PluginUrl {
                raw: url.to_string(),
                protocol: "https",
            });
        }
        // The same rule as vr-config's `valid_plugin_repo` (a vr-ide test keeps both in step):
        // `/` then plain components, no empty, `.` or `..` part; trailing `/` ignored.
        let plain = url.len() <= 4096
            && url.strip_prefix('/').is_some_and(|rest| {
                rest.trim_end_matches('/')
                    .split('/')
                    .all(|c| !c.is_empty() && c != "." && c != "..")
            });
        if plain && !url.contains(':') {
            return Ok(PluginUrl {
                raw: url.to_string(),
                protocol: "file",
            });
        }
        refuse()
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// The one transport this URL may use.
    pub fn protocol(&self) -> &'static str {
        self.protocol
    }
}

/// What [`PluginRepo::plugin_fetch`] found on the remote branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The remote branch is the local one.
    Same(Oid),
    /// The remote branch is a descendant of the local one (fast-forward); nothing moved yet.
    Ahead { head: Oid, incoming: Oid },
}

/// One file of a commit's tree: repo-relative path of plain components, git mode
/// (`0o100644` or `0o100755`) and blob id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: String,
    pub mode: u32,
    pub oid: Oid,
}

/// The bare clone at `<state>/team/src`.
#[derive(Debug, Clone)]
pub struct PluginRepo {
    dir: PathBuf,
    url: PluginUrl,
    branch: MainBranch,
    runner: Runner,
}

impl PluginRepo {
    /// The file in the clone's folder that records the URL and branch it was cloned from (git
    /// ignores unknown files in a git dir).
    pub const SOURCE_FILE: &'static str = "vr-ide-source";

    /// The record: the URL, the branch, then each config key git wrote at clone time (lower
    /// case), one per line.
    fn source_text(&self, keys: &[String]) -> String {
        let mut t = format!("{}\n{}\n", self.url.as_str(), self.branch.as_str());
        for k in keys {
            t.push_str(k);
            t.push('\n');
        }
        t
    }

    /// The record's lines; `None` when it is missing, a symlink or not a file.
    fn record(&self) -> Result<Option<Vec<String>>> {
        let path = self.dir.join(Self::SOURCE_FILE);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&path);
        let file = match file {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            // ELOOP: a symbolic link in place of the record.
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
                return Ok(None);
            }
            Err(e) => return Err(WriteError::Io(format!("{path:?}: {e}"))),
        };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Ok(None);
        }
        let mut text = Vec::new();
        file.take(SOURCE_MAX)
            .read_to_end(&mut text)
            .map_err(|e| WriteError::Io(format!("{path:?}: {e}")))?;
        let text = String::from_utf8_lossy(&text);
        Ok(Some(text.lines().map(str::to_string).collect()))
    }

    /// Whether the clone was made from this repo's URL and branch (the first two lines of its
    /// [`Self::SOURCE_FILE`] record). `false` when the record is missing, a symlink or
    /// different: the caller replaces the clone instead of fetching a branch or history it
    /// does not follow.
    pub fn follows(&self) -> Result<bool> {
        Ok(self.record()?.is_some_and(|lines| {
            lines.first().map(String::as_str) == Some(self.url.as_str())
                && lines.get(1).map(String::as_str) == Some(self.branch.as_str())
        }))
    }

    /// The first key of the clone's own config (`git config --local`, includes not followed)
    /// that neither [`LOCAL_CONFIG_ALLOWED`] names nor git wrote at clone time (as recorded);
    /// `None` when there is none. A later git that writes a new key at clone time therefore
    /// does not make every fetch refuse.
    pub fn local_config_extra(&self) -> Result<Option<String>> {
        let recorded: Vec<String> = self
            .record()?
            .map(|l| l.into_iter().skip(2).collect())
            .unwrap_or_default();
        Ok(self.local_keys()?.into_iter().find(|k| {
            !LOCAL_CONFIG_ALLOWED.contains(&k.as_str()) && !recorded.iter().any(|r| r == k)
        }))
    }

    /// The keys of the clone's own config, lower case, in file order.
    pub(crate) fn local_keys(&self) -> Result<Vec<String>> {
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[
                os("config"),
                os("--local"),
                os("--no-includes"),
                os("--list"),
                os("--name-only"),
                os("-z"),
            ],
            None,
            self.deadline(),
        )?;
        let out = ok(out, "config")?;
        Ok(out
            .split(|&b| b == 0)
            .filter(|k| !k.is_empty())
            .map(|k| String::from_utf8_lossy(k).to_ascii_lowercase())
            .filter(|k| !k.contains('\n'))
            .collect())
    }

    /// Whether `oid` is a commit on the accepted history: an ancestor of the branch or of a
    /// kept tip ([`PluginRepo::keep_from`]); never a fetched commit that was refused.
    pub fn on_branch(&self, oid: &Oid) -> Result<bool> {
        let deadline = self.deadline();
        if !self.commit_here(oid, deadline)? {
            return Ok(false);
        }
        let head = self.head_by(deadline)?;
        if self.ancestor(oid, &head, deadline)? {
            return Ok(true);
        }
        for tip in self.kept()? {
            if self.ancestor(oid, &tip, deadline)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The tips kept from earlier clones (`refs/vr-ide/kept/<oid>`).
    pub fn kept(&self) -> Result<Vec<Oid>> {
        Ok(self
            .refs(&[KEPT])?
            .into_iter()
            .filter(|(oid, name)| name.strip_prefix(KEPT) == Some(oid.as_str()))
            .map(|(oid, _)| oid)
            .collect())
    }

    /// `(oid, refname)` of every ref under `prefixes`.
    fn refs(&self, prefixes: &[&str]) -> Result<Vec<(Oid, String)>> {
        let mut args = vec![os("for-each-ref"), os("--format=%(objectname) %(refname)")];
        args.extend(prefixes.iter().map(|p| os(p)));
        let out = self.call(&self.dir, true, "none", &args, None, self.deadline())?;
        let out = ok(out, "for-each-ref")?;
        let text = String::from_utf8_lossy(&out);
        let mut refs = Vec::new();
        for line in text.lines() {
            let Some((oid, name)) = line.split_once(' ') else {
                continue;
            };
            if let Ok(oid) = Oid::new(oid) {
                refs.push((oid, name.to_string()));
            }
        }
        Ok(refs)
    }

    /// Fetches the accepted tips of the clone at `old` (its branches and its own kept tips)
    /// into this clone as `refs/vr-ide/kept/<oid>`, so commits that runs pinned before a
    /// source change stay exportable and on the accepted history. Tips this clone already has
    /// on its history are skipped. Local transport only (`file`), the user's config ignored as
    /// for every plugin call. Returns the tips kept.
    pub fn keep_from(&self, old: &Path) -> Result<Vec<Oid>> {
        let old_repo = PluginRepo {
            dir: old.to_path_buf(),
            ..self.clone()
        };
        let mut specs = Vec::new();
        let mut kept = Vec::new();
        for (oid, name) in old_repo.refs(&["refs/heads/", KEPT])? {
            let plain = name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b));
            if !plain || kept.contains(&oid) || self.on_branch(&oid)? {
                continue;
            }
            specs.push(format!("{name}:{KEPT}{oid}"));
            kept.push(oid);
        }
        if specs.is_empty() {
            return Ok(kept);
        }
        let mut args = vec![
            os("fetch"),
            os("--quiet"),
            os("--no-tags"),
            os("--no-write-fetch-head"),
            os("--no-recurse-submodules"),
            os("--no-auto-gc"),
            os("--no-auto-maintenance"),
            old.as_os_str(),
        ];
        args.extend(specs.iter().map(|s| os(s)));
        let out = self.call(&self.dir, true, "file", &args, None, self.deadline())?;
        ok(out, "fetch")?;
        Ok(kept)
    }

    /// Deletes every kept tip that no commit of `keep` (the commits runs still pin) is an
    /// ancestor of, or equal to; returns the tips released. Their objects stay until git gc,
    /// which the plugin calls never run, but they are off the accepted history at once.
    pub fn release_unpinned(&self, keep: &[Oid]) -> Result<Vec<Oid>> {
        let deadline = self.deadline();
        let mut present = Vec::new();
        for k in keep {
            if self.commit_here(k, deadline)? {
                present.push(k);
            }
        }
        let mut released = Vec::new();
        'tips: for tip in self.kept()? {
            for k in &present {
                if self.ancestor(k, &tip, deadline)? {
                    continue 'tips;
                }
            }
            let name = format!("{KEPT}{tip}");
            let out = self.call(
                &self.dir,
                true,
                "none",
                &[os("update-ref"), os("-d"), os(&name), os(tip.as_str())],
                None,
                deadline,
            )?;
            ok(out, "update-ref")?;
            released.push(tip);
        }
        Ok(released)
    }

    /// The blob id of each file in `paths` (absolute, no newline), computed by git from the
    /// bytes on disk (`git hash-object --no-filters --stdin-paths`, one process, nothing
    /// written), in the clone's object format.
    pub fn hash_files(&self, paths: &[PathBuf]) -> Result<Vec<Oid>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::new();
        for p in paths {
            let bytes = p.as_os_str().as_bytes();
            if !p.is_absolute() || bytes.contains(&b'\n') {
                return Err(WriteError::Refused(format!(
                    "{p:?} is not an absolute path without a newline"
                )));
            }
            input.extend_from_slice(bytes);
            input.push(b'\n');
        }
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[os("hash-object"), os("--no-filters"), os("--stdin-paths")],
            Some(&input),
            self.deadline(),
        )?;
        let out = ok(out, "hash-object")?;
        let text = String::from_utf8_lossy(&out);
        let ids = text.lines().map(Oid::new).collect::<Result<Vec<_>>>()?;
        if ids.len() != paths.len() {
            return Err(WriteError::Refused(format!(
                "hash-object gave {} ids for {} files",
                ids.len(),
                paths.len()
            )));
        }
        Ok(ids)
    }

    /// `git clone --bare --single-branch` of `url`'s `branch` into `dir` (absolute, missing,
    /// its parent a real folder). The clone is made in a `.tmp-<pid>-*` sibling and renamed into
    /// place, so `dir` is either absent or a complete clone; a failed or timed-out clone
    /// leaves nothing. Returns the repo and the commit of the branch.
    pub fn clone_into(
        dir: &Path,
        url: PluginUrl,
        branch: MainBranch,
        opts: Options,
    ) -> Result<(PluginRepo, Oid)> {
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
        let deadline = Instant::now() + opts.timeout;
        let runner = Runner::new(opts)?;
        let tmp = tempfile::Builder::new()
            .prefix(&format!(".tmp-{}-", std::process::id()))
            .tempdir_in(&parent)
            .map_err(|e| WriteError::Io(format!("{parent:?}: {e}")))?;
        let repo = PluginRepo {
            dir: tmp.path().to_path_buf(),
            url,
            branch,
            runner,
        };
        let out = repo.call(
            &parent,
            false,
            repo.url.protocol(),
            &[
                os("clone"),
                os("--bare"),
                os("--no-local"),
                os("--single-branch"),
                os("--no-tags"),
                os("--quiet"),
                os("--branch"),
                os(repo.branch.as_str()),
                os("--"),
                os(repo.url.as_str()),
                tmp.path().as_os_str(),
            ],
            None,
            deadline,
        )?;
        ok(out, "clone")?;
        let head = repo.head_by(deadline)?;
        // Inside the clone, so the record and the clone appear together on the rename. The
        // keys git wrote now are recorded: only keys added later are foreign.
        let keys = repo.local_keys()?;
        let record = tmp.path().join(Self::SOURCE_FILE);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&record)
            .and_then(|mut f| f.write_all(repo.source_text(&keys).as_bytes()))
            .map_err(|e| WriteError::Io(format!("{record:?}: {e}")))?;
        // git sets the clone's top folder from the umask (0775 under umask 002); only this
        // user may enter it.
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|e| WriteError::Io(format!("{:?}: {e}", tmp.path())))?;
        let tmp = tmp.keep();
        if let Err(e) = rename_noreplace(&parent, &tmp, &name) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(WriteError::Io(format!("moving the clone to {dir:?}: {e}")));
        }
        let repo = PluginRepo {
            dir: dir.to_path_buf(),
            ..repo
        };
        Ok((repo, head))
    }

    /// The existing bare clone at `dir` (absolute, a real folder that git reads as a bare
    /// repository at exactly that path).
    pub fn open(dir: &Path, url: PluginUrl, branch: MainBranch, opts: Options) -> Result<Self> {
        split_dir(dir)?;
        match std::fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(WriteError::Refused(format!("{dir:?} is not a real folder"))),
        }
        let deadline = Instant::now() + opts.timeout;
        let repo = PluginRepo {
            dir: dir.to_path_buf(),
            url,
            branch,
            runner: Runner::new(opts)?,
        };
        let out = repo.call(
            dir,
            true,
            "none",
            &[
                os("rev-parse"),
                os("--is-bare-repository"),
                os("--absolute-git-dir"),
            ],
            None,
            deadline,
        )?;
        let refuse = || WriteError::Refused(format!("{dir:?} is not a bare plugin clone"));
        if out.code != 0 {
            return Err(refuse());
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut lines = text.lines();
        let bare = lines.next() == Some("true");
        let git_dir = lines.next().map(|l| Path::new(l).canonicalize());
        let canon = dir.canonicalize().ok();
        match git_dir {
            Some(Ok(g)) if bare && Some(&g) == canon.as_ref() => Ok(repo),
            _ => Err(refuse()),
        }
    }

    /// The clone's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The commit `refs/heads/<branch>` names.
    pub fn head(&self) -> Result<Oid> {
        self.head_by(self.deadline())
    }

    /// `git fetch <url> +refs/heads/<branch>:refs/vr-ide/incoming`, then compares it with the
    /// local branch: equal, a fast-forward ([`Fetched::Ahead`]), or
    /// [`WriteError::NotFastForward`] when the remote history was rewritten. The local branch
    /// never moves here.
    pub fn plugin_fetch(&self) -> Result<Fetched> {
        // Command-line config cannot unset a key, so a clone whose own config carries a
        // redirect, proxy or TLS key is refused instead (the caller clones afresh).
        if let Some(key) = self.local_config_extra()? {
            return Err(WriteError::Refused(format!(
                "the plugin clone's config has {key:?}, which vr-ide does not write"
            )));
        }
        let deadline = self.deadline();
        let refspec = format!("+refs/heads/{}:{INCOMING}", self.branch.as_str());
        let out = self.call(
            &self.dir,
            true,
            self.url.protocol(),
            &[
                os("fetch"),
                os("--quiet"),
                os("--no-tags"),
                os("--no-write-fetch-head"),
                os("--no-recurse-submodules"),
                os("--no-auto-gc"),
                os("--no-auto-maintenance"),
                os(self.url.as_str()),
                os(&refspec),
            ],
            None,
            deadline,
        )?;
        ok(out, "fetch")?;
        let head = self.head_by(deadline)?;
        let incoming = self.resolve(INCOMING, deadline)?;
        if incoming == head {
            return Ok(Fetched::Same(head));
        }
        if !self.ancestor(&head, &incoming, deadline)? {
            return Err(WriteError::NotFastForward(format!(
                "the remote branch {} ({incoming}) does not contain {head}",
                self.branch.as_str()
            )));
        }
        Ok(Fetched::Ahead { head, incoming })
    }

    /// Moves `refs/heads/<branch>` from `from` to `to`: refused unless the branch is still
    /// `from` and `to` descends from it (the caller has exported and checked `to` first).
    pub fn plugin_advance(&self, from: &Oid, to: &Oid) -> Result<()> {
        let deadline = self.deadline();
        if !self.commit_here(to, deadline)? {
            return Err(WriteError::Refused(format!("{to} is not a commit here")));
        }
        let head = self.head_by(deadline)?;
        if &head != from {
            return Err(WriteError::Refused(format!(
                "the branch moved to {head}, not {from}"
            )));
        }
        if !self.ancestor(from, to, deadline)? {
            return Err(WriteError::NotFastForward(format!(
                "{to} does not contain {from}"
            )));
        }
        let full = format!("refs/heads/{}", self.branch.as_str());
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[
                os("update-ref"),
                os("-m"),
                os("vr-ide plugin fetch"),
                os(&full),
                os(to.as_str()),
                os(from.as_str()),
            ],
            None,
            deadline,
        )?;
        ok(out, "update-ref").map(drop)
    }

    /// Whether `oid` names a commit in the clone.
    pub fn has_commit(&self, oid: &Oid) -> Result<bool> {
        self.commit_here(oid, self.deadline())
    }

    /// `git ls-tree -r <commit>`: every file, sorted by path. A symbolic link, a submodule or
    /// a path that is not plain components is refused for the whole commit.
    pub fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>> {
        let deadline = self.deadline();
        if !self.commit_here(commit, deadline)? {
            return Err(WriteError::Refused(format!(
                "{commit} is not a commit here"
            )));
        }
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[
                os("ls-tree"),
                os("-r"),
                os("-z"),
                os("--full-tree"),
                os("--end-of-options"),
                os(commit.as_str()),
            ],
            None,
            deadline,
        )?;
        let out = ok(out, "ls-tree")?;
        let mut entries = Vec::new();
        for rec in out.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            entries.push(tree_entry(rec)?);
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }

    /// The bytes of each blob in `oids`, in order (`git cat-file --batch`, one process). The
    /// output cap of that call is the size of the blobs (asked first with `--batch-check`), so
    /// a growing plugin never hits [`Options::max_output`]; a set whose bodies total more than
    /// `max_total` bytes is refused before any body is read (the commit is not taken). The
    /// bytes are as git stores them, not re-hashed: the caller checks what it writes with
    /// [`PluginRepo::hash_files`].
    pub fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>> {
        if oids.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::new();
        for o in oids {
            input.extend_from_slice(o.as_str().as_bytes());
            input.push(b'\n');
        }
        let check = self.call(
            &self.dir,
            true,
            "none",
            &[os("cat-file"), os("--batch-check")],
            Some(&input),
            self.deadline(),
        )?;
        let check = ok(check, "cat-file")?;
        let mut need: usize = 0;
        let mut total: usize = 0;
        let mut lines = String::from_utf8_lossy(&check).into_owned();
        lines.truncate(lines.trim_end().len());
        let lines: Vec<&str> = lines.split('\n').collect();
        if lines.len() != oids.len() {
            return Err(WriteError::Refused("cat-file: unreadable sizes".into()));
        }
        for (line, want) in lines.iter().zip(oids) {
            let parts: Vec<&str> = line.split(' ').collect();
            let size = match parts[..] {
                [oid, "blob", size] if oid == want.as_str() => size.parse::<usize>().ok(),
                _ => None,
            };
            let Some(size) = size else {
                return Err(WriteError::Refused(format!("blob {want}: {line}")));
            };
            // The header line, the body and its newline.
            need = need.saturating_add(line.len() + 1).saturating_add(size + 1);
            total = total.saturating_add(size);
        }
        if total > max_total {
            return Err(WriteError::Refused(format!(
                "the commit's files total {total} bytes, over the limit of {max_total}"
            )));
        }
        let mut sized = self.clone();
        sized.runner.opts.max_output = need.max(self.runner.opts.max_output);
        let out = sized.call(
            &self.dir,
            true,
            "none",
            &[os("cat-file"), os("--batch")],
            Some(&input),
            self.deadline(),
        )?;
        let out = ok(out, "cat-file")?;
        parse_batch(&out, oids)
    }

    fn deadline(&self) -> Instant {
        Instant::now() + self.runner.opts.timeout
    }

    fn head_by(&self, deadline: Instant) -> Result<Oid> {
        self.resolve(&format!("refs/heads/{}", self.branch.as_str()), deadline)
    }

    fn resolve(&self, r: &str, deadline: Instant) -> Result<Oid> {
        let spec = format!("{r}^{{commit}}");
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[
                os("rev-parse"),
                os("--verify"),
                os("--quiet"),
                os("--end-of-options"),
                os(&spec),
            ],
            None,
            deadline,
        )?;
        if out.code != 0 {
            return Err(WriteError::Refused(format!("{r} names no commit")));
        }
        Oid::new(String::from_utf8_lossy(&out.stdout).trim())
    }

    fn commit_here(&self, oid: &Oid, deadline: Instant) -> Result<bool> {
        let spec = format!("{}^{{commit}}", oid.as_str());
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[os("cat-file"), os("-e"), os(&spec)],
            None,
            deadline,
        )?;
        Ok(out.code == 0)
    }

    fn ancestor(&self, a: &Oid, b: &Oid, deadline: Instant) -> Result<bool> {
        let out = self.call(
            &self.dir,
            true,
            "none",
            &[
                os("merge-base"),
                os("--is-ancestor"),
                os(a.as_str()),
                os(b.as_str()),
            ],
            None,
            deadline,
        )?;
        match out.code {
            0 => Ok(true),
            1 => Ok(false),
            _ => ok(out, "merge-base").map(|_| false),
        }
    }

    fn call(
        &self,
        cwd: &Path,
        in_repo: bool,
        protocol: &str,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        deadline: Instant,
    ) -> Result<Output> {
        self.call_with(
            CallSpec {
                cwd,
                in_repo,
                protocol,
                index: None,
                extra: &[],
            },
            args,
            stdin,
            deadline,
        )
    }

    pub(crate) fn call_with(
        &self,
        spec: CallSpec<'_>,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        deadline: Instant,
    ) -> Result<Output> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let name = args.first().map(|a| a.to_string_lossy().into_owned());
            return Err(WriteError::Timeout(name.unwrap_or_default()));
        }
        self.runner.git_plugin(PluginCall {
            cwd: spec.cwd,
            git_dir: spec.in_repo.then_some(self.dir.as_path()),
            protocol: spec.protocol,
            args,
            stdin,
            timeout: left.max(Duration::from_millis(1)),
            index: spec.index,
            extra: spec.extra,
        })
    }

    /// A repo over the git dir `dir` of a non-bare clone (the D1 work clone), with the same
    /// runner rules; the caller has checked `dir`.
    pub(crate) fn for_git_dir(
        dir: PathBuf,
        url: PluginUrl,
        branch: MainBranch,
        opts: Options,
    ) -> Result<PluginRepo> {
        Ok(PluginRepo {
            dir,
            url,
            branch,
            runner: Runner::new(opts)?,
        })
    }

    pub(crate) fn url(&self) -> &PluginUrl {
        &self.url
    }

    pub(crate) fn branch(&self) -> &MainBranch {
        &self.branch
    }

    pub(crate) fn runner(&self) -> &Runner {
        &self.runner
    }

    pub(crate) fn deadline_now(&self) -> Instant {
        self.deadline()
    }

    pub(crate) fn resolve_ref(&self, r: &str) -> Result<Oid> {
        self.resolve(r, self.deadline())
    }

    pub(crate) fn is_ancestor(&self, a: &Oid, b: &Oid) -> Result<bool> {
        self.ancestor(a, b, self.deadline())
    }
}

/// Where and how one [`PluginRepo::call_with`] runs.
pub(crate) struct CallSpec<'a> {
    pub cwd: &'a Path,
    /// `GIT_DIR` = the repo's dir (else git finds the repo from `cwd`).
    pub in_repo: bool,
    pub protocol: &'a str,
    pub index: Option<&'a Path>,
    pub extra: &'a [(String, String)],
}

/// `dir` must be absolute and plain; returns its parent and last component.
pub(crate) fn split_dir(dir: &Path) -> Result<(PathBuf, std::ffi::OsString)> {
    let plain = dir
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    match (dir.is_absolute() && plain, dir.parent(), dir.file_name()) {
        (true, Some(p), Some(n)) => Ok((p.to_path_buf(), n.to_os_string())),
        _ => Err(WriteError::Refused(format!(
            "{dir:?} is not an absolute plain path"
        ))),
    }
}

pub(crate) fn rename_noreplace(parent: &Path, from: &Path, to: &OsStr) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags};
    let target = parent.join(to);
    match rustix::fs::renameat_with(CWD, from, CWD, &target, RenameFlags::NOREPLACE) {
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            if std::fs::symlink_metadata(&target).is_ok() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, &target)
        }
        r => r.map_err(Into::into),
    }
}

/// One `ls-tree -z` record: `<mode> SP <type> SP <oid> TAB <path>`.
fn tree_entry(rec: &[u8]) -> Result<TreeEntry> {
    let bad = |why: &str| {
        Err(WriteError::Refused(format!(
            "plugin tree entry {:?}: {why}",
            String::from_utf8_lossy(rec)
        )))
    };
    let Some(tab) = rec.iter().position(|&b| b == b'\t') else {
        return bad("unreadable");
    };
    let (meta, path) = (&rec[..tab], &rec[tab + 1..]);
    let meta = String::from_utf8_lossy(meta);
    let parts: Vec<&str> = meta.split(' ').collect();
    let [mode, kind, oid] = parts[..] else {
        return bad("unreadable");
    };
    let Ok(path) = std::str::from_utf8(path) else {
        return bad("the path is not UTF-8");
    };
    let mode = match (mode, kind) {
        ("100644", "blob") => 0o100644,
        ("100755", "blob") => 0o100755,
        ("120000", _) => return bad("a symbolic link is not allowed"),
        ("160000", _) => return bad("a submodule is not allowed"),
        _ => return bad("not a regular file"),
    };
    let plain = !path.is_empty()
        && path.len() <= 4096
        && path.split('/').all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && !p.eq_ignore_ascii_case(".git")
                && !p.bytes().any(|b| b < b' ' || b == 0x7f || b == b'\\')
        });
    if !plain {
        return bad("the path is not plain components");
    }
    Ok(TreeEntry {
        path: path.to_string(),
        mode,
        oid: Oid::new(oid)?,
    })
}

/// `cat-file --batch` output for `oids`: `<oid> blob <size>\n<bytes>\n` each.
fn parse_batch(mut out: &[u8], oids: &[Oid]) -> Result<Vec<Vec<u8>>> {
    let mut blobs = Vec::with_capacity(oids.len());
    for want in oids {
        let bad = |why: &str| Err(WriteError::Refused(format!("blob {want}: {why}")));
        let Some(nl) = out.iter().position(|&b| b == b'\n') else {
            return bad("truncated output");
        };
        let header = String::from_utf8_lossy(&out[..nl]).into_owned();
        let parts: Vec<&str> = header.split(' ').collect();
        let [oid, kind, size] = parts[..] else {
            return bad(&header);
        };
        if oid != want.as_str() || kind != "blob" {
            return bad(&header);
        }
        let Ok(size) = size.parse::<usize>() else {
            return bad(&header);
        };
        let body = &out[nl + 1..];
        if body.len() < size + 1 || body[size] != b'\n' {
            return bad("truncated output");
        }
        blobs.push(body[..size].to_vec());
        out = &body[size + 1..];
    }
    Ok(blobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_entry_takes_files_and_refuses_the_rest() {
        let oid = "a".repeat(40);
        let e = tree_entry(format!("100755 blob {oid}\tscripts/run.sh").as_bytes()).unwrap();
        assert_eq!((e.path.as_str(), e.mode), ("scripts/run.sh", 0o100755));
        for bad in [
            format!("120000 blob {oid}\tlink"),
            format!("160000 commit {oid}\tsub"),
            format!("100644 blob {oid}\t../x"),
            format!("100644 blob {oid}\ta/./x"),
            format!("100644 blob {oid}\t.GIT/config"),
            format!("100644 blob {oid}\ta//x"),
            format!("100644 blob {oid}\ta\\x"),
            format!("100644 blob {oid}"),
        ] {
            assert!(tree_entry(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn parse_batch_reads_bodies_and_refuses_a_missing_object() {
        let a = Oid::new(&"a".repeat(40)).unwrap();
        let b = Oid::new(&"b".repeat(40)).unwrap();
        let out = format!("{a} blob 3\nx\ny\n{b} blob 0\n\n");
        let got = parse_batch(out.as_bytes(), &[a.clone(), b.clone()]).unwrap();
        assert_eq!(got, vec![b"x\ny".to_vec(), Vec::new()]);
        let missing = format!("{a} missing\n");
        assert!(parse_batch(missing.as_bytes(), std::slice::from_ref(&a)).is_err());
        let tree = format!("{a} tree 0\n\n");
        assert!(parse_batch(tree.as_bytes(), &[a]).is_err());
    }

    #[test]
    fn local_paths_use_file_and_https_uses_https() {
        assert_eq!(PluginUrl::new("/srv/x").unwrap().protocol(), "file");
        assert_eq!(
            PluginUrl::new("https://github.com/x/y").unwrap().protocol(),
            "https"
        );
    }
}
