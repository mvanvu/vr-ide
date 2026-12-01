//! Which paths the user's processes use (02_plan-cleanup.md §1, SEC-C1): for every process of
//! our uid its cwd, root, exe, command line, comm, open files (at most [`FD_CAP`] fd links in
//! all) and mapped files. Same pattern as `ai::team::plugin_dirs_in`, own code (M7). A scan
//! that cannot read one of our processes (bar the kernel-explained refusals of
//! [`refusal_mark`]), passes the fd cap or misses its deadline is incomplete, and an
//! incomplete scan blocks every path item. Processes of other uids are not read.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Fd links read per scan, over every process together.
pub const FD_CAP: usize = 20_000;
/// The longest a scan may take: a read of a process stuck in D state can block.
pub const DEADLINE: Duration = Duration::from_secs(2);

/// What the user's processes hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InUse {
    /// cwd, root, exe, open files and mapped files.
    pub paths: Vec<PathBuf>,
    /// The command lines, one argument per entry.
    pub cmdlines: Vec<Vec<OsString>>,
    /// `/proc/<pid>/comm` of each process.
    pub comms: Vec<String>,
    /// Every process of the user was read in full.
    pub complete: bool,
    /// Why not (at most [`MAX_REASONS`] lines, `<pid>/<entry>: <error>`), for the log.
    pub unread: Vec<String>,
    /// Processes of the user the kernel refuses to show for a reason [`refusal_mark`] finds
    /// (set-id, capabilities, non-dumpable: ssh-agent, `systemd --user`, gpg-agent); at most
    /// [`MAX_REASONS`] `<pid> <comm> (<mark>)` lines, for the log.
    pub protected: Vec<String>,
}

/// Reasons kept in [`InUse::unread`].
pub const MAX_REASONS: usize = 8;

impl InUse {
    /// Whether any process uses `dir` or something beneath it, or names it (or a path beneath
    /// it) in an argument, also inside `--flag=<path>`. An incomplete scan uses everything.
    pub fn uses(&self, dir: &Path) -> bool {
        if !self.complete {
            return true;
        }
        if self.paths.iter().any(|p| p.starts_with(dir)) {
            return true;
        }
        let needle = dir.as_os_str().as_bytes();
        self.cmdlines
            .iter()
            .flatten()
            .any(|a| names(a.as_bytes(), needle))
    }

    /// Whether a process named `comm` (for example `cargo`, `rustc`) runs. An incomplete scan
    /// says yes.
    pub fn runs(&self, comm: &str) -> bool {
        !self.complete || self.comms.iter().any(|c| c == comm)
    }
}

/// `arg` holds `needle` as a whole path or as the start of a longer one.
fn names(arg: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = find(&arg[from..], needle) {
        let end = from + i + needle.len();
        if arg.get(end).is_none_or(|b| *b == b'/') {
            return true;
        }
        from += i + 1;
    }
    false
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Runs [`scan_in`] on its own thread and waits at most `deadline`; a late scan is incomplete
/// (its thread is left to finish on its own and its result dropped).
pub fn scan(proc_root: &Path, uid: u32, deadline: Duration) -> InUse {
    let root = proc_root.to_path_buf();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("vr-cleanup-procscan".into())
        .spawn(move || {
            let _ = tx.send(scan_in(&root, uid, FD_CAP));
        });
    if spawned.is_err() {
        return InUse::default();
    }
    rx.recv_timeout(deadline).unwrap_or_else(|_| InUse {
        unread: vec![format!("no answer within {deadline:?}")],
        ..InUse::default()
    })
}

fn note(out: &mut InUse, why: String) {
    out.complete = false;
    if out.unread.len() < MAX_REASONS {
        out.unread.push(why);
    }
}

/// The scan itself; `fd_cap` fd links at most.
pub fn scan_in(proc_root: &Path, uid: u32, fd_cap: usize) -> InUse {
    let mut out = InUse {
        complete: true,
        ..InUse::default()
    };
    let rd = match std::fs::read_dir(proc_root) {
        Ok(rd) => rd,
        Err(e) => {
            note(&mut out, format!("{}: {e}", proc_root.display()));
            return out;
        }
    };
    let mut fds_left = fd_cap;
    for entry in rd.flatten() {
        let name = entry.file_name();
        if name.is_empty() || !name.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let dir = entry.path();
        match std::fs::metadata(&dir) {
            Ok(m) if m.uid() != uid => continue,
            Ok(_) => {}
            // Ended meanwhile.
            Err(e) if gone(&e) => continue,
            Err(e) => {
                note(&mut out, format!("{}: {e}", dir.display()));
                continue;
            }
        }
        read_process(&dir, uid, &mut out, &mut fds_left);
    }
    out
}

/// The process ended while it was read.
fn gone(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// Adds one process. A part of it that exists but cannot be read makes the scan incomplete,
/// with one exception for a permission refusal the kernel explains (D-DC1-1): `status` (always
/// readable) shows the process changed ids at exec (setuid/setgid, e.g. ssh-agent), holds
/// capabilities (`systemd --user`), or its entries belong to another owner (made itself
/// non-dumpable, e.g. gpg-agent). Builds, editors and the tools whose output we remove do none
/// of these, so such a process counts with what stays readable (always its command line,
/// which must name no candidate) and is logged as protected. A refusal without such a mark,
/// or an unreadable command line, keeps the scan incomplete.
fn read_process(dir: &Path, uid: u32, out: &mut InUse, fds_left: &mut usize) {
    let mut refused: Vec<&'static str> = Vec::new();
    let mut failed = |out: &mut InUse, what: &'static str, e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            refused.push(what);
        } else {
            note(out, format!("{}/{what}: {e}", dir.display()));
        }
    };
    for link in ["cwd", "root", "exe"] {
        match std::fs::read_link(dir.join(link)) {
            Ok(p) => out.paths.push(clean(p)),
            // A kernel thread has no exe; a zombie no cwd.
            Err(e) if gone(&e) => {}
            Err(e) => failed(out, link, e),
        }
    }
    match std::fs::read(dir.join("cmdline")) {
        Ok(c) => {
            let args: Vec<OsString> = c
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| std::ffi::OsStr::from_bytes(a).to_os_string())
                .collect();
            if !args.is_empty() {
                out.cmdlines.push(args);
            }
        }
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "cmdline", e),
    }
    match std::fs::read_to_string(dir.join("comm")) {
        Ok(c) => out.comms.push(c.trim_end_matches('\n').to_string()),
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "comm", e),
    }
    match std::fs::read_dir(dir.join("fd")) {
        Ok(rd) => {
            for e in rd.flatten() {
                if *fds_left == 0 {
                    note(out, "more open files than the scan reads".into());
                    return;
                }
                *fds_left -= 1;
                if let Ok(p) = std::fs::read_link(e.path())
                    && p.is_absolute()
                {
                    out.paths.push(clean(p));
                }
            }
        }
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "fd", e),
    }
    match std::fs::read_to_string(dir.join("maps")) {
        Ok(m) => out.paths.extend(map_paths(&m)),
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "maps", e),
    }
    if refused.is_empty() {
        return;
    }
    let pid = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let explained = if refused.contains(&"cmdline") {
        None
    } else {
        let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
        let owners = ["fd", "maps"]
            .iter()
            .filter_map(|e| std::fs::symlink_metadata(dir.join(e)).ok())
            .map(|m| m.uid());
        refusal_mark(&status, uid, owners)
    };
    match explained {
        Some(mark) => {
            if out.protected.len() < MAX_REASONS {
                let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
                out.protected
                    .push(format!("{pid} {} ({mark})", comm.trim_end()));
            }
        }
        None => note(
            out,
            format!(
                "{pid}: {} refused without a set-id, capability or non-dumpable mark",
                refused.join(",")
            ),
        ),
    }
}

/// Why the kernel refuses `/proc` reads of a process of `uid`, from its `status` text and the
/// owners of its entries; `None` when nothing explains it.
pub fn refusal_mark(
    status: &str,
    uid: u32,
    entry_owners: impl IntoIterator<Item = u32>,
) -> Option<&'static str> {
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.split_whitespace().collect::<Vec<_>>())
    };
    let mixed = |ids: Option<Vec<&str>>| ids.is_some_and(|v| v.windows(2).any(|w| w[0] != w[1]));
    if mixed(field("Uid:")) || mixed(field("Gid:")) {
        return Some("set-id");
    }
    let caps = |key: &str| {
        field(key)
            .and_then(|v| v.first().map(|c| u64::from_str_radix(c, 16)))
            .is_some_and(|c| c.is_ok_and(|c| c != 0))
    };
    if caps("CapPrm:") || caps("CapEff:") {
        return Some("capabilities");
    }
    if entry_owners.into_iter().any(|o| o != uid) {
        return Some("non-dumpable");
    }
    None
}

/// The kernel marks an unlinked file or dir with " (deleted)".
fn clean(p: PathBuf) -> PathBuf {
    match p.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(b) => PathBuf::from(std::ffi::OsStr::from_bytes(b)),
        None => p,
    }
}

/// The file paths of a `/proc/<pid>/maps` text (sixth column, absolute only), each once.
pub fn map_paths(maps: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in maps.lines() {
        // address perms offset dev inode path — the path may contain spaces.
        let mut rest = line;
        for _ in 0..5 {
            rest = rest.trim_start();
            match rest.find(' ') {
                Some(i) => rest = &rest[i..],
                None => {
                    rest = "";
                    break;
                }
            }
        }
        let path = rest.trim_start();
        if path.starts_with('/') {
            let p = clean(PathBuf::from(path));
            if seen.insert(p.clone()) {
                out.push(p);
            }
        }
    }
    out
}
