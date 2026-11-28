//! Opt-in helper log (`VR_SERVER_LOG=1`, SEC-R26).
//!
//! The API takes only `&'static str` names and integers, so file bytes, paths, queries, env values
//! and PTY bytes cannot reach the file by construction. The file is `<version dir>/log`, 0600,
//! capped at [`LOG_MAX`](crate::limits::LOG_MAX) with one rotation to `log.1`.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use vr_proto::ProtoError;

use crate::limits::LOG_MAX;

/// A cheap handle; [`Log::off`] (the default) writes nothing.
#[derive(Clone, Default)]
pub struct Log {
    inner: Option<Arc<Mutex<LogFile>>>,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.inner.is_some() {
            "Log(on)"
        } else {
            "Log(off)"
        })
    }
}

struct LogFile {
    dir: PathBuf,
    file: File,
    size: u64,
    cap: u64,
}

fn open_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() || meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    if meta.permissions().mode() & 0o777 != 0o600 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

impl Log {
    pub fn off() -> Log {
        Log::default()
    }

    /// Opens `<dir>/log` for appending.
    pub fn open(dir: &Path) -> io::Result<Log> {
        Log::open_with_cap(dir, LOG_MAX)
    }

    /// As [`Log::open`] with another size cap (tests).
    pub fn open_with_cap(dir: &Path, cap: u64) -> io::Result<Log> {
        let file = open_file(&dir.join("log"))?;
        let size = file.metadata()?.len();
        Ok(Log {
            inner: Some(Arc::new(Mutex::new(LogFile {
                dir: dir.to_path_buf(),
                file,
                size,
                cap,
            }))),
        })
    }

    pub fn is_on(&self) -> bool {
        self.inner.is_some()
    }

    /// One event: its name, the stream id and a size (bytes or a count).
    pub fn event(&self, name: &'static str, stream: u32, size: u64) {
        self.line(format_args!("{name} stream={stream} size={size}"));
    }

    /// One error: its name and kind.
    pub fn error(&self, name: &'static str, kind: &'static str) {
        self.line(format_args!("{name} kind={kind}"));
    }

    fn line(&self, args: std::fmt::Arguments<'_>) {
        let Some(inner) = &self.inner else { return };
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let text = format!("{ms} {args}\n");
        let Ok(mut f) = inner.lock() else { return };
        let len = text.len() as u64;
        if f.size.saturating_add(len) > f.cap {
            let log = f.dir.join("log");
            if std::fs::rename(&log, f.dir.join("log.1")).is_ok()
                && let Ok(file) = open_file(&log)
            {
                f.file = file;
                f.size = 0;
            }
        }
        // A failed log write must never disturb the connection.
        if f.file.write_all(text.as_bytes()).is_ok() {
            f.size = f.size.saturating_add(len);
        }
    }
}

/// A fixed name for each protocol error kind, for the log.
pub fn proto_kind(e: &ProtoError) -> &'static str {
    match e {
        ProtoError::Oversized { .. } => "oversized",
        ProtoError::UnknownKind(_) => "unknown_kind",
        ProtoError::WrongDirection(_) => "wrong_direction",
        ProtoError::BadBody(_) => "bad_body",
        ProtoError::BadStream { .. } => "bad_stream",
        ProtoError::Truncated => "truncated",
        ProtoError::Decode => "decode",
        ProtoError::Encode => "encode",
        ProtoError::Trailing => "trailing",
        ProtoError::Bound(_) => "bound",
        ProtoError::BadStartLine => "bad_start_line",
        ProtoError::StartGarbage => "start_garbage",
        ProtoError::Io(_) => "io",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_rotates_once_and_stays_0600() {
        let d = tempfile::tempdir().expect("tempdir");
        let log = Log::open_with_cap(d.path(), 200).expect("open");
        for i in 0..40 {
            log.event("req", i, 10);
        }
        let main = d.path().join("log");
        let old = d.path().join("log.1");
        assert!(std::fs::metadata(&main).expect("log").len() <= 200);
        assert!(std::fs::metadata(&old).expect("log.1").len() <= 200);
        for p in [&main, &old] {
            let mode = std::fs::metadata(p).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let names: Vec<_> = std::fs::read_dir(d.path()).expect("ls").collect();
        assert_eq!(names.len(), 2, "one rotation only");
    }

    #[test]
    fn log_refuses_a_symlink_in_place_of_the_file() {
        let d = tempfile::tempdir().expect("tempdir");
        let target = d.path().join("target");
        std::fs::write(&target, b"").expect("write");
        std::os::unix::fs::symlink(&target, d.path().join("log")).expect("symlink");
        assert!(Log::open(d.path()).is_err());
    }

    #[test]
    fn log_off_writes_nothing() {
        let log = Log::off();
        assert!(!log.is_on());
        log.event("hello", 1, 1);
    }
}
