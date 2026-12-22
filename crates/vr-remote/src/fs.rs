//! Remote file system adapter: [`RemoteFs`], the [`WorkspaceFs`] of a remote window.
//!
//! Every method is a request to the helper; nothing here reads or writes a local file, so a
//! remote path that also exists on this machine is never touched (SEC-R8). An absolute path is
//! mapped to `(root, rel)` by the open roots only to pick the root id: whether the file really
//! lies inside the root is decided by the helper after resolution (SEC-R11, SEC-R12).
//!
//! - Open keeps the helper's version token per path; a save sends it as the expected version with
//!   a fresh 128-bit `save_id`, the size and the sha256 of the bytes (SEC-R14). A save whose
//!   answer was lost after all bytes were sent is kept and can be re-sent with the same id and
//!   bytes ([`RemoteFs::resend_lost_saves`], SEC-R15). Until then the file may hold its bytes:
//!   a later save takes those for the user's own version, not for someone else's change. Opening
//!   the file sends it first; a reload, which the user asked for, drops it.
//! - `children` answers within [`fs_cache::LIST_WAIT`] or from the last listing, else
//!   `WouldBlock`, and announces the late answer as a synthetic `FsEvent::Modified(dir)`.
//!   Which of the first two it was is kept for the calling thread ([`take_listed`]).
//! - A read through a link that leaves the root needs the user's yes for that link path in this
//!   session ([`RemoteFs::allow_outside`]); the target the helper names is consent text for that
//!   prompt only and never reaches a log (SEC-R26).

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use vr_core::{Change, DiskState, DocError, Document, FsEvent, Saved, Transaction, WatchError};
use vr_fs::ops::{BatchResult, FsOpError};
use vr_fs::place::{PlaceKind, SaveHow, Seen, WatchSet, WorkspaceFs};
use vr_fs::tree::{Node, NodeKind, SymlinkTarget};
use vr_proto::ProtoError;
use vr_proto::limits::{DELETE_MAX, MAX_DATA, MAX_FILE};
use vr_proto::msg::{
    DirEntry, EntryKind, Expect, FileStat, LinkTo, Request, Response, RpcError, Stamp, Token,
};

use crate::error::RemoteError;
use crate::fs_cache::{self, Answer, Cache, Key};
use crate::remote::Remote;
use crate::session::{Item, Session, Stream};
use crate::watch::{self, Hub, OwnSaves};

/// Deadline of a call that moves no file content (stat, hash, create, rename, …).
pub const CALL_DEADLINE: Duration = Duration::from_secs(10);
/// Added to [`CALL_DEADLINE`] per started MiB of file content a call moves.
pub const PER_MIB: Duration = Duration::from_secs(1);
const MIB: u64 = 1024 * 1024;
/// Token re-checks after a reconnect that run at once ([`RemoteFs::changed_docs`]).
const HASHES_IN_FLIGHT: usize = 8;
/// Files whose version is kept after a read as a picture or video.
const MAX_VIEWED: usize = 4096;
/// Replaced lost saves of one path whose bytes are still known ([`LostSave::older`]).
const MAX_OLDER: usize = 16;

/// Why a remote file call failed, carried inside the `io::Error` of a `DocError::Io` or
/// `FsOpError::Io` so the caller can tell the cases apart ([`failure`]).
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum FsFailure {
    /// The path lies under no open workspace folder; nothing was sent.
    #[error("{} is not inside an open remote folder", path.display())]
    NotInRoot { path: PathBuf },
    /// The helper refused to follow a link at `path` out of the workspace folder. `target` is
    /// the link text the helper reported, for the "open it anyway?" prompt only (sanitize it
    /// before showing it; never log it).
    #[error("{} is a link that leaves the remote folder", path.display())]
    OutsideRoot { path: PathBuf, target: Vec<u8> },
    #[error("{0}")]
    Remote(RemoteError),
}

/// Debug shows no link target (SEC-R26): errors end up in logs through `{:?}`.
impl fmt::Debug for FsFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInRoot { path } => f.debug_struct("NotInRoot").field("path", path).finish(),
            Self::OutsideRoot { path, target } => f
                .debug_struct("OutsideRoot")
                .field("path", path)
                .field("target_len", &target.len())
                .finish(),
            Self::Remote(RemoteError::Rpc(RpcError::OutsideRoot { target })) => f
                .debug_struct("Remote(OutsideRoot)")
                .field("target_len", &target.len())
                .finish(),
            Self::Remote(e) => f.debug_tuple("Remote").field(e).finish(),
        }
    }
}

/// The [`FsFailure`] inside an error a [`RemoteFs`] method returned, if any.
pub fn failure(e: &io::Error) -> Option<&FsFailure> {
    e.get_ref()?.downcast_ref::<FsFailure>()
}

/// [`failure`] of a `DocError`.
pub fn doc_failure(e: &DocError) -> Option<&FsFailure> {
    match e {
        DocError::Io(e) => failure(e),
        _ => None,
    }
}

/// What a lost save that [`RemoteFs::resend_lost_saves`] put on the helper is to the document of
/// its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resent {
    /// Its own save, with the sha256 of the bytes: the version its next save expects.
    Own([u8; 32]),
    /// The save of another document, or a restored version: a change like any other.
    Other,
}

/// What a listing [`RemoteFs`] gave from `children` is: one read for that call, or the last
/// one kept while a fresher one is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    /// Read for this call, within the wait: nothing is announced for it.
    Fresh,
    /// The last listing kept: the fresher one is announced as `FsEvent::Modified(dir)` once it
    /// is in. `early`: an earlier late call's announcement was still to come (the two now share
    /// it), so whatever made this call, it was not that announcement.
    Stale { early: bool },
}

thread_local! {
    /// What the last `children` call on this thread gave ([`take_listed`]).
    static LISTED: std::cell::Cell<Option<Listed>> = const { std::cell::Cell::new(None) };
    /// What the last `seen` call on this thread found ([`take_changed_away`]).
    static CHANGED_AWAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `true` when the last [`RemoteFs`] `seen` call on this thread asked for a file `read_media`
/// read and its version is another one than the last known before the link was lost, also when
/// the file is gone or was read again since. Taken once; `false` when that call failed.
pub fn take_changed_away() -> bool {
    CHANGED_AWAY.with(std::cell::Cell::take)
}

/// What the last [`RemoteFs`] `children` call on this thread gave, and forgets it: `None`
/// when that call returned an error (`WouldBlock` included) or no call was made since the last
/// take. The answer is decided on the calling thread, so no other thread changes it.
pub fn take_listed() -> Option<Listed> {
    LISTED.with(std::cell::Cell::take)
}

fn kind_of(e: &RemoteError) -> io::ErrorKind {
    use io::ErrorKind as K;
    match e {
        RemoteError::Disconnected => K::NotConnected,
        RemoteError::Timeout => K::TimedOut,
        RemoteError::Cancelled => K::Interrupted,
        RemoteError::Busy => K::ResourceBusy,
        RemoteError::Overflow => K::OutOfMemory,
        RemoteError::Invalid(_) => K::InvalidInput,
        RemoteError::Rpc(r) => match r {
            RpcError::NotFound => K::NotFound,
            RpcError::Denied | RpcError::OutsideRoot { .. } => K::PermissionDenied,
            RpcError::NotDir => K::NotADirectory,
            RpcError::IsDir => K::IsADirectory,
            RpcError::Exists => K::AlreadyExists,
            RpcError::TooLarge { .. } => K::FileTooLarge,
            RpcError::BadPath | RpcError::NotRegular | RpcError::BadRequest(_) => K::InvalidInput,
            RpcError::Busy(_) => K::ResourceBusy,
            RpcError::Unsupported => K::Unsupported,
            RpcError::Cancelled => K::Interrupted,
            RpcError::Timeout => K::TimedOut,
            RpcError::Conflict { .. } | RpcError::ChangedWhileReading => K::Other,
            RpcError::NoGit
            | RpcError::GitRefused
            | RpcError::Reserved
            | RpcError::Proto { .. }
            | RpcError::Io { .. } => K::Other,
        },
    }
}

/// `e` as an `io::Error` about `path`. An `OutsideRoot` answer keeps its link target for the
/// prompt; every other answer keeps its kind.
pub(crate) fn io_of(e: RemoteError, path: &Path) -> io::Error {
    let kind = kind_of(&e);
    let f = match e {
        RemoteError::Rpc(RpcError::OutsideRoot { target }) => FsFailure::OutsideRoot {
            path: path.to_path_buf(),
            target,
        },
        e => FsFailure::Remote(e),
    };
    io::Error::new(kind, f)
}

fn doc_err(e: RemoteError, path: &Path) -> DocError {
    match e {
        RemoteError::Rpc(RpcError::Denied) => DocError::PermissionDenied(path.to_path_buf()),
        e => DocError::Io(io_of(e, path)),
    }
}

/// `e` of an operation from `from` to `to` (both the same path for a one-path operation).
fn op_err(e: RemoteError, from: &Path, to: &Path) -> FsOpError {
    match e {
        RemoteError::Rpc(RpcError::Exists) => FsOpError::AlreadyExists(to.to_path_buf()),
        RemoteError::Rpc(RpcError::NotFound) => FsOpError::NotFound(from.to_path_buf()),
        RemoteError::Rpc(RpcError::OutsideRoot { .. }) => {
            FsOpError::OutsideRoot(from.to_path_buf())
        }
        e => FsOpError::Io {
            path: from.to_path_buf(),
            source: io_of(e, from),
        },
    }
}

/// Why a path cannot be named on the wire; nothing was sent.
#[derive(Debug)]
pub(crate) enum Unplaced {
    NotInRoot,
    BadPath,
}

impl Unplaced {
    pub(crate) fn io(&self, p: &Path) -> io::Error {
        match self {
            Unplaced::NotInRoot => io::Error::new(
                io::ErrorKind::PermissionDenied,
                FsFailure::NotInRoot {
                    path: p.to_path_buf(),
                },
            ),
            Unplaced::BadPath => io::Error::new(
                io::ErrorKind::InvalidInput,
                FsFailure::Remote(RemoteError::Rpc(RpcError::BadPath)),
            ),
        }
    }

    fn doc(&self, p: &Path) -> DocError {
        DocError::Io(self.io(p))
    }

    fn op(&self, p: &Path) -> FsOpError {
        match self {
            Unplaced::NotInRoot => FsOpError::OutsideRoot(p.to_path_buf()),
            Unplaced::BadPath => FsOpError::Io {
                path: p.to_path_buf(),
                source: self.io(p),
            },
        }
    }
}

/// One workspace folder opened on the helper. `dev`/`ino` are the helper's first answer, for the
/// reconnect fence (SEC-R16, R21).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootInfo {
    pub id: u32,
    /// The helper's resolved path; paths below it name files of this root.
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

/// Moves the entries of `from` and below to `to`; what `to` and below held is dropped.
fn move_entries<V>(map: &mut HashMap<PathBuf, V>, from: &Path, to: &Path) {
    map.retain(|p, _| !p.starts_with(to));
    let moved: Vec<PathBuf> = map
        .keys()
        .filter(|p| p.starts_with(from))
        .cloned()
        .collect();
    for p in moved {
        if let (Some(v), Ok(rest)) = (map.remove(&p), p.strip_prefix(from)) {
            map.insert(to.join(rest), v);
        }
    }
}

/// What this place knows about a file it opened or saved.
#[derive(Debug, Clone)]
struct DocMeta {
    token: Option<Token>,
    max_highlight: u64,
}

/// The versions (`None`: absent) of a file read as a picture or video.
#[derive(Debug)]
struct Viewed {
    /// The last one and the link generation that gave it.
    seen: Option<(u64, Option<Token>)>,
    /// The last one of the link before that.
    before: Option<Option<Token>>,
    used: Instant,
}

impl Viewed {
    /// Keeps `now` as the version the link `generation` gave, unless a newer link already gave
    /// one. `true` when the file is another one than before the link was lost.
    fn note(&mut self, generation: u64, now: Option<Token>) -> bool {
        self.used = Instant::now();
        match self.seen {
            Some((g, _)) if g > generation => {}
            Some((g, last)) if g < generation => {
                self.before = Some(last);
                self.seen = Some((generation, now));
            }
            _ => self.seen = Some((generation, now)),
        }
        matches!((self.before, self.seen), (Some(b), Some((_, n))) if b != n)
    }
}

/// Marks `p` as used now; a new one takes the place of the one unused longest when `map` is full.
fn use_viewed(map: &mut HashMap<PathBuf, Viewed>, p: &Path) {
    let used = Instant::now();
    if let Some(v) = map.get_mut(p) {
        v.used = used;
        return;
    }
    if map.len() >= MAX_VIEWED {
        let oldest = map.iter().min_by_key(|(_, v)| v.used);
        if let Some(old) = oldest.map(|(p, _)| p.clone()) {
            map.remove(&old);
        }
    }
    map.insert(
        p.to_path_buf(),
        Viewed {
            seen: None,
            before: None,
            used,
        },
    );
}

/// A save whose bytes all went out but whose answer never came (link down, deadline).
#[derive(Clone)]
struct LostSave {
    path: PathBuf,
    expect: Expect,
    save_id: [u8; 16],
    bytes: Arc<Vec<u8>>,
    sha256: [u8; 32],
    new_mode: Option<u32>,
    /// The sha256 of the own saves this own one replaced: any of them may have landed.
    older: Vec<[u8; 32]>,
    /// Saved to the document's own path. Else (a Save As, a restored version) the document of
    /// `path` does not have this text: to it, these bytes are a change like any other.
    own: bool,
}

impl LostSave {
    /// `now` has the bytes of this save or of one it replaced, and the document of the path
    /// builds on them.
    fn is_own(&self, now: &Token) -> bool {
        self.own && (self.sha256 == now.sha256 || self.older.contains(&now.sha256))
    }
}

/// Paths a save, a resend or a check works on, one at a time each: a resend that ran beside a
/// newer save of the same path could land after it.
#[derive(Default)]
struct Turns {
    taken: Mutex<HashSet<PathBuf>>,
    cv: Condvar,
}

impl Turns {
    /// Waits until `p` is free and takes it. A thread takes one path at a time, never two.
    fn take(&self, p: &Path) -> Turn<'_> {
        let mut taken = lock(&self.taken);
        while !taken.insert(p.to_path_buf()) {
            taken = self.cv.wait(taken).unwrap_or_else(|p| p.into_inner());
        }
        Turn {
            turns: self,
            path: p.to_path_buf(),
        }
    }
}

/// A path taken from [`Turns`]; free again when dropped.
struct Turn<'a> {
    turns: &'a Turns,
    path: PathBuf,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.turns.taken).remove(&self.path);
        self.turns.cv.notify_all();
    }
}

/// How a write ended other than with `Written`.
#[derive(Debug)]
enum WriteFail {
    /// The file is not the expected version (`Conflict`, or `Exists` for an `Absent` save).
    Conflict,
    Other(DocError),
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) struct Shared {
    pub(crate) remote: Remote,
    roots: Mutex<Vec<RootInfo>>,
    /// Folders the helper answered to be gone, or no folder any more, when they were opened.
    gone_roots: Mutex<HashSet<PathBuf>>,
    docs: Mutex<HashMap<PathBuf, DocMeta>>,
    /// The files `read_media` read. Only for [`take_changed_away`]: never the version a save
    /// expects.
    media: Mutex<HashMap<PathBuf, Viewed>>,
    outside_ok: Mutex<HashSet<PathBuf>>,
    lost: Mutex<Vec<LostSave>>,
    turns: Turns,
    cache: Cache,
    pub(crate) hub: Hub,
    pub(crate) own: OwnSaves,
    base: Duration,
    /// Test seam, see [`RemoteFs::set_locate_hook`].
    #[cfg(feature = "testkit")]
    locate_hook: Mutex<Option<LocateHook>>,
}

#[cfg(feature = "testkit")]
type LocateHook = Arc<dyn Fn(&Path) + Send + Sync>;

impl Shared {
    /// The deadline of a call that moves `bytes` of file content.
    fn deadline(&self, bytes: u64) -> Duration {
        let mib = u32::try_from(bytes.div_ceil(MIB)).unwrap_or(u32::MAX);
        self.base.saturating_add(PER_MIB.saturating_mul(mib))
    }

    /// Deadline of a call without file content.
    pub(crate) fn call_deadline(&self) -> Duration {
        self.base
    }

    /// The session a request built from root ids goes out on; take it *before* the ids
    /// ([`locate`](Self::locate) needs it).
    pub(crate) fn live(&self) -> Live {
        Live(self.remote.live_session())
    }

    /// `true` while `live` is still the live session (no reconnect since it was taken).
    fn still_live(&self, live: &Live) -> bool {
        matches!(
            (&live.0, self.remote.live_session()),
            (Ok((_, g)), Ok((_, now))) if *g == now
        )
    }

    /// `(root id, rel)` of `p` for a request sent on `live`, which must be taken before this
    /// call (see [`Live`]).
    pub(crate) fn locate(&self, _live: &Live, p: &Path) -> Result<(u32, Vec<u8>), Unplaced> {
        let placed = self.root_of(p)?;
        self.seam(p);
        Ok(placed)
    }

    #[cfg(feature = "testkit")]
    fn seam(&self, p: &Path) {
        let hook = lock(&self.locate_hook).clone();
        if let Some(f) = hook {
            f(p);
        }
    }

    #[cfg(not(feature = "testkit"))]
    fn seam(&self, _p: &Path) {}

    /// `(root id, rel)` of `p`: the open root with the longest path that `p` lies below. For
    /// naming a path only; an id for a request comes from [`locate`](Self::locate).
    pub(crate) fn root_of(&self, p: &Path) -> Result<(u32, Vec<u8>), Unplaced> {
        if !p.is_absolute() {
            return Err(Unplaced::NotInRoot);
        }
        let (id, rest) = {
            let roots = lock(&self.roots);
            let best = roots
                .iter()
                .filter(|r| p.starts_with(&r.path))
                .max_by_key(|r| r.path.components().count())
                .ok_or(Unplaced::NotInRoot)?;
            let rest = p
                .strip_prefix(&best.path)
                .map_err(|_| Unplaced::NotInRoot)?;
            (best.id, rest.to_path_buf())
        };
        Ok((id, rel_bytes(&rest)?))
    }

    /// The paths of the open workspace folders.
    pub(crate) fn root_paths(&self) -> Vec<PathBuf> {
        lock(&self.roots).iter().map(|r| r.path.clone()).collect()
    }

    /// The path a wire `(root, rel)` names, or `None` for an unknown root or a `rel` that breaks
    /// the wire rule (the server is untrusted, SEC-R7).
    pub(crate) fn path_of(&self, root: u32, rel: &[u8]) -> Option<PathBuf> {
        let base = lock(&self.roots)
            .iter()
            .find(|r| r.id == root)
            .map(|r| r.path.clone())?;
        if rel.is_empty() {
            return Some(base);
        }
        let rel = Path::new(std::ffi::OsStr::from_bytes(rel));
        let plain = !rel.as_os_str().as_bytes().contains(&0)
            && rel.components().all(|c| matches!(c, Component::Normal(_)));
        plain.then(|| base.join(rel))
    }

    fn meta(&self, p: &Path) -> Option<DocMeta> {
        lock(&self.docs).get(p).cloned()
    }

    fn lost_save(&self, p: &Path) -> Option<LostSave> {
        lock(&self.lost).iter().find(|l| l.path == p).cloned()
    }

    /// `now`, the version of `p` on the helper, has the bytes of a lost save the document's text
    /// builds on: the user's own, not a foreign change. The caller has the turn of `p`.
    fn is_lost_save(&self, p: &Path, now: &Token) -> bool {
        self.lost_save(p).is_some_and(|l| l.is_own(now))
    }

    /// After a successful rename or move: the entries of `from` and of every path below it
    /// follow to `to` (whole components, so `/a/b` never matches `/a/bc`). What `to` and below
    /// held before is gone with the replaced files. A rename onto its own path keeps all.
    fn move_docs(&self, from: &Path, to: &Path) {
        if from == to {
            return;
        }
        move_entries(&mut lock(&self.docs), from, to);
        move_entries(&mut lock(&self.media), from, to);
    }

    fn set_token(&self, p: &Path, token: Option<Token>, max_highlight: Option<u64>) {
        // Held as text now: its text token is the one to compare, and a picture read still
        // under way finds no entry to note its version in.
        lock(&self.media).remove(p);
        let mut docs = lock(&self.docs);
        let e = docs.entry(p.to_path_buf()).or_insert(DocMeta {
            token: None,
            max_highlight: max_highlight.unwrap_or(u64::MAX),
        });
        e.token = token;
        if let Some(m) = max_highlight {
            e.max_highlight = m;
        }
    }

    /// Keeps the version `live` gave of a file read as a picture or video ([`Viewed::note`]);
    /// any other file is left alone.
    fn note_viewed(&self, live: &Live, p: &Path, now: Option<Token>) -> bool {
        let Ok((_, generation)) = &live.0 else {
            return false;
        };
        lock(&self.media)
            .get_mut(p)
            .is_some_and(|v| v.note(*generation, now))
    }

    /// `p` lies in no open folder but in one that was gone when it was to be opened.
    fn in_gone_root(&self, p: &Path) -> bool {
        matches!(self.root_of(p), Err(Unplaced::NotInRoot))
            && lock(&self.gone_roots).iter().any(|r| p.starts_with(r))
    }

    fn outside_allowed(&self, p: &Path) -> bool {
        lock(&self.outside_ok).contains(p)
    }

    /// `Stat` of `p`.
    pub(crate) fn stat(&self, p: &Path) -> Result<FileStat, RemoteError> {
        let live = self.live();
        let (root, rel) = self
            .locate(&live, p)
            .map_err(|_| RemoteError::Rpc(RpcError::BadPath))?;
        match live.call(Request::Stat { root, rel }, self.call_deadline())? {
            Response::Stat(s) => Ok(s),
            _ => Err(RemoteError::Disconnected),
        }
    }
}

/// The live session and its generation, taken before the root ids of a request are read.
///
/// Root ids are numbers of one helper process (SEC-R16): after a reconnect the same folder
/// can have another id, and an old id can name another folder. The supervisor installs the
/// new helper's ids before it makes the new session live, so ids read after this snapshot
/// belong to its helper; when the ids moved in between, the snapshot is the session that
/// dropped, which refuses every request. A request with root ids is sent only on the `Live`
/// it read them under, so it never reaches a helper that did not hand them out.
pub(crate) struct Live(Result<(Session, u64), RemoteError>);

impl Live {
    fn session(&self) -> Result<&Session, RemoteError> {
        match &self.0 {
            Ok((s, _)) => Ok(s),
            Err(e) => Err(e.clone()),
        }
    }

    pub(crate) fn call(&self, req: Request, deadline: Duration) -> Result<Response, RemoteError> {
        self.session()?.call(req, deadline)
    }

    pub(crate) fn open(&self, req: Request) -> Result<Stream, RemoteError> {
        self.session()?.open(req)
    }

    /// The session and its generation, for work that outlives this call (a listing fetch).
    pub(crate) fn parts(&self) -> Result<(Session, u64), RemoteError> {
        self.0.clone()
    }
}

/// Wire form of a path below a root: components joined by `/`, each a plain name.
fn rel_bytes(rest: &Path) -> Result<Vec<u8>, Unplaced> {
    let mut out = Vec::new();
    for c in rest.components() {
        let Component::Normal(name) = c else {
            return Err(Unplaced::BadPath);
        };
        if !out.is_empty() {
            out.push(b'/');
        }
        out.extend_from_slice(name.as_bytes());
    }
    if out.contains(&0) {
        return Err(Unplaced::BadPath);
    }
    Ok(out)
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn fresh_save_id() -> io::Result<[u8; 16]> {
    let mut b = [0u8; 16];
    let mut got = 0;
    while let Some(rest) = b.get_mut(got..) {
        if rest.is_empty() {
            break;
        }
        got += rustix::rand::getrandom(rest, rustix::rand::GetRandomFlags::empty())?;
    }
    Ok(b)
}

// --- Seen: a token (or "absent") in a fixed byte layout ------------------------------------------

const SEEN_ABSENT: u8 = 0;
const SEEN_TOKEN: u8 = 1;
const SEEN_LEN: usize = 1 + 8 + 8 + 8 + 16 + 16 + 4 + 32;

fn seen_of(token: Option<&Token>) -> Seen {
    let Some(t) = token else {
        return Seen::remote(vec![SEEN_ABSENT]);
    };
    let s = &t.stamp;
    let mut b = Vec::with_capacity(SEEN_LEN);
    b.push(SEEN_TOKEN);
    b.extend_from_slice(&s.dev.to_le_bytes());
    b.extend_from_slice(&s.ino.to_le_bytes());
    b.extend_from_slice(&s.size.to_le_bytes());
    b.extend_from_slice(&s.mtime_ns.to_le_bytes());
    b.extend_from_slice(&s.ctime_ns.to_le_bytes());
    b.extend_from_slice(&s.mode.to_le_bytes());
    b.extend_from_slice(&t.sha256);
    Seen::remote(b)
}

fn take<const N: usize>(b: &[u8], at: &mut usize) -> Option<[u8; N]> {
    let out = b.get(*at..*at + N)?.try_into().ok()?;
    *at += N;
    Some(out)
}

/// The expected version a `Seen` names; a local version or a malformed one is refused.
fn expect_of(seen: &Seen) -> Result<Expect, DocError> {
    let bad = || {
        DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a version of a remote file",
        ))
    };
    let b = seen.as_remote().ok_or_else(bad)?;
    match b {
        [SEEN_ABSENT] => Ok(Expect::Absent),
        [SEEN_TOKEN, ..] if b.len() == SEEN_LEN => {
            let mut at = 1;
            let t = (|| {
                Some(Token {
                    stamp: Stamp {
                        dev: u64::from_le_bytes(take(b, &mut at)?),
                        ino: u64::from_le_bytes(take(b, &mut at)?),
                        size: u64::from_le_bytes(take(b, &mut at)?),
                        mtime_ns: i128::from_le_bytes(take(b, &mut at)?),
                        ctime_ns: i128::from_le_bytes(take(b, &mut at)?),
                        mode: u32::from_le_bytes(take(b, &mut at)?),
                    },
                    sha256: take(b, &mut at)?,
                })
            })();
            t.map(Expect::Token).ok_or_else(bad)
        }
        _ => Err(bad()),
    }
}

/// The save may still go through later: the link is down, the deadline passed, or the helper is
/// still running it.
fn is_passing(e: &DocError) -> bool {
    matches!(e, DocError::Io(e) if matches!(
        e.kind(),
        io::ErrorKind::NotConnected | io::ErrorKind::TimedOut | io::ErrorKind::ResourceBusy
    ))
}

/// A path's index in the caller's list and its name below the root.
type Indexed = (usize, Vec<u8>);

/// `p` is absolute and written in normal form: `/` then plain components, one slash apart.
fn normal_absolute(p: &Path) -> bool {
    let mut c = p.components();
    // `components` hides an inner `.`, a doubled or a trailing slash: the rebuilt path must
    // be the same bytes.
    c.next() == Some(Component::RootDir)
        && c.all(|x| matches!(x, Component::Normal(_)))
        && p.components().collect::<PathBuf>().as_os_str() == p.as_os_str()
}

fn expect_of_token(t: Option<Token>) -> Expect {
    t.map_or(Expect::Absent, Expect::Token)
}

// --- the place -------------------------------------------------------------------------------------

/// The workspace file system of one remote window; cheap to clone, shared across threads.
#[derive(Clone)]
pub struct RemoteFs {
    sh: Arc<Shared>,
}

impl fmt::Debug for RemoteFs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteFs")
            .field("roots", &lock(&self.sh.roots).len())
            .finish_non_exhaustive()
    }
}

impl RemoteFs {
    pub fn new(remote: Remote) -> RemoteFs {
        Self::with_deadline(remote, CALL_DEADLINE)
    }

    /// Like [`new`](Self::new) with another base deadline (tests shorten it).
    pub fn with_deadline(remote: Remote, base: Duration) -> RemoteFs {
        RemoteFs {
            sh: Arc::new(Shared {
                remote,
                roots: Mutex::new(Vec::new()),
                gone_roots: Mutex::new(HashSet::new()),
                docs: Mutex::new(HashMap::new()),
                media: Mutex::new(HashMap::new()),
                outside_ok: Mutex::new(HashSet::new()),
                lost: Mutex::new(Vec::new()),
                turns: Turns::default(),
                cache: Cache::default(),
                hub: Hub::default(),
                own: OwnSaves::default(),
                base,
                #[cfg(feature = "testkit")]
                locate_hook: Mutex::new(None),
            }),
        }
    }

    pub fn remote(&self) -> &Remote {
        &self.sh.remote
    }

    /// Test seam: `f` runs with every path this place maps to a root id for a request, and with
    /// every folder [`open_root`](Self::open_root) got an answer for, before the request is
    /// sent or the answer kept (tests hold an operation there across a reconnect).
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn set_locate_hook(&self, f: impl Fn(&Path) + Send + Sync + 'static) {
        *lock(&self.sh.locate_hook) = Some(Arc::new(f));
    }

    /// Opens `path` as a workspace folder on the helper and returns the helper's resolved path
    /// of it; files of the folder are then named below that path. Opening a folder that is
    /// already open returns it again.
    pub fn open_root(&self, path: &Path) -> Result<PathBuf, RemoteError> {
        let req = Request::OpenRoot {
            path: path.as_os_str().as_bytes().to_vec(),
        };
        let live = self.sh.live();
        let answer = live.call(req, self.sh.call_deadline());
        if let Err(RemoteError::Rpc(RpcError::NotFound | RpcError::NotDir)) = &answer {
            lock(&self.sh.gone_roots).insert(path.to_path_buf());
        }
        let Response::Root {
            root,
            real,
            dev,
            ino,
        } = answer?
        else {
            return Err(RemoteError::Disconnected);
        };
        lock(&self.sh.gone_roots).remove(path);
        let real = PathBuf::from(OsString::from_vec(real));
        if !normal_absolute(&real) {
            // Every file of the root is named below this path: a `..`, `.` or doubled slash
            // would let paths match it that the helper never meant (SEC-R7).
            self.close_id(&live, root);
            return Err(RemoteError::Invalid(ProtoError::Bound(
                "Response::Root.real",
            )));
        }
        self.sh.seam(path);
        let mut roots = lock(&self.sh.roots);
        // The id is the answering helper's. A reconnect since the request re-opened only the
        // folders it saw, so this one would keep an id the new helper never gave out (the
        // roots lock keeps the supervisor from reading the folders while this is decided).
        if !self.sh.still_live(&live) {
            return Err(RemoteError::Disconnected);
        }
        if roots.iter().any(|r| r.path == real) {
            drop(roots);
            self.close_id(&live, root);
            return Ok(real);
        }
        roots.push(RootInfo {
            id: root,
            path: real.clone(),
            dev,
            ino,
        });
        Ok(real)
    }

    /// Closes the workspace folder opened as `path` (the path [`open_root`](Self::open_root)
    /// returned).
    pub fn close_root(&self, path: &Path) {
        let live = self.sh.live();
        let id = {
            let mut roots = lock(&self.sh.roots);
            let Some(at) = roots.iter().position(|r| r.path == path) else {
                return;
            };
            roots.remove(at).id
        };
        self.close_id(&live, id);
    }

    fn close_id(&self, live: &Live, id: u32) {
        self.sh.cache.forget_root(id);
        if let Err(e) = live.call(Request::CloseRoot { root: id }, self.sh.call_deadline()) {
            tracing::debug!(root = id, error = %e, "close root failed");
        }
    }

    /// The open workspace folders.
    pub fn roots(&self) -> Vec<RootInfo> {
        lock(&self.sh.roots).clone()
    }

    /// Names and "is a folder" of the entries of the absolute server folder `dir`, for the
    /// remote folder picker.
    pub fn browse(&self, dir: &Path, hidden: bool) -> Result<Vec<(OsString, bool)>, RemoteError> {
        self.sh.remote.browse(dir, hidden)
    }

    /// Records the user's yes to reading through the link at `path`, which leads out of the
    /// workspace folder. Asked once per link path: later reads of `path` in this session follow
    /// the link without asking again. Writes through it stay refused by the helper (SEC-R12).
    pub fn allow_outside(&self, path: &Path) {
        lock(&self.sh.outside_ok).insert(path.to_path_buf());
    }

    pub fn is_outside_allowed(&self, path: &Path) -> bool {
        self.sh.outside_allowed(path)
    }

    /// Saves whose answer was lost after all their bytes were sent.
    pub fn lost_saves(&self) -> usize {
        lock(&self.sh.lost).len()
    }

    /// Re-sends and reports every lost save, with its own `save_id` and bytes (SEC-R15), but one a
    /// newer save of its path replaced meanwhile. It leaves the list only with an answer about its
    /// file: any failure but `ChangedOnDisk` keeps it for the next call and the next save.
    pub fn resend_lost_saves(&self) -> Vec<(PathBuf, Result<Resent, DocError>)> {
        let paths: Vec<PathBuf> = lock(&self.sh.lost).iter().map(|l| l.path.clone()).collect();
        paths
            .into_iter()
            .filter_map(|p| {
                let _turn = self.sh.turns.take(&p);
                let l = self.sh.lost_save(&p)?;
                let sent = match self.resend(&l) {
                    // No word about the file, which may have the save all the same.
                    Err(e) if !matches!(e, DocError::ChangedOnDisk) => match self.hash(&p) {
                        Ok(Some(now)) if now.sha256 == l.sha256 => Ok(now),
                        _ => return Some((p, Err(e))),
                    },
                    r => r,
                };
                let r = match sent {
                    Ok(t) if l.own => {
                        self.sh.set_token(&p, Some(t), None);
                        Ok(Resent::Own(l.sha256))
                    }
                    // The document of the path keeps its version: its next save must ask.
                    Ok(_) => Ok(Resent::Other),
                    Err(e) => Err(e),
                };
                lock(&self.sh.lost).retain(|k| k.path != p);
                Some((p, r))
            })
            .collect()
    }

    /// Sends `l` again, over the version it expects or an older lost save that landed;
    /// `ChangedOnDisk`: neither is there any more. The caller has the turn of its path, and takes
    /// it from the list once the answer is noted.
    fn resend(&self, l: &LostSave) -> Result<Token, DocError> {
        let send = |expect| {
            self.send_write(
                &l.path,
                l.bytes.clone(),
                expect,
                l.new_mode,
                Some(l.save_id),
                l.own,
            )
        };
        let mut r = send(l.expect.clone());
        if matches!(r, Err(WriteFail::Conflict)) && !l.older.is_empty() {
            match self.hash(&l.path) {
                Ok(Some(now)) if l.is_own(&now) => r = send(Expect::Token(now)),
                Err(e) if is_passing(&e) => return Err(e),
                _ => {}
            }
        }
        match r {
            Ok(t) => Ok(t),
            Err(WriteFail::Conflict) => Err(DocError::ChangedOnDisk),
            Err(WriteFail::Other(e)) => Err(e),
        }
    }

    /// Opens the watch stream again and re-sends every watched path (after a reconnect).
    pub fn rearm_watches(&self) -> Result<(), RemoteError> {
        watch::rearm(&self.sh)
    }

    /// Deadline of a call without file content (supervisor use).
    pub(crate) fn call_deadline(&self) -> Duration {
        self.sh.call_deadline()
    }

    /// Moves each open root named in `ids` to the id a new helper gave it, once the reconnect
    /// fence passed (R21). Listings cached under the old ids are dropped.
    pub(crate) fn adopt_root_ids(&self, ids: &[(PathBuf, u32)]) {
        let old: Vec<u32> = {
            let mut roots = lock(&self.sh.roots);
            let old = roots.iter().map(|r| r.id).collect();
            for r in roots.iter_mut() {
                if let Some((_, id)) = ids.iter().find(|(p, _)| *p == r.path) {
                    r.id = *id;
                }
            }
            old
        };
        for id in old {
            self.sh.cache.forget_root(id);
        }
    }

    /// Files whose token on the helper is not the known one any more (or that are gone), looked at
    /// after a reconnect. Left out: a held save's file, as its resend reports its own conflict, and
    /// one saved or read again during the look, as that call met any foreign change itself.
    pub(crate) fn changed_docs(&self) -> Vec<PathBuf> {
        let held: HashSet<PathBuf> = lock(&self.sh.lost).iter().map(|l| l.path.clone()).collect();
        let mut known: Vec<(PathBuf, Token)> = lock(&self.sh.docs)
            .iter()
            .filter(|(p, _)| !held.contains(*p))
            .filter_map(|(p, m)| m.token.map(|t| (p.clone(), t)))
            .collect();
        {
            // An SVG that went on as a picture still has its text's token here. Large files:
            // hashing them now would hold back the lost saves and `Reconnected`.
            let media = lock(&self.sh.media);
            known.retain(|(p, _)| !media.contains_key(p));
        }
        // A few hashes in flight at once: one by one, each a full round trip (and a read of the
        // file on the helper), many open files would hold `Reconnected` back for long.
        let next = AtomicUsize::new(0);
        let changed = Mutex::new(Vec::new());
        let check = || {
            while let Some((p, seen)) = known.get(next.fetch_add(1, Ordering::Relaxed)) {
                match self.hash(p) {
                    Ok(Some(now)) if now == *seen => {}
                    Ok(_) => {
                        // A save under way may be what the hash saw: its token comes first.
                        let _turn = self.sh.turns.take(p);
                        let held = self.sh.meta(p).and_then(|m| m.token) == Some(*seen);
                        if held && self.sh.lost_save(p).is_none() {
                            lock(&changed).push(p.clone());
                        }
                    }
                    // Not answerable now (link down again, root closed): the next check or
                    // save finds out.
                    Err(e) => tracing::debug!(error = %e, "token re-check failed"),
                }
            }
        };
        let workers = known.len().min(HASHES_IN_FLIGHT);
        thread::scope(|s| {
            for _ in 1..workers {
                // A thread that cannot start leaves its share to the others.
                let _ = thread::Builder::new().spawn_scoped(s, check);
            }
            check();
        });
        let mut changed = changed.into_inner().unwrap_or_else(|p| p.into_inner());
        changed.sort();
        changed
    }

    // --- reading -----------------------------------------------------------------------------

    /// Reads `p` whole: its bytes and token. `allow` sets `allow_outside` on the request.
    fn read(&self, p: &Path, allow: bool) -> Result<(Vec<u8>, Token), DocError> {
        self.read_max(&self.sh.live(), p, allow, MAX_FILE)
    }

    /// [`Self::read`] on `live` of a file of at most `max` bytes; a larger one fails with
    /// `FileTooLarge`.
    fn read_max(
        &self,
        live: &Live,
        p: &Path,
        allow: bool,
        max: u64,
    ) -> Result<(Vec<u8>, Token), DocError> {
        let (root, rel) = self.sh.locate(live, p).map_err(|u| u.doc(p))?;
        let mut st = live
            .open(Request::Read {
                root,
                rel,
                allow_outside: allow,
                max,
            })
            .map_err(|e| doc_err(e, p))?;
        st.set_deadline(Instant::now() + self.sh.deadline(max));
        let mut bytes = Vec::new();
        loop {
            match st.recv().map_err(|e| doc_err(e, p))? {
                Item::Data(d) => bytes.extend_from_slice(&d),
                Item::End | Item::Event(_) => {}
                Item::Done(Response::ReadDone { token, outside }) => {
                    // A server that followed a link out without being asked, or whose token does
                    // not cover the bytes it sent, is not believed.
                    if outside && !allow {
                        return Err(doc_err(
                            RemoteError::Rpc(RpcError::OutsideRoot { target: Vec::new() }),
                            p,
                        ));
                    }
                    if token.sha256 != sha256(&bytes) || token.stamp.size != bytes.len() as u64 {
                        return Err(doc_err(RemoteError::Rpc(RpcError::ChangedWhileReading), p));
                    }
                    return Ok((bytes, token));
                }
                Item::Done(_) => return Err(doc_err(RemoteError::Disconnected, p)),
            }
        }
    }

    /// `Hash` of `p`: its token now, `None` when it does not exist.
    fn hash(&self, p: &Path) -> Result<Option<Token>, DocError> {
        self.hash_on(&self.sh.live(), p)
    }

    fn hash_on(&self, live: &Live, p: &Path) -> Result<Option<Token>, DocError> {
        let (root, rel) = self.sh.locate(live, p).map_err(|u| u.doc(p))?;
        match live.call(Request::Hash { root, rel }, self.sh.deadline(MAX_FILE)) {
            Ok(Response::Token(t)) => Ok(Some(t)),
            Ok(_) => Err(doc_err(RemoteError::Disconnected, p)),
            Err(RemoteError::Rpc(RpcError::NotFound)) => Ok(None),
            Err(e) => Err(doc_err(e, p)),
        }
    }

    // --- writing -----------------------------------------------------------------------------

    /// One `Write`: the request, the bytes in frames of at most 64 KiB, `End`, the answer. A
    /// file over the helper's cap is refused here, before anything is sent. An answer that
    /// comes before all bytes are out (refused at open: `Busy`, `TooLarge`, a conflict) stops
    /// the sending.
    fn send_write(
        &self,
        p: &Path,
        bytes: Arc<Vec<u8>>,
        expect: Expect,
        new_mode: Option<u32>,
        save_id: Option<[u8; 16]>,
        own: bool,
    ) -> Result<Token, WriteFail> {
        let size = bytes.len() as u64;
        if size > MAX_FILE {
            return Err(WriteFail::Other(doc_err(
                RemoteError::Rpc(RpcError::TooLarge {
                    size,
                    max: MAX_FILE,
                }),
                p,
            )));
        }
        let live = self.sh.live();
        let (root, rel) = self
            .sh
            .locate(&live, p)
            .map_err(|u| WriteFail::Other(u.doc(p)))?;
        let save_id = match save_id {
            Some(id) => id,
            None => fresh_save_id().map_err(|e| WriteFail::Other(DocError::Io(e)))?,
        };
        let sha256 = sha256(&bytes);
        let req = Request::Write {
            root,
            rel,
            expect: expect.clone(),
            save_id,
            size,
            sha256,
            new_mode,
        };
        self.sh.own.begin(p);
        let r = self.write_stream(&live, p, req, &bytes);
        let stamp = r.as_ref().ok().map(|t| t.stamp);
        self.sh.own.finish(p, stamp);
        match r {
            Ok(t) => {
                // Another lost save of this path is older than the version now on the host.
                lock(&self.sh.lost).retain(|l| l.path != p || l.save_id == save_id);
                Ok(t)
            }
            Err((fail, all_sent)) => {
                if all_sent
                    && let WriteFail::Other(DocError::Io(e)) = &fail
                    && matches!(
                        e.kind(),
                        io::ErrorKind::NotConnected | io::ErrorKind::TimedOut
                    )
                {
                    // One lost save per path, the newest: it holds every older one's edits.
                    let mut lost = lock(&self.sh.lost);
                    let mut older = Vec::new();
                    if let Some(at) = lost.iter().position(|l| l.path == p) {
                        let l = lost.remove(at);
                        if own && l.own {
                            older = l.older;
                            older.retain(|o| *o != l.sha256);
                            older.push(l.sha256);
                            older.retain(|o| *o != sha256);
                        }
                        let over = older.len().saturating_sub(MAX_OLDER);
                        older.drain(..over);
                    }
                    lost.push(LostSave {
                        path: p.to_path_buf(),
                        expect,
                        save_id,
                        bytes,
                        sha256,
                        new_mode,
                        older,
                        own,
                    });
                }
                Err(fail)
            }
        }
    }

    /// The stream part of [`send_write`]; the flag tells whether all bytes and `End` went out.
    fn write_stream(
        &self,
        live: &Live,
        p: &Path,
        req: Request,
        bytes: &[u8],
    ) -> Result<Token, (WriteFail, bool)> {
        let fail = |e: RemoteError, sent: bool| {
            let f = match e {
                RemoteError::Rpc(RpcError::Conflict { .. }) => WriteFail::Conflict,
                RemoteError::Rpc(RpcError::Exists) => WriteFail::Conflict,
                e => WriteFail::Other(doc_err(e, p)),
            };
            (f, sent)
        };
        let mut st = live.open(req).map_err(|e| fail(e, false))?;
        st.set_deadline(Instant::now() + self.sh.deadline(bytes.len() as u64));
        let early = |item: Item| match item {
            Item::Done(Response::Written { token }) => Ok(token),
            _ => Err(fail(RemoteError::Disconnected, false)),
        };
        for chunk in bytes.chunks(MAX_DATA) {
            match st.recv_within(Duration::ZERO) {
                Ok(None) => {}
                Ok(Some(item @ Item::Done(_))) => return early(item),
                Ok(Some(_)) => {}
                Err(e) => return Err(fail(e, false)),
            }
            st.send_data(chunk).map_err(|e| fail(e, false))?;
        }
        st.send_end().map_err(|e| fail(e, false))?;
        loop {
            match st.recv().map_err(|e| fail(e, true))? {
                Item::Done(Response::Written { token }) => return Ok(token),
                Item::Done(_) => return Err(fail(RemoteError::Disconnected, true)),
                Item::Data(_) | Item::End | Item::Event(_) => {}
            }
        }
    }

    /// Saves `doc`'s bytes to `p` expecting `expect` there; on success the document is saved
    /// at the revision that was sent and `p` is its path.
    fn commit(
        &self,
        doc: &mut Document,
        p: &Path,
        bytes: Arc<Vec<u8>>,
        rev: u64,
        expect: Expect,
    ) -> Result<Saved, WriteFail> {
        let old = doc.path.clone();
        let own = old.as_deref() == Some(p);
        let token = self.send_write(p, bytes, expect, None, None, own)?;
        let max = old
            .as_deref()
            .and_then(|o| self.sh.meta(o))
            .map(|m| m.max_highlight);
        if !own && let Some(o) = &old {
            lock(&self.sh.docs).remove(o);
        }
        self.sh.set_token(p, Some(token), max);
        doc.path = Some(p.to_path_buf());
        doc.mark_saved_at(rev);
        Ok(Saved::default())
    }

    /// A save to the document's own path expecting the version it last loaded or saved.
    /// Like a local save, a file that is gone is recreated, and a file whose bytes are still
    /// the ones loaded (only touched) is replaced; so is one with the bytes of a lost save.
    fn save_own(
        &self,
        doc: &mut Document,
        p: &Path,
        bytes: Arc<Vec<u8>>,
        rev: u64,
    ) -> Result<Saved, DocError> {
        let mine = self.sh.meta(p).and_then(|m| m.token);
        let mut expect = expect_of_token(mine);
        for _ in 0..2 {
            match self.commit(doc, p, bytes.clone(), rev, expect.clone()) {
                Ok(s) => return Ok(s),
                Err(WriteFail::Other(e)) => return Err(e),
                Err(WriteFail::Conflict) => {}
            }
            let now = self.hash(p)?;
            expect = match (&mine, now) {
                (Some(_), None) => Expect::Absent,
                (Some(m), Some(n)) if m.sha256 == n.sha256 => Expect::Token(n),
                (_, Some(n)) if self.sh.is_lost_save(p, &n) => Expect::Token(n),
                _ => break,
            };
        }
        doc.set_disk_state(DiskState::ChangedOnDisk);
        Err(DocError::ChangedOnDisk)
    }

    /// A save expecting exactly `expect` at `p`; a conflict changes nothing.
    fn save_expecting(
        &self,
        doc: &mut Document,
        p: &Path,
        bytes: Arc<Vec<u8>>,
        rev: u64,
        expect: Expect,
        own: bool,
    ) -> Result<Saved, DocError> {
        match self.commit(doc, p, bytes, rev, expect) {
            Ok(s) => Ok(s),
            Err(WriteFail::Other(e)) => Err(e),
            Err(WriteFail::Conflict) => {
                if own {
                    doc.set_disk_state(DiskState::ChangedOnDisk);
                }
                Err(DocError::ChangedOnDisk)
            }
        }
    }

    /// Replaces `doc`'s text with `bytes` read from its file, as one undo step (vr-core's
    /// `reload` for a document whose bytes live on the helper).
    fn apply_reload(
        doc: &mut Document,
        path: &Path,
        bytes: Vec<u8>,
        max: u64,
    ) -> Result<(), DocError> {
        let fresh = Document::from_bytes(path, bytes, max)?;
        let text = fresh.buffer.text().to_string();
        if doc.buffer.text() != text.as_str() {
            let sel = doc.buffer.selection().clone();
            let len = doc.buffer.text().len_chars();
            doc.buffer.break_undo_group();
            doc.buffer
                .apply(Transaction::new(vec![Change::new(0, len, text)]).with_selection(sel));
            doc.buffer.break_undo_group();
        }
        doc.line_ending = fresh.line_ending;
        doc.encoding = fresh.encoding;
        doc.read_only = fresh.read_only;
        doc.highlight = fresh.highlight;
        let rev = doc.buffer.revision();
        doc.mark_saved_at(rev);
        Ok(())
    }

    // --- file operations ---------------------------------------------------------------------

    fn place(&self, live: &Live, p: &Path) -> Result<(u32, Vec<u8>), FsOpError> {
        self.sh.locate(live, p).map_err(|u| u.op(p))
    }

    fn op_call(&self, live: &Live, req: Request, from: &Path, to: &Path) -> Result<(), FsOpError> {
        match live.call(req, self.sh.call_deadline()) {
            Ok(_) => Ok(()),
            Err(e) => Err(op_err(e, from, to)),
        }
    }

    fn create(&self, p: &Path, dir: bool) -> Result<(), FsOpError> {
        let live = self.sh.live();
        let (root, rel) = self.place(&live, p)?;
        self.op_call(&live, Request::Create { root, rel, dir }, p, p)
    }
}

/// `to` is `from` or lies below it, so a copy or move would put a folder into itself.
fn into_itself(from: &Path, to: &Path) -> bool {
    to != from && to.starts_with(from)
}

impl WorkspaceFs for RemoteFs {
    fn kind(&self) -> PlaceKind {
        PlaceKind::Remote
    }

    fn open_doc(
        &self,
        path: &Path,
        max_highlight: u64,
        allow_outside: bool,
    ) -> Result<Document, DocError> {
        if allow_outside {
            self.allow_outside(path);
        }
        let allow = allow_outside || self.sh.outside_allowed(path);
        // A lost save of the file comes first, so its text is what is read. It leaves the list
        // only after the read: until then nobody has the version it made.
        let _turn = self.sh.turns.take(path);
        if let Some(l) = self.sh.lost_save(path) {
            match self.resend(&l) {
                Err(e) if is_passing(&e) => return Err(e),
                Err(e) => tracing::debug!(error = %e, "a lost save was not sent again"),
                Ok(_) => {}
            }
        }
        let (bytes, token) = self.read(path, allow)?;
        let doc = Document::from_bytes(path, bytes, max_highlight)?;
        self.sh.set_token(path, Some(token), Some(max_highlight));
        lock(&self.sh.lost).retain(|l| l.path != path);
        Ok(doc)
    }

    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
        // Read-only documents (non-UTF-8 display decodings) are refused before anything is sent.
        let bytes = Arc::new(doc.to_bytes()?);
        let rev = doc.buffer.revision();
        let own = doc.path.clone().ok_or(DocError::NoPath)?;
        let target = match how {
            SaveHow::Checked | SaveHow::OverwriteSeen(_) => own.as_path(),
            SaveHow::As(p) | SaveHow::AsSeen(p, _) => p,
        };
        // Before the known version is read: a resend may be about to replace it.
        let _turn = self.sh.turns.take(target);
        match how {
            SaveHow::Checked => self.save_own(doc, &own, bytes, rev),
            SaveHow::OverwriteSeen(seen) => {
                let expect = expect_of(seen)?;
                self.save_expecting(doc, &own, bytes, rev, expect, true)
            }
            SaveHow::As(p) if p == own => self.save_own(doc, &own, bytes, rev),
            SaveHow::As(p) => {
                let expect = expect_of_token(self.hash(p)?);
                self.save_expecting(doc, p, bytes, rev, expect, false)
            }
            SaveHow::AsSeen(p, seen) if p == own => {
                let expect = expect_of(seen)?;
                let mine = expect_of_token(self.sh.meta(&own).and_then(|m| m.token));
                let lost = matches!(&expect, Expect::Token(t) if self.sh.is_lost_save(&own, t));
                if expect != mine && !lost {
                    // The user was shown another version than the one this document holds: the
                    // external-change prompt applies, as for a local own-path Save As.
                    doc.set_disk_state(DiskState::ChangedOnDisk);
                    return Err(DocError::ChangedOnDisk);
                }
                self.save_expecting(doc, &own, bytes, rev, expect, true)
            }
            SaveHow::AsSeen(p, seen) => {
                let expect = expect_of(seen)?;
                self.save_expecting(doc, p, bytes, rev, expect, false)
            }
        }
    }

    fn seen(&self, path: &Path) -> Result<Seen, DocError> {
        CHANGED_AWAY.with(|c| c.set(false));
        let live = self.sh.live();
        let now = self.hash_on(&live, path)?;
        CHANGED_AWAY.with(|c| c.set(self.sh.note_viewed(&live, path, now)));
        Ok(seen_of(now.as_ref()))
    }

    fn read_bytes(&self, path: &Path, max: u64) -> Result<(Vec<u8>, Seen), DocError> {
        let (bytes, token) = self.read_max(&self.sh.live(), path, false, max.min(MAX_FILE))?;
        Ok((bytes, seen_of(Some(&token))))
    }

    fn read_media(
        &self,
        path: &Path,
        max: u64,
        allow_outside: bool,
    ) -> Result<(Vec<u8>, Seen), DocError> {
        if allow_outside {
            self.allow_outside(path);
        }
        if self.sh.in_gone_root(path) {
            return Err(doc_err(RemoteError::Rpc(RpcError::NotFound), path));
        }
        let allow = self.sh.outside_allowed(path);
        // Before the read: `set_token` drops the entry when the file becomes text meanwhile.
        use_viewed(&mut lock(&self.sh.media), path);
        let live = self.sh.live();
        let (bytes, token) = self.read_max(&live, path, allow, max.min(MAX_FILE))?;
        self.sh.note_viewed(&live, path, Some(token));
        Ok((bytes, seen_of(Some(&token))))
    }

    fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError> {
        let path = doc.path.clone().ok_or(DocError::NoPath)?;
        let max = self.sh.meta(&path).map_or(u64::MAX, |m| m.max_highlight);
        // A resend between the read and its token would leave the document at an older text.
        let _turn = self.sh.turns.take(&path);
        let (bytes, token) = match self.read(&path, self.sh.outside_allowed(&path)) {
            Err(DocError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                doc.set_disk_state(DiskState::DeletedOnDisk);
                return Err(DocError::Io(e));
            }
            r => r?,
        };
        Self::apply_reload(doc, &path, bytes, max)?;
        self.sh.set_token(&path, Some(token), Some(max));
        // The user chose the server's version over their own lost save; another document's save
        // to this path still waits.
        lock(&self.sh.lost).retain(|l| l.path != path || !l.own);
        Ok(())
    }

    fn check_doc(&self, doc: &mut Document) -> DiskState {
        let Some(path) = doc.path.clone() else {
            return doc.disk_state;
        };
        let _turn = self.sh.turns.take(&path);
        let mine = self.sh.meta(&path).and_then(|m| m.token);
        let state = match (self.hash(&path), mine) {
            (Ok(None), Some(_)) => DiskState::DeletedOnDisk,
            (Ok(None), None) => DiskState::InSync,
            (Ok(Some(now)), Some(m)) if now == m => DiskState::InSync,
            (Ok(Some(now)), Some(m)) if now.sha256 == m.sha256 => {
                // Touched, same bytes: the new stamp is the version a save now expects.
                self.sh.set_token(&path, Some(now), None);
                DiskState::InSync
            }
            // An unmodified document was taken back to the text before the lost save.
            (Ok(Some(now)), _) if doc.is_modified() && self.sh.is_lost_save(&path, &now) => {
                DiskState::InSync
            }
            (Ok(Some(_)), _) => DiskState::ChangedOnDisk,
            (Err(_), _) => return doc.disk_state,
        };
        doc.set_disk_state(state);
        state
    }

    fn children(
        &self,
        root: &Path,
        dir: &Path,
        hidden: bool,
        ignored: bool,
    ) -> io::Result<Vec<Node>> {
        LISTED.with(|l| l.set(None));
        if dir.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} contains `..`", dir.display()),
            ));
        }
        let below = dir.strip_prefix(root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is outside the project root", dir.display()),
            )
        })?;
        let depth = below.components().count();
        let live = self.sh.live();
        let (rid, rel) = self.sh.locate(&live, dir).map_err(|u| u.io(dir))?;
        let (session, generation) = live.parts().map_err(|e| io_of(e, dir))?;
        let key = Key {
            generation,
            root: rid,
            rel,
            hidden,
            ignored,
        };
        let weak: Weak<Shared> = Arc::downgrade(&self.sh);
        let announce = dir.to_path_buf();
        let notify = Box::new(move || {
            if let Some(sh) = weak.upgrade() {
                sh.hub.broadcast(FsEvent::Modified(announce));
            }
        });
        let listing = match self
            .sh
            .cache
            .list(&session, key, fs_cache::LIST_WAIT, notify)
        {
            Ok(Answer::Fresh(l)) => {
                LISTED.with(|c| c.set(Some(Listed::Fresh)));
                l
            }
            Ok(Answer::Stale { listing, early }) => {
                LISTED.with(|c| c.set(Some(Listed::Stale { early })));
                listing
            }
            Ok(Answer::Pending) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "reading the remote folder",
                ));
            }
            Err(e) => return Err(io_of(e, dir)),
        };
        Ok(listing
            .entries
            .iter()
            .map(|e| Node {
                path: dir.join(std::ffi::OsStr::from_bytes(&e.name)),
                kind: node_kind(e.kind),
                ignored: e.ignored,
                depth,
            })
            .collect())
    }

    fn is_dir(&self, p: &Path) -> bool {
        matches!(
            self.sh.stat(p),
            Ok(FileStat {
                kind: EntryKind::Dir | EntryKind::Link(LinkTo::Dir),
                ..
            })
        )
    }

    fn create_file(&self, p: &Path) -> Result<(), FsOpError> {
        self.create(p, false)
    }

    fn create_dir(&self, p: &Path) -> Result<(), FsOpError> {
        self.create(p, true)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        if into_itself(from, to) {
            return Err(FsOpError::IntoItself {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            });
        }
        let live = self.sh.live();
        let (root, f) = self.place(&live, from)?;
        let (to_root, t) = self.place(&live, to)?;
        self.op_call(
            &live,
            Request::Rename {
                root,
                from: f,
                to_root,
                to: t,
            },
            from,
            to,
        )?;
        self.sh.move_docs(from, to);
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        if into_itself(from, to) {
            return Err(FsOpError::IntoItself {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            });
        }
        let live = self.sh.live();
        let (root, f) = self.place(&live, from)?;
        let (to_root, t) = self.place(&live, to)?;
        self.op_call(
            &live,
            Request::Copy {
                root,
                from: f,
                to_root,
                to: t,
            },
            from,
            to,
        )
    }

    fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError> {
        let name = from
            .file_name()
            .ok_or_else(|| FsOpError::NoFileName(from.to_path_buf()))?;
        match self.sh.stat(dest_dir) {
            Ok(FileStat {
                kind: EntryKind::Dir | EntryKind::Link(LinkTo::Dir),
                ..
            }) => {}
            Ok(_) | Err(RemoteError::Rpc(RpcError::NotFound | RpcError::BadPath)) => {
                return Err(FsOpError::NotFound(dest_dir.to_path_buf()));
            }
            Err(e) => return Err(op_err(e, dest_dir, dest_dir)),
        }
        let to = dest_dir.join(name);
        self.rename(from, &to)?;
        Ok(to)
    }

    fn delete(&self, paths: &[PathBuf]) -> BatchResult {
        let mut out: Vec<Option<Result<(), FsOpError>>> = paths.iter().map(|_| None).collect();
        let live = self.sh.live();
        // Index of each path in `paths`, grouped by root in first-seen order.
        let mut groups: Vec<(u32, Vec<Indexed>)> = Vec::new();
        for (i, p) in paths.iter().enumerate() {
            match self.place(&live, p) {
                Ok((root, rel)) => match groups.iter_mut().find(|g| g.0 == root) {
                    Some(g) => g.1.push((i, rel)),
                    None => groups.push((root, vec![(i, rel)])),
                },
                Err(e) => {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = Some(Err(e));
                    }
                }
            }
        }
        for (root, items) in groups {
            for chunk in items.chunks(DELETE_MAX) {
                let rels = chunk.iter().map(|(_, r)| r.clone()).collect();
                let answer = live.call(
                    Request::Delete { root, rels },
                    self.sh.deadline(0).saturating_mul(2),
                );
                for (n, (i, _)) in chunk.iter().enumerate() {
                    let p = paths.get(*i).map_or(Path::new(""), PathBuf::as_path);
                    let r = match &answer {
                        Ok(Response::Deleted(rs)) => match rs.get(n) {
                            Some(Ok(())) => Ok(()),
                            Some(Err(e)) => Err(op_err(RemoteError::Rpc(e.clone()), p, p)),
                            None => Err(op_err(RemoteError::Disconnected, p, p)),
                        },
                        Ok(_) => Err(op_err(RemoteError::Disconnected, p, p)),
                        Err(e) => Err(op_err(e.clone(), p, p)),
                    };
                    if let Some(slot) = out.get_mut(*i) {
                        *slot = Some(r);
                    }
                }
            }
        }
        paths
            .iter()
            .zip(out)
            .map(|(p, r)| {
                let r = r.unwrap_or_else(|| Err(op_err(RemoteError::Disconnected, p, p)));
                (p.clone(), r)
            })
            .collect()
    }

    fn watcher(
        &self,
        tx: std::sync::mpsc::Sender<FsEvent>,
    ) -> Result<Box<dyn WatchSet>, WatchError> {
        Ok(Box::new(watch::new_set(&self.sh, tx)))
    }
}

fn node_kind(k: EntryKind) -> NodeKind {
    match k {
        EntryKind::Dir => NodeKind::Dir,
        // FIFOs, sockets and devices are listed as files, as the local tree shows them.
        EntryKind::File | EntryKind::Other => NodeKind::File,
        EntryKind::Link(t) => NodeKind::Symlink(match t {
            LinkTo::File => SymlinkTarget::File,
            LinkTo::Dir => SymlinkTarget::Dir,
            LinkTo::Loop => SymlinkTarget::Loop,
            LinkTo::Broken => SymlinkTarget::Broken,
        }),
    }
}

impl Remote {
    /// Names and "is a folder" of the entries of the absolute server folder `dir` (links to
    /// folders count as folders), for the remote folder picker. Mirrors the listing caps.
    pub fn browse(&self, dir: &Path, hidden: bool) -> Result<Vec<(OsString, bool)>, RemoteError> {
        let req = Request::Browse {
            dir: dir.as_os_str().as_bytes().to_vec(),
            hidden,
        };
        let listing = fs_cache::fetch(&self.session()?, req)?;
        Ok(listing
            .entries
            .into_iter()
            .map(|e: DirEntry| {
                let is_dir = matches!(e.kind, EntryKind::Dir | EntryKind::Link(LinkTo::Dir));
                (OsString::from_vec(e.name), is_dir)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(n: u8) -> Token {
        Token {
            stamp: Stamp {
                dev: 1,
                ino: u64::from(n),
                size: 3,
                mtime_ns: -5,
                ctime_ns: i128::MAX,
                mode: 0o100644,
            },
            sha256: [n; 32],
        }
    }

    #[test]
    fn fs_seen_round_trips_a_token_and_absent() {
        let t = token(9);
        assert_eq!(expect_of(&seen_of(Some(&t))).unwrap(), Expect::Token(t));
        assert_eq!(expect_of(&seen_of(None)).unwrap(), Expect::Absent);
    }

    #[test]
    fn fs_seen_refuses_local_and_malformed_versions() {
        for s in [
            Seen::remote(vec![]),
            Seen::remote(vec![SEEN_TOKEN; SEEN_LEN - 1]),
            Seen::remote(vec![7]),
        ] {
            assert!(expect_of(&s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn fs_rel_bytes_takes_only_plain_names() {
        assert_eq!(rel_bytes(Path::new("a/b.txt")).unwrap(), b"a/b.txt");
        assert_eq!(rel_bytes(Path::new("")).unwrap(), b"");
        assert!(rel_bytes(Path::new("a/../b")).is_err());
        assert!(rel_bytes(Path::new("/a")).is_err());
    }

    #[test]
    fn fs_failure_debug_hides_the_link_target() {
        let f = FsFailure::OutsideRoot {
            path: PathBuf::from("/w/k"),
            target: b"/home/u/.ssh/id_x".to_vec(),
        };
        let d = format!("{f:?} {f}");
        assert!(!d.contains("id_x"), "{d}");
        let e = io_of(
            RemoteError::Rpc(RpcError::OutsideRoot {
                target: b"/home/u/.ssh/id_x".to_vec(),
            }),
            Path::new("/w/k"),
        );
        let d = format!("{e:?} {e}");
        assert!(!d.contains("id_x"), "{d}");
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            matches!(failure(&e), Some(FsFailure::OutsideRoot { target, .. }) if target.ends_with(b"id_x"))
        );
    }

    /// `children` tells a listing read for the call from the last one kept: in time on a
    /// healthy link, the kept one while the link is held (early when asked again before the
    /// first late call's announcement); a failed call and a second take give nothing.
    #[cfg(feature = "testkit")]
    #[test]
    fn fs_children_tells_a_listing_read_for_the_call_from_the_last_one_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (local, prefix) = (base.join("ws"), base.join("srv"));
        let served = prefix.join(local.strip_prefix("/").unwrap());
        std::fs::create_dir_all(served.join("src")).unwrap();
        std::fs::write(served.join("src/a.txt"), b"a").unwrap();
        let install = tempfile::tempdir().unwrap();
        let (r, handle) = crate::testkit::remote_at(install.path(), &prefix);
        let rfs = RemoteFs::new(r);
        assert_eq!(rfs.open_root(&local).unwrap(), local);
        let src = local.join("src");
        let names =
            |nodes: Vec<Node>| -> Vec<PathBuf> { nodes.into_iter().map(|n| n.path).collect() };

        assert_eq!(
            names(rfs.children(&local, &src, true, true).unwrap()),
            [src.join("a.txt")]
        );
        assert_eq!(take_listed(), Some(Listed::Fresh));
        assert_eq!(take_listed(), None, "taken once");

        handle.cut();
        assert_eq!(
            names(rfs.children(&local, &src, true, true).unwrap()),
            [src.join("a.txt")]
        );
        assert_eq!(take_listed(), Some(Listed::Stale { early: false }));
        // Asked again before that call's announcement came: not made on it.
        rfs.children(&local, &src, true, true).unwrap();
        assert_eq!(take_listed(), Some(Listed::Stale { early: true }));
        handle.heal();

        rfs.children(&local, &src, true, true).unwrap();
        assert!(
            rfs.children(&local, &local.join("../x"), true, true)
                .is_err()
        );
        assert_eq!(take_listed(), None, "a failed call gives nothing");
    }

    #[test]
    fn fs_viewed_versions_are_capped_and_the_longest_unused_goes() {
        let at = |n: usize| PathBuf::from(format!("/w/{n}.png"));
        let mut map = HashMap::new();
        for n in 0..MAX_VIEWED {
            use_viewed(&mut map, &at(n));
        }
        // Read again, and asked for again: both count as used.
        use_viewed(&mut map, &at(0));
        map.get_mut(&at(1)).unwrap().note(0, Some(token(1)));
        use_viewed(&mut map, &at(MAX_VIEWED));
        assert_eq!(map.len(), MAX_VIEWED);
        for (n, kept) in [(0, true), (1, true), (2, false), (3, true)] {
            assert_eq!(map.contains_key(&at(n)), kept, "{n}");
        }
        assert!(map.contains_key(&at(MAX_VIEWED)));
        assert!(map[&at(1)].seen.is_some(), "its version is kept");
    }

    /// A place on an in-process helper with the folder `ws` open.
    #[cfg(feature = "testkit")]
    struct Place {
        fs: RemoteFs,
        ws: PathBuf,
        prefix: PathBuf,
        links: Vec<(tempfile::TempDir, crate::testkit::ServerHandle)>,
        /// A session still up when `replace_session` drops its last handle would report its
        /// end under the lock of the link, and wait for that lock for ever.
        replaced: Vec<Session>,
        _tmp: tempfile::TempDir,
    }

    /// Runs `test` on a new place; one that waits for ever fails after a minute.
    #[cfg(feature = "testkit")]
    fn on_place(test: impl FnOnce(Place) + Send + 'static) {
        let (running, ended) = std::sync::mpsc::channel::<()>();
        let t = thread::spawn(move || {
            let _running = running;
            test(Place::new());
        });
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            ended.recv_timeout(Duration::from_secs(60))
        {
            panic!("the test still waits after a minute");
        }
        if let Err(e) = t.join() {
            std::panic::resume_unwind(e);
        }
    }

    #[cfg(feature = "testkit")]
    impl Place {
        fn new() -> Place {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().canonicalize().unwrap();
            let (ws, prefix) = (base.join("ws"), base.join("srv"));
            let install = tempfile::tempdir().unwrap();
            let (r, handle) = crate::testkit::remote_at(install.path(), &prefix);
            let p = Place {
                fs: RemoteFs::new(r),
                ws,
                prefix,
                links: vec![(install, handle)],
                replaced: Vec::new(),
                _tmp: tmp,
            };
            std::fs::create_dir_all(p.served("")).unwrap();
            assert_eq!(p.fs.open_root(&p.ws).unwrap(), p.ws);
            p
        }

        fn at(&self, rel: &str) -> PathBuf {
            self.ws.join(rel)
        }

        /// Where the helper finds `rel` on this machine.
        fn served(&self, rel: &str) -> PathBuf {
            self.prefix.join(self.at(rel).strip_prefix("/").unwrap())
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            std::fs::write(self.served(rel), bytes).unwrap();
        }

        fn view(&self, rel: &str) -> Result<Vec<u8>, DocError> {
            let read = self.fs.read_media(&self.at(rel), 1 << 20, false);
            read.map(|(bytes, _)| bytes)
        }

        /// `seen` of `rel` and what `take_changed_away` tells of it.
        fn changed_away(&self, rel: &str) -> bool {
            self.fs.seen(&self.at(rel)).unwrap();
            take_changed_away()
        }

        /// Goes on with a new helper as the supervisor does; the old link stays up, so a
        /// request already on it is still answered.
        fn reconnect(&mut self) {
            let install = tempfile::tempdir().unwrap();
            let (r, handle) = crate::testkit::remote_at(install.path(), &self.prefix);
            let session = r.session().unwrap();
            let req = Request::OpenRoot {
                path: self.ws.as_os_str().as_bytes().to_vec(),
            };
            let Ok(Response::Root { root, .. }) = session.call(req, CALL_DEADLINE) else {
                panic!("the folder did not open again");
            };
            self.fs.adopt_root_ids(&[(self.ws.clone(), root)]);
            self.replaced.push(self.fs.remote().session().unwrap());
            self.fs.remote().replace_session(session);
            self.links.push((install, handle));
        }

        /// Runs `meanwhile` while a picture read of `rel`, already bound to its link, waits to
        /// be sent; the bytes that read then gave.
        fn view_during(&mut self, rel: &str, meanwhile: impl FnOnce(&mut Place)) -> Vec<u8> {
            let (at_seam, reached) = std::sync::mpsc::channel();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let wait = Mutex::new(wait);
            self.fs.set_locate_hook(move |_| {
                if thread::current().name() == Some("held-read") {
                    let _ = at_seam.send(());
                    let _ = lock(&wait).recv();
                }
            });
            let (fs, at) = (self.fs.clone(), self.at(rel));
            let read = thread::Builder::new()
                .name("held-read".into())
                .spawn(move || fs.read_media(&at, 1 << 20, false).unwrap().0)
                .unwrap();
            reached.recv().unwrap();
            meanwhile(self);
            go.send(()).unwrap();
            read.join().unwrap()
        }
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn fs_a_change_while_the_link_was_lost_is_told_also_after_a_newer_read() {
        on_place(|mut p| {
            for f in ["same.png", "read.png", "hidden.png", "gone.png"] {
                p.write(f, b"one");
                assert_eq!(p.view(f).unwrap(), b"one");
            }
            p.write("live.png", b"one");
            p.view("live.png").unwrap();
            p.write("live.png", b"while connected");
            assert!(!p.changed_away("live.png"), "the link was not lost");

            for f in ["read.png", "hidden.png"] {
                p.write(f, b"changed");
            }
            std::fs::remove_file(p.served("gone.png")).unwrap();
            p.reconnect();
            assert_eq!(p.fs.changed_docs(), Vec::<PathBuf>::new());
            assert_eq!(p.view("read.png").unwrap(), b"changed");
            for (f, changed) in [
                ("same.png", false),
                ("live.png", false),
                ("read.png", true),
                ("hidden.png", true),
                ("gone.png", true),
            ] {
                assert_eq!(p.changed_away(f), changed, "{f}");
            }

            p.fs.seen(&p.at("read.png")).unwrap();
            assert!(p.fs.seen(&p.ws.join("../x.png")).is_err());
            assert!(!take_changed_away(), "a failed call tells nothing");

            p.reconnect();
            for f in ["read.png", "hidden.png", "gone.png"] {
                assert!(!p.changed_away(f), "{f}: unchanged since the last link");
            }
        });
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn fs_a_picture_that_was_text_is_not_asked_for_before_the_saves() {
        on_place(|mut p| {
            for f in ["a.svg", "b.txt"] {
                p.write(f, b"one");
                p.fs.open_doc(&p.at(f), 1 << 20, false).unwrap();
                p.write(f, b"changed");
            }
            p.view("a.svg").unwrap();
            p.reconnect();
            let asked = Arc::new(Mutex::new(Vec::new()));
            let log = asked.clone();
            p.fs.set_locate_hook(move |f| lock(&log).push(f.to_path_buf()));
            assert_eq!(p.fs.changed_docs(), [p.at("b.txt")]);
            assert_eq!(*lock(&asked), [p.at("b.txt")]);
        });
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn fs_an_answer_of_an_older_link_does_not_replace_a_newer_version() {
        on_place(|mut p| {
            p.write("a.png", b"one");
            p.view("a.png").unwrap();
            let late = p.view_during("a.png", |p| {
                p.reconnect();
                p.write("a.png", b"two");
                assert!(p.changed_away("a.png"));
                p.write("a.png", b"three");
            });
            assert_eq!(late, b"three", "answered by the older link");
            assert!(p.changed_away("a.png"));
        });
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn fs_a_picture_read_that_ends_after_the_file_became_text_notes_no_version() {
        on_place(|mut p| {
            p.write("a.svg", b"one");
            p.view_during("a.svg", |p| {
                p.fs.open_doc(&p.at("a.svg"), 1 << 20, false).unwrap();
            });
            p.write("a.svg", b"changed");
            assert_eq!(p.fs.changed_docs(), [p.at("a.svg")]);
        });
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn fs_a_picture_below_a_folder_found_gone_is_not_found() {
        on_place(|p| {
            p.write("a.png", b"one");
            p.fs.close_root(&p.ws);
            let kind = || match p.view("a.png") {
                Err(DocError::Io(e)) => e.kind(),
                r => panic!("{r:?}"),
            };
            assert_eq!(kind(), io::ErrorKind::PermissionDenied, "closed, not gone");

            std::fs::remove_dir_all(p.served("")).unwrap();
            assert!(p.fs.open_root(&p.ws).is_err());
            assert_eq!(kind(), io::ErrorKind::NotFound);
            assert!(
                matches!(p.fs.seen(&p.at("a.png")), Err(DocError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied)
            );

            std::fs::create_dir_all(p.served("")).unwrap();
            p.write("a.png", b"back");
            p.fs.open_root(&p.ws).unwrap();
            assert_eq!(p.view("a.png").unwrap(), b"back");
            p.fs.close_root(&p.ws);
            assert_eq!(kind(), io::ErrorKind::PermissionDenied, "back, then closed");

            std::fs::remove_dir_all(p.served("")).unwrap();
            std::fs::write(p.served(""), b"a file now").unwrap();
            assert!(p.fs.open_root(&p.ws).is_err());
            assert_eq!(kind(), io::ErrorKind::NotFound);
        });
    }

    #[test]
    fn fs_into_itself_is_lexical_and_excludes_the_same_path() {
        assert!(into_itself(Path::new("/w/d"), Path::new("/w/d/sub/d")));
        assert!(!into_itself(Path::new("/w/d"), Path::new("/w/d")));
        assert!(!into_itself(Path::new("/w/d"), Path::new("/w/dd")));
    }
}
