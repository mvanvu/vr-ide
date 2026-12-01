//! Run log (R1, spec item 13, AC-T15): vr-ide's own append-only record of the account usage it
//! read, the account switches it made and the team runs it started, for the run report
//! ([`super::run_report`]).
//!
//! - **Where.** `<state>/ai-run-log/events.jsonl`, one JSON object per line ([`Event`]), under
//!   vr-ide's own state folder (the same root checks as `<state>/team`, SEC-T2). Nothing here
//!   reads another program's store or an account's files: a usage sample is the report vr-ide
//!   already validated ([`super::limits::on_report`]), a switch is the one vr-ide made
//!   ([`super::switch`], [`crate::orch::accounts`]).
//! - **Bounded.** A line is at most [`LINE_MAX`] bytes. Before a line would take the file past
//!   [`CAP`], the file becomes `events.1.jsonl` (replacing the older one), so the log never holds
//!   more than two files of [`CAP`]. A read takes at most [`CAP`] + [`LINE_MAX`] bytes of each.
//! - **Safe.** Folder and files are opened relative to no-follow handles, owned by this user;
//!   appends run under an exclusive `flock` of the folder, so two windows never interleave a
//!   rotation with an append. Every field read back is validated again (the file is plain text
//!   in the user's folder); a line that fails is skipped and counted.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::team;

/// The folder under the state dir.
pub const DIR: &str = "ai-run-log";
/// The file appended to.
pub const FILE: &str = "events.jsonl";
/// The file before it, once [`FILE`] reached [`CAP`].
pub const OLD: &str = "events.1.jsonl";
/// Most bytes one file holds.
pub const CAP: u64 = 512 * 1024;
/// Most bytes of one line, its newline included.
pub const LINE_MAX: usize = 1024;

/// Unix seconds accepted in a line: after 2001, before 2100.
const TIME_MIN: i64 = 1_000_000_000;
const TIME_MAX: i64 = 4_102_444_800;
/// A tool name as vr-ide's tools have them (`claude`, `codex`).
const TOOL_MAX: usize = 32;
/// Highest percentage accepted (a report's own bound, `usage::Window`).
const PCT_MAX: f64 = 1000.0;

/// Why the account of a session changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The account hit its limit; vr-ide moved on by itself.
    Limit,
    /// The user chose the account in the tab menu.
    User,
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// An account's usage windows as a validated report gave them, when they changed.
    Usage {
        at: i64,
        tool: String,
        /// `None`: the tool's own (default) account.
        account: Option<String>,
        five_hour: Option<f64>,
        seven_day: Option<f64>,
    },
    /// A session (or, `team`, the team's workers) moved from one account to another.
    Switch {
        at: i64,
        tool: String,
        from: Option<String>,
        to: Option<String>,
        reason: Reason,
        /// The team's workers moved (orch), not one tab.
        #[serde(default)]
        team: bool,
        /// Away mode was on.
        #[serde(default)]
        away: bool,
        /// Until when `from` is limited, when known.
        #[serde(default)]
        limited_until: Option<i64>,
        /// `from`'s last known usage at the switch.
        #[serde(default)]
        from_five_hour: Option<f64>,
        #[serde(default)]
        from_seven_day: Option<f64>,
    },
    /// vr-ide started a team for a workspace folder (`/team`): the run report of that folder
    /// covers the events from here on.
    Run {
        at: i64,
        /// The folder's key ([`crate::orch::mon_store::repo_key`]), never its path.
        repo: String,
    },
}

/// Hex digits of a [`Event::Run`] key.
const REPO_KEY_LEN: usize = 16;

impl Event {
    /// When it happened.
    pub fn at(&self) -> i64 {
        match self {
            Event::Usage { at, .. } | Event::Switch { at, .. } | Event::Run { at, .. } => *at,
        }
    }

    /// Every field within its bounds: a line failing this is skipped.
    pub fn valid(&self) -> bool {
        let time = |t: i64| (TIME_MIN..TIME_MAX).contains(&t);
        let pct = |p: Option<f64>| p.is_none_or(|p| p.is_finite() && (0.0..=PCT_MAX).contains(&p));
        let account = |a: &Option<String>| {
            a.as_deref()
                .is_none_or(|a| super::accounts::validate(a).is_ok())
        };
        match self {
            Event::Usage {
                at,
                tool,
                account: a,
                five_hour,
                seven_day,
            } => time(*at) && valid_tool(tool) && account(a) && pct(*five_hour) && pct(*seven_day),
            Event::Switch {
                at,
                tool,
                from,
                to,
                limited_until,
                from_five_hour,
                from_seven_day,
                ..
            } => {
                time(*at)
                    && valid_tool(tool)
                    && account(from)
                    && account(to)
                    && from != to
                    && limited_until.is_none_or(time)
                    && pct(*from_five_hour)
                    && pct(*from_seven_day)
            }
            Event::Run { at, repo } => {
                time(*at)
                    && repo.len() == REPO_KEY_LEN
                    && repo
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            }
        }
    }
}

/// `[a-z0-9][a-z0-9_-]*`, at most [`TOOL_MAX`] bytes.
fn valid_tool(t: &str) -> bool {
    let b = t.as_bytes();
    let plain = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    b.first().is_some_and(plain)
        && b.len() <= TOOL_MAX
        && b.iter().all(|c| plain(c) || *c == b'-' || *c == b'_')
}

/// What [`read`] found.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Log {
    /// Oldest first, as appended.
    pub events: Vec<Event>,
    /// Lines that were too long, not JSON of an [`Event`], or out of bounds.
    pub skipped: usize,
}

/// `<state>/ai-run-log`, created 0700 when `create`; `None` when it is missing and not created.
fn open_dir(state: &Path, create: bool) -> Result<Option<OwnedFd>, String> {
    let st = team::open_state(state, create).map_err(|e| e.to_string())?;
    if create {
        match rustix::fs::mkdirat(&st, DIR, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(format!("{DIR}: {e}")),
        }
    }
    let fd = match rustix::fs::openat(&st, DIR, team::dir_flags(), Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return Err(format!("{DIR} is a symbolic link or not a folder"));
        }
        Err(e) => return Err(format!("{DIR}: {e}")),
    };
    let s = rustix::fs::fstat(&fd).map_err(|e| format!("{DIR}: {e}"))?;
    team::check_root(team::uid_of(&s), team::mode_of(&s), team::euid())
        .map_err(|m| format!("{DIR} {m}"))?;
    Ok(Some(fd))
}

/// The size of `name` in `dir`, 0 when it is missing; an error when it is not a regular file.
fn size_of(dir: &OwnedFd, name: &str) -> Result<u64, String> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(s) if FileType::from_raw_mode(team::mode_of(&s)) == FileType::RegularFile => {
            Ok(u64::try_from(s.st_size).unwrap_or(0))
        }
        Ok(_) => Err(format!("{DIR}/{name} is not a file")),
        Err(Errno::NOENT) => Ok(0),
        Err(e) => Err(format!("{DIR}/{name}: {e}")),
    }
}

/// Appends `ev` to the log of `state` (see the module docs).
pub fn append(state: &Path, ev: &Event) -> Result<(), String> {
    append_capped(state, ev, CAP)
}

/// [`append`] with the file cap `cap` (tests use a small one).
pub(crate) fn append_capped(state: &Path, ev: &Event, cap: u64) -> Result<(), String> {
    if !ev.valid() {
        return Err("run log: event out of bounds".into());
    }
    let mut line = serde_json::to_string(ev).map_err(|e| format!("run log: {e}"))?;
    line.push('\n');
    if line.len() > LINE_MAX {
        return Err("run log: event too long".into());
    }
    let dir = open_dir(state, true)?.ok_or_else(|| format!("{DIR} is missing"))?;
    // Released when `dir` closes: a rotation and an append of another window never interleave.
    rustix::fs::flock(&dir, FlockOperation::LockExclusive).map_err(|e| format!("{DIR}: {e}"))?;
    let size = size_of(&dir, FILE)?;
    if size > 0 && size.saturating_add(line.len() as u64) > cap {
        rustix::fs::renameat(&dir, FILE, &dir, OLD).map_err(|e| format!("{DIR}/{OLD}: {e}"))?;
    }
    let flags =
        OFlags::WRONLY | OFlags::APPEND | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd =
        rustix::fs::openat(&dir, FILE, flags, Mode::from_raw_mode(0o600)).map_err(|e| match e {
            Errno::LOOP => format!("{DIR}/{FILE} is a symbolic link"),
            e => format!("{DIR}/{FILE}: {e}"),
        })?;
    let s = rustix::fs::fstat(&fd).map_err(|e| format!("{DIR}/{FILE}: {e}"))?;
    if FileType::from_raw_mode(team::mode_of(&s)) != FileType::RegularFile
        || team::uid_of(&s) != team::euid()
    {
        return Err(format!("{DIR}/{FILE} is not a file of this user"));
    }
    std::fs::File::from(fd)
        .write_all(line.as_bytes())
        .map_err(|e| format!("{DIR}/{FILE}: {e}"))
}

/// The log of `state`, oldest first; empty when there is none yet.
pub fn read(state: &Path) -> Result<Log, String> {
    read_capped(state, CAP)
}

/// [`read`] taking at most `cap` + [`LINE_MAX`] bytes of each file.
pub(crate) fn read_capped(state: &Path, cap: u64) -> Result<Log, String> {
    let mut log = Log::default();
    let Some(dir) = open_dir(state, false)? else {
        return Ok(log);
    };
    for name in [OLD, FILE] {
        read_file(&dir, name, cap, &mut log)?;
    }
    Ok(log)
}

fn read_file(dir: &OwnedFd, name: &str, cap: u64, log: &mut Log) -> Result<(), String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(()),
        Err(Errno::LOOP) => return Err(format!("{DIR}/{name} is a symbolic link")),
        Err(e) => return Err(format!("{DIR}/{name}: {e}")),
    };
    let s = rustix::fs::fstat(&fd).map_err(|e| format!("{DIR}/{name}: {e}"))?;
    if FileType::from_raw_mode(team::mode_of(&s)) != FileType::RegularFile
        || team::uid_of(&s) != team::euid()
    {
        return Err(format!("{DIR}/{name} is not a file of this user"));
    }
    let limit = cap.saturating_add(LINE_MAX as u64);
    let mut bytes = Vec::new();
    std::fs::File::from(fd)
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{DIR}/{name}: {e}"))?;
    let whole = bytes.ends_with(b"\n");
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    // The piece after the last newline: empty, or a line cut by the bound (or being written).
    if let Some(last) = lines.pop()
        && !(whole || last.is_empty())
    {
        log.skipped += 1;
    }
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let ev = (line.len() < LINE_MAX)
            .then(|| serde_json::from_slice::<Event>(line).ok())
            .flatten()
            .filter(Event::valid);
        match ev {
            Some(ev) => log.events.push(ev),
            None => log.skipped += 1,
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "run_log_tests.rs"]
mod tests;
