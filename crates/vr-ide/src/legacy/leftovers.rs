//! The AI tools data older vr-ide versions wrote directly in the state folder (D-WS2-54), by
//! the names and formats those versions used:
//!
//! | name | what |
//! |---|---|
//! | `ai-usage/` | per-run claude/codex settings `<pid>-<n>-<32 hex>.json`, `.report`, `.roots`, temp files |
//! | `accounts/` | one folder per account (`[a-z0-9][a-z0-9_-]{0,31}`, never `default`) with claude's login data and a `projects` / `sessions` link into the shared history, and its lock `.<name>.lock` |
//! | `ai-accounts`, `ai-accounts.lock`, `.ai-accounts.<pid>.tmp` | the account record, its lock and its temp file |
//! | `ai-account-state`, `ai-account-state.lock`, `ai-account-state.tmp<pid>` | what was known of each account (works, limited), its lock and temp file |
//! | `ai/` | the change store (index, lock, used, per-session stores, `.new-*`) and `handoff/` |
//! | `ai-login/` | the login launchers and web sign-in data of earlier versions |
//!
//! [`remove`] skips, and reports, each path an older vr-ide's claude still uses: an account
//! whose lock an older window holds (it holds it for every session of the account, the only
//! sign of a claude running with `CLAUDE_CONFIG_DIR` there, which `/proc` arguments do not
//! show); every folder a live process uses or names in its arguments (`--settings
//! <state>/ai-usage/<stem>.json`); the account record and state while an account stays or
//! their lock is held. With no account in use the whole `accounts/` folder goes in one move;
//! otherwise each free account goes alone and the folder stays with the ones in use.

use std::fs::File;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::{
    ASIDE_MARK, Locked, Present, aside_names, checked, drop_own, is_aside_of, open_checked_dir,
    take_away, try_lock,
};
use crate::cleanup::fsx;
use crate::cleanup::procscan::InUse;

/// The folders directly in the state folder that held only AI tools data.
pub const DIRS: [&str; 4] = ["ai-usage", "accounts", "ai", "ai-login"];

/// The account folders' parent, one of [`DIRS`].
pub const ACCOUNTS: &str = "accounts";

/// The files directly in the state folder, each as (its lock, the data file it guards).
pub const LOCKED: [(&str, &str); 2] = [
    ("ai-accounts.lock", "ai-accounts"),
    ("ai-account-state.lock", "ai-account-state"),
];

/// The account record's temp file: `.ai-accounts.<pid>.tmp`.
const INDEX_TEMP: (&str, &str) = (".ai-accounts.", ".tmp");

/// The account state's temp file: `ai-account-state.tmp<pid>`.
const STATE_TEMP: &str = "ai-account-state.tmp";

/// The account name that never had a folder.
const DEFAULT_ACCOUNT: &str = "default";

/// Longest account name.
const ACCOUNT_MAX: usize = 32;

/// Why a path is skipped, as the notice says it.
const IN_USE: &str = "in use by a running program";
const ACCOUNT_IN_USE: &str = "its account is in use";
const ACCOUNT_KEPT: &str = "an account stays in use";
const LOCK_HELD: &str = "its lock is held";
const SCAN_INCOMPLETE: &str = "running programs could not all be checked";

/// What [`remove`] did, by name relative to the state folder (`accounts/<name>` for one
/// account).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Gone by this pass.
    pub removed: Vec<String>,
    /// Left because something uses it, with why; a later start with the Remove answer removes
    /// it once unused.
    pub skipped: Vec<(String, String)>,
    /// Refused or failed (a link, another user's entry, an I/O error).
    pub failed: Vec<String>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.skipped.is_empty() && self.failed.is_empty()
    }

    fn skip(&mut self, name: impl Into<String>, why: &str) {
        self.skipped.push((name.into(), why.to_string()));
    }
}

/// An account folder name older versions made.
pub fn account_name_ok(name: &str) -> bool {
    let b = name.as_bytes();
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !name.eq_ignore_ascii_case(DEFAULT_ACCOUNT)
        && b.len() <= ACCOUNT_MAX
        && b.first().is_some_and(|&c| plain(c))
        && b.iter().all(|&c| plain(c) || c == b'-' || c == b'_')
}

fn is_temp(name: &str) -> bool {
    let (head, tail) = INDEX_TEMP;
    let index =
        name.len() > head.len() + tail.len() && name.starts_with(head) && name.ends_with(tail);
    let state = name
        .strip_prefix(STATE_TEMP)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
    index || state
}

/// Whether `name`, directly in the state folder, is AI tools data of an older version.
pub fn is_leftover(name: &str) -> bool {
    DIRS.contains(&name)
        || LOCKED
            .iter()
            .any(|(lock, data)| name == *lock || name == *data)
        || is_temp(name)
        || is_aside_of(name, &DIRS)
}

/// The AI tools data names in `state`, sorted; empty for a missing or linked state folder
/// (never looked at through a link).
pub fn found(state: &Path) -> Vec<String> {
    if !std::fs::symlink_metadata(state).is_ok_and(|m| m.file_type().is_dir()) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(state) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| is_leftover(n))
        .collect();
    out.sort();
    out
}

/// One entry of `accounts/`.
struct Account {
    /// Its name in `accounts/`.
    name: String,
    /// A folder (checked), or `None` for a link (unlinked, its target untouched).
    folder: Option<Present>,
    /// An aside folder a quit left.
    aside: bool,
    /// Its lock, held exclusive by this pass.
    lock: Option<File>,
    /// Its lock is held by another (an older window's session).
    busy: bool,
}

impl Account {
    fn shown(&self) -> String {
        format!("{ACCOUNTS}/{}", self.name)
    }

    fn lock_name(&self) -> String {
        format!(".{}.lock", self.name)
    }
}

/// The entries of the checked `accounts/` folder `a`, each account's lock taken (the folder and
/// lock paths go to `held`). Other entries are left to the whole-folder removal.
fn read_accounts(
    a: &Present,
    report: &mut Report,
    held: &mut Vec<PathBuf>,
) -> Option<(File, Vec<Account>)> {
    let dir = match open_checked_dir(a) {
        Ok(d) => d,
        Err(why) => {
            report.failed.push(why);
            return None;
        }
    };
    // This open fd is this pass's own, no use of the folder by another.
    held.push(a.path.clone());
    let mut names: Vec<String> = match std::fs::read_dir(&a.path) {
        Ok(rd) => rd
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect(),
        Err(e) => {
            report.failed.push(format!("{}: {e}", a.path.display()));
            return None;
        }
    };
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let aside = name
            .split_once(ASIDE_MARK)
            .is_some_and(|(n, _)| account_name_ok(n));
        if !aside && !account_name_ok(&name) {
            continue;
        }
        let Ok(m) = std::fs::symlink_metadata(a.path.join(&name)) else {
            continue;
        };
        let folder = if m.file_type().is_symlink() {
            None
        } else if m.file_type().is_dir() {
            match checked(&a.path, &name, aside) {
                Ok(Some(p)) => Some(p),
                Ok(None) => continue,
                Err(why) => {
                    report.failed.push(why);
                    continue;
                }
            }
        } else {
            continue;
        };
        let mut acc = Account {
            name,
            folder,
            aside,
            lock: None,
            busy: false,
        };
        if !aside {
            let lock_name = acc.lock_name();
            let lock_path = a.path.join(&lock_name);
            match try_lock(&dir, &lock_name, &lock_path, false) {
                Ok(Some(f)) => {
                    held.push(lock_path);
                    acc.lock = Some(f);
                }
                Ok(None) => {}
                Err(Locked::Busy) => acc.busy = true,
                Err(Locked::Failed(why)) => {
                    report.failed.push(why);
                    continue;
                }
            }
        }
        out.push(acc);
    }
    Some((dir, out))
}

/// The files of one [`LOCKED`] pair that are there.
struct FileSet {
    /// The data file first, the lock file last.
    names: Vec<&'static str>,
    lock: Option<File>,
    busy: bool,
}

/// Removes the AI tools data from `state` (see the module docs). `scan` reads which paths the
/// user's processes use; it is called only when there is something to remove, with the locks
/// held.
pub fn remove(state: &Path, scan: impl FnOnce() -> InUse) -> Report {
    let mut report = Report::default();
    match std::fs::symlink_metadata(state) {
        Ok(m) if m.file_type().is_dir() => {}
        Ok(_) => {
            report.failed.push(format!(
                "{} is not a folder (not followed)",
                state.display()
            ));
            return report;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
        Err(e) => {
            report.failed.push(format!("{}: {e}", state.display()));
            return report;
        }
    }
    let sdir = match rustix::fs::open(
        state,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(e) => {
            report.failed.push(format!("{}: {e}", state.display()));
            return report;
        }
    };

    // The folders other than `accounts`, and every aside folder a quit left.
    let mut dirs = Vec::new();
    let mut add = |report: &mut Report, r: Result<Option<Present>, String>| match r {
        Ok(Some(p)) => dirs.push(p),
        Ok(None) => {}
        Err(why) => report.failed.push(why),
    };
    for name in DIRS.iter().filter(|n| **n != ACCOUNTS) {
        add(&mut report, checked(state, name, false));
    }
    match aside_names(state, &DIRS) {
        Ok(names) => {
            for n in names {
                add(&mut report, checked(state, &n, true));
            }
        }
        Err(e) => report.failed.push(format!("{}: {e}", state.display())),
    }

    let mut held = Vec::new();
    let accounts = match checked(state, ACCOUNTS, false) {
        Ok(a) => a,
        Err(why) => {
            report.failed.push(why);
            None
        }
    };
    let account_list = accounts
        .as_ref()
        .and_then(|a| read_accounts(a, &mut report, &mut held));

    let mut files = Vec::new();
    for (lock_name, data) in LOCKED {
        let names: Vec<&'static str> = [data, lock_name]
            .into_iter()
            .filter(|n| std::fs::symlink_metadata(state.join(n)).is_ok())
            .collect();
        if names.is_empty() {
            continue;
        }
        let lock_path = state.join(lock_name);
        let (lock, busy) = match try_lock(&sdir, lock_name, &lock_path, false) {
            Ok(Some(f)) => {
                held.push(lock_path);
                (Some(f), false)
            }
            Ok(None) => (None, false),
            Err(Locked::Busy) => (None, true),
            Err(Locked::Failed(why)) => {
                report.failed.push(why);
                continue;
            }
        };
        files.push(FileSet { names, lock, busy });
    }
    let temps: Vec<String> = std::fs::read_dir(state)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| is_temp(n))
                .collect()
        })
        .unwrap_or_default();

    if dirs.is_empty() && accounts.is_none() && files.is_empty() && temps.is_empty() {
        return report;
    }

    let mut seen = scan();
    drop_own(&mut seen, &held);
    if !seen.complete {
        tracing::info!(
            "AI tools data kept: the process scan is incomplete ({})",
            seen.unread.join("; ")
        );
        for p in &dirs {
            report.skip(p.name.clone(), SCAN_INCOMPLETE);
        }
        if accounts.is_some() {
            report.skip(ACCOUNTS, SCAN_INCOMPLETE);
        }
        for set in &files {
            for n in &set.names {
                report.skip(*n, SCAN_INCOMPLETE);
            }
        }
        for n in temps {
            report.skip(n, SCAN_INCOMPLETE);
        }
        return report;
    }

    for p in &dirs {
        if seen.uses(&p.path) {
            report.skip(p.name.clone(), IN_USE);
            continue;
        }
        match take_away(state, p) {
            Ok(true) => report.removed.push(p.name.clone()),
            Ok(false) => {}
            Err(why) => report.failed.push(why),
        }
    }

    let account_kept = match (&accounts, account_list) {
        (Some(a), Some((dir, list))) => remove_accounts(state, a, &dir, list, &seen, &mut report),
        _ => false,
    };

    let mut file_kept = false;
    for set in files {
        let why = if set.busy {
            Some(LOCK_HELD)
        } else if account_kept {
            Some(ACCOUNT_KEPT)
        } else {
            None
        };
        if let Some(why) = why {
            file_kept = true;
            for n in &set.names {
                report.skip(*n, why);
            }
            continue;
        }
        // The data file first, the lock file last, still held while both go.
        for n in &set.names {
            match unlink_file(&sdir, state, n) {
                Ok(true) => report.removed.push(n.to_string()),
                Ok(false) => {}
                Err(why) => report.failed.push(why),
            }
        }
        drop(set.lock);
    }
    for n in temps {
        if file_kept || account_kept {
            report.skip(
                n,
                if account_kept {
                    ACCOUNT_KEPT
                } else {
                    LOCK_HELD
                },
            );
            continue;
        }
        match unlink_file(&sdir, state, &n) {
            Ok(true) => report.removed.push(n),
            Ok(false) => {}
            Err(why) => report.failed.push(why),
        }
    }
    report
}

/// Removes the accounts of `a` (opened as `dir`) that nothing uses: the whole folder in one
/// move when none is in use, else each free account alone with its lock file. True when an
/// account stays because it is in use.
fn remove_accounts(
    state: &Path,
    a: &Present,
    dir: &File,
    list: Vec<Account>,
    seen: &InUse,
    report: &mut Report,
) -> bool {
    let mut kept = false;
    let mut free = Vec::new();
    for acc in list {
        let used = acc.folder.as_ref().is_some_and(|p| seen.uses(&p.path));
        if acc.busy || used {
            kept = true;
            report.skip(acc.shown(), if acc.busy { ACCOUNT_IN_USE } else { IN_USE });
        } else {
            free.push(acc);
        }
    }
    if !kept && !seen.uses(&a.path) {
        // The free accounts' locks stay held (in `free`) until the folder is gone.
        match take_away(state, a) {
            Ok(true) => report.removed.push(ACCOUNTS.to_string()),
            Ok(false) => {}
            Err(why) => report.failed.push(why),
        }
        drop(free);
        return false;
    }
    if !kept {
        report.skip(ACCOUNTS, IN_USE);
    }
    for acc in free {
        let gone = match &acc.folder {
            Some(p) => take_away(&a.path, p),
            None => match rustix::fs::unlinkat(dir, acc.name.as_str(), AtFlags::empty()) {
                Ok(()) => Ok(true),
                Err(Errno::NOENT) => Ok(false),
                Err(e) => Err(format!("{}: {e}", a.path.join(&acc.name).display())),
            },
        };
        match gone {
            Ok(removed) => {
                if removed {
                    report.removed.push(acc.shown());
                }
                if !acc.aside && acc.lock.is_some() {
                    let _ = rustix::fs::unlinkat(dir, acc.lock_name().as_str(), AtFlags::empty());
                }
            }
            Err(why) => report.failed.push(why),
        }
        drop(acc.lock);
    }
    kept
}

/// Unlinks the plain file `name` of this user in `dir` (the state folder, shown as `state`).
/// `Ok(false)`: not there. A link, a folder or another user's file is refused.
fn unlink_file(dir: &File, state: &Path, name: &str) -> Result<bool, String> {
    let shown = state.join(name);
    let st = match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", shown.display())),
    };
    let kind = FileType::from_raw_mode(st.st_mode);
    if kind == FileType::Symlink {
        return Err(format!("{} is a link (not followed)", shown.display()));
    }
    if kind != FileType::RegularFile {
        return Err(format!("{} is not a file", shown.display()));
    }
    if fsx::owner(&st) != fsx::euid() {
        return Err(format!("{} belongs to another user", shown.display()));
    }
    match rustix::fs::unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(e) => Err(format!("{}: {e}", shown.display())),
    }
}
