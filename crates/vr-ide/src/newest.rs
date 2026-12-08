//! Which vr-ide runs (D-WS2-25): the most recently installed one, in both directions — a source
//! install (`scripts/install.sh`, `~/.cargo/bin/vr-ide`) after the package, and a package
//! install or upgrade (`/usr/bin/vr-ide`) after a source install.
//!
//! The install time of a binary is its inode change time (ctime): dpkg keeps the archive's
//! mtime on the files it unpacks, so mtime would date a package to its build, while both dpkg
//! and cargo write a new file whose ctime is the moment it was installed (and `touch` cannot
//! set it back).
//!
//! Only an installed vr-ide takes part: the running binary must be at one of the known install
//! locations ([`locations`]); a build run from a target folder (`cargo run`, tests) is never
//! redirected. A candidate counts only when it is trusted ([`trusted`], [`Trust`]): a regular
//! executable file owned by root or this user that no one else may write, every folder above it
//! likewise (a sticky folder such as `/tmp` is fine), group write only for the user's private
//! group. The start execs the checked file through its descriptor, not its path again.
//!
//! Three places use it: the start ([`start_target`]: `main` execs the newer install once, with
//! the same argv, guarded by [`GUARD_ENV`]), "IDE: Reload" ([`reload_target`]: the reload starts
//! the newest install), and a running vr-ide ([`Watch`]: one notice once a newer install
//! appears). `prefer_newest_install = false` in settings.toml turns all three off.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Set to the pid of the vr-ide that execs a newer install; exec keeps the pid, so the started
/// binary knows it was chosen and does not look again, while its children (other pids) do.
pub const GUARD_ENV: &str = "VR_IDE_NEWEST_EXEC";

/// The packaged binary.
pub const PACKAGE_BIN: &str = "/usr/bin/vr-ide";

/// The identity and install time of a binary file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    /// Inode change time: seconds, nanoseconds.
    pub ctime: (i64, i64),
}

impl Stamp {
    // place: local-state (metadata already read of a vr-ide binary on this machine; no call)
    pub fn of(m: &std::fs::Metadata) -> Stamp {
        Stamp {
            dev: m.dev(),
            ino: m.ino(),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }

    pub fn same_file(&self, other: &Stamp) -> bool {
        self.dev == other.dev && self.ino == other.ino
    }
}

/// The install locations, in priority order (the first wins a tie): `installed` (the running
/// binary's path), then `$CARGO_HOME/bin/vr-ide` (else `~/.cargo/bin/vr-ide`), then
/// [`PACKAGE_BIN`]. A relative `CARGO_HOME` or `HOME` adds nothing; duplicates are dropped.
pub fn locations(
    installed: &Path,
    cargo_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut out = vec![installed.to_path_buf()];
    for p in install_paths(cargo_home, home) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// `$CARGO_HOME/bin/vr-ide` (else `~/.cargo/bin/vr-ide`) and [`PACKAGE_BIN`].
fn install_paths(cargo_home: Option<&OsStr>, home: Option<&OsStr>) -> Vec<PathBuf> {
    let abs = |v: Option<&OsStr>| {
        v.filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let cargo = abs(cargo_home).or_else(|| abs(home).map(|h| h.join(".cargo")));
    cargo
        .map(|c| c.join("bin/vr-ide"))
        .into_iter()
        .chain([PathBuf::from(PACKAGE_BIN)])
        .collect()
}

/// Whether `installed` (the running binary's path, resolved) is one of the install locations,
/// i.e. an installed vr-ide rather than a build in a target folder. A location is compared
/// resolved too, so a symlinked home folder still matches.
pub fn is_install_location(
    installed: &Path,
    cargo_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> bool {
    install_paths(cargo_home, home)
        .iter()
        // place: local-state (vr-ide's own install locations on this machine)
        .any(|p| p == installed || p.canonicalize().is_ok_and(|c| c == installed))
}

/// Who may have written a file or folder for vr-ide to run what it holds: root or `uid`, and
/// nobody else — group write counts as the user's own only for the user's private group
/// (Ubuntu's umask 0002 makes `~/.cargo/bin/vr-ide` 775 in group `<user>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
    pub uid: u32,
    /// The user's private group, when it is one ([`private_group`]).
    pub private_gid: Option<u32>,
}

impl Trust {
    /// This process's user, its private group read from `/etc/group` and `/etc/passwd`.
    pub fn current() -> Trust {
        let uid = rustix::process::getuid().as_raw();
        let gid = rustix::process::getgid().as_raw();
        // place: local-state (this machine's user and group files, never a server path)
        let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
        let private = private_group(&read("/etc/group"), &read("/etc/passwd"), uid, gid);
        Trust {
            uid,
            private_gid: private.then_some(gid),
        }
    }

    /// Whether an inode with this owner, group and mode can only have been changed by root or
    /// the user. Write by others is refused, except on a sticky folder (`/tmp`): there nobody
    /// may rename or remove what another user owns.
    pub fn allows(&self, owner: u32, gid: u32, mode: u32, dir: bool) -> bool {
        if owner != 0 && owner != self.uid {
            return false;
        }
        let sticky = dir && mode & 0o1000 != 0;
        if mode & 0o002 != 0 && !sticky {
            return false;
        }
        mode & 0o020 == 0 || sticky || self.private_gid == Some(gid)
    }
}

/// Whether `gid` is the private group of user `uid` (pure; the texts of `/etc/group` and
/// `/etc/passwd`): the group is named like the user, lists no members, and no other user has
/// it as primary group. A user or group not in the files (LDAP, …) is not one: group write
/// then stays refused.
pub fn private_group(group: &str, passwd: &str, uid: u32, gid: u32) -> bool {
    let fields = |l: &str| l.split(':').map(str::to_string).collect::<Vec<_>>();
    let users: Vec<Vec<String>> = passwd
        .lines()
        .map(fields)
        .filter(|f| f.len() >= 4)
        .collect();
    let Some(user) = users.iter().find(|f| f[2] == uid.to_string()) else {
        return false;
    };
    if users
        .iter()
        .any(|f| f[2] != uid.to_string() && f[3] == gid.to_string())
    {
        return false;
    }
    let mut groups = group
        .lines()
        .map(fields)
        .filter(|f| f.len() >= 4 && f[2] == gid.to_string());
    match (groups.next(), groups.next()) {
        (Some(g), None) => g[0] == user[0] && g[3].trim().is_empty(),
        _ => false,
    }
}

/// A trusted install: its resolved path, its [`Stamp`] and an `O_PATH` descriptor of the very
/// file that was checked, which [`exec`] runs (no second path lookup).
#[derive(Debug)]
pub struct Found {
    pub path: PathBuf,
    pub stamp: Stamp,
    fd: rustix::fd::OwnedFd,
}

/// `path` when it is a trusted vr-ide install (see the module docs): every folder from `/` down
/// to it passes [`Trust::allows`], so no one else can swap a part of the path, then the file is
/// opened `O_PATH` and checked on that descriptor (a regular file someone may execute, a trusted
/// owner and mode). `None` for a missing, non-executable or untrusted one.
pub fn trusted(path: &Path, trust: &Trust) -> Option<Found> {
    // Every disk call here is on vr-ide's own install candidates ([`locations`]), on this
    // machine, never a server path.
    // place: local-state (types and flags only)
    use rustix::fs::{FileType, Mode, OFlags};
    // place: local-state (an install candidate, resolved)
    let real = path.canonicalize().ok()?;
    for dir in real.ancestors().skip(1) {
        // place: local-state (a folder above an install candidate)
        let m = std::fs::symlink_metadata(dir).ok()?;
        // place: local-state (the metadata just read)
        if !m.is_dir() || !trust.allows(m.uid(), m.gid(), m.mode(), true) {
            return None;
        }
    }
    // place: local-state (the install candidate, opened O_PATH to check and exec it)
    let fd = rustix::fs::open(
        &real,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    // place: local-state (the descriptor just opened)
    let st = rustix::fs::fstat(&fd).ok()?;
    let mode = st.st_mode as u32;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
        || mode & 0o111 == 0
        || !trust.allows(st.st_uid, st.st_gid, mode, false)
    {
        return None;
    }
    let stamp = Stamp {
        dev: st.st_dev as u64,
        ino: st.st_ino as u64,
        ctime: (st.st_ctime as i64, st.st_ctime_nsec as i64),
    };
    Some(Found {
        path: real,
        stamp,
        fd,
    })
}

fn pairs(found: &[Found]) -> Vec<(PathBuf, Stamp)> {
    found.iter().map(|f| (f.path.clone(), f.stamp)).collect()
}

/// The candidate installed last: the latest ctime, the first in order on a tie.
pub fn pick(cands: &[(PathBuf, Stamp)]) -> Option<&(PathBuf, Stamp)> {
    cands
        .iter()
        .fold(None, |best: Option<&(PathBuf, Stamp)>, c| match best {
            Some(b) if b.1.ctime >= c.1.ctime => Some(b),
            _ => Some(c),
        })
}

/// The install to switch to from the running binary (`running`): the latest candidate when it
/// is another file installed strictly later; `None` keeps the running one.
pub fn newer_than(running: &Stamp, cands: &[(PathBuf, Stamp)]) -> Option<PathBuf> {
    let (path, stamp) = pick(cands)?;
    (!stamp.same_file(running) && stamp.ctime > running.ctime).then(|| path.clone())
}

/// What the start does (pure): `None` runs on; `Some(target)` execs `target`.
/// `guard` is the value of [`GUARD_ENV`], `pid` this process's.
pub fn start_choice(
    prefer: bool,
    guard: Option<&OsStr>,
    pid: u32,
    installed_location: bool,
    running: Option<Stamp>,
    cands: &[(PathBuf, Stamp)],
) -> Option<PathBuf> {
    if !prefer || !installed_location || guard.is_some_and(|g| g == pid.to_string().as_str()) {
        return None;
    }
    newer_than(&running?, cands)
}

/// The trusted candidates of the running binary's installed path, in priority order.
fn candidates(installed: &Path) -> Vec<Found> {
    let trust = Trust::current();
    locations(
        installed,
        std::env::var_os("CARGO_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .iter()
    .filter_map(|p| trusted(p, &trust))
    .collect()
}

fn installed_location(installed: &Path) -> bool {
    is_install_location(
        installed,
        std::env::var_os("CARGO_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The running binary's own file, also when an install replaced it.
fn running_stamp() -> Option<Stamp> {
    // place: local-state (this process's own binary)
    std::fs::metadata("/proc/self/exe")
        .ok()
        .map(|m| Stamp::of(&m))
}

/// The start: the newer install `main` execs instead of going on, if any.
pub fn start_target(prefer: bool) -> Option<Found> {
    if !prefer {
        return None;
    }
    let installed = crate::reload::installed_exe().ok()?;
    let found = candidates(&installed);
    let path = start_choice(
        prefer,
        std::env::var_os(GUARD_ENV).as_deref(),
        std::process::id(),
        installed_location(&installed),
        running_stamp(),
        &pairs(&found),
    )?;
    found.into_iter().find(|f| f.path == path)
}

/// Replaces this process with the checked file of `target` (`execveat` on its `O_PATH`
/// descriptor, so the file run is the file checked), the same argv, and the environment with
/// [`GUARD_ENV`] set to this pid. Returns only when the exec failed.
pub fn exec(target: &Found, argv0: &OsStr, args: &[OsString]) -> std::io::Error {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let c = |b: &[u8]| CString::new(b).map_err(|_| std::io::ErrorKind::InvalidInput);
    let argv: Result<Vec<CString>, _> = std::iter::once(argv0)
        .chain(args.iter().map(OsString::as_os_str))
        .map(|a| c(a.as_bytes()))
        .collect();
    let guard = format!("{GUARD_ENV}={}", std::process::id());
    let env: Result<Vec<CString>, _> = std::env::vars_os()
        .filter(|(k, _)| k != GUARD_ENV)
        .map(|(k, v)| {
            let mut kv = k.as_bytes().to_vec();
            kv.push(b'=');
            kv.extend_from_slice(v.as_bytes());
            c(kv.as_slice())
        })
        .chain([c(guard.as_bytes())])
        .collect();
    let (argv, env) = match (argv, env) {
        (Ok(a), Ok(e)) => (a, e),
        (Err(k), _) | (_, Err(k)) => return k.into(),
    };
    let ptrs = |v: &[CString]| {
        v.iter()
            .map(|s| s.as_ptr())
            .chain([std::ptr::null()])
            .collect::<Vec<*const libc::c_char>>()
    };
    let (argv_p, env_p) = (ptrs(&argv), ptrs(&env));
    // SAFETY: every pointer is a NUL-terminated string owned by `argv`/`env`, both lists end in
    // a null pointer and outlive the call; the fd is open. On success the call never returns.
    unsafe {
        libc::syscall(
            libc::SYS_execveat,
            target.fd.as_raw_fd(),
            c"".as_ptr(),
            argv_p.as_ptr(),
            env_p.as_ptr(),
            libc::AT_EMPTY_PATH,
        );
    }
    std::io::Error::last_os_error()
}

/// The binary "IDE: Reload" starts: a trusted install made strictly after the file at the
/// running binary's path (or after the running file itself when that path is gone) when the
/// running binary is an installed one and `prefer` is on; else `installed` (the running
/// binary's path), so a reload never moves to an older install.
pub fn reload_target(prefer: bool, installed: PathBuf) -> PathBuf {
    if !prefer || !installed_location(&installed) {
        return installed;
    }
    // place: local-state (the running vr-ide's own installed path)
    let base = std::fs::metadata(&installed)
        .ok()
        .map(|m| Stamp::of(&m))
        .or_else(running_stamp);
    let found = candidates(&installed);
    reload_choice(prefer, true, installed, base, &pairs(&found))
}

/// [`reload_target`] without the file system: the latest of `cands` when it is another file
/// installed strictly after `base` (the installed path's file), else `installed`.
pub fn reload_choice(
    prefer: bool,
    installed_location: bool,
    installed: PathBuf,
    base: Option<Stamp>,
    cands: &[(PathBuf, Stamp)],
) -> PathBuf {
    if !prefer || !installed_location {
        return installed;
    }
    base.and_then(|b| newer_than(&b, cands))
        .unwrap_or(installed)
}

/// How often a running vr-ide looks for a newer install (three `stat`s).
pub const WATCH_EVERY: Duration = Duration::from_secs(10);

/// A running vr-ide's look for a newer install: at most every [`WATCH_EVERY`], one notice per
/// run. Off unless [`Watch::enabled`] (the real start turns it on; test apps never look).
#[derive(Debug, Default)]
pub struct Watch {
    pub enabled: bool,
    next: Option<Instant>,
    shown: bool,
}

impl Watch {
    /// The newer install to announce, once: `probe` runs only when a look is due.
    pub fn poll(
        &mut self,
        now: Instant,
        prefer: bool,
        probe: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        if !self.enabled || self.shown || !prefer || self.next.is_some_and(|t| now < t) {
            return None;
        }
        self.next = Some(now + WATCH_EVERY);
        let found = probe()?;
        self.shown = true;
        Some(found)
    }
}

/// The probe of a running vr-ide: the install that is newer than the running binary.
pub fn newer_installed() -> Option<PathBuf> {
    let installed = crate::reload::installed_exe().ok()?;
    if !installed_location(&installed) {
        return None;
    }
    newer_than(&running_stamp()?, &pairs(&candidates(&installed)))
}

/// From [`crate::app::App::tick`]: the notice "a newer vr-ide was installed".
pub fn tick(app: &mut crate::app::App, now: Instant) {
    let prefer = app.settings.prefer_newest_install;
    if let Some(path) = app.newer_install.poll(now, prefer, newer_installed) {
        let text = app.tf("reload.newer_installed", &[("path", &path.display())]);
        app.warn(text);
    }
}
