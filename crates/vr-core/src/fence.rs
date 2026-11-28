//! Process-wide fence that keeps a remote window's paths off the local disk (SEC-R8).
//!
//! One window is one process. When the window turns remote, vr-ide calls `arm` with its own
//! config, state and cache directories; from then on each local I/O entry point of the lower
//! crates calls `check` first and gets an error for a relative path, a path with a `..`
//! component, or a path outside every allowed directory. The process cwd is local, so a
//! relative path would land on the local disk, and `..` would walk out of the lexical prefix
//! test. Unarmed, `check` is one atomic load.
//!
//! The check is lexical. Writes and watches check the resolved path too (`Document` saves
//! the symlink target, `Watcher` its canonical path), so a symlink beneath an allowed
//! directory cannot carry them out of it. Reads (`Document::open` / `reload`, `DiskStamp::of`,
//! the own-path test of Save As) check only the path given: a symlink that the user put in
//! vr-ide's own config or state directory is followed for reading. The allowed directories
//! are vr-ide's local state, not server paths, so no remote input can place such a link.
//!
//! Arming policy: the fence is process-global and a crate's unit tests run as threads of one
//! process, so it is armed only in production and in dedicated integration-test binaries
//! (`tests/fence.rs`), never in unit tests.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The message of every refusal.
pub const VIOLATION: &str = "remote path used on the local disk";

static ARMED: AtomicBool = AtomicBool::new(false);
static TRAP: AtomicBool = AtomicBool::new(false);
static ALLOWED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// Turns the fence on with the directories that stay usable (vr-ide's own local state).
/// Calling it again replaces the set. An allowed entry that is relative or has a `..`
/// component is dropped, so a bad entry narrows the set instead of widening it. Each entry's
/// canonical form is allowed too, because resolved paths are checked (a `HOME` reached
/// through a symlink would otherwise refuse vr-ide's own watched config).
pub fn arm(allowed: Vec<PathBuf>) {
    let mut allowed: Vec<PathBuf> = allowed
        .into_iter()
        .filter(|d| is_plain_absolute(d))
        .collect();
    let canonical: Vec<PathBuf> = allowed
        .iter()
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .filter(|c| !allowed.contains(c))
        .collect();
    allowed.extend(canonical);
    *write() = allowed;
    // After the set is in place, so a check that sees the fence armed sees the set too.
    ARMED.store(true, Ordering::Release);
}

pub fn disarm() {
    ARMED.store(false, Ordering::Release);
    write().clear();
}

pub fn armed() -> bool {
    ARMED.load(Ordering::Acquire)
}

/// Guard test binaries: a refused path panics instead of returning an error, so a violation
/// that a caller swallows still fails the test.
pub fn set_trap(on: bool) {
    TRAP.store(on, Ordering::Release);
}

/// `Ok` when the fence is off or `path` is beneath an allowed directory; otherwise
/// `Err(Unsupported, VIOLATION)` (or a panic in trap mode). Lexical only: nothing on disk is
/// read, so the check itself never touches a fenced path.
pub fn check(path: &Path) -> io::Result<()> {
    if !ARMED.load(Ordering::Acquire) {
        return Ok(());
    }
    if permitted(path, &read()) {
        return Ok(());
    }
    refuse(path)
}

fn refuse(path: &Path) -> io::Result<()> {
    // Debug formatting escapes control characters, so a server-chosen name cannot forge log lines.
    tracing::warn!(path = ?path, "fence refused a local path in a remote window");
    if TRAP.load(Ordering::Acquire) {
        panic!("fence violation: {VIOLATION}: {path:?}");
    }
    Err(io::Error::new(io::ErrorKind::Unsupported, VIOLATION))
}

/// `path` is absolute, has no `..` and lies beneath one of `allowed` (component-wise, so
/// `/a/bc` is not beneath `/a/b`).
pub(crate) fn permitted(path: &Path, allowed: &[PathBuf]) -> bool {
    is_plain_absolute(path) && allowed.iter().any(|d| path.starts_with(d))
}

fn is_plain_absolute(p: &Path) -> bool {
    p.is_absolute() && !p.components().any(|c| c == Component::ParentDir)
}

fn read() -> RwLockReadGuard<'static, Vec<PathBuf>> {
    // The set is replaced whole, so a panic elsewhere cannot leave it half written.
    ALLOWED.read().unwrap_or_else(|e| e.into_inner())
}

fn write() -> RwLockWriteGuard<'static, Vec<PathBuf>> {
    ALLOWED.write().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    //! Pure checks of the decision only: unit tests share one process, so they never arm the
    //! fence (see `tests/fence.rs` for the armed behaviour).
    use super::*;

    fn allowed() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/home/u/.config/vr-ide"),
            PathBuf::from("/home/u/.local/state/vr-ide"),
        ]
    }

    #[test]
    fn beneath_an_allowed_dir_is_permitted() {
        let a = allowed();
        assert!(permitted(Path::new("/home/u/.config/vr-ide"), &a));
        assert!(permitted(
            Path::new("/home/u/.config/vr-ide/config.toml"),
            &a
        ));
        assert!(permitted(Path::new("/home/u/.local/state/vr-ide/a/b"), &a));
        assert!(permitted(Path::new("/home/u/.config/vr-ide/./x"), &a));
    }

    #[test]
    fn outside_every_allowed_dir_is_refused() {
        let a = allowed();
        assert!(!permitted(Path::new("/home/u/project/main.rs"), &a));
        assert!(!permitted(Path::new("/home/u/.config/vr-ide-evil/x"), &a));
        assert!(!permitted(Path::new("/home/u/.config"), &a));
        assert!(!permitted(Path::new("/"), &a));
        assert!(!permitted(Path::new("/x"), &[]));
    }

    #[test]
    fn relative_and_parent_paths_are_refused() {
        let a = allowed();
        assert!(!permitted(Path::new(""), &a));
        assert!(!permitted(Path::new("config.toml"), &a));
        assert!(!permitted(Path::new("./home/u/.config/vr-ide/x"), &a));
        assert!(!permitted(Path::new("home/u/.config/vr-ide/x"), &a));
        assert!(!permitted(
            Path::new("/home/u/.config/vr-ide/../../project/x"),
            &a
        ));
        assert!(!permitted(Path::new("/home/u/.config/vr-ide/.."), &a));
    }

    #[test]
    fn unarmed_check_passes_everything() {
        // Never armed in unit tests, so this is the state every other unit test runs in.
        assert!(!armed());
        assert!(check(Path::new("relative")).is_ok());
        assert!(check(Path::new("/a/../b")).is_ok());
    }
}
