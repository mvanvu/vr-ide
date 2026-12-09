//! The ai-dev-team data older vr-ide versions kept in vr-ide's own state folder, removed at
//! start (D-WS2-47): the AI team is the ai-dev-team Claude plugin's own work now, so nothing of
//! this version reads it.
//!
//! - **What.** Exactly the folders of [`REMOVED`] directly in the state folder: `team` (the
//!   plugin's source clone and snapshots, the team run records, the orchestrator's run folder
//!   and heavy-run logs, the monitor stores, overrides, proposals and work clone) and
//!   `ai-run-log` (the account and switch record of the team's run report). Nothing else: the
//!   accounts folder, every other file and anything outside the state folder stay.
//! - **Only when unused.** An older vr-ide window may still run beside this one: its claude
//!   tabs run from `team/snap/<commit>` (`--plugin-dir`), its team runs write `team/…` and
//!   `ai-run-log/…`. So the team lock that version takes around a launch (`team/.lock`,
//!   [`LOCK_NAME`]) is taken exclusive without waiting, then `/proc` is read
//!   ([`procscan::scan`]: cwd, open and mapped files, arguments). A busy lock, a folder in use
//!   or an incomplete scan removes nothing now and shows nothing.
//! - **Every start.** There is no "done" mark: an older window can write these folders again
//!   after a removal, so every start removes what is there when nothing uses it (cheap once the
//!   folders are gone). Only a start that removed something shows a notice.
//! - **Moved aside first.** With the lock held and nothing using them, each folder is renamed
//!   in one step to `<name>.removing-<pid>-<n>` ([`ASIDE_MARK`]) in the state folder, and only
//!   that aside folder is emptied, the lock fd kept open until the end. The lock file goes with
//!   the folder, so an older window that starts a tab meanwhile makes a new `team` of its own,
//!   which the removal never touches (a later start removes it once unused). An aside folder a
//!   quit left behind is removed by a later start, under the same rules.
//! - **How.** Never through a link: a state folder or a listed name that is a link (or not a
//!   folder) is refused and left as it is. A folder is emptied by the Disk Cleanup drainer
//!   ([`fsx::drain`]): no recursion, no link followed, never another file system or mount, only
//!   entries of this user.
//! - **Off the UI thread.** [`start`] runs it on its own thread (the `/proc` read can wait up to
//!   [`procscan::DEADLINE`]); [`tick`] shows its notice once it answers.

use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use crate::app::App;
use crate::cleanup::fsx;
use crate::cleanup::procscan::{self, InUse};
use crate::cleanup::throttle::Unpaced;

/// The folders directly in the state folder that held only ai-dev-team data.
pub const REMOVED: [&str; 2] = ["team", "ai-run-log"];

/// The lock file older versions took in `team`: shared around a snapshot launch, exclusive
/// while their own cleanup removed snapshots.
pub const LOCK_NAME: &str = ".lock";

/// Between a name of [`REMOVED`] and `<pid>-<n>`: the name a folder is moved aside to.
pub const ASIDE_MARK: &str = ".removing-";

/// A "removed once" mark an earlier build of this removal wrote; dropped when seen.
const OLD_MARKER: &str = "team-data-removed";

/// What [`run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// None of the folders is there (or there is no state folder yet).
    Nothing,
    /// Removed now: the names in the state folder that were there and are gone (a folder of
    /// [`REMOVED`], or an aside folder an earlier start left).
    Removed(Vec<String>),
    /// Left for a later start without a notice: the team lock is held, something uses a
    /// folder, or `/proc` could not be read in full. The text says which, for the log.
    Kept(String),
    /// Refused or failed; a notice says why and a later start tries again.
    Failed(String),
}

/// One folder of [`REMOVED`] (or an aside folder of one) that is there, checked: a folder of
/// this user, not a link.
struct Present {
    name: String,
    path: PathBuf,
    dev: u64,
    ino: u64,
    /// Already moved aside by an earlier start: drained where it is.
    aside: bool,
}

/// Checks `name` in `state`: `Ok(None)` when it is not there.
fn checked(state: &Path, name: &str, aside: bool) -> Result<Option<Present>, String> {
    let path = state.join(name);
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

/// The names in `state` of aside folders an earlier start left (`<removed name>.removing-…`).
fn aside_names(state: &Path) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(state)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if REMOVED.iter().any(|r| {
            name.strip_prefix(r)
                .is_some_and(|rest| rest.starts_with(ASIDE_MARK))
        }) {
            out.push(name.to_string());
        }
    }
    out.sort();
    Ok(out)
}

/// Moves `p` aside within `state` in one rename that never replaces anything. `Ok(None)`: it
/// is gone already (another vr-ide starting at the same time moved it first).
fn move_aside(state: &Path, p: &Present) -> Result<Option<PathBuf>, String> {
    let dir = rustix::fs::open(
        state,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| format!("{}: {e}", state.display()))?;
    for _ in 0..4 {
        let to = format!(
            "{}{ASIDE_MARK}{}-{:016x}",
            p.name,
            std::process::id(),
            fresh()
        );
        let moved = match rustix::fs::renameat_with(
            &dir,
            p.name.as_str(),
            &dir,
            to.as_str(),
            RenameFlags::NOREPLACE,
        ) {
            // No RENAME_NOREPLACE on this file system: the fresh name is checked to be free.
            Err(Errno::INVAL | Errno::NOSYS) => {
                match rustix::fs::statat(&dir, to.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                    Err(Errno::NOENT) => {
                        rustix::fs::renameat(&dir, p.name.as_str(), &dir, to.as_str())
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
        // What was moved must be the folder that was checked; the drain checks it again.
        let st = rustix::fs::statat(&dir, to.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| format!("{}: {e}", state.join(&to).display()))?;
        if st.st_dev != p.dev || st.st_ino as u64 != p.ino {
            return Err(format!(
                "{} changed while it was moved aside to {to}",
                p.path.display()
            ));
        }
        return Ok(Some(state.join(to)));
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

/// Removes the folders of [`REMOVED`] from `state` when nothing uses them (see the module
/// docs). `scan` reads which paths the user's processes use; it is called only when there is
/// something to remove, with the team lock held.
pub fn run(state: &Path, scan: impl FnOnce() -> InUse) -> Outcome {
    run_with(state, scan, || {})
}

/// [`run`], with `moved` called once the folders are moved aside and before they are emptied
/// (tests put a concurrent writer there).
fn run_with(state: &Path, scan: impl FnOnce() -> InUse, moved: impl FnOnce()) -> Outcome {
    let meta = match std::fs::symlink_metadata(state) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Outcome::Nothing,
        Err(e) => return Outcome::Failed(format!("{}: {e}", state.display())),
    };
    if !meta.file_type().is_dir() {
        // A linked state folder only matters when the old data is behind it.
        let holds = REMOVED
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
    let asides = match aside_names(state) {
        Ok(names) => names,
        Err(e) => {
            failed.push(format!("{}: {e}", state.display()));
            Vec::new()
        }
    };
    let names = REMOVED.iter().map(|n| (n.to_string(), false));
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
    if let Some(team) = present.iter().find(|p| !p.aside && p.name == REMOVED[0]) {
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
        // This process's own lock fd is the one use of the folder that is expected.
        let real = lock_path.canonicalize().ok();
        seen.paths
            .retain(|p| p != lock_path && Some(p) != real.as_ref());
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
    // makes under these names from now on is a new folder that this removal never enters.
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
        let why = match fsx::drain(&path, p.dev, p.ino, &mut Unpaced) {
            fsx::Drained::Done { .. } => {
                removed.push(p.name.clone());
                continue;
            }
            fsx::Drained::Stopped { .. } => "stopped".to_string(),
            fsx::Drained::Failed { why, .. } => why,
        };
        // Another vr-ide starting at the same time removed it first: gone is what was wanted.
        if matches!(std::fs::symlink_metadata(&path), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        failed.push(format!("{}: {why}", path.display()));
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

enum Locked {
    Busy,
    Failed(String),
}

/// The team lock taken exclusive without waiting, in the folder that was checked (same
/// device and inode, opened without following a link), with the lock file's path.
fn lock_team(team: &Present) -> Result<(File, PathBuf), Locked> {
    let shown = team_lock(team);
    let dir = rustix::fs::open(
        &team.path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(|e| Locked::Failed(format!("{}: {e}", team.path.display())))?;
    let dm = dir
        .metadata()
        .map_err(|e| Locked::Failed(format!("{}: {e}", team.path.display())))?;
    if dm.dev() != team.dev || dm.ino() != team.ino {
        return Err(Locked::Failed(format!(
            "{} changed while it was opened",
            team.path.display()
        )));
    }
    let fd = rustix::fs::openat(
        &dir,
        LOCK_NAME,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|e| match e {
        Errno::LOOP => Locked::Failed(format!("{shown} is a link (not followed)")),
        e => Locked::Failed(format!("{shown}: {e}")),
    })?;
    let file = File::from(fd);
    let fm = file
        .metadata()
        .map_err(|e| Locked::Failed(format!("{shown}: {e}")))?;
    if !fm.file_type().is_file() || fm.uid() != fsx::euid() {
        return Err(Locked::Failed(format!(
            "{shown} is not a file of this user"
        )));
    }
    match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok((file, team.path.join(LOCK_NAME))),
        Err(Errno::WOULDBLOCK | Errno::INTR) => Err(Locked::Busy),
        Err(e) => Err(Locked::Failed(format!("{shown}: {e}"))),
    }
}

/// Removes the mark file an earlier build wrote, when it is a plain file (never a link).
fn drop_old_marker(state: &Path) {
    let path = state.join(OLD_MARKER);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
        let _ = std::fs::remove_file(&path);
    }
}

/// A removal under way on its own thread; [`tick`] takes its answer.
pub struct Pending {
    state: PathBuf,
    rx: Receiver<Outcome>,
}

/// Starts [`run`] on `state` on its own thread, with the real `/proc` scan. `None` when no
/// thread could be started: the next start tries again.
pub fn start(state: PathBuf) -> Option<Pending> {
    let (tx, rx) = mpsc::sync_channel(1);
    let dir = state.clone();
    std::thread::Builder::new()
        .name("vr-team-data".into())
        .spawn(move || {
            let outcome = run(&dir, || {
                procscan::scan(Path::new("/proc"), fsx::euid(), procscan::DEADLINE)
            });
            let _ = tx.send(outcome);
        })
        .ok()?;
    Some(Pending { state, rx })
}

/// Shows the notice of a [`start`] that has answered, once; true when a notice was added.
pub fn tick(app: &mut App) -> bool {
    let Some(p) = app.team_data.as_ref() else {
        return false;
    };
    let outcome = match p.rx.try_recv() {
        Ok(o) => o,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => {
            app.team_data = None;
            return false;
        }
    };
    let Some(p) = app.team_data.take() else {
        return false;
    };
    notify(app, &p.state, &outcome)
}

/// The notice of `outcome`: what was removed, or why it is tried again next start. Nothing for
/// [`Outcome::Nothing`] and [`Outcome::Kept`] (logged only). True when a notice was added.
pub fn notify(app: &mut App, state: &Path, outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Nothing => false,
        Outcome::Kept(why) => {
            tracing::info!("old team data kept for a later start: {why}");
            false
        }
        Outcome::Removed(names) => {
            let list: Vec<String> = names
                .iter()
                .map(|n| state.join(n).display().to_string())
                .collect();
            let text = app.tf("team_data.removed", &[("paths", &list.join(", "))]);
            app.info(text);
            true
        }
        Outcome::Failed(why) => {
            let text = app.tf("team_data.failed", &[("error", why)]);
            app.warn(text);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::{Child, Command, Stdio};

    fn state() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let state = d.path().join("vr-ide");
        std::fs::create_dir(&state).unwrap();
        (d, state)
    }

    /// A complete scan in which no process uses anything.
    fn unused() -> InUse {
        InUse {
            complete: true,
            ..InUse::default()
        }
    }

    fn removed(names: &[&str]) -> Outcome {
        Outcome::Removed(names.iter().map(|n| n.to_string()).collect())
    }

    fn never_scanned() -> InUse {
        panic!("nothing to remove: /proc must not be read")
    }

    /// The real /proc read with the host's own unreadable processes set aside (a hidden
    /// foreign process makes a scan incomplete, which would keep the folders for that reason
    /// alone): the subject is the child the test started, which must have been read.
    fn real_scan_of(pid: u32) -> InUse {
        let deadline = std::time::Duration::from_secs(30);
        let mut seen = procscan::scan(Path::new("/proc"), fsx::euid(), deadline);
        let mine = format!("/proc/{pid}/");
        assert!(
            !seen.unread.iter().any(|u| u.contains(&mine)),
            "the child was not read: {:?}",
            seen.unread
        );
        seen.complete = true;
        seen
    }

    fn kept_in_use(outcome: Outcome) {
        let Outcome::Kept(why) = outcome else {
            panic!("a folder in use must be kept: {outcome:?}");
        };
        assert!(why.contains("in use"), "{why}");
    }

    /// The layout older versions left: snapshots (read-only), runs, monitor and work clone.
    fn old_data(state: &Path) {
        let snap = state.join("team/snap/0123abcd/skills");
        std::fs::create_dir_all(&snap).unwrap();
        std::fs::write(snap.join("SKILL.md"), "x").unwrap();
        std::fs::set_permissions(&snap, std::fs::Permissions::from_mode(0o500)).unwrap();
        std::fs::create_dir_all(state.join("team/runs")).unwrap();
        std::fs::write(state.join("team/runs/r1"), "0123abcd\n").unwrap();
        std::fs::create_dir_all(state.join("team/monitor")).unwrap();
        std::fs::write(state.join("team/monitor/monitor.json"), "{}").unwrap();
        std::fs::create_dir_all(state.join("team/work/.git")).unwrap();
        std::fs::create_dir_all(state.join("team/src")).unwrap();
        std::fs::create_dir_all(state.join("ai-run-log")).unwrap();
        std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();
    }

    fn all_kept(state: &Path) {
        assert!(state.join("team/snap/0123abcd/skills/SKILL.md").is_file());
        assert!(state.join("team/runs/r1").is_file());
        assert!(state.join("ai-run-log/events.jsonl").is_file());
    }

    /// A child process killed and reaped when the test ends, also on a failed assertion.
    struct Live(Child);

    impl Drop for Live {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn removes_exactly_the_team_folders_and_keeps_accounts_and_siblings() {
        let (_d, state) = state();
        old_data(&state);
        std::fs::create_dir_all(state.join("accounts/work")).unwrap();
        std::fs::write(state.join("accounts/work/.credentials.json"), "{}").unwrap();
        std::fs::write(state.join("ai-accounts"), "work\n").unwrap();
        std::fs::write(state.join("team-notes"), "mine").unwrap();
        std::fs::create_dir(state.join("ai-usage")).unwrap();

        assert_eq!(run(&state, unused), removed(&["team", "ai-run-log"]));
        assert!(!state.join("team").exists());
        assert!(!state.join("ai-run-log").exists());
        assert!(state.join("accounts/work/.credentials.json").is_file());
        assert!(state.join("ai-accounts").is_file());
        assert!(state.join("team-notes").is_file());
        assert!(state.join("ai-usage").is_dir());
    }

    /// review F2: an older window still running writes the folders again after a removal;
    /// the next start removes that too, and no mark ever stops it.
    #[test]
    fn every_start_removes_what_an_older_window_wrote_again() {
        let (_d, state) = state();
        old_data(&state);
        assert!(matches!(run(&state, unused), Outcome::Removed(_)));
        std::fs::create_dir_all(state.join("team/monitor")).unwrap();
        std::fs::write(state.join("team/monitor/monitor.json"), "{}").unwrap();
        std::fs::create_dir(state.join("ai-run-log")).unwrap();
        std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();

        assert_eq!(run(&state, unused), removed(&["team", "ai-run-log"]));
        assert!(!state.join("team").exists());
        assert!(!state.join("ai-run-log").exists());
        let left: Vec<OsString> = std::fs::read_dir(&state)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "no mark file: {left:?}");
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
    }

    #[test]
    fn a_fresh_state_folder_removes_nothing_and_never_reads_proc() {
        let (_d, state) = state();
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
    }

    #[test]
    fn the_mark_of_an_earlier_build_is_dropped_silently() {
        let (_d, state) = state();
        std::fs::write(state.join(OLD_MARKER), "").unwrap();
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
        assert!(!state.join(OLD_MARKER).exists());
    }

    /// review F1: an older vr-ide launching a snapshot holds the team lock shared; nothing is
    /// removed, /proc is not read, and a later start finishes once the lock is free.
    #[test]
    fn a_held_team_lock_keeps_everything_for_a_later_start() {
        let (_d, state) = state();
        old_data(&state);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(state.join("team").join(LOCK_NAME))
            .unwrap();
        rustix::fs::flock(&held, FlockOperation::NonBlockingLockShared).unwrap();

        let Outcome::Kept(why) = run(&state, never_scanned) else {
            panic!("a held lock must keep the folders");
        };
        assert!(why.contains(LOCK_NAME), "{why}");
        all_kept(&state);

        drop(held);
        assert_eq!(run(&state, unused), removed(&["team", "ai-run-log"]));
    }

    /// review F1: a running claude of an older window uses its snapshot (open or mapped files,
    /// cwd, a `--plugin-dir` argument), or a run writes the run log: nothing is removed.
    #[test]
    fn a_folder_in_use_keeps_everything() {
        let (_d, state) = state();
        old_data(&state);
        let snap = state.join("team/snap/0123abcd");
        let uses = [
            InUse {
                complete: true,
                paths: vec![snap.join("skills/SKILL.md")],
                ..InUse::default()
            },
            InUse {
                complete: true,
                arg_paths: vec![snap.clone()],
                ..InUse::default()
            },
            InUse {
                complete: true,
                cmdlines: vec![vec![
                    OsString::from("claude"),
                    OsString::from(format!("--plugin-dir={}", snap.display())),
                ]],
                ..InUse::default()
            },
            InUse {
                complete: true,
                paths: vec![state.join("ai-run-log/events.jsonl")],
                ..InUse::default()
            },
        ];
        for seen in uses {
            let Outcome::Kept(why) = run(&state, || seen.clone()) else {
                panic!("in use, must be kept: {seen:?}");
            };
            assert!(why.contains("in use"), "{why}");
            all_kept(&state);
        }
    }

    #[test]
    fn an_incomplete_scan_keeps_everything() {
        let (_d, state) = state();
        old_data(&state);
        let seen = InUse {
            unread: vec!["no answer within 2s".into()],
            ..InUse::default()
        };
        let Outcome::Kept(why) = run(&state, || seen) else {
            panic!("an incomplete scan must keep the folders");
        };
        assert!(why.contains("incomplete"), "{why}");
        all_kept(&state);
    }

    /// The scan sees this process's own fd of the lock it holds; that is no use by another.
    #[test]
    fn its_own_lock_is_not_a_use() {
        let (_d, state) = state();
        old_data(&state);
        let lock = state.join("team").join(LOCK_NAME);
        let seen = move || InUse {
            complete: true,
            paths: vec![lock.canonicalize().unwrap()],
            ..InUse::default()
        };
        assert_eq!(run(&state, seen), removed(&["team", "ai-run-log"]));
    }

    /// review F1, with the real /proc: a live process working inside a snapshot keeps it.
    #[test]
    fn a_live_process_working_in_a_snapshot_keeps_everything() {
        let (_d, state) = state();
        old_data(&state);
        let child = Command::new("sleep")
            .arg("60")
            .current_dir(state.join("team/snap/0123abcd"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let live = Live(child);
        kept_in_use(run(&state, || real_scan_of(pid)));
        all_kept(&state);
        drop(live);
        assert!(matches!(run(&state, unused), Outcome::Removed(_)));
    }

    /// review F1, with the real /proc: a live process naming a snapshot as `--plugin-dir`.
    #[test]
    fn a_live_process_started_with_a_snapshot_keeps_everything() {
        let (_d, state) = state();
        old_data(&state);
        let snap = state.join("team/snap/0123abcd");
        // The shell itself waits (a builtin read on a pipe, no child of its own), so killing
        // it leaves nothing running.
        let child = Command::new("sh")
            .arg("-c")
            .arg("read x")
            .arg("sh")
            .arg(format!("--plugin-dir={}", snap.display()))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let live = Live(child);
        kept_in_use(run(&state, || real_scan_of(pid)));
        all_kept(&state);
        drop(live);
    }

    /// review F5: another window starting at the same time removed a folder first; that
    /// counts as removed by it, not as a failure here.
    #[test]
    fn a_folder_another_window_removed_meanwhile_is_no_failure() {
        let (_d, state) = state();
        old_data(&state);
        let other = state.join("ai-run-log");
        let seen = move || {
            std::fs::remove_dir_all(&other).unwrap();
            unused()
        };
        assert_eq!(run(&state, seen), removed(&["team"]));
        assert!(!state.join("ai-run-log").exists());
    }

    /// review R1-1: an older window starts a tab while the removal empties the folder: it makes
    /// a new `team` with its own lock and snapshot, which survives; the moved-aside one goes.
    #[test]
    fn a_window_starting_a_tab_during_the_removal_keeps_its_new_folder() {
        let (_d, state) = state();
        old_data(&state);
        let held = std::cell::RefCell::new(None);
        let writer = || {
            assert_eq!(
                aside_names(&state).unwrap().len(),
                2,
                "both folders are moved aside before anything is emptied"
            );
            let snap = state.join("team/snap/fedcba98/skills");
            std::fs::create_dir_all(&snap).unwrap();
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(state.join("team").join(LOCK_NAME))
                .unwrap();
            rustix::fs::flock(&lock, FlockOperation::NonBlockingLockShared).unwrap();
            *held.borrow_mut() = Some(lock);
            std::fs::write(snap.join("SKILL.md"), "new").unwrap();
            std::fs::create_dir(state.join("ai-run-log")).unwrap();
            std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();
        };

        assert_eq!(
            run_with(&state, unused, writer),
            removed(&["team", "ai-run-log"])
        );
        assert_eq!(
            std::fs::read_to_string(state.join("team/snap/fedcba98/skills/SKILL.md")).unwrap(),
            "new"
        );
        assert!(state.join("team").join(LOCK_NAME).is_file());
        assert!(state.join("ai-run-log/events.jsonl").is_file());
        assert!(!state.join("team/runs").exists(), "the old content is gone");
        assert_eq!(aside_names(&state).unwrap(), Vec::<String>::new());
        drop(held);
    }

    /// A quit between the move aside and the end of the drain leaves an aside folder; the next
    /// start removes it, and only names of that exact form.
    #[test]
    fn an_aside_folder_a_quit_left_is_removed_at_the_next_start() {
        let (_d, state) = state();
        std::fs::create_dir_all(state.join("team.removing-41-00ff/snap/x")).unwrap();
        std::fs::write(state.join("team.removing-41-00ff/snap/x/f"), "x").unwrap();
        std::fs::create_dir(state.join("ai-run-log.removing-41-0a")).unwrap();
        std::fs::create_dir(state.join("team.removing")).unwrap();
        std::fs::create_dir(state.join("teamwork.removing-1-1")).unwrap();

        assert_eq!(
            run(&state, unused),
            removed(&["ai-run-log.removing-41-0a", "team.removing-41-00ff"])
        );
        assert!(!state.join("team.removing-41-00ff").exists());
        assert!(!state.join("ai-run-log.removing-41-0a").exists());
        assert!(state.join("team.removing").is_dir());
        assert!(state.join("teamwork.removing-1-1").is_dir());
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
    }

    #[test]
    fn an_aside_folder_in_use_is_kept() {
        let (_d, state) = state();
        let aside = state.join("team.removing-41-00ff");
        std::fs::create_dir_all(aside.join("snap/x")).unwrap();
        let seen = InUse {
            complete: true,
            paths: vec![aside.join("snap/x")],
            ..InUse::default()
        };
        kept_in_use(run(&state, || seen));
        assert!(aside.join("snap/x").is_dir());
    }

    #[test]
    fn a_linked_aside_folder_is_refused() {
        let (d, state) = state();
        let elsewhere = d.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep"), "x").unwrap();
        symlink(&elsewhere, state.join("team.removing-41-00ff")).unwrap();
        let Outcome::Failed(why) = run(&state, never_scanned) else {
            panic!("a linked aside folder must be refused");
        };
        assert!(why.contains("link"), "{why}");
        assert!(elsewhere.join("keep").is_file());
    }

    #[test]
    fn never_follows_a_linked_team_folder_and_tries_again_next_start() {
        let (d, state) = state();
        let elsewhere = d.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep"), "x").unwrap();
        symlink(&elsewhere, state.join("team")).unwrap();
        std::fs::create_dir(state.join("ai-run-log")).unwrap();

        let Outcome::Failed(why) = run(&state, unused) else {
            panic!("a linked folder must be refused");
        };
        assert!(why.contains("link"), "{why}");
        assert!(elsewhere.join("keep").is_file(), "the link's target stays");
        assert!(
            std::fs::symlink_metadata(state.join("team"))
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link stays"
        );

        // The next start, once the link is gone, has nothing left to do.
        std::fs::remove_file(state.join("team")).unwrap();
        assert_eq!(run(&state, never_scanned), Outcome::Nothing);
        assert!(elsewhere.join("keep").is_file());
    }

    #[test]
    fn never_follows_a_link_inside_the_team_folder() {
        let (d, state) = state();
        let elsewhere = d.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep"), "x").unwrap();
        std::fs::create_dir_all(state.join("team/snap")).unwrap();
        symlink(&elsewhere, state.join("team/snap/link")).unwrap();

        assert_eq!(run(&state, unused), removed(&["team"]));
        assert!(elsewhere.join("keep").is_file());
    }

    #[test]
    fn a_linked_lock_file_is_refused() {
        let (d, state) = state();
        old_data(&state);
        let elsewhere = d.path().join("elsewhere");
        std::fs::write(&elsewhere, "x").unwrap();
        symlink(&elsewhere, state.join("team").join(LOCK_NAME)).unwrap();
        assert!(matches!(run(&state, never_scanned), Outcome::Failed(_)));
        all_kept(&state);
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "x");
    }

    #[test]
    fn refuses_a_linked_state_folder() {
        let (d, state) = state();
        old_data(&state);
        let link = d.path().join("state-link");
        symlink(&state, &link).unwrap();
        assert!(matches!(run(&link, never_scanned), Outcome::Failed(_)));
        all_kept(&state);
    }

    #[test]
    fn a_linked_state_folder_without_old_data_is_silent() {
        let (d, state) = state();
        let link = d.path().join("state-link");
        symlink(&state, &link).unwrap();
        assert_eq!(run(&link, never_scanned), Outcome::Nothing);
    }

    #[test]
    fn no_state_folder_is_nothing_to_do() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            run(&d.path().join("missing"), never_scanned),
            Outcome::Nothing
        );
        assert!(!d.path().join("missing").exists());
    }

    /// The answer of the start thread becomes one notice, only when something was removed or
    /// failed; a kept or empty answer shows nothing.
    #[test]
    fn the_notice_comes_once_and_only_for_a_removal_or_a_failure() {
        let d = tempfile::tempdir().unwrap();
        let (mut app, _) = crate::app_tests::test_app(d.path());
        let pending = |o: Outcome| {
            let (tx, rx) = mpsc::sync_channel(1);
            tx.send(o).unwrap();
            Pending {
                state: PathBuf::from("/s"),
                rx,
            }
        };
        let before = app.notices.len();
        for quiet in [Outcome::Nothing, Outcome::Kept("in use".into())] {
            app.team_data = Some(pending(quiet));
            assert!(!tick(&mut app));
            assert!(app.team_data.is_none());
        }
        assert_eq!(app.notices.len(), before);

        app.team_data = Some(pending(removed(&["team"])));
        assert!(tick(&mut app));
        assert!(!tick(&mut app), "once");
        assert_eq!(app.notices.len(), before + 1);
        assert!(
            app.notices.iter().any(|n| n.text.contains("/s/team")),
            "the removed path is named"
        );

        // A thread still running shows nothing yet.
        let (_tx, rx) = mpsc::sync_channel(1);
        app.team_data = Some(Pending {
            state: PathBuf::from("/s"),
            rx,
        });
        assert!(!tick(&mut app));
        assert!(app.team_data.is_some());
    }
}
