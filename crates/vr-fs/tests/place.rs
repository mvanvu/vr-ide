//! `LocalFs` is pure delegation: on twin folders, each call through it leaves the same bytes,
//! modes, listings and errors as the call a local window made before. The conformance suite
//! itself runs on `LocalFs` in `place::tests`.

mod place {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;

    use vr_core::{At, DiskVersion, Document, LocalPath, PlaceId, Watcher, motion};
    use vr_fs::ops::{self, FakeTrash, Trash};
    use vr_fs::{LocalFs, SaveHow, Tree, WatchSet, WorkspaceFs};

    /// Two folders with the same content: `a` is driven directly, `b` through `LocalFs`.
    struct Twins {
        _dir: tempfile::TempDir,
        a: PathBuf,
        b: PathBuf,
        trash: PathBuf,
    }

    fn twins(files: &[(&str, &[u8])]) -> Twins {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for root in [&a, &b] {
            for (rel, bytes) in files {
                let p = root.join(rel);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, bytes).unwrap();
            }
        }
        let trash = dir.path().join("trash");
        Twins {
            _dir: dir,
            a,
            b,
            trash,
        }
    }

    /// `p` (a temp folder of this machine) as a local path, the way a local window makes one.
    fn lp(p: &Path) -> LocalPath {
        At::new(PlaceId::LOCAL, p).local().unwrap()
    }

    /// Relative paths, kinds, modes and contents under `root`.
    fn state(root: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, u32, Vec<u8>)>) {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            entries.sort();
            for p in entries {
                let m = fs::symlink_metadata(&p).unwrap();
                let content = if m.is_file() {
                    fs::read(&p).unwrap()
                } else {
                    Vec::new()
                };
                let rel = p.strip_prefix(root).unwrap().to_path_buf();
                out.push((rel, m.permissions().mode(), content));
                if m.is_dir() {
                    walk(root, &p, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out
    }

    fn type_at_end(doc: &mut Document, s: &str) {
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text(s);
    }

    /// Display form of a result, so errors compare across the twins (paths made relative).
    fn shown<T: std::fmt::Debug, E: std::fmt::Display>(r: &Result<T, E>, root: &Path) -> String {
        let s = match r {
            Ok(v) => format!("ok {v:?}"),
            Err(e) => format!("err {e}"),
        };
        s.replace(&root.display().to_string(), "<root>")
    }

    #[test]
    fn local_saves_write_what_document_saves_write() {
        let bom_crlf: &[u8] = b"\xEF\xBB\xBFone\r\ntwo\r\n";
        let t = twins(&[
            ("x.txt", bom_crlf),
            ("run.sh", b"echo\n"),
            ("y.txt", b"old\n"),
        ]);
        for root in [&t.a, &t.b] {
            fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o751)).unwrap();
        }
        let place = LocalFs::new();
        for (rel, how) in [
            ("x.txt", 0),
            ("run.sh", 0),
            ("x.txt", 1),
            ("x.txt", 2),
            ("x.txt", 3),
        ] {
            let mut direct = Document::open_local(&lp(&t.a.join(rel)), 1 << 20).unwrap();
            let mut through = place.open_doc(&t.b.join(rel), 1 << 20, false).unwrap();
            type_at_end(&mut direct, "added\r\n");
            type_at_end(&mut through, "added\r\n");
            let (ra, rb) = match how {
                0 => (
                    direct.save(),
                    place.save_doc(&mut through, SaveHow::Checked),
                ),
                1 => {
                    let (va, vb) = (
                        DiskVersion::of_local(&lp(&t.a.join(rel))).unwrap(),
                        place.seen(&t.b.join(rel)).unwrap(),
                    );
                    (
                        direct.save_overwrite_seen(&va),
                        place.save_doc(&mut through, SaveHow::OverwriteSeen(&vb)),
                    )
                }
                2 => (
                    direct.save_as_local(&lp(&t.a.join("y.txt"))),
                    place.save_doc(&mut through, SaveHow::As(&t.b.join("y.txt"))),
                ),
                _ => {
                    let (va, vb) = (
                        DiskVersion::of_local(&lp(&t.a.join("z.txt"))).unwrap(),
                        place.seen(&t.b.join("z.txt")).unwrap(),
                    );
                    (
                        direct.save_as_seen_local(&lp(&t.a.join("z.txt")), &va),
                        place.save_doc(&mut through, SaveHow::AsSeen(&t.b.join("z.txt"), &vb)),
                    )
                }
            };
            assert_eq!(format!("{ra:?}"), format!("{rb:?}"), "{rel} how {how}");
            assert_eq!(direct.is_modified(), through.is_modified());
            assert_eq!(direct.disk_state, through.disk_state);
            assert_eq!(state(&t.a), state(&t.b), "{rel} how {how}");
        }
    }

    #[test]
    fn local_conflicts_answer_as_document_does() {
        let t = twins(&[("x.txt", b"mine\n")]);
        let place = LocalFs::new();
        let mut direct = Document::open_local(&lp(&t.a.join("x.txt")), 1 << 20).unwrap();
        let mut through = place.open_doc(&t.b.join("x.txt"), 1 << 20, false).unwrap();
        for root in [&t.a, &t.b] {
            fs::write(root.join("x.txt"), "theirs, longer\n").unwrap();
        }
        type_at_end(&mut direct, "typed");
        type_at_end(&mut through, "typed");
        let (ra, rb) = (
            direct.save(),
            place.save_doc(&mut through, SaveHow::Checked),
        );
        assert_eq!(format!("{ra:?}"), format!("{rb:?}"));
        assert_eq!(direct.check_disk(), place.check_doc(&mut through));
        direct.reload().unwrap();
        place.reload_doc(&mut through).unwrap();
        assert_eq!(
            direct.buffer.text().to_string(),
            through.buffer.text().to_string()
        );
        assert_eq!(state(&t.a), state(&t.b));
    }

    #[test]
    fn local_listing_is_tree_children() {
        let t = twins(&[
            (".gitignore", b"*.log\n"),
            ("b.txt", b""),
            ("A.txt", b""),
            ("x.log", b""),
            (".hidden", b""),
            ("d/e/f.txt", b""),
        ]);
        let place = LocalFs::new();
        for (hidden, ignored) in [(false, false), (true, false), (false, true), (true, true)] {
            for dir in ["", "d", "d/e"] {
                let direct = Tree::new(&t.a, hidden, ignored)
                    .children(&t.a.join(dir))
                    .unwrap();
                let through = place
                    .children(&t.a, &t.a.join(dir), hidden, ignored)
                    .unwrap();
                assert_eq!(direct, through, "{dir:?} hidden {hidden} ignored {ignored}");
            }
        }
        let direct = Tree::new(&t.a, true, true).children(&t.a.join("missing"));
        let through = place.children(&t.a, &t.a.join("missing"), true, true);
        assert_eq!(direct.unwrap_err().kind(), through.unwrap_err().kind());
    }

    #[test]
    fn local_file_operations_are_ops() {
        let t = twins(&[
            ("f.txt", b"f\n"),
            ("g.txt", b"g\n"),
            ("d/i.txt", b"i\n"),
            ("dest/g.txt", b"o\n"),
        ]);
        let place = LocalFs::with_trash(Box::new(FakeTrash::new(t.trash.join("b"))));
        let fake = FakeTrash::new(t.trash.join("a"));
        let (a, b) = (&t.a, &t.b);
        let pairs: Vec<(String, String)> = vec![
            (
                shown(&ops::create_file(&a.join("n/new.rs")), a),
                shown(&place.create_file(&b.join("n/new.rs")), b),
            ),
            (
                shown(&ops::create_file(&a.join("f.txt")), a),
                shown(&place.create_file(&b.join("f.txt")), b),
            ),
            (
                shown(&ops::create_dir(&a.join("x/y")), a),
                shown(&place.create_dir(&b.join("x/y")), b),
            ),
            (
                shown(&ops::rename(&a.join("f.txt"), &a.join("g.txt")), a),
                shown(&place.rename(&b.join("f.txt"), &b.join("g.txt")), b),
            ),
            (
                shown(&ops::rename(&a.join("f.txt"), &a.join("h.txt")), a),
                shown(&place.rename(&b.join("f.txt"), &b.join("h.txt")), b),
            ),
            (
                shown(&ops::copy(&a.join("d"), &a.join("d2")), a),
                shown(&place.copy(&b.join("d"), &b.join("d2")), b),
            ),
            (
                shown(&ops::copy(&a.join("d"), &a.join("d/in")), a),
                shown(&place.copy(&b.join("d"), &b.join("d/in")), b),
            ),
            (
                shown(&ops::move_to(&a.join("g.txt"), &a.join("dest")), a),
                shown(&place.move_to(&b.join("g.txt"), &b.join("dest")), b),
            ),
            (
                shown(&ops::move_to(&a.join("h.txt"), &a.join("dest")), a),
                shown(&place.move_to(&b.join("h.txt"), &b.join("dest")), b),
            ),
        ];
        for (direct, through) in &pairs {
            assert_eq!(direct, through);
        }
        assert_eq!(place.is_dir(&b.join("d")), a.join("d").is_dir());
        let asked = |r: &Path| vec![r.join("d2"), r.join("gone")];
        let da: Vec<bool> = fake
            .trash(&asked(a))
            .iter()
            .map(|(_, r)| r.is_ok())
            .collect();
        let db: Vec<bool> = place
            .delete(&asked(b))
            .iter()
            .map(|(_, r)| r.is_ok())
            .collect();
        assert_eq!(da, db);
        assert_eq!(state(a), state(b));
    }

    #[test]
    fn local_watcher_is_the_core_watcher() {
        let dir = tempfile::tempdir().unwrap();
        let place = LocalFs::new();
        let (tx, _rx) = mpsc::channel();
        let mut through = place.watcher(tx).unwrap();
        let (tx2, _rx2) = mpsc::channel();
        let mut direct: Box<dyn WatchSet> = Box::new(Watcher::new(tx2).unwrap());
        for w in [&mut through, &mut direct] {
            w.watch_dir(dir.path()).unwrap();
            assert!(w.watch_dirs(&[dir.path().to_path_buf()]).is_empty());
            w.watch(&dir.path().join("f.txt")).unwrap();
            let _ = w.own_writes();
            w.unwatch(&dir.path().join("f.txt"));
            w.unwatch_dirs(&[dir.path().to_path_buf()]);
            w.unwatch_dir(dir.path());
        }
    }
}

/// `PlaceFs` (SEC-S1): a path of another place is refused before any I/O, and what comes back
/// is an `At` of the place that answered.
mod place_fs {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex};

    use vr_core::{DiskState, DocError, Document, FsEvent, OwnWrites, Saved, WatchError, motion};
    use vr_fs::ops::{BatchResult, FakeTrash, FsOpError};
    use vr_fs::{
        At, LocalFs, Node, NodeKind, PlaceFs, PlaceId, PlaceKind, PlaceSave, SaveHow, Seen,
        ServerFs, WatchSet, WorkspaceFs,
    };

    /// A remote file system that only counts what reaches it.
    #[derive(Default)]
    struct Spy {
        calls: AtomicUsize,
        paths: Mutex<Vec<PathBuf>>,
    }

    impl Spy {
        fn hit(&self, p: &Path) {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.paths.lock().unwrap().push(p.to_path_buf());
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    struct NoWatch;

    impl WatchSet for NoWatch {
        fn watch(&mut self, _: &Path) -> Result<(), WatchError> {
            Ok(())
        }
        fn unwatch(&mut self, _: &Path) {}
        fn watch_dir(&mut self, _: &Path) -> Result<(), WatchError> {
            Ok(())
        }
        fn unwatch_dir(&mut self, _: &Path) {}
        fn watch_dirs(&mut self, _: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
            Vec::new()
        }
        fn unwatch_dirs(&mut self, _: &[PathBuf]) {}
        fn own_writes(&self) -> OwnWrites {
            OwnWrites::default()
        }
    }

    impl WorkspaceFs for Spy {
        fn kind(&self) -> PlaceKind {
            PlaceKind::Remote
        }
        fn open_doc(&self, p: &Path, max: u64, _: bool) -> Result<Document, DocError> {
            self.hit(p);
            Document::from_bytes(p, b"remote\n".to_vec(), max)
        }
        fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
            match how {
                SaveHow::As(p) | SaveHow::AsSeen(p, _) => self.hit(p),
                _ => self.hit(doc.path.as_deref().unwrap_or(Path::new(""))),
            }
            Ok(Saved::default())
        }
        fn seen(&self, p: &Path) -> Result<Seen, DocError> {
            self.hit(p);
            Ok(Seen::remote(vec![1]))
        }
        fn read_bytes(&self, p: &Path, _: u64) -> Result<(Vec<u8>, Seen), DocError> {
            self.hit(p);
            Ok((b"remote\n".to_vec(), Seen::remote(vec![1])))
        }
        fn read_media(
            &self,
            p: &Path,
            _: u64,
            allow_outside: bool,
        ) -> Result<(Vec<u8>, Seen), DocError> {
            self.hit(p);
            Ok((vec![u8::from(allow_outside)], Seen::remote(vec![1])))
        }
        fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError> {
            self.hit(doc.path.as_deref().unwrap_or(Path::new("")));
            Ok(())
        }
        fn check_doc(&self, doc: &mut Document) -> DiskState {
            self.hit(doc.path.as_deref().unwrap_or(Path::new("")));
            DiskState::InSync
        }
        fn children(&self, _: &Path, dir: &Path, _: bool, _: bool) -> io::Result<Vec<Node>> {
            self.hit(dir);
            Ok(vec![Node {
                path: dir.join("c.txt"),
                kind: NodeKind::File,
                ignored: false,
                depth: 0,
            }])
        }
        fn is_dir(&self, p: &Path) -> bool {
            self.hit(p);
            true
        }
        fn create_file(&self, p: &Path) -> Result<(), FsOpError> {
            self.hit(p);
            Ok(())
        }
        fn create_dir(&self, p: &Path) -> Result<(), FsOpError> {
            self.hit(p);
            Ok(())
        }
        fn rename(&self, from: &Path, _: &Path) -> Result<(), FsOpError> {
            self.hit(from);
            Ok(())
        }
        fn copy(&self, from: &Path, _: &Path) -> Result<(), FsOpError> {
            self.hit(from);
            Ok(())
        }
        fn move_to(&self, from: &Path, dest: &Path) -> Result<PathBuf, FsOpError> {
            self.hit(from);
            Ok(dest.join(from.file_name().unwrap()))
        }
        fn delete(&self, paths: &[PathBuf]) -> BatchResult {
            paths.iter().for_each(|p| self.hit(p));
            paths.iter().map(|p| (p.clone(), Ok(()))).collect()
        }
        fn watcher(&self, _: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError> {
            self.hit(Path::new("<watcher>"));
            Ok(Box::new(NoWatch))
        }
    }

    fn unsupported_doc<T: std::fmt::Debug>(r: Result<T, DocError>) {
        match r {
            Err(DocError::Io(e)) if e.kind() == io::ErrorKind::Unsupported => {}
            other => panic!("expected Unsupported, got {other:?}"),
        }
    }

    fn unsupported_op<T: std::fmt::Debug>(r: Result<T, FsOpError>) {
        match r {
            Err(FsOpError::Io { source, .. }) if source.kind() == io::ErrorKind::Unsupported => {}
            other => panic!("expected Unsupported, got {other:?}"),
        }
    }

    /// Every `PlaceFs` method, called with `foreign` (paths of another place) next to `own`
    /// (paths of this place where a call takes two); each must be refused.
    fn refuses_all(fs: &PlaceFs, foreign: &At, own: &At, doc: &mut Document) {
        unsupported_doc(fs.open_doc(foreign, 1 << 20, true));
        unsupported_doc(fs.seen(foreign));
        unsupported_doc(fs.read_bytes(foreign, 1 << 20));
        unsupported_doc(fs.read_media(foreign, 1 << 20, true));
        unsupported_doc(fs.save_doc(doc, PlaceSave::Checked(foreign)));
        unsupported_doc(fs.save_doc(doc, PlaceSave::As(&foreign.join("new.txt"))));
        let seen = Seen::remote(vec![9]);
        unsupported_doc(fs.save_doc(doc, PlaceSave::OverwriteSeen(foreign, &seen)));
        unsupported_doc(fs.save_doc(doc, PlaceSave::AsSeen(&foreign.join("n.txt"), &seen)));
        unsupported_doc(fs.reload_doc(foreign, doc));
        unsupported_doc(fs.check_doc(foreign, doc));
        let dir = foreign.parent().unwrap();
        let err = fs.children(&dir, &dir, true, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        let own_dir = own.parent().unwrap();
        let err = fs.children(&own_dir, &dir, true, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(!fs.is_dir(&dir));
        unsupported_op(fs.create_file(&foreign.join("made.txt")));
        unsupported_op(fs.create_dir(&foreign.join("made")));
        unsupported_op(fs.rename(foreign, &own.join("r")));
        unsupported_op(fs.rename(own, &foreign.join("r")));
        unsupported_op(fs.copy(foreign, &own.join("c")));
        unsupported_op(fs.copy(own, &foreign.join("c")));
        unsupported_op(fs.move_to(foreign, &own_dir));
        unsupported_op(fs.move_to(own, &dir));
        // One foreign path refuses the whole batch, the own path included.
        let out = fs.delete(&[own.clone(), foreign.clone()]);
        assert_eq!(out.len(), 2);
        for (at, r) in out {
            assert!([own, foreign].contains(&&at));
            unsupported_op(r);
        }
        let (tx, _rx) = mpsc::channel();
        let mut w = fs.watcher(tx).expect("watcher");
        assert!(matches!(
            w.watch(foreign),
            Err(WatchError::Path(_, ref e)) if e.kind() == io::ErrorKind::Unsupported
        ));
        assert!(w.watch_dir(&dir).is_err());
        w.unwatch(foreign);
        w.unwatch_dir(&dir);
    }

    /// Tree of `a.txt` and `sub/` in a temp folder, and its state afterwards.
    fn local_tree() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        fs::write(root.join("a.txt"), "a\n").unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        (d, root)
    }

    fn listing(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out: Vec<_> = fs::read_dir(root)
            .unwrap()
            .map(|e| {
                let p = e.unwrap().path();
                let bytes = fs::read(&p).unwrap_or_default();
                (p, bytes)
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn placefs_refuses_foreign_at() {
        // The local disk, handed server paths that also exist locally: nothing read or written.
        let (_d, root) = local_tree();
        let trash = root.parent().unwrap().join(format!(
            "{}-trash",
            root.file_name().unwrap().to_string_lossy()
        ));
        let local = PlaceFs::Local(Arc::new(LocalFs::with_trash(Box::new(FakeTrash::new(
            trash.clone(),
        )))));
        let before = listing(&root);
        let own = At::new(PlaceId::LOCAL, root.join("a.txt"));
        let mut doc = local.open_doc(&own, 1 << 20, false).unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("typed\n");
        for place in [PlaceId(1), PlaceId(7)] {
            let foreign = At::new(place, root.join("a.txt"));
            refuses_all(&local, &foreign, &own, &mut doc);
        }
        assert_eq!(listing(&root), before);
        assert!(!trash.exists());

        // A server, handed local paths and paths of another server: nothing reaches it.
        let spy = Arc::new(Spy::default());
        let remote = PlaceFs::remote(PlaceId(1), spy.clone()).unwrap();
        let own = At::new(PlaceId(1), "/srv/w/a.txt");
        let mut rdoc =
            Document::from_bytes(Path::new("/srv/w/a.txt"), b"r\n".to_vec(), 1 << 20).unwrap();
        for place in [PlaceId::LOCAL, PlaceId(2)] {
            let foreign = At::new(place, "/srv/w/a.txt");
            refuses_all(&remote, &foreign, &own, &mut rdoc);
        }
        // Only the two `watcher()` calls reached the spy; no path did.
        assert_eq!(
            *spy.paths.lock().unwrap(),
            vec![PathBuf::from("<watcher>"); 2]
        );

        assert_eq!(listing(&root), before);
    }

    #[test]
    fn placefs_refuses_a_document_of_another_place() {
        let (_d, root) = local_tree();
        let p = root.join("a.txt");
        let local = PlaceFs::Local(Arc::new(LocalFs::new()));
        // A server document with a local path: the local place does not save, reload or check it.
        let mut server_doc = Document::from_bytes(&p, b"server\n".to_vec(), 1 << 20).unwrap();
        server_doc.buffer.insert_text("x");
        let at = At::new(PlaceId::LOCAL, &p);
        unsupported_doc(local.save_doc(&mut server_doc, PlaceSave::Checked(&at)));
        unsupported_doc(local.reload_doc(&at, &mut server_doc));
        unsupported_doc(local.check_doc(&at, &mut server_doc));
        // Nor writes it under another local name: Save As checks the document's place too.
        let new = At::new(PlaceId::LOCAL, root.join("new.txt"));
        let seen = local.seen(&new).unwrap();
        unsupported_doc(local.save_doc(&mut server_doc, PlaceSave::As(&new)));
        unsupported_doc(local.save_doc(&mut server_doc, PlaceSave::AsSeen(&new, &seen)));
        assert!(!root.join("new.txt").exists());
        assert_eq!(server_doc.path.as_deref(), Some(p.as_path()));
        // A document of another path is not saved under this one.
        let mut other = local
            .open_doc(
                &At::new(PlaceId::LOCAL, root.join("sub")).join("../a.txt"),
                1 << 20,
                false,
            )
            .unwrap();
        unsupported_doc(local.save_doc(&mut other, PlaceSave::Checked(&at)));
        assert_eq!(fs::read(&p).unwrap(), b"a\n");

        // A local document on a server place: refused before the server sees it.
        let spy = Arc::new(Spy::default());
        let remote = PlaceFs::remote(PlaceId(3), spy.clone()).unwrap();
        let mut local_doc = local.open_doc(&at, 1 << 20, false).unwrap();
        let server_at = At::new(PlaceId(3), &p);
        unsupported_doc(remote.save_doc(&mut local_doc, PlaceSave::Checked(&server_at)));
        unsupported_doc(remote.reload_doc(&server_at, &mut local_doc));
        unsupported_doc(remote.check_doc(&server_at, &mut local_doc));
        // Save As to a server path would leave a local-disk document named like a server file.
        let server_new = At::new(PlaceId(3), "/srv/w/new.txt");
        let token = Seen::remote(vec![1]);
        unsupported_doc(remote.save_doc(&mut local_doc, PlaceSave::As(&server_new)));
        unsupported_doc(remote.save_doc(&mut local_doc, PlaceSave::AsSeen(&server_new, &token)));
        assert_eq!(local_doc.path.as_deref(), Some(p.as_path()));
        assert_eq!(spy.calls(), 0, "{:?}", spy.paths.lock().unwrap());
    }

    #[test]
    fn placefs_own_at_reaches_its_place_and_comes_back_as_at() {
        let (_d, root) = local_tree();
        let local = PlaceFs::Local(Arc::new(LocalFs::new()));
        assert_eq!(local.place(), PlaceId::LOCAL);
        let r = At::new(PlaceId::LOCAL, &root);
        let kids = local.children(&r, &r, true, true).unwrap();
        let names: Vec<_> = kids.iter().map(|n| (n.at.clone(), n.kind)).collect();
        assert_eq!(
            names,
            vec![
                (r.join("sub"), NodeKind::Dir),
                (r.join("a.txt"), NodeKind::File)
            ]
        );
        assert!(local.is_dir(&r.join("sub")));
        let moved = local.move_to(&r.join("a.txt"), &r.join("sub")).unwrap();
        assert_eq!(moved, r.join("sub").join("a.txt"));
        let mut doc = local.open_doc(&moved, 1 << 20, false).unwrap();
        doc.buffer.insert_text("x");
        let seen = local.seen(&moved).unwrap();
        local
            .save_doc(&mut doc, PlaceSave::OverwriteSeen(&moved, &seen))
            .unwrap();
        assert_eq!(fs::read(root.join("sub/a.txt")).unwrap(), b"xa\n");
        assert_eq!(
            local.check_doc(&moved, &mut doc).unwrap(),
            DiskState::InSync
        );

        let spy = Arc::new(Spy::default());
        let remote = PlaceFs::remote(PlaceId(4), spy.clone()).unwrap();
        let s = At::new(PlaceId(4), "/srv/w");
        let kids = remote.children(&s, &s, false, false).unwrap();
        assert_eq!(kids[0].at, s.join("c.txt"));
        assert_eq!(
            remote.move_to(&s.join("c.txt"), &s.join("d")).unwrap(),
            s.join("d").join("c.txt")
        );
        let doc = remote.open_doc(&s.join("c.txt"), 1 << 20, false).unwrap();
        assert_eq!(doc.path.as_deref(), Some(Path::new("/srv/w/c.txt")));
        for allow in [false, true] {
            let (bytes, _) = remote.read_media(&s.join("c.png"), 1 << 20, allow).unwrap();
            assert_eq!(bytes, [u8::from(allow)], "the user's yes is passed on");
        }
        let out = remote.delete(&[s.join("c.txt")]);
        assert_eq!(out[0].0, s.join("c.txt"));
        assert!(out[0].1.is_ok());
        assert_eq!(
            *spy.paths.lock().unwrap(),
            [
                "/srv/w",
                "/srv/w/c.txt",
                "/srv/w/c.txt",
                "/srv/w/c.png",
                "/srv/w/c.png",
                "/srv/w/c.txt"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn local_read_bytes_reads_a_file_and_refuses_a_link_at_the_path() {
        let (_d, root) = local_tree();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "secret\n").unwrap();
        std::os::unix::fs::symlink(&secret, root.join("link.txt")).unwrap();
        let local = LocalFs::new();
        let (bytes, seen) = local.read_bytes(&root.join("a.txt"), 1 << 20).unwrap();
        assert_eq!(bytes, b"a\n");
        assert_eq!(seen, local.seen(&root.join("a.txt")).unwrap());
        match local.read_bytes(&root.join("link.txt"), 1 << 20) {
            Err(DocError::Io(e)) => assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("a link at the path was read: {other:?}"),
        }
    }

    #[test]
    fn local_read_media_follows_a_link_out_of_the_folder() {
        let (_d, root) = local_tree();
        let outside = tempfile::tempdir().unwrap();
        let picture = outside.path().join("p.png");
        fs::write(&picture, b"\x89PNG").unwrap();
        std::os::unix::fs::symlink(&picture, root.join("link.png")).unwrap();
        let local = PlaceFs::Local(Arc::new(LocalFs::new()));
        let link = At::new(PlaceId::LOCAL, root.join("link.png"));
        let (bytes, seen) = local.read_media(&link, 1 << 20, false).unwrap();
        assert_eq!(bytes, b"\x89PNG");
        assert_eq!(seen, local.seen(&link).unwrap());
    }

    #[test]
    fn local_reads_stop_at_the_limit_of_a_file_that_hides_its_size() {
        use std::io::Read;
        const MAX: u64 = 1 << 20;
        // A regular file that says it is empty and holds gigabytes.
        let endless = Path::new("/proc/self/pagemap");
        let mut start = Vec::new();
        let read = fs::File::open(endless).and_then(|f| f.take(MAX + 1).read_to_end(&mut start));
        if !matches!(read, Ok(n) if n as u64 > MAX) {
            eprintln!("skipped: {} gives {read:?} here", endless.display());
            return;
        }
        let (_d, root) = local_tree();
        let link = root.join("p.png");
        std::os::unix::fs::symlink(endless, &link).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let local = LocalFs::new();
            let _ = tx.send(("read_media", local.read_media(&link, MAX, false)));
            let _ = tx.send(("read_bytes", local.read_bytes(endless, MAX)));
        });
        for _ in 0..2 {
            let (call, r) = rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("read past the limit");
            assert!(
                matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::FileTooLarge),
                "{call}: {:?}",
                r.map(|(bytes, _)| bytes.len())
            );
        }
    }

    #[test]
    fn placefs_remote_refuses_the_local_id_and_a_local_file_system() {
        let spy: Arc<dyn WorkspaceFs> = Arc::new(Spy::default());
        assert!(PlaceFs::remote(PlaceId::LOCAL, spy.clone()).is_none());
        let local: Arc<dyn WorkspaceFs> = Arc::new(LocalFs::new());
        assert!(PlaceFs::remote(PlaceId(1), local.clone()).is_none());
        assert!(ServerFs::new(PlaceId(1), local).is_none());
        let fs = PlaceFs::remote(PlaceId(1), spy).unwrap();
        assert_eq!(fs.place(), PlaceId(1));
        assert_eq!(format!("{fs:?}"), "PlaceFs::Remote(1)");
    }

    // ---- the retired fence's cases (S12), each as a per-place check --------------------------
    //
    // The old `tests/fence.rs` armed a process-wide fence and called the local entry points with
    // paths under a local decoy folder. A server path now reaches the local disk only through
    // `PlaceFs`, which refuses every `At` of another place before any I/O: the same decoy, named
    // by server `At`s, must stay unchanged.

    /// Paths, kinds, mtimes and contents under `root`, the root's own mtime included (an entry
    /// created and removed again still changes it).
    fn snapshot(root: &Path) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, std::time::SystemTime, Vec<u8>)>) {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            entries.sort();
            for p in entries {
                let m = fs::symlink_metadata(&p).unwrap();
                let bytes = if m.is_file() {
                    fs::read(&p).unwrap()
                } else {
                    Vec::new()
                };
                out.push((p.clone(), m.modified().unwrap(), bytes));
                if m.is_dir() {
                    walk(&p, out);
                }
            }
        }
        let m = fs::metadata(root).unwrap();
        let mut out = vec![(root.to_path_buf(), m.modified().unwrap(), Vec::new())];
        walk(root, &mut out);
        out
    }

    /// `state/` (a local folder of this machine) and `project/`, the local twin of a server
    /// folder of the same path, with `state/mine.txt`.
    struct Twin {
        _dir: tempfile::TempDir,
        state: PathBuf,
        decoy: PathBuf,
        mine: PathBuf,
    }

    fn twin() -> Twin {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let state = root.join("state");
        let decoy = root.join("project");
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(decoy.join("sub")).unwrap();
        fs::write(decoy.join("a.txt"), "decoy a\n").unwrap();
        fs::write(decoy.join("sub/b.txt"), "decoy b\n").unwrap();
        let mine = state.join("mine.txt");
        fs::write(&mine, "mine\n").unwrap();
        Twin {
            _dir: dir,
            state,
            decoy,
            mine,
        }
    }

    fn local_with_trash(trash: PathBuf) -> PlaceFs {
        PlaceFs::Local(Arc::new(LocalFs::with_trash(Box::new(FakeTrash::new(
            trash,
        )))))
    }

    /// Every file operation, listing, document call and watch of the local place with
    /// `server` (an `At` of a server naming a local path) next to `own` (a local `At`): each
    /// refused as a path of another place.
    fn refuses_server_at(fs: &PlaceFs, server: &At, own: &At) {
        let dir = server.parent().unwrap();
        unsupported_op(fs.create_file(server));
        unsupported_op(fs.create_file(&dir.join("deep/er/new.txt")));
        unsupported_op(fs.create_dir(&dir.join("newdir")));
        unsupported_op(fs.rename(server, &dir.join("renamed.txt")));
        unsupported_op(fs.rename(server, own));
        unsupported_op(fs.rename(own, &dir.join("planted.txt")));
        unsupported_op(fs.copy(server, &dir.join("copy.txt")));
        unsupported_op(fs.copy(server, own));
        unsupported_op(fs.copy(own, &dir.join("planted.txt")));
        unsupported_op(fs.move_to(server, &own.parent().unwrap()));
        unsupported_op(fs.move_to(own, &dir));
        for (_, r) in fs.delete(&[server.clone(), dir.clone()]) {
            unsupported_op(r);
        }
        unsupported_doc(fs.open_doc(server, 1 << 20, false));
        unsupported_doc(fs.open_doc(server, 1 << 20, true));
        unsupported_doc(fs.seen(server));
        unsupported_doc(fs.read_bytes(server, 1 << 20));
        unsupported_doc(fs.read_media(server, 1 << 20, true));
        let err = fs.children(&dir, &dir, true, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        let own_dir = own.parent().unwrap();
        let err = fs.children(&own_dir, &dir, true, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(!fs.is_dir(&dir), "a refused path is not a folder");
        let (tx, _rx) = mpsc::channel();
        let mut w = fs.watcher(tx).unwrap();
        assert!(matches!(
            w.watch(server),
            Err(WatchError::Path(_, ref e)) if e.kind() == io::ErrorKind::Unsupported
        ));
        assert!(matches!(
            w.watch_dir(&dir),
            Err(WatchError::Path(_, ref e)) if e.kind() == io::ErrorKind::Unsupported
        ));
    }

    /// Ports `file_operations_refuse_decoy_paths`, `local_fs_refuses_decoy_paths` and the
    /// listing half of `listing_and_index_refuse_decoy_paths` (vr-fs), and
    /// `watcher_entry_points_refuse_decoy_paths` (vr-core).
    #[test]
    fn placefs_server_ats_leave_the_local_twin_unchanged() {
        let t = twin();
        let trash = t.state.join("trash");
        let local = local_with_trash(trash.clone());
        let own = At::new(PlaceId::LOCAL, &t.mine);
        // A document of the local file and a version taken before, as an open tab holds them.
        let a = At::new(PlaceId::LOCAL, t.decoy.join("a.txt"));
        let mut doc = local.open_doc(&a, 1 << 20, false).unwrap();
        doc.buffer.insert_text("typed");
        let seen = local.seen(&a).unwrap();
        let before = snapshot(&t.decoy);
        for place in [PlaceId(1), PlaceId(5)] {
            let server = At::new(place, t.decoy.join("a.txt"));
            refuses_server_at(&local, &server, &own);
            refuses_server_at(&local, &At::new(place, t.decoy.join("sub")), &own);
            // The local document saved, reloaded or checked under the server's name.
            unsupported_doc(local.save_doc(&mut doc, PlaceSave::Checked(&server)));
            unsupported_doc(local.save_doc(&mut doc, PlaceSave::OverwriteSeen(&server, &seen)));
            unsupported_doc(local.save_doc(&mut doc, PlaceSave::As(&server.join("../new.txt"))));
            unsupported_doc(local.save_doc(&mut doc, PlaceSave::AsSeen(&server, &seen)));
            unsupported_doc(local.reload_doc(&server, &mut doc));
            unsupported_doc(local.check_doc(&server, &mut doc));
        }
        assert_eq!(fs::read_to_string(&t.mine).unwrap(), "mine\n");
        assert!(!trash.exists(), "nothing was trashed");
        assert_eq!(doc.path.as_deref(), Some(t.decoy.join("a.txt").as_path()));
        assert_eq!(snapshot(&t.decoy), before, "the decoy is unchanged");
    }

    /// Ports `local_fs_through_a_folder_link_is_refused` and
    /// `a_symlinked_folder_in_an_allowed_dir_cannot_lead_out` (vr-fs),
    /// `watching_a_symlink_in_an_allowed_dir_that_leads_out_is_refused` and
    /// `watch_dirs_refuses_a_symlink_in_an_allowed_dir_that_leads_out` (vr-core): a server
    /// path through a local folder link follows nothing; the link itself stays a local entry
    /// that the local place renames and trashes as a link.
    #[test]
    fn placefs_server_ats_through_local_links_follow_nothing() {
        let t = twin();
        let link = t.state.join("project-link");
        std::os::unix::fs::symlink(&t.decoy, &link).unwrap();
        let file_link = t.state.join("a-link.txt");
        std::os::unix::fs::symlink(t.decoy.join("a.txt"), &file_link).unwrap();
        let trash = t.state.join("trash");
        let local = local_with_trash(trash);
        let own = At::new(PlaceId::LOCAL, &t.mine);
        let before = snapshot(&t.decoy);
        for p in [
            link.join("a.txt"),
            link.join("sub/b.txt"),
            link.join("sub"),
            file_link.clone(),
        ] {
            refuses_server_at(&local, &At::new(PlaceId(2), &p), &own);
        }
        let server_link = At::new(PlaceId(2), &link);
        let err = local
            .children(&server_link, &server_link, true, true)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert_eq!(snapshot(&t.decoy), before, "the decoy is unchanged");

        // The link as a local entry: renamed and trashed as a link, the decoy untouched.
        let renamed = At::new(PlaceId::LOCAL, t.state.join("renamed-link"));
        local
            .rename(&At::new(PlaceId::LOCAL, &link), &renamed)
            .unwrap();
        assert!(local.delete(std::slice::from_ref(&renamed))[0].1.is_ok());
        assert_eq!(fs::read_to_string(&t.mine).unwrap(), "mine\n");
        assert_eq!(snapshot(&t.decoy), before, "the decoy is unchanged");
    }

    /// Ports `relative_and_parent_paths_are_refused` (vr-fs): a relative or `..` path of a
    /// server is still that server's; nothing lands relative to this process's cwd.
    #[test]
    fn placefs_server_relative_and_parent_ats_are_refused() {
        let t = twin();
        let local = local_with_trash(t.state.join("trash"));
        let own = At::new(PlaceId::LOCAL, &t.mine);
        let before = snapshot(&t.decoy);
        let through_parent = t.state.join("../project/a.txt");
        for p in [
            Path::new("rel.txt"),
            Path::new("./rel.txt"),
            through_parent.as_path(),
        ] {
            let server = At::new(PlaceId(3), p);
            unsupported_op(local.create_file(&server));
            unsupported_op(local.create_dir(&server));
            unsupported_op(local.rename(&server, &own));
            unsupported_op(local.copy(&server, &own));
            unsupported_op(local.move_to(&server, &own.parent().unwrap()));
            for (_, r) in local.delete(std::slice::from_ref(&server)) {
                unsupported_op(r);
            }
            unsupported_doc(local.open_doc(&server, 1 << 20, false));
            assert!(!local.is_dir(&server));
        }
        let up = At::new(PlaceId(3), t.state.join("../project"));
        assert_eq!(
            local.children(&up, &up, true, true).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert!(!Path::new("rel.txt").exists());
        assert_eq!(snapshot(&t.decoy), before);
    }

    /// Ports `allowed_dirs_keep_working_while_armed` and the index half of
    /// `listing_and_index_refuse_decoy_paths` (vr-fs): beside a server place, the local place
    /// and the go-to-file walk (fed only LOCAL's folders by vr-ide) work as before.
    #[test]
    fn placefs_local_keeps_working_beside_a_server_place() {
        let t = twin();
        let spy = Arc::new(Spy::default());
        let server = PlaceFs::remote(PlaceId(1), spy.clone()).unwrap();
        let local = local_with_trash(t.state.join(".trash"));
        let s = At::new(PlaceId::LOCAL, &t.state);
        local.create_file(&s.join("a/b.txt")).unwrap();
        local.create_dir(&s.join("d")).unwrap();
        local
            .rename(&s.join("a/b.txt"), &s.join("a/c.txt"))
            .unwrap();
        local.copy(&s.join("a"), &s.join("a2")).unwrap();
        assert_eq!(
            local.move_to(&s.join("a2"), &s.join("d")).unwrap(),
            s.join("d/a2")
        );
        assert!(local.is_dir(&s.join("d")));
        let names: Vec<At> = local
            .children(&s, &s, false, false)
            .unwrap()
            .into_iter()
            .map(|n| n.at)
            .collect();
        assert_eq!(names, [s.join("a"), s.join("d"), s.join("mine.txt")]);
        let c = s.join("a/c.txt");
        let mut doc = local.open_doc(&c, 1 << 20, false).unwrap();
        doc.buffer.insert_text("x");
        let seen = local.seen(&c).unwrap();
        local
            .save_doc(&mut doc, PlaceSave::OverwriteSeen(&c, &seen))
            .unwrap();
        assert_eq!(fs::read_to_string(t.state.join("a/c.txt")).unwrap(), "x");
        assert!(local.delete(&[s.join("a")])[0].1.is_ok());
        let (tx, _rx) = mpsc::channel();
        let mut w = local.watcher(tx).unwrap();
        w.watch_dir(&s).unwrap();
        w.watch(&s.join("mine.txt")).unwrap();

        let (tx, rx) = mpsc::channel();
        vr_fs::FileIndex::build_roots(vec![(t.state.join("d"), String::new())], tx)
            .join()
            .unwrap();
        let files = rx.try_iter().find_map(|m| match m {
            vr_fs::IndexMsg::Ready(i) => Some(i.files().to_vec()),
            _ => None,
        });
        assert_eq!(files, Some(vec![PathBuf::from("a2/c.txt")]));
        assert_eq!(spy.calls(), 0, "the server place saw none of it");
        // The server place still answers its own paths.
        assert!(server.is_dir(&At::new(PlaceId(1), "/srv/w")));
    }
}
