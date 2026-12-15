//! Test executables run even while other threads of the test process fork: a child forked while
//! this process holds a file open for writing keeps that descriptor until its own exec, and the
//! kernel refuses to exec a file open for writing (ETXTBSY). A binary of its own, so the fork
//! load does not disturb the timing of other tests.

#[path = "../src/exec_tests.rs"]
mod exec_tests;

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long each forked child keeps the parent's descriptors before it execs.
const HOLD: Duration = Duration::from_millis(5);
const FORKERS: usize = 16;
const ROUNDS: usize = 300;

/// Fork a child that keeps every descriptor of this process for `HOLD`, then execs `true`.
fn fork_and_hold() {
    let mut cmd = Command::new("true");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the closure only sleeps (nanosleep is async-signal-safe) and touches no memory of
    // the parent.
    unsafe {
        cmd.pre_exec(|| {
            std::thread::sleep(HOLD);
            Ok(())
        });
    }
    let _ = cmd.status();
}

#[test]
fn executables_written_while_other_threads_fork_always_run() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let forkers: Vec<_> = (0..FORKERS)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    fork_and_hold();
                }
            })
        })
        .collect();
    let mut failure = None;
    for round in 0..ROUNDS {
        let script = tmp.path().join(format!("run{round}.sh"));
        exec_tests::write_executable(&script, "#!/bin/sh\nexit 0\n");
        match Command::new(&script).status() {
            Ok(s) if s.success() => {}
            other => {
                failure = Some(format!("round {round}: {other:?}"));
                break;
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    for f in forkers {
        f.join().unwrap();
    }
    assert!(failure.is_none(), "{}", failure.unwrap());
}
