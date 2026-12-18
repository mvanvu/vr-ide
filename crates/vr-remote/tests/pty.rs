//! Remote PTYs (R18): `Remote::spawn_pty` as a `vr_term::PtyLink` (pipe pumps, credit,
//! `PtyControl`), the client's env allow-list, `ConnectionLost` at a drop, against a
//! scripted fake helper and the in-process testkit server (real shells).

mod pty {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::thread;
    use std::time::{Duration, Instant};

    use vr_proto::PROTO;
    use vr_proto::limits::{INITIAL_PTY_CREDIT, INITIAL_PTY_INPUT_CREDIT};
    use vr_proto::marker::{self, START_LINE_LEN};
    use vr_proto::msg::{ClientMsg, Event, PtySig, Request, Response, RpcError, ServerMsg};
    use vr_remote::error::RemoteError;
    use vr_remote::error::Violation;
    use vr_remote::pty::{Program, PtyRequest, env_allowed, filter_env};
    use vr_remote::remote::Remote;
    use vr_remote::session::{SessionOptions, SessionState};
    use vr_remote::testkit::{self, ServerHandle};
    use vr_remote::transport::{self, PipePeer};
    use vr_term::{
        AttachOptions, PtyControl, PtyLink, PtySignal, SpawnExtras, TermStatus, Terminal,
    };

    const SERVER: &str = "vr-server 0.1.0-test";
    const T: Duration = Duration::from_secs(30);

    // ------------------------------------------------------------ helpers

    fn req(program: Program) -> PtyRequest {
        PtyRequest {
            dir: None,
            program,
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px_w: 0,
            px_h: 0,
        }
    }

    /// Reads a pipe on its own thread so a test can wait for a needle with a timeout.
    struct Out {
        rx: Receiver<Option<Vec<u8>>>,
        seen: Vec<u8>,
        eof: bool,
    }

    impl Out {
        fn new(fd: std::os::fd::OwnedFd) -> Out {
            let (tx, rx) = mpsc::channel();
            let mut f = File::from(fd);
            thread::spawn(move || {
                let mut buf = vec![0u8; 65536];
                loop {
                    match f.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            let _ = tx.send(None);
                            return;
                        }
                        Ok(n) => {
                            if tx.send(Some(buf[..n].to_vec())).is_err() {
                                return;
                            }
                        }
                    }
                }
            });
            Out {
                rx,
                seen: Vec::new(),
                eof: false,
            }
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.seen).into_owned()
        }

        /// The last 300 bytes, for failure messages.
        fn tail(&self) -> String {
            let from = self.seen.len().saturating_sub(300);
            String::from_utf8_lossy(&self.seen[from..]).into_owned()
        }

        /// Waits until the output holds `needle`; panics with the output so far after `t`.
        fn until(&mut self, needle: &str, t: Duration) -> String {
            let end = Instant::now() + t;
            loop {
                if self.text().contains(needle) {
                    return self.text();
                }
                let left = end.saturating_duration_since(Instant::now());
                match self.rx.recv_timeout(left) {
                    Ok(Some(b)) => self.seen.extend_from_slice(&b),
                    Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                        self.eof = true;
                        panic!(
                            "output ended before {needle:?} after {} bytes: {:?}",
                            self.seen.len(),
                            self.tail()
                        );
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        panic!(
                            "no {needle:?} within {t:?} after {} bytes: {:?}",
                            self.seen.len(),
                            self.tail()
                        )
                    }
                }
            }
        }

        /// Whether the output holds `needle` within `t` (no panic).
        fn has_within(&mut self, needle: &str, t: Duration) -> bool {
            let end = Instant::now() + t;
            while !self.text().contains(needle) {
                let left = end.saturating_duration_since(Instant::now());
                match self.rx.recv_timeout(left) {
                    Ok(Some(b)) => self.seen.extend_from_slice(&b),
                    Ok(None) | Err(_) => return false,
                }
            }
            true
        }

        /// Reads until end of file; true when it came within `t`.
        fn until_eof(&mut self, t: Duration) -> bool {
            let end = Instant::now() + t;
            while !self.eof {
                let left = end.saturating_duration_since(Instant::now());
                match self.rx.recv_timeout(left) {
                    Ok(Some(b)) => self.seen.extend_from_slice(&b),
                    Ok(None) | Err(RecvTimeoutError::Disconnected) => self.eof = true,
                    Err(RecvTimeoutError::Timeout) => return false,
                }
            }
            true
        }
    }

    struct Link {
        out: Out,
        input: File,
        control: Arc<dyn PtyControl>,
    }

    fn split(l: PtyLink) -> Link {
        Link {
            out: Out::new(l.output),
            input: File::from(l.input),
            control: l.control,
        }
    }

    fn type_in(l: &mut Link, s: &str) {
        l.input.write_all(s.as_bytes()).unwrap();
    }

    fn gone(pid: u32, t: Duration) -> bool {
        let end = Instant::now() + t;
        while Instant::now() < end {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn fixture() -> (tempfile::TempDir, Remote, ServerHandle) {
        let dir = tempfile::tempdir().unwrap();
        let (r, h) = testkit::remote(dir.path());
        (dir, r, h)
    }

    /// The value variable `name` had when process `pid` was started.
    fn started_with(pid: u32, name: &str) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let prefix = format!("{name}=");
        environ
            .split(|b| *b == 0)
            .find_map(|kv| kv.strip_prefix(prefix.as_bytes()))
            .map(|v| PathBuf::from(std::ffi::OsStr::from_bytes(v)))
    }

    // ------------------------------------------------------------ scripted fake helper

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

        fn send(&mut self, m: ServerMsg) {
            let mut out = Vec::new();
            m.encode(&mut out).unwrap();
            let _ = self.w.write_all(&out);
        }

        fn res(&mut self, stream: u32, res: Result<Response, RpcError>) {
            self.send(ServerMsg::Res { stream, res });
        }

        fn evt(&mut self, stream: u32, evt: Event) {
            self.send(ServerMsg::Evt { stream, evt });
        }

        fn recv(&mut self) -> Option<ClientMsg> {
            loop {
                match ClientMsg::read(&mut self.r) {
                    Ok(Some(ClientMsg::Ping(_))) => continue,
                    Ok(m) => return m,
                    Err(_) => return None,
                }
            }
        }

        /// The next frame within `t`, or `None`.
        fn recv_within(&mut self, t: Duration) -> Option<ClientMsg> {
            self.r.set_read_timeout(Some(t)).unwrap();
            let m = self.recv();
            self.r.set_read_timeout(Some(T)).unwrap();
            m
        }

        fn req(&mut self) -> (u32, Request) {
            match self.recv() {
                Some(ClientMsg::Req { stream, req }) => (stream, req),
                other => panic!("expected a request, got {other:?}"),
            }
        }

        /// Answers the next `PtyOpen` with `PtyStarted`; returns its stream id and request.
        fn start_pty(&mut self, pid: u32) -> (u32, Request) {
            let (id, req) = self.req();
            assert!(matches!(req, Request::PtyOpen { .. }), "{req:?}");
            self.evt(id, Event::PtyStarted { pid });
            (id, req)
        }

        fn hang_up(self) {
            let _ = self.r.shutdown(std::net::Shutdown::Both);
            let _ = self.w.shutdown(std::net::Shutdown::Both);
        }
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
            git: None,
        }
    }

    fn connect() -> (Remote, Fake) {
        let mut o = SessionOptions::new(SERVER);
        o.start_timeout = T;
        o.ping_every = Duration::from_secs(3600);
        o.stall_after = Duration::from_secs(7200);
        let (t, peer) = transport::pipe().unwrap();
        let h = thread::spawn(move || Remote::start(t, o));
        let mut f = Fake::new(peer);
        let mut line = [0u8; START_LINE_LEN];
        f.r.read_exact(&mut line).unwrap();
        let n = marker::parse_start_line(&line).unwrap();
        f.w.write_all(&marker::start_marker(&n)).unwrap();
        let (id, _) = f.req();
        f.res(id, Ok(welcome()));
        (h.join().unwrap().unwrap(), f)
    }

    /// Starts `r` in a thread so the fake can answer on this one.
    fn spawn_async(
        remote: &Remote,
        r: PtyRequest,
    ) -> thread::JoinHandle<Result<PtyLink, RemoteError>> {
        let remote = remote.clone();
        thread::spawn(move || remote.spawn_pty(r))
    }

    const CANARIES: [(&str, &str); 9] = [
        ("TOOL_CONFIG_DIR", "/home/me/.tool-canary1"),
        ("TOOL_HOME", "/home/me/.toolhome-canary2"),
        ("BROWSER", "canary3"),
        ("SSH_AUTH_SOCK", "/tmp/canary4.sock"),
        ("SERVICE_API_KEY", "canary5"),
        ("GH_TOKEN", "canary6"),
        ("PATH", "/home/me/canary7/bin"),
        ("TERM", "canary8"),
        ("LC_ALL", "/home/me/canary9"),
    ];

    fn env_with_canaries() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        let mut v: Vec<(std::ffi::OsString, std::ffi::OsString)> = CANARIES
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        v.push(("LANG".into(), "C.UTF-8".into()));
        v.push(("COLORTERM".into(), "truecolor".into()));
        v.push(("LC_TIME".into(), "C".into()));
        v.push(("LANG".into(), "second-value-ignored".into()));
        v
    }

    // ------------------------------------------------------------ client side, fake helper

    #[test]
    fn only_allowed_locale_and_colour_variables_with_plain_values_are_sent() {
        assert!(env_allowed("LANG") && env_allowed("COLORTERM") && env_allowed("LC_TIME"));
        for bad in [
            "TERM", "PATH", "LC_", "LC_time", "LANGUAGE", "GH_TOKEN", "BROWSER",
        ] {
            assert!(!env_allowed(bad), "{bad}");
        }
        let (remote, mut f) = connect();
        let mut r = req(Program::Shell);
        r.env = env_with_canaries();
        let h = spawn_async(&remote, r);
        let (_, sent) = f.start_pty(41);
        let Request::PtyOpen { env, root, rel, .. } = &sent else {
            unreachable!()
        };
        assert_eq!(
            env,
            &vec![
                ("COLORTERM".to_owned(), b"truecolor".to_vec()),
                ("LANG".to_owned(), b"C.UTF-8".to_vec()),
                ("LC_TIME".to_owned(), b"C".to_vec()),
            ]
        );
        assert_eq!((root, rel.as_slice()), (&None, &b""[..]));
        // Nothing of a refused variable is in the frame, name or value (SEC-R19).
        let mut frame = Vec::new();
        ClientMsg::Req {
            stream: 1,
            req: sent.clone(),
        }
        .encode(&mut frame)
        .unwrap();
        let frame = String::from_utf8_lossy(&frame).into_owned();
        for (k, v) in CANARIES {
            assert!(!frame.contains(v), "{k} value leaked");
            if k != "TERM" {
                assert!(!frame.contains(k), "{k} leaked");
            }
        }
        assert!(!frame.contains("canary"));
        h.join().unwrap().unwrap();
        // At most the wire's 32, sorted.
        let many: Vec<(String, String)> = (0..40)
            .map(|i| (format!("LC_{}", "A".repeat(40 - i)), "C".to_owned()))
            .collect();
        let kept = filter_env(many);
        assert_eq!(kept.len(), 32);
        assert!(kept.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_start_folder_is_opened_as_a_root_and_closed_once_the_program_started() {
        let (remote, mut f) = connect();
        let mut r = req(Program::Shell);
        r.dir = Some(PathBuf::from("/srv/proj"));
        let h = spawn_async(&remote, r);
        let (id, open) = f.req();
        assert_eq!(
            open,
            Request::OpenRoot {
                path: b"/srv/proj".to_vec()
            }
        );
        f.res(
            id,
            Ok(Response::Root {
                root: 5,
                real: b"/srv/proj".to_vec(),
                dev: 1,
                ino: 2,
            }),
        );
        let (pty, sent) = f.start_pty(42);
        let Request::PtyOpen {
            root, rel, program, ..
        } = sent
        else {
            unreachable!()
        };
        assert_eq!((root, rel), (Some(5), Vec::new()));
        assert_eq!(program, Program::Shell);
        let (cid, close) = f.req();
        assert_eq!(close, Request::CloseRoot { root: 5 });
        f.res(cid, Ok(Response::Ok));
        let link = h.join().unwrap().unwrap();
        assert_eq!(link.control.pid(), Some(42));
        drop(link);
        // The input pump may push its End on either side of the Cancel (best effort, dropped by
        // the helper): at most one End in total, and the Cancel must arrive.
        let end = ClientMsg::End { stream: pty };
        let cancel = ClientMsg::Cancel { stream: pty };
        let mut ends = 0;
        let mut first = f.recv();
        if first == Some(end.clone()) {
            ends += 1;
            first = f.recv();
        }
        assert_eq!(first, Some(cancel));

        // A relative folder is refused before anything is sent.
        let mut r = req(Program::Shell);
        r.dir = Some(PathBuf::from("rel/dir"));
        assert!(matches!(remote.spawn_pty(r), Err(RemoteError::Invalid(_))));
        let late = f.recv_within(Duration::from_millis(300));
        if late == Some(end) {
            ends += 1;
        } else {
            assert!(late.is_none(), "{late:?}");
        }
        assert!(ends <= 1, "{ends} End frames");
    }

    #[test]
    fn a_refused_start_is_the_error_and_leaves_no_root_open() {
        let (remote, mut f) = connect();
        let mut r = req(Program::Shell);
        r.dir = Some(PathBuf::from("/srv/proj"));
        let h = spawn_async(&remote, r);
        let (id, _) = f.req();
        f.res(
            id,
            Ok(Response::Root {
                root: 9,
                real: b"/srv/proj".to_vec(),
                dev: 1,
                ino: 2,
            }),
        );
        let (pty, _) = f.req();
        f.res(pty, Err(RpcError::Unsupported));
        let (cid, close) = f.req();
        assert_eq!(close, Request::CloseRoot { root: 9 });
        f.res(cid, Ok(Response::Ok));
        assert!(matches!(
            h.join().unwrap(),
            Err(RemoteError::Rpc(RpcError::Unsupported))
        ));
    }

    #[test]
    fn input_output_credit_resize_signal_and_exit_go_through_the_stream() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(77);
        let mut l = split(h.join().unwrap().unwrap());
        assert_eq!(l.control.pid(), Some(77));
        assert_eq!(
            l.control.foreground().map(|g| (g.shell, g.pgid)),
            Some((true, 77))
        );

        // Typing reaches the stream as Data on the PTY's stream.
        type_in(&mut l, "ls\r");
        match f.recv() {
            Some(ClientMsg::Data { stream, data }) => {
                assert_eq!((stream, data.as_slice()), (pty, &b"ls\r"[..]))
            }
            other => panic!("expected input data, got {other:?}"),
        }
        // Output reaches the pipe; what the terminal took is granted back in quarter-credit batches.
        f.send(ServerMsg::Data {
            stream: pty,
            data: b"\x1b[31mred\x1b[0m".to_vec(),
        });
        l.out.until("\x1b[31mred\x1b[0m", T);
        assert_eq!(
            f.recv_within(Duration::from_millis(200)),
            None,
            "no credit for 12 bytes yet"
        );
        f.send(ServerMsg::Data {
            stream: pty,
            data: vec![b'.'; 65536 - 12],
        });
        assert_eq!(
            f.recv(),
            Some(ClientMsg::Credit {
                stream: pty,
                bytes: 65536
            })
        );
        f.evt(
            pty,
            Event::PtyFg {
                shell: false,
                pgid: 90,
            },
        );
        // Resizes coalesce behind a slow answer; the newest size is always sent.
        l.control.resize(100, 30, 800, 600).unwrap();
        let (rid, first) = f.req();
        assert_eq!(
            first,
            Request::PtyResize {
                pty,
                cols: 100,
                rows: 30,
                px: (800, 600)
            }
        );
        l.control.resize(101, 31, 0, 0).unwrap();
        l.control.resize(123, 45, 0, 0).unwrap();
        f.res(rid, Ok(Response::Ok));
        let (rid, last) = f.req();
        assert_eq!(
            last,
            Request::PtyResize {
                pty,
                cols: 123,
                rows: 45,
                px: (0, 0)
            }
        );
        f.res(rid, Ok(Response::Ok));
        let end = Instant::now() + T;
        while l.control.foreground().map(|g| (g.shell, g.pgid)) != Some((false, 90)) {
            assert!(
                Instant::now() < end,
                "foreground {:?}",
                l.control.foreground()
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert!(l.control.resize(0, 10, 0, 0).is_err());

        // Signals go as PtySignal; the exit answer ends the program, signal deaths as 128+n.
        assert!(l.control.signal(PtySignal::Hup));
        let (sid, sig) = f.req();
        assert_eq!(
            sig,
            Request::PtySignal {
                pty,
                sig: PtySig::Hup
            }
        );
        f.res(sid, Ok(Response::Ok));
        assert_eq!(l.control.wait(Duration::from_millis(50)), None);
        f.send(ServerMsg::End { stream: pty });
        f.res(
            pty,
            Ok(Response::PtyExit {
                code: None,
                signal: Some(1),
            }),
        );
        assert_eq!(l.control.wait(T), Some(TermStatus::Exited(129)));
        assert!(l.out.until_eof(T), "output pipe closed at the end");
        assert!(!l.control.signal(PtySignal::Kill), "no signal once exited");
        // Input after the exit is not sent.
        let _ = l.input.write_all(b"late\r");
        assert_eq!(f.recv_within(Duration::from_millis(300)), None);
    }

    #[test]
    fn a_terminal_that_stops_reading_holds_back_the_credit_and_a_drop_still_ends_the_link_at_once()
    {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(5);
        // Nobody reads the output pipe.
        let link = h.join().unwrap().unwrap();
        let chunk = 64 * 1024;
        for _ in 0..(INITIAL_PTY_CREDIT as usize / chunk) {
            f.send(ServerMsg::Data {
                stream: pty,
                data: vec![b'x'; chunk],
            });
        }
        let mut granted = 0u64;
        while let Some(m) = f.recv_within(Duration::from_millis(500)) {
            if let ClientMsg::Credit { bytes, .. } = m {
                granted += u64::from(bytes);
            }
        }
        // Only what the pipe took (at most its 64 KiB) was granted back; the rest waits for the
        // terminal (SEC-R29).
        assert!(
            granted <= 65536,
            "granted {granted} of {INITIAL_PTY_CREDIT}"
        );
        assert!(remote.session().unwrap().queued_bytes() <= INITIAL_PTY_CREDIT as usize);
        // The output pump is stuck on the full pipe; the drop is seen anyway (AC-R15).
        let at = Instant::now();
        f.hang_up();
        assert_eq!(link.control.wait(T), Some(TermStatus::ConnectionLost));
        assert!(at.elapsed() < Duration::from_secs(8), "{:?}", at.elapsed());
        assert!(!link.control.signal(PtySignal::Hup));
        // Reading what the pipe holds, then its end.
        let mut out = Out::new(link.output);
        assert!(out.until_eof(T));
        assert!(out.seen.len() < INITIAL_PTY_CREDIT as usize);
    }

    #[test]
    fn an_exit_that_arrived_before_the_drop_is_reported_as_the_exit() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(5);
        let link = h.join().unwrap().unwrap();
        // Nobody reads the pipe, so the output pump holds the answer unread.
        let chunk = 64 * 1024;
        for _ in 0..(INITIAL_PTY_CREDIT as usize / chunk) {
            f.send(ServerMsg::Data {
                stream: pty,
                data: vec![b'x'; chunk],
            });
        }
        f.res(
            pty,
            Ok(Response::PtyExit {
                code: Some(0),
                signal: None,
            }),
        );
        // Only the server's sending side closes, as after a normal exit: closing the receiving side
        // too would make the client's next credit write fail and end the session before its
        // reader reached the answer, which is a lost link, not an exit that came first.
        let _ = f.w.shutdown(std::net::Shutdown::Write);
        let mut out = Out::new(link.output);
        assert!(out.until_eof(T));
        assert_eq!(link.control.wait(T), Some(TermStatus::Exited(0)));
        drop(f);
    }

    #[test]
    fn an_exit_then_a_full_close_while_credits_are_in_flight_is_reported_as_the_exit() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(5);
        let link = h.join().unwrap().unwrap();
        let chunk = 64 * 1024;
        for _ in 0..(INITIAL_PTY_CREDIT as usize / chunk) {
            f.send(ServerMsg::Data {
                stream: pty,
                data: vec![b'x'; chunk],
            });
        }
        f.res(
            pty,
            Ok(Response::PtyExit {
                code: Some(0),
                signal: None,
            }),
        );
        // Both halves close: the credits the client grants while the terminal reads its output
        // fail to write. The exit was sent before the close, so it must still win (FR-6).
        f.hang_up();
        let mut out = Out::new(link.output);
        assert!(out.until_eof(T));
        assert_eq!(link.control.wait(T), Some(TermStatus::Exited(0)));
    }

    /// Input Data bytes of `pty` the fake gets within `quiet` of each other; any other frame
    /// (a Cancel above all) fails the test.
    fn input_bytes(f: &mut Fake, pty: u32, quiet: Duration) -> usize {
        let mut got = 0;
        while let Some(m) = f.recv_within(quiet) {
            match m {
                ClientMsg::Data { stream, data } if stream == pty => got += data.len(),
                // The terminal closed its input after its last write.
                ClientMsg::End { stream } if stream == pty => break,
                other => panic!("expected input data, got {other:?}"),
            }
        }
        got
    }

    /// Waits for exactly `want` input bytes of `pty`, then checks that nothing more follows for
    /// `quiet`.
    fn input_exactly(f: &mut Fake, pty: u32, want: usize, quiet: Duration) {
        let mut got = 0;
        while got < want {
            match f.recv_within(T) {
                Some(ClientMsg::Data { stream, data }) if stream == pty => got += data.len(),
                other => panic!("expected input data after {got} of {want} bytes, got {other:?}"),
            }
        }
        assert_eq!(got, want, "more input than the credit");
        assert_eq!(input_bytes(f, pty, quiet), 0, "input past the credit");
    }

    #[test]
    fn pty_input_waits_for_the_helpers_input_credit_instead_of_failing() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(41);
        let l = split(h.join().unwrap().unwrap());
        let start = INITIAL_PTY_INPUT_CREDIT as usize;
        // Two pastes, more than the starting credit together.
        let mut input = l.input;
        let writer = thread::spawn(move || {
            input.write_all(&vec![b'p'; 200 * 1024])?;
            input.write_all(&vec![b'q'; 100 * 1024])
        });
        // Only the starting credit is sent; the rest waits on the client side, no Cancel.
        input_exactly(&mut f, pty, start, Duration::from_millis(500));
        assert_eq!(l.control.wait(Duration::ZERO), None);
        assert_eq!(remote.session().unwrap().state(), SessionState::Connected);
        // Each grant lets exactly that much more go.
        f.send(ServerMsg::InputCredit {
            stream: pty,
            bytes: 10_000,
        });
        input_exactly(&mut f, pty, 10_000, Duration::from_millis(300));
        f.send(ServerMsg::InputCredit {
            stream: pty,
            bytes: 65_536,
        });
        input_exactly(
            &mut f,
            pty,
            300 * 1024 - start - 10_000,
            Duration::from_millis(300),
        );
        writer.join().unwrap().unwrap();
        assert_eq!(l.control.wait(Duration::ZERO), None);
    }

    #[test]
    fn closing_a_tab_whose_input_waits_for_credit_ends_the_wait() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(42);
        let l = split(h.join().unwrap().unwrap());
        let start = INITIAL_PTY_INPUT_CREDIT as usize;
        let mut input = l.input;
        let writer = thread::spawn(move || input.write_all(&vec![b'w'; 400 * 1024]));
        input_exactly(&mut f, pty, start, Duration::from_millis(500));
        // The tab closes: the stream is cancelled, the waiting pump gives up and closes its pipe,
        // so the terminal's blocked write fails instead of hanging.
        drop(l.control);
        assert_eq!(f.recv(), Some(ClientMsg::Cancel { stream: pty }));
        let res = writer.join().unwrap();
        assert!(res.is_err(), "the write into a closed tab went through");
        f.res(pty, Err(RpcError::Cancelled));
        let s = remote.session().unwrap();
        let end = Instant::now() + T;
        while s.open_streams() > 0 {
            assert!(Instant::now() < end, "{} streams open", s.open_streams());
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(s.state(), SessionState::Connected);
    }

    /// The terminal's write of `writer` ends within `T`; its result.
    fn joined_within(writer: thread::JoinHandle<std::io::Result<()>>) -> std::io::Result<()> {
        let end = Instant::now() + T;
        while !writer.is_finished() {
            assert!(Instant::now() < end, "the terminal's write still hangs");
            thread::sleep(Duration::from_millis(20));
        }
        writer.join().unwrap()
    }

    #[test]
    fn a_program_that_exits_while_its_input_waits_for_credit_ends_the_wait() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(44);
        let l = split(h.join().unwrap().unwrap());
        let mut input = l.input;
        let writer = thread::spawn(move || input.write_all(&vec![b'e'; 400 * 1024]));
        input_exactly(
            &mut f,
            pty,
            INITIAL_PTY_INPUT_CREDIT as usize,
            Duration::from_millis(500),
        );
        // The program exits while the pump waits: the answer ends the wait.
        f.res(
            pty,
            Ok(Response::PtyExit {
                code: Some(0),
                signal: None,
            }),
        );
        assert!(joined_within(writer).is_err(), "the write went through");
        assert_eq!(l.control.wait(T), Some(TermStatus::Exited(0)));
        assert_eq!(remote.session().unwrap().state(), SessionState::Connected);
    }

    #[test]
    fn a_link_drop_while_input_waits_for_credit_ends_the_wait() {
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(45);
        let l = split(h.join().unwrap().unwrap());
        let mut input = l.input;
        let writer = thread::spawn(move || input.write_all(&vec![b'd'; 400 * 1024]));
        input_exactly(
            &mut f,
            pty,
            INITIAL_PTY_INPUT_CREDIT as usize,
            Duration::from_millis(500),
        );
        f.hang_up();
        assert!(joined_within(writer).is_err(), "the write went through");
        assert_eq!(l.control.wait(T), Some(TermStatus::ConnectionLost));
        drop(remote);
    }

    #[test]
    fn input_credit_past_what_was_sent_or_on_a_stream_without_input_closes_the_session() {
        // Nothing sent yet: any grant would pass the starting credit.
        let (remote, mut f) = connect();
        let h = spawn_async(&remote, req(Program::Shell));
        let (pty, _) = f.start_pty(43);
        let _l = split(h.join().unwrap().unwrap());
        let s = remote.session().unwrap();
        f.send(ServerMsg::InputCredit {
            stream: pty,
            bytes: 1,
        });
        assert_eq!(
            wait_violation(&s),
            Violation::OverInputCredit { stream: pty }
        );

        // A grant on a stream that sends no input.
        let (remote, mut f) = connect();
        let s = remote.session().unwrap();
        let call = {
            let s = s.clone();
            thread::spawn(move || {
                s.call(
                    Request::GitProbe {
                        paths: vec![b"/x".to_vec()],
                    },
                    T,
                )
            })
        };
        let (id, _) = f.req();
        f.send(ServerMsg::InputCredit {
            stream: id,
            bytes: 1,
        });
        assert_eq!(
            wait_violation(&s),
            Violation::UnexpectedInputCredit { stream: id }
        );
        assert!(call.join().unwrap().is_err());
    }

    fn wait_violation(s: &vr_remote::session::Session) -> Violation {
        let end = Instant::now() + T;
        loop {
            if let SessionState::Violated(v) = s.state() {
                return v;
            }
            assert!(Instant::now() < end, "state {:?}", s.state());
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_seventeenth_pty_is_busy_before_anything_is_sent() {
        let (remote, mut f) = connect();
        let mut links = Vec::new();
        for i in 0..16 {
            let h = spawn_async(&remote, req(Program::Shell));
            f.start_pty(100 + i);
            links.push(h.join().unwrap().unwrap());
        }
        assert!(matches!(
            remote.spawn_pty(req(Program::Shell)),
            Err(RemoteError::Busy)
        ));
        assert_eq!(f.recv_within(Duration::from_millis(300)), None);
        drop(links);
    }

    // ------------------------------------------------------------ in-process server

    #[test]
    fn a_server_login_shell_takes_typing_resize_and_colours_and_reports_its_exit() {
        let (_d, remote, _h) = fixture();
        let home = remote.info().home.clone();
        let mut r = req(Program::Shell);
        r.env = env_with_canaries();
        let mut l = split(remote.spawn_pty(r).unwrap());
        assert!(l.control.pid().is_some());
        type_in(
            &mut l,
            "printf 'P[%s]E%s\\n' \"$PWD\" $((40+2)); printf 'V[%s|%s|%s]\\n' \"$TERM\" \"$COLORTERM\" \"$LANG\"; env | grep -c canary; echo ENV$((1+1))\n",
        );
        let text = l.out.until("ENV2", T);
        assert!(
            text.contains(&format!("P[{}]E42", home.display())),
            "{text}"
        );
        assert!(
            text.contains("V[xterm-256color|truecolor|C.UTF-8]"),
            "{text}"
        );
        let after = text.rsplit("grep -c canary").next().unwrap_or("");
        assert!(
            after.contains("\n0\r") || after.contains("\r\n0\r\n"),
            "{after}"
        );

        // Resize is asynchronous; ask until the shell sees it.
        l.control.resize(123, 45, 0, 0).unwrap();
        let end = Instant::now() + T;
        loop {
            type_in(&mut l, "stty size\n");
            if l.out.has_within("45 123", Duration::from_millis(300)) {
                break;
            }
            assert!(Instant::now() < end, "no resize: {}", l.out.tail());
        }
        type_in(&mut l, "exit 7\n");
        assert_eq!(l.control.wait(T), Some(TermStatus::Exited(7)));
        assert!(l.out.until_eof(T));
    }

    /// A shell of the testkit server never starts in the test process's home, whose
    /// profile files it would run: it gets an empty home of its server, gone with the handle.
    #[test]
    fn a_testkit_shell_starts_in_a_home_of_its_server_that_the_handle_removes() {
        let (_d, remote, h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        let pid = l.control.pid().unwrap();
        let home = started_with(pid, "HOME").expect("the shell has a HOME");
        assert_ne!(
            Some(&home),
            std::env::var_os("HOME").map(PathBuf::from).as_ref(),
            "the shell does not start in the test process's home"
        );
        assert!(home.is_dir(), "{}", home.display());
        for name in ["ENV", "BASH_ENV", "ZDOTDIR"] {
            assert_eq!(started_with(pid, name), None, "{name}");
        }
        // Past its start-up files: nothing is written to the home while the handle removes it.
        type_in(&mut l, "echo up-$((1+8))\n");
        l.out.until("up-9", T);
        drop(h);
        assert!(!home.exists(), "{} is left behind", home.display());
    }

    /// A testkit server's terminal runs a plain `/bin/sh` (argv[0] `sh`, no login start-up
    /// files) with the server's own home, never the account's login shell or home.
    #[test]
    fn a_testkit_shell_is_plain_sh_with_the_home_of_its_server() {
        let (_d, remote, _h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        let pid = l.control.pid().unwrap();
        let home = started_with(pid, "HOME").expect("the shell has a HOME");
        type_in(&mut l, "echo \"Z[$0|$HOME]\"$((2+3))\n");
        let text = l.out.until("]5", T);
        assert!(
            text.contains(&format!("Z[sh|{}]5", home.display())),
            "{text}"
        );
        assert_ne!(
            Some(&home),
            std::env::var_os("HOME").map(PathBuf::from).as_ref()
        );
        let exe = std::fs::canonicalize(format!("/proc/{pid}/exe")).unwrap();
        assert_eq!(exe, std::fs::canonicalize("/bin/sh").unwrap());
    }

    #[test]
    fn kill_signal_ends_the_program_and_closing_the_tab_ends_its_process_on_the_server() {
        let (_d, remote, _h) = fixture();
        let l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        let pid = l.control.pid().unwrap();
        assert!(Path::new(&format!("/proc/{pid}")).exists());
        assert!(l.control.signal(PtySignal::Kill));
        assert_eq!(l.control.wait(T), Some(TermStatus::Exited(137)));
        assert!(gone(pid, T));

        // A terminal attached to the link: typing shows on its screen; dropping it (tab close)
        // ends the shell.
        let link = remote.spawn_pty(req(Program::Shell)).unwrap();
        let pid = link.control.pid().unwrap();
        let notify: vr_term::Notify = Arc::new(|| {});
        let term = Terminal::attach(
            AttachOptions {
                cols: 80,
                rows: 24,
                scrollback: 100,
            },
            SpawnExtras::default(),
            link,
            notify,
        )
        .unwrap();
        // A line typed before the shell printed its prompt is echoed by the terminal at once and
        // the answer follows the prompt (`$ SCR21`), so it is looked for anywhere on a row; the
        // echoed line holds `SCR$((20+1))`, never `SCR21`.
        term.write(b"echo SCR$((20+1))\n").unwrap();
        let end = Instant::now() + T;
        loop {
            let g = term.snapshot();
            let rows: Vec<String> = (0..g.rows).map(|r| g.row_text(r)).collect();
            if rows.iter().any(|r| r.contains("SCR21")) {
                break;
            }
            assert!(
                Instant::now() < end,
                "no SCR21 on the screen:\n{}",
                rows.join("\n").trim_end()
            );
            thread::sleep(Duration::from_millis(50));
        }
        term.resize(100, 30).unwrap();
        drop(term);
        assert!(gone(pid, T), "shell {pid} still runs after the tab closed");
        // Nothing of the session is left open.
        let s = remote.session().unwrap();
        let end = Instant::now() + T;
        while s.open_streams() > 0 {
            assert!(Instant::now() < end, "{} streams open", s.open_streams());
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_drop_ends_the_link_with_connection_lost_and_later_calls_say_not_connected() {
        let (_d, remote, h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        let pid = l.control.pid().unwrap();
        type_in(&mut l, "echo UP$((0+1))\n");
        l.out.until("UP1", T);
        let at = Instant::now();
        h.kill();
        assert_eq!(l.control.wait(T), Some(TermStatus::ConnectionLost));
        assert!(at.elapsed() < Duration::from_secs(8), "{:?}", at.elapsed());
        assert!(l.out.until_eof(T), "the terminal's reader gets its end");
        assert!(!l.control.signal(PtySignal::Hup));
        assert!(l.control.resize(90, 20, 0, 0).is_ok());
        // D32: "not connected" while down; nothing is restarted here.
        assert!(matches!(
            remote.spawn_pty(req(Program::Shell)),
            Err(RemoteError::Disconnected)
        ));
        // The helper's drop timer ends the shell (test grace 300 ms).
        assert!(gone(pid, T), "shell {pid} left after the drop");
    }

    #[test]
    fn output_waits_for_a_stalled_terminal_and_client_memory_stays_flat() {
        let (_d, remote, _h) = fixture();
        let link = remote.spawn_pty(req(Program::Shell)).unwrap();
        let mut input = File::from(link.input);
        input
            .write_all(b"head -c 3000000 /dev/zero | tr '\\0' x; echo; echo DONE$((1+1))\n")
            .unwrap();
        // The terminal does not read for a second while the shell writes 3 MB.
        let session = remote.session().unwrap();
        let end = Instant::now() + Duration::from_secs(1);
        let mut peak = 0;
        while Instant::now() < end {
            peak = peak.max(session.queued_bytes());
            thread::sleep(Duration::from_millis(10));
        }
        assert!(peak <= INITIAL_PTY_CREDIT as usize, "peak {peak}");
        let mut out = Out::new(link.output);
        let ok = out.has_within("DONE2", Duration::from_secs(30));
        assert!(
            ok,
            "after {} bytes, status {:?}: {:?}",
            out.seen.len(),
            link.control.wait(Duration::ZERO),
            out.tail()
        );
        let text = out.text();
        let longest = text.split(|c| c != 'x').map(str::len).max().unwrap_or(0);
        assert_eq!(longest, 3_000_000);
        drop(link.control);
    }

    #[test]
    fn a_start_folder_root_waits_for_the_helpers_root_table() {
        // Until the helper resolves PtyOpen roots (R10b) a start folder answers NotFound; the
        // root opened for it is closed again.
        let (d, remote, _h) = fixture();
        let mut r = req(Program::Shell);
        r.dir = Some(d.path().to_path_buf());
        match remote.spawn_pty(r) {
            Err(RemoteError::Rpc(RpcError::NotFound)) => {}
            Ok(l) => {
                // R10b landed: the shell starts in the folder.
                let mut l = split(l);
                type_in(&mut l, "printf 'P[%s]\\n' \"$PWD\"\n");
                l.out.until(&format!("P[{}]", d.path().display()), T);
            }
            Err(e) => panic!("{e:?}"),
        }
        let s = remote.session().unwrap();
        let end = Instant::now() + T;
        while s.open_streams() > 0 {
            assert!(Instant::now() < end, "{} streams open", s.open_streams());
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_large_paste_under_the_helpers_input_queue_reaches_the_program() {
        let (_d, remote, _h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        type_in(&mut l, "stty -echo; wc -c; echo WC$((1+1))\n");
        // 900 KiB in one write: more than the input credit, so it goes through as the shell reads.
        let blob = ("y".repeat(1023) + "\n").repeat(900);
        l.input.write_all(blob.as_bytes()).unwrap();
        l.input.write_all(b"\x04").unwrap();
        let text = l.out.until("WC2", Duration::from_secs(30));
        assert!(text.contains("921600"), "{}", l.out.tail());
        assert_eq!(l.control.wait(Duration::ZERO), None);
    }

    /// Waits until the foreground group is the program started as `argv`; returns its group id
    /// (the program's pid). Earlier foreground jobs of the typed line (`stty`) and the shell's
    /// fork before its exec are skipped: they are other groups or still hold the shell's argv.
    fn wait_program(l: &Link, argv: &[&str]) -> u32 {
        let end = Instant::now() + T;
        let mut last = None;
        loop {
            if let Some(g) = l.control.foreground()
                && !g.shell
            {
                let cmdline =
                    std::fs::read(format!("/proc/{}/cmdline", g.pgid)).unwrap_or_default();
                let args: Vec<&[u8]> = cmdline
                    .split(|b| *b == 0)
                    .filter(|a| !a.is_empty())
                    .collect();
                if args.iter().copied().eq(argv.iter().map(|a| a.as_bytes())) {
                    return g.pgid;
                }
                last = Some((g.pgid, String::from_utf8_lossy(&cmdline).into_owned()));
            }
            assert!(
                Instant::now() < end,
                "no {argv:?} in the foreground; last other group: {last:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives() {
        let (_d, remote, _h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        type_in(&mut l, "stty raw -echo; sleep 1000\n");
        let pid = wait_program(&l, &["sleep", "1000"]);
        // Five pastes just under vr-ide's 256 KiB paste cap, as a terminal writes them: more than
        // the helper held before input credit (1 MiB). Raw mode: a canonical tty would drop the
        // unread line past 4 KiB instead of holding it.
        let mut input = l.input;
        let writer = thread::spawn(move || {
            let paste = vec![b'v'; 255 * 1024];
            for _ in 0..5 {
                input.write_all(&paste)?;
            }
            Ok::<(), std::io::Error>(())
        });
        // The input waits; the program and the session stay.
        assert_eq!(
            l.control.wait(Duration::from_secs(2)),
            None,
            "the program was ended"
        );
        assert!(
            !writer.is_finished(),
            "1 MiB went into a program that reads nothing"
        );
        assert!(Path::new(&format!("/proc/{pid}")).exists());
        let s = remote.session().unwrap();
        assert_eq!(s.state(), SessionState::Connected);
        assert!(
            s.call(Request::GitProbe { paths: Vec::new() }, T).is_ok(),
            "the session does not answer"
        );
        // Closing the tab ends the program and the wait.
        drop(l.control);
        assert!(
            gone(pid, T),
            "program {pid} still runs after the tab closed"
        );
        assert!(writer.join().unwrap().is_err());
        let end = Instant::now() + T;
        while s.open_streams() > 0 {
            assert!(Instant::now() < end, "{} streams open", s.open_streams());
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(s.state(), SessionState::Connected);
    }

    #[test]
    fn typing_into_a_server_program_that_reads_echoes_each_key_quickly() {
        let (_d, remote, _h) = fixture();
        let mut l = split(remote.spawn_pty(req(Program::Shell)).unwrap());
        type_in(&mut l, "cat\n");
        wait_program(&l, &["cat"]);
        let mut worst = Duration::ZERO;
        let t = Instant::now();
        for i in 1..=50 {
            let at = Instant::now();
            type_in(&mut l, "Z");
            assert!(
                l.out.has_within(&"Z".repeat(i), T),
                "key {i} not echoed: {:?}",
                l.out.tail()
            );
            worst = worst.max(at.elapsed());
        }
        // The input credit costs typing nothing: each key comes back at link speed.
        // Bounds kept below 50 keys at the 250 ms input wait tick (12.5 s).
        assert!(worst < Duration::from_secs(2), "slowest key {worst:?}");
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "50 keys took {:?}",
            t.elapsed()
        );
        drop(l.control);
    }
}
