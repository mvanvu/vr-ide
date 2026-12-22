//! R23: in a remote window open, save, save as, reload and the disk check go to the server
//! through `App::fs()` on place jobs, never to the local disk (AC-R7, AC-R8, AC-R13, AC-R14,
//! AC-R20, SEC-R8, SEC-R9, SEC-R12, SEC-R13, SEC-R14, SEC-R27, D93). Every test name starts with
//! `remote_file_`.
//!
//! As in `remote_explorer_tests`, the window's folder `W` is a real folder on this disk (the
//! decoy) and the server serves the same path string from another folder, so only code that
//! really asks the server sees the server's bytes, and a snapshot of the decoy proves nothing
//! local was touched.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vr_core::{Backing, DiskState, motion};
use vr_remote::fs::RemoteFs;

use crate::app::App;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::ui::dialog::{DialogWidget, Outcome};

thread_local! {
    /// Whether this test's link is cut: a job is then held on purpose, so `quiet` must not wait.
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// The testkit's server handle plus the cut state the helpers need (each test runs on its own
/// thread, so the state is per test).
struct Link(vr_remote::testkit::ServerHandle);

impl Link {
    fn cut(&self) {
        self.0.cut();
        HELD.set(true);
    }

    fn heal(&self) {
        self.0.heal();
        HELD.set(false);
    }

    fn kill(&self) {
        self.0.kill();
    }
}

struct Fixture {
    tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    handle: Link,
    /// The workspace folder as the window names it; on this disk it is the decoy.
    local: PathBuf,
    /// The same folder on the "server": the path under the testkit prefix.
    remote: PathBuf,
}

impl Fixture {
    fn recovery(&self) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join("recovery")
    }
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
    window_on_host(local_files, remote_files, None)
}

/// [`window`] whose server reports `host` as its name (the real one is the machine's, and a
/// dialog wraps its text by that length).
fn window_on_host(
    local_files: &[(&str, &[u8])],
    remote_files: &[(&str, &[u8])],
    host: Option<&str>,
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
    let (r, handle) = vr_remote::testkit::remote_with_info(
        install.path(),
        Some(&prefix),
        vr_remote::testkit::session_options(),
        |info| {
            if let Some(h) = host {
                info.host = h.into();
            }
        },
    );
    let rfs = RemoteFs::new(r.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    // LOCAL holds no folder: the decoy is only ever reached by a call on this disk.
    let mut app = crate::app_tests::empty_app();
    app.recovery_dir = Some(base.join("recovery"));
    crate::app_tests::ssh_place(&mut app, "devbox", r, rfs, vec![local.clone()]);
    app.start_watcher();
    (
        app,
        Fixture {
            tmp,
            _install: install,
            handle: Link(handle),
            local,
            remote,
        },
    )
}

/// Every file under `dir` with its bytes (folders as empty entries).
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let meta = fs::symlink_metadata(&p).unwrap();
            if meta.is_dir() {
                todo.push(p.clone());
                out.insert(p, Vec::new());
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap_or_default());
            }
        }
    }
    out
}

/// The window's SSH place (the one [`window`] adds).
fn server(app: &App) -> crate::places::PlaceId {
    app.places.all().first().expect("an SSH place").id()
}

/// What the SSH place's helper said in its hello.
fn info(app: &App) -> vr_remote::remote::HostInfo {
    let live = app.places.all().first().and_then(|s| s.live());
    live.expect("a live place").remote.info().clone()
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn text(app: &App) -> String {
    app.active_doc().unwrap().buffer.text().to_string()
}

/// Types `s` at the end of the active document.
fn append(app: &mut App, s: &str) {
    let doc = app.active_doc_mut().unwrap();
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

/// Runs the loop's background work until `done` holds; false after `secs`.
fn settle(app: &mut App, secs: u64, done: impl Fn(&App) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        app.drain_fs_events();
        app.tick(Instant::now());
        if done(app) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// After a command or an answer: runs the loop until every place job it started has been
/// applied, so a loaded machine cannot turn a job that outlasts `place_jobs::JOB_WAIT` into a
/// failure. An open dialog also ends the wait (no late answer is applied under a dialog).
/// Does nothing while the link is cut: those tests hold the job on purpose.
fn quiet(app: &mut App) {
    if HELD.get() {
        return;
    }
    assert!(
        settle(app, 20, |a| {
            crate::place_jobs::pending(a) == 0 || a.dialog.is_some()
        }),
        "a place job never finished: {}",
        notices(app)
    );
}

/// Runs the command `name` (no argument) and waits for its place jobs (see `quiet`).
fn run(app: &mut App, name: &str) {
    app.run_command(name, CmdArgs::None);
    quiet(app);
}

/// The open confirm dialog: title, message, buttons and the selected one.
fn confirm(app: &App) -> (String, String, Vec<String>, usize) {
    match &app.dialog.as_ref().expect("a dialog").widget {
        DialogWidget::Confirm(c) => (
            c.title.clone(),
            c.message.clone(),
            c.buttons.clone(),
            c.selected,
        ),
        DialogWidget::Prompt(p) => panic!("a prompt is open: {}", p.title),
    }
}

/// Answers the open dialog with button `b` (or the typed text).
fn answer(app: &mut App, outcome: Outcome) {
    let d = app.dialog.take().expect("a dialog");
    crate::commands::dialog::answer(app, d, outcome);
    quiet(app);
}

fn open(app: &mut App, p: &Path) {
    app.run_command("file.open", CmdArgs::Path(p.to_path_buf()));
    quiet(app);
}

// ---- open -------------------------------------------------------------------------------------

#[test]
fn remote_file_open_shows_the_servers_bytes_never_the_decoy() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"server\n")]);
    let before = snapshot(&fx.local);
    open(&mut app, &fx.local.join("a.txt"));
    assert_eq!(text(&app), "server\n", "{}", notices(&app));
    let doc = app.active_doc().unwrap();
    assert_eq!(doc.backing(), Backing::External);
    assert!(!doc.is_modified());
    // AC-R20: a server path never goes to the local recent list.
    assert!(app.recent.is_empty(), "{:?}", app.recent);
    assert_eq!(snapshot(&fx.local), before);
}

#[test]
fn remote_file_open_never_waits_on_a_hung_link() {
    let (mut app, fx) = window(&[], &[("a.txt", b"late\n")]);
    fx.handle.cut();
    let asked = Instant::now();
    open(&mut app, &fx.local.join("a.txt"));
    assert!(
        asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT,
        "the UI waited {:?}",
        asked.elapsed()
    );
    assert!(app.docs.is_empty());
    assert_eq!(crate::place_jobs::pending(&app), 1);
    fx.handle.heal();
    assert!(
        settle(&mut app, 10, |a| !a.docs.is_empty()),
        "{}",
        notices(&app)
    );
    assert_eq!(text(&app), "late\n");
    assert_eq!(crate::place_jobs::pending(&app), 0);
}

/// The "waiting for the server" line belongs to its job: shown while the job waits, gone once
/// its answer is applied (it must not say "waiting" next to the opened file for its whole
/// notice time).
#[test]
fn remote_file_waiting_notice_goes_with_its_applied_job() {
    let (mut app, fx) = window(&[], &[("a.txt", b"late\n")]);
    fx.handle.cut();
    open(&mut app, &fx.local.join("a.txt"));
    let waiting = |a: &App| notices(a).contains("waiting for the server");
    assert!(waiting(&app), "{}", notices(&app));
    fx.handle.heal();
    assert!(
        settle(&mut app, 10, |a| !a.docs.is_empty()),
        "{}",
        notices(&app)
    );
    assert!(!waiting(&app), "{}", notices(&app));
}

#[test]
fn remote_file_late_answer_waits_for_an_open_dialog() {
    let (mut app, fx) = window(&[], &[("a.txt", b"late\n")]);
    fx.handle.cut();
    open(&mut app, &fx.local.join("a.txt"));
    app.run_command("file.open", CmdArgs::None);
    assert!(app.dialog.is_some());
    fx.handle.heal();
    std::thread::sleep(Duration::from_millis(500));
    settle(&mut app, 1, |_| false);
    assert!(app.docs.is_empty(), "applied under an open dialog");
    app.dialog = None;
    assert!(settle(&mut app, 10, |a| !a.docs.is_empty()));
}

#[test]
fn remote_file_non_utf8_opens_read_only_and_is_never_written() {
    let latin1: &[u8] = b"caf\xe9\n";
    let (mut app, fx) = window(&[], &[("l1.txt", latin1)]);
    open(&mut app, &fx.local.join("l1.txt"));
    assert!(app.active_doc().unwrap().read_only, "{}", notices(&app));
    run(&mut app, "file.save");
    assert_eq!(fs::read(fx.remote.join("l1.txt")).unwrap(), latin1);
}

#[test]
fn remote_file_over_16_mib_is_refused_with_a_message() {
    let big = vec![b'a'; 16 * 1024 * 1024 + 1];
    let (mut app, fx) = window(&[], &[]);
    fs::write(fx.remote.join("big.log"), &big).unwrap();
    open(&mut app, &fx.local.join("big.log"));
    assert!(app.docs.is_empty());
    let n = notices(&app);
    assert!(n.contains("big.log") && n.contains("16 MiB"), "{n}");
}

#[test]
fn remote_file_fifo_is_refused_with_a_message() {
    let (mut app, fx) = window(&[], &[]);
    let ok = std::process::Command::new("mkfifo")
        .arg(fx.remote.join("pipe"))
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let asked = Instant::now();
    open(&mut app, &fx.local.join("pipe"));
    assert!(settle(&mut app, 30, |a| !a.notices.is_empty()));
    assert!(asked.elapsed() < crate::git_tests::NO_WAIT);
    assert!(app.docs.is_empty());
    let n = notices(&app);
    assert!(
        n.contains("pipe") && n.contains("not a regular file"),
        "{n}"
    );
}

// ---- links that leave the workspace (SEC-R12) -------------------------------------------------

#[test]
fn remote_file_link_out_of_the_folder_asks_once_per_link() {
    let (mut app, fx) = window(&[], &[]);
    let outside = fx.remote.parent().unwrap().join("outside.txt");
    fs::write(&outside, "secret\n").unwrap();
    std::os::unix::fs::symlink("../outside.txt", fx.remote.join("k")).unwrap();
    let k = fx.local.join("k");
    open(&mut app, &k);
    assert!(app.docs.is_empty());
    let (title, message, buttons, selected) = confirm(&app);
    assert!(
        matches!(&app.dialog.as_ref().unwrap().action, DialogAction::OpenOutside(at, p) if *p == k && *at == server(&app))
    );
    insta::assert_snapshot!(
        "remote_file_link_prompt",
        format!("{title}\n{message}\n{buttons:?} selected={selected}")
            .replace(fx.local.parent().unwrap().to_str().unwrap(), "<tmp>")
            .replace(info(&app).host.as_str(), "<host>")
    );
    // Cancel is the default and opens nothing.
    assert_eq!(buttons[selected], "Cancel");
    answer(&mut app, Outcome::Chosen(1));
    assert!(app.docs.is_empty());
    // Asked again: the link was not agreed to.
    open(&mut app, &k);
    assert!(app.dialog.is_some());
    answer(&mut app, Outcome::Chosen(0));
    assert_eq!(text(&app), "secret\n", "{}", notices(&app));
    // Closed and opened again: no second question for the same link.
    app.close_doc(app.active);
    open(&mut app, &k);
    assert!(app.dialog.is_none());
    assert_eq!(text(&app), "secret\n");
    // A save through the link is refused by the helper; the target stays as it was.
    append(&mut app, "x");
    run(&mut app, "file.save");
    settle(&mut app, 2, |a| !a.notices.is_empty() || a.dialog.is_some());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "secret\n");
}

// ---- save -------------------------------------------------------------------------------------

#[test]
fn remote_file_save_writes_the_server_byte_exact_and_keeps_the_mode() {
    let body: &[u8] = b"\xef\xbb\xbfline1\r\nline2\r\n";
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", body)]);
    fs::set_permissions(fx.remote.join("a.txt"), fs::Permissions::from_mode(0o4755)).unwrap();
    let before = snapshot(&fx.local);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "line3\r\n");
    run(&mut app, "file.save");
    assert!(
        !app.active_doc().unwrap().is_modified(),
        "{}",
        notices(&app)
    );
    assert_eq!(
        fs::read(fx.remote.join("a.txt")).unwrap(),
        b"\xef\xbb\xbfline1\r\nline2\r\nline3\r\n"
    );
    let mode = fs::metadata(fx.remote.join("a.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o755);
    assert_eq!(snapshot(&fx.local), before);
}

#[test]
fn remote_file_typing_during_a_late_save_stays_modified() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    let asked = Instant::now();
    run(&mut app, "file.save");
    assert!(asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT);
    append(&mut app, "c\n");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\n");
    // What was typed after the bytes went out is still unsaved.
    assert!(app.active_doc().unwrap().is_modified());
}

#[test]
fn remote_file_save_while_disconnected_says_so_and_stays_modified() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"a\n")]);
    let before = snapshot(&fx.local);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.kill();
    run(&mut app, "file.save");
    assert!(settle(&mut app, 12, |a| notices(a).contains("not saved")));
    assert!(
        notices(&app).contains("a.txt not saved: disconnected"),
        "{}",
        notices(&app)
    );
    assert!(app.active_doc().unwrap().is_modified());
    assert_eq!(text(&app), "a\nb\n");
    assert_eq!(snapshot(&fx.local), before);
}

#[test]
fn remote_file_conflict_asks_and_keep_mine_replaces_only_the_version_shown() {
    let (mut app, fx) = window(&[], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    fs::write(fx.remote.join("a.txt"), "theirs\n").unwrap();
    run(&mut app, "file.save");
    // The save runs off the UI thread: wait for the question, as the loop would.
    assert!(
        settle(&mut app, 20, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    // AC-R8: no silent overwrite.
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "theirs\n"
    );
    assert!(
        matches!(
            &app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::RemoteChange { on_save: true, .. })
        ),
        "{}",
        notices(&app)
    );
    let (title, _, buttons, selected) = confirm(&app);
    assert_eq!(title, "File Changed on Disk");
    assert_eq!(buttons, ["Keep mine", "Reload", "Cancel"]);
    assert_eq!(selected, 2);
    // A still newer version: Keep mine asks again and writes nothing.
    fs::write(fx.remote.join("a.txt"), "newer\n").unwrap();
    answer(&mut app, Outcome::Chosen(0));
    assert!(
        settle(&mut app, 20, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "newer\n"
    );
    assert!(notices(&app).contains("changed again"), "{}", notices(&app));
    // Keep mine on the version now shown replaces it.
    answer(&mut app, Outcome::Chosen(0));
    assert!(
        settle(&mut app, 20, |a| crate::place_jobs::pending(a) == 0
            && a.active_doc().is_some_and(|d| !d.is_modified())),
        "{}",
        notices(&app)
    );
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "one\nmine\n"
    );
    assert!(!app.active_doc().unwrap().is_modified());
}

#[test]
fn remote_file_conflict_reload_takes_the_servers_version_and_keeps_a_recovery_copy() {
    let (mut app, fx) = window(&[], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    fs::write(fx.remote.join("a.txt"), "theirs\n").unwrap();
    run(&mut app, "file.save");
    answer(&mut app, Outcome::Chosen(1));
    assert_eq!(text(&app), "theirs\n", "{}", notices(&app));
    assert!(!app.active_doc().unwrap().is_modified());
    let kept: Vec<_> = fs::read_dir(fx.recovery()).unwrap().collect();
    assert_eq!(kept.len(), 1);
}

#[test]
fn remote_file_close_with_save_closes_after_the_server_write() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    run(&mut app, "file.close");
    answer(&mut app, Outcome::Chosen(0));
    assert!(app.docs.is_empty(), "{}", notices(&app));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\n");
}

// ---- save as ----------------------------------------------------------------------------------

#[test]
fn remote_file_save_as_writes_a_new_server_file_and_asks_before_replacing() {
    let (mut app, fx) = window(&[("new.txt", b"decoy\n")], &[("a.txt", b"a\n")]);
    let before = snapshot(&fx.local);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    // A name that is free on the server (the decoy has it locally).
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("new.txt".into()));
    assert_eq!(
        fs::read(fx.remote.join("new.txt")).unwrap(),
        b"a\nb\n",
        "{}",
        notices(&app)
    );
    assert_eq!(
        app.active_doc().unwrap().path.as_deref(),
        Some(fx.local.join("new.txt").as_path())
    );
    // A name that exists on the server: Replace / Cancel, Cancel first.
    fs::write(fx.remote.join("other.txt"), "other\n").unwrap();
    append(&mut app, "c\n");
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("other.txt".into()));
    let (title, _, buttons, selected) = confirm(&app);
    assert_eq!(title, "Replace File");
    assert_eq!(buttons[selected], "Cancel");
    // Changed after the question: Replace writes nothing and asks again.
    fs::write(fx.remote.join("other.txt"), "other2\n").unwrap();
    answer(&mut app, Outcome::Chosen(0));
    assert_eq!(
        fs::read_to_string(fx.remote.join("other.txt")).unwrap(),
        "other2\n"
    );
    assert!(app.dialog.is_some(), "{}", notices(&app));
    answer(&mut app, Outcome::Chosen(0));
    assert_eq!(
        fs::read(fx.remote.join("other.txt")).unwrap(),
        b"a\nb\nc\n",
        "{}",
        notices(&app)
    );
    // A server folder is refused by name.
    fs::create_dir(fx.remote.join("dir")).unwrap();
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("dir".into()));
    match &app.dialog.as_ref().unwrap().widget {
        DialogWidget::Prompt(p) => {
            assert!(p.error.as_deref().unwrap_or("").contains("is a folder"))
        }
        DialogWidget::Confirm(c) => panic!("{}", c.title),
    }
    assert_eq!(snapshot(&fx.local), before);
}

// ---- reload and the disk check ------------------------------------------------------------------

#[test]
fn remote_file_change_on_the_server_reloads_an_unmodified_tab() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    // The document is watched on the server, not on this disk.
    fs::write(fx.local.join("a.txt"), "decoy changed\n").unwrap();
    fs::write(fx.remote.join("a.txt"), "two\n").unwrap();
    assert!(
        settle(&mut app, 10, |a| text(a) == "two\n"),
        "{}",
        notices(&app)
    );
    assert!(!app.active_doc().unwrap().is_modified());
}

#[test]
fn remote_file_reload_command_reads_the_server() {
    let (mut app, fx) = window(&[], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    fs::write(fx.remote.join("a.txt"), "two\n").unwrap();
    run(&mut app, "file.reload");
    assert!(settle(&mut app, 5, |a| text(a) == "two\n"));
}

#[test]
fn remote_file_files_changed_after_a_reconnect_reload_or_mark() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n"), ("b.txt", b"b\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    open(&mut app, &fx.local.join("b.txt"));
    append(&mut app, "mine\n");
    fs::write(fx.remote.join("a.txt"), "a2\n").unwrap();
    fs::write(fx.remote.join("b.txt"), "b2\n").unwrap();
    let paths = vec![fx.local.join("a.txt"), fx.local.join("b.txt")];
    let place = server(&app);
    crate::place_jobs::files_changed(&mut app, place, paths);
    assert!(settle(&mut app, 5, |a| crate::place_jobs::pending(a) == 0));
    let a = app
        .docs
        .iter()
        .find(|d| d.path.as_deref() == Some(fx.local.join("a.txt").as_path()))
        .unwrap();
    assert_eq!(a.buffer.text().to_string(), "a2\n");
    let b = app
        .docs
        .iter()
        .find(|d| d.path.as_deref() == Some(fx.local.join("b.txt").as_path()))
        .unwrap();
    assert_eq!(b.buffer.text().to_string(), "b\nmine\n");
    assert_eq!(b.disk_state, DiskState::ChangedOnDisk);
    // One notice lists the changed files.
    let n = notices(&app);
    assert!(n.contains("a.txt") && n.contains("b.txt"), "{n}");
}

// ---- recovery (SEC-R9, SEC-R27, AC-R20) --------------------------------------------------------

#[test]
fn remote_file_recovery_copy_names_the_host_and_stays_in_the_recovery_folder() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"a\n")]);
    let before = snapshot(&fx.local);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "unsaved\n");
    run(&mut app, "file.close");
    answer(&mut app, Outcome::Chosen(1));
    assert!(app.docs.is_empty());
    let kept: Vec<PathBuf> = fs::read_dir(fx.recovery())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1);
    let name = kept[0].file_name().unwrap().to_string_lossy().into_owned();
    let info = info(&app);
    let prefix = crate::recovery::place_prefix(&info.host, &info.install_id);
    assert!(name.contains(&prefix), "{name} lacks {prefix}");
    assert_eq!(fs::read_to_string(&kept[0]).unwrap(), "a\nunsaved\n");
    let mode = fs::metadata(&kept[0]).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // The local file of the same path is untouched (SEC-R9).
    assert_eq!(snapshot(&fx.local), before);
}

#[test]
fn remote_file_recovery_name_of_a_dotdot_path_stays_inside() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("rec");
    let e = crate::recovery::Entry {
        path: Some(PathBuf::from("/../../x")),
        text: vr_core::ropey::Rope::from_str("t"),
        root: Some("../..".into()),
        place: Some(crate::recovery::place_prefix("../../evil/host", &[7; 16])),
    };
    let written = crate::recovery::write_entries(&[e], &dir, crate::recovery::NAME_BUDGET);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].parent(), Some(dir.as_path()));
    let name = written[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(!name.contains('/') && name.contains("ssh-"), "{name}");
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    // Two hosts never share a prefix, the same one always does.
    assert_ne!(
        crate::recovery::place_prefix("h", &[1; 16]),
        crate::recovery::place_prefix("h", &[2; 16])
    );
    assert_eq!(
        crate::recovery::place_prefix("h", &[1; 16]),
        crate::recovery::place_prefix("h", &[1; 16])
    );
}

// ---- explorer operations off the UI thread (D93) -----------------------------------------------

#[test]
fn remote_file_explorer_operations_never_wait_on_a_hung_link() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    crate::commands::explorer::ensure_loaded(&mut app);
    fx.handle.cut();
    let asked = Instant::now();
    crate::commands::explorer::answer_new(
        &mut app,
        DialogWidget::Prompt(crate::ui::dialog::PromptDialog::new("New", "name", "")),
        fx.local.clone(),
        true,
        "made",
    );
    assert!(
        asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT,
        "the UI waited {:?}",
        asked.elapsed()
    );
    let asked = Instant::now();
    crate::commands::explorer::answer_trash(&mut app, &[fx.local.join("a.txt")]);
    assert!(asked.elapsed() < crate::git_tests::REMOTE_NO_WAIT);
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(fx.remote.join("made").is_dir());
    assert!(!fx.remote.join("a.txt").exists());
    assert!(!fx.local.join("made").exists());
}

// ---- fix round 1: late answers, per-file order, tab identity ----------------------------------

fn index_of(app: &App, p: &Path) -> usize {
    app.docs
        .iter()
        .position(|d| d.path.as_deref() == Some(p))
        .expect("a tab on the path")
}

/// An untitled tab holding `s`, made active: a new untitled document of the window's server
/// place (a server document; a LOCAL untitled buffer is never saved to a server).
fn untitled(app: &mut App, s: &str) {
    let i = crate::commands::file::new_untitled(app).expect("an untitled tab");
    assert_eq!(app.views[i].place, server(app));
    app.docs[i].buffer.insert_text(s);
}

/// Waits (without applying anything) until `n` workers answered.
fn answered(app: &mut App, n: usize) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while crate::place_jobs::answered(app) < n {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn remote_file_late_close_save_keeps_a_tab_typed_into_meanwhile() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "file.close");
    answer(&mut app, Outcome::Chosen(0));
    assert_eq!(app.docs.len(), 1, "the save is still on its way");
    append(&mut app, "c\n");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\n");
    assert_eq!(
        app.docs.len(),
        1,
        "closed with unsaved text: {}",
        notices(&app)
    );
    assert_eq!(text(&app), "a\nb\nc\n");
    assert!(app.active_doc().unwrap().is_modified());
    assert!(notices(&app).contains("typed while"), "{}", notices(&app));
}

#[test]
fn remote_file_late_save_as_keeps_another_tab_on_the_target_typed_into_meanwhile() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n"), ("x.txt", b"x\n")]);
    let x = fx.local.join("x.txt");
    open(&mut app, &x);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("x.txt".into()));
    assert_eq!(confirm(&app).0, "Replace File");
    fx.handle.cut();
    answer(&mut app, Outcome::Chosen(0));
    // The x.txt tab, unmodified when the save was asked, is typed into while it runs.
    let xi = index_of(&app, &x);
    app.set_active(xi);
    append(&mut app, "mine\n");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(fs::read(fx.remote.join("x.txt")).unwrap(), b"a\nb\n");
    // One tab per path: the saved tab holds x.txt, the edited one moves to a new name.
    let on_x: Vec<_> = app
        .docs
        .iter()
        .filter(|d| d.path.as_deref() == Some(x.as_path()))
        .collect();
    assert_eq!(on_x.len(), 1, "{}", notices(&app));
    assert!(!on_x[0].is_modified());
    let conflict = fx.local.join("x (conflict).txt");
    let ci = index_of(&app, &conflict);
    let edited = &app.docs[ci];
    assert_eq!(edited.buffer.text().to_string(), "x\nmine\n");
    assert!(edited.is_modified());
    assert!(
        notices(&app).contains("edited while the save ran"),
        "{}",
        notices(&app)
    );
    assert!(
        notices(&app).contains("x (conflict).txt"),
        "{}",
        notices(&app)
    );
    assert!(
        !notices(&app).contains("file watching"),
        "{}",
        notices(&app)
    );
    // Saving it writes the new file only; x.txt keeps the Save As bytes.
    app.set_active(ci);
    run(&mut app, "file.save");
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(
        fs::read(fx.remote.join("x (conflict).txt")).unwrap(),
        b"x\nmine\n"
    );
    assert_eq!(fs::read(fx.remote.join("x.txt")).unwrap(), b"a\nb\n");
    assert!(!app.docs[ci].is_modified());
}

/// A free name for the kept tab: a tab already on "x (conflict).txt" is never joined.
#[test]
fn remote_file_late_save_as_kept_tab_takes_a_free_conflict_name() {
    let (mut app, fx) = window(
        &[],
        &[
            ("a.txt", b"a\n"),
            ("x.txt", b"x\n"),
            ("x (conflict).txt", b"old\n"),
        ],
    );
    let x = fx.local.join("x.txt");
    open(&mut app, &fx.local.join("x (conflict).txt"));
    open(&mut app, &x);
    open(&mut app, &fx.local.join("a.txt"));
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("x.txt".into()));
    fx.handle.cut();
    answer(&mut app, Outcome::Chosen(0));
    let xi = index_of(&app, &x);
    app.set_active(xi);
    append(&mut app, "mine\n");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    let ci = index_of(&app, &fx.local.join("x (conflict 2).txt"));
    assert_eq!(app.docs[ci].buffer.text().to_string(), "x\nmine\n");
    for p in app.docs.iter().filter_map(|d| d.path.as_ref()) {
        let n = app
            .docs
            .iter()
            .filter(|d| d.path.as_ref() == Some(p))
            .count();
        assert_eq!(n, 1, "two tabs on {}", p.display());
    }
}

#[test]
fn remote_file_late_delete_keeps_a_tab_typed_into_meanwhile() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    crate::commands::explorer::ensure_loaded(&mut app);
    fx.handle.cut();
    crate::commands::explorer::answer_trash(&mut app, &[fx.local.join("a.txt")]);
    append(&mut app, "typed\n");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(!fx.remote.join("a.txt").exists());
    assert_eq!(app.docs.len(), 1, "{}", notices(&app));
    assert_eq!(text(&app), "a\ntyped\n");
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        DiskState::DeletedOnDisk
    );
    assert!(
        notices(&app).contains("edited while the delete ran"),
        "{}",
        notices(&app)
    );
}

/// A background read of the new server version answers, but before its answer is applied the
/// tab is typed into and saved: the save waits for that answer, the read is not taken (typed
/// into), so the save asks instead of writing over the version nobody saw (SEC-R14, AC-R8).
#[test]
fn remote_file_save_waits_for_a_read_on_the_same_file_and_asks() {
    let (mut app, fx) = window(&[], &[("a.txt", b"one\n")]);
    let a = fx.local.join("a.txt");
    open(&mut app, &a);
    fx.handle.cut();
    fs::write(fx.remote.join("a.txt"), "two\n").unwrap();
    let place = server(&app);
    crate::place_jobs::recheck_at(&mut app, place, &a, false);
    assert_eq!(crate::place_jobs::pending(&app), 1);
    append(&mut app, "mine\n");
    fx.handle.heal();
    // The read of "two\n" is done (RemoteFs now expects it); its answer is not applied yet.
    assert!(answered(&mut app, 1));
    run(&mut app, "file.save");
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"two\n");
    assert!(
        settle(&mut app, 10, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"two\n");
    // The read was not taken: first the question about the change, then the save asks.
    assert!(matches!(
        &app.dialog.as_ref().unwrap().action,
        DialogAction::RemoteChange { on_save: false, .. }
    ));
    answer(&mut app, Outcome::Chosen(1));
    assert!(
        settle(&mut app, 10, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    assert!(matches!(
        &app.dialog.as_ref().unwrap().action,
        DialogAction::RemoteChange { on_save: true, .. }
    ));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"two\n");
    assert_eq!(text(&app), "one\nmine\n");
    // A later check finds the file "in sync" with the read nobody took: the mark stays, and a
    // save still asks.
    answer(&mut app, Outcome::Chosen(2));
    crate::place_jobs::recheck_at(&mut app, place, &a, true);
    assert!(settle(&mut app, 5, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        DiskState::ChangedOnDisk
    );
    run(&mut app, "file.save");
    assert!(settle(&mut app, 5, |a| a.dialog.is_some()));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"two\n");
}

#[test]
fn remote_file_two_saves_of_one_file_run_in_order_without_a_false_conflict() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "file.save");
    append(&mut app, "c\n");
    run(&mut app, "file.save");
    assert_eq!(crate::place_jobs::pending(&app), 2);
    assert!(notices(&app).contains("waits for the earlier server call"));
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(app.dialog.is_none(), "a false conflict: {}", notices(&app));
    // The waiting and queued lines went with their jobs.
    assert!(
        !notices(&app).contains("waits for the earlier server call"),
        "{}",
        notices(&app)
    );
    assert!(
        !notices(&app).contains("waiting for the server"),
        "{}",
        notices(&app)
    );
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\nc\n");
    assert!(!app.active_doc().unwrap().is_modified());
}

/// A late answer for a closed untitled tab never lands on the new untitled tab at its index.
#[test]
fn remote_file_late_save_as_never_lands_on_another_tab_at_the_same_index() {
    let (mut app, fx) = window(&[], &[]);
    untitled(&mut app, "A");
    fx.handle.cut();
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("x.txt".into()));
    assert!(app.dialog.is_none());
    // Closed (Discard) and a new untitled tab at the same index, same revision.
    run(&mut app, "file.close");
    answer(&mut app, Outcome::Chosen(1));
    assert!(app.docs.is_empty());
    untitled(&mut app, "B");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    let b = app.active_doc().unwrap();
    assert_eq!(b.path, None, "{}", notices(&app));
    assert!(b.is_modified());
    assert!(!fx.remote.join("x.txt").exists());
}

#[test]
fn remote_file_server_change_under_a_modified_tab_asks_the_remote_question() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    fs::write(fx.remote.join("a.txt"), "two\n").unwrap();
    assert!(
        settle(&mut app, 10, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    let (title, message, buttons, _) = confirm(&app);
    assert_eq!(title, "File Changed on Disk");
    assert!(!message.contains("not a local"), "{message}");
    assert_eq!(buttons, ["Reload", "Keep mine"]);
    assert!(matches!(
        &app.dialog.as_ref().unwrap().action,
        DialogAction::RemoteChange {
            on_save: false,
            seen: Some(_),
            ..
        }
    ));
    assert_eq!(text(&app), "one\nmine\n");
}

// ---- FR-17: explorer jobs wait for the file jobs on their paths --------------------------------

/// ctrl+s on a slow link, then delete in the explorer: the delete waits for the save, so the
/// late save never recreates the deleted file.
#[test]
fn remote_file_save_then_delete_on_a_slow_link_keeps_the_delete() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let a = fx.local.join("a.txt");
    open(&mut app, &a);
    crate::commands::explorer::ensure_loaded(&mut app);
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "file.save");
    crate::commands::explorer::answer_trash(&mut app, std::slice::from_ref(&a));
    assert_eq!(crate::place_jobs::pending(&app), 2);
    assert!(
        notices(&app).contains("waits for the earlier server call"),
        "{}",
        notices(&app)
    );
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!fx.remote.join("a.txt").exists(), "{}", notices(&app));
    assert!(app.docs.is_empty(), "{}", notices(&app));
}

/// A delete of the folder holding the saved file waits for the save too.
#[test]
fn remote_file_save_then_folder_delete_on_a_slow_link_keeps_the_delete() {
    let (mut app, fx) = window(&[], &[("d/a.txt", b"a\n")]);
    let d = fx.local.join("d");
    open(&mut app, &d.join("a.txt"));
    crate::commands::explorer::ensure_loaded(&mut app);
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "file.save");
    crate::commands::explorer::answer_trash(&mut app, std::slice::from_ref(&d));
    assert_eq!(crate::place_jobs::pending(&app), 2);
    assert!(
        notices(&app).contains("waits for the earlier server call"),
        "{}",
        notices(&app)
    );
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!fx.remote.join("d").exists(), "{}", notices(&app));
    assert!(app.docs.is_empty(), "{}", notices(&app));
}

/// ctrl+s on a slow link, then rename: only the new name is left, with the saved text.
#[test]
fn remote_file_save_then_rename_on_a_slow_link_leaves_only_the_new_name() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let a = fx.local.join("a.txt");
    let b = fx.local.join("b.txt");
    open(&mut app, &a);
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "file.save");
    let r = crate::commands::explorer::rename_in(&mut app, &fx.local.clone(), &a, "b.txt");
    assert_eq!(r, Ok(None), "nothing renamed yet");
    assert_eq!(crate::place_jobs::pending(&app), 2);
    assert!(
        notices(&app).contains("waits for the earlier server call"),
        "{}",
        notices(&app)
    );
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!fx.remote.join("a.txt").exists(), "{}", notices(&app));
    assert_eq!(fs::read(fx.remote.join("b.txt")).unwrap(), b"a\nb\n");
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.docs[0].path.as_deref(), Some(b.as_path()));
    assert!(!app.docs[0].is_modified());
}

/// Rename on a slow link, then ctrl+s: the save waits and goes to the new name, never back
/// to the old one.
#[test]
fn remote_file_rename_then_save_on_a_slow_link_saves_the_new_name() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let a = fx.local.join("a.txt");
    let b = fx.local.join("b.txt");
    open(&mut app, &a);
    append(&mut app, "b\n");
    fx.handle.cut();
    let r = crate::commands::explorer::rename_in(&mut app, &fx.local.clone(), &a, "b.txt");
    assert_eq!(r, Ok(None));
    run(&mut app, "file.save");
    assert_eq!(crate::place_jobs::pending(&app), 2);
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!fx.remote.join("a.txt").exists(), "{}", notices(&app));
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.docs[0].path.as_deref(), Some(b.as_path()));
    // The rename carried a.txt's server version to b.txt, so the save is no conflict.
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(fs::read(fx.remote.join("b.txt")).unwrap(), b"a\nb\n");
    assert!(!app.docs[0].is_modified());
}

/// Rename, then the server's file changes, then ctrl+s: the carried version no longer matches,
/// so the save asks and writes nothing until the answer (SEC-R14).
#[test]
fn remote_file_rename_then_a_server_change_then_save_asks() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let a = fx.local.join("a.txt");
    let b = fx.local.join("b.txt");
    open(&mut app, &a);
    append(&mut app, "b\n");
    let r = crate::commands::explorer::rename_in(&mut app, &fx.local.clone(), &a, "b.txt");
    // On a loaded machine the rename outlasts the UI wait and answers `Ok(None)`; the outcome
    // is the same once its job is applied.
    assert!(
        r == Ok(Some(b.clone())) || r == Ok(None),
        "{r:?} {}",
        notices(&app)
    );
    assert!(settle(&mut app, 20, |a| crate::place_jobs::pending(a) == 0));
    assert!(fx.remote.join("b.txt").exists() && !fx.remote.join("a.txt").exists());
    assert_eq!(app.docs[0].path.as_deref(), Some(b.as_path()));
    fs::write(fx.remote.join("b.txt"), "theirs\n").unwrap();
    run(&mut app, "file.save");
    assert!(
        settle(&mut app, 10, |a| a.dialog.is_some()),
        "{}",
        notices(&app)
    );
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::RemoteChange { on_save: true, .. })
        ),
        "{}",
        notices(&app)
    );
    assert_eq!(fs::read(fx.remote.join("b.txt")).unwrap(), b"theirs\n");
}

/// Move and copy wait for a save of the moved or copied file: the moved file and the copy hold
/// the saved text.
#[test]
fn remote_file_save_then_move_or_copy_on_a_slow_link_carries_the_saved_text() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n"), ("c.txt", b"c\n"), ("d/k", b"")]);
    let a = fx.local.join("a.txt");
    let c = fx.local.join("c.txt");
    let d = fx.local.join("d");
    crate::commands::explorer::ensure_loaded(&mut app);
    assert!(settle(&mut app, 5, |a| a
        .explorer
        .rows
        .iter()
        .any(|r| r.path == fx.local.join("d"))));
    open(&mut app, &a);
    append(&mut app, "b\n");
    open(&mut app, &c);
    append(&mut app, "d\n");
    fx.handle.cut();
    let ci = index_of(&app, &c);
    app.set_active(ci);
    run(&mut app, "file.save");
    let ai = index_of(&app, &a);
    app.set_active(ai);
    run(&mut app, "file.save");
    crate::commands::explorer::answer_move(
        &mut app,
        DialogWidget::Prompt(crate::ui::dialog::PromptDialog::new("Move", "to", "")),
        vec![a.clone()],
        "d",
    );
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == d)
        .expect("d shown");
    // Copied on the server's place, as the copy command records it.
    app.explorer.copied = vec![c.clone()];
    app.explorer.copied_place = Some(app.explorer.cursor_place());
    app.explorer.cut = false;
    run(&mut app, "explorer.paste");
    assert_eq!(crate::place_jobs::pending(&app), 4, "{}", notices(&app));
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!fx.remote.join("a.txt").exists(), "{}", notices(&app));
    assert_eq!(fs::read(fx.remote.join("d/a.txt")).unwrap(), b"a\nb\n");
    assert_eq!(fs::read(fx.remote.join("d/c.txt")).unwrap(), b"c\nd\n");
    assert_eq!(fs::read(fx.remote.join("c.txt")).unwrap(), b"c\nd\n");
    assert!(
        app.docs.iter().all(|d| !d.is_modified()),
        "{}",
        notices(&app)
    );
}

#[test]
fn remote_file_late_open_never_lands_in_the_next_workspace() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let other = tempfile::tempdir().unwrap();
    fx.handle.cut();
    open(&mut app, &fx.local.join("a.txt"));
    assert_eq!(crate::place_jobs::pending(&app), 1);
    app.open_workspace_closing_sessions(crate::workspace::Workspace::single(
        other.path().canonicalize().unwrap(),
    ));
    assert_eq!(crate::place_jobs::pending(&app), 0);
    fx.handle.heal();
    settle(&mut app, 1, |_| false);
    assert!(app.docs.is_empty());
}

/// A workspace switch drops the waiting line of the job it drops, not only the job.
#[test]
fn remote_file_workspace_switch_drops_the_waiting_notice() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    let other = tempfile::tempdir().unwrap();
    fx.handle.cut();
    open(&mut app, &fx.local.join("a.txt"));
    assert_eq!(crate::place_jobs::pending(&app), 1);
    assert!(
        notices(&app).contains("waiting for the server"),
        "{}",
        notices(&app)
    );
    app.open_workspace_closing_sessions(crate::workspace::Workspace::single(
        other.path().canonicalize().unwrap(),
    ));
    assert_eq!(crate::place_jobs::pending(&app), 0);
    assert!(
        !notices(&app).contains("waiting for the server"),
        "{}",
        notices(&app)
    );
}

/// A job whose worker ends without an answer leaves with its waiting line, and the stop is
/// shown as an error that names the job.
#[test]
fn remote_file_a_worker_that_ends_drops_the_waiting_notice() {
    let (mut app, _fx) = window(&[], &[]);
    let place = server(&app);
    let work = || {
        std::thread::sleep(crate::place_jobs::JOB_WAIT + Duration::from_millis(300));
        if true {
            panic!("worker ended on purpose");
        }
    };
    crate::place_jobs::run_paths(
        &mut app,
        place,
        Vec::new(),
        "Probe".into(),
        work,
        |_, _, _| (),
    );
    assert_eq!(crate::place_jobs::pending(&app), 1);
    assert!(
        notices(&app).contains("waiting for the server"),
        "{}",
        notices(&app)
    );
    assert!(
        settle(&mut app, 20, |a| crate::place_jobs::pending(a) == 0),
        "{}",
        notices(&app)
    );
    assert!(
        !notices(&app).contains("waiting for the server"),
        "{}",
        notices(&app)
    );
    assert!(
        app.notices
            .iter()
            .any(|n| n.level == crate::app::NoticeLevel::Error && n.text.contains("Probe")),
        "{}",
        notices(&app)
    );
}

/// An untitled tab saved under a new name never touches what is known of a real file named as
/// the old shadow (`.vr-untitled`): that file's next save is not a false conflict.
#[test]
fn remote_file_untitled_save_as_leaves_other_files_versions_alone() {
    let (mut app, fx) = window(&[], &[(".vr-untitled", b"real\n")]);
    let real = fx.local.join(".vr-untitled");
    open(&mut app, &real);
    untitled(&mut app, "new\n");
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("n.txt".into()));
    assert_eq!(fs::read(fx.remote.join("n.txt")).unwrap(), b"new\n");
    let ri = index_of(&app, &real);
    app.set_active(ri);
    append(&mut app, "more\n");
    run(&mut app, "file.save");
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(
        fs::read(fx.remote.join(".vr-untitled")).unwrap(),
        b"real\nmore\n"
    );
}

/// Quit's Save All with a server save still on its way: the window stays open and modified
/// until the link heals, then the save lands and the window quits on its own (USER-13).
#[test]
fn remote_file_quit_save_all_with_a_slow_save_quits_once_it_lands() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    run(&mut app, "app.quit");
    // The place's `SSH: devbox` server shell runs: one question covers it and the unsaved
    // file (D199), so Save All answers it.
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::Quit)
    ));
    answer(&mut app, Outcome::Chosen(0));
    assert!(!app.quit);
    assert!(app.active_doc().unwrap().is_modified());
    fx.handle.heal();
    assert!(
        settle(&mut app, 10, |a| a.quit),
        "no quit after the save landed: {}",
        notices(&app)
    );
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\n");
    assert!(!app.active_doc().unwrap().is_modified());
}

/// Quit's Save All on a live link: the server save answers and the window quits after it.
#[test]
fn remote_file_quit_save_all_quits_after_the_server_save() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    run(&mut app, "app.quit");
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::Quit)
    ));
    answer(&mut app, Outcome::Chosen(0));
    assert!(
        settle(&mut app, 10, |a| a.quit),
        "no quit after Save All: {}",
        notices(&app)
    );
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\n");
}

/// Quit's Save All whose server save fails: the window stays open with the file modified and
/// says why; it never quits on its own later.
#[test]
fn remote_file_quit_save_all_with_a_failed_server_save_stays_open() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fs::remove_file(fx.remote.join("a.txt")).unwrap();
    fs::create_dir(fx.remote.join("a.txt")).unwrap();
    run(&mut app, "app.quit");
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::Quit)
    ));
    answer(&mut app, Outcome::Chosen(0));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    settle(&mut app, 1, |_| false);
    assert!(!app.quit, "{}", notices(&app));
    assert!(app.active_doc().unwrap().is_modified());
    assert!(!notices(&app).is_empty(), "no notice of the failed save");
}

/// After a failed server save under Quit's Save All the window says why and keeps staying open
/// through further passes.
#[test]
fn remote_file_quit_save_all_failed_save_says_why_and_never_quits_later() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fs::remove_file(fx.remote.join("a.txt")).unwrap();
    fs::create_dir(fx.remote.join("a.txt")).unwrap();
    run(&mut app, "app.quit");
    answer(&mut app, Outcome::Chosen(0));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    for _ in 0..3 {
        settle(&mut app, 1, |a| a.quit);
        assert!(!app.quit, "{}", notices(&app));
    }
    assert!(app.active_doc().unwrap().is_modified());
    assert!(!notices(&app).is_empty(), "no notice of the failed save");
}

#[test]
fn remote_file_link_prompt_in_vietnamese_at_80x24() {
    use ratatui::{Terminal, backend::TestBackend};
    // 31 characters: the length of the host name the snapshot was blessed with.
    let (mut app, fx) = window_on_host(&[], &[], Some("host-of-thirty-one-characters-x"));
    app.settings.language = crate::i18n::Lang::Vi;
    let outside = fx.remote.parent().unwrap().join("outside.txt");
    fs::write(&outside, "secret\n").unwrap();
    std::os::unix::fs::symlink("../outside.txt", fx.remote.join("k")).unwrap();
    open(&mut app, &fx.local.join("k"));
    assert!(app.dialog.is_some(), "{}", notices(&app));
    // The "waiting for the server" line shows while the open's job is still listed.
    assert!(
        settle(&mut app, 20, |a| crate::place_jobs::pending(a) == 0),
        "{}",
        notices(&app)
    );
    // The welcome behind the dialog is LOCAL's: its machine readings are fixed to dashes so
    // the frame never holds this machine's live RAM or disk use.
    app.monitor = crate::monitor::Monitor::fixed(crate::monitor::Reading::default(), &[], &[]);
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let screen = format!("{}", t.backend()).replace(info(&app).host.as_str(), "<host>");
    let mut lines: Vec<String> = screen.lines().map(str::to_string).collect();
    // Row 1 names the workspace folder under the temp folder; the temp path's length depends
    // on the machine and may run past the 80 columns, so the row is checked to begin with the
    // path's visible part and then replaced by a fixed text.
    let shown_path = fx.local.to_str().unwrap();
    let visible: String = shown_path.chars().take(40).collect();
    assert!(
        lines[0].starts_with(&format!("\" {visible}")),
        "{}",
        lines[0]
    );
    lines[0] = format!("\" <tmp>/ws{}\"", " ".repeat(61));
    // The terminal body below the tab bar is this machine's shell output (a login hint, a
    // prompt): blank it so the frame holds only what the app draws.
    let bar = lines.iter().position(|l| l.contains(" >_ ")).unwrap();
    let status = lines.iter().rposition(|l| l.contains("SSH: ")).unwrap();
    for l in &mut lines[bar + 1..status] {
        *l = format!("\"{}\"", " ".repeat(80));
    }
    let screen = lines.join("\n");
    assert!(screen.contains("Liên kết ra ngoài"), "{screen}");
    assert!(screen.contains("Hủy") || screen.contains("Huỷ"), "{screen}");
    insta::assert_snapshot!("remote_file_link_prompt_vi_80x24", screen);
}

#[test]
fn remote_file_local_replace_answers_return_before_any_local_call() {
    // The local Replace / Keep mine answers are never reached for a server path (SEC-R8);
    // called directly in a remote window they refuse before a local stat or write.
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"one\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    let seen =
        vr_core::DiskVersion::of_local(&crate::workspace::test_local(fx.local.join("a.txt")))
            .unwrap();
    let before = snapshot(&fx.local);
    let doc = crate::commands::dialog::DocRef::of(&app, 0);
    crate::commands::file::answer_replace(&mut app, &doc, fx.local.join("a.txt"), Some(&seen));
    crate::commands::file::answer_external_change(&mut app, &doc, Some(&seen), true, 0);
    assert_eq!(snapshot(&fx.local), before, "the decoy was touched");
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "one\n"
    );
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert!(text(&app).contains("mine"));
}

// ---- places (plan ssh-ws S4: AC-S2, SEC-S1, SEC-S2) -------------------------------------------

/// A LOCAL tab on this disk's file `p` (here the decoy), as a window with a LOCAL and an SSH
/// place holds it, made active.
fn local_tab(app: &mut App, p: &Path) -> usize {
    let doc = vr_core::Document::open_local(&crate::workspace::test_local(p), u64::MAX).unwrap();
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        place: vr_core::place::PlaceId::LOCAL,
        ..Default::default()
    });
    let i = app.docs.len() - 1;
    app.set_active(i);
    i
}

/// Row `y` of `buf` as text.
fn row(buf: &ratatui::buffer::Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect()
}

/// Save All on quit saves every modified tab even when a server tab before it is still being
/// written: a LOCAL tab after a server tab is never left unsaved (no data loss).
#[test]
fn save_all_on_quit_saves_a_local_tab_after_a_pending_server_save() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"server\n")]);
    let path = fx.local.join("a.txt");
    let server = server(&app);
    let opened = crate::place_jobs::open_at(&mut app, server, path.clone(), false);
    assert!(!matches!(opened, Some(Err(_))), "{}", notices(&app));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    let s = app.active;
    append(&mut app, "srv\n");
    let l = local_tab(&mut app, &path);
    assert!(s < l, "the server tab comes first");
    append(&mut app, "loc\n");
    // The server's write hangs until healed: its save stays pending.
    fx.handle.cut();
    run(&mut app, "app.quit");
    // The place's `SSH: devbox` server shell runs: one question covers it and the unsaved files.
    answer(&mut app, Outcome::Chosen(0));
    assert_eq!(fs::read_to_string(&path).unwrap(), "decoy\nloc\n");
    assert!(!app.quit, "the server save is still on its way");
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "server\nsrv\n",
        "{}",
        notices(&app)
    );
    assert!(app.docs.iter().all(|d| !d.is_modified()));
}

/// AC-S2 / SEC-S2: a local file and a server file of the same path are two tabs; Open File
/// finds the tab of the typed path's place; Save All with the focus on the local tab and each
/// Save write each to its own place; a server Save As onto a name a modified local tab holds
/// is not refused or closed by that tab.
#[test]
fn same_path_two_places_two_tabs_saves_each_place() {
    let (mut app, fx) = window(
        &[("a.txt", b"decoy\n"), ("b.txt", b"decoy b\n")],
        &[("a.txt", b"server\n")],
    );
    let path = fx.local.join("a.txt");
    let server = server(&app);
    assert!(!server.is_local());
    let l = local_tab(&mut app, &path);
    // The server's file of the same path is another file: it opens in a tab of its own.
    let opened = crate::place_jobs::open_at(&mut app, server, path.clone(), false);
    assert!(!matches!(opened, Some(Err(_))), "{}", notices(&app));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(app.docs.len(), 2, "{}", notices(&app));
    let s = app.active;
    assert_ne!(s, l);
    assert_eq!(app.views[s].place, server);
    assert_eq!(app.views[l].place, vr_core::place::PlaceId::LOCAL);
    assert_eq!(text(&app), "server\n");
    // Open File with the server tab active: the server tab, never the local one.
    open(&mut app, &path);
    assert_eq!((app.active, app.docs.len()), (s, 2), "{}", notices(&app));
    let action = |app: &App| app.dialog.as_ref().map(|d| format!("{:?}", d.action));
    assert_eq!(action(&app), None, "{}", notices(&app));

    // Save All on quit, focus on the local tab: each buffer goes to its own place.
    app.set_active(s);
    append(&mut app, "srv\n");
    app.set_active(l);
    append(&mut app, "loc\n");
    run(&mut app, "app.quit");
    // The place's `SSH: devbox` server shell runs: one question covers it and the unsaved files.
    assert_eq!(action(&app).as_deref(), Some("Quit"), "{}", notices(&app));
    answer(&mut app, Outcome::Chosen(0));
    // A server write slower than the job wait answers later (the window then stays open).
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "decoy\nloc\n",
        "{} dialog={:?}",
        notices(&app),
        app.dialog.as_ref().map(|d| &d.action)
    );
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "server\nsrv\n",
        "{}",
        notices(&app)
    );
    assert!(app.docs.iter().all(|d| !d.is_modified()));
    app.quit = false;

    // Plain saves, each with the other tab's place focused last.
    app.set_active(s);
    append(&mut app, "s2\n");
    app.set_active(l);
    append(&mut app, "l2\n");
    run(&mut app, "file.save");
    app.set_active(s);
    run(&mut app, "file.save");
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(fs::read_to_string(&path).unwrap(), "decoy\nloc\nl2\n");
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "server\nsrv\ns2\n"
    );

    // A modified local tab on `b.txt` is another place's file: the server tab's Save As to
    // `b.txt` writes the server file and leaves the local tab (and the decoy) alone.
    let lb = local_tab(&mut app, &fx.local.join("b.txt"));
    append(&mut app, "local b\n");
    app.set_active(s);
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("b.txt".into()));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(
        fs::read_to_string(fx.remote.join("b.txt")).unwrap(),
        "server\nsrv\ns2\n"
    );
    let lb_doc = &app.docs[lb];
    assert_eq!(
        lb_doc.path.as_deref(),
        Some(fx.local.join("b.txt").as_path())
    );
    assert!(lb_doc.is_modified());
    assert_eq!(
        fs::read_to_string(fx.local.join("b.txt")).unwrap(),
        "decoy b\n"
    );
    assert_eq!(app.docs.len(), 3);
}

/// "New file" on the server place is a server document: its Save As writes the server, and a
/// LOCAL untitled buffer's bytes are refused by the server place's file system (S1).
#[test]
fn remote_file_new_untitled_on_the_server_is_a_server_document() {
    let (mut app, fx) = window(&[], &[]);
    let before = snapshot(&fx.local);
    let server = server(&app);
    let i = crate::commands::file::new_untitled(&mut app).unwrap();
    assert_eq!(app.views[i].place, server);
    assert_eq!(app.docs[i].backing(), Backing::External);
    assert_eq!(app.docs[i].path, None);
    append(&mut app, "n\n");
    run(&mut app, "file.save_as");
    answer(&mut app, Outcome::Submitted("n.txt".into()));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(fs::read(fx.remote.join("n.txt")).unwrap(), b"n\n");
    assert!(!app.docs[i].is_modified(), "{}", notices(&app));
    assert_eq!(snapshot(&fx.local), before);

    let fs = app.places.fs(server).unwrap();
    let mut local = vr_core::Document::untitled();
    local.buffer.insert_text("local\n");
    let to = vr_core::place::At::new(server, fx.local.join("m.txt"));
    let refused = fs.save_doc(&mut local, vr_fs::PlaceSave::As(&to));
    assert!(
        matches!(&refused, Err(vr_core::DocError::Io(e)) if e.kind() == std::io::ErrorKind::Unsupported),
        "{refused:?}"
    );
    assert!(!fx.remote.join("m.txt").exists());
    assert_eq!(local.path, None);
    assert_eq!(snapshot(&fx.local), before);
}

/// The tab bar and the status flags take each tab's own place: a server file tab always names
/// its place (A8), alone or beside a local tab, and a local tab's changed-on-disk flag is the
/// disk's, not the server's.
#[test]
fn remote_file_tab_label_and_disk_flag_follow_the_tabs_place() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"server\n")]);
    let theme = crate::theme::Theme::default();
    let area = ratatui::layout::Rect::new(0, 0, 60, 1);
    open(&mut app, &fx.local.join("a.txt"));
    assert!(settle(&mut app, 10, |a| a.docs.len() == 1));
    let mut buf = ratatui::buffer::Buffer::empty(area);
    crate::ui::tabs::render(&mut buf, area, &app, &theme);
    let one = row(&buf, 0);
    let target = app.places.ssh(server(&app)).unwrap().target.clone();
    assert!(one.starts_with(&format!(" {target}: a.txt ")), "{one:?}");
    let l = local_tab(&mut app, &fx.local.join("a.txt"));
    let mut buf = ratatui::buffer::Buffer::empty(area);
    crate::ui::tabs::render(&mut buf, area, &app, &theme);
    let two = row(&buf, 0);
    assert!(two.starts_with(&format!(" {target}: a.txt ")), "{two:?}");
    assert_eq!(two.matches("a.txt").count(), 2, "{two:?}");
    assert!(
        !two.contains(&format!("{target}: a.txt  {target}")),
        "{two:?}"
    );

    app.docs[l].set_disk_state(DiskState::ChangedOnDisk);
    app.set_active(l);
    let bar = ratatui::layout::Rect::new(0, 0, 200, 1);
    let mut buf = ratatui::buffer::Buffer::empty(bar);
    crate::ui::status_bar::render(&mut buf, bar, &app, &theme);
    let status = row(&buf, 0);
    assert!(status.contains(app.t("status.changed")), "{status:?}");
    assert!(!status.contains(app.t("rlife.flag_changed")), "{status:?}");
}

/// A8 / AC-7: a file tab of a saved connection's place is tagged with the saved name (never the
/// typed target or anything the server sent), cut to 16 cells with the `:`.
#[test]
fn remote_file_tab_of_a_saved_connection_carries_its_name() {
    use crate::ssh_conn::model::{AuthKind, ConnId, SavedConnection};
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"server\n")]);
    let theme = crate::theme::Theme::default();
    let area = ratatui::layout::Rect::new(0, 0, 60, 1);
    open(&mut app, &fx.local.join("a.txt"));
    assert!(settle(&mut app, 10, |a| a.docs.len() == 1));
    let id = ConnId([4; 16]);
    let entry = |name: &str| SavedConnection {
        id,
        name: name.into(),
        host: "devbox".into(),
        port: 22,
        user: Some("bob".into()),
        auth: AuthKind::Default,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    };
    app.ssh.registry.set_entries(vec![entry("web-prod")]);
    let place = server(&app);
    app.places.ssh_mut(place).unwrap().conn = Some(id);
    let drawn = |app: &App| {
        let mut buf = ratatui::buffer::Buffer::empty(area);
        crate::ui::tabs::render(&mut buf, area, app, &theme);
        row(&buf, 0)
    };
    let one = drawn(&app);
    assert!(one.starts_with(" web-prod: a.txt "), "{one:?}");
    app.ssh
        .registry
        .set_entries(vec![entry("customer-portal-eu-west")]);
    let long = drawn(&app);
    assert!(long.starts_with(" customer-porta…: a.txt "), "{long:?}");
}

// ---- quick pass 1 (review_S4 minors) ------------------------------------------------------------

/// Place jobs are keyed by `At`: a server save held on `a.txt` (cut link) never queues a LOCAL
/// job on the same path; the LOCAL open runs at once and its save writes this disk while the
/// server's save still waits, which then lands on the server only.
#[test]
fn remote_file_server_job_never_delays_a_local_job_on_the_same_path() {
    let (mut app, fx) = window(&[("a.txt", b"decoy\n")], &[("a.txt", b"server\n")]);
    let path = fx.local.join("a.txt");
    open(&mut app, &path);
    assert!(settle(&mut app, 10, |a| a.docs.len() == 1));
    let s = app.active;
    append(&mut app, "srv\n");
    fx.handle.cut();
    run(&mut app, "file.save");
    assert_eq!(crate::place_jobs::pending(&app), 1, "{}", notices(&app));

    let local = vr_core::place::PlaceId::LOCAL;
    let opened = crate::place_jobs::open_at(&mut app, local, path.clone(), false);
    assert!(
        matches!(opened, Some(Ok(()))),
        "{opened:?} {}",
        notices(&app)
    );
    assert_eq!(app.docs.len(), 2, "{}", notices(&app));
    let l = app.active;
    assert_ne!(l, s);
    assert_eq!(app.views[l].place, local);
    assert_eq!(text(&app), "decoy\n");
    append(&mut app, "loc\n");
    run(&mut app, "file.save");
    assert_eq!(fs::read_to_string(&path).unwrap(), "decoy\nloc\n");
    assert_eq!(crate::place_jobs::pending(&app), 1);

    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "server\nsrv\n",
        "{}",
        notices(&app)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "decoy\nloc\n");
}

/// The notice of a reconnect names every changed file: a deleted picture adds none of its own.
#[test]
fn remote_file_deleted_pictures_are_named_by_the_one_notice_of_a_reconnect() {
    let mut two = crate::explorer_tests::two_places("bob@devbox", "devbox");
    let names = ["a.png", "b.png"];
    let app = &mut two.app;
    for name in names {
        fs::write(two.server.join(name), name).unwrap();
        crate::place_jobs::open_at(app, two.ssh, two.local.join(name), false);
        fs::remove_file(two.server.join(name)).unwrap();
    }
    assert_eq!(app.docs.len(), 2);
    app.notices.clear();
    let paths = names.map(|n| two.local.join(n)).to_vec();
    crate::place_jobs::files_changed(app, two.ssh, paths);
    // The supervisor sends `Reconnected` right after each list; its look sets the marks.
    crate::place_jobs::recheck_media_tabs(app, two.ssh);
    assert!(settle(app, 5, |a| crate::place_jobs::pending(a) == 0));
    for (doc, name) in app.docs.iter().zip(names) {
        assert_eq!(doc.disk_state, DiskState::DeletedOnDisk, "{name}");
        let named = app.notices.iter().filter(|n| n.text.contains(name));
        assert_eq!(named.count(), 1, "{}", notices(app));
    }
}
