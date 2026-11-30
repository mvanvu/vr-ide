//! The team (`vr-team` Claude Code plugin) embedded in vr-ide and its written copy.
//!
//! `build.rs` embeds `assets/team/vr-team` as [`content`] with its manifest [`hash`]. A team
//! session gets `--plugin-dir <ensure()>`: the copy at `<state>/team/<hex16>/vr-team`, named by
//! the content hash so two builds never share a dir, written once into a temp dir and renamed
//! into place, read-only (dirs 0500, files 0400, scripts 0500), and checked on every start
//! (exact file set, bytes, modes, owner, no symlinks). A copy that fails the check is renamed
//! aside to `<hex16>.bad-<secs>-…` and written again, never edited in place (SEC-T3).
//!
//! Every create, open, chmod, rename and delete below the state dir goes through fds with
//! `O_NOFOLLOW` / `AT_SYMLINK_NOFOLLOW` (SEC-T1). [`cleanup`] removes old copies, only at vr-ide
//! start and only those no running process passes in `--plugin-dir` (SEC-T7).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, Stat};
use rustix::io::Errno;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/team_content.rs"));
}

#[cfg(test)]
#[path = "team_manifest.rs"]
pub(crate) mod manifest;

#[cfg(test)]
#[path = "team_tests.rs"]
mod tests;

/// One embedded file: path relative to the plugin root, written mode, bytes.
pub type Entry = (&'static str, u32, &'static [u8]);

/// The plugin folder's name inside a hash dir (the plugin is named so too).
pub const PLUGIN: &str = "vr-team";
/// The folder under the state dir that holds the copies.
pub const TEAM_DIR: &str = "team";
/// Mode of every written directory.
pub const DIR_MODE: u32 = 0o500;
/// SEC-T16: entries claude itself adds to a `--plugin-dir` folder, ignored by the check.
/// Empty: claude 2.1.332 only reads that folder (its plugin data goes to
/// `$CLAUDE_CONFIG_DIR/plugins/data/<name>-inline`); see the T3 notes for the trace.
pub const CLAUDE_WRITES: &[&str] = &[];
/// A copy moved aside is kept this long (seconds) for a look before cleanup removes it.
pub(crate) const BAD_KEEP_SECS: u64 = 7 * 24 * 3600;
pub(crate) const MAX_DEPTH: usize = 32;

/// The exact embedded file set, sorted by path.
pub fn content() -> &'static [Entry] {
    generated::CONTENT
}

/// SHA-256 over the sorted (path, mode, length, bytes) manifest, computed by `build.rs`.
pub fn hash() -> [u8; 32] {
    generated::HASH
}

/// The hash dir's name: the first 16 hex chars of [`hash`].
pub fn hash_name() -> String {
    hash()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Why the team cannot start. Each is shown as one notice; ordinary sessions are unaffected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamError {
    /// SEC-T2: the state dir is relative, a symlink, another user's or group/other-writable.
    StateDir(String),
    /// SEC-T2: `<state>/team` is not a folder of this user or is group/other-writable.
    TeamDir(String),
    /// SEC-T1: a symbolic link where the copy or one of its files should be.
    Symlink(String),
    /// SEC-T5: the copy could not be written (read-only or full disk).
    Write(String),
    /// SEC-T5: the copy still fails the check after one rewrite.
    Unverified(String),
    /// SEC-T7: another vr-ide holds the team lock to remove old copies.
    Busy,
}

impl std::fmt::Display for TeamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TeamError::StateDir(m) => write!(f, "the team cannot start: state folder {m}"),
            TeamError::TeamDir(m) => write!(f, "the team cannot start: team folder {m}"),
            TeamError::Symlink(p) => {
                write!(f, "the team cannot start: {p} is a symbolic link")
            }
            TeamError::Write(m) => write!(f, "the team cannot start: writing its copy failed: {m}"),
            TeamError::Unverified(m) => {
                write!(f, "the team cannot start: its copy does not match: {m}")
            }
            TeamError::Busy => write!(
                f,
                "the team cannot start: another vr-ide is removing old team copies; try again"
            ),
        }
    }
}

impl std::error::Error for TeamError {}

/// Returns the verified copy `<state_dir>/team/<hex16>/vr-team`, writing it first when it is
/// missing or does not match the embedded content.
///
/// The team lock is released on return; a launch keeps it with [`ensure_locked`] instead.
pub fn ensure(state_dir: &Path) -> Result<PathBuf, TeamError> {
    ensure_locked(state_dir).map(|(path, _lock)| path)
}

/// [`ensure`], returning the team lock held shared. Contract for the launch (T4a): keep the
/// [`TeamLock`] until the `claude --plugin-dir <path>` child has been spawned (its exec done),
/// then drop it. While it is held, [`cleanup`] of another vr-ide skips its pass, so the copy
/// cannot vanish between this check and claude's start; once the child runs, its cmdline
/// names the copy and protects it (SEC-T7). The lock fd is close-on-exec: the child never
/// holds it.
pub fn ensure_locked(state_dir: &Path) -> Result<(PathBuf, TeamLock), TeamError> {
    ensure_with(state_dir, content(), &hash_name())
}

pub(crate) fn ensure_with(
    state_dir: &Path,
    content: &[Entry],
    name: &str,
) -> Result<(PathBuf, TeamLock), TeamError> {
    let tree = Node::of(content);
    let state = open_state(state_dir, true)?;
    let team = open_team(&state, state_dir, true)?
        .ok_or_else(|| TeamError::TeamDir("is missing".into()))?;
    let team_path = state_dir.join(TEAM_DIR);
    let lock = TeamLock::shared(team.as_fd(), &team_path)?;
    let path = team_path.join(name).join(PLUGIN);
    // A second round only after another process's copy won the rename (SEC-T5): its copy is
    // checked, and moved aside once when it does not match.
    for _ in 0..2 {
        match existing(team.as_fd(), &team_path, name, &tree)? {
            Verdict::Good => return Ok((path, lock)),
            Verdict::Bad(reason) => {
                tracing::warn!("team copy {name} does not match ({reason}); moving it aside");
                move_aside(team.as_fd(), name)?;
            }
            Verdict::Absent => {}
        }
        if install(team.as_fd(), &team_path, name, &tree)? {
            return Ok((path, lock));
        }
    }
    Err(TeamError::Unverified(
        "another process keeps writing a copy that does not match".into(),
    ))
}

/// The name of the lock file in `<state>/team` (cleanup leaves it alone: not a copy's name).
pub const LOCK_NAME: &str = ".lock";
/// How long a launch waits for a running cleanup before it gives up with [`TeamError::Busy`].
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// `flock` on `<state>/team/.lock`: shared while a copy is checked and launched, exclusive
/// while cleanup scans `/proc` and removes old copies. Released on drop.
#[must_use = "the lock protects the copy only while it is held"]
#[derive(Debug)]
pub struct TeamLock {
    fd: OwnedFd,
}

impl TeamLock {
    fn open(team: BorrowedFd, team_path: &Path) -> Result<OwnedFd, TeamError> {
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(team, LOCK_NAME, flags, Mode::from_raw_mode(0o600))
            .or_else(|e| match e {
                // A read-only disk: an existing lock file still locks through a read-only fd.
                Errno::ROFS | Errno::ACCESS => rustix::fs::openat(
                    team,
                    LOCK_NAME,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(|_| e),
                e => Err(e),
            })
            .map_err(|e| match e {
                Errno::LOOP => TeamError::Symlink(shown_path(team_path, LOCK_NAME)),
                Errno::ROFS | Errno::ACCESS | Errno::NOSPC | Errno::DQUOT => {
                    TeamError::Write(format!("{}: {e}", shown_path(team_path, LOCK_NAME)))
                }
                e => TeamError::TeamDir(format!("{LOCK_NAME}: {e}")),
            })?;
        let st = rustix::fs::fstat(&fd).map_err(|e| TeamError::TeamDir(e.to_string()))?;
        if FileType::from_raw_mode(mode_of(&st)) != FileType::RegularFile || uid_of(&st) != euid() {
            return Err(TeamError::TeamDir(format!(
                "{} is not a file of this user",
                shown_path(team_path, LOCK_NAME)
            )));
        }
        Ok(fd)
    }

    /// Shared, waiting up to [`LOCK_WAIT`] for a cleanup that holds it exclusive.
    pub(crate) fn shared(team: BorrowedFd, team_path: &Path) -> Result<TeamLock, TeamError> {
        let fd = Self::open(team, team_path)?;
        let started = std::time::Instant::now();
        loop {
            match rustix::fs::flock(&fd, rustix::fs::FlockOperation::NonBlockingLockShared) {
                Ok(()) => return Ok(TeamLock { fd }),
                Err(Errno::WOULDBLOCK | Errno::INTR) if started.elapsed() < lock_wait() => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(Errno::WOULDBLOCK) => return Err(TeamError::Busy),
                Err(e) => return Err(TeamError::TeamDir(format!("{LOCK_NAME}: {e}"))),
            }
        }
    }

    /// Exclusive without waiting; `None` while a launch (or another cleanup) holds it.
    pub(crate) fn exclusive(team: BorrowedFd, team_path: &Path) -> Option<TeamLock> {
        let fd = Self::open(team, team_path).ok()?;
        rustix::fs::flock(&fd, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()?;
        Some(TeamLock { fd })
    }
}

impl AsFd for TeamLock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

/// Tests: this thread's fake effective uid (plugin_src's owner checks share it).
#[cfg(test)]
pub(crate) use tests::seam::set_euid as seam_set_euid;
/// Tests: this thread's lock-wait seam, read and set so a check thread can take it along.
#[cfg(test)]
pub(crate) use tests::seam::{lock_wait as seam_lock_wait, set_lock_wait as seam_set_lock_wait};

fn lock_wait() -> std::time::Duration {
    #[cfg(test)]
    if let Some(w) = tests::seam::lock_wait() {
        return w;
    }
    LOCK_WAIT
}

/// How long cleanup holds the exclusive lock waiting for the `/proc` scan. Shorter than
/// [`LOCK_WAIT`], so a launch that arrives during a hung scan still gets the lock.
const SCAN_DEADLINE: std::time::Duration = std::time::Duration::from_millis(1500);

fn scan_deadline() -> std::time::Duration {
    #[cfg(test)]
    if let Some(d) = tests::seam::scan_deadline() {
        return d;
    }
    SCAN_DEADLINE
}

/// The real path of `<team_path>/<rel>` for a notice the user can act on.
pub(crate) fn shown_path(team_path: &Path, rel: &str) -> String {
    if rel.is_empty() {
        team_path.display().to_string()
    } else {
        team_path.join(rel).display().to_string()
    }
}

// ---------------------------------------------------------------------------------------------
// Roots (SEC-T2)

/// The owner and permission rule for the state dir and `<state>/team`.
pub(crate) fn check_root(uid: u32, mode: u32, euid: u32) -> Result<(), &'static str> {
    if uid != euid {
        return Err("is not owned by this user");
    }
    if mode & 0o022 != 0 {
        return Err("is writable by group or others");
    }
    Ok(())
}

pub(crate) fn open_state(state_dir: &Path, create: bool) -> Result<OwnedFd, TeamError> {
    let shown = state_dir.display().to_string();
    if !state_dir.is_absolute() {
        return Err(TeamError::StateDir(format!(
            "{shown} is not an absolute path"
        )));
    }
    if create && !exists_nofollow(state_dir) {
        // Above the state root: the only path-based call of this module.
        crate::recovery::create_private_dir(state_dir)
            .map_err(|e| TeamError::Write(format!("{shown}: {e}")))?;
    }
    let fd = rustix::fs::open(state_dir, dir_flags(), Mode::empty()).map_err(|e| match e {
        Errno::LOOP | Errno::NOTDIR => {
            TeamError::StateDir(format!("{shown} is a symbolic link or not a folder"))
        }
        e => TeamError::StateDir(format!("{shown}: {e}")),
    })?;
    let st = rustix::fs::fstat(&fd).map_err(|e| TeamError::StateDir(format!("{shown}: {e}")))?;
    check_root(uid_of(&st), mode_of(&st), euid())
        .map_err(|m| TeamError::StateDir(format!("{shown} {m}")))?;
    Ok(fd)
}

fn exists_nofollow(p: &Path) -> bool {
    rustix::fs::statat(rustix::fs::CWD, p, AtFlags::SYMLINK_NOFOLLOW).is_ok()
}

/// `<state>/team`, created 0700 when `create`; `None` when it is missing and not created.
pub(crate) fn open_team(
    state: &OwnedFd,
    state_dir: &Path,
    create: bool,
) -> Result<Option<OwnedFd>, TeamError> {
    let team_path = state_dir.join(TEAM_DIR);
    if create {
        match rustix::fs::mkdirat(state, TEAM_DIR, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(TeamError::Write(format!("{TEAM_DIR}: {e}"))),
        }
    }
    let st = match rustix::fs::statat(state, TEAM_DIR, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(TeamError::TeamDir(e.to_string())),
    };
    match FileType::from_raw_mode(mode_of(&st)) {
        FileType::Symlink => return Err(TeamError::Symlink(shown_path(&team_path, ""))),
        FileType::Directory => {}
        _ => return Err(TeamError::TeamDir("is not a folder".into())),
    }
    let fd =
        rustix::fs::openat(state, TEAM_DIR, dir_flags(), Mode::empty()).map_err(|e| match e {
            Errno::LOOP | Errno::NOTDIR => TeamError::Symlink(shown_path(&team_path, "")),
            e => TeamError::TeamDir(e.to_string()),
        })?;
    let st = rustix::fs::fstat(&fd).map_err(|e| TeamError::TeamDir(e.to_string()))?;
    check_root(uid_of(&st), mode_of(&st), euid()).map_err(|m| TeamError::TeamDir(m.into()))?;
    Ok(Some(fd))
}

// ---------------------------------------------------------------------------------------------
// Expected tree and verification (SEC-T4)

/// The embedded content as a dir tree: the hash dir holds `vr-team`, which holds the files.
#[derive(Default)]
struct Node {
    files: BTreeMap<&'static str, (u32, &'static [u8])>,
    dirs: BTreeMap<&'static str, Node>,
}

impl Node {
    fn of(content: &[Entry]) -> Node {
        let mut plugin = Node::default();
        for &(path, mode, bytes) in content {
            let mut parts: Vec<&'static str> = path.split('/').collect();
            let file = parts.pop().unwrap_or(path);
            let mut node = &mut plugin;
            for p in parts {
                node = node.dirs.entry(p).or_default();
            }
            node.files.insert(file, (mode, bytes));
        }
        let mut root = Node::default();
        root.dirs.insert(PLUGIN, plugin);
        root
    }
}

enum Verdict {
    Good,
    Absent,
    Bad(String),
}

/// The state of `<team>/<name>`: missing, matching, or not matching (with the first reason).
/// A symlink anywhere in it is an error: it is neither used nor moved (SEC-T1).
fn existing(
    team: BorrowedFd,
    team_path: &Path,
    name: &str,
    tree: &Node,
) -> Result<Verdict, TeamError> {
    let st = match rustix::fs::statat(team, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(Verdict::Absent),
        Err(e) => return Err(TeamError::TeamDir(format!("{name}: {e}"))),
    };
    match FileType::from_raw_mode(mode_of(&st)) {
        FileType::Symlink => Err(TeamError::Symlink(shown_path(team_path, name))),
        FileType::Directory => {
            let fd = match rustix::fs::openat(team, name, dir_flags(), Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::LOOP | Errno::NOTDIR) => {
                    return Err(TeamError::Symlink(shown_path(team_path, name)));
                }
                Err(Errno::NOENT) => return Ok(Verdict::Absent),
                Err(e) => return Ok(Verdict::Bad(format!("{name}: {e}"))),
            };
            verify(fd.as_fd(), team_path, name, tree)
        }
        _ => Ok(Verdict::Bad(format!("{name} is not a folder"))),
    }
}

/// Checks the hash dir behind `fd` against `tree`. The walk goes on after the first mismatch
/// so that a symlink further down still refuses instead of being moved aside.
fn verify(fd: BorrowedFd, team_path: &Path, name: &str, tree: &Node) -> Result<Verdict, TeamError> {
    let mut bad = None;
    match rustix::fs::fstat(fd) {
        Ok(st) => check_entry_meta(&st, DIR_MODE, name, &mut bad),
        Err(e) => note(&mut bad, format!("{name}: {e}")),
    }
    verify_dir(fd, team_path, name, tree, true, &mut bad, 0)?;
    Ok(match bad {
        Some(reason) => Verdict::Bad(reason),
        None => Verdict::Good,
    })
}

fn note(bad: &mut Option<String>, reason: String) {
    if bad.is_none() {
        *bad = Some(reason);
    }
}

fn check_entry_meta(st: &Stat, mode: u32, rel: &str, bad: &mut Option<String>) {
    if uid_of(st) != euid() {
        note(bad, format!("{rel} is not owned by this user"));
    } else if mode_of(st) & 0o7777 != mode {
        note(
            bad,
            format!("{rel} has mode {:o}, not {mode:o}", mode_of(st) & 0o7777),
        );
    }
}

fn verify_dir(
    fd: BorrowedFd,
    team_path: &Path,
    rel: &str,
    node: &Node,
    hash_root: bool,
    bad: &mut Option<String>,
    depth: usize,
) -> Result<(), TeamError> {
    if depth > MAX_DEPTH {
        note(bad, format!("{rel}: too deep"));
        return Ok(());
    }
    let names = match list(fd) {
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
        let in_plugin_root = !hash_root && depth == 1;
        if in_plugin_root && CLAUDE_WRITES.iter().any(|w| w.as_bytes() == raw.as_slice()) {
            continue;
        }
        let st = match rustix::fs::statat(fd, raw.as_slice(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(e) => {
                note(bad, format!("{sub_rel}: {e}"));
                continue;
            }
        };
        let key = std::str::from_utf8(raw).ok();
        match FileType::from_raw_mode(mode_of(&st)) {
            FileType::Symlink => {
                return Err(TeamError::Symlink(shown_path(team_path, &sub_rel)));
            }
            FileType::Directory => {
                let sub = key.and_then(|k| node.dirs.get(k));
                match sub {
                    Some(_) => {
                        seen += 1;
                        check_entry_meta(&st, DIR_MODE, &sub_rel, bad);
                    }
                    None => note(bad, format!("{sub_rel}: extra folder")),
                }
                let child = match rustix::fs::openat(fd, raw.as_slice(), dir_flags(), Mode::empty())
                {
                    Ok(c) => c,
                    Err(Errno::LOOP | Errno::NOTDIR) => {
                        return Err(TeamError::Symlink(shown_path(team_path, &sub_rel)));
                    }
                    Err(e) => {
                        note(bad, format!("{sub_rel}: {e}"));
                        continue;
                    }
                };
                let empty = Node::default();
                verify_dir(
                    child.as_fd(),
                    team_path,
                    &sub_rel,
                    sub.unwrap_or(&empty),
                    false,
                    bad,
                    depth + 1,
                )?;
            }
            FileType::RegularFile => {
                let Some(&(mode, bytes)) = key.and_then(|k| node.files.get(k)) else {
                    note(bad, format!("{sub_rel}: extra file"));
                    continue;
                };
                seen += 1;
                check_entry_meta(&st, mode, &sub_rel, bad);
                if bad.is_none() {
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
            .copied()
            .unwrap_or("?");
        note(bad, format!("{rel}/{missing}: missing"));
    }
    Ok(())
}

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
                && FileType::from_raw_mode(mode_of(&now)) == FileType::RegularFile => {}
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

/// The names in the dir behind `fd`, without `.` and `..`.
pub(crate) fn list(fd: BorrowedFd) -> rustix::io::Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    for entry in Dir::read_from(fd)? {
        let name = entry?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Writing (SEC-T5, SEC-T6)

/// Writes a fresh copy into `<team>/.tmp-<pid>-<rand>` and renames it to `<team>/<name>`.
/// `Ok(false)`: another process renamed its copy there first (ours is removed).
fn install(team: BorrowedFd, team_path: &Path, name: &str, tree: &Node) -> Result<bool, TeamError> {
    let tmp = format!(".tmp-{}-{:016x}", std::process::id(), random_u64());
    rustix::fs::mkdirat(team, tmp.as_str(), Mode::from_raw_mode(0o700))
        .map_err(|e| TeamError::Write(e.to_string()))?;
    let written = rustix::fs::openat(team, tmp.as_str(), dir_flags(), Mode::empty())
        .map_err(std::io::Error::from)
        .and_then(|fd| {
            let mut count = 0usize;
            write_dir(fd.as_fd(), tree, &mut count)?;
            rustix::fs::fsync(&fd)?;
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(DIR_MODE))?;
            Ok(fd)
        });
    let fd = match written {
        Ok(fd) => fd,
        Err(e) => {
            #[cfg(test)]
            if tests::seam::crashed() {
                // A killed process leaves its temp dir; cleanup removes it at a later start.
                return Err(TeamError::Write(e.to_string()));
            }
            let _ = remove_tree(team, tmp.as_bytes(), 0);
            return Err(TeamError::Write(e.to_string()));
        }
    };
    match verify(fd.as_fd(), team_path, &tmp, tree) {
        Ok(Verdict::Good) => {}
        Ok(Verdict::Bad(reason)) => {
            let _ = remove_tree(team, tmp.as_bytes(), 0);
            return Err(TeamError::Unverified(reason));
        }
        Ok(Verdict::Absent) => {
            return Err(TeamError::Unverified(format!(
                "{tmp} vanished while checked"
            )));
        }
        Err(e) => {
            let _ = remove_tree(team, tmp.as_bytes(), 0);
            return Err(e);
        }
    }
    drop(fd);
    #[cfg(test)]
    tests::seam::before_rename();
    match rename_noreplace(team, tmp.as_bytes(), name.as_bytes()) {
        Ok(()) => {
            let _ = rustix::fs::fsync(team);
            Ok(true)
        }
        Err(Errno::EXIST | Errno::NOTEMPTY) => {
            let _ = remove_tree(team, tmp.as_bytes(), 0);
            Ok(false)
        }
        Err(e) => {
            let _ = remove_tree(team, tmp.as_bytes(), 0);
            Err(TeamError::Write(e.to_string()))
        }
    }
}

fn write_dir(fd: BorrowedFd, node: &Node, count: &mut usize) -> std::io::Result<()> {
    for (&name, &(mode, bytes)) in &node.files {
        #[cfg(test)]
        tests::seam::count_file(*count)?;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = rustix::fs::openat(fd, name, flags, Mode::from_raw_mode(0o600))?;
        let mut file = std::fs::File::from(file);
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        rustix::fs::fchmod(&file, Mode::from_raw_mode(mode))?;
        *count += 1;
    }
    for (&name, sub) in &node.dirs {
        rustix::fs::mkdirat(fd, name, Mode::from_raw_mode(0o700))?;
        let child = rustix::fs::openat(fd, name, dir_flags(), Mode::empty())?;
        write_dir(child.as_fd(), sub, count)?;
        rustix::fs::fsync(&child)?;
        // Read-only bottom-up: the children are done before their dir loses its write bit.
        rustix::fs::fchmod(&child, Mode::from_raw_mode(DIR_MODE))?;
    }
    Ok(())
}

pub(crate) fn rename_noreplace(team: BorrowedFd, from: &[u8], to: &[u8]) -> rustix::io::Result<()> {
    match rustix::fs::renameat_with(team, from, team, to, RenameFlags::NOREPLACE) {
        // A file system without RENAME_NOREPLACE: a plain rename still fails on a non-empty
        // target dir, and the only empty dirs here are fresh temp dirs under random names.
        Err(Errno::INVAL | Errno::NOSYS) => rustix::fs::renameat(team, from, team, to),
        r => r,
    }
}

fn move_aside(team: BorrowedFd, name: &str) -> Result<(), TeamError> {
    let aside = format!(
        "{name}.bad-{}-{}-{:08x}",
        now_secs(),
        std::process::id(),
        random_u64() as u32
    );
    match rename_noreplace(team, name.as_bytes(), aside.as_bytes()) {
        // Another process moved it first.
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(e) => Err(TeamError::Write(format!("moving {name} aside: {e}"))),
    }
}

/// Removes `<parent>/<name>` and everything below it without following a link: a symlink or
/// file is unlinked, a dir gets u+w (the copy's dirs are 0500) and is emptied first.
pub(crate) fn remove_tree(parent: BorrowedFd, name: &[u8], depth: usize) -> rustix::io::Result<()> {
    let st = rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(mode_of(&st)) != FileType::Directory {
        return rustix::fs::unlinkat(parent, name, AtFlags::empty());
    }
    if depth > MAX_DEPTH {
        return Err(Errno::LOOP);
    }
    let fd = rustix::fs::openat(parent, name, dir_flags(), Mode::empty())?;
    if uid_of(&rustix::fs::fstat(&fd)?) != euid() {
        return Err(Errno::PERM);
    }
    rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o700))?;
    for child in list(fd.as_fd())? {
        remove_tree(fd.as_fd(), &child, depth + 1)?;
    }
    drop(fd);
    rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)
}

// ---------------------------------------------------------------------------------------------
// Cleanup at start (SEC-T7)

/// The `--plugin-dir` values of the running processes. `complete == false`: some process of
/// this user could not be read, so any dir may be in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunningDirs {
    pub values: Vec<OsString>,
    pub complete: bool,
}

impl RunningDirs {
    /// Whether `name` (a dir under `<state>/team`) is a component of a running value: any
    /// spelling of the state path then still protects it.
    pub(crate) fn uses(&self, name: &str) -> bool {
        self.values.iter().any(|v| {
            Path::new(v)
                .components()
                .any(|c| matches!(c, Component::Normal(n) if n.as_bytes() == name.as_bytes()))
        })
    }
}

/// The values after `--plugin-dir` (or `--plugin-dir=`) in a NUL-separated cmdline.
pub fn plugin_dir_args(cmdline: &[u8]) -> Vec<OsString> {
    let args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if *a == b"--plugin-dir" {
            if let Some(v) = args.get(i + 1).filter(|v| !v.is_empty()) {
                out.push(std::ffi::OsStr::from_bytes(v).to_os_string());
            }
        } else if let Some(v) = a.strip_prefix(b"--plugin-dir=".as_slice()) {
            out.push(std::ffi::OsStr::from_bytes(v).to_os_string());
        }
    }
    out
}

/// Reads every process's cmdline under `/proc`.
pub fn running_plugin_dirs() -> RunningDirs {
    plugin_dirs_in(Path::new("/proc"), euid())
}

/// The cmdlines under `proc_root`. A process that ended meanwhile is skipped; one of `uid`
/// (or of an unknown owner) whose cmdline cannot be read makes the result incomplete. Other
/// users' processes cannot reach the 0700 team dir, so their unreadable entries do not count.
pub(crate) fn plugin_dirs_in(proc_root: &Path, uid: u32) -> RunningDirs {
    use std::os::unix::fs::MetadataExt;
    let mut out = RunningDirs {
        values: Vec::new(),
        complete: true,
    };
    let Ok(rd) = std::fs::read_dir(proc_root) else {
        out.complete = false;
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        if name.is_empty() || !name.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let dir = entry.path();
        match std::fs::read(dir.join("cmdline")) {
            Ok(cmd) => out.values.extend(plugin_dir_args(&cmd)),
            Err(e) if e.raw_os_error() == Some(Errno::SRCH.raw_os_error()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => match std::fs::metadata(&dir) {
                Ok(m) if m.uid() != uid => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => out.complete = false,
            },
        }
    }
    out
}

/// What [`cleanup`] did, by name under `<state>/team`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

/// vr-ide start only: removes old copies that no running process uses, on a detached thread
/// so that start never waits on the `/proc` scan (a process stuck in D state can block a
/// cmdline read). It never removes the current hash, so this process's own team sessions are
/// safe however late it runs. Leaves the state alone when the team dir is missing or fails the
/// root checks. The handle is only for tests; vr-ide drops it.
pub fn cleanup_at_start(state_dir: &Path) -> Option<std::thread::JoinHandle<Cleaned>> {
    let dir = state_dir.to_path_buf();
    std::thread::Builder::new()
        .name("team-cleanup".into())
        .spawn(move || {
            let done = cleanup_with(
                &dir,
                Box::new(running_plugin_dirs),
                &hash_name(),
                now_secs(),
                &pid_alive,
            );
            if !done.removed.is_empty() {
                tracing::info!("team: removed old copies {:?}", done.removed);
            }
            done
        })
        .ok()
}

/// Removes, under `<state_dir>/team`: hash dirs other than the current one, `<hash>.bad-*`
/// dirs older than 7 days and `.tmp-<pid>-*` dirs whose process is gone, each only when no
/// value in `running` names it and `running` is complete. Other names are left alone. The
/// whole pass is skipped while a launch holds the team lock. [`cleanup_at_start`] is the
/// stronger form: it reads `/proc` only after taking the lock.
pub fn cleanup(state_dir: &Path, running: &RunningDirs) -> Cleaned {
    let running = running.clone();
    cleanup_with(
        state_dir,
        Box::new(move || running),
        &hash_name(),
        now_secs(),
        &pid_alive,
    )
}

/// A source of the running `--plugin-dir` values, run on its own thread (see [`scan`]).
pub(crate) type Scan = Box<dyn FnOnce() -> RunningDirs + Send>;

/// Runs `running` on a detached thread and waits up to [`SCAN_DEADLINE`] for it. A cmdline read
/// of a process in D state can block for as long as that process stays stuck; the caller holds
/// the exclusive team lock meanwhile, so it must not wait without bound. `None` (timed out, or
/// the thread could not start or panicked) means the scan is unknown: nothing may be removed.
/// A thread still stuck after the deadline holds no lock and its late result is dropped.
pub(crate) fn scan(running: Scan) -> Option<RunningDirs> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("team-scan".into())
        .spawn(move || {
            let _ = tx.send(running());
        })
        .ok()?;
    rx.recv_timeout(scan_deadline()).ok()
}

/// `running` is called once the team lock is held exclusive: every launch that held it shared
/// has spawned its claude by then, so its `--plugin-dir` is in `/proc`. A scan that misses
/// [`SCAN_DEADLINE`] releases the lock and skips the pass.
pub(crate) fn cleanup_with(
    state_dir: &Path,
    running: Scan,
    current: &str,
    now: u64,
    alive: &dyn Fn(i32) -> bool,
) -> Cleaned {
    let mut done = Cleaned::default();
    let team = match open_state(state_dir, false).and_then(|s| open_team(&s, state_dir, false)) {
        Ok(Some(t)) => t,
        Ok(None) => return done,
        Err(e) => {
            tracing::warn!("team cleanup skipped: {e}");
            return done;
        }
    };
    let Some(_lock) = TeamLock::exclusive(team.as_fd(), &state_dir.join(TEAM_DIR)) else {
        tracing::info!("team cleanup skipped: a team launch holds the lock");
        return done;
    };
    let Some(running) = scan(running) else {
        tracing::warn!("team cleanup skipped: the process scan did not finish in time");
        return done;
    };
    let Ok(names) = list(team.as_fd()) else {
        return done;
    };
    for raw in names {
        let Ok(name) = String::from_utf8(raw) else {
            continue;
        };
        let remove = match classify(&name) {
            _ if name == current => false,
            Kind::Other => continue,
            _ if !running.complete || running.uses(&name) => false,
            Kind::Hash => true,
            Kind::Bad(secs) => secs.is_some_and(|s| now.saturating_sub(s) > BAD_KEEP_SECS),
            Kind::Tmp(pid) => pid.is_some_and(|p| p != std::process::id() as i32 && !alive(p)),
        };
        if remove && remove_tree(team.as_fd(), name.as_bytes(), 0).is_ok() {
            done.removed.push(name);
        } else {
            done.kept.push(name);
        }
    }
    done
}

enum Kind {
    Hash,
    Bad(Option<u64>),
    Tmp(Option<i32>),
    Other,
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn classify(name: &str) -> Kind {
    if is_hex16(name) {
        return Kind::Hash;
    }
    if let Some((h, rest)) = name.split_once(".bad-")
        && is_hex16(h)
    {
        return Kind::Bad(rest.split('-').next().and_then(|s| s.parse().ok()));
    }
    if let Some(rest) = name.strip_prefix(".tmp-") {
        return Kind::Tmp(rest.split('-').next().and_then(|s| s.parse().ok()));
    }
    Kind::Other
}

pub(crate) fn pid_alive(pid: i32) -> bool {
    match rustix::process::Pid::from_raw(pid) {
        Some(p) => !matches!(rustix::process::test_kill_process(p), Err(Errno::SRCH)),
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Small helpers

pub(crate) fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

#[allow(clippy::unnecessary_cast)]
pub(crate) fn mode_of(st: &Stat) -> u32 {
    st.st_mode as u32
}

#[allow(clippy::unnecessary_cast)]
pub(crate) fn uid_of(st: &Stat) -> u32 {
    st.st_uid as u32
}

pub(crate) fn euid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = tests::seam::euid() {
        return uid;
    }
    rustix::process::geteuid().as_raw()
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    // A failed getrandom still leaves the pid and a counter-free time in the name; the
    // NOREPLACE rename and EXCL creates keep a clash from overwriting anything.
    if rustix::rand::getrandom(&mut b[..], rustix::rand::GetRandomFlags::empty()).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        return t;
    }
    u64::from_ne_bytes(b)
}
