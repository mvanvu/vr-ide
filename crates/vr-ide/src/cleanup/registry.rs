//! Which local folders the open vr-ide windows hold (SEC-C5, m5): each window keeps
//! `<state>/cleanup/open/<pid>` with its local roots, rewritten (atomically, 0600, never through
//! a link) when they change. A cleanup pass of any window reads every entry whose process is
//! alive and never lists or removes what lies in or around those roots; entries of dead
//! processes are ignored (and removed).

use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

/// The registry folder below the cleanup folder.
pub const OPEN_DIR: &str = "open";
/// Roots kept per entry, at most.
pub const MAX_ROOTS: usize = 256;

/// The line that stands for roots left out (more than [`MAX_ROOTS`]).
const MORE: &str = "*";

/// One root per line, hex-encoded (a path may hold a newline); [`MORE`] when some were left
/// out, so readers know the list is not whole.
fn encode(roots: &[PathBuf]) -> String {
    let mut out: String = roots
        .iter()
        .take(MAX_ROOTS)
        .map(|r| {
            let mut s: String = r
                .as_os_str()
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            s.push('\n');
            s
        })
        .collect();
    if roots.len() > MAX_ROOTS {
        out.push_str(MORE);
        out.push('\n');
    }
    out
}

/// The roots of an entry; None when a line is not a root (damaged, or [`MORE`]).
fn decode(text: &str) -> Option<Vec<PathBuf>> {
    text.lines()
        .map(|l| {
            if l.is_empty() || l.len() % 2 != 0 {
                return None;
            }
            let bytes: Option<Vec<u8>> = (0..l.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(l.get(i..i + 2)?, 16).ok())
                .collect();
            let p = PathBuf::from(OsStr::from_bytes(&bytes?));
            p.is_absolute().then_some(p)
        })
        .collect()
}

/// The local roots of every live window, and whether the registry was read in full.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenRoots {
    pub roots: Vec<PathBuf>,
    /// Every entry was read. When not, a window's roots may be missing.
    pub complete: bool,
}

impl OpenRoots {
    /// Whether a project item at `path` must be left alone: it lies in or around an open
    /// root, or the registry was not read in full, which blocks every project item (SEC-C5,
    /// fail closed like an incomplete process scan). Both sides are compared as given and
    /// resolved through links, so a root or an item named through a link still matches.
    pub fn holds(&self, path: &Path) -> bool {
        if !self.complete {
            return true;
        }
        let items = forms(path);
        self.roots.iter().any(|r| {
            let roots = forms(r);
            items
                .iter()
                .any(|p| roots.iter().any(|r| p.starts_with(r) || r.starts_with(p)))
        })
    }

    /// Adds `root` when it is not listed yet.
    pub fn add(&mut self, root: &Path) {
        if !self.roots.iter().any(|r| r == root) {
            self.roots.push(root.to_path_buf());
        }
    }
}

/// `p` as given, and resolved through links when that differs.
fn forms(p: &Path) -> Vec<PathBuf> {
    let mut out = vec![p.to_path_buf()];
    if let Ok(real) = p.canonicalize()
        && real != p
    {
        out.push(real);
    }
    out
}

/// Writes the entry of process `pid` in the cleanup folder `state`.
pub fn write_entry(state: &Path, pid: u32, roots: &[PathBuf]) -> io::Result<()> {
    let dir = state.join(OPEN_DIR);
    super::fsx::ensure_state_dir(&dir)?;
    let tmp = dir.join(format!(".{pid}.tmp"));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
            .open(&tmp)?;
        f.write_all(encode(roots).as_bytes())?;
    }
    std::fs::rename(&tmp, dir.join(pid.to_string()))
}

/// Whether process `pid` exists (EPERM: it does, as another user's).
pub fn pid_alive(pid: u32) -> bool {
    let Some(p) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return false;
    };
    match rustix::process::test_kill_process(p) {
        Ok(()) => true,
        Err(e) => e == rustix::io::Errno::PERM,
    }
}

/// The roots of every live window, from the cleanup folder `state`; entries of processes
/// `alive` says are gone are removed. A missing registry is empty and complete; any other
/// error, or an entry that cannot be read or decoded, makes the answer incomplete.
pub fn open_roots(state: &Path, alive: &dyn Fn(u32) -> bool) -> OpenRoots {
    let dir = state.join(OPEN_DIR);
    let mut out = OpenRoots {
        roots: Vec::new(),
        complete: true,
    };
    let rd = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return out,
        Err(_) => {
            out.complete = false;
            return out;
        }
    };
    for e in rd {
        let Ok(e) = e else {
            out.complete = false;
            continue;
        };
        let Some(pid) = e
            .file_name()
            .to_str()
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if !alive(pid) {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        let text = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
            .open(e.path())
            .and_then(io::read_to_string);
        match text.map(|t| decode(&t)) {
            Ok(Some(roots)) => {
                for r in &roots {
                    out.add(r);
                }
            }
            // The window closed meanwhile.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(None) | Err(_) => out.complete = false,
        }
    }
    out.roots.sort();
    out
}
