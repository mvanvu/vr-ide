//! Monitor store (P3, plan "Architecture" `mon_store.rs`, AC-M1, AC-M9, AC-M15, SEC-M10,
//! SEC-M12): `<state>/team/monitor/<repo key>/monitor.json` in vr-ide's own state dir, never
//! under the repo, so no leader, agent or file under `.ai-dev-team/` can change what it decides.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::mon_model::{FindingRecord, MonitorState, MrRecord, PrBook, ProposalRecord, Seq};
use super::store::Access;

/// Schema of `monitor.json`; another value is set aside like a corrupt file.
pub const MON_SCHEMA: u32 = 1;
pub const STORE_FILE: &str = "monitor.json";

#[derive(Debug)]
pub enum MonStoreError {
    /// A folder on the way is a link, not a directory, or missing for a reader.
    NotADirectory(PathBuf),
    /// `monitor.json` is a link or not a regular file; left as it is.
    NotARegularFile(PathBuf),
    /// A folder or the file belongs to another user.
    ForeignOwner(PathBuf),
    /// The repo's folder is open to the group or others.
    WrongMode(PathBuf, u32),
    TooLarge(PathBuf),
    /// This handle is not the orchestrating instance's.
    ReadOnly,
    /// The orchestrator lock belongs to another repo.
    WrongRepo,
    /// The orchestrator lock this handle wrote under was released.
    Released,
    /// The file moved on since this handle read it; the handle now holds the newer state.
    Stale {
        expected: u64,
        found: u64,
    },
    Io(io::Error),
}

impl fmt::Display for MonStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MonStoreError::NotADirectory(p) => write!(f, "{} is not a real directory", p.display()),
            MonStoreError::NotARegularFile(p) => {
                write!(f, "{} is a link or not a regular file", p.display())
            }
            MonStoreError::ForeignOwner(p) => {
                write!(f, "{} is owned by another user", p.display())
            }
            MonStoreError::WrongMode(p, m) => {
                write!(f, "{} has mode {m:o}, expected 700", p.display())
            }
            MonStoreError::TooLarge(p) => {
                write!(f, "{} is larger than {MAX_FILE} bytes", p.display())
            }
            MonStoreError::ReadOnly => {
                write!(f, "another vr-ide orchestrates this repo (read-only)")
            }
            MonStoreError::WrongRepo => {
                write!(f, "the orchestrator lock belongs to another repo")
            }
            MonStoreError::Released => {
                write!(f, "the team runtime stopped; nothing more is written")
            }
            MonStoreError::Stale { expected, found } => {
                write!(
                    f,
                    "monitor store changed (revision {found}, expected {expected})"
                )
            }
            MonStoreError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MonStoreError {}

impl From<io::Error> for MonStoreError {
    fn from(e: io::Error) -> Self {
        MonStoreError::Io(e)
    }
}

impl From<Errno> for MonStoreError {
    fn from(e: Errno) -> Self {
        MonStoreError::Io(e.into())
    }
}

/// The folders between the state dir and a repo's folder.
const PARENTS: [&str; 2] = ["team", "monitor"];
/// A store file larger than this is refused instead of read.
const MAX_FILE: u64 = 8 * 1024 * 1024;
/// Marks a temp file: `.monitor.json.vr-tmp-<pid>-<n>`.
const TEMP_MARK: &str = ".vr-tmp-";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

type Result<T> = std::result::Result<T, MonStoreError>;

/// The whole `monitor.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorFile {
    pub schema: u32,
    pub revision: u64,
    #[serde(default)]
    pub state: MonitorState,
    #[serde(default)]
    pub findings: Vec<FindingRecord>,
    #[serde(default)]
    pub proposals: Vec<ProposalRecord>,
    #[serde(default)]
    pub mrs: Vec<MrRecord>,
    #[serde(default)]
    pub seq: Seq,
    /// D-WS2-8: the pull request branches of the team runs and what the automatic commit took.
    #[serde(default, skip_serializing_if = "PrBook::is_empty")]
    pub pr: PrBook,
}

impl Default for MonitorFile {
    fn default() -> Self {
        MonitorFile {
            schema: MON_SCHEMA,
            revision: 0,
            state: MonitorState::default(),
            findings: Vec::new(),
            proposals: Vec::new(),
            mrs: Vec::new(),
            seq: Seq::default(),
            pr: PrBook::default(),
        }
    }
}

/// First 16 hex digits of SHA-256 of the canonical repo path.
pub fn repo_key(repo: &Path) -> io::Result<String> {
    let canon = std::fs::canonicalize(repo)?;
    let hex = super::board_md::sha256_hex(canon.as_os_str().as_bytes());
    Ok(hex[..16].to_owned())
}

fn decode(bytes: &[u8]) -> std::result::Result<MonitorFile, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("not JSON ({e})"))?;
    match value.get("schema").and_then(|s| s.as_u64()) {
        Some(v) if v == u64::from(MON_SCHEMA) => {}
        Some(v) => return Err(format!("unknown schema {v}")),
        None => return Err("no schema version".into()),
    }
    let file: MonitorFile =
        serde_json::from_value(value).map_err(|e| format!("not a monitor store ({e})"))?;
    // vr-ide stores only findings within their caps; one over them was not written by it.
    if let Some(r) = file.findings.iter().find(|r| !r.finding.within_caps()) {
        return Err(format!("finding {:?} over its text cap", r.finding.id));
    }
    Ok(file)
}

fn encode(file: &MonitorFile, path: &Path) -> Result<Vec<u8>> {
    let mut body = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
    body.push(b'\n');
    if body.len() as u64 > MAX_FILE {
        return Err(MonStoreError::TooLarge(path.to_path_buf()));
    }
    Ok(body)
}

/// An approval lives only in memory (AC-M9): every `approved` or `applying` state found when the
/// store is opened goes back to `waiting`. True when one did.
fn reset_approvals(file: &mut MonitorFile) -> bool {
    let mut changed = false;
    for p in &mut file.proposals {
        let at_start = p.state.at_start();
        changed |= at_start != p.state;
        p.state = at_start;
    }
    changed
}

/// Opens `name` beneath `parent` as a real directory (never through a link) owned by `uid`;
/// creates it 0700 when `create`, else a missing one is `None`.
fn open_dir(
    parent: &OwnedFd,
    name: &str,
    path: &Path,
    create: bool,
    uid: u32,
) -> Result<Option<OwnedFd>> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) if create => {
            match rustix::fs::mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
            rustix::fs::openat(parent, name, flags, Mode::empty())
                .map_err(|_| MonStoreError::NotADirectory(path.to_path_buf()))?
        }
        Err(Errno::NOENT) => return Ok(None),
        Err(_) => return Err(MonStoreError::NotADirectory(path.to_path_buf())),
    };
    if rustix::fs::fstat(&fd)?.st_uid != uid {
        return Err(MonStoreError::ForeignOwner(path.to_path_buf()));
    }
    Ok(Some(fd))
}

/// `<state>/team/monitor/<key>/` with every step checked; the repo's own folder must be closed
/// to the group and others (refused, not repaired). `None`: a reader found it missing.
fn open_chain(state: &Path, key: &str, create: bool, uid: u32) -> Result<Option<OwnedFd>> {
    let mut fd = rustix::fs::open(
        state,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| MonStoreError::NotADirectory(state.to_path_buf()))?;
    let mut path = state.to_path_buf();
    for name in [PARENTS[0], PARENTS[1], key] {
        path.push(name);
        match open_dir(&fd, name, &path, create, uid)? {
            Some(next) => fd = next,
            None => return Ok(None),
        }
    }
    let mode = rustix::fs::fstat(&fd)?.st_mode & 0o7777;
    if mode & 0o077 != 0 {
        return Err(MonStoreError::WrongMode(path, mode));
    }
    Ok(Some(fd))
}

/// One repo's monitor store.
pub struct MonitorStore {
    state: PathBuf,
    key: String,
    dir_path: PathBuf,
    dir: Option<OwnedFd>,
    access: Access,
    uid: u32,
    file: MonitorFile,
    notices: Vec<String>,
}

impl fmt::Debug for MonitorStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MonitorStore")
            .field("dir", &self.dir_path)
            .field("revision", &self.file.revision)
            .finish_non_exhaustive()
    }
}

impl MonitorStore {
    /// Opens the store of `repo` under `state`.
    pub fn open(state: &Path, repo: &Path, access: Access) -> Result<MonitorStore> {
        Self::open_as(state, repo, access, super::peer::euid())
    }

    fn open_as(state: &Path, repo: &Path, access: Access, uid: u32) -> Result<MonitorStore> {
        let key = repo_key(repo)?;
        let owner = matches!(access, Access::Owner(_));
        if let Access::Owner(lock) = &access
            && !lock.is_for(repo)
        {
            return Err(MonStoreError::WrongRepo);
        }
        let dir = open_chain(state, &key, owner, uid)?;
        let mut store = MonitorStore {
            state: state.to_path_buf(),
            dir_path: state.join(PARENTS[0]).join(PARENTS[1]).join(&key),
            key,
            dir,
            access,
            uid,
            file: MonitorFile::default(),
            notices: Vec::new(),
        };
        if store.dir.is_none() {
            return Ok(store);
        }
        // Approvals reset on every Owner open (a restart must not keep a stale approval), so a
        // runtime must keep one Owner handle for its lifetime rather than reopening it: a second
        // Owner open would drop approvals the first handle's user already gave.
        if owner {
            let _lock = store.lock()?;
            store.sweep_temps_locked();
            let mut file = store.load()?;
            if reset_approvals(&mut file) {
                file.revision += 1;
                store.write_locked(&file)?;
            }
            store.file = file;
        } else {
            let mut file = store.load()?;
            reset_approvals(&mut file);
            store.file = file;
        }
        Ok(store)
    }

    pub fn data(&self) -> &MonitorFile {
        &self.file
    }

    pub fn revision(&self) -> u64 {
        self.file.revision
    }

    pub fn is_writable(&self) -> bool {
        matches!(self.access, Access::Owner(_))
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Reads the file again (a viewer also finds a store created since it opened).
    pub fn reload(&mut self) -> Result<()> {
        if self.dir.is_none() {
            self.dir = open_chain(&self.state, &self.key, false, self.uid)?;
            if self.dir.is_none() {
                return Ok(());
            }
        }
        self.file = if self.is_writable() {
            let _lock = self.lock()?;
            self.load()?
        } else {
            self.load()?
        };
        Ok(())
    }

    /// Applies `edit` to the state on disk and writes it with the next revision, under the
    /// store's flock; refused for a viewer, after the lock was released, and as
    /// [`MonStoreError::Stale`] when the disk moved on since this handle read it (the handle then
    /// holds the newer state and the caller retries).
    pub fn update(&mut self, edit: impl FnOnce(&mut MonitorFile)) -> Result<u64> {
        if !self.is_writable() {
            return Err(MonStoreError::ReadOnly);
        }
        let _lock = self.lock()?;
        let disk = self.load()?;
        let expected = self.file.revision;
        if disk.revision != expected {
            let found = disk.revision;
            self.file = disk;
            return Err(MonStoreError::Stale { expected, found });
        }
        let mut next = disk;
        edit(&mut next);
        next.schema = MON_SCHEMA;
        next.revision = expected + 1;
        self.write_locked(&next)?;
        self.file = next;
        Ok(self.file.revision)
    }

    /// "Team: Monitor On/Off" (AC-M1): the only writer of the switch is this call on the
    /// orchestrating instance's store.
    pub fn set_on(&mut self, on: bool) -> Result<u64> {
        self.update(|f| f.state.on = on)
    }

    /// Flips the switch as it is on disk; returns the new value.
    pub fn toggle(&mut self) -> Result<bool> {
        let mut now = false;
        self.update(|f| {
            f.state.on = !f.state.on;
            now = f.state.on;
        })?;
        Ok(now)
    }

    // ------------------------------------------------------------ internals

    fn dir(&self) -> Result<&OwnedFd> {
        self.dir
            .as_ref()
            .ok_or_else(|| MonStoreError::NotADirectory(self.dir_path.clone()))
    }

    fn file_path(&self) -> PathBuf {
        self.dir_path.join(STORE_FILE)
    }

    /// Exclusive flock on the repo's folder through a fresh handle, so two stores in one process
    /// exclude each other too; an owner whose orchestrator lock was released gets none.
    fn lock(&self) -> Result<OwnedFd> {
        let fd = rustix::fs::openat(
            self.dir()?,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        rustix::fs::flock(&fd, FlockOperation::LockExclusive)?;
        if let Access::Owner(l) = &self.access
            && !l.held()
        {
            return Err(MonStoreError::Released);
        }
        Ok(fd)
    }

    /// The file's bytes, never through a link, owner-checked and capped; `None` when missing.
    fn read_raw(&self) -> Result<Option<Vec<u8>>> {
        let path = self.file_path();
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = match rustix::fs::openat(self.dir()?, STORE_FILE, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => return Err(MonStoreError::NotARegularFile(path)),
            Err(e) => return Err(e.into()),
        };
        let st = rustix::fs::fstat(&fd)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(MonStoreError::NotARegularFile(path));
        }
        if st.st_uid != self.uid {
            return Err(MonStoreError::ForeignOwner(path));
        }
        if st.st_size as u64 > MAX_FILE {
            return Err(MonStoreError::TooLarge(path));
        }
        let mut out = Vec::new();
        File::from(fd).take(MAX_FILE + 1).read_to_end(&mut out)?;
        if out.len() as u64 > MAX_FILE {
            return Err(MonStoreError::TooLarge(path));
        }
        Ok(Some(out))
    }

    /// The state on disk; empty when there is no file. A file that does not decode is set aside
    /// as `monitor.corrupt-<secs>-<n>.json` by the owner (under the flock) or left in place by a
    /// viewer, with one notice either way.
    fn load(&mut self) -> Result<MonitorFile> {
        let Some(bytes) = self.read_raw()? else {
            return Ok(MonitorFile::default());
        };
        let why = match decode(&bytes) {
            Ok(f) => return Ok(f),
            Err(why) => why,
        };
        if !self.is_writable() {
            self.notice(format!(
                "{}: {why}; left in place for the orchestrating instance",
                self.file_path().display()
            ));
            return Ok(MonitorFile::default());
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let aside = format!(
            "monitor.corrupt-{secs}-{}.json",
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        rustix::fs::renameat_with(
            self.dir()?,
            STORE_FILE,
            self.dir()?,
            aside.as_str(),
            RenameFlags::NOREPLACE,
        )?;
        self.notice(format!(
            "{}: {why}; moved aside to {aside}, the monitor starts empty",
            self.file_path().display()
        ));
        Ok(MonitorFile::default())
    }

    /// Temp + rename beside the file, 0600; a link in the file's place is refused, never
    /// replaced. Called under the flock.
    fn write_locked(&self, file: &MonitorFile) -> Result<()> {
        let path = self.file_path();
        let body = encode(file, &path)?;
        let dir = self.dir()?;
        match rustix::fs::statat(dir, STORE_FILE, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
                return Err(MonStoreError::NotARegularFile(path));
            }
            Ok(_) | Err(Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        let tmp = format!(
            ".{STORE_FILE}{TEMP_MARK}{}-{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let fd = rustix::fs::openat(dir, tmp.as_str(), flags, mode)?;
        let _ = rustix::fs::fchmod(&fd, mode);
        let mut f = File::from(fd);
        let renamed = f
            .write_all(&body)
            .and_then(|()| f.sync_all())
            .map_err(MonStoreError::from)
            .and_then(|()| {
                rustix::fs::renameat(dir, tmp.as_str(), dir, STORE_FILE).map_err(Into::into)
            });
        if let Err(e) = renamed {
            let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
            return Err(e);
        }
        let _ = rustix::fs::fsync(dir);
        Ok(())
    }

    /// Removes temp files a crash left; under the flock no write is running.
    fn sweep_temps_locked(&self) {
        let Ok(dir) = self.dir() else {
            return;
        };
        let Ok(entries) = rustix::fs::Dir::read_from(dir) else {
            return;
        };
        let prefix = format!(".{STORE_FILE}{TEMP_MARK}");
        let stale: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().ok().map(str::to_owned))
            .filter(|n| n.starts_with(&prefix))
            .collect();
        for name in stale {
            let _ = rustix::fs::unlinkat(dir, name.as_str(), AtFlags::empty());
        }
    }

    /// Queues a notice for the user, once per distinct text until taken.
    fn notice(&mut self, text: String) {
        if !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::mon_model::*;
    use crate::orch::store::OrchestratorLock;
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    struct Fx {
        _root: tempfile::TempDir,
        state: PathBuf,
        repo: PathBuf,
        lock: Arc<OrchestratorLock>,
    }

    fn fx() -> Fx {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let repo = root.path().join("repo");
        fs::create_dir_all(repo.join(".ai-dev-team")).unwrap();
        let lock = Arc::new(OrchestratorLock::try_acquire(&repo).unwrap().unwrap());
        Fx {
            _root: root,
            state,
            repo,
            lock,
        }
    }

    impl Fx {
        fn owner(&self) -> MonitorStore {
            MonitorStore::open(&self.state, &self.repo, Access::Owner(self.lock.clone())).unwrap()
        }
        fn dir(&self) -> PathBuf {
            self.state
                .join("team/monitor")
                .join(repo_key(&self.repo).unwrap())
        }
        fn file(&self) -> PathBuf {
            self.dir().join(STORE_FILE)
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    fn proposal(id: &str) -> Proposal {
        Proposal {
            id: id.into(),
            findings: vec!["F-1".into()],
            kind: ProposalKind::Text,
            destination: Destination::Repo,
            targets: vec!["skills/dev-team/SKILL.md".into()],
            edits: vec![Edit {
                target: "skills/dev-team/SKILL.md".into(),
                old: "a".into(),
                new: "b".into(),
            }],
            changes_row: ChangesRow::default(),
            commit_message: "Tighten the checkpoint".into(),
            rationale: "r".into(),
            content_hash: "0".repeat(64),
            target_blobs: BTreeMap::from([("skills/dev-team/SKILL.md".into(), "1".repeat(40))]),
            safety: false,
        }
    }

    fn record(id: &str, state: ProposalState) -> ProposalRecord {
        ProposalRecord {
            proposal: proposal(id),
            scan_id: "s1".into(),
            state,
            reject_reason: None,
        }
    }

    fn finding_record() -> FindingRecord {
        FindingRecord {
            finding: Finding {
                id: "F-1".into(),
                class: FindingClass::Rules,
                actor: "leader".into(),
                at: "10:00:00".into(),
                line_id: LineId(4),
                quote: "git add -A".into(),
                rule_ref: "BASE-24".into(),
                text: "t".into(),
                instruction: "i".into(),
                effect: Effect::None,
            },
            scan_id: "s1".into(),
            user_item: false,
            ack: None,
            checkpoints_open: 1,
            merged: 0,
        }
    }

    /// Every path under `dir`, with its kind and size, for the "nothing created" check.
    fn tree(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let e = e.unwrap();
                let md = fs::symlink_metadata(e.path()).unwrap();
                out.push(format!("{} {}", e.path().display(), md.len()));
                if md.is_dir() {
                    stack.push(e.path());
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_full_state_round_trips_with_private_modes() {
        let f = fx();
        let mut s = f.owner();
        assert_eq!(s.revision(), 0, "a new store starts empty");
        let rev = s
            .update(|m| {
                m.state.on = true;
                m.state.last_scan = Some(1_700_000_000);
                m.state.cursors.sources.insert("leader".into(), 4096);
                m.findings.push(finding_record());
                m.proposals.push(record("P-1", ProposalState::Waiting));
                m.mrs.push(MrRecord {
                    n: 1,
                    proposal: "P-1".into(),
                    branch: "team/rules-1".into(),
                    phase: MrPhase::GateFailed,
                    gate_log: "check-team.py: 1 error".into(),
                    commit: None,
                });
                m.seq = Seq {
                    finding: 1,
                    proposal: 1,
                    mr: 1,
                };
            })
            .unwrap();
        assert_eq!(rev, 1);
        let again = f.owner();
        assert_eq!(again.data(), s.data());
        assert_eq!(mode(&f.dir()), 0o700);
        assert_eq!(mode(&f.file()), 0o600);
        assert_eq!(mode(&f.state.join("team/monitor")), 0o700);
        let viewer = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        assert_eq!(viewer.data(), s.data());
    }

    #[test]
    fn a_stale_revision_is_refused_and_the_handle_refreshed() {
        let f = fx();
        let mut a = f.owner();
        let mut b = f.owner();
        a.set_on(true).unwrap();
        match b.update(|m| m.state.last_scan = Some(5)) {
            Err(MonStoreError::Stale { expected, found }) => {
                assert_eq!((expected, found), (0, 1));
            }
            other => panic!("{other:?}"),
        }
        assert!(
            b.data().state.on,
            "the refused handle now holds the newer state"
        );
        assert_eq!(b.update(|m| m.state.last_scan = Some(5)).unwrap(), 2);
        let disk = f.owner();
        assert!(disk.data().state.on);
        assert_eq!(disk.data().state.last_scan, Some(5));
    }

    #[test]
    fn symlinked_folders_and_files_are_refused_and_their_targets_untouched() {
        // The repo's folder is a link.
        let f = fx();
        let elsewhere = f.state.parent().unwrap().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(f.dir().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.dir()).unwrap();
        let r = MonitorStore::open(&f.state, &f.repo, Access::Owner(f.lock.clone()));
        assert!(matches!(r, Err(MonStoreError::NotADirectory(_))), "{r:?}");
        assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());

        // `team/` itself is a link.
        let g = fx();
        let away = g.state.parent().unwrap().join("away");
        fs::create_dir(&away).unwrap();
        std::os::unix::fs::symlink(&away, g.state.join("team")).unwrap();
        let r = MonitorStore::open(&g.state, &g.repo, Access::Owner(g.lock.clone()));
        assert!(matches!(r, Err(MonStoreError::NotADirectory(_))), "{r:?}");
        assert!(fs::read_dir(&away).unwrap().next().is_none());

        // `monitor.json` is a link: refused on open and on write, the target keeps its bytes.
        let h = fx();
        let mut s = h.owner();
        let target = h.state.parent().unwrap().join("target.json");
        fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, h.file()).unwrap();
        let r = MonitorStore::open(&h.state, &h.repo, Access::Owner(h.lock.clone()));
        assert!(matches!(r, Err(MonStoreError::NotARegularFile(_))), "{r:?}");
        let r = s.set_on(true);
        assert!(matches!(r, Err(MonStoreError::NotARegularFile(_))), "{r:?}");
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert!(fs::symlink_metadata(h.file()).unwrap().is_symlink());
    }

    #[test]
    fn foreign_owned_folders_and_files_and_open_modes_are_refused() {
        let f = fx();
        // Everything this process creates is owned by its euid: seen from another uid, every
        // folder on the way is foreign.
        let other = crate::orch::peer::euid().wrapping_add(1);
        let r = MonitorStore::open_as(&f.state, &f.repo, Access::Owner(f.lock.clone()), other);
        assert!(matches!(r, Err(MonStoreError::ForeignOwner(_))), "{r:?}");
        // A reader is held to the same owner check once the store exists.
        let mut s = f.owner();
        s.set_on(true).unwrap();
        let r = MonitorStore::open_as(&f.state, &f.repo, Access::ReadOnly, other);
        assert!(matches!(r, Err(MonStoreError::ForeignOwner(_))), "{r:?}");
        // A folder opened to the group is refused, not repaired.
        fs::set_permissions(f.dir(), fs::Permissions::from_mode(0o750)).unwrap();
        let r = MonitorStore::open(&f.state, &f.repo, Access::Owner(f.lock.clone()));
        assert!(
            matches!(r, Err(MonStoreError::WrongMode(_, 0o750))),
            "{r:?}"
        );
        assert_eq!(mode(&f.dir()), 0o750);
    }

    #[test]
    fn a_foreign_owned_store_file_is_refused_with_its_folder_fine() {
        let f = fx();
        let mut s = f.owner();
        s.set_on(true).unwrap();
        // The folder chain was checked when the handle opened; only the file check is left.
        s.uid = s.uid.wrapping_add(1);
        let r = s.reload();
        assert!(matches!(r, Err(MonStoreError::ForeignOwner(_))), "{r:?}");
    }

    #[test]
    fn a_link_put_in_the_files_place_after_the_read_is_refused_on_write() {
        let f = fx();
        let mut s = f.owner();
        let target = f.state.parent().unwrap().join("target.json");
        fs::write(&target, b"keep").unwrap();
        let (file, tgt) = (f.file(), target.clone());
        // The file is missing at the read, then a link appears before the write.
        let r = s.update(|m| {
            m.state.on = true;
            std::os::unix::fs::symlink(&tgt, &file).unwrap();
        });
        assert!(matches!(r, Err(MonStoreError::NotARegularFile(_))), "{r:?}");
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert!(fs::symlink_metadata(f.file()).unwrap().is_symlink());
    }

    #[test]
    fn an_owner_open_removes_leftover_temp_files_only() {
        let f = fx();
        let mut s = f.owner();
        s.set_on(true).unwrap();
        let stale = [
            f.dir().join(format!(".{STORE_FILE}{TEMP_MARK}1-1")),
            f.dir().join(format!(".{STORE_FILE}{TEMP_MARK}99-7")),
        ];
        let other = f.dir().join("unrelated.txt");
        for p in stale.iter().chain([&other]) {
            fs::write(p, b"x").unwrap();
        }
        let _again = f.owner();
        for p in &stale {
            assert!(!p.exists(), "{} survived", p.display());
        }
        assert!(other.exists());
        assert!(f.file().exists());
    }

    #[test]
    fn a_lock_of_another_repo_is_refused_for_an_owner() {
        let a = fx();
        let b = fx();
        let r = MonitorStore::open(&b.state, &b.repo, Access::Owner(a.lock.clone()));
        assert!(matches!(r, Err(MonStoreError::WrongRepo)), "{r:?}");
        // Nothing was created for the wrong repo.
        assert!(!b.state.join("team").exists());
    }

    #[test]
    fn a_corrupt_or_unknown_schema_file_is_set_aside_with_one_notice() {
        for body in [
            b"{not json".to_vec(),
            br#"{"schema": 99, "revision": 3}"#.to_vec(),
            br#"{"revision": 3}"#.to_vec(),
        ] {
            let f = fx();
            f.owner();
            fs::write(f.file(), &body).unwrap();
            // The viewer leaves it in place for the orchestrating instance.
            let mut viewer = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
            assert_eq!(viewer.take_notices().len(), 1);
            assert_eq!(fs::read(f.file()).unwrap(), body);
            let mut s = f.owner();
            let notices = s.take_notices();
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].contains("moved aside"), "{notices:?}");
            assert_eq!(s.data(), &MonitorFile::default());
            assert!(!f.file().exists());
            let aside: Vec<_> = fs::read_dir(f.dir())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|n| n.starts_with("monitor.corrupt-"))
                .collect();
            assert_eq!(aside.len(), 1);
            assert_eq!(fs::read(f.dir().join(&aside[0])).unwrap(), body);
            // A later open sees a fresh store and says nothing more.
            assert!(f.owner().take_notices().is_empty());
        }
    }

    #[test]
    fn a_finding_over_its_cap_on_disk_is_set_aside() {
        let f = fx();
        let mut s = f.owner();
        s.update(|m| {
            let mut r = finding_record();
            r.finding.text = "x".repeat(FINDING_TEXT_MAX + 1);
            m.findings.push(r);
        })
        .unwrap();
        let mut again = f.owner();
        assert!(again.data().findings.is_empty());
        assert_eq!(again.take_notices().len(), 1);
    }

    #[test]
    fn the_toggle_persists_across_opens_and_a_viewer_cannot_change_it() {
        let f = fx();
        let mut s = f.owner();
        assert!(!s.data().state.on, "off by default");
        assert!(s.toggle().unwrap());
        assert!(f.owner().data().state.on);
        let mut viewer = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        assert!(viewer.data().state.on);
        assert!(!viewer.is_writable());
        assert!(matches!(viewer.toggle(), Err(MonStoreError::ReadOnly)));
        assert!(!s.toggle().unwrap());
        assert!(!f.owner().data().state.on);
        // The cursor the runtime commits comes back on the next open.
        s.update(|m| {
            m.state.cursors.sources.insert("decisions.md".into(), 812);
        })
        .unwrap();
        assert_eq!(
            f.owner().data().state.cursors.sources.get("decisions.md"),
            Some(&812)
        );
        viewer.reload().unwrap();
        assert_eq!(viewer.revision(), s.revision());
    }

    #[test]
    fn a_released_lock_writes_nothing_more() {
        let f = fx();
        let mut s = f.owner();
        s.set_on(true).unwrap();
        f.lock.release();
        assert!(matches!(s.set_on(false), Err(MonStoreError::Released)));
        let viewer = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        assert!(viewer.data().state.on);
    }

    #[test]
    fn a_hand_edited_approved_or_applying_state_loads_as_waiting() {
        let f = fx();
        let mut s = f.owner();
        s.update(|m| {
            m.proposals = vec![
                record("P-1", ProposalState::Waiting),
                record("P-2", ProposalState::Merged),
                record("P-3", ProposalState::Rejected),
            ];
        })
        .unwrap();
        // Hand edit: the user (or anything that can write the file) marks two as approved.
        let text = fs::read_to_string(f.file()).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["proposals"][0]["state"] = "approved".into();
        v["proposals"][2]["state"] = "applying".into();
        fs::write(f.file(), serde_json::to_vec(&v).unwrap()).unwrap();

        let viewer = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        let states = |m: &MonitorFile| m.proposals.iter().map(|p| p.state).collect::<Vec<_>>();
        use ProposalState::*;
        assert_eq!(states(viewer.data()), vec![Waiting, Merged, Waiting]);
        let owner = f.owner();
        assert_eq!(states(owner.data()), vec![Waiting, Merged, Waiting]);
        // The owner wrote the reset back, so the file no longer says approved.
        let disk: MonitorFile = serde_json::from_slice(&fs::read(f.file()).unwrap()).unwrap();
        assert_eq!(states(&disk), vec![Waiting, Merged, Waiting]);
        assert_eq!(disk.revision, owner.revision());
    }

    #[test]
    fn the_repo_key_is_stable_per_canonical_path() {
        let f = fx();
        let k = repo_key(&f.repo).unwrap();
        assert_eq!(k.len(), 16);
        assert!(
            k.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(repo_key(&f.repo.join(".")).unwrap(), k);
        assert_eq!(repo_key(&f.repo.join(".ai-dev-team/..")).unwrap(), k);
        let link = f.state.parent().unwrap().join("link");
        std::os::unix::fs::symlink(&f.repo, &link).unwrap();
        assert_eq!(repo_key(&link).unwrap(), k);
        let other = f.state.parent().unwrap().join("other");
        fs::create_dir(&other).unwrap();
        assert_ne!(repo_key(&other).unwrap(), k);
        // The folder is named by the key, so a store opened through the link is the same one.
        let mut s = f.owner();
        s.set_on(true).unwrap();
        let via = MonitorStore::open(&f.state, &link, Access::ReadOnly).unwrap();
        assert!(via.data().state.on);
    }

    #[test]
    fn nothing_is_created_under_the_repo() {
        let f = fx();
        let before = tree(&f.repo);
        let mut s = f.owner();
        s.toggle().unwrap();
        s.update(|m| m.proposals.push(record("P-1", ProposalState::Waiting)))
            .unwrap();
        let _ = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        assert_eq!(tree(&f.repo), before);
        assert!(f.file().exists());
    }

    #[test]
    fn a_viewer_never_creates_the_store() {
        let f = fx();
        let v = MonitorStore::open(&f.state, &f.repo, Access::ReadOnly).unwrap();
        assert_eq!(v.data(), &MonitorFile::default());
        assert!(!f.state.join("team").exists());
    }
}
