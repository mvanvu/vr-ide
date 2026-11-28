//! Remote project search and go-to-file list (R19): `Search` / `FileList` streams mapped to
//! vr-search `SearchMsg` and vr-fs `IndexMsg`, with the client's own caps (SEC-R23), against a
//! scripted fake helper and the in-process testkit server.

mod search {
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::{Duration, Instant};

    use vr_fs::IndexMsg;
    use vr_proto::PROTO;
    use vr_proto::marker::{self, START_LINE_LEN};
    use vr_proto::msg::{
        ClientMsg, Event, MatchWire, QueryWire, Request, Response, RpcError, ServerMsg,
    };
    use vr_remote::remote::Remote;
    use vr_remote::search::{MAX_HITS, MAX_RESULT_BYTES, SearchCaps};
    use vr_remote::session::SessionOptions;
    use vr_remote::transport::{self, PipePeer};
    use vr_search::{ProjectMatch, Query, SearchMsg};

    const SERVER: &str = "vr-server 0.1.0-test";
    const T: Duration = Duration::from_secs(5);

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
            let _ = std::io::Write::write_all(&mut self.w, &out);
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

        fn req(&mut self) -> (u32, Request) {
            match self.recv() {
                Some(ClientMsg::Req { stream, req }) => (stream, req),
                other => panic!("expected a request, got {other:?}"),
            }
        }

        /// Answers one `OpenRoot` per id, in order; returns the paths asked for.
        fn open_roots(&mut self, ids: &[u32]) -> Vec<Vec<u8>> {
            ids.iter()
                .map(|&root| {
                    let (id, req) = self.req();
                    let Request::OpenRoot { path } = req else {
                        panic!("expected OpenRoot, got {req:?}")
                    };
                    self.res(
                        id,
                        Ok(Response::Root {
                            root,
                            real: path.clone(),
                            dev: 1,
                            ino: u64::from(root),
                        }),
                    );
                    path
                })
                .collect()
        }

        /// Expects a `CloseRoot` for each id (any order) and answers it.
        fn close_roots(&mut self, ids: &[u32]) {
            let mut left: Vec<u32> = ids.to_vec();
            while !left.is_empty() {
                let (id, req) = self.req();
                let Request::CloseRoot { root } = req else {
                    panic!("expected CloseRoot, got {req:?}")
                };
                assert!(left.contains(&root), "closed {root}, left {left:?}");
                left.retain(|&r| r != root);
                self.res(id, Ok(Response::Ok));
            }
        }

        /// Next frame skipping late `Cancel`s is a `Cancel` of `stream`.
        fn expect_cancel(&mut self, stream: u32) {
            match self.recv() {
                Some(ClientMsg::Cancel { stream: s }) => assert_eq!(s, stream),
                other => panic!("expected Cancel, got {other:?}"),
            }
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
        std::io::Write::write_all(&mut f.w, &marker::start_marker(&n)).unwrap();
        let (id, _) = f.req();
        f.res(id, Ok(welcome()));
        (h.join().unwrap().unwrap(), f)
    }

    fn query(p: &str) -> Query {
        Query {
            pattern: p.into(),
            regex: true,
            case_sensitive: false,
            whole_word: true,
        }
    }

    fn hit(root: u32, rel: &str, text: &str, range: (u32, u32)) -> MatchWire {
        MatchWire {
            root,
            rel: rel.as_bytes().to_vec(),
            line: 7,
            col: 3,
            line_text: text.into(),
            range,
        }
    }

    /// Every message up to and including `Done`.
    fn collect(rx: &Receiver<SearchMsg>) -> Vec<SearchMsg> {
        let mut out = Vec::new();
        loop {
            let m = rx.recv_timeout(T).expect("search message");
            let done = matches!(m, SearchMsg::Done { .. });
            out.push(m);
            if done {
                return out;
            }
        }
    }

    fn matches_of(msgs: &[SearchMsg]) -> Vec<ProjectMatch> {
        msgs.iter()
            .flat_map(|m| match m {
                SearchMsg::Batch(b) => b.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    fn errors_of(msgs: &[SearchMsg]) -> Vec<String> {
        msgs.iter()
            .filter_map(|m| match m {
                SearchMsg::Error(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    fn done_of(msgs: &[SearchMsg]) -> (usize, usize) {
        match msgs.last() {
            Some(SearchMsg::Done { files, matches, .. }) => (*files, *matches),
            other => panic!("last message is not Done: {other:?}"),
        }
    }

    // ------------------------------------------------------------ search

    #[test]
    fn search_runs_on_the_server_and_hits_stream_back_as_project_matches() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        let roots = vec![PathBuf::from("/srv/a"), PathBuf::from("/srv/b")];
        r.search(
            &roots,
            &query("w.rld"),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        assert_eq!(
            f.open_roots(&[5, 9]),
            vec![b"/srv/a".to_vec(), b"/srv/b".to_vec()]
        );
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::Search {
                roots: vec![5, 9],
                scope: None,
                query: QueryWire {
                    pattern: "w.rld".into(),
                    regex: true,
                    case_sensitive: false,
                    whole_word: true,
                },
            }
        );
        // "héllo wörld": bytes 7..13 are "wörld" = chars 6..11.
        f.evt(
            id,
            Event::SearchBatch(vec![hit(9, "src/a.rs", "héllo wörld", (7, 13))]),
        );
        f.evt(
            id,
            Event::SearchBatch(vec![hit(5, "b.txt", "world", (0, 5))]),
        );
        f.res(
            id,
            Ok(Response::SearchDone {
                files: 3,
                matches: 2,
                elapsed_ms: 12,
                truncated: false,
                errors: vec!["2 files larger than 32 MiB not searched\u{1b}[31m".into()],
            }),
        );
        let msgs = collect(&rx);
        f.close_roots(&[5, 9]);
        let hits = matches_of(&msgs);
        assert_eq!(
            hits,
            vec![
                ProjectMatch {
                    path: PathBuf::from("/srv/b/src/a.rs"),
                    line: 7,
                    col: 3,
                    line_text: "héllo wörld".into(),
                    match_range: (6, 11),
                },
                ProjectMatch {
                    path: PathBuf::from("/srv/a/b.txt"),
                    line: 7,
                    col: 3,
                    line_text: "world".into(),
                    match_range: (0, 5),
                },
            ]
        );
        let errs = errors_of(&msgs);
        assert_eq!(errs.len(), 1);
        assert!(
            !errs[0].contains('\u{1b}'),
            "server text is sanitized: {errs:?}"
        );
        assert_eq!(done_of(&msgs), (3, 2));
    }

    #[test]
    fn hits_the_client_cannot_place_are_dropped() {
        // A range off its line cannot even be sent: the wire bounds refuse it (vr-proto
        // `MatchWire.range`), so only what passes them is scripted here.
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query("x"), Arc::default(), tx);
        f.open_roots(&[3]);
        let (id, _) = f.req();
        f.evt(
            id,
            Event::SearchBatch(vec![
                hit(4, "other-root.rs", "x", (0, 1)),
                hit(3, "", "x", (0, 1)),
                hit(3, "ok.rs", "x", (0, 1)),
            ]),
        );
        f.res(
            id,
            Ok(Response::SearchDone {
                files: 1,
                matches: 3,
                elapsed_ms: 1,
                truncated: false,
                errors: vec![],
            }),
        );
        let msgs = collect(&rx);
        f.close_roots(&[3]);
        let paths: Vec<PathBuf> = matches_of(&msgs).into_iter().map(|m| m.path).collect();
        assert_eq!(paths, vec![PathBuf::from("/srv/a/ok.rs")]);
    }

    #[test]
    fn the_cancel_flag_sends_cancel_within_a_second_and_ends_with_done() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        r.search(&[PathBuf::from("/srv/a")], &query("x"), cancel.clone(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        f.evt(id, Event::SearchBatch(vec![hit(1, "a", "x", (0, 1))]));
        let set = Instant::now();
        cancel.store(true, Ordering::Release);
        f.expect_cancel(id);
        assert!(
            set.elapsed() < Duration::from_secs(1),
            "{:?}",
            set.elapsed()
        );
        f.res(id, Err(RpcError::Cancelled));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        assert!(
            errors_of(&msgs).is_empty(),
            "a cancel is not an error: {msgs:?}"
        );
    }

    #[test]
    fn more_hits_than_the_client_cap_cancel_the_search_and_say_so() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query("x"), Arc::default(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let batch: Vec<MatchWire> = (0..4000)
            .map(|i| hit(1, &format!("f{i}"), "x", (0, 1)))
            .collect();
        for _ in 0..3 {
            f.evt(id, Event::SearchBatch(batch.clone()));
        }
        f.expect_cancel(id);
        f.res(id, Err(RpcError::Cancelled));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        assert_eq!(matches_of(&msgs).len(), MAX_HITS);
        let errs = errors_of(&msgs);
        assert!(errs.iter().any(|e| e.contains("10000")), "{errs:?}");
        assert_eq!(done_of(&msgs).1, MAX_HITS);
    }

    #[test]
    fn more_result_bytes_than_the_client_cap_cancel_the_search() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query("x"), Arc::default(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let text = "x".repeat(4000);
        // 75 batches x 40 hits x ~4 KiB = ~12 MiB > 8 MiB, far below the hit cap; each batch
        // stays under one frame.
        let mut cancelled = false;
        for b in 0..75 {
            let batch: Vec<MatchWire> = (0..40)
                .map(|i| hit(1, &format!("f{b}-{i}"), &text, (0, 1)))
                .collect();
            f.evt(id, Event::SearchBatch(batch));
        }
        while !cancelled {
            match f.recv() {
                Some(ClientMsg::Cancel { stream }) if stream == id => cancelled = true,
                other => panic!("{other:?}"),
            }
        }
        f.res(id, Err(RpcError::Cancelled));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        let bytes: usize = matches_of(&msgs)
            .iter()
            .map(|m| m.path.as_os_str().len() + m.line_text.len())
            .sum();
        assert!(bytes <= MAX_RESULT_BYTES, "{bytes}");
        assert!(
            errors_of(&msgs).iter().any(|e| e.contains("MiB")),
            "{msgs:?}"
        );
    }

    #[test]
    fn a_server_that_never_ends_the_search_hits_the_client_deadline() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        let caps = SearchCaps {
            deadline: Duration::from_millis(300),
            ..SearchCaps::default()
        };
        r.search_with(
            &[PathBuf::from("/srv/a")],
            &query("x"),
            Arc::default(),
            tx,
            caps,
        );
        f.open_roots(&[1]);
        let (id, _) = f.req();
        f.expect_cancel(id);
        f.res(id, Err(RpcError::Cancelled));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        assert!(
            errors_of(&msgs).iter().any(|e| e.contains("time")),
            "{msgs:?}"
        );
    }

    #[test]
    fn helper_errors_and_bad_queries_end_with_an_error_and_done() {
        let (r, mut f) = connect();
        // Answered with an error by the server.
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query("x"), Arc::default(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        f.res(id, Err(RpcError::BadRequest("invalid regex: (".into())));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        assert_eq!(errors_of(&msgs).len(), 1, "{msgs:?}");
        assert_eq!(done_of(&msgs), (0, 0));

        // A root that cannot be opened: no Search is sent.
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/gone")], &query("x"), Arc::default(), tx);
        let (id, req) = f.req();
        assert!(matches!(req, Request::OpenRoot { .. }));
        f.res(id, Err(RpcError::NotFound));
        let msgs = collect(&rx);
        assert_eq!(errors_of(&msgs).len(), 1, "{msgs:?}");

        // A pattern over the wire bound is refused before anything is sent.
        let (tx, rx) = mpsc::channel();
        r.search(
            &[PathBuf::from("/srv/a")],
            &query(&"x".repeat(300)),
            Arc::default(),
            tx,
        );
        let msgs = collect(&rx);
        assert_eq!(errors_of(&msgs).len(), 1, "{msgs:?}");
        // The next request is a fresh one: nothing was opened for the refused query.
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query(""), Arc::default(), tx);
        let msgs = collect(&rx);
        assert_eq!(
            done_of(&msgs),
            (0, 0),
            "an empty pattern finds nothing, as locally"
        );
        drop(f);
    }

    // ------------------------------------------------------------ file list

    fn index_of(rx: &Receiver<IndexMsg>) -> (Vec<usize>, vr_fs::FileIndex) {
        let mut progress = Vec::new();
        loop {
            match rx.recv_timeout(T).expect("index message") {
                IndexMsg::Progress(n) => progress.push(n),
                IndexMsg::Ready(i) => return (progress, i),
                IndexMsg::Error(e) => panic!("index error {e}"),
            }
        }
    }

    fn files(id: u32, rels: &[&str]) -> Event {
        Event::Files(rels.iter().map(|r| (id, r.as_bytes().to_vec())).collect())
    }

    #[test]
    fn file_list_of_one_root_is_the_servers_files() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(PathBuf::from("/srv/app"), "app".into())], tx);
        f.open_roots(&[2]);
        let (id, req) = f.req();
        assert_eq!(req, Request::FileList { roots: vec![2] });
        f.evt(id, files(2, &["README.md", "src/main.rs"]));
        f.evt(id, files(2, &["src/lib.rs"]));
        f.res(id, Ok(Response::FileListDone { truncated: true }));
        let (progress, index) = index_of(&rx);
        f.close_roots(&[2]);
        assert_eq!(progress, vec![2, 3]);
        assert_eq!(index.root(), Path::new("/srv/app"));
        assert_eq!(
            index.files(),
            ["README.md", "src/lib.rs", "src/main.rs"].map(PathBuf::from)
        );
        assert!(index.truncated());
        assert_eq!(
            index.absolute(Path::new("src/lib.rs")),
            PathBuf::from("/srv/app/src/lib.rs")
        );
    }

    #[test]
    fn file_list_of_several_roots_lists_name_slash_path_in_root_order() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(
            vec![
                (PathBuf::from("/srv/web"), "web".into()),
                (PathBuf::from("/srv/api"), "api".into()),
            ],
            tx,
        );
        f.open_roots(&[7, 8]);
        let (id, _) = f.req();
        f.evt(id, files(7, &["z.ts"]));
        f.evt(id, files(8, &["a.rs"]));
        f.evt(id, files(99, &["unknown-root.rs"]));
        f.res(id, Ok(Response::FileListDone { truncated: false }));
        let (_, index) = index_of(&rx);
        f.close_roots(&[7, 8]);
        assert_eq!(index.files(), ["web/z.ts", "api/a.rs"].map(PathBuf::from));
        assert!(!index.truncated());
        assert_eq!(
            index.absolute(Path::new("api/a.rs")),
            PathBuf::from("/srv/api/a.rs")
        );
    }

    #[test]
    fn file_list_sorts_each_roots_files_before_joining() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(
            vec![
                (PathBuf::from("/srv/web"), "web".into()),
                (PathBuf::from("/srv/api"), "api".into()),
            ],
            tx,
        );
        f.open_roots(&[7, 8]);
        let (id, _) = f.req();
        f.evt(id, files(7, &["z.ts", "a.ts"]));
        f.evt(id, files(8, &["m.rs", "b/c.rs", "b.rs"]));
        f.res(id, Ok(Response::FileListDone { truncated: false }));
        let (_, index) = index_of(&rx);
        f.close_roots(&[7, 8]);
        assert_eq!(
            index.files(),
            ["web/a.ts", "web/z.ts", "api/b/c.rs", "api/b.rs", "api/m.rs"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_stopped_search_reports_the_files_it_delivered() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        let caps = SearchCaps {
            max_hits: 3,
            ..SearchCaps::default()
        };
        r.search_with(
            &[PathBuf::from("/srv/a")],
            &query("x"),
            Arc::default(),
            tx,
            caps,
        );
        f.open_roots(&[1]);
        let (id, _) = f.req();
        f.evt(
            id,
            Event::SearchBatch(
                ["a", "a", "b", "c", "d"]
                    .iter()
                    .map(|n| hit(1, n, "x", (0, 1)))
                    .collect(),
            ),
        );
        f.expect_cancel(id);
        f.res(id, Err(RpcError::Cancelled));
        let msgs = collect(&rx);
        f.close_roots(&[1]);
        assert_eq!(done_of(&msgs), (2, 3));
    }

    #[test]
    fn a_silent_server_does_not_hold_a_cancelled_search() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        r.search(&[PathBuf::from("/srv/a")], &query("x"), cancel.clone(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let set = Instant::now();
        cancel.store(true, Ordering::Release);
        f.expect_cancel(id);
        // The server never answers the Cancel.
        let msgs = collect(&rx);
        assert!(
            set.elapsed() < Duration::from_secs(2),
            "{:?}",
            set.elapsed()
        );
        f.close_roots(&[1]);
        assert!(errors_of(&msgs).is_empty(), "{msgs:?}");
    }

    #[test]
    fn a_dropped_search_receiver_cancels_without_waiting_for_a_batch() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.search(&[PathBuf::from("/srv/a")], &query("x"), Arc::default(), tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let at = Instant::now();
        drop(rx);
        f.expect_cancel(id);
        assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
        f.close_roots(&[1]);
    }

    #[test]
    fn a_dropped_file_list_receiver_cancels_without_waiting_for_files() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(PathBuf::from("/srv/a"), "a".into())], tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let at = Instant::now();
        drop(rx);
        f.expect_cancel(id);
        assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
        f.close_roots(&[1]);
    }

    #[test]
    fn file_list_stops_at_the_local_file_cap() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(PathBuf::from("/srv/big"), "big".into())], tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        let mut sent = 0;
        while sent <= vr_fs::file_index::MAX_FILES {
            let names: Vec<String> = (sent..sent + 10_000).map(|i| format!("f{i}")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            f.evt(id, files(1, &refs));
            sent += refs.len();
        }
        f.expect_cancel(id);
        f.res(id, Err(RpcError::Cancelled));
        let (_, index) = index_of(&rx);
        f.close_roots(&[1]);
        assert_eq!(index.len(), vr_fs::file_index::MAX_FILES);
        assert!(index.truncated());
    }

    #[test]
    fn file_list_errors_are_index_errors_and_a_dropped_receiver_cancels() {
        let (r, mut f) = connect();
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(PathBuf::from("/srv/a"), "a".into())], tx);
        f.open_roots(&[1]);
        let (id, _) = f.req();
        f.res(id, Err(RpcError::Denied));
        f.close_roots(&[1]);
        match rx.recv_timeout(T).unwrap() {
            IndexMsg::Error(e) => assert!(e.contains("permission denied"), "{e}"),
            other => panic!("{other:?}"),
        }

        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(PathBuf::from("/srv/a"), "a".into())], tx);
        f.open_roots(&[2]);
        let (id, _) = f.req();
        drop(rx);
        f.evt(id, files(2, &["x"]));
        f.expect_cancel(id);
        f.res(id, Err(RpcError::Cancelled));
        f.close_roots(&[2]);
    }

    // ------------------------------------------------------------ in-process server (testkit)

    #[test]
    fn testkit_a_root_the_server_cannot_open_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (r, server) = vr_remote::testkit::remote(dir.path());
        let (tx, rx) = mpsc::channel();
        r.search(
            &[dir.path().join("missing")],
            &query("x"),
            Arc::default(),
            tx,
        );
        let msgs = collect(&rx);
        assert_eq!(errors_of(&msgs).len(), 1, "{msgs:?}");
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(dir.path().join("missing"), "m".into())], tx);
        assert!(matches!(rx.recv_timeout(T).unwrap(), IndexMsg::Error(_)));
        drop(r);
        server.end();
    }

    #[test]
    #[ignore = "waits for R10b: the server's Search / FileList read R10's root table"]
    fn testkit_search_and_file_list_run_on_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let root = work.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "fn needle() {}\n").unwrap();
        std::fs::write(root.join("b.txt"), "no match\n").unwrap();
        let (r, server) = vr_remote::testkit::remote(dir.path());
        let (tx, rx) = mpsc::channel();
        r.search(
            std::slice::from_ref(&root),
            &query("needle"),
            Arc::default(),
            tx,
        );
        let msgs = collect(&rx);
        assert!(errors_of(&msgs).is_empty(), "{msgs:?}");
        let hits = matches_of(&msgs);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, root.join("src/a.rs"));
        assert_eq!(hits[0].match_range, (3, 9));
        let (tx, rx) = mpsc::channel();
        r.file_list(vec![(root.clone(), "w".into())], tx);
        let (_, index) = index_of(&rx);
        assert_eq!(index.files(), ["b.txt", "src/a.rs"].map(PathBuf::from));
        drop(r);
        server.end();
    }
}
