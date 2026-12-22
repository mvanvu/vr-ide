//! RemoteFs (R17): the vr-fs conformance suite on the in-process helper, plus the remote-only
//! rules (tokens, save id, frame count, caps, consent for links out of the root, own-save
//! suppression, listing budget) against a scripted fake helper and the testkit.

mod fs_conformance {
    use std::fs;
    use std::io::{self, Read};
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::{Duration, Instant};

    use sha2::{Digest, Sha256};
    use vr_core::{DocError, Document, FsEvent, motion};
    use vr_fs::conformance::Fixture;
    use vr_fs::ops::FsOpError;
    use vr_fs::place::{SaveHow, WatchSet, WorkspaceFs};
    use vr_proto::PROTO;
    use vr_proto::limits::{MAX_DATA, MAX_FILE};
    use vr_proto::marker::{self, START_LINE_LEN};
    use vr_proto::msg::{
        ClientMsg, DirEntry, EntryKind, Event, Expect, FileStat, FsWire, Request, Response,
        RpcError, ServerMsg, Stamp, Token, WatchItem, WatchMode,
    };
    use vr_remote::fs::{FsFailure, RemoteFs, Resent, doc_failure, failure};
    use vr_remote::remote::Remote;
    use vr_remote::session::SessionOptions;
    use vr_remote::testkit;
    use vr_remote::transport::{self, PipePeer};

    // ------------------------------------------------------------ conformance on the testkit

    /// The workspace folder as the helper names it. It does not exist on this machine: the
    /// helper serves it beneath its `fs_prefix`, so a pass proves nothing was read locally.
    const HOST_ROOT: &str = "/srv/vr-conformance";

    fn with_remote(case: fn(&Fixture)) {
        let tmp = tempfile::tempdir().unwrap();
        let server_dir = tmp.path().join("server");
        let prefix = tmp.path().join("host");
        fs::create_dir_all(&server_dir).unwrap();
        let disk = prefix.join(HOST_ROOT.trim_start_matches('/'));
        fs::create_dir_all(&disk).unwrap();
        let (remote, _handle) = testkit::remote_at(&server_dir, &prefix);
        let place = RemoteFs::new(remote);
        let root = place.open_root(Path::new(HOST_ROOT)).unwrap();
        assert_eq!(root, Path::new(HOST_ROOT));
        assert!(!root.exists(), "the host folder must not exist locally");
        let fx = Fixture {
            fs: &place,
            root,
            disk,
        };
        case(&fx);
    }

    vr_fs::conformance_tests!(@cases with_remote;
        open_doc_decodes_bom_and_line_endings,
        open_doc_refuses_binary_and_missing_files,
        open_doc_keeps_non_utf8_read_only,
        read_media_gives_the_bytes_and_their_version,
        read_media_holds_to_its_limit,
        read_media_refuses_what_is_not_a_file,
        save_checked_writes_the_new_bytes,
        save_checked_keeps_the_file_mode,
        save_checked_refuses_a_change_made_elsewhere,
        overwrite_seen_replaces_only_the_version_shown,
        save_as_writes_another_file_and_moves_the_document,
        save_as_seen_refuses_a_target_changed_after_it_was_shown,
        reload_and_check_follow_the_disk,
        children_lists_folders_first_and_honours_hidden_and_ignored,
        children_shows_links_without_following_them,
        children_refuses_paths_outside_the_folder,
        is_dir_tells_folders_from_files,
        create_makes_parents_and_never_replaces,
        rename_never_replaces,
        copy_copies_files_and_trees_and_never_replaces,
        copy_keeps_a_link_a_link,
        move_to_moves_into_a_folder,
        delete_reports_each_path,
    );

    // Watch cases over the real helper; the fake-helper tests below add the client-only rules.
    #[test]
    fn watch_dir_reports_an_entry_made_elsewhere() {
        with_remote(vr_fs::conformance::watch_dir_reports_an_entry_made_elsewhere)
    }

    #[test]
    fn watch_reports_a_file_changed_elsewhere() {
        with_remote(vr_fs::conformance::watch_reports_a_file_changed_elsewhere)
    }

    #[test]
    fn own_save_is_not_reported() {
        with_remote(vr_fs::conformance::own_save_is_not_reported)
    }

    #[test]
    fn watch_dirs_and_unwatch_follow_the_set() {
        with_remote(vr_fs::conformance::watch_dirs_and_unwatch_follow_the_set)
    }

    // ------------------------------------------------------------ testkit: remote-only rules

    struct Host {
        _tmp: tempfile::TempDir,
        prefix: PathBuf,
        place: RemoteFs,
        handle: testkit::ServerHandle,
        root: PathBuf,
    }

    impl Host {
        /// A helper whose `fs_prefix` holds `root` (an absolute path name).
        fn serving(root: &Path, base: Duration) -> Host {
            let tmp = tempfile::tempdir().unwrap();
            let server_dir = tmp.path().join("server");
            let prefix = tmp.path().join("host");
            fs::create_dir_all(&server_dir).unwrap();
            fs::create_dir_all(prefix.join(root.strip_prefix("/").unwrap())).unwrap();
            let (remote, handle) = testkit::remote_at(&server_dir, &prefix);
            let place = RemoteFs::with_deadline(remote, base);
            let got = place.open_root(root).unwrap();
            Host {
                _tmp: tmp,
                prefix,
                place,
                handle,
                root: got,
            }
        }

        fn new() -> Host {
            Host::serving(Path::new("/srv/ws"), Duration::from_secs(10))
        }

        fn disk(&self, rel: &str) -> PathBuf {
            let r = self.root.strip_prefix("/").unwrap();
            if rel.is_empty() {
                self.prefix.join(r)
            } else {
                self.prefix.join(r).join(rel)
            }
        }

        fn at(&self, rel: &str) -> PathBuf {
            self.root.join(rel)
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            let p = self.disk(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        }
    }

    fn type_at_end(doc: &mut Document, s: &str) {
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text(s);
    }

    #[test]
    fn same_path_as_a_local_file_is_read_and_written_on_the_host_only() {
        // A real local folder whose path the helper serves beneath its prefix with other bytes.
        let local = tempfile::tempdir().unwrap();
        let ws = local.path().join("ws");
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join("a.txt"), "local\n").unwrap();
        let h = Host::serving(&ws, Duration::from_secs(10));
        assert_eq!(h.root, ws);
        h.write("a.txt", b"remote\n");
        h.write("only-on-host.txt", b"x");
        let mut doc = h.place.open_doc(&ws.join("a.txt"), 1 << 20, false).unwrap();
        assert_eq!(doc.buffer.text().to_string(), "remote\n");
        type_at_end(&mut doc, "saved\n");
        h.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(fs::read(h.disk("a.txt")).unwrap(), b"remote\nsaved\n");
        assert_eq!(
            fs::read(ws.join("a.txt")).unwrap(),
            b"local\n",
            "local twin untouched"
        );
        let names = list_names(&h.place, &ws, &ws);
        assert_eq!(names, ["a.txt", "only-on-host.txt"]);
        h.place.create_file(&ws.join("new.txt")).unwrap();
        assert!(h.disk("new.txt").exists() && !ws.join("new.txt").exists());
    }

    fn list_names(place: &RemoteFs, root: &Path, dir: &Path) -> Vec<String> {
        let until = Instant::now() + T;
        loop {
            match place.children(root, dir, true, true) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                    thread::park_timeout(Duration::from_millis(20));
                }
                r => return r.unwrap().iter().map(|n| n.name()).collect(),
            }
        }
    }

    #[test]
    fn open_root_keeps_dev_ino_and_browse_lists_the_host_folder() {
        let h = Host::new();
        h.write("f.txt", b"x");
        let roots = h.place.roots();
        assert_eq!(roots.len(), 1);
        let meta = fs::metadata(h.disk("")).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!((roots[0].dev, roots[0].ino), (meta.dev(), meta.ino()));
        // The same folder again is the same root.
        assert_eq!(h.place.open_root(Path::new("/srv/ws")).unwrap(), h.root);
        assert_eq!(h.place.roots().len(), 1);
        let mut got = h.place.browse(Path::new("/srv"), false).unwrap();
        got.sort();
        assert_eq!(got, [("ws".into(), true)]);
        let mut got = h.place.remote().browse(&h.root, false).unwrap();
        got.sort();
        assert_eq!(got, [("f.txt".into(), false)]);
        assert!(h.place.browse(Path::new("/srv/missing"), false).is_err());
        h.place.close_root(&h.root);
        assert!(h.place.roots().is_empty());
        let r = h.place.open_doc(&h.at("f.txt"), 1 << 20, false);
        assert!(
            matches!(
                doc_failure(r.as_ref().unwrap_err()),
                Some(FsFailure::NotInRoot { .. })
            ),
            "{r:?}"
        );
    }

    #[test]
    fn link_out_of_the_root_reads_after_consent_once_and_never_writes() {
        let h = Host::new();
        let secret = h.disk("").parent().unwrap().join("outside/secret");
        fs::create_dir_all(secret.parent().unwrap()).unwrap();
        fs::write(&secret, "s\n").unwrap();
        symlink("../outside/secret", h.disk("k")).unwrap();
        symlink("../outside", h.disk("d")).unwrap();

        let r = h.place.open_doc(&h.at("k"), 1 << 20, false);
        let e = r.as_ref().unwrap_err();
        match doc_failure(e) {
            Some(FsFailure::OutsideRoot { path, target }) => {
                assert_eq!(path, &h.at("k"));
                assert!(!target.is_empty(), "the link text comes for the prompt");
            }
            other => panic!("expected OutsideRoot, got {other:?}"),
        }
        assert!(!format!("{e:?}").contains("outside/secret"), "{e:?}");
        assert!(!h.place.is_outside_allowed(&h.at("k")));

        // The user said yes for `k`: it reads, and later reads of `k` do not ask again.
        let doc = h.place.open_doc(&h.at("k"), 1 << 20, true).unwrap();
        assert_eq!(doc.buffer.text().to_string(), "s\n");
        assert!(h.place.is_outside_allowed(&h.at("k")));
        let mut doc = h.place.open_doc(&h.at("k"), 1 << 20, false).unwrap();
        h.place.reload_doc(&mut doc).unwrap();

        // Writes through it stay refused by the helper; the target is unchanged.
        type_at_end(&mut doc, "typed\n");
        let r = h.place.save_doc(&mut doc, SaveHow::Checked);
        assert!(r.is_err(), "{r:?}");
        assert_eq!(fs::read(&secret).unwrap(), b"s\n");
        let r = h.place.create_file(&h.at("d/new.txt"));
        assert!(matches!(r, Err(FsOpError::OutsideRoot(_))), "{r:?}");
        assert!(!secret.with_file_name("new.txt").exists());
        // Consent is per link path.
        assert!(!h.place.is_outside_allowed(&h.at("d")));
    }

    #[test]
    fn read_media_through_a_link_out_needs_the_yes() {
        let h = Host::new();
        let picture = h.disk("").parent().unwrap().join("outside/p.png");
        fs::create_dir_all(picture.parent().unwrap()).unwrap();
        fs::write(&picture, b"\x89PNG").unwrap();
        symlink("../outside/p.png", h.disk("k.png")).unwrap();
        let k = h.at("k.png");

        let e = h.place.read_media(&k, 1 << 20, false).unwrap_err();
        assert!(
            matches!(doc_failure(&e), Some(FsFailure::OutsideRoot { path, .. }) if *path == k),
            "{e:?}"
        );
        assert!(!format!("{e:?}").contains("outside/p.png"), "{e:?}");
        assert!(!h.place.is_outside_allowed(&k));

        let (bytes, first) = h.place.read_media(&k, 1 << 20, true).unwrap();
        assert_eq!(bytes, b"\x89PNG");
        // Asked once per link path, as for a document: a reload does not ask again.
        let (_, again) = h.place.read_media(&k, 1 << 20, false).unwrap();
        assert_eq!(again, first);
        assert!(!h.place.is_outside_allowed(&h.at("other.png")));
    }

    #[test]
    fn read_media_asks_for_at_most_the_server_limit() {
        let (place, mut f) = fake();
        for (max, asked) in [(8 << 20, 8 << 20), (u64::MAX, MAX_FILE)] {
            let pl = place.clone();
            let t = thread::spawn(move || pl.read_media(Path::new("/w/a.png"), max, false));
            let (req, _) = f.serve_read(b"\x89PNG", false);
            assert_eq!(
                req,
                Request::Read {
                    root: 0,
                    rel: b"a.png".to_vec(),
                    allow_outside: false,
                    max: asked,
                }
            );
            assert_eq!(t.join().unwrap().unwrap().0, b"\x89PNG");
        }
    }

    #[test]
    fn files_over_the_cap_and_fifos_are_refused_fast() {
        let h = Host::new();
        let big = fs::File::create(h.disk("big.bin")).unwrap();
        big.set_len(MAX_FILE + 1).unwrap();
        let started = Instant::now();
        let r = h.place.open_doc(&h.at("big.bin"), 1 << 20, false);
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::FileTooLarge),
            "{r:?}"
        );
        rustix::fs::mknodat(
            rustix::fs::CWD,
            h.disk("fifo"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let r = h.place.open_doc(&h.at("fifo"), 1 << 20, false);
        assert!(r.is_err(), "{r:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );

        // A document over the cap is refused before anything is sent.
        h.write("small.txt", b"x\n");
        let mut doc = h
            .place
            .open_doc(&h.at("small.txt"), 1 << 20, false)
            .unwrap();
        type_at_end(&mut doc, &"y".repeat(MAX_FILE as usize));
        let r = h.place.save_doc(&mut doc, SaveHow::Checked);
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::FileTooLarge),
            "{r:?}"
        );
        assert_eq!(fs::read(h.disk("small.txt")).unwrap(), b"x\n");
    }

    #[test]
    fn save_whose_answer_is_lost_is_resent_with_the_same_id() {
        // Short enough for the cut save to time out soon, long enough for a loaded machine.
        let h = Host::serving(Path::new("/srv/ws"), Duration::from_secs(2));
        h.write("a.txt", b"one\n");
        let mut doc = h.place.open_doc(&h.at("a.txt"), 1 << 20, false).unwrap();
        type_at_end(&mut doc, "two\n");
        h.handle.cut();
        let r = h.place.save_doc(&mut doc, SaveHow::Checked);
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{r:?}"
        );
        assert!(doc.is_modified(), "not marked saved without an answer");
        assert_eq!(h.place.lost_saves(), 1);
        h.handle.heal();
        // The helper may still be running the first save (`Busy` for that save id): the save
        // stays in the list until an answer comes.
        let until = Instant::now() + T;
        let resent = loop {
            let resent = h.place.resend_lost_saves();
            assert_eq!(resent.len(), 1);
            assert_eq!(resent[0].0, h.at("a.txt"));
            match &resent[0].1 {
                Err(DocError::Io(e))
                    if e.kind() == io::ErrorKind::ResourceBusy && Instant::now() < until =>
                {
                    assert_eq!(h.place.lost_saves(), 1, "kept while busy");
                    thread::sleep(Duration::from_millis(50));
                }
                _ => break resent,
            }
        };
        assert!(resent[0].1.is_ok(), "{resent:?}");
        assert_eq!(h.place.lost_saves(), 0);
        assert_eq!(fs::read(h.disk("a.txt")).unwrap(), b"one\ntwo\n");
        // The token was refreshed: the next save expects the version now on the host.
        let mut doc = h.place.open_doc(&h.at("a.txt"), 1 << 20, false).unwrap();
        type_at_end(&mut doc, "three\n");
        h.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(fs::read(h.disk("a.txt")).unwrap(), b"one\ntwo\nthree\n");
    }

    #[test]
    fn touched_file_with_the_same_bytes_still_saves_and_checks_in_sync() {
        let h = Host::new();
        h.write("a.txt", b"one\n");
        let mut doc = h.place.open_doc(&h.at("a.txt"), 1 << 20, false).unwrap();
        // Rewritten with the same bytes: a new stamp, the same content.
        thread::sleep(Duration::from_millis(20));
        h.write("a.txt", b"one\n");
        assert_eq!(h.place.check_doc(&mut doc), vr_core::DiskState::InSync);
        // Rewritten again after the check: a stale stamp over the same bytes still saves.
        thread::sleep(Duration::from_millis(20));
        h.write("a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        h.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(fs::read(h.disk("a.txt")).unwrap(), b"one\ntwo\n");
        // Deleted meanwhile: saving recreates it, as locally.
        fs::remove_file(h.disk("a.txt")).unwrap();
        type_at_end(&mut doc, "three\n");
        h.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(fs::read(h.disk("a.txt")).unwrap(), b"one\ntwo\nthree\n");
    }

    // ------------------------------------------------------------ scripted fake helper

    const SERVER: &str = "vr-server 0.1.0-test";
    const T: Duration = Duration::from_secs(30);

    struct Fake {
        r: UnixStream,
        w: UnixStream,
    }

    impl Fake {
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

        fn data(&mut self, stream: u32, data: &[u8]) {
            self.send(ServerMsg::Data {
                stream,
                data: data.to_vec(),
            });
            self.send(ServerMsg::End { stream });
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

        /// Answers a `Read` with `bytes` and their token.
        fn serve_read(&mut self, bytes: &[u8], outside: bool) -> (Request, Token) {
            let (id, req) = self.req();
            assert!(matches!(req, Request::Read { .. }), "{req:?}");
            let t = token_of(bytes, 1);
            self.data(id, bytes);
            self.res(id, Ok(Response::ReadDone { token: t, outside }));
            (req, t)
        }
    }

    fn token_of(bytes: &[u8], ino: u64) -> Token {
        Token {
            stamp: stamp(ino, bytes.len() as u64),
            sha256: Sha256::digest(bytes).into(),
        }
    }

    fn stamp(ino: u64, size: u64) -> Stamp {
        Stamp {
            dev: 1,
            ino,
            size,
            mtime_ns: 1,
            ctime_ns: 1,
            mode: 0o100644,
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

    /// A place on a fake helper with the root `/w` (id 0) open.
    fn fake() -> (RemoteFs, Fake) {
        fake_with(None)
    }

    /// [`fake`] whose place has the base deadline `base` (the default without one).
    fn fake_with(base: Option<Duration>) -> (RemoteFs, Fake) {
        let mut o = SessionOptions::new(SERVER);
        o.start_timeout = T;
        o.ping_every = Duration::from_secs(3600);
        o.stall_after = Duration::from_secs(7200);
        let (t, peer): (_, PipePeer) = transport::pipe().unwrap();
        let h = thread::spawn(move || Remote::start(t, o));
        peer.reader.set_read_timeout(Some(T)).unwrap();
        let mut f = Fake {
            r: peer.reader,
            w: peer.writer,
        };
        let mut line = [0u8; START_LINE_LEN];
        f.r.read_exact(&mut line).unwrap();
        let n = marker::parse_start_line(&line).unwrap();
        std::io::Write::write_all(&mut f.w, &marker::start_marker(&n)).unwrap();
        let (id, _) = f.req();
        f.res(id, Ok(welcome()));
        let remote = h.join().unwrap().unwrap();
        let place = match base {
            Some(b) => RemoteFs::with_deadline(remote, b),
            None => RemoteFs::new(remote),
        };
        let p2 = place.clone();
        let opened = thread::spawn(move || p2.open_root(Path::new("/w")));
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::OpenRoot {
                path: b"/w".to_vec()
            }
        );
        f.res(
            id,
            Ok(Response::Root {
                root: 0,
                real: b"/w".to_vec(),
                dev: 1,
                ino: 2,
            }),
        );
        assert_eq!(opened.join().unwrap().unwrap(), Path::new("/w"));
        (place, f)
    }

    fn open_fake_doc(place: &RemoteFs, f: &mut Fake, p: &str, bytes: &[u8]) -> (Document, Token) {
        let (pl, path) = (place.clone(), PathBuf::from(p));
        let t = thread::spawn(move || pl.open_doc(&path, 1 << 20, false));
        let (_, token) = f.serve_read(bytes, false);
        (t.join().unwrap().unwrap(), token)
    }

    /// Reads one `Write` to its `End`: the request and the Data frames.
    fn take_write(f: &mut Fake) -> (u32, Request, Vec<Vec<u8>>) {
        let (id, req) = f.req();
        let mut frames = Vec::new();
        loop {
            match f.recv() {
                Some(ClientMsg::Data { stream, data }) => {
                    assert_eq!(stream, id);
                    frames.push(data);
                }
                Some(ClientMsg::End { stream }) => {
                    assert_eq!(stream, id);
                    return (id, req, frames);
                }
                other => panic!("expected Data or End, got {other:?}"),
            }
        }
    }

    #[test]
    fn save_sends_the_token_a_fresh_save_id_and_at_most_size_over_1024_plus_2_frames() {
        let (place, mut f) = fake();
        let (mut doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"x\n");
        type_at_end(&mut doc, &"0123456789abcdef".repeat(20_000)); // 320 002 bytes
        let mut ids = Vec::new();
        let mut written = token;
        for round in 0..2u64 {
            let pl = place.clone();
            let saver = thread::spawn(move || {
                let r = pl.save_doc(&mut doc, SaveHow::Checked);
                (doc, r)
            });
            let (id, req, frames) = take_write(&mut f);
            let Request::Write {
                root,
                rel,
                expect,
                save_id,
                size,
                sha256,
                new_mode,
            } = req
            else {
                panic!("expected Write, got {req:?}")
            };
            let body: Vec<u8> = frames.concat();
            assert_eq!((root, rel.as_slice(), new_mode), (0, &b"a.txt"[..], None));
            assert_eq!(size, body.len() as u64);
            assert_eq!(sha256, <[u8; 32]>::from(Sha256::digest(&body)));
            assert!(frames.iter().all(|d| d.len() <= MAX_DATA));
            assert!(
                (frames.len() as u64) < size / 1024 + 2,
                "{} frames for {size} bytes",
                frames.len() + 1
            );
            assert_eq!(expect, Expect::Token(written), "round {round}");
            written = token_of(&body, 10 + round);
            ids.push(save_id);
            f.res(id, Ok(Response::Written { token: written }));
            let (d, r) = saver.join().unwrap();
            doc = d;
            r.unwrap();
            assert!(!doc.is_modified());
            if round == 0 {
                type_at_end(&mut doc, "more\n");
            }
        }
        assert_ne!(ids[0], ids[1], "a fresh save id per save");
        assert_ne!(ids[0], [0; 16]);
    }

    #[test]
    fn save_conflict_on_touched_bytes_retries_once_with_the_new_token() {
        let (place, mut f) = fake();
        let (mut doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"x\n");
        type_at_end(&mut doc, "y\n");
        let pl = place.clone();
        let saver = thread::spawn(move || {
            let r = pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ());
            (doc, r)
        });
        let (id, req, _) = take_write(&mut f);
        assert!(matches!(&req, Request::Write { expect, .. } if *expect == Expect::Token(token)));
        let touched = token_of(b"x\n", 77);
        f.res(
            id,
            Err(RpcError::Conflict {
                current: Some(touched.stamp),
            }),
        );
        // The client hashes the file again: same bytes, a new stamp.
        let (id, req) = f.req();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        f.res(id, Ok(Response::Token(touched)));
        let (id, req, frames) = take_write(&mut f);
        assert!(
            matches!(&req, Request::Write { expect, .. } if *expect == Expect::Token(touched)),
            "{req:?}"
        );
        f.res(
            id,
            Ok(Response::Written {
                token: token_of(&frames.concat(), 78),
            }),
        );
        let (mut doc, r) = saver.join().unwrap();
        r.unwrap();
        // Changed bytes behind the save: no retry, the document is changed on disk.
        type_at_end(&mut doc, "z\n");
        let pl = place.clone();
        let saver = thread::spawn(move || {
            let r = pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ());
            (doc, r)
        });
        let (id, _, _) = take_write(&mut f);
        f.res(id, Err(RpcError::Conflict { current: None }));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        f.res(id, Ok(Response::Token(token_of(b"other\n", 79))));
        let (doc, r) = saver.join().unwrap();
        assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{r:?}");
        assert_eq!(doc.disk_state, vr_core::DiskState::ChangedOnDisk);
    }

    #[test]
    fn save_refused_at_open_stops_sending_and_reports_busy() {
        let (place, mut f) = fake();
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"x\n");
        type_at_end(&mut doc, &"z".repeat(4 * 1024 * 1024));
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Write { .. }));
        f.res(id, Err(RpcError::Busy("input budget in use".into())));
        // Like the helper, the fake keeps reading (and dropping) the refused stream's data: a
        // peer that stops reading fills the session's send queue and stalls the sender.
        let mut r = f.r.try_clone().unwrap();
        r.set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let drain = thread::spawn(move || {
            let mut frames = 0;
            loop {
                match ClientMsg::read(&mut r) {
                    Ok(Some(ClientMsg::Data { .. })) => frames += 1,
                    Ok(Some(ClientMsg::Ping(_) | ClientMsg::Cancel { .. })) => {}
                    Ok(Some(other)) => panic!("after the refusal: {other:?}"),
                    // The client never ends the upload: the drain ends once the line is quiet.
                    Ok(None) | Err(_) => return frames,
                }
            }
        });
        let r = saver.join().unwrap();
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::ResourceBusy),
            "{r:?}"
        );
        let frames = drain.join().unwrap();
        assert!(frames < 64, "all {frames} frames sent after a refusal");
        assert_eq!(place.lost_saves(), 0, "a refused save is not a lost one");
    }

    #[test]
    fn conflict_on_save_asks_and_overwrite_sends_the_version_shown() {
        let (place, mut f) = fake();
        let (mut doc, mine) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        type_at_end(&mut doc, "mine\n");
        let pl = place.clone();
        let saver = thread::spawn(move || {
            let r = pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ());
            (doc, r)
        });
        let (id, req, _) = take_write(&mut f);
        assert!(matches!(req, Request::Write { expect: Expect::Token(ref t), .. } if *t == mine));
        let theirs = token_of(b"v2 from elsewhere\n", 3);
        f.res(
            id,
            Err(RpcError::Conflict {
                current: Some(theirs.stamp),
            }),
        );
        // The place hashes the file: other bytes, so it is a real change.
        let (id, req) = f.req();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        f.res(id, Ok(Response::Token(theirs)));
        let (mut doc, r) = saver.join().unwrap();
        assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{r:?}");
        assert_eq!(doc.disk_state, vr_core::DiskState::ChangedOnDisk);
        assert!(doc.is_modified());

        // The prompt takes the version now there and overwrite expects exactly that one.
        let pl = place.clone();
        let seen = thread::spawn(move || pl.seen(Path::new("/w/a.txt")));
        let (id, _) = f.req();
        f.res(id, Ok(Response::Token(theirs)));
        let shown = seen.join().unwrap().unwrap();
        let pl = place.clone();
        let saver = thread::spawn(move || {
            pl.save_doc(&mut doc, SaveHow::OverwriteSeen(&shown))
                .map(|_| ())
        });
        let (id, req, _) = take_write(&mut f);
        assert!(matches!(req, Request::Write { expect: Expect::Token(ref t), .. } if *t == theirs));
        f.res(id, Err(RpcError::Conflict { current: None }));
        let r = saver.join().unwrap();
        assert!(
            matches!(r, Err(DocError::ChangedOnDisk)),
            "a still newer version asks again"
        );
    }

    /// Renames `from` to `to` on the fake helper, which accepts it.
    fn fake_rename(place: &RemoteFs, f: &mut Fake, from: &str, to: &str) {
        let (pl, from, to) = (place.clone(), PathBuf::from(from), PathBuf::from(to));
        let t = thread::spawn(move || pl.rename(&from, &to));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Rename { .. }), "{req:?}");
        f.res(id, Ok(Response::Ok));
        t.join().unwrap().unwrap();
    }

    /// Types into `doc` and saves it: the write must expect exactly `token`. With
    /// `server_changed` the helper reports other bytes there and the save must stop at
    /// "changed on disk" (SEC-R14); without, the helper accepts and the save must succeed.
    fn assert_saves_expecting(
        place: &RemoteFs,
        f: &mut Fake,
        mut doc: Document,
        token: Token,
        server_changed: bool,
    ) {
        type_at_end(&mut doc, "more\n");
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let (id, req, frames) = take_write(f);
        assert!(
            matches!(req, Request::Write { expect: Expect::Token(ref t), .. } if *t == token),
            "{req:?}"
        );
        if server_changed {
            f.res(id, Err(RpcError::Conflict { current: None }));
            let (id, req) = f.req();
            assert!(matches!(req, Request::Hash { .. }), "{req:?}");
            f.res(id, Ok(Response::Token(token_of(b"changed after\n", 99))));
            let r = saver.join().unwrap();
            assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{r:?}");
        } else {
            let written = token_of(&frames.concat(), 98);
            f.res(id, Ok(Response::Written { token: written }));
            saver.join().unwrap().unwrap();
        }
    }

    #[test]
    fn save_after_a_rename_expects_the_version_known_for_the_old_path() {
        let (place, mut f) = fake();
        let (mut doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        fake_rename(&place, &mut f, "/w/a.txt", "/w/b.txt");
        doc.path = Some(PathBuf::from("/w/b.txt"));
        assert_saves_expecting(&place, &mut f, doc, token, false);
    }

    #[test]
    fn save_after_a_rename_still_asks_when_the_server_file_changed_since() {
        let (place, mut f) = fake();
        let (mut doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        fake_rename(&place, &mut f, "/w/a.txt", "/w/b.txt");
        doc.path = Some(PathBuf::from("/w/b.txt"));
        assert_saves_expecting(&place, &mut f, doc, token, true);
    }

    #[test]
    fn save_after_a_folder_move_expects_the_version_of_the_file_inside() {
        let (place, mut f) = fake();
        let (mut inside, t1) = open_fake_doc(&place, &mut f, "/w/d/a.txt", b"v1\n");
        // A sibling whose name only starts like the folder's keeps its own entry.
        let (sibling, t2) = open_fake_doc(&place, &mut f, "/w/dd/c.txt", b"other\n");
        fake_rename(&place, &mut f, "/w/d", "/w/e");
        inside.path = Some(PathBuf::from("/w/e/a.txt"));
        assert_saves_expecting(&place, &mut f, inside, t1, false);
        assert_saves_expecting(&place, &mut f, sibling, t2, false);
    }

    #[test]
    fn save_after_move_to_expects_the_version_known_for_the_old_path() {
        let (place, mut f) = fake();
        let (mut doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        let pl = place.clone();
        let t = thread::spawn(move || pl.move_to(Path::new("/w/a.txt"), Path::new("/w/d")));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Stat { .. }), "{req:?}");
        f.res(
            id,
            Ok(Response::Stat(FileStat {
                kind: EntryKind::Dir,
                stamp: stamp(1, 1),
            })),
        );
        let (id, req) = f.req();
        assert!(matches!(req, Request::Rename { .. }), "{req:?}");
        f.res(id, Ok(Response::Ok));
        let to = t.join().unwrap().unwrap();
        assert_eq!(to, Path::new("/w/d/a.txt"));
        doc.path = Some(to);
        assert_saves_expecting(&place, &mut f, doc, token, false);
    }

    #[test]
    fn rename_onto_its_own_path_keeps_the_version() {
        let (place, mut f) = fake();
        let (doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        fake_rename(&place, &mut f, "/w/a.txt", "/w/a.txt");
        assert_saves_expecting(&place, &mut f, doc, token, false);
    }

    #[test]
    fn failed_rename_keeps_the_version_of_the_old_path() {
        let (place, mut f) = fake();
        let (doc, token) = open_fake_doc(&place, &mut f, "/w/a.txt", b"v1\n");
        let pl = place.clone();
        let t = thread::spawn(move || pl.rename(Path::new("/w/a.txt"), Path::new("/w/b.txt")));
        let (id, _) = f.req();
        f.res(id, Err(RpcError::Exists));
        assert!(t.join().unwrap().is_err());
        assert_saves_expecting(&place, &mut f, doc, token, false);
    }

    #[test]
    fn read_through_an_outside_link_needs_consent_and_the_target_never_reaches_debug() {
        let (place, mut f) = fake();
        let pl = place.clone();
        let t = thread::spawn(move || pl.open_doc(Path::new("/w/k"), 1 << 20, false));
        let (id, req) = f.req();
        assert!(
            matches!(
                req,
                Request::Read {
                    allow_outside: false,
                    ..
                }
            ),
            "{req:?}"
        );
        f.res(
            id,
            Err(RpcError::OutsideRoot {
                target: b"/home/alice/.ssh/id_x".to_vec(),
            }),
        );
        let e = t.join().unwrap().unwrap_err();
        assert!(!format!("{e:?} {e}").contains("id_x"), "{e:?}");
        let DocError::Io(io) = &e else {
            panic!("{e:?}")
        };
        assert_eq!(io.kind(), io::ErrorKind::PermissionDenied);
        assert!(matches!(
            failure(io),
            Some(FsFailure::OutsideRoot { path, target })
                if path == Path::new("/w/k") && target == b"/home/alice/.ssh/id_x"
        ));

        place.allow_outside(Path::new("/w/k"));
        let pl = place.clone();
        let t = thread::spawn(move || pl.open_doc(Path::new("/w/k"), 1 << 20, false));
        let (req, _) = f.serve_read(b"key\n", true);
        assert!(
            matches!(
                req,
                Request::Read {
                    allow_outside: true,
                    ..
                }
            ),
            "{req:?}"
        );
        assert_eq!(
            t.join().unwrap().unwrap().buffer.text().to_string(),
            "key\n"
        );

        // A helper that follows a link out without being asked is not believed.
        let pl = place.clone();
        let t = thread::spawn(move || pl.open_doc(Path::new("/w/other"), 1 << 20, false));
        let (req, _) = f.serve_read(b"x\n", true);
        assert!(matches!(
            req,
            Request::Read {
                allow_outside: false,
                ..
            }
        ));
        assert!(t.join().unwrap().is_err());
    }

    #[test]
    fn read_whose_token_does_not_cover_the_bytes_is_refused() {
        let (place, mut f) = fake();
        let pl = place.clone();
        let t = thread::spawn(move || pl.open_doc(Path::new("/w/a.txt"), 1 << 20, false));
        let (id, _) = f.req();
        f.data(id, b"tampered\n");
        f.res(
            id,
            Ok(Response::ReadDone {
                token: token_of(b"original\n", 1),
                outside: false,
            }),
        );
        assert!(t.join().unwrap().is_err());
    }

    #[test]
    fn paths_under_no_root_send_nothing() {
        let (place, mut f) = fake();
        let r = place.open_doc(Path::new("/elsewhere/x"), 1 << 20, false);
        assert!(matches!(
            doc_failure(r.as_ref().unwrap_err()),
            Some(FsFailure::NotInRoot { .. })
        ));
        assert!(matches!(
            place.create_file(Path::new("/elsewhere/x")),
            Err(FsOpError::OutsideRoot(_))
        ));
        assert!(
            place
                .open_doc(Path::new("relative"), 1 << 20, false)
                .is_err()
        );
        assert!(
            place
                .children(Path::new("/w"), Path::new("/w/../etc"), true, true)
                .is_err()
        );
        let pl = place.clone();
        let t = thread::spawn(move || pl.is_dir(Path::new("/w/d")));
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::Stat {
                root: 0,
                rel: b"d".to_vec()
            },
            "the first request the helper sees"
        );
        f.res(
            id,
            Ok(Response::Stat(FileStat {
                kind: EntryKind::Dir,
                stamp: stamp(5, 0),
            })),
        );
        assert!(t.join().unwrap());
    }

    fn entry(name: &str, kind: EntryKind) -> DirEntry {
        DirEntry {
            name: name.as_bytes().to_vec(),
            kind,
            ignored: false,
        }
    }

    #[test]
    fn slow_listing_answers_pending_then_announces_itself_and_later_serves_the_last_listing() {
        let (place, mut f) = fake();
        let (tx, rx) = mpsc::channel();
        let _w = place.watcher(tx).unwrap();
        let pl = place.clone();
        let started = Instant::now();
        let t = thread::spawn(move || pl.children(Path::new("/w"), Path::new("/w"), false, false));
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::List {
                root: 0,
                rel: vec![],
                hidden: false,
                ignored: false
            }
        );
        let r = t.join().unwrap();
        assert!(
            matches!(&r, Err(e) if e.kind() == io::ErrorKind::WouldBlock),
            "{r:?}"
        );
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_millis(290) && waited < Duration::from_secs(8),
            "{waited:?}"
        );
        f.evt(id, Event::DirBatch(vec![entry("a.txt", EntryKind::File)]));
        f.res(id, Ok(Response::Dir { truncated: false }));
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Modified(PathBuf::from("/w"))
        );

        // A prompt answer is the fresh listing.
        let pl = place.clone();
        let t = thread::spawn(move || pl.children(Path::new("/w"), Path::new("/w"), false, false));
        let (id, _) = f.req();
        f.evt(
            id,
            Event::DirBatch(vec![
                entry("d", EntryKind::Dir),
                entry("a.txt", EntryKind::File),
            ]),
        );
        f.res(id, Ok(Response::Dir { truncated: false }));
        let nodes = t.join().unwrap().unwrap();
        let names: Vec<String> = nodes.iter().map(|n| n.name()).collect();
        assert_eq!(names, ["d", "a.txt"]);
        assert_eq!(nodes[0].path, Path::new("/w/d"));
        assert_eq!(nodes[0].depth, 0);

        // A slow one is answered from that listing meanwhile.
        let pl = place.clone();
        let t = thread::spawn(move || pl.children(Path::new("/w"), Path::new("/w"), false, false));
        let (id, _) = f.req();
        let names: Vec<String> = t
            .join()
            .unwrap()
            .unwrap()
            .iter()
            .map(|n| n.name())
            .collect();
        assert_eq!(names, ["d", "a.txt"], "the last listing");
        f.res(id, Ok(Response::Dir { truncated: false }));
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Modified(PathBuf::from("/w"))
        );
    }

    #[test]
    fn listing_over_the_client_caps_is_cut_and_git_is_never_listed() {
        let (place, mut f) = fake();
        let pl = place.clone();
        let t = thread::spawn(move || pl.children(Path::new("/w"), Path::new("/w"), true, true));
        let (id, _) = f.req();
        // Names with `/` or `..` never get past the wire bounds; `.git` is dropped here.
        let mut page = vec![entry(".git", EntryKind::Dir)];
        page.extend((0..10_001).map(|i| entry(&format!("f{i}"), EntryKind::File)));
        f.evt(id, Event::DirBatch(page));
        // On a loaded machine the page may outlast the 300 ms budget: the listing then answers
        // `WouldBlock` and serves the finished listing on a later call.
        let until = Instant::now() + T;
        let mut got = t.join().unwrap();
        while matches!(&got, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
            && Instant::now() < until
        {
            thread::sleep(Duration::from_millis(50));
            got = place.children(Path::new("/w"), Path::new("/w"), true, true);
        }
        let nodes = got.unwrap();
        assert!(nodes.len() <= 10_000, "{}", nodes.len());
        assert!(nodes.iter().all(|n| n.name().starts_with('f')));
        // The client gave up on the stream.
        match f.recv() {
            Some(ClientMsg::Cancel { stream }) => assert_eq!(stream, id),
            other => panic!("expected Cancel, got {other:?}"),
        }
        f.res(id, Err(RpcError::Cancelled));
    }

    /// `w.watch(p)` on the fake: the `Watch` stream (first time) and one `WatchSet` add.
    fn watch_on_fake(
        place: &RemoteFs,
        f: &mut Fake,
        first: bool,
        p: &str,
    ) -> (Box<dyn WatchSet>, Receiver<FsEvent>, Option<u32>) {
        let (tx, rx) = mpsc::channel();
        let mut w = place.watcher(tx).unwrap();
        let path = PathBuf::from(p);
        let t = thread::spawn(move || {
            let r = w.watch(&path);
            (w, r)
        });
        let mut ws = None;
        if first {
            let (id, req) = f.req();
            assert_eq!(req, Request::Watch);
            ws = Some(id);
        }
        let (id, req) = f.req();
        let rel = p.strip_prefix("/w/").unwrap().as_bytes().to_vec();
        assert_eq!(
            req,
            Request::WatchSet {
                add: vec![WatchItem {
                    root: 0,
                    rel,
                    mode: WatchMode::Path
                }],
                remove: vec![]
            }
        );
        f.res(id, Ok(Response::Ok));
        let (w, r) = t.join().unwrap();
        r.unwrap();
        (w, rx, ws)
    }

    fn rr(rel: &str) -> (u32, Vec<u8>) {
        (0, rel.as_bytes().to_vec())
    }

    #[test]
    fn watch_maps_events_drops_hostile_and_temp_ones_and_sanitizes_errors() {
        let (place, mut f) = fake();
        let (_w, rx, ws) = watch_on_fake(&place, &mut f, true, "/w/d");
        let ws = ws.unwrap();
        f.evt(ws, Event::Fs(FsWire::Created(rr("d/new.txt"))));
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Created("/w/d/new.txt".into())
        );
        f.evt(ws, Event::Fs(FsWire::Modified((9, b"d/x".to_vec()))));
        f.evt(
            ws,
            Event::Fs(FsWire::Created(rr("d/.a.txt.vr-tmp.0123456789abcdef"))),
        );
        f.evt(
            ws,
            Event::Fs(FsWire::Renamed(
                rr("d/.a.txt.vr-tmp.0123456789abcdef"),
                rr("d/a.txt"),
            )),
        );
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Modified("/w/d/a.txt".into()),
            "unknown root and temp dropped; temp rename is a change of the target"
        );
        f.evt(ws, Event::Fs(FsWire::Modified(rr("elsewhere.txt"))));
        f.evt(ws, Event::Fs(FsWire::Error("bad\u{1b}[31m\u{202e}".into())));
        match rx.recv_timeout(T).unwrap() {
            FsEvent::Error(s) => {
                assert!(!s.contains('\u{1b}') && !s.contains('\u{202e}'), "{s:?}")
            }
            other => panic!("not covered paths go nowhere; got {other:?}"),
        }
        f.evt(ws, Event::Fs(FsWire::Rescan(rr(""))));
        assert_eq!(rx.recv_timeout(T).unwrap(), FsEvent::Rescan("/w".into()));
    }

    #[test]
    fn own_save_is_not_echoed_but_the_next_change_is() {
        let (place, mut f) = fake();
        let (_w, rx, ws) = watch_on_fake(&place, &mut f, true, "/w/a.txt");
        let ws = ws.unwrap();
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let (id, _, frames) = take_write(&mut f);
        let saved = token_of(&frames.concat(), 20);
        f.res(id, Ok(Response::Written { token: saved }));
        saver.join().unwrap().unwrap();

        // Echo of our save: the place asks for the stamp, finds its own, reports nothing.
        f.evt(ws, Event::Fs(FsWire::Modified(rr("a.txt"))));
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::Stat {
                root: 0,
                rel: b"a.txt".to_vec()
            }
        );
        f.res(
            id,
            Ok(Response::Stat(FileStat {
                kind: EntryKind::File,
                stamp: saved.stamp,
            })),
        );
        // Someone else's write: another stamp, reported.
        f.evt(ws, Event::Fs(FsWire::Modified(rr("a.txt"))));
        let (id, _) = f.req();
        f.res(
            id,
            Ok(Response::Stat(FileStat {
                kind: EntryKind::File,
                stamp: stamp(21, 30),
            })),
        );
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Modified("/w/a.txt".into())
        );
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "one event only"
        );
        // The record is gone: a later change needs no stat and is reported.
        f.evt(ws, Event::Fs(FsWire::Modified(rr("a.txt"))));
        assert_eq!(
            rx.recv_timeout(T).unwrap(),
            FsEvent::Modified("/w/a.txt".into())
        );
    }

    #[test]
    fn watch_flood_is_capped_and_ends_in_a_rescan() {
        let (place, mut f) = fake();
        let (_w, rx, ws) = watch_on_fake(&place, &mut f, true, "/w/d");
        let ws = ws.unwrap();
        let n = 20_000;
        for i in 0..n {
            f.evt(ws, Event::Fs(FsWire::Modified(rr(&format!("d/f{i}")))));
        }
        let mut got = Vec::new();
        while !got.contains(&FsEvent::Rescan("/w".into())) {
            got.push(rx.recv_timeout(T).expect("events up to the rescan"));
        }
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) {
            got.push(ev);
        }
        assert!(got.len() < n, "{} events passed of {n}", got.len());
        assert!(got.contains(&FsEvent::Rescan("/w".into())), "no rescan");
    }

    #[test]
    fn two_sets_share_one_helper_watch_and_the_last_unwatch_removes_it() {
        let (place, mut f) = fake();
        let (mut a, _ra, _) = watch_on_fake(&place, &mut f, true, "/w/d");
        let (tx, _rb) = mpsc::channel();
        let mut b = place.watcher(tx).unwrap();
        // Already watched: nothing is sent.
        b.watch(Path::new("/w/d")).unwrap();
        a.unwatch(Path::new("/w/d"));
        // Sentinel: the next request the helper sees is this Stat, not a remove.
        let pl = place.clone();
        let t = thread::spawn(move || pl.is_dir(Path::new("/w/d")));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Stat { .. }), "{req:?}");
        f.res(id, Err(RpcError::NotFound));
        assert!(!t.join().unwrap());
        let t = thread::spawn(move || {
            b.unwatch(Path::new("/w/d"));
            b
        });
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::WatchSet {
                add: vec![],
                remove: vec![WatchItem {
                    root: 0,
                    rel: b"d".to_vec(),
                    mode: WatchMode::Path
                }]
            }
        );
        f.res(id, Ok(Response::Ok));
        drop(t.join().unwrap());
    }

    #[test]
    fn delete_batches_per_root_and_reports_in_order() {
        let (place, mut f) = fake();
        let pl = place.clone();
        let paths = vec![
            PathBuf::from("/w/a"),
            PathBuf::from("/elsewhere/b"),
            PathBuf::from("/w/c"),
        ];
        let p2 = paths.clone();
        let t = thread::spawn(move || pl.delete(&p2));
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::Delete {
                root: 0,
                rels: vec![b"a".to_vec(), b"c".to_vec()]
            }
        );
        f.res(
            id,
            Ok(Response::Deleted(vec![Ok(()), Err(RpcError::NotFound)])),
        );
        let r = t.join().unwrap();
        let got: Vec<&PathBuf> = r.iter().map(|(p, _)| p).collect();
        assert_eq!(got, paths.iter().collect::<Vec<_>>());
        assert!(r[0].1.is_ok());
        assert!(matches!(r[1].1, Err(FsOpError::OutsideRoot(_))));
        assert!(matches!(r[2].1, Err(FsOpError::NotFound(_))));
    }

    // ------------------------------------------------------------ fix round 1

    impl Fake {
        /// The next request, skipping the `Cancel`s of streams the client gave up on.
        fn req_past_cancels(&mut self) -> (u32, Request) {
            loop {
                match self.recv() {
                    Some(ClientMsg::Cancel { .. }) => {}
                    Some(ClientMsg::Req { stream, req }) => return (stream, req),
                    other => panic!("expected a request, got {other:?}"),
                }
            }
        }

        /// [`take_write`] past the `Cancel`s of earlier streams.
        fn write_past_cancels(&mut self) -> (u32, Request, Vec<u8>) {
            let (id, req) = self.req_past_cancels();
            let mut body = Vec::new();
            loop {
                match self.recv() {
                    Some(ClientMsg::Data { stream, data }) if stream == id => body.extend(data),
                    Some(ClientMsg::End { stream }) if stream == id => return (id, req, body),
                    Some(ClientMsg::Cancel { .. }) => {}
                    other => panic!("expected Data or End, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn read_that_goes_past_max_file_ends_the_session_at_the_cap() {
        let (place, mut f) = fake();
        let pl = place.clone();
        let t = thread::spawn(move || pl.open_doc(Path::new("/w/big"), 1 << 20, false));
        let (id, req) = f.req();
        assert!(matches!(req, Request::Read { .. }), "{req:?}");
        // Data past the cap and never a `ReadDone`: the session holds a Read to `max` (at most
        // MAX_FILE) and treats one byte more as a protocol violation, so client memory stays
        // bounded without waiting for the deadline. On a loaded machine the reader may fall
        // 4 MiB behind first: the stream queue cap then cancels the read (`Overflow`), which
        // bounds memory just as well.
        let frame = vec![b'a'; MAX_DATA];
        let mut sent = 0u64;
        while sent <= MAX_FILE {
            let n = (MAX_FILE + 1 - sent).min(MAX_DATA as u64) as usize;
            f.send(ServerMsg::Data {
                stream: id,
                data: frame[..n].to_vec(),
            });
            sent += n as u64;
        }
        let r = t.join().unwrap();
        let kind = match &r {
            Err(DocError::Io(e)) => e.kind(),
            other => panic!("{other:?}"),
        };
        match kind {
            io::ErrorKind::NotConnected => {
                // The session fails its calls before it tells the place of its end.
                let until = Instant::now() + T;
                while place.remote().state() == vr_remote::remote::LinkState::Connected {
                    assert!(Instant::now() < until, "the place was not told");
                    thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(
                    place.remote().state(),
                    vr_remote::remote::LinkState::Failed(vr_remote::remote::FailReason::Protocol(
                        vr_remote::error::Violation::OverDataLimit { stream: id }
                    ))
                );
            }
            io::ErrorKind::OutOfMemory => {}
            _ => panic!("{r:?}"),
        }
    }

    #[test]
    fn watch_dirs_is_flat_on_the_wire() {
        let (place, mut f) = fake();
        let (tx, _rx) = mpsc::channel();
        let mut w = place.watcher(tx).unwrap();
        let t = thread::spawn(move || {
            let r = w.watch_dirs(&[PathBuf::from("/w/d")]);
            (w, r)
        });
        let (_, req) = f.req();
        assert_eq!(req, Request::Watch);
        let (id, req) = f.req();
        let item = WatchItem {
            root: 0,
            rel: b"d".to_vec(),
            mode: WatchMode::Dir,
        };
        assert_eq!(
            req,
            Request::WatchSet {
                add: vec![item.clone()],
                remove: vec![]
            }
        );
        f.res(id, Ok(Response::Ok));
        let (mut w, r) = t.join().unwrap();
        assert!(r.is_empty(), "{r:?}");
        let t = thread::spawn(move || {
            w.unwatch_dirs(&[PathBuf::from("/w/d")]);
            w
        });
        let (id, req) = f.req();
        assert_eq!(
            req,
            Request::WatchSet {
                add: vec![],
                remove: vec![item]
            }
        );
        f.res(id, Ok(Response::Ok));
        drop(t.join().unwrap());
    }

    #[test]
    fn ended_watch_stream_rescans_each_root_and_reopens_past_busy() {
        let (place, mut f) = fake();
        let (_w, rx, ws) = watch_on_fake(&place, &mut f, true, "/w/d");
        // The helper ends the stream (or the client cancelled it on overflow).
        f.res(ws.unwrap(), Err(RpcError::Cancelled));
        assert_eq!(rx.recv_timeout(T).unwrap(), FsEvent::Rescan("/w".into()));
        // The helper still counts the old stream for a moment: Busy, then the reopen works.
        let (id, req) = f.req_past_cancels();
        assert_eq!(req, Request::Watch);
        f.res(
            id,
            Err(RpcError::Busy("a watch stream is already open".into())),
        );
        let (id, req) = f.req_past_cancels();
        assert_eq!(req, Request::Watch);
        f.evt(id, Event::Fs(FsWire::Created(rr("d/x"))));
        let mut got = Vec::new();
        loop {
            let ev = rx.recv_timeout(T).expect("the event after the reopen");
            let done = ev == FsEvent::Created("/w/d/x".into());
            got.push(ev);
            if done {
                break;
            }
        }
        assert!(
            !got.iter().any(|e| matches!(e, FsEvent::Rescan(_))),
            "one rescan per outage: {got:?}"
        );
    }

    /// A save on `place` whose answer never comes: the request and body, then the timeout.
    fn lose_a_save(place: &RemoteFs, f: &mut Fake, doc: Document) -> (Document, Request, Vec<u8>) {
        let pl = place.clone();
        let mut doc = doc;
        let saver = thread::spawn(move || {
            let r = pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ());
            (doc, r)
        });
        let (_, req, body) = f.write_past_cancels();
        let (doc, r) = saver.join().unwrap();
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{r:?}"
        );
        (doc, req, body)
    }

    #[test]
    fn lost_save_is_resent_with_the_same_id_expect_hash_and_bytes() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (_doc, first, body) = lose_a_save(&place, &mut f, doc);
        assert_eq!(place.lost_saves(), 1);
        let pl = place.clone();
        let t = thread::spawn(move || pl.resend_lost_saves());
        let (id, again, body2) = f.write_past_cancels();
        assert_eq!(again, first, "same save id, expect, size, sha and mode");
        assert_eq!(body2, body);
        f.res(
            id,
            Ok(Response::Written {
                token: token_of(&body, 9),
            }),
        );
        let r = t.join().unwrap();
        assert_eq!(r.len(), 1);
        assert!(r[0].1.is_ok(), "{r:?}");
        assert_eq!(place.lost_saves(), 0);
    }

    /// A lost save of `/w/a.txt` sent again and answered with `answer` (`None`: never), then the
    /// file looked at: it has the lost save, or the text before it. What was told, and how many
    /// saves are kept.
    #[allow(clippy::type_complexity)]
    fn resend_that_fails(
        answer: Option<RpcError>,
        landed: bool,
    ) -> (Vec<(PathBuf, Result<Resent, DocError>)>, usize, [u8; 32]) {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, before) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (_doc, first, body) = lose_a_save(&place, &mut f, doc);
        let pl = place.clone();
        let t = thread::spawn(move || pl.resend_lost_saves());
        let (id, again, _) = f.write_past_cancels();
        assert_eq!(again, first);
        if let Some(e) = answer {
            f.res(id, Err(e));
        }
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        let saved = token_of(&body, 9);
        let now = if landed { saved } else { before };
        f.res(id, Ok(Response::Token(now)));
        (t.join().unwrap(), place.lost_saves(), saved.sha256)
    }

    fn disk_full() -> RpcError {
        RpcError::Io {
            kind: 0,
            msg: "no space left".into(),
        }
    }

    #[test]
    fn lost_save_that_landed_is_told_although_sending_it_again_fails() {
        for answer in [Some(disk_full()), Some(RpcError::Denied), None] {
            let (r, kept, sha256) = resend_that_fails(answer.clone(), true);
            assert!(
                matches!(&r[..], [(_, Ok(Resent::Own(s)))] if *s == sha256),
                "{answer:?}: {r:?}"
            );
            assert_eq!(kept, 0, "{answer:?}");
        }
    }

    #[test]
    fn lost_save_that_cannot_be_sent_again_stays_known() {
        for answer in [Some(disk_full()), Some(RpcError::Denied), None] {
            let (r, kept, _) = resend_that_fails(answer.clone(), false);
            assert!(
                matches!(
                    &r[..],
                    [(_, Err(DocError::Io(_) | DocError::PermissionDenied(_)))]
                ),
                "{answer:?}: {r:?}"
            );
            assert_eq!(kept, 1, "{answer:?}");
        }
    }

    #[test]
    fn lost_saves_keep_one_per_path_and_a_newer_save_drops_it() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (mut doc, _, _) = lose_a_save(&place, &mut f, doc);
        type_at_end(&mut doc, "three\n");
        let (mut doc, newest, _) = lose_a_save(&place, &mut f, doc);
        assert_eq!(
            place.lost_saves(),
            1,
            "only the newest lost save of a path is kept"
        );
        // A later save of the path lands: the lost one is out of date and dropped.
        type_at_end(&mut doc, "four\n");
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let (id, req, body) = f.write_past_cancels();
        assert_ne!(req, newest);
        f.res(
            id,
            Ok(Response::Written {
                token: token_of(&body, 11),
            }),
        );
        saver.join().unwrap().unwrap();
        assert_eq!(place.lost_saves(), 0);
    }

    /// Two saves of `/w/a.txt` lost one after the other, then the resend refused: the helper has
    /// other bytes than the kept save expects. The resend's thread, after the `Hash` it then
    /// asks, whose stream comes with it.
    #[allow(clippy::type_complexity)]
    fn refuse_the_second_lost_save(
        place: &RemoteFs,
        f: &mut Fake,
    ) -> (
        u32,
        Vec<u8>,
        thread::JoinHandle<Vec<(PathBuf, Result<Resent, DocError>)>>,
    ) {
        let (mut doc, _) = open_fake_doc(place, f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (mut doc, _, first) = lose_a_save(place, f, doc);
        type_at_end(&mut doc, "three\n");
        let (_, _, second) = lose_a_save(place, f, doc);
        let pl = place.clone();
        let t = thread::spawn(move || pl.resend_lost_saves());
        let (id, _, body) = f.write_past_cancels();
        assert_eq!(body, second, "the newest");
        f.res(id, Err(RpcError::Conflict { current: None }));
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        (id, first, t)
    }

    #[test]
    fn lost_save_replaces_an_older_lost_one_that_landed() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (id, first, t) = refuse_the_second_lost_save(&place, &mut f);
        let landed = token_of(&first, 7);
        f.res(id, Ok(Response::Token(landed)));
        let (id, req, body) = f.write_past_cancels();
        assert!(
            matches!(&req, Request::Write { expect: Expect::Token(t), .. } if *t == landed),
            "{req:?}"
        );
        assert_eq!(body, b"one\ntwo\nthree\n");
        f.res(
            id,
            Ok(Response::Written {
                token: token_of(&body, 9),
            }),
        );
        let r = t.join().unwrap();
        let sha256 = token_of(&body, 9).sha256;
        assert!(
            matches!(&r[..], [(_, Ok(Resent::Own(s)))] if *s == sha256),
            "{r:?}"
        );
        assert_eq!(place.lost_saves(), 0);
    }

    #[test]
    fn lost_save_is_not_sent_over_bytes_no_lost_save_had() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (id, first, t) = refuse_the_second_lost_save(&place, &mut f);
        // As long as the older lost save.
        let theirs = first.to_ascii_uppercase();
        f.res(id, Ok(Response::Token(token_of(&theirs, 7))));
        let r = t.join().unwrap();
        assert!(
            matches!(&r[..], [(_, Err(DocError::ChangedOnDisk))]),
            "{r:?}"
        );
        assert_eq!(place.lost_saves(), 0);
    }

    /// A reloaded tab does not hold the lost save's edits: its bytes on the helper are a change
    /// like any other.
    #[test]
    fn lost_save_is_not_taken_for_own_once_the_file_was_reloaded() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (mut doc, _, lost) = lose_a_save(&place, &mut f, doc);
        let pl = place.clone();
        let t = thread::spawn(move || pl.reload_doc(&mut doc).map(|()| doc));
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Read { .. }), "{req:?}");
        assert_eq!(place.lost_saves(), 1, "kept until the file was read");
        f.data(id, b"one\n");
        let token = token_of(b"one\n", 1);
        let outside = false;
        f.res(id, Ok(Response::ReadDone { token, outside }));
        let mut doc = t.join().unwrap().unwrap();
        assert_eq!(place.lost_saves(), 0);
        type_at_end(&mut doc, "other\n");
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let (id, _, _) = f.write_past_cancels();
        f.res(id, Err(RpcError::Conflict { current: None }));
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        f.res(id, Ok(Response::Token(token_of(&lost, 7))));
        let r = saver.join().unwrap();
        assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{r:?}");
    }

    /// The opening sends the lost save again, and then cannot read the file: nobody was told of
    /// that text yet, so the save stays known.
    #[test]
    fn lost_save_stays_when_the_file_cannot_be_read_after_it() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (mut doc, first, lost) = lose_a_save(&place, &mut f, doc);
        let (pl, path) = (place.clone(), PathBuf::from("/w/a.txt"));
        let t = thread::spawn(move || pl.open_doc(&path, 1 << 20, false).map(|_| ()));
        let (id, again, _) = f.write_past_cancels();
        assert_eq!(again, first);
        let token = token_of(&lost, 7);
        f.res(id, Ok(Response::Written { token }));
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Read { .. }), "{req:?}");
        f.res(id, Err(RpcError::Busy("too many reads".into())));
        assert!(t.join().unwrap().is_err());
        assert_eq!(place.lost_saves(), 1);
        doc.buffer.undo();
        assert!(!doc.is_modified());
        let pl = place.clone();
        let t = thread::spawn(move || pl.check_doc(&mut doc));
        let (id, req) = f.req_past_cancels();
        assert!(matches!(req, Request::Hash { .. }), "{req:?}");
        f.res(id, Ok(Response::Token(token)));
        assert_eq!(t.join().unwrap(), vr_core::DiskState::ChangedOnDisk);
    }

    /// The opening fails at the deadline, and the next one is not held up by it.
    #[test]
    fn lost_save_sent_by_an_opening_that_gets_no_answer_does_not_hold_the_file() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (_, first, _) = lose_a_save(&place, &mut f, doc);
        for _ in 0..2 {
            let (pl, path) = (place.clone(), PathBuf::from("/w/a.txt"));
            let t = thread::spawn(move || pl.open_doc(&path, 1 << 20, false).map(|_| ()));
            let (_, again, _) = f.write_past_cancels();
            assert_eq!(again, first);
            let r = t.join().unwrap();
            assert!(
                matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
                "{r:?}"
            );
            assert_eq!(place.lost_saves(), 1);
        }
    }

    /// The server's version is the lost save when it is hashed, and another one when the save is
    /// sent over it.
    #[test]
    fn lost_save_replaced_by_someone_else_after_the_hash_asks() {
        let (place, mut f) = fake_with(Some(Duration::from_millis(200)));
        let (mut doc, _) = open_fake_doc(&place, &mut f, "/w/a.txt", b"one\n");
        type_at_end(&mut doc, "two\n");
        let (mut doc, _, lost) = lose_a_save(&place, &mut f, doc);
        type_at_end(&mut doc, "three\n");
        let pl = place.clone();
        let saver = thread::spawn(move || pl.save_doc(&mut doc, SaveHow::Checked).map(|_| ()));
        let theirs = lost.to_ascii_uppercase();
        let mut expected = Vec::new();
        for now in [token_of(&lost, 7), token_of(&theirs, 8)] {
            let (id, req, _) = f.write_past_cancels();
            let Request::Write { expect, .. } = req else {
                panic!("expected Write, got {req:?}")
            };
            expected.push(expect);
            f.res(id, Err(RpcError::Conflict { current: None }));
            let (id, req) = f.req_past_cancels();
            assert!(matches!(req, Request::Hash { .. }), "{req:?}");
            f.res(id, Ok(Response::Token(now)));
        }
        assert_eq!(expected[1], Expect::Token(token_of(&lost, 7)));
        let r = saver.join().unwrap();
        assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{r:?}");
    }

    #[test]
    fn open_root_refuses_a_helper_path_that_is_not_absolute_and_normal() {
        let (place, mut f) = fake();
        // Empty and relative paths never pass the wire bounds (vr-proto Rule::Path).
        for real in [&b"/a/../b"[..], b"/a/./b", b"/a//b", b"/a/"] {
            let pl = place.clone();
            let t = thread::spawn(move || pl.open_root(Path::new("/x")));
            let (id, _) = f.req();
            f.res(
                id,
                Ok(Response::Root {
                    root: 5,
                    real: real.to_vec(),
                    dev: 1,
                    ino: 9,
                }),
            );
            // The id the helper opened is closed again.
            let (cid, req) = f.req();
            assert_eq!(req, Request::CloseRoot { root: 5 }, "{real:?}");
            f.res(cid, Ok(Response::Ok));
            let r = t.join().unwrap();
            assert!(r.is_err(), "{real:?} accepted as {r:?}");
        }
        assert_eq!(place.roots().len(), 1, "only /w");
    }

    #[test]
    fn watch_stream_that_ends_after_one_event_backs_off_and_rescans_once() {
        let (place, mut f) = fake();
        let (_w, rx, ws) = watch_on_fake(&place, &mut f, true, "/w/d");
        let mut id = ws.unwrap();
        // A helper that sends one event and ends the stream, again and again.
        for _ in 0..4 {
            f.evt(id, Event::Fs(FsWire::Created(rr("d/x"))));
            f.res(id, Err(RpcError::Cancelled));
            let (next, req) = f.req_past_cancels();
            assert_eq!(req, Request::Watch);
            id = next;
        }
        let mut rescans = 0;
        while !matches!(rx.recv_timeout(T).expect("the rescan"), FsEvent::Rescan(_)) {}
        rescans += 1;
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(300)) {
            rescans += usize::from(matches!(ev, FsEvent::Rescan(_)));
        }
        assert_eq!(rescans, 1, "short-lived streams are one outage");
    }
}
