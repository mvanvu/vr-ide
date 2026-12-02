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

/// Where a bare program name of a kernel-marked process is looked up, and the user's home
/// (D149).
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// The folders of `PATH`, in order (absolute ones only).
    pub path_dirs: Vec<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Origin {
    /// From vr-ide's own `PATH` and `HOME`.
    pub fn from_env() -> Origin {
        let path_dirs = std::env::var_os("PATH")
            .map(|p| {
                std::env::split_paths(&p)
                    .filter(|d| d.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute() && h.parent().is_some());
        Origin { path_dirs, home }
    }
}

/// What the user's processes hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InUse {
    /// cwd, root, exe, open files and mapped files; the program of a kernel-marked process.
    pub paths: Vec<PathBuf>,
    /// The paths named in arguments, resolved through links (each argument that is an absolute
    /// path, or `--flag=<absolute path>`), so a target named through a link still counts.
    pub arg_paths: Vec<PathBuf>,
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
    /// Per process: its names and its cwd, so a build tool started in a project (whose cwd
    /// is not inside the build output yet) can be found ([`InUse::tool_in`]).
    pub workdirs: Vec<Workdir>,
}

/// One process's names and working folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workdir {
    /// `comm` and the file name of `argv[0]`, those that could be read.
    pub names: Vec<String>,
    /// The cwd; None when it exists but could not be read (a kernel-marked process).
    pub cwd: Option<PathBuf>,
}

/// Reasons kept in [`InUse::unread`].
pub const MAX_REASONS: usize = 8;

impl InUse {
    /// Whether any process uses `dir` or something beneath it, or names it (or a path beneath
    /// it) in an argument, also inside `--flag=<path>`. `dir` is compared as given and resolved
    /// through links, against what /proc shows (already resolved) and against the arguments as
    /// written and resolved. An incomplete scan uses everything.
    pub fn uses(&self, dir: &Path) -> bool {
        if !self.complete {
            return true;
        }
        let mut forms = vec![dir.to_path_buf()];
        if let Ok(real) = dir.canonicalize()
            && real != dir
        {
            forms.push(real);
        }
        forms.iter().any(|d| {
            let needle = d.as_os_str().as_bytes();
            self.paths.iter().any(|p| p.starts_with(d))
                || self.arg_paths.iter().any(|p| p.starts_with(d))
                || self
                    .cmdlines
                    .iter()
                    .flatten()
                    .any(|a| names(a.as_bytes(), needle))
        })
    }

    /// Whether a process named `comm` (for example `cargo`, `rustc`) runs. An incomplete scan
    /// says yes.
    pub fn runs(&self, comm: &str) -> bool {
        !self.complete || self.comms.iter().any(|c| c == comm)
    }

    /// Whether a process named one of `tools` (or whose name could not be read) works at or
    /// below `dir`, or hides its cwd. `dir` is compared as given and resolved through links.
    /// An incomplete scan says yes.
    pub fn tool_in(&self, dir: &Path, tools: &[&str]) -> bool {
        if !self.complete {
            return true;
        }
        let mut forms = vec![dir.to_path_buf()];
        if let Ok(real) = dir.canonicalize()
            && real != dir
        {
            forms.push(real);
        }
        self.workdirs.iter().any(|w| {
            let unknown = w.names.is_empty();
            let tool = unknown || w.names.iter().any(|n| tools.contains(&n.as_str()));
            match &w.cwd {
                None => tool,
                Some(cwd) => tool && forms.iter().any(|d| cwd.starts_with(d)),
            }
        })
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
            let _ = tx.send(scan_in(&root, uid, FD_CAP, &Origin::from_env()));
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

/// The scan itself; `fd_cap` fd links at most; bare program names are looked up in `origin`.
pub fn scan_in(proc_root: &Path, uid: u32, fd_cap: usize, origin: &Origin) -> InUse {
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
    for entry in rd {
        let entry = match entry {
            Ok(e) => e,
            // D147: a /proc listing error may hide a process.
            Err(e) => {
                note(&mut out, format!("{}: {e}", proc_root.display()));
                continue;
            }
        };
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
        read_process(&dir, uid, origin, &mut out, &mut fds_left);
    }
    out
}

/// A path an argument names: the whole argument when absolute, else the absolute part after
/// the first `=` (`--manifest-path=/a/Cargo.toml`).
fn arg_path(arg: &[u8]) -> Option<&Path> {
    let p = if arg.starts_with(b"/") {
        arg
    } else {
        let i = arg.iter().position(|b| *b == b'=')?;
        let rest = &arg[i + 1..];
        if !rest.starts_with(b"/") {
            return None;
        }
        rest
    };
    Some(Path::new(std::ffi::OsStr::from_bytes(p)))
}

/// `p` with its longest existing ancestor resolved through links (the rest kept as written);
/// None when that changes nothing.
fn resolved(p: &Path) -> Option<PathBuf> {
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    let mut at = p;
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut out = real;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return (out != p).then_some(out);
        }
        tail.push(at.file_name()?);
        at = at.parent()?;
    }
}

/// The top folder of `p` is `/usr`, `/bin`, `/sbin` or `/lib*`.
fn under_system(p: &Path) -> bool {
    use std::path::Component;
    let mut c = p.components();
    if c.next() != Some(Component::RootDir) {
        return false;
    }
    match c.next() {
        Some(Component::Normal(n)) => {
            let n = n.as_bytes();
            n == b"usr" || n == b"bin" || n == b"sbin" || n.starts_with(b"lib")
        }
        _ => false,
    }
}

/// D149: whether the command line of a kernel-marked process (its cwd, exe and fds hidden)
/// proves where it came from: `argv[0]` is absolute, or a bare name that `origin`'s `PATH`
/// resolves under `/usr`, `/bin`, `/sbin` or `/lib*`; never under `$HOME`; and no argument
/// that is not an option is a relative path (which would name something below the hidden
/// cwd), also not as an option's `=` value (`--import=./x.js`). Returns the program's path (resolved through links), which then counts as a used
/// path, so a program under a candidate still marks it used; or why not.
pub fn plain_start(args: &[OsString], origin: &Origin) -> Result<PathBuf, &'static str> {
    let Some(first) = args.first() else {
        return Err("no command line");
    };
    let b = first.as_bytes();
    let prog = if b.starts_with(b"/") {
        PathBuf::from(first)
    } else if b.contains(&b'/') {
        return Err("started by a relative path");
    } else {
        let found = origin
            .path_dirs
            .iter()
            .map(|d| d.join(first))
            .find(|p| p.is_file())
            .ok_or("a bare program name not found in PATH")?;
        let real = found
            .canonicalize()
            .map_err(|_| "a bare program name that does not resolve")?;
        if !under_system(&real) {
            return Err("a bare program name outside /usr, /bin, /sbin and /lib*");
        }
        real
    };
    let real = prog.canonicalize().unwrap_or_else(|_| prog.clone());
    if let Some(home) = &origin.home {
        let home_real = home.canonicalize().unwrap_or_else(|_| home.clone());
        if [&prog, &real]
            .iter()
            .any(|p| p.starts_with(home) || p.starts_with(&home_real))
        {
            return Err("a program under $HOME");
        }
    }
    let relative = args[1..].iter().any(|a| {
        let a = a.as_bytes();
        if !a.starts_with(b"-") {
            return !a.starts_with(b"/");
        }
        // `--import=./target/x.js` names a file below the hidden cwd as well.
        a.iter().position(|b| *b == b'=').is_some_and(|i| {
            let v = &a[i + 1..];
            v.contains(&b'/') && !v.starts_with(b"/")
        })
    });
    if relative {
        return Err("a relative path argument");
    }
    Ok(real)
}

/// The first word of a process name: node retitles its process, so comm and argv[0] may read
/// `npm install` while the tool is `npm`.
fn first_word(name: &str) -> String {
    name.split(' ').next().unwrap_or_default().to_owned()
}

/// The process ended while it was read.
fn gone(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// Adds one process. A part of it that exists but cannot be read makes the scan incomplete,
/// with one exception for a permission refusal the kernel explains (D-DC1-1): `status` (always
/// readable) shows the process changed ids at exec (setuid/setgid, e.g. ssh-agent), holds
/// capabilities (`systemd --user`), or its entries belong to another owner (made itself
/// non-dumpable, e.g. gpg-agent) AND its command line passes [`plain_start`] (D148, D149).
/// Such a process counts with what stays readable (its command line and program) and is logged
/// as protected. A refusal without such a mark, an unreadable command line or one that does
/// not pass keeps the scan incomplete: a non-dumpable server started as `./x` or
/// `node server.js` from a worktree may hold that worktree through its hidden cwd.
fn read_process(dir: &Path, uid: u32, origin: &Origin, out: &mut InUse, fds_left: &mut usize) {
    let mut refused: Vec<&'static str> = Vec::new();
    let mut args: Vec<OsString> = Vec::new();
    let mut failed = |out: &mut InUse, what: &'static str, e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            if !refused.contains(&what) {
                refused.push(what);
            }
        } else {
            note(out, format!("{}/{what}: {e}", dir.display()));
        }
    };
    // Some(None): the cwd exists but could not be read; None: no cwd (a zombie, or gone).
    let mut cwd: Option<Option<PathBuf>> = None;
    for link in ["cwd", "root", "exe"] {
        match std::fs::read_link(dir.join(link)) {
            Ok(p) => {
                let p = clean(p);
                if link == "cwd" {
                    cwd = Some(Some(p.clone()));
                }
                out.paths.push(p);
            }
            // A kernel thread has no exe; a zombie no cwd.
            Err(e) if gone(&e) => {}
            Err(e) => {
                if link == "cwd" {
                    cwd = Some(None);
                }
                failed(out, link, e);
            }
        }
    }
    match std::fs::read(dir.join("cmdline")) {
        Ok(c) => {
            args = c
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| std::ffi::OsStr::from_bytes(a).to_os_string())
                .collect();
            for a in &args {
                if let Some(real) = arg_path(a.as_bytes()).and_then(resolved) {
                    out.arg_paths.push(real);
                }
            }
            if !args.is_empty() {
                out.cmdlines.push(args.clone());
            }
        }
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "cmdline", e),
    }
    let mut names: Vec<String> = Vec::new();
    match std::fs::read_to_string(dir.join("comm")) {
        Ok(c) => {
            let c = c.trim_end_matches('\n').to_string();
            names.push(first_word(&c));
            out.comms.push(c);
        }
        Err(e) if gone(&e) => {}
        Err(e) => failed(out, "comm", e),
    }
    if let Some(first) = args.first().and_then(|a| Path::new(a).file_name()) {
        names.push(first_word(&first.to_string_lossy()));
    }
    if let Some(cwd) = cwd {
        out.workdirs.push(Workdir { names, cwd });
    }
    match std::fs::read_dir(dir.join("fd")) {
        Ok(rd) => {
            for e in rd {
                // D147: an fd that cannot be listed or read may be the one holding a target;
                // one closed meanwhile is gone.
                let e = match e {
                    Ok(e) => e,
                    Err(e) if gone(&e) => continue,
                    Err(e) => {
                        failed(out, "fd", e);
                        continue;
                    }
                };
                if *fds_left == 0 {
                    note(out, "more open files than the scan reads".into());
                    return;
                }
                *fds_left -= 1;
                match std::fs::read_link(e.path()) {
                    Ok(p) if p.is_absolute() => out.paths.push(clean(p)),
                    // socket:[…], pipe:[…], anon_inode:… name no file.
                    Ok(_) => {}
                    Err(e) if gone(&e) => {}
                    Err(e) => failed(out, "fd", e),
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
    let comm = || {
        std::fs::read_to_string(dir.join("comm"))
            .unwrap_or_default()
            .trim_end()
            .to_string()
    };
    match explained {
        Some(mark) => match plain_start(&args, origin) {
            Ok(prog) => {
                out.paths.push(prog);
                if out.protected.len() < MAX_REASONS {
                    out.protected.push(format!("{pid} {} ({mark})", comm()));
                }
            }
            Err(_) if plain_helper(&args, dir, uid, origin) => {
                if out.protected.len() < MAX_REASONS {
                    out.protected
                        .push(format!("{pid} {} ({mark}, helper)", comm()));
                }
            }
            // The command line is not logged (it may hold secrets): the reason only.
            Err(why) => note(out, format!("{pid} {} ({mark}): {why}", comm())),
        },
        None => note(
            out,
            format!(
                "{pid}: {} refused without a set-id, capability or non-dumpable mark",
                refused.join(",")
            ),
        ),
    }
}

/// D-DC1-9 (narrows D149 for one case): systemd titles its helper processes `(sd-pam)`: a
/// command line of one word in parentheses, naming no path. Such a kernel-marked process
/// counts as plain only when its parent (`PPid`) is ours and is the user's systemd manager:
/// its command line is exactly `<systemd> --user` with `<systemd>` one of [`SYSTEMD`], and it
/// passes [`plain_start`]. Any other plain parent (a terminal's shell) does not vouch for it.
/// Without this, `(sd-pam)` of every systemd login would keep every scan incomplete for good.
fn plain_helper(args: &[OsString], dir: &Path, uid: u32, origin: &Origin) -> bool {
    let [title] = args else {
        return false;
    };
    let t = title.as_bytes();
    let titled = t.len() > 2
        && t.starts_with(b"(")
        && t.ends_with(b")")
        && t[1..t.len() - 1]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@:".contains(b));
    if !titled {
        return false;
    }
    let (Some(proc_root), Ok(status)) = (dir.parent(), std::fs::read_to_string(dir.join("status")))
    else {
        return false;
    };
    let ppid = status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "0" && p.bytes().all(|b| b.is_ascii_digit()));
    let Some(ppid) = ppid else {
        return false;
    };
    let parent = proc_root.join(ppid);
    if std::fs::metadata(&parent).map(|m| m.uid()).ok() != Some(uid) {
        return false;
    }
    let Ok(c) = std::fs::read(parent.join("cmdline")) else {
        return false;
    };
    let pargs: Vec<OsString> = c
        .split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| std::ffi::OsStr::from_bytes(a).to_os_string())
        .collect();
    let [prog, mode] = pargs.as_slice() else {
        return false;
    };
    SYSTEMD.iter().any(|s| prog.as_bytes() == s.as_bytes())
        && mode.as_bytes() == b"--user"
        && plain_start(&pargs, origin).is_ok()
}

/// Where the systemd binary lives on the distributions vr-ide runs on.
const SYSTEMD: [&str; 3] = [
    "/usr/lib/systemd/systemd",
    "/lib/systemd/systemd",
    "/usr/bin/systemd",
];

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
