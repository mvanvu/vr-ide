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

/// One root per line, hex-encoded (a path may hold a newline).
fn encode(roots: &[PathBuf]) -> String {
    roots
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
        .collect()
}

fn decode(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|l| {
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
        .take(MAX_ROOTS)
        .collect()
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
/// `alive` says are gone are removed. A missing registry is empty.
pub fn open_roots(state: &Path, alive: &dyn Fn(u32) -> bool) -> Vec<PathBuf> {
    let dir = state.join(OPEN_DIR);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for e in rd.flatten() {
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
        for r in decode(&text.unwrap_or_default()) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out.sort();
    out
}
