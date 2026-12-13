//! The recent remote list (R28): hosts and server folders of earlier SSH workspaces, a 0600
//! file of its own, never mixed into the local recent files or workspaces (AC-R20, SEC-R27).
//!
//! `<state dir>/remote-recent`, one entry per line, most recent first:
//! `<target>\t<server folder>[\t<server folder>…]`. The target is checked by the one target
//! validator ([`super::Target::parse`]) and the folders must be absolute, one-line and free of
//! control and direction characters, both when written and when read back: another program of
//! the same user may have written the file, and a file that others could have written is
//! ignored. The file names hosts and server paths, so it is
//! private (0600 in a 0700 folder) and replaced atomically. Every change reads, changes and
//! writes the list under its own `remote-recent.lock` ([`with_lock`]), so two
//! windows changing it at the same moment both keep their change.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, OFlags};
use rustix::io::Errno;

use super::Target;
use crate::recovery::{create_private_dir, create_private_file};

/// Entries kept at most (plan: at most 20).
pub const MAX: usize = 20;
/// Folders of one entry at most; a longer workspace is not recorded.
pub const MAX_FOLDERS: usize = 32;
/// A larger file is not vr-ide's and is ignored; a list is cut to fit it.
const MAX_BYTES: u64 = 64 * 1024;
/// File name under the state dir.
pub const FILE: &str = "remote-recent";

/// One earlier SSH workspace: the validated target and its server folders, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// [`Target::as_str`] of a valid target.
    pub host: String,
    /// Absolute server paths, each once, at least one.
    pub folders: Vec<PathBuf>,
}

impl Entry {
    /// `None` when `host` is not a valid target, there is no folder or too many, or a folder
    /// cannot be stored on one line safely (see [`folder_ok`]). Repeated folders are kept once.
    pub fn new(host: &str, folders: Vec<PathBuf>) -> Option<Entry> {
        let target = Target::parse(host)?;
        let mut kept: Vec<PathBuf> = Vec::new();
        for f in folders {
            if !folder_ok(&f) {
                return None;
            }
            if !kept.contains(&f) {
                kept.push(f);
            }
        }
        if kept.is_empty() || kept.len() > MAX_FOLDERS {
            return None;
        }
        Some(Entry {
            host: target.as_str().to_string(),
            folders: kept,
        })
    }

    fn to_record(&self) -> String {
        let mut out = self.host.clone();
        for f in &self.folders {
            out.push('\t');
            // `folder_ok` made sure every folder is UTF-8.
            out.push_str(&f.to_string_lossy());
        }
        out
    }

    fn from_record(record: &str) -> Option<Entry> {
        let mut parts = record.split('\t');
        let host = parts.next()?;
        Entry::new(host, parts.map(PathBuf::from).collect())
    }
}

/// An absolute, UTF-8 path without `..`, control characters (tab and line breaks included) or
/// the direction and invisible characters the screen filter shows as `<U+XXXX>`.
fn folder_ok(p: &Path) -> bool {
    let Some(s) = p.to_str() else {
        return false;
    };
    p.is_absolute()
        && !p.components().any(|c| matches!(c, Component::ParentDir))
        && !s.chars().any(crate::ui::safe_text::is_unsafe_char)
        && !s.chars().any(char::is_control)
}

/// The valid entries of `path`, each once, at most [`MAX`]; empty when the file is missing, not
/// a regular file (a link is not followed), too large, not the user's own or writable by group
/// or others.
pub fn load(path: &Path) -> Vec<Entry> {
    let ok = std::fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_type().is_file()
            && m.len() <= MAX_BYTES
            && m.uid() == rustix::process::getuid().as_raw()
            && m.mode() & 0o022 == 0
    });
    if !ok {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut list: Vec<Entry> = Vec::new();
    for entry in text.lines().filter_map(Entry::from_record) {
        if list.len() >= MAX {
            break;
        }
        if !list.contains(&entry) {
            list.push(entry);
        }
    }
    list
}

/// Puts `entry` first in the list at `path` (the same host with the same folders goes from its
/// older place) and returns the new list. The list is read and written under its lock, so an
/// entry another window wrote meanwhile is kept. The new file is written beside the old one
/// and renamed over it, so a link at `path` is replaced, never written through.
pub fn record(path: &Path, entry: &Entry) -> io::Result<Vec<Entry>> {
    with_lock(path, LOCK_WAIT, || {
        let mut list = load(path);
        list.retain(|e| e != entry);
        list.insert(0, entry.clone());
        list.truncate(MAX);
        store(path, list)
    })
}

/// Takes every entry of `target` out of the list at `path` (Forget SSH target, AC-S7; the same
/// destination however it was written, [`Target::same_place`]) and returns the new list. Read
/// and written under the list's lock, as [`record`] does; the file is rewritten only when it
/// held such an entry. A list without one is left alone without taking the lock: an entry
/// written after that read comes after the forget.
pub fn remove_target(path: &Path, target: &Target) -> io::Result<Vec<Entry>> {
    let of_target = |e: &Entry| Target::parse(&e.host).is_some_and(|t| t.same_place(target));
    let seen = load(path);
    if !seen.iter().any(of_target) {
        return Ok(seen);
    }
    with_lock(path, LOCK_WAIT, || {
        let list = load(path);
        if !list.iter().any(of_target) {
            return Ok(list);
        }
        store(path, list.into_iter().filter(|e| !of_target(e)).collect())
    })
}

/// Writes `list` to `path` (cut to fit [`MAX_BYTES`]) and returns what was written. Called
/// under the list's lock only.
fn store(path: &Path, list: Vec<Entry>) -> io::Result<Vec<Entry>> {
    let mut list = list;
    let mut records: Vec<String> = list.iter().map(Entry::to_record).collect();
    // Long lines could make the file larger than a load accepts: the oldest go first.
    while records.iter().map(|r| r.len() as u64 + 1).sum::<u64>() > MAX_BYTES {
        records.pop();
        list.pop();
    }
    write_records(path, &records).map(|()| list)
}

/// How long a change waits for another window's change of the same list. A change holds the
/// lock for one read and one small write, so a longer wait means a stuck holder: the change
/// then fails rather than freezing the window.
pub(super) const LOCK_WAIT: Duration = Duration::from_secs(2);
/// Longest sleep between two tries of a held lock.
const LOCK_POLL_MAX: Duration = Duration::from_millis(8);

/// The lock file of the list at `path`: `<list>.lock` beside it. The list itself is replaced
/// by a rename on every change, so the lock lives on a file that is never replaced.
pub(super) fn lock_path(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the recent file has no name"))?;
    let mut lock = name.to_owned();
    lock.push(".lock");
    Ok(path.with_file_name(lock))
}

/// Runs `f` while holding the exclusive lock of the list at `path` ([`lock_path`]), waiting at
/// most `wait` for another holder. `f` only reads and writes this one list: it never takes
/// another list's lock, waits for the user or calls out, so no two locks are ever held at once
/// and the lock is held for one read and one small write.
///
/// The lock is released when the lock file is closed: when this returns, when `f` panics
/// (unwinding drops it) and, for a process that dies holding it, by the kernel. The descriptor
/// is close-on-exec, so a child started meanwhile keeps it only until its exec. A lock file
/// that is not the user's own regular file (a link is not followed) is refused, and so is a
/// lock held longer than `wait` (`ErrorKind::WouldBlock`); `f` does not run then, so nothing
/// is written.
pub(super) fn with_lock<T>(
    path: &Path,
    wait: Duration,
    f: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let lock_file = lock_path(path)?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("the recent file has no folder"))?;
    create_private_dir(dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(&lock_file)?;
    let m = lock.metadata()?;
    if !m.file_type().is_file() || m.uid() != rustix::process::getuid().as_raw() {
        return Err(io::Error::other(
            "the recent list's lock file is not your own regular file",
        ));
    }
    take(&lock, wait)?;
    let out = f();
    // Closing the file releases the lock.
    drop(lock);
    out
}

/// Takes the exclusive `flock` of `lock`, trying again with a growing sleep until `wait` ends.
fn take(lock: &File, wait: Duration) -> io::Result<()> {
    let deadline = Instant::now() + wait;
    let mut sleep = Duration::from_millis(1);
    loop {
        match rustix::fs::flock(lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(Errno::INTR) => {}
            Err(Errno::WOULDBLOCK) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "another window is changing the recent list",
                    ));
                }
                std::thread::sleep(sleep.min(deadline - now));
                sleep = (sleep * 2).min(LOCK_POLL_MAX);
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Replaces the file at `path` with `records`, one per line: written to a private temp file in
/// the same folder (so the rename never crosses file systems), synced, then renamed over it.
/// Called under the list's lock only ([`with_lock`]), which makes this the only writer: one temp
/// name serves, and a temp left by a run that died before its rename is removed first.
pub(super) fn write_records(path: &Path, records: &[String]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("the recent file has no folder"))?;
    create_private_dir(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        let mut f = create_private_file(&tmp)?;
        for r in records {
            writeln!(f, "{r}")?;
        }
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}
