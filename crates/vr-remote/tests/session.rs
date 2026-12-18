//! Session, pipe transport and `Remote` facade against a scripted fake helper (R6).
//!
//! The fake speaks raw frames through `vr_proto`, so every hostile case (noise, bad frames, frames
//! on the wrong stream, too much data) can be produced exactly.

mod session {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::thread;
    use std::time::{Duration, Instant};

    use vr_proto::PROTO;
    use vr_proto::limits::{INITIAL_PTY_CREDIT, MAX_DATA, MAX_PTYS, MAX_STREAMS};
    use vr_proto::marker::{self, Nonce, START_LINE_LEN};
    use vr_proto::msg::{
        ClientMsg, DirEntry, EntryKind, Event, FsWire, Program, Request, Response, RpcError,
        ServerMsg, Stamp, Token,
    };
    use vr_remote::error::{ConnectError, RemoteError, Step, Violation};
    use vr_remote::remote::{FailReason, HostInfo, LinkState, Remote, RemoteEvent};
    use vr_remote::session::{Item, Session, SessionOptions, SessionState, Stream};
    use vr_remote::transport::{self, PipePeer};

    const SERVER: &str = "vr-server 0.1.0-test";
    const T: Duration = Duration::from_secs(30);

    fn opts() -> SessionOptions {
        let mut o = SessionOptions::new(SERVER);
        o.start_timeout = Duration::from_secs(5);
        // Far away so heartbeats never show up in tests that do not ask for them.
        o.ping_every = Duration::from_secs(3600);
        o.stall_after = Duration::from_secs(7200);
        o
    }

    fn welcome() -> Response {
        Response::Welcome {
            proto: PROTO,
            server: SERVER.into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            user: "alice".into(),
            uid: 1000,
            host: "box".into(),
            home: b"/home/alice".to_vec(),
            shell: b"/bin/bash".to_vec(),
            install_id: [7; 16],
            git: Some("git version 2.43.0".into()),
        }
    }

    struct Fake {
        r: UnixStream,
        w: UnixStream,
    }

    impl Fake {
        fn new(p: PipePeer) -> Self {
            p.reader.set_read_timeout(Some(T)).unwrap();
            Fake {
                r: p.reader,
                w: p.writer,
            }
        }

        fn start_line(&mut self) -> Nonce {
            let mut line = [0u8; START_LINE_LEN];
            self.r.read_exact(&mut line).unwrap();
            marker::parse_start_line(&line).unwrap()
        }

        fn raw(&mut self, b: &[u8]) {
            // A killed transport is a valid outcome for hostile tests.
            let _ = self.w.write_all(b);
        }

        fn send(&mut self, m: ServerMsg) {
            let mut out = Vec::new();
            m.encode(&mut out).unwrap();
            self.raw(&out);
        }

        fn res(&mut self, stream: u32, res: Result<Response, RpcError>) {
            self.send(ServerMsg::Res { stream, res });
        }

        /// Next client message, skipping heartbeats; `None` at EOF.
        fn recv(&mut self) -> Option<ClientMsg> {
            loop {
                match ClientMsg::read(&mut self.r) {
                    Ok(Some(ClientMsg::Ping(_))) => continue,
                    Ok(m) => return m,
                    Err(_) => return None,
                }
            }
        }

        fn req(&mut self) -> (u32, Request) {
            match self.recv() {
                Some(ClientMsg::Req { stream, req }) => (stream, req),
                other => panic!("expected a request, got {other:?}"),
            }
        }

        /// True when the client closed its side (EOF) within the read timeout.
        fn sees_eof(&mut self) -> bool {
            let mut b = [0u8; 4096];
            loop {
                match self.r.read(&mut b) {
                    Ok(0) => return true,
                    Ok(_) => continue,
                    Err(_) => return false,
                }
            }
        }
    }

    fn handshake(f: &mut Fake) {
        let n = f.start_line();
        f.raw(&marker::start_marker(&n));
        let (id, req) = f.req();
        assert_eq!(id, 1, "Hello opens stream 1 (D50)");
        assert!(
            matches!(req, Request::Hello { proto: PROTO, .. }),
            "{req:?}"
        );
        f.res(1, Ok(welcome()));
    }

    type Started = thread::JoinHandle<Result<(Session, HostInfo), ConnectError>>;
    type Script = Box<dyn Fn(&mut Fake)>;

    fn start_with(o: SessionOptions) -> (Started, Fake) {
        let (t, peer) = transport::pipe().unwrap();
        let h = thread::spawn(move || Session::start(t, o));
        (h, Fake::new(peer))
    }

    fn connect_with(o: SessionOptions) -> (Session, HostInfo, Fake) {
        let (h, mut f) = start_with(o);
        handshake(&mut f);
        let (s, info) = h.join().unwrap().unwrap();
        (s, info, f)
    }

    fn connect() -> (Session, Fake) {
        let (s, _, f) = connect_with(opts());
        (s, f)
    }

    fn wait_state(s: &Session, want: impl Fn(&SessionState) -> bool) -> SessionState {
        let end = Instant::now() + T;
        loop {
            let st = s.state();
            if want(&st) || Instant::now() > end {
                return st;
            }
            thread::yield_now();
            thread::park_timeout(Duration::from_millis(5));
        }
    }

    fn violated(s: &Session) -> Violation {
        match wait_state(s, |st| matches!(st, SessionState::Violated(_))) {
            SessionState::Violated(v) => v,
            other => panic!("expected a protocol violation, state is {other:?}"),
        }
    }

    fn stamp() -> Stamp {
        Stamp {
            dev: 1,
            ino: 2,
            size: 3,
            mtime_ns: 4,
            ctime_ns: 5,
            mode: 0o644,
        }
    }

    fn token() -> Token {
        Token {
            stamp: stamp(),
            sha256: [9; 32],
        }
    }

    fn stat_req() -> Request {
        Request::Stat {
            root: 0,
            rel: b"a.txt".to_vec(),
        }
    }

    fn read_req(max: u64) -> Request {
        Request::Read {
            root: 0,
            rel: b"a.txt".to_vec(),
            allow_outside: false,
            max,
        }
    }

    fn pty_req() -> Request {
        Request::PtyOpen {
            root: Some(0),
            rel: Vec::new(),
            program: Program::Shell,
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px: (0, 0),
        }
    }

    fn next(st: &mut Stream) -> Result<Item, RemoteError> {
        st.recv()
    }

    // ---------------------------------------------------------------- handshake (SEC-R5)

    #[test]
    fn handshake_skips_noise_fake_frames_and_a_wrong_nonce_marker() {
        let (h, mut f) = start_with(opts());
        let n = f.start_line();
        // MOTD, a fake frame, a marker with another nonce and a cut-off real marker prefix.
        f.raw(b"Welcome to box\r\n\x1b[1mlast login\x1b[0m\n");
        let mut fake = Vec::new();
        ServerMsg::Res {
            stream: 1,
            res: Ok(welcome()),
        }
        .encode(&mut fake)
        .unwrap();
        f.raw(&fake);
        f.raw(&marker::start_marker(&Nonce::from_bytes([0xee; 16])));
        let real = marker::start_marker(&n);
        f.raw(&real[..10]);
        f.raw(&real[10..]);
        let (id, req) = f.req();
        assert_eq!(id, 1);
        assert!(matches!(req, Request::Hello { .. }));
        f.res(1, Ok(welcome()));
        let (s, info) = h.join().unwrap().unwrap();
        assert_eq!(s.state(), SessionState::Connected);
        assert_eq!(info.user, "alice");
        assert_eq!(info.uid, 1000);
        assert_eq!(info.home, PathBuf::from("/home/alice"));
        assert_eq!(info.shell, PathBuf::from("/bin/bash"));
        assert_eq!(info.install_id, [7; 16]);
        assert_eq!(info.server, SERVER);
        assert_eq!(info.git.as_deref(), Some("git version 2.43.0"));
    }

    #[test]
    fn the_start_line_is_the_first_thing_written_and_nonces_are_fresh() {
        let mut seen = Vec::new();
        for _ in 0..3 {
            let (t, peer) = transport::pipe().unwrap();
            let mut o = opts();
            o.start_timeout = Duration::from_millis(200);
            let h = thread::spawn(move || Session::start(t, o));
            let mut f = Fake::new(peer);
            // The very first bytes are exactly one well-formed start line.
            let n = f.start_line();
            seen.push(*n.as_bytes());
            // Nothing else is sent before the marker: the client times out and closes.
            assert!(f.sees_eof());
            assert!(matches!(
                h.join().unwrap(),
                Err(ConnectError::Timeout(Step::Starting))
            ));
        }
        assert_ne!(seen[0], seen[1]);
        assert_ne!(seen[1], seen[2]);
    }

    #[test]
    fn too_much_noise_fails_with_a_sanitized_tail_kept_only_in_details() {
        let (h, mut f) = start_with(opts());
        f.start_line();
        let mut noise = b"\x1b]52;c;ZXZpbA==\x07evil\rline\n".repeat(64);
        noise.resize(1024 * 1024, b'x');
        noise.extend_from_slice(b"\x1b[2Jtail-end");
        f.raw(&noise);
        let err = h.join().unwrap().err().unwrap();
        let ConnectError::StartGarbage { details } = &err else {
            panic!("expected StartGarbage, got {err:?}");
        };
        assert!(details.len() <= 16 * 1024, "details are capped");
        assert!(!details.contains('\x1b'), "ESC never reaches the screen");
        assert!(!details.contains('\r'));
        let shown = err.to_string();
        assert!(
            !shown.contains("evil") && !shown.contains("xxxx"),
            "{shown}"
        );
    }

    #[test]
    fn noise_tail_is_sanitized_for_details() {
        let (h, mut f) = start_with(opts());
        f.start_line();
        let mut noise = vec![b'.'; 70 * 1024];
        noise.extend_from_slice("\x1b[31mred\u{202e}\u{2028}\r\n".as_bytes());
        f.raw(&noise);
        let err = h.join().unwrap().err().unwrap();
        let ConnectError::StartGarbage { details } = err else {
            panic!("{err:?}");
        };
        // Within 64 KiB + one read chunk the tail holds the noise end; it is caret / <U+..> form.
        assert!(!details.contains('\u{202e}') && !details.contains('\u{2028}'));
        assert!(!details.contains('\x1b'));
    }

    #[test]
    fn silent_shell_times_out_and_kills_the_transport() {
        let (h, mut f) = start_with({
            let mut o = opts();
            o.start_timeout = Duration::from_millis(300);
            o
        });
        f.start_line();
        f.raw(b"Password: ");
        let t0 = Instant::now();
        let err = h.join().unwrap().err().unwrap();
        assert!(
            matches!(err, ConnectError::Timeout(Step::Starting)),
            "{err:?}"
        );
        assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
        assert!(f.sees_eof(), "transport killed");
    }

    #[test]
    fn default_start_timeout_is_fifteen_seconds() {
        let o = SessionOptions::new(SERVER);
        assert_eq!(o.start_timeout, Duration::from_secs(15));
        assert_eq!(o.ping_every, Duration::from_secs(5));
        assert_eq!(o.stall_after, Duration::from_secs(15));
    }

    #[test]
    fn end_of_output_before_the_marker_reports_the_sanitized_tail() {
        let (h, mut f) = start_with(opts());
        f.start_line();
        f.raw(b"sh: 1: exec: \x1b[1mvr-server: not found\n");
        drop(f);
        let err = h.join().unwrap().err().unwrap();
        let ConnectError::Ssh { code, tail } = &err else {
            panic!("{err:?}");
        };
        assert_eq!(*code, None);
        assert!(tail.contains("not found"));
        assert!(!tail.contains('\x1b'));
        assert!(
            !err.to_string().contains("not found"),
            "tail only in details"
        );
    }

    #[test]
    fn welcome_must_carry_the_exact_protocol_and_server_version() {
        let cases: Vec<(Response, u16)> = vec![
            (
                {
                    let mut w = welcome();
                    if let Response::Welcome { proto, .. } = &mut w {
                        *proto = PROTO + 1;
                    }
                    w
                },
                PROTO + 1,
            ),
            // A PROTO 2 helper still answers the requests PROTO 3 dropped.
            (
                {
                    let mut w = welcome();
                    if let Response::Welcome { proto, .. } = &mut w {
                        *proto = PROTO - 1;
                    }
                    w
                },
                PROTO - 1,
            ),
            (
                {
                    let mut w = welcome();
                    if let Response::Welcome { server, .. } = &mut w {
                        *server = "vr-server 0.1.0-other".into();
                    }
                    w
                },
                PROTO,
            ),
        ];
        for (w, want) in cases {
            let (h, mut f) = start_with(opts());
            let n = f.start_line();
            f.raw(&marker::start_marker(&n));
            let (id, _) = f.req();
            f.res(id, Ok(w));
            let err = h.join().unwrap().err().unwrap();
            assert_eq!(err, ConnectError::Proto { server: want });
            assert!(f.sees_eof());
        }
        // The helper refusing the client's protocol.
        let (h, mut f) = start_with(opts());
        let n = f.start_line();
        f.raw(&marker::start_marker(&n));
        let (id, _) = f.req();
        f.res(id, Err(RpcError::Proto { server: 9 }));
        assert_eq!(
            h.join().unwrap().err().unwrap(),
            ConnectError::Proto { server: 9 }
        );
    }

    #[test]
    fn anything_but_a_welcome_to_hello_is_a_protocol_error() {
        let bad: Vec<Script> = vec![
            Box::new(|f| f.res(1, Ok(Response::Ok))),
            Box::new(|f| f.res(1, Err(RpcError::Denied))),
            Box::new(|f| {
                f.send(ServerMsg::Evt {
                    stream: 1,
                    evt: Event::PtyStarted { pid: 1 },
                })
            }),
            Box::new(|f| f.res(2, Ok(welcome()))),
            Box::new(|f| f.raw(&[0xff; 9])),
        ];
        for script in bad {
            let (h, mut f) = start_with(opts());
            let n = f.start_line();
            f.raw(&marker::start_marker(&n));
            f.req();
            script(&mut f);
            let err = h.join().unwrap().err().unwrap();
            assert!(matches!(err, ConnectError::Protocol(_)), "{err:?}");
        }
    }

    // ---------------------------------------------------------------- requests and demux

    #[test]
    fn stream_ids_start_after_hello_and_rise() {
        let (s, mut f) = connect();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let mut st = s.open(stat_req()).unwrap();
            let (id, _) = f.req();
            assert_eq!(id, st.id());
            ids.push(id);
            f.res(
                id,
                Ok(Response::Stat(vr_proto::msg::FileStat {
                    kind: EntryKind::File,
                    stamp: stamp(),
                })),
            );
            assert!(matches!(next(&mut st), Ok(Item::Done(_))));
        }
        assert_eq!(ids, vec![2, 3, 4]);
    }

    #[test]
    fn answers_in_any_order_reach_their_own_request() {
        let (s, mut f) = connect();
        let mut a = s.open(stat_req()).unwrap();
        let mut b = s
            .open(Request::Hash {
                root: 0,
                rel: b"b".to_vec(),
            })
            .unwrap();
        let (ia, _) = f.req();
        let (ib, _) = f.req();
        f.res(ib, Ok(Response::Token(token())));
        f.res(ia, Err(RpcError::NotFound));
        assert!(matches!(next(&mut b), Ok(Item::Done(Response::Token(_)))));
        assert!(matches!(
            next(&mut a),
            Err(RemoteError::Rpc(RpcError::NotFound))
        ));
        assert_eq!(s.open_streams(), 0);
    }

    #[test]
    fn call_returns_the_response() {
        let (s, mut f) = connect();
        let s2 = s.clone();
        let h = thread::spawn(move || s2.call(stat_req(), T));
        let (id, req) = f.req();
        assert_eq!(req, stat_req());
        f.res(
            id,
            Ok(Response::Stat(vr_proto::msg::FileStat {
                kind: EntryKind::Dir,
                stamp: stamp(),
            })),
        );
        assert!(matches!(h.join().unwrap(), Ok(Response::Stat(_))));
    }

    #[test]
    fn list_events_arrive_before_the_answer() {
        let (s, mut f) = connect();
        let mut st = s
            .open(Request::List {
                root: 0,
                rel: Vec::new(),
                hidden: false,
                ignored: false,
            })
            .unwrap();
        let (id, _) = f.req();
        for name in ["a", "b"] {
            f.send(ServerMsg::Evt {
                stream: id,
                evt: Event::DirBatch(vec![DirEntry {
                    name: name.as_bytes().to_vec(),
                    kind: EntryKind::File,
                    ignored: false,
                }]),
            });
        }
        f.res(id, Ok(Response::Dir { truncated: false }));
        assert!(matches!(next(&mut st), Ok(Item::Event(Event::DirBatch(_)))));
        assert!(matches!(next(&mut st), Ok(Item::Event(Event::DirBatch(_)))));
        assert!(matches!(
            next(&mut st),
            Ok(Item::Done(Response::Dir { truncated: false }))
        ));
    }

    #[test]
    fn read_data_then_end_then_answer() {
        let (s, mut f) = connect();
        let mut st = s.open(read_req(10)).unwrap();
        let (id, _) = f.req();
        f.send(ServerMsg::Data {
            stream: id,
            data: b"hello".to_vec(),
        });
        f.send(ServerMsg::End { stream: id });
        f.res(
            id,
            Ok(Response::ReadDone {
                token: token(),
                outside: false,
            }),
        );
        assert!(matches!(next(&mut st), Ok(Item::Data(d)) if d == b"hello"));
        assert!(matches!(next(&mut st), Ok(Item::End)));
        assert!(matches!(
            next(&mut st),
            Ok(Item::Done(Response::ReadDone { .. }))
        ));
    }

    #[test]
    fn write_sends_request_data_in_frames_then_end() {
        let (s, mut f) = connect();
        let body = vec![b'z'; MAX_DATA * 2 + 7];
        let mut st = s
            .open(Request::Write {
                root: 0,
                rel: b"a".to_vec(),
                expect: vr_proto::msg::Expect::Absent,
                save_id: [1; 16],
                size: body.len() as u64,
                sha256: [0; 32],
                new_mode: None,
            })
            .unwrap();
        st.send_data(&body).unwrap();
        st.send_end().unwrap();
        let (id, _) = f.req();
        let mut got = Vec::new();
        loop {
            match f.recv() {
                Some(ClientMsg::Data { stream, data }) => {
                    assert_eq!(stream, id);
                    assert!(data.len() <= MAX_DATA);
                    got.extend_from_slice(&data);
                }
                Some(ClientMsg::End { stream }) => {
                    assert_eq!(stream, id);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(got, body);
        f.res(id, Ok(Response::Written { token: token() }));
        assert!(matches!(
            next(&mut st),
            Ok(Item::Done(Response::Written { .. }))
        ));
    }

    #[test]
    fn data_can_only_be_sent_on_write_and_pty_streams() {
        let (s, _f) = connect();
        let st = s.open(stat_req()).unwrap();
        assert!(matches!(st.send_data(b"x"), Err(RemoteError::Invalid(_))));
        assert!(matches!(st.credit(5), Err(RemoteError::Invalid(_))));
    }

    #[test]
    fn a_request_over_its_field_bounds_is_refused_before_sending() {
        let (s, mut f) = connect();
        let bad = Request::Stat {
            root: 0,
            rel: b"../etc/passwd".to_vec(),
        };
        assert!(matches!(s.open(bad), Err(RemoteError::Invalid(_))));
        // The next request still gets the next id and nothing else went out.
        let st = s.open(stat_req()).unwrap();
        let (id, _) = f.req();
        assert_eq!(id, st.id());
    }

    // ---------------------------------------------------------------- hostile server (SEC-R6, SEC-R7)

    fn hostile(script: impl FnOnce(&mut Fake, u32), req: Request) -> (Session, Fake, Stream) {
        let (s, mut f) = connect();
        let st = s.open(req).unwrap();
        let (id, _) = f.req();
        script(&mut f, id);
        (s, f, st)
    }

    #[test]
    fn frames_for_streams_the_client_did_not_open_end_the_connection() {
        for target in [0u32, 99, 1] {
            let (s, mut f) = connect();
            let mut st = s.open(stat_req()).unwrap();
            f.req();
            if target == 0 {
                // A Res on stream 0 is a header-level violation.
                let mut raw = Vec::new();
                raw.extend_from_slice(&1u32.to_le_bytes());
                raw.extend_from_slice(&0u32.to_le_bytes());
                raw.push(2);
                raw.push(0);
                f.raw(&raw);
            } else {
                f.res(target, Ok(Response::Ok));
            }
            violated(&s);
            assert!(matches!(next(&mut st), Err(RemoteError::Disconnected)));
            assert!(f.sees_eof(), "the client closes the connection");
            assert!(matches!(s.open(stat_req()), Err(RemoteError::Disconnected)));
        }
    }

    #[test]
    fn events_data_and_answers_must_fit_the_request() {
        type Script = Box<dyn Fn(&mut Fake, u32)>;
        let cases: Vec<(Request, Script)> = vec![
            // Event on a request that takes none.
            (
                stat_req(),
                Box::new(|f, id| {
                    f.send(ServerMsg::Evt {
                        stream: id,
                        evt: Event::PtyStarted { pid: 3 },
                    })
                }),
            ),
            // An event of another request type.
            (
                Request::Watch,
                Box::new(|f, id| {
                    f.send(ServerMsg::Evt {
                        stream: id,
                        evt: Event::DirBatch(Vec::new()),
                    })
                }),
            ),
            // Data on a request that takes none.
            (
                stat_req(),
                Box::new(|f, id| {
                    f.send(ServerMsg::Data {
                        stream: id,
                        data: b"x".to_vec(),
                    })
                }),
            ),
            // The wrong answer variant.
            (
                stat_req(),
                Box::new(|f, id| f.res(id, Ok(Response::Token(token())))),
            ),
            // Deleted with another count than asked.
            (
                Request::Delete {
                    root: 0,
                    rels: vec![b"a".to_vec(), b"b".to_vec()],
                },
                Box::new(|f, id| f.res(id, Ok(Response::Deleted(vec![Ok(())])))),
            ),
            // More bytes than the read asked for.
            (
                read_req(4),
                Box::new(|f, id| {
                    f.send(ServerMsg::Data {
                        stream: id,
                        data: b"12345".to_vec(),
                    })
                }),
            ),
            // Data after End.
            (
                read_req(100),
                Box::new(|f, id| {
                    f.send(ServerMsg::End { stream: id });
                    f.send(ServerMsg::Data {
                        stream: id,
                        data: b"1".to_vec(),
                    });
                }),
            ),
            // A Welcome to anything but Hello.
            (stat_req(), Box::new(|f, id| f.res(id, Ok(welcome())))),
        ];
        for (req, script) in cases {
            let label = format!("{req:?}");
            let (s, mut f, mut st) = hostile(|f, id| script(f, id), req);
            let v = violated(&s);
            assert!(
                matches!(next(&mut st), Err(RemoteError::Disconnected)),
                "{label}"
            );
            assert!(f.sees_eof(), "{label}: {v:?}");
        }
    }

    #[test]
    fn violations_hold_ids_and_kinds_never_peer_bytes() {
        let (s, _f, _st) = hostile(
            |f, id| {
                f.send(ServerMsg::Evt {
                    stream: id,
                    evt: Event::Fs(FsWire::Error("SECRET-CANARY".into())),
                })
            },
            stat_req(),
        );
        let v = violated(&s);
        let shown = format!("{v} {v:?}");
        assert!(!shown.contains("SECRET-CANARY"), "{shown}");
    }

    #[test]
    fn pty_output_beyond_the_credit_is_a_protocol_error() {
        let (s, mut f) = connect();
        let mut st = s.open(pty_req()).unwrap();
        let (id, _) = f.req();
        let chunk = vec![b'o'; MAX_DATA];
        let mut sent = 0u32;
        while sent < INITIAL_PTY_CREDIT {
            f.send(ServerMsg::Data {
                stream: id,
                data: chunk.clone(),
            });
            sent += MAX_DATA as u32;
        }
        // Drain what was granted, then grant 10 more bytes.
        let mut got = 0usize;
        while got < INITIAL_PTY_CREDIT as usize {
            match next(&mut st) {
                Ok(Item::Data(d)) => got += d.len(),
                other => panic!("{other:?}"),
            }
        }
        st.credit(10).unwrap();
        match f.recv() {
            Some(ClientMsg::Credit { stream, bytes }) => {
                assert_eq!((stream, bytes), (id, 10));
            }
            other => panic!("{other:?}"),
        }
        f.send(ServerMsg::Data {
            stream: id,
            data: vec![b'p'; 10],
        });
        assert!(matches!(next(&mut st), Ok(Item::Data(d)) if d.len() == 10));
        assert_eq!(s.state(), SessionState::Connected);
        f.send(ServerMsg::Data {
            stream: id,
            data: vec![b'q'],
        });
        assert!(matches!(violated(&s), Violation::OverCredit { .. }));
    }

    #[test]
    fn unsolicited_pong_is_a_protocol_error() {
        let (s, mut f) = connect();
        f.send(ServerMsg::Pong(42));
        violated(&s);
    }

    #[test]
    fn fuzzed_server_bytes_never_panic_and_never_spawn() {
        let children_before = child_count();
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut valid = Vec::new();
        for m in [
            ServerMsg::Res {
                stream: 2,
                res: Ok(Response::Stat(vr_proto::msg::FileStat {
                    kind: EntryKind::File,
                    stamp: stamp(),
                })),
            },
            ServerMsg::Evt {
                stream: 2,
                evt: Event::DirBatch(vec![DirEntry {
                    name: b"n".to_vec(),
                    kind: EntryKind::Dir,
                    ignored: true,
                }]),
            },
            ServerMsg::Data {
                stream: 2,
                data: b"abc".to_vec(),
            },
            ServerMsg::Pong(1),
        ] {
            m.encode(&mut valid).unwrap();
        }
        for round in 0..300 {
            let (s, mut f) = connect();
            let mut st = s
                .open(Request::List {
                    root: 0,
                    rel: Vec::new(),
                    hidden: false,
                    ignored: false,
                })
                .unwrap();
            f.req();
            let mut bytes = if round % 2 == 0 {
                let mut v = valid.clone();
                for _ in 0..(1 + rand() % 6) {
                    let i = (rand() as usize) % v.len();
                    v[i] = rand() as u8;
                }
                v
            } else {
                (0..(rand() % 600)).map(|_| rand() as u8).collect()
            };
            bytes.truncate(4096);
            f.raw(&bytes);
            drop(f);
            // Every outcome is an orderly one: items, an answer, or a disconnect.
            for _ in 0..64 {
                match next(&mut st) {
                    Ok(Item::Done(_)) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let st = wait_state(&s, |st| *st != SessionState::Connected);
            assert_ne!(st, SessionState::Connected, "EOF ends the session");
        }
        assert_eq!(child_count(), children_before, "no local process spawned");
    }

    /// This process's children: every thread's `children` file, read until two reads agree
    /// (`settled_listing`: a one-shot walk can skip a live thread, and its children, while
    /// another thread ends). A file that cannot be read fails the test.
    fn child_count() -> usize {
        let tasks = std::path::Path::new("/proc/self/task");
        vr_core::testutil::procfs::settled_listing(tasks, true, Duration::from_secs(5))
            .expect("this process's children")
            .pids
            .len()
    }

    #[test]
    fn client_core_sources_touch_no_local_files_and_spawn_nothing() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        for f in ["session.rs", "transport.rs", "remote.rs", "error.rs"] {
            let text = std::fs::read_to_string(dir.join(f)).unwrap();
            for banned in [
                "std::fs",
                "File::",
                "OpenOptions",
                "process::Command",
                "Command::new",
                "remove_file",
                ".unwrap()",
                ".expect(",
                "panic!(",
                "unsafe ",
            ] {
                assert!(!text.contains(banned), "{f} contains {banned}");
            }
        }
        // The demux match over server frames is exhaustive (no catch-all), so a new server
        // frame kind cannot slip through unhandled (SEC-R7).
        let text = std::fs::read_to_string(dir.join("session.rs")).unwrap();
        assert!(
            !text.contains("_ =>"),
            "session.rs has a catch-all match arm"
        );
    }

    // ---------------------------------------------------------------- deadlines, cancel, caps (SEC-R29)

    #[test]
    fn a_deadline_cancels_the_stream_and_late_frames_are_dropped() {
        let (s, mut f) = connect();
        let s2 = s.clone();
        let t0 = Instant::now();
        let h = thread::spawn(move || s2.call(read_req(100), Duration::from_millis(200)));
        let (id, _) = f.req();
        assert!(matches!(h.join().unwrap(), Err(RemoteError::Timeout)));
        assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
        assert!(matches!(f.recv(), Some(ClientMsg::Cancel { stream }) if stream == id));
        // Late frames of a cancelled stream are not violations.
        f.send(ServerMsg::Data {
            stream: id,
            data: b"late".to_vec(),
        });
        f.res(id, Err(RpcError::Cancelled));
        // The connection still works.
        let mut st = s.open(stat_req()).unwrap();
        let (id2, _) = f.req();
        f.res(id2, Err(RpcError::NotFound));
        assert!(matches!(
            next(&mut st),
            Err(RemoteError::Rpc(RpcError::NotFound))
        ));
        assert_eq!(s.state(), SessionState::Connected);
        assert_eq!(s.open_streams(), 0);
    }

    #[test]
    fn cancel_sends_cancel_and_dropping_an_open_stream_cancels_it() {
        let (s, mut f) = connect();
        let st = s.open(Request::Watch).unwrap();
        let (id, _) = f.req();
        st.cancel();
        assert!(matches!(f.recv(), Some(ClientMsg::Cancel { stream }) if stream == id));
        f.res(id, Err(RpcError::Cancelled));
        drop(st);
        let st = s.open(Request::Watch).unwrap();
        let (id, _) = f.req();
        drop(st);
        assert!(matches!(f.recv(), Some(ClientMsg::Cancel { stream }) if stream == id));
        f.res(id, Err(RpcError::Cancelled));
        assert_eq!(s.state(), SessionState::Connected);
    }

    #[test]
    fn at_most_64_streams_and_16_ptys_are_open_at_once() {
        let (s, mut f) = connect();
        let mut held = Vec::new();
        for _ in 0..MAX_PTYS {
            held.push(s.open(pty_req()).unwrap());
            f.req();
        }
        assert!(matches!(s.open(pty_req()), Err(RemoteError::Busy)));
        while held.len() < MAX_STREAMS {
            held.push(s.open(Request::Watch).unwrap());
            f.req();
        }
        assert!(matches!(s.open(Request::Watch), Err(RemoteError::Busy)));
        assert!(matches!(s.open(stat_req()), Err(RemoteError::Busy)));
        // An answer frees a slot.
        let id = held[20].id();
        f.res(id, Err(RpcError::Cancelled));
        let mut freed = false;
        for _ in 0..500 {
            if s.open_streams() < MAX_STREAMS {
                freed = true;
                break;
            }
            thread::park_timeout(Duration::from_millis(5));
        }
        assert!(freed);
        assert!(s.open(stat_req()).is_ok());
    }

    #[test]
    fn a_flood_on_one_stream_is_bounded_and_cancels_only_that_stream() {
        let (s, mut f) = connect();
        let mut st = s.open(Request::Watch).unwrap();
        let (id, _) = f.req();
        let rel = vec![b'r'; 4000];
        // About 12 MiB of events that nobody reads.
        let mut batch = Vec::new();
        ServerMsg::Evt {
            stream: id,
            evt: Event::Fs(FsWire::Modified((0, rel))),
        }
        .encode(&mut batch)
        .unwrap();
        let w = f.w.try_clone().unwrap();
        let flood = thread::spawn(move || {
            let mut w = w;
            for _ in 0..3000 {
                if w.write_all(&batch).is_err() {
                    break;
                }
            }
        });
        // The client cancels the flooded stream once its queue cap is hit.
        let mut cancelled = false;
        while let Some(m) = f.recv() {
            if matches!(m, ClientMsg::Cancel { stream } if stream == id) {
                cancelled = true;
                break;
            }
        }
        flood.join().unwrap();
        assert!(cancelled);
        assert!(matches!(next(&mut st), Err(RemoteError::Overflow)));
        assert!(s.queued_bytes() <= vr_remote::session::STREAM_QUEUE_MAX + 65 * 1024);
        f.res(id, Err(RpcError::Cancelled));
        assert_eq!(s.state(), SessionState::Connected);
    }

    // ---------------------------------------------------------------- heartbeat and states

    #[test]
    fn pings_keep_a_quiet_link_connected() {
        let mut o = opts();
        // The stall limit leaves the fake room to answer late; the run outlasts it twice.
        o.ping_every = Duration::from_millis(100);
        o.stall_after = Duration::from_millis(1500);
        let (s, _, mut f) = connect_with(o);
        let end = Instant::now() + Duration::from_millis(3500);
        let mut pings = 0;
        while Instant::now() < end {
            match ClientMsg::read(&mut f.r) {
                Ok(Some(ClientMsg::Ping(v))) => {
                    pings += 1;
                    f.send(ServerMsg::Pong(v));
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(pings >= 10, "{pings}");
        assert_eq!(s.state(), SessionState::Connected);
    }

    #[test]
    fn silence_stalls_the_session_kills_the_link_and_fails_calls_at_once() {
        let mut o = opts();
        o.ping_every = Duration::from_millis(40);
        o.stall_after = Duration::from_millis(300);
        let (s, _, mut f) = connect_with(o);
        let mut st = s.open(stat_req()).unwrap();
        let t0 = Instant::now();
        let got = wait_state(&s, |st| *st != SessionState::Connected);
        assert_eq!(got, SessionState::Stalled);
        assert!(t0.elapsed() >= Duration::from_millis(250));
        assert!(matches!(next(&mut st), Err(RemoteError::Disconnected)));
        let t1 = Instant::now();
        assert!(matches!(
            s.call(stat_req(), T),
            Err(RemoteError::Disconnected)
        ));
        assert!(t1.elapsed() < Duration::from_secs(2), "{:?}", t1.elapsed());
        assert!(f.sees_eof());
    }

    #[test]
    fn server_eof_drops_the_session() {
        let (s, f) = connect();
        let mut st = s.open(Request::Watch).unwrap();
        drop(f);
        assert_eq!(
            wait_state(&s, |st| *st != SessionState::Connected),
            SessionState::Dropped
        );
        assert!(matches!(next(&mut st), Err(RemoteError::Disconnected)));
    }

    #[test]
    fn close_kills_the_link_and_is_final() {
        let (s, mut f) = connect();
        s.close();
        assert_eq!(s.state(), SessionState::Closed);
        assert!(f.sees_eof());
        assert!(matches!(s.open(stat_req()), Err(RemoteError::Disconnected)));
    }

    // ---------------------------------------------------------------- Remote facade

    fn remote_with(o: SessionOptions) -> (Remote, Fake) {
        let (t, peer) = transport::pipe().unwrap();
        let h = thread::spawn(move || Remote::start(t, o));
        let mut f = Fake::new(peer);
        handshake(&mut f);
        (h.join().unwrap().unwrap(), f)
    }

    #[test]
    fn remote_reports_state_changes_and_fails_fast_when_down() {
        let (r, f) = remote_with(opts());
        assert_eq!(r.state(), LinkState::Connected);
        assert_eq!(r.info().host, "box");
        let ev = r.events();
        let r2 = r.clone();
        drop(f);
        let e = ev.recv_timeout(T).unwrap();
        assert_eq!(e, RemoteEvent::StateChanged(LinkState::Stalled));
        assert_eq!(r2.state(), LinkState::Stalled);
        assert!(matches!(
            r.call(stat_req(), T),
            Err(RemoteError::Disconnected)
        ));
    }

    #[test]
    fn remote_protocol_violation_is_failed() {
        let (r, mut f) = remote_with(opts());
        let ev = r.events();
        f.send(ServerMsg::Pong(5));
        let e = ev.recv_timeout(T).unwrap();
        assert!(matches!(
            e,
            RemoteEvent::StateChanged(LinkState::Failed(FailReason::Protocol(_)))
        ));
    }

    #[test]
    fn remote_shutdown_with_kill_asks_the_helper_to_end_its_processes() {
        let (r, mut f) = remote_with(opts());
        let r2 = r.clone();
        let h = thread::spawn(move || r2.shutdown(true));
        let (id, req) = f.req();
        assert_eq!(req, Request::Shutdown);
        f.res(id, Ok(Response::Ok));
        h.join().unwrap();
        assert_eq!(r.state(), LinkState::Closed);
        assert!(f.sees_eof());
    }

    #[test]
    fn remote_shutdown_without_kill_only_closes_the_link() {
        let (r, mut f) = remote_with(opts());
        r.shutdown(false);
        assert_eq!(r.state(), LinkState::Closed);
        assert!(f.recv().is_none(), "no Shutdown request, just EOF");
    }

    // ---------------------------------------------------------------- errors (SEC-R10)

    #[test]
    fn server_text_in_errors_is_sanitized_and_capped() {
        let e = RemoteError::Rpc(RpcError::Io {
            kind: 1,
            msg: format!("bad\x1b[2J\u{202e}{}", "y".repeat(250)),
        });
        let shown = e.to_string();
        assert!(
            !shown.contains('\x1b') && !shown.contains('\u{202e}'),
            "{shown}"
        );
        assert!(shown.contains("^["));
        let e = RemoteError::Rpc(RpcError::Busy("\r\nfake prompt$ ".into()));
        assert!(!e.to_string().contains('\r'));
    }

    #[test]
    fn connect_error_lives_in_error_and_builds_uses_it() {
        let a: vr_remote::builds::ConnectError = ConnectError::NoHelperBuild;
        let b: ConnectError = a;
        assert_eq!(b, vr_remote::error::ConnectError::NoHelperBuild);
    }

    #[test]
    fn a_cancelled_stream_that_did_not_overflow_reports_cancelled() {
        let (s, mut f) = connect();
        let mut st = s.open(Request::Watch).unwrap();
        let (id, _) = f.req();
        st.cancel();
        assert!(matches!(f.recv(), Some(ClientMsg::Cancel { stream }) if stream == id));
        f.res(id, Err(RpcError::Cancelled));
        assert!(matches!(next(&mut st), Err(RemoteError::Cancelled)));
        assert_eq!(s.state(), SessionState::Connected);
    }

    #[test]
    fn marker_then_end_of_output_is_an_ssh_error_with_the_tail() {
        let (h, mut f) = start_with(opts());
        let n = f.start_line();
        f.raw(b"vr-server: cannot start\n");
        f.raw(&marker::start_marker(&n));
        drop(f);
        let err = h.join().unwrap().err().unwrap();
        let ConnectError::Ssh { tail, .. } = &err else {
            panic!("{err:?}");
        };
        assert!(tail.contains("cannot start"), "{tail}");
    }

    #[test]
    fn the_details_tail_stops_before_the_start_marker() {
        let (h, mut f) = start_with(opts());
        let n = f.start_line();
        let mut chunk = b"vr-server: cannot start\n".to_vec();
        chunk.extend_from_slice(&marker::start_marker(&n));
        // One write, so text and marker arrive in the same read.
        f.raw(&chunk);
        drop(f);
        let err = h.join().unwrap().err().unwrap();
        let ConnectError::Ssh { tail, .. } = &err else {
            panic!("{err:?}");
        };
        assert_eq!(tail.trim_end(), "vr-server: cannot start", "{tail:?}");
    }

    #[test]
    fn marker_then_bad_bytes_is_a_protocol_error() {
        let (h, mut f) = start_with(opts());
        let n = f.start_line();
        f.raw(&marker::start_marker(&n));
        f.raw(&[0xff; 64]);
        let err = h.join().unwrap().err().unwrap();
        assert!(matches!(&err, ConnectError::Protocol(_)), "{err:?}");
    }

    #[test]
    fn version_mismatch_wording_does_not_blame_the_protocol_number() {
        let text = ConnectError::Proto { server: PROTO }.to_string();
        assert!(text.contains("version"), "{text}");
        assert!(text.contains("helper version"), "{text}");
        assert!(!text.contains("reports protocol"), "{text}");
    }

    #[test]
    fn debug_of_connect_errors_never_prints_remote_text() {
        let secret = "TOPSECRET-remote-text";
        for e in [
            ConnectError::StartGarbage {
                details: secret.into(),
            },
            ConnectError::Ssh {
                code: Some(255),
                tail: secret.into(),
            },
            ConnectError::DownloadFailed { why: secret.into() },
        ] {
            let d = format!("{e:?}");
            assert!(!d.contains(secret), "{d}");
        }
    }

    #[test]
    fn shutdown_deadline_covers_the_server_grace() {
        assert!(vr_remote::session::SHUTDOWN_DEADLINE >= Duration::from_secs(8));
    }

    // ------------------------------------------- stalled writes and write failures (SEC-R29)

    mod stalled_writes {
        use std::io::{self, ErrorKind};
        use std::sync::mpsc;
        use std::sync::{Arc, Condvar, Mutex};

        use vr_remote::transport::{Killer, Transport};

        use super::*;

        fn write_req(size: usize) -> Request {
            Request::Write {
                root: 0,
                rel: b"a".to_vec(),
                expect: vr_proto::msg::Expect::Absent,
                save_id: [1; 16],
                size: size as u64,
                sha256: [0; 32],
                new_mode: None,
            }
        }

        fn stat_res() -> Result<Response, RpcError> {
            Ok(Response::Stat(vr_proto::msg::FileStat {
                kind: EntryKind::Dir,
                stamp: stamp(),
            }))
        }

        /// Reads client frames until one matches `stop` (or EOF / read timeout); returns the
        /// data bytes seen on `stream` before it and whether `stop` was seen.
        fn read_until(
            f: &mut Fake,
            stream: u32,
            stop: impl Fn(&ClientMsg) -> bool,
        ) -> (usize, bool) {
            let mut data = 0;
            while let Some(m) = f.recv() {
                if stop(&m) {
                    return (data, true);
                }
                if let ClientMsg::Data { stream: s, data: d } = &m
                    && *s == stream
                {
                    data += d.len();
                }
            }
            (data, false)
        }

        #[test]
        fn a_write_whose_helper_stops_reading_times_out_at_the_stream_deadline() {
            let (s, mut f) = connect();
            // Far more than the socket buffer and the client's send queue hold together.
            let body = vec![b'z'; 16 * 1024 * 1024];
            let mut st = s.open(write_req(body.len())).unwrap();
            let id = st.id();
            st.set_deadline(Instant::now() + Duration::from_millis(800));
            let (got, _) = f.req();
            assert_eq!(got, id);
            // The fake now reads nothing more while the client sends.
            let t0 = Instant::now();
            let r = st.send_data(&body);
            let took = t0.elapsed();
            assert!(matches!(r, Err(RemoteError::Timeout)), "{r:?}");
            assert!(took < Duration::from_secs(10), "{took:?}");
            assert!(took >= Duration::from_millis(500), "{took:?}");
            // The timed-out stream is cancelled: further sends on it queue nothing.
            assert!(matches!(
                st.send_data(b"late"),
                Err(RemoteError::Disconnected)
            ));
            assert!(matches!(st.send_end(), Err(RemoteError::Disconnected)));
            // The helper reads again: the stream was cancelled and its queued data dropped, so
            // nothing of it follows the Cancel, and the session still serves other requests.
            let (_, cancelled) = read_until(&mut f, id, |m| *m == ClientMsg::Cancel { stream: id });
            assert!(cancelled, "the timed-out stream is cancelled");
            let s2 = s.clone();
            let h = thread::spawn(move || s2.call(stat_req(), T));
            let (after, req_seen) = read_until(&mut f, id, |m| matches!(m, ClientMsg::Req { .. }));
            assert!(req_seen);
            assert_eq!(
                after, 0,
                "data of the cancelled stream still sent after the Cancel"
            );
            f.res(id + 1, stat_res());
            assert!(matches!(h.join().unwrap(), Ok(Response::Stat(_))));
            f.res(id, Err(RpcError::Cancelled));
            // The first deadline is long gone; wait for the cancel's answer instead.
            st.set_deadline(Instant::now() + T);
            assert!(matches!(st.recv(), Err(RemoteError::Cancelled)));
            assert_eq!(s.state(), SessionState::Connected);
            // Nothing of the cancelled stream is still queued behind other traffic.
            f.r.set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let (late, _) = read_until(&mut f, id, |_| false);
            assert_eq!(late, 0);
        }

        #[test]
        fn a_send_without_a_stream_deadline_gives_up_after_the_session_send_timeout() {
            let mut o = opts();
            o.send_timeout = Duration::from_millis(500);
            let (s, _, mut f) = connect_with(o);
            let st = s.open(write_req(16 * 1024 * 1024)).unwrap();
            let _ = f.req();
            // The PTY input pump sends through a StreamSender, which has no deadline of its own.
            let sender = st.sender().unwrap();
            let t0 = Instant::now();
            let r = sender.send_data(&vec![b'z'; 16 * 1024 * 1024]);
            let took = t0.elapsed();
            assert!(matches!(r, Err(RemoteError::Timeout)), "{r:?}");
            assert!(took < Duration::from_secs(10), "{took:?}");
            assert!(took >= Duration::from_millis(300), "{took:?}");
            // Later sends on the cancelled stream fail at once.
            assert!(matches!(
                sender.send_data(b"x"),
                Err(RemoteError::Disconnected)
            ));
            assert_eq!(s.state(), SessionState::Connected);
        }

        #[test]
        fn default_send_timeout_is_thirty_seconds() {
            assert_eq!(
                SessionOptions::new(SERVER).send_timeout,
                Duration::from_secs(30)
            );
        }

        /// What the gated client transport does: writes start failing on demand, and once a write
        /// failed the reader holds bytes it already read until the transport is killed or
        /// `HOLD` passes, so a write failure lands before the reader handles an answer that had
        /// already arrived.
        #[derive(Default)]
        struct GateSt {
            fail_writes: bool,
            hold: bool,
            write_failed_at: Option<Instant>,
            killed: bool,
        }

        #[derive(Default)]
        struct Gate {
            st: Mutex<GateSt>,
            cv: Condvar,
        }

        const HOLD: Duration = Duration::from_millis(200);

        impl Gate {
            fn set(&self, f: impl FnOnce(&mut GateSt)) {
                f(&mut self.st.lock().unwrap());
                self.cv.notify_all();
            }
        }

        struct GatedReader(UnixStream, Arc<Gate>);

        impl Read for GatedReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(buf)?;
                let g = &self.1;
                let st = g.st.lock().unwrap();
                if st.hold && n > 0 {
                    let (st, _) = g
                        .cv
                        .wait_timeout_while(st, T, |s| s.write_failed_at.is_none() && !s.killed)
                        .unwrap();
                    let _ = g.cv.wait_timeout_while(st, HOLD, |s| !s.killed).unwrap();
                }
                Ok(n)
            }
        }

        struct GatedWriter(UnixStream, Arc<Gate>);

        impl Write for GatedWriter {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                if self.1.st.lock().unwrap().fail_writes {
                    self.1.set(|s| s.write_failed_at = Some(Instant::now()));
                    return Err(io::Error::from(ErrorKind::BrokenPipe));
                }
                self.0.write(b)
            }

            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }

        fn connect_gated() -> (Session, Fake, Arc<Gate>) {
            connect_gated_with(opts())
        }

        fn connect_gated_with(o: SessionOptions) -> (Session, Fake, Arc<Gate>) {
            let (client, server) = UnixStream::pair().unwrap();
            let gate = Arc::new(Gate::default());
            let killer = {
                let (c, g) = (client.try_clone().unwrap(), gate.clone());
                Killer::new(move || {
                    let _ = c.shutdown(std::net::Shutdown::Both);
                    g.set(|s| s.killed = true);
                })
            };
            let t = Transport::new(
                GatedReader(client.try_clone().unwrap(), gate.clone()),
                GatedWriter(client, gate.clone()),
                killer,
            );
            let h = thread::spawn(move || Session::start(t, o));
            let mut f = Fake::new(vr_remote::transport::PipePeer {
                reader: server.try_clone().unwrap(),
                writer: server,
            });
            handshake(&mut f);
            let (s, _) = h.join().unwrap().unwrap();
            (s, f, gate)
        }

        #[test]
        fn an_answer_read_before_a_write_failure_still_reaches_its_stream() {
            let (s, mut f, gate) = connect_gated();
            let (ended_tx, ended_rx) = mpsc::channel();
            s.on_state(move |st| {
                let _ = ended_tx.send((st.clone(), Instant::now()));
            });
            let s2 = s.clone();
            let h = thread::spawn(move || s2.call(stat_req(), T));
            let (id, _) = f.req();
            gate.set(|g| g.hold = true);
            // The answer is on the wire; the client's reader has it but has not handled it yet.
            f.res(id, stat_res());
            gate.set(|g| g.fail_writes = true);
            // Any write now fails, as when the helper closed its end fully after answering.
            let _ = s.open(stat_req());
            assert!(
                matches!(h.join().unwrap(), Ok(Response::Stat(_))),
                "the answer that arrived first is given, not a lost link"
            );
            // Nothing more can be sent once a write failed.
            assert!(matches!(s.open(stat_req()), Err(RemoteError::Disconnected)));
            // The helper stays silent without closing: the link is still declared lost, bounded.
            let (state, at) = ended_rx.recv_timeout(T).expect("session ends");
            assert_eq!(state, SessionState::Dropped);
            let failed = gate.st.lock().unwrap().write_failed_at.unwrap();
            let lag = at.saturating_duration_since(failed);
            assert!(lag < Duration::from_secs(10), "{lag:?}");
            drop(f);
        }

        #[test]
        fn a_write_failure_waits_for_the_reader_and_the_helper_close_ends_it_before_the_grace() {
            let (s, f, gate) = connect_gated_with({
                let mut o = opts();
                o.write_fail_grace = Duration::from_secs(60);
                o
            });
            let (ended_tx, ended_rx) = mpsc::channel();
            s.on_state(move |st| {
                let _ = ended_tx.send(st.clone());
            });
            gate.set(|g| g.fail_writes = true);
            let _ = s.open(stat_req());
            {
                let g = gate.st.lock().unwrap();
                let (g, _) = gate
                    .cv
                    .wait_timeout_while(g, T, |g| g.write_failed_at.is_none())
                    .unwrap();
                assert!(g.write_failed_at.is_some(), "the write failed");
            }
            // The failed write alone does not end the session: the reader may still have answers.
            assert_eq!(
                ended_rx.recv_timeout(Duration::from_millis(150)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            // The helper's close reaches the reader, which ends the session well inside the grace.
            let t0 = Instant::now();
            let _ = f.w.shutdown(std::net::Shutdown::Write);
            assert_eq!(ended_rx.recv_timeout(T), Ok(SessionState::Dropped));
            assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
        }
    }
}
