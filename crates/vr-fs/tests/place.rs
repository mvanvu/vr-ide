//! `LocalFs` is pure delegation: on twin folders, each call through it leaves the same bytes,
//! modes, listings and errors as the call a local window made before. The conformance suite
//! itself runs on `LocalFs` in `place::tests`.

mod place {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;

    use vr_core::{DiskVersion, Document, Watcher, motion};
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
            let mut direct = Document::open(&t.a.join(rel), 1 << 20).unwrap();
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
                        DiskVersion::of_path(&t.a.join(rel)).unwrap(),
                        place.seen(&t.b.join(rel)).unwrap(),
                    );
                    (
                        direct.save_overwrite_seen(&va),
                        place.save_doc(&mut through, SaveHow::OverwriteSeen(&vb)),
                    )
                }
                2 => (
                    direct.save_as(&t.a.join("y.txt")),
                    place.save_doc(&mut through, SaveHow::As(&t.b.join("y.txt"))),
                ),
                _ => {
                    let (va, vb) = (
                        DiskVersion::of_path(&t.a.join("z.txt")).unwrap(),
                        place.seen(&t.b.join("z.txt")).unwrap(),
                    );
                    (
                        direct.save_as_seen(&t.a.join("z.txt"), &va),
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
        let mut direct = Document::open(&t.a.join("x.txt"), 1 << 20).unwrap();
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
