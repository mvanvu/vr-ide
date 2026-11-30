//! The one-time move of the legacy team state folder ([`LEGACY_STATE_DIR`]) to the plugin's
//! folder ([`STATE_DIR`], D120), made by code before a team leader starts (P4-3, AC-T6).
//!
//! - Nothing moves while a team run of the repo is active (the caller's sessions, or another
//!   process holding the legacy folder's orchestrator lock), or when [`STATE_DIR`] already
//!   exists (one notice; the folders are never merged).
//! - Files git tracks: `git mv` and one commit through vr-git-write that names only the moved
//!   paths ([`MESSAGE`]); other staged or unstaged changes stay as they were.
//! - A folder git does not track (or no git at all): one rename that never replaces anything.
//! - A legacy folder that is a symlink is never followed or moved.
//! - Only a [`LocalPath`]: a server folder cannot be handed in.

use std::path::{Path, PathBuf};

use rustix::fs::{CWD, FlockOperation, Mode, OFlags, RenameFlags};
use vr_core::place::LocalPath;
use vr_git_write::{GitWriter, Oid, Options};

use super::{LEGACY_STATE_DIR, STATE_DIR};

/// The message of the migration commit.
pub const MESSAGE: &str = "Move team state to .ai-dev-team";

/// What one migration attempt did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No legacy folder: nothing to do.
    Nothing,
    /// Tracked: moved with `git mv` and committed as this commit.
    Committed(Oid),
    /// Not tracked by git: renamed.
    Renamed,
    /// Both folders exist: nothing moved.
    Both,
    /// A team run of the repo is active: nothing moved; the next start tries again.
    RunActive,
    /// Not moved (a symlink, not a directory, git refused or failed): why.
    NotMoved(String),
}

impl Outcome {
    /// The one notice of this outcome, `(warn, text)`; `None` when there is nothing to say.
    pub fn notice(&self) -> Option<(bool, String)> {
        let (old, new) = (LEGACY_STATE_DIR, STATE_DIR);
        Some(match self {
            Outcome::Nothing => return None,
            Outcome::Committed(oid) => (
                false,
                format!(
                    "AI team: the team state folder {old}/ moved to {new}/ (commit {})",
                    &oid.as_str()[..oid.as_str().len().min(12)]
                ),
            ),
            Outcome::Renamed => (
                false,
                format!("AI team: the team state folder {old}/ was renamed to {new}/"),
            ),
            Outcome::Both => (
                true,
                format!(
                    "AI team: both {old}/ and {new}/ exist; nothing was moved. The team uses \
                     {new}/; move what you need from {old}/ and remove it"
                ),
            ),
            Outcome::RunActive => (
                true,
                format!(
                    "AI team: {old}/ is not moved to {new}/ while a team run of this folder is \
                     active; a team start with no run active moves it"
                ),
            ),
            Outcome::NotMoved(why) => (
                true,
                format!("AI team: {old}/ was not moved to {new}/ ({why})"),
            ),
        })
    }
}

/// Moves `repo`'s legacy state folder to [`STATE_DIR`] when it has one, [`STATE_DIR`] does not
/// exist and no run is active (`run_active`, or the legacy orchestrator lock is held). Git
/// writes use `opts`.
pub fn migrate(repo: &LocalPath, run_active: bool, opts: Options) -> Outcome {
    let repo = repo.as_path();
    let legacy = repo.join(LEGACY_STATE_DIR);
    match std::fs::symlink_metadata(&legacy) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Outcome::Nothing,
        Err(e) => return Outcome::NotMoved(e.to_string()),
        Ok(m) if m.file_type().is_symlink() => {
            return Outcome::NotMoved("it is a symlink; it is never followed".into());
        }
        Ok(m) if !m.is_dir() => return Outcome::NotMoved("it is not a directory".into()),
        Ok(_) => {}
    }
    match std::fs::symlink_metadata(repo.join(STATE_DIR)) {
        Ok(_) => return Outcome::Both,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Outcome::NotMoved(e.to_string()),
    }
    if run_active || legacy_lock_held(repo) {
        return Outcome::RunActive;
    }
    let Some(top) = git_top(repo) else {
        return rename(repo);
    };
    let Ok(inner) = repo.strip_prefix(&top) else {
        return Outcome::NotMoved("the git work tree is not above the folder".into());
    };
    let (from, to) = (inner.join(LEGACY_STATE_DIR), inner.join(STATE_DIR));
    let writer = match GitWriter::open(&top, opts) {
        Ok(w) => w,
        Err(e) => return Outcome::NotMoved(e.to_string()),
    };
    match writer.tracked_files(&from) {
        Ok(files) if files.is_empty() => rename(repo),
        Ok(_) => match writer.move_dir(&from, &to, MESSAGE) {
            Ok(oid) => Outcome::Committed(oid),
            Err(e) => Outcome::NotMoved(e.to_string()),
        },
        Err(e) => Outcome::NotMoved(e.to_string()),
    }
}

/// The nearest folder at or above `repo` that holds a `.git` entry (directory or file).
fn git_top(repo: &Path) -> Option<PathBuf> {
    repo.ancestors()
        .find(|d| std::fs::symlink_metadata(d.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// The untracked case: one rename that fails instead of replacing a folder made meanwhile.
fn rename(repo: &Path) -> Outcome {
    match rustix::fs::renameat_with(
        CWD,
        repo.join(LEGACY_STATE_DIR),
        CWD,
        repo.join(STATE_DIR),
        RenameFlags::NOREPLACE,
    ) {
        Ok(()) => Outcome::Renamed,
        Err(e) => Outcome::NotMoved(std::io::Error::from(e).to_string()),
    }
}

/// Whether another orchestrator (an older vr-ide) holds the legacy folder's
/// `orchestrator.lock`. Neither the folder nor the lock file is followed when it is a link;
/// nothing is created.
pub fn legacy_lock_held(repo: &Path) -> bool {
    let Ok(dir) = rustix::fs::open(
        repo.join(LEGACY_STATE_DIR),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(fd) = rustix::fs::openat(
        &dir,
        "orchestrator.lock",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    ) else {
        return false;
    };
    match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {
            let _ = rustix::fs::flock(&fd, FlockOperation::Unlock);
            false
        }
        Err(_) => true,
    }
}

#[cfg(test)]
#[path = "migrate_tests.rs"]
mod tests;
