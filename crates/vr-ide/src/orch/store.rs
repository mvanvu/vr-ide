//! Board store: `board-<feature>.json` is the source of truth while vr-ide orchestrates, and the
//! markdown board (`02_tasks*.md`) is rendered from it after every change (plan "Board",
//! AC-O1, AC-O2, AC-O12, SEC-O11).
//!
//! - Every file is opened relative to a no-follow handle of the repo's `.ai-dev-team/` and its
//!   `workspace/`, with `O_NOFOLLOW` on the last component; writes go temp + rename.
//! - Writers take an exclusive `flock` on the workspace directory and check the revision they
//!   last saw against the one on disk; a mismatch is `Stale` and the caller retries.
//! - The JSON remembers the SHA-256 of the whole markdown document as last rendered or imported.
//!   A different document means it was edited outside vr-ide: the markdown wins, it is
//!   re-imported (runtime fields kept by row ID, revision bumped) and never overwritten.
//! - The render re-checks that hash under the flock right before its rename (compare-and-swap).
//!   The markdown is renamed before the JSON is written, so a crash between the two leaves a
//!   markdown that the next open re-imports, never a lost change.
//! - One orchestrator per repo: `OrchestratorLock` holds `flock` on `.ai-dev-team/orchestrator.lock`
//!   for its owner's lifetime; any other instance opens the store read-only.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::board::{Board, SCHEMA_VERSION, Status, valid_id};
use super::board_md;

pub const TEAM_DIR: &str = ".ai-dev-team";
pub const WORKSPACE_DIR: &str = "workspace";
pub const ORCHESTRATOR_LOCK: &str = "orchestrator.lock";
/// Lines `.ai-dev-team/.gitignore` must hold once a board JSON exists.
pub const TEAM_IGNORE_LINES: &[&str] = &["workspace/board-*.json", "/orchestrator.lock"];
/// The task worktrees; written to the repo's `info/exclude` (see `ensure_ignore_lines`).
pub const WORKTREES_IGNORE_LINE: &str = ".claude/worktrees/";
/// Board files larger than this are refused instead of read.
const MAX_FILE: u64 = 8 * 1024 * 1024;
const FEATURE_MAX: usize = 32;
/// The feature whose markdown board is `02_tasks.md`; every other one is `02_tasks-<feature>.md`.
pub const MAIN_FEATURE: &str = "main";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------- errors

#[derive(Debug)]
pub enum StoreError {
    /// The feature name is not `[A-Za-z0-9-]{1,32}`.
    BadFeature(String),
    /// `.ai-dev-team/` or `workspace/` is missing, not a directory, or a symlink.
    NotADirectory(PathBuf),
    /// A board file is a symlink or not a regular file; it is left as it is.
    NotARegularFile(String),
    TooLarge(String),
    /// This handle does not hold the orchestrator lock.
    ReadOnly,
    /// There is no board JSON yet (import or create one first).
    NoBoard,
    /// A board JSON already exists (create refused).
    Exists,
    /// The JSON moved on since this handle last read it; the handle now holds the newer board.
    Stale {
        expected: u64,
        found: u64,
    },
    /// The markdown was edited outside vr-ide; it was re-imported at `revision` and the change
    /// was not applied.
    Diverged {
        revision: u64,
    },
    /// Automatic import refused while rows are in progress; the user imports explicitly.
    ImportRefused {
        in_progress: Vec<String>,
    },
    /// The markdown board does not parse; it is kept as it is.
    Unparseable(board_md::ParseError),
    /// The board JSON is not valid or has an unknown schema; it was set aside (owner) or left in
    /// place (read-only).
    Corrupt(String),
    Io(io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::BadFeature(name) => write!(f, "invalid board name {name:?}"),
            StoreError::NotADirectory(p) => {
                write!(f, "{} is not a real directory", p.display())
            }
            StoreError::NotARegularFile(n) => write!(f, "{n} is a link or not a regular file"),
            StoreError::TooLarge(n) => write!(f, "{n} is larger than {MAX_FILE} bytes"),
            StoreError::ReadOnly => write!(f, "another vr-ide orchestrates this repo (read-only)"),
            StoreError::NoBoard => write!(f, "no board yet"),
            StoreError::Exists => write!(f, "the board already exists"),
            StoreError::Stale { expected, found } => {
                write!(f, "board changed (revision {found}, expected {expected})")
            }
            StoreError::Diverged { revision } => write!(
                f,
                "the markdown board was edited outside vr-ide and re-imported (revision {revision})"
            ),
            StoreError::ImportRefused { in_progress } => write!(
                f,
                "not imported while rows are in progress ({}); run Team: Import Board",
                in_progress.join(", ")
            ),
            StoreError::Unparseable(e) => write!(f, "markdown board not readable: {e}"),
            StoreError::Corrupt(why) => write!(f, "board file refused: {why}"),
            StoreError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        StoreError::Io(e)
    }
}

impl From<Errno> for StoreError {
    fn from(e: Errno) -> Self {
        StoreError::Io(e.into())
    }
}

type Result<T> = std::result::Result<T, StoreError>;

// ---------------------------------------------------------------- orchestrator lock

/// Proof that this process orchestrates the repo. Dropping it releases the lock.
#[derive(Debug)]
pub struct OrchestratorLock {
    _fd: OwnedFd,
}

impl OrchestratorLock {
    /// Takes the repo's orchestrator lock; `None` when another instance holds it (that instance
    /// then gets read-only stores and its leaders run the prose path, AC-O12).
    pub fn try_acquire(repo: &Path) -> Result<Option<OrchestratorLock>> {
        let team = open_team_dir(repo)?;
        let fd = rustix::fs::openat(
            &team,
            ORCHESTRATOR_LOCK,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NOCTTY,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|e| no_follow_error(e, ORCHESTRATOR_LOCK))?;
        if FileType::from_raw_mode(rustix::fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
            return Err(StoreError::NotARegularFile(ORCHESTRATOR_LOCK.into()));
        }
        match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(OrchestratorLock { _fd: fd })),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// How a store may touch the disk.
#[derive(Debug, Clone)]
pub enum Access {
    /// This process holds the orchestrator lock: it imports, reconciles and writes.
    Owner(Arc<OrchestratorLock>),
    /// Another instance orchestrates: read and show only, nothing is written or moved.
    ReadOnly,
}

// ---------------------------------------------------------------- the JSON file

/// The JSON layout: the board plus what only the store needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoreFile {
    #[serde(flatten)]
    board: Board,
    /// SHA-256 of the whole markdown document as last rendered or imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rendered_sha256: Option<String>,
    /// Process of the agent supervising a row, for reconcile on start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pids: BTreeMap<String, u32>,
}

fn decode(bytes: &[u8]) -> std::result::Result<StoreFile, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("not JSON ({e})"))?;
    match value.get("schema").and_then(|s| s.as_u64()) {
        Some(v) if v == u64::from(SCHEMA_VERSION) => {}
        Some(v) => return Err(format!("unknown schema {v}")),
        None => return Err("no schema version".into()),
    }
    let file: StoreFile =
        serde_json::from_value(value).map_err(|e| format!("not a board ({e})"))?;
    if let Some(bad) = file.pids.keys().find(|id| !valid_id(id)) {
        return Err(format!("invalid row id {bad:?}"));
    }
    if let Some(h) = &file.rendered_sha256
        && !(h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("invalid markdown hash".into());
    }
    Ok(file)
}

/// Row states during which an automatic import would race a leader that is working.
fn in_progress(board: &Board) -> Vec<String> {
    board
        .rows
        .iter()
        .filter(|r| {
            matches!(
                r.status_kind(),
                Some(
                    Status::InProgress
                        | Status::Running
                        | Status::Review
                        | Status::Qc
                        | Status::Fix
                        | Status::Merging
                )
            )
        })
        .map(|r| r.id.clone())
        .collect()
}

/// Markdown wins: its rows and text replace the board; each row keeps the runtime fields and
/// pid of the old row with the same ID; rows gone from the markdown lose theirs.
fn reimport(old: &StoreFile, mut parsed: Board, md_sha: String) -> StoreFile {
    for row in &mut parsed.rows {
        if let Some(prev) = old.board.row(&row.id) {
            row.runtime = prev.runtime.clone();
        }
    }
    let pids = old
        .pids
        .iter()
        .filter(|(id, _)| parsed.row(id).is_some())
        .map(|(id, pid)| (id.clone(), *pid))
        .collect();
    parsed.schema = SCHEMA_VERSION;
    parsed.revision = old.board.revision.max(parsed.revision) + 1;
    StoreFile {
        board: parsed,
        rendered_sha256: Some(md_sha),
        pids,
    }
}

// ---------------------------------------------------------------- names

/// `(json, markdown)` file names of a feature's board.
pub fn board_names(feature: &str) -> Result<(String, String)> {
    let ok = (1..=FEATURE_MAX).contains(&feature.len())
        && feature
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return Err(StoreError::BadFeature(feature.to_owned()));
    }
    let md = if feature == MAIN_FEATURE {
        "02_tasks.md".to_owned()
    } else {
        format!("02_tasks-{feature}.md")
    };
    Ok((format!("board-{feature}.json"), md))
}

// ---------------------------------------------------------------- the store

/// Called between writing the markdown temp file and renaming it (tests only).
#[cfg(test)]
type Hook = Box<dyn Fn() + Send>;

pub struct BoardStore {
    access: Access,
    repo: PathBuf,
    feature: String,
    json_name: String,
    md_name: String,
    ws: OwnedFd,
    state: Option<StoreFile>,
    notices: Vec<String>,
    #[cfg(test)]
    before_md_rename: Option<Hook>,
}

impl fmt::Debug for BoardStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoardStore")
            .field("feature", &self.feature)
            .field("writable", &self.is_writable())
            .field("revision", &self.revision())
            .finish_non_exhaustive()
    }
}

impl BoardStore {
    /// Opens a feature's board. As owner: a corrupt JSON is set aside, a missing one is imported
    /// from the markdown when no row is in progress, a diverged markdown is re-imported, and rows
    /// left running by a dead process are paused. Read-only: the same view, nothing written.
    pub fn open(repo: &Path, feature: &str, access: Access) -> Result<BoardStore> {
        Self::open_with(repo, feature, access, &pid_alive)
    }

    /// `open` with the liveness check used by reconcile.
    pub fn open_with(
        repo: &Path,
        feature: &str,
        access: Access,
        alive: &dyn Fn(u32) -> bool,
    ) -> Result<BoardStore> {
        let (json_name, md_name) = board_names(feature)?;
        let team = open_team_dir(repo)?;
        let writable = matches!(access, Access::Owner(_));
        let ws = open_workspace(&team, repo, writable)?;
        let mut store = BoardStore {
            access,
            repo: repo.to_path_buf(),
            feature: feature.to_owned(),
            json_name,
            md_name,
            ws,
            state: None,
            notices: Vec::new(),
            #[cfg(test)]
            before_md_rename: None,
        };
        if writable {
            let _lock = store.lock()?;
            store.sync_locked(false)?;
            store.reconcile_locked(alive)?;
        } else {
            store.load_read_only()?;
        }
        Ok(store)
    }

    pub fn is_writable(&self) -> bool {
        matches!(self.access, Access::Owner(_))
    }

    pub fn feature(&self) -> &str {
        &self.feature
    }

    pub fn board(&self) -> Option<&Board> {
        self.state.as_ref().map(|s| &s.board)
    }

    pub fn revision(&self) -> Option<u64> {
        self.state.as_ref().map(|s| s.board.revision)
    }

    pub fn pid(&self, id: &str) -> Option<u32> {
        self.state.as_ref()?.pids.get(id).copied()
    }

    /// Repo-relative path of the markdown board.
    pub fn markdown_path(&self) -> PathBuf {
        Path::new(TEAM_DIR).join(WORKSPACE_DIR).join(&self.md_name)
    }

    /// Messages for the user (set aside, re-imported, refused); each is returned once.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Reads the disk again: the owner re-checks divergence, a viewer refreshes its view.
    pub fn reload(&mut self) -> Result<()> {
        if self.is_writable() {
            let _lock = self.lock()?;
            self.sync_locked(false)
        } else {
            self.load_read_only()
        }
    }

    /// "Team: Import Board": imports the markdown even while rows are in progress. An existing
    /// board keeps its runtime fields by row ID and gets a new revision.
    pub fn import_markdown(&mut self) -> Result<u64> {
        self.require_owner()?;
        let _lock = self.lock()?;
        self.sync_locked(true)?;
        let md = self.read_md()?.ok_or(StoreError::NoBoard)?;
        let hash = board_md::sha256_hex(&md);
        match &self.state {
            Some(file) if file.rendered_sha256.as_deref() == Some(hash.as_str()) => {
                Ok(file.board.revision)
            }
            // Not imported: the markdown does not parse (the notice is already queued).
            _ => match board_md::parse(&String::from_utf8_lossy(&md)) {
                Err(e) => Err(StoreError::Unparseable(e)),
                Ok(_) => Err(StoreError::NoBoard),
            },
        }
    }

    /// Creates a board that exists neither as JSON nor as markdown, and renders it.
    pub fn create(&mut self, mut board: Board) -> Result<u64> {
        self.require_owner()?;
        let _lock = self.lock()?;
        if self.read_json_raw()?.is_some() || self.read_md()?.is_some() {
            return Err(StoreError::Exists);
        }
        board.schema = SCHEMA_VERSION;
        board.revision = board.revision.max(1);
        let file = StoreFile {
            board,
            rendered_sha256: None,
            pids: BTreeMap::new(),
        };
        self.commit_locked(file, None)
    }

    /// Applies `edit` to the board, bumps the revision, renders the markdown and saves.
    /// `Stale` / `Diverged`: nothing applied, the handle holds the newer board; retry on it.
    pub fn update(&mut self, edit: impl FnOnce(&mut Board)) -> Result<u64> {
        self.modify(|file| edit(&mut file.board))
    }

    /// Records (or clears) the pid of the process working on a row.
    pub fn set_pid(&mut self, id: &str, pid: Option<u32>) -> Result<u64> {
        if !valid_id(id) {
            return Err(StoreError::Corrupt(format!("invalid row id {id:?}")));
        }
        self.modify(|file| match pid {
            Some(p) => {
                file.pids.insert(id.to_owned(), p);
            }
            None => {
                file.pids.remove(id);
            }
        })
    }

    fn modify(&mut self, edit: impl FnOnce(&mut StoreFile)) -> Result<u64> {
        self.require_owner()?;
        let _lock = self.lock()?;
        let expected = self.revision().ok_or(StoreError::NoBoard)?;
        let disk = match self.read_json_checked()? {
            Some(d) => d,
            None => {
                self.state = None;
                return Err(StoreError::NoBoard);
            }
        };
        if disk.board.revision != expected {
            let found = disk.board.revision;
            self.state = Some(disk);
            return Err(StoreError::Stale { expected, found });
        }
        self.state = Some(disk.clone());
        if let Some(rev) = self.diverged_locked(&disk)? {
            return Err(StoreError::Diverged { revision: rev });
        }
        let previous = disk.rendered_sha256.clone();
        let mut next = disk;
        edit(&mut next);
        next.board.schema = SCHEMA_VERSION;
        next.board.revision = expected + 1;
        self.commit_locked(next, previous.as_deref())
    }

    // ------------------------------------------------------------ internals

    #[cfg(test)]
    fn run_test_hook(&self) {
        if let Some(hook) = &self.before_md_rename {
            hook();
        }
    }

    #[cfg(not(test))]
    fn run_test_hook(&self) {}

    fn require_owner(&self) -> Result<()> {
        if self.is_writable() {
            Ok(())
        } else {
            Err(StoreError::ReadOnly)
        }
    }

    /// Exclusive flock on the workspace directory, through a fresh handle so that two stores
    /// in one process exclude each other too.
    fn lock(&self) -> Result<OwnedFd> {
        let team = open_team_dir(&self.repo)?;
        let ws = open_workspace(&team, &self.repo, false)?;
        rustix::fs::flock(&ws, FlockOperation::LockExclusive)?;
        Ok(ws)
    }

    /// Brings the cached board in line with the disk under the lock (owner only).
    fn sync_locked(&mut self, explicit_import: bool) -> Result<()> {
        let disk = self.read_json_checked()?;
        match disk {
            Some(file) => {
                self.state = Some(file.clone());
                match self.read_md()? {
                    None => {
                        // A deleted markdown holds no prose edit to protect: render it again.
                        let prev = file.rendered_sha256.clone();
                        let mut file = file;
                        file.rendered_sha256 = None;
                        self.commit_locked(file, prev.as_deref()).map(|_| ())
                    }
                    Some(_) => match self.diverged_locked(&file) {
                        Ok(_) => Ok(()),
                        Err(StoreError::Unparseable(_)) => Ok(()),
                        Err(e) => Err(e),
                    },
                }
            }
            None => {
                self.state = None;
                let Some(md) = self.read_md()? else {
                    return Ok(());
                };
                let parsed = match board_md::parse(&String::from_utf8_lossy(&md)) {
                    Ok(b) => b,
                    Err(e) => {
                        self.notices.push(format!(
                            "{}: {}",
                            self.md_name,
                            StoreError::Unparseable(e)
                        ));
                        return Ok(());
                    }
                };
                let busy = in_progress(&parsed);
                if !busy.is_empty() && !explicit_import {
                    self.notices.push(format!(
                        "{}: {}",
                        self.md_name,
                        StoreError::ImportRefused { in_progress: busy }
                    ));
                    return Ok(());
                }
                let mut board = parsed;
                board.schema = SCHEMA_VERSION;
                board.revision += 1;
                let file = StoreFile {
                    board,
                    rendered_sha256: Some(board_md::sha256_hex(&md)),
                    pids: BTreeMap::new(),
                };
                self.write_json(&file)?;
                self.state = Some(file);
                Ok(())
            }
        }
    }

    /// Re-imports the markdown when it is not the document last rendered or imported. Returns
    /// the new revision when it did; an unparseable markdown is refused with a notice and kept.
    fn diverged_locked(&mut self, file: &StoreFile) -> Result<Option<u64>> {
        let Some(md) = self.read_md()? else {
            return Ok(None);
        };
        let hash = board_md::sha256_hex(&md);
        if file.rendered_sha256.as_deref() == Some(hash.as_str()) {
            return Ok(None);
        }
        let parsed = match board_md::parse(&String::from_utf8_lossy(&md)) {
            Ok(b) => b,
            Err(e) => {
                self.notices.push(format!(
                    "{}: edited outside vr-ide and {}; kept as it is, board changes wait until it is fixed",
                    self.md_name,
                    StoreError::Unparseable(e.clone())
                ));
                return Err(StoreError::Unparseable(e));
            }
        };
        let next = reimport(file, parsed, hash);
        self.write_json(&next)?;
        let rev = next.board.revision;
        self.notices.push(format!(
            "{}: edited outside vr-ide; re-imported as revision {rev}",
            self.md_name
        ));
        self.state = Some(next);
        Ok(Some(rev))
    }

    /// Running rows whose agent is gone become paused (resumable by session id, AC-O12):
    /// a `running` row with no live pid, or an `in progress` row whose recorded pid is dead.
    /// An `in progress` row with no pid belongs to a prose leader and is left alone (AC-O10).
    fn reconcile_locked(&mut self, alive: &dyn Fn(u32) -> bool) -> Result<()> {
        let Some(file) = self.state.clone() else {
            return Ok(());
        };
        let mut next = file.clone();
        let mut paused = Vec::new();
        for row in &mut next.board.rows {
            let pid = file.pids.get(&row.id).copied();
            let stale = match row.status_kind() {
                Some(Status::Running) => !pid.is_some_and(alive),
                Some(Status::InProgress) => pid.is_some_and(|p| !alive(p)),
                _ => false,
            };
            if stale {
                row.status = "paused".into();
                next.pids.remove(&row.id);
                paused.push(row.id.clone());
            }
        }
        if paused.is_empty() {
            return Ok(());
        }
        next.board.revision += 1;
        let previous = file.rendered_sha256.clone();
        match self.commit_locked(next, previous.as_deref()) {
            Ok(_) => {
                self.notices.push(format!(
                    "{}: paused rows whose agent is gone: {}",
                    self.md_name,
                    paused.join(", ")
                ));
                Ok(())
            }
            // The markdown changed under us and was re-imported; the next open reconciles.
            Err(StoreError::Diverged { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Renders the markdown (compare-and-swap against `expected_md`, the hash of the document
    /// the change was based on; `None` = no markdown yet), then writes the JSON.
    fn commit_locked(&mut self, mut file: StoreFile, expected_md: Option<&str>) -> Result<u64> {
        let doc = board_md::render(&file.board);
        let new_hash = board_md::sha256_hex(doc.as_bytes());
        let mode =
            match rustix::fs::statat(&self.ws, self.md_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => {
                    Mode::from_raw_mode(st.st_mode & 0o777)
                }
                Ok(_) => return Err(StoreError::NotARegularFile(self.md_name.clone())),
                Err(Errno::NOENT) => Mode::from_raw_mode(0o644),
                Err(e) => return Err(e.into()),
            };
        let tmp = write_temp(&self.ws, &self.md_name, doc.as_bytes(), mode)?;
        self.run_test_hook();
        // Compare-and-swap: the markdown must still be the document this change was based on.
        let current = match self.read_md() {
            Ok(md) => md.map(|m| board_md::sha256_hex(&m)),
            Err(e) => {
                let _ = rustix::fs::unlinkat(&self.ws, tmp.as_str(), AtFlags::empty());
                return Err(e);
            }
        };
        let unchanged = match (&current, expected_md) {
            (None, _) => true,
            (Some(c), Some(e)) => c == e,
            (Some(_), None) => false,
        };
        if !unchanged {
            let _ = rustix::fs::unlinkat(&self.ws, tmp.as_str(), AtFlags::empty());
            let base = self.read_json_checked()?.unwrap_or(StoreFile {
                rendered_sha256: expected_md.map(str::to_owned),
                ..file.clone()
            });
            self.state = Some(base.clone());
            return match self.diverged_locked(&base)? {
                Some(rev) => Err(StoreError::Diverged { revision: rev }),
                None => Err(StoreError::Diverged {
                    revision: base.board.revision,
                }),
            };
        }
        if let Err(e) =
            rustix::fs::renameat(&self.ws, tmp.as_str(), &self.ws, self.md_name.as_str())
        {
            let _ = rustix::fs::unlinkat(&self.ws, tmp.as_str(), AtFlags::empty());
            return Err(e.into());
        }
        let _ = rustix::fs::fsync(&self.ws);
        file.rendered_sha256 = Some(new_hash);
        self.write_json(&file)?;
        let rev = file.board.revision;
        self.state = Some(file);
        Ok(rev)
    }

    fn write_json(&mut self, file: &StoreFile) -> Result<()> {
        let first = self.read_json_raw()?.is_none();
        let mut body = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
        body.push(b'\n');
        // A symlink in place of the JSON is refused, never replaced.
        match rustix::fs::statat(&self.ws, self.json_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
                return Err(StoreError::NotARegularFile(self.json_name.clone()));
            }
            Ok(_) | Err(Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        let tmp = write_temp(&self.ws, &self.json_name, &body, Mode::RUSR | Mode::WUSR)?;
        if let Err(e) =
            rustix::fs::renameat(&self.ws, tmp.as_str(), &self.ws, self.json_name.as_str())
        {
            let _ = rustix::fs::unlinkat(&self.ws, tmp.as_str(), AtFlags::empty());
            return Err(e.into());
        }
        let _ = rustix::fs::fsync(&self.ws);
        if first {
            self.notices.extend(ensure_ignore_lines(&self.repo));
        }
        Ok(())
    }

    fn read_md(&self) -> Result<Option<Vec<u8>>> {
        read_no_follow(&self.ws, &self.md_name)
    }

    fn read_json_raw(&self) -> Result<Option<Vec<u8>>> {
        read_no_follow(&self.ws, &self.json_name)
    }

    /// The JSON, owner side: a file that does not decode is renamed to
    /// `board-<feature>.corrupt-<secs>-<n>.json` (still gitignored) with one notice.
    fn read_json_checked(&mut self) -> Result<Option<StoreFile>> {
        let Some(bytes) = self.read_json_raw()? else {
            return Ok(None);
        };
        match decode(&bytes) {
            Ok(f) => Ok(Some(f)),
            Err(why) => {
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let aside = format!(
                    "board-{}.corrupt-{secs}-{}.json",
                    self.feature,
                    TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
                );
                rustix::fs::renameat_with(
                    &self.ws,
                    self.json_name.as_str(),
                    &self.ws,
                    aside.as_str(),
                    rustix::fs::RenameFlags::NOREPLACE,
                )?;
                self.notices
                    .push(format!("{}: {why}; moved aside to {aside}", self.json_name));
                Ok(None)
            }
        }
    }

    /// The viewer's state: the JSON when it is valid and matches the markdown, else the
    /// markdown parsed in memory (runtime fields merged by row ID). Never writes.
    fn load_read_only(&mut self) -> Result<()> {
        let json = match self.read_json_raw()? {
            Some(bytes) => match decode(&bytes) {
                Ok(f) => Some(f),
                Err(why) => {
                    self.notices.push(format!(
                        "{}: {why}; left in place for the orchestrating instance",
                        self.json_name
                    ));
                    None
                }
            },
            None => None,
        };
        let md = self.read_md()?;
        self.state = match (json, md) {
            (Some(file), None) => Some(file),
            (Some(file), Some(md)) => {
                let hash = board_md::sha256_hex(&md);
                if file.rendered_sha256.as_deref() == Some(hash.as_str()) {
                    Some(file)
                } else {
                    match board_md::parse(&String::from_utf8_lossy(&md)) {
                        Ok(parsed) => Some(reimport(&file, parsed, hash)),
                        Err(_) => Some(file),
                    }
                }
            }
            (None, Some(md)) => match board_md::parse(&String::from_utf8_lossy(&md)) {
                Ok(board) => Some(StoreFile {
                    board,
                    rendered_sha256: Some(board_md::sha256_hex(&md)),
                    pids: BTreeMap::new(),
                }),
                Err(e) => {
                    self.notices
                        .push(format!("{}: {}", self.md_name, StoreError::Unparseable(e)));
                    None
                }
            },
            (None, None) => None,
        };
        Ok(())
    }
}

// ---------------------------------------------------------------- file helpers

fn no_follow_error(e: Errno, name: &str) -> StoreError {
    match e {
        Errno::LOOP | Errno::NOTDIR => StoreError::NotARegularFile(name.to_owned()),
        e => e.into(),
    }
}

/// The repo's `.ai-dev-team/`, refused when it is a symlink or not a directory.
fn open_team_dir(repo: &Path) -> Result<OwnedFd> {
    let path = repo.join(TEAM_DIR);
    let repo_fd = rustix::fs::open(
        repo,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| StoreError::NotADirectory(repo.to_path_buf()))?;
    rustix::fs::openat(
        &repo_fd,
        TEAM_DIR,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| StoreError::NotADirectory(path))
}

/// `.ai-dev-team/workspace/`, created (0755) by the owner when missing; never a symlink.
fn open_workspace(team: &OwnedFd, repo: &Path, create: bool) -> Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let path = repo.join(TEAM_DIR).join(WORKSPACE_DIR);
    match rustix::fs::openat(team, WORKSPACE_DIR, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(Errno::NOENT) if create => {
            match rustix::fs::mkdirat(team, WORKSPACE_DIR, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
            rustix::fs::openat(team, WORKSPACE_DIR, flags, Mode::empty())
                .map_err(|_| StoreError::NotADirectory(path))
        }
        Err(_) => Err(StoreError::NotADirectory(path)),
    }
}

/// Reads a regular file beside `dir` without following a link; `None` when it does not exist.
fn read_no_follow(dir: &OwnedFd, name: &str) -> Result<Option<Vec<u8>>> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(no_follow_error(e, name)),
    };
    let st = rustix::fs::fstat(&fd)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(StoreError::NotARegularFile(name.to_owned()));
    }
    if st.st_size as u64 > MAX_FILE {
        return Err(StoreError::TooLarge(name.to_owned()));
    }
    let mut out = Vec::new();
    File::from(fd).take(MAX_FILE + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_FILE {
        return Err(StoreError::TooLarge(name.to_owned()));
    }
    Ok(Some(out))
}

/// Writes `body` to a fresh temp file beside `name` (O_EXCL, no-follow, fsynced) and returns
/// the temp name; the caller renames it into place or unlinks it.
fn write_temp(dir: &OwnedFd, name: &str, body: &[u8], mode: Mode) -> Result<String> {
    let tmp = format!(
        ".{name}.vr-tmp-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, tmp.as_str(), flags, mode)?;
    // openat applies the umask; the board files keep the mode they had.
    let _ = rustix::fs::fchmod(&fd, mode);
    let mut f = File::from(fd);
    if let Err(e) = f.write_all(body).and_then(|()| f.sync_all()) {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
        return Err(e.into());
    }
    Ok(tmp)
}

// ---------------------------------------------------------------- ignore lines

/// Adds the board ignore lines to `.ai-dev-team/.gitignore`, and `.claude/worktrees/` to the
/// repo's `info/exclude`, when missing. `info/exclude` rather than `.gitignore`: it is local to
/// the clone, so vr-ide never leaves a change in a tracked file of a project it opens. Returns
/// one notice per file it could not update.
pub fn ensure_ignore_lines(repo: &Path) -> Vec<String> {
    let mut notices = Vec::new();
    match open_team_dir(repo) {
        Ok(team) => {
            if let Err(e) = add_lines(&team, ".gitignore", TEAM_IGNORE_LINES, &[]) {
                notices.push(format!("{TEAM_DIR}/.gitignore not updated: {e}"));
            }
        }
        Err(e) => notices.push(format!("{TEAM_DIR}/.gitignore not updated: {e}")),
    }
    // Patterns that already keep the worktrees out, in either file.
    const COVERED: &[&str] = &[
        ".claude/worktrees/",
        ".claude/worktrees",
        "/.claude/worktrees/",
        "/.claude/worktrees",
        "**/.claude/worktrees/",
        "**/.claude/worktrees",
        ".claude/",
        "/.claude/",
        ".claude",
        "/.claude",
    ];
    if read_lines_at(repo, ".gitignore")
        .iter()
        .any(|l| COVERED.contains(&l.as_str()))
    {
        return notices;
    }
    match git_info_dir(repo) {
        Some(info) => {
            if let Err(e) = add_lines(&info, "exclude", &[WORKTREES_IGNORE_LINE], COVERED) {
                notices.push(format!("git info/exclude not updated: {e}"));
            }
        }
        None => notices.push(format!(
            "{WORKTREES_IGNORE_LINE} not ignored: no git directory found"
        )),
    }
    notices
}

fn read_lines_at(dir: &Path, name: &str) -> Vec<String> {
    let Ok(d) = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return Vec::new();
    };
    match read_no_follow(&d, name) {
        Ok(Some(b)) => String::from_utf8_lossy(&b)
            .lines()
            .map(|l| l.trim().to_owned())
            .collect(),
        _ => Vec::new(),
    }
}

/// The `info/` directory of the repo's git common dir (a linked worktree's `.git` file points
/// at its own git dir, whose `commondir` names the shared one). Created when missing.
fn git_info_dir(repo: &Path) -> Option<OwnedFd> {
    let dot_git = repo.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    let git_dir = if meta.is_dir() {
        dot_git
    } else if meta.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        let dir = repo.join(target);
        match std::fs::read_to_string(dir.join("commondir")) {
            Ok(common) => dir.join(common.trim()),
            Err(_) => dir,
        }
    } else {
        return None;
    };
    let git = rustix::fs::open(
        &git_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::openat(&git, "info", flags, Mode::empty()) {
        Ok(fd) => Some(fd),
        Err(Errno::NOENT) => {
            rustix::fs::mkdirat(&git, "info", Mode::from_raw_mode(0o755)).ok()?;
            rustix::fs::openat(&git, "info", flags, Mode::empty()).ok()
        }
        Err(_) => None,
    }
}

/// Appends each of `lines` that is missing (and not covered by one of `covered`) to `name`
/// in `dir`, temp + rename, keeping the file's mode.
fn add_lines(dir: &OwnedFd, name: &str, lines: &[&str], covered: &[&str]) -> Result<()> {
    let old = read_no_follow(dir, name)?.unwrap_or_default();
    let text = String::from_utf8_lossy(&old).into_owned();
    let have: Vec<&str> = text.lines().map(str::trim).collect();
    let missing: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !have.contains(l) && !have.iter().any(|h| covered.contains(h)))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut out = text;
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for line in missing {
        out.push_str(line);
        out.push('\n');
    }
    let mode = match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Mode::from_raw_mode(st.st_mode & 0o777),
        Err(_) => Mode::from_raw_mode(0o644),
    };
    let tmp = write_temp(dir, name, out.as_bytes(), mode)?;
    if let Err(e) = rustix::fs::renameat(dir, tmp.as_str(), dir, name) {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
        return Err(e.into());
    }
    Ok(())
}

// ---------------------------------------------------------------- liveness

/// Whether `pid` names a live, non-zombie process (a process of another user counts as live).
pub fn pid_alive(pid: u32) -> bool {
    let Some(p) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return false;
    };
    match rustix::process::test_kill_process(p) {
        Ok(()) | Err(Errno::PERM) => {}
        Err(_) => return false,
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(')')
            .is_none_or(|(_, rest)| !rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    const FEATURE: &str = "x";

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("vr-p2-2-store-")
            .tempdir()
            .unwrap();
        fs::create_dir_all(dir.path().join(".ai-dev-team/workspace")).unwrap();
        fs::create_dir_all(dir.path().join(".git/info")).unwrap();
        dir
    }

    fn md_path(repo: &Path) -> PathBuf {
        repo.join(".ai-dev-team/workspace/02_tasks-x.md")
    }

    fn json_path(repo: &Path) -> PathBuf {
        repo.join(".ai-dev-team/workspace/board-x.json")
    }

    fn board_md(rows: &[(&str, &str)]) -> String {
        let mut s = String::from(
            "# Board\n\n| ID | Task | Files | Status | Rounds |\n|---|---|---|---|---|\n",
        );
        for (id, status) in rows {
            s.push_str(&format!(
                "| {id} | task {id} | `src/{id}.rs` | {status} | 0 |\n"
            ));
        }
        s.push_str("\nNotes.\n");
        s
    }

    fn lock(repo: &Path) -> Arc<OrchestratorLock> {
        Arc::new(OrchestratorLock::try_acquire(repo).unwrap().unwrap())
    }

    fn owner(repo: &Path, lock: &Arc<OrchestratorLock>) -> BoardStore {
        BoardStore::open(repo, FEATURE, Access::Owner(lock.clone())).unwrap()
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn json_revision(repo: &Path) -> u64 {
        decode(&fs::read(json_path(repo)).unwrap())
            .unwrap()
            .board
            .revision
    }

    #[test]
    fn feature_names_map_to_files_and_are_validated() {
        assert_eq!(
            board_names("p2").unwrap(),
            ("board-p2.json".into(), "02_tasks-p2.md".into())
        );
        assert_eq!(board_names("main").unwrap().1, "02_tasks.md");
        for bad in ["", "a/b", "..", "a.b", "a b", &"a".repeat(33)] {
            assert!(
                matches!(board_names(bad), Err(StoreError::BadFeature(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn open_imports_a_markdown_with_no_row_in_progress_without_rewriting_it() {
        let dir = repo();
        let md = board_md(&[("T1", "done"), ("T2", "queued")]);
        fs::write(md_path(dir.path()), &md).unwrap();
        let l = lock(dir.path());
        let s = owner(dir.path(), &l);
        let board = s.board().unwrap();
        assert_eq!(board.rows.len(), 2);
        assert_eq!(board.rows[1].files, vec!["src/T2.rs".to_owned()]);
        assert_eq!(s.revision(), Some(1));
        assert_eq!(
            read(&md_path(dir.path())),
            md,
            "import never rewrites the markdown"
        );
        assert_eq!(json_revision(dir.path()), 1);
        let mode = fs::symlink_metadata(json_path(dir.path())).unwrap();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
            0o600
        );
    }

    #[test]
    fn automatic_import_waits_while_a_row_is_in_progress_and_the_command_imports() {
        let dir = repo();
        fs::write(
            md_path(dir.path()),
            board_md(&[("T1", "in progress"), ("T2", "queued")]),
        )
        .unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        assert!(s.board().is_none());
        assert!(!json_path(dir.path()).exists());
        let notices = s.take_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("T1") && notices[0].contains("Import Board"));
        assert!(matches!(s.update(|_| {}), Err(StoreError::NoBoard)));

        assert_eq!(s.import_markdown().unwrap(), 1);
        assert_eq!(s.board().unwrap().rows.len(), 2);
        assert!(json_path(dir.path()).exists());
    }

    #[test]
    fn update_renders_the_markdown_with_the_header_and_bumps_the_revision() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        assert_eq!(s.update(|b| b.rows[0].status = "done".into()).unwrap(), 2);
        let md = read(&md_path(dir.path()));
        let mark = board_md::read_mark(&md).unwrap();
        assert_eq!(mark.rev, 2);
        assert_eq!(Some(mark.sha256), board_md::table_sha256(&md));
        assert!(md.contains("| done |"), "{md}");
        assert_eq!(json_revision(dir.path()), 2);
        // A second open sees no divergence: nothing re-imported, revision unchanged.
        let mut again = owner(dir.path(), &l);
        assert_eq!(again.revision(), Some(2));
        assert!(again.take_notices().is_empty());
    }

    #[test]
    fn concurrent_writers_lose_no_update() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        drop(owner(dir.path(), &l));
        let per_thread = 15;
        let threads: Vec<_> = (0..2)
            .map(|t| {
                let repo = dir.path().to_path_buf();
                let l = l.clone();
                std::thread::spawn(move || {
                    let mut s = BoardStore::open(&repo, FEATURE, Access::Owner(l)).unwrap();
                    let mut stale = 0;
                    for i in 0..per_thread {
                        loop {
                            match s.update(|b| b.notes.push(format!("w{t}-{i}"))) {
                                Ok(_) => break,
                                Err(StoreError::Stale { .. }) => stale += 1,
                                Err(e) => panic!("{e}"),
                            }
                        }
                    }
                    stale
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(json_revision(dir.path()), 1 + 2 * per_thread);
        let s = owner(dir.path(), &l);
        let notes = &s.board().unwrap().notes;
        for t in 0..2 {
            for i in 0..per_thread {
                assert!(notes.contains(&format!("w{t}-{i}")), "lost w{t}-{i}");
            }
        }
        let md = read(&md_path(dir.path()));
        assert_eq!(board_md::read_mark(&md).unwrap().rev, 1 + 2 * per_thread);
    }

    #[test]
    fn a_stale_revision_is_refused_and_the_handle_refreshed() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        let mut a = owner(dir.path(), &l);
        let mut b = owner(dir.path(), &l);
        a.update(|bd| bd.rows[0].status = "done".into()).unwrap();
        match b.update(|bd| bd.rows[0].status = "blocked".into()) {
            Err(StoreError::Stale { expected, found }) => assert_eq!((expected, found), (1, 2)),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            b.board().unwrap().rows[0].status,
            "done",
            "refreshed, not applied"
        );
        assert_eq!(
            b.update(|bd| bd.rows[0].status = "blocked".into()).unwrap(),
            3
        );
    }

    #[test]
    fn symlinks_are_refused_and_their_targets_untouched() {
        let dir = repo();
        let outside = dir.path().join("outside.json");
        fs::write(&outside, "secret").unwrap();
        symlink(&outside, json_path(dir.path())).unwrap();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        let err = BoardStore::open(dir.path(), FEATURE, Access::Owner(l.clone())).unwrap_err();
        assert!(matches!(err, StoreError::NotARegularFile(_)), "{err:?}");
        assert_eq!(read(&outside), "secret");
        assert!(
            fs::symlink_metadata(json_path(dir.path()))
                .unwrap()
                .is_symlink()
        );

        // A linked markdown board is refused too, read-only included.
        fs::remove_file(json_path(dir.path())).unwrap();
        let outside_md = dir.path().join("outside.md");
        fs::write(&outside_md, board_md(&[("T9", "queued")])).unwrap();
        fs::remove_file(md_path(dir.path())).unwrap();
        symlink(&outside_md, md_path(dir.path())).unwrap();
        for access in [Access::Owner(l.clone()), Access::ReadOnly] {
            let err = BoardStore::open(dir.path(), FEATURE, access).unwrap_err();
            assert!(matches!(err, StoreError::NotARegularFile(_)), "{err:?}");
        }
        assert!(!json_path(dir.path()).exists());

        // A linked workspace or team directory is not under the repo's .ai-dev-team/.
        let elsewhere = tempfile::Builder::new()
            .prefix("vr-p2-2-elsewhere-")
            .tempdir()
            .unwrap();
        fs::remove_dir_all(dir.path().join(".ai-dev-team/workspace")).unwrap();
        symlink(elsewhere.path(), dir.path().join(".ai-dev-team/workspace")).unwrap();
        let err = BoardStore::open(dir.path(), FEATURE, Access::Owner(l.clone())).unwrap_err();
        assert!(matches!(err, StoreError::NotADirectory(_)), "{err:?}");
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);

        let other = repo();
        fs::remove_dir_all(other.path().join(".ai-dev-team")).unwrap();
        symlink(elsewhere.path(), other.path().join(".ai-dev-team")).unwrap();
        assert!(matches!(
            OrchestratorLock::try_acquire(other.path()),
            Err(StoreError::NotADirectory(_))
        ));
        let third = repo();
        symlink(
            &outside,
            third.path().join(".ai-dev-team/orchestrator.lock"),
        )
        .unwrap();
        assert!(matches!(
            OrchestratorLock::try_acquire(third.path()),
            Err(StoreError::NotARegularFile(_))
        ));
        assert_eq!(read(&outside), "secret");
    }

    #[test]
    fn a_diverged_markdown_wins_and_is_never_overwritten() {
        let dir = repo();
        fs::write(
            md_path(dir.path()),
            board_md(&[("T1", "queued"), ("T2", "queued")]),
        )
        .unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        s.update(|b| b.rows[0].status = "done".into()).unwrap();
        let edited = read(&md_path(dir.path())).replace("task T2", "task T2 edited by prose");
        fs::write(md_path(dir.path()), &edited).unwrap();

        // Next open: re-imported with a revision bump, markdown untouched.
        let mut s2 = owner(dir.path(), &l);
        assert_eq!(s2.revision(), Some(3));
        assert_eq!(s2.board().unwrap().rows[1].task, "task T2 edited by prose");
        assert_eq!(read(&md_path(dir.path())), edited);
        let notices = s2.take_notices();
        assert!(
            notices.iter().any(|n| n.contains("re-imported")),
            "{notices:?}"
        );

        // A handle that missed the edit gets Diverged on its next change; the prose stays.
        let edited2 = edited.replace("task T1", "task T1 edited");
        fs::write(md_path(dir.path()), &edited2).unwrap();
        match s2.update(|b| b.rows[1].status = "blocked".into()) {
            Err(StoreError::Diverged { revision }) => assert_eq!(revision, 4),
            other => panic!("{other:?}"),
        }
        assert_eq!(read(&md_path(dir.path())), edited2);
        assert_eq!(s2.board().unwrap().rows[0].task, "task T1 edited");
        assert_eq!(s2.board().unwrap().rows[1].status, "queued");
        // Retried on the re-imported board, the change goes through and renders.
        assert_eq!(
            s2.update(|b| b.rows[1].status = "blocked".into()).unwrap(),
            5
        );
        assert!(read(&md_path(dir.path())).contains("task T1 edited"));
    }

    #[test]
    fn an_unparseable_diverged_markdown_is_refused_with_one_notice_and_kept() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        drop(owner(dir.path(), &l));
        let broken = "# Board\n\n| ID | Colour |\n|---|---|\n| T1 | red |\n";
        fs::write(md_path(dir.path()), broken).unwrap();
        let mut s = owner(dir.path(), &l);
        assert_eq!(s.revision(), Some(1), "the JSON board stays");
        let notices = s.take_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(matches!(s.update(|_| {}), Err(StoreError::Unparseable(_))));
        assert!(matches!(
            s.import_markdown(),
            Err(StoreError::Unparseable(_))
        ));
        assert_eq!(read(&md_path(dir.path())), broken);
        assert_eq!(json_revision(dir.path()), 1);
    }

    #[test]
    fn re_import_keeps_runtime_fields_matched_by_row_id() {
        let dir = repo();
        fs::write(
            md_path(dir.path()),
            board_md(&[("T1", "queued"), ("T2", "queued")]),
        )
        .unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        s.update(|b| {
            b.rows[0].runtime.branch = Some("team/T1".into());
            b.rows[0].runtime.session_id = Some("sess-1".into());
            b.rows[1].runtime.branch = Some("team/T2".into());
        })
        .unwrap();
        s.set_pid("T1", Some(4242)).unwrap();
        s.set_pid("T2", Some(4343)).unwrap();
        // Prose edit: T2 removed, T1 retitled, T3 added, rows reordered.
        let md = read(&md_path(dir.path()));
        let edited: String = md
            .lines()
            .filter(|l| !l.contains("| T2 |"))
            .map(|l| {
                if l.contains("| T1 |") {
                    format!(
                        "| T3 | task T3 | `src/T3.rs` | queued | 0 |\n{}\n",
                        l.replace("task T1", "renamed")
                    )
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
        fs::write(md_path(dir.path()), &edited).unwrap();

        let s2 = BoardStore::open_with(dir.path(), FEATURE, Access::Owner(l.clone()), &|_| true)
            .unwrap();
        let board = s2.board().unwrap();
        let ids: Vec<&str> = board.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["T3", "T1"]);
        let t1 = board.row("T1").unwrap();
        assert_eq!(t1.task, "renamed");
        assert_eq!(t1.runtime.branch.as_deref(), Some("team/T1"));
        assert_eq!(t1.runtime.session_id.as_deref(), Some("sess-1"));
        assert!(board.row("T3").unwrap().runtime.is_empty());
        assert_eq!(s2.pid("T1"), Some(4242));
        assert_eq!(s2.pid("T2"), None);
        assert_eq!(read(&md_path(dir.path())), edited);
    }

    #[test]
    fn the_render_compares_and_swaps_right_before_the_rename() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        s.update(|b| b.rows[0].status = "fix".into()).unwrap();
        let prose = read(&md_path(dir.path())).replace("task T1", "prose won the race");
        let path = md_path(dir.path());
        let written = prose.clone();
        s.before_md_rename = Some(Box::new(move || fs::write(&path, &written).unwrap()));
        match s.update(|b| b.rows[0].status = "done".into()) {
            Err(StoreError::Diverged { revision }) => assert_eq!(revision, 3),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            read(&md_path(dir.path())),
            prose,
            "prose edit not overwritten"
        );
        let row = &s.board().unwrap().rows[0];
        assert_eq!(
            (row.task.as_str(), row.status.as_str()),
            ("prose won the race", "fix")
        );
        assert_eq!(json_revision(dir.path()), 3);
        let leftovers: Vec<_> = fs::read_dir(dir.path().join(".ai-dev-team/workspace"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("vr-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file removed");
    }

    #[test]
    fn a_second_instance_gets_a_read_only_handle() {
        let dir = repo();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();

        // Before any owner exists, a viewer shows the markdown and writes nothing.
        let viewer = BoardStore::open(dir.path(), FEATURE, Access::ReadOnly).unwrap();
        assert_eq!(viewer.board().unwrap().rows.len(), 1);
        assert!(!json_path(dir.path()).exists());
        assert!(!dir.path().join(".ai-dev-team/.gitignore").exists());

        let first = OrchestratorLock::try_acquire(dir.path()).unwrap().unwrap();
        assert!(OrchestratorLock::try_acquire(dir.path()).unwrap().is_none());
        let first = Arc::new(first);
        let mut s = owner(dir.path(), &first);
        s.update(|b| b.rows[0].status = "done".into()).unwrap();

        let mut ro = BoardStore::open(dir.path(), FEATURE, Access::ReadOnly).unwrap();
        assert!(!ro.is_writable());
        assert_eq!(ro.board().unwrap().rows[0].status, "done");
        let md_before = read(&md_path(dir.path()));
        assert!(matches!(ro.update(|_| {}), Err(StoreError::ReadOnly)));
        assert!(matches!(ro.import_markdown(), Err(StoreError::ReadOnly)));
        assert!(matches!(
            ro.set_pid("T1", Some(1)),
            Err(StoreError::ReadOnly)
        ));
        assert_eq!(read(&md_path(dir.path())), md_before);
        s.update(|b| b.rows[0].status = "blocked".into()).unwrap();
        ro.reload().unwrap();
        assert_eq!(ro.board().unwrap().rows[0].status, "blocked");

        drop(s);
        drop(first);
        assert!(OrchestratorLock::try_acquire(dir.path()).unwrap().is_some());
    }

    #[test]
    fn reconcile_pauses_rows_left_running_by_a_dead_process() {
        let dir = repo();
        let rows = [
            ("R1", "queued"),
            ("R2", "queued"),
            ("R3", "queued"),
            ("R4", "queued"),
            ("R5", "queued"),
            ("R6", "queued"),
        ];
        fs::write(md_path(dir.path()), board_md(&rows)).unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        s.update(|b| {
            for (row, status) in b.rows.iter_mut().zip([
                "running",
                "running",
                "running",
                "in progress",
                "in progress",
                "review",
            ]) {
                row.status = status.into();
                row.runtime.session_id = Some(format!("s-{}", row.id));
            }
        })
        .unwrap();
        for (id, pid) in [
            ("R1", 111),
            ("R2", 222),
            ("R4", 0),
            ("R5", 333),
            ("R6", 444),
        ] {
            if pid != 0 {
                s.set_pid(id, Some(pid)).unwrap();
            }
        }
        drop(s);
        let mut s =
            BoardStore::open_with(dir.path(), FEATURE, Access::Owner(l.clone()), &|p| p == 111)
                .unwrap();
        let status = |id: &str| s.board().unwrap().row(id).unwrap().status.clone();
        assert_eq!(status("R1"), "running", "live pid");
        assert_eq!(status("R2"), "paused", "dead pid");
        assert_eq!(status("R3"), "paused", "running without pid");
        assert_eq!(status("R4"), "in progress", "prose leader row");
        assert_eq!(status("R5"), "paused", "dead pid");
        assert_eq!(status("R6"), "review", "not a running state");
        let r2 = s.board().unwrap().row("R2").unwrap();
        assert_eq!(
            r2.runtime.session_id.as_deref(),
            Some("s-R2"),
            "resumable by session id"
        );
        assert_eq!(s.pid("R2"), None);
        assert_eq!(s.pid("R1"), Some(111));
        assert!(read(&md_path(dir.path())).contains("| paused |"));
        let notices = s.take_notices();
        assert!(
            notices.iter().any(|n| n.contains("R2, R3, R5")),
            "{notices:?}"
        );
        // The viewer never reconciles.
        let before = json_revision(dir.path());
        let ro = BoardStore::open_with(dir.path(), FEATURE, Access::ReadOnly, &|_| false).unwrap();
        assert_eq!(ro.board().unwrap().row("R1").unwrap().status, "running");
        assert_eq!(json_revision(dir.path()), before);
    }

    #[test]
    fn a_corrupt_or_unknown_schema_board_is_moved_aside_with_one_notice() {
        for body in [
            "{not json",
            r#"{"schema":99,"revision":3,"columns":[],"rows":[]}"#,
            r#"{"revision":1}"#,
        ] {
            let dir = repo();
            fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
            fs::write(json_path(dir.path()), body).unwrap();

            // A viewer refuses it and leaves it in place.
            let mut ro = BoardStore::open(dir.path(), FEATURE, Access::ReadOnly).unwrap();
            assert_eq!(ro.take_notices().len(), 1);
            assert_eq!(read(&json_path(dir.path())), body);

            let l = lock(dir.path());
            let mut s = owner(dir.path(), &l);
            let notices = s.take_notices();
            assert_eq!(
                notices.iter().filter(|n| n.contains("moved aside")).count(),
                1,
                "{notices:?}"
            );
            let aside: Vec<String> = fs::read_dir(dir.path().join(".ai-dev-team/workspace"))
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("board-x.corrupt-") && n.ends_with(".json"))
                .collect();
            assert_eq!(aside.len(), 1);
            let kept = dir.path().join(".ai-dev-team/workspace").join(&aside[0]);
            assert_eq!(read(&kept), body);
            // The markdown is imported in its place; a later reload says nothing more.
            assert_eq!(s.board().unwrap().rows.len(), 1);
            s.reload().unwrap();
            assert!(s.take_notices().is_empty());
        }
    }

    #[test]
    fn ignore_lines_are_written_once_at_board_creation() {
        let dir = repo();
        fs::write(dir.path().join(".ai-dev-team/.gitignore"), "/local.md").unwrap();
        fs::write(md_path(dir.path()), board_md(&[("T1", "queued")])).unwrap();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        assert!(s.take_notices().is_empty());
        let team = read(&dir.path().join(".ai-dev-team/.gitignore"));
        assert_eq!(
            team,
            "/local.md\nworkspace/board-*.json\n/orchestrator.lock\n"
        );
        let exclude = read(&dir.path().join(".git/info/exclude"));
        assert_eq!(exclude, ".claude/worktrees/\n");
        assert!(ensure_ignore_lines(dir.path()).is_empty());
        assert_eq!(read(&dir.path().join(".ai-dev-team/.gitignore")), team);
        assert_eq!(read(&dir.path().join(".git/info/exclude")), exclude);

        // A pattern that already covers the worktrees is left alone.
        let covered = repo();
        fs::write(
            covered.path().join(".git/info/exclude"),
            "**/.claude/worktrees/\n",
        )
        .unwrap();
        assert!(ensure_ignore_lines(covered.path()).is_empty());
        assert_eq!(
            read(&covered.path().join(".git/info/exclude")),
            "**/.claude/worktrees/\n"
        );
        let in_gitignore = repo();
        fs::write(in_gitignore.path().join(".gitignore"), ".claude/\n").unwrap();
        assert!(ensure_ignore_lines(in_gitignore.path()).is_empty());
        assert!(!in_gitignore.path().join(".git/info/exclude").exists());

        // A linked worktree's .git file leads to the common dir's info/exclude.
        let linked = repo();
        fs::remove_dir_all(linked.path().join(".git")).unwrap();
        let common = linked.path().join("real.git");
        fs::create_dir_all(common.join("worktrees/wt")).unwrap();
        fs::write(common.join("worktrees/wt/commondir"), "../..\n").unwrap();
        fs::write(
            linked.path().join(".git"),
            format!("gitdir: {}\n", common.join("worktrees/wt").display()),
        )
        .unwrap();
        assert!(ensure_ignore_lines(linked.path()).is_empty());
        assert_eq!(read(&common.join("info/exclude")), ".claude/worktrees/\n");
    }

    #[test]
    fn create_writes_a_new_board_and_refuses_an_existing_one() {
        let dir = repo();
        let l = lock(dir.path());
        let mut s = owner(dir.path(), &l);
        assert!(s.board().is_none());
        let board = board_md::parse(&board_md(&[("N1", "queued")])).unwrap();
        assert_eq!(s.create(board.clone()).unwrap(), 1);
        assert!(read(&md_path(dir.path())).contains("| N1 |"));
        assert!(matches!(s.create(board), Err(StoreError::Exists)));
        // A deleted markdown is rendered again on the next open.
        fs::remove_file(md_path(dir.path())).unwrap();
        drop(owner(dir.path(), &l));
        assert!(read(&md_path(dir.path())).contains("| N1 |"));
    }

    #[test]
    fn pid_liveness() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        assert!(!pid_alive(u32::MAX));
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!pid_alive(pid), "reaped child");
    }
}
