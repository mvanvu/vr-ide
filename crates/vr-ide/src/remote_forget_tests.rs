//! S15 (D126, spec P4 item 10, AC-S7): the clean-up of a forgotten SSH target. It removes what
//! vr-ide keeps of the place in the window (its place and section, its recovery copies, and the
//! helper on the server over the place's own link after the helper ended); `~/.ssh` and every
//! other place stay as they were.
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

use vr_remote::fs::RemoteFs;
use vr_remote::remote::LinkState;
use vr_remote::testkit;

use crate::app::App;
use crate::commands::terminal as term;
use crate::places::PlaceId;
use crate::remote_connect_tests::{Script, World, connect_to, run_until, world};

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

/// A connect to `target` through the fake (the master answers at once), the server
/// folder `/home/bob/proj` opened; the new place.
fn connect_place(w: &mut World, target: &str) -> PlaceId {
    let before = w.app.places.all().len();
    connect_to(&mut w.app, target).unwrap();
    run_until(&mut w.app, "the SSH place", |a| {
        a.places.all().len() > before
    });
    w.app.places.all().last().unwrap().id()
}

/// A recovery copy of an unsaved buffer of place `id` (named as `recovery` names it).
fn copy_of(app: &App, id: PlaceId, dir: &Path, name: &str) -> PathBuf {
    let prefix = app.places.ssh(id).expect("the place").recovery_prefix();
    let p = dir.join(format!("20260101T000000Z-{prefix}@proj+{name}"));
    fs::write(&p, "unsaved text").unwrap();
    p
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

/// AC-S7: after the forget the place and its section are gone, its recovery copy is deleted
/// and its helper uninstalled; LOCAL's recovery copy and another server's copy stay.
#[test]
fn forget_removes_every_vr_ide_record_of_the_target() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    // vr-ide owns its master: the plan makes its control folder under `<state>/cm/`.
    w.fake.owned_cm.store(true, Ordering::Relaxed);
    let bob = connect_place(&mut w, "bob@h");
    let state = w.fake.state.path().to_path_buf();
    let cm = state.join("cm");
    assert_eq!(
        fs::read_dir(&cm).unwrap().count(),
        1,
        "bob@h's control folder"
    );
    let rec = state.join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let mine = copy_of(&w.app, bob, &rec, "main.rs");
    let local = rec.join("20260101T000000Z-proj+a.txt");
    let other = rec.join("20260101T000000Z-ssh-other-0123456789abcdef@proj+x.rs");
    for f in [&local, &other] {
        fs::write(f, "kept").unwrap();
    }
    assert!(crate::remote::forget::cleanup(&mut w.app, bob));
    settle_forget(&mut w.app);

    assert!(w.app.places.all().is_empty(), "the place is gone");
    assert!(w.app.explorer.sections.is_empty(), "its section is gone");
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
    let removed = w
        .app
        .tf("ssh_conn.rm_helper_removed", &[("name", &"bob@h")]);
    assert!(said.contains(&removed), "{said}");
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
    w.app.recovery_dir = Some(state.join("recovery"));
    let id = connect_place(&mut w, "bob@h");
    let copy = copy_of(&w.app, id, &state.join("recovery"), "a.rs");
    let before = tree(&dot);
    let state_before = tree(&state);
    assert!(crate::remote::forget::cleanup(&mut w.app, id));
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
    let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &"bob@h"), ("dir", &"/opt/h")];
    assert_eq!(
        tf(Lang::En, "ssh_conn.rm_helper_in_use", &a),
        "bob@h: a vr-server is still running there: another vr-ide, or this place's helper \
         still shutting down; the helper was left in place in /opt/h"
    );
    assert_eq!(
        tf(Lang::Vi, "ssh_conn.rm_helper_in_use", &a),
        "bob@h: vẫn còn một vr-server đang chạy ở đó: một vr-ide khác, hoặc chương trình trợ \
         giúp của nơi này vẫn đang tắt; chương trình trợ giúp được giữ nguyên ở /opt/h"
    );
}

/// AC-S7: the clean-up deletes the place's own recovery copies and says how many; a place not
/// in the window is not cleaned up (nothing happens).
#[test]
fn forget_cleanup_deletes_the_place_recovery_copies() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let id = connect_place(&mut w, "bob@h");
    let copy = copy_of(&w.app, id, &rec, "main.rs");
    assert!(crate::remote::forget::cleanup(&mut w.app, id));
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(id).is_none(), "the place is gone");
    assert!(!copy.exists(), "its copy is deleted");
    let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &"bob@h"), ("n", &1)];
    let deleted = w.app.tf("ssh_conn.rm_recovery_done_one", &a);
    assert!(notices(&w.app).contains(&deleted), "{}", notices(&w.app));
    w.app.notices.clear();
    assert!(!crate::remote::forget::cleanup(&mut w.app, id));
    assert!(w.app.notices.is_empty(), "{}", notices(&w.app));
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
    assert!(crate::remote::forget::cleanup(&mut w.app, id));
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
    let removed = w
        .app
        .tf("ssh_conn.rm_helper_removed", &[("name", &"bob@h")]);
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
        assert!(crate::remote::forget::cleanup(&mut w.app, id));
        settle_forget(&mut w.app);
        assert_eq!(w.fake.uninstalls.lock().unwrap().len(), 1);
        let a: [(&str, &dyn std::fmt::Display); 2] =
            [("name", &"bob@h"), ("dir", &"~/.vr-ide-server")];
        // Literal keys, so the i18n call-site scan sees both.
        let (key, said) = if in_use {
            ("in_use", w.app.tf("ssh_conn.rm_helper_in_use", &a))
        } else {
            ("failed", w.app.tf("ssh_conn.rm_helper_failed", &a))
        };
        let removed = w
            .app
            .tf("ssh_conn.rm_helper_removed", &[("name", &"bob@h")]);
        let all = notices(&w.app);
        assert!(
            all.contains(&said) && !all.contains(&removed),
            "{key}: {all}"
        );
    }
}

/// AC-S7 "a running vr-ide window of another place is untouched": forgetting bob@h leaves a
/// place on another server live, with its section and recovery copy; only one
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
    let bob_copy = copy_of(&w.app, bob, &rec, "main.rs");
    let alice_copy = copy_of(&w.app, alice, &rec, "web.rs");
    assert!(crate::remote::forget::cleanup(&mut w.app, bob));
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(bob).is_none());
    assert!(w.app.places.ssh(alice).is_some_and(|s| s.is_live()));
    assert_eq!(r.state(), LinkState::Connected, "the other helper runs on");
    assert!(w.app.explorer.section(alice).is_some());
    assert!(!bob_copy.exists());
    assert!(alice_copy.exists(), "the other place's copy stays");
    assert_eq!(w.fake.uninstalls.lock().unwrap().len(), 1);
    assert!(!notices(&w.app).contains("alice@h2"), "{}", notices(&w.app));
}

/// Two targets reaching the same server (the same helper install id): forgetting one keeps the
/// helper the other uses and that server's recovery copies (they cannot be told apart), and a
/// notice says why.
#[test]
fn forget_keeps_the_helper_a_place_on_the_same_server_uses() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let rec = w.fake.state.path().join("recovery");
    fs::create_dir_all(&rec).unwrap();
    w.app.recovery_dir = Some(rec.clone());
    let bob = connect_place(&mut w, "bob@h");
    let alice = connect_place(&mut w, "alice@h");
    let copy = copy_of(&w.app, bob, &rec, "main.rs");
    assert!(crate::remote::forget::cleanup(&mut w.app, bob));
    settle_forget(&mut w.app);
    assert!(w.app.places.ssh(bob).is_none());
    assert!(w.app.places.ssh(alice).is_some_and(|s| s.is_live()));
    assert!(
        w.fake.uninstalls.lock().unwrap().is_empty(),
        "the shared helper stays"
    );
    assert!(copy.exists(), "that server's copies stay");
    let said = w.app.tf(
        "ssh_conn.rm_helper_shared",
        &[("name", &"bob@h"), ("other", &"alice@h")],
    );
    assert!(notices(&w.app).contains(&said), "{}", notices(&w.app));
}
