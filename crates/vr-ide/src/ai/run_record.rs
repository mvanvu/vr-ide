//! Team run records (P4-2a, spec Track T item 5, SEC-T7): one file per team run,
//! `<state>/team/runs/<run>`, holding the ai-dev-team commit that run pinned when "AI: Start
//! Team" started it. The team tab keeps only the run id (session file `run`); its restarts,
//! account switches and reopening read the commit back here, and every worker of the run gets
//! that commit's snapshot ([`super::plugin_src::PluginSource::snapshot_for`]).
//!
//! At vr-ide start the commits of every record (not only of the open tabs) are kept by the
//! snapshot cleanup and by `release_kept`, so a saved team tab can always reopen on its commit.
//! A record goes when its team tab is closed.
//!
//! Files are opened relative to no-follow handles of the state folder, `team/` and `runs/`
//! (owner and mode checked as for snapshots, SEC-T2); a record is written to a temp name and
//! renamed without replacing. Blocking file work: call these off the UI thread.

use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use vr_git_write::Oid;

use super::team;

/// The folder of run records under `<state>/team`.
pub const RUNS: &str = "runs";
/// A record is one commit id and a newline; anything longer is not one.
const MAX_RECORD: u64 = 128;
const ID_LEN: usize = 16;

/// A run id: 16 lowercase hex digits, random per run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RunId(String);

impl RunId {
    /// `s` when it is a run id (the session file's value is checked with it).
    pub fn new(s: &str) -> Option<RunId> {
        let ok = s.len() == ID_LEN
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        ok.then(|| RunId(s.to_string()))
    }

    /// A new random id.
    pub fn fresh() -> RunId {
        RunId(format!("{:016x}", team::random_u64()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn errno(what: &str) -> impl Fn(Errno) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// `<state>/team/runs`, created 0700 when `create`; `None` when it is missing and not created.
fn open_runs(state_dir: &Path, create: bool) -> Result<Option<OwnedFd>, String> {
    let state = team::open_state(state_dir, create).map_err(|e| e.to_string())?;
    let Some(team_fd) = team::open_team(&state, state_dir, create).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if create {
        match rustix::fs::mkdirat(&team_fd, RUNS, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(format!("team/{RUNS}: {e}")),
        }
    }
    match rustix::fs::statat(&team_fd, RUNS, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if FileType::from_raw_mode(team::mode_of(&st)) == FileType::Directory => {}
        Ok(_) => return Err(format!("team/{RUNS} is not a folder")),
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(format!("team/{RUNS}: {e}")),
    }
    let fd = rustix::fs::openat(&team_fd, RUNS, team::dir_flags(), Mode::empty())
        .map_err(errno("team/runs"))?;
    let st = rustix::fs::fstat(&fd).map_err(errno("team/runs"))?;
    team::check_root(team::uid_of(&st), team::mode_of(&st), team::euid())
        .map_err(|m| format!("team/{RUNS} {m}"))?;
    Ok(Some(fd))
}

/// Writes the record of the new run `run`: it pinned `commit`.
pub fn write(state_dir: &Path, run: &RunId, commit: &Oid) -> Result<(), String> {
    let runs = open_runs(state_dir, true)?.ok_or_else(|| format!("team/{RUNS} is missing"))?;
    let tmp = format!(".tmp-{}-{:016x}", std::process::id(), team::random_u64());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(&runs, tmp.as_str(), flags, Mode::from_raw_mode(0o600))
        .map_err(errno("writing a run record"))?;
    let mut file = std::fs::File::from(fd);
    let written = file
        .write_all(format!("{}\n", commit.as_str()).as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let moved = written
        .map_err(|e| format!("writing a run record: {e}"))
        .and_then(|()| {
            team::rename_noreplace(runs.as_fd(), tmp.as_bytes(), run.as_str().as_bytes())
                .map_err(errno("writing a run record"))
        });
    if moved.is_err() {
        let _ = rustix::fs::unlinkat(&runs, tmp.as_str(), AtFlags::empty());
    }
    moved
}

/// The commit run `run` pinned; `None` when it has no record.
pub fn read(state_dir: &Path, run: &RunId) -> Result<Option<Oid>, String> {
    let Some(runs) = open_runs(state_dir, false)? else {
        return Ok(None);
    };
    read_in(&runs, run.as_str())
}

fn read_in(runs: &OwnedFd, name: &str) -> Result<Option<Oid>, String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(runs, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => return Err(format!("run record {name} is a symbolic link")),
        Err(e) => return Err(format!("run record {name}: {e}")),
    };
    let st = rustix::fs::fstat(&fd).map_err(errno("run record"))?;
    if FileType::from_raw_mode(team::mode_of(&st)) != FileType::RegularFile
        || team::uid_of(&st) != team::euid()
    {
        return Err(format!("run record {name} is not a file of this user"));
    }
    let mut text = String::new();
    std::fs::File::from(fd)
        .take(MAX_RECORD + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("run record {name}: {e}"))?;
    if text.len() as u64 > MAX_RECORD {
        return Err(format!("run record {name} is too long"));
    }
    Oid::new(text.trim_end_matches('\n'))
        .map(Some)
        .map_err(|_| format!("run record {name} holds no commit id"))
}

/// The commits of every run record, each once, in a stable order. Unreadable records are
/// logged and left out.
pub fn pins(state_dir: &Path) -> Vec<Oid> {
    let runs = match open_runs(state_dir, false) {
        Ok(Some(runs)) => runs,
        Ok(None) => return Vec::new(),
        Err(e) => {
            tracing::warn!("plugin: run records not read: {e}");
            return Vec::new();
        }
    };
    let names = team::list(runs.as_fd()).unwrap_or_default();
    let mut out: Vec<Oid> = Vec::new();
    for name in names {
        let Some(id) = std::str::from_utf8(&name).ok().and_then(RunId::new) else {
            continue;
        };
        match read_in(&runs, id.as_str()) {
            Ok(Some(c)) if !out.contains(&c) => out.push(c),
            Ok(_) => {}
            Err(e) => tracing::warn!("plugin: {e}"),
        }
    }
    out
}

/// Removes the record of run `run` (its team tab was closed); a missing one is fine.
pub fn remove(state_dir: &Path, run: &RunId) {
    match open_runs(state_dir, false) {
        Ok(Some(runs)) => match rustix::fs::unlinkat(&runs, run.as_str(), AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(e) => tracing::warn!("plugin: run record {} not removed: {e}", run.as_str()),
        },
        Ok(None) => {}
        Err(e) => tracing::warn!("plugin: run record {} not removed: {e}", run.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_dir() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let state = d.path().canonicalize().unwrap().join("state");
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&state)
            .unwrap();
        (d, state)
    }

    const C1: &str = "1111111111111111111111111111111111111111";
    const C2: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn run_ids_are_sixteen_lowercase_hex_digits() {
        assert!(RunId::new("0123456789abcdef").is_some());
        for bad in [
            "",
            "0123456789ABCDEF",
            "0123456789abcde",
            "../../etc/passwd0",
            "0123456789abcdeg",
        ] {
            assert!(RunId::new(bad).is_none(), "{bad}");
        }
        let a = RunId::fresh();
        assert!(RunId::new(a.as_str()).is_some());
        assert_ne!(a, RunId::fresh());
    }

    #[test]
    fn a_record_is_written_read_listed_and_removed() {
        let (_d, state) = state_dir();
        let (a, b, c) = (RunId::fresh(), RunId::fresh(), RunId::fresh());
        assert_eq!(read(&state, &a).unwrap(), None);
        assert!(pins(&state).is_empty());
        write(&state, &a, &Oid::new(C1).unwrap()).unwrap();
        write(&state, &b, &Oid::new(C2).unwrap()).unwrap();
        write(&state, &c, &Oid::new(C1).unwrap()).unwrap();
        assert_eq!(read(&state, &a).unwrap(), Some(Oid::new(C1).unwrap()));
        let mut got: Vec<String> = pins(&state).iter().map(|o| o.as_str().into()).collect();
        got.sort();
        assert_eq!(got, [C1, C2]);
        // Never replaced: a run id names one run.
        assert!(write(&state, &a, &Oid::new(C2).unwrap()).is_err());
        assert_eq!(read(&state, &a).unwrap(), Some(Oid::new(C1).unwrap()));
        let mode = std::fs::metadata(state.join("team/runs")).unwrap();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
            0o700
        );
        remove(&state, &b);
        remove(&state, &b);
        let got: Vec<String> = pins(&state).iter().map(|o| o.as_str().into()).collect();
        assert_eq!(got, [C1]);
        // No temp file is left behind.
        let left: Vec<_> = std::fs::read_dir(state.join("team/runs"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with(".tmp-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_symlinked_or_foreign_record_is_refused_and_left_out() {
        let (d, state) = state_dir();
        let a = RunId::fresh();
        write(&state, &a, &Oid::new(C1).unwrap()).unwrap();
        let evil = d.path().join("evil");
        std::fs::write(&evil, format!("{C2}\n")).unwrap();
        let b = RunId::fresh();
        std::os::unix::fs::symlink(&evil, state.join("team/runs").join(b.as_str())).unwrap();
        assert!(read(&state, &b).unwrap_err().contains("symbolic link"));
        let c = RunId::fresh();
        std::fs::write(state.join("team/runs").join(c.as_str()), "not a commit\n").unwrap();
        assert!(read(&state, &c).is_err());
        let got: Vec<String> = pins(&state).iter().map(|o| o.as_str().into()).collect();
        assert_eq!(got, [C1]);
        // A runs folder that is a link is refused as a whole.
        let (_d2, state2) = state_dir();
        std::fs::create_dir_all(state2.join("team")).unwrap();
        std::fs::set_permissions(
            state2.join("team"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        std::os::unix::fs::symlink(d.path(), state2.join("team/runs")).unwrap();
        assert!(write(&state2, &a, &Oid::new(C1).unwrap()).is_err());
        assert!(pins(&state2).is_empty());
    }
}
