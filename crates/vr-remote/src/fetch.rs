//! Helper download (D34, SEC-R2 download side).
//!
//! Only a helper whose sha256 and size come from the committed release manifest of this crate
//! version is ever downloaded, and only from the release URL compiled in below. The transport is
//! not trusted: the local `curl` fetches into a fresh temp file in a private cache folder, and the
//! file becomes `vr-server` only after its size and sha256 equal the compiled values. Nothing
//! unverified is kept. The URL, hash and size never come from a server, a file or the network.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use sha2::{Digest, Sha256};

use crate::builds::{self, CompiledBuild, ConnectError, ManifestKind};

/// curl's `--max-time`; vr-ide stops curl itself a little after it.
pub const MAX_TIME: Duration = Duration::from_secs(300);

const RELEASE_BASE: &str = "https://github.com/mvanvu/vr-ide/releases/download";
const HELPER: &str = "vr-server";
const TEMP_PREFIX: &str = ".vr-server.dl.";
/// Used only when `PATH` is unset.
const FALLBACK_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const POLL: Duration = Duration::from_millis(50);
/// Temp files older than this are leftovers of a killed vr-ide, never a running download.
const STALE_TEMP: Duration = Duration::from_secs(900);

/// How to fetch. `release` is what the app uses; tests point `curl` at a fake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchOptions {
    /// Must be `https://`.
    pub url: String,
    /// `None`: no curl was found (`NoCurl`).
    pub curl: Option<PathBuf>,
    pub max_time: Duration,
}

impl FetchOptions {
    pub fn release(triple: &str) -> Self {
        let path = std::env::var_os("PATH");
        FetchOptions {
            url: release_url(triple),
            curl: find_curl(Some(path.as_deref().unwrap_or(OsStr::new(FALLBACK_PATH)))),
            max_time: MAX_TIME,
        }
    }
}

/// `https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>`.
pub fn release_url(triple: &str) -> String {
    format!(
        "{RELEASE_BASE}/v{}/{HELPER}-{triple}",
        env!("CARGO_PKG_VERSION")
    )
}

/// The first executable regular file named `curl` in an absolute entry of `path_env`. Relative and
/// empty entries are skipped: they would make the current folder pick the program.
pub fn find_curl(path_env: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path_env?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("curl"))
        .find(|c| fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// The complete curl argv. `--disable` must stay first so `~/.curlrc` cannot loosen the checks;
/// HTTPS only, also for redirects; the size cap and time limit bound what a hostile server costs.
pub fn curl_argv(url: &str, size: u64, max_secs: u64) -> Vec<OsString> {
    let mut argv: Vec<OsString> = [
        "--disable",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--tlsv1.2",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--max-filesize",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    argv.push(size.to_string().into());
    argv.push("--max-time".into());
    argv.push(max_secs.to_string().into());
    argv.push("--output".into());
    // curl writes to its stdout, which is the temp file vr-ide holds open: it never opens a path.
    argv.push("-".into());
    argv.push("--url".into());
    argv.push(url.into());
    argv
}

/// The downloader `builds::helper_for` uses: release builds of the compiled table only (dev hashes
/// never download), from the pinned URL with the curl found on `PATH`.
pub fn fetch_helper(
    build: &CompiledBuild,
    dest: &Path,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), ConnectError> {
    if builds::manifest_kind() != ManifestKind::Release
        || !builds::compiled_builds().contains(build)
    {
        return Err(ConnectError::NoHelperBuild);
    }
    fetch_with(
        &FetchOptions::release(build.triple),
        build,
        dest,
        progress,
        cancel,
    )
}

/// Downloads `build` to `dest`, which must be `builds::cache_path` of some cache folder. On `Ok`
/// the file at `dest` held exactly the compiled bytes when it was renamed there (mode 0500).
pub fn fetch_with(
    opts: &FetchOptions,
    build: &CompiledBuild,
    dest: &Path,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), ConnectError> {
    let result = fetch_inner(opts, build, dest, progress, cancel);
    // Event, triple, size and error kind only (SEC-R26): no path, URL text or curl output.
    match &result {
        Ok(()) => tracing::info!(
            triple = build.triple,
            size = build.size,
            "helper download verified"
        ),
        Err(e) => tracing::warn!(
            triple = build.triple,
            error = error_kind(e),
            "helper download failed"
        ),
    }
    result
}

fn fetch_inner(
    opts: &FetchOptions,
    build: &CompiledBuild,
    dest: &Path,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), ConnectError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(ConnectError::Cancelled);
    }
    check_url(&opts.url)?;
    let (base, parts) = split_dest(dest, build)?;
    let curl = opts.curl.as_deref().ok_or(ConnectError::NoCurl)?;
    let dir_path = dest.parent().ok_or_else(bad_dest)?;

    let dir = open_private_dirs(&base, &parts)?;
    same_dir(&dir, dir_path)?;
    remove_stale_temps(&dir, dir_path);
    let temp = Temp::create(&dir)?;
    let argv = curl_argv(&opts.url, build.size, opts.max_time.as_secs().max(1));

    progress(0, build.size);
    let child = Command::new(curl)
        .args(&argv)
        .current_dir(dir_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(temp.file.try_clone().map_err(|_| {
            failed("could not hand the download file to curl")
        })?))
        // curl's own text could carry server-chosen bytes; the exit code says enough.
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ConnectError::NoCurl,
            _ => failed("could not start curl"),
        })?;
    // Declared after `temp`, so it is dropped (killed and reaped) before the temp file goes.
    let mut child = Running(child);

    let deadline =
        Instant::now() + opts.max_time + opts.max_time.div_f32(10.0).max(Duration::from_secs(1));
    let mut last = 0;
    let status = loop {
        let exited = child
            .0
            .try_wait()
            .map_err(|_| failed("lost track of curl"))?;
        let got = rustix::fs::fstat(&temp.file).map_or(0, |s| s.st_size.max(0) as u64);
        if got != last {
            last = got;
            progress(got.min(build.size), build.size);
        }
        if got > build.size {
            return Err(ConnectError::DownloadMismatch);
        }
        if let Some(status) = exited {
            break status;
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(ConnectError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(failed("timed out"));
        }
        std::thread::sleep(POLL);
    };
    match status.code() {
        Some(0) => {}
        // --max-filesize: the server announced more bytes than the helper has.
        Some(63) => return Err(ConnectError::DownloadMismatch),
        Some(code) => return Err(failed(curl_reason(code))),
        None => return Err(failed("curl was stopped by a signal")),
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(ConnectError::Cancelled);
    }
    temp.verify(&dir, build)?;
    // Right before the rename: the folder is still a private one of ours, and still the one at
    // the cache path (R4 review).
    check_private(&dir)?;
    same_dir(&dir, dir_path)?;
    temp.keep_as(&dir, HELPER)
}

/// Kills and reaps curl on every early return.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

/// The download target: created by vr-ide (O_EXCL, 0600) so the name is ours, removed on drop
/// unless it was renamed to `vr-server`.
struct Temp<'a> {
    dir: &'a OwnedFd,
    name: String,
    file: File,
    kept: bool,
}

impl<'a> Temp<'a> {
    fn create(dir: &'a OwnedFd) -> Result<Self, ConnectError> {
        for _ in 0..4 {
            let mut raw = [0u8; 8];
            rustix::rand::getrandom(&mut raw, rustix::rand::GetRandomFlags::empty())
                .map_err(|_| failed("no random source"))?;
            let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            let name = format!("{TEMP_PREFIX}{hex}");
            match rustix::fs::openat(
                dir,
                name.as_str(),
                OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => {
                    return Ok(Temp {
                        dir,
                        name,
                        file: File::from(fd),
                        kept: false,
                    });
                }
                Err(Errno::EXIST) => continue,
                Err(_) => break,
            }
        }
        Err(failed(
            "could not create the download file in the helper cache folder",
        ))
    }

    /// The name still points at the file vr-ide created, it is a regular single-link file of ours,
    /// and its bytes have exactly the compiled size and sha256.
    fn verify(&self, dir: &OwnedFd, build: &CompiledBuild) -> Result<(), ConnectError> {
        let mismatch = ConnectError::DownloadMismatch;
        let mine = rustix::fs::fstat(&self.file).map_err(|_| mismatch.clone())?;
        let named = rustix::fs::statat(dir, self.name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|_| mismatch.clone())?;
        if (named.st_dev, named.st_ino) != (mine.st_dev, mine.st_ino)
            || FileType::from_raw_mode(mine.st_mode) != FileType::RegularFile
            || mine.st_uid != euid()
            || mine.st_nlink != 1
            || mine.st_size.max(0) as u64 != build.size
        {
            return Err(mismatch);
        }
        // curl wrote through a dup of this descriptor, so the shared offset is at the end.
        (&self.file)
            .seek(SeekFrom::Start(0))
            .map_err(|_| mismatch.clone())?;
        let mut bytes = Vec::with_capacity(usize::try_from(build.size).unwrap_or(0));
        (&self.file)
            .take(build.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| mismatch.clone())?;
        if bytes.len() as u64 != build.size
            || <[u8; 32]>::from(Sha256::digest(&bytes)) != build.sha256
        {
            return Err(mismatch);
        }
        rustix::fs::fchmod(&self.file, Mode::from_raw_mode(0o500))
            .map_err(|_| failed("could not store the helper"))
    }

    fn keep_as(mut self, dir: &OwnedFd, name: &str) -> Result<(), ConnectError> {
        rustix::fs::renameat(dir, self.name.as_str(), dir, name)
            .map_err(|_| failed("could not store the helper"))?;
        self.kept = true;
        Ok(())
    }
}

impl Drop for Temp<'_> {
    fn drop(&mut self) {
        if !self.kept {
            let _ = rustix::fs::unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
        }
    }
}

fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

fn failed(why: &str) -> ConnectError {
    ConnectError::DownloadFailed { why: why.into() }
}

fn unsafe_cache() -> ConnectError {
    failed("the helper cache folder is not a private folder owned by you")
}

fn bad_dest() -> ConnectError {
    failed("the helper cache path is not the expected one")
}

fn check_url(url: &str) -> Result<(), ConnectError> {
    let ok = url.len() > "https://".len()
        && url.starts_with("https://")
        && url.bytes().all(|b| b > b' ' && b != 0x7f);
    if ok {
        Ok(())
    } else {
        Err(failed("the helper URL is not an HTTPS address"))
    }
}

/// `dest` must be exactly `<base>/vr-ide/server/<version id>/<triple>/vr-server`; returns the base
/// and the four folder names beneath it.
fn split_dest(dest: &Path, build: &CompiledBuild) -> Result<(PathBuf, [String; 4]), ConnectError> {
    let base = dest
        .ancestors()
        .nth(5)
        .filter(|b| b.is_absolute())
        .ok_or_else(bad_dest)?;
    if builds::cache_path(base, build) != dest {
        return Err(bad_dest());
    }
    Ok((
        base.to_path_buf(),
        [
            "vr-ide".into(),
            "server".into(),
            builds::version_id(&build.sha256),
            build.triple.into(),
        ],
    ))
}

/// Opens the user's cache folder (symlinks allowed there: `~/.cache` may live on another disk),
/// which must be ours and not writable by others, then each folder beneath it without following
/// symlinks, creating them 0700 and tightening a loose one of ours.
fn open_private_dirs(base: &Path, parts: &[String; 4]) -> Result<OwnedFd, ConnectError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let base_fd = match rustix::fs::openat(CWD, base, flags, Mode::empty()) {
        Err(Errno::NOENT) => {
            match rustix::fs::mkdirat(CWD, base, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(_) => return Err(unsafe_cache()),
            }
            rustix::fs::openat(CWD, base, flags, Mode::empty())
        }
        other => other,
    }
    .map_err(|_| unsafe_cache())?;
    let st = rustix::fs::fstat(&base_fd).map_err(|_| unsafe_cache())?;
    if st.st_uid != euid() {
        return Err(unsafe_cache());
    }
    if st.st_mode & 0o022 != 0 {
        return Err(failed(&format!(
            "the folder {} can be written by other users; run: chmod go-w {}",
            base.display(),
            base.display()
        )));
    }
    let mut cur = base_fd;
    for part in parts {
        match rustix::fs::mkdirat(&cur, part.as_str(), Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(_) => return Err(unsafe_cache()),
        }
        // A symlink fails with ELOOP and a non-folder with ENOTDIR: both refuse.
        let next = rustix::fs::openat(&cur, part.as_str(), flags | OFlags::NOFOLLOW, Mode::empty())
            .map_err(|_| unsafe_cache())?;
        check_private(&next)?;
        cur = next;
    }
    Ok(cur)
}

/// A folder of ours, mode 0700 (a looser folder we own is tightened).
fn check_private(dir: &OwnedFd) -> Result<(), ConnectError> {
    let st: Stat = rustix::fs::fstat(dir).map_err(|_| unsafe_cache())?;
    if FileType::from_raw_mode(st.st_mode) != FileType::Directory || st.st_uid != euid() {
        return Err(unsafe_cache());
    }
    if st.st_mode & 0o077 != 0 {
        rustix::fs::fchmod(dir, Mode::from_raw_mode(0o700)).map_err(|_| unsafe_cache())?;
    }
    Ok(())
}

/// The path curl is given still names the folder vr-ide holds open.
fn same_dir(dir: &OwnedFd, path: &Path) -> Result<(), ConnectError> {
    let held = rustix::fs::fstat(dir).map_err(|_| unsafe_cache())?;
    let named =
        rustix::fs::statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| unsafe_cache())?;
    if (held.st_dev, held.st_ino) == (named.st_dev, named.st_ino) {
        Ok(())
    } else {
        Err(unsafe_cache())
    }
}

/// Removes temp files a killed vr-ide left behind; a younger one may belong to a parallel connect.
fn remove_stale_temps(dir: &OwnedFd, dir_path: &Path) {
    let Ok(entries) = fs::read_dir(dir_path) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with(TEMP_PREFIX)) else {
            continue;
        };
        let Ok(st) = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
            && now.saturating_sub(st.st_mtime) > STALE_TEMP.as_secs() as i64
        {
            let _ = rustix::fs::unlinkat(dir, name, AtFlags::empty());
        }
    }
}

/// A fixed sentence per curl exit code: curl's own text is never shown or logged.
fn curl_reason(code: i32) -> &'static str {
    match code {
        // With `--proto =https --proto-redir =https` this means a redirect to another scheme.
        1 => "the release server redirected to an address that is not HTTPS",
        5..=7 => "could not reach the release server",
        22 => "the release server answered with an HTTP error",
        23 => "could not write the download",
        28 => "timed out",
        47 => "too many redirects",
        35 | 51 | 53 | 54 | 58 | 59 | 60 | 64 | 66 | 77 | 80 | 82 | 83 | 90 | 91 => {
            "the HTTPS connection could not be verified"
        }
        _ => "curl failed",
    }
}

fn error_kind(e: &ConnectError) -> &'static str {
    match e {
        ConnectError::NoHelperBuild => "no_helper_build",
        ConnectError::DownloadFailed { .. } => "download_failed",
        ConnectError::DownloadMismatch => "download_mismatch",
        ConnectError::NoCurl => "no_curl",
        ConnectError::Cancelled => "cancelled",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_reasons_never_echo_curl_text_and_name_https_for_redirects() {
        assert!(curl_reason(1).contains("HTTPS"));
        assert_eq!(curl_reason(28), "timed out");
        assert_eq!(curl_reason(60), curl_reason(35));
        assert_eq!(curl_reason(999), "curl failed");
    }

    #[test]
    fn url_check_takes_only_plain_https() {
        assert!(check_url("https://h/x").is_ok());
        for bad in [
            "http://h/x",
            "https://",
            "https://h/a b",
            "https://h/\n",
            "file:///x",
            "HTTPS://h",
        ] {
            assert!(check_url(bad).is_err(), "{bad:?}");
        }
    }
}
