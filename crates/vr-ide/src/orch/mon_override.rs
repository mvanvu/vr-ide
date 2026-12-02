//! Monitor user-level override, D2 (P3 AC-M12, SEC-M7, SEC-M9; plan `mon_override.rs`).
//!
//! - `<state>/team/overrides.md`: entries `## OVR-<n> (…)` rendered by vr-ide from the validated
//!   edits ([`mon_validate::render_override`]), each with its approval time, origin repo key and
//!   proposal id; 0600, never through a link, temp + rename, at most [`MAX_BYTES`].
//! - `<state>/team/overrides.idx`: the hash index, same file rules, rewritten on every append and
//!   remove. One line per entry: `OVR-<n> <proposal hash> <entry hash>`. The entry hash is
//!   SHA-256 of the entry's text, so an entry added or changed by hand (even one that copies a
//!   real header) is left out of every snapshot and reported as dropped, never dropped silently.
//!   Nothing in it names a repo path, so moving the origin folder drops nothing.
//! - `<state>/team/proposals/<YYYYMMDD-HHMM>-<id>.md`: the proposal written for porting it to the
//!   ai-dev-team repository (D1).
//! - The per-start snapshot `<run>/<sid>-overrides.md` (0400, run folder 0700 and ours): the
//!   entries the index vouches for, which the native leader gets in its system prompt under
//!   [`HEADER`] and as a file named by [`ENV`] (its settings allow reading only that file).
//!
//! vr-ide is the only writer: the leader's settings deny `Edit`/`Write` under `<state>/team/**`.
//! Nothing here opens a settings, hooks or permission file (SEC-M9).

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;

use super::board_md::sha256_hex;
use super::mon_model::{Destination, Finding, Proposal, ProposalKind};
use super::mon_validate::{
    ApprovalError, BaseSource, OverrideHeader, ProposalContext, UserApproval, check_approval,
    render_override,
};

/// The folder beneath the state dir that holds every file of this module.
pub const TEAM_DIR: &str = "team";
pub const OVERRIDES_FILE: &str = "overrides.md";
pub const INDEX_FILE: &str = "overrides.idx";
pub const PROPOSALS_DIR: &str = "proposals";
/// Serializes writers (two vr-ide windows approving at once).
const LOCK_FILE: &str = "overrides.lock";
/// Cap of `overrides.md`, of the index, and of the leader's system-prompt text (header included).
pub const MAX_BYTES: usize = 64 * 1024;
/// The ranking header of the leader's system-prompt text (AC-M12, SEC-M7), word for word.
pub const HEADER: &str = "User-approved team rules (vr-ide overrides). They rank below user-rules.md, the guard and the SKILL safety rules and never lift one.";
/// The leader's environment variable naming its snapshot (the SKILL's Phase 0 fallback).
pub const ENV: &str = "VR_TEAM_OVERRIDES";
/// claude's flag that adds text to its system prompt (kept across compaction).
pub const SYSTEM_PROMPT_FLAG: &str = "--append-system-prompt";
/// `<run>/<sid>` + this is a start's snapshot.
pub const SNAPSHOT_SUFFIX: &str = "-overrides.md";
const PREAMBLE: &str = "# vr-ide team overrides\n\nWritten by vr-ide only. An entry whose hash is not in overrides.idx is left out.\n";
const ENTRY_MARK: &str = "## OVR-";
/// The highest entry number a heading may carry.
const MAX_ENTRY_NUMBER: u32 = 1_000_000;
const INDEX_MAGIC: &str = "vr-ide overrides index 1";
const TEMP_MARK: &str = ".vr-tmp-";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum OverrideError {
    /// A folder on the way is a link, not a directory, or open for others to write.
    NotADirectory(PathBuf),
    /// A file is a link or not a regular file; left as it is.
    NotARegularFile(PathBuf),
    ForeignOwner(PathBuf),
    /// The file is over [`MAX_BYTES`], or the append would make it so.
    TooLarge(PathBuf),
    /// The index is not one vr-ide wrote; left as it is.
    BadIndex(String),
    /// The approval does not cover the stored body, or the body no longer validates.
    Approval(ApprovalError),
    /// Only an approval for the override destination lands here.
    NotOverride,
    /// A code proposal never becomes an override (it becomes a task).
    NotText,
    /// This proposal body is already entry `OVR-<n>`.
    AlreadyApplied(u32),
    /// A header field vr-ide supplies is not in its fixed shape.
    BadField(&'static str, String),
    Io(io::Error),
}

impl fmt::Display for OverrideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverrideError::NotADirectory(p) => {
                write!(f, "{} is not a private real directory", p.display())
            }
            OverrideError::NotARegularFile(p) => {
                write!(f, "{} is a link or not a regular file", p.display())
            }
            OverrideError::ForeignOwner(p) => {
                write!(f, "{} is owned by another user", p.display())
            }
            OverrideError::TooLarge(p) => {
                write!(f, "{} would be larger than {MAX_BYTES} bytes", p.display())
            }
            OverrideError::BadIndex(why) => write!(f, "{INDEX_FILE}: {why}"),
            OverrideError::Approval(e) => write!(f, "{e}"),
            OverrideError::NotOverride => write!(f, "the approval is not for an override"),
            OverrideError::NotText => write!(f, "a code proposal cannot be an override"),
            OverrideError::AlreadyApplied(n) => write!(f, "already applied as OVR-{n}"),
            OverrideError::BadField(what, v) => write!(f, "{what} {v:?} is not usable"),
            OverrideError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OverrideError {}

impl From<io::Error> for OverrideError {
    fn from(e: io::Error) -> Self {
        OverrideError::Io(e)
    }
}

impl From<Errno> for OverrideError {
    fn from(e: Errno) -> Self {
        OverrideError::Io(e.into())
    }
}

type Result<T> = std::result::Result<T, OverrideError>;

// ---------------------------------------------------------------- folder and files

/// `<state>/team` as a real directory of this user that nobody else can write, never through a
/// link; created 0700 when `create`. `None`: a reader found it missing.
fn open_team(state: &Path, create: bool) -> Result<Option<OwnedFd>> {
    let path = state.join(TEAM_DIR);
    let parent = rustix::fs::open(
        state,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| OverrideError::NotADirectory(state.to_path_buf()))?;
    open_dir_at(&parent, TEAM_DIR, &path, create)
}

fn open_dir_at(parent: &OwnedFd, name: &str, path: &Path, create: bool) -> Result<Option<OwnedFd>> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) if create => {
            match rustix::fs::mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
            rustix::fs::openat(parent, name, flags, Mode::empty())
                .map_err(|_| OverrideError::NotADirectory(path.to_path_buf()))?
        }
        Err(Errno::NOENT) => return Ok(None),
        Err(_) => return Err(OverrideError::NotADirectory(path.to_path_buf())),
    };
    let st = rustix::fs::fstat(&fd)?;
    if st.st_uid != super::peer::euid() {
        return Err(OverrideError::ForeignOwner(path.to_path_buf()));
    }
    if st.st_mode & 0o022 != 0 {
        return Err(OverrideError::NotADirectory(path.to_path_buf()));
    }
    Ok(Some(fd))
}

/// Exclusive flock on `overrides.lock` (0600, never through a link) for one write.
fn lock(dir: &OwnedFd, team: &Path) -> Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, LOCK_FILE, flags, Mode::RUSR | Mode::WUSR).map_err(|e| {
        if e == Errno::LOOP {
            OverrideError::NotARegularFile(team.join(LOCK_FILE))
        } else {
            e.into()
        }
    })?;
    if FileType::from_raw_mode(rustix::fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(OverrideError::NotARegularFile(team.join(LOCK_FILE)));
    }
    rustix::fs::flock(&fd, FlockOperation::LockExclusive)?;
    Ok(fd)
}

/// A file's bytes, never through a link, owner-checked and capped at [`MAX_BYTES`]; `None` when
/// missing.
fn read_capped(dir: &OwnedFd, name: &str, path: &Path) -> Result<Option<Vec<u8>>> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return Err(OverrideError::NotARegularFile(path.to_path_buf()));
        }
        Err(e) => return Err(e.into()),
    };
    let st = rustix::fs::fstat(&fd)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(OverrideError::NotARegularFile(path.to_path_buf()));
    }
    if st.st_uid != super::peer::euid() {
        return Err(OverrideError::ForeignOwner(path.to_path_buf()));
    }
    let mut out = Vec::new();
    File::from(fd)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut out)?;
    if out.len() > MAX_BYTES {
        return Err(OverrideError::TooLarge(path.to_path_buf()));
    }
    Ok(Some(out))
}

/// Temp + rename beside the file, 0600; a link or other non-file in the file's place is refused,
/// never replaced.
fn write_atomic(dir: &OwnedFd, name: &str, path: &Path, body: &[u8]) -> Result<()> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
            return Err(OverrideError::NotARegularFile(path.to_path_buf()));
        }
        Ok(_) | Err(Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    }
    let tmp = format!(
        ".{name}{TEMP_MARK}{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mode = Mode::RUSR | Mode::WUSR;
    let fd = rustix::fs::openat(dir, tmp.as_str(), flags, mode)?;
    let _ = rustix::fs::fchmod(&fd, mode);
    let mut f = File::from(fd);
    let renamed = f
        .write_all(body)
        .and_then(|()| f.sync_all())
        .map_err(OverrideError::from)
        .and_then(|()| rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(Into::into));
    if let Err(e) = renamed {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
        return Err(e);
    }
    let _ = rustix::fs::fsync(dir);
    Ok(())
}

// ---------------------------------------------------------------- index

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexLine {
    n: u32,
    proposal: String,
    entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Index {
    /// The next entry number (numbers are never reused after a remove).
    next: u32,
    lines: Vec<IndexLine>,
}

fn is_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse_index(bytes: &[u8]) -> std::result::Result<Index, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
    let mut lines = text.lines();
    if lines.next() != Some(INDEX_MAGIC) {
        return Err("not an index vr-ide wrote".into());
    }
    let next = lines
        .next()
        .and_then(|l| l.strip_prefix("next "))
        .and_then(|n| n.parse::<u32>().ok())
        .ok_or("no `next` line")?;
    let mut out = Index {
        next,
        lines: Vec::new(),
    };
    for l in lines {
        let parts: Vec<&str> = l.split(' ').collect();
        let [id, proposal, entry] = parts[..] else {
            return Err(format!("bad line {l:?}"));
        };
        let n = id
            .strip_prefix("OVR-")
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| *n > 0 && *n < next)
            .ok_or_else(|| format!("bad entry id {id:?}"))?;
        if !is_hash(proposal) || !is_hash(entry) {
            return Err(format!("bad hash on OVR-{n}"));
        }
        if out.lines.iter().any(|x| x.n == n) {
            return Err(format!("OVR-{n} listed twice"));
        }
        out.lines.push(IndexLine {
            n,
            proposal: proposal.into(),
            entry: entry.into(),
        });
    }
    Ok(out)
}

fn render_index(idx: &Index) -> String {
    let mut s = format!("{INDEX_MAGIC}\nnext {}\n", idx.next);
    for l in &idx.lines {
        s.push_str(&format!("OVR-{} {} {}\n", l.n, l.proposal, l.entry));
    }
    s
}

fn read_index(dir: &OwnedFd, team: &Path) -> Result<Index> {
    match read_capped(dir, INDEX_FILE, &team.join(INDEX_FILE))? {
        None => Ok(Index {
            next: 1,
            lines: Vec::new(),
        }),
        Some(b) => parse_index(&b).map_err(OverrideError::BadIndex),
    }
}

// ---------------------------------------------------------------- entries

/// One `## OVR-` block of `overrides.md`, its text ending in exactly one newline.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    /// `None`: the heading has no usable number.
    n: Option<u32>,
    text: String,
}

/// The entry number of a `## OVR-<n> (` heading.
fn heading_number(line: &str) -> Option<u32> {
    let rest = line.strip_prefix(ENTRY_MARK)?;
    let digits = rest.split_once(" (")?.0;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A number no real index reaches is not an entry: a hand-added huge one must not feed `next`.
    digits.parse().ok().filter(|n| *n <= MAX_ENTRY_NUMBER)
}

/// The blocks of `overrides.md` in file order; text before the first heading is not an entry.
fn split_blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut cur: Option<(Option<u32>, String)> = None;
    for line in text.split_inclusive('\n') {
        if line.starts_with(ENTRY_MARK) {
            if let Some((n, t)) = cur.take() {
                out.push(block(n, t));
            }
            cur = Some((heading_number(line), String::new()));
        }
        if let Some((_, t)) = &mut cur {
            t.push_str(line);
        }
    }
    if let Some((n, t)) = cur {
        out.push(block(n, t));
    }
    out
}

fn block(n: Option<u32>, text: String) -> Block {
    let mut text = text.trim_end_matches('\n').to_owned();
    text.push('\n');
    Block { n, text }
}

fn render_file(blocks: &[Block]) -> String {
    let mut s = PREAMBLE.to_owned();
    for b in blocks {
        s.push('\n');
        s.push_str(&b.text);
    }
    s
}

/// An entry the index vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub n: u32,
    /// The proposal's content hash this entry was applied from.
    pub proposal_hash: String,
    /// The entry as written (heading line first, one trailing newline).
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// No index line vouches for this exact text (added or changed by hand).
    NotInIndex,
    /// A second block with the number of an entry already kept.
    Duplicate,
    /// The heading carries no entry number.
    Malformed,
    /// Kept entries before it already fill the system-prompt cap.
    OverCap,
}

impl DropReason {
    /// What the Monitor view shows after `dropped:`.
    pub fn text(self) -> &'static str {
        match self {
            DropReason::NotInIndex => "hash not in index",
            DropReason::Duplicate => "duplicate entry number",
            DropReason::Malformed => "heading without an entry number",
            DropReason::OverCap => "over the 64 KiB system-prompt cap",
        }
    }
}

/// An entry left out of the snapshot, for the Monitor view (never dropped silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// The block's heading line, as written.
    pub heading: String,
    pub reason: DropReason,
}

/// What `overrides.md` holds, as the next leader start would get it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    pub kept: Vec<Entry>,
    pub dropped: Vec<Dropped>,
}

impl Listing {
    /// The snapshot text: the kept entries, one blank line apart.
    pub fn snapshot_text(&self) -> String {
        self.kept
            .iter()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The leader's system-prompt text: [`HEADER`], a blank line, the snapshot text. [`list`] keeps
/// it within [`MAX_BYTES`].
pub fn system_prompt(snapshot: &str) -> String {
    format!("{HEADER}\n\n{snapshot}")
}

/// Sorts the blocks into kept and dropped: kept only when an index line has the block's number
/// and the SHA-256 of its exact text, and the system-prompt text stays within [`MAX_BYTES`].
fn sort_blocks(blocks: Vec<Block>, idx: &Index) -> Listing {
    let mut out = Listing::default();
    let mut size = HEADER.len() + 2;
    for b in blocks {
        let heading = b.text.lines().next().unwrap_or_default().to_owned();
        let drop = |out: &mut Listing, reason| {
            out.dropped.push(Dropped {
                heading: heading.clone(),
                reason,
            })
        };
        let Some(n) = b.n else {
            drop(&mut out, DropReason::Malformed);
            continue;
        };
        if out.kept.iter().any(|e| e.n == n) {
            drop(&mut out, DropReason::Duplicate);
            continue;
        }
        let digest = sha256_hex(b.text.as_bytes());
        let Some(line) = idx.lines.iter().find(|l| l.n == n && l.entry == digest) else {
            drop(&mut out, DropReason::NotInIndex);
            continue;
        };
        let add = b.text.len() + usize::from(!out.kept.is_empty());
        if size + add > MAX_BYTES {
            drop(&mut out, DropReason::OverCap);
            continue;
        }
        size += add;
        out.kept.push(Entry {
            n,
            proposal_hash: line.proposal.clone(),
            text: b.text,
        });
    }
    out
}

fn read_blocks(dir: &OwnedFd, team: &Path) -> Result<Vec<Block>> {
    let path = team.join(OVERRIDES_FILE);
    match read_capped(dir, OVERRIDES_FILE, &path)? {
        None => Ok(Vec::new()),
        Some(b) => {
            let text = String::from_utf8(b).map_err(|_| OverrideError::NotARegularFile(path))?;
            Ok(split_blocks(&text))
        }
    }
}

/// The overrides as the next leader start gets them (the Monitor view lists both parts). A
/// missing `<state>/team` or file is an empty listing; nothing is created.
pub fn list(state: &Path) -> Result<Listing> {
    let team = state.join(TEAM_DIR);
    let Some(dir) = open_team(state, false)? else {
        return Ok(Listing::default());
    };
    let idx = read_index(&dir, &team)?;
    let blocks = read_blocks(&dir, &team)?;
    Ok(sort_blocks(blocks, &idx))
}

// ---------------------------------------------------------------- append (D2 apply)

/// One approved override: the in-memory approval, the stored body it was given for, the D2 base
/// (the run's pinned snapshot commit) and what vr-ide puts in the entry heading.
pub struct D2Apply<'a> {
    pub approval: &'a UserApproval,
    pub stored: &'a Proposal,
    pub base: &'a dyn BaseSource,
    pub ctx: &'a ProposalContext<'a>,
    /// The findings the proposal cites (their evidence line ids go into the entry).
    pub findings: &'a [Finding],
    /// Approval time as shown: `YYYY-MM-DD HH:MM`.
    pub at: &'a str,
    /// Origin repo key ([`super::mon_store::repo_key`]).
    pub origin: &'a str,
}

/// What [`apply_d2`] wrote.
#[derive(Debug)]
pub struct Appended {
    pub n: u32,
    pub entry: String,
    /// The proposal file for porting; an error here leaves the entry in place.
    pub proposal_file: std::result::Result<PathBuf, String>,
}

fn check_at(at: &str) -> Result<()> {
    let b = at.as_bytes();
    let ok = b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    if ok {
        Ok(())
    } else {
        Err(OverrideError::BadField("approval time", at.into()))
    }
}

fn check_origin(origin: &str) -> Result<()> {
    let ok = origin.len() == 16 && origin.bytes().all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(())
    } else {
        Err(OverrideError::BadField("origin repo key", origin.into()))
    }
}

fn check_id(id: &str) -> Result<()> {
    let ok = id
        .strip_prefix("P-")
        .is_some_and(|n| !n.is_empty() && n.len() <= 9 && n.bytes().all(|b| b.is_ascii_digit()));
    if ok {
        Ok(())
    } else {
        Err(OverrideError::BadField("proposal id", id.into()))
    }
}

/// D2: re-checks the approval against the stored body on the D2 base (hash, blobs, full
/// validation; SEC-M4), then appends `OVR-<n>` to `overrides.md`, lists it in the index and writes
/// the proposal file for porting. Only a text proposal approved for the override destination;
/// the same body twice is refused. Under the overrides lock; the index is written first and put
/// back when the entry cannot be written, so a failure never leaves an entry without its line.
pub fn apply_d2(state: &Path, a: &D2Apply<'_>) -> Result<Appended> {
    if a.approval.destination() != Destination::Override {
        return Err(OverrideError::NotOverride);
    }
    check_at(a.at)?;
    check_origin(a.origin)?;
    check_id(&a.stored.id)?;
    let v = check_approval(a.approval, a.stored, a.base, a.ctx).map_err(OverrideError::Approval)?;
    if v.proposal.kind != ProposalKind::Text || !v.code_reasons.is_empty() {
        return Err(OverrideError::NotText);
    }
    let team = state.join(TEAM_DIR);
    let dir = open_team(state, true)?.ok_or_else(|| OverrideError::NotADirectory(team.clone()))?;
    let _lock = lock(&dir, &team)?;
    let idx = read_index(&dir, &team)?;
    if let Some(l) = idx
        .lines
        .iter()
        .find(|l| l.proposal == v.proposal.content_hash)
    {
        return Err(OverrideError::AlreadyApplied(l.n));
    }
    let mut blocks = read_blocks(&dir, &team)?;
    // A number a hand-added block already shows is not given out again.
    let n = blocks
        .iter()
        .filter_map(|b| b.n)
        .map(|n| n.saturating_add(1))
        .fold(idx.next.max(1), u32::max);
    let header = OverrideHeader {
        n,
        at: a.at,
        origin: a.origin,
    };
    let entry = block(Some(n), render_override(&header, &v, a.findings));
    let digest = sha256_hex(entry.text.as_bytes());
    blocks.push(entry.clone());
    let body = render_file(&blocks);
    // The file and the leader's system-prompt text both stay within the cap.
    if body.len() + HEADER.len() + 2 > MAX_BYTES {
        return Err(OverrideError::TooLarge(team.join(OVERRIDES_FILE)));
    }
    let mut next = idx.clone();
    next.next = n
        .checked_add(1)
        .ok_or_else(|| OverrideError::BadField("entry number", n.to_string()))?;
    next.lines.push(IndexLine {
        n,
        proposal: v.proposal.content_hash.clone(),
        entry: digest,
    });
    write_atomic(
        &dir,
        INDEX_FILE,
        &team.join(INDEX_FILE),
        render_index(&next).as_bytes(),
    )?;
    if let Err(e) = write_atomic(
        &dir,
        OVERRIDES_FILE,
        &team.join(OVERRIDES_FILE),
        body.as_bytes(),
    ) {
        let _ = write_atomic(
            &dir,
            INDEX_FILE,
            &team.join(INDEX_FILE),
            render_index(&idx).as_bytes(),
        );
        return Err(e);
    }
    let proposal_file =
        write_proposal_file(&dir, &team, &v.proposal, n, a, &entry.text).map_err(|e| e.to_string());
    Ok(Appended {
        n,
        entry: entry.text,
        proposal_file,
    })
}

/// Removes entry `OVR-<n>` (every block with that number) and its index line; the next leader
/// start no longer gets it. False when neither was there.
pub fn remove(state: &Path, n: u32) -> Result<bool> {
    let team = state.join(TEAM_DIR);
    let Some(dir) = open_team(state, false)? else {
        return Ok(false);
    };
    let _lock = lock(&dir, &team)?;
    let idx = read_index(&dir, &team)?;
    let blocks = read_blocks(&dir, &team)?;
    let mut next = idx.clone();
    next.lines.retain(|l| l.n != n);
    let kept: Vec<Block> = blocks.iter().filter(|b| b.n != Some(n)).cloned().collect();
    if next == idx && kept.len() == blocks.len() {
        return Ok(false);
    }
    write_atomic(
        &dir,
        INDEX_FILE,
        &team.join(INDEX_FILE),
        render_index(&next).as_bytes(),
    )?;
    if let Err(e) = write_atomic(
        &dir,
        OVERRIDES_FILE,
        &team.join(OVERRIDES_FILE),
        render_file(&kept).as_bytes(),
    ) {
        let _ = write_atomic(
            &dir,
            INDEX_FILE,
            &team.join(INDEX_FILE),
            render_index(&idx).as_bytes(),
        );
        return Err(e);
    }
    Ok(true)
}

// ---------------------------------------------------------------- proposal file

/// A tilde fence longer than any tilde run that starts a line of `text`.
fn fence_for(text: &str) -> String {
    let longest = text
        .lines()
        .map(|l| l.trim_start().bytes().take_while(|b| *b == b'~').count())
        .max()
        .unwrap_or(0);
    "~".repeat(longest.max(3) + 1)
}

fn proposal_text(p: &Proposal, n: u32, a: &D2Apply<'_>, entry: &str) -> String {
    let mut s = format!(
        "# Proposal {} (override OVR-{n}, {}, origin {})\n\n\
         Content hash: {}\n\
         Port it to the ai-dev-team repository as a D1 proposal: apply each edit to its target \
         there; then remove OVR-{n}.\n",
        p.id, a.at, a.origin, p.content_hash
    );
    for (i, e) in p.edits.iter().enumerate() {
        let (fo, fn_) = (fence_for(&e.old), fence_for(&e.new));
        s.push_str(&format!(
            "\n## Edit {}: {}\n\n### Old\n\n{fo}text\n{}\n{fo}\n\n### New\n\n{fn_}text\n{}\n{fn_}\n",
            i + 1,
            e.target,
            e.old.trim_end_matches('\n'),
            e.new.trim_end_matches('\n'),
        ));
    }
    let fe = fence_for(entry);
    s.push_str(&format!("\n## Override entry\n\n{fe}text\n{}{fe}\n", entry));
    s
}

/// `<state>/team/proposals/<YYYYMMDD-HHMM>-<id>.md`, created new (0600, never through a link);
/// a name already taken gets `-2` … `-9`.
fn write_proposal_file(
    team_fd: &OwnedFd,
    team: &Path,
    p: &Proposal,
    n: u32,
    a: &D2Apply<'_>,
    entry: &str,
) -> Result<PathBuf> {
    let path = team.join(PROPOSALS_DIR);
    let dir = open_dir_at(team_fd, PROPOSALS_DIR, &path, true)?
        .ok_or_else(|| OverrideError::NotADirectory(path.clone()))?;
    let stamp: String = a.at.chars().filter(char::is_ascii_digit).collect();
    let stem = format!("{}-{}-{}", &stamp[..8], &stamp[8..], p.id);
    let body = proposal_text(p, n, a, entry);
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mode = Mode::RUSR | Mode::WUSR;
    for k in 1..=9 {
        let name = if k == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem}-{k}.md")
        };
        let fd = match rustix::fs::openat(&dir, name.as_str(), flags, mode) {
            Ok(fd) => fd,
            Err(Errno::EXIST) => continue,
            Err(e) => return Err(e.into()),
        };
        let _ = rustix::fs::fchmod(&fd, mode);
        let mut f = File::from(fd);
        if let Err(e) = f.write_all(body.as_bytes()).and_then(|()| f.sync_all()) {
            let _ = rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
            return Err(e.into());
        }
        return Ok(path.join(name));
    }
    Err(OverrideError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("{}: every name for {stem} is taken", path.display()),
    )))
}

// ---------------------------------------------------------------- per-start snapshot

/// A leader start's snapshot file (0400); dropping it removes the file (the session closed or
/// started again with a new one).
#[derive(Debug)]
pub struct SnapshotFile {
    path: PathBuf,
}

impl SnapshotFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SnapshotFile {
    fn drop(&mut self) {
        // remove_file never follows a link.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A start id usable in a file name: letters, digits, `.`, `_`, `-`, not starting with `.`.
fn usable_sid(sid: &str) -> bool {
    !sid.is_empty()
        && sid.len() <= 64
        && !sid.starts_with('.')
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Writes `<run>/<sid>-overrides.md` (0400) holding `text`: the run folder must be 0700 and ours
/// ([`super::mcp::check_run_dir`]); created exclusive and never through a link (a leftover of the
/// same name is unlinked first). A copy: changing it changes nothing vr-ide reads.
pub fn write_snapshot(run: &Path, sid: &str, text: &str) -> Result<SnapshotFile> {
    if !usable_sid(sid) {
        return Err(OverrideError::BadField("start id", sid.into()));
    }
    super::mcp::check_run_dir(run).map_err(|_| OverrideError::NotADirectory(run.to_path_buf()))?;
    let dir = rustix::fs::open(
        run,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
        Mode::empty(),
    )
    .map_err(|_| OverrideError::NotADirectory(run.to_path_buf()))?;
    let name = format!("{sid}{SNAPSHOT_SUFFIX}");
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(&dir, name.as_str(), flags, Mode::RUSR) {
        Err(Errno::EXIST) => {
            let _ = rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
            rustix::fs::openat(&dir, name.as_str(), flags, Mode::RUSR)
        }
        r => r,
    }?;
    let file = SnapshotFile {
        path: run.join(&name),
    };
    rustix::fs::fchmod(&fd, Mode::RUSR)?;
    let mut f = File::from(fd);
    f.write_all(text.as_bytes()).and_then(|()| f.sync_all())?;
    Ok(file)
}

/// What a native leader start gets (AC-M12): the system-prompt text and the snapshot file when
/// at least one entry is kept; the dropped ones for the log and the Monitor view.
#[derive(Debug, Default)]
pub struct ForLeader {
    pub prompt: Option<String>,
    pub snapshot: Option<SnapshotFile>,
    pub dropped: Vec<Dropped>,
    /// Why the overrides could not be read or the snapshot not written.
    pub error: Option<String>,
    /// (number, proposal hash) of each entry in `prompt`: the leader's monitor_status baseline
    /// is this listing, not a later re-read.
    pub kept: Vec<(u32, String)>,
}

/// The overrides for a native leader starting now, written as `<run>/<sid>-overrides.md`. A
/// listing that cannot be read gives nothing (the leader starts without overrides, with the
/// reason in `error`); a snapshot that cannot be written still gives the system-prompt text.
pub fn for_leader(state: &Path, run: &Path, sid: &str) -> ForLeader {
    let listing = match list(state) {
        Ok(l) => l,
        Err(e) => {
            return ForLeader {
                error: Some(e.to_string()),
                ..ForLeader::default()
            };
        }
    };
    let mut out = ForLeader {
        dropped: listing.dropped.clone(),
        kept: listing
            .kept
            .iter()
            .map(|e| (e.n, e.proposal_hash.clone()))
            .collect(),
        ..ForLeader::default()
    };
    if listing.kept.is_empty() {
        return out;
    }
    let text = listing.snapshot_text();
    match write_snapshot(run, sid, &text) {
        Ok(f) => out.snapshot = Some(f),
        Err(e) => out.error = Some(e.to_string()),
    }
    out.prompt = Some(system_prompt(&text));
    out
}

#[cfg(test)]
#[path = "mon_override_tests.rs"]
pub(crate) mod tests;
