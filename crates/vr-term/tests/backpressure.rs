//! A program that floods its terminal never holds up the thread that draws it: keys reach the
//! program, resizes and selection calls return, and a child that crashes leaves its last output
//! and its exit on screen. The test thread plays the UI: it snapshots every few milliseconds, as
//! a frame would.
//!
//! Runner assumption (BASE-42): wall-clock limits depend on the host, so the asserted bounds are
//! loose (far below a frozen UI, far above what a quiet host measures); the figures are printed
//! for the notes.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use vr_term::{SelectionKind, TermStatus, Terminal};

const T: Duration = Duration::from_secs(30);
/// What a frame may take before a person notices the IDE stalling.
const STALL: Duration = Duration::from_millis(250);
/// A frame's interval while the test plays the UI.
const FRAME: Duration = Duration::from_millis(2);

fn timed<R>(f: impl FnOnce() -> R) -> (R, Duration) {
    let start = Instant::now();
    let out = f();
    (out, start.elapsed())
}

/// Snapshots frame by frame until `pred` holds; returns the longest snapshot taken.
fn frames_until(
    term: &Terminal,
    what: &str,
    mut pred: impl FnMut(&vr_term::Grid) -> bool,
) -> Duration {
    let deadline = Instant::now() + T;
    let mut longest = Duration::ZERO;
    loop {
        let (grid, took) = timed(|| term.snapshot());
        longest = longest.max(took);
        if pred(&grid) {
            return longest;
        }
        assert!(
            Instant::now() < deadline,
            "{what}; screen:\n{}",
            screen(&grid)
        );
        std::thread::sleep(FRAME);
    }
}

/// Plays the UI for `span` while the flood runs; returns the longest snapshot.
fn frames_for(term: &Terminal, span: Duration) -> Duration {
    let end = Instant::now() + span;
    frames_until(term, "frames", |_| Instant::now() >= end)
}

/// A shell script that floods the terminal with `yes` until a line is typed, writes that line
/// to `file`, stops the flood and prints `END` and the PTY's size as the program sees it.
fn flood_until_typed(file: &Path) -> String {
    format!(
        "yes & Y=$!; IFS= read -r line; printf '%s' \"$line\" > '{}'; kill $Y; wait; \
         printf '\\nEND %s\\n' \"$(stty size)\"; read x",
        file.display()
    )
}

#[test]
fn typed_keys_reach_a_flooding_program_within_a_frame_budget() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("typed");
    let mut o = opts(&flood_until_typed(&file), 120, 40);
    o.scrollback = 10_000;
    let (term, _wake) = spawn_opts(o);
    frames_until(&term, "the flood never started", |g| has_text(g, "y"));
    let flooding = frames_for(&term, Duration::from_millis(500));

    let (sent, write_took) = timed(|| term.write(b"hello\r"));
    sent.unwrap();
    let typed_at = Instant::now();
    let mut reached = None;
    let during = frames_until(&term, "the typed line never reached the program", |_| {
        if reached.is_none() && std::fs::read_to_string(&file).is_ok_and(|s| s == "hello") {
            reached = Some(typed_at.elapsed());
        }
        reached.is_some()
    });
    let reached = reached.unwrap();
    let tail = frames_until(&term, "the flood's end never showed", |g| {
        has_text(g, "END 40 120")
    });
    eprintln!(
        "keys under flood: write() {write_took:?}, program had the line after {reached:?}; \
         longest snapshot before {flooding:?}, while typing {during:?}, to the end {tail:?}"
    );
    assert!(
        write_took < Duration::from_millis(5),
        "write() took {write_took:?}"
    );
    assert!(
        reached < STALL,
        "the program read the line after {reached:?}"
    );
    assert!(
        flooding.max(during) < STALL,
        "a snapshot took {:?}",
        flooding.max(during)
    );
}

#[test]
fn resizing_during_a_flood_returns_promptly_and_reaches_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("typed");
    let mut o = opts(&flood_until_typed(&file), 120, 40);
    o.scrollback = 10_000;
    let (term, _wake) = spawn_opts(o);
    frames_until(&term, "the flood never started", |g| has_text(g, "y"));
    frames_for(&term, Duration::from_millis(300));

    let mut longest = Duration::ZERO;
    for (cols, rows) in [(100, 30), (120, 40), (90, 35), (132, 50), (90, 30)].repeat(4) {
        let (done, took) = timed(|| term.resize(cols, rows));
        done.unwrap();
        longest = longest.max(took);
        let grid = term.snapshot();
        assert_eq!(
            (grid.cols, grid.rows),
            (usize::from(cols), usize::from(rows))
        );
        frames_for(&term, Duration::from_millis(20));
    }
    term.write(b"stop\r").unwrap();
    frames_until(&term, "the program never saw the last size", |g| {
        has_text(g, "END 30 90")
    });
    eprintln!("resize under flood: longest {longest:?}");
    assert!(longest < STALL, "a resize took {longest:?}");
}

#[test]
fn selection_and_scrolling_keep_working_while_output_floods_in() {
    // Output without newlines (each line ends in a carriage return) floods one row: the bytes
    // keep coming while the selected row stays where it is.
    let script = "printf 'KEEP-ME\\n'; read go; yes abcdefghijklmnop | tr '\\n' '\\r'";
    let mut o = opts(script, 80, 24);
    o.scrollback = 10_000;
    let (term, _wake) = spawn_opts(o);
    frames_until(&term, "no prompt", |g| g.row_text(0) == "KEEP-ME");
    term.select_start(SelectionKind::Line, 0, 2);
    assert_eq!(term.selection_text().as_deref(), Some("KEEP-ME"));
    term.write(b"\r").unwrap();
    frames_until(&term, "the flood never started", |g| {
        has_text(g, "abcdefgh")
    });

    let mut longest = Duration::ZERO;
    let mut rounds = 0;
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end {
        let (_, took) = timed(|| term.snapshot());
        longest = longest.max(took);
        let (text, took) = timed(|| term.selection_text());
        longest = longest.max(took);
        assert_eq!(
            text.as_deref(),
            Some("KEEP-ME"),
            "selection lost during the flood"
        );
        let (_, took) = timed(|| {
            term.scroll(-1);
            term.scroll_to_bottom();
        });
        longest = longest.max(took);
        rounds += 1;
        std::thread::sleep(FRAME);
    }
    eprintln!("selection under flood: {rounds} rounds, longest call {longest:?}");
    assert_eq!(term.status(), TermStatus::Running, "the flood ended early");
    assert_eq!(term.snapshot().row_text(0), "KEEP-ME");
    assert!(longest < STALL, "a call took {longest:?}");
}

#[test]
fn a_child_killed_by_a_signal_shows_its_last_output_and_its_exit() {
    for (signal, code) in [("SEGV", 128 + 11), ("KILL", 128 + 9), ("ABRT", 128 + 6)] {
        // No core file: a crash handler on the host must not hold the exit up.
        let script = format!("ulimit -c 0; printf 'LAST-WORDS-{signal}'; kill -{signal} $$");
        let (term, wake) = spawn(&script);
        assert_eq!(term.wait_exit(T), TermStatus::Exited(code), "{signal}");
        wait_for(&term, &wake, T, |g| {
            has_text(g, &format!("LAST-WORDS-{signal}"))
        });
        assert!(matches!(term.write(b"x"), Err(vr_term::TermError::Closed)));
        // The view of an ended program still answers every call the UI makes.
        let _ = term.resize(60, 20);
        term.select_start(SelectionKind::Line, 0, 0);
        assert!(
            term.selection_text()
                .is_some_and(|t| t.contains("LAST-WORDS"))
        );
        term.scroll(-5);
        drop(term);
    }
}

#[test]
fn the_last_bytes_of_a_flood_show_when_the_child_dies_right_after() {
    let script = "ulimit -c 0; yes | head -c 4194304; printf 'TAIL-MARK'; kill -KILL $$";
    let (term, wake) = spawn(script);
    assert_eq!(term.wait_exit(T), TermStatus::Exited(128 + 9));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "TAIL-MARK"));
    let row = find_row(&grid, "TAIL-MARK").unwrap();
    assert_eq!(grid.row_text(row - 1), "y", "the flood's last line");
}

#[test]
fn reader_threads_run_below_the_priority_of_the_thread_that_started_them() {
    let (term, wake) = spawn("printf ready; read x");
    wait_for(&term, &wake, T, |g| has_text(g, "ready"));
    let ui = nice_of("thread-self");
    let readers: Vec<i32> = std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm"))
                .is_ok_and(|c| c.trim() == "vr-term-reader")
        })
        .map(|t| nice_of(&format!("self/task/{}", t.file_name().to_string_lossy())))
        .collect();
    assert!(!readers.is_empty(), "no reader thread found");
    assert!(
        readers.iter().all(|&n| n > ui || n == 19),
        "UI nice {ui}, readers {readers:?}"
    );
}

/// The nice value of `/proc/<who>` (field 19 of `stat`).
fn nice_of(who: &str) -> i32 {
    let stat = std::fs::read_to_string(format!("/proc/{who}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(16).unwrap().parse().unwrap()
}
