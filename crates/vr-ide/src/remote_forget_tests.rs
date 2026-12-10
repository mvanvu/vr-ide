//! S15 (D126, spec P4 item 10, AC-S7): Forget SSH target. `remote.forget` and the section menu
//! of an SSH place remove every vr-ide record of the target (its place and section, its
//! `[[ssh]]` session entry, its `remote-recent` and `ssh-recent` entries, the recovery copies the
//! question listed, and the helper on the server over the place's own link after the helper
//! ended), after one question with Cancel selected; `~/.ssh` and every other place stay as
//! they were.
//!
//! No test runs ssh or touches the real `~/.ssh`: the connect goes through the fake backend of
//! `remote_connect_tests` (its `uninstall` and `close` are spies), the "home" is a temp folder,
//! and every program a test starts ends with the test, failing or not ([`Tied`]).

use std::fs;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::LinkState;
use vr_remote::testkit;

use crate::app::{App, Focus};
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::commands::terminal as term;
use crate::places::PlaceId;
use crate::remote::lifecycle;
use crate::remote_connect_tests::Script;
use crate::remote_connect_wiring_tests::{World, pick, run_until, world};
use crate::ssh::{Target, recent, remote_recent};
use crate::ui::dialog::{DialogWidget, Outcome};

/// A window of the fake connect backend whose programs end with the test (COST-39).
struct Tied(World);

impl Drop for Tied {
    fn drop(&mut self) {
        crate::remote::shutdown(&mut self.0.app);
        term::shutdown(&mut self.0.app);
    }
}

impl Deref for Tied {
    type Target = World;
    fn deref(&self) -> &World {
        &self.0
    }
}

impl DerefMut for Tied {
    fn deref_mut(&mut self) -> &mut World {
        &mut self.0
    }
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A connect to `target` through the fake (the master answers at once), the picked server
/// folder `/home/bob/proj`; the new place.
fn connect_place(w: &mut World, target: &str) -> PlaceId {
    let before = w.app.places.all().len();
    crate::commands::remote::slash(&mut w.app, target).unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| {
        a.places.all().len() > before
    });
    w.app.places.all().last().unwrap().id()
}

/// Makes `id` the place a command without an object acts on (no document open: the place
/// last made active).
fn activate(app: &mut App, id: PlaceId) {
    app.focus = Focus::Editor;
    app.places.last = id;
}

/// The open confirm question: title, message, buttons and the selected one.
fn confirm(app: &App) -> (String, String, Vec<String>, usize) {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Confirm(c)) => (
            c.title.clone(),
            c.message.clone(),
            c.buttons.clone(),
            c.selected,
        ),
        _ => panic!("a confirm question; notices:\n{}", notices(app)),
    }
}

/// The place the open forget question is about.
fn forget_asked(app: &App) -> Option<PlaceId> {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::RemoteForget { place, .. }) => Some(*place),
        _ => None,
    }
}

/// Button `b` of the open question.
fn answer(app: &mut App, b: usize) {
    let d = app.dialog.take().expect("a question");
    crate::commands::dialog::answer(app, d, Outcome::Chosen(b));
}

/// A recovery copy of an unsaved buffer of place `id` (named as `recovery` names it).
fn copy_of(app: &App, id: PlaceId, dir: &Path, name: &str) -> PathBuf {
    let prefix = app.places.ssh(id).expect("the place").recovery_prefix();
    let p = dir.join(format!("20260101T000000Z-{prefix}@proj+{name}"));
    fs::write(&p, "unsaved text").unwrap();
    p
}

/// The session file in `dir` as vr-ide writes it (0600): `session::start` ignores one that is
/// writable by others, which a plain write under a umask such as 002 makes.
fn write_session(dir: &Path, body: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(crate::session::SESSION_FILE))
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
}

/// The place's close and the helper removal ran, and [`crate::remote::forget::tick`] told it.
fn settle_forget(app: &mut App) {
    crate::remote::wait_closed(app);
    run_until(app, "the helper removal told", |a| {
        a.remote_ui.removals.is_empty()
    });
}

/// Every file and folder under `root` with its kind, mode, size, mtime and bytes.
fn tree(root: &Path) -> Vec<(PathBuf, u32, u64, i64, i64, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            let bytes = if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            if m.is_dir() {
                todo.push(p.clone());
            }
            out.push((p, m.mode(), m.len(), m.mtime(), m.mtime_nsec(), bytes));
        }
    }
    out.sort();
    out
}

fn recent_hosts(app: &App) -> Vec<String> {
    app.remote_ui
        .recent
        .iter()
        .map(|e| e.host.clone())
        .collect()
}

fn ssh_lines(app: &App) -> Vec<String> {
    app.ssh.recent.iter().map(|e| e.text.clone()).collect()
}

/// AC-S7: after the forget the section is gone, the session file has no entry, neither recent
/// list (in memory or on disk) offers the target however it was written, its recovery copy is
/// gone and its helper was removed; the other target's entries, its place, LOCAL's recovery
/// copy and another server's copy stay. alice@h's entry names its server (another one), so
/// bob@h's copies are told apart from its.
#[test]
fn forget_removes_every_vr_ide_record_of_the_target() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let sess = tempfile::tempdir().unwrap();
    write_session(
        sess.path(),
        "[[ssh]]\ntarget = \"bob@h\"\nfolders = [\"/home/bob/proj\"]\n\
         [[ssh]]\ntarget = \"alice@h\"\nfolders = [\"/home/alice/web\"]\n\
         host = \"web\"\ninstall_id = \"fedcba9876543210fedcba9876543210\"\n",
    );
    let started = crate::session::start(sess.path());
    crate::session::restore(&mut w.app, started.restore);
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    let [bob, alice] = ids[..] else {
        panic!("two restored places: {ids:?}");
    };
    assert_eq!(recent_hosts(&w.app), ["bob@h", "alice@h"]);
    // bob@h connects again (the same place takes the link); alice@h stays disconnected.
    // vr-ide owns its master: the plan makes its control folder under `<state>/cm/`.
    w.fake.owned_cm.store(true, Ordering::Relaxed);
    lifecycle::reconnect_place(&mut w.app, bob);
    run_until(&mut w.app, "bob@h live", |a| {
        a.places.ssh(bob).is_some_and(|s| s.is_live())
    });
    let state = w.fake.state.path().to_path_buf();
    let cm = state.join("cm");
    assert_eq!(
        fs::read_dir(&cm).unwrap().count(),
        1,
        "bob@h's control folder"
    );
    w.app.ssh.recent_file = Some(state.join(recent::FILE));
    let base = sess.path().to_path_buf();
    for line in [
        "alice@h",
        "-p 2222 bob@h",
        "-l bob h",
        "ssh://bob@H:22",
        "-p 22 bob@h uptime",
        "bob@h",
    ] {
        crate::commands::ssh::record(&mut w.app, line, base.clone());
    }
    assert_eq!(ssh_lines(&w.app).len(), 6);
    let rec = sess.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let mine = copy_of(&w.app, bob, &rec, "main.rs");
    let local = rec.join("20260101T000000Z-proj+a.txt");
    let other = rec.join("20260101T000000Z-ssh-other-0123456789abcdef@proj+x.rs");
    for f in [&local, &other] {
        fs::write(f, "kept").unwrap();
    }
    activate(&mut w.app, bob);
    w.app.run_command("remote.forget", CmdArgs::None);
    assert_eq!(forget_asked(&w.app), Some(bob));
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);

    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, [alice], "the place is gone, the other stays");
    let sections: Vec<PlaceId> = w.app.explorer.sections.iter().map(|s| s.place).collect();
    assert_eq!(sections, [alice], "its section is gone");
    assert_eq!(recent_hosts(&w.app), ["alice@h"]);
    let on_disk: Vec<String> = remote_recent::load(&state.join(remote_recent::FILE))
        .into_iter()
        .map(|e| e.host)
        .collect();
    assert_eq!(on_disk, ["alice@h"]);
    assert_eq!(ssh_lines(&w.app), ["-p 2222 bob@h", "alice@h"]);
    let lines: Vec<String> = recent::load(&state.join(recent::FILE))
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert_eq!(lines, ["-p 2222 bob@h", "alice@h"]);
    crate::session::flush(&mut w.app);
    let saved = fs::read_to_string(sess.path().join(crate::session::SESSION_FILE)).unwrap();
    assert!(saved.contains("alice@h"), "{saved}");
    assert!(
        !saved.contains("bob@h"),
        "the session entry is gone: {saved}"
    );
    assert!(!mine.exists(), "its recovery copy is gone");
    assert!(local.exists() && other.exists(), "other copies stay");
    let uninstalls = w.fake.uninstalls.lock().unwrap().clone();
    assert_eq!(uninstalls.len(), 1, "{uninstalls:?}");
    assert_eq!(uninstalls[0].0, "~/.vr-ide-server");
    // AC-S7: `<state>/cm/` has no folder for it (the close removed vr-ide's own one).
    assert_eq!(
        fs::read_dir(&cm).unwrap().count(),
        0,
        "its control folder is gone"
    );
    let said = notices(&w.app);
    let done = w.app.tf("rforget.done", &[("target", &"bob@h")]);
    let removed = w.app.tf("rforget.helper_removed", &[("target", &"bob@h")]);
    assert!(said.contains(&done) && said.contains(&removed), "{said}");
}

/// AC-S7, USER-4: a home folder with `~/.ssh` (config, known_hosts naming the host, keys, a
/// user ControlPath folder) and vr-ide's state folder inside it. Forgetting a live place
/// changes only vr-ide's state folder: `~/.ssh` is byte-identical (contents, modes, times).
/// No file of vr-ide's forget code names `~/.ssh` or a home folder at all.
#[test]
fn forget_leaves_dot_ssh_untouched() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let dot = home.join(".ssh");
    fs::create_dir_all(dot.join("cm")).unwrap();
    fs::write(
        dot.join("config"),
        "Host h\n  ControlPath ~/.ssh/cm/%r@%h:%p\n",
    )
    .unwrap();
    fs::write(
        dot.join("known_hosts"),
        "h ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI\n",
    )
    .unwrap();
    fs::write(
        dot.join("id_ed25519"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    fs::write(dot.join("id_ed25519.pub"), "ssh-ed25519 AAAA bob@laptop\n").unwrap();
    fs::write(dot.join("cm/bob@h:22"), "").unwrap();
    let state = home.join(".local/state/vr-ide");
    fs::create_dir_all(state.join("recovery")).unwrap();
    w.app.remote_ui.load(&state);
    w.app.ssh.recent_file = Some(state.join(recent::FILE));
    w.app.recovery_dir = Some(state.join("recovery"));
    let id = connect_place(&mut w, "bob@h");
    crate::commands::ssh::record(&mut w.app, "bob@h", home.clone());
    let copy = copy_of(&w.app, id, &state.join("recovery"), "a.rs");
    let before = tree(&dot);
    let state_before = tree(&state);
    activate(&mut w.app, id);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    assert!(message.contains(w.app.t("rforget.ask_ssh")), "{message}");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(id).is_none());
    assert_eq!(tree(&dot), before, "~/.ssh is byte-identical");
    assert_ne!(tree(&state), state_before, "vr-ide's own records changed");
    assert!(!copy.exists());
    assert_eq!(
        w.fake.plans.load(Ordering::Relaxed),
        1,
        "no new ssh run but the connect's"
    );
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/remote/forget.rs");
    let code = forget_code(&fs::read_to_string(src).unwrap());
    for word in [".ssh", "known_hosts", "home_dir", "\"HOME\"", "ControlPath"] {
        assert!(!code.contains(word), "forget.rs names {word}");
    }
}

/// The code lines of `src` as [`forget_leaves_dot_ssh_untouched`] searches them: comments
/// dropped, and the SSH-place accessors `Places::ssh` / `ssh_mut` (`app.places.ssh(id)`), which
/// name no folder, masked so that `.ssh` is found only where code could name `~/.ssh`.
fn forget_code(src: &str) -> String {
    src.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("app.places.ssh(", "app.places#ssh(")
        .replace("app.places.ssh_mut(", "app.places#ssh_mut(")
}

/// The mask of [`forget_code`] hides only the place accessors: every way code could name
/// `~/.ssh` is still found.
#[test]
fn forget_code_scan_still_finds_a_dot_ssh_path() {
    for line in [
        "let d = home.join(\".ssh\");",
        "let d = format!(\"{h}/.ssh/config\");",
        "let d = PathBuf::from(\"~/.ssh\");",
        "let d = app.places.ssh(id).map(|_| home.join(\".ssh\"));",
    ] {
        assert!(forget_code(line).contains(".ssh"), "{line}");
    }
    assert!(
        !forget_code("let s = app.places.ssh(id); let m = app.places.ssh_mut(id);")
            .contains(".ssh")
    );
    assert!(forget_code("// home.join(\".ssh\")").is_empty());
}

/// D213: the in-use notice names both reasons a helper can still run (another vr-ide, or this
/// place's own helper still shutting down), in English and Vietnamese; it keeps the folder.
#[test]
fn forget_in_use_notice_names_both_reasons() {
    use crate::i18n::{Lang, tf};
    // A folder without "vr-ide" in it, so the reasons alone must name it.
    let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &"bob@h"), ("dir", &"/opt/h")];
    assert_eq!(
        tf(Lang::En, "rforget.helper_in_use", &a),
        "bob@h: a vr-server is still running there: another vr-ide, or this place's helper \
         still shutting down; the helper was left in place in /opt/h"
    );
    assert_eq!(
        tf(Lang::Vi, "rforget.helper_in_use", &a),
        "bob@h: vẫn còn một vr-server đang chạy ở đó: một vr-ide khác, hoặc chương trình trợ \
         giúp của nơi này vẫn đang tắt; chương trình trợ giúp được giữ nguyên ở /opt/h"
    );
}

/// AC-S7: the question comes before anything is removed and names the recovery copies (count
/// and names) with Cancel selected; Cancel removes nothing (the place stays live, the copy,
/// the recent entry and the helper stay). Forget then deletes only the copies it listed: one
/// written after the question stays.
#[test]
fn forget_asks_before_dropping_recovery() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let id = connect_place(&mut w, "bob@h");
    let copy = copy_of(&w.app, id, &rec, "main.rs");
    activate(&mut w.app, id);
    crate::remote::forget::forget(&mut w.app);
    let (title, message, buttons, selected) = confirm(&w.app);
    assert_eq!(title, "Forget bob@h");
    let name = copy.file_name().unwrap().to_string_lossy().into_owned();
    let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &1), ("files", &name)];
    let listed = w.app.tf("rforget.ask_recovery_one", &a);
    assert!(message.contains(&listed), "{message}");
    assert_eq!(buttons, ["Forget", "Cancel"]);
    assert_eq!(selected, 1, "Cancel first");
    answer(&mut w.app, 1);
    crate::remote::wait_closed(&mut w.app);
    assert!(
        w.app.places.ssh(id).is_some_and(|s| s.is_live()),
        "Cancel keeps the place"
    );
    assert!(copy.exists(), "Cancel keeps the copy");
    assert_eq!(recent_hosts(&w.app), ["bob@h"]);
    assert!(w.fake.uninstalls.lock().unwrap().is_empty());
    // Asked again; a copy written while the question is open was never listed.
    crate::remote::forget::forget(&mut w.app);
    let late = copy_of(&w.app, id, &rec, "late.rs");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(!copy.exists(), "the listed copy is deleted");
    assert!(late.exists(), "a copy the question did not list stays");
    let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &"bob@h"), ("n", &1)];
    let deleted = w.app.tf("rforget.recovery_done_one", &a);
    assert!(notices(&w.app).contains(&deleted), "{}", notices(&w.app));
}

/// AC-S7, SEC-S4: a live place is disconnected first (it leaves the window at once; on the
/// worker its helper ends), then its helper is removed over its own link from the folder its
/// connect installed into, and only then the link closes.
#[test]
fn forget_live_place_disconnects_first_and_removes_helper() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let id = connect_place(&mut w, "bob@h");
    let remote = w.app.places.ssh(id).unwrap().live().unwrap().remote.clone();
    let seen: Arc<Mutex<Option<LinkState>>> = Arc::new(Mutex::new(None));
    {
        let seen = Arc::clone(&seen);
        let remote = remote.clone();
        *w.fake.on_uninstall.lock().unwrap() = Some(Arc::new(move || {
            *seen.lock().unwrap() = Some(remote.state());
        }));
    }
    let closes = w.fake.closes.load(Ordering::Relaxed);
    activate(&mut w.app, id);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    assert!(message.contains(w.app.t("rforget.ask_helper")), "{message}");
    answer(&mut w.app, 0);
    assert!(
        w.app.places.ssh(id).is_none(),
        "the place left the window first"
    );
    assert!(w.app.explorer.section(id).is_none());
    settle_forget(&mut w.app);
    assert_eq!(
        *seen.lock().unwrap(),
        Some(LinkState::Closed),
        "the helper had ended when its removal ran"
    );
    let uninstalls = w.fake.uninstalls.lock().unwrap().clone();
    assert_eq!(
        uninstalls,
        [("~/.vr-ide-server".to_string(), closes)],
        "removed once, before the link closed"
    );
    assert_eq!(
        w.fake.closes.load(Ordering::Relaxed),
        closes + 1,
        "then the link closed"
    );
    let removed = w.app.tf("rforget.helper_removed", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&removed), "{}", notices(&w.app));
}

/// The helper removal's other ends: another vr-ide still runs the helper (the script answers
/// `in-use` and removes nothing) gives a notice that it was left in place; a failed removal
/// (a file left behind, ssh failed) gives a warning that it stays. Neither says "removed".
#[test]
fn forget_says_when_the_helper_is_in_use_or_not_removed() {
    use vr_remote::error::ConnectError;
    use vr_remote::ssh::install::Uninstalled;
    // `true`: the in-use notice is expected, else the failed one.
    let cases: [(Result<Uninstalled, ConnectError>, bool); 2] = [
        (Ok(Uninstalled::InUse), true),
        (
            Err(ConnectError::Ssh {
                code: Some(vr_remote::ssh::scripts::EXIT_LEFT),
                tail: String::new(),
            }),
            false,
        ),
    ];
    for (outcome, in_use) in cases {
        let mut w = Tied(world(true, vec![Script::Ok]));
        *w.fake.uninstall_answer.lock().unwrap() = Some(outcome);
        let id = connect_place(&mut w, "bob@h");
        activate(&mut w.app, id);
        w.app.run_command("remote.forget", CmdArgs::None);
        answer(&mut w.app, 0);
        settle_forget(&mut w.app);
        assert_eq!(w.fake.uninstalls.lock().unwrap().len(), 1);
        let a: [(&str, &dyn std::fmt::Display); 2] =
            [("target", &"bob@h"), ("dir", &"~/.vr-ide-server")];
        // Literal keys, so the i18n call-site scan sees both.
        let (key, said) = if in_use {
            ("in_use", w.app.tf("rforget.helper_in_use", &a))
        } else {
            ("failed", w.app.tf("rforget.helper_failed", &a))
        };
        let removed = w.app.tf("rforget.helper_removed", &[("target", &"bob@h")]);
        let all = notices(&w.app);
        assert!(
            all.contains(&said) && !all.contains(&removed),
            "{key}: {all}"
        );
    }
}

/// AC-S7 "a running vr-ide window of another place is untouched": forgetting bob@h leaves a
/// place on another server live, with its section, recent entry and recovery copy; only one
/// helper removal runs.
#[test]
fn forget_leaves_the_other_place_untouched() {
    let install = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().canonicalize().unwrap();
    let (r, _handle) =
        testkit::remote_with_info(install.path(), None, testkit::session_options(), |_| {});
    let mut w = Tied(world(true, vec![Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let bob = connect_place(&mut w, "bob@h");
    let rfs = RemoteFs::new(r.clone());
    let alice =
        crate::app_tests::ssh_place(&mut w.app, "alice@h2", r.clone(), rfs, vec![folder.clone()]);
    w.app
        .remote_ui
        .record_recent("alice@h2", vec![folder.clone()]);
    let bob_copy = copy_of(&w.app, bob, &rec, "main.rs");
    let alice_copy = copy_of(&w.app, alice, &rec, "web.rs");
    activate(&mut w.app, bob);
    w.app.run_command("remote.forget", CmdArgs::None);
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(bob).is_none());
    assert!(w.app.places.ssh(alice).is_some_and(|s| s.is_live()));
    assert_eq!(r.state(), LinkState::Connected, "the other helper runs on");
    assert!(w.app.explorer.section(alice).is_some());
    assert_eq!(recent_hosts(&w.app), ["alice@h2"]);
    assert!(!bob_copy.exists());
    assert!(alice_copy.exists(), "the other place's copy stays");
    assert_eq!(w.fake.uninstalls.lock().unwrap().len(), 1);
    assert!(!notices(&w.app).contains("alice@h2"), "{}", notices(&w.app));
}

/// Two targets reaching the same server (the same helper install id): forgetting one keeps the
/// helper the other uses and that server's recovery copies (they cannot be told apart), and the
/// question and a notice say why.
#[test]
fn forget_keeps_the_helper_a_place_on_the_same_server_uses() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let bob = connect_place(&mut w, "bob@h");
    let alice = connect_place(&mut w, "alice@h");
    let copy = copy_of(&w.app, bob, &rec, "main.rs");
    activate(&mut w.app, bob);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    let shared = w.app.tf("rforget.ask_shared", &[("other", &"alice@h")]);
    assert!(message.contains(&shared), "{message}");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(bob).is_none());
    assert!(w.app.places.ssh(alice).is_some_and(|s| s.is_live()));
    assert!(
        w.fake.uninstalls.lock().unwrap().is_empty(),
        "the shared helper stays"
    );
    assert!(copy.exists(), "that server's copies stay");
    let said = w.app.tf(
        "rforget.helper_shared",
        &[("target", &"bob@h"), ("other", &"alice@h")],
    );
    assert!(notices(&w.app).contains(&said), "{}", notices(&w.app));
}

/// P5-S S-1 (data loss): alice@h, restored from an entry that does not name its server, may be
/// on bob@h's server, so bob@h's recovery copies cannot be told apart from hers. The question
/// lists none and says why; whether alice@h stays unknown or connects (to the same server)
/// while the question is open, Forget deletes no copy, and a notice says why when she is
/// still unknown.
#[test]
fn forget_keeps_copies_a_place_with_an_unknown_server_may_use() {
    for connects in [false, true] {
        let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
        let sess = tempfile::tempdir().unwrap();
        write_session(
            sess.path(),
            "[[ssh]]\ntarget = \"bob@h\"\nfolders = [\"/home/bob/proj\"]\n\
             [[ssh]]\ntarget = \"alice@h\"\nfolders = [\"/home/alice/web\"]\n",
        );
        let started = crate::session::start(sess.path());
        crate::session::restore(&mut w.app, started.restore);
        let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
        let [bob, alice] = ids[..] else {
            panic!("two restored places: {ids:?}");
        };
        lifecycle::reconnect_place(&mut w.app, bob);
        run_until(&mut w.app, "bob@h live", |a| {
            a.places.ssh(bob).is_some_and(|s| s.is_live())
        });
        let rec = sess.path().join("recovery");
        fs::create_dir_all(&rec).unwrap();
        w.app.recovery_dir = Some(rec.clone());
        let copy = copy_of(&w.app, bob, &rec, "main.rs");
        activate(&mut w.app, bob);
        w.app.run_command("remote.forget", CmdArgs::None);
        let (_, message, _, _) = confirm(&w.app);
        let name = copy.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            !message.contains(&name),
            "{connects}: not listed: {message}"
        );
        let why = w.app.tf(
            "rforget.ask_unmatched_other",
            &[("target", &"bob@h"), ("other", &"alice@h")],
        );
        assert!(message.contains(&why), "{connects}: {message}");
        let question = w.app.dialog.take().expect("the question");
        if connects {
            lifecycle::reconnect_place(&mut w.app, alice);
            run_until(&mut w.app, "alice@h live", |a| {
                a.places.ssh(alice).is_some_and(|s| s.is_live())
            });
        }
        crate::commands::dialog::answer(&mut w.app, question, Outcome::Chosen(0));
        settle_forget(&mut w.app);
        assert!(w.app.places.ssh(bob).is_none(), "{connects}: forgotten");
        assert!(w.app.places.ssh(alice).is_some(), "{connects}");
        assert!(copy.exists(), "{connects}: the copy alice@h may need stays");
        let kept = w.app.tf(
            "rforget.recovery_kept",
            &[("target", &"bob@h"), ("other", &"alice@h")],
        );
        let shared = w.app.tf(
            "rforget.helper_shared",
            &[("target", &"bob@h"), ("other", &"alice@h")],
        );
        let all = notices(&w.app);
        if connects {
            assert!(all.contains(&shared), "{all}");
        } else {
            assert!(all.contains(&kept), "{all}");
        }
    }
}

/// P5-S S-1, CWE-367: the copies the question listed are checked again when they are deleted.
/// alice@h connects to bob@h's server while the question is open, so the listed copy is hers
/// too by then: it stays, and a notice says why instead of "deleted".
#[test]
fn forget_rechecks_at_deletion_who_may_use_the_listed_copies() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let bob = connect_place(&mut w, "bob@h");
    let copy = copy_of(&w.app, bob, &rec, "main.rs");
    activate(&mut w.app, bob);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    let name = copy.file_name().unwrap().to_string_lossy().into_owned();
    assert!(message.contains(&name), "listed at the question: {message}");
    let question = w.app.dialog.take().expect("the question");
    let alice = connect_place(&mut w, "alice@h");
    crate::commands::dialog::answer(&mut w.app, question, Outcome::Chosen(0));
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(bob).is_none());
    assert!(w.app.places.ssh(alice).is_some_and(|s| s.is_live()));
    assert!(
        copy.exists(),
        "alice@h is on the same server now: the copy stays"
    );
    let all = notices(&w.app);
    let kept = w.app.tf(
        "rforget.recovery_kept",
        &[("target", &"bob@h"), ("other", &"alice@h")],
    );
    let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &"bob@h"), ("n", &1)];
    let deleted = w.app.tf("rforget.recovery_done_one", &a);
    assert!(all.contains(&kept) && !all.contains(&deleted), "{all}");
}

/// A place without a connection (restored from the session) is forgotten all the same; its
/// helper cannot be reached, which the question and one notice say, and nothing runs ssh.
#[test]
fn forget_a_disconnected_place_says_the_helper_stays() {
    let mut w = Tied(world(true, vec![]));
    let sess = tempfile::tempdir().unwrap();
    write_session(
        sess.path(),
        "[[ssh]]\ntarget = \"bob@h\"\nfolders = [\"/home/bob/proj\"]\n",
    );
    let started = crate::session::start(sess.path());
    crate::session::restore(&mut w.app, started.restore);
    let id = w.app.places.all()[0].id();
    activate(&mut w.app, id);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    let stays = w
        .app
        .tf("rforget.ask_helper_stays", &[("target", &"bob@h")]);
    assert!(message.contains(&stays), "{message}");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(w.app.places.all().is_empty());
    assert!(recent_hosts(&w.app).is_empty());
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), 0, "nothing ran ssh");
    assert!(w.fake.uninstalls.lock().unwrap().is_empty());
    let said = w.app.tf("rforget.helper_stays", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&said), "{}", notices(&w.app));
    crate::session::flush(&mut w.app);
    let saved = fs::read_to_string(sess.path().join(crate::session::SESSION_FILE)).unwrap();
    assert!(!saved.contains("bob@h"), "{saved}");
}

/// AC-S7, SEC-R27: the `[[ssh]]` entry of a place that connected keeps the server's host name
/// and helper install id, so after a restart the place, still not connected, names its
/// recovery copies: Forget lists them and deletes them, and says nothing about unmatched copies.
#[test]
fn forget_finds_the_recovery_copies_of_a_saved_place_not_connected_yet() {
    let saved = {
        let mut a = Tied(world(true, vec![Script::Ok]));
        let id = connect_place(&mut a, "bob@h");
        let place = a.app.places.ssh(id).unwrap();
        let hex: String = place
            .install_id
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let snap = crate::session::snapshot(&a.app);
        assert_eq!(snap.ssh.len(), 1);
        assert_eq!(
            (snap.ssh[0].host.as_str(), snap.ssh[0].install_id.as_str()),
            (place.host.as_str(), hex.as_str()),
            "the entry keeps the server"
        );
        assert_eq!(hex.len(), 32);
        let only_ssh = crate::session::Session {
            ssh: snap.ssh,
            ..Default::default()
        };
        toml::to_string(&only_ssh).unwrap()
    };
    let mut w = Tied(world(true, vec![]));
    let sess = tempfile::tempdir().unwrap();
    write_session(sess.path(), &saved);
    let started = crate::session::start(sess.path());
    crate::session::restore(&mut w.app, started.restore);
    let id = w.app.places.all()[0].id();
    assert!(
        !w.app.places.ssh(id).unwrap().is_live(),
        "restored disconnected"
    );
    let rec = sess.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let mine = copy_of(&w.app, id, &rec, "main.rs");
    let other = rec.join("20260101T000000Z-ssh-other-0123456789abcdef@proj+x.rs");
    fs::write(&other, "kept").unwrap();
    activate(&mut w.app, id);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    let name = mine.file_name().unwrap().to_string_lossy().into_owned();
    assert!(message.contains(&name), "{message}");
    let unmatched = w.app.tf("rforget.ask_unmatched", &[("target", &"bob@h")]);
    assert!(!message.contains(&unmatched), "{message}");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(!mine.exists(), "its recovery copy is gone");
    assert!(other.exists(), "another server's copy stays");
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), 0, "nothing ran ssh");
}

/// An `[[ssh]]` entry saved before the server was kept (no host, no install id): its copies
/// cannot be told apart, so the question says they are kept and a notice says to connect and
/// Forget again; no copy is deleted. Without any SSH copy in the recovery folder neither is
/// said.
#[test]
fn forget_of_an_old_entry_says_its_recovery_copies_cannot_be_matched() {
    let mut w = Tied(world(true, vec![]));
    let sess = tempfile::tempdir().unwrap();
    write_session(
        sess.path(),
        "[[ssh]]\ntarget = \"bob@h\"\nfolders = [\"/home/bob/proj\"]\n",
    );
    let started = crate::session::start(sess.path());
    crate::session::restore(&mut w.app, started.restore);
    let id = w.app.places.all()[0].id();
    let rec = sess.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let local = rec.join("20260101T000000Z-proj+a.txt");
    fs::write(&local, "kept").unwrap();
    let unmatched = w.app.tf("rforget.ask_unmatched", &[("target", &"bob@h")]);
    activate(&mut w.app, id);
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    assert!(
        !message.contains(&unmatched),
        "no SSH copy at all: {message}"
    );
    answer(&mut w.app, 1);
    let copy = rec.join("20260101T000000Z-ssh-h-0123456789abcdef@proj+main.rs");
    fs::write(&copy, "unsaved text").unwrap();
    w.app.run_command("remote.forget", CmdArgs::None);
    let (_, message, _, _) = confirm(&w.app);
    assert!(message.contains(&unmatched), "{message}");
    answer(&mut w.app, 0);
    settle_forget(&mut w.app);
    assert!(w.app.places.all().is_empty());
    assert!(copy.exists() && local.exists(), "no copy is deleted");
    let said = w
        .app
        .tf("rforget.recovery_unmatched", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&said), "{}", notices(&w.app));
}

/// The server an `[[ssh]]` entry names is kept only when it is well formed: an install id of
/// 32 lowercase hex digits (not all zero) and a host without control characters; else the
/// entry loads as an old one (neither kept).
#[test]
fn forget_session_entry_keeps_only_a_well_formed_server() {
    use crate::session::{Session, SshSection};
    let good = "0123456789abcdef0123456789abcdef";
    let entry = |target: &str, host: &str, id: &str| SshSection {
        target: target.into(),
        folders: vec![PathBuf::from("/home/bob/p")],
        host: host.into(),
        install_id: id.into(),
        ..Default::default()
    };
    let s = crate::session::sanitize(Session {
        ssh: vec![
            entry("bob@h1", "h1", good),
            entry("bob@h2", "h2", &good.to_uppercase()),
            entry("bob@h3", "h3", &good[1..]),
            entry("bob@h4", "h4", &"0".repeat(32)),
            entry("bob@h5", "h\u{1b}[31m", good),
            entry("bob@h6", "", ""),
        ],
        ..Default::default()
    });
    let kept: Vec<(&str, &str)> = (s.ssh.iter())
        .map(|e| (e.host.as_str(), e.install_id.as_str()))
        .collect();
    assert_eq!(
        kept,
        [
            ("h1", good),
            ("", ""),
            ("", ""),
            ("", ""),
            ("", ""),
            ("", "")
        ]
    );
    assert_eq!(s.ssh[0].server().map(|(h, _)| h), Some("h1".to_string()));
    assert!(s.ssh[1].server().is_none());
}

/// The section menu: a right click on an SSH section's header offers Forget SSH Target, which
/// asks about that place; LOCAL's rows keep their own menu.
#[test]
fn forget_from_the_section_menu_of_an_ssh_header() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let id = connect_place(&mut w, "bob@h");
    w.app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut w.app);
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut w.app)).unwrap();
    let header = (w.app.explorer.rows.iter())
        .position(|r| r.header && r.place == id)
        .expect("the section header");
    let a = w.app.explorer.area;
    let y = a.y + (header - w.app.explorer.drawn_top) as u16;
    for kind in [
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Up(MouseButton::Right),
    ] {
        w.app.handle_mouse(MouseEvent {
            kind,
            column: a.x + 2,
            row: y,
            modifiers: KeyModifiers::NONE,
        });
    }
    let items: Vec<(&str, &str)> = (w.app.explorer.menu.as_ref())
        .expect("the section menu")
        .items
        .iter()
        .map(|i| (i.label, i.command))
        .collect();
    assert_eq!(items, [(w.app.t("rforget.menu"), "remote.forget")]);
    w.app
        .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(forget_asked(&w.app), Some(id));
    answer(&mut w.app, 1);
    assert!(w.app.places.ssh(id).is_some());
}

/// The recent lists drop a target however a line or entry wrote it (`ssh://`, `-l`, `-p 22`,
/// the host's case), keep other ports and hosts, and leave a file without such an entry (or
/// one that is not vr-ide's) as it was.
#[test]
fn forget_recent_entries_match_the_target_however_written() {
    let d = tempfile::tempdir().unwrap();
    let t = Target::parse("bob@h").unwrap();
    let plain = d.path().join(recent::FILE);
    let base = Some(d.path().to_path_buf());
    // OpenSSH takes the first value: a -l / -p before the destination beats its own user,
    // which beats a -l after it.
    let lines = [
        "alice@h",
        "-p 2222 bob@h",
        "-l bob H",
        "ssh://bob@h:22",
        "bob@h ls",
        "-l alice bob@h",
        "-l bob alice@h",
        "bob@h -l alice",
        "-p 22 -p 2222 bob@h",
    ];
    for line in lines {
        let e = recent::Entry::new(line, base.clone()).unwrap();
        recent::record(&plain, &e).unwrap();
    }
    let left: Vec<String> = recent::remove_target(&plain, &t)
        .unwrap()
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert_eq!(left, ["-l alice bob@h", "-p 2222 bob@h", "alice@h"]);
    let remote = d.path().join(remote_recent::FILE);
    for host in ["alice@h", "bob@h:2222", "ssh://bob@H", "bob@h"] {
        let e = remote_recent::Entry::new(host, vec![PathBuf::from("/srv/p")]).unwrap();
        remote_recent::record(&remote, &e).unwrap();
    }
    let left: Vec<String> = remote_recent::remove_target(&remote, &t)
        .unwrap()
        .into_iter()
        .map(|e| e.host)
        .collect();
    assert_eq!(left, ["bob@h:2222", "alice@h"]);
    // Nothing of the target: the file is not rewritten (its time stays).
    let before = fs::metadata(&remote).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    remote_recent::remove_target(&remote, &t).unwrap();
    assert_eq!(fs::metadata(&remote).unwrap().modified().unwrap(), before);
    // A missing file stays missing.
    let none = d.path().join("none");
    assert!(remote_recent::remove_target(&none, &t).unwrap().is_empty());
    assert!(recent::remove_target(&none, &t).unwrap().is_empty());
    assert!(!none.exists());
}

// ---- `/remote forget`: a saved target without a section (FT-FORGET) -------------------------

/// A window with no place whose recent lists are files of `state`: `remote-recent` holds
/// `workspaces` (target, server folder) and `ssh-recent` holds `lines`, each in the given order
/// (most recent first).
fn saved_window(state: &Path, workspaces: &[(&str, &str)], lines: &[&str]) -> App {
    let (mut app, _) = crate::app_tests::test_app(state);
    let remote = state.join(remote_recent::FILE);
    for (host, folder) in workspaces.iter().rev() {
        let e = remote_recent::Entry::new(host, vec![PathBuf::from(folder)]).unwrap();
        remote_recent::record(&remote, &e).unwrap();
    }
    app.remote_ui.load_recent(state);
    app.ssh.recent_file = Some(state.join(recent::FILE));
    for line in lines.iter().rev() {
        crate::commands::ssh::record(&mut app, line, state.to_path_buf());
    }
    assert_eq!(app.remote_ui.recent.len(), workspaces.len());
    assert_eq!(app.ssh.recent.len(), lines.len());
    app
}

/// The recent lists in memory and in their files, which agree (BASE-53).
fn lists(app: &App, state: &Path) -> (Vec<String>, Vec<String>) {
    let disk_remote: Vec<String> = remote_recent::load(&state.join(remote_recent::FILE))
        .into_iter()
        .map(|e| e.host)
        .collect();
    let disk_lines: Vec<String> = recent::load(&state.join(recent::FILE))
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert_eq!(
        recent_hosts(app),
        disk_remote,
        "remote-recent: memory = file"
    );
    assert_eq!(ssh_lines(app), disk_lines, "ssh-recent: memory = file");
    (disk_remote, disk_lines)
}

fn values(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|(v, _)| v.as_str()).collect()
}

/// `/remote forget` lists every saved target once, however a list wrote it (`-l bob h`,
/// `-p 22 bob@h`), remote-recent first, and each row says where it is saved; typing filters,
/// and a typed form of a saved target (`ssh://alice@H`) finds it.
#[test]
fn remote_forget_lists_each_saved_target_once_with_where_it_is_saved() {
    let d = tempfile::tempdir().unwrap();
    let app = saved_window(
        d.path(),
        &[("bob@h", "/srv/p"), ("alice@h", "/srv/a")],
        &["-l bob h", "-p 22 bob@h uptime", "devbox", "bob@h:2222"],
    );
    let rows = crate::commands::remote::forget_rows(&app, "");
    assert_eq!(values(&rows), ["bob@h", "alice@h", "devbox", "bob@h:2222"]);
    let ws = |n: usize| app.tf("rforget.row_remote", &[("n", &n)]);
    let ssh = |n: usize| app.tf("rforget.row_ssh", &[("n", &n)]);
    assert_eq!(rows[0].1, format!("bob@h  {} · {}", ws(1), ssh(2)));
    assert_eq!(rows[1].1, format!("alice@h  {}", ws(1)));
    assert_eq!(rows[2].1, format!("devbox  {}", ssh(1)));
    assert_eq!(rows[3].1, format!("bob@h:2222  {}", ssh(1)));
    // `DEV` is a valid target with nothing saved: its info row first, then what holds it.
    let rows = crate::commands::remote::forget_rows(&app, "DEV");
    assert_eq!(values(&rows), ["", "devbox"]);
    assert_eq!(rows[0].1, format!("DEV  {}", app.t("rforget.row_nothing")));
    let rows = crate::commands::remote::forget_rows(&app, "ssh://alice@H");
    assert_eq!(values(&rows), ["alice@h"]);
    // The slash list shows the same rows.
    let titles: Vec<String> = crate::commands::slash::rows(&app, "/remote forget ")
        .into_iter()
        .map(|r| r.title)
        .collect();
    assert_eq!(titles[0], format!("bob@h  {} · {}", ws(1), ssh(2)));
}

/// The destination a recent line is listed under is exactly what [`Line::reaches`] matches,
/// so forgetting a row takes every line it counted.
#[test]
fn remote_forget_line_destination_agrees_with_reaches() {
    use crate::ssh::args::Line;
    for (line, dest) in [
        ("-l bob h", Some("bob@h")),
        ("-p 22 bob@h uptime", Some("bob@h:22")),
        ("bob@h -l alice", Some("bob@h")),
        ("-l alice bob@h", Some("alice@h")),
        ("-p 2222 bob@h", Some("bob@h:2222")),
        ("-p 2200 bob@::1", Some("bob@[::1]:2200")),
        ("-p 0 bob@h", None),
    ] {
        let l = Line::parse(line, None).unwrap();
        let got = l.destination();
        assert_eq!(got.as_ref().map(|t| t.as_str()), dest, "{line}");
        if let Some(t) = got {
            assert!(l.reaches(&t), "{line} reaches its own destination");
        }
    }
}

/// `/remote forget bob@h`: one question, Cancel selected, naming only bob@h's rows and that
/// `~/.ssh` is not touched; Cancel changes nothing; Forget takes exactly those rows out of
/// both lists, in memory and in the files, and leaves `~/.ssh` byte-identical.
#[test]
fn remote_forget_asks_then_drops_only_the_targets_recent_entries() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    fs::create_dir_all(&state).unwrap();
    let home = d.path().join("home");
    let dot = home.join(".ssh");
    fs::create_dir_all(&dot).unwrap();
    fs::write(dot.join("config"), "Host devbox\n  HostName 192.0.2.10\n").unwrap();
    fs::write(dot.join("known_hosts"), "h ssh-ed25519 AAAA\n").unwrap();
    let mut app = saved_window(
        &state,
        &[("bob@h", "/srv/p"), ("alice@h", "/srv/a")],
        &["-l bob h", "-p 22 bob@h uptime", "devbox", "bob@h:2222"],
    );
    app.ssh.home = Some(home.clone());
    let before = tree(&dot);
    let (remote0, lines0) = lists(&app, &state);
    let bob_lines: Vec<String> = lines0[..2].to_vec();

    crate::slash_tests::slash(&mut app, "/remote forget bob@h");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    let (title, msg, buttons, selected) = confirm(&app);
    assert_eq!(title, app.tf("rforget.title", &[("target", &"bob@h")]));
    assert!(msg.contains("bob@h /srv/p"), "{msg}");
    for l in &bob_lines {
        assert!(msg.contains(l.as_str()), "{l} named: {msg}");
    }
    for other in ["/srv/a", "devbox", "2222"] {
        assert!(!msg.contains(other), "{other} not named: {msg}");
    }
    assert!(msg.contains(app.t("rforget.ask_ssh")), "{msg}");
    assert_eq!(buttons.len(), 2);
    assert_eq!(selected, 1, "Cancel selected");
    answer(&mut app, 1);
    assert_eq!(
        lists(&app, &state),
        (remote0, lines0),
        "Cancel changes nothing"
    );

    crate::slash_tests::slash(&mut app, "/remote forget ssh://bob@H");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    answer(&mut app, 0);
    let (remote, lines) = lists(&app, &state);
    assert_eq!(remote, ["alice@h"]);
    assert_eq!(
        lines,
        ["devbox", "-p 2222 bob@h"],
        "bob@h:2222 is recorded as -p 2222 bob@h"
    );
    let done = app.tf("rforget.saved_done", &[("target", &"bob@h")]);
    assert!(notices(&app).contains(&done), "{}", notices(&app));
    assert_eq!(tree(&dot), before, "~/.ssh is untouched");
}

/// A target only in remote-recent and one only in ssh-recent are each forgotten from their
/// list; `/remote forget` with no word takes the highlighted saved target; a typed part that
/// is no saved target is the first row (nothing saved), the saved one is reached with Down.
#[test]
fn remote_forget_a_target_saved_in_one_list_only() {
    let d = tempfile::tempdir().unwrap();
    let mut app = saved_window(d.path(), &[("alice@h", "/srv/a")], &["devbox"]);
    crate::slash_tests::slash(&mut app, "/remote forget ");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    let (title, ..) = confirm(&app);
    assert_eq!(title, app.tf("rforget.title", &[("target", &"alice@h")]));
    answer(&mut app, 0);
    assert_eq!(
        lists(&app, d.path()),
        (Vec::<String>::new(), vec!["devbox".to_string()])
    );
    crate::slash_tests::slash(&mut app, "/remote forget dev");
    crate::slash_tests::key(&mut app, KeyCode::Down);
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    let (title, msg, ..) = confirm(&app);
    assert_eq!(title, app.tf("rforget.title", &[("target", &"devbox")]));
    assert!(msg.contains("devbox"), "{msg}");
    answer(&mut app, 0);
    assert_eq!(lists(&app, d.path()), (Vec::new(), Vec::new()));
}

/// A bad target is refused by the one target validator, a valid one with nothing saved says
/// so, and an empty list says nothing is saved; no question opens and nothing is written.
#[test]
fn remote_forget_refuses_a_bad_target_and_nothing_saved() {
    let d = tempfile::tempdir().unwrap();
    let mut app = saved_window(d.path(), &[("alice@h", "/srv/a")], &[]);
    crate::slash_tests::slash(&mut app, "/remote forget x;y");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    assert_eq!(
        crate::slash_tests::error(&app).as_deref(),
        Some(app.t("ssh.err_not_valid"))
    );
    assert!(app.dialog.is_none());
    crate::slash_tests::key(&mut app, KeyCode::Esc);
    crate::slash_tests::slash(&mut app, "/remote forget host.example");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    let none = app.tf("rforget.nothing_saved", &[("target", &"host.example")]);
    assert_eq!(crate::slash_tests::error(&app), Some(none));
    assert!(app.dialog.is_none());
    crate::slash_tests::key(&mut app, KeyCode::Esc);
    assert_eq!(lists(&app, d.path()).0, ["alice@h"]);
    let e = tempfile::tempdir().unwrap();
    let mut empty = saved_window(e.path(), &[], &[]);
    crate::slash_tests::slash(&mut empty, "/remote forget ");
    crate::slash_tests::key(&mut empty, KeyCode::Enter);
    assert_eq!(
        crate::slash_tests::error(&empty).as_deref(),
        Some(empty.t("rforget.none_saved"))
    );
}

/// `/remote fo` lists the `forget` word; Enter on it puts `/remote forget ` in the input and
/// never connects to what was typed.
#[test]
fn remote_forget_word_completes_from_the_remote_list() {
    let d = tempfile::tempdir().unwrap();
    let app = saved_window(d.path(), &[], &[]);
    let rows = crate::commands::slash::rows(&app, "/remote fo");
    let at = rows
        .iter()
        .position(|r| r.fill == "/remote forget ")
        .expect("the forget word is listed");
    assert!(rows[at].title.starts_with("forget  "), "{rows:?}");
    match crate::commands::slash::submit(app.lang(), "/remote fo", &rows, at) {
        crate::commands::slash::Submit::Fill(f) => assert_eq!(f, "/remote forget "),
        other => panic!("{other:?}"),
    }
    assert!(
        crate::commands::slash::rows(&app, "/remote x")
            .iter()
            .all(|r| r.fill != "/remote forget "),
        "only a start of the word lists it"
    );
}

/// A target with an open SSH place gets the full Forget question, from the list and when the
/// place opened while the saved-target question was up.
#[test]
fn remote_forget_a_target_with_an_open_place_gets_the_full_question() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let id = connect_place(&mut w, "bob@h");
    let rows = crate::commands::remote::forget_rows(&w.app, "bob");
    assert_eq!(values(&rows), ["", "bob@h"]);
    assert!(rows[1].1.contains(w.app.t("rforget.row_open")), "{rows:?}");
    crate::commands::remote::forget_slash(&mut w.app, "ssh://bob@H").unwrap();
    assert_eq!(forget_asked(&w.app), Some(id));
    answer(&mut w.app, 1);
    assert!(w.app.places.ssh(id).is_some(), "Cancel keeps the place");

    // A saved target, asked about before its place opens, answered after.
    let file = w.fake.state.path().join(recent::FILE);
    w.app.ssh.recent_file = Some(file);
    let srv = w.srv.path().to_path_buf();
    crate::commands::ssh::record(&mut w.app, "carol@h", srv);
    crate::commands::remote::forget_slash(&mut w.app, "carol@h").unwrap();
    let asked = w.app.dialog.take().expect("the saved-target question");
    assert!(matches!(
        &asked.action,
        DialogAction::RemoteForgetSaved { target } if target == "carol@h"
    ));
    let carol = connect_place(&mut w, "carol@h");
    crate::commands::dialog::answer(&mut w.app, asked, Outcome::Chosen(0));
    assert_eq!(
        forget_asked(&w.app),
        Some(carol),
        "the full question instead"
    );
    assert_eq!(ssh_lines(&w.app), ["carol@h"], "nothing went yet");
}

/// A recent file that cannot be rewritten: the notice says so (the window's list no longer
/// offers the target, as with the full forget).
#[test]
fn remote_forget_says_when_a_recent_file_cannot_be_rewritten() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::getuid().as_raw() == 0 {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    fs::create_dir_all(&state).unwrap();
    let mut app = saved_window(&state, &[("alice@h", "/srv/a")], &[]);
    fs::set_permissions(&state, fs::Permissions::from_mode(0o500)).unwrap();
    crate::commands::remote::forget_slash(&mut app, "alice@h").unwrap();
    answer(&mut app, 0);
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let failed = app.tf("rforget.recent_failed", &[("target", &"alice@h")]);
    assert!(notices(&app).contains(&failed), "{}", notices(&app));
    assert!(recent_hosts(&app).is_empty());
}

/// Enter on typed text that is no saved target never asks about another target that holds
/// the text (`web1` with `web10` saved, `h` with `bob@h`): a valid target says nothing is saved
/// for it, an invalid one is refused, and no question opens; the saved target stays a row
/// below, reached with Down.
#[test]
fn remote_forget_enter_on_a_typed_target_with_nothing_saved_asks_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut app = saved_window(d.path(), &[], &["web10", "bob@h"]);
    for (typed, saved) in [("web1", "web10"), ("h", "bob@h")] {
        let rows = crate::commands::remote::forget_rows(&app, typed);
        assert_eq!(values(&rows), ["", saved], "{typed}: {rows:?}");
        crate::slash_tests::slash(&mut app, &format!("/remote forget {typed}"));
        crate::slash_tests::key(&mut app, KeyCode::Enter);
        assert!(app.dialog.is_none(), "{typed}: no question");
        let none = app.tf("rforget.nothing_saved", &[("target", &typed)]);
        assert_eq!(crate::slash_tests::error(&app), Some(none), "{typed}");
        crate::slash_tests::key(&mut app, KeyCode::Esc);
    }
    crate::slash_tests::slash(&mut app, "/remote forget bob@");
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none(), "bob@: no question");
    assert_eq!(
        crate::slash_tests::error(&app).as_deref(),
        Some(app.t("ssh.err_not_valid"))
    );
    crate::slash_tests::key(&mut app, KeyCode::Esc);
    assert_eq!(lists(&app, d.path()).1, ["web10", "bob@h"], "nothing went");
    crate::slash_tests::slash(&mut app, "/remote forget web1");
    crate::slash_tests::key(&mut app, KeyCode::Down);
    crate::slash_tests::key(&mut app, KeyCode::Enter);
    let (title, ..) = confirm(&app);
    assert_eq!(title, app.tf("rforget.title", &[("target", &"web10")]));
}

/// `/remote fo…` lists the `forget` word first unless the typed text is a known host (a config
/// host or a recent remote workspace), so a bare Enter fills `/remote forget `; a config host
/// named `forget` keeps a row that opens it (`ssh://forget`), never the forget command.
#[test]
fn remote_forget_word_first_and_a_host_named_forget_stays_openable() {
    use crate::commands::slash::{Row, Submit, submit};
    let d = tempfile::tempdir().unwrap();
    let app = saved_window(d.path(), &[("fo", "/srv/f")], &[]);
    let as_rows = |rows: &[(String, String)]| -> Vec<Row> {
        (rows.iter())
            .map(|(v, l)| Row {
                title: l.clone(),
                detail: String::new(),
                fill: format!("/remote {v}"),
            })
            .collect()
    };
    let hosts = vec!["forget".to_string()];
    let rows = crate::commands::remote::rows(&app, "forg", &hosts);
    assert_eq!(rows[0].0, "forget ", "{rows:?}");
    let host = (rows.iter())
        .position(|(_, l)| l.ends_with(app.t("ssh.row_config")))
        .expect("the config host is listed");
    assert_eq!(rows[host].0, "ssh://forget");
    let list = as_rows(&rows);
    match submit(app.lang(), "/remote forg", &list, 0) {
        Submit::Fill(f) => assert_eq!(f, "/remote forget "),
        other => panic!("{other:?}"),
    }
    match submit(app.lang(), "/remote forg", &list, host) {
        Submit::Run(c, arg) => assert_eq!((c.name, arg.as_str()), ("remote", "ssh://forget")),
        other => panic!("{other:?}"),
    }
    // A typed known host keeps its row first: the recent `fo`, the config host `forg`.
    let rows = crate::commands::remote::rows(&app, "fo", &hosts);
    assert_eq!(rows[0].0, "fo", "{rows:?}");
    assert_eq!(rows.last().unwrap().0, "forget ");
    let rows = crate::commands::remote::rows(&app, "forg", &["forg".to_string()]);
    assert_eq!(rows[0].0, "forg", "{rows:?}");
    assert_eq!(rows.last().unwrap().0, "forget ");
}
