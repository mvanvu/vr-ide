//! The remote `GitExec` (R19): vr-git's runner seam over `GitRun` / `GitProbe`, against a
//! scripted fake helper (exact frames and error cases) and the in-process testkit server.

mod git {
    use std::ffi::OsStr;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use vr_git::{GitError, GitExec, Limits};
    use vr_proto::PROTO;
    use vr_proto::marker::{self, START_LINE_LEN};
    use vr_proto::msg::{
        ClientMsg, PathProbe as WireProbe, Request, Response, RpcError, ServerMsg,
    };
    use vr_remote::remote::Remote;
    use vr_remote::session::SessionOptions;
    use vr_remote::transport::{self, PipePeer};

    const SERVER: &str = "vr-server 0.1.0-test";
    const T: Duration = Duration::from_secs(30);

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
            // A client that went away is a valid outcome for some tests.
            let _ = std::io::Write::write_all(&mut self.w, &out);
        }

        fn res(&mut self, stream: u32, res: Result<Response, RpcError>) {
            self.send(ServerMsg::Res { stream, res });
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

    fn lim() -> Limits {
        Limits::new(Duration::from_secs(10), 1024 * 1024)
    }

    fn os(v: &[&'static str]) -> Vec<&'static OsStr> {
        v.iter().map(|s| OsStr::new(*s)).collect()
    }

    type Run = thread::JoinHandle<vr_git::Result<vr_git::Output>>;

    /// Runs `args` on `exec` in `/repo` on its own thread (the test thread plays the server).
    fn run_bg(exec: &Arc<dyn GitExec>, args: &'static [&'static str], lim: Limits) -> Run {
        let exec = exec.clone();
        thread::spawn(move || exec.run(Path::new("/repo"), &os(args), None, &lim))
    }

    fn git_done(code: i32, stderr: &[u8], truncated: bool) -> Result<Response, RpcError> {
        Ok(Response::GitDone {
            code,
            stderr: stderr.to_vec(),
            truncated,
        })
    }

    // ------------------------------------------------------------ run

    #[test]
    fn run_sends_git_run_and_maps_data_and_git_done_to_the_output() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let ex = exec.clone();
        let h = thread::spawn(move || {
            ex.run(
                Path::new("/srv/repo"),
                &os(&["blame", "--porcelain", "--contents", "-", "--", "a.rs"]),
                Some(b"buffer text"),
                &Limits::new(Duration::from_millis(2500), 4096),
            )
        });
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::GitRun {
                cwd: b"/srv/repo".to_vec(),
                args: ["blame", "--porcelain", "--contents", "-", "--", "a.rs"]
                    .map(|a| a.as_bytes().to_vec())
                    .to_vec(),
                stdin: Some(b"buffer text".to_vec()),
                timeout_ms: 2500,
                max_output: 4096,
            }
        );
        f.send(ServerMsg::Data {
            stream: id,
            data: b"line one\n".to_vec(),
        });
        f.send(ServerMsg::Data {
            stream: id,
            data: b"line two\n".to_vec(),
        });
        f.res(id, git_done(1, b"warning: x\n", false));
        let out = h.join().unwrap().unwrap();
        assert_eq!(out.code, 1, "a non-zero exit is an answer, not an error");
        assert_eq!(out.stdout, b"line one\nline two\n");
        assert_eq!(out.stderr, "warning: x");
    }

    #[test]
    fn truncated_git_done_without_data_is_too_large() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let h = run_bg(&exec, &["ls-files", "-z"], Limits::new(T, 777));
        let (id, _) = f.req();
        f.res(id, git_done(-1, b"", true));
        match h.join().unwrap() {
            Err(GitError::TooLarge { cmd, limit }) => {
                assert_eq!(cmd, "ls-files");
                assert_eq!(limit, 777);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn helper_errors_map_to_vr_git_errors() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        type Want = fn(&GitError) -> bool;
        let cases: Vec<(RpcError, Want)> = vec![
            (RpcError::NoGit, |e| matches!(e, GitError::GitNotFound)),
            (
                RpcError::Timeout,
                |e| matches!(e, GitError::Timeout(c) if c == "symbolic-ref"),
            ),
            (RpcError::GitRefused, |e| matches!(e, GitError::Refused(_))),
            (
                RpcError::OutsideRoot {
                    target: b"/repo".to_vec(),
                },
                |e| matches!(e, GitError::Io(_)),
            ),
            (RpcError::NotFound, |e| matches!(e, GitError::Io(_))),
        ];
        for (err, want) in cases {
            let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], lim());
            let (id, _) = f.req();
            f.res(id, Err(err.clone()));
            let got = h.join().unwrap().unwrap_err();
            assert!(want(&got), "{err:?} -> {got:?}");
        }
    }

    #[test]
    fn no_git_on_the_server_is_git_not_found_and_probes_still_answer() {
        // AC-R12: "no git" must reach vr-ide as the one error its notice keys on.
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], lim());
        let (id, _) = f.req();
        f.res(id, Err(RpcError::NoGit));
        assert!(matches!(h.join().unwrap(), Err(GitError::GitNotFound)));
        let ex = exec.clone();
        let p = thread::spawn(move || ex.probe(&[Path::new("/repo/.git/HEAD")]));
        let (id, _) = f.req();
        f.res(id, Err(RpcError::NoGit));
        assert_eq!(p.join().unwrap(), Ok(vec![None]));
    }

    #[test]
    fn an_argument_vector_vr_git_never_issues_is_refused_before_sending() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let got = exec.run(Path::new("/repo"), &os(&["push", "origin"]), None, &lim());
        assert!(matches!(got, Err(GitError::Refused(_))), "{got:?}");
        // Nothing went out for it: the next frame the server sees is the probe below.
        let ex = exec.clone();
        let p = thread::spawn(move || ex.probe(&[Path::new("/repo")]));
        let (id, req) = f.req();
        assert!(matches!(req, Request::GitProbe { .. }), "{req:?}");
        f.res(id, Ok(Response::Probes(vec![None])));
        assert_eq!(p.join().unwrap(), Ok(vec![None]));
    }

    #[test]
    fn a_link_that_is_down_is_an_error_not_a_hang() {
        let (r, f) = connect();
        let exec = r.git_exec();
        drop(f);
        let started = Instant::now();
        let got = exec.run(
            Path::new("/repo"),
            &os(&["symbolic-ref", "-q", "HEAD"]),
            None,
            &lim(),
        );
        assert!(matches!(got, Err(GitError::Io(_))), "{got:?}");
        // A hang would last the run deadline: `lim().timeout` plus the 5 s grace.
        assert!(started.elapsed() < lim().timeout, "{:?}", started.elapsed());
        // A lookup the link cannot make is an error, never a missing path.
        let probed = exec.probe(&[Path::new("/repo")]);
        assert!(matches!(probed, Err(GitError::Io(_))), "{probed:?}");
        let canon = exec.canonicalize(Path::new("/repo"));
        assert!(matches!(canon, Err(GitError::Io(_))), "{canon:?}");
    }

    // ------------------------------------------------------------ cancel and shutdown

    #[test]
    fn the_cancel_flag_cancels_the_running_git_within_a_second() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let flag = Arc::new(AtomicBool::new(false));
        let l = Limits {
            cancel: Some(flag.clone()),
            ..lim()
        };
        let h = run_bg(
            &exec,
            &["blame", "--porcelain", "--contents", "-", "--", "a.rs"],
            l,
        );
        let (id, _) = f.req();
        let set = Instant::now();
        flag.store(true, Ordering::Release);
        match f.recv() {
            Some(ClientMsg::Cancel { stream }) => assert_eq!(stream, id),
            other => panic!("{other:?}"),
        }
        assert!(
            set.elapsed() < Duration::from_secs(5),
            "{:?}",
            set.elapsed()
        );
        f.res(id, Err(RpcError::Cancelled));
        assert!(matches!(h.join().unwrap(), Err(GitError::Superseded)));
    }

    #[test]
    fn shutdown_cancels_what_runs_and_refuses_later_calls_without_sending() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], lim());
        let (id, _) = f.req();
        exec.shutdown();
        match f.recv() {
            Some(ClientMsg::Cancel { stream }) => assert_eq!(stream, id),
            other => panic!("{other:?}"),
        }
        f.res(id, Err(RpcError::Cancelled));
        assert!(matches!(h.join().unwrap(), Err(GitError::ShutDown)));
        let later = exec.run(
            Path::new("/repo"),
            &os(&["symbolic-ref", "-q", "HEAD"]),
            None,
            &lim(),
        );
        assert!(matches!(later, Err(GitError::ShutDown)), "{later:?}");
        assert_eq!(exec.probe(&[Path::new("/repo")]), Err(GitError::ShutDown));
        assert_eq!(
            exec.canonicalize(Path::new("/repo")),
            Err(GitError::ShutDown)
        );
        // D57: each git_exec() is its own handle; another one still works.
        let other = r.git_exec();
        let o = run_bg(&other, &["symbolic-ref", "-q", "HEAD"], lim());
        let (id2, _) = f.req();
        f.res(id2, git_done(0, b"", false));
        assert_eq!(o.join().unwrap().unwrap().code, 0);
    }

    #[test]
    fn helper_stderr_is_sanitized_line_by_line() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], lim());
        let (id, _) = f.req();
        f.res(
            id,
            git_done(128, b"fatal: \x1b[31mbad\x1b[0m\nhint: two\n", false),
        );
        let out = h.join().unwrap().unwrap();
        assert!(!out.stderr.contains('\u{1b}'), "{:?}", out.stderr);
        assert_eq!(out.stderr, "fatal: ^[[31mbad^[[0m\nhint: two");
    }

    #[test]
    fn a_silent_server_does_not_hold_a_cancelled_run() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let flag = Arc::new(AtomicBool::new(false));
        let l = Limits {
            cancel: Some(flag.clone()),
            ..lim()
        };
        let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], l);
        let (id, _) = f.req();
        let set = Instant::now();
        flag.store(true, Ordering::Release);
        match f.recv() {
            Some(ClientMsg::Cancel { stream }) => assert_eq!(stream, id),
            other => panic!("{other:?}"),
        }
        // The server never answers the Cancel.
        assert!(matches!(h.join().unwrap(), Err(GitError::Superseded)));
        assert!(
            set.elapsed() < Duration::from_secs(8),
            "{:?}",
            set.elapsed()
        );
    }

    #[test]
    fn a_silent_server_does_not_hold_a_run_past_shutdown() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let h = run_bg(&exec, &["symbolic-ref", "-q", "HEAD"], lim());
        let (id, _) = f.req();
        let set = Instant::now();
        exec.shutdown();
        match f.recv() {
            Some(ClientMsg::Cancel { stream }) => assert_eq!(stream, id),
            other => panic!("{other:?}"),
        }
        assert!(matches!(h.join().unwrap(), Err(GitError::ShutDown)));
        assert!(
            set.elapsed() < Duration::from_secs(8),
            "{:?}",
            set.elapsed()
        );
    }

    // ------------------------------------------------------------ probe and canonicalize

    #[test]
    fn probe_maps_answers_in_order_and_skips_paths_it_cannot_send() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let ex = exec.clone();
        let p = thread::spawn(move || {
            ex.probe(&[
                Path::new("/repo/.git/HEAD"),
                Path::new("relative/path"),
                Path::new("/repo/.git/index"),
            ])
        });
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::GitProbe {
                paths: vec![b"/repo/.git/HEAD".to_vec(), b"/repo/.git/index".to_vec()]
            }
        );
        f.res(
            id,
            Ok(Response::Probes(vec![
                Some(WireProbe {
                    is_dir: false,
                    len: 21,
                    mtime_ns: 1_700_000_000_000_000_001,
                    head: Some("ref: refs/heads/main\n".into()),
                }),
                None,
            ])),
        );
        let got = p.join().unwrap().expect("the probe answered");
        assert_eq!(got.len(), 3);
        let head = got[0].as_ref().unwrap();
        assert_eq!(head.head.as_deref(), Some("ref: refs/heads/main\n"));
        assert_eq!(
            (head.len, head.mtime_ns, head.ino),
            (21, 1_700_000_000_000_000_001, 0)
        );
        assert_eq!(
            got[1], None,
            "a relative path is never sent and reads as missing"
        );
        assert_eq!(got[2], None);
    }

    #[test]
    fn more_paths_than_one_probe_takes_go_in_several_requests() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let paths: Vec<PathBuf> = (0..300).map(|i| PathBuf::from(format!("/r/{i}"))).collect();
        let ex = exec.clone();
        let ps = paths.clone();
        let p = thread::spawn(move || {
            let refs: Vec<&Path> = ps.iter().map(PathBuf::as_path).collect();
            ex.probe(&refs)
        });
        let mut seen = 0;
        while seen < 300 {
            let (id, req) = f.req();
            let Request::GitProbe { paths } = req else {
                panic!("{req:?}")
            };
            assert!(paths.len() <= vr_proto::limits::GIT_PROBE_MAX);
            seen += paths.len();
            let answers = paths
                .iter()
                .map(|_| {
                    Some(WireProbe {
                        is_dir: true,
                        len: 0,
                        mtime_ns: 0,
                        head: None,
                    })
                })
                .collect();
            f.res(id, Ok(Response::Probes(answers)));
        }
        let got = p.join().unwrap().expect("the probes answered");
        assert_eq!(got.len(), 300);
        assert!(got.iter().all(|g| g.as_ref().is_some_and(|g| g.is_dir)));
    }

    #[test]
    fn canonicalize_asks_the_server_once_and_closes_what_it_opened() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let ex = exec.clone();
        let c = thread::spawn(move || {
            let a = ex.canonicalize(Path::new("/home/alice/link/repo"));
            let b = ex.canonicalize(Path::new("/home/alice/link/repo"));
            (a, b)
        });
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::OpenRoot {
                path: b"/home/alice/link/repo".to_vec()
            }
        );
        f.res(
            id,
            Ok(Response::Root {
                root: 41,
                real: b"/data/repo".to_vec(),
                dev: 1,
                ino: 2,
            }),
        );
        let (id, req) = f.req();
        assert_eq!(req, Request::CloseRoot { root: 41 });
        f.res(id, Ok(Response::Ok));
        let (a, b) = c.join().unwrap();
        assert_eq!(a, Ok(Some(PathBuf::from("/data/repo"))));
        assert_eq!(b, a, "the second lookup comes from the cache (D57)");
    }

    #[test]
    fn canonicalize_of_a_missing_path_is_none() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let ex = exec.clone();
        let c = thread::spawn(move || ex.canonicalize(Path::new("/gone")));
        let (id, _) = f.req();
        f.res(id, Err(RpcError::NotFound));
        assert_eq!(c.join().unwrap(), Ok(None));
    }

    /// The helper's answers that a folder cannot be resolved are `Ok(None)`, as a
    /// local `canonicalize` failing; a call that could not be made is an error, never `None`,
    /// and nothing is cached or closed for it.
    #[test]
    fn canonicalize_maps_a_failed_call_to_an_error_and_a_missing_path_to_none() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let answers = [
            RpcError::NotFound,
            RpcError::NotDir,
            RpcError::Denied,
            RpcError::BadPath,
            RpcError::OutsideRoot {
                target: b"/elsewhere".to_vec(),
            },
            RpcError::Io {
                kind: 40,
                msg: "FilesystemLoop".into(),
            },
        ];
        for err in answers {
            let ex = exec.clone();
            let c = thread::spawn(move || ex.canonicalize(Path::new("/repo")));
            let (id, _) = f.req();
            f.res(id, Err(err.clone()));
            assert_eq!(c.join().unwrap(), Ok(None), "{err:?}");
        }
        type Want = fn(&GitError) -> bool;
        let failures: [(RpcError, Want); 4] = [
            (
                RpcError::Timeout,
                |e| matches!(e, GitError::Timeout(w) if w == "canonicalize"),
            ),
            (RpcError::Busy("roots".into()), |e| {
                matches!(e, GitError::Io(_))
            }),
            (RpcError::Cancelled, |e| matches!(e, GitError::Io(_))),
            (RpcError::Unsupported, |e| matches!(e, GitError::Io(_))),
        ];
        for (err, want) in failures {
            let ex = exec.clone();
            let c = thread::spawn(move || ex.canonicalize(Path::new("/repo")));
            let (id, _) = f.req();
            f.res(id, Err(err.clone()));
            let got = c.join().unwrap();
            assert!(got.as_ref().is_err_and(want), "{err:?} -> {got:?}");
        }
        // Nothing was cached: the next lookup asks the helper again (and nothing was closed:
        // the next frame is this `OpenRoot`).
        let ex = exec.clone();
        let c = thread::spawn(move || ex.canonicalize(Path::new("/repo")));
        let (id, req) = f.req();
        assert!(matches!(req, Request::OpenRoot { .. }), "{req:?}");
        f.res(
            id,
            Ok(Response::Root {
                root: 7,
                real: b"/repo".to_vec(),
                dev: 1,
                ino: 2,
            }),
        );
        let (id, req) = f.req();
        assert_eq!(req, Request::CloseRoot { root: 7 });
        f.res(id, Ok(Response::Ok));
        assert_eq!(c.join().unwrap(), Ok(Some(PathBuf::from("/repo"))));
    }

    /// A server file system error on the folder that may pass (EIO, out of descriptors or
    /// memory, an unknown error) is a call to make again, not "cannot be resolved"; a link
    /// loop or a name too long is an answer. Nothing failed is cached.
    #[test]
    fn canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        let io = |kind: u8| RpcError::Io {
            kind,
            msg: "Other".into(),
        };
        // EIO, ENFILE, EMFILE, ENOMEM, EAGAIN, ESTALE, no errno
        for kind in [5, 23, 24, 12, 11, 116, 0] {
            let ex = exec.clone();
            let c = thread::spawn(move || ex.canonicalize(Path::new("/repo")));
            let (id, req) = f.req();
            assert!(matches!(req, Request::OpenRoot { .. }), "{req:?}");
            f.res(id, Err(io(kind)));
            let got = c.join().unwrap();
            assert!(matches!(got, Err(GitError::Io(_))), "{kind} -> {got:?}");
        }
        // ELOOP, ENAMETOOLONG
        for kind in [40, 36] {
            let ex = exec.clone();
            let c = thread::spawn(move || ex.canonicalize(Path::new("/repo")));
            let (id, _) = f.req();
            f.res(id, Err(io(kind)));
            assert_eq!(c.join().unwrap(), Ok(None), "{kind}");
        }
    }

    /// A probe call that could not be made is an error, never "every path missing";
    /// no git on the server is an answer (missing).
    #[test]
    fn probe_maps_a_failed_call_to_an_error() {
        let (r, mut f) = connect();
        let exec = r.git_exec();
        type Want = fn(&GitError) -> bool;
        let failures: [(Result<Response, RpcError>, Want); 3] = [
            (
                Err(RpcError::Timeout),
                |e| matches!(e, GitError::Timeout(w) if w == "probe"),
            ),
            (Err(RpcError::Busy("probes".into())), |e| {
                matches!(e, GitError::Io(_))
            }),
            (Ok(Response::Ok), |e| matches!(e, GitError::Io(_))),
        ];
        for (res, want) in failures {
            let ex = exec.clone();
            let p = thread::spawn(move || ex.probe(&[Path::new("/repo")]));
            let (id, _) = f.req();
            f.res(id, res.clone());
            let got = p.join().unwrap();
            assert!(got.as_ref().is_err_and(want), "{res:?} -> {got:?}");
        }
    }

    // ------------------------------------------------------------ in-process server (testkit)

    fn git_available() -> bool {
        std::env::var_os("PATH").is_some_and(|p| {
            std::env::split_paths(&p).any(|d| d.is_absolute() && d.join("git").is_file())
        })
    }

    #[test]
    fn testkit_canonicalize_and_probe_answer_from_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let real = work.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        std::os::unix::fs::symlink(&real, work.path().join("link")).unwrap();
        std::fs::write(real.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let (r, server) = vr_remote::testkit::remote(dir.path());
        let exec = r.git_exec();
        assert_eq!(
            exec.canonicalize(&work.path().join("link").join("sub")),
            Ok(Some(real.join("sub")))
        );
        assert_eq!(exec.canonicalize(&work.path().join("missing")), Ok(None));
        if git_available() {
            let got = exec
                .probe(&[&real.join("HEAD"), &real.join("nope")])
                .expect("the probe answered");
            assert_eq!(
                got[0].as_ref().unwrap().head.as_deref(),
                Some("ref: refs/heads/main\n")
            );
            assert_eq!(got[1], None);
        }
        drop(r);
        server.end();
    }

    #[test]
    fn testkit_repo_state_comes_from_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@e")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@e")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "trunk"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-q", "-m", "c1"]);
        let (r, server) = vr_remote::testkit::remote(dir.path());
        r.call(
            Request::OpenRoot {
                path: repo.as_os_str().as_encoded_bytes().to_vec(),
            },
            T,
        )
        .unwrap();
        let opts = vr_git::Options {
            exec: Some(r.git_exec()),
            ..vr_git::Options::default()
        };
        let found = vr_git::Repo::discover_with(&repo, opts).unwrap().unwrap();
        assert_eq!(found.workdir(), repo);
        drop(r);
        server.end();
    }

    #[test]
    fn testkit_status_runs_on_the_server_and_truncates_at_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@e")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@e")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "trunk"]);
        std::fs::write(repo.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "a.txt", ".gitignore"]);
        git(&["commit", "-q", "-m", "c1"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        std::fs::create_dir_all(repo.join("src dir")).unwrap();
        std::fs::write(repo.join("src dir/new file.rs"), "n\n").unwrap();
        std::fs::create_dir_all(repo.join("build")).unwrap();
        std::fs::write(repo.join("build/out"), "o\n").unwrap();
        let (r, server) = vr_remote::testkit::remote(dir.path());
        r.call(
            Request::OpenRoot {
                path: repo.as_os_str().as_encoded_bytes().to_vec(),
            },
            T,
        )
        .unwrap();
        let opts = |max_output| vr_git::Options {
            exec: Some(r.git_exec()),
            max_output,
            ..vr_git::Options::default()
        };
        let found = vr_git::Repo::discover_with(&repo, opts(64 << 20))
            .unwrap()
            .unwrap();
        let s = found.status().unwrap();
        assert!(!s.truncated());
        let of = |p: &str| s.get(Path::new(p)).cloned();
        assert_eq!(of("a.txt"), Some(vr_git::FileStatus::Modified));
        assert_eq!(
            of("src dir/new file.rs"),
            Some(vr_git::FileStatus::Untracked)
        );
        assert_eq!(of("build/out"), Some(vr_git::FileStatus::Ignored));
        assert!(s.folder_changed(Path::new("src dir")));
        assert!(!s.folder_changed(Path::new("build")));
        // The server's output cap reads as a truncated status, not an error (the cap still
        // fits discovery's answer).
        for i in 0..100 {
            std::fs::write(repo.join(format!("untracked-file-{i:03}.txt")), "u\n").unwrap();
        }
        let small = vr_git::Repo::discover_with(&repo, opts(1024))
            .unwrap()
            .unwrap();
        let s = small.status().unwrap();
        assert!(s.truncated() && s.entries().is_empty());
        drop(r);
        server.end();
    }
}
