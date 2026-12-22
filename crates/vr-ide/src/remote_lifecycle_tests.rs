//! The life of each SSH place (R29 on places, S10a2 and S10b): an SSH place's files after the
//! connect (the deleted-on-server wording, AC-R8; the loop staying awake for server calls; a
//! server path never resolved on this disk by the configuration check, SEC-R8, AC-R17), and the
//! per-place lifecycle: closing one place by its section (AC-S3, SEC-S4, SEC-S7), a drop shown
//! only by that place (AC-S4), a retry that never starts a connect (SEC-S2-26), the next started
//! helper of a dropped place's target filling that place, and the quit naming every place's
//! files.
//!
//! No test runs ssh or touches `~/.ssh`: the connect tests use the fake backend of
//! `remote_connect_tests`, and the ControlPath case a shim in place of ssh. Every program a
//! test starts ends with the test, failing or not ([`Tied`]).

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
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
use crate::commands::terminal::{self as term, TermTab};
use crate::places::{PlaceId, SshState};
use crate::remote::connect::Link;
use crate::remote::lifecycle::{self, Leave, Tone};
use crate::remote_connect_tests::{World, connect_to, run_until, world};
use crate::slash_tests::key;
use crate::ui::dialog::{ConfirmDialog, DialogWidget, Outcome};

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

// ---- closing a place and the close question per place (AC-S3, AC-R16) ------------------------

/// Closing an SSH place (nothing of it open: nothing is asked) names it, in en and vi; another
/// place stays.
#[test]
fn remote_lifecycle_closing_a_place_closes_that_place_only() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        app.settings.language = lang;
        close_place_tabs(&mut app, fx.place);
        app.notices.clear();
        lifecycle::close_place_asking(&mut app, fx.place);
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
    }
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    let other = app.places.test_add("alice@h");
    crate::commands::explorer::sync_places(&mut app);
    lifecycle::close_place_asking(&mut app, other);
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
    assert_eq!(buttons, ["Save All", "Discard", "Cancel"]);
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
/// selected; Disconnect closes that place only, with no second question about its running
/// tabs (D-SSH2-17).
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
    // A program runs in a tab of the place: a plain Disconnect would ask about it.
    let grid = vr_term::Grid {
        rows: 10,
        cols: 80,
        ..vr_term::Grid::default()
    };
    let mut tab = TermTab::fake(grid, "top", TermStatus::Running);
    tab.set_place(fx.place);
    app.terminal.tabs.push(tab);
    answer(&mut app, 0);
    assert!(app.dialog.is_none(), "nothing more is asked");
    assert!(app.places.ssh(fx.place).is_none());
    assert!(app.places.ssh(other).is_some());
}

/// Not the Same Server → Disconnect with an unsaved server file still asks about that file
/// (Save All / Discard / Cancel), and only about it.
#[test]
fn not_the_same_server_disconnect_still_asks_about_unsaved_files() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "server\n");
    lifecycle::apply(
        &mut app,
        fx.place,
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
    );
    answer(&mut app, 0);
    assert_eq!(leave_asked(&app), Some(Leave::Place(fx.place)));
    let (_, message, buttons, selected) = confirm(&app);
    assert!(message.contains("1 unsaved file (a.txt)"), "{message}");
    assert!(!message.contains("program"), "{message}");
    assert_eq!(buttons, ["Save All", "Discard", "Cancel"]);
    assert_eq!(selected, 2);
}

/// F11: a tab of the place that runs a program other than the shell (or whose foreground
/// cannot be told) is asked about: Disconnect / Cancel, Cancel selected; a place whose tabs
/// all show their shell closes at once.
#[test]
fn disconnect_asks_only_while_a_program_runs_in_a_tab_of_the_place() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    let other = app.places.test_add("alice@h");
    close_place_tabs(&mut app, fx.place);
    for (place, title) in [(fx.place, "top"), (other, "vim")] {
        let grid = vr_term::Grid {
            rows: 10,
            cols: 80,
            ..vr_term::Grid::default()
        };
        let mut tab = TermTab::fake(grid, title, TermStatus::Running);
        tab.set_place(place);
        app.terminal.tabs.push(tab);
    }
    lifecycle::close_place_asking(&mut app, fx.place);
    assert_eq!(leave_asked(&app), Some(Leave::Place(fx.place)));
    let (title, message, buttons, selected) = confirm(&app);
    assert_eq!(title, "Disconnect from bob@h");
    assert_eq!(
        message,
        "Disconnecting bob@h ends:\n- a program running in top\n- 1 terminal"
    );
    assert_eq!(buttons, ["Disconnect", "Cancel"]);
    assert_eq!(selected, 1, "Cancel first");
    answer(&mut app, 1);
    assert!(app.places.ssh(fx.place).is_some(), "Cancel keeps it");
    lifecycle::close_place_asking(&mut app, fx.place);
    answer(&mut app, 0);
    assert!(app.places.ssh(fx.place).is_none());
    assert!(app.places.ssh(other).is_some());
}

/// A tab of place `id` that still reads "running, foreground not the shell": a server tab whose
/// `ConnectionLost` has not reached it yet.
fn lagging_tab(app: &mut App, id: PlaceId) {
    let grid = vr_term::Grid {
        rows: 10,
        cols: 80,
        ..vr_term::Grid::default()
    };
    let mut tab = TermTab::fake(grid, "top", TermStatus::Running);
    tab.set_place(id);
    app.terminal.tabs.push(tab);
    assert!(
        (app.terminal.tabs.iter())
            .any(|t| t.place() == id && t.running() && !t.shell_in_foreground()),
        "a tab still reads as running a program"
    );
}

/// The question about the drop of place `id` comes and the user chooses Reconnect.
fn agree(app: &mut App, id: PlaceId) {
    settle(app, "the question", |a| asked(a) == Some(id));
    assert_eq!(link_state(app, id), Some(LinkState::Stalled));
    answer(app, 0);
}

/// Puts a reconnect supervisor that never gets the link back on place `id`, kills its helper,
/// agrees to the reconnect and waits for the give-up: the place is kept, its link is down.
fn drop_link_for_good(app: &mut App, id: PlaceId, handle: &ServerHandle) {
    {
        let SshState::Live(live) = &mut app.places.ssh_mut(id).unwrap().state else {
            panic!("live");
        };
        let fs = RemoteFs::new(live.remote.clone());
        let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
        live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    }
    handle.kill();
    agree(app, id);
    settle(app, "the give-up", |a| {
        matches!(link_state(a, id), Some(LinkState::Failed(_)))
    });
}

/// S8, D32: closing a place from its section right after its link dropped asks nothing about a
/// tab that has not seen its own end yet (the drop already ended every PTY of the place); the
/// place closes at once.
#[test]
fn close_after_the_drop_asks_nothing_about_a_tab_whose_end_is_not_seen_yet() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    close_place_tabs(&mut app, fx.place);
    drop_link_for_good(&mut app, fx.place, &fx.handle);
    lagging_tab(&mut app, fx.place);
    lifecycle::close_place_asking(&mut app, fx.place);
    let dialog = app.dialog.as_ref().map(|d| format!("{:?}", d.widget));
    assert!(dialog.is_none(), "no S8 question: {dialog:?}");
    assert!(app.places.ssh(fx.place).is_none(), "the place closed");
}

/// S8 on a dropped link: an unsaved server file is still asked about; a tab that has not seen
/// its own end yet is not named as a running program.
#[test]
fn close_after_the_drop_still_asks_about_an_unsaved_file_but_names_no_program() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    close_place_tabs(&mut app, fx.place);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "server\n");
    drop_link_for_good(&mut app, fx.place, &fx.handle);
    lagging_tab(&mut app, fx.place);
    lifecycle::close_place_asking(&mut app, fx.place);
    assert_eq!(leave_asked(&app), Some(Leave::Place(fx.place)));
    let (_, message, buttons, _) = confirm(&app);
    assert!(message.contains("1 unsaved file (a.txt)"), "{message}");
    assert!(!message.contains("a program running"), "{message}");
    assert_eq!(buttons, ["Save All", "Discard", "Cancel"]);
}

/// A place whose supervisor gave up shows its section disconnected (its link and documents
/// stay); retrying starts one more cycle of that link.
#[test]
fn remote_lifecycle_a_given_up_place_shows_disconnected_and_retries() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    {
        let SshState::Live(live) = &mut app.places.ssh_mut(fx.place).unwrap().state else {
            panic!("live");
        };
        let fs = RemoteFs::new(live.remote.clone());
        let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
        live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    }
    fx.handle.kill();
    agree(&mut app, fx.place);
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
    lifecycle::retry_place(&mut app, fx.place);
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
    let dialog = ConfirmDialog::new("t", "m", &["OK"]);
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::QuitTerminals);
    assert!(
        !crate::remote::busy(&app),
        "the answer waits for the dialog"
    );
    app.dialog = None;
    assert!(crate::remote::busy(&app));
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

/// A window whose programs (server shells, supervisors) end with the test,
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

/// Closes place `id` as its section's x does, answering Disconnect when its running server
/// terminals are asked about.
fn close_place(app: &mut App, id: PlaceId) {
    lifecycle::close_place_asking(app, id);
    if leave_asked(app) == Some(Leave::Place(id)) {
        answer(app, 0);
    }
}

/// Closes every terminal tab of place `id`: nothing of the place is open any more.
fn close_place_tabs(app: &mut App, id: PlaceId) {
    while let Some(i) = app.terminal.tabs.iter().position(|t| t.place() == id) {
        term::close_tab(app, i);
    }
}

/// Waits up to 10 s for `done`.
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Every wait passes at once (the supervisor runs its whole retry ladder).
struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

/// Passes the first wait when `first`, then holds every wait until the supervisor stops: the
/// link stays in the state it reached (reconnecting).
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

/// The ssh master is gone and this connector cannot start it: every try fails and is retried.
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
    let fs = RemoteFs::new(live.remote.clone());
    let sup = Supervisor::start(fs, Box::new(NoMaster), Box::new(clock));
    live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
}

/// A connect to `target` through the fake, the server folder `/home/bob/proj` opened; the new
/// place.
fn connect_place(w: &mut World, target: &str) -> PlaceId {
    let before = w.app.places.all().len();
    connect_to(&mut w.app, target).expect("the fake starts a helper");
    run_until(&mut w.app, "the SSH place", |a| {
        a.places.all().len() > before
    });
    w.app.places.all().last().unwrap().id()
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

/// The index of place `id`'s first server tab (the one opened with the place).
fn main_tab(app: &App, id: PlaceId) -> usize {
    (app.terminal.tabs.iter())
        .position(|t| t.place() == id)
        .expect("the place's server tab")
}

// ---- close one place (AC-S3, SEC-S4, SEC-S7) -------------------------------------------------

/// AC-S3, F11: closing a place (its section's x) whose server terminals only show their shell
/// asks nothing; it closes the place's tabs, its section and its link, and the local terminal,
/// folder and recent lists are untouched.
#[test]
fn close_place_disconnects_place_only() {
    let mut w = Tied(world(true));
    let roots = w.app.workspace.paths();
    w.app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    term::new_terminal(&mut w.app);
    let id = connect_place(&mut w, "bob@h");
    // A second server terminal of the place (the panel's own new terminal is local, A12).
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = main_tab(&w.app, id);
    assert!(term::add_place_tab(&mut w.app, id, None));
    let places: Vec<PlaceId> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    assert_eq!(places, vec![PlaceId::LOCAL, id, id]);
    let closes = w.fake.closes.load(Ordering::Relaxed);
    lifecycle::close_place_asking(&mut w.app, id);
    assert!(w.app.dialog.is_none(), "only shells run: nothing asked");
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

/// SEC-S4, SEC-S7: two hosts connected at once; closing one ends its helper and its link (one
/// close of the backend), while the other host's link and tab run on untouched.
#[test]
fn disconnect_one_of_two_hosts_leaves_other() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    let b = connect_place(&mut w, "alice@h");
    let (remote_a, remote_b) = (remote_of(&w.app, a), remote_of(&w.app, b));
    let closes = w.fake.closes.load(Ordering::Relaxed);
    w.app.notices.clear();
    close_place(&mut w.app, a);
    assert!(w.app.dialog.is_none());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        w.fake.closes.load(Ordering::Relaxed),
        closes + 1,
        "only bob@h's link is closed"
    );
    assert_eq!(remote_a.state(), LinkState::Closed, "bob@h's helper ended");
    assert_eq!(remote_b.state(), LinkState::Connected);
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
/// user's). With vr-ide's own master the close
/// sends `-O exit` and its socket folder goes. A shim stands in for ssh and logs each run.
#[test]
fn user_controlpath_no_o_exit() {
    for owned in [false, true] {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        let tmp = crate::tmp_tests::short_dir(".tmp");
        let state = tmp.path().canonicalize().unwrap();
        let log = state.join("ssh.log");
        let shim = state.join("ssh");
        crate::exec_tests::write_executable(
            &shim,
            &format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
        );
        let cm = ControlMaster::plan(&state, None, !owned).unwrap();
        assert_eq!(cm.owned(), owned);
        let socket_dir = cm.socket().and_then(|s| s.parent()).map(Path::to_path_buf);
        let link = Link {
            ep: SshEndpoint::new(
                shim.clone(),
                vec!["bob@h".into()],
                "/usr/bin:/bin".into(),
                Vec::new(),
                state.clone(),
            ),
            cm,
        };
        {
            let ws = app.places.ssh_mut(fx.place).unwrap();
            let SshState::Live(live) = &mut ws.state else {
                panic!("live");
            };
            live.link = Some(link);
        }
        close_place(&mut app, fx.place);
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
    }
}

// ---- a drop is the place's own (AC-S4) --------------------------------------------------------

/// AC-S4: one of two hosts drops; the drop shows in its own notices, its own `SSH:` tab and the
/// status segment while it is active, never in the other host's; both sections stay (a drop
/// is not a close).
#[test]
fn drop_shows_only_in_own_tabs() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    let b = connect_place(&mut w, "alice@h");
    supervise(&mut w.app, a, Hold { first: false });
    w.app.notices.clear();
    w.fake.handles.lock().unwrap()[0].kill();
    agree(&mut w.app, a);
    let lost = w.app.tf("rlife.lost", &[("target", &"bob@h")]);
    run_until(&mut w.app, "bob@h's drop", |app| {
        link_state(app, a) == Some(LinkState::Reconnecting { n: 1 }) && notices(app).contains(&lost)
    });
    run_until(&mut w.app, "bob@h's server tab to show the drop", |app| {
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
    assert_eq!(
        seg.tiers[0],
        "SSH: bob@h — disconnected, reconnecting (1/3)"
    );
    assert_eq!(seg.tone, Tone::Warning);
    for (id, live) in [(a, false), (b, true)] {
        let section = w.app.explorer.section(id).expect("a drop is not a close");
        assert_eq!(section.live, live, "offline until the link is back");
    }
}

// ---- the next connect of a dropped place's target (review S10a) --------------------------------

/// A place whose link is down and still trying does not block its target, and the next started
/// helper for it fills that same place: its old link (supervisor, helper) ends and its old
/// server tab goes, so a shared user ControlPath can never leave two live places on one target.
#[test]
fn a_dropped_place_is_filled_by_the_next_connect_of_its_target() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    let old = remote_of(&w.app, a);
    supervise(&mut w.app, a, Hold { first: true });
    w.fake.handles.lock().unwrap()[0].kill();
    agree(&mut w.app, a);
    run_until(&mut w.app, "bob@h's second try waiting", |app| {
        link_state(app, a) == Some(LinkState::Reconnecting { n: 2 })
    });
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the same place connected again", |app| {
        app.remote_ui.handover.is_none() && link_state(app, a) == Some(LinkState::Connected)
    });
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, vec![a], "one place on bob@h");
    assert_eq!(w.app.explorer.sections.len(), 1);
    let tabs = (w.app.terminal.tabs.iter())
        .filter(|t| t.place() == a)
        .count();
    assert_eq!(tabs, 1, "one server tab, the old one gone");
    assert!(w.app.terminal.tabs[main_tab(&w.app, a)].running());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(old.state(), LinkState::Closed, "the old link ended");
}

/// The place's link `drop`s into `want`, a state it does not come back from by itself; the
/// next started helper for `bob@h` fills that same place (a dropped place never blocks its
/// target) and its link is up again.
fn filled_after(drop: impl FnOnce(&mut World, PlaceId), want: LinkState) {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    drop(&mut w, a);
    run_until(&mut w.app, "the dropped link", |app| {
        link_state(app, a).as_ref() == Some(&want)
    });
    let connects = w.fake.connects.lock().unwrap().len();
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the same place connected again", |app| {
        app.remote_ui.handover.is_none() && link_state(app, a) == Some(LinkState::Connected)
    });
    assert!(w.fake.connects.lock().unwrap().len() > connects);
    let ids: Vec<PlaceId> = w.app.places.all().iter().map(|s| s.id()).collect();
    assert_eq!(ids, vec![a], "one place on bob@h");
}

#[test]
fn a_closed_place_is_filled_by_the_next_connect_of_its_target() {
    filled_after(
        |w, id| remote_of(&w.app, id).shutdown(false),
        LinkState::Closed,
    );
}

#[test]
fn a_failed_place_is_filled_by_the_next_connect_of_its_target() {
    filled_after(
        |w, id| {
            let SshState::Live(live) = &mut w.app.places.ssh_mut(id).unwrap().state else {
                panic!("a live place");
            };
            let fs = RemoteFs::new(live.remote.clone());
            let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
            live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
            for h in w.fake.handles.lock().unwrap().iter() {
                h.kill();
            }
            agree(&mut w.app, id);
        },
        LinkState::Failed(FailReason::GaveUp),
    );
}

// ---- fix round 1 (review S10b) ----------------------------------------------------------------

/// SEC-S4: the place's link is closed only after the helper ended: when the backend closes
/// the link the helper is already gone.
#[test]
fn close_closes_the_link_after_the_helper() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push(remote.state() == LinkState::Closed);
    }));
    close_place(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        *seen.lock().unwrap(),
        [true],
        "one close, the helper already ended"
    );
}

/// Makes the place's server tab's shell ignore SIGHUP and SIGTERM, so the helper's `Shutdown`
/// lasts until its SIGKILL (5 s after the hang-up, longer than [`crate::remote::CLOSE_WAIT`]).
fn hold_the_server_tab(w: &mut World, id: PlaceId) {
    w.app.focus = Focus::Terminal;
    w.app.terminal.active = main_tab(&w.app, id);
    term::paste(&mut w.app, "trap '' HUP TERM; echo held-$((2+3))");
    key(&mut w.app, KeyCode::Enter);
    crate::terminal_tests::wait_text(&w.app, "held-5");
}

/// SEC-S4 with a helper whose end takes longer than [`crate::remote::CLOSE_WAIT`]: a server
/// program ignores SIGHUP and SIGTERM, so the helper ends it only by SIGKILL; the link is
/// still closed only once the helper ended.
#[test]
fn close_waits_for_a_helper_whose_program_ignores_the_hang_up() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    hold_the_server_tab(&mut w, a);
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push(remote.state() == LinkState::Closed);
    }));
    close_place(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        *seen.lock().unwrap(),
        [true],
        "one close, the helper already ended"
    );
}

/// The window closes right after such a place was closed: its end keeps to the window's own
/// bound instead of waiting for the helper's SIGKILL, so the link is closed while the helper
/// still ends its program.
#[test]
fn the_window_close_does_not_wait_for_a_slow_helper_end() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    hold_the_server_tab(&mut w, a);
    let remote = remote_of(&w.app, a);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let spy = Arc::clone(&seen);
    *w.fake.on_close.lock().unwrap() = Some(Arc::new(move || {
        spy.lock()
            .unwrap()
            .push(remote.state() == LinkState::Closed);
    }));
    close_place(&mut w.app, a);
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
    close_place_tabs(&mut app, fx.place);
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

/// Closing a place ends its terminals; another place's and LOCAL's stay.
#[test]
fn closing_a_place_ends_its_terminals_only() {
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
    {
        let (app, fx) = window(&[]);
        let mut app = TiedApp(app);
        let other = app.places.test_add("alice@h");
        for place in [fx.place, other, PlaceId::LOCAL] {
            terminal(&mut app, place);
        }
        lifecycle::disconnect_place(&mut app, fx.place);
        let left: Vec<PlaceId> = (app.terminal.tabs.iter()).map(|t| t.place()).collect();
        assert_eq!(left, vec![other, PlaceId::LOCAL]);
    }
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
    let mut w = Tied(world(true));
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
        let fs = RemoteFs::new(live.remote.clone());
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
    agree(&mut w.app, a);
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

/// Closing a place while a started helper for its target is still being handed to the window
/// ends that handover too: it would bring the place back.
#[test]
fn closing_a_place_ends_a_handover_to_its_target() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    supervise(&mut w.app, a, Hold { first: true });
    w.fake.handles.lock().unwrap()[0].kill();
    agree(&mut w.app, a);
    run_until(&mut w.app, "bob@h's second try waiting", |app| {
        link_state(app, a) == Some(LinkState::Reconnecting { n: 2 })
    });
    connect_to(&mut w.app, "bob@h").unwrap();
    assert!(w.app.remote_ui.handover.is_some());
    lifecycle::close_place_asking(&mut w.app, a);
    assert!(w.app.places.ssh(a).is_none());
    assert!(
        w.app.remote_ui.handover.is_none(),
        "the handover to bob@h ended"
    );
    for _ in 0..20 {
        w.app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(w.app.places.all().is_empty(), "no place came back");
}

/// SEC-S2-26: Retry on a place whose link closed for good starts no connect: it says the place
/// is not connected, and the place stays as it is.
#[test]
fn retry_on_a_closed_link_starts_nothing() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    remote_of(&w.app, a).shutdown(true);
    assert_eq!(link_state(&w.app, a), Some(LinkState::Closed));
    let (plans, connects) = (
        w.fake.plans.load(Ordering::Relaxed),
        w.fake.connects.lock().unwrap().len(),
    );
    w.app.notices.clear();
    lifecycle::retry_place(&mut w.app, a);
    assert_eq!(notices(&w.app), w.app.t("rleave.not_remote"));
    assert!(w.app.remote_ui.handover.is_none());
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), plans, "no plan");
    assert_eq!(
        w.fake.connects.lock().unwrap().len(),
        connects,
        "no connect"
    );
    assert_eq!(link_state(&w.app, a), Some(LinkState::Closed));
    assert_eq!(
        w.app.places.ssh(a).unwrap().ws.paths(),
        vec![PathBuf::from("/home/bob/proj")],
        "the place keeps its folder"
    );
}

// ---- the question after a drop (AC-5) ---------------------------------------------------------

/// Its launches fail with an error worth retrying; every use is counted.
struct Counted(Arc<AtomicUsize>);

impl Connector for Counted {
    fn master_alive(&mut self) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        Attempt {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }
}

/// Gives place `id` a supervisor whose tries are counted by the answer.
fn count_tries(app: &mut App, id: PlaceId) -> Arc<AtomicUsize> {
    let SshState::Live(live) = &mut app.places.ssh_mut(id).expect("the place").state else {
        panic!("a live place");
    };
    let tries = Arc::new(AtomicUsize::new(0));
    let fs = RemoteFs::new(live.remote.clone());
    let sup = Supervisor::start(fs, Box::new(Counted(tries.clone())), Box::new(NoWait));
    live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    tries
}

/// The place the open question offers to reconnect.
fn asked(app: &App) -> Option<PlaceId> {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::Reconnect(id)) => Some(*id),
        _ => None,
    }
}

/// Window passes long enough for a wrong reconnect or a second question to show.
fn passes(app: &mut App) {
    for _ in 0..30 {
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One place whose link just dropped, its question open, and the count of its tries.
fn dropped_and_asked() -> (TiedApp, Fixture, Arc<AtomicUsize>) {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    let tries = count_tries(&mut app, fx.place);
    fx.handle.kill();
    settle(&mut app, "the question", |a| asked(a) == Some(fx.place));
    (app, fx, tries)
}

#[test]
fn a_drop_shows_as_disconnected_and_esc_starts_nothing() {
    let (mut app, fx, tries) = dropped_and_asked();
    let (_, message, buttons, selected) = confirm(&app);
    assert!(message.contains(TARGET), "{message}");
    assert_eq!(buttons, ["Reconnect", "Not now"]);
    assert_eq!(selected, 1);
    let lost = app.tf("rlife.lost", &[("target", &TARGET)]);
    assert!(notices(&app).contains(&lost), "{}", notices(&app));
    assert!(!app.explorer.section(fx.place).unwrap().live);
    let seg = lifecycle::segment_for(&app, TARGET, &LinkState::Stalled);
    assert_eq!(seg.tiers[0], format!("SSH: {TARGET} — disconnected"));
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    app.handle_key_at(esc, Instant::now() + Duration::from_secs(1));
    passes(&mut app);
    assert!(app.dialog.is_none());
    assert_eq!(tries.load(Ordering::SeqCst), 0);
    assert_eq!(link_state(&app, fx.place), Some(LinkState::Stalled));

    // Retry on its header needs no second question, also after the tries ran out.
    lifecycle::retry_place(&mut app, fx.place);
    settle(&mut app, "the give-up", |a| {
        assert_eq!(asked(a), None);
        link_state(a, fx.place) == Some(LinkState::Failed(FailReason::GaveUp))
    });
    passes(&mut app);
    assert!(app.dialog.is_none());
    assert_eq!(tries.load(Ordering::SeqCst), 3);
}

#[test]
fn a_link_that_dropped_before_the_window_listened_is_asked_about() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    fx.handle.kill();
    wait_until("the drop", || {
        link_state(&app, fx.place) == Some(LinkState::Stalled)
    });
    let tries = count_tries(&mut app, fx.place);
    settle(&mut app, "the question", |a| asked(a) == Some(fx.place));
    let lost = app.tf("rlife.lost", &[("target", &TARGET)]);
    assert!(notices(&app).contains(&lost), "{}", notices(&app));
    assert_eq!(tries.load(Ordering::SeqCst), 0);
}

/// A drop and the reconnect after it reach a busy window in one pass: it says the link is back.
#[test]
fn a_drop_seen_together_with_its_reconnect_leaves_nothing_to_ask() {
    let (app, fx) = window(&[]);
    let mut app = TiedApp(app);
    count_tries(&mut app, fx.place);
    let stalled = RemoteEvent::StateChanged(LinkState::Stalled);
    lifecycle::apply(&mut app, fx.place, stalled);
    lifecycle::apply(&mut app, fx.place, RemoteEvent::Reconnected);
    passes(&mut app);
    let back = app.tf("rlife.reconnected", &[("target", &TARGET)]);
    let lost = app.tf("rlife.lost", &[("target", &TARGET)]);
    let said = notices(&app);
    assert!(said.contains(&back) && !said.contains(&lost), "{said}");
    assert!(app.dialog.is_none());
}

/// A link that drops again while its reconnect ends is asked about again: the end of that
/// reconnect does not hide the new drop.
#[test]
fn a_drop_during_the_reconnect_is_asked_about_again() {
    let (mut app, fx, tries) = dropped_and_asked();
    answer(&mut app, 1);
    let stalled = RemoteEvent::StateChanged(LinkState::Stalled);
    lifecycle::apply(&mut app, fx.place, stalled);
    lifecycle::apply(&mut app, fx.place, RemoteEvent::Reconnected);
    settle(&mut app, "the second question", |a| {
        asked(a) == Some(fx.place)
    });
    let back = app.tf("rlife.reconnected", &[("target", &TARGET)]);
    assert!(!notices(&app).contains(&back), "{}", notices(&app));
    assert_eq!(tries.load(Ordering::SeqCst), 0);
}

#[test]
fn two_dropped_places_are_asked_about_one_after_the_other() {
    let mut w = Tied(world(true));
    let a = connect_place(&mut w, "bob@h");
    let b = connect_place(&mut w, "alice@h");
    let of_a = count_tries(&mut w.app, a);
    let of_b = count_tries(&mut w.app, b);
    for h in w.fake.handles.lock().unwrap().iter() {
        h.kill();
    }
    run_until(&mut w.app, "both drops and a question", |app| {
        [a, b].map(|p| link_state(app, p)) == [Some(LinkState::Stalled), Some(LinkState::Stalled)]
            && asked(app).is_some()
    });
    let first = asked(&w.app).unwrap();
    let (other, of_first, of_other) = if first == a {
        (b, of_a, of_b)
    } else {
        (a, of_b, of_a)
    };
    answer(&mut w.app, 0);
    run_until(&mut w.app, "the question of the other place", |app| {
        link_state(app, first) == Some(LinkState::Failed(FailReason::GaveUp))
            && asked(app) == Some(other)
    });
    assert_eq!(of_first.load(Ordering::SeqCst), 3);
    answer(&mut w.app, 1);
    passes(&mut w.app);
    assert!(w.app.dialog.is_none());
    assert_eq!(
        of_other.load(Ordering::SeqCst),
        0,
        "only the place agreed to"
    );
    assert_eq!(link_state(&w.app, other), Some(LinkState::Stalled));
}

#[test]
fn the_question_waits_for_an_open_dialog_and_palette() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    count_tries(&mut app, fx.place);
    app.run_command("nav.goto_line", CmdArgs::None);
    key(&mut app, KeyCode::Char('7'));
    let prompt = format!("{:?}", app.dialog.as_ref().expect("the prompt").widget);
    fx.handle.kill();
    settle(&mut app, "the drop", |a| {
        !a.explorer.section(fx.place).unwrap().live
    });
    app.tick(Instant::now() + Duration::from_secs(5));
    let now = format!("{:?}", app.dialog.as_ref().expect("the prompt").widget);
    assert_eq!(now, prompt, "the prompt and its text stay");
    app.dialog = None;
    crate::commands::palette::open(&mut app);
    app.tick(Instant::now() + Duration::from_secs(10));
    assert!(app.dialog.is_none(), "not over the palette");
    crate::commands::palette::close(&mut app);
    settle(&mut app, "the question", |a| asked(a) == Some(fx.place));
}

/// Keys typed for the text when the link drops never answer: the question waits for a pause, and
/// its guard ignores what still comes.
#[test]
fn keys_typed_for_the_text_never_answer_the_question() {
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    open(&mut app, &fx.local.join("a.txt"));
    let tries = count_tries(&mut app, fx.place);
    fx.handle.kill();
    wait_until("the drop", || {
        link_state(&app, fx.place) == Some(LinkState::Stalled)
    });
    let t0 = Instant::now();
    let after = |ms| t0 + Duration::from_millis(ms);
    let press = |app: &mut App, code, at| {
        app.handle_key_at(KeyEvent::new(code, KeyModifiers::NONE), at);
    };
    press(&mut app, KeyCode::Char('x'), t0);
    crate::remote::tick(&mut app, t0);
    press(&mut app, KeyCode::Char('y'), after(900));
    crate::remote::tick(&mut app, after(900));
    crate::remote::tick(&mut app, after(1800));
    assert!(app.dialog.is_none(), "the user is still typing");
    assert!(crate::remote::busy(&app), "the loop looks again soon");
    crate::remote::tick(&mut app, after(1900));
    assert_eq!(asked(&app), Some(fx.place));
    // The guard runs from the moment the question opened, at t0 or later.
    for code in [
        KeyCode::Char('z'),
        KeyCode::Enter,
        KeyCode::Left,
        KeyCode::Enter,
    ] {
        press(&mut app, code, after(100));
    }
    assert_eq!(asked(&app), Some(fx.place), "nothing was answered");
    assert_eq!(confirm(&app).3, 1);
    // Past the guard Enter takes the default: Not now.
    press(
        &mut app,
        KeyCode::Enter,
        Instant::now() + Duration::from_secs(2),
    );
    assert!(app.dialog.is_none());
    passes(&mut app);
    assert_eq!(tries.load(Ordering::SeqCst), 0);
}

/// The question never opens while a mouse button is held: the release belongs to the drag, which
/// copies with it. It opens once the button was up for the pause; a release that never reached
/// the window counts with the next motion without a button or with the loss of the focus.
#[test]
fn the_question_waits_for_the_end_of_a_mouse_drag() {
    let left = MouseButton::Left;
    for end in ["release", "motion", "off the window", "focus lost"] {
        let (app, fx) = window(&[("a.txt", "some text\n")]);
        let mut app = TiedApp(app);
        open(&mut app, &fx.local.join("a.txt"));
        status_row(&mut app, 100);
        count_tries(&mut app, fx.place);
        fx.handle.kill();
        wait_until("the drop", || {
            link_state(&app, fx.place) == Some(LinkState::Stalled)
        });
        let area = app.layout.editor;
        let t0 = Instant::now();
        let after = |ms| t0 + Duration::from_millis(ms);
        let mouse = |app: &mut App, kind, (column, row), at| {
            let modifiers = KeyModifiers::NONE;
            let ev = MouseEvent {
                kind,
                column,
                row,
                modifiers,
            };
            app.handle_mouse_at(ev, at);
        };
        let at = (area.x + 8, area.y);
        mouse(&mut app, MouseEventKind::Down(left), at, t0);
        crate::remote::tick(&mut app, t0);
        let to = (at.0 + 3, at.1);
        mouse(&mut app, MouseEventKind::Drag(left), to, after(500));
        crate::remote::tick(&mut app, after(500));
        crate::remote::tick(&mut app, after(5000));
        assert!(app.dialog.is_none(), "{end}: the button is held");
        assert!(!crate::remote::busy(&app), "{end}: no fast polling");
        assert!(app.dragging);
        let off = crate::divider::OFF_WINDOW;
        match end {
            "release" => {
                mouse(&mut app, MouseEventKind::Up(left), to, after(5000));
                assert!(!app.dragging, "the drag got its release");
            }
            "motion" => mouse(&mut app, MouseEventKind::Moved, at, after(5000)),
            "off the window" => {
                mouse(&mut app, MouseEventKind::Moved, (off, off), after(5000));
            }
            _ => {
                crate::event_loop::step(
                    &mut Terminal::new(TestBackend::new(100, 24)).unwrap(),
                    &mut crate::frontend::tests::FakeFrontend::default(),
                    &mut Default::default(),
                    &mut app,
                    [Event::FocusLost],
                    after(5000),
                )
                .unwrap();
            }
        }
        crate::remote::tick(&mut app, after(5900));
        assert!(app.dialog.is_none(), "{end}: right after the release");
        crate::remote::tick(&mut app, after(6100));
        assert_eq!(asked(&app), Some(fx.place), "{end}");
    }
}

#[test]
fn the_question_goes_away_with_its_place_and_with_the_window() {
    let (mut app, fx, tries) = dropped_and_asked();
    crate::window_frontend::request_quit(&mut app);
    assert_eq!(asked(&app), None);
    assert_eq!(tries.load(Ordering::SeqCst), 0);

    let (mut app, fx2, tries2) = dropped_and_asked();
    lifecycle::disconnect_place(&mut app, fx2.place);
    assert!(app.dialog.is_none());

    // An answer that comes after its place went away, or after its link ended, starts nothing.
    lifecycle::answer_reconnect(&mut app, fx2.place);
    let (mut app, fx3, tries3) = dropped_and_asked();
    remote_of(&app, fx3.place).shutdown(true);
    answer(&mut app, 0);
    passes(&mut app);
    assert!(app.dialog.is_none());
    for t in [tries, tries2, tries3] {
        assert_eq!(t.load(Ordering::SeqCst), 0);
    }
    drop(fx);
}

#[test]
fn a_question_that_another_dialog_replaced_is_asked_again() {
    let (mut app, fx, tries) = dropped_and_asked();
    let other = ConfirmDialog::new("t", "m", &["OK"]);
    app.open_dialog(DialogWidget::Confirm(other), DialogAction::QuitTerminals);
    assert_eq!(asked(&app), None);
    app.dialog = None;
    settle(&mut app, "the question again", |a| {
        asked(a) == Some(fx.place)
    });
    assert_eq!(tries.load(Ordering::SeqCst), 0);
}

/// The real drop: the link is stalled while the question is open, then given up, with the place
/// kept live in the window; its folders draw no row of their own either time.
#[test]
fn a_dropped_link_leaves_only_the_connection_row() {
    use crate::commands::explorer_ssh::{SshConn, SshRowKind, SshView};
    use crate::ssh_conn::model::{ConnId, ConnState, Fail};
    let (app, fx) = window(&[("a.txt", "a\n")]);
    let mut app = TiedApp(app);
    let place = fx.place;
    crate::commands::explorer::ensure_loaded(&mut app);
    let show = |app: &mut App, state| {
        app.explorer.set_ssh(Some(SshView {
            store_refused: None,
            conns: vec![SshConn {
                id: ConnId([1; 16]),
                name: "web".into(),
                user: None,
                host: "example.com".into(),
                state,
                place: Some(place),
            }],
        }));
    };
    let folder_rows = |app: &App| {
        (app.explorer.rows.iter())
            .filter(|r| r.place == place && !r.header)
            .count()
    };
    let has_row = |app: &App| {
        (app.explorer.rows.iter()).any(|r| r.ssh == Some(SshRowKind::Connection(ConnId([1; 16]))))
    };
    show(&mut app, ConnState::Connected { place });
    assert!(folder_rows(&app) > 0, "listed while up");
    {
        let SshState::Live(live) = &mut app.places.ssh_mut(place).unwrap().state else {
            panic!("live");
        };
        let fs = RemoteFs::new(live.remote.clone());
        let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
        live.life = Some(lifecycle::life_with(&live.remote, Some(sup)));
    }
    fx.handle.kill();
    settle(&mut app, "the question", |a| asked(a) == Some(place));
    crate::commands::explorer::sync_places(&mut app);
    assert_eq!(folder_rows(&app), 0, "while the question is open");
    assert!(has_row(&app));
    answer(&mut app, 0);
    settle(&mut app, "the give-up", |a| {
        matches!(link_state(a, place), Some(LinkState::Failed(_)))
    });
    crate::commands::explorer::sync_places(&mut app);
    let offline = ConnState::Failed {
        fail: Fail::Offline,
        details: None,
    };
    show(&mut app, offline);
    assert_eq!(folder_rows(&app), 0, "offline");
    assert!(has_row(&app));
}
