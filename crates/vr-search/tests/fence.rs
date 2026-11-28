//! Decoy tests for the remote fence (SEC-R8) in vr-search: project search (the walk and the
//! reads), the replace preview and the replace itself are called with paths beneath a local
//! decoy folder while the fence is armed; all refuse, relative and `..` paths refuse, a link in
//! an allowed folder cannot lead a replace out of it, and the decoy is unchanged.
//!
//! The fence is process-global, so it is armed only here, in this test binary of its own; the
//! tests take `LOCK` so that only one of them has it armed at a time.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use vr_core::fence;
use vr_search::{
    ProjectMatch, Query, SearchMsg, apply_replace, plan_replace, plan_replace_roots,
    search_project, search_roots,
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

/// Holds `LOCK` for the whole test, setup included. `_cwd` is first so it drops while `LOCK`
/// is held and before the folder is removed.
struct Fx {
    _cwd: Cwd,
    _lock: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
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
    fs::write(decoy.join("a.txt"), "foo decoy a\n").unwrap();
    fs::write(decoy.join("sub/b.txt"), "foo decoy b\n").unwrap();
    Fx {
        _cwd: Cwd::enter(dir.path()),
        _lock: lock,
        dir,
        allowed,
        decoy,
    }
}

fn arm(fx: &Fx) -> Armed {
    fence::arm(vec![fx.allowed.clone()]);
    Armed
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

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
    // The folders' own mtimes too: a temp file created and removed again changes them.
    let m = fs::metadata(root).unwrap();
    out.insert(root.to_path_buf(), (0, m.modified().unwrap(), Vec::new()));
    walk(root, &mut out);
    out
}

fn query() -> Query {
    Query {
        pattern: "foo".into(),
        regex: false,
        case_sensitive: true,
        whole_word: false,
    }
}

/// Matches, errors and the file count of `Done` of one finished search.
fn finish(rx: mpsc::Receiver<SearchMsg>) -> (Vec<ProjectMatch>, Vec<String>, usize) {
    let (mut found, mut errors) = (Vec::new(), Vec::new());
    for msg in rx {
        match msg {
            SearchMsg::Batch(b) => found.extend(b),
            SearchMsg::Error(e) => errors.push(e),
            SearchMsg::Done { files, .. } => return (found, errors, files),
        }
    }
    panic!("the search ended without Done");
}

fn search_one(root: &Path) -> (Vec<ProjectMatch>, Vec<String>, usize) {
    let (tx, rx) = mpsc::channel();
    search_project(root, &query(), Arc::new(AtomicBool::new(false)), tx)
        .join()
        .unwrap();
    finish(rx)
}

fn refused(errors: &[String]) -> bool {
    errors.iter().any(|e| e.contains(fence::VIOLATION))
}

#[test]
fn project_search_refuses_decoy_roots() {
    let fx = fixture();
    fs::write(fx.allowed.join("own.toml"), "foo = 1\n").unwrap();
    let _armed = arm(&fx);
    let (found, errors, files) = search_one(&fx.decoy);
    assert!(found.is_empty() && files == 0, "{found:?}");
    assert!(refused(&errors), "{errors:?}");
    for root in [Path::new("project"), &fx.allowed.join("../project")] {
        let (found, errors, _) = search_one(root);
        assert!(found.is_empty() && refused(&errors), "{root:?}: {errors:?}");
    }
    // Several roots: the decoy is refused, the allowed one is still searched.
    let (tx, rx) = mpsc::channel();
    search_roots(
        &[fx.decoy.clone(), fx.allowed.clone()],
        &query(),
        Arc::new(AtomicBool::new(false)),
        tx,
    )
    .join()
    .unwrap();
    let (found, errors, files) = finish(rx);
    assert!(refused(&errors), "{errors:?}");
    assert_eq!(files, 1);
    let paths: Vec<&Path> = found.iter().map(|m| m.path.as_path()).collect();
    assert_eq!(paths, [fx.allowed.join("own.toml").as_path()]);
}

#[test]
fn project_search_refuses_a_root_that_links_out() {
    let fx = fixture();
    let link = fx.allowed.join("project-link");
    symlink(&fx.decoy, &link).unwrap();
    let _armed = arm(&fx);
    let (found, errors, _) = search_one(&link);
    assert!(found.is_empty() && refused(&errors), "{errors:?}");
}

#[test]
fn replace_preview_refuses_decoy_files() {
    let fx = fixture();
    let _armed = arm(&fx);
    for preview in [
        plan_replace(&fx.decoy, &query(), "bar", &[PathBuf::from("a.txt")]),
        plan_replace_roots(
            std::slice::from_ref(&fx.decoy),
            &query(),
            "bar",
            &[fx.decoy.join("a.txt")],
        ),
    ] {
        assert_eq!(preview.len(), 1);
        let err = preview[0].error.clone().unwrap_or_default();
        assert!(err.contains(fence::VIOLATION), "{preview:?}");
        assert!(preview[0].hunks.is_empty());
    }
}

#[test]
fn replace_preview_through_a_folder_link_is_refused_before_reading() {
    let fx = fixture();
    let link = fx.allowed.join("link");
    symlink(&fx.decoy, &link).unwrap();
    let _armed = arm(&fx);
    let files = [PathBuf::from("a.txt"), PathBuf::from("sub/b.txt")];
    let absolute: Vec<PathBuf> = files.iter().map(|f| link.join(f)).collect();
    for preview in [
        plan_replace(&link, &query(), "bar", &files),
        plan_replace_roots(std::slice::from_ref(&link), &query(), "bar", &absolute),
    ] {
        assert_eq!(preview.len(), 2);
        for p in &preview {
            let err = p.error.clone().unwrap_or_default();
            assert!(err.contains(fence::VIOLATION), "{preview:?}");
            assert!(p.hunks.is_empty());
        }
    }
}

#[test]
fn replace_refuses_decoy_files() {
    let fx = fixture();
    let files = [PathBuf::from("a.txt"), PathBuf::from("sub/b.txt")];
    // A preview made before the window turned remote.
    let preview = plan_replace(&fx.decoy, &query(), "bar", &files);
    assert!(preview.iter().all(|p| p.error.is_none()), "{preview:?}");
    let confirmed: Vec<PathBuf> = preview.iter().map(|p| p.path.clone()).collect();
    let before = snapshot(&fx.decoy);
    let _armed = arm(&fx);
    let results = apply_replace(&preview, &confirmed);
    assert_eq!(results.len(), 2);
    for (p, r) in results {
        let e = r.expect_err("refused");
        assert!(e.to_string().contains(fence::VIOLATION), "{p:?}: {e}");
    }
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
}

#[test]
fn replace_through_a_link_in_an_allowed_dir_is_refused() {
    let fx = fixture();
    let link = fx.allowed.join("a-link.txt");
    symlink(fx.decoy.join("a.txt"), &link).unwrap();
    // Previewed over a folder holding both, before the window turned remote.
    let preview = plan_replace(fx.dir.path(), &query(), "bar", std::slice::from_ref(&link));
    assert!(preview[0].error.is_none(), "{preview:?}");
    let before = snapshot(&fx.decoy);
    let allowed_before = snapshot(&fx.allowed);
    let _armed = arm(&fx);
    let results = apply_replace(&preview, std::slice::from_ref(&link));
    let e = results[0].1.as_ref().expect_err("refused");
    assert!(e.to_string().contains(fence::VIOLATION), "{e}");
    assert_eq!(snapshot(&fx.decoy), before, "the decoy is unchanged");
    assert_eq!(
        snapshot(&fx.allowed),
        allowed_before,
        "no temp file was left"
    );
}

#[test]
fn search_and_replace_keep_working_inside_allowed_dirs() {
    let fx = fixture();
    let own = fx.allowed.join("own.toml");
    fs::write(&own, "foo = 1\n").unwrap();
    let _armed = arm(&fx);
    let (found, errors, files) = search_one(&fx.allowed);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!((found.len(), files), (1, 1));
    let preview = plan_replace(&fx.allowed, &query(), "bar", &[PathBuf::from("own.toml")]);
    let results = apply_replace(&preview, std::slice::from_ref(&own));
    assert!(results[0].1.is_ok(), "{results:?}");
    assert_eq!(fs::read_to_string(&own).unwrap(), "bar = 1\n");
}
