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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::*;
use vr_term::{SelectionKind, TermStatus, Terminal};

const T: Duration = Duration::from_secs(30);
/// Bounds of one run: `frame` for a snapshot, a key reaching the program, a resize or a
/// selection call; `write` for `Terminal::write`.
struct Budget {
    frame: Duration,
    write: Duration,
}

/// Far above what a quiet host measures (a few ms, printed for the notes), far below a frozen
/// UI: loose enough for a loaded CI runner.
const LOOSE: Budget = Budget {
    frame: Duration::from_secs(2),
    write: Duration::from_secs(2),
};

/// The product budget (a frame a person does not notice), checked by the `#[ignore]` tests on
/// a quiet host: `cargo test -p vr-term --test backpressure -- --ignored`.
const STRICT: Budget = Budget {
    frame: Duration::from_millis(250),
    write: Duration::from_millis(5),
};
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
    typed_keys_under_flood(&LOOSE);
}

#[test]
#[ignore = "strict frame budget: run on a quiet host (QC / bench)"]
fn typed_keys_reach_a_flooding_program_within_the_strict_frame_budget() {
    typed_keys_under_flood(&STRICT);
}

fn typed_keys_under_flood(budget: &Budget) {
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
    assert!(write_took < budget.write, "write() took {write_took:?}");
    assert!(
        reached < budget.frame,
        "the program read the line after {reached:?}"
    );
    assert!(
        flooding.max(during) < budget.frame,
        "a snapshot took {:?}",
        flooding.max(during)
    );
}

#[test]
fn resizing_during_a_flood_returns_promptly_and_reaches_the_program() {
    resizes_under_flood(&LOOSE);
}

#[test]
#[ignore = "strict frame budget: run on a quiet host (QC / bench)"]
fn resizing_during_a_flood_stays_within_the_strict_frame_budget() {
    resizes_under_flood(&STRICT);
}

fn resizes_under_flood(budget: &Budget) {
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
    assert!(longest < budget.frame, "a resize took {longest:?}");
}

#[test]
fn selection_and_scrolling_keep_working_while_output_floods_in() {
    selection_under_flood(&LOOSE);
}

#[test]
#[ignore = "strict frame budget: run on a quiet host (QC / bench)"]
fn selection_and_scrolling_stay_within_the_strict_frame_budget_during_a_flood() {
    selection_under_flood(&STRICT);
}

fn selection_under_flood(budget: &Budget) {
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
    assert!(longest < budget.frame, "a call took {longest:?}");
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
    let lowered = |n: i32| n > ui || n == 19;
    // Another test's reader may be named but not yet lowered: scan again until `T`.
    let deadline = Instant::now() + T;
    let readers = loop {
        let readers: Vec<i32> = std::fs::read_dir("/proc/self/task")
            .unwrap()
            .flatten()
            .filter(|t| {
                std::fs::read_to_string(t.path().join("comm"))
                    .is_ok_and(|c| c.trim() == "vr-term-reader")
            })
            .filter_map(|t| nice_of_opt(&format!("self/task/{}", t.file_name().to_string_lossy())))
            .collect();
        if readers.iter().all(|&n| lowered(n)) || Instant::now() >= deadline {
            break readers;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(!readers.is_empty(), "no reader thread found");
    assert!(
        readers.iter().all(|&n| lowered(n)),
        "UI nice {ui}, readers {readers:?}"
    );
    // The program keeps the priority of the thread that started it: the reader's lower one
    // never reaches it.
    let child = term.pid().expect("child pid").to_string();
    assert_eq!(nice_of(&child), ui, "the shell's nice value");
}

/// A `Notify` that panics on its first call: that call comes from the reader thread, with the
/// first output.
fn notify_that_panics_once() -> vr_term::Notify {
    let fired = Arc::new(AtomicBool::new(false));
    Arc::new(move || {
        if !fired.swap(true, Ordering::SeqCst) {
            panic!("a panic on the reader thread (expected by this test)");
        }
    })
}

/// After a panic on the reader thread: the tab has ended, every call on it returns, and the
/// program's process group is gone.
fn assert_ended_after_a_reader_panic(term: &Terminal, expected: Option<i32>) {
    let status = term.wait_exit(Duration::from_secs(10));
    match expected {
        Some(code) => assert_eq!(status, TermStatus::Exited(code)),
        None => assert!(
            matches!(status, TermStatus::Exited(_)),
            "the tab still runs after its reader panicked: {status:?}"
        ),
    }
    let _ = term.snapshot();
    term.resize(100, 30).expect("resize after the panic");
    let _ = term.snapshot();
    assert!(term.write(b"x").is_err(), "write to an ended tab");
    term.scroll(-3);
    term.select_start(SelectionKind::Line, 0, 0);
    let _ = term.selection_text();
    let pgid = term.pid().expect("child pid");
    let left = wait_group_gone(pgid, Duration::from_secs(5));
    assert!(
        left.is_empty(),
        "the program's group is still there: {left:?}"
    );
}

#[test]
fn a_panic_on_the_reader_thread_ends_the_tab_and_never_leaves_the_program_blocked() {
    // `yes` fills the PTY at once: with no reader it would block in write and run on for good.
    let term = Terminal::spawn(opts("exec yes", 80, 24), notify_that_panics_once()).unwrap();
    assert_ended_after_a_reader_panic(&term, None);
}

#[test]
fn a_panic_on_the_reader_thread_kills_a_program_that_ignores_the_hang_up() {
    let script = "trap '' HUP; exec yes";
    let term = Terminal::spawn(opts(script, 80, 24), notify_that_panics_once()).unwrap();
    assert_ended_after_a_reader_panic(&term, Some(128 + 9));
}

/// The nice value of `/proc/<who>` (field 19 of `stat`).
fn nice_of(who: &str) -> i32 {
    nice_of_opt(who).unwrap_or_else(|| panic!("no /proc/{who}/stat"))
}

/// [`nice_of`], `None` once the thread or process has gone.
fn nice_of_opt(who: &str) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{who}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    rest.split_whitespace().nth(16)?.parse().ok()
}
