//! Decoy tests for the remote fence (SEC-R8) in vr-fs: every fenced entry point (file
//! operations, both trashes, `Tree::children`, the file index walk and every `LocalFs`
//! method) is called with a path beneath a local decoy folder while the fence is armed; all
//! refuse, relative and `..` paths refuse, a symlink in an allowed folder cannot lead out of
//! it, and the decoy is unchanged.
//!
//! The fence is process-global, so it is armed only here, in this test binary of its own; the
//! tests take `LOCK` so that only one of them has it armed at a time.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard, Once};
use std::time::SystemTime;

use vr_core::{DiskState, DocError, Document, WatchError, fence};
use vr_fs::ops::{self, FakeTrash, FsOpError, SystemTrash, Trash};
use vr_fs::place::{LocalFs, SaveHow, WorkspaceFs};
use vr_fs::{FileIndex, IndexMsg, Tree};

static LOCK: Mutex<()> = Mutex::new(());
static TRASH_HOME: Once = Once::new();

/// Leaves the fence off and out of trap mode however the test ends. Declared after the
/// fixture, so it drops first, while the fixture still holds `LOCK`.
struct Armed;

impl Drop for Armed {
    fn drop(&mut self) {
        fence::set_trap(false);
        fence::disarm();
    }
}

/// The process cwd moved into the fixture folder for the test and moved back on drop, so a
/// relative path that got past a broken fence lands in the temp folder, not in the crate.
struct Cwd(PathBuf);

impl Cwd {
    fn enter(dir: &Path) -> Self {
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Cwd(prev)
    }
}

impl Drop for Cwd {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
}

/// Holds `LOCK` for the whole test, setup included: another test's armed fence would refuse
/// the setup's own writes. `_cwd` is first so it drops while `LOCK` is held and before the
/// folder is removed.
struct Fx {
    _cwd: Cwd,
    _lock: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    allowed: PathBuf,
    decoy: PathBuf,
}

fn fixture() -> Fx {
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // A system trash call that got past the fence must not reach the user's real trash.
    TRASH_HOME.call_once(|| {
        let home = std::env::temp_dir().join(format!("vr-fs-fence-trash-{}", std::process::id()));
        // SAFETY: set once, under LOCK, which every test of this binary holds before it runs
        // any code, so no other thread reads the environment meanwhile.
        unsafe { std::env::set_var("XDG_DATA_HOME", home) };
    });
    let dir = tempfile::tempdir().unwrap();
    let allowed = dir.path().join("state");
    let decoy = dir.path().join("project");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(decoy.join("sub")).unwrap();
    fs::write(decoy.join("a.txt"), "decoy a\n").unwrap();
    fs::write(decoy.join("sub/b.txt"), "decoy b\n").unwrap();
    fs::write(decoy.join(".gitignore"), "*.log\n").unwrap();
    Fx {
        _cwd: Cwd::enter(dir.path()),
        _lock: lock,
        _dir: dir,
        allowed,
        decoy,
    }
}

fn arm(fx: &Fx) -> Armed {
    fence::arm(vec![fx.allowed.clone()]);
    Armed
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// Paths, sizes, mtimes and contents of everything under `root`.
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
    // The folder's own mtime too: an entry created and removed again changes it.
    let m = fs::metadata(root).unwrap();
    out.insert(root.to_path_buf(), (0, m.modified().unwrap(), Vec::new()));
    walk(root, &mut out);
    out
}

fn is_violation(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported && e.to_string() == fence::VIOLATION
}

#[track_caller]
fn fenced_op<T: std::fmt::Debug>(r: Result<T, FsOpError>) {
    match r {
        Err(FsOpError::Io { source, .. }) if is_violation(&source) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

#[track_caller]
fn fenced_io<T: std::fmt::Debug>(r: io::Result<T>) {
    match r {
        Err(e) if is_violation(&e) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

#[track_caller]
fn fenced_doc<T: std::fmt::Debug>(r: Result<T, DocError>) {
    match r {
        Err(DocError::Io(e)) if is_violation(&e) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

#[track_caller]
fn fenced_watch(r: Result<(), WatchError>) {
    match r {
        Err(WatchError::Path(_, e)) if is_violation(&e) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

#[track_caller]
fn fenced_batch(results: &[(PathBuf, Result<(), FsOpError>)], n: usize) {
    assert_eq!(results.len(), n);
    for (p, r) in results {
        match r {
            Err(FsOpError::Io { source, .. }) if is_violation(source) => {}
            other => panic!("{p:?}: expected a fence refusal, got {other:?}"),
        }
    }
}

/// The index walk's answer: `Err` with the message, or the files found.
fn index(roots: Vec<(PathBuf, String)>) -> Result<Vec<PathBuf>, String> {
    let (tx, rx) = mpsc::channel();
    FileIndex::build_roots(roots, tx).join().unwrap();
    for msg in rx.try_iter() {
        match msg {
            IndexMsg::Ready(i) => return Ok(i.files().to_vec()),
            IndexMsg::Error(e) => return Err(e),
            IndexMsg::Progress(_) => {}
        }
    }
    panic!("the walk sent no answer");
}

fn fake_trash(fx: &Fx) -> FakeTrash {
    FakeTrash::new(fx.allowed.join("trash"))
}

#[test]
fn file_operations_refuse_decoy_paths() {
    let fx = fixture();
    let (a, sub) = (fx.decoy.join("a.txt"), fx.decoy.join("sub"));
    let mine = fx.allowed.join("mine.txt");
    fs::write(&mine, "mine\n").unwrap();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);

    fenced_op(ops::create_file(&fx.decoy.join("new.txt")));
    fenced_op(ops::create_file(&fx.decoy.join("deep/er/new.txt")));
    fenced_op(ops::create_dir(&fx.decoy.join("newdir")));
    fenced_op(ops::rename(&a, &fx.decoy.join("renamed.txt")));
    fenced_op(ops::rename(&a, &fx.allowed.join("took.txt")));
    fenced_op(ops::rename(&mine, &fx.decoy.join("planted.txt")));
    fenced_op(ops::copy(&a, &fx.decoy.join("copy.txt")));
    fenced_op(ops::copy(&sub, &fx.allowed.join("sub-copy")));
    fenced_op(ops::copy(&mine, &fx.decoy.join("planted.txt")));
    fenced_op(ops::move_to(&a, &fx.allowed));
    fenced_op(ops::move_to(&mine, &fx.decoy));
    fenced_batch(&SystemTrash.trash(&[a.clone(), sub.clone()]), 2);
    fenced_batch(&ops::trash(std::slice::from_ref(&a)), 1);
    fenced_batch(&fake_trash(&fx).trash(&[a.clone(), sub.clone()]), 2);

    assert_eq!(fs::read_to_string(&mine).unwrap(), "mine\n");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn listing_and_index_refuse_decoy_paths() {
    let fx = fixture();
    let _armed = arm(&fx);
    fenced_io(Tree::new(&fx.decoy, true, true).children(&fx.decoy));
    fenced_io(Tree::new(&fx.decoy, true, true).children(&fx.decoy.join("sub")));
    let one = index(vec![(fx.decoy.clone(), String::new())]).unwrap_err();
    assert!(one.contains(fence::VIOLATION), "{one}");
    // Several roots: the decoy is skipped, an allowed root is still indexed.
    fs::write(fx.allowed.join("own.toml"), "x").unwrap();
    let two = index(vec![
        (fx.decoy.clone(), "decoy".into()),
        (fx.allowed.clone(), "state".into()),
    ])
    .unwrap();
    assert_eq!(two, [PathBuf::from("state/own.toml")]);
}

#[test]
fn local_fs_refuses_decoy_paths() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    // A document and a version taken before the window turned remote.
    let mut doc = Document::open(&a, 1 << 20).unwrap();
    let place = LocalFs::with_trash(Box::new(fake_trash(&fx)));
    let seen = place.seen(&a).unwrap();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);

    fenced_doc(place.open_doc(&a, 1 << 20, false));
    fenced_doc(place.open_doc(&a, 1 << 20, true));
    fenced_doc(place.seen(&a));
    fenced_doc(place.save_doc(&mut doc, SaveHow::Checked));
    fenced_doc(place.save_doc(&mut doc, SaveHow::OverwriteSeen(&seen)));
    fenced_doc(place.save_doc(&mut doc, SaveHow::As(&fx.decoy.join("new.txt"))));
    fenced_doc(place.save_doc(&mut doc, SaveHow::AsSeen(&a, &seen)));
    fenced_doc(place.reload_doc(&mut doc));
    // The fence error keeps the state the document had: the decoy is never read to say "in sync".
    doc.set_disk_state(DiskState::ChangedOnDisk);
    assert_eq!(place.check_doc(&mut doc), DiskState::ChangedOnDisk);
    fenced_io(place.children(&fx.decoy, &fx.decoy, true, true));
    assert!(!place.is_dir(&fx.decoy), "a refused path is not a folder");
    fenced_op(place.create_file(&fx.decoy.join("new.txt")));
    fenced_op(place.create_dir(&fx.decoy.join("newdir")));
    fenced_op(place.rename(&a, &fx.decoy.join("b.txt")));
    fenced_op(place.copy(&a, &fx.decoy.join("c.txt")));
    fenced_op(place.move_to(&a, &fx.decoy.join("sub")));
    fenced_batch(&place.delete(&[a.clone(), fx.decoy.join("sub")]), 2);
    let (tx, _rx) = mpsc::channel();
    let mut w = place.watcher(tx).unwrap();
    fenced_watch(w.watch(&a));
    fenced_watch(w.watch_dir(&fx.decoy));
    assert_eq!(w.watch_dirs(std::slice::from_ref(&fx.decoy)).len(), 1);

    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn local_fs_through_a_folder_link_is_refused() {
    let fx = fixture();
    let link = fx.allowed.join("link");
    symlink(&fx.decoy, &link).unwrap();
    let a = link.join("a.txt");
    let place = LocalFs::with_trash(Box::new(fake_trash(&fx)));
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);

    fenced_doc(place.open_doc(&a, 1 << 20, false));
    fenced_doc(place.seen(&a));
    let mut doc = Document::untitled();
    fenced_doc(place.save_doc(&mut doc, SaveHow::As(&link.join("saved_as.txt"))));
    fenced_io(place.children(&link, &link, true, true));
    assert!(!place.is_dir(&link));
    fenced_op(place.create_file(&link.join("new.txt")));
    fenced_op(place.copy(&a, &fx.allowed.join("c.txt")));
    let (tx, _rx) = mpsc::channel();
    let mut w = place.watcher(tx).unwrap();
    fenced_watch(w.watch_dir(&link));
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn relative_and_parent_paths_are_refused() {
    let fx = fixture();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    let through_parent = fx.allowed.join("../project/a.txt");
    let place = LocalFs::with_trash(Box::new(fake_trash(&fx)));
    for p in [
        Path::new("rel.txt"),
        Path::new("./rel.txt"),
        through_parent.as_path(),
    ] {
        fenced_op(ops::create_file(p));
        fenced_op(ops::create_dir(p));
        fenced_op(ops::rename(p, &fx.allowed.join("x")));
        fenced_op(ops::copy(p, &fx.allowed.join("x")));
        fenced_op(ops::move_to(p, &fx.allowed));
        fenced_batch(&place.delete(&[p.to_path_buf()]), 1);
        fenced_doc(place.open_doc(p, 1 << 20, false));
        assert!(!place.is_dir(p));
    }
    fenced_io(Tree::new(&fx.allowed, true, true).children(&fx.allowed.join("../project")));
    assert!(!Path::new("rel.txt").exists());
    assert_eq!(snapshot(&fx.decoy), before);
}

#[test]
fn a_symlinked_folder_in_an_allowed_dir_cannot_lead_out() {
    let fx = fixture();
    let link = fx.allowed.join("project-link");
    symlink(&fx.decoy, &link).unwrap();
    let mine = fx.allowed.join("mine.txt");
    fs::write(&mine, "mine\n").unwrap();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    let place = LocalFs::with_trash(Box::new(fake_trash(&fx)));

    fenced_op(ops::create_file(&link.join("new.txt")));
    fenced_op(ops::create_dir(&link.join("new")));
    fenced_op(ops::rename(
        &link.join("a.txt"),
        &fx.allowed.join("took.txt"),
    ));
    fenced_op(ops::rename(&mine, &link.join("planted.txt")));
    fenced_op(ops::copy(&mine, &link.join("planted.txt")));
    fenced_op(ops::move_to(&mine, &link));
    fenced_op(ops::move_to(&mine, &link.join("sub")));
    fenced_batch(&place.delete(&[link.join("a.txt")]), 1);
    fenced_io(Tree::new(&fx.allowed, true, true).children(&link));
    fenced_io(Tree::new(&link, true, true).children(&link));
    let walked = index(vec![(link.clone(), String::new())]).unwrap_err();
    assert!(walked.contains(fence::VIOLATION), "{walked}");

    // The link itself is an entry of the allowed folder: it may be renamed or trashed as a link.
    place
        .rename(&link, &fx.allowed.join("renamed-link"))
        .unwrap();
    assert!(
        place.delete(&[fx.allowed.join("renamed-link")])[0]
            .1
            .is_ok()
    );
    assert_eq!(fs::read_to_string(&mine).unwrap(), "mine\n");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn allowed_dirs_keep_working_while_armed() {
    let fx = fixture();
    let _armed = arm(&fx);
    let place = LocalFs::with_trash(Box::new(FakeTrash::new(fx.allowed.join(".trash"))));
    let s = &fx.allowed;
    place.create_file(&s.join("a/b.txt")).unwrap();
    place.create_dir(&s.join("d")).unwrap();
    place
        .rename(&s.join("a/b.txt"), &s.join("a/c.txt"))
        .unwrap();
    place.copy(&s.join("a"), &s.join("a2")).unwrap();
    assert_eq!(
        place.move_to(&s.join("a2"), &s.join("d")).unwrap(),
        s.join("d/a2")
    );
    assert!(place.is_dir(&s.join("d")));
    let names: Vec<String> = place
        .children(s, s, false, false)
        .unwrap()
        .iter()
        .map(|n| n.name())
        .collect();
    assert_eq!(names, ["a", "d"]);
    let mut doc = place.open_doc(&s.join("a/c.txt"), 1 << 20, false).unwrap();
    doc.buffer.insert_text("x");
    place.save_doc(&mut doc, SaveHow::Checked).unwrap();
    assert_eq!(fs::read_to_string(s.join("a/c.txt")).unwrap(), "x");
    assert!(place.delete(&[s.join("a")])[0].1.is_ok());
    assert_eq!(
        index(vec![(s.join("d"), String::new())]).unwrap(),
        [PathBuf::from("a2/c.txt")]
    );
    let (tx, _rx) = mpsc::channel();
    let mut w = place.watcher(tx).unwrap();
    w.watch_dir(s).unwrap();
    assert!(w.watch_dirs(&[s.join("d")]).is_empty());
}

#[test]
fn trap_mode_panics_on_a_file_operation() {
    let fx = fixture();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    fence::set_trap(true);
    let caught = std::panic::catch_unwind(|| ops::create_file(&fx.decoy.join("new.txt")));
    let msg = caught.expect_err("trap mode panics");
    let msg = msg.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains(fence::VIOLATION), "{msg}");
    fence::set_trap(false);
    assert_eq!(snapshot(&fx.decoy), before);
}
