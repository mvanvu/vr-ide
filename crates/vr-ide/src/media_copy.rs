//! Private copies on this machine of videos that live on a server, for the cover and the
//! desktop's player (AC-10, SEC-MP-11, SEC-MP-12).
//!
//! `<base>/vr-ide/media-<random>/` holds `lock` and `video-<n>.<ext>`; the base is the runtime
//! folder, else the cache folder. The folder belongs to one [`Store`], which keeps an exclusive
//! lock on `lock` for as long as it lives: [`Store::sweep`] of any vr-ide removes the folders
//! whose lock is free, the leftovers of a killed run. A folder with anything in it that no store
//! makes is left as it is.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::fs::{AtFlags, CWD, Dir, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use vr_core::place::{At, LocalPath, PlaceId};
use vr_fs::Seen;

use crate::session::private_dir;

/// All copies of one store together.
pub const MAX_TOTAL: u64 = 256 << 20;

const APP_DIR: &str = "vr-ide";
const PREFIX: &str = "media-";
const LOCK: &str = "lock";
/// Folder names tried while sweeps of other vr-ide runs take the new folder.
const TRIES: usize = 16;
/// How long leaving vr-ide waits for the copies to go. The folder can be on a disk that hangs.
const EXIT_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum CopyError {
    /// The name has none of the video extensions.
    NotVideo,
    /// More bytes than all copies together may have.
    TooLarge,
    /// [`Store::remove_all`] ran: vr-ide is ending.
    Closed,
    /// The system's own error. It can hold a path of this machine: sanitize it for the screen.
    Io(io::Error),
}

/// The copies of this vr-ide. Every call may wait for the disk, so workers make them; the
/// folder is made with the first copy.
#[derive(Debug)]
pub struct Store {
    bases: Vec<PathBuf>,
    max: u64,
    /// [`EXIT_WAIT`], unless a test sets another.
    pub(crate) exit_wait: Duration,
    /// Not under the lock below: a worker can hold that one for as long as the disk hangs.
    closed: AtomicBool,
    folder: Arc<Mutex<Option<Folder>>>,
}

#[derive(Debug)]
struct Folder {
    parent: OwnedFd,
    name: String,
    path: LocalPath,
    dir: OwnedFd,
    _lock: OwnedFd,
    /// The least recently asked for first.
    copies: VecDeque<Kept>,
    next: u64,
}

#[derive(Debug)]
struct Kept {
    at: At,
    version: Seen,
    name: String,
    len: u64,
}

impl Default for Store {
    fn default() -> Self {
        Store::new()
    }
}

impl Store {
    /// A store in the user's runtime folder, else in the cache folder. Touches no disk.
    pub fn new() -> Store {
        Store::at(bases(|name| std::env::var_os(name)))
    }

    /// A store in the first of `bases` that can hold a private folder.
    pub fn at(bases: Vec<PathBuf>) -> Store {
        Store {
            bases,
            max: MAX_TOTAL,
            exit_wait: EXIT_WAIT,
            closed: AtomicBool::new(false),
            folder: Arc::default(),
        }
    }

    /// The copy of `version` of the server file `at`, made from `bytes` unless it is there.
    /// The least recently asked for copies make room for it, also when the disk is full; a player
    /// that has one open keeps reading it.
    pub fn copy(&self, at: &At, version: &Seen, bytes: &[u8]) -> Result<LocalPath, CopyError> {
        let name = at.file_name().map(Path::new);
        let ext = name.and_then(video_ext).ok_or(CopyError::NotVideo)?;
        let len = bytes.len() as u64;
        if len > self.max {
            return Err(CopyError::TooLarge);
        }
        let fill = |f: &mut File| f.write_all(bytes);
        let mut held = lock(&self.folder);
        if self.closed.load(Ordering::SeqCst) {
            return Err(CopyError::Closed);
        }
        if let Some(folder) = held.as_mut() {
            if let Some(path) = folder.find(at, version) {
                return Ok(path);
            }
            match folder.add(at, version, &ext, len, self.max, fill) {
                // A cleaner took the folder itself: a new one is made below.
                Err(e) if e.kind() == io::ErrorKind::NotFound => *held = None,
                done => return done.map_err(CopyError::Io),
            }
        }
        let folder = Folder::create(&self.bases).map_err(CopyError::Io)?;
        held.insert(folder)
            .add(at, version, &ext, len, self.max, fill)
            .map_err(CopyError::Io)
    }

    /// The copy of `version` of `at`, `None` once another copy took its room.
    pub fn get(&self, at: &At, version: &Seen) -> Option<LocalPath> {
        lock(&self.folder).as_mut()?.find(at, version)
    }

    /// Deletes every copy and the folder, and closes the store, so a late worker leaves nothing
    /// behind. For every path that ends the process without a drop. Waits a second at most: what
    /// a hung disk keeps longer is left to the sweep of the next start.
    pub fn remove_all(&self) {
        if let Some(done) = self.start_removal() {
            let _ = done.recv_timeout(self.exit_wait);
        }
    }

    /// Closes the store and empties it on a thread, which reports its end. `None` when that was
    /// asked for before, or when no thread can start.
    fn start_removal(&self) -> Option<Receiver<()>> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return None;
        }
        let folder = self.folder.clone();
        let (tx, done) = channel();
        std::thread::Builder::new()
            .name("vr-media-end".into())
            .spawn(move || {
                if let Some(f) = lock(&folder).take() {
                    remove(&f.parent, f.name.as_str(), &f.dir);
                }
                let _ = tx.send(());
            })
            .ok()?;
        Some(done)
    }

    /// Deletes the leftovers of killed runs in every base. For a worker, once at the start.
    pub fn sweep(&self) {
        for base in &self.bases {
            let Ok(parent) = own_folder(CWD, base.join(APP_DIR)) else {
                continue;
            };
            for name in names(&parent).unwrap_or_default() {
                if is_folder_name(&name) {
                    sweep_one(&parent, &name);
                }
            }
        }
    }
}

fn lock(folder: &Mutex<Option<Folder>>) -> MutexGuard<'_, Option<Folder>> {
    folder.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Store {
    fn drop(&mut self) {
        self.remove_all();
    }
}

impl Folder {
    fn create(bases: &[PathBuf]) -> io::Result<Folder> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no runtime or cache folder");
        for base in bases {
            match Folder::create_in(base) {
                Ok(folder) => return Ok(folder),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn create_in(base: &Path) -> io::Result<Folder> {
        let app_dir = base.join(APP_DIR);
        private_dir(&app_dir)?;
        let parent = own_folder(CWD, &app_dir)?;
        let mut last = Errno::EXIST;
        for _ in 0..TRIES {
            let mut raw = [0u8; 8];
            rustix::rand::getrandom(&mut raw, rustix::rand::GetRandomFlags::empty())?;
            let name = format!("{PREFIX}{:016x}", u64::from_ne_bytes(raw));
            match make(&parent, &name) {
                Ok((dir, lock)) => {
                    let path = At::new(PlaceId::LOCAL, app_dir.join(&name));
                    return Ok(Folder {
                        parent,
                        name,
                        path: path.local().expect("a path of this machine"),
                        dir,
                        _lock: lock,
                        copies: VecDeque::new(),
                        next: 1,
                    });
                }
                Err(e @ (Errno::EXIST | Errno::NOENT | Errno::WOULDBLOCK)) => last = e,
                Err(e) => return Err(e.into()),
            }
        }
        Err(last.into())
    }

    fn find(&mut self, at: &At, version: &Seen) -> Option<LocalPath> {
        let i = self
            .copies
            .iter()
            .position(|c| c.at == *at && c.version == *version)?;
        let kept = self.copies.remove(i)?;
        let whole =
            rustix::fs::statat(&self.dir, &kept.name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|st| {
                FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                    && st.st_size as u64 == kept.len
            });
        if !whole {
            let _ = rustix::fs::unlinkat(&self.dir, &kept.name, AtFlags::empty());
            return None;
        }
        let path = self.path.join(&kept.name);
        self.copies.push_back(kept);
        Some(path)
    }

    fn add(
        &mut self,
        at: &At,
        version: &Seen,
        ext: &str,
        len: u64,
        max: u64,
        fill: impl Fn(&mut File) -> io::Result<()>,
    ) -> io::Result<LocalPath> {
        while self.copies.iter().map(|c| c.len).sum::<u64>() + len > max && self.drop_oldest()? {}
        let name = loop {
            match self.write(ext, &fill) {
                Err(e) if is_full(&e) && self.drop_oldest()? => {}
                done => break done?,
            }
        };
        let path = self.path.join(&name);
        self.copies.push_back(Kept {
            at: at.clone(),
            version: version.clone(),
            name,
            len,
        });
        Ok(path)
    }

    /// Deletes the copy asked for the longest ago; `false` when there is none.
    fn drop_oldest(&mut self) -> io::Result<bool> {
        let Some(oldest) = self.copies.front() else {
            return Ok(false);
        };
        match rustix::fs::unlinkat(&self.dir, &oldest.name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        self.copies.pop_front();
        Ok(true)
    }

    /// A new private file filled by `fill`; its name. Nothing stays when `fill` fails.
    fn write(
        &mut self,
        ext: &str,
        fill: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<String> {
        let (name, mut file) = loop {
            let name = format!("video-{}.{ext}", self.next);
            self.next += 1;
            match new_file(&self.dir, &name) {
                Ok(fd) => break (name, File::from(fd)),
                Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        };
        if let Err(e) = fill(&mut file) {
            let _ = rustix::fs::unlinkat(&self.dir, &name, AtFlags::empty());
            return Err(e);
        }
        Ok(name)
    }
}

/// `$XDG_RUNTIME_DIR`, then `$XDG_CACHE_HOME` or `~/.cache`; only absolute paths count.
fn bases(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let cache =
        absolute("XDG_CACHE_HOME").or_else(|| absolute("HOME").map(|home| home.join(".cache")));
    absolute("XDG_RUNTIME_DIR")
        .into_iter()
        .chain(cache)
        .collect()
}

fn is_full(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

/// The extension when it is one of the video list, in lower case: the only part of the
/// server's name that a copy takes over.
fn video_ext(name: &Path) -> Option<String> {
    if vr_media::kind_of(name) != Some(vr_media::Kind::Video) {
        return None;
    }
    Some(name.extension()?.to_str()?.to_ascii_lowercase())
}

/// The new folder `name` and its held lock. `EXIST`, `NOENT` and `WOULDBLOCK` mean that the
/// name is taken, or that a sweep has the folder before its lock is held: use another name.
fn make(parent: &OwnedFd, name: &str) -> Result<(OwnedFd, OwnedFd), Errno> {
    rustix::fs::mkdirat(parent, name, Mode::RWXU)?;
    let dir = own_folder(parent, name)?;
    match new_file(&dir, LOCK).and_then(|lock| hold(&lock).map(|()| lock)) {
        Ok(lock) => Ok((dir, lock)),
        Err(e) => {
            remove(parent, name, &dir);
            Err(e)
        }
    }
}

/// Takes the lock of an open lock file without waiting. A sweep can lock and unlink the file
/// between its creation and this call, and the lock of an unlinked file protects nothing.
fn hold(lock: &OwnedFd) -> Result<(), Errno> {
    rustix::fs::flock(lock, FlockOperation::NonBlockingLockExclusive)?;
    if rustix::fs::fstat(lock)?.st_nlink == 0 {
        return Err(Errno::NOENT);
    }
    Ok(())
}

/// A file that did not exist, readable and writable by the user only.
fn new_file(dir: &OwnedFd, name: &str) -> Result<OwnedFd, Errno> {
    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(dir, name, flags, Mode::RUSR | Mode::WUSR)
}

/// Opens a real folder (never through a link at `name` itself) that the user owns.
fn own_folder(at: impl AsFd, name: impl rustix::path::Arg) -> Result<OwnedFd, Errno> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = rustix::fs::openat(at, name, flags, Mode::empty())?;
    if rustix::fs::fstat(&dir)?.st_uid != rustix::process::getuid().as_raw() {
        return Err(Errno::PERM);
    }
    Ok(dir)
}

/// Whether a store can have given a folder this name.
fn is_folder_name(name: &CStr) -> bool {
    let random = name.to_bytes().strip_prefix(PREFIX.as_bytes());
    random
        .is_some_and(|r| r.len() == 16 && r.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// Whether a store can have given a copy this name.
fn is_copy_name(name: &CStr) -> bool {
    let parts = name.to_str().ok().and_then(|n| {
        let (number, ext) = n.strip_prefix("video-")?.split_once('.')?;
        Some((number, ext, video_ext(Path::new(n))?))
    });
    parts.is_some_and(|(number, ext, video)| {
        ext == video && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Whether `dir` holds nothing but what a store makes: the empty lock file and copies.
fn only_ours(dir: &OwnedFd) -> bool {
    let ours = |name: &CString| {
        rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|st| {
            FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                && (is_copy_name(name) || (name.as_bytes() == LOCK.as_bytes() && st.st_size == 0))
        })
    };
    names(dir).is_ok_and(|all| all.iter().all(ours))
}

fn sweep_one(parent: &OwnedFd, name: &CStr) {
    let Ok(dir) = own_folder(parent, name) else {
        return;
    };
    let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    match rustix::fs::openat(&dir, LOCK, flags, Mode::empty()) {
        Ok(lock) if hold(&lock).is_ok() && only_ours(&dir) => remove(parent, name, &dir),
        // A run killed right after making its folder leaves it empty, and only an empty one can
        // go here. A run that is making it meanwhile misses it and uses another name.
        Err(Errno::NOENT) => {
            let _ = rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR);
        }
        _ => {}
    }
}

/// Deletes the copies in `dir`, the lock file and then `dir` itself, `name` in `parent`. Links
/// are not followed. Anything with another name stays, and `dir` with it.
fn remove(parent: &OwnedFd, name: impl rustix::path::Arg, dir: &OwnedFd) {
    let Ok(entries) = names(dir) else {
        return;
    };
    let mut left = false;
    for entry in entries.iter().filter(|n| is_copy_name(n)) {
        left |= rustix::fs::unlinkat(dir, entry, AtFlags::empty()).is_err();
    }
    // A sweep takes copies only from a folder with a lock file, so that one goes last.
    if left {
        return;
    }
    let _ = rustix::fs::unlinkat(dir, LOCK, AtFlags::empty());
    let _ = rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR);
}

/// Everything in `dir`, or an error: never a part of it.
fn names(dir: &OwnedFd) -> Result<Vec<CString>, Errno> {
    let mut all = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
            all.push(entry.file_name().to_owned());
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn server(path: &str) -> At {
        At::new(PlaceId(3), path)
    }

    fn v(n: u8) -> Seen {
        Seen::remote(vec![n])
    }

    /// Waits for its removal however slow the machine is.
    fn store(base: &Path) -> Store {
        let mut store = Store::at(vec![base.to_path_buf()]);
        assert_eq!(store.exit_wait, Duration::from_secs(1));
        store.exit_wait = Duration::MAX;
        store
    }

    /// What is in `<base>/vr-ide`, sorted.
    fn folders(base: &Path) -> Vec<PathBuf> {
        let Ok(dir) = fs::read_dir(base.join(APP_DIR)) else {
            return Vec::new();
        };
        let mut all: Vec<PathBuf> = dir.map(|e| e.unwrap().path()).collect();
        all.sort();
        all
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_copy_is_private_whatever_the_umask_and_named_by_the_store() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        let made = std::thread::scope(|s| {
            s.spawn(|| {
                // The umask belongs to the process: this gives the thread one of its own.
                // SAFETY: only the umask and the working folder are split off.
                let split =
                    unsafe { rustix::thread::unshare_unsafe(rustix::thread::UnshareFlags::FS) };
                if let Err(e) = split {
                    eprintln!("skipped: unshare(CLONE_FS) refused: {e}");
                    return None;
                }
                rustix::process::umask(Mode::empty());
                let copy = store.copy(&server("/srv/$(id) ../\u{202e}x.MP4"), &v(1), b"bytes");
                Some(copy.unwrap())
            })
            .join()
            .unwrap()
        });
        let Some(path) = made else {
            return;
        };
        let path = path.as_path();
        assert_eq!(fs::read(path).unwrap(), b"bytes");
        assert_eq!(path.file_name().unwrap(), "video-1.mp4");
        let folder = path.parent().unwrap();
        assert_eq!(folders(base.path()), [folder]);
        assert_eq!(mode(path), 0o600);
        assert_eq!(mode(&folder.join(LOCK)), 0o600);
        assert_eq!(mode(folder), 0o700);
        assert_eq!(mode(folder.parent().unwrap()), 0o700);
    }

    #[test]
    fn one_copy_per_place_path_and_version() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        let at = server("/srv/a.mkv");
        assert!(store.get(&at, &v(1)).is_none());
        let first = store.copy(&at, &v(1), b"one").unwrap();
        assert_eq!(store.copy(&at, &v(1), b"one").unwrap(), first);
        assert_eq!(store.get(&at, &v(1)), Some(first.clone()));
        let others = [
            store.copy(&at, &v(2), b"two").unwrap(),
            store.copy(&server("/srv/b.mkv"), &v(1), b"one").unwrap(),
            store
                .copy(&At::new(PlaceId(4), "/srv/a.mkv"), &v(1), b"one")
                .unwrap(),
        ];
        for other in &others {
            assert_ne!(*other, first);
        }
        assert_eq!(fs::read(&first).unwrap(), b"one");
        assert_eq!(fs::read(&others[0]).unwrap(), b"two");

        // Cut by someone else: never handed out, made from the bytes instead.
        fs::write(&first, b"o").unwrap();
        assert_eq!(store.get(&at, &v(1)), None);
        let again = store.copy(&at, &v(1), b"one").unwrap();
        assert_eq!(fs::read(&again).unwrap(), b"one");
    }

    #[test]
    fn the_oldest_copies_go_first_and_a_reader_keeps_its_file() {
        let base = tempfile::tempdir().unwrap();
        let mut store = store(base.path());
        assert_eq!(store.max, 256 << 20);
        store.max = 10;
        let copy = |n: u8, bytes: &[u8]| store.copy(&server("/srv/a.avi"), &v(n), bytes);
        let first = copy(1, b"1111").unwrap();
        let second = copy(2, b"2222").unwrap();
        let mut player = File::open(&first).unwrap();
        let third = copy(3, b"3333").unwrap();
        assert!(!first.as_path().exists());
        assert!(second.as_path().exists() && third.as_path().exists());
        let mut read = Vec::new();
        player.read_to_end(&mut read).unwrap();
        assert_eq!(read, b"1111");

        // Asking for a copy makes it the newest.
        assert_eq!(copy(2, b"2222").unwrap(), second);
        copy(4, b"4444").unwrap();
        assert!(second.as_path().exists() && !third.as_path().exists());

        assert!(matches!(copy(5, &[5; 11]), Err(CopyError::TooLarge)));
        assert!(second.as_path().exists());
        let whole = copy(6, &[6; 10]).unwrap();
        assert!(!second.as_path().exists());
        assert_eq!(fs::read(&whole).unwrap(), [6; 10]);
    }

    #[test]
    fn a_failed_write_leaves_no_file() {
        let base = tempfile::tempdir().unwrap();
        let mut folder = Folder::create(&[base.path().to_path_buf()]).unwrap();
        let r = folder.write("mp4", |f| {
            f.write_all(b"half")?;
            Err(io::Error::from(io::ErrorKind::StorageFull))
        });
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert_eq!(names(&folder.dir).unwrap(), [c"lock".to_owned()]);
    }

    #[test]
    fn a_full_disk_costs_the_oldest_copies_before_the_new_one_fails() {
        for full in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
            let base = tempfile::tempdir().unwrap();
            let mut folder = Folder::create(&[base.path().to_path_buf()]).unwrap();
            let mut add = |n: u8, room: &dyn Fn() -> bool| {
                folder.add(&server("/a.mp4"), &v(n), "mp4", 3, 100, |f| {
                    f.write_all(b"one")?;
                    if room() { Ok(()) } else { Err(full.into()) }
                })
            };
            let [first, second, third] = [1, 2, 3].map(|n| add(n, &|| true).unwrap());
            let new = add(4, &|| !second.as_path().exists()).unwrap();
            assert!(!first.as_path().exists() && !second.as_path().exists());
            assert!(third.as_path().exists() && new.as_path().exists());

            // Never enough room: the error comes back once no copy is left.
            assert_eq!(add(5, &|| false).unwrap_err().kind(), full);
            assert_eq!(names(&folder.dir).unwrap(), [c"lock".to_owned()]);
        }
    }

    #[test]
    fn another_write_error_costs_no_copy() {
        let base = tempfile::tempdir().unwrap();
        let mut folder = Folder::create(&[base.path().to_path_buf()]).unwrap();
        let at = server("/a.mp4");
        let old = folder.add(&at, &v(1), "mp4", 3, 100, |f| f.write_all(b"one"));
        let failed = |_: &mut File| Err(io::ErrorKind::PermissionDenied.into());
        let r = folder.add(&at, &v(2), "mp4", 3, 100, failed);
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(old.unwrap().as_path().exists());
    }

    #[test]
    fn a_link_at_the_file_name_is_not_followed() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        let first = store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        let folder = first.as_path().parent().unwrap();
        let target = base.path().join("target");
        fs::write(&target, "mine").unwrap();
        symlink(&target, folder.join("video-2.mp4")).unwrap();
        symlink(base.path().join("new"), folder.join("video-3.mp4")).unwrap();
        let next = store.copy(&server("/b.mp4"), &v(1), b"two").unwrap();
        assert_eq!(next.as_path(), folder.join("video-4.mp4"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
        assert!(!base.path().join("new").exists());

        // A link in a copy's place, to a file of the same size, is not handed out either.
        fs::remove_file(&first).unwrap();
        fs::write(&target, "two").unwrap();
        symlink(&target, &first).unwrap();
        assert_eq!(store.get(&server("/a.mp4"), &v(1)), None);
        store.remove_all();
        assert_eq!(fs::read_to_string(&target).unwrap(), "two");
        assert_eq!(folders(base.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_link_at_the_parent_folder_moves_to_the_next_base() {
        let base = tempfile::tempdir().unwrap();
        let (runtime, cache) = (base.path().join("run"), base.path().join("cache"));
        let elsewhere = base.path().join("elsewhere");
        fs::create_dir(&runtime).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, runtime.join(APP_DIR)).unwrap();
        let store = Store::at(vec![runtime.clone(), cache.clone()]);
        let path = store.copy(&server("/a.mov"), &v(1), b"one").unwrap();
        assert!(path.as_path().starts_with(cache.join(APP_DIR)));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

        let nowhere = Store::at(vec![runtime]);
        let r = nowhere.copy(&server("/a.mov"), &v(1), b"one");
        assert!(matches!(r, Err(CopyError::Io(_))), "{r:?}");
        let r = Store::at(Vec::new()).copy(&server("/a.mov"), &v(1), b"one");
        assert!(matches!(r, Err(CopyError::Io(_))), "{r:?}");
    }

    #[test]
    fn a_taken_media_folder_name_is_not_used() {
        let base = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        symlink(elsewhere.path(), base.path().join("media-link")).unwrap();
        fs::create_dir(base.path().join("media-dir")).unwrap();
        let parent = own_folder(CWD, base.path()).unwrap();
        for name in ["media-link", "media-dir"] {
            assert_eq!(make(&parent, name).unwrap_err(), Errno::EXIST, "{name}");
        }
        assert!(own_folder(&parent, "media-link").is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    /// Each point at which a sweep can take a folder whose store does not hold the lock yet.
    #[test]
    fn a_folder_taken_by_a_sweep_is_not_claimed() {
        let base = tempfile::tempdir().unwrap();
        let parent = own_folder(CWD, base.path()).unwrap();
        fs::create_dir(base.path().join("media-a")).unwrap();
        let dir = own_folder(&parent, "media-a").unwrap();
        let lock = new_file(&dir, LOCK).unwrap();
        assert_eq!(new_file(&dir, LOCK).unwrap_err(), Errno::EXIST);
        let sweeper = File::open(base.path().join("media-a/lock")).unwrap();
        sweeper.lock().unwrap();
        assert_eq!(hold(&lock), Err(Errno::WOULDBLOCK));
        remove(&parent, "media-a", &dir);
        // A child that another test forks right now shares the open file until its exec, so
        // closing it alone does not free the lock.
        sweeper.unlock().unwrap();
        assert_eq!(hold(&lock), Err(Errno::NOENT));
        assert_eq!(new_file(&dir, LOCK).unwrap_err(), Errno::NOENT);

        fs::create_dir(base.path().join("media-c")).unwrap();
        let dir = own_folder(&parent, "media-c").unwrap();
        sweep_one(&parent, c"media-c");
        assert_eq!(new_file(&dir, LOCK).unwrap_err(), Errno::NOENT);

        let _held = make(&parent, "media-b").unwrap();
        sweep_one(&parent, c"media-b");
        assert!(base.path().join("media-b/lock").exists());
    }

    #[test]
    fn sweep_removes_only_own_folders_whose_lock_is_free() {
        let base = tempfile::tempdir().unwrap();
        let (runtime, cache) = (base.path().join("run"), base.path().join("cache"));
        let bases = vec![runtime.clone(), cache.clone()];
        let other_ide = Store::at(bases.clone());
        let live = other_ide.copy(&server("/a.mp4"), &v(1), b"live").unwrap();
        let app_dir = runtime.join(APP_DIR);

        let crashed = app_dir.join("media-00000000000000c1");
        fs::create_dir(&crashed).unwrap();
        fs::write(crashed.join(LOCK), "").unwrap();
        fs::write(crashed.join("video-1.mp4"), "left").unwrap();
        fs::write(crashed.join("video-12.webm"), "left").unwrap();
        let mut player = File::open(crashed.join("video-1.mp4")).unwrap();
        // Killed before the lock file was made, and after the copies were removed.
        fs::create_dir(app_dir.join("media-00000000000000c2")).unwrap();
        let emptied = cache.join(APP_DIR).join("media-fedcba9876543210");
        fs::create_dir_all(&emptied).unwrap();
        fs::write(emptied.join(LOCK), "").unwrap();

        let outside = base.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(LOCK), "").unwrap();
        fs::write(outside.join("video-1.mp4"), "mine").unwrap();
        let link = app_dir.join("media-00000000000000d1");
        let file = app_dir.join("media-00000000000000d2");
        symlink(&outside, &link).unwrap();
        fs::write(&file, "").unwrap();

        Store::at(bases).sweep();

        let mut kept = vec![live.as_path().parent().unwrap().to_path_buf(), link, file];
        kept.sort();
        assert_eq!(folders(&runtime), kept);
        assert_eq!(folders(&cache), Vec::<PathBuf>::new());
        assert_eq!(fs::read(&live).unwrap(), b"live");
        assert_eq!(fs::read(outside.join("video-1.mp4")).unwrap(), b"mine");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 2);
        let mut read = String::new();
        player.read_to_string(&mut read).unwrap();
        assert_eq!(read, "left");
    }

    /// The path, change time and content (a link: its target) of everything under `dir`.
    fn tree(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
        let mut all = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let content = if meta.is_dir() {
                all.extend(tree(&path));
                Vec::new()
            } else if meta.is_symlink() {
                fs::read_link(&path).unwrap().into_os_string().into_vec()
            } else {
                fs::read(&path).unwrap()
            };
            all.push((path, meta.modified().unwrap(), content));
        }
        all.sort();
        all
    }

    #[test]
    fn a_sweep_leaves_a_folder_that_no_store_made_as_it_is() {
        let base = tempfile::tempdir().unwrap();
        let app_dir = base.path().join(APP_DIR);
        // Each entry with its content; `/` at the end: a folder, `@`: a link to the content.
        let folders: [(&str, &[(&str, &str)]); 18] = [
            ("media-backup", &[("notes.txt", "mine")]),
            ("media-backup2", &[(LOCK, ""), ("video-1.mp4", "mine")]),
            ("media-", &[]),
            ("media-0123456789abcde", &[]),
            ("media-0123456789abcdef0", &[]),
            ("media-0123456789ABCDEF", &[]),
            ("media-0123456789abcdeg", &[]),
            ("other", &[(LOCK, "")]),
            (
                "media-0123456789abcdef",
                &[(LOCK, ""), ("video-1.mp4", "a"), ("notes.txt", "mine")],
            ),
            ("media-0000000000000001", &[("video-1.mp4", "no lock")]),
            ("media-0000000000000002", &[(LOCK, "4711\n")]),
            (
                "media-0000000000000003",
                &[(LOCK, ""), ("video-1.mp4/", "")],
            ),
            (
                "media-0000000000000004",
                &[(LOCK, ""), ("video-1.mp4@", "/etc/hostname")],
            ),
            ("media-0000000000000005", &[("lock@", "video-1.mp4")]),
            ("media-0000000000000006", &[(LOCK, ""), ("video-.mp4", "a")]),
            (
                "media-0000000000000007",
                &[(LOCK, ""), ("video-1x.mp4", "a")],
            ),
            (
                "media-0000000000000008",
                &[(LOCK, ""), ("video-1.MP4", "a")],
            ),
            (
                "media-0000000000000009",
                &[(LOCK, ""), ("video-1.part.mp4", "a"), ("video-2.sh", "a")],
            ),
        ];
        for (folder, entries) in folders {
            let dir = app_dir.join(folder);
            fs::create_dir_all(&dir).unwrap();
            for (name, content) in entries {
                if let Some(name) = name.strip_suffix('/') {
                    fs::create_dir(dir.join(name)).unwrap();
                } else if let Some(name) = name.strip_suffix('@') {
                    symlink(content, dir.join(name)).unwrap();
                } else {
                    fs::write(dir.join(name), content).unwrap();
                }
            }
        }
        let before = tree(&app_dir);
        store(base.path()).sweep();
        assert_eq!(tree(&app_dir), before);
    }

    #[test]
    fn a_foreign_file_in_the_stores_own_folder_stays() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        let copy = store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        let folder = copy.as_path().parent().unwrap();
        fs::write(folder.join("notes.txt"), "mine").unwrap();
        store.remove_all();
        let dir = own_folder(CWD, folder).unwrap();
        assert_eq!(names(&dir).unwrap(), [c"notes.txt".to_owned()]);
        assert_eq!(fs::read(folder.join("notes.txt")).unwrap(), b"mine");
    }

    #[test]
    fn remove_all_empties_and_closes_the_store() {
        let base = tempfile::tempdir().unwrap();
        for copies in [0, 1] {
            let store = store(base.path());
            if copies == 1 {
                store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
            }
            assert_eq!(folders(base.path()).len(), copies);
            store.remove_all();
            assert_eq!(folders(base.path()), Vec::<PathBuf>::new());
            let r = store.copy(&server("/a.mp4"), &v(1), b"late");
            assert!(matches!(r, Err(CopyError::Closed)), "{r:?}");
            assert_eq!(store.get(&server("/a.mp4"), &v(1)), None);
            store.remove_all();
            assert_eq!(folders(base.path()), Vec::<PathBuf>::new());
        }
    }

    /// The held lock is a worker whose write never returns: a wait without a limit hangs here.
    #[test]
    fn leaving_does_not_wait_for_a_disk_that_hangs() {
        let base = tempfile::tempdir().unwrap();
        let mut store = store(base.path());
        store.exit_wait = Duration::from_millis(1);
        let copy = store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        let folder = store.folder.clone();
        let hung = lock(&folder);
        store.remove_all();
        assert!(copy.as_path().exists());
        // The first call had the whole wait: neither a second one nor the drop adds to it.
        store.exit_wait = Duration::MAX;
        store.remove_all();
        drop(store);
        drop(hung);
    }

    #[test]
    fn a_removal_that_had_to_wait_still_takes_a_late_copy() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        let mut writing = lock(&store.folder);
        let done = store.start_removal().unwrap();
        let folder = writing.as_mut().unwrap();
        let late = folder.add(&server("/b.mp4"), &v(1), "mp4", 3, 100, |f| {
            f.write_all(b"two")
        });
        assert!(late.unwrap().as_path().exists());
        drop(writing);
        done.recv().unwrap();
        assert_eq!(folders(base.path()), Vec::<PathBuf>::new());
        let r = store.copy(&server("/a.mp4"), &v(1), b"one");
        assert!(matches!(r, Err(CopyError::Closed)), "{r:?}");
    }

    #[test]
    fn dropping_the_store_removes_its_folder() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        store.copy(&server("/a.webm"), &v(1), b"one").unwrap();
        assert_eq!(folders(base.path()).len(), 1);
        drop(store);
        assert_eq!(folders(base.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_store_folder_removed_by_hand_is_made_again() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        let first = store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        fs::remove_dir_all(base.path().join(APP_DIR)).unwrap();
        // Another file, so the loss is met by the write and not by the lookup.
        let other = store.copy(&server("/b.mp4"), &v(1), b"two").unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"two");
        assert_eq!(store.get(&server("/a.mp4"), &v(1)), None);
        let again = store.copy(&server("/a.mp4"), &v(1), b"one").unwrap();
        assert_ne!(again, first);
        assert_eq!(fs::read(&again).unwrap(), b"one");
    }

    #[test]
    fn a_name_without_a_video_extension_makes_nothing() {
        let base = tempfile::tempdir().unwrap();
        let store = store(base.path());
        for path in ["/a.sh", "/a", "/a.mp4.desktop", "/"] {
            let r = store.copy(&server(path), &v(1), b"one");
            assert!(matches!(r, Err(CopyError::NotVideo)), "{path}: {r:?}");
        }
        assert!(!base.path().join(APP_DIR).exists());
    }

    #[test]
    fn the_bases_are_the_runtime_then_the_cache_folder() {
        let of = |vars: &[(&str, &str)]| {
            bases(|name| {
                let var = vars.iter().find(|(k, _)| *k == name);
                var.map(|(_, value)| OsString::from(value))
            })
        };
        let all = [
            ("XDG_RUNTIME_DIR", "/run/u"),
            ("XDG_CACHE_HOME", "/c"),
            ("HOME", "/h"),
        ];
        assert_eq!(of(&all), [Path::new("/run/u"), Path::new("/c")]);
        assert_eq!(of(&all[2..]), [Path::new("/h/.cache")]);
        let relative = [("XDG_RUNTIME_DIR", "run"), ("XDG_CACHE_HOME", ""), all[2]];
        assert_eq!(of(&relative), [Path::new("/h/.cache")]);
        assert_eq!(of(&[]), Vec::<PathBuf>::new());
    }
}
