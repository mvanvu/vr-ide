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
    assert_eq!(
        fs::read_to_string(fx.remote.join("a.txt")).unwrap(),
        "newer\n"
    );
    assert!(app.dialog.is_some(), "{}", notices(&app));
    assert!(notices(&app).contains("changed again"), "{}", notices(&app));
    // Keep mine on the version now shown replaces it.
    answer(&mut app, Outcome::Chosen(0));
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
