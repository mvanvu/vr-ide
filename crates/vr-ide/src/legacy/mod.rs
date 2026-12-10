//! What older vr-ide versions left in vr-ide's own state folder, removed by this one. Nothing
//! outside the state folder is touched: the conversations older versions moved into the user's
//! own `~/.claude/projects` or `~/.codex/sessions` stay where they are (D-NOAI-2).
//!
//! Two kinds, removed by the same rules:
//! - **Old team data** (D-WS2-47): exactly the folders of [`TEAM`] (`team`: the plugin's source
//!   clone and snapshots, run records, monitor stores, work clone; `ai-run-log`: the team run
//!   report's record). Removed at every start without asking, when nothing uses them
//!   ([`remove_team`]). There is no "done" mark: an older window can write these folders after
//!   a removal, so every start removes what is there when nothing uses it. The team lock an
//!   older version takes around a launch (`team/.lock`, [`LOCK_NAME`]) is taken exclusive
//!   without waiting first: a busy lock, a folder in use or an incomplete scan removes nothing
//!   in this pass and shows nothing.
//! - **AI tools data** (D-WS2-54, D-NOAI-2): what the AI panel of older versions wrote
//!   ([`leftovers`]: per-run settings, accounts, account records, change store, login data).
//!   Removed only after the user's answer to one question; the answer is kept in
//!   [`DECISION_FILE`] and decided on by code at every start ([`step`]): Remove counts for good
//!   for the kinds of data it was given for (a later start removes what an older window still
//!   used, without asking; a build that removes more kinds asks again), Keep counts until
//!   another build or install runs ([`install_id`]), Esc decides nothing (the next start
//!   asks). Each path an older vr-ide's claude still uses is skipped and said: an account
//!   whose lock is held (the lock older versions take for every session of the account),
//!   every folder a live process uses or names in its arguments (`--settings
//!   <state>/ai-usage/<stem>.json`), and `ai-usage/` while the window that wrote in it runs.
//!
//! The rules both kinds share:
//! - **In use.** `/proc` is read ([`procscan::scan`]: cwd, open and mapped files, arguments)
//!   only when there is something to remove, with the locks held; this process's own lock fds
//!   are not a use. An incomplete scan removes nothing.
//! - **Moved aside first.** Each folder is renamed in one step to `<name>.removing-<pid>-<n>`
//!   ([`ASIDE_MARK`]) in its own parent folder, and only that aside folder is emptied, the
//!   locks kept open until the end. Whatever an older window makes under the old name
//!   meanwhile is a new folder that the removal never enters. An aside folder a quit left
//!   behind is removed by a later pass, under the same rules.
//! - **Never through a link.** A state folder or a listed name that is a link (or not of the
//!   expected kind, or another user's) is refused and left as it is. A folder is emptied by
//!   the Disk Cleanup drainer ([`fsx::drain`]): no recursion, no link followed (a link inside
//!   is unlinked, its target untouched), never another file system or mount, only entries of
//!   this user.
//! - **Off the UI thread.** [`start`] runs it on its own thread (the `/proc` read can wait up to
//!   [`procscan::DEADLINE`]); [`tick`] shows the notices and the question once it answers.

pub mod leftovers;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

pub use leftovers::Report;

use crate::app::App;
use crate::cleanup::fsx;
use crate::cleanup::procscan::{self, InUse};
use crate::cleanup::throttle::Unpaced;
use crate::commands::dialog::DialogAction;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

/// The folders directly in the state folder that held only ai-dev-team data.
pub const TEAM: [&str; 2] = ["team", "ai-run-log"];

/// The lock file older versions took in `team`: shared around a snapshot launch, exclusive
/// while their own cleanup removed snapshots.
pub const LOCK_NAME: &str = ".lock";

/// Between a removed name and `<pid>-<n>`: the name a folder is moved aside to.
pub const ASIDE_MARK: &str = ".removing-";

/// A "removed once" mark file of the team removal; dropped when seen.
const OLD_MARKER: &str = "team-data-removed";

/// The user's answer about the AI tools data, in the state folder: `remove <kinds>` (the
/// [`leftovers::kinds_id`] the user agreed to) or `keep <install>` (the [`install_id`] it was
/// given in).
pub const DECISION_FILE: &str = "upgrade-cleanup";

/// Longest [`DECISION_FILE`] read.
const DECISION_MAX: u64 = 256;

/// The running binary as an install: device, inode and inode change time of the file the
/// kernel runs (`/proc/self/exe`, which still names it when an install has put another file
/// at its path). Each build and each install writes a new file (newest.rs dates installs the
/// same way), so this changes with each; a Keep answer counts until it does. `None` when it
/// cannot be read: Keep is then not kept.
pub fn install_id() -> Option<String> {
    install_id_of(Path::new("/proc/self/exe"))
}

fn install_id_of(exe: &Path) -> Option<String> {
    let m = std::fs::metadata(exe).ok()?;
    let s = crate::newest::Stamp::of(&m);
    Some(format!(
        "{}:{}:{}.{:09}",
        s.dev, s.ino, s.ctime.0, s.ctime.1
    ))
}

/// Paths named in one notice or question; the rest are counted.
const LISTED: usize = 12;

/// What [`remove_team`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// None of the folders is there (or there is no state folder yet).
    Nothing,
    /// Removed in this pass: the names in the state folder that were there and are gone (a
    /// folder of [`TEAM`], or an aside folder a quit left).
    Removed(Vec<String>),
    /// Left for a later start without a notice: the team lock is held, something uses a
    /// folder, or `/proc` could not be read in full. The text says which, for the log.
    Kept(String),
    /// Refused or failed; a notice says why and the next start tries once more.
    Failed(String),
}

/// A folder to remove that is there, checked: a folder of this user, not a link.
struct Present {
    name: String,
    path: PathBuf,
    dev: u64,
    ino: u64,
    /// An aside folder a quit left: drained where it is.
    aside: bool,
}

/// Checks `name` in `parent`: `Ok(None)` when it is not there.
fn checked(parent: &Path, name: &str, aside: bool) -> Result<Option<Present>, String> {
    let path = parent.join(name);
    let m = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if m.file_type().is_symlink() {
        Err(format!("{} is a link (not followed)", path.display()))
    } else if !m.file_type().is_dir() {
        Err(format!("{} is not a folder", path.display()))
    } else if m.uid() != fsx::euid() {
        Err(format!("{} belongs to another user", path.display()))
    } else {
        Ok(Some(Present {
            name: name.to_string(),
            path,
            dev: m.dev(),
            ino: m.ino(),
            aside,
        }))
    }
}

/// Whether `name` is an aside folder name of one of `of` (`<name of of>.removing-…`).
fn is_aside_of(name: &str, of: &[&str]) -> bool {
    of.iter().any(|r| {
        name.strip_prefix(r)
            .is_some_and(|rest| rest.starts_with(ASIDE_MARK))
    })
}

/// The names in `dir` of aside folders a quit left for the names of `of`.
fn aside_names(dir: &Path, of: &[&str]) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if is_aside_of(name, of) {
            out.push(name.to_string());
        }
    }
    out.sort();
    Ok(out)
}

/// Moves `p` aside within `dir` (its parent) in one rename that never replaces anything.
/// `Ok(None)`: it is gone already (another vr-ide starting at the same time moved it first).
fn move_aside(dir: &Path, p: &Present) -> Result<Option<PathBuf>, String> {
    let fd = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| format!("{}: {e}", dir.display()))?;
    for _ in 0..4 {
        let to = format!(
            "{}{ASIDE_MARK}{}-{:016x}",
            p.name,
            std::process::id(),
            fresh()
        );
        let moved = match rustix::fs::renameat_with(
            &fd,
            p.name.as_str(),
            &fd,
            to.as_str(),
            RenameFlags::NOREPLACE,
        ) {
            // No RENAME_NOREPLACE on this file system: the fresh name is checked to be free.
            Err(Errno::INVAL | Errno::NOSYS) => {
                match rustix::fs::statat(&fd, to.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                    Err(Errno::NOENT) => {
                        rustix::fs::renameat(&fd, p.name.as_str(), &fd, to.as_str())
                    }
                    Ok(_) => Err(Errno::EXIST),
                    Err(e) => Err(e),
                }
            }
            r => r,
        };
        match moved {
            Ok(()) => {}
            Err(Errno::EXIST) => continue,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", p.path.display())),
        }
        // The moved entry must be the checked folder; the drain checks its identity too.
        let st = rustix::fs::statat(&fd, to.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| format!("{}: {e}", dir.join(&to).display()))?;
        if st.st_dev != p.dev || st.st_ino as u64 != p.ino {
            return Err(format!(
                "{} changed while it was moved aside to {to}",
                p.path.display()
            ));
        }
        return Ok(Some(dir.join(to)));
    }
    Err(format!("{}: no free aside name", p.path.display()))
}

/// A number not used before by this process, mixed with the clock.
fn fresh() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    t ^ N.fetch_add(1, Ordering::Relaxed).rotate_left(40)
}

/// Empties and removes `path`, the checked folder `p` (moved aside or not). `Ok(true)`:
/// removed by this pass; `Ok(false)`: gone already (another vr-ide removed it meanwhile, which
/// is what was wanted).
fn drain_checked(p: &Present, path: &Path) -> Result<bool, String> {
    let why = match fsx::drain(path, p.dev, p.ino, &mut Unpaced) {
        fsx::Drained::Done { .. } => return Ok(true),
        fsx::Drained::Stopped { .. } => "stopped".to_string(),
        fsx::Drained::Failed { why, .. } => why,
    };
    if matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        return Ok(false);
    }
    Err(format!("{}: {why}", path.display()))
}

/// Where `p` is emptied: its own path for an aside folder, else [`move_aside`] within `dir`.
/// `Ok(None)`: it is gone already.
fn set_aside(dir: &Path, p: &Present) -> Result<Option<PathBuf>, String> {
    if p.aside {
        Ok(Some(p.path.clone()))
    } else {
        move_aside(dir, p)
    }
}

/// Takes this process's own lock fds out of `seen`: they are no use by another.
fn drop_own(seen: &mut InUse, held: &[PathBuf]) {
    let real: Vec<PathBuf> = held.iter().filter_map(|p| p.canonicalize().ok()).collect();
    seen.paths
        .retain(|p| !held.contains(p) && !real.contains(p));
}

enum Locked {
    Busy,
    Failed(String),
}

/// The checked folder `p` opened without following a link, still the same device and inode.
fn open_checked_dir(p: &Present) -> Result<File, String> {
    let dir = rustix::fs::open(
        &p.path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(|e| format!("{}: {e}", p.path.display()))?;
    let dm = dir
        .metadata()
        .map_err(|e| format!("{}: {e}", p.path.display()))?;
    if dm.dev() != p.dev || dm.ino() != p.ino {
        return Err(format!("{} changed while it was opened", p.path.display()));
    }
    Ok(dir)
}

/// The lock file `name` in `dir` (shown as `shown`) taken exclusive without waiting, never
/// through a link and only a file of this user. `create`: made when missing; otherwise a
/// missing lock file is `Ok(None)` (nobody holds it).
fn try_lock(dir: &File, name: &str, shown: &Path, create: bool) -> Result<Option<File>, Locked> {
    let mut flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
    if create {
        flags |= OFlags::CREATE;
    }
    let fd = match rustix::fs::openat(dir, name, flags, Mode::from_raw_mode(0o600)) {
        Ok(fd) => fd,
        Err(Errno::NOENT) if !create => return Ok(None),
        Err(Errno::LOOP) => {
            return Err(Locked::Failed(format!(
                "{} is a link (not followed)",
                shown.display()
            )));
        }
        Err(e) => return Err(Locked::Failed(format!("{}: {e}", shown.display()))),
    };
    let file = File::from(fd);
    let fm = file
        .metadata()
        .map_err(|e| Locked::Failed(format!("{}: {e}", shown.display())))?;
    if !fm.file_type().is_file() || fm.uid() != fsx::euid() {
        return Err(Locked::Failed(format!(
            "{} is not a file of this user",
            shown.display()
        )));
    }
    match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(Errno::WOULDBLOCK | Errno::INTR) => Err(Locked::Busy),
        Err(e) => Err(Locked::Failed(format!("{}: {e}", shown.display()))),
    }
}

/// Removes the folders of [`TEAM`] from `state` when nothing uses them (see the module docs).
/// `scan` reads which paths the user's processes use; it is called only when there is
/// something to remove, with the team lock held.
pub fn remove_team(state: &Path, scan: impl FnOnce() -> InUse) -> Outcome {
    remove_team_with(state, scan, || {})
}

/// [`remove_team`], with `moved` called once the folders are moved aside and before they are
/// emptied (tests put a concurrent writer there).
fn remove_team_with(state: &Path, scan: impl FnOnce() -> InUse, moved: impl FnOnce()) -> Outcome {
    let meta = match std::fs::symlink_metadata(state) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Outcome::Nothing,
        Err(e) => return Outcome::Failed(format!("{}: {e}", state.display())),
    };
    if !meta.file_type().is_dir() {
        // A linked state folder only matters when the team data is behind it.
        let holds = TEAM
            .iter()
            .any(|n| std::fs::symlink_metadata(state.join(n)).is_ok());
        if !holds {
            return Outcome::Nothing;
        }
        return Outcome::Failed(format!(
            "{} is not a folder (not followed)",
            state.display()
        ));
    }
    drop_old_marker(state);

    let mut present = Vec::new();
    let mut failed = Vec::new();
    let asides = match aside_names(state, &TEAM) {
        Ok(names) => names,
        Err(e) => {
            failed.push(format!("{}: {e}", state.display()));
            Vec::new()
        }
    };
    let names = TEAM.iter().map(|n| (n.to_string(), false));
    for (name, aside) in names.chain(asides.into_iter().map(|n| (n, true))) {
        match checked(state, &name, aside) {
            Ok(Some(p)) => present.push(p),
            Ok(None) => {}
            Err(why) => failed.push(why),
        }
    }
    if present.is_empty() {
        return if failed.is_empty() {
            Outcome::Nothing
        } else {
            Outcome::Failed(failed.join("; "))
        };
    }

    // Held until every drain below has ended; the lock file moves aside with `team`.
    let mut lock = None;
    if let Some(team) = present.iter().find(|p| !p.aside && p.name == TEAM[0]) {
        match lock_team(team) {
            Ok(held) => lock = Some(held),
            Err(Locked::Busy) => return Outcome::Kept(format!("{} is held", team_lock(team))),
            Err(Locked::Failed(why)) => {
                failed.push(why);
                return Outcome::Failed(failed.join("; "));
            }
        }
    }

    let mut seen = scan();
    if let Some((_, lock_path)) = &lock {
        drop_own(&mut seen, std::slice::from_ref(lock_path));
    }
    if !seen.complete {
        return Outcome::Kept(format!(
            "the process scan is incomplete ({})",
            seen.unread.join("; ")
        ));
    }
    if let Some(p) = present.iter().find(|p| seen.uses(&p.path)) {
        return Outcome::Kept(format!("{} is in use", p.path.display()));
    }

    // Moved aside in one rename each before anything is deleted: whatever an older window
    // makes under these names from here on is a new folder that this removal never enters.
    let mut targets = Vec::new();
    for p in &present {
        if p.aside {
            targets.push((p, p.path.clone()));
            continue;
        }
        match move_aside(state, p) {
            Ok(Some(to)) => targets.push((p, to)),
            // Another vr-ide starting at the same time moved it first.
            Ok(None) => {}
            Err(why) => failed.push(why),
        }
    }
    moved();

    let mut removed = Vec::new();
    for (p, path) in targets {
        match drain_checked(p, &path) {
            Ok(true) => removed.push(p.name.clone()),
            Ok(false) => {}
            Err(why) => failed.push(why),
        }
    }
    drop(lock);
    if !failed.is_empty() {
        return Outcome::Failed(failed.join("; "));
    }
    if removed.is_empty() {
        Outcome::Nothing
    } else {
        Outcome::Removed(removed)
    }
}

fn team_lock(team: &Present) -> String {
    team.path.join(LOCK_NAME).display().to_string()
}

/// The team lock taken exclusive without waiting, in the folder that was checked, with the
/// lock file's path.
fn lock_team(team: &Present) -> Result<(File, PathBuf), Locked> {
    let dir = open_checked_dir(team).map_err(Locked::Failed)?;
    let path = team.path.join(LOCK_NAME);
    match try_lock(&dir, LOCK_NAME, &path, true)? {
        Some(file) => Ok((file, path)),
        None => Err(Locked::Failed(format!("{}: not created", path.display()))),
    }
}

/// Removes the team removal's mark file, when it is a plain file (never a link).
fn drop_old_marker(state: &Path) {
    let path = state.join(OLD_MARKER);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
        let _ = std::fs::remove_file(&path);
    }
}

/// The user's answer about the AI tools data, as [`DECISION_FILE`] keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Never answered (or Esc, or an unreadable file): asked when there is something.
    Unknown,
    /// Remove, for good, for the kinds of data with this [`leftovers::kinds_id`].
    Remove(String),
    /// Keep, while the running install has this [`install_id`].
    Keep(String),
}

/// The answer kept in `state`; anything but a plain file of this user with a known line is
/// [`Decision::Unknown`].
pub fn read_decision(state: &Path) -> Decision {
    let path = state.join(DECISION_FILE);
    let Ok(m) = std::fs::symlink_metadata(&path) else {
        return Decision::Unknown;
    };
    if !m.file_type().is_file() || m.uid() != fsx::euid() {
        return Decision::Unknown;
    }
    let Ok(fd) = rustix::fs::open(
        &path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return Decision::Unknown;
    };
    let mut text = String::new();
    if File::from(fd)
        .take(DECISION_MAX)
        .read_to_string(&mut text)
        .is_err()
    {
        return Decision::Unknown;
    }
    parse_decision(&text)
}

fn parse_decision(text: &str) -> Decision {
    let line = text.lines().next().unwrap_or("").trim();
    match line.split_once(' ') {
        Some(("remove", k)) if !k.trim().is_empty() => Decision::Remove(k.trim().to_string()),
        Some(("keep", v)) if !v.trim().is_empty() => Decision::Keep(v.trim().to_string()),
        _ => Decision::Unknown,
    }
}

/// Keeps `decision` in `state` (atomically: temp file and rename). Never through a linked or
/// missing state folder; [`Decision::Unknown`] writes nothing.
pub fn write_decision(state: &Path, decision: &Decision) -> io::Result<()> {
    let text = match decision {
        Decision::Unknown => return Ok(()),
        Decision::Remove(k) => format!("remove {k}\n"),
        Decision::Keep(v) => format!("keep {v}\n"),
    };
    if !std::fs::symlink_metadata(state)?.file_type().is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a folder (not followed)",
            state.display()
        )));
    }
    vr_config::write_atomic(&state.join(DECISION_FILE), text.as_bytes())
}

/// What a start does about the AI tools data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing there, or kept by the user for this install.
    Nothing,
    /// Ask the user, naming what was found.
    Ask(Vec<String>),
    /// Removed without asking: the user answered Remove for these kinds of data.
    Remove,
}

/// The decision code makes from the kept answer, the running install (`install`, from
/// [`install_id`]), the kinds of data this build removes (`kinds`, from
/// [`leftovers::kinds_id`]) and what was found. A Keep from another install, or a Remove given
/// for other kinds, counts as no answer.
pub fn step(decision: &Decision, install: Option<&str>, kinds: &str, found: Vec<String>) -> Step {
    if found.is_empty() {
        return Step::Nothing;
    }
    match decision {
        Decision::Remove(k) if k == kinds => Step::Remove,
        Decision::Keep(i) if Some(i.as_str()) == install => Step::Nothing,
        _ => Step::Ask(found),
    }
}

/// One answer of the removal thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The team data pass ended.
    Team(Outcome),
    /// AI tools data was found and the user has not decided for this install and these kinds.
    Ask(Vec<String>),
    /// The AI tools data pass ended; `asked`: right after the user's Remove (skips and refused
    /// entries are said), else a later start's pass (they are logged only).
    Ai { report: Report, asked: bool },
}

/// The start's whole pass: the team data, then the AI tools data as [`step`] decides for the
/// running install `install`. `alive` tells whether a pid is a live older vr-ide window. Each
/// answer goes to `send` as soon as it is known.
pub fn at_start(
    state: &Path,
    install: Option<&str>,
    scan: impl Fn() -> InUse,
    alive: impl Fn(u32) -> bool,
    mut send: impl FnMut(Answer),
) {
    send(Answer::Team(remove_team(state, &scan)));
    let kinds = leftovers::kinds_id();
    match step(
        &read_decision(state),
        install,
        &kinds,
        leftovers::found(state),
    ) {
        Step::Nothing => {}
        Step::Ask(found) => send(Answer::Ask(found)),
        Step::Remove => send(Answer::Ai {
            report: leftovers::remove_with(state, &scan, &alive, || {}),
            asked: false,
        }),
    }
}

fn real_scan() -> InUse {
    procscan::scan(Path::new("/proc"), fsx::euid(), procscan::DEADLINE)
}

/// A pass under way on its own thread, or a question waiting for a free moment.
pub struct Pending {
    state: PathBuf,
    /// `None` once the thread has ended.
    rx: Option<Receiver<Answer>>,
    /// The question, held while another dialog is open.
    ask: Option<Vec<String>>,
}

/// Starts [`at_start`] on `state` on its own thread, with the real `/proc` scan. `None` when no
/// thread could be started: the next start tries once more.
pub fn start(state: PathBuf) -> Option<Pending> {
    let (tx, rx) = mpsc::channel();
    let dir = state.clone();
    std::thread::Builder::new()
        .name("vr-upgrade-cleanup".into())
        .spawn(move || {
            let install = install_id();
            at_start(
                &dir,
                install.as_deref(),
                real_scan,
                leftovers::window_alive,
                |a| {
                    let _ = tx.send(a);
                },
            );
        })
        .ok()?;
    Some(Pending {
        state,
        rx: Some(rx),
        ask: None,
    })
}

/// Starts the AI tools data removal the user asked for on its own thread.
fn start_removal(state: PathBuf) -> Option<Pending> {
    let (tx, rx) = mpsc::channel();
    let dir = state.clone();
    std::thread::Builder::new()
        .name("vr-upgrade-cleanup".into())
        .spawn(move || {
            let report = leftovers::remove(&dir, real_scan);
            let _ = tx.send(Answer::Ai {
                report,
                asked: true,
            });
        })
        .ok()?;
    Some(Pending {
        state,
        rx: Some(rx),
        ask: None,
    })
}

/// Shows what the thread answered since the last call, and the question once no other dialog
/// is open; true when something was shown.
pub fn tick(app: &mut App) -> bool {
    let Some(p) = app.legacy.as_mut() else {
        return false;
    };
    let mut answers = Vec::new();
    let mut ended = false;
    if let Some(rx) = &p.rx {
        loop {
            match rx.try_recv() {
                Ok(a) => answers.push(a),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
    }
    if ended {
        p.rx = None;
    }
    let state = p.state.clone();
    let mut shown = false;
    for a in answers {
        match a {
            Answer::Ask(found) => {
                if let Some(p) = app.legacy.as_mut() {
                    p.ask = Some(found);
                }
            }
            other => shown |= notify(app, &state, &other),
        }
    }
    if app.dialog.is_none()
        && let Some(found) = app.legacy.as_mut().and_then(|p| p.ask.take())
    {
        ask(app, &state, &found);
        shown = true;
    }
    if app
        .legacy
        .as_ref()
        .is_some_and(|p| p.rx.is_none() && p.ask.is_none())
    {
        app.legacy = None;
    }
    shown
}

/// `names` in `state` as one line, made safe to show; past [`LISTED`] the rest are counted.
fn listed(state: &Path, names: &[String]) -> String {
    let mut out: Vec<String> = names
        .iter()
        .take(LISTED)
        .map(|n| sanitize(&state.join(n).display().to_string()))
        .collect();
    if names.len() > LISTED {
        out.push(format!("+{}", names.len() - LISTED));
    }
    out.join(", ")
}

/// The one question: Remove / Keep, Keep first (a removal is never one stray Enter away).
fn ask(app: &mut App, state: &Path, found: &[String]) {
    let paths = listed(state, found);
    let title = app.t("upgrade_cleanup.ask_title");
    let message = app.tf("upgrade_cleanup.ask_message", &[("paths", &paths)]);
    let buttons = [
        app.t("upgrade_cleanup.remove"),
        app.t("upgrade_cleanup.keep"),
    ];
    let mut dialog = ConfirmDialog::new(title, message, &buttons);
    dialog.selected = buttons.len() - 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoveAiLeftovers(state.to_path_buf()),
    );
}

/// The answer to [`ask`]: button 0 keeps Remove for this build's kinds of data and starts the
/// removal, button 1 keeps Keep for the running install (nothing when that cannot be read: the
/// next start asks). Esc never reaches here: nothing is kept and the next start asks.
pub fn answer(app: &mut App, state: &Path, button: usize) {
    let decision = match button {
        0 => Decision::Remove(leftovers::kinds_id()),
        1 => match install_id() {
            Some(id) => Decision::Keep(id),
            None => return,
        },
        _ => return,
    };
    if let Err(e) = write_decision(state, &decision) {
        let error = sanitize(&e.to_string());
        let text = app.tf("upgrade_cleanup.answer_failed", &[("error", &error)]);
        app.warn(text);
    }
    if !matches!(decision, Decision::Remove(_)) {
        return;
    }
    match start_removal(state.to_path_buf()) {
        Some(p) => app.legacy = Some(p),
        None => {
            let text = app.tf(
                "upgrade_cleanup.ai_failed",
                &[("error", &"no thread could be started")],
            );
            app.warn(text);
        }
    }
}

/// The notices of `answer`; true when one was added. Nothing for a quiet team outcome
/// ([`Outcome::Nothing`], [`Outcome::Kept`]: logged only), nor for what a later start's pass
/// skipped.
pub fn notify(app: &mut App, state: &Path, answer: &Answer) -> bool {
    match answer {
        Answer::Ask(_) => false,
        Answer::Team(outcome) => notify_team(app, state, outcome),
        Answer::Ai { report, asked } => notify_ai(app, state, report, *asked),
    }
}

fn notify_team(app: &mut App, state: &Path, outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Nothing => false,
        Outcome::Kept(why) => {
            tracing::info!("old team data kept for a later start: {why}");
            false
        }
        Outcome::Removed(names) => {
            let text = app.tf(
                "upgrade_cleanup.team_removed",
                &[("paths", &listed(state, names))],
            );
            app.info(text);
            true
        }
        Outcome::Failed(why) => {
            let error = sanitize(why);
            let text = app.tf("upgrade_cleanup.team_failed", &[("error", &error)]);
            app.warn(text);
            true
        }
    }
}

/// `items` as one line made safe to show; past [`LISTED`] the rest are counted.
fn joined(items: &[String]) -> String {
    let more = format!("+{}", items.len().saturating_sub(LISTED));
    let mut out: Vec<&str> = items.iter().take(LISTED).map(String::as_str).collect();
    if items.len() > LISTED {
        out.push(&more);
    }
    sanitize(&out.join("; "))
}

fn notify_ai(app: &mut App, state: &Path, report: &Report, asked: bool) -> bool {
    let mut shown = false;
    if !report.removed.is_empty() {
        let text = app.tf(
            "upgrade_cleanup.ai_removed",
            &[("paths", &listed(state, &report.removed))],
        );
        app.info(text);
        shown = true;
    }
    if !report.skipped.is_empty() {
        let items: Vec<String> = report
            .skipped
            .iter()
            .map(|(n, why)| format!("{} ({why})", state.join(n).display()))
            .collect();
        let list = joined(&items);
        if asked {
            let text = app.tf("upgrade_cleanup.ai_skipped", &[("paths", &list)]);
            app.info(text);
            shown = true;
        } else {
            tracing::info!("AI tools data kept for a later start: {list}");
        }
    }
    // Refused entries are never found again, so they are said once, after the user's Remove.
    if !report.refused.is_empty() {
        let list = joined(&report.refused);
        if asked {
            let text = app.tf("upgrade_cleanup.ai_refused", &[("paths", &list)]);
            app.warn(text);
            shown = true;
        } else {
            tracing::info!("AI tools data left as it is: {list}");
        }
    }
    if !report.failed.is_empty() {
        let error = joined(&report.failed);
        let text = app.tf("upgrade_cleanup.ai_failed", &[("error", &error)]);
        app.warn(text);
        shown = true;
    }
    shown
}
