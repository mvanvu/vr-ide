//! W1 / D95: the window leaves the terminal it was started from once it shows.
use std::ffi::OsString;
use std::path::Path;

use crate::detach::{
    self, CHILD_FLAG, FOREGROUND_FLAG, LOG_LIMIT, Report, Started, read_report, take_child_flag,
    take_foreground_flag, wanted,
};

fn os(s: &str) -> OsString {
    OsString::from(s)
}

#[test]
fn the_child_flag_counts_only_as_the_first_argument() {
    let mut args = vec![os(CHILD_FLAG), os("--session")];
    assert!(take_child_flag(&mut args));
    assert_eq!(args, vec![os("--session")]);
    let mut args = vec![os("dir"), os(CHILD_FLAG)];
    assert!(!take_child_flag(&mut args));
    assert_eq!(args.len(), 2);
    assert!(!take_child_flag(&mut Vec::new()));
}

#[test]
fn the_foreground_flag_is_taken_anywhere() {
    let mut args = vec![os("a"), os(FOREGROUND_FLAG), os("b")];
    assert!(take_foreground_flag(&mut args));
    assert_eq!(args, vec![os("a"), os("b")]);
    assert!(!take_foreground_flag(&mut args));
}

#[test]
fn only_a_window_started_from_a_terminal_leaves_it() {
    assert!(wanted(true, false, false, true));
    // `--tui` / no display: the terminal UI stays in its terminal.
    assert!(!wanted(false, false, false, true));
    // `--foreground`: the window keeps the terminal (debugging).
    assert!(!wanted(true, true, false, true));
    // A smoke run's exit status is its result.
    assert!(!wanted(true, false, true, true));
    // The desktop launcher has no terminal to leave: it starts as before.
    assert!(!wanted(true, false, false, false));
}

#[test]
fn the_report_passes_other_lines_on_and_stops_at_its_own() {
    let mut echo = Vec::new();
    let input = b"a library line\n\nvr-ide-window-shown\nnever read\n";
    assert_eq!(read_report(&input[..], &mut echo), Some(Report::Shown));
    assert_eq!(String::from_utf8(echo).unwrap(), "a library line\n");

    let mut echo = Vec::new();
    let input = b"vr-ide-window-start-error no display server answers\n";
    assert_eq!(
        read_report(&input[..], &mut echo),
        Some(Report::StartError("no display server answers".into()))
    );
    assert_eq!(read_report(&b"died\n"[..], &mut echo), None);
    assert_eq!(read_report(&b""[..], &mut echo), None);
}

#[cfg(unix)]
#[test]
fn the_log_is_private_and_starts_again_once_too_large() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("state").join(detach::LOG_NAME);
    let mut f = detach::open_log(&log).unwrap();
    writeln!(f, "first").unwrap();
    drop(f);
    let mode = std::fs::metadata(&log).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let mut f = detach::open_log(&log).unwrap();
    writeln!(f, "second").unwrap();
    drop(f);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "first\nsecond\n");
    std::fs::write(&log, vec![b'x'; LOG_LIMIT as usize + 1]).unwrap();
    let mut f = detach::open_log(&log).unwrap();
    writeln!(f, "fresh").unwrap();
    drop(f);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "fresh\n");
}

const CHILD: &str = "VR_IDE_TEST_DETACH_CHILD";
const CHILD_LOG: &str = "VR_IDE_TEST_DETACH_LOG";

/// The window process side, run in a child: what `mode` names, as the window process does it.
#[cfg(all(unix, feature = "window"))]
fn child_side(mode: &str) {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let log = std::path::PathBuf::from(std::env::var_os(CHILD_LOG).unwrap());
    detach::become_child(log);
    match mode {
        "shown" => {
            let term = Arc::new(AtomicBool::new(false));
            signal_hook::flag::register(signal_hook::consts::SIGTERM, term.clone()).unwrap();
            println!("before the window");
            detach::window_shown();
            // A second call (every later frame) reports nothing more.
            detach::window_shown();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !term.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            println!("stdout after the window");
            eprintln!("stderr after the window");
            let _ = std::io::stdout().flush();
            std::process::exit(0);
        }
        "error" => detach::start_error("no display server answers\nsecond line"),
        _ => std::process::exit(7),
    }
}

/// Runs `test` of this file as the window process (`mode`) through [`detach::launch`].
#[cfg(all(unix, feature = "window"))]
fn launch_child(test: &str, mode: &str, log: &Path) -> Option<Started> {
    if let Ok(m) = std::env::var(CHILD) {
        child_side(&m);
        return None;
    }
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        &format!("detach_tests::{test}"),
        "--test-threads=1",
        "--nocapture",
    ])
    .env(CHILD, mode)
    .env(CHILD_LOG, log);
    Some(detach::launch(cmd).unwrap())
}

#[cfg(all(unix, feature = "window"))]
fn fd_target(pid: u32, fd: u32) -> std::path::PathBuf {
    std::fs::read_link(format!("/proc/{pid}/fd/{fd}")).unwrap()
}

/// D95 (replaces FR-1 C1): once the window shows, the launcher returns while the window process
/// runs on in a session of its own (no controlling terminal: ctrl+c and a closed terminal do not
/// reach it), reading `/dev/null` and writing to the log; SIGTERM still ends it.
#[cfg(all(unix, feature = "window"))]
#[test]
fn the_shown_window_runs_on_in_its_own_session_off_the_terminal() {
    use rustix::process::{Pid, Signal, WaitOptions, getsid, kill_process, waitpid};
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join(detach::LOG_NAME);
    let Some(started) = launch_child(
        "the_shown_window_runs_on_in_its_own_session_off_the_terminal",
        "shown",
        &log,
    ) else {
        return;
    };
    let Started::Shown(pid) = started else {
        panic!("expected the window to show: {started:?}");
    };
    let rpid = Pid::from_raw(pid as i32).unwrap();
    assert_eq!(getsid(Some(rpid)).unwrap(), rpid, "a session of its own");
    assert_ne!(getsid(Some(rpid)).unwrap(), getsid(None).unwrap());
    assert_eq!(fd_target(pid, 0), Path::new("/dev/null"));
    let log = log.canonicalize().unwrap();
    assert_eq!(fd_target(pid, 1), log, "stdout goes to the log");
    assert_eq!(fd_target(pid, 2), log, "stderr goes to the log");
    kill_process(rpid, Signal::TERM).unwrap();
    let (_, status) = waitpid(Some(rpid), WaitOptions::empty()).unwrap().unwrap();
    assert_eq!(status.exit_status(), Some(0), "{status:?}");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("stdout after the window"), "{text:?}");
    assert!(text.contains("stderr after the window"), "{text:?}");
    assert!(!text.contains("before the window"), "{text:?}");
}

/// A window that cannot start says why to the launcher (which then runs the terminal UI) and
/// ends; the reason arrives as one line.
#[cfg(all(unix, feature = "window"))]
#[test]
fn a_start_error_reaches_the_launcher_and_the_window_process_ends() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join(detach::LOG_NAME);
    let Some(started) = launch_child(
        "a_start_error_reaches_the_launcher_and_the_window_process_ends",
        "error",
        &log,
    ) else {
        return;
    };
    match started {
        Started::StartError(e) => assert_eq!(e, "no display server answers second line"),
        other => panic!("expected a start error: {other:?}"),
    }
    assert!(!log.exists(), "the window never showed: no log");
}

/// A window process that ends before its window shows (a panic, an exit) ends the launcher
/// with its status; its own messages already went to the terminal.
#[cfg(all(unix, feature = "window"))]
#[test]
fn a_window_process_that_ends_before_showing_hands_back_its_status() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join(detach::LOG_NAME);
    let Some(started) = launch_child(
        "a_window_process_that_ends_before_showing_hands_back_its_status",
        "exit",
        &log,
    ) else {
        return;
    };
    match started {
        Started::Ended(status) => assert_eq!(status.code(), Some(7)),
        other => panic!("expected the process to end: {other:?}"),
    }
}
