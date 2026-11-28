//! `Hello` → `Welcome`: host facts and the install id (SEC-R16, D50).
//!
//! Every `Welcome` field is made to pass the wire bounds here, so the answer can always be encoded:
//! text is cut at a character boundary to 256 bytes, `home` and `shell` are absolute and non-empty
//! (`/` and `/bin/sh` when the account gives nothing usable).

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use vr_proto::limits::{PATH_MAX, TEXT_MAX};
use vr_proto::msg::Response;

const ID_FILE: &str = "install-id";
const FALLBACK_SHELL: &[u8] = b"/bin/sh";
const FALLBACK_HOME: &[u8] = b"/";

/// What `Welcome` reports about the account and host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub user: String,
    pub uid: u32,
    pub host: String,
    pub home: Vec<u8>,
    pub shell: Vec<u8>,
    pub git: Option<String>,
}

/// One `/etc/passwd` entry, raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passwd {
    pub name: Vec<u8>,
    pub home: Vec<u8>,
    pub shell: Vec<u8>,
}

/// The environment values the host facts fall back to when the account has no passwd entry
/// (directory-service users).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvView {
    pub user: Option<Vec<u8>>,
    pub home: Option<Vec<u8>>,
    pub shell: Option<Vec<u8>>,
    pub path: Option<Vec<u8>>,
}

impl EnvView {
    pub fn current() -> EnvView {
        let get = |k: &str| std::env::var_os(k).map(|v| v.as_bytes().to_vec());
        EnvView {
            user: get("USER").or_else(|| get("LOGNAME")),
            home: get("HOME"),
            shell: get("SHELL"),
            path: get("PATH"),
        }
    }
}

/// Finds the entry of `uid` in passwd text; malformed lines are skipped.
pub fn parse_passwd(text: &[u8], uid: u32) -> Option<Passwd> {
    text.split(|b| *b == b'\n').find_map(|line| {
        let f: Vec<&[u8]> = line.split(|b| *b == b':').collect();
        let [name, _pw, id, _gid, _gecos, home, shell] = f.as_slice() else {
            return None;
        };
        let id: u32 = std::str::from_utf8(id).ok()?.parse().ok()?;
        (id == uid).then(|| Passwd {
            name: name.to_vec(),
            home: home.to_vec(),
            shell: shell.to_vec(),
        })
    })
}

/// Lossy UTF-8 cut to at most `max` bytes on a character boundary.
fn text(b: &[u8], max: usize) -> String {
    let s = String::from_utf8_lossy(b);
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_string()
}

fn usable_path(b: &[u8]) -> bool {
    b.starts_with(b"/") && b.len() <= PATH_MAX && !b.contains(&0)
}

fn pick_path(candidates: &[Option<&[u8]>], fallback: &[u8]) -> Vec<u8> {
    candidates
        .iter()
        .flatten()
        .find(|b| usable_path(b))
        .map_or_else(|| fallback.to_vec(), |b| b.to_vec())
}

/// The client sees paths beneath `fs_prefix` without it (testkit); anything outside it is `/`.
fn client_view(path: Vec<u8>, fs_prefix: Option<&Path>) -> Vec<u8> {
    let Some(prefix) = fs_prefix else { return path };
    let p = prefix.as_os_str().as_bytes();
    let p = p.strip_suffix(b"/").unwrap_or(p);
    match path.strip_prefix(p) {
        Some(rest) if rest.starts_with(b"/") => rest.to_vec(),
        _ => FALLBACK_HOME.to_vec(),
    }
}

/// `git` on an absolute entry of `PATH` (relative entries are never searched).
fn find_git(path_var: Option<&[u8]>) -> Option<String> {
    let path_var = path_var?;
    path_var
        .split(|b| *b == b':')
        .filter(|d| d.starts_with(b"/"))
        .map(|d| Path::new(OsStr::from_bytes(d)).join("git"))
        .find(|p| {
            std::fs::metadata(p)
                .is_ok_and(|m| m.file_type().is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .and_then(|p| p.to_str().map(str::to_string))
        .filter(|s| s.len() <= TEXT_MAX)
}

/// Host facts from their sources, with every fallback applied.
pub fn host_info_from(
    uid: u32,
    pw: Option<Passwd>,
    env: &EnvView,
    hostname: Option<&[u8]>,
    fs_prefix: Option<&Path>,
) -> HostInfo {
    let user = pw
        .as_ref()
        .map(|p| p.name.as_slice())
        .filter(|n| !n.is_empty())
        .or(env.user.as_deref().filter(|n| !n.is_empty()))
        .map_or_else(|| uid.to_string(), |n| text(n, TEXT_MAX));
    // The account's own entry wins; the environment only fills in when there is none.
    let (home, shell) = match &pw {
        Some(p) => (
            pick_path(&[Some(&p.home)], FALLBACK_HOME),
            pick_path(&[Some(&p.shell)], FALLBACK_SHELL),
        ),
        None => (
            pick_path(&[env.home.as_deref()], FALLBACK_HOME),
            pick_path(&[env.shell.as_deref()], FALLBACK_SHELL),
        ),
    };
    let host = hostname
        .map(|h| text(h.trim_ascii(), TEXT_MAX))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    HostInfo {
        user,
        uid,
        host,
        home: client_view(home, fs_prefix),
        shell,
        git: find_git(env.path.as_deref()),
    }
}

/// Host facts of the running helper.
pub fn host_info(fs_prefix: Option<&Path>) -> HostInfo {
    let uid = rustix::process::getuid().as_raw();
    let pw = std::fs::read("/etc/passwd")
        .ok()
        .and_then(|t| parse_passwd(&t, uid));
    let hostname = std::fs::read("/proc/sys/kernel/hostname").ok();
    host_info_from(uid, pw, &EnvView::current(), hostname.as_deref(), fs_prefix)
}

pub fn welcome(info: &HostInfo, install_id: [u8; 16]) -> Response {
    Response::Welcome {
        proto: vr_proto::PROTO,
        server: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        user: info.user.clone(),
        uid: info.uid,
        host: info.host.clone(),
        home: info.home.clone(),
        shell: info.shell.clone(),
        install_id,
        git: info.git.clone(),
    }
}

/// 16 bytes from the kernel's random source.
pub fn random_id() -> io::Result<[u8; 16]> {
    let mut b = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn untrusted() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

/// Only the helper's own account may be able to change what it trusts.
fn check_owned(meta: &std::fs::Metadata) -> io::Result<()> {
    let me = rustix::process::geteuid().as_raw();
    if meta.uid() != me || meta.permissions().mode() & 0o022 != 0 {
        return Err(untrusted());
    }
    Ok(())
}

fn read_id(path: &Path) -> io::Result<[u8; 16]> {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.file_type().is_file() || meta.len() != 16 {
        return Err(untrusted());
    }
    check_owned(&meta)?;
    let mut b = [0u8; 16];
    f.read_exact(&mut b)?;
    Ok(b)
}

/// The install id in `<dir>/install-id`: read it, or create it on the first run (0600, 16 random
/// bytes). Creation writes a temp file and hard-links it into place, so concurrent first runs agree
/// on one id and a reader never sees a partial file. A file that is not a regular 16-byte file owned
/// by this account and writable only by it is refused, as is a directory others can write.
pub fn install_id(dir: &Path) -> io::Result<[u8; 16]> {
    let dmeta = std::fs::symlink_metadata(dir)?;
    if !dmeta.file_type().is_dir() {
        return Err(untrusted());
    }
    check_owned(&dmeta)?;
    let path = dir.join(ID_FILE);
    match read_id(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        other => return other,
    }
    let id = random_id()?;
    let tmp: PathBuf = dir.join(format!(".{ID_FILE}.{}", hex(&random_id()?)));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let written = f.write_all(&id).and_then(|()| f.sync_all());
    drop(f);
    let linked = written.and_then(|()| std::fs::hard_link(&tmp, &path));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(id),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read_id(&path),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &[u8] = b"root:x:0:0:root:/root:/bin/bash\n\
        broken line\n\
        u:x:1000:1000:U,,,:/home/u:/usr/bin/zsh\n\
        empty:x:1001:1001::rel/home:\n";

    fn env() -> EnvView {
        EnvView {
            user: Some(b"envuser".to_vec()),
            home: Some(b"/env/home".to_vec()),
            shell: Some(b"/env/shell".to_vec()),
            path: None,
        }
    }

    #[test]
    fn hello_passwd_entry_is_found_by_uid() {
        let p = parse_passwd(PASSWD, 1000).expect("entry");
        assert_eq!(p.name, b"u");
        assert_eq!(p.home, b"/home/u");
        assert_eq!(p.shell, b"/usr/bin/zsh");
        assert_eq!(parse_passwd(PASSWD, 4242), None);
    }

    #[test]
    fn hello_empty_shell_and_relative_home_fall_back() {
        let i = host_info_from(1001, parse_passwd(PASSWD, 1001), &env(), Some(b"h\n"), None);
        assert_eq!(i.shell, b"/bin/sh", "empty passwd shell -> /bin/sh");
        assert_eq!(i.home, b"/", "relative passwd home -> /");
        assert_eq!(i.user, "empty");
        assert_eq!(i.host, "h");
    }

    #[test]
    fn hello_environment_only_without_a_passwd_entry() {
        let i = host_info_from(4242, None, &env(), None, None);
        assert_eq!(i.user, "envuser");
        assert_eq!(i.home, b"/env/home");
        assert_eq!(i.shell, b"/env/shell");
        assert_eq!(i.host, "unknown");
        let bare = host_info_from(4242, None, &EnvView::default(), Some(b"  "), None);
        assert_eq!(bare.user, "4242");
        assert_eq!(bare.home, b"/");
        assert_eq!(bare.shell, b"/bin/sh");
        assert_eq!(bare.host, "unknown");
    }

    #[test]
    fn hello_text_fields_are_cut_on_a_char_boundary() {
        let long = "é".repeat(200);
        let pw = Passwd {
            name: long.as_bytes().to_vec(),
            home: b"/h".to_vec(),
            shell: [b"/".as_slice(), &[b'a'; 5000]].concat(),
        };
        let i = host_info_from(1, Some(pw), &env(), Some(long.as_bytes()), None);
        assert!(i.user.len() <= TEXT_MAX && i.user.chars().all(|c| c == 'é'));
        assert!(i.host.len() <= TEXT_MAX);
        assert_eq!(
            i.shell, b"/bin/sh",
            "a shell path over 4096 bytes is not usable"
        );
        let w = welcome(&i, [1; 16]);
        let mut out = Vec::new();
        vr_proto::msg::ServerMsg::Res {
            stream: 1,
            res: Ok(w),
        }
        .encode(&mut out)
        .expect("Welcome passes the field bounds");
    }

    #[test]
    fn hello_home_is_shown_beneath_the_testkit_prefix() {
        let pw = Passwd {
            name: b"u".to_vec(),
            home: b"/tmp/pfx/home/u".to_vec(),
            shell: b"/bin/sh".to_vec(),
        };
        let pfx = Path::new("/tmp/pfx/");
        let i = host_info_from(1, Some(pw.clone()), &env(), None, Some(pfx));
        assert_eq!(i.home, b"/home/u");
        let other = Passwd {
            home: b"/tmp/pfxother/u".to_vec(),
            ..pw
        };
        assert_eq!(
            host_info_from(1, Some(other), &env(), None, Some(pfx)).home,
            b"/"
        );
    }

    #[test]
    fn hello_git_is_looked_up_on_absolute_path_entries_only() {
        let d = tempfile::tempdir().expect("tempdir");
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).expect("mkdir");
        let git = bin.join("git");
        std::fs::write(&git, b"#!/bin/sh\n").expect("write");
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let abs = bin.as_os_str().as_bytes().to_vec();
        assert_eq!(find_git(Some(&abs)), git.to_str().map(str::to_string));
        assert_eq!(
            find_git(Some(b"bin:.:")),
            None,
            "relative entries are skipped"
        );
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert_eq!(find_git(Some(&abs)), None, "not executable");
    }
}
