//! Decoy tests for the remote fence (SEC-R8) in vr-term: a terminal's working directory is
//! checked before anything on disk is looked at. A cwd beneath the local decoy, a relative cwd
//! and one with `..` are refused and the program never runs; `attach` touches no local path and
//! works with the fence armed in trap mode.
//!
//! The fence is process-global, so it is armed only here, in this test binary of its own; the
//! tests take `LOCK` so that only one of them has it armed at a time.

mod common;

use std::fs;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use common::*;
use vr_core::fence;
use vr_term::{
    AttachOptions, Foreground, PtyControl, PtyLink, PtySignal, SpawnExtras, TermError, TermStatus,
    Terminal,
};

const T: Duration = Duration::from_secs(10);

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

/// The names under `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// A script that leaves a file in its cwd, so a refused spawn that ran anyway shows.
fn spawn_in(cwd: PathBuf) -> Result<Terminal, TermError> {
    let mut o = opts("touch ran-here; echo ran", 80, 24);
    o.cwd = cwd;
    Terminal::spawn_with(o, SpawnExtras::default(), Arc::new(|| {}))
}

fn assert_fenced(r: Result<Terminal, TermError>) {
    match r {
        Err(TermError::Fenced(e)) => {
            assert_eq!(e.kind(), io::ErrorKind::Unsupported);
            assert_eq!(e.to_string(), fence::VIOLATION);
        }
        other => panic!("not refused by the fence: {other:?}"),
    }
}

#[test]
fn a_cwd_beneath_the_decoy_is_refused_and_nothing_runs() {
    let fx = fixture();
    let before = names(&fx.decoy);
    let _armed = arm(&fx);
    assert_fenced(spawn_in(fx.decoy.clone()));
    assert_fenced(spawn_in(fx.decoy.join("sub")));
    // A missing directory is refused by the fence too, not reported as a bad cwd.
    assert_fenced(spawn_in(fx.decoy.join("missing")));
    // Refused before any fork, so there is nothing to wait for.
    assert_eq!(names(&fx.decoy), before);
    assert!(names(&fx.decoy.join("sub")).is_empty());
}

#[test]
fn a_cwd_symlinked_out_of_the_fence_is_refused_and_nothing_runs() {
    let fx = fixture();
    let link = fx.allowed.join("link");
    std::os::unix::fs::symlink(&fx.decoy, &link).unwrap();
    let before = names(&fx.decoy);
    let _armed = arm(&fx);
    assert_fenced(spawn_in(link.clone()));
    assert_fenced(spawn_in(link.join("sub")));
    assert_eq!(names(&fx.decoy), before);
}

#[test]
fn relative_and_dotdot_cwds_are_refused() {
    let fx = fixture();
    let _armed = arm(&fx);
    assert_fenced(spawn_in(PathBuf::from("project")));
    assert_fenced(spawn_in(PathBuf::from(".")));
    assert_fenced(spawn_in(fx.allowed.join("..").join("project")));
}

#[test]
fn trap_mode_panics_on_a_decoy_cwd() {
    let fx = fixture();
    let _armed = arm(&fx);
    fence::set_trap(true);
    let r = panic::catch_unwind(AssertUnwindSafe(|| spawn_in(fx.decoy.clone())));
    assert!(r.is_err(), "trap mode did not panic");
    fence::set_trap(false);
    assert!(!fx.decoy.join("ran-here").exists());
}

#[test]
fn a_cwd_inside_the_fence_runs() {
    let fx = fixture();
    let _armed = arm(&fx);
    let mut o = opts("touch ran-here; echo ran", 80, 24);
    o.cwd = fx.allowed.clone();
    let (term, wake) = spawn_opts(o);
    wait_for(&term, &wake, T, |g| has_text(g, "ran"));
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    assert!(fx.allowed.join("ran-here").exists());
}

/// Ends at the first signal; nothing else is asked of it here.
#[derive(Default)]
struct Control {
    end: Mutex<Option<TermStatus>>,
}

impl PtyControl for Control {
    fn resize(&self, _: u16, _: u16, _: u16, _: u16) -> Result<(), TermError> {
        Ok(())
    }

    fn signal(&self, _: PtySignal) -> bool {
        self.end.lock().unwrap().replace(TermStatus::Exited(129));
        true
    }

    fn foreground(&self) -> Option<Foreground> {
        None
    }

    fn pid(&self) -> Option<u32> {
        Some(1234)
    }

    fn wait(&self, timeout: Duration) -> Option<TermStatus> {
        let end = *self.end.lock().unwrap();
        if end.is_none() {
            std::thread::sleep(timeout.min(Duration::from_millis(10)));
        }
        end
    }
}

#[test]
fn attach_runs_with_the_fence_armed_in_trap_mode() {
    let fx = fixture();
    let _armed = arm(&fx);
    fence::set_trap(true);
    let (out_r, mut out_w) = io::pipe().unwrap();
    let (_in_r, in_w) = io::pipe().unwrap();
    let wake = Arc::new(Wake::default());
    let term = Terminal::attach(
        AttachOptions {
            cols: 80,
            rows: 24,
            scrollback: 100,
        },
        SpawnExtras::default(),
        PtyLink {
            output: out_r.into(),
            input: in_w.into(),
            control: Arc::new(Control::default()),
        },
        notify(&wake),
    )
    .expect("attach");
    io::Write::write_all(&mut out_w, b"remote prompt$ ").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "remote prompt$"));
    term.resize(100, 30).unwrap();
    term.write(b"ls\r").unwrap();
    drop(term);
}
