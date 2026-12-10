//! The one settings file vr-ide writes for a claude session that has a workspace grant (P4-6).
//!
//! A claude session with a grant gets `--settings <state>/ai-usage/<stem>.json`, a file holding
//! the PreToolUse hook `'<exe>' hook-roots '<roots file>'` and the `Read`/`Edit` allows for the
//! grant's roots, next to the roots file ([`super::roots::RootsFile`]) the hook reads. A session
//! without a grant gets no file.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::json;

use crate::cli::AI_ROOTS_HOOK;
use crate::time::now_secs;

/// The folder under the state folder holding every session's settings and roots file.
pub const DIR: &str = "ai-usage";
/// At most this many names are looked at by the startup sweep (SEC-39).
pub const SWEEP_LIMIT: usize = 1000;
/// A dead-looking window's files stay this long (seconds) after their last change: the pid may
/// belong to another pid namespace or host sharing the state folder.
pub const SWEEP_AGE: i64 = 86_400;

const SETTINGS_EXT: &str = ".json";
/// Reports of earlier versions: swept with the rest, never written.
const REPORT_EXT: &str = ".report";
const TEMP_MARK: &str = ".tmp";

pub(crate) fn write_at(dir: &OwnedFd, name: &str, body: &[u8]) -> io::Result<()> {
    let tmp = format!("{name}{TEMP_MARK}{}", std::process::id());
    let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, tmp.as_str(), flags, Mode::RUSR | Mode::WUSR)?;
    let mut f = File::from(fd);
    let res = f
        .write_all(body)
        .and_then(|()| f.sync_all())
        .and_then(|()| rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(io::Error::from));
    if res.is_err() {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
    }
    res
}

/// Replaces an open session's roots file (P4-6) with `body`, atomically: `path` must be
/// `<state>/ai-usage/<stem>.roots` in the private folder, and the session's settings file must
/// still be there (a closed session's roots file is never made again).
pub(crate) fn rewrite_roots(path: &Path, body: &[u8]) -> io::Result<()> {
    let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    let stem = name
        .strip_suffix(super::roots::ROOTS_EXT)
        .ok_or_else(refused)?;
    let parent = path.parent().ok_or_else(refused)?;
    if !path.is_absolute()
        || !is_stem(stem)
        || parent.file_name().and_then(|n| n.to_str()) != Some(DIR)
    {
        return Err(refused());
    }
    let dir = open_private_dir(parent)?;
    let settings = rustix::fs::statat(
        &dir,
        format!("{stem}{SETTINGS_EXT}").as_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    )?;
    if FileType::from_raw_mode(settings.st_mode) != FileType::RegularFile {
        return Err(refused());
    }
    write_at(&dir, name, body)
}

/// A real folder (not a link) owned by this user with no group / other bits.
fn open_private_dir(dir: &Path) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::open(dir, flags, Mode::empty())?;
    let st = rustix::fs::fstat(&fd)?;
    if st.st_uid != rustix::process::geteuid().as_raw() || st.st_mode & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(fd)
}

/// Makes `dir` a real folder of this user without group / other bits, or says why not.
fn secure(dir: &Path) -> Result<(), ()> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::open(dir, flags, Mode::empty()).map_err(|_| ())?;
    let st = rustix::fs::fstat(&fd).map_err(|_| ())?;
    if st.st_uid != rustix::process::geteuid().as_raw() {
        return Err(());
    }
    if st.st_mode & 0o077 != 0 {
        rustix::fs::fchmod(&fd, Mode::RWXU).map_err(|_| ())?;
    }
    Ok(())
}

/// `<digits>-<digits>-<32 lowercase hex>`.
fn is_stem(s: &str) -> bool {
    let mut parts = s.split('-');
    let digits = |p: Option<&str>, max: usize| {
        p.is_some_and(|p| !p.is_empty() && p.len() <= max && p.bytes().all(|c| c.is_ascii_digit()))
    };
    digits(parts.next(), 10)
        && digits(parts.next(), 20)
        && parts.next().is_some_and(|h| {
            h.len() == 32 && h.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        })
        && parts.next().is_none()
}

/// POSIX single quoting: the shell gives `s` back as one word, whatever it holds.
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A session's settings file; dropping this removes it (the session closed or started again
/// with a new one).
#[derive(Debug)]
pub struct SessionFiles {
    pub settings: PathBuf,
    /// The argv items naming the channel, put before the tool's own arguments: claude
    /// `--settings <settings>`.
    pub args: Vec<OsString>,
    /// The workspace grant's roots file (P4-6); `None`: no grant.
    pub roots: Option<super::roots::RootsFile>,
    /// A grant was asked for and its roots file could not be made: the session starts
    /// without it.
    pub grant_failed: bool,
}

impl Drop for SessionFiles {
    fn drop(&mut self) {
        // remove_file never follows a link.
        let _ = std::fs::remove_file(&self.settings);
    }
}

/// A path that goes into the hook command: valid UTF-8, absolute, without control
/// characters or backslashes (some shells read `\` inside single quotes).
fn command_path(p: &Path) -> Result<&str, &'static str> {
    p.to_str()
        .filter(|s| p.is_absolute() && !s.chars().any(|c| c.is_control() || c == '\\'))
        .ok_or("vr-ide path unusable")
}

/// SEC-22: makes `<state>/ai-usage/` (0700, real folder of this user) and a new settings file
/// in it for a claude session with the workspace grant `roots` (P4-6): a roots file holding it
/// next to the settings file, `Read`/`Edit` allows for its roots ([`super::roots::allow_rules`])
/// in `permissions.allow` and the PreToolUse hook `'<exe>' hook-roots '<roots file>'`. `exe`
/// must be an absolute, existing regular file, not one replaced since start (` (deleted)`). A
/// roots file that cannot be made leaves all three out (`grant_failed`).
pub fn prepare_claude_granted(
    state: &Path,
    exe: &Path,
    roots: &super::roots::Grant,
) -> Result<SessionFiles, &'static str> {
    let exe_text = command_path(exe)?;
    if exe_text.ends_with(" (deleted)") || !std::fs::metadata(exe).is_ok_and(|m| m.is_file()) {
        return Err("vr-ide path unusable");
    }
    command_path(state).map_err(|_| "state folder path unusable")?;
    const DIR_UNUSABLE: &str = "session folder unusable";
    let dir_path = state.join(DIR);
    crate::recovery::create_private_dir(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    // Drops group / other bits, refuses a link or another owner.
    secure(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    let dir = open_private_dir(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let stem = format!(
        "{}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed),
        random_hex().ok_or("no random bytes")?
    );
    let settings_name = format!("{stem}{SETTINGS_EXT}");
    let settings = dir_path.join(&settings_name);
    // The roots file first, so its path can go into the hook command; dropped (and removed)
    // with the files on any later failure.
    let mut grant_failed = false;
    let mut roots_file = None;
    let mut hook = None;
    let name = format!("{stem}{}", super::roots::ROOTS_EXT);
    match super::roots::RootsFile::create(&dir, &dir_path, &name, roots) {
        Ok(f) => match command_path(&f.path) {
            Ok(text) => {
                hook = Some(format!(
                    "{} {AI_ROOTS_HOOK} {}",
                    shell_quote(exe_text),
                    shell_quote(text)
                ));
                roots_file = Some(f);
            }
            Err(_) => grant_failed = true,
        },
        Err(_) => grant_failed = true,
    }
    let mut body = json!({});
    if let (Some(f), Some(hook)) = (&roots_file, &hook) {
        body["permissions"] = json!({ "allow": super::roots::allow_rules(&f.start) });
        body["hooks"] = json!({ "PreToolUse": [super::roots::hook_entry(hook)] });
    }
    let args = vec![OsString::from("--settings"), settings.clone().into()];
    let body = body.to_string();
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(&dir, settings_name.as_str(), flags, Mode::RUSR | Mode::WUSR)
        .map_err(|_| DIR_UNUSABLE)?;
    let files = SessionFiles {
        settings,
        args,
        roots: roots_file,
        grant_failed,
    };
    rustix::fs::fchmod(&fd, Mode::RUSR | Mode::WUSR).map_err(|_| DIR_UNUSABLE)?;
    File::from(fd)
        .write_all(body.as_bytes())
        .map_err(|_| DIR_UNUSABLE)?;
    Ok(files)
}

/// 32 lowercase hex characters from the OS.
fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        match rustix::rand::getrandom(&mut bytes[filled..], rustix::rand::GetRandomFlags::empty()) {
            Ok(0) => return None,
            Ok(n) => filled += n,
            Err(Errno::INTR) => {}
            Err(_) => return None,
        }
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// SEC-22, SEC-39: removes the session files of vr-ide windows that ended: their pid is not a
/// live process of this user and the newest file of their stem is older than [`SWEEP_AGE`].
/// Looks at no more than [`SWEEP_LIMIT`] names; nothing is followed.
pub fn sweep(state: &Path) {
    let Ok(dir) = open_private_dir(&state.join(DIR)) else {
        return;
    };
    let Ok(entries) = rustix::fs::Dir::read_from(&dir) else {
        return;
    };
    let me = std::process::id();
    let candidates: Vec<String> = entries
        .take(SWEEP_LIMIT)
        .map_while(Result::ok)
        .filter_map(|e| e.file_name().to_str().ok().map(str::to_owned))
        .filter(|n| owner_pid(n).is_some_and(|pid| pid != me && !alive(pid)))
        .collect();
    // The newest file of each stem: a live window this pid namespace cannot see (a container,
    // a state folder on a network share) keeps its files recent; idle ones go after a day.
    let mut newest: std::collections::HashMap<&str, i64> = Default::default();
    for name in &candidates {
        // `st_mtime` is narrower than i64 on some targets.
        #[allow(clippy::useless_conversion)]
        let mtime = rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_or(i64::MAX, |st| i64::from(st.st_mtime));
        let e = newest.entry(stem_of(name)).or_insert(i64::MIN);
        *e = (*e).max(mtime);
    }
    let cutoff = now_secs() - SWEEP_AGE;
    for name in &candidates {
        if newest.get(stem_of(name)).is_some_and(|&t| t < cutoff) {
            let _ = rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
        }
    }
}

fn stem_of(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// The vr-ide pid a session file name starts with: `<stem>.json`, `<stem>.report` (earlier
/// versions), `<stem>.roots` (P4-6) or a writer's `<stem>.report.tmp<pid>` /
/// `<stem>.roots.tmp<pid>`.
fn owner_pid(name: &str) -> Option<u32> {
    let (stem, rest) = name.split_at(name.find('.')?);
    if !is_stem(stem) {
        return None;
    }
    let temp = [REPORT_EXT, super::roots::ROOTS_EXT].iter().any(|ext| {
        rest.strip_prefix(ext)
            .and_then(|r| r.strip_prefix(TEMP_MARK))
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    });
    if !(rest == SETTINGS_EXT || rest == REPORT_EXT || rest == super::roots::ROOTS_EXT || temp) {
        return None;
    }
    stem.split('-').next()?.parse().ok()
}

/// A live process this user may signal; one of another user does not count.
fn alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}
