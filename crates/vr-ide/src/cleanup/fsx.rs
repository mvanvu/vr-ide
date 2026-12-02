//! File-system steps of the cleanup engine (SEC-C1, SEC-C4, M4, M10): a budgeted, paced walk
//! that never follows a link or leaves its device; the private state folder check; moving an
//! item aside (re-checked by dev/ino/uid, renamed with RENAME_NOREPLACE to a fresh random name
//! in the same folder) after recording it in `trash.list`; and a stop-aware, non-recursive
//! drainer that empties what was moved aside. A drain that stops or fails leaves the aside
//! folder and its list entry; the next pass finishes it ([`finish_pending`]) when its dev/ino
//! still match, and drops the entry without deleting anything when they do not.

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{
    AtFlags, Dir, FileType, FlockOperation, Mode, OFlags, RenameFlags, Stat, StatxFlags,
};
use rustix::io::Errno;

use super::throttle::{BATCH, Gate, Pace};

/// Test seams: a hook at the race windows of [`aside`] and [`drain`], and fake mount ids
/// (a bind mount needs root or a user namespace, which this machine refuses).
#[cfg(test)]
pub(crate) mod seam {
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Where the hook runs.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Step {
        /// `aside` checked the item and is about to rename it.
        AsideChecked,
        /// `aside` renamed it and is about to check what it moved.
        AsideRenamed,
        /// `drain` checked the aside folder by name and is about to open it.
        DrainRootChecked,
    }

    type Hook = Box<dyn FnMut(Step)>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = RefCell::new(None);
        /// inode → fake mount id, for folders of this thread's test.
        pub(crate) static MOUNTS: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
        /// inode → fake owner uid (a chown needs root).
        pub(crate) static OWNERS: RefCell<HashMap<u64, u32>> = RefCell::new(HashMap::new());
        /// [`super::changed_at`] counts the ctime. Off by default in tests: a fixture can set
        /// an mtime back but never a ctime, so every fixture would look changed just now.
        pub(crate) static REAL_CTIME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Makes [`super::changed_at`] count the ctime on this thread (as it always does outside
    /// tests).
    pub(crate) fn real_ctime(on: bool) {
        REAL_CTIME.with(|c| c.set(on));
    }

    /// Makes the item with inode `ino` look owned by `uid` to [`super::aside`].
    pub(crate) fn fake_owner(ino: u64, uid: u32) {
        OWNERS.with(|m| m.borrow_mut().insert(ino, uid));
    }

    pub(crate) fn set_hook(h: impl FnMut(Step) + 'static) {
        HOOK.with(|c| *c.borrow_mut() = Some(Box::new(h)));
    }

    pub(crate) fn clear() {
        HOOK.with(|c| *c.borrow_mut() = None);
        MOUNTS.with(|m| m.borrow_mut().clear());
        OWNERS.with(|m| m.borrow_mut().clear());
        REAL_CTIME.with(|c| c.set(false));
    }

    pub(crate) fn at(step: Step) {
        let hook = HOOK.with(|c| c.borrow_mut().take());
        if let Some(mut h) = hook {
            h(step);
            HOOK.with(|c| {
                let mut slot = c.borrow_mut();
                if slot.is_none() {
                    *slot = Some(h);
                }
            });
        }
    }

    /// Marks the folder with inode `ino` as the root of another mount.
    pub(crate) fn fake_mount(ino: u64, id: u64) {
        MOUNTS.with(|m| m.borrow_mut().insert(ino, id));
    }
}

#[cfg(test)]
fn hook(step: seam::Step) {
    seam::at(step);
}

#[cfg(not(test))]
fn hook(_: Step) {}

#[cfg(not(test))]
#[derive(Clone, Copy)]
enum Step {
    AsideChecked,
    AsideRenamed,
    DrainRootChecked,
}

#[cfg(test)]
use seam::Step;

/// When an entry last changed: the later of its mtime and ctime. A copy that keeps times
/// (`cp -a`, `rsync -a`) or a `touch -d` sets the mtime back, never the ctime.
pub fn changed_at(mtime: i64, ctime: i64) -> i64 {
    #[cfg(test)]
    if !seam::REAL_CTIME.with(|c| c.get()) {
        return mtime;
    }
    mtime.max(ctime)
}

/// The mount id of the folder `fd` (statx `STATX_MNT_ID`): a bind mount of the same file
/// system has the same `st_dev` but another mount id (SEC-C4, USER-8).
fn mount_id(fd: BorrowedFd) -> io::Result<u64> {
    #[cfg(test)]
    {
        let ino = rustix::fs::fstat(fd)?.st_ino as u64;
        if let Some(id) = seam::MOUNTS.with(|m| m.borrow().get(&ino).copied()) {
            return Ok(id);
        }
    }
    let st = rustix::fs::statx(fd, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)?;
    if st.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
        return Err(io::Error::other("the kernel gives no mount id"));
    }
    Ok(st.stx_mnt_id)
}

/// Name prefix of a folder moved aside; only such names are ever drained from the list.
pub const ASIDE_PREFIX: &str = ".vr-ide-trash-";
/// The list of folders moved aside and not yet drained.
pub const TRASH_LIST: &str = "trash.list";
const TRASH_LOCK: &str = "trash.lock";
/// Folder depth the walker and drainer go down to (one open fd per level).
pub const MAX_DEPTH: usize = 256;

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn file_type(st: &Stat) -> FileType {
    FileType::from_raw_mode(st.st_mode as _)
}

/// The effective uid.
pub fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// The owner uid of `st` (tests may fake it per inode: a chown needs root).
pub fn owner(st: &Stat) -> u32 {
    #[cfg(test)]
    if let Some(uid) = seam::OWNERS.with(|m| m.borrow().get(&st.st_ino).copied()) {
        return uid;
    }
    st.st_uid
}

fn names(fd: BorrowedFd) -> rustix::io::Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    for entry in Dir::read_from(fd)? {
        let name = entry?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            out.push(name);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Walk

/// What [`walk`] adds up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WalkSum {
    /// Allocated bytes (st_blocks × 512) of every entry below the root.
    pub bytes: u64,
    pub entries: usize,
    /// Newest mtime (seconds) of any entry below the root, the root excluded.
    pub newest: Option<i64>,
    /// Newest [`changed_at`] (the later of mtime and ctime) of any entry below the root, the
    /// root excluded.
    pub newest_change: Option<i64>,
    /// Some entry is owned by another uid.
    pub foreign: bool,
    /// The walk stopped early (budget, depth, Stop or deadline): the sums are a lower bound
    /// and `newest` may be wrong.
    pub partial: bool,
}

/// `(path relative to the root, is a folder)` → leave it out (not counted, not entered).
pub type Skip<'a> = &'a dyn Fn(&[u8], bool) -> bool;

/// Walk limits.
pub struct WalkOpts<'a> {
    /// Entries looked at, at most.
    pub max_entries: usize,
    /// Entries to leave out.
    pub skip: Option<Skip<'a>>,
}

impl Default for WalkOpts<'_> {
    fn default() -> Self {
        WalkOpts {
            max_entries: usize::MAX,
            skip: None,
        }
    }
}

struct WalkFrame {
    fd: OwnedFd,
    rel: Vec<u8>,
    subdirs: Vec<(Vec<u8>, u64)>,
}

/// Sizes the tree at `root` (not followed when it is a link) with `openat` + `getdents`, never
/// following a link and never leaving the root's device or mount (a bind mount below is not
/// entered and makes the sum partial); iterative, with [`Pace::batch`] before every [`BATCH`]
/// entries.
pub fn walk(root: &Path, opts: &WalkOpts, pace: &mut dyn Pace) -> io::Result<WalkSum> {
    let fd = rustix::fs::open(root, dir_flags(), Mode::empty())?;
    let dev = rustix::fs::fstat(&fd)?.st_dev;
    let mnt = mount_id(fd.as_fd())?;
    let mut sum = WalkSum::default();
    let mut stack: Vec<WalkFrame> = Vec::new();
    let mut seen = 0usize;
    let first = read_level(fd, Vec::new(), dev, opts, pace, &mut sum, &mut seen)?;
    match first {
        Some(f) => stack.push(f),
        None => return Ok(sum),
    }
    while let Some(top) = stack.last_mut() {
        let Some((name, ino)) = top.subdirs.pop() else {
            stack.pop();
            continue;
        };
        if stack.len() >= MAX_DEPTH {
            sum.partial = true;
            continue;
        }
        let top = stack.last().expect("just looked at");
        let child = match rustix::fs::openat(&top.fd, name.as_slice(), dir_flags(), Mode::empty()) {
            Ok(fd) => fd,
            // Gone or swapped for something else since it was listed.
            Err(_) => {
                sum.partial = true;
                continue;
            }
        };
        let st = rustix::fs::fstat(&child)?;
        if st.st_dev != dev || st.st_ino != ino {
            sum.partial = true;
            continue;
        }
        // A bind mount of the same file system: same st_dev, another mount.
        if mount_id(child.as_fd()).ok() != Some(mnt) {
            sum.partial = true;
            continue;
        }
        let mut rel = top.rel.clone();
        if !rel.is_empty() {
            rel.push(b'/');
        }
        rel.extend_from_slice(&name);
        match read_level(child, rel, dev, opts, pace, &mut sum, &mut seen)? {
            Some(f) => stack.push(f),
            None => return Ok(sum),
        }
    }
    Ok(sum)
}

/// Counts the entries of one folder; None when the walk must end (budget or Stop).
fn read_level(
    fd: OwnedFd,
    rel: Vec<u8>,
    dev: u64,
    opts: &WalkOpts,
    pace: &mut dyn Pace,
    sum: &mut WalkSum,
    seen: &mut usize,
) -> io::Result<Option<WalkFrame>> {
    let me = euid();
    let mut subdirs = Vec::new();
    for name in names(fd.as_fd())? {
        if *seen >= opts.max_entries {
            sum.partial = true;
            return Ok(None);
        }
        if seen.is_multiple_of(BATCH) && pace.batch() == Gate::Stop {
            sum.partial = true;
            return Ok(None);
        }
        *seen += 1;
        let Ok(st) = rustix::fs::statat(&fd, name.as_slice(), AtFlags::SYMLINK_NOFOLLOW) else {
            // Removed while listed.
            continue;
        };
        let is_dir = file_type(&st) == FileType::Directory;
        if let Some(skip) = opts.skip {
            let mut r = rel.clone();
            if !r.is_empty() {
                r.push(b'/');
            }
            r.extend_from_slice(&name);
            if skip(&r, is_dir) {
                continue;
            }
        }
        sum.entries += 1;
        sum.bytes = sum
            .bytes
            .saturating_add((st.st_blocks as u64).saturating_mul(512));
        let mtime = st.st_mtime;
        sum.newest = Some(sum.newest.map_or(mtime, |n| n.max(mtime)));
        let change = changed_at(mtime, st.st_ctime);
        sum.newest_change = Some(sum.newest_change.map_or(change, |n| n.max(change)));
        if owner(&st) != me {
            sum.foreign = true;
        }
        if is_dir {
            if st.st_dev == dev {
                subdirs.push((name, st.st_ino));
            } else {
                sum.partial = true;
            }
        }
    }
    Ok(Some(WalkFrame { fd, rel, subdirs }))
}

// ---------------------------------------------------------------------------------------------
// State folder

/// `path` is a real folder (not a link), owned by the effective uid, with no group or other
/// permission bits.
pub fn state_dir_ok(path: &Path) -> bool {
    match rustix::fs::lstat(path) {
        Ok(st) => {
            file_type(&st) == FileType::Directory && st.st_uid == euid() && st.st_mode & 0o077 == 0
        }
        Err(_) => false,
    }
}

/// Makes `path` (and missing parents) with mode 0700 and checks it with [`state_dir_ok`].
pub fn ensure_state_dir(path: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    if state_dir_ok(path) {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{} is not a private folder of this user",
            path.display()
        )))
    }
}

// ---------------------------------------------------------------------------------------------
// Aside

/// What the scan saw of an item; a removal goes ahead only while all three still match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expect {
    pub dev: u64,
    pub ino: u64,
    pub uid: u32,
}

impl Expect {
    /// The item as it is now (not followed when it is a link).
    pub fn of(path: &Path) -> io::Result<Expect> {
        let st = rustix::fs::lstat(path)?;
        Ok(Expect {
            dev: st.st_dev,
            ino: st.st_ino as u64,
            uid: st.st_uid,
        })
    }
}

/// A fresh aside name: `.vr-ide-trash-<pid>-<16 random hex digits>`.
pub fn aside_name() -> String {
    let mut b = [0u8; 8];
    let got = rustix::rand::getrandom(&mut b, rustix::rand::GetRandomFlags::empty());
    if got.ok() != Some(b.len()) {
        // No randomness: time and a counter still give a name not used before, and the
        // caller checks the name is free.
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        b = (t ^ N.fetch_add(1, Ordering::Relaxed).rotate_left(32)).to_le_bytes();
    }
    format!(
        "{ASIDE_PREFIX}{}-{:016x}",
        std::process::id(),
        u64::from_le_bytes(b)
    )
}

/// Moves the folder `<parent>/<name>` aside within `parent` after checking it is still the
/// folder the scan saw (`expect`, not followed when it is a link). It is first recorded in the
/// trash list of `state` (the cleanup folder), so a crash right after the rename still gets it
/// drained by the next pass. Returns the aside path.
pub fn aside(state: &Path, parent: &Path, name: &OsStr, expect: Expect) -> io::Result<PathBuf> {
    let pfd = rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let st = rustix::fs::statat(&pfd, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let owner = owner(&st);
    // Only our own items are moved: a foreign owner is refused even when the scan saw the same.
    if owner != euid() {
        return Err(io::Error::other(format!(
            "{} is not owned by this user",
            parent.join(name).display()
        )));
    }
    let now = Expect {
        dev: st.st_dev,
        ino: st.st_ino as u64,
        uid: owner,
    };
    if now != expect || file_type(&st) != FileType::Directory {
        return Err(io::Error::other(format!(
            "{} changed since the scan",
            parent.join(name).display()
        )));
    }
    let to = aside_name();
    // rename_noreplace falls back to a plain rename on file systems without RENAME_NOREPLACE;
    // that is safe only because the name is random and fresh, so it is checked to be free here.
    match rustix::fs::statat(&pfd, to.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => {}
        Ok(_) => return Err(io::Error::other("aside name already taken")),
        Err(e) => return Err(e.into()),
    }
    let path = parent.join(&to);
    let entry = TrashEntry {
        path: path.clone(),
        dev: expect.dev,
        ino: expect.ino,
        time: now_secs(),
        restore: None,
    };
    trash_append(state, &entry)?;
    hook(Step::AsideChecked);
    rename_noreplace(pfd.as_fd(), name.as_bytes(), to.as_bytes())?;
    hook(Step::AsideRenamed);
    // The item may have been swapped between the check and the rename: what was moved must
    // be the folder the scan saw, or it goes back (SEC-C4).
    let moved = rustix::fs::statat(&pfd, to.as_str(), AtFlags::SYMLINK_NOFOLLOW);
    if let Ok(st) = &moved
        && st.st_dev == expect.dev
        && st.st_ino == expect.ino
        && st.st_uid == expect.uid
        && file_type(st) == FileType::Directory
    {
        return Ok(path);
    }
    let what = parent.join(name);
    let back = match rustix::fs::statat(&pfd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => rename_noreplace(pfd.as_fd(), to.as_bytes(), name.as_bytes()),
        Ok(_) => Err(Errno::EXIST),
        Err(e) => Err(e),
    };
    match back {
        Ok(()) => {
            drop_entries(state, std::slice::from_ref(&entry))?;
            Err(io::Error::other(format!(
                "{} changed while it was moved aside; moved back",
                what.display()
            )))
        }
        Err(e) => {
            // Listed to be moved back by the next pass; the drain entry goes (its dev/ino no
            // longer match, so it would only be dropped).
            if let Ok(st) = moved {
                trash_append(
                    state,
                    &TrashEntry {
                        dev: st.st_dev,
                        ino: st.st_ino,
                        restore: Some(name.to_os_string()),
                        ..entry.clone()
                    },
                )?;
            }
            drop_entries(state, std::slice::from_ref(&entry))?;
            Err(io::Error::other(format!(
                "{} changed while it was moved aside and could not be moved back ({e}); \
                 listed to move back",
                what.display()
            )))
        }
    }
}

/// Moves the aside folder of a restore entry back to its name (only while that name is free
/// and the folder is still the one recorded).
fn move_back(e: &TrashEntry, name: &OsStr) -> Result<(), String> {
    let (Some(parent), Some(aside)) = (e.path.parent(), e.path.file_name()) else {
        return Err("no parent folder".into());
    };
    let pfd = rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| e.to_string())?;
    match rustix::fs::statat(&pfd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => {}
        Ok(_) => return Err(format!("{} is taken", name.to_string_lossy())),
        Err(e) => return Err(e.to_string()),
    }
    rename_noreplace(pfd.as_fd(), aside.as_bytes(), name.as_bytes()).map_err(|e| e.to_string())
}

fn rename_noreplace(dir: BorrowedFd, from: &[u8], to: &[u8]) -> rustix::io::Result<()> {
    match rustix::fs::renameat_with(dir, from, dir, to, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS) => rustix::fs::renameat(dir, from, dir, to),
        r => r,
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---------------------------------------------------------------------------------------------
// Drain

/// How a drain ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drained {
    /// Everything is gone, the folder too.
    Done { unlinked: usize },
    /// Stop or the deadline: the rest stays for the next pass.
    Stopped { unlinked: usize },
    /// Something could not be removed (another uid, a mount, a changed entry); the rest stays.
    Failed { unlinked: usize, why: String },
}

struct DrainFrame {
    fd: OwnedFd,
    name: Vec<u8>,
    left: Vec<Vec<u8>>,
}

/// Empties and removes the folder at `path` when it is still `(dev, ino)`, without recursion
/// and without following a link: files and links of this uid are unlinked, folders of this
/// uid get u+rwx first, everything else (another user's entry included) stops the drain. [`Pace::batch`] before every [`BATCH`] entries,
/// [`Pace::unlinked`] after each unlink.
pub fn drain(path: &Path, dev: u64, ino: u64, pace: &mut dyn Pace) -> Drained {
    let mut unlinked = 0usize;
    let failed = |unlinked, why: String| Drained::Failed { unlinked, why };
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return failed(0, "no parent folder".into());
    };
    let pfd = match rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(f) => f,
        Err(e) => return failed(0, format!("{}: {e}", parent.display())),
    };
    let me = euid();
    let mnt = match mount_id(pfd.as_fd()) {
        Ok(m) => m,
        Err(e) => return failed(0, format!("{}: {e}", parent.display())),
    };
    // Opens the folder `n` of `at` that was seen as inode `want`, checks it is still that
    // folder, on the same file system and mount, and ours, and gives it u+rwx.
    let open_own = |at: BorrowedFd, n: &[u8], want: u64| -> Result<OwnedFd, String> {
        let fd = match rustix::fs::openat(at, n, dir_flags(), Mode::empty()) {
            Ok(fd) => fd,
            // Mode 0o000 or 0o300: made readable first.
            Err(Errno::ACCESS) => open_unreadable(at, n, want, (dev, mnt), me)?,
            Err(e) => return Err(e.to_string()),
        };
        let st = rustix::fs::fstat(&fd).map_err(|e| e.to_string())?;
        if st.st_dev != dev {
            return Err("another file system inside".into());
        }
        if st.st_ino as u64 != want {
            return Err("a folder changed while it was opened".into());
        }
        if mount_id(fd.as_fd()).map_err(|e| e.to_string())? != mnt {
            return Err("another mount inside".into());
        }
        if owner(&st) != me {
            return Err("a folder of another user inside".into());
        }
        if (st.st_mode as u32) & 0o700 != 0o700 {
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o700)).map_err(|e| e.to_string())?;
        }
        Ok(fd)
    };
    match rustix::fs::statat(&pfd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if st.st_dev == dev && st.st_ino == ino => {
            if file_type(&st) != FileType::Directory {
                return failed(0, "not a folder".into());
            }
        }
        Ok(_) => return failed(0, "not the folder that was moved aside".into()),
        Err(e) => return failed(0, e.to_string()),
    }
    hook(Step::DrainRootChecked);
    let root = match open_own(pfd.as_fd(), name.as_bytes(), ino) {
        Ok(fd) => fd,
        Err(why) => return failed(0, why),
    };
    let left = match names(root.as_fd()) {
        Ok(n) => n,
        Err(e) => return failed(0, e.to_string()),
    };
    let mut stack = vec![DrainFrame {
        fd: root,
        name: name.as_bytes().to_vec(),
        left,
    }];
    let mut seen = 0usize;
    loop {
        let Some(top) = stack.last_mut() else {
            return Drained::Done { unlinked };
        };
        let Some(entry) = top.left.pop() else {
            let done = stack.pop().expect("just looked at");
            let at = stack.last().map_or(pfd.as_fd(), |f| f.fd.as_fd());
            drop(done.fd);
            if let Err(e) = rustix::fs::unlinkat(at, done.name.as_slice(), AtFlags::REMOVEDIR) {
                return failed(unlinked, e.to_string());
            }
            unlinked += 1;
            if pace.unlinked(1) == Gate::Stop && !stack.is_empty() {
                return Drained::Stopped { unlinked };
            }
            continue;
        };
        if seen.is_multiple_of(BATCH) && pace.batch() == Gate::Stop {
            return Drained::Stopped { unlinked };
        }
        seen += 1;
        let st = match rustix::fs::statat(&top.fd, entry.as_slice(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(Errno::NOENT) => continue,
            Err(e) => return failed(unlinked, e.to_string()),
        };
        if file_type(&st) == FileType::Directory {
            let fd = match open_own(top.fd.as_fd(), &entry, st.st_ino as u64) {
                Ok(fd) => fd,
                Err(why) => return failed(unlinked, why),
            };
            let left = match names(fd.as_fd()) {
                Ok(n) => n,
                Err(e) => return failed(unlinked, e.to_string()),
            };
            if stack.len() >= MAX_DEPTH {
                return failed(unlinked, "folders nested too deep".into());
            }
            stack.push(DrainFrame {
                fd,
                name: entry,
                left,
            });
            continue;
        }
        // Our folder may hold a file another user wrote (a container's output): it stays, and
        // so does the folder, reported as left (DC1 QC note).
        if owner(&st) != me {
            return failed(unlinked, "a file of another user inside".into());
        }
        match rustix::fs::unlinkat(&top.fd, entry.as_slice(), AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => unlinked += 1,
            Err(e) => return failed(unlinked, e.to_string()),
        }
        if pace.unlinked(1) == Gate::Stop {
            return Drained::Stopped { unlinked };
        }
    }
}

/// Opens our folder `n` of `at` that has no read permission: the folder itself is opened
/// with O_PATH (no permission needed, never through a link), checked to be inode `want` on
/// `dev`, on mount `mnt` and ours, and only then given u+rwx through its `/proc/self/fd` link
/// (so the mode change lands on that very inode, not on whatever the name points to by then)
/// and reopened the same way. A folder on another mount keeps its mode.
fn open_unreadable(
    at: BorrowedFd,
    n: &[u8],
    want: u64,
    (dev, mnt): (u64, u64),
    me: u32,
) -> Result<OwnedFd, String> {
    use std::os::fd::AsRawFd;
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let p = rustix::fs::openat(at, n, flags, Mode::empty()).map_err(|e| e.to_string())?;
    let st = rustix::fs::fstat(&p).map_err(|e| e.to_string())?;
    if st.st_dev != dev {
        return Err("another file system inside".into());
    }
    if st.st_ino as u64 != want {
        return Err("a folder changed while it was opened".into());
    }
    if mount_id(p.as_fd()).map_err(|e| e.to_string())? != mnt {
        return Err("another mount inside".into());
    }
    if st.st_uid != me {
        return Err("a folder of another user inside".into());
    }
    let link = format!("/proc/self/fd/{}", p.as_raw_fd());
    rustix::fs::chmod(link.as_str(), Mode::from_raw_mode(0o700)).map_err(|e| e.to_string())?;
    rustix::fs::open(
        link.as_str(),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// Trash list (M10)

/// One folder moved aside and not yet drained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
    /// When it was moved aside (seconds since the epoch).
    pub time: u64,
    /// Not to drain but to move back to this name in the same folder: a folder swapped in
    /// while the item was moved aside, which could not be moved back at once.
    pub restore: Option<std::ffi::OsString>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || hex.is_empty() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

impl TrashEntry {
    fn line(&self) -> String {
        let path = hex(self.path.as_os_str().as_bytes());
        match &self.restore {
            None => format!("v1\t{}\t{}\t{}\t{path}\n", self.dev, self.ino, self.time),
            Some(name) => format!(
                "r1\t{}\t{}\t{}\t{path}\t{}\n",
                self.dev,
                self.ino,
                self.time,
                hex(name.as_bytes())
            ),
        }
    }

    fn parse(line: &str) -> Option<TrashEntry> {
        let mut f = line.split('\t');
        let kind = f.next()?;
        if kind != "v1" && kind != "r1" {
            return None;
        }
        let dev = f.next()?.parse().ok()?;
        let ino = f.next()?.parse().ok()?;
        let time = f.next()?.parse().ok()?;
        let path = PathBuf::from(OsStr::from_bytes(&unhex(f.next()?)?));
        let restore = if kind == "r1" {
            Some(OsStr::from_bytes(&unhex(f.next()?)?).to_os_string())
        } else {
            None
        };
        if f.next().is_some() {
            return None;
        }
        Some(TrashEntry {
            path,
            dev,
            ino,
            time,
            restore,
        })
    }

    /// Only an absolute path whose last part is an aside name is ever drained or moved back,
    /// and only to a plain name in the same folder.
    fn drainable(&self) -> bool {
        let aside = self.path.is_absolute()
            && self
                .path
                .file_name()
                .is_some_and(|n| n.as_bytes().starts_with(ASIDE_PREFIX.as_bytes()));
        let back_ok = self.restore.as_ref().is_none_or(|n| {
            let b = n.as_bytes();
            !b.is_empty() && b != b"." && b != b".." && !b.contains(&b'/')
        });
        aside && back_ok
    }
}

fn open_private(path: &Path, append: bool) -> io::Result<std::fs::File> {
    let mut o = OpenOptions::new();
    if append {
        o.append(true);
    } else {
        o.read(true).write(true);
    }
    o.create(true)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(path)
}

/// The trash lock of `state`, held while the list is read or written.
fn lock_list(state: &Path) -> io::Result<std::fs::File> {
    let f = open_private(&state.join(TRASH_LOCK), false)?;
    rustix::fs::flock(&f, FlockOperation::LockExclusive)?;
    Ok(f)
}

/// Adds `e` to the trash list of `state` and syncs it.
pub fn trash_append(state: &Path, e: &TrashEntry) -> io::Result<()> {
    let _lock = lock_list(state)?;
    let mut f = open_private(&state.join(TRASH_LIST), true)?;
    f.write_all(e.line().as_bytes())?;
    f.sync_data()
}

/// The entries of the trash list (unreadable lines are skipped).
pub fn trash_read(state: &Path) -> io::Result<Vec<TrashEntry>> {
    let _lock = lock_list(state)?;
    read_list(state)
}

fn read_list(state: &Path) -> io::Result<Vec<TrashEntry>> {
    let mut text = String::new();
    match OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(state.join(TRASH_LIST))
    {
        Ok(mut f) => {
            f.read_to_string(&mut text)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(text.lines().filter_map(TrashEntry::parse).collect())
}

/// Drops `gone` from the list (under the lock; entries added meanwhile stay).
fn drop_entries(state: &Path, gone: &[TrashEntry]) -> io::Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    let _lock = lock_list(state)?;
    let keep: String = read_list(state)?
        .into_iter()
        .filter(|e| !gone.contains(e))
        .map(|e| e.line())
        .collect();
    let tmp = state.join(format!("{TRASH_LIST}.tmp"));
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
            .open(&tmp)?;
        f.write_all(keep.as_bytes())?;
        f.sync_data()?;
    }
    std::fs::rename(&tmp, state.join(TRASH_LIST))
}

/// Drops the list entries of the aside folder `path` once it is gone (a drain that finished);
/// while it is still there nothing is dropped.
pub fn unlist(state: &Path, path: &Path) -> io::Result<()> {
    match rustix::fs::lstat(path) {
        Err(Errno::NOENT) => {}
        Ok(_) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let gone: Vec<TrashEntry> = trash_read(state)?
        .into_iter()
        .filter(|e| e.path == path)
        .collect();
    drop_entries(state, &gone)
}

/// What [`finish_pending`] did with one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// Drained or already gone: the entry was dropped.
    Finished(TrashEntry, Drained),
    /// The path now holds something else (or is not an aside name): dropped, nothing deleted.
    Mismatch(TrashEntry),
    /// Stopped or failed: the entry stays for the next pass.
    Left(TrashEntry, Drained),
    /// A folder swapped in during a move aside went back to its name: the entry was dropped.
    Restored(TrashEntry),
}

/// Finishes the removals a pass left (M10): every entry of the trash list whose path still is
/// the folder it recorded (dev/ino) is drained; entries whose path is gone or holds something
/// else are dropped without deleting anything. Ends at the first drain that stops.
pub fn finish_pending(state: &Path, pace: &mut dyn Pace) -> io::Result<Vec<Pending>> {
    let mut out = Vec::new();
    let mut gone = Vec::new();
    for e in trash_read(state)? {
        if !e.drainable() {
            gone.push(e.clone());
            out.push(Pending::Mismatch(e));
            continue;
        }
        match rustix::fs::lstat(&e.path) {
            Err(Errno::NOENT) => {
                gone.push(e.clone());
                out.push(Pending::Finished(e, Drained::Done { unlinked: 0 }));
                continue;
            }
            Ok(st) if st.st_dev == e.dev && st.st_ino == e.ino => {}
            Ok(_) => {
                gone.push(e.clone());
                out.push(Pending::Mismatch(e));
                continue;
            }
            Err(err) => {
                let why = Drained::Failed {
                    unlinked: 0,
                    why: err.to_string(),
                };
                out.push(Pending::Left(e, why));
                continue;
            }
        }
        if let Some(name) = &e.restore {
            match move_back(&e, name) {
                Ok(()) => {
                    gone.push(e.clone());
                    out.push(Pending::Restored(e));
                }
                Err(why) => out.push(Pending::Left(e, Drained::Failed { unlinked: 0, why })),
            }
            continue;
        }
        let d = drain(&e.path, e.dev, e.ino, pace);
        match d {
            Drained::Done { .. } => {
                gone.push(e.clone());
                out.push(Pending::Finished(e, d));
            }
            Drained::Stopped { .. } => {
                out.push(Pending::Left(e, d));
                break;
            }
            Drained::Failed { .. } => out.push(Pending::Left(e, d)),
        }
    }
    drop_entries(state, &gone)?;
    Ok(out)
}
