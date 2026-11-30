//! R23: in a remote window open, save, save as, reload and the disk check go to the server
//! through `App::fs()` on place jobs, never to the local disk (AC-R7, AC-R8, AC-R13, AC-R14,
//! AC-R20, SEC-R8, SEC-R9, SEC-R12, SEC-R13, SEC-R14, SEC-R27, D93). Every test name starts with
//! `remote_file_`.
//!
//! As in `remote_explorer_tests`, the window's folder `W` is a real folder on this disk (the
//! decoy) and the server serves the same path string from another folder, so only code that
//! really asks the server sees the server's bytes, and a snapshot of the decoy proves nothing
//! local was touched.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vr_core::{Backing, DiskState, motion};
use vr_remote::fs::RemoteFs;

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::place::RemotePlace;
use crate::ui::dialog::{DialogWidget, Outcome};

struct Fixture {
    tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    handle: vr_remote::testkit::ServerHandle,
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
    let (mut app, _) = test_app(&local);
    app.recovery_dir = Some(base.join("recovery"));
    app.become_remote(RemotePlace::new(r, Arc::new(rfs)))
        .expect("remote");
    app.start_watcher();
    (
        app,
        Fixture {
            tmp,
            _install: install,
            handle,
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
}

fn open(app: &mut App, p: &Path) {
    app.run_command("file.open", CmdArgs::Path(p.to_path_buf()));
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
        asked.elapsed() < Duration::from_secs(2),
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
    app.run_command("file.save", CmdArgs::None);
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
    assert!(settle(&mut app, 5, |a| !a.notices.is_empty()));
    assert!(asked.elapsed() < Duration::from_secs(5));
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
        matches!(&app.dialog.as_ref().unwrap().action, DialogAction::OpenOutside(p) if *p == k)
    );
    insta::assert_snapshot!(
        "remote_file_link_prompt",
        format!("{title}\n{message}\n{buttons:?} selected={selected}")
            .replace(fx.local.parent().unwrap().to_str().unwrap(), "<tmp>")
            .replace(app.remote().unwrap().info().host.as_str(), "<host>")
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
    assert!(asked.elapsed() < Duration::from_secs(2));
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.close", CmdArgs::None);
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
    app.run_command("file.save_as", CmdArgs::None);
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
    app.run_command("file.save_as", CmdArgs::None);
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
    app.run_command("file.save_as", CmdArgs::None);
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
    app.run_command("file.reload", CmdArgs::None);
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
    crate::place_jobs::files_changed(&mut app, paths);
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
    app.run_command("file.close", CmdArgs::None);
    answer(&mut app, Outcome::Chosen(1));
    assert!(app.docs.is_empty());
    let kept: Vec<PathBuf> = fs::read_dir(fx.recovery())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1);
    let name = kept[0].file_name().unwrap().to_string_lossy().into_owned();
    let info = app.remote().unwrap().info();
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
        asked.elapsed() < Duration::from_secs(2),
        "the UI waited {:?}",
        asked.elapsed()
    );
    let asked = Instant::now();
    crate::commands::explorer::answer_trash(&mut app, &[fx.local.join("a.txt")]);
    assert!(asked.elapsed() < Duration::from_secs(2));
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

/// An untitled tab holding `s`, made active (as `/keys` makes one).
fn untitled(app: &mut App, s: &str) {
    let mut doc = vr_core::Document::untitled();
    doc.buffer.insert_text(s);
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        ..Default::default()
    });
    app.set_active(app.docs.len() - 1);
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
    app.run_command("file.close", CmdArgs::None);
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
    app.run_command("file.save_as", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save_as", CmdArgs::None);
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
    crate::place_jobs::recheck_remote(&mut app, &a, false);
    assert_eq!(crate::place_jobs::pending(&app), 1);
    append(&mut app, "mine\n");
    fx.handle.heal();
    // The read of "two\n" is done (RemoteFs now expects it); its answer is not applied yet.
    assert!(answered(&mut app, 1));
    app.run_command("file.save", CmdArgs::None);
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
    crate::place_jobs::recheck_remote(&mut app, &a, true);
    assert!(settle(&mut app, 5, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        DiskState::ChangedOnDisk
    );
    app.run_command("file.save", CmdArgs::None);
    assert!(settle(&mut app, 5, |a| a.dialog.is_some()));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"two\n");
}

#[test]
fn remote_file_two_saves_of_one_file_run_in_order_without_a_false_conflict() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    app.run_command("file.save", CmdArgs::None);
    append(&mut app, "c\n");
    app.run_command("file.save", CmdArgs::None);
    assert_eq!(crate::place_jobs::pending(&app), 2);
    assert!(notices(&app).contains("waits for the earlier server call"));
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(app.dialog.is_none(), "a false conflict: {}", notices(&app));
    assert_eq!(fs::read(fx.remote.join("a.txt")).unwrap(), b"a\nb\nc\n");
    assert!(!app.active_doc().unwrap().is_modified());
}

/// A late answer for a closed untitled tab never lands on the new untitled tab at its index.
#[test]
fn remote_file_late_save_as_never_lands_on_another_tab_at_the_same_index() {
    let (mut app, fx) = window(&[], &[]);
    untitled(&mut app, "A");
    fx.handle.cut();
    app.run_command("file.save_as", CmdArgs::None);
    answer(&mut app, Outcome::Submitted("x.txt".into()));
    assert!(app.dialog.is_none());
    // Closed (Discard) and a new untitled tab at the same index, same revision.
    app.run_command("file.close", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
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
    assert_eq!(r, Ok(Some(b.clone())));
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert_eq!(app.docs[0].path.as_deref(), Some(b.as_path()));
    fs::write(fx.remote.join("b.txt"), "theirs\n").unwrap();
    app.run_command("file.save", CmdArgs::None);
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
    app.run_command("file.save", CmdArgs::None);
    let ai = index_of(&app, &a);
    app.set_active(ai);
    app.run_command("file.save", CmdArgs::None);
    crate::commands::explorer::answer_move(
        &mut app,
        DialogWidget::Prompt(crate::ui::dialog::PromptDialog::new("Move", "to", "")),
        vec![a.clone()],
        "d",
    );
    app.explorer.copied = vec![c.clone()];
    app.explorer.cut = false;
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == d)
        .expect("d shown");
    app.run_command("explorer.paste", CmdArgs::None);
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

/// An untitled tab saved under a new name never touches what is known of a real file named as
/// the old shadow (`.vr-untitled`): that file's next save is not a false conflict.
#[test]
fn remote_file_untitled_save_as_leaves_other_files_versions_alone() {
    let (mut app, fx) = window(&[], &[(".vr-untitled", b"real\n")]);
    let real = fx.local.join(".vr-untitled");
    open(&mut app, &real);
    untitled(&mut app, "new\n");
    app.run_command("file.save_as", CmdArgs::None);
    answer(&mut app, Outcome::Submitted("n.txt".into()));
    assert_eq!(fs::read(fx.remote.join("n.txt")).unwrap(), b"new\n");
    let ri = index_of(&app, &real);
    app.set_active(ri);
    append(&mut app, "more\n");
    app.run_command("file.save", CmdArgs::None);
    assert!(app.dialog.is_none(), "{}", notices(&app));
    assert_eq!(
        fs::read(fx.remote.join(".vr-untitled")).unwrap(),
        b"real\nmore\n"
    );
}

#[test]
fn remote_file_quit_save_all_with_a_slow_save_stays_open_and_modified() {
    let (mut app, fx) = window(&[], &[("a.txt", b"a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "b\n");
    fx.handle.cut();
    app.run_command("app.quit", CmdArgs::None);
    answer(&mut app, Outcome::Chosen(0));
    assert!(!app.quit);
    assert!(app.active_doc().unwrap().is_modified());
    fx.handle.heal();
    assert!(settle(&mut app, 10, |a| crate::place_jobs::pending(a) == 0));
    assert!(!app.quit);
}

#[test]
fn remote_file_link_prompt_in_vietnamese_at_80x24() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, fx) = window(&[], &[]);
    app.settings.language = crate::i18n::Lang::Vi;
    let outside = fx.remote.parent().unwrap().join("outside.txt");
    fs::write(&outside, "secret\n").unwrap();
    std::os::unix::fs::symlink("../outside.txt", fx.remote.join("k")).unwrap();
    open(&mut app, &fx.local.join("k"));
    assert!(app.dialog.is_some(), "{}", notices(&app));
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let screen = format!("{}", t.backend())
        .replace(fx.local.parent().unwrap().to_str().unwrap(), "<tmp>")
        .replace(app.remote().unwrap().info().host.as_str(), "<host>");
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
    let seen = vr_core::DiskVersion::of_path(&fx.local.join("a.txt")).unwrap();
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
