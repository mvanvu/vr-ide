//! Read-side file system handlers: roots, `Browse`, `List`, `Stat`, `Hash`, `Read`.
//!
//! A root is an `O_PATH` directory fd taken at `OpenRoot`; every later request names a root id and
//! a relative path that [`crate::resolve`] resolves beneath that fd (SEC-R11). A link that leaves
//! the root is refused with `OutsideRoot`, except for a `Read` the user consented to with
//! `allow_outside` (SEC-R12). Only regular files are read, within 16 MiB, in cancelable chunks
//! (SEC-R13). Other modules reach the roots through [`State::root`] and [`Root::resolve`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::ops::ControlFlow;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use vr_proto::limits::{MAX_FILE, PATH_MAX, ROOTS_MAX};
use vr_proto::msg::{DirEntry, EntryKind, Event, FileStat, LinkTo, Request, Response, RpcError};

use crate::dispatch::{Ctx, Lane, SendError, Stream, rpc_io};
use crate::resolve::{self, Method, Open, Policy, ResolveError, Resolved};
use crate::token::{self, TokenError};

/// Entries one `List` / `Browse` returns; a larger directory answers `truncated: true`. Bounds the
/// helper's memory for one listing (the entries are sorted before they are sent).
pub const LIST_MAX: usize = 100_000;
/// Entries per `DirBatch` (SEC-R29 listing pages ≤ 10,000).
pub const PAGE_ENTRIES: usize = 10_000;
/// Estimated encoded bytes per `DirBatch`, well inside one 256 KiB frame.
const PAGE_BYTES: usize = 192 * 1024;
/// Largest `.gitignore` / `info/exclude` read for the ignored flags.
const IGNORE_FILE_MAX: u64 = 1024 * 1024;
/// `..` steps taken to find a directory's ancestors (loop detection of directory links).
const ANCESTORS_MAX: usize = 4096;

/// One open workspace root.
#[derive(Debug)]
pub struct Root {
    id: u32,
    fd: OwnedFd,
    /// Canonical path on this machine (beneath `fs_prefix` in the testkit).
    server_path: PathBuf,
    /// The path the client sees (`Root.real`).
    client_path: Vec<u8>,
    /// The testkit's `fs_prefix` directory: a consented read that leaves the root re-anchors
    /// here instead of at `/` (`None` outside the testkit).
    top: Option<OwnedFd>,
    dev: u64,
    ino: u64,
    /// The user's global excludes, rooted here so they apply to this root's paths.
    global: OnceLock<Gitignore>,
}

impl Root {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// The `O_PATH | O_DIRECTORY` fd every path of this root resolves beneath.
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    pub fn server_path(&self) -> &Path {
        &self.server_path
    }

    pub fn client_path(&self) -> &[u8] {
        &self.client_path
    }

    /// `(dev, ino)` of the root directory, as `Root` reported them (SEC-R16).
    pub fn dev_ino(&self) -> (u64, u64) {
        (self.dev, self.ino)
    }

    /// The root's path while it still names the directory `OpenRoot` opened (SEC-R16): a folder
    /// renamed away and replaced by another at the same path answers `NotFound`.
    pub fn server_path_if_unchanged(&self) -> Result<&Path, RpcError> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&self.server_path).map_err(|e| crate::dispatch::rpc_io(&e))?;
        if (meta.dev(), meta.ino()) != (self.dev, self.ino) {
            return Err(RpcError::NotFound);
        }
        Ok(&self.server_path)
    }

    /// Resolves `rel` beneath this root. `allow_outside` follows a link out of the root (reads
    /// the user consented to only); everything else refuses it with `OutsideRoot`.
    pub fn resolve(
        &self,
        rel: &[u8],
        open: Open,
        allow_outside: bool,
    ) -> Result<Resolved, RpcError> {
        self.resolve_raw(rel, open, allow_outside)
            .map_err(|e| e.to_rpc())
    }

    fn resolve_raw(
        &self,
        rel: &[u8],
        open: Open,
        allow_outside: bool,
    ) -> Result<Resolved, ResolveError> {
        let policy = if allow_outside {
            // The client path is the root's path below `top` (`/`, or the testkit prefix).
            Policy::AllowOutside {
                base_abs: &self.client_path,
                top: self.top.as_ref().map(AsFd::as_fd),
            }
        } else {
            Policy::Beneath
        };
        resolve::resolve(self.fd(), rel, open, policy, Method::Auto)
    }
}

/// Per-connection state: the open roots.
#[derive(Debug, Default)]
pub struct State {
    roots: Mutex<Roots>,
}

#[derive(Debug, Default)]
struct Roots {
    /// Ids rise and are never handed out again, so a stale id cannot name another folder.
    next: u32,
    open: BTreeMap<u32, Arc<Root>>,
}

impl State {
    /// The open root `id`; an unknown or closed id is a bad request.
    pub fn root(&self, id: u32) -> Result<Arc<Root>, RpcError> {
        self.lock()
            .open
            .get(&id)
            .cloned()
            .ok_or_else(|| RpcError::BadRequest("unknown root".into()))
    }

    /// Every open root, by id.
    pub fn roots(&self) -> Vec<Arc<Root>> {
        self.lock().open.values().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Roots> {
        self.roots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, make: impl FnOnce(u32) -> Root) -> Result<Arc<Root>, RpcError> {
        let mut roots = self.lock();
        if roots.open.len() >= ROOTS_MAX {
            return Err(RpcError::Busy("too many open roots".into()));
        }
        let id = roots.next;
        roots.next = id
            .checked_add(1)
            .ok_or_else(|| RpcError::Busy("root ids used up".into()))?;
        let root = Arc::new(make(id));
        roots.open.insert(id, Arc::clone(&root));
        Ok(root)
    }

    fn close(&self, id: u32) -> Result<(), RpcError> {
        self.lock()
            .open
            .remove(&id)
            .map(drop)
            .ok_or_else(|| RpcError::BadRequest("unknown root".into()))
    }
}

/// Answers the requests `dispatch` routes here.
pub fn handle(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    let res = match req {
        Request::OpenRoot { path } => open_root(ctx, &path),
        Request::CloseRoot { root } => ctx.fs_read.close(root).map(|()| Response::Ok),
        Request::Browse { dir, hidden } => browse(ctx, &stream, &dir, hidden),
        Request::List {
            root,
            rel,
            hidden,
            ignored,
        } => ctx
            .fs_read
            .root(root)
            .and_then(|r| list(&stream, &r, &rel, hidden, ignored)),
        Request::Stat { root, rel } => ctx.fs_read.root(root).and_then(|r| stat(&r, &rel)),
        Request::Hash { root, rel } => ctx.fs_read.root(root).and_then(|r| hash(&r, &rel)),
        Request::Read {
            root,
            rel,
            allow_outside,
            max,
        } => ctx
            .fs_read
            .root(root)
            .and_then(|r| read(&stream, &r, &rel, allow_outside, max)),
        _ => Err(RpcError::Unsupported),
    };
    stream.finish(res);
}

fn gone(e: SendError) -> RpcError {
    match e {
        // The connection already answered the stream; this answer is dropped.
        SendError::Gone => RpcError::Cancelled,
        SendError::Encode(_) => RpcError::Io {
            kind: 0,
            msg: "message over the wire bounds".into(),
        },
    }
}

fn io_rpc(e: rustix::io::Errno) -> RpcError {
    rpc_io(&std::io::Error::from(e))
}

fn bytes_path(b: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(b))
}

fn join_rel(rel: &[u8], name: &[u8]) -> Vec<u8> {
    if rel.is_empty() {
        name.to_vec()
    } else {
        [rel, b"/", name].concat()
    }
}

// --- roots -----------------------------------------------------------------------------------

/// Where an absolute server path is walked from: `/`, or the testkit's `fs_prefix` with nothing
/// above it reachable.
struct Anchor {
    fd: OwnedFd,
    prefix: Option<PathBuf>,
}

impl Anchor {
    fn new(ctx: &Ctx) -> Result<Anchor, RpcError> {
        let dir = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        match ctx.fs_prefix() {
            Some(p) => {
                let canon = std::fs::canonicalize(p).map_err(|e| rpc_io(&e))?;
                let fd = rustix::fs::open(&canon, dir, Mode::empty()).map_err(io_rpc)?;
                Ok(Anchor {
                    fd,
                    prefix: Some(canon),
                })
            }
            None => Ok(Anchor {
                fd: rustix::fs::open("/", dir, Mode::empty()).map_err(io_rpc)?,
                prefix: None,
            }),
        }
    }

    fn policy(&self) -> Policy<'static> {
        match self.prefix {
            Some(_) => Policy::Beneath,
            // From `/`, an absolute link simply starts again at `/`: plain path resolution.
            None => Policy::AllowOutside {
                base_abs: b"/",
                top: None,
            },
        }
    }

    /// Walks the absolute client path `path`.
    fn walk(&self, path: &[u8], open: Open) -> Result<resolve::Walked, RpcError> {
        let rest = path.strip_prefix(b"/").ok_or(RpcError::BadPath)?;
        resolve::walk(self.fd.as_fd(), rest, open, self.policy()).map_err(|e| e.to_rpc())
    }
}

fn abs_from(names: &[Vec<u8>]) -> Vec<u8> {
    if names.is_empty() {
        return b"/".to_vec();
    }
    names
        .iter()
        .flat_map(|n| [&b"/"[..], n])
        .flatten()
        .copied()
        .collect()
}

fn open_root(ctx: &Ctx, path: &[u8]) -> Result<Response, RpcError> {
    let anchor = Anchor::new(ctx)?;
    let w = anchor.walk(path, Open::DirPath)?;
    let st = rustix::fs::fstat(&w.fd).map_err(io_rpc)?;
    let stamp = token::stamp(&st);
    let client_path = abs_from(&w.names);
    if client_path.len() > PATH_MAX {
        return Err(RpcError::BadPath);
    }
    let server_path = match &anchor.prefix {
        Some(p) => w
            .names
            .iter()
            .fold(p.clone(), |acc, n| acc.join(bytes_path(n))),
        None => bytes_path(&client_path).to_path_buf(),
    };
    let top = anchor.prefix.is_some().then_some(anchor.fd);
    let root = ctx.fs_read.add(|id| Root {
        id,
        fd: w.fd,
        server_path,
        client_path: client_path.clone(),
        top,
        dev: stamp.dev,
        ino: stamp.ino,
        global: OnceLock::new(),
    })?;
    Ok(Response::Root {
        root: root.id,
        real: client_path,
        dev: stamp.dev,
        ino: stamp.ino,
    })
}

// --- listings --------------------------------------------------------------------------------

/// `(dev, ino)` of a directory and its parents, found on demand: a directory link whose target is
/// among them is a loop.
struct Ancestors<'a> {
    dir: BorrowedFd<'a>,
    stop: (u64, u64),
    set: Option<HashSet<(u64, u64)>>,
}

impl<'a> Ancestors<'a> {
    fn new(dir: BorrowedFd<'a>, stop: (u64, u64)) -> Ancestors<'a> {
        Ancestors {
            dir,
            stop,
            set: None,
        }
    }

    fn contains(&mut self, id: (u64, u64)) -> bool {
        let (dir, stop) = (self.dir, self.stop);
        self.set
            .get_or_insert_with(|| collect_ancestors(dir, stop))
            .contains(&id)
    }
}

fn dev_ino(fd: impl AsFd) -> Option<(u64, u64)> {
    let s = token::fstamp(fd).ok()?;
    Some((s.dev, s.ino))
}

/// The chain `dir`, `dir/..`, … up to `stop` (or `/`, where `..` is the directory itself).
fn collect_ancestors(dir: BorrowedFd<'_>, stop: (u64, u64)) -> HashSet<(u64, u64)> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut set = HashSet::new();
    let Ok(mut cur) = rustix::fs::openat(dir, c".", flags, Mode::empty()) else {
        return set;
    };
    for _ in 0..ANCESTORS_MAX {
        let Some(id) = dev_ino(&cur) else { break };
        if !set.insert(id) || id == stop {
            break;
        }
        match rustix::fs::openat(&cur, c"..", flags, Mode::empty()) {
            Ok(up) => cur = up,
            Err(_) => break,
        }
    }
    set
}

fn sorts_as_dir(kind: EntryKind) -> bool {
    matches!(
        kind,
        EntryKind::Dir | EntryKind::Link(LinkTo::Dir | LinkTo::Loop)
    )
}

/// What a resolved link target is.
fn target_kind(r: Result<Resolved, ResolveError>, anc: &mut Ancestors<'_>) -> LinkTo {
    match r {
        Ok(r) => match rustix::fs::fstat(&r.fd) {
            Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::Directory => {
                let s = token::stamp(&st);
                if anc.contains((s.dev, s.ino)) {
                    LinkTo::Loop
                } else {
                    LinkTo::Dir
                }
            }
            Ok(_) => LinkTo::File,
            Err(_) => LinkTo::Broken,
        },
        Err(e) if e.is_loop() => LinkTo::Loop,
        Err(_) => LinkTo::Broken,
    }
}

/// The target of the link at `rel` in a root. A directory link that leaves the root reports
/// `Loop`, the kind the client never expands (SEC-R12: such links are shown, not expanded); a
/// file link that leaves it reports `File` and its read asks for `allow_outside`.
fn link_in_root(root: &Root, rel: &[u8], anc: &mut Ancestors<'_>) -> LinkTo {
    match root.resolve_raw(rel, Open::Path, false) {
        Err(ResolveError::Outside { .. }) => {
            match target_kind(root.resolve_raw(rel, Open::Path, true), anc) {
                LinkTo::Dir => LinkTo::Loop,
                other => other,
            }
        }
        r => target_kind(r, anc),
    }
}

/// Entry names with their `d_type`.
type Names = Vec<(Vec<u8>, FileType)>;

/// Names and file types of a directory, with `.` and `..` left out; at most `LIST_MAX` kept.
fn read_names(
    dir: BorrowedFd<'_>,
    stream: &Stream,
    keep: impl Fn(&[u8]) -> bool,
) -> Result<(Names, bool), RpcError> {
    let mut d = Dir::read_from(dir).map_err(io_rpc)?;
    let mut out = Vec::new();
    let mut truncated = false;
    while let Some(entry) = d.read() {
        let Ok(entry) = entry else {
            // An entry that cannot be read is skipped, as the local tree does.
            continue;
        };
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." || !keep(name) {
            continue;
        }
        if out.len() >= LIST_MAX {
            truncated = true;
            break;
        }
        if out.len() % 1024 == 0 && stream.is_cancelled() {
            return Err(RpcError::Cancelled);
        }
        let mut ft = entry.file_type();
        if ft == FileType::Unknown {
            ft = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
                .map(|st| FileType::from_raw_mode(st.st_mode))
                .unwrap_or(FileType::Unknown);
        }
        out.push((name.to_vec(), ft));
    }
    Ok((out, truncated))
}

fn plain_kind(ft: FileType) -> Option<EntryKind> {
    match ft {
        FileType::RegularFile => Some(EntryKind::File),
        FileType::Directory => Some(EntryKind::Dir),
        FileType::Symlink => None,
        _ => Some(EntryKind::Other),
    }
}

fn compare_entries(a: &DirEntry, b: &DirEntry) -> Ordering {
    sorts_as_dir(b.kind)
        .cmp(&sorts_as_dir(a.kind))
        .then_with(|| {
            let (an, bn) = (
                String::from_utf8_lossy(&a.name),
                String::from_utf8_lossy(&b.name),
            );
            an.to_lowercase().cmp(&bn.to_lowercase())
        })
        .then_with(|| a.name.cmp(&b.name))
}

/// Sorts as the local tree does (directories first, then case-insensitive) and sends the entries
/// as `DirBatch` events of at most `PAGE_ENTRIES` entries and `PAGE_BYTES` bytes.
fn send_listing(
    stream: &Stream,
    mut entries: Vec<DirEntry>,
    truncated: bool,
) -> Result<Response, RpcError> {
    entries.sort_by(compare_entries);
    let mut batch = Vec::new();
    let mut bytes = 0usize;
    for e in entries {
        let size = e.name.len() + 8;
        if !batch.is_empty() && (batch.len() >= PAGE_ENTRIES || bytes + size > PAGE_BYTES) {
            stream
                .event_bulk(Event::DirBatch(std::mem::take(&mut batch)))
                .map_err(gone)?;
            bytes = 0;
        }
        bytes += size;
        batch.push(e);
    }
    if !batch.is_empty() {
        stream.event_bulk(Event::DirBatch(batch)).map_err(gone)?;
    }
    Ok(Response::Dir { truncated })
}

fn list(
    stream: &Stream,
    root: &Root,
    rel: &[u8],
    hidden: bool,
    show_ignored: bool,
) -> Result<Response, RpcError> {
    let dir = root.resolve(rel, Open::Dir, false)?;
    let rules = Ignore::load(root, rel);
    let (names, truncated) = read_names(dir.fd.as_fd(), stream, |n| {
        n != b".git" && (hidden || !n.starts_with(b"."))
    })?;
    let mut anc = Ancestors::new(dir.fd.as_fd(), root.dev_ino());
    let dir_abs = abs_join(root.server_path(), rel);
    let mut entries = Vec::with_capacity(names.len());
    for (name, ft) in names {
        let kind = plain_kind(ft).unwrap_or_else(|| {
            EntryKind::Link(link_in_root(root, &join_rel(rel, &name), &mut anc))
        });
        let ignored = rules.is_ignored(&dir_abs.join(bytes_path(&name)), sorts_as_dir(kind));
        if ignored && !show_ignored {
            continue;
        }
        entries.push(DirEntry {
            name,
            kind,
            ignored,
        });
    }
    send_listing(stream, entries, truncated)
}

fn browse(ctx: &Ctx, stream: &Stream, dir: &[u8], hidden: bool) -> Result<Response, RpcError> {
    let anchor = Anchor::new(ctx)?;
    let w = anchor.walk(dir, Open::Dir)?;
    let (names, truncated) = read_names(w.fd.as_fd(), stream, |n| hidden || !n.starts_with(b"."))?;
    let stop = dev_ino(&anchor.fd).unwrap_or((0, 0));
    let mut anc = Ancestors::new(w.fd.as_fd(), stop);
    let base = dir.strip_prefix(b"/").unwrap_or(dir);
    let mut entries = Vec::with_capacity(names.len());
    for (name, ft) in names {
        let kind = plain_kind(ft).unwrap_or_else(|| {
            let path = [base, b"/", &name].concat();
            let r = resolve::walk(anchor.fd.as_fd(), &path, Open::Path, anchor.policy()).map(|w| {
                Resolved {
                    fd: w.fd,
                    outside: w.outside,
                }
            });
            EntryKind::Link(target_kind(r, &mut anc))
        });
        entries.push(DirEntry {
            name,
            kind,
            ignored: false,
        });
    }
    send_listing(stream, entries, truncated)
}

fn abs_join(base: &Path, rel: &[u8]) -> PathBuf {
    if rel.is_empty() {
        base.to_path_buf()
    } else {
        base.join(bytes_path(rel))
    }
}

/// Gitignore rules for one directory of a root, as the local tree applies them (every
/// `.gitignore` from the root down, `.git/info/exclude`, the global excludes). The files are read
/// through the root fd, never by path, so a link cannot make them come from outside the root.
struct Ignore {
    /// Deepest directory first, so the closest `.gitignore` decides.
    levels: Vec<Gitignore>,
    exclude: Gitignore,
    global: Gitignore,
}

impl Ignore {
    fn load(root: &Root, rel: &[u8]) -> Ignore {
        let comps: Vec<&[u8]> = if rel.is_empty() {
            Vec::new()
        } else {
            rel.split(|&c| c == b'/').collect()
        };
        let levels = (0..=comps.len())
            .rev()
            .map(|depth| {
                let dir_rel = comps.get(..depth).unwrap_or_default().join(&b'/');
                rules_from(
                    root,
                    &join_rel(&dir_rel, b".gitignore"),
                    &abs_join(root.server_path(), &dir_rel),
                )
            })
            .collect();
        let exclude = rules_from(root, b".git/info/exclude", root.server_path());
        let global = root
            .global
            .get_or_init(|| GitignoreBuilder::new(root.server_path()).build_global().0)
            .clone();
        Ignore {
            levels,
            exclude,
            global,
        }
    }

    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let sources = self
            .levels
            .iter()
            .chain(std::iter::once(&self.exclude))
            .chain(std::iter::once(&self.global));
        for gi in sources {
            if gi.is_empty() || !path.starts_with(gi.path()) {
                continue;
            }
            match gi.matched_path_or_any_parents(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }
}

/// The rules of one ignore file in a root; a missing, unreadable or oversized file has none.
fn rules_from(root: &Root, file_rel: &[u8], dir_abs: &Path) -> Gitignore {
    let mut text = Vec::new();
    let read = open_regular(root, file_rel, false, IGNORE_FILE_MAX).and_then(|(fd, _)| {
        token::read_hashed(&fd, IGNORE_FILE_MAX, |c| {
            text.extend_from_slice(c);
            ControlFlow::Continue(())
        })
        .map_err(|_| RpcError::ChangedWhileReading)
    });
    if read.is_err() {
        return Gitignore::empty();
    }
    let mut b = GitignoreBuilder::new(dir_abs);
    for line in String::from_utf8_lossy(&text).lines() {
        // A bad pattern is skipped, as git does.
        let _ = b.add_line(None, line);
    }
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

// --- Stat / Hash / Read ----------------------------------------------------------------------

fn stat(root: &Root, rel: &[u8]) -> Result<Response, RpcError> {
    if rel.is_empty() {
        let stamp = token::fstamp(root.fd()).map_err(|e| rpc_io(&e))?;
        return Ok(Response::Stat(FileStat {
            kind: EntryKind::Dir,
            stamp,
        }));
    }
    let r = root.resolve(rel, Open::PathNoFollow, false)?;
    let st = rustix::fs::fstat(&r.fd).map_err(io_rpc)?;
    let stamp = token::stamp(&st);
    let kind = match plain_kind(FileType::from_raw_mode(st.st_mode)) {
        Some(k) => k,
        None => {
            let parent_rel = rel
                .iter()
                .rposition(|&c| c == b'/')
                .and_then(|i| rel.get(..i))
                .unwrap_or_default();
            let parent = root.resolve(parent_rel, Open::DirPath, false)?;
            let mut anc = Ancestors::new(parent.fd.as_fd(), root.dev_ino());
            EntryKind::Link(link_in_root(root, rel, &mut anc))
        }
    };
    Ok(Response::Stat(FileStat { kind, stamp }))
}

/// Opens a regular file of at most `max` bytes for reading. The type and size are checked on an
/// `O_PATH` handle first, and the read fd is opened from that handle ([`reopen`]), so a FIFO or
/// device is never opened, even when swapped in after the check; the read fd is then checked to
/// be that same file.
fn open_regular(
    root: &Root,
    rel: &[u8],
    allow_outside: bool,
    max: u64,
) -> Result<(OwnedFd, bool), RpcError> {
    let probe = root.resolve(rel, Open::Path, allow_outside)?;
    let st = rustix::fs::fstat(&probe.fd).map_err(io_rpc)?;
    token::check_regular(&st, max).map_err(|e| token_rpc(&e))?;
    #[cfg(test)]
    tests::after_probe();
    let fd = match reopen(&probe.fd) {
        Some(fd) => fd,
        // No `/proc`: resolve the name again; an entry swapped since is refused below (though
        // it was opened, non-blocking, to find that out).
        None => root.resolve(rel, Open::Read, allow_outside)?.fd,
    };
    if dev_ino(&fd) != Some((token::stamp(&st).dev, token::stamp(&st).ino)) {
        return Err(RpcError::ChangedWhileReading);
    }
    Ok((fd, probe.outside))
}

/// Opens the inode behind an `O_PATH` handle for reading, through its `/proc/self/fd` entry:
/// no name is looked up again, so an entry renamed or replaced since the type check cannot be
/// what gets opened (CWE-367). `None` when `/proc` is not there.
fn reopen(probe: &OwnedFd) -> Option<OwnedFd> {
    use std::os::fd::AsRawFd;
    let path = format!("/proc/self/fd/{}", probe.as_raw_fd());
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    rustix::fs::open(path.as_str(), flags, Mode::empty()).ok()
}

fn token_rpc(e: &TokenError) -> RpcError {
    e.to_rpc().unwrap_or(RpcError::Cancelled)
}

fn hash(root: &Root, rel: &[u8]) -> Result<Response, RpcError> {
    let (fd, _) = open_regular(root, rel, false, MAX_FILE)?;
    let token = token::read_hashed(&fd, MAX_FILE, |_| ControlFlow::Continue(()))
        .map_err(|e| token_rpc(&e))?;
    Ok(Response::Token(token))
}

fn read(
    stream: &Stream,
    root: &Root,
    rel: &[u8],
    allow_outside: bool,
    max: u64,
) -> Result<Response, RpcError> {
    let cap = max.min(MAX_FILE);
    let (fd, outside) = open_regular(root, rel, allow_outside, cap)?;
    let token = token::read_hashed(&fd, cap, |chunk| match stream.data(Lane::Bulk, chunk) {
        Ok(()) => ControlFlow::Continue(()),
        Err(_) => ControlFlow::Break(()),
    })
    .map_err(|e| token_rpc(&e))?;
    stream.end(Lane::Bulk).map_err(gone)?;
    Ok(Response::ReadDone { token, outside })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_read_listing_order_matches_the_local_tree() {
        let e = |name: &str, kind| DirEntry {
            name: name.as_bytes().to_vec(),
            kind,
            ignored: false,
        };
        let mut v = [
            e("b.txt", EntryKind::File),
            e("Zeta", EntryKind::Dir),
            e("A.txt", EntryKind::File),
            e("loop", EntryKind::Link(LinkTo::Loop)),
            e("alpha", EntryKind::Link(LinkTo::Dir)),
            e("pipe", EntryKind::Other),
        ];
        v.sort_by(compare_entries);
        let names: Vec<_> = v
            .iter()
            .map(|e| String::from_utf8_lossy(&e.name).into_owned())
            .collect();
        assert_eq!(names, ["alpha", "loop", "Zeta", "A.txt", "b.txt", "pipe"]);
    }

    type Hook = Box<dyn FnMut()>;

    thread_local! {
        /// Runs in `open_regular` between the type check and the read open (race seam).
        static AFTER_PROBE: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn after_probe() {
        AFTER_PROBE.with(|h| {
            if let Some(f) = h.borrow_mut().as_mut() {
                f();
            }
        });
    }

    fn root_at(dir: &Path) -> Root {
        let fd = rustix::fs::open(
            dir,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .expect("root fd");
        let (dev, ino) = dev_ino(&fd).expect("fstat");
        Root {
            id: 0,
            fd,
            server_path: dir.to_path_buf(),
            client_path: dir.as_os_str().as_bytes().to_vec(),
            top: None,
            dev,
            ino,
            global: OnceLock::new(),
        }
    }

    #[test]
    fn fs_read_read_open_is_the_probed_file_even_when_the_entry_is_swapped() {
        // R10 review (CWE-367): the entry is replaced by another file after the type check on the
        // `O_PATH` probe. The read must open the probed inode, not resolve the name again (which
        // would open whatever is there now: a FIFO, or a device).
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = std::fs::canonicalize(tmp.path()).expect("canon");
        std::fs::write(dir.join("f"), b"probed").expect("f");
        let probed_ino =
            std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(dir.join("f")).expect("m"));
        let root = root_at(&dir);
        let d = dir.clone();
        AFTER_PROBE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(d.join("f"), d.join("f.old")).expect("rename");
                std::fs::write(d.join("f"), b"swapped in").expect("swap");
            }));
        });
        let res = open_regular(&root, b"f", false, MAX_FILE);
        AFTER_PROBE.with(|h| *h.borrow_mut() = None);
        let (fd, outside) = res.expect("the probed file is read");
        assert!(!outside);
        assert_eq!(dev_ino(&fd).map(|d| d.1), Some(probed_ino));
        let mut buf = [0u8; 16];
        let n = rustix::io::read(&fd, &mut buf).expect("read");
        assert_eq!(&buf[..n], b"probed");
    }

    #[test]
    fn fs_read_abs_from_names() {
        assert_eq!(abs_from(&[]), b"/");
        assert_eq!(abs_from(&[b"a".to_vec(), b"b".to_vec()]), b"/a/b");
    }
}
