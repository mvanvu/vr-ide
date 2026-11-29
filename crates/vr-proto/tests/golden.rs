//! Golden bytes: one sample of every message variant, encoded and compared with the committed
//! files in `tests/golden/`, then decoded back. A wire change shows up as a diff of these files.
//!
//! Regenerate (only for an intended contract change): `VR_PROTO_BLESS=1 cargo test -p vr-proto --test golden`.

use std::collections::BTreeSet;
use std::io::Cursor;

use vr_proto::PROTO;
use vr_proto::marker::{self, Nonce};
use vr_proto::msg::*;

fn stamp() -> Stamp {
    Stamp {
        dev: 0x0801,
        ino: 1_234_567,
        size: 42,
        mtime_ns: 1_764_300_000_123_456_789,
        ctime_ns: -1,
        mode: 0o100644,
    }
}

fn token() -> Token {
    Token {
        stamp: stamp(),
        sha256: core::array::from_fn(|i| i as u8),
    }
}

fn request_name(r: &Request) -> &'static str {
    match r {
        Request::Hello { .. } => "Hello",
        Request::OpenRoot { .. } => "OpenRoot",
        Request::CloseRoot { .. } => "CloseRoot",
        Request::Browse { .. } => "Browse",
        Request::List { .. } => "List",
        Request::Stat { .. } => "Stat",
        Request::Hash { .. } => "Hash",
        Request::Read { .. } => "Read",
        Request::Write { .. } => "Write",
        Request::Create { .. } => "Create",
        Request::Rename { .. } => "Rename",
        Request::Copy { .. } => "Copy",
        Request::Delete { .. } => "Delete",
        Request::Watch => "Watch",
        Request::WatchSet { .. } => "WatchSet",
        Request::Search { .. } => "Search",
        Request::FileList { .. } => "FileList",
        Request::GitRun { .. } => "GitRun",
        Request::GitProbe { .. } => "GitProbe",
        Request::Which { .. } => "Which",
        Request::PtyOpen { .. } => "PtyOpen",
        Request::PtyResize { .. } => "PtyResize",
        Request::PtySignal { .. } => "PtySignal",
        Request::Shutdown => "Shutdown",
    }
}
const REQUESTS: usize = 24;

fn response_name(r: &Response) -> &'static str {
    match r {
        Response::Welcome { .. } => "Welcome",
        Response::Root { .. } => "Root",
        Response::Ok => "Ok",
        Response::Dir { .. } => "Dir",
        Response::Stat(_) => "Stat",
        Response::Token(_) => "Token",
        Response::ReadDone { .. } => "ReadDone",
        Response::Written { .. } => "Written",
        Response::Deleted(_) => "Deleted",
        Response::SearchDone { .. } => "SearchDone",
        Response::FileListDone { .. } => "FileListDone",
        Response::GitDone { .. } => "GitDone",
        Response::Probes(_) => "Probes",
        Response::Found(_) => "Found",
        Response::PtyExit { .. } => "PtyExit",
    }
}
const RESPONSES: usize = 15;

fn error_name(e: &RpcError) -> &'static str {
    match e {
        RpcError::NotFound => "NotFound",
        RpcError::Denied => "Denied",
        RpcError::NotDir => "NotDir",
        RpcError::IsDir => "IsDir",
        RpcError::Exists => "Exists",
        RpcError::NotRegular => "NotRegular",
        RpcError::TooLarge { .. } => "TooLarge",
        RpcError::OutsideRoot { .. } => "OutsideRoot",
        RpcError::BadPath => "BadPath",
        RpcError::Conflict { .. } => "Conflict",
        RpcError::ChangedWhileReading => "ChangedWhileReading",
        RpcError::Busy(_) => "Busy",
        RpcError::Unsupported => "Unsupported",
        RpcError::Cancelled => "Cancelled",
        RpcError::Timeout => "Timeout",
        RpcError::NoGit => "NoGit",
        RpcError::GitRefused => "GitRefused",
        RpcError::NoTool => "NoTool",
        RpcError::Proto { .. } => "Proto",
        RpcError::Io { .. } => "Io",
        RpcError::BadRequest(_) => "BadRequest",
    }
}
const ERRORS: usize = 21;

fn event_name(e: &Event) -> &'static str {
    match e {
        Event::DirBatch(_) => "DirBatch",
        Event::Fs(_) => "Fs",
        Event::SearchBatch(_) => "SearchBatch",
        Event::Files(_) => "Files",
        Event::PtyStarted { .. } => "PtyStarted",
        Event::PtyFg { .. } => "PtyFg",
    }
}
const EVENTS: usize = 6;

fn requests() -> Vec<Request> {
    vec![
        Request::Hello {
            proto: PROTO,
            client: "vr-ide 0.1.0".into(),
        },
        Request::OpenRoot {
            path: b"/home/u/proj".to_vec(),
        },
        Request::CloseRoot { root: 1 },
        Request::Browse {
            dir: b"/home/u".to_vec(),
            hidden: true,
        },
        Request::List {
            root: 0,
            rel: b"src".to_vec(),
            hidden: false,
            ignored: true,
        },
        Request::Stat {
            root: 0,
            rel: b"src/main.rs".to_vec(),
        },
        Request::Hash {
            root: 0,
            rel: b"Cargo.toml".to_vec(),
        },
        Request::Read {
            root: 0,
            rel: b"README.md".to_vec(),
            allow_outside: false,
            max: 16 << 20,
        },
        Request::Write {
            root: 0,
            rel: b"a.txt".to_vec(),
            expect: Expect::Token(token()),
            save_id: [0x5a; 16],
            size: 3,
            sha256: [0xee; 32],
            new_mode: Some(0o644),
        },
        Request::Create {
            root: 0,
            rel: b"new/dir".to_vec(),
            dir: true,
        },
        Request::Rename {
            root: 0,
            from: b"a".to_vec(),
            to_root: 1,
            to: b"b".to_vec(),
        },
        Request::Copy {
            root: 1,
            from: b"x".to_vec(),
            to_root: 0,
            to: b"y/x".to_vec(),
        },
        Request::Delete {
            root: 0,
            rels: vec![b"old.txt".to_vec(), b"tmp".to_vec()],
        },
        Request::Watch,
        Request::WatchSet {
            add: vec![
                WatchItem {
                    root: 0,
                    rel: vec![],
                    mode: WatchMode::Dir,
                },
                WatchItem {
                    root: 0,
                    rel: b"a.txt".to_vec(),
                    mode: WatchMode::Path,
                },
            ],
            remove: vec![WatchItem {
                root: 0,
                rel: b"old".to_vec(),
                mode: WatchMode::Dir,
            }],
        },
        Request::Search {
            roots: vec![0, 1],
            scope: Some((0, b"src".to_vec())),
            query: QueryWire {
                pattern: "fn \\w+".into(),
                regex: true,
                case_sensitive: false,
                whole_word: true,
            },
        },
        Request::FileList { roots: vec![0] },
        Request::GitRun {
            cwd: b"/home/u/proj".to_vec(),
            args: vec![b"status".to_vec(), b"--porcelain=v2".to_vec()],
            stdin: Some(b"x\n".to_vec()),
            timeout_ms: 30_000,
            max_output: 8 << 20,
        },
        Request::GitProbe {
            paths: vec![b"/home/u/proj/.git".to_vec()],
        },
        Request::Which {
            names: vec!["claude".into(), "codex".into()],
        },
        Request::PtyOpen {
            root: Some(0),
            rel: b"sub".to_vec(),
            program: Program::Agent {
                tool: AgentTool::Claude,
                args: vec![b"--continue".to_vec()],
            },
            env: vec![("LANG".into(), b"en_US.UTF-8".to_vec())],
            cols: 120,
            rows: 40,
            px: (960, 800),
        },
        Request::PtyResize {
            pty: 3,
            cols: 100,
            rows: 30,
            px: (0, 0),
        },
        Request::PtySignal {
            pty: 3,
            sig: PtySig::Hup,
        },
        Request::Shutdown,
    ]
}

fn responses() -> Vec<Response> {
    vec![
        Response::Welcome {
            proto: PROTO,
            server: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            user: "u".into(),
            uid: 1000,
            host: "box".into(),
            home: b"/home/u".to_vec(),
            shell: b"/bin/bash".to_vec(),
            install_id: [0x11; 16],
            git: Some("git version 2.43.0".into()),
        },
        Response::Root {
            root: 0,
            real: b"/home/u/proj".to_vec(),
            dev: 0x0801,
            ino: 99,
        },
        Response::Ok,
        Response::Dir { truncated: false },
        Response::Stat(FileStat {
            kind: EntryKind::Link(LinkTo::Dir),
            stamp: stamp(),
        }),
        Response::Token(token()),
        Response::ReadDone {
            token: token(),
            outside: true,
        },
        Response::Written { token: token() },
        Response::Deleted(vec![Ok(()), Err(RpcError::Denied)]),
        Response::SearchDone {
            files: 10,
            matches: 3,
            elapsed_ms: 12,
            truncated: false,
            errors: vec!["x: denied".into()],
        },
        Response::FileListDone { truncated: true },
        Response::GitDone {
            code: 128,
            stderr: b"fatal: x\n".to_vec(),
            truncated: false,
        },
        Response::Probes(vec![
            Some(PathProbe {
                is_dir: false,
                len: 41,
                mtime_ns: 5,
                head: Some("ref: refs/heads/master\n".into()),
            }),
            None,
        ]),
        Response::Found(vec![Some(b"/usr/bin/claude".to_vec()), None]),
        Response::PtyExit {
            code: None,
            signal: Some(9),
        },
    ]
}

fn errors() -> Vec<RpcError> {
    vec![
        RpcError::NotFound,
        RpcError::Denied,
        RpcError::NotDir,
        RpcError::IsDir,
        RpcError::Exists,
        RpcError::NotRegular,
        RpcError::TooLarge {
            size: 17 << 20,
            max: 16 << 20,
        },
        RpcError::OutsideRoot {
            target: b"../../etc/passwd".to_vec(),
        },
        RpcError::BadPath,
        RpcError::Conflict {
            current: Some(stamp()),
        },
        RpcError::ChangedWhileReading,
        RpcError::Busy("16 terminals open".into()),
        RpcError::Unsupported,
        RpcError::Cancelled,
        RpcError::Timeout,
        RpcError::NoGit,
        RpcError::GitRefused,
        RpcError::NoTool,
        RpcError::Proto { server: 1 },
        RpcError::Io {
            kind: 28,
            msg: "no space left on device".into(),
        },
        RpcError::BadRequest("first request must be Hello".into()),
    ]
}

fn events() -> Vec<Event> {
    vec![
        Event::DirBatch(vec![
            DirEntry {
                name: b"src".to_vec(),
                kind: EntryKind::Dir,
                ignored: false,
            },
            DirEntry {
                name: b"target".to_vec(),
                kind: EntryKind::Dir,
                ignored: true,
            },
            DirEntry {
                name: b"k".to_vec(),
                kind: EntryKind::Link(LinkTo::Broken),
                ignored: false,
            },
            DirEntry {
                name: b"fifo".to_vec(),
                kind: EntryKind::Other,
                ignored: false,
            },
            DirEntry {
                name: b"a.rs".to_vec(),
                kind: EntryKind::File,
                ignored: false,
            },
        ]),
        Event::Fs(FsWire::Renamed((0, b"a".to_vec()), (0, b"b".to_vec()))),
        Event::SearchBatch(vec![MatchWire {
            root: 0,
            rel: b"src/lib.rs".to_vec(),
            line: 7,
            col: 3,
            line_text: "pub fn main() {}".into(),
            range: (4, 6),
        }]),
        Event::Files(vec![(0, b"Cargo.toml".to_vec()), (1, b"x/y.rs".to_vec())]),
        Event::PtyStarted { pid: 4242 },
        Event::PtyFg {
            shell: false,
            pgid: 4300,
        },
    ]
}

fn fs_events() -> Vec<FsWire> {
    vec![
        FsWire::Modified((0, b"a".to_vec())),
        FsWire::Created((0, b"b".to_vec())),
        FsWire::Removed((1, b"c".to_vec())),
        FsWire::Rescan((0, vec![])),
        FsWire::Error("inotify watch limit".into()),
    ]
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn client_lines() -> Vec<(String, ClientMsg)> {
    let mut v: Vec<(String, ClientMsg)> = requests()
        .into_iter()
        .map(|r| {
            (
                format!("Req.{}", request_name(&r)),
                ClientMsg::Req { stream: 1, req: r },
            )
        })
        .collect();
    v.push((
        "Req.PtyOpen.Shell".into(),
        ClientMsg::Req {
            stream: 2,
            req: Request::PtyOpen {
                root: None,
                rel: vec![],
                program: Program::Shell,
                env: vec![],
                cols: 80,
                rows: 24,
                px: (0, 0),
            },
        },
    ));
    v.push((
        "Req.PtyOpen.Codex".into(),
        ClientMsg::Req {
            stream: 3,
            req: Request::PtyOpen {
                root: Some(1),
                rel: vec![],
                program: Program::Agent {
                    tool: AgentTool::Codex,
                    args: vec![],
                },
                env: vec![],
                cols: 80,
                rows: 24,
                px: (0, 0),
            },
        },
    ));
    v.push((
        "Req.PtySignal.Kill".into(),
        ClientMsg::Req {
            stream: 4,
            req: Request::PtySignal {
                pty: 3,
                sig: PtySig::Kill,
            },
        },
    ));
    v.push((
        "Req.Write.Absent".into(),
        ClientMsg::Req {
            stream: 5,
            req: Request::Write {
                root: 0,
                rel: b"n".to_vec(),
                expect: Expect::Absent,
                save_id: [1; 16],
                size: 0,
                sha256: [0; 32],
                new_mode: None,
            },
        },
    ));
    v.push((
        "Data".into(),
        ClientMsg::Data {
            stream: 5,
            data: b"abc".to_vec(),
        },
    ));
    v.push(("End".into(), ClientMsg::End { stream: 5 }));
    v.push(("Cancel".into(), ClientMsg::Cancel { stream: 6 }));
    v.push((
        "Credit".into(),
        ClientMsg::Credit {
            stream: 2,
            bytes: 262_144,
        },
    ));
    v.push(("Ping".into(), ClientMsg::Ping(0x0102_0304_0506_0708)));
    v
}

fn server_lines() -> Vec<(String, ServerMsg)> {
    let mut v: Vec<(String, ServerMsg)> = responses()
        .into_iter()
        .map(|r| {
            (
                format!("Res.{}", response_name(&r)),
                ServerMsg::Res {
                    stream: 1,
                    res: Ok(r),
                },
            )
        })
        .collect();
    v.extend(errors().into_iter().map(|e| {
        (
            format!("Err.{}", error_name(&e)),
            ServerMsg::Res {
                stream: 1,
                res: Err(e),
            },
        )
    }));
    v.extend(events().into_iter().map(|e| {
        (
            format!("Evt.{}", event_name(&e)),
            ServerMsg::Evt { stream: 1, evt: e },
        )
    }));
    for (i, f) in fs_events().into_iter().enumerate() {
        v.push((
            format!("Evt.Fs.{i}"),
            ServerMsg::Evt {
                stream: 2,
                evt: Event::Fs(f),
            },
        ));
    }
    for (i, k) in [EntryKind::Link(LinkTo::File), EntryKind::Link(LinkTo::Loop)]
        .into_iter()
        .enumerate()
    {
        v.push((
            format!("Res.Stat.{i}"),
            ServerMsg::Res {
                stream: 3,
                res: Ok(Response::Stat(FileStat {
                    kind: k,
                    stamp: stamp(),
                })),
            },
        ));
    }
    v.push((
        "Err.Conflict.None".into(),
        ServerMsg::Res {
            stream: 3,
            res: Err(RpcError::Conflict { current: None }),
        },
    ));
    v.push((
        "Data".into(),
        ServerMsg::Data {
            stream: 4,
            data: vec![0, 1, 255],
        },
    ));
    v.push(("End".into(), ServerMsg::End { stream: 4 }));
    v.push(("Pong".into(), ServerMsg::Pong(0x0102_0304_0506_0708)));
    v.push((
        "InputCredit".into(),
        ServerMsg::InputCredit {
            stream: 4,
            bytes: 0x0001_0000,
        },
    ));
    v
}

fn check_golden(file: &str, lines: Vec<(String, Vec<u8>)>) {
    let path = format!("{}/tests/golden/{file}", env!("CARGO_MANIFEST_DIR"));
    let text: String = lines
        .iter()
        .map(|(n, b)| format!("{n} {}\n", hex(b)))
        .collect();
    if std::env::var_os("VR_PROTO_BLESS").is_some() {
        std::fs::create_dir_all(format!("{}/tests/golden", env!("CARGO_MANIFEST_DIR"))).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e} (bless once with VR_PROTO_BLESS=1)"));
    for (got, exp) in text.lines().zip(want.lines()) {
        assert_eq!(got, exp, "{file}: wire bytes changed");
    }
    assert_eq!(
        text.lines().count(),
        want.lines().count(),
        "{file}: line count changed"
    );
}

#[test]
fn every_variant_has_a_sample() {
    let names = |v: Vec<&'static str>| v.into_iter().collect::<BTreeSet<_>>().len();
    assert_eq!(
        names(requests().iter().map(request_name).collect()),
        REQUESTS
    );
    assert_eq!(
        names(responses().iter().map(response_name).collect()),
        RESPONSES
    );
    assert_eq!(names(errors().iter().map(error_name).collect()), ERRORS);
    assert_eq!(names(events().iter().map(event_name).collect()), EVENTS);
}

#[test]
fn client_messages_match_golden_bytes_and_decode_back() {
    let mut lines = Vec::new();
    for (name, m) in client_lines() {
        let mut bytes = Vec::new();
        m.encode(&mut bytes)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            ClientMsg::read(&mut Cursor::new(&bytes)),
            Ok(Some(m.clone())),
            "{name}"
        );
        lines.push((name, bytes));
    }
    check_golden("client.txt", lines);
}

#[test]
fn server_messages_match_golden_bytes_and_decode_back() {
    let mut lines = Vec::new();
    for (name, m) in server_lines() {
        let mut bytes = Vec::new();
        m.encode(&mut bytes)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            ServerMsg::read(&mut Cursor::new(&bytes)),
            Ok(Some(m.clone())),
            "{name}"
        );
        lines.push((name, bytes));
    }
    check_golden("server.txt", lines);
}

#[test]
fn start_line_and_marker_match_golden_bytes() {
    let n = Nonce::from_bytes(core::array::from_fn(|i| (i as u8).wrapping_mul(17)));
    let line = marker::start_line(&n);
    let mark = marker::start_marker(&n);
    assert_eq!(marker::parse_start_line(&line), Ok(n));
    check_golden(
        "marker.txt",
        vec![("VRC1".into(), line), ("VRS1".into(), mark)],
    );
}
