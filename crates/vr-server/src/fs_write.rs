//! Write-side file system handlers: the `Write` compare-and-swap save, `Create`, `Rename`, `Copy`
//! and `Delete` (SEC-R12, SEC-R14, SEC-R15).
//!
//! Every path resolves beneath its root fd ([`crate::resolve`]); a link that leaves the root is
//! never followed: it is refused with `OutsideRoot` when it sits in the middle of a path, and a
//! final link is renamed, copied or deleted as the link itself. A save through a final link that
//! stays inside the root writes the file the link names (or creates it when only its last name is
//! missing), as a local editor does.
//!
//! A save is put in place only after the whole upload arrived and matched its size and sha256: it
//! goes to a private temp file beside the target, is fsynced, and is renamed over the target under
//! an exclusive `flock` on the directory (shared with an older helper still finishing a save),
//! after the expected version is checked again. A target that already holds exactly the uploaded
//! bytes answers `Written` without a rewrite, so a save re-sent after a lost answer is harmless.

use std::collections::HashSet;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{
    AtFlags, Dir, FileType, FlockOperation, Gid, Mode, OFlags, RenameFlags, Stat, StatxFlags, Uid,
};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use vr_proto::limits::MAX_FILE;
use vr_proto::msg::{Expect, Request, Response, RpcError, Token};

use crate::dispatch::{Ctx, Inbound, Input, Stream, rpc_io};
use crate::fs_read::Root;
use crate::hello;
use crate::resolve::{self, Open, Policy};
use crate::token::{self, TokenError};

/// How long a save waits for another save in the same directory (this helper or an older one
/// still finishing after a reconnect) before it answers `Busy`.
const LOCK_WAIT: Duration = Duration::from_secs(10);
const LOCK_STEP: Duration = Duration::from_millis(10);
/// How often a save waiting for upload data looks at its cancel flag.
const INPUT_POLL: Duration = Duration::from_millis(100);
/// Directory levels `Copy` and `Delete` descend; each level holds one fd.
pub const DEPTH_MAX: usize = 256;
/// `..` steps taken when checking that a move or copy does not go into itself.
const ANCESTORS_MAX: usize = 4096;
/// Bytes per read / write when copying a file.
const COPY_CHUNK: usize = 256 * 1024;
/// Marker in temp file names: `.<name>.vr-tmp.<16 hex>`.
pub const TMP_MARK: &[u8] = b".vr-tmp.";
const NAME_MAX: usize = 255;
const SETID_BITS: u32 = 0o6000;

/// The umask the user's own tools apply (see [`user_umask`]).
static USER_UMASK: OnceLock<u32> = OnceLock::new();

/// Records the umask the helper started with, before it hardened its own to 077.
pub fn set_user_umask(mask: u32) {
    let _ = USER_UMASK.set(mask & 0o777);
}

/// The umask files and folders made for the user get, so they come out as the user's own tools
/// make them (0644 / 0755 under 022), not with the helper's private 077. Stand-in until the
/// umask `main` saves before hardening (R11) is on master: then this reads that one. With none
/// recorded (in-process tests), the process's current umask.
fn user_umask() -> u32 {
    USER_UMASK.get().copied().unwrap_or_else(current_umask)
}

/// The process umask, read without changing it (`umask(2)` can only swap it).
fn current_umask() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Umask:"))
                .and_then(|v| u32::from_str_radix(v.trim(), 8).ok())
        })
        .unwrap_or(0o077)
}

/// Mode of a new file / folder made for the user.
fn new_file_mode() -> u32 {
    0o666 & !user_umask()
}

fn new_dir_mode() -> u32 {
    0o777 & !user_umask()
}

/// Per-connection state: the save ids of the Writes still running.
#[derive(Debug, Default)]
pub struct State {
    saves: Mutex<HashSet<[u8; 16]>>,
}

impl State {
    fn begin(&self, id: [u8; 16]) -> Option<Running<'_>> {
        let fresh = self
            .saves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        // Built only when taken: dropping a `Running` gives the id back.
        fresh.then(|| Running { state: self, id })
    }
}

/// A save id taken by a running Write; given back on drop.
struct Running<'a> {
    state: &'a State,
    id: [u8; 16],
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.state
            .saves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// One `Write` request.
struct Save<'a> {
    rel: &'a [u8],
    expect: &'a Expect,
    save_id: [u8; 16],
    size: u64,
    sha256: [u8; 32],
    new_mode: Option<u32>,
}

/// Answers the requests `dispatch` routes here.
pub fn handle(ctx: &Arc<Ctx>, mut stream: Stream, req: Request) {
    let res = match req {
        Request::Write {
            root,
            rel,
            expect,
            save_id,
            size,
            sha256,
            new_mode,
        } => {
            let input = stream.take_input();
            let save = Save {
                rel: &rel,
                expect: &expect,
                save_id,
                size,
                sha256,
                new_mode,
            };
            ctx.fs_read
                .root(root)
                .and_then(|r| write(ctx, &stream, input, &r, &save))
        }
        Request::Create { root, rel, dir } => {
            ctx.fs_read.root(root).and_then(|r| create(&r, &rel, dir))
        }
        Request::Rename {
            root,
            from,
            to_root,
            to,
        } => two_roots(ctx, root, to_root).and_then(|(a, b)| rename(&a, &from, &b, &to)),
        Request::Copy {
            root,
            from,
            to_root,
            to,
        } => two_roots(ctx, root, to_root).and_then(|(a, b)| copy(&stream, &a, &from, &b, &to)),
        Request::Delete { root, rels } => ctx
            .fs_read
            .root(root)
            .map(|r| Response::Deleted(rels.iter().map(|rel| delete(&stream, &r, rel)).collect())),
        _ => Err(RpcError::Unsupported),
    };
    stream.finish(res);
}

fn two_roots(ctx: &Ctx, a: u32, b: u32) -> Result<(Arc<Root>, Arc<Root>), RpcError> {
    Ok((ctx.fs_read.root(a)?, ctx.fs_read.root(b)?))
}

fn io_rpc(e: Errno) -> RpcError {
    rpc_io(&io::Error::from(e))
}

fn kind(st: &Stat) -> FileType {
    FileType::from_raw_mode(st.st_mode)
}

fn same_file(a: &Stat, b: &Stat) -> bool {
    let (a, b) = (token::stamp(a), token::stamp(b));
    (a.dev, a.ino) == (b.dev, b.ino)
}

// --- places -----------------------------------------------------------------------------------

/// An entry named by its directory fd and its last name.
struct Place {
    dir: OwnedFd,
    name: Vec<u8>,
}

/// Parent and last name of a clean, non-empty relative path. The root itself cannot be written,
/// created, moved, copied or deleted.
fn split(rel: &[u8]) -> Result<(&[u8], &[u8]), RpcError> {
    resolve::check_rel(rel).map_err(|e| e.to_rpc())?;
    if rel.is_empty() {
        return Err(RpcError::BadPath);
    }
    Ok(match rel.iter().rposition(|&c| c == b'/') {
        Some(i) => (
            rel.get(..i).unwrap_or_default(),
            rel.get(i + 1..).unwrap_or_default(),
        ),
        None => (&b""[..], rel),
    })
}

/// The directory of `rel` resolved beneath the root (a link out of the root on the way is
/// refused), opened as `open` says, and the last name, not resolved.
fn place(root: &Root, rel: &[u8], open: Open) -> Result<Place, RpcError> {
    let (parent, name) = split(rel)?;
    let dir = root.resolve(parent, open, false)?.fd;
    Ok(Place {
        dir,
        name: name.to_vec(),
    })
}

/// The entry itself (`lstat`); `None` when nothing has the name.
fn lstat(dir: BorrowedFd<'_>, name: &[u8]) -> Result<Option<Stat>, RpcError> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(st)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(io_rpc(e)),
    }
}

/// The file a save replaces: `rel` itself, or the file a final link inside the root names.
fn save_target(root: &Root, rel: &[u8]) -> Result<Place, RpcError> {
    let p = place(root, rel, Open::Dir)?;
    match lstat(p.dir.as_fd(), &p.name)? {
        Some(st) if kind(&st) == FileType::Symlink => {
            let w = match resolve::walk(root.fd(), rel, Open::Path, Policy::Beneath) {
                Ok(w) => w,
                Err(e) if e.is_missing() => return dangling_target(root, &p, rel),
                Err(e) => return Err(e.to_rpc()),
            };
            let real = w.names.join(&b'/');
            let p = place(root, &real, Open::Dir)?;
            match lstat(p.dir.as_fd(), &p.name)? {
                // Swapped for a link again since the walk: refused rather than followed.
                Some(st) if kind(&st) == FileType::Symlink => Err(RpcError::NotRegular),
                _ => Ok(p),
            }
        }
        _ => Ok(p),
    }
}

/// The place a final link names when its target does not exist yet: a save there creates the
/// target, as a local editor does. Only the last name may be missing; the folder it goes in must
/// exist beneath the root (a link out of the root is refused by the walk, never made through).
fn dangling_target(root: &Root, link: &Place, rel: &[u8]) -> Result<Place, RpcError> {
    let text = rustix::fs::readlinkat(link.dir.as_fd(), link.name.as_slice(), Vec::new())
        .map_err(io_rpc)?
        .into_bytes();
    let (tdir, tname) = match text.iter().rposition(|&c| c == b'/') {
        Some(i) => (
            text.get(..i).unwrap_or_default(),
            text.get(i + 1..).unwrap_or_default(),
        ),
        None => (&b""[..], text.as_slice()),
    };
    // An absolute link was refused by the walk already; `x/`, `.` and `..` name no new file.
    if text.starts_with(b"/") || matches!(tname, b"" | b"." | b"..") {
        return Err(RpcError::NotFound);
    }
    let (link_parent, _) = split(rel)?;
    let mut path = link_parent.to_vec();
    if !tdir.is_empty() {
        if !path.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(tdir);
    }
    let w = resolve::walk(root.fd(), &path, Open::Dir, Policy::Beneath).map_err(|e| e.to_rpc())?;
    Ok(Place {
        dir: w.fd,
        name: tname.to_vec(),
    })
}

/// A save only ever replaces a regular file.
fn check_replaceable(st: &Stat) -> Result<(), RpcError> {
    match kind(st) {
        FileType::RegularFile => Ok(()),
        FileType::Directory => Err(RpcError::IsDir),
        _ => Err(RpcError::NotRegular),
    }
}

// --- Write ------------------------------------------------------------------------------------

fn write(
    ctx: &Ctx,
    stream: &Stream,
    input: Option<Input>,
    root: &Root,
    s: &Save<'_>,
) -> Result<Response, RpcError> {
    let input = input.ok_or_else(|| RpcError::BadRequest("write without input".into()))?;
    let _running = ctx
        .fs_write
        .begin(s.save_id)
        .ok_or_else(|| RpcError::Busy("this save is already running".into()))?;
    let target = save_target(root, s.rel)?;
    if let Some(st) = lstat(target.dir.as_fd(), &target.name)? {
        check_replaceable(&st)?;
    }
    let tmp = {
        // Made under the folder lock, which the sweep holds too: a temp is locked from its first
        // instant, so a sweep never takes the temp of a save still running.
        let _lock = DirLock::take(target.dir.as_fd())?;
        let tmp = Temp::create(target.dir.as_fd(), &target.name)?;
        sweep_stale(target.dir.as_fd(), &target.name, &tmp.name);
        tmp
    };
    receive(stream, &input, tmp.fd.as_fd(), s.size, &s.sha256)?;
    // The upload is complete: its share of the input budget goes back now, not after the disk.
    drop(input);
    rustix::fs::fsync(&tmp.fd).map_err(io_rpc)?;
    let _lock = DirLock::take(target.dir.as_fd())?;
    commit(&target, tmp, s, &stream.cancel_flag())
}

/// Receives the upload into `fd` and checks it against `size` and `sha256`. A cancel or a cut
/// connection before End throws the upload away. Past End a cut connection no longer flags the
/// stream (the save completes, SEC-R14); a client Cancel still does and is honoured in [`commit`]
/// up to the rename, the save answering with what really happened.
fn receive(
    stream: &Stream,
    input: &Input,
    fd: BorrowedFd<'_>,
    size: u64,
    sha256: &[u8; 32],
) -> Result<(), RpcError> {
    let mut hasher = Sha256::new();
    let mut got: u64 = 0;
    loop {
        match input.recv_timeout(INPUT_POLL) {
            Ok(Inbound::Data(d)) => {
                got = got.saturating_add(d.len() as u64);
                if got > size {
                    return Err(torn());
                }
                hasher.update(&d);
                write_all(fd, &d)?;
            }
            Ok(Inbound::End) => break,
            Ok(Inbound::Credit(_)) => {}
            Err(RecvTimeoutError::Timeout) if !stream.is_cancelled() => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Err(RpcError::Cancelled);
            }
        }
    }
    let digest: [u8; 32] = hasher.finalize().into();
    if got != size || &digest != sha256 {
        return Err(torn());
    }
    Ok(())
}

fn torn() -> RpcError {
    RpcError::BadRequest("upload does not match its size and sha256".into())
}

fn write_all(fd: BorrowedFd<'_>, mut bytes: &[u8]) -> Result<(), RpcError> {
    while !bytes.is_empty() {
        match rustix::io::write(fd, bytes) {
            Ok(0) => return Err(rpc_io(&io::Error::from(io::ErrorKind::WriteZero))),
            Ok(n) => bytes = bytes.get(n..).unwrap_or_default(),
            Err(Errno::INTR) => {}
            Err(e) => return Err(io_rpc(e)),
        }
    }
    Ok(())
}

/// The temp file of one save, removed on drop until it has been renamed into place.
struct Temp<'a> {
    dir: BorrowedFd<'a>,
    name: Vec<u8>,
    fd: OwnedFd,
    placed: bool,
}

impl<'a> Temp<'a> {
    fn create(dir: BorrowedFd<'a>, target: &[u8]) -> Result<Temp<'a>, RpcError> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        for _ in 0..4 {
            let rand = hello::random_id().map_err(|e| rpc_io(&e))?;
            let name = tmp_name(target, &rand);
            match rustix::fs::openat(dir, name.as_slice(), flags, Mode::from_raw_mode(0o600)) {
                Ok(fd) => {
                    let tmp = Temp {
                        dir,
                        name,
                        fd,
                        placed: false,
                    };
                    // Held for the temp's life: it marks the temp as live for `sweep_stale`.
                    rustix::fs::flock(&tmp.fd, FlockOperation::NonBlockingLockExclusive)
                        .map_err(io_rpc)?;
                    return Ok(tmp);
                }
                Err(Errno::EXIST) => continue,
                Err(e) => return Err(io_rpc(e)),
            }
        }
        Err(RpcError::Exists)
    }
}

impl Drop for Temp<'_> {
    fn drop(&mut self) {
        if !self.placed {
            let _ = rustix::fs::unlinkat(self.dir, self.name.as_slice(), AtFlags::empty());
        }
    }
}

/// `.<name>.vr-tmp.<16 hex>`, with `name` shortened so the whole stays within 255 bytes.
pub fn tmp_name(target: &[u8], rand: &[u8; 16]) -> Vec<u8> {
    let mut out = tmp_prefix(target);
    for b in rand.iter().take(TMP_HEX / 2) {
        out.extend_from_slice(format!("{b:02x}").as_bytes());
    }
    out
}

/// Hex digits ending a temp name.
const TMP_HEX: usize = 16;

/// `.<name>.vr-tmp.`: what every temp name of `target` starts with.
fn tmp_prefix(target: &[u8]) -> Vec<u8> {
    let keep = NAME_MAX - 1 - TMP_MARK.len() - TMP_HEX;
    let mut out = Vec::with_capacity(NAME_MAX);
    out.push(b'.');
    out.extend_from_slice(target.get(..keep).unwrap_or(target));
    out.extend_from_slice(TMP_MARK);
    out
}

/// Whether `name` is a temp name of the target whose prefix is `prefix`.
fn is_tmp_of(name: &[u8], prefix: &[u8]) -> bool {
    name.len() == prefix.len() + TMP_HEX
        && name.starts_with(prefix)
        && name
            .get(prefix.len()..)
            .unwrap_or_default()
            .iter()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Removes the temps of `target` left by a helper that died mid-save (killed, host power loss):
/// they hold unsaved content and would stay beside the file for good (SEC-R14). A running save
/// holds a lock on its temp from the moment it is made, so only temps nobody holds are removed.
/// Called under the folder lock; best effort.
fn sweep_stale(dir: BorrowedFd<'_>, target: &[u8], own: &[u8]) {
    let Ok(names) = entry_names(dir) else {
        return;
    };
    let prefix = tmp_prefix(target);
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    for n in names {
        if n == own || !is_tmp_of(&n, &prefix) {
            continue;
        }
        let Ok(fd) = rustix::fs::openat(dir, n.as_slice(), flags | OFlags::CLOEXEC, Mode::empty())
        else {
            continue;
        };
        let Ok(st) = rustix::fs::fstat(&fd) else {
            continue;
        };
        if kind(&st) != FileType::RegularFile
            || rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive).is_err()
        {
            continue;
        }
        // Still the file that name holds (nothing renamed another file over it meanwhile).
        if lstat(dir, &n)
            .ok()
            .flatten()
            .is_some_and(|now| same_file(&now, &st))
        {
            let _ = rustix::fs::unlinkat(dir, n.as_slice(), AtFlags::empty());
        }
    }
}

/// An exclusive `flock` on a directory, released on drop.
struct DirLock<'a>(BorrowedFd<'a>);

impl<'a> DirLock<'a> {
    fn take(dir: BorrowedFd<'a>) -> Result<DirLock<'a>, RpcError> {
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match rustix::fs::flock(dir, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => return Ok(DirLock(dir)),
                Err(Errno::INTR) => {}
                Err(Errno::WOULDBLOCK) if Instant::now() < deadline => thread::sleep(LOCK_STEP),
                Err(Errno::WOULDBLOCK) => {
                    return Err(RpcError::Busy("another save holds the folder".into()));
                }
                Err(e) => return Err(io_rpc(e)),
            }
        }
    }
}

impl Drop for DirLock<'_> {
    fn drop(&mut self) {
        let _ = rustix::fs::flock(self.0, FlockOperation::Unlock);
    }
}

/// The token of the regular file `name` (stat `st`), or `None` when it is not that file any more,
/// changed while hashed, or is over the file cap (it then cannot hold a save's bytes either).
fn hash_entry(dir: BorrowedFd<'_>, name: &[u8], st: &Stat) -> Result<Option<Token>, RpcError> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let fd = match rustix::fs::openat(dir, name, flags | OFlags::CLOEXEC, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT | Errno::LOOP) => return Ok(None),
        Err(e) => return Err(io_rpc(e)),
    };
    if !rustix::fs::fstat(&fd).is_ok_and(|now| same_file(&now, st)) {
        return Ok(None);
    }
    match token::read_hashed(&fd, MAX_FILE, |_| std::ops::ControlFlow::Continue(())) {
        Ok(t) => Ok(Some(t)),
        Err(TokenError::Io(e)) => Err(rpc_io(&e)),
        Err(_) => Ok(None),
    }
}

/// The checks and the swap, under the directory lock.
fn commit(
    target: &Place,
    mut tmp: Temp<'_>,
    s: &Save<'_>,
    cancel: &AtomicBool,
) -> Result<Response, RpcError> {
    let dir = target.dir.as_fd();
    let name = target.name.as_slice();
    let current = lstat(dir, name)?;
    if let Some(st) = &current {
        check_replaceable(st)?;
        // Identical bytes: a save re-sent after a lost answer (even to a new helper, which has no
        // memory of save ids) finds its content in place and is not written twice (SEC-R15).
        if token::stamp(st).size == s.size
            && let Some(t) = hash_entry(dir, name, st)?
            && t.sha256 == s.sha256
        {
            return Ok(Response::Written { token: t });
        }
    }
    match (s.expect, &current) {
        (Expect::Absent, None) => {}
        (Expect::Absent, Some(st)) => {
            return Err(RpcError::Conflict {
                current: Some(token::stamp(st)),
            });
        }
        (Expect::Token(_), None) => return Err(RpcError::Conflict { current: None }),
        (Expect::Token(want), Some(st)) => {
            let now = token::stamp(st);
            // The stamp first; a file whose stamp moved but whose bytes are the ones the user saw
            // (touched, or rewritten with the same content) is still that version.
            if now != want.stamp
                && hash_entry(dir, name, st)?.map(|t| t.sha256) != Some(want.sha256)
            {
                return Err(RpcError::Conflict { current: Some(now) });
            }
        }
    }
    let mode = match &current {
        Some(st) => {
            // Best effort: only root or a member of the group can keep another owner or group.
            let _ = rustix::fs::fchown(
                &tmp.fd,
                Some(Uid::from_raw(st.st_uid)),
                Some(Gid::from_raw(st.st_gid)),
            );
            token::stamp(st).mode & 0o7777 & !SETID_BITS
        }
        None => s.new_mode.map_or_else(new_file_mode, |m| m & 0o777),
    };
    rustix::fs::fchmod(&tmp.fd, Mode::from_raw_mode(mode)).map_err(io_rpc)?;
    // A client Cancel that came past End stops the save here, before anything changed; from the
    // rename on, the answer is `Written` whatever the client sent meanwhile.
    if cancel.load(Ordering::Acquire) {
        return Err(RpcError::Cancelled);
    }
    let placed = match current {
        Some(_) => rename_over(dir, &tmp.name, name),
        None => rename_noreplace(dir, &tmp.name, dir, name, false),
    };
    match placed {
        Ok(()) => tmp.placed = true,
        Err(Errno::EXIST) => {
            return Err(RpcError::Conflict {
                current: lstat(dir, name)?.map(|st| token::stamp(&st)),
            });
        }
        // A bind-mounted file cannot be replaced by a rename; it is left as it is rather than
        // written in place (SEC-R14).
        Err(e @ (Errno::BUSY | Errno::XDEV)) => {
            return Err(RpcError::Io {
                kind: u8::try_from(e.raw_os_error()).unwrap_or(0),
                msg: "file cannot be replaced by a rename (mount point?); left unchanged".into(),
            });
        }
        Err(e) => return Err(io_rpc(e)),
    }
    rustix::fs::fsync(dir).map_err(io_rpc)?;
    let stamp = token::fstamp(&tmp.fd).map_err(|e| rpc_io(&e))?;
    Ok(Response::Written {
        token: Token {
            stamp,
            sha256: s.sha256,
        },
    })
}

fn rename_over(dir: BorrowedFd<'_>, from: &[u8], to: &[u8]) -> Result<(), Errno> {
    #[cfg(test)]
    if let Some(e) = tests::rename_fault() {
        return Err(e);
    }
    rustix::fs::renameat(dir, from, dir, to)
}

/// Moves `from` to `to` without ever replacing `to` (EEXIST instead). Filesystems without
/// `RENAME_NOREPLACE` get a hard link and an unlink for files, and a checked rename for
/// directories (which can only replace an empty directory made in that instant).
fn rename_noreplace(
    from_dir: BorrowedFd<'_>,
    from: &[u8],
    to_dir: BorrowedFd<'_>,
    to: &[u8],
    is_dir: bool,
) -> Result<(), Errno> {
    match rustix::fs::renameat_with(from_dir, from, to_dir, to, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS) => {}
        other => return other,
    }
    if is_dir {
        if rustix::fs::statat(to_dir, to, AtFlags::SYMLINK_NOFOLLOW).is_ok() {
            return Err(Errno::EXIST);
        }
        return rustix::fs::renameat(from_dir, from, to_dir, to);
    }
    rustix::fs::linkat(from_dir, from, to_dir, to, AtFlags::empty())?;
    rustix::fs::unlinkat(from_dir, from, AtFlags::empty())
}

// --- Create, Rename, Copy ---------------------------------------------------------------------

/// Creates an empty file or a directory, and missing parents, as the local op does. Never
/// replaces anything (`O_EXCL` / `mkdirat`; a dangling link counts as existing).
fn create(root: &Root, rel: &[u8], dir: bool) -> Result<Response, RpcError> {
    let (parent, name) = split(rel)?;
    let pdir = make_parents(root, parent)?;
    if dir {
        rustix::fs::mkdirat(&pdir, name, Mode::from_raw_mode(0o700)).map_err(io_rpc)?;
        set_new_dir_mode(pdir.as_fd(), name)?;
    } else {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd =
            rustix::fs::openat(&pdir, name, flags, Mode::from_raw_mode(0o600)).map_err(io_rpc)?;
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(new_file_mode())).map_err(io_rpc)?;
    }
    Ok(Response::Ok)
}

/// Gives a folder just made the user's mode (the helper's own umask made it private). Opened
/// without following, so a link swapped in meanwhile is never changed through.
fn set_new_dir_mode(parent: BorrowedFd<'_>, name: &[u8]) -> Result<(), RpcError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(parent, name, flags, Mode::empty()).map_err(io_rpc)?;
    rustix::fs::fchmod(&fd, Mode::from_raw_mode(new_dir_mode())).map_err(io_rpc)
}

/// The directory `parent` beneath the root, made (with its own missing parents) when absent. Each
/// step resolves beneath the root again, so a link out of the root is refused, never made into.
fn make_parents(root: &Root, parent: &[u8]) -> Result<OwnedFd, RpcError> {
    match root.resolve(parent, Open::DirPath, false) {
        Ok(r) => return Ok(r.fd),
        Err(RpcError::NotFound) => {}
        Err(e) => return Err(e),
    }
    let mut dir = root.resolve(b"", Open::DirPath, false)?.fd;
    let mut end = 0;
    for comp in parent.split(|&c| c == b'/') {
        end += comp.len();
        let prefix = parent.get(..end).unwrap_or_default();
        end += 1;
        dir = match root.resolve(prefix, Open::DirPath, false) {
            Ok(r) => r.fd,
            Err(RpcError::NotFound) => {
                match rustix::fs::mkdirat(&dir, comp, Mode::from_raw_mode(0o700)) {
                    Ok(()) => set_new_dir_mode(dir.as_fd(), comp)?,
                    Err(Errno::EXIST) => {}
                    Err(e) => return Err(io_rpc(e)),
                }
                root.resolve(prefix, Open::DirPath, false)?.fd
            }
            Err(e) => return Err(e),
        };
    }
    Ok(dir)
}

/// A directory moved or copied below itself would never end.
fn refuse_into_itself(src: &Stat, dest_dir: BorrowedFd<'_>) -> Result<(), RpcError> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut cur = rustix::fs::openat(dest_dir, c".", flags, Mode::empty()).map_err(io_rpc)?;
    for _ in 0..ANCESTORS_MAX {
        let here = rustix::fs::fstat(&cur).map_err(io_rpc)?;
        if same_file(&here, src) {
            return Err(RpcError::BadRequest(
                "cannot move or copy a folder into itself".into(),
            ));
        }
        let up = rustix::fs::openat(&cur, c"..", flags, Mode::empty()).map_err(io_rpc)?;
        if rustix::fs::fstat(&up).is_ok_and(|u| same_file(&u, &here)) {
            break;
        }
        cur = up;
    }
    Ok(())
}

/// Renames an entry (a link as the link) without replacing anything. Same path is a no-op.
fn rename(from_root: &Root, from: &[u8], to_root: &Root, to: &[u8]) -> Result<Response, RpcError> {
    let src = place(from_root, from, Open::DirPath)?;
    let st = lstat(src.dir.as_fd(), &src.name)?.ok_or(RpcError::NotFound)?;
    let dst = place(to_root, to, Open::DirPath)?;
    if from_root.id() == to_root.id() && from == to {
        return Ok(Response::Ok);
    }
    let is_dir = kind(&st) == FileType::Directory;
    if is_dir {
        refuse_into_itself(&st, dst.dir.as_fd())?;
    }
    rename_noreplace(
        src.dir.as_fd(),
        &src.name,
        dst.dir.as_fd(),
        &dst.name,
        is_dir,
    )
    .map_err(io_rpc)?;
    Ok(Response::Ok)
}

/// Copies a file, a link (as a link) or a directory tree. Never overwrites: every entry is made
/// with `O_EXCL`, `mkdirat` or `symlinkat`. FIFOs, sockets and devices are refused. Modes are
/// copied without setuid / setgid. A failure part way leaves the partial copy, as locally.
fn copy(
    stream: &Stream,
    from_root: &Root,
    from: &[u8],
    to_root: &Root,
    to: &[u8],
) -> Result<Response, RpcError> {
    let src = place(from_root, from, Open::DirPath)?;
    let st = lstat(src.dir.as_fd(), &src.name)?.ok_or(RpcError::NotFound)?;
    let dst = place(to_root, to, Open::DirPath)?;
    if kind(&st) == FileType::Directory {
        refuse_into_itself(&st, dst.dir.as_fd())?;
    }
    let mut buf = Vec::new();
    copy_entry(
        stream,
        (src.dir.as_fd(), &src.name, &st),
        (dst.dir.as_fd(), &dst.name),
        0,
        &mut buf,
    )?;
    Ok(Response::Ok)
}

fn copy_entry(
    stream: &Stream,
    (sdir, sname, st): (BorrowedFd<'_>, &[u8], &Stat),
    (ddir, dname): (BorrowedFd<'_>, &[u8]),
    depth: usize,
    buf: &mut Vec<u8>,
) -> Result<(), RpcError> {
    if stream.is_cancelled() {
        return Err(RpcError::Cancelled);
    }
    let mode = Mode::from_raw_mode(token::stamp(st).mode & 0o1777 & !SETID_BITS);
    match kind(st) {
        FileType::Symlink => {
            let text = rustix::fs::readlinkat(sdir, sname, Vec::new()).map_err(io_rpc)?;
            rustix::fs::symlinkat(text.as_c_str(), ddir, dname).map_err(io_rpc)
        }
        FileType::RegularFile => {
            let rd = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
            let src = rustix::fs::openat(sdir, sname, rd | OFlags::CLOEXEC, Mode::empty())
                .map_err(io_rpc)?;
            // Opened without following and non-blocking: a FIFO swapped in is refused, not read.
            let now = rustix::fs::fstat(&src).map_err(io_rpc)?;
            if kind(&now) != FileType::RegularFile {
                return Err(RpcError::NotRegular);
            }
            let wr = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW;
            let dst = rustix::fs::openat(
                ddir,
                dname,
                wr | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            )
            .map_err(io_rpc)?;
            copy_bytes(stream, src.as_fd(), dst.as_fd(), buf)?;
            rustix::fs::fchmod(&dst, mode).map_err(io_rpc)
        }
        FileType::Directory => {
            if depth >= DEPTH_MAX {
                return Err(io_rpc(Errno::LOOP));
            }
            let dflags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let from = rustix::fs::openat(sdir, sname, dflags, Mode::empty()).map_err(io_rpc)?;
            // Like Delete: a mount inside the tree (another file system, or a bind mount that may
            // loop back to an ancestor) is not walked into.
            if !same_mount(sdir, from.as_fd())? {
                return Err(other_mount("a mounted file system inside is not copied"));
            }
            let names = entry_names(from.as_fd())?;
            rustix::fs::mkdirat(ddir, dname, Mode::from_raw_mode(0o700)).map_err(io_rpc)?;
            let to = rustix::fs::openat(ddir, dname, dflags, Mode::empty()).map_err(io_rpc)?;
            for n in names {
                let Some(cst) = lstat(from.as_fd(), &n)? else {
                    continue;
                };
                copy_entry(
                    stream,
                    (from.as_fd(), &n, &cst),
                    (to.as_fd(), &n),
                    depth + 1,
                    buf,
                )?;
            }
            rustix::fs::fchmod(&to, mode).map_err(io_rpc)
        }
        _ => Err(RpcError::NotRegular),
    }
}

fn copy_bytes(
    stream: &Stream,
    src: BorrowedFd<'_>,
    dst: BorrowedFd<'_>,
    buf: &mut Vec<u8>,
) -> Result<(), RpcError> {
    buf.resize(COPY_CHUNK, 0);
    loop {
        if stream.is_cancelled() {
            return Err(RpcError::Cancelled);
        }
        let n = match rustix::io::read(src, buf.as_mut_slice()) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(Errno::INTR) => continue,
            Err(e) => return Err(io_rpc(e)),
        };
        write_all(dst, buf.get(..n).unwrap_or_default())?;
    }
}

/// The names in a directory, `.` and `..` left out. Read in full before the caller changes the
/// directory.
fn entry_names(dir: BorrowedFd<'_>) -> Result<Vec<Vec<u8>>, RpcError> {
    let mut d = Dir::read_from(dir).map_err(io_rpc)?;
    let mut out = Vec::new();
    while let Some(entry) = d.read() {
        let entry = entry.map_err(io_rpc)?;
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." {
            out.push(name.to_vec());
        }
    }
    Ok(out)
}

/// Whether two open entries sit on the same mount. The mount id where the kernel gives it (5.8+):
/// a bind mount of the same file system has the device of its source but is another mount, and
/// one of an ancestor would make a walk loop. Else the device.
fn same_mount(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> Result<bool, RpcError> {
    let mnt = |fd| {
        rustix::fs::statx(fd, c"", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)
            .ok()
            .filter(|x| StatxFlags::from_bits_retain(x.stx_mask).contains(StatxFlags::MNT_ID))
            .map(|x| x.stx_mnt_id)
    };
    if let (Some(x), Some(y)) = (mnt(a), mnt(b)) {
        return Ok(x == y);
    }
    let dev = |fd| rustix::fs::fstat(fd).map(|st| token::stamp(&st).dev);
    Ok(dev(a).map_err(io_rpc)? == dev(b).map_err(io_rpc)?)
}

fn other_mount(msg: &str) -> RpcError {
    RpcError::Io {
        kind: u8::try_from(Errno::XDEV.raw_os_error()).unwrap_or(0),
        msg: msg.into(),
    }
}

// --- Delete -----------------------------------------------------------------------------------

/// Deletes an entry for good (D35): a file or link with `unlinkat`, a directory with everything in
/// it. A link is removed as the link and never followed, and the walk never crosses into another
/// file system mounted inside the tree.
fn delete(stream: &Stream, root: &Root, rel: &[u8]) -> Result<(), RpcError> {
    let p = place(root, rel, Open::DirPath)?;
    let st = lstat(p.dir.as_fd(), &p.name)?.ok_or(RpcError::NotFound)?;
    remove_entry(stream, p.dir.as_fd(), &p.name, &st, 0)
}

fn remove_entry(
    stream: &Stream,
    dir: BorrowedFd<'_>,
    name: &[u8],
    st: &Stat,
    depth: usize,
) -> Result<(), RpcError> {
    if stream.is_cancelled() {
        return Err(RpcError::Cancelled);
    }
    if kind(st) != FileType::Directory {
        return rustix::fs::unlinkat(dir, name, AtFlags::empty()).map_err(io_rpc);
    }
    if depth >= DEPTH_MAX {
        return Err(io_rpc(Errno::LOOP));
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        // Swapped for a link or a file since the lstat: removed as what it is now.
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return rustix::fs::unlinkat(dir, name, AtFlags::empty()).map_err(io_rpc);
        }
        Err(e) => return Err(io_rpc(e)),
    };
    if !same_mount(dir, fd.as_fd())? {
        return Err(other_mount("a mounted file system inside is not deleted"));
    }
    for n in entry_names(fd.as_fd())? {
        if let Some(cst) = lstat(fd.as_fd(), &n)? {
            remove_entry(stream, fd.as_fd(), &n, &cst, depth + 1)?;
        }
    }
    rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR).map_err(io_rpc)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;

    thread_local! {
        /// Makes the next replacing rename fail with this error (bind-mount seam).
        static RENAME_FAULT: Cell<Option<Errno>> = const { Cell::new(None) };
    }

    pub(super) fn rename_fault() -> Option<Errno> {
        RENAME_FAULT.with(Cell::take)
    }

    #[test]
    fn fs_write_tmp_name_stays_within_one_name_and_hides_the_file() {
        let rand = [0xabu8; 16];
        let short = tmp_name(b"main.rs", &rand);
        assert_eq!(short, b".main.rs.vr-tmp.abababababababab".to_vec());
        let long = tmp_name(&[b'x'; NAME_MAX], &rand);
        assert_eq!(long.len(), NAME_MAX);
        assert!(long.starts_with(b".x"));
        assert!(long.ends_with(b".vr-tmp.abababababababab"));
    }

    #[test]
    fn fs_write_only_temp_names_of_the_same_file_are_swept() {
        let prefix = tmp_prefix(b"a.txt");
        assert!(is_tmp_of(&tmp_name(b"a.txt", &[7; 16]), &prefix));
        assert!(!is_tmp_of(&tmp_name(b"a.txt.bak", &[7; 16]), &prefix));
        assert!(!is_tmp_of(b".a.txt.vr-tmp.0123456789ABCDEF", &prefix));
        assert!(!is_tmp_of(b".a.txt.vr-tmp.0123456789abcde", &prefix));
        assert!(!is_tmp_of(b"a.txt", &prefix));
        let long = [b'x'; NAME_MAX];
        assert!(is_tmp_of(&tmp_name(&long, &[1; 16]), &tmp_prefix(&long)));
    }

    #[test]
    fn fs_write_same_mount_tells_mounts_apart() {
        let open = |p: &std::path::Path| {
            rustix::fs::open(
                p,
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .expect("open")
        };
        let tmp = tempfile::tempdir().expect("tmp");
        fs::create_dir(tmp.path().join("sub")).expect("sub");
        let (a, b) = (open(tmp.path()), open(&tmp.path().join("sub")));
        assert!(same_mount(a.as_fd(), b.as_fd()).expect("same"));
        let (root, proc_) = (open("/".as_ref()), open("/proc".as_ref()));
        assert!(!same_mount(root.as_fd(), proc_.as_fd()).expect("other"));
    }

    #[test]
    fn fs_write_busy_or_cross_device_rename_leaves_the_file_and_no_temp() {
        // SEC-R14: a rename refused with EBUSY / EXDEV (bind mounts) is reported with its reason;
        // the old file is not written in place and the temp file is removed.
        for fault in [Errno::BUSY, Errno::XDEV] {
            let tmp = tempfile::tempdir().expect("tmp");
            fs::write(tmp.path().join("f"), b"old").expect("f");
            let dir = rustix::fs::open(
                tmp.path(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .expect("dir");
            let target = Place {
                dir,
                name: b"f".to_vec(),
            };
            let t = Temp::create(target.dir.as_fd(), b"f").expect("temp");
            write_all(t.fd.as_fd(), b"new").expect("write");
            let expect = Expect::Token(Token {
                stamp: token::stamp(
                    &rustix::fs::statat(&target.dir, "f", AtFlags::empty()).expect("st"),
                ),
                sha256: Sha256::digest(b"old").into(),
            });
            let save = Save {
                rel: b"f",
                expect: &expect,
                save_id: [1; 16],
                size: 3,
                sha256: Sha256::digest(b"new").into(),
                new_mode: None,
            };
            RENAME_FAULT.with(|c| c.set(Some(fault)));
            let res = commit(&target, t, &save, &AtomicBool::new(false));
            match res {
                Err(RpcError::Io { kind, msg }) => {
                    assert_eq!(i32::from(kind), fault.raw_os_error());
                    assert!(msg.contains("left unchanged"), "{msg}");
                }
                other => panic!("{fault:?}: {other:?}"),
            }
            assert_eq!(fs::read(tmp.path().join("f")).expect("read"), b"old");
            let names: Vec<_> = fs::read_dir(tmp.path())
                .expect("ls")
                .map(|e| e.expect("e").file_name())
                .collect();
            assert_eq!(names, vec![std::ffi::OsString::from("f")], "temp removed");
        }
    }
}
