//! Path resolution beneath a directory fd (SEC-R11, SEC-R12).
//!
//! Containment is decided here, after resolution, never from the client's string. The first choice
//! is `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`. Kernels without it (before 5.6, or a
//! seccomp filter answering `ENOSYS`) get the component walk: every step is an `openat` with
//! `O_NOFOLLOW` on a held directory fd, and a symlink is expanded from its text, so `..` and
//! absolute targets are checked here and a magic link (`/proc/self/fd/N`, `/proc/self/root`) is
//! only ever followed as the text it reads as, never as the object it points to. The walk also
//! runs after `openat2` refused an escape, to name the link that left the root and, for reads
//! with `allow_outside`, to follow it out.

use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{FileType, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use vr_proto::limits::PATH_MAX;
use vr_proto::msg::RpcError;

use crate::dispatch::rpc_io;

/// Symlinks expanded in one resolution, as the kernel's limit.
const MAX_LINKS: u32 = 40;
/// `openat2` answers `EAGAIN` when a rename raced a `..` step; it is tried this often before the
/// walk takes over.
const OPENAT2_TRIES: usize = 3;

/// Set once `openat2` answered `ENOSYS`; later calls go straight to the walk.
static NO_OPENAT2: AtomicBool = AtomicBool::new(false);

/// How the last component is opened. Every open carries `O_CLOEXEC`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    /// `O_PATH`, a final symlink followed: a handle for `fstat` or as a base.
    Path,
    /// `O_PATH | O_NOFOLLOW`: the entry itself, a final symlink included (`Stat`).
    PathNoFollow,
    /// `O_PATH | O_DIRECTORY`: a directory handle (roots).
    DirPath,
    /// `O_RDONLY | O_DIRECTORY`: a directory to list.
    Dir,
    /// `O_RDONLY | O_NONBLOCK | O_NOCTTY`: a file to read. Non-blocking so a FIFO cannot hang the
    /// open; the caller still checks the type with `fstat` (SEC-R13).
    Read,
}

impl Open {
    fn flags(self) -> OFlags {
        let f = match self {
            Open::Path => OFlags::PATH,
            Open::PathNoFollow => OFlags::PATH | OFlags::NOFOLLOW,
            Open::DirPath => OFlags::PATH | OFlags::DIRECTORY,
            Open::Dir => OFlags::RDONLY | OFlags::DIRECTORY,
            Open::Read => OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
        };
        f | OFlags::CLOEXEC
    }

    fn follows_last(self) -> bool {
        self != Open::PathNoFollow
    }
}

/// What happens when the path leaves the base.
#[derive(Debug, Clone, Copy)]
pub enum Policy<'a> {
    /// Refused with [`ResolveError::Outside`] (every request but a consented read).
    Beneath,
    /// Followed out (a read with `allow_outside`, or an absolute server path walked from `/`).
    /// `base_abs` is the absolute path of the base below `top`, needed when a relative link
    /// climbs above it. `top` is the directory an absolute link or a climb out re-anchors at:
    /// `None` is `/`; the testkit passes its `fs_prefix`, so nothing above it is reachable.
    AllowOutside {
        base_abs: &'a [u8],
        top: Option<BorrowedFd<'a>>,
    },
}

/// Which mechanism resolves. `Auto` in production; the tests force each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `openat2`, the walk when the kernel lacks it.
    Auto,
    /// `openat2` only (an `ENOSYS` is returned as an error).
    Openat2,
    /// The component walk only.
    Walk,
}

#[derive(Debug)]
pub struct Resolved {
    pub fd: OwnedFd,
    /// The path left the base (only with [`Policy::AllowOutside`]).
    pub outside: bool,
}

/// A walk that also reports where it ended.
#[derive(Debug)]
pub struct Walked {
    pub fd: OwnedFd,
    pub outside: bool,
    /// Physical components below the anchor it ended under: the base, or `/` once it left the
    /// base. Never holds a symlink, `.` or `..`.
    pub names: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub enum ResolveError {
    /// The path leaves the base through a symlink; `target` is that link's text (or `..` when a
    /// walked absolute path climbs above its base).
    Outside {
        target: Vec<u8>,
    },
    /// Not a clean relative path: empty, `.` or `..` component, leading `/`, NUL, too long.
    BadPath,
    Io(io::Error),
}

impl ResolveError {
    pub fn to_rpc(&self) -> RpcError {
        match self {
            ResolveError::Outside { target } => {
                let mut target = target.clone();
                target.truncate(PATH_MAX);
                RpcError::OutsideRoot { target }
            }
            ResolveError::BadPath => RpcError::BadPath,
            ResolveError::Io(e) => rpc_io(e),
        }
    }

    fn errno(&self) -> Option<Errno> {
        match self {
            ResolveError::Io(e) => e.raw_os_error().map(Errno::from_raw_os_error),
            _ => None,
        }
    }

    /// The target does not exist (or a component is not a directory).
    pub fn is_missing(&self) -> bool {
        matches!(self.errno(), Some(Errno::NOENT | Errno::NOTDIR))
    }

    /// Too many links, or a link cycle.
    pub fn is_loop(&self) -> bool {
        self.errno() == Some(Errno::LOOP)
    }
}

impl From<Errno> for ResolveError {
    fn from(e: Errno) -> Self {
        ResolveError::Io(io::Error::from(e))
    }
}

/// A clean relative path as the wire's `Rel` rule has it, checked again here so the helper never
/// relies on the decoder alone: no NUL, no leading `/`, no empty, `.` or `..` component; empty
/// means the base itself.
pub fn check_rel(rel: &[u8]) -> Result<(), ResolveError> {
    let clean = rel.len() <= PATH_MAX
        && !rel.contains(&0)
        && (rel.is_empty()
            || rel
                .split(|&c| c == b'/')
                .all(|c| !matches!(c, b"" | b"." | b"..")));
    if clean {
        Ok(())
    } else {
        Err(ResolveError::BadPath)
    }
}

/// Resolves the client path `rel` beneath `base` and opens it as `open` says.
pub fn resolve(
    base: BorrowedFd<'_>,
    rel: &[u8],
    open: Open,
    policy: Policy<'_>,
    method: Method,
) -> Result<Resolved, ResolveError> {
    check_rel(rel)?;
    let use_openat2 = match method {
        Method::Walk => false,
        Method::Openat2 => true,
        Method::Auto => !NO_OPENAT2.load(Ordering::Relaxed),
    };
    if use_openat2 {
        let path: &[u8] = if rel.is_empty() { b"." } else { rel };
        let mut tries = 0;
        loop {
            match rustix::fs::openat2(
                base,
                path,
                open.flags(),
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
            ) {
                Ok(fd) => return Ok(Resolved { fd, outside: false }),
                // An escape: the walk names the link and follows it when allowed.
                Err(Errno::XDEV) => break,
                Err(Errno::AGAIN) if tries + 1 < OPENAT2_TRIES => tries += 1,
                Err(Errno::AGAIN) => break,
                Err(Errno::NOSYS) if method == Method::Auto => {
                    NO_OPENAT2.store(true, Ordering::Relaxed);
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    let w = walk(base, rel, open, policy)?;
    Ok(Resolved {
        fd: w.fd,
        outside: w.outside,
    })
}

/// The component walk on its own. Unlike [`resolve`] it accepts `.`, `..` and empty components in
/// `path` (an absolute server path with its leading `/` cut, as `OpenRoot` and `Browse` get it):
/// they are applied physically, the same way link text is, and `..` above the base counts as
/// leaving it.
pub fn walk(
    base: BorrowedFd<'_>,
    path: &[u8],
    open: Open,
    policy: Policy<'_>,
) -> Result<Walked, ResolveError> {
    if path.len() > PATH_MAX || path.contains(&0) {
        return Err(ResolveError::BadPath);
    }
    Walker {
        base,
        policy,
        slash: None,
        cur: None,
        names: Vec::new(),
        links: 0,
    }
    .run(path, open)
}

struct Walker<'a> {
    base: BorrowedFd<'a>,
    policy: Policy<'a>,
    /// `/`, once the walk has left the base; the anchor then.
    slash: Option<OwnedFd>,
    /// The directory reached; `None` is the anchor itself.
    cur: Option<OwnedFd>,
    names: Vec<Vec<u8>>,
    links: u32,
}

/// A path component still to walk, with the text of the link it came from (`None` for the
/// client's own path), so an escape names the link that caused it.
type Step = (Vec<u8>, Option<Rc<[u8]>>);

fn components(path: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    path.split(|&c| c == b'/').filter(|c| !c.is_empty())
}

impl Walker<'_> {
    fn anchor(&self) -> BorrowedFd<'_> {
        match &self.slash {
            Some(fd) => fd.as_fd(),
            None => self.base,
        }
    }

    fn dir(&self) -> BorrowedFd<'_> {
        match &self.cur {
            Some(fd) => fd.as_fd(),
            None => self.anchor(),
        }
    }

    fn run(mut self, path: &[u8], open: Open) -> Result<Walked, ResolveError> {
        let mut queue: VecDeque<Step> = components(path).map(|c| (c.to_vec(), None)).collect();
        if queue.is_empty() {
            let fd = rustix::fs::openat(self.dir(), c".", open.flags(), Mode::empty())?;
            return Ok(self.done(fd));
        }
        while let Some((name, from)) = queue.pop_front() {
            match name.as_slice() {
                b"." => {
                    if queue.is_empty() {
                        let fd = rustix::fs::openat(self.dir(), c".", open.flags(), Mode::empty())?;
                        return Ok(self.done(fd));
                    }
                    continue;
                }
                b".." => {
                    self.up(from.as_deref())?;
                    if queue.is_empty() {
                        let fd = rustix::fs::openat(self.dir(), c".", open.flags(), Mode::empty())?;
                        return Ok(self.done(fd));
                    }
                    continue;
                }
                _ => {}
            }
            let last = queue.is_empty();
            let flags = if last {
                open.flags() | OFlags::NOFOLLOW
            } else {
                OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
            };
            let follow = !last || open.follows_last();
            match rustix::fs::openat(self.dir(), name.as_slice(), flags, Mode::empty()) {
                Ok(fd) => {
                    // `O_PATH | O_NOFOLLOW` opens a symlink itself instead of failing.
                    if follow && flags.contains(OFlags::PATH) && is_link(&fd)? {
                        let text = rustix::fs::readlinkat(&fd, c"", Vec::new())?;
                        self.expand(text.into_bytes(), &mut queue)?;
                        continue;
                    }
                    if last {
                        self.names.push(name);
                        return Ok(self.done(fd));
                    }
                    self.names.push(name);
                    self.cur = Some(fd);
                    #[cfg(test)]
                    tests::after_step(self.names.last().map(Vec::as_slice));
                }
                // A symlink met with `O_NOFOLLOW` (or `O_DIRECTORY`): expand it from its text.
                Err(e @ (Errno::LOOP | Errno::NOTDIR)) if follow => {
                    match rustix::fs::readlinkat(self.dir(), name.as_slice(), Vec::new()) {
                        Ok(text) => self.expand(text.into_bytes(), &mut queue)?,
                        Err(_) => return Err(e.into()),
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        // The queue only empties through a `return` above.
        Err(Errno::NOENT.into())
    }

    fn done(self, fd: OwnedFd) -> Walked {
        Walked {
            fd,
            outside: self.slash.is_some(),
            names: self.names,
        }
    }

    fn expand(&mut self, text: Vec<u8>, queue: &mut VecDeque<Step>) -> Result<(), ResolveError> {
        self.links += 1;
        if self.links > MAX_LINKS {
            return Err(Errno::LOOP.into());
        }
        if text.is_empty() {
            return Err(Errno::NOENT.into());
        }
        let from: Rc<[u8]> = Rc::from(text.as_slice());
        for c in components(&text).rev() {
            queue.push_front((c.to_vec(), Some(Rc::clone(&from))));
        }
        if text.starts_with(b"/") {
            match self.policy {
                Policy::Beneath => return Err(ResolveError::Outside { target: text }),
                Policy::AllowOutside { .. } => self.leave(Vec::new())?,
            }
        }
        Ok(())
    }

    /// One `..` (from the text of link `from`, or from the client's path): the parent among the
    /// names walked, or out of the base.
    fn up(&mut self, from: Option<&[u8]>) -> Result<(), ResolveError> {
        if self.names.pop().is_some() {
            return self.rewalk();
        }
        if self.slash.is_some() {
            // `/..` is `/` (and the top of the testkit prefix stays the top).
            return Ok(());
        }
        match self.policy {
            Policy::Beneath => Err(ResolveError::Outside {
                target: from.unwrap_or(b"..").to_vec(),
            }),
            Policy::AllowOutside { base_abs, .. } => {
                let mut parent: Vec<Vec<u8>> = components(base_abs).map(<[u8]>::to_vec).collect();
                parent.pop();
                self.leave(parent)
            }
        }
    }

    /// Re-anchors at the policy's top (`/` unless the testkit gave its prefix) with `names`
    /// below it.
    fn leave(&mut self, names: Vec<Vec<u8>>) -> Result<(), ResolveError> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let slash = match self.policy {
            Policy::AllowOutside { top: Some(top), .. } => {
                rustix::fs::openat(top, c".", flags, Mode::empty())?
            }
            _ => rustix::fs::open("/", flags, Mode::empty())?,
        };
        self.slash = Some(slash);
        self.names = names;
        self.rewalk()
    }

    /// Opens the names again from the anchor. They were directories when walked; one that turned
    /// into a link since fails here instead of being followed.
    fn rewalk(&mut self) -> Result<(), ResolveError> {
        self.cur = None;
        let mut cur: Option<OwnedFd> = None;
        for name in &self.names {
            let dir = match &cur {
                Some(fd) => fd.as_fd(),
                None => self.anchor(),
            };
            let fd = rustix::fs::openat(
                dir,
                name.as_slice(),
                OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            cur = Some(fd);
        }
        self.cur = cur;
        Ok(())
    }
}

fn is_link(fd: &OwnedFd) -> Result<bool, ResolveError> {
    let st = rustix::fs::fstat(fd)?;
    Ok(FileType::from_raw_mode(st.st_mode) == FileType::Symlink)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};

    use super::*;

    type Hook = Box<dyn FnMut(&[u8])>;

    thread_local! {
        /// Runs after each directory step of the walk (race seam).
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn after_step(name: Option<&[u8]>) {
        HOOK.with(|h| {
            if let (Some(f), Some(n)) = (h.borrow_mut().as_mut(), name) {
                f(n);
            }
        });
    }

    #[test]
    fn resolve_walk_parent_swapped_for_a_link_mid_walk_stays_inside() {
        // RA4: after the walk opened `a`, `a` is renamed away and replaced by a link out of the
        // root. The walk holds the fd of the real `a`, so it ends inside the root.
        let tmp = tempfile::tempdir().expect("tmp");
        let ws = tmp.path().join("ws");
        let out = tmp.path().join("out");
        fs::create_dir_all(ws.join("a")).expect("a");
        fs::create_dir_all(&out).expect("out");
        fs::write(ws.join("a/f"), b"inside").expect("f");
        fs::write(out.join("f"), b"outside").expect("f");
        let inside_ino = fs::metadata(ws.join("a/f")).expect("m").ino();
        let (ws2, out2) = (ws.clone(), out.clone());
        HOOK.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |name| {
                if name == b"a" {
                    fs::rename(ws2.join("a"), ws2.join("a-old")).expect("rename");
                    symlink(&out2, ws2.join("a")).expect("swap");
                }
            }));
        });
        let base = rustix::fs::open(
            &ws,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .expect("base");
        let r = resolve(
            base.as_fd(),
            b"a/f",
            Open::Read,
            Policy::Beneath,
            Method::Walk,
        )
        .expect("resolves");
        HOOK.with(|h| *h.borrow_mut() = None);
        assert_eq!(rustix::fs::fstat(&r.fd).expect("fstat").st_ino, inside_ino);
        assert!(!r.outside);
        // The next resolution sees the link and refuses it.
        let again = resolve(
            base.as_fd(),
            b"a/f",
            Open::Read,
            Policy::Beneath,
            Method::Walk,
        );
        assert!(matches!(again, Err(ResolveError::Outside { .. })));
    }

    #[test]
    fn resolve_check_rel_matches_the_wire_rule() {
        for ok in [&b""[..], b"a", b"a/b", b".a", b"a..b"] {
            assert!(check_rel(ok).is_ok(), "{ok:?}");
        }
        for bad in [&b"/a"[..], b"a/", b"a//b", b".", b"..", b"a/../b", b"a\0"] {
            assert!(check_rel(bad).is_err(), "{bad:?}");
        }
        assert!(check_rel(&vec![b'a'; PATH_MAX + 1]).is_err());
    }
}
