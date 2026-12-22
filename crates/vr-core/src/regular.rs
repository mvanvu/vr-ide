//! Opening a file that is only read, where the path may name anything (a FIFO, a device).

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use rustix::fs::OFlags;
use rustix::io::Errno;

/// Opens `path` for reading, links followed. Anything but a regular file (folder, FIFO,
/// socket, device) is refused with `InvalidInput`, and the call never waits for a FIFO's writer.
pub fn open_regular(path: &Path) -> io::Result<File> {
    open_checked(path, &fs::metadata(path)?, OFlags::empty())
}

/// Like [`open_regular`], but a link at `path` itself is refused with `InvalidInput` too.
pub(crate) fn open_regular_no_follow(path: &Path) -> io::Result<File> {
    let link = || io::Error::new(io::ErrorKind::InvalidInput, "a link is not followed");
    let named = fs::symlink_metadata(path)?;
    if named.is_symlink() {
        return Err(link());
    }
    open_checked(path, &named, OFlags::NOFOLLOW).map_err(|e| {
        // The path became a link after the stat.
        if e.raw_os_error() == Some(Errno::LOOP.raw_os_error()) {
            link()
        } else {
            e
        }
    })
}

/// `named` is what `path` named before the open.
fn open_checked(path: &Path, named: &Metadata, extra: OFlags) -> io::Result<File> {
    // Before the open, because opening a device can act on it. The opened file decides: the
    // path may name something else by then.
    if !named.is_file() {
        return Err(not_regular());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NONBLOCK | OFlags::CLOEXEC | extra).bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

fn not_regular() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Duration;

    use rustix::fs::{CWD, FileType, Mode, mknodat};

    /// `open_regular` on a thread of its own, so an open that waits fails the test.
    fn open(path: PathBuf) -> io::Result<File> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(open_regular(&path));
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("open_regular waited")
    }

    fn node(path: &Path, kind: FileType) {
        mknodat(CWD, path, kind, Mode::from_raw_mode(0o600), 0).unwrap();
    }

    #[test]
    fn open_regular_reads_a_file_and_a_link_to_one() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        fs::write(&p, b"\x89PNG").unwrap();
        symlink("a.png", dir.path().join("link.png")).unwrap();
        for name in ["a.png", "link.png"] {
            let mut bytes = Vec::new();
            let mut file = open(dir.path().join(name)).unwrap();
            file.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"\x89PNG", "{name}");
        }
    }

    #[test]
    fn open_regular_refuses_everything_else_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir(at("folder.png")).unwrap();
        node(&at("pipe.png"), FileType::Fifo);
        node(&at("sock.png"), FileType::Socket);
        symlink("pipe.png", at("to-pipe.png")).unwrap();
        symlink("/dev/zero", at("to-zero.png")).unwrap();
        for name in [
            "folder.png",
            "pipe.png",
            "sock.png",
            "to-pipe.png",
            "to-zero.png",
        ] {
            let r = open(at(name));
            assert!(
                matches!(&r, Err(e) if e.kind() == io::ErrorKind::InvalidInput),
                "{name}: {r:?}"
            );
        }
    }

    #[test]
    fn open_regular_no_follow_opens_a_file_and_refuses_every_link() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("a.txt"), "a").unwrap();
        fs::create_dir(at("folder")).unwrap();
        symlink("a.txt", at("to-file")).unwrap();
        symlink("gone", at("dangling")).unwrap();
        symlink("/dev/zero", at("to-zero")).unwrap();
        open_regular_no_follow(&at("a.txt")).unwrap();
        for name in ["to-file", "dangling", "to-zero", "folder"] {
            let r = open_regular_no_follow(&at(name));
            assert!(
                matches!(&r, Err(e) if e.kind() == io::ErrorKind::InvalidInput),
                "{name}: {r:?}"
            );
        }
        let r = open_regular_no_follow(&at("gone"));
        assert!(
            matches!(&r, Err(e) if e.kind() == io::ErrorKind::NotFound),
            "{r:?}"
        );
    }

    #[test]
    fn open_regular_of_an_absent_file_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        symlink("gone.png", dir.path().join("dangling.png")).unwrap();
        for name in ["gone.png", "dangling.png"] {
            let r = open(dir.path().join(name));
            assert!(
                matches!(&r, Err(e) if e.kind() == io::ErrorKind::NotFound),
                "{name}: {r:?}"
            );
        }
    }
}
