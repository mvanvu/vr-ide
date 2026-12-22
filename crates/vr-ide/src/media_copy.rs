//! Private copies on this machine of videos that live on a server, for the cover and the
//! desktop's player (AC-10, SEC-MP-11, SEC-MP-12).
//!
//! `<base>/vr-ide/media-<random>/` holds `lock` and `video-<n>.<ext>`; the base is the runtime
//! folder, else the cache folder. The folder belongs to one [`Store`], which keeps an exclusive
//! lock on `lock` for as long as it lives: [`Store::sweep`] of any vr-ide removes the folders
//! whose lock is free, the leftovers of a killed run.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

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
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    folder: Option<Folder>,
    closed: bool,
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
            state: Mutex::default(),
        }
    }

    /// The copy of `version` of the server file `at`, made from `bytes` unless it is there.
    /// The least recently asked for copies make room for it; a player that has one open keeps
    /// reading it.
    pub fn copy(&self, at: &At, version: &Seen, bytes: &[u8]) -> Result<LocalPath, CopyError> {
        let ext = video_ext(at).ok_or(CopyError::NotVideo)?;
        if bytes.len() as u64 > self.max {
            return Err(CopyError::TooLarge);
        }
        let mut state = self.state();
        if state.closed {
            return Err(CopyError::Closed);
        }
        if let Some(folder) = &mut state.folder {
            if let Some(path) = folder.find(at, version) {
                return Ok(path);
            }
            match folder.add(at, version, &ext, bytes, self.max) {
                // A cleaner took the folder itself: a new one is made below.
                Err(e) if e.kind() == io::ErrorKind::NotFound => state.folder = None,
                done => return done.map_err(CopyError::Io),
            }
        }
        let folder = Folder::create(&self.bases).map_err(CopyError::Io)?;
        state
            .folder
            .insert(folder)
            .add(at, version, &ext, bytes, self.max)
            .map_err(CopyError::Io)
    }

    /// The copy of `version` of `at`, `None` once another copy took its room.
    pub fn get(&self, at: &At, version: &Seen) -> Option<LocalPath> {
        self.state().folder.as_mut()?.find(at, version)
    }

    /// Deletes every copy and the folder, and closes the store, so a late worker leaves nothing
    /// behind. For every path that ends the process without a drop.
    pub fn remove_all(&self) {
        let mut state = self.state();
        state.closed = true;
        if let Some(f) = state.folder.take() {
            remove(&f.parent, f.name.as_str(), &f.dir);
        }
    }

    /// Deletes the leftovers of killed runs in every base. For a worker, once at the start.
    pub fn sweep(&self) {
        for base in &self.bases {
            let Ok(parent) = own_folder(CWD, base.join(APP_DIR)) else {
                continue;
            };
            for name in names(&parent) {
                if name.as_bytes().starts_with(PREFIX.as_bytes()) {
                    sweep_one(&parent, &name);
                }
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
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
        bytes: &[u8],
        max: u64,
    ) -> io::Result<LocalPath> {
        let len = bytes.len() as u64;
        while self.copies.iter().map(|c| c.len).sum::<u64>() + len > max {
            let Some(oldest) = self.copies.front() else {
                break;
            };
            match rustix::fs::unlinkat(&self.dir, &oldest.name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
            self.copies.pop_front();
        }
        let name = self.write(ext, |f| f.write_all(bytes))?;
        let path = self.path.join(&name);
        self.copies.push_back(Kept {
            at: at.clone(),
            version: version.clone(),
            name,
            len,
        });
        Ok(path)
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

/// The extension when it is one of the video list, in lower case: the only part of the
/// server's name that a copy takes over.
fn video_ext(at: &At) -> Option<String> {
    let name = Path::new(at.file_name()?);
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

fn sweep_one(parent: &OwnedFd, name: &CStr) {
    let Ok(dir) = own_folder(parent, name) else {
        return;
    };
    // CREATE: a run killed right after making its folder leaves no lock file. A run that is
    // making its folder meanwhile finds this file or its lock taken and uses another name.
    let flags =
        OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let Ok(lock) = rustix::fs::openat(&dir, LOCK, flags, Mode::RUSR | Mode::WUSR) else {
        return;
    };
    if hold(&lock).is_ok() {
        remove(parent, name, &dir);
    }
}

/// Empties `dir` and deletes it from `parent` under `name`. Links in it are deleted, not
/// followed; a folder in it (never made here) stays and keeps `dir`.
fn remove(parent: &OwnedFd, name: impl rustix::path::Arg, dir: &OwnedFd) {
    for entry in names(dir) {
        let _ = rustix::fs::unlinkat(dir, &entry, AtFlags::empty());
    }
    let _ = rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR);
}

fn names(dir: &OwnedFd) -> Vec<CString> {
    let Ok(entries) = Dir::read_from(dir) else {
        return Vec::new();
    };
    entries
        .map_while(Result::ok)
        .map(|e| e.file_name().to_owned())
        .filter(|n| !matches!(n.as_bytes(), b"." | b".."))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn server(path: &str) -> At {
        At::new(PlaceId(3), path)
    }

    fn v(n: u8) -> Seen {
        Seen::remote(vec![n])
    }

    fn store(base: &Path) -> Store {
        Store::at(vec![base.to_path_buf()])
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
        assert_eq!(names(&folder.dir), [c"lock".to_owned()]);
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
        drop(sweeper);
        assert_eq!(hold(&lock), Err(Errno::NOENT));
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

        let crashed = app_dir.join("media-crashed");
        fs::create_dir(&crashed).unwrap();
        fs::write(crashed.join(LOCK), "").unwrap();
        fs::write(crashed.join("video-1.mp4"), "left").unwrap();
        let mut player = File::open(crashed.join("video-1.mp4")).unwrap();
        let outside = base.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("video-1.mp4"), "mine").unwrap();
        symlink(outside.join("video-1.mp4"), crashed.join("video-2.mp4")).unwrap();
        fs::create_dir(app_dir.join("media-nolock")).unwrap();
        fs::create_dir_all(cache.join(APP_DIR).join("media-old")).unwrap();

        symlink(&outside, app_dir.join("media-link")).unwrap();
        fs::write(app_dir.join("media-file"), "").unwrap();
        fs::create_dir(app_dir.join("other")).unwrap();

        Store::at(bases).sweep();

        let mut kept = vec![
            live.as_path().parent().unwrap().to_path_buf(),
            app_dir.join("media-file"),
            app_dir.join("media-link"),
            app_dir.join("other"),
        ];
        kept.sort();
        assert_eq!(folders(&runtime), kept);
        assert_eq!(folders(&cache), Vec::<PathBuf>::new());
        assert_eq!(fs::read(&live).unwrap(), b"live");
        assert_eq!(
            fs::read_to_string(outside.join("video-1.mp4")).unwrap(),
            "mine"
        );
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        let mut read = String::new();
        player.read_to_string(&mut read).unwrap();
        assert_eq!(read, "left");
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
