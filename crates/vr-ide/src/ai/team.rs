//! The team folder `<state>/team` under vr-ide's state dir: its root checks, its lock, the
//! `/proc` scan of running `--plugin-dir` values, and the fd-based file helpers that
//! `plugin_src` (the ai-dev-team snapshots) and `run_record` build on.
//!
//! Every create, open, chmod, rename and delete below the state dir goes through fds with
//! `O_NOFOLLOW` / `AT_SYMLINK_NOFOLLOW` (SEC-T1). [`cleanup`] removes the copies older vr-ide
//! builds wrote straight under `<state>/team` (`<hex16>`, `<hex16>.bad-*`, `.tmp-<pid>-*`), only
//! at vr-ide start and only those no running process passes in `--plugin-dir` (SEC-T7); vr-ide
//! writes no such copy any more (the team runs on ai-dev-team snapshots, `plugin_src`).

use std::ffi::OsString;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, Stat};
use rustix::io::Errno;

#[cfg(test)]
#[path = "team_tests.rs"]
mod tests;

/// The folder under the state dir that holds the team's files.
pub const TEAM_DIR: &str = "team";
/// Mode of every read-only directory written below it.
pub const DIR_MODE: u32 = 0o500;
/// A dir moved aside is kept this long (seconds) for a look before cleanup removes it.
pub(crate) const BAD_KEEP_SECS: u64 = 7 * 24 * 3600;
pub(crate) const MAX_DEPTH: usize = 32;

/// Why the team cannot start. Each is shown as one notice; ordinary sessions are unaffected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamError {
    /// SEC-T2: the state dir is relative, a symlink, another user's or group/other-writable.
    StateDir(String),
    /// SEC-T2: `<state>/team` is not a folder of this user or is group/other-writable.
    TeamDir(String),
    /// SEC-T1: a symbolic link where a folder or file of the team should be.
    Symlink(String),
    /// SEC-T5: a folder or file could not be written (read-only or full disk).
    Write(String),
    /// SEC-T7: another vr-ide holds the team lock to remove old snapshots.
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
            TeamError::Write(m) => write!(f, "the team cannot start: writing failed: {m}"),
            TeamError::Busy => write!(
                f,
                "the team cannot start: another vr-ide is removing old team copies; try again"
            ),
        }
    }
}

impl std::error::Error for TeamError {}

/// The name of the lock file in `<state>/team` (cleanup leaves it alone: not a copy's name).
pub const LOCK_NAME: &str = ".lock";
/// How long a launch waits for a running cleanup before it gives up with [`TeamError::Busy`].
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// `flock` on `<state>/team/.lock`: shared while a snapshot is checked and launched, exclusive
/// while cleanup scans `/proc` and removes old snapshots or copies. Released on drop.
#[must_use = "the lock protects the snapshot only while it is held"]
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
// fd helpers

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

pub(crate) fn rename_noreplace(team: BorrowedFd, from: &[u8], to: &[u8]) -> rustix::io::Result<()> {
    match rustix::fs::renameat_with(team, from, team, to, RenameFlags::NOREPLACE) {
        // A file system without RENAME_NOREPLACE: a plain rename still fails on a non-empty
        // target dir, and the only empty dirs here are fresh temp dirs under random names.
        Err(Errno::INVAL | Errno::NOSYS) => rustix::fs::renameat(team, from, team, to),
        r => r,
    }
}

/// Removes `<parent>/<name>` and everything below it without following a link: a symlink or
/// file is unlinked, a dir gets u+w (read-only dirs are 0500) and is emptied first.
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

/// The values after `--plugin-dir` (or `--plugin-dir=`) in a NUL-separated cmdline, and those
/// after `--add-dir` (or `--add-dir=`): the monitor reads its run's snapshot through
/// `--add-dir`, which claude takes as variadic, so every value up to the next flag counts.
pub fn plugin_dir_args(cmdline: &[u8]) -> Vec<OsString> {
    let args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
    let os = |v: &[u8]| std::ffi::OsStr::from_bytes(v).to_os_string();
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if *a == b"--plugin-dir" {
            if let Some(v) = args.get(i + 1).filter(|v| !v.is_empty()) {
                out.push(os(v));
            }
        } else if *a == b"--add-dir" {
            out.extend(
                args[i + 1..]
                    .iter()
                    .take_while(|v| !v.is_empty() && !v.starts_with(b"-"))
                    .map(|v| os(v)),
            );
        } else if let Some(v) = a
            .strip_prefix(b"--plugin-dir=".as_slice())
            .or_else(|| a.strip_prefix(b"--add-dir=".as_slice()))
        {
            out.push(os(v));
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

/// vr-ide start only: removes the old build-written copies that no running process uses, on a
/// detached thread so that start never waits on the `/proc` scan (a process stuck in D state
/// can block a cmdline read). Leaves the state alone when the team dir is missing or fails the
/// root checks. The handle is only for tests; vr-ide drops it.
pub fn cleanup_at_start(state_dir: &Path) -> Option<std::thread::JoinHandle<Cleaned>> {
    let dir = state_dir.to_path_buf();
    std::thread::Builder::new()
        .name("team-cleanup".into())
        .spawn(move || {
            let done = cleanup_with(&dir, Box::new(running_plugin_dirs), now_secs(), &pid_alive);
            if !done.removed.is_empty() {
                tracing::info!("team: removed old copies {:?}", done.removed);
            }
            done
        })
        .ok()
}

/// Removes, under `<state_dir>/team`: old copy dirs (`<hex16>`), `<hex16>.bad-*` dirs older
/// than 7 days and `.tmp-<pid>-*` dirs whose process is gone, each only when no value in
/// `running` names it and `running` is complete. Other names (`src`, `snap`, `runs`, the lock
/// files) are left alone. The whole pass is skipped while a launch holds the team lock.
/// [`cleanup_at_start`] is the stronger form: it reads `/proc` only after taking the lock.
pub fn cleanup(state_dir: &Path, running: &RunningDirs) -> Cleaned {
    let running = running.clone();
    cleanup_with(state_dir, Box::new(move || running), now_secs(), &pid_alive)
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
    now: u64,
    alive: &dyn Fn(i32) -> bool,
) -> Cleaned {
    let mut remove =
        |team: BorrowedFd, _: &Path, name: &str| remove_tree(team, name.as_bytes(), 0).is_ok();
    cleanup_by(state_dir, running, now, alive, &|_| true, &mut remove)
}

/// How long the janitor's cleanup may hold the lock exclusive, scan included, before it leaves
/// the rest for its next pass: a launch arriving meanwhile still gets the lock within
/// [`LOCK_WAIT`], since each removal under the lock is a single rename.
pub(crate) const ASIDE_HOLD: std::time::Duration = std::time::Duration::from_millis(1750);

/// [`cleanup_with`] where `remove_one(team fd, team path, name)` takes one name away and says
/// whether it went. Before each removal `go` gets how long the lock has been held so far;
/// false keeps that name and every later one for the next cleanup.
pub(crate) fn cleanup_by(
    state_dir: &Path,
    running: Scan,
    now: u64,
    alive: &dyn Fn(i32) -> bool,
    go: &dyn Fn(std::time::Duration) -> bool,
    remove_one: &mut dyn FnMut(BorrowedFd, &Path, &str) -> bool,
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
    let team_path = state_dir.join(TEAM_DIR);
    let Some(_lock) = TeamLock::exclusive(team.as_fd(), &team_path) else {
        tracing::info!("team cleanup skipped: a team launch holds the lock");
        return done;
    };
    let held = std::time::Instant::now();
    let mut going = true;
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
            Kind::Other => continue,
            _ if !running.complete || running.uses(&name) => false,
            Kind::Copy => true,
            Kind::Bad(secs) => secs.is_some_and(|s| now.saturating_sub(s) > BAD_KEEP_SECS),
            Kind::Tmp(pid) => pid.is_some_and(|p| p != std::process::id() as i32 && !alive(p)),
        };
        going = going && (!remove || go(held.elapsed()));
        if remove && going && remove_one(team.as_fd(), &team_path, &name) {
            done.removed.push(name);
        } else {
            done.kept.push(name);
        }
    }
    done
}

enum Kind {
    Copy,
    Bad(Option<u64>),
    Tmp(Option<i32>),
    Other,
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn classify(name: &str) -> Kind {
    if is_hex16(name) {
        return Kind::Copy;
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
