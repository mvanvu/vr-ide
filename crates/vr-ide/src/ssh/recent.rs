//! Recently used ssh argument lines (AC-S1, AC-6, SEC-S10, SEC-5): `<state dir>/ssh-recent`,
//! one entry per line, most recent first: `<absolute folder>\t<argument line>`, the folder
//! being where ssh ran (its relative paths resolve there); an empty folder marks an old entry
//! that never had one. A line without a tab is an old bare target and is read as one
//! (`bob@h:2222` becomes `-p 2222 bob@h`).
//!
//! The file is a host inventory, so it is private (0600 in a 0700 folder) and replaced
//! atomically; what is read back is checked again (SEC-1, SEC-2), since another program of
//! the same user may have written it, and a file that others could have written is ignored.
//!
//! Every change (record, forget) reads, changes and writes the list while holding an exclusive
//! `flock` on `<list>.lock` beside it ([`with_lock`]), so two windows changing it at the same
//! moment both keep their change. `remote-recent` uses the same lock and writer.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, OFlags};
use rustix::io::Errno;

use super::args::Line;
use crate::recovery::{create_private_dir, create_private_file};

/// Entries kept at most.
pub const MAX: usize = 20;
/// A larger file is not vr-ide's and is ignored; a list is cut to fit it.
const MAX_BYTES: u64 = 64 * 1024;
/// File name under the state dir.
pub const FILE: &str = "ssh-recent";
/// How long a change waits for another window's change of the same list. A change holds the
/// lock for one read and one small write, so a longer wait means a stuck holder: the change
/// then fails rather than freezing the window.
pub(super) const LOCK_WAIT: Duration = Duration::from_secs(2);
/// Longest sleep between two tries of a held lock.
const LOCK_POLL_MAX: Duration = Duration::from_millis(8);

/// One recent entry: a checked argument line and the folder it ran in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The argument line ([`Line::text`]): it splits and has a valid destination.
    pub text: String,
    /// Absolute; `None` for an old entry that was a bare target (it has no relative path).
    pub base: Option<PathBuf>,
}

impl Entry {
    /// `None` when `text` is not a valid line or `base` is not absolute.
    pub fn new(text: &str, base: Option<PathBuf>) -> Option<Entry> {
        let line = Line::parse(text, None).ok()?;
        if base.as_ref().is_some_and(|b| !b.is_absolute()) {
            return None;
        }
        Some(Entry {
            text: line.text().to_string(),
            base,
        })
    }

    /// The entry as one line of the file; `None` when the folder cannot be written on one
    /// line (a tab or a line break in its name, or not UTF-8).
    fn to_record(&self) -> Option<String> {
        match &self.base {
            None => Some(format!("\t{}", self.text)),
            Some(b) => {
                let b = b.to_str()?;
                (!b.chars().any(char::is_control)).then(|| format!("{b}\t{}", self.text))
            }
        }
    }

    fn from_record(record: &str) -> Option<Entry> {
        match record.split_once('\t') {
            Some(("", text)) => Entry::new(text, None),
            Some((base, text)) => Entry::new(text, Some(PathBuf::from(base))),
            // Without a folder only an old bare target is vr-ide's.
            None => super::Target::parse(record).and_then(|_| Entry::new(record, None)),
        }
    }
}

/// The valid entries of `path`, each line once, at most [`MAX`]; empty when the file is
/// missing, not a regular file (a link is not followed), too large, not the user's own or
/// writable by group or others.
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
        if !list.iter().any(|e| e.text == entry.text) {
            list.push(entry);
        }
    }
    list
}

/// Puts `entry` first in the list at `path` (an older entry with the same line goes) and
/// returns the new list. The list is read and written under the list's lock ([`with_lock`]),
/// so an entry another window wrote meanwhile is kept. The new file is written beside the old
/// one and renamed over it, so a link at `path` is replaced, never written through. An entry
/// whose folder cannot be written on one line is not recorded.
pub fn record(path: &Path, entry: &Entry) -> io::Result<Vec<Entry>> {
    if entry.to_record().is_none() {
        return Ok(load(path));
    }
    with_lock(path, LOCK_WAIT, || {
        let mut list = load(path);
        list.retain(|e| e.text != entry.text);
        list.insert(0, entry.clone());
        list.truncate(MAX);
        store(path, list)
    })
}

/// Whether recent line `e` runs ssh to `target` ([`Line::reaches`]).
pub fn reaches(e: &Entry, target: &super::Target) -> bool {
    Line::parse(&e.text, None).is_ok_and(|l| l.reaches(target))
}

/// Takes every line that goes to `target` out of the list at `path` (Forget SSH target, AC-S7)
/// and returns the new list. Read and written under the list's lock, as [`record`] does; the
/// file is rewritten only when it held such a line. A list without one is left alone without
/// taking the lock: a line written after that read comes after the forget.
pub fn remove_target(path: &Path, target: &super::Target) -> io::Result<Vec<Entry>> {
    let seen = load(path);
    if !seen.iter().any(|e| reaches(e, target)) {
        return Ok(seen);
    }
    with_lock(path, LOCK_WAIT, || {
        let list = load(path);
        if !list.iter().any(|e| reaches(e, target)) {
            return Ok(list);
        }
        store(
            path,
            list.into_iter().filter(|e| !reaches(e, target)).collect(),
        )
    })
}

/// Writes `list` to `path` (cut to fit [`MAX_BYTES`]) and returns what was written.
fn store(path: &Path, list: Vec<Entry>) -> io::Result<Vec<Entry>> {
    let mut list = list;
    let mut records: Vec<String> = list.iter().filter_map(Entry::to_record).collect();
    // Long lines could make the file larger than a load accepts: the oldest go first.
    while records.iter().map(|r| r.len() as u64 + 1).sum::<u64>() > MAX_BYTES {
        records.pop();
        list.pop();
    }
    write_records(path, &records).map(|()| list)
}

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
