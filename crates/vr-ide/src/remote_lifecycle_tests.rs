//! R29a on places (S10a2): an SSH place's files after the connect. The remote wording of a
//! modified tab whose server file was deleted (AC-R8), the event loop staying awake while a
//! server file call is out, and a server path never resolved on this disk by the configuration
//! check (SEC-R8, AC-R17). Every test name starts with `remote_lifecycle_`.
//!
//! The old remote window's lifecycle (title tag, window status segment, window link events,
//! `remote.disconnect` going local, the window's session section) left with that window
//! (S10a2, D151); S10b rebuilds the per-place close, segment and drop rows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::{Terminal, backend::TestBackend};
use vr_core::motion;
use vr_remote::fs::RemoteFs;
use vr_remote::testkit::{self, ServerHandle};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::places::PlaceId;
use crate::remote::lifecycle;
use crate::ui::dialog::DialogWidget;

const TARGET: &str = "bob@h";
/// What the test helper says its host is: never shown (SEC-R21).
const SERVER_HOST: &str = "evil-host";

struct Fixture {
    _tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    handle: ServerHandle,
    place: PlaceId,
    /// The server folder's path (on this disk only the decoy).
    local: PathBuf,
    /// The same folder on the "server".
    server: PathBuf,
}

/// A window with no LOCAL folder and SSH place [`TARGET`] on `ws`; the server folder holds
/// `files`.
fn window(files: &[(&str, &str)]) -> (App, Fixture) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let local = base.join("ws");
    let prefix = base.join("srv");
    let server = prefix.join(local.strip_prefix("/").unwrap());
    fs::create_dir_all(&local).unwrap();
    fs::create_dir_all(&server).unwrap();
    for (name, body) in files {
        fs::write(server.join(name), body).unwrap();
    }
    let install = tempfile::tempdir().unwrap();
    let (r, handle) = testkit::remote_with_info(
        install.path(),
        Some(&prefix),
        testkit::session_options(),
        |info| info.host = SERVER_HOST.into(),
    );
    let rfs = RemoteFs::new(r.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    let mut app = crate::app_tests::empty_app();
    app.recovery_dir = Some(base.join("recovery"));
    let place = crate::app_tests::ssh_place(&mut app, TARGET, r, rfs, vec![local.clone()]);
    (
        app,
        Fixture {
            _tmp: tmp,
            _install: install,
            handle,
            place,
            local,
            server,
        },
    )
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn settle(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        app.drain_ws_job();
        if done(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; notices:\n{}",
            notices(app)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn open(app: &mut App, p: &Path) {
    app.run_command("file.open", CmdArgs::Path(p.to_path_buf()));
    settle(app, "the open", |a| crate::place_jobs::pending(a) == 0);
}

fn append(app: &mut App, s: &str) {
    let doc = app.active_doc_mut().unwrap();
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

fn status_row(app: &mut App, w: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    let buf = t.backend().buffer();
    (0..buf.area.width)
        .map(|x| buf[(x, 23)].symbol().to_string())
        .collect()
}

// ---- deleted on the server (AC-R8 wording) ----------------------------------------------------

#[test]
fn remote_lifecycle_modified_tab_whose_server_file_was_deleted_names_the_server() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    let p = fx.local.join("a.txt");
    open(&mut app, &p);
    assert_eq!(app.views[app.active].place, fx.place);
    append(&mut app, "mine\n");
    fs::remove_file(fx.server.join("a.txt")).unwrap();
    crate::place_jobs::recheck_at(&mut app, fx.place, &p, false);
    settle(&mut app, "the question", |a| a.dialog.is_some());
    let Some(DialogWidget::Confirm(d)) = app.dialog.as_ref().map(|d| &d.widget) else {
        panic!("a confirm dialog");
    };
    assert_eq!(d.title, "File Deleted on bob@h");
    assert!(d.message.contains("was deleted on bob@h"), "{}", d.message);
    assert!(!d.message.contains("on disk"), "{}", d.message);
    assert!(!d.message.contains(SERVER_HOST), "{}", d.message);
    assert_eq!(
        d.selected, 2,
        "Keep: the question writes nothing by default"
    );
    app.dialog = None;
    let status = status_row(&mut app, 120);
    assert!(status.contains("[deleted on server]"), "{status:?}");
    assert!(fs::metadata(&p).is_err(), "nothing written on this disk");
}

#[test]
fn remote_lifecycle_kept_notices_name_the_place_and_stay_unchanged_locally() {
    let (app, fx) = window(&[]);
    assert_eq!(
        lifecycle::kept_notice(&app, fx.place, "a.txt", true),
        "a.txt was deleted on bob@h; the buffer is kept"
    );
    assert_eq!(
        lifecycle::kept_notice(&app, fx.place, "a.txt", false),
        "a.txt changed on bob@h; your unsaved changes are kept"
    );
    // LOCAL's own files in the same window keep the disk wording.
    assert_eq!(
        lifecycle::kept_notice(&app, PlaceId::LOCAL, "a.txt", true),
        "a.txt was deleted on disk; the buffer is kept"
    );
    assert_eq!(
        lifecycle::kept_notice(&app, PlaceId::LOCAL, "a.txt", false),
        "a.txt changed on disk; your unsaved changes are kept"
    );
    assert!(lifecycle::deleted_wording(&app, PlaceId::LOCAL, "a.txt").is_none());
}

// ---- disconnect before S10b's per-place close -------------------------------------------------

/// `remote.disconnect` while an SSH place is connected names that place, says closing it
/// arrives later and closes nothing; it never says the window is not connected (in en and vi).
/// A window with no SSH place still says it is not connected.
#[test]
fn remote_lifecycle_disconnect_names_the_connected_place_and_closes_nothing() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let (mut app, fx) = window(&[]);
        app.settings.language = lang;
        app.notices.clear();
        app.run_command("remote.disconnect", CmdArgs::None);
        let said = notices(&app);
        let later = app.tf("rleave.close_later", &[("target", &TARGET)]);
        assert!(said.contains(&later), "{lang:?}: {said}");
        assert!(said.contains(TARGET), "{lang:?}: {said}");
        assert!(
            !said.contains(app.t("rleave.not_remote")),
            "{lang:?}: {said}"
        );
        assert!(app.places.ssh(fx.place).is_some_and(|s| s.is_live()));
        let mut local = crate::app_tests::empty_app();
        local.settings.language = lang;
        local.run_command("remote.disconnect", CmdArgs::None);
        assert!(
            notices(&local).contains(local.t("rleave.not_remote")),
            "{lang:?}: {}",
            notices(&local)
        );
    }
}

/// Close on a section (the per-place entry) names the place in en and vi and leaves it
/// connected.
#[test]
fn remote_lifecycle_close_place_asking_names_the_place_and_keeps_it_connected() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let (mut app, fx) = window(&[]);
        app.settings.language = lang;
        app.notices.clear();
        lifecycle::close_place_asking(&mut app, fx.place);
        let said = notices(&app);
        let later = app.tf("rleave.close_later", &[("target", &TARGET)]);
        assert!(
            said.contains(&later) && said.contains(TARGET),
            "{lang:?}: {said}"
        );
        assert!(
            !said.contains(app.t("rleave.not_remote")),
            "{lang:?}: {said}"
        );
        assert!(app.places.ssh(fx.place).is_some_and(|s| s.is_live()));
    }
}

// ---- the loop stays awake for server calls (R23 rider) ----------------------------------------

#[test]
fn remote_lifecycle_busy_counts_place_jobs() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    assert!(!crate::remote::busy(&app));
    fx.handle.cut();
    app.run_command("file.open", CmdArgs::Path(fx.local.join("a.txt")));
    assert!(crate::place_jobs::pending(&app) > 0);
    assert!(crate::remote::busy(&app), "a server call is out");
    fx.handle.heal();
    settle(&mut app, "the open", |a| crate::place_jobs::pending(a) == 0);
    assert!(!crate::remote::busy(&app));
}

// ---- config_reload per place: a server path is never resolved on this disk (SEC-R8) -----------

/// The configuration check of a path of an SSH place answers "not one" before any call on this
/// disk, even when the same path here is a link to the settings file: closing the server tab
/// and a server watch event on that path read nothing. LOCAL still resolves its links.
#[test]
fn remote_lifecycle_config_check_refuses_an_ssh_place_before_any_disk_call() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    let cfg = tempfile::tempdir().unwrap();
    let cfg_dir = cfg.path().canonicalize().unwrap();
    let settings = cfg_dir.join("settings.toml");
    fs::write(&settings, "").unwrap();
    app.config_dir = Some(cfg_dir.clone());
    // The server path also exists on this disk, as a link to settings.toml: resolving it here
    // (a local readlink of the server path) would call it the settings file.
    let p = fx.local.join("a.txt");
    std::os::unix::fs::symlink(&settings, &p).unwrap();
    assert!(
        !app.is_config_file(fx.place, &p),
        "a server path is not resolved locally"
    );
    assert!(
        app.is_config_file(PlaceId::LOCAL, &p),
        "the same path of LOCAL is resolved and is one"
    );
    assert!(
        !app.is_config_file(fx.place, &settings),
        "not even the settings path itself, on a server"
    );
    open(&mut app, &p);
    assert_eq!(app.views[0].place, fx.place);
    let before = app.settings.language;
    app.close_doc(0);
    assert!(app.docs.is_empty());
    // A server watch event on that path does not read the settings either.
    fs::write(&settings, "language = \"vi\"\n").unwrap();
    app.apply_place_event(fx.place, vr_core::FsEvent::Modified(p.clone()));
    assert_eq!(
        app.settings.language, before,
        "nothing was read through the link"
    );
    // A local window still resolves links to its configuration files (T24 unchanged).
    let dir = tempfile::tempdir().unwrap();
    let (local, _) = test_app(dir.path());
    let mut local = local;
    local.config_dir = Some(cfg_dir.clone());
    let link = dir.path().canonicalize().unwrap().join("link.toml");
    std::os::unix::fs::symlink(&settings, &link).unwrap();
    assert!(local.is_config_file(PlaceId::LOCAL, &link));
}
