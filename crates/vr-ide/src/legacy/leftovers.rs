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
//! [`found`] and [`remove`] see the same entries ([`survey`]): a listed name that is a link, not
//! of the expected kind or another user's is never found, so it is never asked about; the
//! removal the user asked for reports it once as refused and leaves it as it is.
//!
//! [`remove`] skips, and reports, each path an older vr-ide's claude still uses: an account
//! whose lock an older window holds (it holds it for every session of the account, the only
//! sign of a claude running with `CLAUDE_CONFIG_DIR` there, which `/proc` arguments do not
//! show); every folder a live process uses or names in its arguments (`--settings
//! <state>/ai-usage/<stem>.json`); `ai-usage/` while the window that wrote a run's settings
//! there still runs (it may not have started that claude yet); the account record and state
//! while an account stays or their lock is held. Every lock is held exclusive for the whole
//! pass, made (`O_CREAT|O_NOFOLLOW`, 0600) when missing, so an older window cannot take one
//! meanwhile. With no account in use the whole `accounts/` folder goes in one move; otherwise
//! each free account goes alone and the folder stays with the ones in use. Every folder is
//! moved aside before any is emptied.

use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::{
    ASIDE_MARK, Locked, Present, checked, drain_checked, drop_own, is_aside_of, move_aside,
    open_checked_dir, set_aside, try_lock,
};
use crate::cleanup::fsx;
use crate::cleanup::procscan::InUse;

/// The folders directly in the state folder that held only AI tools data.
pub const DIRS: [&str; 4] = ["ai-usage", "accounts", "ai", "ai-login"];

/// The per-run settings folder, one of [`DIRS`].
pub const USAGE: &str = "ai-usage";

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

/// The `comm` of a vr-ide process (the binary's file name).
pub const WINDOW_COMM: &str = "vr-ide";

/// Why a path is skipped, as the notice says it.
const IN_USE: &str = "in use by a running program";
const ACCOUNT_IN_USE: &str = "its account is in use";
const ACCOUNT_KEPT: &str = "an account stays in use";
const LOCK_HELD: &str = "its lock is held";
const SCAN_INCOMPLETE: &str = "running programs could not all be checked";
pub const WINDOW_RUNNING: &str = "an older vr-ide window is running";

/// What [`remove`] did, by name relative to the state folder (`accounts/<name>` for one
/// account).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Gone by this pass.
    pub removed: Vec<String>,
    /// Left because something uses it, with why; a later start with the Remove answer removes
    /// it once unused.
    pub skipped: Vec<(String, String)>,
    /// Listed names left as they are for good: a link, not of the expected kind, or another
    /// user's. [`found`] never lists them, so no later start tries them again.
    pub refused: Vec<String>,
    /// Failed while removing (an I/O error, an entry changed meanwhile); a later start with
    /// the Remove answer tries again.
    pub failed: Vec<String>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty()
            && self.skipped.is_empty()
            && self.refused.is_empty()
            && self.failed.is_empty()
    }

    fn skip(&mut self, name: impl Into<String>, why: &str) {
        self.skipped.push((name.into(), why.to_string()));
    }
}

/// The kinds of data a Remove answer covers, as one id over every name and form listed above.
/// Adding a name or form changes it, so an answer given for other kinds counts as no answer
/// and the user is asked again.
pub fn kinds_id() -> String {
    let mut text = String::new();
    for name in DIRS {
        text.push_str(name);
        text.push('\n');
    }
    for (lock, data) in LOCKED {
        text.push_str(&format!("{data} {lock}\n"));
    }
    text.push_str(&format!(
        "{}*{}\n{STATE_TEMP}*\n",
        INDEX_TEMP.0, INDEX_TEMP.1
    ));
    // FNV-1a: stable across builds and toolchains.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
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

/// `name` in `state` checked to be a plain file of this user, never through a link:
/// `Ok(false)` when it is not there, `Err` (why) when it is something else.
fn plain_file(state: &Path, name: &str) -> Result<bool, String> {
    let path = state.join(name);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(m) if m.file_type().is_symlink() => {
            Err(format!("{} is a link (not followed)", path.display()))
        }
        Ok(m) if !m.file_type().is_file() => Err(format!("{} is not a file", path.display())),
        Ok(m) if m.uid() != fsx::euid() => {
            Err(format!("{} belongs to another user", path.display()))
        }
        Ok(_) => Ok(true),
    }
}

/// The files of one [`LOCKED`] pair that are there, plain files of this user.
struct Pair {
    lock: &'static str,
    /// The data file first, the lock file last.
    names: Vec<&'static str>,
    /// The lock file was there when looked at.
    lock_there: bool,
}

/// What there is to remove in the state folder, each entry checked the way [`remove`] acts on
/// it, and the listed names it refuses.
#[derive(Default)]
struct Survey {
    /// The folders of [`DIRS`] other than `accounts`, and every aside folder a quit left.
    dirs: Vec<Present>,
    accounts: Option<Present>,
    files: Vec<Pair>,
    temps: Vec<String>,
    /// A listed name that is a link, not of the expected kind or another user's, with why.
    refused: Vec<String>,
}

impl Survey {
    fn is_empty(&self) -> bool {
        self.dirs.is_empty()
            && self.accounts.is_none()
            && self.files.is_empty()
            && self.temps.is_empty()
    }

    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = self.dirs.iter().map(|p| p.name.clone()).collect();
        out.extend(self.accounts.iter().map(|p| p.name.clone()));
        for pair in &self.files {
            out.extend(pair.names.iter().map(|n| n.to_string()));
        }
        out.extend(self.temps.iter().cloned());
        out.sort();
        out
    }
}

/// Looks at `state`: `Ok(None)` when there is no state folder, `Err` when it is not a folder
/// (a link is never looked through).
fn survey(state: &Path) -> Result<Option<Survey>, String> {
    match std::fs::symlink_metadata(state) {
        Ok(m) if m.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "{} is not a folder (not followed)",
                state.display()
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", state.display())),
    }
    let mut names: Vec<String> = std::fs::read_dir(state)
        .map_err(|e| format!("{}: {e}", state.display()))?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    let mut s = Survey::default();
    for name in &names {
        let listed = DIRS.contains(&name.as_str());
        if listed || is_aside_of(name, &DIRS) {
            match checked(state, name, !listed) {
                Ok(Some(p)) if listed && name == ACCOUNTS => s.accounts = Some(p),
                Ok(Some(p)) => s.dirs.push(p),
                Ok(None) => {}
                Err(why) => s.refused.push(why),
            }
        } else if is_temp(name) {
            match plain_file(state, name) {
                Ok(true) => s.temps.push(name.clone()),
                Ok(false) => {}
                Err(why) => s.refused.push(why),
            }
        }
    }
    for (lock, data) in LOCKED {
        let lock_there = match plain_file(state, lock) {
            Ok(there) => there,
            Err(why) => {
                // Without its own lock the data file is never removed either.
                s.refused.push(why);
                if std::fs::symlink_metadata(state.join(data)).is_ok() {
                    s.refused.push(format!(
                        "{} (its lock file is refused)",
                        state.join(data).display()
                    ));
                }
                continue;
            }
        };
        let mut pair = Pair {
            lock,
            names: Vec::new(),
            lock_there,
        };
        match plain_file(state, data) {
            Ok(true) => pair.names.push(data),
            Ok(false) => {}
            Err(why) => s.refused.push(why),
        }
        if lock_there {
            pair.names.push(lock);
        }
        if !pair.names.is_empty() {
            s.files.push(pair);
        }
    }
    Ok(Some(s))
}

/// The AI tools data names in `state` that [`remove`] would act on, sorted; empty for a
/// missing or linked state folder (never looked at through a link).
pub fn found(state: &Path) -> Vec<String> {
    match survey(state) {
        Ok(Some(s)) => s.names(),
        _ => Vec::new(),
    }
}

/// The vr-ide pid a per-run file name starts with (`<pid>-<n>-<hex>.<ext>`).
fn writer_pid(name: &str) -> Option<u32> {
    let (pid, _) = name.split_once('-')?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

/// Whether the window that wrote a file in the per-run folder `dir` still runs (`alive`).
/// A folder that cannot be read counts as one whose writer runs.
fn usage_writer_runs(dir: &Path, alive: &impl Fn(u32) -> bool) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return true;
    };
    let pids: BTreeSet<u32> = rd
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().and_then(writer_pid))
        .collect();
    pids.into_iter().any(alive)
}

/// Longest `/proc/<pid>/cmdline` read for argv0.
const CMDLINE_MAX: u64 = 4096;

/// Whether `pid` is a live vr-ide process of this user other than this one: its `comm`, the
/// file name of its program (`/proc/<pid>/exe`, without the kernel's ` (deleted)` mark) or the
/// file name of its argv0 is [`WINDOW_COMM`]. All three are read because a vr-ide that
/// newest.rs started through `execveat(fd, "", AT_EMPTY_PATH)` has the fd number as `comm` on
/// kernels before 6.14. A process that exists but cannot be read counts as one.
pub fn window_alive(pid: u32) -> bool {
    window_alive_in(Path::new("/proc"), pid)
}

pub(super) fn window_alive_in(proc: &Path, pid: u32) -> bool {
    if pid == std::process::id() {
        return false;
    }
    let dir = proc.join(pid.to_string());
    match std::fs::metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => return true,
        Ok(m) if m.uid() != fsx::euid() => return false,
        Ok(_) => {}
    }
    let comm = std::fs::read_to_string(dir.join("comm")).map(|c| c.trim_end().to_string());
    let exe = std::fs::read_link(dir.join("exe")).map(|p| {
        p.file_name().map(|n| {
            let n = n.to_string_lossy();
            n.strip_suffix(" (deleted)").unwrap_or(&n).to_string()
        })
    });
    let argv0 = File::open(dir.join("cmdline")).and_then(|f| {
        let mut raw = Vec::new();
        io::Read::read_to_end(&mut io::Read::take(f, CMDLINE_MAX), &mut raw)?;
        let first = raw.split(|&b| b == 0).next().unwrap_or_default();
        Ok(Path::new(std::ffi::OsStr::from_bytes(first))
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()))
    });
    let named = |n: &Option<String>| n.as_deref() == Some(WINDOW_COMM);
    if comm.as_deref().is_ok_and(|c| c == WINDOW_COMM)
        || exe.as_ref().is_ok_and(named)
        || argv0.as_ref().is_ok_and(named)
    {
        return true;
    }
    // Not named vr-ide where it could be read; an unreadable source counts as a vr-ide.
    let unreadable = |e: &io::Error| e.kind() != io::ErrorKind::NotFound;
    comm.as_ref().err().is_some_and(unreadable)
        || exe.as_ref().err().is_some_and(unreadable)
        || argv0.as_ref().err().is_some_and(unreadable)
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

/// The entries of the checked `accounts/` folder `a`, each account's lock taken, made when
/// missing (the folder and lock paths go to `held`). Other entries are left to the
/// whole-folder removal.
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
            match try_lock(&dir, &lock_name, &lock_path, true) {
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

/// One [`LOCKED`] pair with its lock taken.
struct FileSet {
    lock_name: &'static str,
    /// The data file first, the lock file last.
    names: Vec<&'static str>,
    lock: Option<File>,
    busy: bool,
    /// The lock file was made by this pass: unlinked when the pass lets go of it.
    made: bool,
}

impl FileSet {
    /// Lets go of the lock, unlinking the lock file this pass made.
    fn let_go(self, sdir: &File) {
        if self.made && self.lock.is_some() {
            let _ = rustix::fs::unlinkat(sdir, self.lock_name, AtFlags::empty());
        }
        drop(self.lock);
    }
}

/// Removes the AI tools data from `state` (see the module docs). `scan` reads which paths the
/// user's processes use; it is called only when there is something to remove, with the locks
/// held.
pub fn remove(state: &Path, scan: impl FnOnce() -> InUse) -> Report {
    remove_with(state, scan, window_alive, || {})
}

/// [`remove`], with `alive` telling whether a pid is a live older vr-ide window, and `moved`
/// called once every folder is moved aside and before any is emptied (tests put a concurrent
/// writer there).
pub(super) fn remove_with(
    state: &Path,
    scan: impl FnOnce() -> InUse,
    alive: impl Fn(u32) -> bool,
    moved: impl FnOnce(),
) -> Report {
    let mut report = Report::default();
    let mut s = match survey(state) {
        Ok(Some(s)) => s,
        Ok(None) => return report,
        Err(why) => {
            report.failed.push(why);
            return report;
        }
    };
    report.refused = std::mem::take(&mut s.refused);
    if s.is_empty() {
        return report;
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

    let mut held = Vec::new();
    let account_list = s
        .accounts
        .as_ref()
        .and_then(|a| read_accounts(a, &mut report, &mut held));

    let mut files = Vec::new();
    for pair in std::mem::take(&mut s.files) {
        let lock_path = state.join(pair.lock);
        let mut set = FileSet {
            lock_name: pair.lock,
            names: pair.names,
            lock: None,
            busy: false,
            made: false,
        };
        match try_lock(&sdir, pair.lock, &lock_path, true) {
            Ok(Some(f)) => {
                held.push(lock_path);
                set.lock = Some(f);
                set.made = !pair.lock_there;
            }
            Ok(None) => {}
            Err(Locked::Busy) => set.busy = true,
            Err(Locked::Failed(why)) => {
                report.failed.push(why);
                continue;
            }
        }
        files.push(set);
    }

    let mut seen = scan();
    drop_own(&mut seen, &held);
    if !seen.complete {
        tracing::info!(
            "AI tools data kept: the process scan is incomplete ({})",
            seen.unread.join("; ")
        );
        for p in &s.dirs {
            report.skip(p.name.clone(), SCAN_INCOMPLETE);
        }
        if s.accounts.is_some() {
            report.skip(ACCOUNTS, SCAN_INCOMPLETE);
        }
        for set in files {
            for n in &set.names {
                report.skip(*n, SCAN_INCOMPLETE);
            }
            set.let_go(&sdir);
        }
        for n in s.temps {
            report.skip(n, SCAN_INCOMPLETE);
        }
        return report;
    }

    // Every folder is moved aside in one rename before anything is emptied: whatever an older
    // window makes under these names from here on is a new folder this removal never enters.
    let mut targets: Vec<(&Present, PathBuf)> = Vec::new();
    for p in &s.dirs {
        if seen.uses(&p.path) {
            report.skip(p.name.clone(), IN_USE);
            continue;
        }
        if !p.aside && p.name == USAGE && usage_writer_runs(&p.path, &alive) {
            report.skip(p.name.clone(), WINDOW_RUNNING);
            continue;
        }
        match set_aside(state, p) {
            Ok(Some(to)) => targets.push((p, to)),
            Ok(None) => {}
            Err(why) => report.failed.push(why),
        }
    }
    let plan = match (&s.accounts, account_list) {
        (Some(a), Some((dir, list))) => {
            Some(move_accounts(state, a, dir, list, &seen, &mut report))
        }
        _ => None,
    };
    moved();

    for (p, path) in targets {
        match drain_checked(p, &path) {
            Ok(true) => report.removed.push(p.name.clone()),
            Ok(false) => {}
            Err(why) => report.failed.push(why),
        }
    }
    let account_kept = match (&s.accounts, plan) {
        (Some(a), Some(plan)) => drain_accounts(a, plan, &mut report),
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
            set.let_go(&sdir);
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
        set.let_go(&sdir);
    }
    for n in s.temps {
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

/// The accounts moved aside by [`move_accounts`], emptied by [`drain_accounts`]; the locks in
/// `list` stay held until then.
struct AccountsPlan {
    dir: File,
    list: Vec<Account>,
    /// An account stays because it is in use.
    kept: bool,
    /// The whole folder, moved aside.
    whole: Option<PathBuf>,
    /// Single accounts moved aside: index in `list`, aside path.
    single: Vec<(usize, PathBuf)>,
}

/// Moves aside the accounts of `a` (opened as `dir`) that nothing uses: the whole folder in
/// one move when none is in use, else each free account alone.
fn move_accounts(
    state: &Path,
    a: &Present,
    dir: File,
    list: Vec<Account>,
    seen: &InUse,
    report: &mut Report,
) -> AccountsPlan {
    let mut kept = false;
    let mut free = Vec::new();
    for (i, acc) in list.iter().enumerate() {
        let used = acc.folder.as_ref().is_some_and(|p| seen.uses(&p.path));
        if acc.busy || used {
            kept = true;
            report.skip(acc.shown(), if acc.busy { ACCOUNT_IN_USE } else { IN_USE });
        } else {
            free.push(i);
        }
    }
    let mut plan = AccountsPlan {
        dir,
        list: Vec::new(),
        kept,
        whole: None,
        single: Vec::new(),
    };
    if !kept && !seen.uses(&a.path) {
        match move_aside(state, a) {
            Ok(Some(to)) => plan.whole = Some(to),
            Ok(None) => {}
            Err(why) => report.failed.push(why),
        }
        plan.list = list;
        return plan;
    }
    if !kept {
        report.skip(ACCOUNTS, IN_USE);
    }
    for i in free {
        let acc = &list[i];
        match &acc.folder {
            Some(p) => match set_aside(&a.path, p) {
                Ok(Some(to)) => plan.single.push((i, to)),
                Ok(None) => {}
                Err(why) => report.failed.push(why),
            },
            None => match rustix::fs::unlinkat(&plan.dir, acc.name.as_str(), AtFlags::empty()) {
                Ok(()) => {
                    report.removed.push(acc.shown());
                    if acc.lock.is_some() {
                        let _ = rustix::fs::unlinkat(
                            &plan.dir,
                            acc.lock_name().as_str(),
                            AtFlags::empty(),
                        );
                    }
                }
                Err(Errno::NOENT) => {}
                Err(e) => report
                    .failed
                    .push(format!("{}: {e}", a.path.join(&acc.name).display())),
            },
        }
    }
    plan.list = list;
    plan
}

/// Empties what [`move_accounts`] moved aside, then lets go of every account lock (a single
/// account's lock file goes with it). True when an account stays because it is in use.
fn drain_accounts(a: &Present, plan: AccountsPlan, report: &mut Report) -> bool {
    if let Some(to) = &plan.whole {
        match drain_checked(a, to) {
            Ok(true) => report.removed.push(ACCOUNTS.to_string()),
            Ok(false) => {}
            Err(why) => report.failed.push(why),
        }
    }
    for (i, to) in &plan.single {
        let acc = &plan.list[*i];
        let Some(p) = &acc.folder else {
            continue;
        };
        match drain_checked(p, to) {
            Ok(removed) => {
                if removed {
                    report.removed.push(acc.shown());
                }
                if !acc.aside && acc.lock.is_some() {
                    let _ =
                        rustix::fs::unlinkat(&plan.dir, acc.lock_name().as_str(), AtFlags::empty());
                }
            }
            Err(why) => report.failed.push(why),
        }
    }
    plan.kept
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
