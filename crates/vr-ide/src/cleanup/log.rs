//! The cleanup log (02_plan-cleanup.md §3): `<state>/cleanup/log-YYYYMMDD.txt`, 0600, opened
//! without following a link, one file per local day, the newest [`KEEP_DAYS`] kept. A plan line
//! goes in before every action and a result line after it; control, format and line/paragraph
//! separator characters in a line are escaped so a hostile path cannot forge lines.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

/// Log files kept.
pub const KEEP_DAYS: usize = 14;
const PREFIX: &str = "log-";
const SUFFIX: &str = ".txt";

/// An open log of one pass.
#[derive(Debug)]
pub struct Log {
    file: File,
    path: PathBuf,
    offset: i64,
}

impl Log {
    /// Opens (appends to) today's log in the cleanup folder `state`; `now` in seconds since the
    /// epoch, `offset` seconds east of UTC (the local zone).
    pub fn open(state: &Path, now: i64, offset: i64) -> io::Result<Log> {
        let path = state.join(file_name(now + offset));
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
            .open(&path)?;
        Ok(Log { file, path, offset })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends `HH:MM:SS <text>` (local time of `now`), control characters escaped.
    pub fn line(&mut self, now: i64, text: &str) {
        let t = (now + self.offset).rem_euclid(86_400);
        let line = format!(
            "{:02}:{:02}:{:02} {}\n",
            t / 3600,
            t % 3600 / 60,
            t % 60,
            escape(text)
        );
        // A full disk must not stop a cleanup that would free it.
        let _ = self.file.write_all(line.as_bytes());
    }
}

/// `log-YYYYMMDD.txt` of the local day of `local_secs`.
pub fn file_name(local_secs: i64) -> String {
    let (y, m, d) = crate::recovery::civil_from_days(local_secs.div_euclid(86_400));
    format!("{PREFIX}{y:04}{m:02}{d:02}{SUFFIX}")
}

/// Whether `name` is a log file name of this module (never another file).
pub fn is_log_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|r| r.strip_suffix(SUFFIX))
        .is_some_and(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Removes the log files of the cleanup folder `state` beyond the newest `keep`; other names
/// are never touched. Returns the names removed.
pub fn prune(state: &Path, keep: usize) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(state) else {
        return Vec::new();
    };
    let mut logs: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_log_name(n))
        .collect();
    logs.sort();
    let extra = logs.len().saturating_sub(keep);
    logs.truncate(extra);
    logs.retain(|n| std::fs::remove_file(state.join(n)).is_ok());
    logs
}

/// Unicode category Cf characters that can reorder or hide text in a viewer.
fn is_format(c: char) -> bool {
    matches!(c as u32,
        0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x180e
        | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f
        | 0xfeff | 0xfff9..=0xfffb | 0xe0001 | 0xe0020..=0xe007f)
}

/// The Unicode line and paragraph separators (Zl, Zp): neither control nor format, yet some
/// viewers break the line there, so a raw one could start a forged line.
fn is_separator(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

/// Control, format (direction, zero-width, BOM) and line/paragraph separator characters and
/// `\` as escapes; the rest as is.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || is_format(c) || is_separator(c) => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

/// A shell-like quoted argv for a plan line (`'a b' c`), display only.
pub fn quote_argv(argv: &[std::ffi::OsString]) -> String {
    argv.iter()
        .map(|a| {
            let s = a.to_string_lossy();
            if !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@%+,".contains(&b))
            {
                s.into_owned()
            } else {
                format!("'{}'", s.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
