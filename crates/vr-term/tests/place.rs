//! The per-place split of vr-term that replaces the retired process fence (S12, SEC-S6): a
//! server shell is a [`Terminal::attach`] over the server's pty link, which takes no local
//! path at all; [`Terminal::spawn_with`] is the local place's and starts only in a local
//! folder that exists. Which one a tab uses is vr-ide's per-place decision
//! (`remote_terminal_tests::remote_terminal_spawn_cwd_per_place`). Each case names the fence
//! case of the old `tests/fence.rs` it ports.

mod common;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use vr_term::{
    AttachOptions, Foreground, PtyControl, PtyLink, PtySignal, SpawnExtras, TermError, TermStatus,
    Terminal,
};

const T: Duration = Duration::from_secs(10);

/// `state/` (a local folder) and `project/`, the local twin of a server folder.
struct Fx {
    _dir: tempfile::TempDir,
    state: PathBuf,
    decoy: PathBuf,
}

fn fixture() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let decoy = dir.path().join("project");
    fs::create_dir_all(&state).unwrap();
    fs::create_dir_all(decoy.join("sub")).unwrap();
    fs::write(decoy.join("a.txt"), "decoy a\n").unwrap();
    Fx {
        _dir: dir,
        state,
        decoy,
    }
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

/// Ports `attach_runs_with_the_fence_armed_in_trap_mode`,
/// `a_cwd_beneath_the_decoy_is_refused_and_nothing_runs`,
/// `a_cwd_symlinked_out_of_the_fence_is_refused_and_nothing_runs` and
/// `relative_and_dotdot_cwds_are_refused`: a server shell is attached over its link with no
/// local path to give (its folder travels to the server inside the link), it draws, resizes and
/// takes input, and the local twin of its folder is left as it was.
#[test]
fn a_server_shell_attaches_without_a_local_path() {
    let fx = fixture();
    let link = fx.state.join("link");
    std::os::unix::fs::symlink(&fx.decoy, &link).unwrap();
    let before = names(&fx.decoy);
    let cwd_before = std::env::current_dir().unwrap();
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
    term.write(b"touch ran-here\r").unwrap();
    drop(term);
    assert_eq!(names(&fx.decoy), before, "the local twin is unchanged");
    assert!(names(&fx.decoy.join("sub")).is_empty());
    assert!(!fx.state.join("ran-here").exists());
    assert_eq!(std::env::current_dir().unwrap(), cwd_before);
}

/// Ports `a_cwd_inside_the_fence_runs` and the missing-folder half of
/// `a_cwd_beneath_the_decoy_is_refused_and_nothing_runs`: the local spawn runs in an existing
/// local folder, and a folder that does not exist is refused (no fallback to `$HOME`) before
/// anything runs.
#[test]
fn a_local_shell_runs_only_in_an_existing_local_folder() {
    let fx = fixture();
    let mut o = opts("touch ran-here; echo ran", 80, 24);
    o.cwd = fx.state.join("missing");
    match Terminal::spawn_with(o, SpawnExtras::default(), Arc::new(|| {})) {
        Err(TermError::BadCwd(p)) => assert_eq!(p, fx.state.join("missing")),
        other => panic!("expected BadCwd, got {other:?}"),
    }
    assert_eq!(names(&fx.state), Vec::<String>::new());

    let mut o = opts("touch ran-here; echo ran", 80, 24);
    o.cwd = fx.state.clone();
    let (term, wake) = spawn_opts(o);
    wait_for(&term, &wake, T, |g| has_text(g, "ran"));
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    assert!(fx.state.join("ran-here").exists());
}
