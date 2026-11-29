//! Frame codec, field bounds, start marker and hostile-input tests (AC-R22, SEC-R5, SEC-R6, SEC-R7).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::Cursor;
use std::sync::OnceLock;

use proptest::prelude::*;
use vr_proto::frame::{self, FrameDecoder, HEADER_LEN, Kind, Side};
use vr_proto::limits::{self, Bounded, FIELDS, MAX_BODY, MAX_DATA, Rule};
use vr_proto::marker::{self, MARKER_LEN, MarkerScanner, Nonce, START_LINE_LEN, Scan};
use vr_proto::msg::*;
use vr_proto::{PROTO, ProtoError};

// ---------------------------------------------------------------------------------------------
// Per-thread allocation meter: SEC-R6 asks that a hostile frame never makes the decoder allocate
// more than twice the frame cap.

struct Meter;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

fn grow(n: usize) {
    let _ = LIVE.try_with(|l| {
        let v = l.get().saturating_add(n);
        l.set(v);
        let _ = PEAK.try_with(|p| {
            if v > p.get() {
                p.set(v)
            }
        });
    });
}

fn shrink(n: usize) {
    let _ = LIVE.try_with(|l| l.set(l.get().saturating_sub(n)));
}

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grow(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        shrink(layout.size());
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            shrink(layout.size());
            grow(new_size);
        }
        p
    }
}

#[global_allocator]
static METER: Meter = Meter;

/// Bytes allocated on this thread above the level at the start of `f`, at the worst moment.
fn peak_alloc<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.with(|l| l.get());
    PEAK.with(|p| p.set(base));
    let out = f();
    let peak = PEAK.with(|p| p.get());
    (out, peak.saturating_sub(base))
}

/// SEC-R6 literal bound: twice the threat model's 16 MiB frame cap. The plan's frame cap is
/// stricter (256 KiB), so the measured peak is also held to a much tighter ceiling.
const SEC_R6_ALLOC_CAP: usize = 2 * 16 * 1024 * 1024;
const TIGHT_ALLOC_CAP: usize = 8 * MAX_BODY;
const _: () = assert!(TIGHT_ALLOC_CAP <= SEC_R6_ALLOC_CAP);

// ---------------------------------------------------------------------------------------------
// Helpers

fn header(len: u32, stream: u32, kind: u8) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&len.to_le_bytes());
    v.extend_from_slice(&stream.to_le_bytes());
    v.push(kind);
    v
}

fn raw_frame(stream: u32, kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = header(body.len() as u32, stream, kind);
    v.extend_from_slice(body);
    v
}

fn read_one(bytes: &[u8], from: Side) -> Result<Option<frame::Frame>, ProtoError> {
    frame::read_frame(&mut Cursor::new(bytes), from)
}

fn client(m: &ClientMsg) -> Vec<u8> {
    let mut out = Vec::new();
    m.encode(&mut out).expect("encode client message");
    out
}

fn server(m: &ServerMsg) -> Vec<u8> {
    let mut out = Vec::new();
    m.encode(&mut out).expect("encode server message");
    out
}

// ---------------------------------------------------------------------------------------------
// Frame header rules

#[test]
fn clean_eof_at_frame_boundary_is_none() {
    assert_eq!(read_one(&[], Side::Client), Ok(None));
}

#[test]
fn truncated_header_and_body_are_errors() {
    let full = client(&ClientMsg::Ping(9));
    for cut in 1..full.len() {
        assert_eq!(
            read_one(&full[..cut], Side::Client),
            Err(ProtoError::Truncated),
            "cut at {cut}"
        );
    }
}

#[test]
fn oversized_length_is_refused_before_reading_the_body() {
    // Only the header is present: an error other than Truncated proves the body was never awaited.
    let h = header(MAX_BODY as u32 + 1, 1, Kind::Res as u8);
    assert_eq!(
        read_one(&h, Side::Server),
        Err(ProtoError::Oversized {
            len: MAX_BODY as u64 + 1
        })
    );
    let h = header(u32::MAX, 1, Kind::Req as u8);
    let (r, peak) = peak_alloc(|| read_one(&h, Side::Client));
    assert_eq!(
        r,
        Err(ProtoError::Oversized {
            len: u32::MAX as u64
        })
    );
    assert!(peak < 4096, "allocated {peak} bytes for a refused header");
}

#[test]
fn max_body_is_accepted() {
    let body = vec![0u8; MAX_BODY];
    let f = read_one(&raw_frame(1, Kind::Evt as u8, &body), Side::Server)
        .unwrap()
        .unwrap();
    assert_eq!(f.body.len(), MAX_BODY);
}

#[test]
fn unknown_kinds_are_refused() {
    for k in [0u8, 11, 12, 0x7f, 0x80, 0xff] {
        assert_eq!(
            read_one(&raw_frame(1, k, &[]), Side::Client),
            Err(ProtoError::UnknownKind(k))
        );
        assert_eq!(
            read_one(&raw_frame(1, k, &[]), Side::Server),
            Err(ProtoError::UnknownKind(k))
        );
    }
}

#[test]
fn direction_rules_per_kind() {
    let client_only = [Kind::Req, Kind::Cancel, Kind::Credit, Kind::Ping];
    let server_only = [Kind::Res, Kind::Evt, Kind::Pong, Kind::InputCredit];
    for k in client_only {
        assert!(k.sent_by(Side::Client) && !k.sent_by(Side::Server), "{k:?}");
        let body = valid_len_body(k);
        let stream = if k == Kind::Ping { 0 } else { 1 };
        assert_eq!(
            read_one(&raw_frame(stream, k as u8, &body), Side::Server),
            Err(ProtoError::WrongDirection(k)),
            "server must not send {k:?}"
        );
    }
    for k in server_only {
        assert!(k.sent_by(Side::Server) && !k.sent_by(Side::Client), "{k:?}");
        let body = valid_len_body(k);
        let stream = if k == Kind::Pong { 0 } else { 1 };
        assert_eq!(
            read_one(&raw_frame(stream, k as u8, &body), Side::Client),
            Err(ProtoError::WrongDirection(k)),
            "client must not send {k:?}"
        );
    }
    for k in [Kind::Data, Kind::End] {
        assert!(k.sent_by(Side::Client) && k.sent_by(Side::Server));
    }
}

fn valid_len_body(k: Kind) -> Vec<u8> {
    match k {
        Kind::Credit | Kind::InputCredit => vec![0; 4],
        Kind::Ping | Kind::Pong => vec![0; 8],
        Kind::End | Kind::Cancel => vec![],
        _ => vec![0],
    }
}

#[test]
fn body_size_rules_per_kind() {
    let data = vec![1u8; MAX_DATA + 1];
    assert_eq!(
        read_one(&raw_frame(1, Kind::Data as u8, &data), Side::Client),
        Err(ProtoError::BadBody(Kind::Data))
    );
    assert!(
        read_one(
            &raw_frame(1, Kind::Data as u8, &data[..MAX_DATA]),
            Side::Server
        )
        .unwrap()
        .is_some()
    );
    assert_eq!(
        read_one(&raw_frame(1, Kind::End as u8, &[0]), Side::Server),
        Err(ProtoError::BadBody(Kind::End))
    );
    assert_eq!(
        read_one(&raw_frame(1, Kind::Cancel as u8, &[0]), Side::Client),
        Err(ProtoError::BadBody(Kind::Cancel))
    );
    for n in [0usize, 3, 5] {
        assert_eq!(
            read_one(&raw_frame(1, Kind::Credit as u8, &vec![0; n]), Side::Client),
            Err(ProtoError::BadBody(Kind::Credit))
        );
        assert_eq!(
            read_one(
                &raw_frame(1, Kind::InputCredit as u8, &vec![0; n]),
                Side::Server
            ),
            Err(ProtoError::BadBody(Kind::InputCredit))
        );
    }
    // A grant belongs to a stream, never to the connection.
    assert_eq!(
        read_one(
            &raw_frame(0, Kind::InputCredit as u8, &[0; 4]),
            Side::Server
        ),
        Err(ProtoError::BadStream {
            kind: Kind::InputCredit,
            stream: 0
        })
    );
    for n in [0usize, 7, 9] {
        assert_eq!(
            read_one(&raw_frame(0, Kind::Ping as u8, &vec![0; n]), Side::Client),
            Err(ProtoError::BadBody(Kind::Ping))
        );
        assert_eq!(
            read_one(&raw_frame(0, Kind::Pong as u8, &vec![0; n]), Side::Server),
            Err(ProtoError::BadBody(Kind::Pong))
        );
    }
    for (k, side) in [
        (Kind::Req, Side::Client),
        (Kind::Res, Side::Server),
        (Kind::Evt, Side::Server),
    ] {
        assert_eq!(
            read_one(&raw_frame(1, k as u8, &[]), side),
            Err(ProtoError::BadBody(k)),
            "empty {k:?}"
        );
    }
}

#[test]
fn stream_zero_is_only_for_ping_and_pong() {
    assert_eq!(
        read_one(&raw_frame(3, Kind::Ping as u8, &[0; 8]), Side::Client),
        Err(ProtoError::BadStream {
            kind: Kind::Ping,
            stream: 3
        })
    );
    assert_eq!(
        read_one(&raw_frame(0, Kind::Data as u8, &[1]), Side::Client),
        Err(ProtoError::BadStream {
            kind: Kind::Data,
            stream: 0
        })
    );
    assert_eq!(
        read_one(&raw_frame(0, Kind::Res as u8, &[0]), Side::Server),
        Err(ProtoError::BadStream {
            kind: Kind::Res,
            stream: 0
        })
    );
}

#[test]
fn encoder_applies_the_same_header_rules() {
    let mut out = Vec::new();
    assert_eq!(
        frame::encode_frame(Side::Server, 1, Kind::Req, &[0], &mut out),
        Err(ProtoError::WrongDirection(Kind::Req))
    );
    assert_eq!(
        frame::encode_frame(
            Side::Client,
            1,
            Kind::Data,
            &vec![0; MAX_DATA + 1],
            &mut out
        ),
        Err(ProtoError::BadBody(Kind::Data))
    );
    assert_eq!(
        frame::encode_frame(Side::Server, 1, Kind::Evt, &vec![0; MAX_BODY + 1], &mut out),
        Err(ProtoError::Oversized {
            len: MAX_BODY as u64 + 1
        })
    );
    assert!(out.is_empty(), "a refused frame writes nothing");
}

#[test]
fn incremental_decoder_matches_blocking_reader() {
    let mut stream = Vec::new();
    stream.extend(client(&ClientMsg::Req {
        stream: 1,
        req: Request::Hello {
            proto: PROTO,
            client: "vr-ide 0.1.0".into(),
        },
    }));
    stream.extend(client(&ClientMsg::Data {
        stream: 1,
        data: vec![1, 2, 3],
    }));
    stream.extend(client(&ClientMsg::End { stream: 1 }));
    stream.extend(client(&ClientMsg::Credit {
        stream: 1,
        bytes: 4096,
    }));
    stream.extend(client(&ClientMsg::Ping(77)));
    let mut expect = Vec::new();
    let mut cur = Cursor::new(&stream);
    while let Some(f) = frame::read_frame(&mut cur, Side::Client).unwrap() {
        expect.push(f);
    }
    assert_eq!(expect.len(), 5);
    for step in [1usize, 2, 7, 9, 64] {
        let mut dec = FrameDecoder::new(Side::Client);
        let mut got = Vec::new();
        for chunk in stream.chunks(step) {
            let mut input = chunk;
            while let Some(f) = dec.feed(&mut input).unwrap() {
                got.push(f);
            }
            assert!(input.is_empty());
        }
        assert!(dec.is_idle());
        assert_eq!(got, expect, "chunk size {step}");
    }
}

#[test]
fn incremental_decoder_reports_partial_frame_and_stays_failed() {
    let bytes = client(&ClientMsg::Ping(1));
    let mut dec = FrameDecoder::new(Side::Client);
    let mut input = &bytes[..5];
    assert_eq!(dec.feed(&mut input), Ok(None));
    assert!(!dec.is_idle());
    let bad = header(0, 1, 42);
    let mut dec = FrameDecoder::new(Side::Client);
    let mut input = &bad[..];
    assert_eq!(dec.feed(&mut input), Err(ProtoError::UnknownKind(42)));
    let mut more = &bytes[..];
    assert_eq!(
        dec.feed(&mut more),
        Err(ProtoError::UnknownKind(42)),
        "a failed decoder never resumes"
    );
}

// ---------------------------------------------------------------------------------------------
// Messages

#[test]
fn every_simple_frame_round_trips() {
    let msgs = [
        ClientMsg::Data {
            stream: 5,
            data: vec![0, 255, 10],
        },
        ClientMsg::End { stream: 5 },
        ClientMsg::Cancel { stream: 6 },
        ClientMsg::Credit {
            stream: 7,
            bytes: limits::INITIAL_PTY_CREDIT,
        },
        ClientMsg::Ping(u64::MAX),
    ];
    for m in msgs {
        let bytes = client(&m);
        assert_eq!(ClientMsg::read(&mut Cursor::new(&bytes)), Ok(Some(m)));
    }
    let msgs = [
        ServerMsg::Data {
            stream: 5,
            data: vec![9; MAX_DATA],
        },
        ServerMsg::End { stream: 5 },
        ServerMsg::Pong(3),
        ServerMsg::InputCredit {
            stream: 8,
            bytes: limits::INITIAL_PTY_INPUT_CREDIT,
        },
        ServerMsg::Res {
            stream: 2,
            res: Err(RpcError::Cancelled),
        },
        ServerMsg::Evt {
            stream: 2,
            evt: Event::PtyStarted { pid: 4 },
        },
    ];
    for m in msgs {
        let bytes = server(&m);
        assert_eq!(ServerMsg::read(&mut Cursor::new(&bytes)), Ok(Some(m)));
    }
}

#[test]
fn trailing_bytes_after_a_message_are_refused() {
    let mut body = Vec::new();
    let bytes = client(&ClientMsg::Req {
        stream: 1,
        req: Request::Shutdown,
    });
    body.extend_from_slice(&bytes[HEADER_LEN..]);
    body.push(0);
    let f = read_one(&raw_frame(1, Kind::Req as u8, &body), Side::Client)
        .unwrap()
        .unwrap();
    assert_eq!(ClientMsg::from_frame(f), Err(ProtoError::Trailing));
}

#[test]
fn garbage_body_is_a_decode_error() {
    let f = read_one(
        &raw_frame(1, Kind::Req as u8, &[200, 200, 200]),
        Side::Client,
    )
    .unwrap()
    .unwrap();
    assert_eq!(ClientMsg::from_frame(f), Err(ProtoError::Decode));
    let f = read_one(&raw_frame(1, Kind::Res as u8, &[0, 99]), Side::Server)
        .unwrap()
        .unwrap();
    assert_eq!(ServerMsg::from_frame(f), Err(ProtoError::Decode));
}

#[test]
fn from_frame_rechecks_direction() {
    let f = frame::Frame {
        stream: 1,
        kind: Kind::Res,
        body: vec![1, 2],
    };
    assert_eq!(
        ClientMsg::from_frame(f),
        Err(ProtoError::WrongDirection(Kind::Res))
    );
    // A client cannot grant itself input credit.
    let f = frame::Frame {
        stream: 1,
        kind: Kind::InputCredit,
        body: vec![0; 4],
    };
    assert_eq!(
        ClientMsg::from_frame(f),
        Err(ProtoError::WrongDirection(Kind::InputCredit))
    );
    let f = frame::Frame {
        stream: 1,
        kind: Kind::Credit,
        body: vec![0; 4],
    };
    assert_eq!(
        ServerMsg::from_frame(f),
        Err(ProtoError::WrongDirection(Kind::Credit))
    );
}

#[test]
fn hostile_list_lengths_fail_before_allocating() {
    // A Deleted answer that claims 2^31 entries in a 6-byte body.
    let mut body = vec![0u8]; // Result::Ok
    body.push(8); // Response::Deleted variant index
    body.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x08]); // varint 2^31
    let bytes = raw_frame(1, Kind::Res as u8, &body);
    let (r, peak) = peak_alloc(|| ServerMsg::read(&mut Cursor::new(&bytes)));
    assert_eq!(r, Err(ProtoError::Decode));
    assert!(peak < 4096, "allocated {peak} bytes");
    // A Deleted answer with one entry more than the bound, each a 1-byte Ok: refused while decoding.
    let mut body = vec![0u8, 8];
    let n = limits::DELETE_MAX + 1;
    body.extend(varint(n as u64));
    body.extend(std::iter::repeat_n(0u8, n));
    let bytes = raw_frame(1, Kind::Res as u8, &body);
    assert_eq!(
        ServerMsg::read(&mut Cursor::new(&bytes)),
        Err(ProtoError::Decode)
    );
}

fn varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

// ---------------------------------------------------------------------------------------------
// Field bounds: one row of `limits::FIELDS` per field, each tested at its bound and one past it.

enum Msg {
    C(ClientMsg),
    S(ServerMsg),
}

impl Msg {
    fn check(&self) -> Result<(), ProtoError> {
        match self {
            Msg::C(ClientMsg::Req { req, .. }) => req.check(),
            Msg::S(ServerMsg::Res { res, .. }) => res.check(),
            Msg::S(ServerMsg::Evt { evt, .. }) => evt.check(),
            _ => Ok(()),
        }
    }
    /// The frame a peer that skips the bound check would send.
    fn unchecked_frame(&self) -> Vec<u8> {
        match self {
            Msg::C(ClientMsg::Req { stream, req }) => {
                raw_frame(*stream, 1, &postcard::to_stdvec(req).unwrap())
            }
            Msg::S(ServerMsg::Res { stream, res }) => {
                raw_frame(*stream, 2, &postcard::to_stdvec(res).unwrap())
            }
            Msg::S(ServerMsg::Evt { stream, evt }) => {
                raw_frame(*stream, 3, &postcard::to_stdvec(evt).unwrap())
            }
            _ => unreachable!(),
        }
    }
    fn decode(bytes: &[u8], is_client: bool) -> Result<(), ProtoError> {
        if is_client {
            ClientMsg::read(&mut Cursor::new(bytes)).map(|_| ())
        } else {
            ServerMsg::read(&mut Cursor::new(bytes)).map(|_| ())
        }
    }
    fn is_client(&self) -> bool {
        matches!(self, Msg::C(_))
    }
    fn encode(&self) -> Result<Vec<u8>, ProtoError> {
        let mut out = Vec::new();
        match self {
            Msg::C(m) => m.encode(&mut out)?,
            Msg::S(m) => m.encode(&mut out)?,
        }
        Ok(out)
    }
}

fn req(r: Request) -> Msg {
    Msg::C(ClientMsg::Req { stream: 1, req: r })
}
fn ok(r: Response) -> Msg {
    Msg::S(ServerMsg::Res {
        stream: 1,
        res: Ok(r),
    })
}
fn err(e: RpcError) -> Msg {
    Msg::S(ServerMsg::Res {
        stream: 1,
        res: Err(e),
    })
}
fn evt(e: Event) -> Msg {
    Msg::S(ServerMsg::Evt { stream: 1, evt: e })
}

/// How a test value reaches the field a bound row names.
enum Place {
    Bytes(fn(Vec<u8>) -> Msg),
    Text(fn(String) -> Msg),
    Count(fn(usize) -> Msg),
    Range(fn(String, (u32, u32)) -> Msg),
}

fn rel(v: Vec<u8>) -> Vec<u8> {
    v
}

fn welcome() -> Response {
    Response::Welcome {
        proto: PROTO,
        server: "0.1.0".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        user: "u".into(),
        uid: 1000,
        host: "h".into(),
        home: b"/home/u".to_vec(),
        shell: b"/bin/sh".to_vec(),
        install_id: [1; 16],
        git: Some("git version 2.43.0".into()),
    }
}

fn pty_open() -> Request {
    Request::PtyOpen {
        root: Some(0),
        rel: vec![],
        program: Program::Shell,
        env: vec![],
        cols: 80,
        rows: 24,
        px: (0, 0),
    }
}

fn git_run() -> Request {
    Request::GitRun {
        cwd: b"/r".to_vec(),
        args: vec![b"status".to_vec()],
        stdin: None,
        timeout_ms: 1000,
        max_output: 1 << 20,
    }
}

fn matchw(line_text: String, range: (u32, u32)) -> MatchWire {
    MatchWire {
        root: 0,
        rel: b"a.txt".to_vec(),
        line: 1,
        col: 0,
        line_text,
        range,
    }
}

fn search_done(errors: Vec<String>) -> Response {
    Response::SearchDone {
        files: 1,
        matches: 1,
        elapsed_ms: 1,
        truncated: false,
        errors,
    }
}

fn place(field: &str) -> Option<Place> {
    use Place::*;
    Some(match field {
        "Request::Hello.client" => Text(|s| {
            req(Request::Hello {
                proto: PROTO,
                client: s,
            })
        }),
        "Request::OpenRoot.path" => Bytes(|p| req(Request::OpenRoot { path: p })),
        "Request::Browse.dir" => Bytes(|p| {
            req(Request::Browse {
                dir: p,
                hidden: false,
            })
        }),
        "Request::List.rel" => Bytes(|r| {
            req(Request::List {
                root: 0,
                rel: rel(r),
                hidden: false,
                ignored: false,
            })
        }),
        "Request::Stat.rel" => Bytes(|r| req(Request::Stat { root: 0, rel: r })),
        "Request::Hash.rel" => Bytes(|r| req(Request::Hash { root: 0, rel: r })),
        "Request::Read.rel" => Bytes(|r| {
            req(Request::Read {
                root: 0,
                rel: r,
                allow_outside: false,
                max: 1,
            })
        }),
        "Request::Write.rel" => Bytes(|r| {
            req(Request::Write {
                root: 0,
                rel: r,
                expect: Expect::Absent,
                save_id: [0; 16],
                size: 0,
                sha256: [0; 32],
                new_mode: None,
            })
        }),
        "Request::Create.rel" => Bytes(|r| {
            req(Request::Create {
                root: 0,
                rel: r,
                dir: false,
            })
        }),
        "Request::Rename.from" => Bytes(|r| {
            req(Request::Rename {
                root: 0,
                from: r,
                to_root: 0,
                to: b"b".to_vec(),
            })
        }),
        "Request::Rename.to" => Bytes(|r| {
            req(Request::Rename {
                root: 0,
                from: b"a".to_vec(),
                to_root: 0,
                to: r,
            })
        }),
        "Request::Copy.from" => Bytes(|r| {
            req(Request::Copy {
                root: 0,
                from: r,
                to_root: 0,
                to: b"b".to_vec(),
            })
        }),
        "Request::Copy.to" => Bytes(|r| {
            req(Request::Copy {
                root: 0,
                from: b"a".to_vec(),
                to_root: 0,
                to: r,
            })
        }),
        "Request::Delete.rels" => Count(|n| {
            req(Request::Delete {
                root: 0,
                rels: vec![b"a".to_vec(); n],
            })
        }),
        "Request::Delete.rels[]" => Bytes(|r| {
            req(Request::Delete {
                root: 0,
                rels: vec![r],
            })
        }),
        "Request::WatchSet.add+remove" => Count(|n| {
            let item = WatchItem {
                root: 0,
                rel: vec![],
                mode: WatchMode::Dir,
            };
            let half = n / 2;
            req(Request::WatchSet {
                add: vec![item.clone(); half],
                remove: vec![item; n - half],
            })
        }),
        "WatchItem.rel" => Bytes(|r| {
            req(Request::WatchSet {
                add: vec![WatchItem {
                    root: 0,
                    rel: r,
                    mode: WatchMode::Path,
                }],
                remove: vec![],
            })
        }),
        "Request::Search.roots" => Count(|n| {
            req(Request::Search {
                roots: vec![0; n],
                scope: None,
                query: QueryWire::literal("x"),
            })
        }),
        "Request::Search.scope.rel" => Bytes(|r| {
            req(Request::Search {
                roots: vec![0],
                scope: Some((0, r)),
                query: QueryWire::literal("x"),
            })
        }),
        "QueryWire.pattern" => Text(|s| {
            req(Request::Search {
                roots: vec![0],
                scope: None,
                query: QueryWire {
                    pattern: s,
                    regex: false,
                    case_sensitive: true,
                    whole_word: false,
                },
            })
        }),
        "Request::FileList.roots" => Count(|n| req(Request::FileList { roots: vec![0; n] })),
        "Request::GitRun.cwd" => Bytes(|p| {
            let Request::GitRun {
                args,
                stdin,
                timeout_ms,
                max_output,
                ..
            } = git_run()
            else {
                unreachable!()
            };
            req(Request::GitRun {
                cwd: p,
                args,
                stdin,
                timeout_ms,
                max_output,
            })
        }),
        "Request::GitRun.args" => Count(|n| {
            let Request::GitRun {
                cwd,
                stdin,
                timeout_ms,
                max_output,
                ..
            } = git_run()
            else {
                unreachable!()
            };
            req(Request::GitRun {
                cwd,
                args: vec![b"x".to_vec(); n],
                stdin,
                timeout_ms,
                max_output,
            })
        }),
        "Request::GitRun.args[]" => Bytes(|a| {
            let Request::GitRun {
                cwd,
                stdin,
                timeout_ms,
                max_output,
                ..
            } = git_run()
            else {
                unreachable!()
            };
            req(Request::GitRun {
                cwd,
                args: vec![b"log".to_vec(), a],
                stdin,
                timeout_ms,
                max_output,
            })
        }),
        "Request::GitRun.stdin" => Bytes(|s| {
            let Request::GitRun {
                cwd,
                args,
                timeout_ms,
                max_output,
                ..
            } = git_run()
            else {
                unreachable!()
            };
            req(Request::GitRun {
                cwd,
                args,
                stdin: Some(s),
                timeout_ms,
                max_output,
            })
        }),
        "Request::GitProbe.paths" => Count(|n| {
            req(Request::GitProbe {
                paths: vec![b"/r".to_vec(); n],
            })
        }),
        "Request::GitProbe.paths[]" => Bytes(|p| req(Request::GitProbe { paths: vec![p] })),
        "Request::Which.names" => Count(|n| {
            req(Request::Which {
                names: vec!["git".into(); n],
            })
        }),
        "Request::Which.names[]" => Text(|s| req(Request::Which { names: vec![s] })),
        "Request::PtyOpen.rel" => Bytes(|r| {
            let Request::PtyOpen {
                root,
                program,
                env,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            req(Request::PtyOpen {
                root,
                rel: r,
                program,
                env,
                cols,
                rows,
                px,
            })
        }),
        "Program::Agent.args" => Count(|n| {
            let Request::PtyOpen {
                root,
                rel,
                env,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            let program = Program::Agent {
                tool: AgentTool::Claude,
                args: vec![b"-c".to_vec(); n],
            };
            req(Request::PtyOpen {
                root,
                rel,
                program,
                env,
                cols,
                rows,
                px,
            })
        }),
        "Program::Agent.args[]" => Bytes(|a| {
            let Request::PtyOpen {
                root,
                rel,
                env,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            let program = Program::Agent {
                tool: AgentTool::Codex,
                args: vec![a],
            };
            req(Request::PtyOpen {
                root,
                rel,
                program,
                env,
                cols,
                rows,
                px,
            })
        }),
        "Request::PtyOpen.env" => Count(|n| {
            let Request::PtyOpen {
                root,
                rel,
                program,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            req(Request::PtyOpen {
                root,
                rel,
                program,
                env: vec![("LANG".into(), b"C".to_vec()); n],
                cols,
                rows,
                px,
            })
        }),
        "Request::PtyOpen.env[].name" => Text(|s| {
            let Request::PtyOpen {
                root,
                rel,
                program,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            req(Request::PtyOpen {
                root,
                rel,
                program,
                env: vec![(s, b"C".to_vec())],
                cols,
                rows,
                px,
            })
        }),
        "Request::PtyOpen.env[].value" => Bytes(|v| {
            let Request::PtyOpen {
                root,
                rel,
                program,
                cols,
                rows,
                px,
                ..
            } = pty_open()
            else {
                unreachable!()
            };
            req(Request::PtyOpen {
                root,
                rel,
                program,
                env: vec![("LANG".into(), v)],
                cols,
                rows,
                px,
            })
        }),
        "Response::Welcome.server" => Text(|s| {
            let Response::Welcome {
                proto,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server: s,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.os" => Text(|s| {
            let Response::Welcome {
                proto,
                server,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os: s,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.arch" => Text(|s| {
            let Response::Welcome {
                proto,
                server,
                os,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch: s,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.user" => Text(|s| {
            let Response::Welcome {
                proto,
                server,
                os,
                arch,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch,
                user: s,
                uid,
                host,
                home,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.host" => Text(|s| {
            let Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                home,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host: s,
                home,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.home" => Bytes(|p| {
            let Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                shell,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home: p,
                shell,
                install_id,
                git,
            })
        }),
        "Response::Welcome.shell" => Bytes(|p| {
            let Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home,
                install_id,
                git,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell: p,
                install_id,
                git,
            })
        }),
        "Response::Welcome.git" => Text(|s| {
            let Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                ..
            } = welcome()
            else {
                unreachable!()
            };
            ok(Response::Welcome {
                proto,
                server,
                os,
                arch,
                user,
                uid,
                host,
                home,
                shell,
                install_id,
                git: Some(s),
            })
        }),
        "Response::Root.real" => Bytes(|p| {
            ok(Response::Root {
                root: 0,
                real: p,
                dev: 1,
                ino: 2,
            })
        }),
        "Response::Deleted" => Count(|n| ok(Response::Deleted(vec![Ok(()); n]))),
        "Response::SearchDone.errors" => Count(|n| ok(search_done(vec!["e".into(); n]))),
        "Response::SearchDone.errors[]" => Text(|s| ok(search_done(vec![s]))),
        "Response::GitDone.stderr" => Bytes(|b| {
            ok(Response::GitDone {
                code: 1,
                stderr: b,
                truncated: false,
            })
        }),
        "Response::Probes" => Count(|n| ok(Response::Probes(vec![None; n]))),
        "PathProbe.head" => Text(|s| {
            ok(Response::Probes(vec![Some(PathProbe {
                is_dir: false,
                len: 1,
                mtime_ns: 0,
                head: Some(s),
            })]))
        }),
        "Response::Found" => Count(|n| ok(Response::Found(vec![None; n]))),
        "Response::Found[]" => Bytes(|p| ok(Response::Found(vec![Some(p)]))),
        "Event::DirBatch" => Count(|n| {
            evt(Event::DirBatch(vec![
                DirEntry {
                    name: b"a".to_vec(),
                    kind: EntryKind::File,
                    ignored: false
                };
                n
            ]))
        }),
        "DirEntry.name" => Bytes(|b| {
            evt(Event::DirBatch(vec![DirEntry {
                name: b,
                kind: EntryKind::Dir,
                ignored: true,
            }]))
        }),
        "FsWire.rel" => Bytes(|r| evt(Event::Fs(FsWire::Renamed((0, b"a".to_vec()), (0, r))))),
        "FsWire::Error" => Text(|s| evt(Event::Fs(FsWire::Error(s)))),
        "Event::SearchBatch" => {
            Count(|n| evt(Event::SearchBatch(vec![matchw("x".into(), (0, 1)); n])))
        }
        "MatchWire.rel" => Bytes(|r| {
            let mut m = matchw("x".into(), (0, 1));
            m.rel = r;
            evt(Event::SearchBatch(vec![m]))
        }),
        "MatchWire.line_text" => Text(|s| evt(Event::SearchBatch(vec![matchw(s, (0, 0))]))),
        "MatchWire.range" => Range(|s, r| evt(Event::SearchBatch(vec![matchw(s, r)]))),
        "Event::Files" => Count(|n| evt(Event::Files(vec![(0, b"a".to_vec()); n]))),
        "Event::Files[].rel" => Bytes(|r| evt(Event::Files(vec![(0, r)]))),
        "RpcError::OutsideRoot.target" => Bytes(|t| err(RpcError::OutsideRoot { target: t })),
        "RpcError::Busy" => Text(|s| err(RpcError::Busy(s))),
        "RpcError::BadRequest" => Text(|s| err(RpcError::BadRequest(s))),
        "RpcError::Io.msg" => Text(|s| err(RpcError::Io { kind: 2, msg: s })),
        _ => return None,
    })
}

fn a(n: usize) -> Vec<u8> {
    vec![b'a'; n]
}

fn abs(n: usize) -> Vec<u8> {
    let mut v = b"/".to_vec();
    v.extend(a(n - 1));
    v
}

/// (accepted, refused) byte values for a rule.
fn byte_cases(rule: Rule) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    match rule {
        Rule::Path => (
            vec![
                b"/".to_vec(),
                abs(limits::PATH_MAX),
                b"/a b/\xff\x01".to_vec(),
            ],
            vec![
                vec![],
                b"a".to_vec(),
                abs(limits::PATH_MAX + 1),
                b"/a\0b".to_vec(),
            ],
        ),
        Rule::Rel => (
            vec![
                vec![],
                b"a/b".to_vec(),
                b".x/..y/z.".to_vec(),
                a(limits::PATH_MAX),
                b"\xff".to_vec(),
            ],
            vec![
                b"/a".to_vec(),
                b"a//b".to_vec(),
                b"a/".to_vec(),
                b".".to_vec(),
                b"./a".to_vec(),
                b"a/../b".to_vec(),
                b"..".to_vec(),
                a(limits::PATH_MAX + 1),
                b"a\0".to_vec(),
            ],
        ),
        Rule::Name => (
            vec![
                b"a".to_vec(),
                a(limits::NAME_MAX),
                b".x".to_vec(),
                b"...".to_vec(),
            ],
            vec![
                vec![],
                a(limits::NAME_MAX + 1),
                b"a/b".to_vec(),
                b".".to_vec(),
                b"..".to_vec(),
                b"a\0".to_vec(),
            ],
        ),
        Rule::Arg(n) => (
            vec![vec![], a(n), b"-\xff".to_vec()],
            vec![a(n + 1), b"a\0b".to_vec()],
        ),
        Rule::Bytes(n) => (vec![vec![], vec![0; n]], vec![vec![0; n + 1]]),
        other => panic!("no byte cases for {other:?}"),
    }
}

fn text_cases(rule: Rule) -> (Vec<String>, Vec<String>) {
    let s = |n: usize| "a".repeat(n);
    match rule {
        Rule::Text(n) => (
            vec![String::new(), s(n), format!("{}é", s(n - 2))],
            vec![s(n + 1), format!("{}é", s(n - 1))],
        ),
        Rule::ToolName => (
            vec!["claude".into(), "a.b-c_9".into(), s(limits::TOOL_NAME_MAX)],
            vec![
                String::new(),
                "Claude".into(),
                "a b".into(),
                "a/b".into(),
                s(limits::TOOL_NAME_MAX + 1),
            ],
        ),
        Rule::EnvName => (
            vec!["LANG".into(), "LC_ALL".into(), s(limits::TEXT_MAX)],
            vec![
                String::new(),
                "A=B".into(),
                "A\0".into(),
                s(limits::TEXT_MAX + 1),
            ],
        ),
        other => panic!("no text cases for {other:?}"),
    }
}

fn assert_refused(field: &str, m: &Msg) {
    assert_eq!(
        m.check(),
        Err(ProtoError::Bound(field_static(field))),
        "{field}: check"
    );
    assert_eq!(
        m.encode(),
        Err(ProtoError::Bound(field_static(field))),
        "{field}: encode"
    );
    let raw = m.unchecked_frame();
    if raw.len() <= HEADER_LEN + MAX_BODY {
        assert!(
            Msg::decode(&raw, m.is_client()).is_err(),
            "{field}: a peer's out-of-bound value must be refused"
        );
    }
}

fn assert_accepted(field: &str, m: &Msg) {
    assert_eq!(m.check(), Ok(()), "{field}: check");
    if let Ok(bytes) = m.encode() {
        assert!(
            Msg::decode(&bytes, m.is_client()).is_ok(),
            "{field}: decode"
        );
    } else {
        // Only a value too large for one frame may fail to encode.
        assert!(
            matches!(m.encode(), Err(ProtoError::Oversized { .. })),
            "{field}"
        );
    }
}

fn field_static(field: &str) -> &'static str {
    FIELDS
        .iter()
        .find(|f| f.field == field)
        .map(|f| f.field)
        .unwrap()
}

#[test]
fn every_field_bound_row_is_tested_at_and_past_its_limit() {
    let mut missing = Vec::new();
    for f in FIELDS {
        let Some(p) = place(f.field) else {
            missing.push(f.field);
            continue;
        };
        match (p, f.rule) {
            (Place::Bytes(mk), rule) => {
                let (good, bad) = byte_cases(rule);
                good.into_iter()
                    .for_each(|v| assert_accepted(f.field, &mk(v)));
                bad.into_iter()
                    .for_each(|v| assert_refused(f.field, &mk(v)));
            }
            (Place::Text(mk), rule) => {
                let (good, bad) = text_cases(rule);
                good.into_iter()
                    .for_each(|v| assert_accepted(f.field, &mk(v)));
                bad.into_iter()
                    .for_each(|v| assert_refused(f.field, &mk(v)));
            }
            (Place::Count(mk), Rule::Items(n)) => {
                assert_accepted(f.field, &mk(0));
                assert_accepted(f.field, &mk(n));
                assert_refused(f.field, &mk(n + 1));
            }
            (Place::Range(mk), Rule::Range) => {
                for (s, r) in [
                    ("abc", (0, 3)),
                    ("abc", (1, 1)),
                    ("aé", (1, 3)),
                    ("", (0, 0)),
                ] {
                    assert_accepted(f.field, &mk(s.into(), r));
                }
                for (s, r) in [
                    ("abc", (0, 4)),
                    ("abc", (2, 1)),
                    ("aé", (2, 3)),
                    ("aé", (0, 2)),
                ] {
                    assert_refused(f.field, &mk(s.into(), r));
                }
            }
            (_, rule) => panic!("{}: placement does not fit rule {rule:?}", f.field),
        }
    }
    assert!(missing.is_empty(), "bound rows without a test: {missing:?}");
}

#[test]
fn bound_table_names_are_unique_and_lists_match_the_contract() {
    let mut names: Vec<_> = FIELDS.iter().map(|f| f.field).collect();
    names.sort();
    let n = names.len();
    names.dedup();
    assert_eq!(names.len(), n, "duplicate rows");
    let rule = |name: &str| FIELDS.iter().find(|f| f.field == name).map(|f| f.rule);
    // Values written in the plan's bound paragraph.
    assert_eq!(rule("Request::Delete.rels"), Some(Rule::Items(1024)));
    assert_eq!(
        rule("Request::WatchSet.add+remove"),
        Some(Rule::Items(1024))
    );
    assert_eq!(rule("Request::GitRun.args"), Some(Rule::Items(64)));
    assert_eq!(rule("Request::GitRun.args[]"), Some(Rule::Arg(4096)));
    assert_eq!(
        rule("Request::GitRun.stdin"),
        Some(Rule::Bytes(1024 * 1024))
    );
    assert_eq!(rule("Request::GitProbe.paths"), Some(Rule::Items(256)));
    assert_eq!(rule("Request::Which.names"), Some(Rule::Items(8)));
    assert_eq!(rule("Request::Which.names[]"), Some(Rule::ToolName));
    assert_eq!(rule("Request::PtyOpen.env"), Some(Rule::Items(32)));
    assert_eq!(rule("Request::Search.roots"), Some(Rule::Items(64)));
    assert_eq!(rule("Request::FileList.roots"), Some(Rule::Items(64)));
    assert_eq!(rule("Response::SearchDone.errors"), Some(Rule::Items(32)));
    assert_eq!(rule("Response::SearchDone.errors[]"), Some(Rule::Text(256)));
    assert_eq!(rule("PathProbe.head"), Some(Rule::Text(256)));
    assert_eq!(rule("RpcError::Io.msg"), Some(Rule::Text(256)));
    assert_eq!(
        (limits::PATH_MAX, limits::NAME_MAX, limits::TEXT_MAX),
        (4096, 255, 256)
    );
    assert_eq!(
        (MAX_BODY, MAX_DATA, limits::INITIAL_PTY_CREDIT),
        (262_144, 65_536, 262_144)
    );
    assert_eq!(
        (limits::MAX_STREAMS, limits::MAX_PTYS, limits::MAX_FILE),
        (64, 16, 16 * 1024 * 1024)
    );
}

// ---------------------------------------------------------------------------------------------
// SEC-R7: the server can only answer and push events on streams the client opened.

/// Exhaustive on purpose (no `_` arm): adding a server→client variant fails to compile here,
/// so the reviewer sees it and decides whether the client may act on it.
fn server_variant(m: &ServerMsg) -> &'static str {
    match m {
        ServerMsg::Res { res: Ok(r), .. } => match r {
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
        },
        ServerMsg::Res { res: Err(_), .. } => "Error",
        ServerMsg::Evt { evt, .. } => match evt {
            Event::DirBatch(_) => "DirBatch",
            Event::Fs(_) => "Fs",
            Event::SearchBatch(_) => "SearchBatch",
            Event::Files(_) => "Files",
            Event::PtyStarted { .. } => "PtyStarted",
            Event::PtyFg { .. } => "PtyFg",
        },
        ServerMsg::Data { .. } => "Data",
        ServerMsg::End { .. } => "End",
        ServerMsg::Pong(_) => "Pong",
        ServerMsg::InputCredit { .. } => "InputCredit",
    }
}

#[test]
fn server_to_client_messages_are_answers_and_stream_events_only() {
    // Reviewed list: none of these names a local program, local path, URL, clipboard or setting.
    let allowed = [
        "Welcome",
        "Root",
        "Ok",
        "Dir",
        "Stat",
        "Token",
        "ReadDone",
        "Written",
        "Deleted",
        "SearchDone",
        "FileListDone",
        "GitDone",
        "Probes",
        "Found",
        "PtyExit",
        "Error",
        "DirBatch",
        "Fs",
        "SearchBatch",
        "Files",
        "PtyStarted",
        "PtyFg",
        "Data",
        "End",
        "Pong",
        "InputCredit",
    ];
    for m in [
        ServerMsg::Res {
            stream: 1,
            res: Ok(Response::Ok),
        },
        ServerMsg::Evt {
            stream: 1,
            evt: Event::PtyFg {
                shell: true,
                pgid: 1,
            },
        },
        ServerMsg::Pong(0),
        ServerMsg::InputCredit {
            stream: 1,
            bytes: 1,
        },
    ] {
        assert!(allowed.contains(&server_variant(&m)));
    }
    // No server→client kind opens a stream or asks the client for anything.
    for k in [Kind::Req, Kind::Cancel, Kind::Credit, Kind::Ping] {
        assert!(!k.sent_by(Side::Server));
    }
}

// ---------------------------------------------------------------------------------------------
// Start marker (SEC-R5)

fn nonce() -> Nonce {
    Nonce::from_bytes([0xab, 0xcd, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0xfe, 0xff])
}

#[test]
fn start_line_round_trips_and_is_strict() {
    let line = marker::start_line(&nonce());
    assert_eq!(line, b"VRC1 abcd000102030405060708090a0bfeff\n".to_vec());
    assert_eq!(line.len(), START_LINE_LEN);
    assert_eq!(marker::parse_start_line(&line), Ok(nonce()));
    let bad: [&[u8]; 7] = [
        b"VRC1 ABCD000102030405060708090a0bfeff\n",
        b"VRC1 abcd000102030405060708090a0bfef\n",
        b"VRC1 abcd000102030405060708090a0bfeff",
        b"VRC2 abcd000102030405060708090a0bfeff\n",
        b"VRC1  bcd000102030405060708090a0bfeff\n",
        b"VRC1 abcd000102030405060708090a0bfefg\n",
        b"VRC1 abcd000102030405060708090a0bfeff\r",
    ];
    for b in bad {
        assert_eq!(
            marker::parse_start_line(b),
            Err(ProtoError::BadStartLine),
            "{:?}",
            String::from_utf8_lossy(b)
        );
    }
}

#[test]
fn read_start_line_takes_exactly_the_line() {
    let mut input = marker::start_line(&nonce());
    input.extend(client(&ClientMsg::Ping(5)));
    let mut cur = Cursor::new(&input);
    assert_eq!(marker::read_start_line(&mut cur), Ok(nonce()));
    assert_eq!(ClientMsg::read(&mut cur), Ok(Some(ClientMsg::Ping(5))));
    assert_eq!(
        marker::read_start_line(&mut Cursor::new(b"VRC1 ab\n")),
        Err(ProtoError::Truncated)
    );
}

#[test]
fn nonce_is_not_printed_by_debug() {
    let s = format!("{:?}", nonce());
    assert!(!s.contains("abcd"), "{s}");
}

#[test]
fn marker_after_noise_fake_frames_and_a_wrong_nonce_is_found() {
    let real = marker::start_marker(&nonce());
    assert_eq!(real.len(), MARKER_LEN);
    assert_eq!(&real[..6], b"\0VRS1 ");
    let wrong = marker::start_marker(&Nonce::from_bytes([0xab; 16]));
    let mut input = b"Welcome to Ubuntu\r\nLast login: x\n".to_vec();
    input.extend(server(&ServerMsg::Res {
        stream: 1,
        res: Ok(Response::Ok),
    }));
    input.extend(&wrong);
    input.extend(&real[..20]); // a cut-off copy of the real marker
    input.extend(b"more motd\n");
    let noise_len = input.len();
    input.extend(&real);
    let after = server(&ServerMsg::Pong(1));
    input.extend(&after);
    for step in [1usize, 3, 38, 39, 40, 4096] {
        let mut sc = MarkerScanner::new(&nonce());
        let mut rest: Option<Vec<u8>> = None;
        for chunk in input.chunks(step) {
            if let Some(r) = rest.as_mut() {
                r.extend_from_slice(chunk);
                continue;
            }
            match sc.feed(chunk).unwrap() {
                Scan::More => {}
                Scan::Found(r) => rest = Some(r.to_vec()),
            }
        }
        assert_eq!(rest.as_deref(), Some(&after[..]), "step {step}");
        assert_eq!(sc.dropped(), noise_len as u64);
        assert_eq!(sc.tail(), &input[..noise_len]);
    }
}

#[test]
fn noise_up_to_the_cap_is_accepted_and_one_byte_more_is_not() {
    let real = marker::start_marker(&nonce());
    let mut ok_input = vec![b'x'; limits::PRE_MARKER_MAX];
    ok_input.extend(&real);
    let mut sc = MarkerScanner::new(&nonce());
    assert!(matches!(sc.feed(&ok_input), Ok(Scan::Found(r)) if r.is_empty()));
    assert_eq!(sc.tail().len(), limits::PRE_MARKER_TAIL);

    let mut bad = vec![b'x'; limits::PRE_MARKER_MAX + 1];
    bad.extend(&real);
    let mut sc = MarkerScanner::new(&nonce());
    assert_eq!(sc.feed(&bad).err(), Some(ProtoError::StartGarbage));
    let mut sc = MarkerScanner::new(&nonce());
    let mut res = Ok(Scan::More);
    for b in bad.chunks(1000) {
        res = sc.feed(b);
        if res.is_err() {
            break;
        }
    }
    assert_eq!(res.err(), Some(ProtoError::StartGarbage));
}

#[test]
fn a_megabyte_of_noise_fails_with_bounded_memory() {
    let noise = vec![b'z'; 4096];
    let mut sc = MarkerScanner::new(&nonce());
    let (res, peak) = peak_alloc(|| {
        for _ in 0..256 {
            sc.feed(&noise)?;
        }
        Ok(())
    });
    assert_eq!(res, Err(ProtoError::StartGarbage));
    assert!(peak < 3 * 4096 + 1024, "scanner held {peak} bytes");
    assert!(sc.tail().len() <= limits::PRE_MARKER_TAIL);
}

// ---------------------------------------------------------------------------------------------
// Hostile input: random and mutated bytes into both decoders never panic, any error is a
// ProtoError, allocation stays bounded (SEC-R6, AC-R22). 100k cases per decoder in total.

fn decode_all(bytes: &[u8], from: Side, chunks: &[usize]) -> usize {
    let mut dec = FrameDecoder::new(from);
    let mut input = bytes;
    let mut i = 0usize;
    let mut frames = 0;
    while !input.is_empty() {
        let n = chunks
            .get(i % chunks.len().max(1))
            .copied()
            .unwrap_or(1)
            .clamp(1, input.len());
        i += 1;
        let (mut part, rest) = input.split_at(n);
        input = rest;
        loop {
            match dec.feed(&mut part) {
                Ok(Some(f)) => {
                    frames += 1;
                    let _ = match from {
                        Side::Client => ClientMsg::from_frame(f).map(|_| ()),
                        Side::Server => ServerMsg::from_frame(f).map(|_| ()),
                    };
                }
                Ok(None) => break,
                Err(_) => return frames,
            }
        }
    }
    frames
}

fn golden_frames() -> Vec<(Side, Vec<u8>)> {
    let mut out = Vec::new();
    for (file, side) in [("client.txt", Side::Client), ("server.txt", Side::Server)] {
        let path = format!("{}/tests/golden/{file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for line in text.lines() {
            if let Some((_, hex)) = line.split_once(' ') {
                let bytes = (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                    .collect();
                out.push((side, bytes));
            }
        }
    }
    out
}

fn golden_for(side: Side) -> &'static [Vec<u8>] {
    static CLIENT: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    static SERVER: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    let cell = if side == Side::Client {
        &CLIENT
    } else {
        &SERVER
    };
    cell.get_or_init(|| {
        golden_frames()
            .into_iter()
            .filter(|(s, _)| *s == side)
            .map(|(_, b)| b)
            .collect()
    })
}

fn mutate(
    mut bytes: Vec<u8>,
    flips: Vec<(prop::sample::Index, u8)>,
    cut: Option<prop::sample::Index>,
) -> Vec<u8> {
    for (at, v) in flips {
        let i = at.index(bytes.len());
        bytes[i] ^= v | 1;
    }
    if let Some(cut) = cut {
        bytes.truncate(cut.index(bytes.len() + 1));
    }
    bytes
}

// Per decoder: 50k random byte streams + 25k random bodies behind a valid header + 25k mutated
// golden frames = 100k cases (SEC-R6 verify).
const RANDOM_CASES: u32 = 50_000;
const BODY_CASES: u32 = 25_000;
const MUTATED_CASES: u32 = 25_000;

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config(RANDOM_CASES))]

    #[test]
    fn client_decoder_random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512),
                                               chunks in proptest::collection::vec(1usize..64, 1..8)) {
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Client, &chunks));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }

    #[test]
    fn server_decoder_random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512),
                                               chunks in proptest::collection::vec(1usize..64, 1..8)) {
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Server, &chunks));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }
}

proptest! {
    #![proptest_config(config(BODY_CASES))]

    #[test]
    fn client_decoder_random_body_never_panics(body in proptest::collection::vec(any::<u8>(), 1..2048),
                                               stream in 1u32..4) {
        let bytes = raw_frame(stream, Kind::Req as u8, &body);
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Client, &[bytes.len()]));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }

    #[test]
    fn server_decoder_random_body_never_panics(evt in any::<bool>(),
                                               body in proptest::collection::vec(any::<u8>(), 1..2048),
                                               stream in 1u32..4) {
        let kind = if evt { Kind::Evt } else { Kind::Res };
        let bytes = raw_frame(stream, kind as u8, &body);
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Server, &[bytes.len()]));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }
}

proptest! {
    #![proptest_config(config(MUTATED_CASES))]

    #[test]
    fn client_decoder_mutated_golden_never_panics(pick in any::<prop::sample::Index>(),
                                                  flips in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
                                                  cut in proptest::option::of(any::<prop::sample::Index>())) {
        let all = golden_for(Side::Client);
        prop_assert!(!all.is_empty(), "golden files missing");
        let bytes = mutate(all[pick.index(all.len())].clone(), flips, cut);
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Client, &[7, 1, 64]));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }

    #[test]
    fn server_decoder_mutated_golden_never_panics(pick in any::<prop::sample::Index>(),
                                                  flips in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
                                                  cut in proptest::option::of(any::<prop::sample::Index>())) {
        let all = golden_for(Side::Server);
        prop_assert!(!all.is_empty(), "golden files missing");
        let bytes = mutate(all[pick.index(all.len())].clone(), flips, cut);
        let (_, peak) = peak_alloc(|| decode_all(&bytes, Side::Server, &[7, 1, 64]));
        prop_assert!(peak <= TIGHT_ALLOC_CAP);
    }
}

#[test]
fn worst_case_bodies_stay_under_the_allocation_cap() {
    // Every list claims its bound in the smallest encoding, filling a whole frame.
    let mut worst = 0usize;
    let cases: Vec<(Side, Vec<u8>)> = vec![
        (
            Side::Server,
            raw_frame(1, 3, &{
                // DirBatch of max entries with 1-byte names.
                let mut b = vec![0u8];
                b.extend(varint(limits::BATCH_MAX as u64));
                for _ in 0..limits::BATCH_MAX {
                    b.extend([1, b'a', 0, 0]);
                }
                b
            }),
        ),
        (
            Side::Server,
            raw_frame(1, 3, &{
                let mut b = vec![0u8];
                b.extend(varint(1));
                b.extend(varint(MAX_BODY as u64 - 8));
                b.extend(vec![b'a'; MAX_BODY - 8]);
                b.truncate(MAX_BODY);
                b
            }),
        ),
        (
            Side::Client,
            raw_frame(1, 1, &{
                let n = limits::GIT_ARGS_MAX;
                let Request::GitRun { .. } = git_run() else {
                    unreachable!()
                };
                let r = Request::GitRun {
                    cwd: b"/r".to_vec(),
                    args: vec![a(MAX_BODY / n - 8); n],
                    stdin: None,
                    timeout_ms: 1,
                    max_output: 1,
                };
                postcard::to_stdvec(&r).unwrap()
            }),
        ),
    ];
    for (side, bytes) in cases {
        assert!(
            bytes.len() <= HEADER_LEN + MAX_BODY,
            "case too big: {}",
            bytes.len()
        );
        let (_, peak) = peak_alloc(|| decode_all(&bytes, side, &[bytes.len()]));
        worst = worst.max(peak);
    }
    eprintln!("worst-case decode allocation: {worst} bytes (body cap {MAX_BODY})");
    assert!(worst <= TIGHT_ALLOC_CAP, "peak {worst}");
}

// ---------------------------------------------------------------------------------------------
// The codec source has no panicking shortcut on peer data (SEC-R6 verify).

#[test]
fn codec_source_has_no_panicking_calls() {
    let dir = format!("{}/src", env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "rs") {
            seen += 1;
            let text = std::fs::read_to_string(&p).unwrap();
            for word in [
                ".unwrap()",
                ".expect(",
                "panic!(",
                "unreachable!(",
                "todo!(",
                "unimplemented!(",
                "unsafe ",
            ] {
                assert!(!text.contains(word), "{} contains {word}", p.display());
            }
        }
    }
    assert!(seen >= 5, "expected lib, frame, msg, limits, marker");
}
