//! The per-place checks of vr-core that replace the retired process fence (S12, SEC-S1).
//!
//! A server path reaches vr-core only as a document the server's bytes made
//! (`Backing::External`, every local disk method `NotLocal` before any I/O) or as an `At` of
//! its place, which never becomes a `LocalPath`. Each case names the fence case it ports
//! (old `tests/fence.rs`); a local twin of the server path ("the decoy") must stay unchanged.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

use vr_core::place::{At, PlaceId};
use vr_core::{DiskState, DiskVersion, DocError, Document, Watcher, motion, safe_replace};

/// `state/` (vr-ide's own folder in the fence days, now just a local folder) and `project/`,
/// the local twin of a server folder of the same path.
struct Fx {
    dir: tempfile::TempDir,
    local: PathBuf,
    decoy: PathBuf,
}

fn fixture() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("state");
    let decoy = dir.path().join("project");
    fs::create_dir_all(&local).unwrap();
    fs::create_dir_all(decoy.join("sub")).unwrap();
    fs::write(decoy.join("a.txt"), "decoy a\n").unwrap();
    fs::write(decoy.join("sub/b.txt"), "decoy b\n").unwrap();
    Fx { dir, local, decoy }
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// Paths, sizes, mtimes and contents of everything under `root` (temp files of a save
/// included, so a write that started and was cleaned up still shows in the mtime).
fn snapshot(root: &Path) -> Snapshot {
    fn walk(dir: &Path, out: &mut Snapshot) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            let content = if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            out.insert(p.clone(), (m.len(), m.modified().unwrap(), content));
            if m.is_dir() {
                walk(&p, out);
            }
        }
    }
    let mut out = Snapshot::new();
    walk(root, &mut out);
    out
}

fn not_local<T: std::fmt::Debug>(r: Result<T, DocError>) {
    match r {
        Err(DocError::NotLocal) => {}
        other => panic!("expected NotLocal, got {other:?}"),
    }
}

fn type_at_end(doc: &mut Document, s: &str) {
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

/// A document of the server file at `path`: the server's bytes, edited.
fn server_doc(path: &Path) -> Document {
    let mut doc = Document::from_bytes(path, b"server\n".to_vec(), 1 << 20).unwrap();
    type_at_end(&mut doc, "typed");
    doc
}

/// Every local disk method of a server document, with Save As to `targets`.
fn refuses_every_disk_method(doc: &mut Document, targets: &[PathBuf], seen: &DiskVersion) {
    not_local(doc.save());
    not_local(doc.save_overwrite());
    not_local(doc.save_overwrite_seen(seen));
    not_local(doc.reload());
    not_local(doc.disk_version());
    for t in targets {
        // Typed as this disk's path: the document's backing alone refuses it.
        let t = At::new(PlaceId::LOCAL, t).local().unwrap();
        not_local(doc.save_as_local(&t));
        not_local(doc.save_as_seen_local(&t, seen));
    }
    // check_disk keeps the state the server side set instead of reading the local twin.
    doc.set_disk_state(DiskState::ChangedOnDisk);
    assert_eq!(doc.check_disk(), DiskState::ChangedOnDisk);
}

/// Ports `document_entry_points_refuse_decoy_paths` and
/// `safe_replace_write_functions_refuse_decoy_targets`: a server document whose path also
/// names a local file reaches neither the file nor a temp file or swap next to it.
#[test]
fn server_document_never_touches_its_local_twin() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    let seen = DiskVersion::of_local(&At::new(PlaceId::LOCAL, &a).local().unwrap()).unwrap();
    let before = snapshot(&fx.decoy);
    let mut doc = server_doc(&a);
    refuses_every_disk_method(&mut doc, &[a.clone(), fx.decoy.join("new.txt")], &seen);
    assert_eq!(doc.path.as_deref(), Some(a.as_path()));
    assert_eq!(doc.buffer.text().to_string(), "server\ntyped");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

/// Ports `relative_and_parent_paths_are_refused`: a relative, empty or `..` path of a server
/// is still that server's (no `LocalPath` comes of it), and a server document saved under such
/// a name writes nothing relative to this process's cwd.
#[test]
fn server_relative_and_parent_paths_stay_on_the_server() {
    let fx = fixture();
    let before = snapshot(&fx.decoy);
    let through_parent = fx.local.join("../project/a.txt");
    for p in [
        Path::new("a.txt"),
        Path::new("./a.txt"),
        Path::new(""),
        through_parent.as_path(),
    ] {
        for place in [PlaceId(1), PlaceId(9)] {
            let at = At::new(place, p);
            assert!(at.local().is_none(), "{at:?}");
            assert!(at.join("x").local().is_none(), "{at:?}");
            assert!(at.parent().is_none_or(|d| d.local().is_none()), "{at:?}");
        }
    }
    let mut doc = server_doc(Path::new("relative.txt"));
    let seen = DiskVersion::of_local(
        &At::new(PlaceId::LOCAL, fx.dir.path().join("absent"))
            .local()
            .unwrap(),
    )
    .unwrap();
    refuses_every_disk_method(
        &mut doc,
        &[PathBuf::from("rel-new.txt"), through_parent.clone()],
        &seen,
    );
    assert!(!Path::new("relative.txt").exists());
    assert!(!Path::new("rel-new.txt").exists());
    assert_eq!(snapshot(&fx.decoy), before);
}

/// Ports `allowed_dirs_keep_working_while_armed`, `disarm_restores_local_access` and
/// `safe_replace_keeps_working_inside_allowed_dirs`: beside a server document of the same
/// path, local documents, watches and safe replaces keep working; there is no process-wide
/// switch to turn back.
#[test]
fn local_io_keeps_working_beside_a_server_document() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    let mut server = server_doc(&a);
    not_local(server.save());

    let lp = At::new(PlaceId::LOCAL, &a).local().unwrap();
    let mut doc = Document::open_local(&lp, 1 << 20).unwrap();
    type_at_end(&mut doc, "local\n");
    doc.save().unwrap();
    assert_eq!(fs::read_to_string(&a).unwrap(), "decoy a\nlocal\n");
    doc.reload().unwrap();
    assert_eq!(doc.check_disk(), DiskState::InSync);
    let new = At::new(PlaceId::LOCAL, fx.local.join("new.txt"))
        .local()
        .unwrap();
    let mut untitled = Document::untitled();
    type_at_end(&mut untitled, "n");
    untitled.save_as_local(&new).unwrap();
    assert_eq!(fs::read_to_string(new.as_path()).unwrap(), "n");

    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    w.watch(&a).unwrap();
    w.watch_dir(&fx.decoy).unwrap();
    assert!(w.watch_dirs(&[fx.decoy.join("sub")]).is_empty());

    let tmp = fx.local.join("ours.tmp");
    let target = fx.local.join("t.txt");
    fs::write(&tmp, "new\n").unwrap();
    assert!(safe_replace::create_if_absent(&tmp, &target).unwrap());
    fs::write(&tmp, "newer\n").unwrap();
    let (mut t1, mut t2, mut t3) = (
        |_: &Path| Ok(true),
        |_: &Path| Ok(true),
        |_: &Path| Ok(true),
    );
    let outcome = safe_replace::replace_if_unchanged(
        &tmp,
        &target,
        safe_replace::Checks {
            target_unchanged: &mut t1,
            holds_expected: &mut t2,
            holds_ours: &mut t3,
        },
        &mut |x, y| safe_replace::exchange_files(x, y),
        &mut |_| {},
    )
    .unwrap();
    assert!(
        matches!(outcome, safe_replace::Outcome::Replaced),
        "{outcome:?}"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "newer\n");
    // The server document is still refused afterwards.
    not_local(server.save_overwrite());
}

/// `local/link` -> the decoy folder.
fn folder_link(fx: &Fx) -> PathBuf {
    let link = fx.local.join("link");
    symlink(&fx.decoy, &link).unwrap();
    link
}

/// Ports `write_through_a_symlink_in_an_allowed_dir_is_refused`,
/// `document_through_a_folder_link_is_refused` and
/// `safe_replace_through_a_folder_link_is_refused`: a server path that names a local file
/// link or a path through a local folder link follows no link here; nothing it leads to is
/// read or written.
#[test]
fn server_paths_through_local_links_follow_nothing() {
    let fx = fixture();
    let file_link = fx.local.join("a-link.txt");
    symlink(fx.decoy.join("a.txt"), &file_link).unwrap();
    let link = folder_link(&fx);
    let tmp = fx.local.join("ours.tmp");
    fs::write(&tmp, "ours\n").unwrap();
    let seen = DiskVersion::of_local(&At::new(PlaceId::LOCAL, &tmp).local().unwrap()).unwrap();
    let before = snapshot(&fx.decoy);
    let local_before = snapshot(&fx.local);

    for p in [
        file_link.clone(),
        link.join("a.txt"),
        link.join("sub/b.txt"),
    ] {
        assert!(At::new(PlaceId(1), &p).local().is_none());
        let mut doc = server_doc(&p);
        refuses_every_disk_method(
            &mut doc,
            &[
                link.join("saved_as.txt"),
                link.join("sub/new/deeper.txt"),
                link.join("a.txt"),
            ],
            &seen,
        );
    }
    assert_eq!(fs::read_to_string(&tmp).unwrap(), "ours\n");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
    assert_eq!(snapshot(&fx.local), local_before, "no temp file, no swap");
}

/// Ports `a_dangling_link_in_an_allowed_dir_is_refused`: a server document saved under a
/// name that is a dangling local link creates nothing where the link leads.
#[test]
fn server_document_under_a_dangling_local_link_creates_nothing() {
    let fx = fixture();
    let dangling = fx.local.join("dangling");
    symlink(fx.decoy.join("missing"), &dangling).unwrap();
    let before = snapshot(&fx.decoy);
    let mut doc = server_doc(&dangling);
    let seen = DiskVersion::of_local(
        &At::new(PlaceId::LOCAL, fx.local.join("absent"))
            .local()
            .unwrap(),
    )
    .unwrap();
    refuses_every_disk_method(&mut doc, &[dangling.join("x.txt"), dangling.clone()], &seen);
    assert!(!fx.decoy.join("missing").exists());
    assert_eq!(snapshot(&fx.decoy), before);
}

/// Ports `resolved_checks_pass_inside_allowed_dirs` and
/// `an_allowed_dir_given_through_a_symlink_can_still_be_watched`: local paths through local
/// links are ordinary local I/O.
#[test]
fn local_paths_through_local_links_work() {
    let fx = fixture();
    let inner = fx.local.join("inner");
    fs::create_dir(&inner).unwrap();
    let inner_link = fx.local.join("inner-link");
    symlink(&inner, &inner_link).unwrap();
    let mut doc = Document::untitled();
    type_at_end(&mut doc, "x");
    let via = At::new(PlaceId::LOCAL, inner_link.join("via-link.txt"))
        .local()
        .unwrap();
    doc.save_as_local(&via).unwrap();
    assert_eq!(fs::read_to_string(inner.join("via-link.txt")).unwrap(), "x");

    let home_link = fx.dir.path().join("home-link");
    symlink(&fx.local, &home_link).unwrap();
    fs::write(fx.local.join("config.toml"), "a = 1\n").unwrap();
    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    w.watch(&home_link.join("config.toml")).unwrap();
    w.watch_dir(&home_link).unwrap();
}
