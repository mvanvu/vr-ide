//! `Terminal::attach`: a PTY that lives elsewhere, reached through two pipes and a
//! [`PtyControl`]. A fake control stands in for the remote side; the test plays the program by
//! writing its output into one pipe and reading its input from the other.

mod common;

use std::io::{ErrorKind, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::*;
use vr_term::{
    AttachOptions, Foreground, PtyControl, PtyLink, PtySignal, SpawnExtras, TermError, TermStatus,
    Terminal,
};

const T: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    end: Option<TermStatus>,
    signals: Vec<PtySignal>,
    resizes: Vec<(u16, u16, u16, u16)>,
    fg: Option<Foreground>,
    pid: Option<u32>,
    ignore_hup: bool,
}

/// The remote side: records what the terminal asks, ends the program on request.
#[derive(Default)]
struct Fake {
    state: Mutex<State>,
    cv: Condvar,
}

impl Fake {
    fn end(&self, status: TermStatus) {
        self.state.lock().unwrap().end = Some(status);
        self.cv.notify_all();
    }

    fn signals(&self) -> Vec<PtySignal> {
        self.state.lock().unwrap().signals.clone()
    }

    fn set_fg(&self, shell: bool, pgid: u32) {
        self.state.lock().unwrap().fg = Some(Foreground { shell, pgid });
    }
}

impl PtyControl for Fake {
    fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError> {
        self.state
            .lock()
            .unwrap()
            .resizes
            .push((cols, rows, px_w, px_h));
        Ok(())
    }

    fn signal(&self, sig: PtySignal) -> bool {
        let mut s = self.state.lock().unwrap();
        s.signals.push(sig);
        if s.end.is_some() {
            return false;
        }
        match sig {
            PtySignal::Hup if s.ignore_hup => {}
            PtySignal::Hup => s.end = Some(TermStatus::Exited(129)),
            PtySignal::Kill => s.end = Some(TermStatus::Exited(137)),
        }
        drop(s);
        self.cv.notify_all();
        true
    }

    fn foreground(&self) -> Option<Foreground> {
        self.state.lock().unwrap().fg
    }

    fn pid(&self) -> Option<u32> {
        self.state.lock().unwrap().pid
    }

    fn wait(&self, timeout: Duration) -> Option<TermStatus> {
        let s = self.state.lock().unwrap();
        let (s, _) = self
            .cv
            .wait_timeout_while(s, timeout, |s| s.end.is_none())
            .unwrap();
        s.end
    }
}

/// The program's side of the two pipes.
struct Program {
    fake: Arc<Fake>,
    /// What the program prints.
    output: std::io::PipeWriter,
    /// What reaches the program, read on a thread; disconnects at EOF.
    input: Receiver<Vec<u8>>,
}

impl Program {
    fn print(&mut self, bytes: &[u8]) {
        self.output.write_all(bytes).unwrap();
    }

    /// Reads input until it contains `needle`; panics with what came after `T`.
    fn expect_input(&self, needle: &[u8]) -> Vec<u8> {
        let deadline = Instant::now() + T;
        let mut got = Vec::new();
        while !got.windows(needle.len()).any(|w| w == needle) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.input.recv_timeout(left) {
                Ok(bytes) => got.extend(bytes),
                Err(e) => panic!("input {needle:?} not seen ({e:?}); got {got:?}"),
            }
        }
        got
    }

    /// The terminal closed the program's input: EOF within `T`.
    fn expect_input_closed(&self) {
        let deadline = Instant::now() + T;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.input.recv_timeout(left) {
                Ok(_) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => panic!("input still open"),
            }
        }
    }
}

fn attach_with(extras: SpawnExtras, fake: Fake) -> (Terminal, Arc<Wake>, Program) {
    let (out_r, out_w) = std::io::pipe().unwrap();
    let (mut in_r, in_w) = std::io::pipe().unwrap();
    let fake = Arc::new(fake);
    let wake = Arc::new(Wake::default());
    let term = Terminal::attach(
        AttachOptions {
            cols: 80,
            rows: 24,
            scrollback: 1000,
        },
        extras,
        PtyLink {
            output: out_r.into(),
            input: in_w.into(),
            control: fake.clone(),
        },
        notify(&wake),
    )
    .expect("attach");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = in_r.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let program = Program {
        fake,
        output: out_w,
        input: rx,
    };
    (term, wake, program)
}

fn attach() -> (Terminal, Arc<Wake>, Program) {
    attach_with(SpawnExtras::default(), Fake::default())
}

#[test]
fn attach_shows_output_and_sends_input_and_emulator_replies() {
    let (term, wake, mut p) = attach();
    assert_eq!(term.status(), TermStatus::Running);
    p.print(b"hello \x1b[1mremote\x1b[0m\r\n");
    wait_for(&term, &wake, T, |g| has_text(g, "hello remote"));
    term.write(b"ls\r").unwrap();
    p.expect_input(b"ls\r");
    // A cursor position query is answered through the input pipe.
    p.print(b"\x1b[6n");
    p.expect_input(b"\x1b[2;1R");
}

#[test]
fn attach_resize_goes_to_the_control_with_whole_window_pixels() {
    let (term, _wake, p) = attach();
    term.resize_with_pixels(100, 30, 9, 18).unwrap();
    assert_eq!(term.size(), (100, 30));
    assert_eq!(term.cell_pixels(), (9, 18));
    let grid = term.snapshot();
    assert_eq!((grid.cols, grid.rows), (100, 30));
    term.resize(80, 24).unwrap();
    assert_eq!(
        p.fake.state.lock().unwrap().resizes,
        [(100, 30, 900, 540), (80, 24, 0, 0)]
    );
    assert!(matches!(
        term.resize(0, 24),
        Err(TermError::BadSize { cols: 0, rows: 24 })
    ));
}

#[test]
fn attach_refuses_a_zero_size() {
    let (out_r, _out_w) = std::io::pipe().unwrap();
    let (_in_r, in_w) = std::io::pipe().unwrap();
    let r = Terminal::attach(
        AttachOptions {
            cols: 80,
            rows: 0,
            scrollback: 10,
        },
        SpawnExtras::default(),
        PtyLink {
            output: out_r.into(),
            input: in_w.into(),
            control: Arc::new(Fake::default()),
        },
        Arc::new(|| {}),
    );
    assert!(matches!(r, Err(TermError::BadSize { cols: 80, rows: 0 })));
}

#[test]
fn attach_pid_and_foreground_come_from_the_control() {
    let fake = Fake::default();
    fake.state.lock().unwrap().pid = Some(4242);
    let (term, _wake, p) = attach_with(SpawnExtras::default(), fake);
    assert_eq!(term.pid(), Some(4242));
    assert_eq!(term.foreground_pgid(), None);
    assert!(!term.shell_in_foreground());
    p.fake.set_fg(false, 77);
    assert_eq!(term.foreground_pgid(), Some(77));
    assert!(!term.shell_in_foreground());
    p.fake.set_fg(true, 4242);
    assert!(term.shell_in_foreground());
}

#[test]
fn attach_reports_the_programs_exit_status() {
    let (term, wake, mut p) = attach();
    p.print(b"done\r\n");
    wait_for(&term, &wake, T, |g| has_text(g, "done"));
    p.fake.end(TermStatus::Exited(3));
    assert_eq!(term.wait_exit(T), TermStatus::Exited(3));
    assert!(matches!(term.write(b"x"), Err(TermError::Closed)));
    assert!(!term.hang_up());
    drop(term);
    assert!(p.fake.signals().is_empty());
}

#[test]
fn attach_connection_lost_keeps_the_screen_and_refuses_input_and_signals() {
    let (term, wake, mut p) = attach();
    p.print(b"last words\r\n");
    wait_for(&term, &wake, T, |g| has_text(g, "last words"));
    let before = wake.count();
    p.fake.end(TermStatus::ConnectionLost);
    assert_eq!(term.wait_exit(T), TermStatus::ConnectionLost);
    // The UI hears of it without any output.
    let deadline = Instant::now() + T;
    while wake.count() == before && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(wake.count() > before, "no notify for the lost connection");
    assert!(has_text(&term.snapshot(), "last words"));
    assert!(matches!(term.write(b"x"), Err(TermError::Closed)));
    assert!(!term.hang_up());
    assert!(!term.force_kill());
    term.kill();
    drop(term);
    assert!(p.fake.signals().is_empty(), "{:?}", p.fake.signals());
}

#[test]
fn attach_drop_hangs_up_then_closes_both_pipes() {
    let (term, _wake, mut p) = attach();
    drop(term);
    assert_eq!(p.fake.signals(), [PtySignal::Hup]);
    p.expect_input_closed();
    let err = p.output.write_all(b"after").unwrap_err();
    assert_eq!(err.kind(), ErrorKind::BrokenPipe);
}

#[test]
fn attach_drop_kills_a_program_that_ignores_the_hangup() {
    let fake = Fake::default();
    fake.state.lock().unwrap().ignore_hup = true;
    let (term, _wake, p) = attach_with(SpawnExtras::default(), fake);
    drop(term);
    assert_eq!(p.fake.signals(), [PtySignal::Hup, PtySignal::Kill]);
    p.expect_input_closed();
}

#[test]
fn attach_hang_up_and_force_kill_signal_through_the_control() {
    let fake = Fake::default();
    fake.state.lock().unwrap().ignore_hup = true;
    let (term, _wake, p) = attach_with(SpawnExtras::default(), fake);
    assert!(term.hang_up());
    assert_eq!(
        term.wait_exit(Duration::from_millis(200)),
        TermStatus::Running
    );
    assert!(term.force_kill());
    assert_eq!(term.wait_exit(T), TermStatus::Exited(137));
    assert_eq!(p.fake.signals(), [PtySignal::Hup, PtySignal::Kill]);
}

#[test]
fn attach_scans_for_the_marker_and_attention() {
    let extras = SpawnExtras {
        marker: Some(b"<<MARK>>".to_vec()),
        attention: true,
        ..SpawnExtras::default()
    };
    let (term, wake, mut p) = attach_with(extras, Fake::default());
    p.print(b"a<<MARK>>b\x07\r\n");
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "ab"));
    assert!(!has_text(&grid, "MARK"), "{}", screen(&grid));
    assert!(term.marker_seen());
    let deadline = Instant::now() + T;
    let mut events = term.take_attention();
    while events.is_empty() && Instant::now() < deadline {
        std::thread::yield_now();
        events = term.take_attention();
    }
    assert!(!events.is_empty());
}

/// The program enters the alternate screen while `fg_shell` is the foreground answer, leaves it,
/// gets a key, then exits; returns whether its last screen is kept.
fn alt_kept(extras: SpawnExtras, fg_shell: bool) -> bool {
    let (term, wake, mut p) = attach_with(extras, Fake::default());
    p.fake.set_fg(fg_shell, 7);
    p.print(b"\x1b[?1049h\x1b[2J\x1b[HALT SCREEN");
    wait_for(&term, &wake, T, |g| {
        g.modes.alt_screen && has_text(g, "ALT SCREEN")
    });
    p.fake.set_fg(true, 7);
    p.print(b"\x1b[?1049l");
    wait_for(&term, &wake, T, |g| !g.modes.alt_screen);
    term.write(b"x").unwrap();
    p.expect_input(b"x");
    p.fake.end(TermStatus::Exited(0));
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    has_text(&term.snapshot(), "ALT SCREEN")
}

#[test]
fn attach_alt_screen_of_the_root_program_is_kept_after_exit() {
    assert!(alt_kept(SpawnExtras::default(), true));
}

#[test]
fn attach_alt_screen_of_a_program_the_shell_ran_is_dropped_by_a_key() {
    assert!(!alt_kept(SpawnExtras::default(), false));
}

#[test]
fn attach_alt_screen_under_a_program_host_is_dropped_by_a_key() {
    let extras = SpawnExtras {
        hosts_programs: true,
        ..SpawnExtras::default()
    };
    assert!(!alt_kept(extras, true));
}
