//! Project search and replace panel through the `App` (AC-11, AC-12).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_search::{ProjectMatch, SearchMsg};

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::dialog::DialogAction;
use crate::commands::search::{self, Field, Row, Status, Target};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

use crate::app_tests::press;

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

/// A project with `files` (root-relative path, content) and the app on it.
fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, App) {
    let d = tempfile::tempdir().unwrap();
    for (p, body) in files {
        let path = d.path().join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let (app, _) = test_app(d.path());
    (d, app)
}

/// How long the search / replace may go without any visible progress before a test gives up.
const STALL_LIMIT: Duration = Duration::from_secs(20);

/// What the panel shows of the work done so far: grows while the search or replace advances.
fn progress(app: &App) -> usize {
    let found: usize = app.search.groups.iter().map(|g| 1 + g.matches.len()).sum();
    let preview = app.search.preview.as_ref().map_or(0, |p| {
        p.files.len() + p.files.iter().filter(|f| f.result.is_some()).count()
    });
    found + preview
}

/// Takes search results until the search and the preview / replace worker are done (test
/// helper; the app never blocks). The replace worker fsyncs every file, so on a loaded
/// disk its wall time is unbounded; the wait fails only when nothing advanced for
/// `STALL_LIMIT`, which is a hang.
pub(crate) fn wait_search(app: &mut App) {
    let mut watch = StallWatch::new(STALL_LIMIT, ABSOLUTE_LIMIT, progress(app));
    loop {
        app.drain_search();
        if !app.search.running() && !app.search.busy() {
            return;
        }
        watch.check(progress(app));
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Absolute ceiling of one wait, for work that keeps growing without end.
const ABSOLUTE_LIMIT: Duration = Duration::from_secs(600);

/// Fails a wait that stops advancing. Only a new high-water mark of the progress counts, so a
/// search that clears and refills its results over and over (a restart loop) stalls too.
struct StallWatch {
    best: usize,
    since: Instant,
    started: Instant,
    stall: Duration,
    ceiling: Duration,
}

impl StallWatch {
    fn new(stall: Duration, ceiling: Duration, start: usize) -> StallWatch {
        let now = Instant::now();
        StallWatch {
            best: start,
            since: now,
            started: now,
            stall,
            ceiling,
        }
    }

    fn check(&mut self, progress: usize) {
        if progress > self.best {
            self.best = progress;
            self.since = Instant::now();
        }
        assert!(self.since.elapsed() < self.stall, "search did not finish");
        assert!(
            self.started.elapsed() < self.ceiling,
            "search still growing after {:?}",
            self.ceiling
        );
    }
}

#[test]
#[should_panic(expected = "search did not finish")]
fn stall_watch_fails_a_refill_loop() {
    let mut watch = StallWatch::new(Duration::from_millis(100), Duration::from_secs(60), 0);
    // Results cleared and refilled: the counter oscillates 0..=5 forever.
    for round in 0..10_000usize {
        watch.check(round % 6);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn stall_watch_accepts_steady_growth() {
    let mut watch = StallWatch::new(Duration::from_millis(100), Duration::from_secs(60), 0);
    for n in 1..=150 {
        watch.check(n);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Opens the panel, types `query` and runs it to the end.
fn search_for(app: &mut App, query: &str) {
    crate::app_tests::run(app, "search.project");
    typ(app, query);
    app.handle_key(key(KeyCode::Enter));
    wait_search(app);
}

fn rel(app: &App, p: &Path) -> String {
    app.display_path(p)
}

fn group_counts(app: &App) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = app
        .search
        .groups
        .iter()
        .map(|g| (rel(app, &g.path), g.matches.len()))
        .collect();
    v.sort();
    v
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

/// Text of the find box (Project scope) in the last frame, rows joined by spaces, runs of
/// spaces collapsed (wrapped messages read as one line).
fn panel_text(app: &App, t: &Terminal<TestBackend>) -> String {
    let a = app.layout.find_bar;
    let buf = t.backend().buffer();
    let mut s = String::new();
    for y in a.y..a.y + a.height {
        for x in a.x..a.x + a.width {
            s.push_str(buf[(x, y)].symbol());
        }
        s.push(' ');
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn pm(root: &Path, file: &str, line: usize, text: &str) -> ProjectMatch {
    ProjectMatch {
        path: root.join(file),
        line,
        col: 1,
        line_text: text.to_string(),
        match_range: (0, text.chars().count()),
    }
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn project_search_lists_results_grouped_by_file() {
    let (_d, mut app) = project(&[
        ("src/a.rs", "let needle = 1;\nno\nneedle();\n"),
        ("src/b/c.rs", "// needle\n"),
        ("d.txt", "nothing\n"),
    ]);
    crate::app_tests::run(&mut app, "search.project");
    assert!(app.search.visible);
    assert_eq!(app.focus, Focus::Search);
    assert_eq!(app.search.field, Field::Query);
    typ(&mut app, "needle");
    app.handle_key(key(KeyCode::Enter));
    wait_search(&mut app);
    assert_eq!(
        group_counts(&app),
        vec![("src/a.rs".to_string(), 2), ("src/b/c.rs".to_string(), 1)]
    );
    assert!(matches!(app.search.status, Status::Done { matches: 3, .. }));
    // Each file row is followed by its matches.
    let rows = app.search.rows();
    assert_eq!(rows.len(), 5);
    assert!(matches!(rows[0], Row::File(_)));
    let t = draw(&mut app, 80, 24);
    let text = panel_text(&app, &t);
    assert!(text.contains("a.rs") && text.contains("c.rs"), "{text}");
    assert!(text.contains("3 results in 2 files"), "{text}");
    assert!(text.contains("needle();"), "{text}");
}

#[test]
fn project_search_streams_batches() {
    let (d, mut app) = project(&[]);
    let root = d.path().to_path_buf();
    crate::app_tests::run(&mut app, "search.project");
    let (tx, rx) = mpsc::channel();
    search::attach(&mut app, rx, Arc::new(AtomicBool::new(false)));
    assert_eq!(app.search.status, Status::Running);
    tx.send(SearchMsg::Batch(vec![pm(&root, "a.rs", 1, "x")]))
        .unwrap();
    app.drain_search();
    // The first batch is listed before the search is done.
    assert_eq!(group_counts(&app), vec![("a.rs".to_string(), 1)]);
    assert_eq!(app.search.status, Status::Running);
    let t = draw(&mut app, 80, 24);
    assert!(panel_text(&app, &t).contains("a.rs"));
    tx.send(SearchMsg::Batch(vec![
        pm(&root, "b.rs", 2, "y"),
        pm(&root, "a.rs", 3, "z"),
    ]))
    .unwrap();
    app.drain_search();
    assert_eq!(
        group_counts(&app),
        vec![("a.rs".to_string(), 2), ("b.rs".to_string(), 1)]
    );
    tx.send(SearchMsg::Done {
        files: 9,
        matches: 3,
        elapsed: Duration::from_millis(5),
    })
    .unwrap();
    app.drain_search();
    assert!(!app.search.running());
    assert!(matches!(app.search.status, Status::Done { matches: 3, .. }));
}

#[test]
fn enter_on_result_opens_file_at_line_col() {
    let (_d, mut app) = project(&[("a.rs", "x\n  let needle = 1;\n"), ("b.rs", "needle\n")]);
    search_for(&mut app, "needle");
    // Down leaves the query field for the results; walk to the match in a.rs.
    let want = |app: &App, r: Row| match r {
        Row::Match(g, _) => app.search.groups[g].path.ends_with("a.rs"),
        Row::File(_) | Row::Root(_) => false,
    };
    for _ in 0..6 {
        let rows = app.search.rows();
        if app.search.field == Field::Results && want(&app, rows[app.search.selected]) {
            break;
        }
        app.handle_key(key(KeyCode::Down));
    }
    assert_eq!(app.search.field, Field::Results);
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.search.visible, "the panel stays");
    let doc = app.active_doc().unwrap();
    assert!(doc.path.as_ref().unwrap().ends_with("a.rs"));
    let r = doc.buffer.selection().primary();
    // Line 2, column 7: the match is selected.
    assert_eq!((r.from(), r.to()), (2 + 6, 2 + 6 + 6));
    // f4 / shift+f4 walk the results from the editor, wrapping.
    crate::app_tests::run(&mut app, "search.next_result");
    let name = |app: &App| app.active_name();
    let other = name(&app);
    assert_ne!(other, "a.rs");
    assert_eq!(
        app.active_doc()
            .unwrap()
            .buffer
            .selection()
            .primary()
            .from(),
        0
    );
    crate::app_tests::run(&mut app, "search.next_result");
    assert_eq!(name(&app), "a.rs");
    crate::app_tests::run(&mut app, "search.prev_result");
    assert_eq!(name(&app), other);
}

#[test]
fn search_panel_cancel_on_new_query() {
    // Through the channel: a new search drops what the old one still sends.
    let (d, mut app) = project(&[]);
    let root = d.path().to_path_buf();
    crate::app_tests::run(&mut app, "search.project");
    let (tx1, rx1) = mpsc::channel();
    let cancel1 = Arc::new(AtomicBool::new(false));
    search::attach(&mut app, rx1, cancel1.clone());
    let (tx2, rx2) = mpsc::channel();
    search::attach(&mut app, rx2, Arc::new(AtomicBool::new(false)));
    assert!(
        cancel1.load(Ordering::SeqCst),
        "the old search is cancelled"
    );
    let _ = tx1.send(SearchMsg::Batch(vec![pm(&root, "old.rs", 1, "old")]));
    tx2.send(SearchMsg::Batch(vec![pm(&root, "new.rs", 1, "new")]))
        .unwrap();
    app.drain_search();
    assert_eq!(group_counts(&app), vec![("new.rs".to_string(), 1)]);

    // For real: Enter on a new query cancels the running walk.
    let files: Vec<(String, String)> = (0..400)
        .map(|i| {
            let body = if i % 2 == 0 { "aaa\n" } else { "bbb\n" };
            (format!("f{i:03}.txt"), body.to_string())
        })
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (_d, mut app) = project(&refs);
    crate::app_tests::run(&mut app, "search.project");
    typ(&mut app, "aaa");
    app.handle_key(key(KeyCode::Enter));
    let first = app.search.run.as_ref().unwrap().cancel.clone();
    for _ in 0..3 {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(&mut app, "bbb");
    app.handle_key(key(KeyCode::Enter));
    assert!(first.load(Ordering::SeqCst));
    wait_search(&mut app);
    let lines: Vec<&str> = app
        .search
        .groups
        .iter()
        .flat_map(|g| g.matches.iter().map(|m| m.line_text.as_str()))
        .collect();
    assert_eq!(lines.len(), 200);
    assert!(
        lines.iter().all(|l| *l == "bbb"),
        "results of the old query"
    );
}

#[test]
fn search_errors_are_shown() {
    let (_d, mut app) = project(&[]);
    crate::app_tests::run(&mut app, "search.project");
    let (tx, rx) = mpsc::channel();
    search::attach(&mut app, rx, Arc::new(AtomicBool::new(false)));
    for e in [
        "1 file larger than 32 MB not searched",
        "more than 100000 matches; search stopped",
    ] {
        tx.send(SearchMsg::Error(e.to_string())).unwrap();
    }
    tx.send(SearchMsg::Done {
        files: 1,
        matches: 100_000,
        elapsed: Duration::ZERO,
    })
    .unwrap();
    app.drain_search();
    assert_eq!(app.search.errors.len(), 2);
    let n = notices(&app);
    assert!(n.contains("larger than 32 MB not searched"), "{n}");
    assert!(n.contains("search stopped"), "{n}");
    app.notices.clear();
    let t = draw(&mut app, 80, 24);
    let text = panel_text(&app, &t);
    assert!(text.contains("larger than 32 MB not searched"), "{text}");
    assert!(text.contains("search stopped"), "{text}");

    // A real file over 32 MB.
    let (d, mut app) = project(&[("small.txt", "needle\n")]);
    let mut big = vec![b'x'; 33 * 1024 * 1024];
    big[..7].copy_from_slice(b"needle\n");
    std::fs::write(d.path().join("big.txt"), big).unwrap();
    search_for(&mut app, "needle");
    assert_eq!(group_counts(&app), vec![("small.txt".to_string(), 1)]);
    assert!(
        app.search.errors.iter().any(|e| e.contains("32 MB")),
        "{:?}",
        app.search.errors
    );
}

/// Opens the replace panel, searches `query`, types `replacement` and asks for the
/// preview (Enter in the replace field); waits for it.
fn preview(app: &mut App, query: &str, replacement: &str) {
    crate::app_tests::run(app, "search.replace_project");
    assert!(app.search.visible && app.search.replace_mode);
    typ(app, query);
    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.search.field, Field::Replace);
    typ(app, replacement);
    app.handle_key(key(KeyCode::Enter));
    wait_search(app);
    assert!(app.search.preview.is_some(), "no preview: {}", notices(app));
}

fn preview_index(app: &App, name: &str) -> usize {
    app.search
        .preview
        .as_ref()
        .unwrap()
        .files
        .iter()
        .position(|f| f.path.ends_with(name))
        .unwrap_or_else(|| panic!("{name} not in the preview"))
}

/// Enter on the preview, then Replace in the confirm dialog (Cancel is the default); waits
/// for the replace.
fn confirm(app: &mut App) {
    app.handle_key(key(KeyCode::Enter));
    let d = app.dialog.as_ref().expect("confirm dialog");
    assert!(matches!(d.action, DialogAction::ReplaceInFiles));
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("confirm expected")
    };
    assert_eq!(c.buttons[c.selected], "Cancel", "Cancel is the default");
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none());
    wait_search(app);
}

fn result(app: &App, name: &str) -> Option<Result<usize, String>> {
    let i = preview_index(app, name);
    app.search.preview.as_ref().unwrap().files[i].result.clone()
}

fn read(d: &tempfile::TempDir, name: &str) -> String {
    std::fs::read_to_string(d.path().join(name)).unwrap()
}

#[test]
fn project_replace_preview_and_confirm() {
    let (d, mut app) = project(&[
        ("a.txt", "foo 1\nfoo 2\n"),
        ("b.txt", "foo b\n"),
        ("c.txt", "foo c\n"),
    ]);
    app.open_path(Path::new("c.txt")).unwrap();
    preview(&mut app, "foo", "bar");
    let p = app.search.preview.as_ref().unwrap();
    assert_eq!(p.files.len(), 3);
    assert!(p.files.iter().all(|f| f.checked && f.error.is_none()));
    let a = &p.files[preview_index(&app, "a.txt")];
    assert_eq!(a.count, 2);
    assert_eq!(a.hunks[0].before, "foo 1");
    assert_eq!(a.hunks[0].after, "bar 1");
    assert!(matches!(a.target, Target::Disk { .. }));
    let c = &p.files[preview_index(&app, "c.txt")];
    assert!(matches!(c.target, Target::Buffer { .. }), "open file");
    // Nothing is written by the preview.
    assert_eq!(read(&d, "a.txt"), "foo 1\nfoo 2\n");
    let t = draw(&mut app, 120, 40);
    let text = panel_text(&app, &t);
    assert!(text.contains("bar 1"), "{text}");

    // Uncheck b.txt with Space on its row.
    let b = preview_index(&app, "b.txt");
    for _ in 0..20 {
        let p = app.search.preview.as_ref().unwrap();
        if p.rows()[p.selected] == search::PreviewRow::File(b) {
            break;
        }
        app.handle_key(key(KeyCode::Down));
    }
    app.handle_key(key(KeyCode::Char(' ')));
    assert!(!app.search.preview.as_ref().unwrap().files[b].checked);
    confirm(&mut app);

    assert_eq!(read(&d, "a.txt"), "bar 1\nbar 2\n");
    assert_eq!(read(&d, "b.txt"), "foo b\n", "unchecked file untouched");
    assert_eq!(
        read(&d, "c.txt"),
        "foo c\n",
        "open file not written behind its tab"
    );
    assert_eq!(result(&app, "a.txt"), Some(Ok(2)));
    assert_eq!(result(&app, "b.txt"), None);
    assert_eq!(result(&app, "c.txt"), Some(Ok(1)));
    let ci = app
        .docs
        .iter()
        .position(|doc| doc.path.as_ref().unwrap().ends_with("c.txt"))
        .unwrap();
    assert_eq!(app.docs[ci].buffer.text().to_string(), "bar c\n");
    assert!(app.docs[ci].is_modified());
    assert!(notices(&app).contains("Replaced 3"), "{}", notices(&app));
    // The open file's change is one undo step.
    app.set_active(ci);
    app.focus = Focus::Editor;
    app.handle_key(ctrl('z'));
    assert_eq!(app.docs[ci].buffer.text().to_string(), "foo c\n");
    assert!(!app.docs[ci].buffer.history().can_undo());
}

#[test]
fn project_replace_skips_file_changed_since_preview() {
    let (d, mut app) = project(&[("a.txt", "foo\n"), ("b.txt", "foo\n")]);
    preview(&mut app, "foo", "bar");
    std::fs::write(d.path().join("a.txt"), "agent foo\n").unwrap();
    confirm(&mut app);
    assert_eq!(read(&d, "a.txt"), "agent foo\n");
    assert_eq!(read(&d, "b.txt"), "bar\n");
    let r = result(&app, "a.txt").unwrap().unwrap_err();
    assert!(r.contains("changed"), "{r}");
    let n = notices(&app);
    assert!(n.contains("a.txt") && n.contains("changed"), "{n}");
    let t = draw(&mut app, 80, 24);
    assert!(panel_text(&app, &t).contains("changed"));
}

#[test]
fn project_replace_never_writes_behind_a_tab() {
    let (d, mut app) = project(&[
        ("a.txt", "foo a\n"),
        ("b.txt", "foo b\n"),
        ("c.txt", "foo c\n"),
    ]);
    app.open_path(Path::new("b.txt")).unwrap();
    app.open_path(Path::new("c.txt")).unwrap();
    preview(&mut app, "foo", "bar");
    // a.txt is opened after the preview; b.txt is edited; c.txt is closed.
    app.open_path(Path::new("a.txt")).unwrap();
    let bi = app
        .docs
        .iter()
        .position(|doc| doc.path.as_ref().unwrap().ends_with("b.txt"))
        .unwrap();
    app.set_active(bi);
    app.focus = Focus::Editor;
    typ(&mut app, "mine ");
    let ci = app
        .docs
        .iter()
        .position(|doc| doc.path.as_ref().unwrap().ends_with("c.txt"))
        .unwrap();
    app.close_doc(ci);
    app.focus = Focus::Search;
    app.search.field = Field::Results;
    confirm(&mut app);
    for name in ["a.txt", "b.txt", "c.txt"] {
        assert!(
            read(&d, name).starts_with("foo"),
            "{name} written: {}",
            read(&d, name)
        );
        let r = result(&app, name).unwrap();
        assert!(r.is_err(), "{name}: {r:?}");
    }
    assert!(
        result(&app, "a.txt")
            .unwrap()
            .unwrap_err()
            .contains("opened")
    );
    assert!(
        result(&app, "b.txt")
            .unwrap()
            .unwrap_err()
            .contains("edited")
    );
    assert!(
        result(&app, "c.txt")
            .unwrap()
            .unwrap_err()
            .contains("closed")
    );
    let b = app
        .docs
        .iter()
        .find(|doc| doc.path.as_ref().unwrap().ends_with("b.txt"))
        .unwrap();
    assert_eq!(b.buffer.text().to_string(), "mine foo b\n");
    let a = app
        .docs
        .iter()
        .find(|doc| doc.path.as_ref().unwrap().ends_with("a.txt"))
        .unwrap();
    assert_eq!(a.buffer.text().to_string(), "foo a\n");
}

#[test]
fn project_replace_routes_a_symlinked_tab_to_its_buffer() {
    let (d, mut app) = project(&[("real.txt", "foo\n")]);
    std::os::unix::fs::symlink(d.path().join("real.txt"), d.path().join("link.txt")).unwrap();
    app.open_path(Path::new("link.txt")).unwrap();
    preview(&mut app, "foo", "bar");
    let i = preview_index(&app, "real.txt");
    assert!(matches!(
        app.search.preview.as_ref().unwrap().files[i].target,
        Target::Buffer { .. }
    ));
    confirm(&mut app);
    assert_eq!(
        read(&d, "real.txt"),
        "foo\n",
        "written behind the link's tab"
    );
    assert_eq!(app.docs[0].buffer.text().to_string(), "bar\n");
}

/// AC-12 data safety: a writer rewriting a confirmed file while the replace runs never
/// loses a version (strict `_swapping` rule, D96/D99).
#[test]
fn project_replace_never_loses_a_concurrent_write() {
    use vr_core::testutil::{
        RacingWriter, WriterMode, assert_exchange_proofs_known, assert_no_lost_write_swapping,
        sweep_offsets, timed,
    };
    const INITIAL: &[u8] = b"foo\n";
    const OURS: &[u8] = b"bar\n";
    for mode in [WriterMode::InPlace, WriterMode::TempRename] {
        let (mut ok_count, mut refused) = (0, 0);
        // The replace fsyncs, so its duration depends on the disk. Time one run without a
        // writer and sweep over twice that, so the writer meets the replace both before and
        // after its freshness check however slow the disk is.
        // The slowest of three samples, as one sample may hit a quiet moment of the disk.
        let unraced = (0..3)
            .map(|_| {
                let (_d, mut app) = project(&[("a.txt", "foo\n")]);
                preview(&mut app, "foo", "bar");
                app.handle_key(key(KeyCode::Enter));
                app.handle_key(key(KeyCode::Left));
                let begun = Instant::now();
                app.handle_key(key(KeyCode::Enter));
                wait_search(&mut app);
                begun.elapsed()
            })
            .max()
            .unwrap();
        // One quiet sample can still undersize the sweep when the load rises afterwards: then
        // every run is refused. Sweep again (up to 5 times) over twice the slowest raced run
        // seen, until both outcomes occurred. Every run is checked.
        let mut slowest = unraced;
        for _ in 0..5 {
            if ok_count > 0 && refused > 0 {
                break;
            }
            let step = (slowest / 20).max(Duration::from_micros(300));
            for offset in sweep_offsets(40, step) {
                let (d, mut app) = project(&[("a.txt", "foo\n")]);
                let path = d.path().join("a.txt");
                preview(&mut app, "foo", "bar");
                app.handle_key(key(KeyCode::Enter));
                app.handle_key(key(KeyCode::Left));
                let started = Instant::now();
                let writer =
                    RacingWriter::start_after(offset, &path, mode, Duration::from_micros(300), 6);
                let (_, run) = timed(
                    || {
                        app.handle_key(key(KeyCode::Enter));
                        wait_search(&mut app);
                        result(&app, "a.txt")
                    },
                    |r| matches!(r, Some(Ok(_))),
                );
                slowest = slowest.max(run.finished.duration_since(started));
                let versions = writer.stop();
                assert_exchange_proofs_known(d.path(), &versions);
                let final_bytes = std::fs::read(&path).unwrap();
                let kept: Vec<Vec<u8>> = std::fs::read_dir(d.path())
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.to_string_lossy().contains(".vr-ide-conflict-"))
                    .map(|p| std::fs::read(p).unwrap())
                    .collect();
                assert_no_lost_write_swapping(INITIAL, &final_bytes, OURS, &versions, run, &kept);
                if run.ok {
                    ok_count += 1;
                } else {
                    refused += 1;
                    let why = result(&app, "a.txt").unwrap().unwrap_err();
                    assert!(!why.is_empty());
                    assert!(notices(&app).contains("a.txt"), "{}", notices(&app));
                }
            }
        }
        eprintln!("project_replace {mode:?}: ok={ok_count} refused={refused}");
        assert!(
            ok_count > 0 && refused > 0,
            "{mode:?}: both outcomes must occur (ok={ok_count} refused={refused})"
        );
    }
}

/// T22: the project search is the find box above the editor; the explorer keeps its column.
#[test]
fn project_box_sits_above_the_editor_next_to_the_explorer() {
    let (_d, mut app) = project(&[("a.txt", "x\n")]);
    app.explorer.visible = true;
    crate::app_tests::run(&mut app, "search.project");
    draw(&mut app, 80, 24);
    assert!(app.layout.explorer.width > 0);
    let b = app.layout.find_bar;
    assert_eq!(b.x, app.layout.explorer.width);
    assert_eq!(b.y, 1);
    assert!(b.height > 1);
    assert_eq!(app.layout.editor.y, b.y + b.height);
    // Esc closes the box; the editor gets the keys.
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.focus, Focus::Editor);
    assert!(!app.search.visible && !app.find.open);
    // Explorer keys leave the box open.
    crate::app_tests::run(&mut app, "search.project");
    press(&mut app, "ctrl+b");
    assert!(app.search.visible);
    assert_eq!(app.focus, Focus::Explorer);
    // focus.cycle never goes to the box (D266): editor -> explorer.
    crate::app_tests::run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Editor);
    crate::app_tests::run(&mut app, "focus.cycle");
    assert_eq!(app.focus, Focus::Explorer);
}

/// D123: a preview is for the query, replacement and options it was built with; changing
/// any of them drops it, and Enter on the list then writes nothing.
#[test]
fn project_replace_preview_dropped_when_fields_change() {
    type Edit = (&'static str, fn(&mut App));
    let edits: [Edit; 4] = [
        ("replace field", |app| {
            app.search.field = Field::Replace;
            typ(app, "z");
        }),
        ("query field", |app| {
            app.search.field = Field::Query;
            app.handle_key(key(KeyCode::Backspace));
        }),
        ("paste", |app| {
            app.search.field = Field::Replace;
            app.handle_paste("zz");
        }),
        ("ignore case", |app| {
            app.search.field = Field::Query;
            typ(app, "/i");
        }),
    ];
    for (what, edit) in edits {
        let (d, mut app) = project(&[("a.txt", "foo\n"), ("b.txt", "foo\n")]);
        preview(&mut app, "foo", "bar");
        edit(&mut app);
        assert!(app.search.preview.is_none(), "{what}: preview kept");
        app.search.field = Field::Results;
        app.handle_key(key(KeyCode::Enter));
        assert!(
            app.dialog.is_none(),
            "{what}: confirm without a current preview"
        );
        wait_search(&mut app);
        assert_eq!(read(&d, "a.txt"), "foo\n", "{what}");
        assert_eq!(read(&d, "b.txt"), "foo\n", "{what}");
    }
}

/// The confirm itself refuses a preview the fields no longer match, however they changed.
#[test]
fn project_replace_confirm_refuses_a_stale_preview() {
    let (d, mut app) = project(&[("a.txt", "foo\n")]);
    preview(&mut app, "foo", "bar");
    app.search.replace.set("baz");
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none(), "confirm of a stale preview");
    assert!(app.search.preview.is_none());
    assert_eq!(read(&d, "a.txt"), "foo\n");
}

/// T22: on a narrow screen the find box sits above a visible editor (no full-width panel);
/// clicking a result opens it with the box kept; Esc then gives the editor the keys.
#[test]
fn narrow_click_on_result_gives_keys_to_the_editor() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_d, mut app) = project(&[("a.txt", "needle\n")]);
    search_for(&mut app, "needle");
    draw(&mut app, 36, 12);
    assert_eq!(app.layout.editor.width, 36, "the editor keeps the width");
    assert!(app.layout.editor.height >= 5, "{:?}", app.layout.editor);
    let list = app.search.list_area;
    let match_row = app
        .search
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Match(..)))
        .unwrap();
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: list.x + 2,
        row: list.y + match_row as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.search.visible);
    assert!(app.active_doc().is_some(), "the result opened");
    assert_eq!(app.focus, Focus::Search, "the box keeps the keys");
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.focus, Focus::Editor);
    app.handle_key(key(KeyCode::End));
    typ(&mut app, "X");
    assert!(
        app.active_doc()
            .unwrap()
            .buffer
            .text()
            .to_string()
            .contains('X'),
        "typing reaches the editor"
    );
}

/// A preview asked for while the search runs is dropped by Esc and by a new search: it
/// never appears unasked when that search ends.
#[test]
fn pending_preview_cleared_by_esc_and_new_search() {
    for how in ["esc", "new search"] {
        let (d, mut app) = project(&[]);
        let root = d.path().to_path_buf();
        press(&mut app, "ctrl+r");
        typ(&mut app, "foo");
        app.handle_key(key(KeyCode::Tab));
        typ(&mut app, "bar");
        let (tx, rx) = mpsc::channel();
        search::attach(&mut app, rx, Arc::new(AtomicBool::new(false)));
        app.search.query = Some(app.search.query());
        app.handle_key(key(KeyCode::Enter));
        assert!(app.search.preview_pending, "{how}");
        match how {
            "esc" => app.handle_key(key(KeyCode::Esc)),
            _ => {
                app.search.field = Field::Query;
                app.handle_key(key(KeyCode::Enter));
            }
        }
        assert!(!app.search.preview_pending, "{how}: still pending");
        if how == "esc" {
            tx.send(SearchMsg::Batch(vec![pm(&root, "a.txt", 1, "foo")]))
                .unwrap();
            tx.send(SearchMsg::Done {
                files: 1,
                matches: 1,
                elapsed: Duration::ZERO,
            })
            .unwrap();
        }
        wait_search(&mut app);
        assert!(app.search.preview.is_none(), "{how}: preview unasked");
    }
}

/// A search that stopped at the match limit: the confirm says the replace covers only part
/// of the project.
#[test]
fn confirm_names_a_truncated_search() {
    let (d, mut app) = project(&[("a.txt", "foo\n")]);
    let root = d.path().to_path_buf();
    press(&mut app, "ctrl+r");
    typ(&mut app, "foo");
    app.handle_key(key(KeyCode::Tab));
    typ(&mut app, "bar");
    let (tx, rx) = mpsc::channel();
    search::attach(&mut app, rx, Arc::new(AtomicBool::new(false)));
    app.search.query = Some(app.search.query());
    tx.send(SearchMsg::Batch(vec![pm(&root, "a.txt", 1, "foo")]))
        .unwrap();
    tx.send(SearchMsg::Error(
        "more than 100000 matches; search stopped".into(),
    ))
    .unwrap();
    tx.send(SearchMsg::Done {
        files: 1,
        matches: 100_000,
        elapsed: Duration::ZERO,
    })
    .unwrap();
    wait_search(&mut app);
    app.handle_key(key(KeyCode::Enter));
    wait_search(&mut app);
    assert!(app.search.preview.is_some(), "{}", notices(&app));
    app.handle_key(key(KeyCode::Enter));
    let d = app.dialog.as_ref().expect("confirm dialog");
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("confirm expected")
    };
    assert!(
        c.message.contains("only part of the project"),
        "{}",
        c.message
    );
}

/// Waits for the search only (a held worker keeps the preview / replace running).
fn wait_search_only(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.drain_search();
        if !app.search.running() {
            return;
        }
        assert!(Instant::now() < deadline, "search did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn many_files(n: usize) -> Vec<(String, String)> {
    (0..n)
        .map(|i| (format!("f{i:03}.txt"), "foo\n".to_string()))
        .collect()
}

/// D123: the preview is built on a worker: Enter returns before any result file is read,
/// the panel shows the progress, and Esc cancels it.
#[test]
fn project_replace_preview_runs_on_a_worker_with_progress_and_cancel() {
    let files = many_files(80);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    for cancel in [false, true] {
        let (_d, mut app) = project(&refs);
        let hold = Arc::new(AtomicUsize::new(0));
        app.search.hold = Some(hold.clone());
        press(&mut app, "ctrl+r");
        typ(&mut app, "foo");
        app.handle_key(key(KeyCode::Tab));
        typ(&mut app, "bar");
        app.handle_key(key(KeyCode::Enter));
        wait_search_only(&mut app);
        let p = app
            .search
            .preview
            .as_ref()
            .expect("preview shown while it is built");
        assert!(p.building(), "the UI thread planned the files itself");
        assert!(p.files.iter().all(|f| f.count == 0 && f.hunks.is_empty()));
        let t = draw(&mut app, 80, 24);
        let text = panel_text(&app, &t);
        assert!(text.contains("Preparing preview 0/80"), "{text}");
        // Enter cannot confirm a preview that is not built.
        app.handle_key(key(KeyCode::Enter));
        assert!(app.dialog.is_none());
        if cancel {
            app.handle_key(key(KeyCode::Esc));
            assert!(app.search.preview.is_none(), "Esc cancels the preview");
            hold.store(usize::MAX, Ordering::SeqCst);
            wait_search(&mut app);
            assert!(app.search.preview.is_none());
        } else {
            hold.store(usize::MAX, Ordering::SeqCst);
            wait_search(&mut app);
            let p = app.search.preview.as_ref().unwrap();
            assert!(!p.building());
            assert_eq!(p.files.len(), 80);
            assert!(
                p.files.iter().all(|f| f.count == 1 && f.checked),
                "{:?}",
                p.files[0]
            );
        }
    }
}

/// D123: the replace runs on a worker with progress; Esc cancels the files not yet written
/// and each of them says so.
#[test]
fn project_replace_apply_runs_on_a_worker_with_progress_and_cancel() {
    let files = many_files(80);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (d, mut app) = project(&refs);
    preview(&mut app, "foo", "bar");
    wait_search(&mut app);
    let hold = Arc::new(AtomicUsize::new(0));
    app.search.hold = Some(hold.clone());
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none());
    let p = app.search.preview.as_ref().unwrap();
    assert!(p.applying(), "the replace runs on a worker");
    let t = draw(&mut app, 80, 24);
    let text = panel_text(&app, &t);
    assert!(text.contains("Replacing 0/80"), "{text}");
    // Editing the fields while it runs keeps the preview: it shows this replace's results.
    app.search.field = Field::Replace;
    typ(&mut app, "z");
    assert!(app.search.preview.is_some());
    app.handle_key(key(KeyCode::Esc));
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    let p = app.search.preview.as_ref().unwrap();
    assert!(p.applied);
    for (name, _) in &files {
        assert_eq!(read(&d, name), "foo\n", "{name} written after cancel");
        let r = result(&app, name).unwrap().unwrap_err();
        assert!(r.contains("cancelled"), "{name}: {r}");
    }
    assert!(
        notices(&app).contains("80 files not replaced"),
        "{}",
        notices(&app)
    );
}

/// A previewed replace of `n` files ("foo" → "bar") confirmed with a held worker that may
/// pass `permits` batches of 32 files.
pub(crate) fn held_apply(
    n: usize,
    permits: usize,
) -> (tempfile::TempDir, App, Arc<AtomicUsize>, Vec<String>) {
    let files = many_files(n);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (d, mut app) = project(&refs);
    preview(&mut app, "foo", "bar");
    let hold = Arc::new(AtomicUsize::new(permits));
    app.search.hold = Some(hold.clone());
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.search.preview.as_ref().unwrap().applying());
    (
        d,
        app,
        hold,
        files.into_iter().map(|(name, _)| name).collect(),
    )
}

/// Takes the worker's messages until it reports `done` files. The worker fsyncs every file,
/// so like [`wait_search`] this fails on a stall (no new file for `STALL_LIMIT`), not on wall
/// time; passing `done` (the held worker wrote more than it was allowed) fails at once.
fn wait_done(app: &mut App, done: usize) {
    let job_done = |app: &App| {
        app.search
            .preview
            .as_ref()
            .and_then(|p| p.job.as_ref())
            .map(|j| j.done)
    };
    let mut watch = StallWatch::new(STALL_LIMIT, ABSOLUTE_LIMIT, 0);
    loop {
        app.drain_search();
        let now = job_done(app);
        if now == Some(done) {
            return;
        }
        let now = now.unwrap_or(0);
        assert!(now < done, "worker passed {done}: {now}");
        watch.check(now);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Every file has exactly one result, and the disk agrees with it: replaced files hold
/// "bar", the others still "foo". Returns (replaced, cancelled).
fn check_results(app: &App, d: &tempfile::TempDir, names: &[String]) -> (usize, usize) {
    let (mut ok, mut cancelled) = (0, 0);
    for name in names {
        match result(app, name) {
            Some(Ok(1)) => {
                assert_eq!(read(d, name), "bar\n", "{name}");
                ok += 1;
            }
            Some(Err(e)) => {
                assert!(e.contains("cancelled"), "{name}: {e}");
                assert_eq!(read(d, name), "foo\n", "{name}");
                cancelled += 1;
            }
            r => panic!("{name}: {r:?}"),
        }
    }
    assert_eq!(ok + cancelled, names.len());
    (ok, cancelled)
}

/// Quitting never kills a running replace: it is refused with a notice (no quit dialog
/// either); once the replace is over, quit works.
#[test]
fn quit_is_refused_while_a_replace_runs() {
    let (d, mut app, hold, names) = held_apply(40, 0);
    app.open_path(Path::new("f000.txt")).unwrap();
    app.focus = Focus::Editor;
    app.handle_key(key(KeyCode::Char('x')));
    app.run_command("app.quit", crate::commands::CmdArgs::None);
    assert!(!app.quit, "quit during a replace");
    assert!(app.dialog.is_none(), "no quit dialog during a replace");
    assert!(
        notices(&app).contains("a replace is running"),
        "{}",
        notices(&app)
    );
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    // f000.txt was opened after the preview: it is skipped with that reason.
    let others: Vec<String> = names.iter().filter(|n| *n != "f000.txt").cloned().collect();
    assert_eq!(check_results(&app, &d, &others), (39, 0));
    let idx = app.docs.iter().position(|doc| doc.is_modified()).unwrap();
    app.close_doc(idx);
    app.run_command("app.quit", crate::commands::CmdArgs::None);
    assert!(app.quit, "quit after the replace");
}

/// The exit path (normal or after a terminal error) cancels a running replace, lets the
/// batch in hand finish and waits (bounded) for the worker to end: every file has its
/// result and none is half-written.
#[test]
fn shutdown_joins_a_running_replace() {
    let (d, mut app, _hold, names) = held_apply(80, 1);
    wait_done(&mut app, 32);
    search::shutdown(&mut app);
    assert!(!app.search.busy(), "worker still attached");
    assert_eq!(check_results(&app, &d, &names), (32, 48));
    let tmp = std::fs::read_dir(d.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        })
        .count();
    assert_eq!(tmp, 0, "temp file left behind");
}

/// Esc after some batches were written: the rest is cancelled, every file is reported
/// once, and the warning names a few files, not all of them.
#[test]
fn partial_apply_cancel_reports_every_file_once() {
    let (d, mut app, hold, names) = held_apply(80, 1);
    wait_done(&mut app, 32);
    app.handle_key(key(KeyCode::Esc));
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    assert_eq!(check_results(&app, &d, &names), (32, 48));
    let warn = app
        .notices
        .iter()
        .map(|n| n.text.clone())
        .find(|t| t.contains("not replaced"))
        .expect("warning");
    assert!(warn.contains("48 files not replaced"), "{warn}");
    assert!(warn.contains("and 43 more"), "{warn}");
    assert!(warn.len() < 400, "{} chars", warn.len());
}

/// While a replace runs: a new search, a new preview and a switch of the find box to File
/// scope are refused, so the running replace keeps its preview and its progress in view.
#[test]
fn requests_are_refused_while_replacing() {
    let (_d, mut app, hold, _) = held_apply(40, 0);
    assert!(app.find.project());
    app.focus = Focus::Search;
    press(&mut app, "ctrl+f");
    assert!(app.find.project(), "scope switched during a replace");
    app.search.field = Field::Query;
    app.handle_key(key(KeyCode::Enter));
    app.search.field = Field::Replace;
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.search.running(), "a search started during a replace");
    assert!(app.search.preview.as_ref().unwrap().applying());
    assert!(
        notices(&app).contains("replace is running"),
        "{}",
        notices(&app)
    );
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    assert!(app.search.preview.as_ref().unwrap().applied);
}

/// ctrl+f from the editor while a project replace runs brings the project box back: the
/// progress and the Esc that cancels stay in view (review T22 minor).
#[test]
fn ctrl_f_from_the_editor_during_a_replace_keeps_the_progress() {
    let (_d, mut app, hold, names) = held_apply(40, 0);
    app.open_path(std::path::Path::new(&names[0])).unwrap();
    app.focus = Focus::Editor;
    press(&mut app, "ctrl+f");
    assert!(app.find.project(), "File scope hid the running replace");
    assert!(app.search.visible);
    assert_eq!(app.focus, Focus::Search);
    assert!(app.search.preview.as_ref().unwrap().applying());
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
}

/// A File → Project switch that changes the text drops the preview the fields no longer
/// describe; an emptied query drops the old results (review T22 minor).
#[test]
fn scope_switch_with_changed_fields_drops_the_stale_preview() {
    let (_d, mut app) = project(&[("a.txt", "foo\n"), ("b.txt", "foo\n")]);
    app.open_path(std::path::Path::new("a.txt")).unwrap();
    preview(&mut app, "foo", "bar");
    app.focus = Focus::Search;
    press(&mut app, "ctrl+f");
    assert_eq!(app.find.scope, crate::commands::find::Scope::File);
    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.find.field, crate::commands::find::Field::Replace);
    typ(&mut app, "X");
    press(&mut app, "ctrl+f");
    assert!(app.find.project());
    assert_eq!(app.search.replace.text(), "barX");
    assert!(app.search.preview.is_none(), "stale preview kept");

    // An emptied query: the old results go too.
    wait_search(&mut app);
    assert_eq!(app.search.total, 2);
    press(&mut app, "ctrl+f");
    app.handle_key(key(KeyCode::Tab));
    for _ in 0..8 {
        app.handle_key(key(KeyCode::Backspace));
    }
    assert_eq!(app.find.input.text(), "");
    press(&mut app, "ctrl+f");
    assert!(app.find.project());
    assert_eq!(app.search.total, 0, "old results under an empty query");
    assert!(app.search.groups.is_empty());
}

/// A file that fails in the middle of the run (read-only) is reported with its reason and
/// left as it was; the batches after it are still written.
#[test]
fn apply_reports_a_file_failing_halfway() {
    use std::os::unix::fs::PermissionsExt;
    let files = many_files(80);
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (d, mut app) = project(&refs);
    preview(&mut app, "foo", "bar");
    let ro = d.path().join("f040.txt");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o444)).unwrap();
    confirm(&mut app);
    for (name, _) in &files {
        match result(&app, name) {
            Some(Ok(1)) => assert_eq!(read(&d, name), "bar\n", "{name}"),
            Some(Err(e)) => {
                assert_eq!(name, "f040.txt", "{name}: {e}");
                assert!(e.contains("read-only"), "{e}");
                assert_eq!(read(&d, name), "foo\n");
            }
            r => panic!("{name}: {r:?}"),
        }
    }
    assert!(
        notices(&app).contains("1 file not replaced: f040.txt"),
        "{}",
        notices(&app)
    );
}

/// FR-5: a target file opened in a tab while the replace runs (before the worker reached
/// it) is never written by the worker: it is reported "opened in a tab during the replace",
/// the disk keeps its text and the tab its edits; the other files are replaced.
#[test]
fn tab_opened_during_a_replace_is_never_written() {
    let (d, mut app, hold, names) = held_apply(40, 0);
    app.open_path(Path::new("f005.txt")).unwrap();
    app.focus = Focus::Editor;
    app.handle_key(key(KeyCode::Char('x')));
    let i = app.active;
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    assert_eq!(read(&d, "f005.txt"), "foo\n", "written behind the tab");
    let e = result(&app, "f005.txt").unwrap().unwrap_err();
    assert!(e.contains("opened in a tab during the replace"), "{e}");
    assert_eq!(app.docs[i].buffer.text().to_string(), "xfoo\n");
    let others: Vec<String> = names.iter().filter(|n| *n != "f005.txt").cloned().collect();
    assert_eq!(check_results(&app, &d, &others), (39, 0));
    let out = crate::commands::file::save_doc(&mut app, i);
    assert_eq!(out, crate::commands::file::SaveOutcome::Saved);
    assert_eq!(read(&d, "f005.txt"), "xfoo\n");
}

/// Renames `rel` in the explorer to `name` (F2 prompt).
fn explorer_rename(app: &mut App, rel: &str, name: &str) {
    let target = app.root().unwrap().join(rel);
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(app);
    for a in target.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if a.starts_with(app.root().unwrap()) && a != target && !app.explorer.expanded.contains(a) {
            app.explorer.expand(a).unwrap();
        }
    }
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == target)
        .unwrap();
    app.run_command("explorer.rename", crate::commands::CmdArgs::None);
    let crate::ui::dialog::DialogWidget::Prompt(p) = &app.dialog.as_ref().unwrap().widget else {
        panic!("rename prompt expected")
    };
    let n = p.input.text().chars().count();
    app.handle_key(key(KeyCode::End));
    for _ in 0..n {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(app, name);
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none(), "rename refused: {}", notices(app));
}

/// FR-5: results follow an explorer rename (a file, or a folder holding results): Enter on
/// a result opens the file under its new name instead of failing with "No such file".
#[test]
fn search_results_follow_an_explorer_rename() {
    let (_d, mut app) = project(&[("src/a.rs", "needle\n"), ("src/sub/b.rs", "needle\n")]);
    search_for(&mut app, "needle");
    explorer_rename(&mut app, "src/a.rs", "c.rs");
    explorer_rename(&mut app, "src/sub", "lib");
    let mut paths: Vec<String> = app
        .search
        .groups
        .iter()
        .flat_map(|g| {
            std::iter::once(rel(&app, &g.path)).chain(g.matches.iter().map(|m| rel(&app, &m.path)))
        })
        .collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths, ["src/c.rs", "src/lib/b.rs"]);
    app.focus = Focus::Search;
    app.search.field = Field::Results;
    for i in 0..app.search.rows().len() {
        app.focus = Focus::Search;
        app.search.visible = true;
        app.search.selected = i;
        app.handle_key(key(KeyCode::Enter));
        assert!(!notices(&app).contains("No such file"), "{}", notices(&app));
    }
    assert_eq!(app.docs.len(), 2);
}

/// FR-5: a replace preview built before an explorer rename of one of its files is dropped
/// with a notice (its paths are stale); it is never confirmed with the old paths.
#[test]
fn replace_preview_dropped_after_an_explorer_rename() {
    let (d, mut app) = project(&[("a.txt", "foo\n"), ("b.txt", "foo\n")]);
    preview(&mut app, "foo", "bar");
    explorer_rename(&mut app, "a.txt", "c.txt");
    assert!(app.search.preview.is_none(), "stale preview kept");
    assert!(
        notices(&app).contains("search again") || notices(&app).contains("preview"),
        "{}",
        notices(&app)
    );
    assert_eq!(read(&d, "c.txt"), "foo\n");
    assert_eq!(read(&d, "b.txt"), "foo\n");
}

/// FR-5 (D137) with the T22 box: on a narrow screen Esc or focus.cycle from the box give
/// the editor the keys only while the editor is drawn, never to an editor of width 0.
#[test]
fn narrow_esc_and_focus_cycle_never_type_into_a_hidden_editor() {
    for how in ["esc", "cycle"] {
        let (_d, mut app) = project(&[("a.txt", "needle\n")]);
        app.open_path(Path::new("a.txt")).unwrap();
        search_for(&mut app, "needle");
        draw(&mut app, 36, 12);
        assert!(app.layout.editor.width > 0, "the editor stays drawn");
        assert_eq!(app.focus, Focus::Search);
        match how {
            "esc" => app.handle_key(key(KeyCode::Esc)),
            _ => {
                app.run_command("focus.cycle", crate::commands::CmdArgs::None);
            }
        }
        // The editor has the keys and is drawn.
        assert_eq!(app.focus, Focus::Editor, "{how}");
        draw(&mut app, 36, 12);
        assert!(app.layout.editor.width > 0, "{how}");
    }
}

/// Save As of another tab onto a file the running replace has not reached yet: the worker
/// never writes it (the tab holds it now), even when its bytes still equal the preview.
#[test]
fn save_as_onto_a_pending_replace_file_is_never_written() {
    let (d, mut app, hold, names) = held_apply(40, 0);
    std::fs::write(d.path().join("other.txt"), "foo\n").unwrap();
    app.open_path(Path::new("other.txt")).unwrap();
    app.run_command(
        "file.save_as",
        crate::commands::CmdArgs::Path(d.path().join("f005.txt")),
    );
    assert_eq!(app.active_name(), "f005.txt", "{}", notices(&app));
    hold.store(usize::MAX, Ordering::SeqCst);
    wait_search(&mut app);
    assert_eq!(read(&d, "f005.txt"), "foo\n", "written behind the tab");
    let e = result(&app, "f005.txt").unwrap().unwrap_err();
    assert!(e.contains("opened in a tab during the replace"), "{e}");
    let others: Vec<String> = names.iter().filter(|n| *n != "f005.txt").cloned().collect();
    assert_eq!(check_results(&app, &d, &others), (39, 0));
}

/// A search still running when the explorer renames a file can send the old path later:
/// the panel says files moved and to search again.
#[test]
fn rename_during_a_running_search_says_search_again() {
    let (d, mut app) = project(&[("a.rs", "needle\n")]);
    let (tx, rx) = mpsc::channel();
    app.search.visible = true;
    search::attach(&mut app, rx, Arc::new(AtomicBool::new(false)));
    explorer_rename(&mut app, "a.rs", "b.rs");
    tx.send(SearchMsg::Batch(vec![pm(d.path(), "a.rs", 1, "needle")]))
        .unwrap();
    tx.send(SearchMsg::Done {
        files: 1,
        matches: 1,
        elapsed: Duration::ZERO,
    })
    .unwrap();
    app.drain_search();
    let shown = app.search.errors.join(" | ");
    assert!(shown.contains("search again"), "{shown}");
}

/// AC-21c (T21): project search has no key (palette); ctrl+r with the panel focused is the project
/// replace, also when a file is open (in the editor ctrl+r is the in-file replace).
#[test]
fn ctrl_r_in_the_search_panel_is_the_project_replace() {
    for enhanced in [true, false] {
        let (d, mut app) = project(&[("a.txt", "x\n")]);
        app.open_path(&d.path().join("a.txt")).unwrap();
        app.keyboard_enhanced = enhanced;
        assert!(!app.search.visible);
        crate::app_tests::run(&mut app, "search.project");
        assert!(
            app.search.visible && !app.search.replace_mode,
            "enhanced={enhanced}"
        );
        assert_eq!(app.focus, Focus::Search, "enhanced={enhanced}");
        press(&mut app, "ctrl+r");
        assert!(app.search.replace_mode, "enhanced={enhanced}");
        assert_eq!(app.focus, Focus::Search);
        assert!(app.find.project(), "not the in-file replace");
    }
}

// ---- search per place (plan ssh-ws S7) ------------------------------------------------------

/// A tab on `path` whose document is a file of `place` (another place's tab of the same
/// path string), made active with the editor focused.
fn place_tab(app: &mut App, place: vr_core::place::PlaceId, path: &Path) -> usize {
    let doc = vr_core::Document::open_local(&crate::workspace::test_local(path), u64::MAX).unwrap();
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        place,
        ..Default::default()
    });
    let i = app.docs.len() - 1;
    app.set_active(i);
    app.focus = Focus::Editor;
    i
}

/// AC-S2 / SEC-S2: a search walks the place that is active when it starts and its rows keep
/// that place (`At`); opening a row after the focus moved to a tab of another place on the
/// same path opens a tab of the row's place and leaves the other place's tab as it was.
/// With that other place active, a new search scopes to it (not connected here: nothing is
/// walked, and the local files are not searched in its place).
#[test]
fn result_opens_in_its_place_after_focus_change() {
    use vr_core::place::{At, PlaceId};
    let (_d, mut app) = project(&[("f.txt", "one\ntwo needle\n")]);
    let ssh = app.places.test_add("bob@devbox");
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    search_for(&mut app, "needle");
    assert_eq!(app.search.groups.len(), 1, "{}", notices(&app));
    let path = app.search.groups[0].path.clone();
    assert_eq!(
        app.search.groups[0].at(),
        At::new(PlaceId::LOCAL, path.clone())
    );

    // The focus moves to the SSH place's tab of the same path.
    let s = place_tab(&mut app, ssh, &path);
    assert_eq!(app.active_place(), ssh);
    crate::app_tests::run(&mut app, "search.next_result");
    let l = app.active;
    assert_ne!(l, s, "the SSH tab of the same path is another file");
    assert_eq!(app.views[l].place, PlaceId::LOCAL);
    assert_eq!(app.docs.len(), 2);
    let r = app.active_doc().unwrap().buffer.selection().primary();
    assert_eq!(
        (r.from(), r.to()),
        (4 + 4, 4 + 4 + 6),
        "the match is selected"
    );
    let other = app.docs[s].buffer.selection().primary();
    assert_eq!(
        (other.from(), other.to()),
        (0, 0),
        "the SSH tab is untouched"
    );
    // Again from the SSH tab: the row's place's tab, never the focused one.
    app.set_active(s);
    crate::app_tests::run(&mut app, "search.next_result");
    assert_eq!((app.active, app.docs.len()), (l, 2));

    // A search started with the SSH place active is that place's: not connected, so nothing
    // is walked and the local file of the same path is no result. A place that dropped keeps
    // its folders (only its link is gone).
    let ws = &mut app.places.ssh_mut(ssh).unwrap().ws;
    ws.add_checked(path.parent().unwrap().to_path_buf())
        .unwrap();
    app.set_active(s);
    app.focus = Focus::Editor;
    crate::app_tests::run(&mut app, "search.project");
    app.search.input.set("two needle");
    app.handle_key(key(KeyCode::Enter));
    wait_search(&mut app);
    assert_eq!(app.search.place, ssh);
    assert!(app.search.groups.is_empty(), "the local disk was searched");
    assert!(
        notices(&app).contains("bob@devbox is not connected"),
        "{}",
        notices(&app)
    );
}

/// The rows of an SSH place's results carry its target; LOCAL rows carry none.
#[test]
fn search_rows_are_labelled_by_their_place() {
    let (d, mut app) = project(&[("f.txt", "needle\n")]);
    let root = d.path().canonicalize().unwrap();
    let ssh = app.places.test_add("bob@devbox");
    let feed = |app: &mut App, place| {
        let (tx, rx) = mpsc::channel();
        search::attach_at(app, place, rx, Arc::new(AtomicBool::new(false)));
        tx.send(SearchMsg::Batch(vec![pm(&root, "f.txt", 1, "needle")]))
            .unwrap();
        tx.send(SearchMsg::Done {
            files: 1,
            matches: 1,
            elapsed: Duration::ZERO,
        })
        .unwrap();
        app.search.visible = true;
        app.drain_search();
    };
    crate::app_tests::run(&mut app, "search.project");
    feed(&mut app, ssh);
    assert_eq!(app.search.groups[0].place, ssh);
    let t = draw(&mut app, 100, 30);
    let shown = panel_text(&app, &t);
    assert!(shown.contains("bob@devbox: f.txt"), "{shown}");
    feed(&mut app, vr_core::place::PlaceId::LOCAL);
    let t = draw(&mut app, 100, 30);
    let shown = panel_text(&app, &t);
    assert!(
        shown.contains("f.txt") && !shown.contains("bob@devbox"),
        "{shown}"
    );
}

/// SEC-S2: Replace in Project writes this disk only, so results of an SSH place are never
/// planned or replaced (one notice), and the replace row stays shut while it is active.
#[test]
fn replace_refused_for_results_of_an_ssh_place() {
    let (d, mut app) = project(&[("f.txt", "needle\n")]);
    let root = d.path().canonicalize().unwrap();
    let ssh = app.places.test_add("bob@devbox");
    crate::app_tests::run(&mut app, "search.project");
    app.search.input.set("needle");
    let (tx, rx) = mpsc::channel();
    search::attach_at(&mut app, ssh, rx, Arc::new(AtomicBool::new(false)));
    app.search.query = Some(app.search.query());
    tx.send(SearchMsg::Batch(vec![pm(&root, "f.txt", 1, "needle")]))
        .unwrap();
    tx.send(SearchMsg::Done {
        files: 1,
        matches: 1,
        elapsed: Duration::ZERO,
    })
    .unwrap();
    app.drain_search();
    app.search.replace_mode = true;
    app.search.replace.set("x");
    app.search.field = Field::Replace;
    app.focus = Focus::Search;
    app.handle_key(key(KeyCode::Enter));
    assert!(
        app.search.preview.is_none(),
        "no preview of a server's files"
    );
    assert!(
        notices(&app).contains("files of bob@devbox cannot be replaced"),
        "{}",
        notices(&app)
    );
    search::apply(&mut app);
    assert_eq!(read(&d, "f.txt"), "needle\n");

    // With the SSH place active, the replace row does not open.
    app.search.replace_mode = false;
    place_tab(&mut app, ssh, &root.join("f.txt"));
    crate::app_tests::run(&mut app, "search.replace_project");
    assert!(!app.search.replace_mode);
}

/// SEC-S2: a local replace never takes an SSH place's tab of the same path for the result's
/// buffer: the local file is written on disk and the server tab keeps its text.
#[test]
fn replace_never_changes_another_places_tab_of_the_same_path() {
    use vr_core::place::PlaceId;
    let (d, mut app) = project(&[("f.txt", "needle\n"), ("g.txt", "other\n")]);
    let root = d.path().canonicalize().unwrap();
    let ssh = app.places.test_add("bob@devbox");
    let s = place_tab(&mut app, ssh, &root.join("f.txt"));
    place_tab(&mut app, PlaceId::LOCAL, &root.join("g.txt"));
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    preview(&mut app, "needle", "pin");
    let i = preview_index(&app, "f.txt");
    let target = &app.search.preview.as_ref().unwrap().files[i].target;
    assert!(!matches!(target, Target::Buffer { .. }), "{target:?}");
    confirm(&mut app);
    assert_eq!(result(&app, "f.txt"), Some(Ok(1)), "{}", notices(&app));
    assert_eq!(read(&d, "f.txt"), "pin\n");
    assert_eq!(app.docs[s].buffer.text().to_string(), "needle\n");
    assert!(!app.docs[s].is_modified());
}

/// Search in the active workspace folder takes the folder of the active file in that file's
/// place: the same root path on a server and on this machine are two scopes.
#[test]
fn workspace_folder_scope_is_the_active_files_place() {
    use vr_core::place::PlaceId;
    let (d, mut app) = project(&[("f.txt", "needle\n")]);
    let root = d.path().canonicalize().unwrap();
    let ssh = app.places.test_add("bob@devbox");
    // The server has a folder of the same path string.
    let server = app.places.ssh_mut(ssh).unwrap();
    server.ws.add_checked(root.clone()).unwrap();
    place_tab(&mut app, ssh, &root.join("f.txt"));
    assert_eq!(
        search::active_workspace_folder(&app),
        Some((ssh, root.clone()))
    );
    let l = place_tab(&mut app, PlaceId::LOCAL, &root.join("f.txt"));
    assert_eq!(app.active, l);
    assert_eq!(
        search::active_workspace_folder(&app),
        Some((PlaceId::LOCAL, root.clone()))
    );
}

/// An SVG open as a picture holds no text: it is left alone, and its row says why.
#[test]
fn project_replace_leaves_an_svg_open_as_a_picture() {
    use crate::i18n::Lang;
    let (d, mut app) = project(&[("a.svg", "<svg>foo</svg>\n"), ("b.txt", "foo\n")]);
    app.open_path(&d.path().join("a.svg")).unwrap();
    preview(&mut app, "foo", "bar");
    let f = &app.search.preview.as_ref().unwrap().files[preview_index(&app, "a.svg")];
    let why = f.error.clone().expect("a reason");
    assert!(!f.checked);
    assert_eq!(why, "open as a picture; close its tab to replace here");
    assert_eq!(search::worker_text(Lang::En, &why), why);
    assert_eq!(
        search::worker_text(Lang::Vi, &why),
        "đang mở dạng hình; hãy đóng thẻ đó để thay thế ở đây"
    );
    confirm(&mut app);
    assert_eq!(read(&d, "a.svg"), "<svg>foo</svg>\n");
    assert_eq!(read(&d, "b.txt"), "bar\n");
}
