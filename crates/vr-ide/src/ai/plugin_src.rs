//! The ai-dev-team plugin source (P4-1, spec Track T, AC-T1..T4).
//!
//! vr-ide keeps a bare clone of `team.plugin_repo` (branch `team.plugin_branch`) at
//! `<state>/team/src` and exports each commit it uses to a read-only snapshot
//! `<state>/team/snap/<commit>/`, the folder a local Claude session gets as `--plugin-dir`.
//!
//! - Clone and fetch go through vr-git-write's plugin verbs only (configured URL, user git
//!   config neutralized, transport allowed for that call only), on a background thread, at most
//!   once per [`FETCH_EVERY`] by the injected [`Clock`], each limited to [`FETCH_TIMEOUT`], under
//!   an exclusive `flock` on `<state>/team/src.lock` so two vr-ide never fetch at once.
//! - Fast-forward only: a rewritten remote branch is refused and the branch stays on the last
//!   good commit. An incoming commit becomes the branch only after its snapshot was exported
//!   and verified, so the branch always names a good commit.
//! - The clone records the URL and branch it was made from. When `team.plugin_repo` or
//!   `team.plugin_branch` changes, or its own git config holds a key clone does not write, or
//!   its objects do not hash to their ids, the next download clones afresh and swaps the new
//!   clone in; snapshots stay.
//! - A snapshot is checked on every use, file by file, against `git ls-tree -r <commit>`: the
//!   exact file set, each file's bytes equal to its blob as git returns it, each file's git
//!   hash (`hash-object`) equal to the listed oid, modes (dirs 0500, files 0400, executables
//!   0500) and owner; no symlink anywhere. A snapshot that does not match is renamed aside to
//!   `<commit>.bad-<secs>-…` and exported again; a symlink or a foreign owner is refused, never
//!   moved (SEC-T1, SEC-T2, SEC-T3).
//! - [`PluginSource::current_snapshot`] never waits for the network: it returns the snapshot of
//!   the branch now and starts a fetch when one is due; the result applies to the next session.
//!   [`PluginSource::prefetch`] starts a due fetch without asking for a snapshot: the caller
//!   runs it at vr-ide start and every [`FETCH_EVERY`], so the next session after a remote
//!   commit already gets it (AC-T2). Only [`PluginSource::wait_first`] waits for the network,
//!   and only while no clone of the configured source exists yet.
//! - Every call except [`PluginSource::prefetch`] and [`PluginSource::take_notices`] runs
//!   local git, reads the snapshot files and may wait up to 2 s on the spawn lock: call them
//!   off the UI thread.
//! - [`cleanup`] runs at vr-ide start under the team spawn lock (`<state>/team/.lock`, the same
//!   one [`team`] uses) and keeps every snapshot a running process names in `--plugin-dir` or
//!   the caller pins (run records, P4-2a).
//!
//! Notices are returned as [`PluginNotice`] values; the caller shows them through its notice
//! path. Nothing here touches the UI.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use vr_git_write::{
    Fetched, MainBranch, Oid, Options, PluginRepo, PluginUrl, TreeEntry, WriteError,
};

use crate::ai::team::{self, RunningDirs, TeamError, TeamLock};

#[cfg(test)]
#[path = "plugin_src_tests.rs"]
mod tests;

/// The bare clone under `<state>/team`.
pub const SRC: &str = "src";
/// The folder of snapshots under `<state>/team`.
pub const SNAP: &str = "snap";
/// The fetch lock file under `<state>/team`.
pub const SRC_LOCK: &str = "src.lock";
/// At most one clone or fetch per this long.
pub const FETCH_EVERY: Duration = Duration::from_secs(300);
/// Wall limit of one clone or fetch (and of the wait for another vr-ide's fetch lock).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Largest total size of one commit's files (the plugin is about 1.3 MB today): a commit
/// over it is refused and the last good snapshot kept, so a remote cannot make vr-ide hold
/// gigabytes in memory on every export.
pub const MAX_BYTES: usize = 256 << 20;
/// Wall limit of the local git reads that export or check a snapshot.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Mode of every snapshot dir, of a plain file and of an executable file.
const DIR_MODE: u32 = team::DIR_MODE;
const FILE_MODE: u32 = 0o400;
const EXEC_MODE: u32 = 0o500;
/// Longest reason text kept in a notice.
const REASON_MAX: usize = 300;

/// A monotonic clock (injected by tests).
pub trait Clock: Send + Sync {
    /// Time since an arbitrary fixed start.
    fn now(&self) -> Duration;
}

/// The real clock.
pub struct SystemClock {
    start: Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock {
            start: Instant::now(),
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Where and what to pull.
#[derive(Clone)]
pub struct SourceConfig {
    /// vr-ide's state dir (absolute).
    pub state_dir: PathBuf,
    /// `team.plugin_repo`.
    pub repo: String,
    /// `team.plugin_branch`.
    pub branch: String,
    /// Wall limit of one clone or fetch.
    pub timeout: Duration,
    /// Minimum time between two clone or fetch attempts.
    pub fetch_every: Duration,
    /// Environment git starts from (`None` = this process's), filtered by vr-git-write.
    pub git_env: Option<Vec<(OsString, OsString)>>,
    pub clock: Arc<dyn Clock>,
    /// Largest total size of a commit's files; a larger commit is refused.
    pub max_bytes: usize,
}

impl SourceConfig {
    /// The settings' `[team]` values with the fixed limits and the real clock.
    pub fn new(state_dir: &Path, team: &vr_config::TeamSettings) -> SourceConfig {
        SourceConfig {
            state_dir: state_dir.to_path_buf(),
            repo: team.plugin_repo.clone(),
            branch: team.plugin_branch.clone(),
            timeout: FETCH_TIMEOUT,
            fetch_every: FETCH_EVERY,
            max_bytes: MAX_BYTES,
            git_env: None,
            clock: Arc::new(SystemClock::default()),
        }
    }
}

/// Why no snapshot could be given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    /// The configured repository, branch or state dir is not accepted.
    Config(String),
    /// No clone exists yet.
    NoSource,
    /// The clone follows another repository or branch, or is not a plugin clone: the next
    /// download replaces it.
    OtherSource(String),
    /// An object of the clone does not hash to its id: the next download replaces the clone.
    Damaged(String),
    /// A state folder, the clone or a snapshot fails the owner, mode or symlink rules.
    Unsafe(String),
    /// git failed or refused (missing commit, a symlink in the commit's tree, …).
    Git(String),
    /// The snapshot could not be written or still does not match after one rewrite.
    Write(String),
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PluginError::Config(m) => write!(f, "settings: {m}"),
            PluginError::NoSource => write!(f, "ai-dev-team has not been downloaded yet"),
            PluginError::OtherSource(m) => write!(
                f,
                "the ai-dev-team clone does not match the settings ({m}); it is downloaded again"
            ),
            PluginError::Damaged(m) => write!(
                f,
                "the ai-dev-team clone is damaged ({m}); it is downloaded again"
            ),
            PluginError::Unsafe(m) | PluginError::Git(m) | PluginError::Write(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PluginError {}

impl From<TeamError> for PluginError {
    fn from(e: TeamError) -> Self {
        match e {
            TeamError::StateDir(m) => PluginError::Unsafe(format!("state folder {m}")),
            TeamError::TeamDir(m) => PluginError::Unsafe(format!("team folder {m}")),
            TeamError::Symlink(p) => PluginError::Unsafe(format!("{p} is a symbolic link")),
            TeamError::Write(m) => PluginError::Write(format!("writing a snapshot failed: {m}")),
            TeamError::Busy => PluginError::Unsafe(
                "another vr-ide is removing old snapshots; try again".to_string(),
            ),
        }
    }
}

impl From<WriteError> for PluginError {
    fn from(e: WriteError) -> Self {
        PluginError::Git(e.to_string())
    }
}

/// One message for the user, returned to the caller's notice path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginNotice {
    /// A clone or fetch failed (offline, timeout, …); sessions use `using` (a commit id).
    FetchFailed {
        reason: String,
        using: Option<String>,
    },
    /// The remote branch was rewritten: refused, `using` stays.
    Rewritten { using: Option<String> },
    /// A fetched commit could not be exported (symlink or submodule in it, …): refused.
    CommitRefused {
        commit: String,
        reason: String,
        using: Option<String>,
    },
    /// The next sessions use this commit.
    Updated { commit: String },
    /// A snapshot that did not match was moved aside and exported again.
    Reexported { commit: String },
    /// This session starts without the plugin.
    NoPlugin { reason: String },
}

fn short(c: &str) -> &str {
    &c[..c.len().min(12)]
}

fn using_text(using: &Option<String>) -> String {
    match using {
        Some(c) => format!("; using {}", short(c)),
        None => String::new(),
    }
}

impl std::fmt::Display for PluginNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PluginNotice::FetchFailed { reason, using } => write!(
                f,
                "ai-dev-team: update failed ({reason}){}",
                using_text(using)
            ),
            PluginNotice::Rewritten { using } => write!(
                f,
                "ai-dev-team: the remote branch was rewritten; not taken{}",
                using_text(using)
            ),
            PluginNotice::CommitRefused {
                commit,
                reason,
                using,
            } => write!(
                f,
                "ai-dev-team: commit {} refused ({reason}){}",
                short(commit),
                using_text(using)
            ),
            PluginNotice::Updated { commit } => write!(
                f,
                "ai-dev-team: {} is used by the next sessions",
                short(commit)
            ),
            PluginNotice::Reexported { commit } => write!(
                f,
                "ai-dev-team: snapshot {} did not match; moved aside and written again",
                short(commit)
            ),
            PluginNotice::NoPlugin { reason } => {
                write!(
                    f,
                    "ai-dev-team: this session starts without the plugin ({reason})"
                )
            }
        }
    }
}

/// What [`PluginSource::update_now`] ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The branch moved: the next sessions start on `new` (`old`: none before the first clone).
    Moved { old: Option<Oid>, new: Oid },
    /// Nothing newer: the branch stays on this commit.
    Newest(Oid),
    /// The remote branch was rewritten: refused, the branch stays.
    Rewritten,
    /// The download, the export or its checks failed (the reason).
    Failed(String),
}

/// A verified snapshot for one launch. Keep [`Snapshot::lock`] until the `claude --plugin-dir
/// <path>` child (or the monitor's `--add-dir <path>` one) has been spawned: cleanup cannot
/// remove the snapshot meanwhile, and afterwards the child's cmdline protects it.
#[derive(Debug)]
pub struct Snapshot {
    pub commit: Oid,
    pub path: PathBuf,
    pub lock: TeamLock,
}

/// A snapshot (or none) and the notices gathered since the last call.
#[derive(Debug)]
pub struct Obtained {
    pub snapshot: Option<Snapshot>,
    pub notices: Vec<PluginNotice>,
}

/// The plugin source of one vr-ide (cheap to clone; clones share the throttle and notices).
#[derive(Clone)]
pub struct PluginSource {
    inner: Arc<Inner>,
}

/// The checked plugin clone with only its history, tree and blob reads: a holder cannot fetch,
/// move the branch or release kept tips outside [`PluginSource`]'s lock and throttle.
pub(crate) struct PluginReader(PluginRepo);

impl PluginReader {
    /// Whether `commit` is on the accepted history (the branch, its ancestors, kept tips).
    pub(crate) fn on_branch(&self, commit: &Oid) -> Result<bool, PluginError> {
        Ok(self.0.on_branch(commit)?)
    }

    /// Every file of `commit` (`git ls-tree -r`); a symlink or submodule refuses the tree.
    pub(crate) fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, PluginError> {
        Ok(self.0.tree(commit)?)
    }

    /// The bytes of each blob, in order, at most `max_total` in all.
    pub(crate) fn blobs(
        &self,
        oids: &[Oid],
        max_total: usize,
    ) -> Result<Vec<Vec<u8>>, PluginError> {
        Ok(self.0.blobs(oids, max_total)?)
    }
}

struct Inner {
    cfg: SourceConfig,
    url: PluginUrl,
    branch: MainBranch,
    st: Mutex<St>,
    idle: Condvar,
    /// An export found an object that does not hash to its id; cleared once a fresh clone
    /// is in place.
    damaged: AtomicBool,
}

#[derive(Default)]
struct St {
    /// Clock time of the last clone or fetch start.
    last_attempt: Option<Duration>,
    running: bool,
    attempts: u64,
    /// The last failure, so the same failure is not noticed twice in a row.
    failing: Option<String>,
    /// Why the last attempt left no source (shown by `wait_first`).
    last_error: Option<String>,
    notices: Vec<PluginNotice>,
}

impl PluginSource {
    /// Checks the configuration; nothing runs yet.
    pub fn new(cfg: SourceConfig) -> Result<PluginSource, PluginError> {
        if !cfg.state_dir.is_absolute() {
            return Err(PluginError::Config(format!(
                "state folder {} is not absolute",
                cfg.state_dir.display()
            )));
        }
        let url = PluginUrl::new(&cfg.repo).map_err(|_| {
            PluginError::Config(format!("team.plugin_repo {:?} is refused", cfg.repo))
        })?;
        let branch = MainBranch::new(&cfg.branch).map_err(|_| {
            PluginError::Config(format!("team.plugin_branch {:?} is refused", cfg.branch))
        })?;
        Ok(PluginSource {
            inner: Arc::new(Inner {
                cfg,
                url,
                branch,
                st: Mutex::new(St::default()),
                idle: Condvar::new(),
                damaged: AtomicBool::new(false),
            }),
        })
    }

    /// The good snapshot of the branch now, without waiting for the network; starts a
    /// background fetch when one is due (its result applies to the next call). `None` with
    /// no notice when nothing was cloned yet (see [`PluginSource::wait_first`]); `None` with a
    /// [`PluginNotice::NoPlugin`] when the snapshot is refused.
    ///
    /// Blocking: runs local git (up to 30 s), reads every snapshot file and may wait up to 2 s
    /// for the spawn lock while a cleanup runs. Call it off the UI thread.
    pub fn current_snapshot(&self) -> Obtained {
        // The snapshot and notices are taken before the fetch starts, so a fast fetch can
        // never change what this session gets.
        let got = self.now_or_notice();
        self.inner.kick_if_due();
        got
    }

    /// The commit the branch is on now in the clone (no export, no fetch); None before the
    /// first clone or when the clone is refused. Blocking (local git): off the UI thread.
    pub fn current_commit(&self) -> Option<Oid> {
        self.inner.reader().ok()?.head().ok()
    }

    /// Starts a background clone or fetch when one is due (none running, the last one at
    /// least `fetch_every` ago) and returns at once; `true` when one started. vr-ide calls it
    /// at start and on a timer every [`FETCH_EVERY`], so a remote commit reaches the next
    /// session without a session having to ask first. Never blocks: safe on the UI thread.
    pub fn prefetch(&self) -> bool {
        self.inner.kick_if_due()
    }

    /// [`PluginSource::current_snapshot`], except that when no clone of the configured source
    /// exists yet (none, or one of another URL or branch) it starts the clone (when due) and
    /// waits up to `timeout` for it. Without a snapshot then, the result carries one
    /// [`PluginNotice::NoPlugin`] saying why. Call it off the UI thread.
    pub fn wait_first(&self, timeout: Duration) -> Obtained {
        if !matches!(
            self.inner.reader(),
            Err(PluginError::NoSource | PluginError::OtherSource(_))
        ) {
            return self.current_snapshot();
        }
        self.inner.kick_if_due();
        let started = Instant::now();
        let mut st = self.inner.st.lock().unwrap_or_else(|e| e.into_inner());
        while st.running {
            let left = timeout.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            st = self
                .inner
                .idle
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let still = st.running;
        let last_error = st.last_error.clone();
        drop(st);
        let mut got = self.now_or_notice();
        if got.snapshot.is_none()
            && !got
                .notices
                .iter()
                .any(|n| matches!(n, PluginNotice::NoPlugin { .. }))
        {
            let reason = if still {
                format!(
                    "the first download did not finish in {} s",
                    timeout.as_secs_f32().ceil() as u64
                )
            } else {
                last_error.unwrap_or_else(|| PluginError::NoSource.to_string())
            };
            got.notices.push(PluginNotice::NoPlugin { reason });
        }
        got
    }

    /// The snapshot of `commit` (a run's pinned commit), exported again from the clone when
    /// it is missing or does not match. Only a commit on the accepted history (the branch or
    /// an ancestor) is given; a fetched commit that was refused is not. Blocking like
    /// [`PluginSource::current_snapshot`]: call it off the UI thread.
    pub fn snapshot_for(&self, commit: &Oid) -> Result<Snapshot, PluginError> {
        let repo = self.inner.reader()?;
        if !repo.on_branch(commit)? {
            return Err(PluginError::Git(format!(
                "commit {commit} is not on the accepted ai-dev-team history"
            )));
        }
        let (snap, again) = self.inner.export(&repo, commit)?;
        if again {
            self.inner.push_notice(PluginNotice::Reexported {
                commit: commit.as_str().to_string(),
            });
        }
        Ok(snap)
    }

    /// Releases the tips kept from replaced clones that no commit of `keep` (the commits run
    /// records still pin) is on, so they leave the accepted history; returns them. Call it with
    /// the same pins as [`cleanup_at_start`], off the UI thread (it waits for the src lock like
    /// a fetch). Released nothing when another vr-ide holds the lock.
    pub fn release_kept(&self, keep: &[Oid]) -> Result<Vec<Oid>, PluginError> {
        let Some(lock) = self.inner.src_lock()? else {
            return Ok(Vec::new());
        };
        let released = self.inner.reader()?.release_unpinned(keep)?;
        drop(lock);
        Ok(released)
    }

    /// A read-only view of the clone after the folder, owner and source checks, for reading a
    /// pinned commit's tree and blobs (the monitor's D2 base, `orch::mon_validate::d2_base`).
    /// Fetch, advance and release stay behind the src lock in this type. Blocking (local git):
    /// call it off the UI thread.
    pub(crate) fn reader(&self) -> Result<PluginReader, PluginError> {
        self.inner.reader().map(PluginReader)
    }

    /// The full clone, for tests that move the branch the way a fetch would.
    #[cfg(test)]
    pub(crate) fn repo_for_test(&self) -> Result<PluginRepo, PluginError> {
        self.inner.reader()
    }

    /// The notices gathered since the last call (fetch results arrive here).
    pub fn take_notices(&self) -> Vec<PluginNotice> {
        let mut st = self.inner.st.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut st.notices)
    }

    /// A clone or fetch now, whatever `fetch_every` says (the user asked for it, AW-4): after a
    /// download already running ends, under the same src lock, timeout, fast-forward rule and
    /// snapshot checks as a due one. Its result is returned, never queued as a notice.
    ///
    /// Blocking (the network, up to the fetch timeout; local git): call it off the UI thread.
    pub fn update_now(&self) -> Update {
        let inner = &self.inner;
        {
            let mut st = inner.st.lock().unwrap_or_else(|e| e.into_inner());
            while st.running {
                st = inner.idle.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            st.running = true;
            st.last_attempt = Some(inner.cfg.clock.now());
            st.attempts += 1;
        }
        let old = inner.reader().ok().and_then(|r| r.head().ok());
        let outcome = inner.refresh();
        let result = match &outcome {
            Outcome::Good(_) => match inner.reader().ok().and_then(|r| r.head().ok()) {
                Some(new) if old.as_ref() != Some(&new) => Update::Moved { old, new },
                Some(new) => Update::Newest(new),
                None => Update::Failed("no clone after the download".into()),
            },
            Outcome::Failed {
                notice: Some(PluginNotice::Rewritten { .. }),
                ..
            } => Update::Rewritten,
            Outcome::Failed {
                notice: Some(PluginNotice::CommitRefused { commit, reason, .. }),
                ..
            } => Update::Failed(format!("commit {} refused: {reason}", short(commit))),
            Outcome::Failed { error, .. } => Update::Failed(clip(error)),
        };
        inner.finish_with(outcome, false);
        result
    }

    /// Clone or fetch attempts started so far.
    pub fn attempts(&self) -> u64 {
        self.inner
            .st
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attempts
    }

    /// Blocks until no clone or fetch of this source runs (tests, shutdown).
    pub fn wait_idle(&self) {
        let mut st = self.inner.st.lock().unwrap_or_else(|e| e.into_inner());
        while st.running {
            st = self.inner.idle.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn now_or_notice(&self) -> Obtained {
        let result = self.inner.snapshot_now();
        let mut notices = self.take_notices();
        let snapshot = match result {
            Ok((snap, again)) => {
                if again {
                    notices.push(PluginNotice::Reexported {
                        commit: snap.commit.as_str().to_string(),
                    });
                }
                Some(snap)
            }
            // wait_first words these itself.
            Err(PluginError::NoSource | PluginError::OtherSource(_)) => None,
            Err(e) => {
                notices.push(PluginNotice::NoPlugin {
                    reason: clip(&e.to_string()),
                });
                None
            }
        };
        Obtained { snapshot, notices }
    }
}

impl Inner {
    fn team_path(&self) -> PathBuf {
        self.cfg.state_dir.join(team::TEAM_DIR)
    }

    fn src_path(&self) -> PathBuf {
        self.team_path().join(SRC)
    }

    fn opts(&self, timeout: Duration) -> Options {
        Options {
            timeout,
            env: self.cfg.git_env.clone(),
            ..Options::default()
        }
    }

    fn push_notice(&self, n: PluginNotice) {
        self.st
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notices
            .push(n);
    }

    /// The clone for local reads, after the folder checks (no symlink, this user's).
    fn reader(&self) -> Result<PluginRepo, PluginError> {
        self.repo_with(LOCAL_TIMEOUT)
    }

    fn repo_with(&self, timeout: Duration) -> Result<PluginRepo, PluginError> {
        // Nothing cloned yet (the state folder may not exist either); the fd checks below
        // judge whatever is there.
        if std::fs::symlink_metadata(self.src_path()).is_err() {
            return Err(PluginError::NoSource);
        }
        let state = team::open_state(&self.cfg.state_dir, false)?;
        let Some(team_fd) = team::open_team(&state, &self.cfg.state_dir, false)? else {
            return Err(PluginError::NoSource);
        };
        let st = match rustix::fs::statat(&team_fd, SRC, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(Errno::NOENT) => return Err(PluginError::NoSource),
            Err(e) => return Err(PluginError::Unsafe(format!("{SRC}: {e}"))),
        };
        let shown = self.src_path().display().to_string();
        match FileType::from_raw_mode(team::mode_of(&st)) {
            FileType::Symlink => {
                return Err(PluginError::Unsafe(format!("{shown} is a symbolic link")));
            }
            FileType::Directory => {}
            _ => return Err(PluginError::Unsafe(format!("{shown} is not a folder"))),
        }
        team::check_root(team::uid_of(&st), team::mode_of(&st), team::euid())
            .map_err(|m| PluginError::Unsafe(format!("{shown} {m}")))?;
        let repo = match PluginRepo::open(
            &self.src_path(),
            self.url.clone(),
            self.branch.clone(),
            self.opts(timeout),
        ) {
            Ok(r) => r,
            // A real folder of this user that git does not read as a bare clone.
            Err(WriteError::Refused(m)) => return Err(PluginError::OtherSource(m)),
            Err(e) => return Err(e.into()),
        };
        if !repo.follows()? {
            return Err(PluginError::OtherSource(format!(
                "it was not cloned from {} branch {}",
                self.url.as_str(),
                self.branch.as_str()
            )));
        }
        Ok(repo)
    }

    fn snapshot_now(&self) -> Result<(Snapshot, bool), PluginError> {
        let repo = self.reader()?;
        let head = repo.head()?;
        self.export(&repo, &head)
    }

    /// Starts a clone or fetch on its own thread when none runs and the last one started at
    /// least `fetch_every` ago; `true` when one started.
    fn kick_if_due(self: &Arc<Self>) -> bool {
        let now = self.cfg.clock.now();
        {
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            let due = st
                .last_attempt
                .is_none_or(|t| now.saturating_sub(t) >= self.cfg.fetch_every);
            if st.running || !due {
                return false;
            }
            st.running = true;
            st.last_attempt = Some(now);
            st.attempts += 1;
        }
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("plugin-fetch".into())
            .spawn(move || {
                let outcome = me.refresh();
                me.finish(outcome);
            });
        if spawned.is_err() {
            self.finish(Outcome::Failed {
                key: "spawn".into(),
                notice: None,
                error: "could not start the download thread".into(),
            });
            return false;
        }
        true
    }

    fn finish(&self, outcome: Outcome) {
        self.finish_with(outcome, true);
    }

    /// Ends a download; `queue`: its notice goes to [`PluginSource::take_notices`] (a due
    /// download; an update the user asked for says its own result).
    fn finish_with(&self, outcome: Outcome, queue: bool) {
        let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
        match outcome {
            Outcome::Good(n) => {
                st.failing = None;
                st.last_error = None;
                if let Some(n) = n.filter(|_| queue) {
                    st.notices.push(n);
                }
            }
            Outcome::Failed { key, notice, error } => {
                st.last_error = Some(clip(&error));
                if st.failing.as_deref() != Some(key.as_str()) {
                    if let Some(n) = notice.filter(|_| queue) {
                        st.notices.push(n);
                    }
                    st.failing = Some(key);
                }
            }
        }
        st.running = false;
        self.idle.notify_all();
    }

    /// The background clone or fetch, under the src lock.
    fn refresh(&self) -> Outcome {
        let lock = match self.src_lock() {
            Ok(Some(l)) => l,
            // Another vr-ide is cloning or fetching for us.
            Ok(None) => {
                return Outcome::Failed {
                    key: "busy".into(),
                    notice: None,
                    error: "another vr-ide is downloading ai-dev-team".into(),
                };
            }
            Err(e) => {
                return Outcome::Failed {
                    key: "unsafe".into(),
                    notice: None,
                    error: e.to_string(),
                };
            }
        };
        let damaged = self.damaged.load(Ordering::SeqCst);
        let outcome = match self.reader() {
            Ok(_) if damaged => {
                tracing::warn!("plugin: the clone has damaged objects; cloning afresh");
                self.clone_fresh(Keep::OldTips)
            }
            Ok(repo) => match repo.local_config_extra() {
                Ok(Some(key)) => {
                    // Not read from again: its config is not one vr-ide wrote.
                    tracing::warn!(
                        "plugin: the clone's git config has {key:?}, which vr-ide does not \
                         write; cloning afresh"
                    );
                    self.clone_fresh(Keep::Nothing)
                }
                // A failed read is left to the fetch, which checks the config again.
                _ => self.fetch(),
            },
            Err(PluginError::NoSource) => self.clone_fresh(Keep::Nothing),
            Err(PluginError::OtherSource(m)) => {
                tracing::info!("plugin: {m}; cloning the configured source");
                self.clone_fresh(Keep::OldTips)
            }
            Err(e) => Outcome::Failed {
                key: "unsafe".into(),
                notice: None,
                error: e.to_string(),
            },
        };
        if damaged && matches!(outcome, Outcome::Good(_)) {
            self.damaged.store(false, Ordering::SeqCst);
        }
        drop(lock);
        outcome
    }

    /// Clones the configured source into `<team>/.tmp-<pid>-next-<rand>` and puts it in place
    /// of `src`: renamed there when there is none, else swapped with the old clone in one
    /// `renameat2(RENAME_EXCHANGE)`, so readers always find a complete clone. The old clone
    /// is removed (left behind, a dead pid's `.tmp-` folder is removed by team cleanup).
    /// Snapshots are not touched. With [`Keep::OldTips`] the old clone's accepted tips are
    /// fetched into the new one first (`refs/vr-ide/kept/*`), so a commit a run pinned before
    /// a source change stays on the accepted history and exportable; a failure there is logged
    /// and the swap goes on (the configured source wins). Runs under the src lock.
    fn clone_fresh(&self, keep: Keep) -> Outcome {
        let failed = |e: String| Outcome::Failed {
            key: "clone".into(),
            notice: None,
            error: e,
        };
        let next_name = format!(
            ".tmp-{}-next-{:016x}",
            std::process::id(),
            team::random_u64()
        );
        let next = self.team_path().join(&next_name);
        let (repo, head) = match PluginRepo::clone_into(
            &next,
            self.url.clone(),
            self.branch.clone(),
            self.opts(self.cfg.timeout),
        ) {
            Ok(r) => r,
            Err(e) => return failed(e.to_string()),
        };
        let old = self.src_path();
        if keep == Keep::OldTips
            && PluginRepo::open(
                &old,
                self.url.clone(),
                self.branch.clone(),
                self.opts(LOCAL_TIMEOUT),
            )
            .is_ok()
        {
            match repo.keep_from(&old) {
                Ok(kept) if !kept.is_empty() => {
                    tracing::info!("plugin: kept the old clone's tips {kept:?}");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("plugin: keeping the old clone's tips failed: {e}"),
            }
        }
        drop(repo);
        if let Err(e) = self.put_in_place(&next_name) {
            let _ = std::fs::remove_dir_all(&next);
            return failed(e.to_string());
        }
        let reader = match self.reader() {
            Ok(r) => r,
            Err(e) => return failed(e.to_string()),
        };
        match self.export(&reader, &head) {
            Ok(_) => Outcome::Good(Some(PluginNotice::Updated {
                commit: head.as_str().to_string(),
            })),
            Err(e) => Outcome::Failed {
                key: format!("refused:{head}"),
                notice: Some(PluginNotice::CommitRefused {
                    commit: head.as_str().to_string(),
                    reason: clip(&e.to_string()),
                    using: None,
                }),
                error: format!("commit {} refused: {e}", short(head.as_str())),
            },
        }
    }

    /// Moves the fresh clone `<team>/<next>` to `<team>/src` (see [`Inner::clone_fresh`]).
    fn put_in_place(&self, next: &str) -> Result<(), PluginError> {
        use rustix::fs::{RenameFlags, renameat_with};
        let state = team::open_state(&self.cfg.state_dir, false)?;
        let team_fd = team::open_team(&state, &self.cfg.state_dir, false)?
            .ok_or_else(|| PluginError::Unsafe("team folder is missing".into()))?;
        let fail = |e: Errno| PluginError::Write(format!("moving the new clone in place: {e}"));
        match rustix::fs::statat(&team_fd, SRC, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => {
                return team::rename_noreplace(team_fd.as_fd(), next.as_bytes(), SRC.as_bytes())
                    .map_err(fail);
            }
            Err(e) => return Err(PluginError::Unsafe(format!("{SRC}: {e}"))),
            Ok(_) => {}
        }
        match renameat_with(&team_fd, next, &team_fd, SRC, RenameFlags::EXCHANGE) {
            Ok(()) => {}
            // A file system without RENAME_EXCHANGE: the old clone goes aside first, so `src`
            // is missing for a moment (a reader then waits for the next download).
            Err(Errno::INVAL | Errno::NOSYS) => {
                let aside = format!(
                    ".tmp-{}-old-{:016x}",
                    std::process::id(),
                    team::random_u64()
                );
                team::rename_noreplace(team_fd.as_fd(), SRC.as_bytes(), aside.as_bytes())
                    .map_err(fail)?;
                if let Err(e) =
                    team::rename_noreplace(team_fd.as_fd(), next.as_bytes(), SRC.as_bytes())
                {
                    let _ =
                        team::rename_noreplace(team_fd.as_fd(), aside.as_bytes(), SRC.as_bytes());
                    return Err(fail(e));
                }
                let _ = team::remove_tree(team_fd.as_fd(), aside.as_bytes(), 0);
                return Ok(());
            }
            Err(e) => return Err(fail(e)),
        }
        // `next` now names the old clone.
        if let Err(e) = team::remove_tree(team_fd.as_fd(), next.as_bytes(), 0) {
            tracing::warn!("plugin: removing the old clone failed: {e}");
        }
        Ok(())
    }

    fn fetch(&self) -> Outcome {
        let reader = match self.reader() {
            Ok(r) => r,
            Err(e) => {
                return Outcome::Failed {
                    key: "unsafe".into(),
                    notice: None,
                    error: e.to_string(),
                };
            }
        };
        let using = reader.head().ok().map(|o| o.as_str().to_string());
        let fetched = self
            .repo_with(self.cfg.timeout)
            .and_then(|r| r.plugin_fetch().map_err(PluginError::from));
        let (head, incoming) = match fetched {
            Ok(Fetched::Same(_)) => return Outcome::Good(None),
            Ok(Fetched::Ahead { head, incoming }) => (head, incoming),
            Err(PluginError::Git(m)) if m.starts_with("not a fast-forward") => {
                return Outcome::Failed {
                    key: "rewritten".into(),
                    notice: Some(PluginNotice::Rewritten {
                        using: using.clone(),
                    }),
                    error: m,
                };
            }
            Err(e) => {
                let reason = clip(&e.to_string());
                return Outcome::Failed {
                    key: "fetch".into(),
                    notice: Some(PluginNotice::FetchFailed {
                        reason: reason.clone(),
                        using,
                    }),
                    error: reason,
                };
            }
        };
        if let Err(e) = self.export(&reader, &incoming) {
            let reason = clip(&e.to_string());
            return Outcome::Failed {
                key: format!("refused:{incoming}"),
                notice: Some(PluginNotice::CommitRefused {
                    commit: incoming.as_str().to_string(),
                    reason: reason.clone(),
                    using,
                }),
                error: reason,
            };
        }
        match reader.plugin_advance(&head, &incoming) {
            Ok(()) => Outcome::Good(Some(PluginNotice::Updated {
                commit: incoming.as_str().to_string(),
            })),
            Err(e) => {
                let reason = clip(&e.to_string());
                Outcome::Failed {
                    key: "fetch".into(),
                    notice: Some(PluginNotice::FetchFailed {
                        reason: reason.clone(),
                        using,
                    }),
                    error: reason,
                }
            }
        }
    }

    /// `flock` exclusive on `<state>/team/src.lock`, waiting up to the fetch timeout for
    /// another vr-ide; `None` when it stayed busy.
    fn src_lock(&self) -> Result<Option<OwnedFd>, PluginError> {
        let state = team::open_state(&self.cfg.state_dir, true)?;
        let team_fd = team::open_team(&state, &self.cfg.state_dir, true)?
            .ok_or_else(|| PluginError::Unsafe("team folder is missing".into()))?;
        let shown = self.team_path().join(SRC_LOCK).display().to_string();
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&team_fd, SRC_LOCK, flags, Mode::from_raw_mode(0o600))
            .map_err(|e| match e {
                Errno::LOOP => PluginError::Unsafe(format!("{shown} is a symbolic link")),
                e => PluginError::Unsafe(format!("{shown}: {e}")),
            })?;
        let st = rustix::fs::fstat(&fd).map_err(|e| PluginError::Unsafe(e.to_string()))?;
        if FileType::from_raw_mode(team::mode_of(&st)) != FileType::RegularFile
            || team::uid_of(&st) != team::euid()
        {
            return Err(PluginError::Unsafe(format!(
                "{shown} is not a file of this user"
            )));
        }
        let started = Instant::now();
        loop {
            match rustix::fs::flock(&fd, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => return Ok(Some(fd)),
                Err(Errno::WOULDBLOCK | Errno::INTR)
                    if started.elapsed() < self.cfg.timeout.max(Duration::from_millis(50)) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(Errno::WOULDBLOCK) => return Ok(None),
                Err(e) => return Err(PluginError::Unsafe(format!("{shown}: {e}"))),
            }
        }
    }

    /// The verified snapshot of `commit`, exported when missing and exported again (after
    /// moving the old one aside) when it does not match. `true`: it was exported again.
    fn export(&self, repo: &PluginRepo, commit: &Oid) -> Result<(Snapshot, bool), PluginError> {
        let r = self.export_checked(repo, commit);
        if let Err(PluginError::Damaged(_)) = &r {
            // The next due download (FETCH_EVERY after the last one, as any other) clones
            // afresh; a fault that keeps damaging objects never re-clones on every tab.
            self.damaged.store(true, Ordering::SeqCst);
        }
        r
    }

    /// An existing snapshot is judged by the walk (file set, modes, owner, no symlink) and by
    /// hashing its files against the ls-tree oids, never by the clone's blob bytes: a damaged
    /// clone cannot move a good snapshot aside. The bytes are read only to (re)install.
    fn export_checked(
        &self,
        repo: &PluginRepo,
        commit: &Oid,
    ) -> Result<(Snapshot, bool), PluginError> {
        let tree = repo.tree(commit)?;
        let ids = |root: &Path| id_mismatch(repo, root, &tree);
        let shape = Node::of(&tree, None);
        let mut full: Option<Node> = None;
        let state_dir = &self.cfg.state_dir;
        let state = team::open_state(state_dir, true)?;
        let team_fd = team::open_team(&state, state_dir, true)?
            .ok_or_else(|| PluginError::Unsafe("team folder is missing".into()))?;
        let team_path = self.team_path();
        let lock = TeamLock::shared(team_fd.as_fd(), &team_path)?;
        let snap_path = team_path.join(SNAP);
        let snap = open_snap(&team_fd, &team_path, true)?
            .ok_or_else(|| PluginError::Unsafe(format!("{} is missing", snap_path.display())))?;
        let name = commit.as_str();
        let path = snap_path.join(name);
        let mut again = false;
        for _ in 0..2 {
            let verdict = match existing(snap.as_fd(), &snap_path, name, &shape)? {
                Verdict::Good => match ids(&path)? {
                    Some(reason) => Verdict::Bad(reason),
                    None => Verdict::Good,
                },
                v => v,
            };
            match verdict {
                Verdict::Good => {
                    return Ok((
                        Snapshot {
                            commit: commit.clone(),
                            path,
                            lock,
                        },
                        again,
                    ));
                }
                Verdict::Bad(reason) => {
                    tracing::warn!(
                        "plugin snapshot {name} does not match ({reason}); moving it aside"
                    );
                    move_aside(snap.as_fd(), name)?;
                    again = true;
                }
                Verdict::Absent => {}
            }
            let node = match &full {
                Some(n) => n,
                None => {
                    let oids: Vec<Oid> = tree.iter().map(|e| e.oid.clone()).collect();
                    let blobs = repo.blobs(&oids, self.cfg.max_bytes)?;
                    full.insert(Node::of(&tree, Some(blobs)))
                }
            };
            if install(snap.as_fd(), &snap_path, name, node, &ids)? {
                return Ok((
                    Snapshot {
                        commit: commit.clone(),
                        path,
                        lock,
                    },
                    again,
                ));
            }
        }
        Err(PluginError::Write(
            "another process keeps writing a snapshot that does not match".into(),
        ))
    }
}

/// What a fresh clone takes over from the clone it replaces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// The old clone's branch and kept tips (settings change, damage).
    OldTips,
    /// Nothing (no old clone, or one whose config vr-ide did not write).
    Nothing,
}

enum Outcome {
    Good(Option<PluginNotice>),
    Failed {
        /// Same key twice in a row: the notice is not repeated.
        key: String,
        notice: Option<PluginNotice>,
        error: String,
    },
}

fn clip(s: &str) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= REASON_MAX {
        one_line
    } else {
        let mut t: String = one_line.chars().take(REASON_MAX).collect();
        t.push('…');
        t
    }
}

// ---------------------------------------------------------------------------------------------
// The snap folder (SEC-T2)

/// `<state>/team/snap`, created 0700 when `create`; `None` when missing and not created.
fn open_snap(
    team_fd: &OwnedFd,
    team_path: &Path,
    create: bool,
) -> Result<Option<OwnedFd>, PluginError> {
    let shown = team_path.join(SNAP).display().to_string();
    if create {
        match rustix::fs::mkdirat(team_fd, SNAP, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(PluginError::Write(format!("{shown}: {e}"))),
        }
    }
    let st = match rustix::fs::statat(team_fd, SNAP, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(PluginError::Unsafe(format!("{shown}: {e}"))),
    };
    match FileType::from_raw_mode(team::mode_of(&st)) {
        FileType::Symlink => {
            return Err(PluginError::Unsafe(format!("{shown} is a symbolic link")));
        }
        FileType::Directory => {}
        _ => return Err(PluginError::Unsafe(format!("{shown} is not a folder"))),
    }
    let fd =
        rustix::fs::openat(team_fd, SNAP, team::dir_flags(), Mode::empty()).map_err(
            |e| match e {
                Errno::LOOP | Errno::NOTDIR => {
                    PluginError::Unsafe(format!("{shown} is a symbolic link"))
                }
                e => PluginError::Unsafe(format!("{shown}: {e}")),
            },
        )?;
    let st = rustix::fs::fstat(&fd).map_err(|e| PluginError::Unsafe(e.to_string()))?;
    team::check_root(team::uid_of(&st), team::mode_of(&st), team::euid())
        .map_err(|m| PluginError::Unsafe(format!("{shown} {m}")))?;
    Ok(Some(fd))
}

// ---------------------------------------------------------------------------------------------
// Expected tree and verification (SEC-T3, SEC-T4)

/// A commit's files as a dir tree: name → (written mode, bytes) and name → sub-tree. The
/// bytes are `None` in a shape used only to check an existing snapshot.
#[derive(Default)]
struct Node {
    files: BTreeMap<String, (u32, Option<Vec<u8>>)>,
    dirs: BTreeMap<String, Node>,
}

impl Node {
    /// `tree` comes from vr-git-write's `tree` verb: plain paths, regular files only; `blobs`
    /// in the same order, or `None` for the shape.
    fn of(tree: &[TreeEntry], blobs: Option<Vec<Vec<u8>>>) -> Node {
        let mut root = Node::default();
        let mut blobs = blobs.map(Vec::into_iter);
        for e in tree {
            let bytes = blobs.as_mut().and_then(Iterator::next);
            let mut parts: Vec<&str> = e.path.split('/').collect();
            let file = parts.pop().unwrap_or(&e.path);
            let mut node = &mut root;
            for p in parts {
                node = node.dirs.entry(p.to_string()).or_default();
            }
            let mode = if e.mode == 0o100755 {
                EXEC_MODE
            } else {
                FILE_MODE
            };
            node.files.insert(file.to_string(), (mode, bytes));
        }
        root
    }
}

enum Verdict {
    Good,
    Absent,
    Bad(String),
}

fn existing(
    snap: BorrowedFd,
    snap_path: &Path,
    name: &str,
    tree: &Node,
) -> Result<Verdict, PluginError> {
    let st = match rustix::fs::statat(snap, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(Verdict::Absent),
        Err(e) => return Err(PluginError::Unsafe(format!("{name}: {e}"))),
    };
    match FileType::from_raw_mode(team::mode_of(&st)) {
        FileType::Symlink => Err(symlink(snap_path, name)),
        FileType::Directory => {
            let fd = match rustix::fs::openat(snap, name, team::dir_flags(), Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::LOOP | Errno::NOTDIR) => return Err(symlink(snap_path, name)),
                Err(Errno::NOENT) => return Ok(Verdict::Absent),
                Err(e) => return Ok(Verdict::Bad(format!("{name}: {e}"))),
            };
            let mut bad = None;
            match rustix::fs::fstat(&fd) {
                Ok(st) => check_meta(&st, DIR_MODE, name, &mut bad),
                Err(e) => note(&mut bad, format!("{name}: {e}")),
            }
            verify_dir(fd.as_fd(), snap_path, name, tree, &mut bad, 0)?;
            Ok(match bad {
                Some(r) => Verdict::Bad(r),
                None => Verdict::Good,
            })
        }
        _ => Ok(Verdict::Bad(format!("{name} is not a folder"))),
    }
}

fn symlink(snap_path: &Path, rel: &str) -> PluginError {
    PluginError::Unsafe(format!(
        "{} is a symbolic link",
        team::shown_path(snap_path, rel)
    ))
}

fn note(bad: &mut Option<String>, reason: String) {
    if bad.is_none() {
        *bad = Some(reason);
    }
}

fn check_meta(st: &Stat, mode: u32, rel: &str, bad: &mut Option<String>) {
    if team::uid_of(st) != team::euid() {
        note(bad, format!("{rel} is not owned by this user"));
    } else if team::mode_of(st) & 0o7777 != mode {
        note(
            bad,
            format!(
                "{rel} has mode {:o}, not {mode:o}",
                team::mode_of(st) & 0o7777
            ),
        );
    }
}

/// Checks the dir behind `fd` against `node`, walking on after a mismatch so that a symlink
/// further down still refuses instead of being moved aside.
fn verify_dir(
    fd: BorrowedFd,
    snap_path: &Path,
    rel: &str,
    node: &Node,
    bad: &mut Option<String>,
    depth: usize,
) -> Result<(), PluginError> {
    if depth > team::MAX_DEPTH {
        note(bad, format!("{rel}: too deep"));
        return Ok(());
    }
    let names = match team::list(fd) {
        Ok(n) => n,
        Err(e) => {
            note(bad, format!("{rel}: {e}"));
            return Ok(());
        }
    };
    let mut seen = 0usize;
    for raw in &names {
        let shown = String::from_utf8_lossy(raw).into_owned();
        let sub_rel = format!("{rel}/{shown}");
        let st = match rustix::fs::statat(fd, raw.as_slice(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(e) => {
                note(bad, format!("{sub_rel}: {e}"));
                continue;
            }
        };
        let key = std::str::from_utf8(raw).ok();
        match FileType::from_raw_mode(team::mode_of(&st)) {
            FileType::Symlink => return Err(symlink(snap_path, &sub_rel)),
            FileType::Directory => {
                let sub = key.and_then(|k| node.dirs.get(k));
                match sub {
                    Some(_) => {
                        seen += 1;
                        check_meta(&st, DIR_MODE, &sub_rel, bad);
                    }
                    None => note(bad, format!("{sub_rel}: extra folder")),
                }
                let child = match rustix::fs::openat(
                    fd,
                    raw.as_slice(),
                    team::dir_flags(),
                    Mode::empty(),
                ) {
                    Ok(c) => c,
                    Err(Errno::LOOP | Errno::NOTDIR) => {
                        return Err(symlink(snap_path, &sub_rel));
                    }
                    Err(e) => {
                        note(bad, format!("{sub_rel}: {e}"));
                        continue;
                    }
                };
                let empty = Node::default();
                verify_dir(
                    child.as_fd(),
                    snap_path,
                    &sub_rel,
                    sub.unwrap_or(&empty),
                    bad,
                    depth + 1,
                )?;
            }
            FileType::RegularFile => {
                let Some((mode, bytes)) = key.and_then(|k| node.files.get(k)) else {
                    note(bad, format!("{sub_rel}: extra file"));
                    continue;
                };
                seen += 1;
                check_meta(&st, *mode, &sub_rel, bad);
                if let (None, Some(bytes)) = (&bad, bytes) {
                    check_bytes(fd, raw, &st, bytes, &sub_rel, bad);
                }
            }
            _ => note(bad, format!("{sub_rel}: not a regular file or folder")),
        }
    }
    if seen != node.files.len() + node.dirs.len() {
        let present = |k: &str| names.iter().any(|n| n.as_slice() == k.as_bytes());
        let missing = node
            .files
            .keys()
            .chain(node.dirs.keys())
            .find(|k| !present(k))
            .cloned()
            .unwrap_or_else(|| "?".into());
        note(bad, format!("{rel}/{missing}: missing"));
    }
    Ok(())
}

/// Hashes every file of the snapshot at `root` with git (one process) and compares each id
/// with its ls-tree oid; the first file that differs, if any. Run after [`verify_dir`] found no
/// symlink, so each path is the file that was checked.
fn id_mismatch(
    repo: &PluginRepo,
    root: &Path,
    tree: &[TreeEntry],
) -> Result<Option<String>, PluginError> {
    let paths: Vec<PathBuf> = tree.iter().map(|e| root.join(&e.path)).collect();
    let ids = repo.hash_files(&paths)?;
    Ok(tree
        .iter()
        .zip(&ids)
        .find(|(e, id)| e.oid != **id)
        .map(|(e, id)| format!("{} hashes to {id}, not {}", e.path, e.oid)))
}

/// The file's bytes equal the blob git returned for its ls-tree oid.
fn check_bytes(
    dir: BorrowedFd,
    raw: &[u8],
    st: &Stat,
    want: &[u8],
    rel: &str,
    bad: &mut Option<String>,
) {
    if u64::try_from(st.st_size).ok() != Some(want.len() as u64) {
        note(bad, format!("{rel}: size differs"));
        return;
    }
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(dir, raw, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(e) => {
            note(bad, format!("{rel}: {e}"));
            return;
        }
    };
    match rustix::fs::fstat(&fd) {
        Ok(now)
            if now.st_ino == st.st_ino
                && FileType::from_raw_mode(team::mode_of(&now)) == FileType::RegularFile => {}
        _ => {
            note(bad, format!("{rel}: changed while checked"));
            return;
        }
    }
    let mut got = Vec::with_capacity(want.len() + 1);
    let read = std::fs::File::from(fd)
        .take(want.len() as u64 + 1)
        .read_to_end(&mut got);
    if read.is_err() || got != want {
        note(bad, format!("{rel}: content differs"));
    }
}

// ---------------------------------------------------------------------------------------------
// Writing (SEC-T5, SEC-T6)

/// Writes the snapshot into `<snap>/.tmp-<pid>-<rand>`, checks it, and renames it to
/// `<snap>/<name>`. `Ok(false)`: another process renamed its snapshot there first.
fn install(
    snap: BorrowedFd,
    snap_path: &Path,
    name: &str,
    tree: &Node,
    ids: &dyn Fn(&Path) -> Result<Option<String>, PluginError>,
) -> Result<bool, PluginError> {
    let tmp = format!(".tmp-{}-{:016x}", std::process::id(), team::random_u64());
    rustix::fs::mkdirat(snap, tmp.as_str(), Mode::from_raw_mode(0o700))
        .map_err(|e| PluginError::Write(format!("{}: {e}", snap_path.display())))?;
    let written = rustix::fs::openat(snap, tmp.as_str(), team::dir_flags(), Mode::empty())
        .map_err(std::io::Error::from)
        .and_then(|fd| {
            write_dir(fd.as_fd(), tree)?;
            rustix::fs::fsync(&fd)?;
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(DIR_MODE))?;
            Ok(fd)
        });
    let fd = match written {
        Ok(fd) => fd,
        Err(e) => {
            let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
            return Err(PluginError::Write(format!(
                "writing a snapshot failed: {e}"
            )));
        }
    };
    let mut bad = None;
    match rustix::fs::fstat(&fd) {
        Ok(st) => check_meta(&st, DIR_MODE, &tmp, &mut bad),
        Err(e) => note(&mut bad, e.to_string()),
    }
    let checked = verify_dir(fd.as_fd(), snap_path, &tmp, tree, &mut bad, 0);
    drop(fd);
    if let Err(e) = checked {
        let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
        return Err(e);
    }
    if let Some(reason) = bad {
        let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
        return Err(PluginError::Write(format!(
            "a fresh snapshot does not match: {reason}"
        )));
    }
    // The bytes written are what git returned for each blob; git did not re-hash them, so a
    // file whose hash differs from its ls-tree oid means a damaged object in the clone.
    match ids(&snap_path.join(&tmp)) {
        Ok(None) => {}
        Ok(Some(reason)) => {
            let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
            return Err(PluginError::Damaged(reason));
        }
        Err(e) => {
            let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
            return Err(e);
        }
    }
    match team::rename_noreplace(snap, tmp.as_bytes(), name.as_bytes()) {
        Ok(()) => {
            let _ = rustix::fs::fsync(snap);
            Ok(true)
        }
        Err(Errno::EXIST | Errno::NOTEMPTY) => {
            let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
            Ok(false)
        }
        Err(e) => {
            let _ = team::remove_tree(snap, tmp.as_bytes(), 0);
            Err(PluginError::Write(format!("{name}: {e}")))
        }
    }
}

fn write_dir(fd: BorrowedFd, node: &Node) -> std::io::Result<()> {
    for (name, (mode, bytes)) in &node.files {
        let Some(bytes) = bytes else {
            return Err(std::io::Error::other(format!("{name}: no bytes to write")));
        };
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = rustix::fs::openat(fd, name.as_str(), flags, Mode::from_raw_mode(0o600))?;
        let mut file = std::fs::File::from(file);
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        rustix::fs::fchmod(&file, Mode::from_raw_mode(*mode))?;
    }
    for (name, sub) in &node.dirs {
        rustix::fs::mkdirat(fd, name.as_str(), Mode::from_raw_mode(0o700))?;
        let child = rustix::fs::openat(fd, name.as_str(), team::dir_flags(), Mode::empty())?;
        write_dir(child.as_fd(), sub)?;
        rustix::fs::fsync(&child)?;
        // Read-only bottom-up: the children are done before their dir loses its write bit.
        rustix::fs::fchmod(&child, Mode::from_raw_mode(DIR_MODE))?;
    }
    Ok(())
}

fn move_aside(snap: BorrowedFd, name: &str) -> Result<(), PluginError> {
    let aside = format!(
        "{name}.bad-{}-{}-{:08x}",
        team::now_secs(),
        std::process::id(),
        team::random_u64() as u32
    );
    match team::rename_noreplace(snap, name.as_bytes(), aside.as_bytes()) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(e) => Err(PluginError::Write(format!("moving {name} aside: {e}"))),
    }
}

// ---------------------------------------------------------------------------------------------
// Cleanup at start (SEC-T7)

/// vr-ide start only: [`cleanup`] with the running `--plugin-dir` values read from `/proc`
/// once the spawn lock is held, on a detached thread so start never waits on the scan. `keep`
/// are the commits pinned by run records. The handle is only for tests.
pub fn cleanup_at_start(
    state_dir: &Path,
    keep: Vec<Oid>,
) -> Option<std::thread::JoinHandle<team::Cleaned>> {
    let dir = state_dir.to_path_buf();
    std::thread::Builder::new()
        .name("plugin-cleanup".into())
        .spawn(move || {
            let done = cleanup_with(
                &dir,
                Box::new(team::running_plugin_dirs),
                &keep,
                team::now_secs(),
                &team::pid_alive,
            );
            if !done.removed.is_empty() {
                tracing::info!("plugin: removed old snapshots {:?}", done.removed);
            }
            done
        })
        .ok()
}

/// Removes, under `<state>/team/snap`: snapshots whose commit is not in `keep` and that no
/// value in `running` names, `<commit>.bad-*` older than 7 days, and `.tmp-<pid>-*` of a
/// process that is gone, all only when `running` is complete. Other names are left alone. The
/// pass is skipped while a launch holds the spawn lock.
pub fn cleanup(state_dir: &Path, running: &RunningDirs, keep: &[Oid]) -> team::Cleaned {
    let running = running.clone();
    cleanup_with(
        state_dir,
        Box::new(move || running),
        keep,
        team::now_secs(),
        &team::pid_alive,
    )
}

pub(crate) fn cleanup_with(
    state_dir: &Path,
    running: team::Scan,
    keep: &[Oid],
    now: u64,
    alive: &dyn Fn(i32) -> bool,
) -> team::Cleaned {
    let mut done = team::Cleaned::default();
    let team_path = state_dir.join(team::TEAM_DIR);
    let opened = team::open_state(state_dir, false)
        .map_err(PluginError::from)
        .and_then(|s| Ok(team::open_team(&s, state_dir, false)?))
        .and_then(|t| match t {
            Some(t) => Ok(open_snap(&t, &team_path, false)?.map(|s| (t, s))),
            None => Ok(None),
        });
    let (team_fd, snap) = match opened {
        Ok(Some(pair)) => pair,
        Ok(None) => return done,
        Err(e) => {
            tracing::warn!("plugin cleanup skipped: {e}");
            return done;
        }
    };
    let Some(_lock) = TeamLock::exclusive(team_fd.as_fd(), &team_path) else {
        tracing::info!("plugin cleanup skipped: a launch holds the lock");
        return done;
    };
    let Some(running) = team::scan(running) else {
        tracing::warn!("plugin cleanup skipped: the process scan did not finish in time");
        return done;
    };
    let Ok(names) = team::list(snap.as_fd()) else {
        return done;
    };
    for raw in names {
        let Ok(name) = String::from_utf8(raw) else {
            continue;
        };
        let remove = match classify(&name) {
            Kind::Other => continue,
            _ if !running.complete || running.uses(&name) => false,
            Kind::Snap => !keep.iter().any(|k| k.as_str() == name),
            Kind::Bad(secs) => secs.is_some_and(|s| now.saturating_sub(s) > team::BAD_KEEP_SECS),
            Kind::Tmp(pid) => pid.is_some_and(|p| p != std::process::id() as i32 && !alive(p)),
        };
        if remove && team::remove_tree(snap.as_fd(), name.as_bytes(), 0).is_ok() {
            done.removed.push(name);
        } else {
            done.kept.push(name);
        }
    }
    done
}

enum Kind {
    Snap,
    Bad(Option<u64>),
    Tmp(Option<i32>),
    Other,
}

fn is_commit(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn classify(name: &str) -> Kind {
    if is_commit(name) {
        return Kind::Snap;
    }
    if let Some((h, rest)) = name.split_once(".bad-")
        && is_commit(h)
    {
        return Kind::Bad(rest.split('-').next().and_then(|s| s.parse().ok()));
    }
    if let Some(rest) = name.strip_prefix(".tmp-") {
        return Kind::Tmp(rest.split('-').next().and_then(|s| s.parse().ok()));
    }
    Kind::Other
}
