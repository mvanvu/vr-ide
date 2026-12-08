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
//! redirected. A candidate counts only when it is trusted ([`trusted`]): a regular executable
//! file owned by root or this user that no one else may write, in a folder owned by root or this
//! user that no one else may write.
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
        .any(|p| p == installed || p.canonicalize().is_ok_and(|c| c == installed))
}

fn safe_owner(m: &std::fs::Metadata, uid: u32) -> bool {
    (m.uid() == 0 || m.uid() == uid) && m.mode() & 0o022 == 0
}

/// `path` resolved to its file when it is a trusted vr-ide install (see the module docs), with
/// its [`Stamp`]; `None` for a missing, non-executable or untrusted one.
pub fn trusted(path: &Path, uid: u32) -> Option<(PathBuf, Stamp)> {
    let real = path.canonicalize().ok()?;
    let m = std::fs::metadata(&real).ok()?;
    if !m.is_file() || m.mode() & 0o111 == 0 || !safe_owner(&m, uid) {
        return None;
    }
    let dir = std::fs::metadata(real.parent()?).ok()?;
    if !dir.is_dir() || !safe_owner(&dir, uid) {
        return None;
    }
    Some((real, Stamp::of(&m)))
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
fn candidates(installed: &Path) -> Vec<(PathBuf, Stamp)> {
    let uid = rustix::process::getuid().as_raw();
    locations(
        installed,
        std::env::var_os("CARGO_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .iter()
    .filter_map(|p| trusted(p, uid))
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
    std::fs::metadata("/proc/self/exe")
        .ok()
        .map(|m| Stamp::of(&m))
}

/// The start: the newer install `main` execs instead of going on, if any.
pub fn start_target(prefer: bool) -> Option<PathBuf> {
    if !prefer {
        return None;
    }
    let installed = crate::reload::installed_exe().ok()?;
    start_choice(
        prefer,
        std::env::var_os(GUARD_ENV).as_deref(),
        std::process::id(),
        installed_location(&installed),
        running_stamp(),
        &candidates(&installed),
    )
}

/// Replaces this process with `target`, the same argv and [`GUARD_ENV`] set to this pid. Returns
/// only when the exec failed.
pub fn exec(target: &Path, argv0: &OsStr, args: &[OsString]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(target)
        .arg0(argv0)
        .args(args)
        .env(GUARD_ENV, std::process::id().to_string())
        .exec()
}

/// The binary "IDE: Reload" starts: the newest trusted install when the running binary is an
/// installed one and `prefer` is on; else `installed` (the running binary's path).
pub fn reload_target(prefer: bool, installed: PathBuf) -> PathBuf {
    if !prefer || !installed_location(&installed) {
        return installed;
    }
    let cands = candidates(&installed);
    reload_choice(prefer, true, installed, &cands)
}

/// [`reload_target`] without the file system: the latest of `cands` (the installed path first,
/// so it wins a tie), else `installed`.
pub fn reload_choice(
    prefer: bool,
    installed_location: bool,
    installed: PathBuf,
    cands: &[(PathBuf, Stamp)],
) -> PathBuf {
    if !prefer || !installed_location {
        return installed;
    }
    match pick(cands) {
        Some((p, _)) => p.clone(),
        None => installed,
    }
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
    newer_than(&running_stamp()?, &candidates(&installed))
}

/// From [`crate::app::App::tick`]: the notice "a newer vr-ide was installed".
pub fn tick(app: &mut crate::app::App, now: Instant) {
    let prefer = app.settings.prefer_newest_install;
    if let Some(path) = app.newer_install.poll(now, prefer, newer_installed) {
        let text = app.tf("reload.newer_installed", &[("path", &path.display())]);
        app.warn(text);
    }
}
