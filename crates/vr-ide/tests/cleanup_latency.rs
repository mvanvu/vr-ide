//! AC-C4 latency gate: typing stays as fast while the cleanup engine scans a 200k-entry tree
//! and a CPU-busy child (a stand-in for `cargo clean`) runs below it as when nothing runs.
//!
//! Slow and machine-dependent, so it runs only when asked for with `--ignored`; run it in release
//! through the heavy wrapper:
//! `cargo test --release -p vr-ide --test cleanup_latency -- --ignored --nocapture`
//!
//! No libtest harness (`harness = false` in Cargo.toml): `prio::command` puts the supervision
//! shim in front of the child by re-executing the current executable as `orch-shim --parent
//! <pid> ...`, which vr-ide's own `main` dispatches. Here the current executable is this test
//! binary, and libtest would reject those arguments (the child would exit 101 and never load the
//! CPU), so [`main`] dispatches the shim the same way vr-ide does and otherwise acts as a harness
//! for this one ignored test.
//!
//! The engine's own pieces carry the load, as a pass runs them: a worker thread lowered with
//! `prio::lower_current_thread` walking the tree with `fsx::walk`, and a child started with
//! `prio::command` / `prio::run` (nice 19, idle IO class). Two loaded runs, each gated:
//! - unpaced: no input pause, no PSI throttle; the worst case, where only the low priority
//!   protects the UI thread;
//! - throttled: the walk is paced by the product's `cleanup::throttle::Throttle` (real clock,
//!   real PSI probes) whose input counter the typist bumps on every key, as the window does.
//!
//! Gate for each: p95 during <= 1.10 x idle p95, or p95 during <= 16 ms.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use vr_config::{Keymap, Settings};
use vr_ide::app::App;
use vr_ide::cleanup::fsx::{self, WalkOpts};
use vr_ide::cleanup::prio::{self, ChildEnd};
use vr_ide::cleanup::probe::{Psi, RealClock, SysProbes};
use vr_ide::cleanup::throttle::{Flow, Gate, Pace, Throttle};
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::event_loop::{StepState, step};
use vr_ide::frontend::{CursorShape, Frontend};
use vr_ide::supervise::watchdog::Watchdog;

const KEYS: usize = 500;
const WARMUP: usize = 50;
const BUFFER_LINES: usize = 5_000;
/// A key every 5 ms: fast typing, and the load keeps running between keys.
const KEY_GAP: Duration = Duration::from_millis(5);
const TREE_DIRS: usize = 200;
const TREE_SUBDIRS: usize = 5;
const TREE_FILES: usize = 199;
const ABS_GATE: Duration = Duration::from_millis(16);
const PASS_LIMIT: Duration = Duration::from_secs(300);
/// How many of the newest typed keys the last frame must show. The editor does not wrap: it
/// scrolls sideways with the cursor, so only the end of the typed text is sure to be on screen.
const SHOWN_TAIL: usize = 16;
/// Frame rows a failed sanity check prints.
const FRAME_ROWS: usize = 12;

#[derive(Default)]
struct NullFrontend;

impl Frontend for NullFrontend {
    fn set_title(&mut self, _: &str) -> io::Result<()> {
        Ok(())
    }
    fn set_cursor_shape(&mut self, _: CursorShape) -> io::Result<()> {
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
        "{name:>10}: p50 {:>8.3} ms  p95 {:>8.3} ms  max {:>8.3} ms",
        ms(s.p50),
        ms(s.p95),
        ms(s.max)
    );
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn gate(name: &str, idle: &Stats, during: &Stats) {
    let limit = idle.p95.mul_f64(1.10);
    assert!(
        during.p95 <= limit || during.p95 <= ABS_GATE,
        "{name}: p95 {:.3} ms exceeds 1.10 x idle p95 ({:.3} ms) and the {} ms floor",
        ms(during.p95),
        ms(limit),
        ABS_GATE.as_millis()
    );
}

/// Line `i` (from 0) of the file the typist opens.
fn buffer_line(i: usize) -> String {
    format!("line {i:05} the quick brown fox jumps over the lazy dog")
}

fn make_buffer(path: &Path) {
    let mut f = fs::File::create(path).unwrap();
    for i in 0..BUFFER_LINES {
        writeln!(f, "{}", buffer_line(i)).unwrap();
    }
}

/// A long line cut to its two ends, so a failure message stays readable.
fn clip(s: &str) -> String {
    const END: usize = 60;
    let n = s.chars().count();
    if n <= 2 * END {
        return s.to_string();
    }
    let head: String = s.chars().take(END).collect();
    let tail: String = s.chars().skip(n - END).collect();
    format!("{head} ... {tail} ({n} chars)")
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

/// Counts batches, ends the walk when `stop` is set, then defers to the pass's own pacing.
struct Counted {
    /// `None`: unpaced.
    throttle: Option<Throttle>,
    stop: Arc<AtomicBool>,
    batches: Arc<AtomicUsize>,
}

impl Pace for Counted {
    fn batch(&mut self) -> Gate {
        self.batches.fetch_add(1, Ordering::Relaxed);
        if self.stop.load(Ordering::Relaxed) {
            return Gate::Stop;
        }
        self.throttle.as_mut().map_or(Gate::Go, |t| t.batch())
    }
    fn unlinked(&mut self, n: usize) -> Gate {
        self.throttle.as_mut().map_or(Gate::Go, |t| t.unlinked(n))
    }
}

impl Counted {
    fn flow(&self) -> Option<Flow> {
        self.throttle.as_ref().map(|t| t.flow())
    }
}

/// A throttle as a pass builds it (real clock, real PSI probes), fed by the typist's counter.
/// A zero baseline skips the 2 s baseline read; the machine's own pressure then counts as rise.
fn real_throttle(input: &Arc<AtomicU64>, stop: &Arc<AtomicBool>) -> Throttle {
    Throttle::with_baseline(
        Arc::new(RealClock),
        Arc::new(SysProbes::new()),
        input.clone(),
        stop.clone(),
        Instant::now() + PASS_LIMIT,
        Psi {
            io: Some(0.0),
            cpu: Some(0.0),
        },
    )
}

struct LoadReport {
    batches: usize,
    walks: usize,
    /// The throttle's flow when the walk ended (`None`: unpaced).
    flow: Option<Flow>,
    child: io::Result<ChildEnd>,
}

/// The scan worker and the busy child. Dropping it (also on a panic) sets Stop and joins both
/// threads, so no child outlives the test.
struct Load {
    stop: Arc<AtomicBool>,
    batches: Arc<AtomicUsize>,
    walks: Arc<AtomicUsize>,
    walker: Option<JoinHandle<Option<Flow>>>,
    child: Option<JoinHandle<io::Result<ChildEnd>>>,
}

impl Load {
    /// `input`: `Some` paces the walk with a real [`Throttle`] on that counter.
    fn start(tree: PathBuf, input: Option<Arc<AtomicU64>>) -> Load {
        let stop = Arc::new(AtomicBool::new(false));
        let batches = Arc::new(AtomicUsize::new(0));
        let walks = Arc::new(AtomicUsize::new(0));
        let walker = {
            let (stop, batches, walks) = (stop.clone(), batches.clone(), walks.clone());
            std::thread::spawn(move || {
                prio::lower_current_thread();
                let mut pace = Counted {
                    throttle: input.map(|i| real_throttle(&i, &stop)),
                    stop: stop.clone(),
                    batches,
                };
                while !stop.load(Ordering::Relaxed) {
                    let sum = fsx::walk(&tree, &WalkOpts::default(), &mut pace).unwrap();
                    if !sum.partial {
                        walks.fetch_add(1, Ordering::Relaxed);
                    }
                }
                pace.flow()
            })
        };
        let child = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let argv: Vec<OsString> = ["sh", "-c", "while :; do :; done"]
                    .iter()
                    .map(OsString::from)
                    .collect();
                let mut cmd = prio::command(&argv, PASS_LIMIT);
                let dog = Watchdog::new();
                let deadline = Instant::now() + PASS_LIMIT;
                prio::run(&dog, &mut cmd, deadline, &|| stop.load(Ordering::Relaxed))
            })
        };
        Load {
            stop,
            batches,
            walks,
            walker: Some(walker),
            child: Some(child),
        }
    }

    fn batches(&self) -> usize {
        self.batches.load(Ordering::Relaxed)
    }

    fn finish(mut self) -> LoadReport {
        self.stop.store(true, Ordering::Relaxed);
        let flow = self.walker.take().unwrap().join().unwrap();
        let child = self.child.take().unwrap().join().unwrap();
        LoadReport {
            batches: self.batches(),
            walks: self.walks.load(Ordering::Relaxed),
            flow,
            child,
        }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.walker.take() {
            let _ = w.join();
        }
        if let Some(c) = self.child.take() {
            let _ = c.join();
        }
    }
}

struct Typist {
    terminal: Terminal<TestBackend>,
    frontend: NullFrontend,
    state: StepState,
    app: App,
    /// Bumped on every key, as the window's input count is.
    input: Arc<AtomicU64>,
    /// Every key pressed so far, in order: what line 1 of the document must start with.
    typed: String,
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
        // A file tab opens in read mode, where a letter edits nothing (D145).
        app.enter_edit_mode();
        assert!(app.edit_mode(), "the opened file is not in edit mode");
        let mut t = Typist {
            terminal: Terminal::new(TestBackend::new(120, 40)).unwrap(),
            frontend: NullFrontend,
            state: StepState::default(),
            app,
            input: Arc::new(AtomicU64::new(0)),
            typed: String::new(),
        };
        t.press('x'); // the first frame
        t.assert_keys_landed("first key");
        t
    }

    fn press(&mut self, c: char) -> Duration {
        self.typed.push(c);
        self.input.fetch_add(1, Ordering::Relaxed);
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

    /// The last frame, one string per row.
    fn rows(&self) -> Vec<String> {
        let buf = self.terminal.backend().buffer();
        buf.content()
            .chunks(usize::from(buf.area.width).max(1))
            .map(|row| row.iter().map(|c| c.symbol()).collect())
            .collect()
    }

    /// Line 1 of the active document without its line break (`None`: no tab is open).
    fn first_line(&self) -> Option<String> {
        let doc = self.app.active_doc()?;
        let line = doc.buffer.text().line(0).to_string();
        Some(line.trim_end_matches(['\n', '\r']).to_string())
    }

    /// The sanity check of a run: every key pressed so far is in the document, in order, in
    /// front of line 1's own text, and the last frame shows the newest ones. Without it the
    /// run would time frames of an editor that takes no keys. A failure prints the state that
    /// decides where a key goes and the top of the frame.
    fn assert_keys_landed(&self, run: &str) {
        let want = format!("{}{}", self.typed, buffer_line(0));
        let line = self.first_line();
        let newest = &self.typed[self.typed.len().saturating_sub(SHOWN_TAIL)..];
        let rows = self.rows();
        let in_document = line.as_deref() == Some(want.as_str());
        let in_frame = rows.iter().any(|r| r.contains(newest));
        if in_document && in_frame {
            return;
        }
        let app = &self.app;
        let found = line
            .as_deref()
            .map_or_else(|| "<no document>".to_string(), clip);
        let head = app
            .active_doc()
            .map(|d| d.buffer.selection().primary().head);
        let scroll = app.views.get(app.active).map(|v| (v.top, v.left));
        let notices: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
        let area = self.terminal.backend().buffer().area;
        let top: Vec<String> = rows
            .iter()
            .take(FRAME_ROWS)
            .enumerate()
            .map(|(y, r)| format!("{y:>3}|{}", r.trim_end()))
            .collect();
        panic!(
            "{run}: the typed keys did not reach the buffer: the test does not exercise the editor\n\
             all keys in line 1 of the document: {in_document}; newest keys in the frame: {in_frame}\n\
             keys typed: {}\n\
             line 1 wanted: {}\n\
             line 1 found:  {found}\n\
             the frame must show: {newest:?}\n\
             focus {:?}, edit_mode {}, dialog open {}, palette open {}, tabs {}, active tab {}\n\
             cursor at char {head:?}, view (top, left) {scroll:?}\n\
             notices: {notices:?}\n\
             frame {}x{}, first {FRAME_ROWS} rows:\n{}",
            self.typed.len(),
            clip(&want),
            app.focus,
            app.edit_mode(),
            app.dialog.is_some(),
            app.palette.is_some(),
            app.docs.len(),
            app.active,
            area.width,
            area.height,
            top.join("\n")
        );
    }

    /// A loaded run: the load starts, settles for 500 ms, the keys are timed, the load ends.
    fn loaded(&mut self, tree: &Path, throttled: bool) -> (Stats, LoadReport, usize) {
        let load = Load::start(tree.to_path_buf(), throttled.then(|| self.input.clone()));
        std::thread::sleep(Duration::from_millis(500));
        let before = load.batches();
        let during = stats(self.run());
        let in_run = load.batches() - before;
        (during, load.finish(), in_run)
    }
}

fn report(name: &str, s: &Stats, r: &LoadReport, in_run: usize) {
    show(name, s);
    println!(
        "{name:>10}: walk batches {} ({in_run} during the keys), full walks {}, throttle flow {:?}",
        r.batches, r.walks, r.flow
    );
}

fn child_ended_by_stop(name: &str, r: &LoadReport) {
    assert!(
        matches!(r.child, Ok(ChildEnd::Ended { by_stop: true, .. })),
        "{name}: the busy child was not ended by Stop (leak): {:?}",
        r.child
    );
}

const TEST_NAME: &str = "typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate";
const IGNORE_REASON: &str =
    "latency gate: run in release through the heavy wrapper (see the module docs)";

/// What cargo asked of this one-test binary, read as libtest reads it.
#[derive(Debug, Default)]
struct HarnessArgs {
    /// `--ignored` / `--include-ignored`: the gate runs.
    run_ignored: bool,
    list: bool,
    exact: bool,
    filters: Vec<String>,
    skips: Vec<String>,
}

impl HarnessArgs {
    /// libtest options that take a value as the next argument.
    const WITH_VALUE: &[&str] = &[
        "--test-threads",
        "--skip",
        "--format",
        "--color",
        "--logfile",
        "--shuffle-seed",
        "-Z",
    ];

    fn parse(args: &[OsString]) -> HarnessArgs {
        let mut h = HarnessArgs::default();
        let mut it = args.iter().map(|a| a.to_string_lossy().into_owned());
        while let Some(a) = it.next() {
            match a.as_str() {
                "--ignored" | "--include-ignored" => h.run_ignored = true,
                "--list" => h.list = true,
                "--exact" => h.exact = true,
                "--skip" => h.skips.extend(it.next()),
                _ if a.starts_with("--skip=") => h.skips.push(a["--skip=".len()..].to_string()),
                _ if Self::WITH_VALUE.contains(&a.as_str()) => {
                    it.next();
                }
                // Every other flag (--nocapture, --quiet, --test-threads=N, ...) changes nothing
                // for a single sequential test.
                _ if a.starts_with('-') => {}
                _ => h.filters.push(a),
            }
        }
        h
    }

    /// The test passes the name filters and no `--skip` matches it.
    fn selects(&self, name: &str) -> bool {
        let hit = |f: &String| {
            if self.exact {
                f == name
            } else {
                name.contains(f.as_str())
            }
        };
        (self.filters.is_empty() || self.filters.iter().any(hit))
            && !self.skips.iter().any(|s| name.contains(s.as_str()))
    }
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // The child's supervision shim, re-executed from this binary by `prio::command`.
    if let Some(rest) = vr_ide::cli::orch_shim(&args) {
        std::process::exit(vr_ide::supervise::shim::main(rest));
    }
    let h = HarnessArgs::parse(&args);
    let selected = h.selects(TEST_NAME);
    if h.list {
        if selected {
            println!("{TEST_NAME}: test");
        }
        return;
    }
    if !selected {
        println!(
            "\nrunning 0 tests\n\n\
             test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n"
        );
        return;
    }
    if !h.run_ignored {
        println!(
            "\nrunning 1 test\ntest {TEST_NAME} ... ignored, {IGNORE_REASON}\n\n\
             test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n"
        );
        return;
    }
    println!("\nrunning 1 test");
    // A failed gate panics: the process exits 101 with the message, as a libtest failure does.
    typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate();
    println!(
        "test {TEST_NAME} ... ok\n\n\
         test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
    );
}

fn typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.txt");
    make_buffer(&file);
    let tree = dir.path().join("tree");
    make_tree(&tree);

    let mut typist = Typist::new(&file, dir.path());
    let idle = stats(typist.run());
    typist.assert_keys_landed("idle");

    let (unpaced, unpaced_report, unpaced_run) = typist.loaded(&tree, false);
    typist.assert_keys_landed("unpaced");
    let (throttled, throttled_report, throttled_run) = typist.loaded(&tree, true);
    typist.assert_keys_landed("throttled");

    show("idle", &idle);
    report("unpaced", &unpaced, &unpaced_report, unpaced_run);
    report("throttled", &throttled, &throttled_report, throttled_run);

    child_ended_by_stop("unpaced", &unpaced_report);
    child_ended_by_stop("throttled", &throttled_report);
    assert!(
        unpaced_run > 0,
        "the unpaced scan made no progress while typing: no load was applied"
    );
    assert!(
        throttled_report.flow == Some(Flow::PausedInput) || throttled_run < unpaced_run,
        "the throttle was not in the loop: flow {:?}, batches {throttled_run} vs {unpaced_run}",
        throttled_report.flow
    );
    gate("unpaced", &idle, &unpaced);
    gate("throttled", &idle, &throttled);
}
