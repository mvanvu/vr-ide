//! Decoy tests for the remote fence (SEC-R8): every fenced vr-core entry point is called with a
//! path beneath a local decoy folder while the fence is armed; all refuse, relative and `..`
//! paths refuse, and the decoy is unchanged.
//!
//! The fence is process-global, so it is armed only here, in this test binary of its own; the
//! tests take `LOCK` so that only one of them has it armed at a time.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use vr_core::{
    DiskStamp, DiskState, DiskVersion, DocError, Document, WatchError, Watcher, create_temp, fence,
    motion,
};

static LOCK: Mutex<()> = Mutex::new(());

/// Leaves the fence off and out of trap mode however the test ends. Declared after the
/// fixture, so it drops first, while the fixture still holds `LOCK`.
struct Armed;

impl Drop for Armed {
    fn drop(&mut self) {
        fence::set_trap(false);
        fence::disarm();
    }
}

/// Holds `LOCK` for the whole test, setup included: another test's armed fence would refuse
/// the setup's own writes.
struct Fx {
    _lock: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    allowed: PathBuf,
    decoy: PathBuf,
}

fn fixture() -> Fx {
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let allowed = dir.path().join("state");
    let decoy = dir.path().join("project");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(decoy.join("sub")).unwrap();
    fs::write(decoy.join("a.txt"), "decoy a\n").unwrap();
    fs::write(decoy.join("sub/b.txt"), "decoy b\n").unwrap();
    Fx {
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
    walk(root, &mut out);
    out
}

fn is_violation(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported && e.to_string() == fence::VIOLATION
}

fn fenced<T: std::fmt::Debug>(r: Result<T, DocError>) {
    match r {
        Err(DocError::Io(e)) if is_violation(&e) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

fn fenced_watch(r: Result<(), WatchError>) {
    match r {
        Err(WatchError::Path(_, e)) if is_violation(&e) => {}
        other => panic!("expected a fence refusal, got {other:?}"),
    }
}

fn type_at_end(doc: &mut Document, s: &str) {
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

#[test]
fn document_entry_points_refuse_decoy_paths() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    let new = fx.decoy.join("new.txt");
    // A document opened before the window turned remote.
    let mut doc = Document::open(&a, 1 << 20).unwrap();
    let seen = DiskVersion::of_path(&a).unwrap();
    type_at_end(&mut doc, "typed");
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);

    fenced(Document::open(&a, 1 << 20));
    fenced(Document::open(&new, 1 << 20));
    fenced(doc.save());
    fenced(doc.save_overwrite());
    fenced(doc.save_overwrite_seen(&seen));
    fenced(doc.save_as(&new));
    fenced(doc.save_as(&a));
    fenced(doc.save_as_seen(&a, &seen));
    fenced(doc.reload());
    fenced(doc.disk_version());
    fenced(DiskVersion::of_path(&a));
    assert!(is_violation(&DiskStamp::of(&a).unwrap_err()));
    assert!(is_violation(&create_temp(&fx.decoy, 0o600).unwrap_err()));
    // check_disk keeps the state it had, as for any I/O error, instead of reading the file.
    doc.set_disk_state(DiskState::ChangedOnDisk);
    assert_eq!(doc.check_disk(), DiskState::ChangedOnDisk);

    assert_eq!(doc.path.as_deref(), Some(a.as_path()));
    assert_eq!(doc.buffer.text().to_string(), "decoy a\ntyped");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn relative_and_parent_paths_are_refused() {
    let fx = fixture();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    let through_parent = fx.allowed.join("../project/a.txt");
    let parent_into_allowed = fx.allowed.join("x/../y.txt");

    for p in [
        Path::new("a.txt"),
        Path::new("./a.txt"),
        Path::new(""),
        through_parent.as_path(),
        parent_into_allowed.as_path(),
    ] {
        assert!(is_violation(&fence::check(p).unwrap_err()), "{p:?}");
        fenced(Document::open(p, 1 << 20));
        fenced(DiskVersion::of_path(p));
    }
    let mut doc = Document::untitled();
    type_at_end(&mut doc, "x");
    fenced(doc.save_as(&through_parent));
    fenced(doc.save_as(Path::new("relative.txt")));
    assert!(!Path::new("relative.txt").exists());
    assert_eq!(snapshot(&fx.decoy), before);
}

#[test]
fn allowed_dirs_keep_working_while_armed() {
    let fx = fixture();
    let p = fx.allowed.join("config.toml");
    fs::write(&p, "a = 1\n").unwrap();
    let _armed = arm(&fx);
    assert!(fence::armed());
    let mut doc = Document::open(&p, 1 << 20).unwrap();
    type_at_end(&mut doc, "b = 2\n");
    doc.save().unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "a = 1\nb = 2\n");
    doc.reload().unwrap();
    assert_eq!(doc.check_disk(), DiskState::InSync);
    let mut untitled = Document::untitled();
    untitled.save_as(&fx.allowed.join("new.txt")).unwrap();
    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    w.watch(&p).unwrap();
    w.watch_dir(&fx.allowed).unwrap();
}

#[test]
fn write_through_a_symlink_in_an_allowed_dir_is_refused() {
    let fx = fixture();
    if running_as_root() {
        eprintln!("skipped: root bypasses the read-only mode this test relies on");
        return;
    }
    let target = fx.decoy.join("a.txt");
    let link = fx.allowed.join("link.txt");
    symlink(&target, &link).unwrap();
    let mut doc = Document::open(&link, 1 << 20).unwrap();
    type_at_end(&mut doc, "typed");
    // Read-only, so a save that got past the link would stop at the writability probe with
    // PermissionDenied: only a refusal of the resolved target itself is a fence violation.
    fs::set_permissions(&target, fs::Permissions::from_mode(0o444)).unwrap();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    fenced(doc.save_overwrite());
    assert_eq!(snapshot(&fx.decoy), before);
}

fn running_as_root() -> bool {
    fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0)
}

#[test]
fn an_allowed_dir_given_through_a_symlink_can_still_be_watched() {
    let fx = fixture();
    // A HOME reached through a symlink: watches check the canonical path.
    let via_link = fx._dir.path().join("home-link");
    symlink(&fx.allowed, &via_link).unwrap();
    fs::write(fx.allowed.join("config.toml"), "a = 1\n").unwrap();
    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    fence::arm(vec![via_link.clone()]);
    let _armed = Armed;
    w.watch(&via_link.join("config.toml")).unwrap();
    w.watch_dir(&via_link).unwrap();
    fenced_watch(w.watch_dir(&fx.decoy));
}

#[test]
fn watching_a_symlink_in_an_allowed_dir_that_leads_out_is_refused() {
    let fx = fixture();
    let dir_link = fx.allowed.join("project-link");
    let file_link = fx.allowed.join("a-link.txt");
    symlink(&fx.decoy, &dir_link).unwrap();
    symlink(fx.decoy.join("a.txt"), &file_link).unwrap();
    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    let _armed = arm(&fx);
    fenced_watch(w.watch(&dir_link));
    fenced_watch(w.watch(&file_link));
    fenced_watch(w.watch_dir(&dir_link));
}

#[test]
fn watcher_entry_points_refuse_decoy_paths() {
    let fx = fixture();
    let before = snapshot(&fx.decoy);
    let (tx, _rx) = mpsc::channel();
    let mut w = Watcher::new(tx).unwrap();
    let _armed = arm(&fx);
    fenced_watch(w.watch(&fx.decoy));
    fenced_watch(w.watch(&fx.decoy.join("a.txt")));
    fenced_watch(w.watch(Path::new("a.txt")));
    fenced_watch(w.watch_dir(&fx.decoy));
    fenced_watch(w.watch_dir(&fx.allowed.join("../project")));
    let failed = w.watch_dirs(&[fx.decoy.clone(), fx.decoy.join("sub")]);
    assert_eq!(failed.len(), 2);
    for (_, e) in failed {
        fenced_watch(Err(e));
    }
    assert_eq!(snapshot(&fx.decoy), before);
}

#[test]
fn trap_mode_panics_on_a_violation() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    let _armed = arm(&fx);
    fence::set_trap(true);
    let caught = panic::catch_unwind(AssertUnwindSafe(|| Document::open(&a, 1 << 20)));
    let msg = caught.expect_err("trap mode panics");
    let msg = msg.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains(fence::VIOLATION), "{msg}");
    // An allowed path does not trip the trap.
    fs::write(fx.allowed.join("ok"), "ok").unwrap();
    Document::open(&fx.allowed.join("ok"), 1 << 20).unwrap();
}

#[test]
fn disarm_restores_local_access() {
    let fx = fixture();
    let a = fx.decoy.join("a.txt");
    let armed = arm(&fx);
    fenced(Document::open(&a, 1 << 20));
    fence::disarm();
    assert!(!fence::armed());
    Document::open(&a, 1 << 20).unwrap();
    fence::check(Path::new("relative")).unwrap();
    drop(armed);
}

#[test]
fn bad_allowed_entries_narrow_the_set() {
    let fx = fixture();
    // A relative or `..` entry would let anything through a lexical test; it is dropped.
    fence::arm(vec![
        PathBuf::from("project"),
        fx.allowed.join("../project"),
        PathBuf::new(),
    ]);
    let _armed = Armed;
    fenced(Document::open(&fx.decoy.join("a.txt"), 1 << 20));
    assert!(is_violation(
        &fence::check(&fx.allowed.join("x")).unwrap_err()
    ));
}
