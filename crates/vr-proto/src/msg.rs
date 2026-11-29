//! The typed contract (plan `### Wire (vr-proto)`, D32 shape) and the typed frames built on it.
//!
//! Paths are bytes. A workspace path is `(root, rel)`: the root index from `Root`, and a relative
//! path checked by [`crate::limits::Rule::Rel`]; containment is decided by the helper after
//! resolution, never by the client's string (SEC-R11). No type here is recursive.

use std::io::Read;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::ProtoError;
use crate::frame::{self, Frame, Kind, Side};
use crate::limits::Bounded;

/// A workspace path on the wire: root index and relative path.
pub type RootRel = (u32, Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Must be the first request of a connection.
    Hello {
        proto: u16,
        client: String,
    },
    OpenRoot {
        path: Vec<u8>,
    },
    CloseRoot {
        root: u32,
    },
    /// Names and kinds of an absolute directory (folder picker); answered like `List`.
    Browse {
        dir: Vec<u8>,
        hidden: bool,
    },
    List {
        root: u32,
        rel: Vec<u8>,
        hidden: bool,
        ignored: bool,
    },
    Stat {
        root: u32,
        rel: Vec<u8>,
    },
    Hash {
        root: u32,
        rel: Vec<u8>,
    },
    Read {
        root: u32,
        rel: Vec<u8>,
        allow_outside: bool,
        max: u64,
    },
    Write {
        root: u32,
        rel: Vec<u8>,
        expect: Expect,
        save_id: [u8; 16],
        size: u64,
        sha256: [u8; 32],
        new_mode: Option<u32>,
    },
    Create {
        root: u32,
        rel: Vec<u8>,
        dir: bool,
    },
    Rename {
        root: u32,
        from: Vec<u8>,
        to_root: u32,
        to: Vec<u8>,
    },
    Copy {
        root: u32,
        from: Vec<u8>,
        to_root: u32,
        to: Vec<u8>,
    },
    /// Permanent, recursive (D35).
    Delete {
        root: u32,
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::DELETE_MAX }>"
        )]
        rels: Vec<Vec<u8>>,
    },
    /// Opens the watch stream; ends only by Cancel or the connection.
    Watch,
    WatchSet {
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::WATCH_ITEMS_MAX }>"
        )]
        add: Vec<WatchItem>,
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::WATCH_ITEMS_MAX }>"
        )]
        remove: Vec<WatchItem>,
    },
    Search {
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::ROOTS_MAX }>")]
        roots: Vec<u32>,
        scope: Option<RootRel>,
        query: QueryWire,
    },
    FileList {
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::ROOTS_MAX }>")]
        roots: Vec<u32>,
    },
    GitRun {
        cwd: Vec<u8>,
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::GIT_ARGS_MAX }>"
        )]
        args: Vec<Vec<u8>>,
        stdin: Option<Vec<u8>>,
        timeout_ms: u32,
        max_output: u64,
    },
    GitProbe {
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::GIT_PROBE_MAX }>"
        )]
        paths: Vec<Vec<u8>>,
    },
    Which {
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::WHICH_MAX }>")]
        names: Vec<String>,
    },
    PtyOpen {
        root: Option<u32>,
        rel: Vec<u8>,
        program: Program,
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::ENV_MAX }>")]
        env: Vec<(String, Vec<u8>)>,
        cols: u16,
        rows: u16,
        px: (u16, u16),
    },
    PtyResize {
        pty: u32,
        cols: u16,
        rows: u16,
        px: (u16, u16),
    },
    PtySignal {
        pty: u32,
        sig: PtySig,
    },
    Shutdown,
}

/// What a `Write` may replace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expect {
    /// The file as last seen.
    Token(Token),
    /// The name must not exist.
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
    pub mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub stamp: Stamp,
    pub sha256: [u8; 32],
}

/// What a PTY runs. Only the login shell or one of the known agents (SEC-R18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    Shell,
    Agent {
        tool: AgentTool,
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::AGENT_ARGS_MAX }>"
        )]
        args: Vec<Vec<u8>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentTool {
    Claude,
    Codex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtySig {
    Hup,
    Kill,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchItem {
    pub root: u32,
    pub rel: Vec<u8>,
    pub mode: WatchMode,
}

/// `Path` = vr-core `Watcher::watch` (a file, or a directory recursively);
/// `Dir` = `Watcher::watch_dir` (one directory's own entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchMode {
    Path,
    Dir,
}

/// vr-search `Query` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryWire {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

impl QueryWire {
    /// A case-sensitive literal search.
    pub fn literal(pattern: &str) -> Self {
        QueryWire {
            pattern: pattern.to_owned(),
            regex: false,
            case_sensitive: true,
            whole_word: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Welcome {
        proto: u16,
        server: String,
        os: String,
        arch: String,
        user: String,
        uid: u32,
        host: String,
        home: Vec<u8>,
        shell: Vec<u8>,
        install_id: [u8; 16],
        git: Option<String>,
    },
    /// `dev`/`ino` of the resolved root: the reconnect fence compares them (SEC-R16).
    Root {
        root: u32,
        real: Vec<u8>,
        dev: u64,
        ino: u64,
    },
    Ok,
    /// Ends `List` / `Browse`; the entries came before as `Event::DirBatch`.
    Dir {
        truncated: bool,
    },
    Stat(FileStat),
    Token(Token),
    ReadDone {
        token: Token,
        outside: bool,
    },
    Written {
        token: Token,
    },
    Deleted(
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::DELETE_MAX }>"
        )]
        Vec<Result<(), RpcError>>,
    ),
    SearchDone {
        files: u64,
        matches: u64,
        elapsed_ms: u64,
        truncated: bool,
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::SEARCH_ERRORS_MAX }>"
        )]
        errors: Vec<String>,
    },
    FileListDone {
        truncated: bool,
    },
    GitDone {
        code: i32,
        stderr: Vec<u8>,
        truncated: bool,
    },
    Probes(
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::GIT_PROBE_MAX }>"
        )]
        Vec<Option<PathProbe>>,
    ),
    Found(
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::WHICH_MAX }>")]
        Vec<Option<Vec<u8>>>,
    ),
    PtyExit {
        code: Option<i32>,
        signal: Option<i32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub kind: EntryKind,
    pub stamp: Stamp,
}

/// Kind of a directory entry or stat target, as vr-fs `NodeKind` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    File,
    Dir,
    Link(LinkTo),
    /// FIFO, socket or device: listed, never read.
    Other,
}

/// Where a symlink leads, as vr-fs `SymlinkTarget`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkTo {
    File,
    Dir,
    Loop,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathProbe {
    pub is_dir: bool,
    pub len: u64,
    pub mtime_ns: i128,
    /// Text of a file named `HEAD` only.
    pub head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// Entries of `List` and `Browse`.
    DirBatch(
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::BATCH_MAX }>")]
        Vec<DirEntry>,
    ),
    Fs(FsWire),
    SearchBatch(
        #[serde(
            deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::SEARCH_BATCH_MAX }>"
        )]
        Vec<MatchWire>,
    ),
    Files(
        #[serde(deserialize_with = "crate::limits::de_list::<_, _, { crate::limits::BATCH_MAX }>")]
        Vec<RootRel>,
    ),
    PtyStarted {
        pid: u32,
    },
    PtyFg {
        shell: bool,
        pgid: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: Vec<u8>,
    pub kind: EntryKind,
    pub ignored: bool,
}

/// vr-core `FsEvent` with paths as `(root, rel)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsWire {
    Modified(RootRel),
    Created(RootRel),
    Removed(RootRel),
    Renamed(RootRel, RootRel),
    Rescan(RootRel),
    Error(String),
}

/// vr-search `ProjectMatch` on the wire; `range` is a byte range into `line_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchWire {
    pub root: u32,
    pub rel: Vec<u8>,
    pub line: u64,
    pub col: u32,
    pub line_text: String,
    pub range: (u32, u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RpcError {
    NotFound,
    Denied,
    NotDir,
    IsDir,
    Exists,
    NotRegular,
    TooLarge {
        size: u64,
        max: u64,
    },
    OutsideRoot {
        target: Vec<u8>,
    },
    BadPath,
    Conflict {
        current: Option<Stamp>,
    },
    ChangedWhileReading,
    Busy(String),
    Unsupported,
    Cancelled,
    Timeout,
    NoGit,
    GitRefused,
    NoTool,
    Proto {
        server: u16,
    },
    /// `msg` never holds file content.
    Io {
        kind: u8,
        msg: String,
    },
    BadRequest(String),
}

/// A frame the client sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMsg {
    Req { stream: u32, req: Request },
    Data { stream: u32, data: Vec<u8> },
    End { stream: u32 },
    Cancel { stream: u32 },
    Credit { stream: u32, bytes: u32 },
    Ping(u64),
}

/// A frame the server sends: answers and events on streams the client opened (SEC-R7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMsg {
    Res {
        stream: u32,
        res: Result<Response, RpcError>,
    },
    Evt {
        stream: u32,
        evt: Event,
    },
    Data {
        stream: u32,
        data: Vec<u8>,
    },
    End {
        stream: u32,
    },
    Pong(u64),
    /// `bytes` more PTY input the client may send on `stream` (a grant, never a request).
    InputCredit {
        stream: u32,
        bytes: u32,
    },
}

fn to_body<T: Serialize + Bounded>(v: &T) -> Result<Vec<u8>, ProtoError> {
    v.check()?;
    postcard::to_stdvec(v).map_err(|_| ProtoError::Encode)
}

/// Strict decode: the whole body is one value, then its bounds hold.
fn from_body<T: DeserializeOwned + Bounded>(body: &[u8]) -> Result<T, ProtoError> {
    let (v, rest) = postcard::take_from_bytes::<T>(body).map_err(|_| ProtoError::Decode)?;
    if !rest.is_empty() {
        return Err(ProtoError::Trailing);
    }
    v.check()?;
    Ok(v)
}

fn fixed<const N: usize>(f: &Frame) -> Result<[u8; N], ProtoError> {
    <[u8; N]>::try_from(f.body.as_slice()).map_err(|_| ProtoError::BadBody(f.kind))
}

/// Header rules again, for a frame that did not come from [`frame::read_frame`] / [`frame::FrameDecoder`].
fn recheck(f: &Frame, from: Side) -> Result<(), ProtoError> {
    let len = u32::try_from(f.body.len()).map_err(|_| ProtoError::Oversized {
        len: f.body.len() as u64,
    })?;
    frame::check_header(from, len, f.stream, f.kind.as_u8()).map(|_| ())
}

impl ClientMsg {
    /// Appends this message as one frame. Fails without writing on a bound or size violation.
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), ProtoError> {
        let s = Side::Client;
        match self {
            ClientMsg::Req { stream, req } => {
                frame::encode_frame(s, *stream, Kind::Req, &to_body(req)?, out)
            }
            ClientMsg::Data { stream, data } => {
                frame::encode_frame(s, *stream, Kind::Data, data, out)
            }
            ClientMsg::End { stream } => frame::encode_frame(s, *stream, Kind::End, &[], out),
            ClientMsg::Cancel { stream } => frame::encode_frame(s, *stream, Kind::Cancel, &[], out),
            ClientMsg::Credit { stream, bytes } => {
                frame::encode_frame(s, *stream, Kind::Credit, &bytes.to_le_bytes(), out)
            }
            ClientMsg::Ping(v) => frame::encode_frame(s, 0, Kind::Ping, &v.to_le_bytes(), out),
        }
    }

    pub fn from_frame(f: Frame) -> Result<Self, ProtoError> {
        recheck(&f, Side::Client)?;
        let stream = f.stream;
        Ok(match f.kind {
            Kind::Req => ClientMsg::Req {
                stream,
                req: from_body(&f.body)?,
            },
            Kind::Data => ClientMsg::Data {
                stream,
                data: f.body,
            },
            Kind::End => ClientMsg::End { stream },
            Kind::Cancel => ClientMsg::Cancel { stream },
            Kind::Credit => ClientMsg::Credit {
                stream,
                bytes: u32::from_le_bytes(fixed(&f)?),
            },
            Kind::Ping => ClientMsg::Ping(u64::from_le_bytes(fixed(&f)?)),
            k @ (Kind::Res | Kind::Evt | Kind::Pong | Kind::InputCredit) => {
                return Err(ProtoError::WrongDirection(k));
            }
        })
    }

    /// Reads one client message; `Ok(None)` at a clean end of stream.
    pub fn read<R: Read + ?Sized>(r: &mut R) -> Result<Option<Self>, ProtoError> {
        frame::read_frame(r, Side::Client)?
            .map(Self::from_frame)
            .transpose()
    }
}

impl ServerMsg {
    /// Appends this message as one frame. Fails without writing on a bound or size violation.
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), ProtoError> {
        let s = Side::Server;
        match self {
            ServerMsg::Res { stream, res } => {
                frame::encode_frame(s, *stream, Kind::Res, &to_body(res)?, out)
            }
            ServerMsg::Evt { stream, evt } => {
                frame::encode_frame(s, *stream, Kind::Evt, &to_body(evt)?, out)
            }
            ServerMsg::Data { stream, data } => {
                frame::encode_frame(s, *stream, Kind::Data, data, out)
            }
            ServerMsg::End { stream } => frame::encode_frame(s, *stream, Kind::End, &[], out),
            ServerMsg::InputCredit { stream, bytes } => {
                frame::encode_frame(s, *stream, Kind::InputCredit, &bytes.to_le_bytes(), out)
            }
            ServerMsg::Pong(v) => frame::encode_frame(s, 0, Kind::Pong, &v.to_le_bytes(), out),
        }
    }

    pub fn from_frame(f: Frame) -> Result<Self, ProtoError> {
        recheck(&f, Side::Server)?;
        let stream = f.stream;
        Ok(match f.kind {
            Kind::Res => ServerMsg::Res {
                stream,
                res: from_body(&f.body)?,
            },
            Kind::Evt => ServerMsg::Evt {
                stream,
                evt: from_body(&f.body)?,
            },
            Kind::Data => ServerMsg::Data {
                stream,
                data: f.body,
            },
            Kind::End => ServerMsg::End { stream },
            Kind::Pong => ServerMsg::Pong(u64::from_le_bytes(fixed(&f)?)),
            Kind::InputCredit => ServerMsg::InputCredit {
                stream,
                bytes: u32::from_le_bytes(fixed(&f)?),
            },
            k @ (Kind::Req | Kind::Cancel | Kind::Credit | Kind::Ping) => {
                return Err(ProtoError::WrongDirection(k));
            }
        })
    }

    /// Reads one server message; `Ok(None)` at a clean end of stream.
    pub fn read<R: Read + ?Sized>(r: &mut R) -> Result<Option<Self>, ProtoError> {
        frame::read_frame(r, Side::Server)?
            .map(Self::from_frame)
            .transpose()
    }
}
