//! The life of each SSH place (R29 on places, S10a2 and S10b): an SSH place's files after the
//! connect (the deleted-on-server wording, AC-R8; the loop staying awake for server calls; a
//! server path never resolved on this disk by the configuration check, SEC-R8, AC-R17), and the
//! per-place lifecycle: closing one place by its SSH tab, its section or `remote.disconnect`
//! (AC-S3, SEC-S4, SEC-S7), a drop shown only by that place (AC-S4), its login opened again
//! (AC-R13) and queued behind a connect (plan ssh-ws §2 m3), the next connect of a dropped
//! place's target filling that place, and the quit naming every place's files.
//!
//! No test runs ssh or touches `~/.ssh`: the connect tests use the fake backend of
//! `remote_connect_tests`, and the ControlPath case a shim in place of ssh. Every program a
//! test starts ends with the test, failing or not ([`Tied`]).

use std::fs;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend};
use vr_core::motion;
use vr_remote::error::ConnectError;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, RemoteEvent};
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};
use vr_term::TermStatus;

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::commands::terminal::{self as term, TermRole, TermTab};
use crate::places::{PlaceId, SshState};
use crate::remote::connect::{Link, Stage};
use crate::remote::lifecycle::{self, Leave, Tone};
use crate::remote_connect_tests::{Script, key, stage_is};
use crate::remote_connect_wiring_tests::{World, pick, run_until, world};
use crate::ui::dialog::{DialogWidget, Outcome};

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
    // Only bounds a run that never settles: a loaded machine may need far more than usual.
    let deadline = Instant::now() + Duration::from_secs(30);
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

// ---- remote.disconnect and the close question per place (AC-S3, AC-R16) ------------------------

/// `remote.disconnect` closes the active SSH place (nothing of it open: nothing is asked) and
/// names it, in en and vi; LOCAL stays. With LOCAL active it takes the window's only SSH place;
/// with several it closes none and names them; a window with none says it is not connected.
#[test]
fn remote_lifecycle_disconnect_closes_the_command_place_only() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        app.settings.language = lang;
        app.notices.clear();
        app.run_command("remote.disconnect", CmdArgs::None);
        assert!(
            app.dialog.is_none(),
            "{lang:?}: nothing of the place is open"
        );
        assert!(app.places.ssh(fx.place).is_none(), "{lang:?}: closed");
        assert!(app.explorer.sections.is_empty(), "{lang:?}");
        let closed = app.tf("rleave.closed", &[("target", &TARGET)]);
        assert!(
            notices(&app).contains(&closed),
            "{lang:?}: {}",
            notices(&app)
        );
        let mut local = crate::app_tests::empty_app();
        local.settings.language = lang;
        local.run_command("remote.disconnect", CmdArgs::None);
        assert!(
            notices(&local).contains(local.t("rleave.not_remote")),
            "{lang:?}: {}",
            notices(&local)
        );
    }
    // LOCAL active and two SSH places: none is picked for the user; both stay.
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    let other = app.places.test_add("alice@h");
    crate::commands::explorer::sync_places(&mut app);
    app.places.last = PlaceId::LOCAL;
    app.focus = Focus::Editor;
    app.notices.clear();
    app.run_command("remote.disconnect", CmdArgs::None);
    let pick_one = app.tf("rleave.pick_place", &[("targets", &"bob@h, alice@h")]);
    assert_eq!(notices(&app), pick_one);
    assert!(app.places.ssh(fx.place).is_some() && app.places.ssh(other).is_some());
    // The disconnected one active: it closes alone, the live one stays connected.
    app.places.last = other;
    app.run_command("remote.disconnect", CmdArgs::None);
    assert!(app.places.ssh(other).is_none());
    assert!(app.places.ssh(fx.place).is_some_and(|s| s.is_live()));
}

/// Closing a place with an unsaved server file asks Save all / Discard / Cancel (Cancel
/// selected) naming the file; Cancel keeps everything; Discard keeps the text in the recovery
/// folder, then the place closes, and a LOCAL tab of the same name stays open and modified.
#[test]
fn remote_lifecycle_close_with_an_unsaved_server_file_asks_and_keeps_it_in_recovery() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    let local_dir = tempfile::tempdir().unwrap();
    let local_file = local_dir.path().canonicalize().unwrap().join("a.txt");
    fs::write(&local_file, "local\n").unwrap();
    // The server file first: a typed path goes to the active document's place.
    open(&mut app, &fx.local.join("a.txt"));
    assert_eq!(app.views[app.active].place, fx.place);
    append(&mut app, "server\n");
    app.open_path(&local_file).unwrap();
    append(&mut app, "mine\n");
    lifecycle::close_place_asking(&mut app, fx.place);
    assert_eq!(leave_asked(&app), Some(Leave::Place(fx.place)));
    let (title, message, buttons, selected) = confirm(&app);
    assert_eq!(title, "Disconnect from bob@h");
    assert!(message.contains("1 unsaved file (a.txt)"), "{message}");
    assert_eq!(buttons, ["Save all", "Discard", "Cancel"]);
    assert_eq!(selected, 2, "Cancel first");
    answer(&mut app, 2);
    assert!(app.places.ssh(fx.place).is_some_and(|s| s.is_live()));
    assert_eq!(app.docs.len(), 2);
    lifecycle::close_place_asking(&mut app, fx.place);
    answer(&mut app, 1);
    assert!(app.places.ssh(fx.place).is_none(), "{}", notices(&app));
    assert_eq!(app.docs.len(), 1, "the server tab closed");
    assert!(app.views[0].place.is_local());
    assert!(app.docs[0].is_modified(), "the LOCAL edit stays");
    let kept: Vec<String> = fs::read_dir(app.recovery_dir.clone().unwrap())
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap_or_default())
        .collect();
    assert!(
        kept.iter().any(|t| t.contains("server\n")),
        "the server text is in the recovery folder: {kept:?}"
    );
    assert!(
        !kept.iter().any(|t| t.contains("mine\n")),
        "the LOCAL tab is not discarded: {kept:?}"
    );
    assert_eq!(fs::read_to_string(fx.server.join("a.txt")).unwrap(), "a\n");
}

/// The quit question names every place's unsaved files, a server file by its target and its
/// path within that place's folder; LOCAL's by its own path.
#[test]
fn remote_lifecycle_quit_names_the_unsaved_files_of_every_place() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    let local_dir = tempfile::tempdir().unwrap();
    let local_file = local_dir.path().canonicalize().unwrap().join("b.txt");
    fs::write(&local_file, "local\n").unwrap();
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "server\n");
    app.open_path(&local_file).unwrap();
    append(&mut app, "mine\n");
    app.run_command("app.quit", CmdArgs::None);
    // The place's `SSH: bob@h` shell runs: the terminals are asked about first.
    if matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::QuitTerminals)
    ) {
        answer(&mut app, 0);
    }
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::Quit)
    ));
    let (_, message, _, _) = confirm(&app);
    assert!(message.contains("bob@h: a.txt"), "{message}");
    assert!(message.contains("b.txt"), "{message}");
    assert!(!message.contains(SERVER_HOST), "{message}");
    assert!(
        !message.contains(&fx.local.join("a.txt").display().to_string()),
        "a server file is never named as a path of this machine: {message}"
    );
}

/// The reconnect of a place reached another server: the question names that place, Keep open
/// selected; Disconnect closes that place only.
#[test]
fn remote_lifecycle_not_the_same_server_asks_about_its_place_only() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    let other = app.places.test_add("alice@h");
    lifecycle::apply(
        &mut app,
        fx.place,
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
    );
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::RemoteNotSame(p)) if *p == fx.place
    ));
    let (title, message, _, selected) = confirm(&app);
    assert_eq!(title, "Not the Same Server");
    assert!(
        message.contains("bob@h") && !message.contains("alice@h"),
        "{message}"
    );
    assert_eq!(selected, 1, "Keep open first");
    answer(&mut app, 0);
    assert!(app.places.ssh(fx.place).is_none());
    assert!(app.places.ssh(other).is_some());
}

/// A place whose supervisor gave up shows its section disconnected (its link and documents
/// stay); `remote.retry` starts one more cycle of that link.
#[test]
fn remote_lifecycle_a_given_up_place_shows_disconnected_and_retries() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    {
        let SshState::Live(live) = &mut app.places.ssh_mut(fx.place).unwrap().state else {
            panic!("live");
        };
        let fs = live.server.clone().unwrap();
        let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
        live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    }
    fx.handle.kill();
    let reason = app.tf(
        "rlife.why_gave_up",
        &[("n", &vr_remote::supervisor::MAX_TRIES)],
    );
    let target = TARGET.to_string();
    let gave_up = app.tf(
        "rleave.failed_retry",
        &[("target", &target), ("reason", &reason)],
    );
    settle(&mut app, "the give-up", |a| notices(a).contains(&gave_up));
    let section = app.explorer.section(fx.place).expect("the section stays");
    assert!(!section.live, "shown disconnected");
    assert!(
        app.places.ssh(fx.place).is_some_and(|s| s.is_live()),
        "the link stays"
    );
    app.notices.clear();
    app.run_command("remote.retry", CmdArgs::None);
    let retrying = app.tf("rleave.retrying", &[("target", &TARGET)]);
    assert!(notices(&app).contains(&retrying), "{}", notices(&app));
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

// ---- harness of the per-place lifecycle --------------------------------------------------------

/// A window whose programs (login stand-ins, server shells, supervisors) end with the test,
/// failing or not (COST-39): the window's close runs on drop.
struct TiedApp(App);

impl Drop for TiedApp {
    fn drop(&mut self) {
        crate::remote::shutdown(&mut self.0);
        term::shutdown(&mut self.0);
    }
}

impl Deref for TiedApp {
    type Target = App;
    fn deref(&self) -> &App {
        &self.0
    }
}

impl DerefMut for TiedApp {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.0
    }
}

/// [`TiedApp`] for a window of the fake connect backend.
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

/// What the open close question is about.
fn leave_asked(app: &App) -> Option<Leave> {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::RemoteLeave(l)) => Some(*l),
        _ => None,
    }
}

/// Button `b` of the open question.
fn answer(app: &mut App, b: usize) {
    let d = app.dialog.take().expect("a question");
    crate::commands::dialog::answer(app, d, Outcome::Chosen(b));
}

/// Waits up to 10 s for `done`.
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether process `pid` still exists (not yet reaped).
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Every wait passes at once (the supervisor runs its whole retry ladder).
struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

/// Passes the first wait when `first`, then holds every wait until the supervisor stops: the
/// link stays in the state it reached (reconnecting, or waiting for a login).
struct Hold {
    first: bool,
}

impl Clock for Hold {
    fn wait(&mut self, _: Duration, stop: &Stop) {
        if std::mem::take(&mut self.first) {
            return;
        }
        stop.wait(Duration::from_secs(30));
    }
}

/// Every reconnect launch fails with an error worth retrying, so the supervisor gives up.
struct NeverBack;

impl Connector for NeverBack {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        Attempt {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }
}

/// The ssh master is gone: the supervisor asks for a login.
struct NoMaster;

impl Connector for NoMaster {
    fn master_alive(&mut self) -> bool {
        false
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        Attempt {
            result: Err(ConnectError::MasterGone),
            installed: false,
        }
    }
}

/// Gives place `id` a reconnect supervisor over the fake ssh master (gone) and `clock`.
fn supervise(app: &mut App, id: PlaceId, clock: Hold) {
    let SshState::Live(live) = &mut app.places.ssh_mut(id).expect("the place").state else {
        panic!("a live place");
    };
    let fs = live.server.clone().expect("a connected place");
    let sup = Supervisor::start(fs, Box::new(NoMaster), Box::new(clock));
    live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
}

/// The login ssh the fake starts in place of ssh: runs until hung up.
fn sleeping_login(w: &World) {
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec!["-c".into(), "sleep 30".into()],
    ));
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

/// [`connect_place`] through the visible login: the place keeps that login out of view.
fn connect_with_login(w: &mut World, target: &str) -> PlaceId {
    let before = w.app.places.all().len();
    w.fake.alive.store(false, Ordering::Relaxed);
    crate::commands::remote::slash(&mut w.app, target).unwrap();
    run_until(&mut w.app, "the login tab", |a| {
        stage_is(a, |s| matches!(s, Stage::Login))
            && a.terminal.tabs.iter().any(|t| t.connect_login.is_some())
    });
    w.fake.alive.store(true, Ordering::Relaxed);
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| {
        a.places.all().len() > before
    });
    let id = w.app.places.all().last().unwrap().id();
    assert!(w.app.places.ssh(id).unwrap().login_tab.is_some());
    id
}

fn link_state(app: &App, id: PlaceId) -> Option<LinkState> {
    app.places
        .ssh(id)
        .and_then(|s| s.live())
        .map(|l| l.remote.state())
}

fn remote_of(app: &App, id: PlaceId) -> vr_remote::remote::Remote {
    app.places.ssh(id).unwrap().live().unwrap().remote.clone()
}

/// The index of place `id`'s `SSH:` tab.
fn main_tab(app: &App, id: PlaceId) -> usize {
    (app.terminal.tabs.iter())
        .position(|t| t.role() == TermRole::SshMain(id))
        .expect("the place's SSH tab")
}

/// The login tab opened again for place `id`, if one is in the panel.
fn relogin(app: &App, id: PlaceId) -> Option<&TermTab> {
    app.terminal.tabs.iter().find(|t| t.login_of == Some(id))
}

fn login_pid(app: &App, id: PlaceId) -> u32 {
    (app.places.ssh(id).unwrap().login_tab.as_ref())
        .and_then(|t| t.pid())
        .expect("the place's hidden login runs")
}

// ---- close one place (AC-S3, SEC-S4, SEC-S7) -------------------------------------------------

/// AC-S3: closing the SSH tab asks first while another server terminal of the place runs
/// (Cancel selected; Cancel keeps all); Disconnect closes the place's tabs, its section and its
/// link, and the local terminal, folder and recent lists are untouched.
#[test]
fn close_ssh_tab_disconnects_place_only() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let roots = w.app.workspace.paths();
    w.app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    term::new_terminal(&mut w.app);
    let id = connect_place(&mut w, "bob@h");
    // A second terminal of the place starts on its server.
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = main_tab(&w.app, id);
    term::new_terminal(&mut w.app);
    let places: Vec<PlaceId> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    assert_eq!(places, vec![PlaceId::LOCAL, id, id]);
    let closes = w.fake.closes.load(Ordering::Relaxed);
    let i = main_tab(&w.app, id);
    term::close_tab_asking(&mut w.app, i);
    assert_eq!(leave_asked(&w.app), Some(Leave::Place(id)));
    let (title, message, buttons, selected) = confirm(&w.app);
    assert_eq!(title, "Disconnect from bob@h");
    assert!(message.contains("1 remote terminal"), "{message}");
    assert_eq!(buttons, ["Disconnect", "Cancel"]);
    assert_eq!(selected, 1, "Cancel first");
    answer(&mut w.app, 1);
    assert!(w.app.places.ssh(id).is_some_and(|s| s.is_live()));
    assert_eq!(w.app.terminal.tabs.len(), 3, "Cancel closes nothing");
    let i = main_tab(&w.app, id);
    term::close_tab_asking(&mut w.app, i);
    answer(&mut w.app, 0);
    assert!(w.app.places.ssh(id).is_none(), "the place is closed");
    let left: Vec<(PlaceId, bool)> = (w.app.terminal.tabs.iter())
        .map(|t| (t.place(), t.running()))
        .collect();
    assert_eq!(
        left,
        vec![(PlaceId::LOCAL, true)],
        "the local shell runs on"
    );
    assert!(w.app.explorer.sections.is_empty(), "its section is gone");
    assert_eq!(w.app.workspace.paths(), roots, "the local folder stays");
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        w.fake.closes.load(Ordering::Relaxed),
        closes + 1,
        "its link closed"
    );
    let closed = w.app.tf("rleave.closed", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&closed), "{}", notices(&w.app));
}

/// SEC-S4, SEC-S7: two hosts connected at once; closing one ends its helper, its link (one
/// close of the backend) and its own login ssh, while the other host's link, login and tab
/// run on untouched.
#[test]
fn disconnect_one_of_two_hosts_leaves_other() {
    let mut w = Tied(world(false, vec![Script::Ok, Script::Ok]));
    sleeping_login(&w);
    let a = connect_with_login(&mut w, "bob@h");
    let b = connect_with_login(&mut w, "alice@h");
    let (pid_a, pid_b) = (login_pid(&w.app, a), login_pid(&w.app, b));
    let (remote_a, remote_b) = (remote_of(&w.app, a), remote_of(&w.app, b));
    let closes = w.fake.closes.load(Ordering::Relaxed);
    w.app.notices.clear();
    lifecycle::close_place_asking(&mut w.app, a);
    assert!(
        w.app.dialog.is_none(),
        "nothing of bob@h is open: nothing is asked"
    );
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        w.fake.closes.load(Ordering::Relaxed),
        closes + 1,
        "only bob@h's link is closed"
    );
    assert_eq!(remote_a.state(), LinkState::Closed, "bob@h's helper ended");
    assert_eq!(remote_b.state(), LinkState::Connected);
    wait_until("bob@h's login ssh to end", || !alive(pid_a));
    assert!(alive(pid_b), "alice@h's login runs on");
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, vec![b]);
    let sections: Vec<PlaceId> = w.app.explorer.sections.iter().map(|s| s.place).collect();
    assert_eq!(sections, vec![b]);
    assert!(w.app.terminal.tabs.iter().all(|t| t.place() == b));
    assert!(w.app.terminal.tabs[main_tab(&w.app, b)].running());
    let said = notices(&w.app);
    let closed = w.app.tf("rleave.closed", &[("target", &"bob@h")]);
    assert!(said.contains(&closed), "{said}");
    assert!(!said.contains("alice@h"), "{said}");
}

/// m1: with the user's own ControlPath vr-ide sends no `ssh -O exit` (the master is the
/// user's); only vr-ide's own login ssh of the place ends. With vr-ide's own master the close
/// sends `-O exit` and its socket folder goes. A shim stands in for ssh and logs each run.
#[test]
fn user_controlpath_no_o_exit() {
    for owned in [false, true] {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().canonicalize().unwrap();
        let log = state.join("ssh.log");
        let shim = state.join("ssh");
        fs::write(
            &shim,
            format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
        )
        .unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        let cm = ControlMaster::plan(&state, None, !owned).unwrap();
        assert_eq!(cm.owned(), owned);
        let socket_dir = cm.socket().and_then(|s| s.parent()).map(Path::to_path_buf);
        let link = Link {
            ep: SshEndpoint {
                ssh: shim.clone(),
                target: vec!["bob@h".into()],
                path_env: "/usr/bin:/bin".into(),
                env_remove: Vec::new(),
                cwd: state.clone(),
            },
            cm,
            forward_agent: false,
        };
        // vr-ide's own login ssh of the place: a stand-in that runs until hung up.
        let output = Arc::new(AtomicBool::new(false));
        let login = term::spawn_link_login(
            &app,
            &output,
            Path::new("/bin/sh"),
            vec!["-c".into(), "sleep 30".into()],
            &state,
            Default::default(),
            vec![("PATH".into(), "/usr/bin:/bin".into())],
        )
        .expect("the login stand-in");
        term::push_tab(
            &mut app,
            login,
            PathBuf::from("/bin/sh"),
            output,
            None,
            false,
        );
        let last = app.terminal.tabs.len() - 1;
        let login = term::take_tab(&mut app, last).unwrap();
        let pid = login.pid().expect("a pid");
        {
            let ws = app.places.ssh_mut(fx.place).unwrap();
            ws.login_tab = Some(login);
            let SshState::Live(live) = &mut ws.state else {
                panic!("live");
            };
            live.link = Some(link);
        }
        lifecycle::close_place_asking(&mut app, fx.place);
        assert!(app.places.ssh(fx.place).is_none(), "owned {owned}: closed");
        crate::remote::wait_closed(&mut app);
        let ran = fs::read_to_string(&log).unwrap_or_default();
        if owned {
            assert!(
                ran.contains("-O exit bob@h"),
                "vr-ide's master gets -O exit: {ran:?}"
            );
            assert!(!socket_dir.unwrap().exists(), "its socket folder goes");
        } else {
            assert_eq!(ran, "", "nothing is sent to the user's master");
        }
        wait_until("vr-ide's login ssh to end", || !alive(pid));
    }
}

// ---- a drop is the place's own (AC-S4) --------------------------------------------------------

/// AC-S4: one of two hosts drops; the drop shows in its own notices, its own `SSH:` tab and the
/// status segment while it is active, never in the other host's; both sections stay (a drop
/// is not a close).
#[test]
fn drop_shows_only_in_own_tabs() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let a = connect_place(&mut w, "bob@h");
    let b = connect_place(&mut w, "alice@h");
    supervise(&mut w.app, a, Hold { first: false });
    w.app.notices.clear();
    w.fake.handles.lock().unwrap()[0].kill();
    let lost = w.app.tf("rlife.lost", &[("target", &"bob@h")]);
    run_until(&mut w.app, "bob@h's drop", |app| {
        link_state(app, a) == Some(LinkState::Reconnecting { n: 1 }) && notices(app).contains(&lost)
    });
    run_until(&mut w.app, "bob@h's SSH tab to show the drop", |app| {
        app.terminal.tabs[main_tab(app, a)].status() == TermStatus::ConnectionLost
    });
    assert!(w.app.terminal.tabs[main_tab(&w.app, b)].running());
    assert_eq!(link_state(&w.app, b), Some(LinkState::Connected));
    let said = notices(&w.app);
    assert!(!said.contains("alice@h"), "{said}");
    // The status segment is the active tab's place's.
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = main_tab(&w.app, b);
    let seg = lifecycle::segment(&w.app).expect("alice@h's segment");
    assert_eq!(seg.tiers[0], "SSH: alice@h");
    assert_eq!(seg.tone, Tone::Normal);
    w.app.terminal.active = main_tab(&w.app, a);
    let seg = lifecycle::segment(&w.app).expect("bob@h's segment");
    assert_eq!(seg.tiers[0], "SSH: bob@h — disconnected, reconnecting (1)");
    assert_eq!(seg.tone, Tone::Warning);
    for id in [a, b] {
        assert!(
            w.app.explorer.section(id).is_some_and(|s| s.live),
            "a drop is not a close"
        );
    }
}

// ---- the login of a place again (AC-R13, m3) --------------------------------------------------

/// The link of a place needs a new login: its login tab opens once, named by its target, on
/// this machine; once the master answers again the tab leaves the panel and the place keeps it
/// running, and "reconnected" replaces the place's earlier notices.
#[test]
fn login_needed_opens_the_login_tab_of_its_place_once() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    supervise(&mut w.app, a, Hold { first: true });
    w.app.notices.clear();
    w.fake.handles.lock().unwrap()[0].kill();
    run_until(&mut w.app, "the login tab of bob@h", |app| {
        relogin(app, a).is_some()
    });
    assert_eq!(link_state(&w.app, a), Some(LinkState::LoginNeeded));
    let tab = relogin(&w.app, a).unwrap();
    assert_eq!(tab.title(), "SSH login: bob@h");
    assert!(tab.place().is_local(), "ssh runs on this machine");
    let opened = w.app.tf("rleave.login_opened", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&opened), "{}", notices(&w.app));
    // Asked again in the same cycle: no second tab.
    lifecycle::apply(
        &mut w.app,
        a,
        RemoteEvent::StateChanged(LinkState::LoginNeeded),
    );
    let logins = (w.app.terminal.tabs.iter())
        .filter(|t| t.login_of == Some(a))
        .count();
    assert_eq!(logins, 1);
    // The master answers again: the login goes out of view, kept by the place.
    lifecycle::apply(
        &mut w.app,
        a,
        RemoteEvent::StateChanged(LinkState::Reconnecting { n: 2 }),
    );
    assert!(relogin(&w.app, a).is_none());
    let pid = login_pid(&w.app, a);
    assert!(alive(pid), "the place keeps its login running");
    lifecycle::apply(&mut w.app, a, RemoteEvent::Reconnected);
    let reconnected = w.app.tf("rlife.reconnected", &[("target", &"bob@h")]);
    let said = notices(&w.app);
    assert!(said.contains(&reconnected), "{said}");
    assert!(
        !said.contains(&opened),
        "the place's older notices go: {said}"
    );
}

/// m3: a place's login needed while a connect to another host runs is queued (no second tab
/// takes the keys); once that connect ends (here cancelled) the place's login tab opens.
#[test]
fn reopen_login_queued_behind_connect() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::UntilCancelled]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    supervise(&mut w.app, a, Hold { first: true });
    crate::commands::remote::slash(&mut w.app, "alice@h").unwrap();
    run_until(&mut w.app, "alice@h's connect", |app| {
        stage_is(app, |s| matches!(s, Stage::Progress(_)))
    });
    w.app.notices.clear();
    w.fake.handles.lock().unwrap()[0].kill();
    run_until(&mut w.app, "the queued login", |app| {
        app.remote_ui.pending_login.contains(&a)
    });
    assert!(
        relogin(&w.app, a).is_none(),
        "no login takes the keys from the connect"
    );
    let needed = w.app.tf("rlife.login_needed", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&needed), "{}", notices(&w.app));
    w.app.handle_key(key(KeyCode::Esc));
    run_until(&mut w.app, "the login after the connect", |app| {
        app.remote_ui.connect.is_none() && relogin(app, a).is_some()
    });
    assert!(w.app.remote_ui.pending_login.is_empty());
    assert_eq!(relogin(&w.app, a).unwrap().title(), "SSH login: bob@h");
    let opened = w.app.tf("rleave.login_opened", &[("target", &"bob@h")]);
    assert!(notices(&w.app).contains(&opened), "{}", notices(&w.app));
}

// ---- the next connect of a dropped place's target (review S10a) --------------------------------

/// A place whose link needs a login again does not block its target, and the next connect to
/// it fills that same place: its old link (supervisor, helper) ends and its login tab and old
/// `SSH:` tab go, so a shared user ControlPath can never leave two live places on one target.
#[test]
fn a_dropped_place_is_filled_by_the_next_connect_of_its_target() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    let old = remote_of(&w.app, a);
    supervise(&mut w.app, a, Hold { first: true });
    w.fake.handles.lock().unwrap()[0].kill();
    run_until(&mut w.app, "bob@h's login", |app| relogin(app, a).is_some());
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    assert!(
        w.app.remote_ui.connect.is_some(),
        "the dropped place does not block its target"
    );
    run_until(&mut w.app, "the picker", |app| app.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the same place connected again", |app| {
        app.remote_ui.handover.is_none() && link_state(app, a) == Some(LinkState::Connected)
    });
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, vec![a], "one place on bob@h");
    assert_eq!(w.app.explorer.sections.len(), 1);
    assert!(relogin(&w.app, a).is_none(), "the old login tab went");
    let mains = (w.app.terminal.tabs.iter())
        .filter(|t| t.role() == TermRole::SshMain(a))
        .count();
    assert_eq!(mains, 1, "one SSH tab");
    assert!(w.app.terminal.tabs[main_tab(&w.app, a)].running());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(old.state(), LinkState::Closed, "the old link ended");
}

// ---- fix round 1 (review S10b) ----------------------------------------------------------------

/// The command line of process `pid`, its arguments joined by spaces.
fn cmdline(pid: u32) -> String {
    fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| String::from_utf8_lossy(&b).replace('\0', " "))
        .unwrap_or_default()
}

/// SEC-S4: the place's login ssh (with vr-ide's own master, the master itself) is hung up only
/// after the helper ended and the link was closed over it: when the backend closes the link
/// the login still runs and the helper is already gone.
#[test]
fn close_hangs_up_the_login_after_the_helper_and_the_master() {
    let mut w = Tied(world(false, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_with_login(&mut w, "bob@h");
    let pid = login_pid(&w.app, a);
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push((alive(pid), remote.state() == LinkState::Closed));
    }));
    lifecycle::close_place_asking(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        *seen.lock().unwrap(),
        [(true, true)],
        "one close, the login still running and the helper already ended"
    );
    wait_until("the login ssh to end after the close", || !alive(pid));
}

/// Makes the place's `SSH:` tab's shell ignore SIGHUP and SIGTERM, so the helper's `Shutdown`
/// lasts until its SIGKILL (5 s after the hang-up, longer than [`crate::remote::CLOSE_WAIT`]).
fn hold_the_ssh_tab(w: &mut World, id: PlaceId) {
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = main_tab(&w.app, id);
    term::paste(&mut w.app, "trap '' HUP TERM; echo held-$((2+3))");
    w.app.handle_key(key(KeyCode::Enter));
    crate::terminal_tests::wait_text(&w.app, "held-5");
}

/// SEC-S4 with a helper whose end takes longer than [`crate::remote::CLOSE_WAIT`]: a server
/// program ignores SIGHUP and SIGTERM, so the helper ends it only by SIGKILL; the link is
/// still closed only once the helper ended, and the login hung up only after that.
#[test]
fn close_waits_for_a_helper_whose_program_ignores_the_hang_up() {
    let mut w = Tied(world(false, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_with_login(&mut w, "bob@h");
    hold_the_ssh_tab(&mut w, a);
    let pid = login_pid(&w.app, a);
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push((alive(pid), remote.state() == LinkState::Closed));
    }));
    lifecycle::close_place_asking(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        *seen.lock().unwrap(),
        [(true, true)],
        "one close, the login still running and the helper already ended"
    );
    wait_until("the login ssh to end after the close", || !alive(pid));
}

/// The window closes right after such a place was closed: its end keeps to the window's own
/// bound instead of waiting for the helper's SIGKILL, so the link is closed while the helper
/// still ends its program.
#[test]
fn the_window_close_does_not_wait_for_a_slow_helper_end() {
    let mut w = Tied(world(false, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_with_login(&mut w, "bob@h");
    hold_the_ssh_tab(&mut w, a);
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push(remote.state() == LinkState::Closed);
    }));
    lifecycle::close_place_asking(&mut w.app, a);
    let started = Instant::now();
    crate::remote::shutdown(&mut w.app);
    let quit = started.elapsed();
    assert_eq!(
        *seen.lock().unwrap(),
        [false],
        "the link closed before the helper's SIGKILL"
    );
    assert!(
        quit <= crate::remote::CLOSE_WAIT * 4,
        "the window's close took {quit:?}"
    );
}

/// Closing a place whose link hangs never waits on the server from the UI thread: its open
/// file's watch and the place's watches go with the place, released on the worker once the
/// helper is gone.
#[test]
fn closing_a_place_on_a_hung_link_does_not_hold_the_window() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    assert!(
        app.places.ssh(fx.place).is_some_and(|s| s.watch.is_some()),
        "the place watches its file"
    );
    fx.handle.cut();
    let started = Instant::now();
    lifecycle::close_place_asking(&mut app, fx.place);
    let took = started.elapsed();
    fx.handle.heal();
    assert!(app.dialog.is_none(), "nothing unsaved: nothing asked");
    assert!(app.places.ssh(fx.place).is_none(), "closed");
    assert!(app.docs.is_empty());
    assert!(
        took < crate::remote::CLOSE_WAIT,
        "the close took {took:?} on the UI thread"
    );
}

/// An ended login tab of a place (wrong password, ctrl+c): Enter opens that place's login
/// again, never a local shell that would pass for it.
#[test]
fn enter_on_an_ended_login_tab_opens_the_place_login_again() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    supervise(&mut w.app, a, Hold { first: true });
    w.fake.handles.lock().unwrap()[0].kill();
    run_until(&mut w.app, "the login tab of bob@h", |app| {
        relogin(app, a).is_some()
    });
    let old = relogin(&w.app, a).unwrap().pid().expect("a pid");
    relogin(&w.app, a).unwrap().hang_up();
    run_until(&mut w.app, "the login to end", |app| {
        relogin(app, a).is_some_and(|t| !t.running())
    });
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec!["-c".into(), "sleep 31".into()],
    ));
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = (w.app.terminal.tabs.iter())
        .position(|t| t.login_of == Some(a))
        .unwrap();
    w.app.handle_key(key(KeyCode::Enter));
    let logins: Vec<&TermTab> = (w.app.terminal.tabs.iter())
        .filter(|t| t.login_of == Some(a))
        .collect();
    assert_eq!(logins.len(), 1, "one login tab of bob@h");
    let tab = logins[0];
    assert!(tab.running());
    assert_eq!(tab.title(), "SSH login: bob@h");
    let pid = tab.pid().expect("a pid");
    assert_ne!(pid, old);
    // The login was forked a moment ago: until its exec is done, /proc shows no command line.
    let end = Instant::now() + Duration::from_secs(10);
    while !cmdline(pid).contains("sleep 31") && alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        cmdline(pid).contains("sleep 31"),
        "the place's login: {}",
        cmdline(pid)
    );
}

/// D205: an ended login tab of a place whose link waits for no login (it came back by itself,
/// or it failed): Enter closes the tab and opens nothing, so no `ssh … -N` labelled "SSH
/// login" is left in the panel for a place that is connected.
#[test]
fn enter_on_an_ended_login_tab_of_a_place_not_waiting_only_closes_it() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    assert_eq!(link_state(&w.app, a), Some(LinkState::Connected));
    let grid = vr_term::Grid {
        rows: 10,
        cols: 80,
        ..vr_term::Grid::default()
    };
    let mut ended = TermTab::fake(grid, "ssh", TermStatus::Exited(255));
    ended.login_of = Some(a);
    w.app.terminal.tabs.push(ended);
    let before = w.app.terminal.tabs.len();
    w.app.terminal.visible = true;
    w.app.terminal.active = before - 1;
    w.app.focus = Focus::Terminal;
    w.app.handle_key(key(KeyCode::Enter));
    assert!(
        relogin(&w.app, a).is_none(),
        "no login opens for a connected place: {:?}",
        (w.app.terminal.tabs.iter())
            .map(|t| t.title())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        w.app.terminal.tabs.len(),
        before - 1,
        "the ended tab is closed"
    );
    assert_eq!(link_state(&w.app, a), Some(LinkState::Connected));
}

/// D205: the window's close takes each place's watches and git out on the worker that ends its
/// helper, after it: on a hung link the close waits at most [`crate::remote::CLOSE_WAIT`] for
/// the place, and nothing of its watches is left to be released on the UI thread afterwards
/// (as the window's state drops).
#[test]
fn window_close_on_a_hung_link_lets_go_of_watches_and_git_off_the_ui_thread() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    crate::git::start(&mut app);
    crate::git::tick(&mut app, Instant::now());
    assert!(
        app.places.ssh(fx.place).is_some_and(|s| s.watch.is_some()),
        "the place watches its file"
    );
    assert!(
        crate::git::place_bound(&app, fx.place),
        "the place's git is bound to its link"
    );
    fx.handle.cut();
    let started = Instant::now();
    crate::remote::shutdown(&mut app);
    let took = started.elapsed();
    // Read, never taken here: what is still set would be released by the window's drop on the
    // UI thread, after the link is healed.
    let watch_left = app.places.ssh(fx.place).is_some_and(|s| s.watch.is_some());
    let git_left = crate::git::place_bound(&app, fx.place);
    fx.handle.heal();
    assert!(
        !watch_left,
        "the place's watches went with its helper, on the worker"
    );
    assert!(
        !git_left,
        "the place's git went with its helper, on the worker"
    );
    assert!(
        took < crate::remote::CLOSE_WAIT * 2,
        "the close held the UI thread for {took:?}"
    );
}

/// Closing a place ends its terminals and its folder picker; another place's and LOCAL's stay.
#[test]
fn closing_a_place_ends_its_terminals_and_picker_only() {
    fn terminal(app: &mut App, place: PlaceId) {
        let grid = vr_term::Grid {
            rows: 10,
            cols: 80,
            ..vr_term::Grid::default()
        };
        let mut tab = TermTab::fake(grid, "sh", TermStatus::Running);
        tab.set_place(place);
        app.terminal.tabs.push(tab);
    }
    let dir = tempfile::tempdir().unwrap();
    let start = dir.path().canonicalize().unwrap();
    let picker = || crate::folder_picker::FolderPicker::new(&start, &start, Vec::new());
    for closed_has_picker in [false, true] {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        let other = app.places.test_add("alice@h");
        for place in [fx.place, other, PlaceId::LOCAL] {
            terminal(&mut app, place);
        }
        let picked_on = if closed_has_picker { fx.place } else { other };
        app.folder_picker = Some((
            picker(),
            crate::folder_picker::PickFor::AddFolder(picked_on),
        ));
        lifecycle::disconnect_place(&mut app, fx.place);
        let left: Vec<PlaceId> = (app.terminal.tabs.iter()).map(|t| t.place()).collect();
        assert_eq!(left, vec![other, PlaceId::LOCAL], "{closed_has_picker}");
        assert_eq!(app.folder_picker.is_some(), !closed_has_picker);
    }
}

/// The closed place's queued login goes; another place's stays queued.
#[test]
fn closing_a_place_drops_its_queued_login_only() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    let other = app.places.test_add("alice@h");
    app.remote_ui.pending_login = vec![fx.place, other];
    lifecycle::disconnect_place(&mut app, fx.place);
    assert_eq!(app.remote_ui.pending_login, vec![other]);
}

/// The ssh master answers no more and hangs on its check.
struct Stuck {
    entered: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
}

impl Connector for Stuck {
    fn master_alive(&mut self) -> bool {
        self.entered.store(true, Ordering::Relaxed);
        let end = Instant::now() + Duration::from_secs(30);
        while !self.release.load(Ordering::Relaxed) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        Attempt {
            result: Err(ConnectError::MasterGone),
            installed: false,
        }
    }
}

/// A supervisor that does not stop and an `ssh -O exit` that hangs never hold the close (it
/// returns at once) and the window's close waits for them only within its bound.
#[test]
fn a_hung_master_and_supervisor_do_not_hold_the_close() {
    let mut w = Tied(world(true, vec![Script::Ok]));
    let a = connect_place(&mut w, "bob@h");
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    {
        let SshState::Live(live) = &mut w.app.places.ssh_mut(a).unwrap().state else {
            panic!("live");
        };
        let stuck = Stuck {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        };
        let fs = live.server.clone().unwrap();
        let sup = Supervisor::start(fs, Box::new(stuck), Box::new(Hold { first: true }));
        live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    }
    let held = Arc::clone(&release);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        let end = Instant::now() + Duration::from_secs(30);
        while !held.load(Ordering::Relaxed) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }));
    w.fake.handles.lock().unwrap()[0].kill();
    wait_until("the supervisor to hang on the master", || {
        entered.load(Ordering::Relaxed)
    });
    let started = Instant::now();
    lifecycle::close_place_asking(&mut w.app, a);
    let close = started.elapsed();
    assert!(w.app.places.ssh(a).is_none());
    let started = Instant::now();
    crate::remote::shutdown(&mut w.app);
    let quit = started.elapsed();
    release.store(true, Ordering::Relaxed);
    assert!(
        close < Duration::from_millis(500),
        "the close took {close:?}"
    );
    assert!(
        quit <= crate::remote::CLOSE_WAIT * 5,
        "the window's close took {quit:?}"
    );
}

/// Save all with a server save still out: the place closes once the save lands, with the
/// text on the server.
#[test]
fn save_all_closes_the_place_once_its_save_lands() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "x\n");
    fx.handle.cut();
    lifecycle::close_place_asking(&mut app, fx.place);
    assert_eq!(leave_asked(&app), Some(Leave::Place(fx.place)));
    answer(&mut app, 0);
    assert!(crate::place_jobs::pending(&app) > 0, "the save is out");
    assert_eq!(app.remote_ui.leaving, Some(Leave::Place(fx.place)));
    assert!(
        app.places.ssh(fx.place).is_some(),
        "the place waits for its save"
    );
    fx.handle.heal();
    settle(&mut app, "the close after the save", |a| {
        a.places.ssh(fx.place).is_none()
    });
    assert_eq!(
        fs::read_to_string(fx.server.join("a.txt")).unwrap(),
        "a\nx\n"
    );
    let closed = app.tf("rleave.closed", &[("target", &TARGET)]);
    assert!(notices(&app).contains(&closed), "{}", notices(&app));
}

/// Closing a place while a connect to its target runs (Enter on its header, then its x) ends
/// that connect too: it would bring the place back.
#[test]
fn closing_a_place_ends_a_connect_to_its_target() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::UntilCancelled]));
    sleeping_login(&w);
    let a = connect_place(&mut w, "bob@h");
    supervise(&mut w.app, a, Hold { first: true });
    w.fake.handles.lock().unwrap()[0].kill();
    run_until(&mut w.app, "bob@h's login", |app| relogin(app, a).is_some());
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the connect to bob@h", |app| {
        stage_is(app, |s| matches!(s, Stage::Progress(_)))
    });
    lifecycle::close_place_asking(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    assert!(
        w.app.remote_ui.connect.is_none(),
        "the connect to bob@h ended"
    );
    assert!(w.app.remote_ui.handover.is_none());
    let fake = Arc::clone(&w.fake);
    run_until(&mut w.app, "the connect's worker to stop", |_| {
        fake.cancelled_seen.load(Ordering::Relaxed)
    });
    assert!(w.app.places.all().is_empty(), "no place came back");
}

/// USER-13: Retry on a place whose link closed for good connects again by itself (no "disconnect
/// and connect again") and the same place takes the new link.
#[test]
fn retry_on_a_closed_link_connects_again_into_the_same_place() {
    let mut w = Tied(world(true, vec![Script::Ok, Script::Ok]));
    let a = connect_place(&mut w, "bob@h");
    let old = remote_of(&w.app, a);
    old.shutdown(true);
    assert_eq!(link_state(&w.app, a), Some(LinkState::Closed));
    w.app.notices.clear();
    lifecycle::reconnect_place(&mut w.app, a);
    assert!(w.app.remote_ui.connect.is_some(), "{}", notices(&w.app));
    let again = w.app.tf("rleave.connecting_again", &[("target", &"bob@h")]);
    assert_eq!(notices(&w.app), again);
    // The connect carries the place's own folders (S11): it opens them, no picker asks again.
    run_until(&mut w.app, "the same place connected again", |app| {
        assert!(
            app.folder_picker.is_none(),
            "the place's folder is asked again"
        );
        app.remote_ui.handover.is_none() && link_state(app, a) == Some(LinkState::Connected)
    });
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, vec![a], "one place on bob@h");
    assert_eq!(
        w.app.places.ssh(a).unwrap().ws.paths(),
        vec![PathBuf::from("/home/bob/proj")],
        "the place keeps its folder"
    );
}
