//! AC-C4 latency gate: typing stays as fast while the cleanup engine scans a 200k-entry tree
//! and a CPU-busy child (a stand-in for `cargo clean`) runs below it as when nothing runs.
//!
//! Slow and machine-dependent, so it is `#[ignore]`; run it in release through the heavy
//! wrapper:
//! `cargo test --release -p vr-ide --test cleanup_latency -- --ignored --nocapture`
//!
//! The engine's own pieces carry the load, as a pass runs them: a worker thread lowered with
//! `prio::lower_current_thread` walking the tree with `fsx::walk`, and a child started with
//! `prio::command` / `prio::run` (nice 19, idle IO class). The walk is deliberately unpaced
//! (no input pause, no PSI throttle): the worst case, where only the low priority protects
//! the UI thread. Gate: p95 during <= 1.10 x idle p95, or p95 during <= 16 ms.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use vr_config::{Keymap, Settings};
use vr_ide::app::App;
use vr_ide::cleanup::fsx::{self, WalkOpts};
use vr_ide::cleanup::prio::{self, ChildEnd};
use vr_ide::cleanup::throttle::{Gate, Pace};
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::event_loop::{StepState, step};
use vr_ide::frontend::{CursorShape, Frontend};
use vr_ide::orch::watchdog::Watchdog;

const KEYS: usize = 500;
const WARMUP: usize = 50;
const BUFFER_LINES: usize = 5_000;
/// A key every 5 ms: fast typing, and the load keeps running between keys.
const KEY_GAP: Duration = Duration::from_millis(5);
const TREE_DIRS: usize = 200;
const TREE_SUBDIRS: usize = 5;
const TREE_FILES: usize = 199;
const ABS_GATE: Duration = Duration::from_millis(16);

#[derive(Default)]
struct NullFrontend;

impl Frontend for NullFrontend {
    fn set_title(&mut self, _: &str) -> std::io::Result<()> {
        Ok(())
    }
    fn set_cursor_shape(&mut self, _: CursorShape) -> std::io::Result<()> {
        Ok(())
    }
    fn set_ime_area(&mut self, _: Option<Rect>) {}
    fn request_attention(&mut self) {}
    fn keyboard_enhanced(&self) -> bool {
        false
    }
}

struct Stats {
    p50: Duration,
    p95: Duration,
    max: Duration,
}

fn stats(mut v: Vec<Duration>) -> Stats {
    v.sort();
    let at = |q: f64| v[((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1];
    Stats {
        p50: at(0.50),
        p95: at(0.95),
        max: *v.last().unwrap(),
    }
}

fn show(name: &str, s: &Stats) {
    println!(
        "{name:>7}: p50 {:>8.3} ms  p95 {:>8.3} ms  max {:>8.3} ms",
        ms(s.p50),
        ms(s.p95),
        ms(s.max)
    );
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn make_buffer(path: &Path) {
    let mut f = fs::File::create(path).unwrap();
    for i in 0..BUFFER_LINES {
        writeln!(f, "line {i:05} the quick brown fox jumps over the lazy dog").unwrap();
    }
}

/// 200_000 empty files plus 1_200 folders under `root`.
fn make_tree(root: &Path) {
    for d in 0..TREE_DIRS {
        for s in 0..TREE_SUBDIRS {
            let dir = root.join(format!("d{d:03}")).join(format!("s{s}"));
            fs::create_dir_all(&dir).unwrap();
            for f in 0..TREE_FILES {
                fs::File::create(dir.join(format!("f{f:03}"))).unwrap();
            }
        }
    }
}

/// Counts batches and ends the walk when `stop` is set.
struct CountingPace {
    stop: Arc<AtomicBool>,
    batches: Arc<AtomicUsize>,
}

impl Pace for CountingPace {
    fn batch(&mut self) -> Gate {
        self.batches.fetch_add(1, Ordering::Relaxed);
        if self.stop.load(Ordering::Relaxed) {
            Gate::Stop
        } else {
            Gate::Go
        }
    }
    fn unlinked(&mut self, _: usize) -> Gate {
        Gate::Go
    }
}

struct Typist {
    terminal: Terminal<TestBackend>,
    frontend: NullFrontend,
    state: StepState,
    app: App,
}

impl Typist {
    fn new(file: &Path, root: &Path) -> Typist {
        let mut app = App::new(
            root.to_path_buf(),
            Keymap::load(None).0,
            Settings::default(),
            Box::new(MemoryClipboard::new()),
        );
        app.open_path(file).unwrap();
        let mut t = Typist {
            terminal: Terminal::new(TestBackend::new(120, 40)).unwrap(),
            frontend: NullFrontend,
            state: StepState::default(),
            app,
        };
        t.press('x'); // the first frame
        t
    }

    fn press(&mut self, c: char) -> Duration {
        let key = Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        let t0 = Instant::now();
        step(
            &mut self.terminal,
            &mut self.frontend,
            &mut self.state,
            &mut self.app,
            [key],
            t0,
        )
        .unwrap();
        t0.elapsed()
    }

    /// `WARMUP` untimed keys, then `KEYS` timed ones, one every `KEY_GAP`.
    fn run(&mut self) -> Vec<Duration> {
        for _ in 0..WARMUP {
            self.press('x');
            std::thread::sleep(KEY_GAP);
        }
        let mut out = Vec::with_capacity(KEYS);
        for i in 0..KEYS {
            out.push(self.press((b'a' + (i % 26) as u8) as char));
            std::thread::sleep(KEY_GAP);
        }
        out
    }

    fn screen(&self) -> String {
        self.terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }
}

#[test]
#[ignore = "latency gate: run in release through the heavy wrapper (see the module docs)"]
fn typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.txt");
    make_buffer(&file);
    let tree = dir.path().join("tree");
    make_tree(&tree);

    let mut typist = Typist::new(&file, dir.path());
    let idle = stats(typist.run());
    assert!(
        typist.screen().contains("xxxxxxxx"),
        "the typed keys did not reach the buffer: the test does not exercise the editor"
    );

    // The load: the scan worker and the CPU-busy child, both started the way a pass does.
    let stop = Arc::new(AtomicBool::new(false));
    let batches = Arc::new(AtomicUsize::new(0));
    let walks = Arc::new(AtomicUsize::new(0));
    let walker = {
        let (stop, batches, walks, tree) = (stop.clone(), batches.clone(), walks.clone(), tree);
        std::thread::spawn(move || {
            prio::lower_current_thread();
            let mut pace = CountingPace {
                stop: stop.clone(),
                batches,
            };
            while !stop.load(Ordering::Relaxed) {
                let sum = fsx::walk(&tree, &WalkOpts::default(), &mut pace).unwrap();
                if !sum.partial {
                    walks.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
    };
    let end: Arc<Mutex<Option<ChildEnd>>> = Arc::new(Mutex::new(None));
    let child = {
        let (stop, end) = (stop.clone(), end.clone());
        std::thread::spawn(move || {
            let argv: Vec<OsString> = ["sh", "-c", "while :; do :; done"]
                .iter()
                .map(OsString::from)
                .collect();
            let mut cmd = prio::command(&argv, Duration::from_secs(300));
            let dog = Watchdog::new();
            let deadline = Instant::now() + Duration::from_secs(300);
            let r = prio::run(&dog, &mut cmd, deadline, &|| stop.load(Ordering::Relaxed));
            *end.lock().unwrap() = r.ok();
        })
    };
    // The load is in place before the first timed key.
    std::thread::sleep(Duration::from_millis(500));
    let before = batches.load(Ordering::Relaxed);

    let during = stats(typist.run());

    let scanned = batches.load(Ordering::Relaxed) - before;
    stop.store(true, Ordering::Relaxed);
    walker.join().unwrap();
    child.join().unwrap();
    let child_end = *end.lock().unwrap();

    show("idle", &idle);
    show("during", &during);
    println!(
        "load: {scanned} walk batches during the run, {} full 200k walks finished",
        walks.load(Ordering::Relaxed)
    );

    assert!(
        matches!(child_end, Some(ChildEnd::Ended { by_stop: true, .. })),
        "the busy child was not ended by Stop (leak): {child_end:?}"
    );
    assert!(
        scanned > 0,
        "the scan made no progress while typing: no load was applied"
    );
    let limit = idle.p95.mul_f64(1.10);
    assert!(
        during.p95 <= limit || during.p95 <= ABS_GATE,
        "p95 during load {:.3} ms exceeds 1.10 x idle p95 ({:.3} ms) and the {} ms floor",
        ms(during.p95),
        ms(limit),
        ABS_GATE.as_millis()
    );
}
