//! Every size cap of the wire contract, and the one field-bound table (SEC-R6, plan P-6).
//!
//! Each variable-size field (byte string, text, list) has exactly one row in [`FIELDS`]. Bounds are
//! enforced by [`Bounded::check`] right after decode and before encode, so a sender learns of an
//! oversized value before it reaches the wire and a receiver never acts on one. List lengths are
//! also enforced while decoding ([`de_list`]), so a hostile count cannot make the decoder allocate
//! past the bound. Fixed-size fields (integers, flags, hashes, ids) are bounded by their type.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, de};

use crate::ProtoError;
use crate::msg::{
    DirEntry, Event, FsWire, MatchWire, PathProbe, Program, QueryWire, Request, Response, RpcError,
    WatchItem,
};

/// Largest frame body (plan: `len` 0..=262144). Stricter than the threat model's 16 MiB ceiling;
/// file contents travel as chunked Data frames.
pub const MAX_BODY: usize = 262_144;
/// Largest Data frame body.
pub const MAX_DATA: usize = 65_536;
/// Output credit a PTY stream starts with (bytes the server may send before a `Credit`).
pub const INITIAL_PTY_CREDIT: u32 = 262_144;
/// Input credit a PTY stream starts with: Data bytes the client may send before the server
/// grants more with `InputCredit`. The server grants bytes back only once they are written to
/// the PTY, so what it holds for a program that reads nothing stays under this.
pub const INITIAL_PTY_INPUT_CREDIT: u32 = 262_144;
/// Streams open at once per connection (PTY and watch streams count).
pub const MAX_STREAMS: usize = 64;
/// PTYs (terminals and agents) open at once.
pub const MAX_PTYS: usize = 16;
/// Largest file the helper reads or writes (D36 Q8).
pub const MAX_FILE: u64 = 16 * 1024 * 1024;
/// Bytes the client drops before the start marker before it gives up (SEC-R5).
pub const PRE_MARKER_MAX: usize = 64 * 1024;
/// Last pre-marker bytes kept for the "Details" view (the client sanitizes them, SEC-R10).
pub const PRE_MARKER_TAIL: usize = 4 * 1024;

pub const PATH_MAX: usize = 4096;
pub const NAME_MAX: usize = 255;
pub const TEXT_MAX: usize = 256;
pub const TOOL_NAME_MAX: usize = 64;
pub const ARG_MAX: usize = 4096;
/// A search hit's line text; the sender cuts longer lines on a char boundary.
pub const LINE_TEXT_MAX: usize = 4096;
pub const GIT_STDIN_MAX: usize = 1024 * 1024;
pub const GIT_STDERR_MAX: usize = 64 * 1024;
pub const DELETE_MAX: usize = 1024;
pub const WATCH_ITEMS_MAX: usize = 1024;
pub const ROOTS_MAX: usize = 64;
pub const GIT_ARGS_MAX: usize = 64;
pub const GIT_PROBE_MAX: usize = 256;
pub const WHICH_MAX: usize = 8;
pub const AGENT_ARGS_MAX: usize = 64;
pub const ENV_MAX: usize = 32;
pub const SEARCH_ERRORS_MAX: usize = 32;
/// Entries per DirBatch / Files event; the sender also splits by bytes to fit one frame.
pub const BATCH_MAX: usize = 16_384;
/// Hits per SearchBatch event.
pub const SEARCH_BATCH_MAX: usize = 4096;

/// What a field must satisfy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Absolute path: starts with `/`, 1..=4096 bytes, no NUL.
    Path,
    /// Workspace-relative path: ≤ 4096 bytes, no NUL, no leading `/`, no empty, `.` or `..`
    /// component; empty means the root itself. Containment is still decided by the helper.
    Rel,
    /// One directory entry name: 1..=255 bytes, no NUL or `/`, not `.` or `..`.
    Name,
    /// UTF-8 text of at most this many bytes.
    Text(usize),
    /// Argument or value bytes for a program: at most this many bytes, no NUL.
    Arg(usize),
    /// Opaque bytes of at most this many.
    Bytes(usize),
    /// Program name looked up on the server: `[a-z0-9._-]{1,64}`.
    ToolName,
    /// Environment variable name: 1..=256 bytes, no NUL or `=`.
    EnvName,
    /// List of at most this many items.
    Items(usize),
    /// Byte range into the line text: `start <= end <= len`, both on char boundaries.
    Range,
}

/// One row of the bound table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldBound {
    pub field: &'static str,
    pub rule: Rule,
}

macro_rules! bounds {
    ($($id:ident = $field:literal : $rule:expr;)*) => {
        $(pub const $id: FieldBound = FieldBound { field: $field, rule: $rule };)*
        /// The field-bound table: every variable-size field of the contract, once.
        pub const FIELDS: &[FieldBound] = &[$($id),*];
    };
}

bounds! {
    HELLO_CLIENT = "Request::Hello.client": Rule::Text(TEXT_MAX);
    OPEN_ROOT_PATH = "Request::OpenRoot.path": Rule::Path;
    BROWSE_DIR = "Request::Browse.dir": Rule::Path;
    LIST_REL = "Request::List.rel": Rule::Rel;
    STAT_REL = "Request::Stat.rel": Rule::Rel;
    HASH_REL = "Request::Hash.rel": Rule::Rel;
    READ_REL = "Request::Read.rel": Rule::Rel;
    WRITE_REL = "Request::Write.rel": Rule::Rel;
    CREATE_REL = "Request::Create.rel": Rule::Rel;
    RENAME_FROM = "Request::Rename.from": Rule::Rel;
    RENAME_TO = "Request::Rename.to": Rule::Rel;
    COPY_FROM = "Request::Copy.from": Rule::Rel;
    COPY_TO = "Request::Copy.to": Rule::Rel;
    DELETE_RELS = "Request::Delete.rels": Rule::Items(DELETE_MAX);
    DELETE_REL = "Request::Delete.rels[]": Rule::Rel;
    WATCH_SET_ITEMS = "Request::WatchSet.add+remove": Rule::Items(WATCH_ITEMS_MAX);
    WATCH_ITEM_REL = "WatchItem.rel": Rule::Rel;
    SEARCH_ROOTS = "Request::Search.roots": Rule::Items(ROOTS_MAX);
    SEARCH_SCOPE_REL = "Request::Search.scope.rel": Rule::Rel;
    QUERY_PATTERN = "QueryWire.pattern": Rule::Text(TEXT_MAX);
    FILE_LIST_ROOTS = "Request::FileList.roots": Rule::Items(ROOTS_MAX);
    GIT_RUN_CWD = "Request::GitRun.cwd": Rule::Path;
    GIT_RUN_ARGS = "Request::GitRun.args": Rule::Items(GIT_ARGS_MAX);
    GIT_RUN_ARG = "Request::GitRun.args[]": Rule::Arg(ARG_MAX);
    GIT_RUN_STDIN = "Request::GitRun.stdin": Rule::Bytes(GIT_STDIN_MAX);
    GIT_PROBE_PATHS = "Request::GitProbe.paths": Rule::Items(GIT_PROBE_MAX);
    GIT_PROBE_PATH = "Request::GitProbe.paths[]": Rule::Path;
    WHICH_NAMES = "Request::Which.names": Rule::Items(WHICH_MAX);
    WHICH_NAME = "Request::Which.names[]": Rule::ToolName;
    PTY_OPEN_REL = "Request::PtyOpen.rel": Rule::Rel;
    AGENT_ARGS = "Program::Agent.args": Rule::Items(AGENT_ARGS_MAX);
    AGENT_ARG = "Program::Agent.args[]": Rule::Arg(ARG_MAX);
    PTY_ENV = "Request::PtyOpen.env": Rule::Items(ENV_MAX);
    PTY_ENV_NAME = "Request::PtyOpen.env[].name": Rule::EnvName;
    PTY_ENV_VALUE = "Request::PtyOpen.env[].value": Rule::Arg(ARG_MAX);
    WELCOME_SERVER = "Response::Welcome.server": Rule::Text(TEXT_MAX);
    WELCOME_OS = "Response::Welcome.os": Rule::Text(TEXT_MAX);
    WELCOME_ARCH = "Response::Welcome.arch": Rule::Text(TEXT_MAX);
    WELCOME_USER = "Response::Welcome.user": Rule::Text(TEXT_MAX);
    WELCOME_HOST = "Response::Welcome.host": Rule::Text(TEXT_MAX);
    WELCOME_HOME = "Response::Welcome.home": Rule::Path;
    WELCOME_SHELL = "Response::Welcome.shell": Rule::Path;
    WELCOME_GIT = "Response::Welcome.git": Rule::Text(TEXT_MAX);
    ROOT_REAL = "Response::Root.real": Rule::Path;
    DELETED = "Response::Deleted": Rule::Items(DELETE_MAX);
    SEARCH_DONE_ERRORS = "Response::SearchDone.errors": Rule::Items(SEARCH_ERRORS_MAX);
    SEARCH_DONE_ERROR = "Response::SearchDone.errors[]": Rule::Text(TEXT_MAX);
    GIT_DONE_STDERR = "Response::GitDone.stderr": Rule::Bytes(GIT_STDERR_MAX);
    PROBES = "Response::Probes": Rule::Items(GIT_PROBE_MAX);
    PROBE_HEAD = "PathProbe.head": Rule::Text(TEXT_MAX);
    FOUND = "Response::Found": Rule::Items(WHICH_MAX);
    FOUND_PATH = "Response::Found[]": Rule::Path;
    DIR_BATCH = "Event::DirBatch": Rule::Items(BATCH_MAX);
    DIR_ENTRY_NAME = "DirEntry.name": Rule::Name;
    FS_REL = "FsWire.rel": Rule::Rel;
    FS_ERROR = "FsWire::Error": Rule::Text(TEXT_MAX);
    SEARCH_BATCH = "Event::SearchBatch": Rule::Items(SEARCH_BATCH_MAX);
    MATCH_REL = "MatchWire.rel": Rule::Rel;
    MATCH_LINE_TEXT = "MatchWire.line_text": Rule::Text(LINE_TEXT_MAX);
    MATCH_RANGE = "MatchWire.range": Rule::Range;
    FILES = "Event::Files": Rule::Items(BATCH_MAX);
    FILES_REL = "Event::Files[].rel": Rule::Rel;
    OUTSIDE_TARGET = "RpcError::OutsideRoot.target": Rule::Arg(PATH_MAX);
    BUSY_MSG = "RpcError::Busy": Rule::Text(TEXT_MAX);
    BAD_REQUEST_MSG = "RpcError::BadRequest": Rule::Text(TEXT_MAX);
    IO_MSG = "RpcError::Io.msg": Rule::Text(TEXT_MAX);
}

fn rel_ok(b: &[u8]) -> bool {
    b.len() <= PATH_MAX
        && (b.is_empty()
            || (!b.contains(&0)
                && b.split(|&c| c == b'/')
                    .all(|c| !matches!(c, b"" | b"." | b".."))))
}

fn tool_ok(s: &str) -> bool {
    (1..=TOOL_NAME_MAX).contains(&s.len())
        && s.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
        })
}

/// Checks bytes against a byte rule of `f`.
pub fn check_bytes(f: &FieldBound, b: &[u8]) -> Result<(), ProtoError> {
    let ok = match f.rule {
        Rule::Path => {
            (1..=PATH_MAX).contains(&b.len()) && b.first() == Some(&b'/') && !b.contains(&0)
        }
        Rule::Rel => rel_ok(b),
        Rule::Name => {
            (1..=NAME_MAX).contains(&b.len())
                && !b.iter().any(|&c| c == 0 || c == b'/')
                && b != b"."
                && b != b".."
        }
        Rule::Arg(n) => b.len() <= n && !b.contains(&0),
        Rule::Bytes(n) => b.len() <= n,
        Rule::Text(_) | Rule::ToolName | Rule::EnvName | Rule::Items(_) | Rule::Range => false,
    };
    if ok {
        Ok(())
    } else {
        Err(ProtoError::Bound(f.field))
    }
}

/// Checks text against a text rule of `f`.
pub fn check_text(f: &FieldBound, s: &str) -> Result<(), ProtoError> {
    let ok = match f.rule {
        Rule::Text(n) => s.len() <= n,
        Rule::ToolName => tool_ok(s),
        Rule::EnvName => {
            (1..=TEXT_MAX).contains(&s.len()) && !s.bytes().any(|c| c == 0 || c == b'=')
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(ProtoError::Bound(f.field))
    }
}

/// Checks a list length against an `Items` rule of `f`.
pub fn check_count(f: &FieldBound, n: usize) -> Result<(), ProtoError> {
    match f.rule {
        Rule::Items(max) if n <= max => Ok(()),
        _ => Err(ProtoError::Bound(f.field)),
    }
}

fn check_range(f: &FieldBound, text: &str, (start, end): (u32, u32)) -> Result<(), ProtoError> {
    let (s, e) = (start as usize, end as usize);
    if s <= e && e <= text.len() && text.is_char_boundary(s) && text.is_char_boundary(e) {
        Ok(())
    } else {
        Err(ProtoError::Bound(f.field))
    }
}

fn each_bytes(list: &[Vec<u8>], count: &FieldBound, item: &FieldBound) -> Result<(), ProtoError> {
    check_count(count, list.len())?;
    list.iter().try_for_each(|b| check_bytes(item, b))
}

/// A value whose fields are checked against [`FIELDS`].
pub trait Bounded {
    fn check(&self) -> Result<(), ProtoError>;
}

impl Bounded for Request {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Request::Hello { client, .. } => check_text(&HELLO_CLIENT, client),
            Request::OpenRoot { path } => check_bytes(&OPEN_ROOT_PATH, path),
            Request::CloseRoot { .. } | Request::Watch | Request::Shutdown => Ok(()),
            Request::Browse { dir, .. } => check_bytes(&BROWSE_DIR, dir),
            Request::List { rel, .. } => check_bytes(&LIST_REL, rel),
            Request::Stat { rel, .. } => check_bytes(&STAT_REL, rel),
            Request::Hash { rel, .. } => check_bytes(&HASH_REL, rel),
            Request::Read { rel, .. } => check_bytes(&READ_REL, rel),
            Request::Write { rel, .. } => check_bytes(&WRITE_REL, rel),
            Request::Create { rel, .. } => check_bytes(&CREATE_REL, rel),
            Request::Rename { from, to, .. } => {
                check_bytes(&RENAME_FROM, from)?;
                check_bytes(&RENAME_TO, to)
            }
            Request::Copy { from, to, .. } => {
                check_bytes(&COPY_FROM, from)?;
                check_bytes(&COPY_TO, to)
            }
            Request::Delete { rels, .. } => each_bytes(rels, &DELETE_RELS, &DELETE_REL),
            Request::WatchSet { add, remove } => {
                check_count(&WATCH_SET_ITEMS, add.len().saturating_add(remove.len()))?;
                add.iter().chain(remove).try_for_each(WatchItem::check)
            }
            Request::Search {
                roots,
                scope,
                query,
            } => {
                check_count(&SEARCH_ROOTS, roots.len())?;
                if let Some((_, rel)) = scope {
                    check_bytes(&SEARCH_SCOPE_REL, rel)?;
                }
                query.check()
            }
            Request::FileList { roots } => check_count(&FILE_LIST_ROOTS, roots.len()),
            Request::GitRun {
                cwd, args, stdin, ..
            } => {
                check_bytes(&GIT_RUN_CWD, cwd)?;
                each_bytes(args, &GIT_RUN_ARGS, &GIT_RUN_ARG)?;
                stdin
                    .as_deref()
                    .map_or(Ok(()), |s| check_bytes(&GIT_RUN_STDIN, s))
            }
            Request::GitProbe { paths } => each_bytes(paths, &GIT_PROBE_PATHS, &GIT_PROBE_PATH),
            Request::Which { names } => {
                check_count(&WHICH_NAMES, names.len())?;
                names.iter().try_for_each(|n| check_text(&WHICH_NAME, n))
            }
            Request::PtyOpen {
                rel, program, env, ..
            } => {
                check_bytes(&PTY_OPEN_REL, rel)?;
                program.check()?;
                check_count(&PTY_ENV, env.len())?;
                env.iter().try_for_each(|(k, v)| {
                    check_text(&PTY_ENV_NAME, k)?;
                    check_bytes(&PTY_ENV_VALUE, v)
                })
            }
            Request::PtyResize { .. } | Request::PtySignal { .. } => Ok(()),
        }
    }
}

impl Bounded for WatchItem {
    fn check(&self) -> Result<(), ProtoError> {
        check_bytes(&WATCH_ITEM_REL, &self.rel)
    }
}

impl Bounded for QueryWire {
    fn check(&self) -> Result<(), ProtoError> {
        check_text(&QUERY_PATTERN, &self.pattern)
    }
}

impl Bounded for Program {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Program::Shell => Ok(()),
            Program::Agent { args, .. } => each_bytes(args, &AGENT_ARGS, &AGENT_ARG),
        }
    }
}

impl Bounded for Response {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Response::Welcome {
                server,
                os,
                arch,
                user,
                host,
                home,
                shell,
                git,
                ..
            } => {
                check_text(&WELCOME_SERVER, server)?;
                check_text(&WELCOME_OS, os)?;
                check_text(&WELCOME_ARCH, arch)?;
                check_text(&WELCOME_USER, user)?;
                check_text(&WELCOME_HOST, host)?;
                check_bytes(&WELCOME_HOME, home)?;
                check_bytes(&WELCOME_SHELL, shell)?;
                git.as_deref()
                    .map_or(Ok(()), |g| check_text(&WELCOME_GIT, g))
            }
            Response::Root { real, .. } => check_bytes(&ROOT_REAL, real),
            Response::Ok
            | Response::Dir { .. }
            | Response::Stat(_)
            | Response::Token(_)
            | Response::ReadDone { .. }
            | Response::Written { .. }
            | Response::FileListDone { .. }
            | Response::PtyExit { .. } => Ok(()),
            Response::Deleted(results) => {
                check_count(&DELETED, results.len())?;
                results
                    .iter()
                    .try_for_each(|r| r.as_ref().err().map_or(Ok(()), RpcError::check))
            }
            Response::SearchDone { errors, .. } => {
                check_count(&SEARCH_DONE_ERRORS, errors.len())?;
                errors
                    .iter()
                    .try_for_each(|e| check_text(&SEARCH_DONE_ERROR, e))
            }
            Response::GitDone { stderr, .. } => check_bytes(&GIT_DONE_STDERR, stderr),
            Response::Probes(probes) => {
                check_count(&PROBES, probes.len())?;
                probes.iter().flatten().try_for_each(PathProbe::check)
            }
            Response::Found(found) => {
                check_count(&FOUND, found.len())?;
                found
                    .iter()
                    .flatten()
                    .try_for_each(|p| check_bytes(&FOUND_PATH, p))
            }
        }
    }
}

impl Bounded for PathProbe {
    fn check(&self) -> Result<(), ProtoError> {
        self.head
            .as_deref()
            .map_or(Ok(()), |h| check_text(&PROBE_HEAD, h))
    }
}

impl Bounded for RpcError {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            RpcError::OutsideRoot { target } => check_bytes(&OUTSIDE_TARGET, target),
            RpcError::Busy(m) => check_text(&BUSY_MSG, m),
            RpcError::BadRequest(m) => check_text(&BAD_REQUEST_MSG, m),
            RpcError::Io { msg, .. } => check_text(&IO_MSG, msg),
            RpcError::NotFound
            | RpcError::Denied
            | RpcError::NotDir
            | RpcError::IsDir
            | RpcError::Exists
            | RpcError::NotRegular
            | RpcError::TooLarge { .. }
            | RpcError::BadPath
            | RpcError::Conflict { .. }
            | RpcError::ChangedWhileReading
            | RpcError::Unsupported
            | RpcError::Cancelled
            | RpcError::Timeout
            | RpcError::NoGit
            | RpcError::GitRefused
            | RpcError::NoTool
            | RpcError::Proto { .. } => Ok(()),
        }
    }
}

impl Bounded for Result<Response, RpcError> {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Ok(r) => r.check(),
            Err(e) => e.check(),
        }
    }
}

impl Bounded for Event {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Event::DirBatch(entries) => {
                check_count(&DIR_BATCH, entries.len())?;
                entries.iter().try_for_each(DirEntry::check)
            }
            Event::Fs(fs) => fs.check(),
            Event::SearchBatch(hits) => {
                check_count(&SEARCH_BATCH, hits.len())?;
                hits.iter().try_for_each(MatchWire::check)
            }
            Event::Files(files) => {
                check_count(&FILES, files.len())?;
                files
                    .iter()
                    .try_for_each(|(_, rel)| check_bytes(&FILES_REL, rel))
            }
            Event::PtyStarted { .. } | Event::PtyFg { .. } => Ok(()),
        }
    }
}

impl Bounded for DirEntry {
    fn check(&self) -> Result<(), ProtoError> {
        check_bytes(&DIR_ENTRY_NAME, &self.name)
    }
}

impl Bounded for FsWire {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            FsWire::Modified((_, r))
            | FsWire::Created((_, r))
            | FsWire::Removed((_, r))
            | FsWire::Rescan((_, r)) => check_bytes(&FS_REL, r),
            FsWire::Renamed((_, a), (_, b)) => {
                check_bytes(&FS_REL, a)?;
                check_bytes(&FS_REL, b)
            }
            FsWire::Error(m) => check_text(&FS_ERROR, m),
        }
    }
}

impl Bounded for MatchWire {
    fn check(&self) -> Result<(), ProtoError> {
        check_bytes(&MATCH_REL, &self.rel)?;
        check_text(&MATCH_LINE_TEXT, &self.line_text)?;
        check_range(&MATCH_RANGE, &self.line_text, self.range)
    }
}

/// Deserializes a list of at most `N` items, failing as soon as the input claims or holds more,
/// and never reserving more than `N` slots. Used through `#[serde(deserialize_with)]` on every
/// list field; `N` is the bound of that field's row in [`FIELDS`].
pub fn de_list<'de, D, T, const N: usize>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct ListVisitor<T, const N: usize>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for ListVisitor<T, N> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "a list of at most {N} items")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > N {
                return Err(de::Error::invalid_length(hint, &self));
            }
            let mut out = Vec::with_capacity(hint);
            while let Some(item) = seq.next_element()? {
                if out.len() == N {
                    return Err(de::Error::invalid_length(N.saturating_add(1), &self));
                }
                out.push(item);
            }
            Ok(out)
        }
    }

    d.deserialize_seq(ListVisitor::<T, N>(PhantomData))
}
