//! The ai-dev-team data older vr-ide versions kept in vr-ide's own state folder, removed once
//! (D-WS2-47): the AI team is the ai-dev-team Claude plugin's own work now, so nothing reads it.
//!
//! - **What.** Exactly the folders of [`REMOVED`] directly in the state folder: `team` (the
//!   plugin's source clone and snapshots, the team run records, the orchestrator's run folder
//!   and heavy-run logs, the monitor stores, overrides, proposals and work clone) and
//!   `ai-run-log` (the account and switch record of the team's run report). Nothing else: the
//!   accounts folder, every other file and anything outside the state folder stay.
//! - **How.** Never through a link: a state folder or a listed name that is a link (or not a
//!   folder) is refused and left as it is. A folder is emptied by the Disk Cleanup drainer
//!   ([`fsx::drain`]): no recursion, no link followed, never another file system or mount, only
//!   entries of this user.
//! - **Once.** When every listed folder is gone, [`MARKER`] is written in the state folder and
//!   later starts do nothing. A refusal or failure writes no marker: the start shows a notice
//!   and the next start tries again.

use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use crate::app::App;
use crate::cleanup::fsx;
use crate::cleanup::throttle::Unpaced;

/// The folders directly in the state folder that held only ai-dev-team data.
pub const REMOVED: [&str; 2] = ["team", "ai-run-log"];

/// Written in the state folder once every folder of [`REMOVED`] is gone.
pub const MARKER: &str = "team-data-removed";

/// What [`run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// An earlier start finished it, or there is no state folder yet.
    Done,
    /// Finished now: the folders that were there and are removed (empty: none was there).
    Removed(Vec<&'static str>),
    /// Something stayed; no marker, so the next start tries again.
    Failed(String),
}

/// Removes the folders of [`REMOVED`] from `state` once (see the module docs).
pub fn run(state: &Path) -> Outcome {
    match std::fs::symlink_metadata(state) {
        Ok(m) if m.file_type().is_dir() => {}
        Ok(_) => {
            return Outcome::Failed(format!(
                "{} is not a folder (not followed)",
                state.display()
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Outcome::Done,
        Err(e) => return Outcome::Failed(format!("{}: {e}", state.display())),
    }
    if std::fs::symlink_metadata(state.join(MARKER)).is_ok() {
        return Outcome::Done;
    }
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    for name in REMOVED {
        let path = state.join(name);
        let m = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                failed.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        if m.file_type().is_symlink() {
            failed.push(format!("{} is a link (not followed)", path.display()));
            continue;
        }
        if !m.file_type().is_dir() {
            failed.push(format!("{} is not a folder", path.display()));
            continue;
        }
        if m.uid() != fsx::euid() {
            failed.push(format!("{} belongs to another user", path.display()));
            continue;
        }
        match fsx::drain(&path, m.dev(), m.ino(), &mut Unpaced) {
            fsx::Drained::Done { .. } => removed.push(name),
            fsx::Drained::Stopped { .. } => failed.push(format!("{}: stopped", path.display())),
            fsx::Drained::Failed { why, .. } => failed.push(format!("{}: {why}", path.display())),
        }
    }
    if !failed.is_empty() {
        return Outcome::Failed(failed.join("; "));
    }
    if let Err(e) = write_marker(state) {
        return Outcome::Failed(format!("{}: {e}", state.join(MARKER).display()));
    }
    Outcome::Removed(removed)
}

/// A new, empty marker file of this user, never written through a link.
fn write_marker(state: &Path) -> io::Result<()> {
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(state.join(MARKER));
    match made {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// The one start notice of `outcome`: what was removed, or why it is tried again next start.
pub fn notify(app: &mut App, state: &Path, outcome: &Outcome) {
    match outcome {
        Outcome::Done => {}
        Outcome::Removed(names) if names.is_empty() => {}
        Outcome::Removed(names) => {
            let list: Vec<String> = names
                .iter()
                .map(|n| state.join(n).display().to_string())
                .collect();
            let text = app.tf("team_data.removed", &[("paths", &list.join(", "))]);
            app.info(text);
        }
        Outcome::Failed(why) => {
            let text = app.tf("team_data.failed", &[("error", why)]);
            app.warn(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn state() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let state = d.path().join("vr-ide");
        std::fs::create_dir(&state).unwrap();
        (d, state)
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

    #[test]
    fn removes_exactly_the_team_folders_and_keeps_accounts_and_siblings() {
        let (_d, state) = state();
        old_data(&state);
        std::fs::create_dir_all(state.join("accounts/work")).unwrap();
        std::fs::write(state.join("accounts/work/.credentials.json"), "{}").unwrap();
        std::fs::write(state.join("ai-accounts"), "work\n").unwrap();
        std::fs::write(state.join("team-notes"), "mine").unwrap();
        std::fs::create_dir(state.join("ai-usage")).unwrap();

        assert_eq!(run(&state), Outcome::Removed(vec!["team", "ai-run-log"]));
        assert!(!state.join("team").exists());
        assert!(!state.join("ai-run-log").exists());
        assert!(state.join("accounts/work/.credentials.json").is_file());
        assert!(state.join("ai-accounts").is_file());
        assert!(state.join("team-notes").is_file());
        assert!(state.join("ai-usage").is_dir());
        assert!(state.join(MARKER).is_file());
    }

    #[test]
    fn runs_once() {
        let (_d, state) = state();
        old_data(&state);
        assert!(matches!(run(&state), Outcome::Removed(_)));
        // A folder of the same name made after the removal is someone else's now.
        std::fs::create_dir(state.join("team")).unwrap();
        std::fs::write(state.join("team/later"), "kept").unwrap();
        assert_eq!(run(&state), Outcome::Done);
        assert!(state.join("team/later").is_file());
    }

    #[test]
    fn a_fresh_state_folder_removes_nothing_and_is_marked() {
        let (_d, state) = state();
        assert_eq!(run(&state), Outcome::Removed(vec![]));
        assert!(state.join(MARKER).is_file());
        assert_eq!(run(&state), Outcome::Done);
    }

    #[test]
    fn never_follows_a_linked_team_folder_and_tries_again_next_start() {
        let (d, state) = state();
        let elsewhere = d.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep"), "x").unwrap();
        symlink(&elsewhere, state.join("team")).unwrap();
        std::fs::create_dir(state.join("ai-run-log")).unwrap();

        let Outcome::Failed(why) = run(&state) else {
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
        assert!(
            !state.join(MARKER).exists(),
            "no marker: retried next start"
        );

        // The next start, once the link is gone, finishes the job.
        std::fs::remove_file(state.join("team")).unwrap();
        assert_eq!(run(&state), Outcome::Removed(vec![]));
        assert!(state.join(MARKER).is_file());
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

        assert_eq!(run(&state), Outcome::Removed(vec!["team"]));
        assert!(elsewhere.join("keep").is_file());
    }

    #[test]
    fn refuses_a_linked_state_folder() {
        let (d, state) = state();
        old_data(&state);
        let link = d.path().join("state-link");
        symlink(&state, &link).unwrap();
        assert!(matches!(run(&link), Outcome::Failed(_)));
        assert!(state.join("team/runs/r1").is_file());
        assert!(!state.join(MARKER).exists());
    }

    #[test]
    fn no_state_folder_is_nothing_to_do() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(run(&d.path().join("missing")), Outcome::Done);
        assert!(!d.path().join("missing").exists());
    }
}
