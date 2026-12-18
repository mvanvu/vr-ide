//! R22: in a remote window the explorer, its watches and go to file work on the server's files
//! through `App::fs()`, never on the local disk (AC-R6, AC-R11, AC-R17, SEC-R8, SEC-R10,
//! SEC-R12, D35). Every test name starts with `remote_explorer_`.
//!
//! The window's folder `W` is a real folder on this disk (the decoy, with its own files) and
//! the server serves the same path string from another folder (the testkit prefix), so only an
//! explorer that really asks the server shows the server's files, and a snapshot of the decoy
//! proves nothing local was touched.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vr_remote::fs::RemoteFs;

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::ui::dialog::DialogWidget;

struct Fixture {
    _tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    handle: vr_remote::testkit::ServerHandle,
    /// The workspace folder as the window names it; on this disk it is the decoy.
    local: PathBuf,
    /// The same folder on the "server": the path under the testkit prefix.
    remote: PathBuf,
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn write_all(dir: &Path, files: &[(&str, &[u8])]) {
    for (name, body) in files {
        let p = dir.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
}

/// A remote window on `W` whose decoy holds `local_files` and whose server folder holds
/// `remote_files`; the watcher runs (as `main` starts it).
fn window(local_files: &[(&str, &[u8])], remote_files: &[(&str, &[u8])]) -> (App, Fixture) {
    window_with(local_files, remote_files, true)
}

/// [`window`], with or without the local watcher (`main` may fail to start one).
fn window_with(
    local_files: &[(&str, &[u8])],
    remote_files: &[(&str, &[u8])],
    watcher: bool,
) -> (App, Fixture) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let local = base.join("ws");
    let prefix = base.join("srv");
    let remote = prefix.join(local.strip_prefix("/").unwrap());
    for dir in [&local, &remote] {
        fs::create_dir_all(dir).unwrap();
    }
    write_all(&local, local_files);
    write_all(&remote, remote_files);
    let install = tempfile::tempdir().unwrap();
    let (r, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let rfs = RemoteFs::new(r.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    // LOCAL holds no folder: the decoy is only ever reached by a call on this disk.
    let mut app = crate::app_tests::empty_app();
    app.recovery_dir = Some(base.join("recovery"));
    crate::app_tests::ssh_place(&mut app, "devbox", r, rfs, vec![local.clone()]);
    if watcher {
        app.start_watcher();
    }
    (
        app,
        Fixture {
            _tmp: tmp,
            _install: install,
            handle,
            local,
            remote,
        },
    )
}

/// Every file under `dir` with its bytes (folders as empty entries).
pub(crate) fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let meta = fs::symlink_metadata(&p).unwrap();
            if meta.is_dir() {
                todo.push(p.clone());
                out.insert(p, Vec::new());
            } else if meta.is_file() {
                out.insert(p.clone(), fs::read(&p).unwrap());
            } else {
                out.insert(p, b"<other>".to_vec());
            }
        }
    }
    out
}

/// The explorer rows as shown: indent, then the name (`reading…` for a listing on its way).
fn rows(app: &App) -> Vec<String> {
    app.explorer
        .rows
        .iter()
        .map(|r| {
            let name = if r.reading {
                "reading…".to_string()
            } else {
                r.name()
            };
            format!("{}{}", "  ".repeat(r.depth), name)
        })
        .collect()
}

/// Lets watcher events (and late listings) and the late answers of place jobs in, as the event
/// loop does, until `done` holds; false after `secs`.
fn wait_for(app: &mut App, secs: u64, done: impl Fn(&App) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        app.drain_fs_events();
        crate::place_jobs::drain(app);
        if done(app) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The tree of the SSH place's section (S10a2: the server's folders are a section of the
/// LOCAL window, under its header row).
fn section(app: &App) -> &crate::commands::explorer::Explorer {
    &app.explorer.sections.first().expect("the SSH section").tree
}

fn show(app: &mut App) {
    app.run_command("explorer.focus", CmdArgs::None);
}

fn has_row(app: &App, row: &str) -> bool {
    rows(app).iter().any(|r| r == row)
}

/// Shows the explorer and waits until `row` is listed.
fn show_until(app: &mut App, row: &str) {
    show(app);
    let row = row.to_string();
    assert!(
        wait_for(app, 10, |a| has_row(a, &row)),
        "no row {row:?}: {:?}",
        rows(app)
    );
}

fn select(app: &mut App, path: &Path) {
    // A row whose listing came late is there once its answer is announced, as the user sees it.
    if !app.explorer.rows.iter().any(|r| r.path == path) {
        wait_for(app, 10, |a| a.explorer.rows.iter().any(|r| r.path == path));
    }
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == path)
        .unwrap_or_else(|| panic!("no row {}: {:?}", path.display(), rows(app)));
    app.explorer.cursor = i;
    app.explorer.selected.clear();
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

/// Replaces the open prompt's text with `s` and presses Enter.
fn submit(app: &mut App, s: &str) {
    let Some(DialogWidget::Prompt(p)) = app.dialog.as_ref().map(|d| &d.widget) else {
        panic!("a prompt");
    };
    let n = p.input.text().chars().count();
    app.handle_key(key(KeyCode::End));
    for _ in 0..n {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(app, s);
    app.handle_key(key(KeyCode::Enter));
    quiet(app);
}

/// After a command: waits until the place jobs it started were applied, so a server answer
/// later than `place_jobs::JOB_WAIT` (a loaded machine) is applied as the event loop applies
/// it instead of being checked before it came. An open dialog (a refusal under the prompt)
/// ends the wait: no answer is applied under a dialog.
fn quiet(app: &mut App) {
    assert!(
        wait_for(app, 20, |a| crate::place_jobs::pending(a) == 0
            || a.dialog.is_some()),
        "a place job never finished: {}",
        notices(app)
    );
}

fn confirm(app: &App) -> crate::ui::dialog::ConfirmDialog {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Confirm(c)) => c.clone(),
        _ => panic!("a confirmation"),
    }
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The explorer panel alone, as text.
fn panel(app: &mut App, w: u16, h: u16) -> String {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    app.explorer.visible = true;
    crate::ui::explorer::render(&mut buf, area, app, &crate::theme::Theme::default());
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- listing ------------------------------------------------------------------------------

#[test]
fn remote_explorer_lists_the_servers_folder_not_the_local_decoy() {
    let (mut app, fx) = window(
        &[("local_only.txt", b"decoy"), ("decoy_dir/x.txt", b"x")],
        &[("src/main.rs", b"fn main() {}\n"), ("server.txt", b"s")],
    );
    let before = snapshot(&fx.local);
    show_until(&mut app, "  server.txt");
    assert_eq!(rows(&app), ["ws", "  src", "  server.txt"]);
    // Expanding a folder lists it on the server too.
    select(&mut app, &fx.local.join("src"));
    app.handle_key(key(KeyCode::Right));
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
}

#[test]
fn remote_explorer_shows_reading_until_the_listing_arrives() {
    let (mut app, fx) = window(&[], &[("src/main.rs", b"fn main() {}\n"), ("a.txt", b"a")]);
    show_until(&mut app, "  src");
    // The link holds every answer: the listing cannot arrive within the UI budget.
    fx.handle.cut();
    select(&mut app, &fx.local.join("src"));
    let asked = Instant::now();
    app.handle_key(key(KeyCode::Right));
    assert!(
        asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT,
        "the UI waited {:?} for the server",
        asked.elapsed()
    );
    assert_eq!(rows(&app), ["ws", "  src", "    reading…", "  a.txt"]);
    assert!(
        notices(&app).is_empty(),
        "no error for a listing on its way: {}",
        notices(&app)
    );
    insta::assert_snapshot!("remote_explorer_reading_30x6", panel(&mut app, 30, 6));
    // The late listing replaces the placeholder by itself (announced through the watcher).
    fx.handle.heal();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    assert_eq!(rows(&app), ["ws", "  src", "    main.rs", "  a.txt"]);
}

#[test]
fn remote_explorer_reading_row_is_never_acted_on() {
    let (mut app, fx) = window(&[], &[("src/main.rs", b"x")]);
    show_until(&mut app, "  src");
    fx.handle.cut();
    select(&mut app, &fx.local.join("src"));
    app.handle_key(key(KeyCode::Right));
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.reading)
        .expect("a reading row");
    app.explorer.cursor = i;
    let (paths, _) = crate::commands::explorer::targets(&app);
    assert!(paths.is_empty(), "{paths:?}");
    app.run_command("explorer.rename", CmdArgs::None);
    app.run_command("explorer.delete", CmdArgs::None);
    assert!(app.dialog.is_none());
    fx.handle.heal();
}

// ---- operations -----------------------------------------------------------------------------

#[test]
fn remote_explorer_operations_change_the_server_and_never_the_decoy() {
    let (mut app, fx) = window(
        &[("a.txt", b"decoy a"), ("dir/keep.txt", b"k")],
        &[("a.txt", b"server a"), ("dir/keep.txt", b"k")],
    );
    let before = snapshot(&fx.local);
    show_until(&mut app, "  a.txt");
    let (w, s) = (fx.local.clone(), fx.remote.clone());

    // New folder at the root.
    select(&mut app, &w);
    app.run_command("explorer.new_folder", CmdArgs::None);
    submit(&mut app, "made");
    assert!(s.join("made").is_dir(), "{}", notices(&app));

    // Rename a file.
    show(&mut app);
    select(&mut app, &w.join("a.txt"));
    app.run_command("explorer.rename", CmdArgs::None);
    submit(&mut app, "b.txt");
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert!(!s.join("a.txt").exists());
    assert_eq!(fs::read(s.join("b.txt")).unwrap(), b"server a");

    // Copy and paste into the new folder.
    select(&mut app, &w.join("b.txt"));
    app.run_command("explorer.copy", CmdArgs::None);
    select(&mut app, &w.join("made"));
    app.run_command("explorer.paste", CmdArgs::None);
    quiet(&mut app);
    assert_eq!(
        fs::read(s.join("made/b.txt")).unwrap(),
        b"server a",
        "{}",
        notices(&app)
    );

    // Cut and paste (a move) of a folder.
    show(&mut app);
    select(&mut app, &w.join("dir"));
    app.run_command("explorer.cut", CmdArgs::None);
    select(&mut app, &w.join("made"));
    app.run_command("explorer.paste", CmdArgs::None);
    quiet(&mut app);
    assert!(s.join("made/dir/keep.txt").is_file(), "{}", notices(&app));
    assert!(!s.join("dir").exists());

    // Move to a typed folder.
    show(&mut app);
    select(&mut app, &w.join("b.txt"));
    app.run_command("explorer.move", CmdArgs::None);
    submit(&mut app, "made/dir");
    assert!(s.join("made/dir/b.txt").is_file(), "{}", notices(&app));
    assert!(!s.join("b.txt").exists());

    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
    assert!(
        has_row(&app, "  made"),
        "the explorer shows the server's state: {:?}",
        rows(&app)
    );
}

#[test]
fn remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server() {
    let (mut app, fx) = window(
        &[("gone.txt", b"decoy"), ("d/x.txt", b"x")],
        &[
            ("gone.txt", b"server"),
            ("d/x.txt", b"x"),
            ("stay.txt", b"s"),
        ],
    );
    let before = snapshot(&fx.local);
    show_until(&mut app, "  gone.txt");
    // The place is named by the ssh target the user connected to (`explorer::host`), not by
    // the host word its server reports.
    let host = "devbox";
    select(&mut app, &fx.local.join("d"));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    app.handle_key(key(KeyCode::Delete));
    let c = confirm(&app);
    assert_eq!(c.title, format!("Delete permanently on {host}?"));
    assert_eq!(c.buttons, ["Delete Permanently", "Cancel"]);
    assert_eq!(
        c.buttons[c.selected], "Cancel",
        "the default button is Cancel"
    );
    assert!(c.message.contains("cannot be undone"), "{}", c.message);
    assert!(
        !c.message.contains("trash"),
        "no trash on the server (D35): {}",
        c.message
    );
    // Cancel deletes nothing.
    app.handle_key(key(KeyCode::Enter));
    assert!(fx.remote.join("gone.txt").exists() && fx.remote.join("d").exists());

    app.handle_key(key(KeyCode::Delete));
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    quiet(&mut app);
    assert!(!fx.remote.join("gone.txt").exists(), "{}", notices(&app));
    assert!(!fx.remote.join("d").exists());
    assert!(fx.remote.join("stay.txt").exists());
    let n = notices(&app);
    assert!(n.contains("deleted") && n.contains(host), "{n}");
    assert_eq!(rows(&app), ["ws", "  stay.txt"]);
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
}

#[test]
fn remote_explorer_delete_in_a_local_window_still_moves_to_the_trash() {
    // The local dialog keeps its words: only a remote window deletes permanently.
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "a").unwrap();
    let (mut app, _) = test_app(dir.path());
    show(&mut app);
    select(&mut app, &dir.path().join("a.txt"));
    app.handle_key(key(KeyCode::Delete));
    let c = confirm(&app);
    assert_eq!(c.buttons, ["Move to Trash", "Cancel"]);
}

// ---- live updates ---------------------------------------------------------------------------

#[test]
fn remote_explorer_change_on_the_server_shows_within_two_seconds() {
    let (mut app, fx) = window(&[], &[("src/main.rs", b"x"), ("a.txt", b"a")]);
    show_until(&mut app, "  a.txt");
    app.watch_root();
    select(&mut app, &fx.local.join("src"));
    app.handle_key(key(KeyCode::Right));
    assert!(wait_for(&mut app, 10, |a| has_row(a, "    main.rs")));
    // Let the watch requests reach the helper before the other program writes (the
    // section's own watches, S10a2).
    assert!(
        wait_for(&mut app, 2, |a| section(a).watched.len() >= 2),
        "{:?}",
        section(&app).watched
    );
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    fs::write(fx.remote.join("new.txt"), "n").unwrap();
    fs::write(fx.remote.join("src/lib.rs"), "l").unwrap();
    assert!(
        wait_for(&mut app, 2, |a| has_row(a, "  new.txt")
            && has_row(a, "    lib.rs")),
        "not shown within 2 s ({:?}): {:?}",
        started.elapsed(),
        rows(&app)
    );
    fs::remove_file(fx.remote.join("a.txt")).unwrap();
    assert!(
        wait_for(&mut app, 2, |a| !has_row(a, "  a.txt")),
        "{:?}",
        rows(&app)
    );
}

// ---- missing roots, links and names -----------------------------------------------------------

#[test]
fn remote_explorer_marks_a_missing_root_from_the_server_answer() {
    let (mut app, fx) = window(&[("here.txt", b"decoy")], &[("a.txt", b"a")]);
    // The folder goes away on the server; the decoy of the same path stays on this disk.
    fs::remove_dir_all(&fx.remote).unwrap();
    show(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| section(a).roots[0].missing),
        "{:?} / {}",
        rows(&app),
        notices(&app)
    );
    assert_eq!(rows(&app), ["ws"]);
    assert!(fx.local.join("here.txt").exists());
    // S10a2: `App::active_root` is LOCAL's (the old window's server root rule is gone); the
    // section's own tree holds the server's answer.
    assert!(panel(&mut app, 30, 3).contains("(missing)"));
}

#[test]
fn remote_explorer_shows_links_and_does_not_expand_them() {
    let (mut app, fx) = window(&[], &[("inner/x.txt", b"x"), ("secret/key", b"k")]);
    std::os::unix::fs::symlink("/", fx.remote.join("d")).unwrap();
    std::os::unix::fs::symlink(fx.remote.join("secret/key"), fx.remote.join("k")).unwrap();
    show_until(&mut app, "  k");
    let d = fx.local.join("d");
    let row = app
        .explorer
        .rows
        .iter()
        .find(|r| r.path == d)
        .unwrap()
        .clone();
    assert!(row.link && !row.expandable(), "{row:?}");
    select(&mut app, &d);
    app.handle_key(key(KeyCode::Right));
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.explorer.expanded.contains(&d));
    assert!(
        rows(&app).iter().all(|r| !r.starts_with("    ")),
        "nothing under the link: {:?}",
        rows(&app)
    );
    // A server link is never followed from the tree (SEC-R12): one notice says why.
    assert!(!notices(&app).is_empty(), "one notice says why");
    let shown = panel(&mut app, 30, 8);
    assert!(shown.contains("↗ d") && shown.contains("↗ k"), "{shown}");
}

#[test]
fn remote_explorer_sanitizes_server_names() {
    let (mut app, fx) = window(&[], &[]);
    fs::write(fx.remote.join("evil\u{1b}[2Jx"), "e").unwrap();
    fs::write(fx.remote.join("rtl\u{202e}txt.exe"), "r").unwrap();
    {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::ffi::OsStr::from_bytes(b"bad\xffname");
        fs::write(fx.remote.join(raw), "b").unwrap();
    }
    show(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| a.explorer.rows.len() == 4),
        "{:?}",
        rows(&app)
    );
    let shown = panel(&mut app, 30, 5);
    assert!(
        !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
        "{shown:?}"
    );
    insta::assert_snapshot!("remote_explorer_names_30x5", shown);
    // A notice naming such a path is sanitized too.
    select(&mut app, &fx.local.join("evil\u{1b}[2Jx"));
    app.run_command("explorer.copy", CmdArgs::None);
    let n = notices(&app);
    assert!(n.contains("evil^[[2Jx") && !n.contains('\u{1b}'), "{n:?}");
}

// ---- go to file -----------------------------------------------------------------------------

#[test]
fn remote_explorer_goto_file_lists_the_servers_files() {
    let (mut app, fx) = window(
        &[("decoy_only.rs", b"x")],
        &[
            ("src/server_only.rs", b"x"),
            ("evil\u{1b}]52;c;x\u{7}.rs", b"e"),
        ],
    );
    let before = snapshot(&fx.local);
    app.run_command("file.goto", CmdArgs::None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.file_index.is_none() {
        assert!(
            Instant::now() < deadline,
            "the server's file list never came"
        );
        std::thread::sleep(Duration::from_millis(10));
        app.drain_index();
    }
    let files: Vec<String> = app
        .file_index
        .as_ref()
        .unwrap()
        .files()
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert!(
        files.contains(&"src/server_only.rs".to_string()),
        "{files:?}"
    );
    assert!(!files.iter().any(|f| f.contains("decoy_only")), "{files:?}");
    typ(&mut app, "server_only");
    let titles: Vec<String> = app
        .palette
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.title.clone())
        .collect();
    assert_eq!(titles, ["server_only.rs"]);
    // A server name with control characters is shown sanitized.
    for _ in 0.."server_only".len() {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(&mut app, "evil");
    let item = app.palette.as_ref().unwrap().items[0].clone();
    assert_eq!(item.title, "evil^[]52;c;x^G.rs");
    assert_eq!(
        item.path.as_deref(),
        Some(Path::new("evil\u{1b}]52;c;x\u{7}.rs"))
    );
    assert_eq!(snapshot(&fx.local), before);
}

// ---- fix round 1 ------------------------------------------------------------------------------

/// Lets events in for `ms` milliseconds.
fn drain_for(app: &mut App, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        app.drain_fs_events();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn remote_explorer_rereads_a_late_listing_once_per_announcement() {
    let (mut app, fx) = window(&[], &[("src/main.rs", b"x"), ("a.txt", b"a")]);
    show_until(&mut app, "  src");
    fx.handle.cut();
    select(&mut app, &fx.local.join("src"));
    app.handle_key(key(KeyCode::Right));
    assert!(has_row(&app, "    reading…"), "{:?}", rows(&app));
    // The answer comes; its announcement waits in the channel while the link is held again,
    // so the re-read it starts is late as well (a slow link: every listing takes > 300 ms).
    fx.handle.heal();
    let held = held_until_announced(&app, &fx.local.join("src"));
    fx.handle.cut();
    let before = crate::commands::explorer::reload_count();
    let place = app.places.all()[0].id();
    for ev in held {
        app.apply_place_event(place, ev);
    }
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    // The late re-read's own answer is announced too: it must not start another re-read.
    fx.handle.heal();
    drain_for(&mut app, 1000);
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        1,
        "one re-read per announcement"
    );
}

#[test]
fn remote_explorer_empty_root_check_never_waits_on_a_hung_link() {
    let (mut app, fx) = window(&[("decoy.txt", b"d")], &[]);
    show(&mut app);
    let root = fx.local.clone();
    assert!(wait_for(&mut app, 10, |a| !a.explorer.sections.is_empty()
        && section(a).is_loaded()
        && !section(a).is_pending(&root)));
    fx.handle.cut();
    let asked = Instant::now();
    app.explorer.sections[0].tree.reload_all();
    assert!(
        asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT,
        "the UI waited {:?} for the server",
        asked.elapsed()
    );
    assert!(!section(&app).roots[0].missing);
    fx.handle.heal();
}

/// Takes the SSH place's events off its channel, without applying them, until the late
/// answer of `dir` is announced among them (an event loop busy elsewhere meanwhile).
fn held_until_announced(app: &App, dir: &Path) -> Vec<vr_core::FsEvent> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut held = Vec::new();
    while !held
        .iter()
        .any(|ev| matches!(ev, vr_core::FsEvent::Modified(p) if p == dir))
    {
        assert!(
            Instant::now() < deadline,
            "the answer was never announced: {held:?}"
        );
        if let Some(rx) = &app.places.all()[0].watch_rx {
            held.extend(rx.try_iter());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    held
}

/// A by-name check of an empty root that answers after its wait still marks the root missing:
/// the root stays pending and is re-read once the answer is in.
#[test]
fn remote_explorer_a_late_root_check_still_marks_the_missing_root() {
    crate::commands::explorer::act_loaded(true, false);
    let (mut app, fx) = window(&[("here.txt", b"decoy")], &[("a.txt", b"a")]);
    fs::remove_dir_all(&fx.remote).unwrap();
    show(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| section(a).roots[0].missing),
        "{:?}",
        rows(&app)
    );
    assert!(!section(&app).is_pending(&fx.local));
    assert_eq!(rows(&app), ["ws"]);
    assert!(fx.local.join("here.txt").exists());
}

/// A late listing of an empty root (every listing late, as on a loaded machine) still has the
/// root checked by name: it is marked missing and stops being pending.
#[test]
fn remote_explorer_a_late_listing_of_an_empty_root_still_checks_it() {
    crate::commands::explorer::act_loaded(false, true);
    let (mut app, fx) = window(&[("here.txt", b"decoy")], &[("a.txt", b"a")]);
    fs::remove_dir_all(&fx.remote).unwrap();
    show(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| section(a).roots[0].missing
            && !section(a).is_pending(&fx.local)),
        "{:?} pending {}",
        rows(&app),
        section(&app).is_pending(&fx.local)
    );
    assert!(fx.local.join("here.txt").exists());
}

/// Without a local watcher (`main` may fail to start one) no event comes to pick up a late
/// root check's answer: the event loop's pass takes it all the same.
#[test]
fn remote_explorer_a_late_root_check_lands_without_a_local_watcher() {
    crate::commands::explorer::act_loaded(true, false);
    let (mut app, fx) = window_with(&[("here.txt", b"decoy")], &[("a.txt", b"a")], false);
    fs::remove_dir_all(&fx.remote).unwrap();
    show(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| section(a).roots[0].missing),
        "{:?}",
        rows(&app)
    );
}

/// An empty root that is there, with every check and listing late: one re-read takes the
/// check's answer and settles it (not missing, not pending); no further check or re-read
/// follows on its own.
#[test]
fn remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read() {
    crate::commands::explorer::act_loaded(true, true);
    let (mut app, fx) = window(&[("decoy.txt", b"d")], &[]);
    show(&mut app);
    let root = fx.local.clone();
    assert!(
        wait_for(&mut app, 10, |a| !a.explorer.sections.is_empty()
            && section(a).is_loaded()
            && !section(a).is_pending(&root)),
        "the root stayed pending: {:?}",
        rows(&app)
    );
    assert!(!section(&app).roots[0].missing);
    let before = crate::commands::explorer::reload_count();
    let taken = crate::commands::explorer::late_answer_count();
    drain_for(&mut app, 1000);
    let reads = crate::commands::explorer::reload_count() - before;
    let announced = crate::commands::explorer::late_answer_count() - taken;
    // On a loaded machine the listing the check's re-read took may really be late: the
    // fresher one still on its way is announced and re-read once (see the next tests).
    assert!(
        reads == 0 || (announced > 0 && reads == 1),
        "a settled root is read again only on its listing's late answer, once: {reads} re-reads, \
         {announced} announcements"
    );
    assert!(!section(&app).is_pending(&root) && !section(&app).roots[0].missing);
}

/// The by-name check of an empty root answers before the root's own listing (the helper runs
/// each stream on a thread of its own): the re-read with the check's answer still gets the
/// cache's old, empty listing, so the listing's late answer re-reads the root once more and
/// the server's new file shows; no further re-read follows on its own.
#[test]
fn remote_explorer_a_listing_that_outlasts_the_root_check_still_shows_its_files() {
    let (mut app, fx) = window(&[("decoy.txt", b"d")], &[]);
    show(&mut app);
    let root = fx.local.clone();
    assert!(wait_for(&mut app, 10, |a| !a.explorer.sections.is_empty()
        && section(a).is_loaded()
        && !section(a).is_pending(&root)));
    crate::commands::explorer::hold_root_checks();
    // A file comes on the server; its watcher event (given here, no server watch runs) is
    // applied once the link is held, so the root's listing is on its way while its check
    // answers.
    fs::write(fx.remote.join("new.txt"), b"n").unwrap();
    fx.handle.cut();
    let place = app.places.all()[0].id();
    app.apply_place_event(place, vr_core::FsEvent::Created(root.join("new.txt")));
    assert!(
        wait_for(&mut app, 10, |a| section(a).is_pending(&root)),
        "the root's check is not on its way: {:?}",
        rows(&app)
    );
    assert_eq!(crate::commands::explorer::answer_held_root_checks(false), 1);
    assert!(
        wait_for(&mut app, 10, |a| !section(a).is_pending(&root)),
        "the check's answer was not taken: {:?}",
        rows(&app)
    );
    assert!(
        !has_row(&app, "  new.txt"),
        "the re-read with the check's answer got the old listing: {:?}",
        rows(&app)
    );
    // The root's listing answers now; its announcement re-reads the root.
    fx.handle.heal();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "  new.txt")),
        "the listing's late answer was lost: {:?}",
        rows(&app)
    );
    let before = crate::commands::explorer::reload_count();
    drain_for(&mut app, 1000);
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        0,
        "a settled root is not read again on its own"
    );
    assert!(!section(&app).roots[0].missing);
}

/// On a slow link every listing is late, the re-read with the check's answer included: the
/// root listing's announcement re-reads the root once more with that answer, and that re-read
/// is the check's last, so further announcements of the root start no chain of re-reads.
#[test]
fn remote_explorer_a_check_answer_re_reads_a_late_root_listing_once() {
    crate::commands::explorer::act_loaded(true, true);
    crate::commands::explorer::hold_root_checks();
    let (mut app, fx) = window(&[("decoy.txt", b"d")], &[]);
    show(&mut app);
    let root = fx.local.clone();
    assert!(
        wait_for(&mut app, 10, |a| crate::commands::explorer::checks_root(a)
            && section(a).is_pending(&root)),
        "the root's check is not on its way: {:?}",
        rows(&app)
    );
    // The link holds the listings from now on: the re-read with the check's answer gets the
    // listing kept from before, while the fresher one is on its way.
    fx.handle.cut();
    assert_eq!(crate::commands::explorer::answer_held_root_checks(false), 1);
    assert!(
        wait_for(&mut app, 10, |a| !section(a).is_pending(&root)),
        "the check's answer was not taken: {:?}",
        rows(&app)
    );
    // The listing that re-read took was late: its announcement comes once the link answers,
    // and the re-read it starts is late again (the link holds it once more).
    let before = crate::commands::explorer::reload_count();
    let place = app.places.all()[0].id();
    fx.handle.heal();
    let held = held_until_announced(&app, &root);
    fx.handle.cut();
    for ev in held {
        app.apply_place_event(place, ev);
    }
    app.drain_fs_events();
    assert!(!section(&app).is_pending(&root), "{:?}", rows(&app));
    // That late re-read's own announcement starts no chain of re-reads.
    fx.handle.heal();
    let late = held_until_announced(&app, &root);
    for ev in late {
        app.apply_place_event(place, ev);
    }
    app.drain_fs_events();
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        1,
        "the check's answer re-reads a late root listing once, never again"
    );
    assert!(!section(&app).is_pending(&root) && !section(&app).roots[0].missing);
    assert!(fx.local.join("decoy.txt").exists());
}

/// The announcement of a folder's late listing and a watcher event of a change in that folder
/// come in one drain (in the order `announcement_first` says) while the link is held: the
/// flush's re-read of the folder is late and gets the listing kept from before the change. That
/// listing is not final: the folder stays pending, the next announcement re-reads it and the
/// change (`y.txt` in `src`) shows; no further re-read follows on its own.
fn late_announcement_with(
    change: impl FnOnce(&Path),
    event: impl FnOnce(&Path) -> vr_core::FsEvent,
    announcement_first: bool,
) {
    let (mut app, fx) = window(
        &[],
        &[
            ("src/main.rs", b"x"),
            ("src/old.txt", b"o"),
            ("a.txt", b"a"),
        ],
    );
    show_until(&mut app, "  src");
    let src = fx.local.join("src");
    select(&mut app, &src);
    app.handle_key(key(KeyCode::Right));
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")
            && !section(a).is_pending(&src)),
        "{:?}",
        rows(&app)
    );
    // The link holds every answer: the re-read is late and src waits for its fresher listing.
    fx.handle.cut();
    app.explorer.sections[0].tree.reload_all();
    assert!(section(&app).is_pending(&src), "{:?}", rows(&app));
    change(&fx.remote.join("src"));
    let announcement = vr_core::FsEvent::Modified(src.clone());
    let ev = event(&src);
    let (first, second) = if announcement_first {
        (announcement, ev)
    } else {
        (ev, announcement)
    };
    let place = app.places.all()[0].id();
    app.apply_place_event(place, first);
    app.apply_place_event(place, second);
    // One flush for both: its re-read of src is late again (the link is still held).
    app.drain_fs_events();
    fx.handle.heal();
    let root = fx.local.clone();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    y.txt")
            && !section(a).is_pending(&src)
            && !section(a).is_pending(&root)),
        "the change in src was lost: {:?}",
        rows(&app)
    );
    let before = crate::commands::explorer::reload_count();
    drain_for(&mut app, 1000);
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        0,
        "a settled folder is not read again on its own"
    );
}

#[test]
fn remote_explorer_a_late_announced_listing_never_drops_a_created_file() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Created(src.join("y.txt")),
        true,
    );
}

#[test]
fn remote_explorer_a_late_announced_listing_never_drops_a_file_created_before_the_announcement() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Created(src.join("y.txt")),
        false,
    );
}

#[test]
fn remote_explorer_a_late_announced_listing_never_drops_a_rename() {
    late_announcement_with(
        |srv| fs::rename(srv.join("old.txt"), srv.join("y.txt")).unwrap(),
        |src| vr_core::FsEvent::Renamed(src.join("old.txt"), src.join("y.txt")),
        true,
    );
}

#[test]
fn remote_explorer_a_late_announced_listing_never_drops_an_unknown_change() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Modified(src.join("y.txt")),
        true,
    );
}

#[test]
fn remote_explorer_a_late_announced_listing_never_drops_a_rescan() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Rescan(src.to_path_buf()),
        true,
    );
}

/// The server's watcher reports a folder replaced (renamed over, or made again) as a change of
/// the folder itself, `Modified(folder)`, and as nothing else.
#[test]
fn remote_explorer_a_late_announced_listing_never_drops_a_change_of_the_folder_itself() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Modified(src.to_path_buf()),
        true,
    );
}

#[test]
fn remote_explorer_a_change_of_the_folder_itself_before_its_announcement_is_never_dropped() {
    late_announcement_with(
        |srv| fs::write(srv.join("y.txt"), b"y").unwrap(),
        |src| vr_core::FsEvent::Modified(src.to_path_buf()),
        false,
    );
}

/// A change of the folder itself reported while the folder waits for its fresher listing, in a
/// drain of its own: its re-read, late again, is the cache's older listing and not the
/// announced one, so the folder keeps waiting and the announcement still re-reads it.
#[test]
fn remote_explorer_a_change_of_the_folder_itself_while_it_waits_is_never_dropped() {
    let (mut app, fx) = window(&[], &[("src/main.rs", b"x"), ("a.txt", b"a")]);
    show_until(&mut app, "  src");
    let src = fx.local.join("src");
    select(&mut app, &src);
    app.handle_key(key(KeyCode::Right));
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")
            && !section(a).is_pending(&src)),
        "{:?}",
        rows(&app)
    );
    // The link holds every answer: the re-read is late and src waits for its fresher listing.
    fx.handle.cut();
    app.explorer.sections[0].tree.reload_all();
    assert!(section(&app).is_pending(&src), "{:?}", rows(&app));
    fs::write(fx.remote.join("src/y.txt"), b"y").unwrap();
    let place = app.places.all()[0].id();
    app.apply_place_event(place, vr_core::FsEvent::Modified(src.clone()));
    // Its re-read is late again (the link is still held): the listing from before the change.
    app.drain_fs_events();
    assert!(
        section(&app).is_pending(&src),
        "the re-read of an unannounced change was taken as final: {:?}",
        rows(&app)
    );
    fx.handle.heal();
    let root = fx.local.clone();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    y.txt")
            && !section(a).is_pending(&src)
            && !section(a).is_pending(&root)),
        "the change in src was lost: {:?}",
        rows(&app)
    );
    let before = crate::commands::explorer::reload_count();
    drain_for(&mut app, 1000);
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        0,
        "a settled folder is not read again on its own"
    );
}

/// A listing read for its own ask has no announcement to wait for, however long it took
/// (every listing measured late, as on a loaded machine): neither the folder nor its root is
/// left pending.
#[test]
fn remote_explorer_a_listing_read_for_its_ask_is_not_pending_however_long_it_took() {
    crate::commands::explorer::act_loaded(false, true);
    let (mut app, fx) = window(&[], &[("src/main.rs", b"x"), ("a.txt", b"a")]);
    show_until(&mut app, "  src");
    let (root, src) = (fx.local.clone(), fx.local.join("src"));
    select(&mut app, &src);
    app.handle_key(key(KeyCode::Right));
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")
            && !section(a).is_pending(&src)
            && !section(a).is_pending(&root)),
        "waiting for an announcement that never comes: src {} root {} {:?}",
        section(&app).is_pending(&src),
        section(&app).is_pending(&root),
        rows(&app)
    );
}

/// An open folder replaced on the server after its listing was read (every listing measured
/// late, as on a loaded machine): the watcher's `Modified(folder)` re-reads it, and while the
/// link holds that re-read the folder waits for the fresher listing instead of keeping the
/// old one; nothing is read again on its own afterwards.
#[test]
fn remote_explorer_a_folder_replaced_on_the_server_is_read_again() {
    crate::commands::explorer::act_loaded(false, true);
    let (mut app, fx) = window(&[], &[("a.txt", b"a")]);
    fs::create_dir_all(fx.remote.join("box")).unwrap();
    show_until(&mut app, "  box");
    let boxed = fx.local.join("box");
    select(&mut app, &boxed);
    app.handle_key(key(KeyCode::Right));
    assert!(wait_for(&mut app, 10, |a| section(a)
        .expanded
        .contains(&boxed)));
    write_all(&fx.remote.join("incoming"), &[("y.txt", b"y")]);
    fs::rename(fx.remote.join("incoming"), fx.remote.join("box")).unwrap();
    fx.handle.cut();
    let place = app.places.all()[0].id();
    app.apply_place_event(place, vr_core::FsEvent::Modified(boxed.clone()));
    app.drain_fs_events();
    fx.handle.heal();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    y.txt")
            && !section(a).is_pending(&boxed)),
        "the replaced folder kept its old listing: {:?}",
        rows(&app)
    );
    let before = crate::commands::explorer::reload_count();
    drain_for(&mut app, 1000);
    assert_eq!(
        crate::commands::explorer::reload_count() - before,
        0,
        "a settled folder is not read again on its own"
    );
}

#[test]
fn remote_explorer_late_listing_resolves_without_a_local_watcher() {
    let (mut app, fx) = window_with(&[], &[("src/main.rs", b"x")], false);
    show_until(&mut app, "  src");
    fx.handle.cut();
    select(&mut app, &fx.local.join("src"));
    app.handle_key(key(KeyCode::Right));
    fx.handle.heal();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
}

#[test]
fn remote_explorer_unresolvable_links_keep_the_link_mark_and_stay_dimmed() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a")]);
    std::os::unix::fs::symlink(fx.remote.join("nowhere"), fx.remote.join("broken")).unwrap();
    std::os::unix::fs::symlink(fx.remote.join("loop"), fx.remote.join("loop")).unwrap();
    show_until(&mut app, "  loop");
    // The helper says `Loop` also for a folder link leaving the root and `Broken` for one it
    // cannot resolve there: on a server those kinds keep the link mark, never "loop"/"broken".
    let shown = panel(&mut app, 30, 6);
    assert!(
        shown.contains("↗ broken") && shown.contains("↗ loop"),
        "{shown}"
    );
    for name in ["broken", "loop"] {
        let p = fx.local.join(name);
        let row = app.explorer.rows.iter().find(|r| r.path == p).unwrap();
        assert!(row.link && !row.expandable(), "{row:?}");
        assert!(
            matches!(
                row.kind,
                vr_fs::NodeKind::Symlink(vr_fs::SymlinkTarget::Broken | vr_fs::SymlinkTarget::Loop)
            ),
            "drawn dimmed: {row:?}"
        );
    }
}

#[test]
fn remote_explorer_host_in_the_delete_dialog_is_capped_and_sanitized() {
    let long = format!("{}\u{1b}x", "h".repeat(200));
    let shown = crate::commands::explorer::host_label(&long);
    assert_eq!(shown.chars().count(), 64, "{shown}");
    assert!(shown.ends_with('…') && !shown.contains('\u{1b}'), "{shown}");
    assert_eq!(crate::commands::explorer::host_label("box1"), "box1");
}

/// A save of ours that made a new server file (Save As, a recreated file) re-reads the
/// section's folder, so the file gets its row there; the window's own tree is not read.
#[test]
fn remote_explorer_a_written_server_file_gets_its_row_in_the_section() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a")]);
    show_until(&mut app, "  a.txt");
    let place = app.places.all()[0].id();
    fs::write(fx.remote.join("saved.txt"), "s").unwrap();
    crate::commands::explorer::note_written_at(&mut app, place, &fx.local.join("saved.txt"));
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "  saved.txt")),
        "{:?}",
        rows(&app)
    );
    assert!(
        app.explorer
            .rows
            .iter()
            .filter(|r| r.path == fx.local.join("saved.txt"))
            .all(|r| r.place == place),
        "only the section lists it"
    );
}

#[test]
fn remote_explorer_rename_prompt_shows_a_server_name_made_visible() {
    let (mut app, fx) = window(&[], &[("rtl\u{202e}txt.exe", b"r")]);
    show_until(&mut app, "  rtl\u{202e}txt.exe");
    select(&mut app, &fx.local.join("rtl\u{202e}txt.exe"));
    app.run_command("explorer.rename", CmdArgs::None);
    let Some(DialogWidget::Prompt(p)) = app.dialog.as_ref().map(|d| &d.widget) else {
        panic!("a prompt");
    };
    assert_eq!(p.input.text(), "rtl<U+202E>txt.exe");
    // Enter on the name as shown keeps the file as it is.
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert!(fx.remote.join("rtl\u{202e}txt.exe").exists());
    assert!(!fx.remote.join("rtl<U+202E>txt.exe").exists());
}

/// The place of a dialog is fixed when it opens: switching the active place while it is open
/// does not redirect the command; a place that disconnected meanwhile refuses it, no I/O.
#[test]
fn remote_explorer_dialog_place_is_fixed_when_it_opens() {
    let (mut app, fx) = window(&[("a.txt", b"decoy a")], &[("a.txt", b"server a")]);
    let before = snapshot(&fx.local);
    show_until(&mut app, "  a.txt");
    let (w, s) = (fx.local.clone(), fx.remote.clone());
    let id = app.places.last;
    assert!(!id.is_local());

    // Switch the active place to LOCAL while the rename prompt is open.
    select(&mut app, &w.join("a.txt"));
    app.run_command("explorer.rename", CmdArgs::None);
    assert!(app.dialog.is_some());
    app.places.last = crate::places::PlaceId::LOCAL;
    submit(&mut app, "b.txt");
    assert_eq!(
        fs::read(s.join("b.txt")).unwrap(),
        b"server a",
        "{}",
        notices(&app)
    );
    assert!(!s.join("a.txt").exists());
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");

    // Disconnect the place while a delete confirmation is open: refused, nothing touched.
    show(&mut app);
    select(&mut app, &w.join("b.txt"));
    app.run_command("explorer.delete", CmdArgs::None);
    assert!(app.dialog.is_some());
    let server_before = snapshot(&s);
    app.places.ssh_mut(id).unwrap().state =
        crate::places::SshState::Disconnected { gave_up: false };
    // The default button is Cancel: pick Delete Permanently.
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        snapshot(&s),
        server_before,
        "no I/O on a disconnected place"
    );
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
    assert!(notices(&app).contains("devbox"), "{}", notices(&app));
}

/// ctrl+n in a server file's tab on a place that dropped: one notice names it and no name prompt
/// opens (nothing to type into, nothing sent).
#[test]
fn remote_explorer_new_file_on_a_disconnected_place_is_refused_before_the_prompt() {
    let (mut app, fx) = window(&[("a.txt", b"decoy a")], &[("a.txt", b"server a")]);
    let before = snapshot(&fx.local);
    show_until(&mut app, "  a.txt");
    let id = app.places.last;
    assert!(!id.is_local());
    let opened = crate::place_jobs::open_at(&mut app, id, fx.local.join("a.txt"), false);
    assert!(!matches!(opened, Some(Err(_))), "{}", notices(&app));
    assert!(wait_for(&mut app, 10, |a| a
        .active_doc()
        .is_some_and(|d| d.path.is_some())));
    app.focus = crate::app::Focus::Editor;
    app.places.ssh_mut(id).unwrap().state =
        crate::places::SshState::Disconnected { gave_up: false };
    app.run_command("explorer.new_file", CmdArgs::None);
    assert!(app.dialog.is_none(), "no name prompt on a dropped place");
    assert!(
        notices(&app).contains("devbox is not connected"),
        "{}",
        notices(&app)
    );
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
}

/// A dialog confirmed after its place dropped never falls back to this disk, even when the same
/// path exists here: one not-connected notice, the decoy untouched, the server untouched.
fn dropped_place_dialog(command: &str, answer: impl FnOnce(&mut App)) {
    let (mut app, fx) = window(&[("a.txt", b"decoy a")], &[("a.txt", b"server a")]);
    let before = snapshot(&fx.local);
    show_until(&mut app, "  a.txt");
    let id = app.places.last;
    assert!(!id.is_local());
    select(&mut app, &fx.local.join("a.txt"));
    app.run_command(command, CmdArgs::None);
    assert!(app.dialog.is_some(), "{}", notices(&app));
    let server_before = snapshot(&fx.remote);
    app.places.ssh_mut(id).unwrap().state =
        crate::places::SshState::Disconnected { gave_up: false };
    answer(&mut app);
    assert_eq!(snapshot(&fx.local), before, "the decoy is untouched");
    assert_eq!(
        snapshot(&fx.remote),
        server_before,
        "the server is untouched"
    );
    // A prompt comes back with the refusal under its input; a confirmation says it as a notice.
    let shown = match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Prompt(p)) => p.error.clone().unwrap_or_default(),
        _ => notices(&app),
    };
    assert!(shown.contains("is not connected"), "{shown}");
}

#[test]
fn remote_explorer_rename_after_the_place_dropped_never_touches_the_local_decoy() {
    dropped_place_dialog("explorer.rename", |app| submit(app, "b.txt"));
}

#[test]
fn remote_explorer_new_file_after_the_place_dropped_never_touches_the_local_decoy() {
    dropped_place_dialog("explorer.new_file", |app| submit(app, "n.txt"));
}

#[test]
fn remote_explorer_delete_after_the_place_dropped_never_touches_the_local_decoy() {
    dropped_place_dialog("explorer.delete", |app| {
        app.handle_key(key(KeyCode::Left));
        app.handle_key(key(KeyCode::Enter));
    });
}

// ---- auto reveal over a slow link ---------------------------------------------------------------

/// A server file open in the active tab while the link holds every answer: the automatic
/// reveal opens `src`, whose listing is late.
fn reveal_on_a_held_link(app: &mut App, fx: &Fixture) -> PathBuf {
    show_until(app, "  src");
    let id = app.places.last;
    let file = fx.local.join("src/main.rs");
    let opened = crate::place_jobs::open_at(app, id, file.clone(), false);
    assert!(!matches!(opened, Some(Err(_))), "{}", notices(app));
    assert!(wait_for(app, 10, |a| a
        .active_doc()
        .is_some_and(|d| d.path.is_some())));
    app.focus = crate::app::Focus::Editor;
    app.settings.explorer_auto_reveal = true;
    fx.handle.cut();
    crate::commands::explorer::auto_reveal(app);
    assert!(has_row(app, "    reading…"), "{:?}", rows(app));
    assert!(section(app).is_pending(&fx.local.join("src")));
    file
}

#[test]
fn remote_explorer_auto_reveal_selects_the_file_once_a_late_listing_arrives() {
    let (mut app, fx) = window(
        &[],
        &[("src/main.rs", b"x"), ("src/b.rs", b"b"), ("a.txt", b"a")],
    );
    let file = reveal_on_a_held_link(&mut app, &fx);
    // Waiting: another loop turn reads nothing and selects nothing.
    crate::commands::explorer::auto_reveal(&mut app);
    assert!(app.explorer.current().is_none_or(|r| r.path != file));
    fx.handle.heal();
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    crate::commands::explorer::auto_reveal(&mut app);
    assert_eq!(
        app.explorer.current().map(|r| r.path.clone()),
        Some(file),
        "{:?}",
        rows(&app)
    );
    assert_eq!(app.focus, crate::app::Focus::Editor);
    assert!(notices(&app).is_empty(), "{}", notices(&app));
}

/// The place goes offline while the reveal waits for a late listing: nothing is read or
/// selected while it is offline, and once it is live again (its folders read afresh) the
/// file is revealed.
#[test]
fn remote_explorer_auto_reveal_waiting_on_a_listing_survives_a_reconnect() {
    let (mut app, fx) = window(
        &[],
        &[("src/main.rs", b"x"), ("src/b.rs", b"b"), ("a.txt", b"a")],
    );
    let file = reveal_on_a_held_link(&mut app, &fx);
    let id = app.places.last;
    let live = std::mem::replace(
        &mut app.places.ssh_mut(id).unwrap().state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    crate::commands::explorer::sync_places(&mut app);
    assert!(!app.explorer.sections[0].live);
    assert!(!section(&app).is_pending(&fx.local.join("src")));
    for _ in 0..3 {
        crate::commands::explorer::auto_reveal(&mut app);
    }
    assert!(app.explorer.current().is_none_or(|r| r.path != file));
    assert_eq!(app.explorer.reveal_wait, Some(fx.local.join("src")));
    app.places.ssh_mut(id).unwrap().state = live;
    fx.handle.heal();
    crate::commands::explorer::sync_places(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    crate::commands::explorer::auto_reveal(&mut app);
    assert_eq!(
        app.explorer.current().map(|r| r.path.clone()),
        Some(file),
        "{:?}",
        rows(&app)
    );
    assert_eq!(app.focus, crate::app::Focus::Editor);
    assert!(notices(&app).is_empty(), "{}", notices(&app));
}

/// A file made active while its place is offline is revealed once the place is live again.
#[test]
fn remote_explorer_auto_reveal_of_a_file_made_active_offline_waits_for_the_reconnect() {
    let (mut app, fx) = window(
        &[],
        &[("src/main.rs", b"x"), ("src/b.rs", b"b"), ("a.txt", b"a")],
    );
    let file = reveal_on_a_held_link(&mut app, &fx);
    fx.handle.heal();
    let id = app.places.last;
    let live = std::mem::replace(
        &mut app.places.ssh_mut(id).unwrap().state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    crate::commands::explorer::sync_places(&mut app);
    // The panel hidden and shown again while offline: the reveal starts over on an offline place.
    app.explorer.visible = false;
    crate::commands::explorer::auto_reveal(&mut app);
    app.explorer.visible = true;
    crate::commands::explorer::auto_reveal(&mut app);
    assert_eq!(app.explorer.reveal_wait, Some(fx.local.clone()));
    assert!(app.explorer.current().is_none_or(|r| r.path != file));
    app.places.ssh_mut(id).unwrap().state = live;
    crate::commands::explorer::sync_places(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    crate::commands::explorer::auto_reveal(&mut app);
    assert_eq!(
        app.explorer.current().map(|r| r.path.clone()),
        Some(file),
        "{:?}",
        rows(&app)
    );
    assert!(notices(&app).is_empty(), "{}", notices(&app));
}

/// The explorer is first shown while the place is offline, so its section was never read: the
/// reveal waits on the file's root, not open yet, and carries on once the place is live and
/// its root is read.
#[test]
fn remote_explorer_auto_reveal_on_a_section_never_read_waits_for_the_reconnect() {
    let (mut app, fx) = window(
        &[],
        &[("src/main.rs", b"x"), ("src/b.rs", b"b"), ("a.txt", b"a")],
    );
    let id = app.places.last;
    let file = fx.local.join("src/main.rs");
    let opened = crate::place_jobs::open_at(&mut app, id, file.clone(), false);
    assert!(!matches!(opened, Some(Err(_))), "{}", notices(&app));
    assert!(wait_for(&mut app, 10, |a| a
        .active_doc()
        .is_some_and(|d| d.path.is_some())));
    let live = std::mem::replace(
        &mut app.places.ssh_mut(id).unwrap().state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    show(&mut app);
    app.focus = crate::app::Focus::Editor;
    app.settings.explorer_auto_reveal = true;
    assert!(!app.explorer.sections[0].live);
    assert!(!section(&app).expanded.contains(&fx.local));
    for _ in 0..3 {
        crate::commands::explorer::auto_reveal(&mut app);
    }
    assert_eq!(app.explorer.reveal_wait, Some(fx.local.clone()));
    app.places.ssh_mut(id).unwrap().state = live;
    crate::commands::explorer::sync_places(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "  src")),
        "{:?}",
        rows(&app)
    );
    // The root is read: the reveal opens `src`, whose listing may be late, then selects.
    crate::commands::explorer::auto_reveal(&mut app);
    assert!(
        wait_for(&mut app, 10, |a| has_row(a, "    main.rs")),
        "{:?}",
        rows(&app)
    );
    crate::commands::explorer::auto_reveal(&mut app);
    assert_eq!(
        app.explorer.current().map(|r| r.path.clone()),
        Some(file),
        "{:?}",
        rows(&app)
    );
    assert_eq!(app.focus, crate::app::Focus::Editor);
    assert!(notices(&app).is_empty(), "{}", notices(&app));
}

#[test]
fn remote_explorer_auto_reveal_leaves_a_folder_closed_by_hand_while_its_listing_was_late() {
    let (mut app, fx) = window(
        &[],
        &[("src/main.rs", b"x"), ("src/b.rs", b"b"), ("a.txt", b"a")],
    );
    let file = reveal_on_a_held_link(&mut app, &fx);
    let src = fx.local.join("src");
    select(&mut app, &src);
    app.focus = crate::app::Focus::Explorer;
    app.handle_key(key(KeyCode::Left));
    assert!(!section(&app).expanded.contains(&src));
    fx.handle.heal();
    drain_for(&mut app, 500);
    crate::commands::explorer::auto_reveal(&mut app);
    assert!(!section(&app).expanded.contains(&src), "{:?}", rows(&app));
    assert!(app.explorer.current().is_none_or(|r| r.path != file));
}
