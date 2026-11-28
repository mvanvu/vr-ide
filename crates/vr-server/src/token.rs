//! Version tokens: the stamp of an open file and the sha256 of the bytes read from it (SEC-R14
//! uses them for the save compare-and-swap; reads and `Hash` produce them).

use std::io;
use std::ops::ControlFlow;

use rustix::fd::AsFd;
use rustix::fs::{FileType, Stat};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use vr_proto::limits::MAX_DATA;
use vr_proto::msg::{RpcError, Stamp, Token};

use crate::dispatch::rpc_io;

// `Stat` field widths differ per target (`st_dev` is `u32` on some); the casts widen.
#[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
pub fn stamp(st: &Stat) -> Stamp {
    Stamp {
        dev: st.st_dev as u64,
        ino: st.st_ino as u64,
        size: u64::try_from(st.st_size).unwrap_or(0),
        mtime_ns: i128::from(st.st_mtime as i64) * 1_000_000_000
            + i128::from(st.st_mtime_nsec as i64),
        ctime_ns: i128::from(st.st_ctime as i64) * 1_000_000_000
            + i128::from(st.st_ctime_nsec as i64),
        mode: st.st_mode as u32,
    }
}

/// The stamp of an open file.
pub fn fstamp(fd: impl AsFd) -> io::Result<Stamp> {
    Ok(stamp(&rustix::fs::fstat(fd)?))
}

/// Why [`read_hashed`] gave no token.
#[derive(Debug)]
pub enum TokenError {
    IsDir,
    /// FIFO, socket, device or anything else that is not a regular file (SEC-R13).
    NotRegular,
    TooLarge {
        size: u64,
        max: u64,
    },
    /// The stamp after the read differs from the one before, or the byte count from the size.
    Changed,
    /// The chunk callback asked to stop (cancel, connection gone).
    Stopped,
    Io(io::Error),
}

impl TokenError {
    /// The wire error; `None` for [`TokenError::Stopped`], which the connection already answered.
    pub fn to_rpc(&self) -> Option<RpcError> {
        Some(match self {
            TokenError::IsDir => RpcError::IsDir,
            TokenError::NotRegular => RpcError::NotRegular,
            TokenError::TooLarge { size, max } => RpcError::TooLarge {
                size: *size,
                max: *max,
            },
            TokenError::Changed => RpcError::ChangedWhileReading,
            TokenError::Stopped => return None,
            TokenError::Io(e) => rpc_io(e),
        })
    }
}

impl From<Errno> for TokenError {
    fn from(e: Errno) -> Self {
        TokenError::Io(io::Error::from(e))
    }
}

/// Checks that `st` is a regular file of at most `max` bytes.
pub fn check_regular(st: &Stat, max: u64) -> Result<(), TokenError> {
    match FileType::from_raw_mode(st.st_mode) {
        FileType::RegularFile => {}
        FileType::Directory => return Err(TokenError::IsDir),
        _ => return Err(TokenError::NotRegular),
    }
    let size = u64::try_from(st.st_size).unwrap_or(u64::MAX);
    if size > max {
        return Err(TokenError::TooLarge { size, max });
    }
    Ok(())
}

/// Reads a regular file of at most `max` bytes in chunks of at most 64 KiB, hands each chunk to
/// `chunk`, and returns the token over exactly those bytes. The stamp is taken before and after;
/// a difference (or a byte count other than the size) is [`TokenError::Changed`]. A file that
/// grows past `max` while being read stops at `max + 1` bytes, so the cap holds whatever the file
/// does.
pub fn read_hashed(
    fd: impl AsFd,
    max: u64,
    mut chunk: impl FnMut(&[u8]) -> ControlFlow<()>,
) -> Result<Token, TokenError> {
    let fd = fd.as_fd();
    let before = rustix::fs::fstat(fd)?;
    check_regular(&before, max)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; MAX_DATA];
    let mut total: u64 = 0;
    loop {
        let n = match rustix::io::read(fd, &mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        };
        total = total.saturating_add(n as u64);
        if total > max {
            return Err(TokenError::Changed);
        }
        let bytes = buf.get(..n).unwrap_or_default();
        hasher.update(bytes);
        if chunk(bytes).is_break() {
            return Err(TokenError::Stopped);
        }
    }
    let after = rustix::fs::fstat(fd)?;
    let (b, a) = (stamp(&before), stamp(&after));
    if b != a || total != a.size {
        return Err(TokenError::Changed);
    }
    Ok(Token {
        stamp: a,
        sha256: hasher.finalize().into(),
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::io::Write;

    use super::*;

    #[test]
    fn token_hash_covers_the_bytes_and_the_stamp_matches_fstat() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path().join("f");
        let bytes: Vec<u8> = (0..150_000u32).map(|i| (i % 253) as u8).collect();
        fs::write(&p, &bytes).expect("write");
        let f = fs::File::open(&p).expect("open");
        let mut seen = Vec::new();
        let t = read_hashed(&f, u64::MAX, |c| {
            assert!(c.len() <= MAX_DATA);
            seen.extend_from_slice(c);
            ControlFlow::Continue(())
        })
        .expect("token");
        assert_eq!(seen, bytes);
        let want: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(t.sha256, want);
        assert_eq!(t.stamp, fstamp(&f).expect("stamp"));
        assert_eq!(t.stamp.size, bytes.len() as u64);
    }

    #[test]
    fn token_a_file_changed_while_read_is_refused() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path().join("f");
        fs::write(&p, vec![1u8; 200_000]).expect("write");
        let f = fs::File::open(&p).expect("open");
        let mut first = true;
        let r = read_hashed(&f, u64::MAX, |_| {
            if first {
                first = false;
                let mut w = OpenOptions::new().append(true).open(&p).expect("append");
                w.write_all(b"more").expect("write");
            }
            ControlFlow::Continue(())
        });
        assert!(matches!(r, Err(TokenError::Changed)), "{r:?}");
    }

    #[test]
    fn token_growth_past_the_cap_stops_reading() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path().join("f");
        fs::write(&p, vec![1u8; 100]).expect("write");
        let f = fs::File::open(&p).expect("open");
        let mut first = true;
        let mut read = 0usize;
        let r = read_hashed(&f, 100, |c| {
            read += c.len();
            if first {
                first = false;
                let mut w = OpenOptions::new().append(true).open(&p).expect("append");
                w.write_all(&vec![2u8; 1_000_000]).expect("write");
            }
            ControlFlow::Continue(())
        });
        assert!(matches!(r, Err(TokenError::Changed)), "{r:?}");
        assert!(read <= 100, "never more than the cap handed out: {read}");
    }

    #[test]
    fn token_stop_ends_the_read() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path().join("f");
        fs::write(&p, vec![1u8; 300_000]).expect("write");
        let f = fs::File::open(&p).expect("open");
        let mut calls = 0;
        let r = read_hashed(&f, u64::MAX, |_| {
            calls += 1;
            ControlFlow::Break(())
        });
        assert!(matches!(r, Err(TokenError::Stopped)));
        assert_eq!(calls, 1);
        assert!(TokenError::Stopped.to_rpc().is_none());
    }
}
