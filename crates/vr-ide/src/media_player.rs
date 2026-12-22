//! Opening a video in the desktop's own player (AC-6, SEC-MP-9, SEC-MP-10). For a server's
//! video the file is its private copy ([`crate::media_copy`]), never the server's path.

use std::fmt::Write as _;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};
use std::time::{Duration, Instant};

use vr_core::place::LocalPath;

use crate::links::Opener;

/// The pause between two launches.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum LaunchError {
    /// Not a regular file, or its content is no video container.
    NotVideo,
    /// The system opener is not installed.
    NoOpener,
    /// The file could not be read (`NotFound`: it is gone) or the opener did not start.
    Failed(io::Error),
}

/// Checks that `file` holds a video and starts the system opener on it. May wait for the disk.
/// The opener ends on its own: its exit status, when it is not zero, can come from the player.
#[cfg(not(test))]
pub fn launch(file: &LocalPath) -> Result<Opener, LaunchError> {
    launch_with(crate::links::opener().as_deref(), file)
}

#[cfg(test)]
thread_local! {
    static LAUNCHED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Tests never start a player: the URL that passed the checks is kept here.
#[cfg(test)]
pub fn launch(file: &LocalPath) -> Result<Opener, LaunchError> {
    let url = checked_url(file.as_path())?;
    LAUNCHED.with(|l| l.borrow_mut().push(url));
    Ok(std::thread::spawn(|| None))
}

/// The URLs launched on this thread since the last call (tests).
#[cfg(test)]
pub(crate) fn take_launched() -> Vec<String> {
    LAUNCHED.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn launch_with(opener: Option<&Path>, file: &LocalPath) -> Result<Opener, LaunchError> {
    let url = checked_url(file.as_path())?;
    let opener = opener.ok_or(LaunchError::NoOpener)?;
    crate::links::spawn_opener(opener, url.as_ref()).map_err(LaunchError::Failed)
}

fn checked_url(path: &Path) -> Result<String, LaunchError> {
    let url = file_url(path)
        .ok_or_else(|| LaunchError::Failed(io::Error::from(io::ErrorKind::InvalidInput)))?;
    let mut file = vr_core::open_regular(path).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidInput => LaunchError::NotVideo,
        _ => LaunchError::Failed(e),
    })?;
    let mut head = [0; 12];
    match file.read_exact(&mut head) {
        Ok(()) if is_video(&head) => Ok(url),
        Ok(()) => Err(LaunchError::NotVideo),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(LaunchError::NotVideo),
        Err(e) => Err(LaunchError::Failed(e)),
    }
}

/// The start of an MP4 / QuickTime, Matroska / WebM or AVI file. Players act on playlists
/// whatever the file's name, so the name alone proves nothing.
fn is_video(head: &[u8; 12]) -> bool {
    matches!(
        &head[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"pnot"
    ) || head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
        || (head.starts_with(b"RIFF") && head.ends_with(b"AVI "))
}

/// The `file://` URL of an absolute path without `..`: a program that resolves `..` in a URL
/// ignores links, so it could open another file than the one checked.
fn file_url(path: &Path) -> Option<String> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let mut url = String::from("file://");
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        url.push('/');
        for &b in name.as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    url.push(char::from(b));
                }
                _ => {
                    let _ = write!(url, "%{b:02X}");
                }
            }
        }
    }
    Some(url)
}

/// Lets a launch through when none was asked for during the pause before it: a held Enter reaches
/// a terminal as many presses, and must not start one player per pause.
#[derive(Debug, Default)]
pub struct Limiter {
    last: Option<Instant>,
}

impl Limiter {
    /// Whether a launch asked for at `now` may start.
    pub fn allow(&mut self, now: Instant) -> bool {
        let last = self.last.replace(now);
        last.is_none_or(|last| now.saturating_duration_since(last) >= PAUSE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::symlink;

    use crate::workspace::test_local as local;

    const MP4: &[u8] = b"\0\0\0\x20ftypisom\0\0\x02\0";

    #[test]
    fn only_a_real_video_is_handed_on() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        take_launched();
        let mut videos: Vec<Vec<u8>> = [*b"ftyp", *b"moov", *b"mdat", *b"free", *b"skip", *b"wide"]
            .iter()
            .map(|kind| [*b"\0\0\0\x08", *kind, *b"\0\0\0\0"].concat())
            .collect();
        videos.push(b"\0\0\0\x08pnot\0\0\0\0".to_vec());
        videos.push(b"\x1a\x45\xdf\xa3\x01\0\0\0\0\0\0\x23".to_vec());
        videos.push(b"RIFF\x10\x20\x30\x40AVI LIST".to_vec());
        for (i, bytes) in videos.iter().enumerate() {
            let p = at(&format!("ok{i}.mp4"));
            fs::write(&p, bytes).unwrap();
            launch(&local(&p)).unwrap().join().unwrap();
            assert_eq!(take_launched(), [file_url(&p).unwrap()], "{bytes:?}");
        }

        let not_videos: [&[u8]; 9] = [
            b"",
            b"\0\0\0\x08ftyp",
            b"#EXTM3U\n#EXTINF:1,\nhttp://example.com/a\n",
            b"[Desktop Entry]\nType=Application\nExec=id\n",
            b"#!/bin/sh\nid; id; id\n",
            b"<?xml version='1.0'?><MPD/>",
            b"RIFF\x10\x20\x30\x40WAVEfmt ",
            b"ffconcat version 1.0\n",
            b"\x89PNG\r\n\x1a\n\0\0\0\r",
        ];
        for (i, bytes) in not_videos.iter().enumerate() {
            let p = at(&format!("bad{i}.mp4"));
            fs::write(&p, bytes).unwrap();
            let r = launch(&local(&p));
            assert!(matches!(r, Err(LaunchError::NotVideo)), "{bytes:?}: {r:?}");
        }

        fs::create_dir(at("folder.mp4")).unwrap();
        let fifo = rustix::fs::FileType::Fifo;
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mknodat(rustix::fs::CWD, at("pipe.mp4"), fifo, mode, 0).unwrap();
        symlink("/dev/zero", at("zero.mp4")).unwrap();
        for name in ["folder.mp4", "pipe.mp4", "zero.mp4"] {
            let r = launch(&local(at(name)));
            assert!(matches!(r, Err(LaunchError::NotVideo)), "{name}: {r:?}");
        }
        let r = launch(&local(at("gone.mp4")));
        assert!(
            matches!(&r, Err(LaunchError::Failed(e)) if e.kind() == io::ErrorKind::NotFound),
            "{r:?}"
        );
        assert_eq!(take_launched(), Vec::<String>::new());
    }

    #[test]
    fn the_url_escapes_every_byte_that_is_not_plain() {
        let url = |bytes: &[u8]| file_url(Path::new(OsStr::from_bytes(bytes)));
        assert_eq!(url(b"/a/B-9_.~/x.mp4").unwrap(), "file:///a/B-9_.~/x.mp4");
        assert_eq!(
            url(b"/v/ %#?;&'\"$`\\\n\xff\xe1\xbb\x87.mp4").unwrap(),
            "file:///v/%20%25%23%3F%3B%26%27%22%24%60%5C%0A%FF%E1%BB%87.mp4"
        );
        assert_eq!(
            url(b"/v/-x:@+=.mp4").unwrap(),
            "file:///v/-x%3A%40%2B%3D.mp4"
        );
        assert_eq!(url(b"//v/./x.mp4").unwrap(), "file:///v/x.mp4");
        for refused in [&b"x.mp4"[..], b"", b"/a/../x.mp4", b"./x.mp4"] {
            assert_eq!(url(refused), None, "{refused:?}");
        }
    }

    /// The file as the opener finds it: one argument that decodes to the same path bytes.
    #[test]
    fn the_opener_gets_one_url_of_the_checked_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args");
        let script = dir.path().join("opener");
        crate::exec_tests::write_executable(
            &script,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$#\" \"$1\" > '{}'\nexit 4\n",
                out.display()
            ),
        );
        let video = dir
            .path()
            .join(OsStr::from_bytes(b"-a \xff;$(id) '\"\n#?%.mp4"));
        fs::write(&video, MP4).unwrap();
        let status = launch_with(Some(&script), &local(&video))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(status.unwrap().code(), Some(4));
        let args = fs::read_to_string(&out).unwrap();
        let url = args
            .strip_prefix("1\n")
            .unwrap()
            .strip_suffix('\n')
            .unwrap();
        assert_eq!(url, file_url(&video).unwrap());
        assert!(url.ends_with("/-a%20%FF%3B%24%28id%29%20%27%22%0A%23%3F%25.mp4"));
    }

    #[test]
    fn a_missing_or_broken_opener_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("a.mp4");
        fs::write(&video, MP4).unwrap();
        let r = launch_with(None, &local(&video));
        assert!(matches!(r, Err(LaunchError::NoOpener)), "{r:?}");
        let r = launch_with(Some(&dir.path().join("gone")), &local(&video));
        assert!(matches!(r, Err(LaunchError::Failed(_))), "{r:?}");

        fs::write(&video, "#EXTM3U\nhttp://x/").unwrap();
        let r = launch_with(None, &local(&video));
        assert!(matches!(r, Err(LaunchError::NotVideo)), "{r:?}");
    }

    #[test]
    fn the_limiter_lets_one_launch_through_per_pause() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut limiter = Limiter::default();
        assert!(limiter.allow(at(0)));
        assert!(!limiter.allow(at(999)));
        assert!(limiter.allow(at(1999)));
        // A held key.
        for ms in (2030..8000).step_by(30) {
            assert!(!limiter.allow(at(ms)), "{ms}");
        }
        assert!(limiter.allow(at(9000)));
        // A clock value from before the last one is no pause.
        assert!(!limiter.allow(at(8000)));
    }
}
