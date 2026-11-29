//! R29a: a remote window after the connect: the `[SSH: host]` title and the status segment from
//! the validated target (AC-R5, SEC-R10, SEC-R21), every link state in the status row
//! (AC-R13), the link's events as notices and the re-check of files changed during a drop
//! (AC-R14), the remote wording of a modified tab whose server file was deleted (AC-R8), and the
//! event loop staying awake while a server file call is out. Every test name starts with
//! `remote_lifecycle_`.
//!
//! The link states are real: the in-process helper of `vr_remote::testkit` is dropped
//! (`ServerHandle::kill`) and vr-remote's own supervisor runs with a test connector and clock.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::{Terminal, backend::TestBackend};
use vr_core::{DiskState, motion};
use vr_remote::error::ConnectError;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, Remote, RemoteEvent};
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::i18n::Lang;
use crate::place::RemotePlace;
use crate::remote::lifecycle::{self, Tone};
use crate::ui::dialog::DialogWidget;

const TARGET: &str = "bob@h";
/// What the test helper says its host is: never shown (SEC-R21).
const SERVER_HOST: &str = "evil-host";

struct Fixture {
    _tmp: tempfile::TempDir,
    install: tempfile::TempDir,
    handle: ServerHandle,
    remote: Remote,
    fs: RemoteFs,
    /// The workspace folder as the window names it (on this disk only the decoy).
    local: PathBuf,
    /// The same folder on the "server".
    server: PathBuf,
    prefix: PathBuf,
}

/// A remote window on `ws` that came from the connect to `target`; `uid` is the account the
/// helper runs as. The server folder holds `files`.
fn window_as(target: Option<&str>, uid: u32, files: &[(&str, &str)]) -> (App, Fixture) {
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
        |info| {
            info.uid = uid;
            info.host = SERVER_HOST.into();
        },
    );
    let rfs = RemoteFs::new(r.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    let (mut app, _) = test_app(&local);
    app.recovery_dir = Some(base.join("recovery"));
    let mut place = RemotePlace::new(r.clone(), Arc::new(rfs.clone())).with_server(rfs.clone());
    if let Some(t) = target {
        place = place.with_target(t);
    }
    app.become_remote(place).expect("remote");
    (
        app,
        Fixture {
            _tmp: tmp,
            install,
            handle,
            remote: r,
            fs: rfs,
            local,
            server,
            prefix,
        },
    )
}

fn window(files: &[(&str, &str)]) -> (App, Fixture) {
    window_as(Some(TARGET), 1000, files)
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

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn row(t: &Terminal<TestBackend>, y: u16) -> String {
    let buf = t.backend().buffer();
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect()
}

fn status_row(app: &mut App, w: u16) -> String {
    let t = draw(app, w, 24);
    row(&t, 23)
}

// ---- the supervisor's test parts --------------------------------------------------------------

/// The first `free` waits pass at once; later ones hold until the supervisor stops, so a state
/// stays on screen.
struct Hold {
    free: usize,
}

impl Clock for Hold {
    fn wait(&mut self, _: Duration, stop: &Stop) {
        if self.free > 0 {
            self.free -= 1;
        } else {
            stop.wait(Duration::from_secs(600));
        }
    }
}

/// A fresh testkit helper on the same install folder and path prefix (same install id, same
/// folders).
struct Again {
    dir: PathBuf,
    prefix: PathBuf,
    kept: Vec<(Remote, ServerHandle)>,
}

impl Connector for Again {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _may_install: bool, _stop: &Stop) -> Attempt {
        let (remote, handle) = testkit::remote_at(&self.dir, &self.prefix);
        let result = remote
            .session()
            .map(|s| (s, remote.info().clone()))
            .map_err(|_| ConnectError::MasterGone);
        self.kept.push((remote, handle));
        Attempt {
            result,
            installed: false,
        }
    }
}

/// The master is gone: every try asks for a login.
struct NoMaster;

impl Connector for NoMaster {
    fn master_alive(&mut self) -> bool {
        false
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        unreachable!("no launch without a master")
    }
}

/// Every launch fails with the error `make` builds.
struct Fails(fn() -> ConnectError);

impl Connector for Fails {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        Attempt {
            result: Err((self.0)()),
            installed: false,
        }
    }
}

fn supervise(app: &mut App, fx: &Fixture, conn: Box<dyn Connector>, clock: Box<dyn Clock>) {
    let fs = fx.fs.clone();
    lifecycle::attach_with(app, move || Some(Supervisor::start(fs, conn, clock)));
}

fn state_is(want: LinkState) -> impl Fn(&App) -> bool {
    move |a: &App| a.remote().is_some_and(|r| r.state() == want)
}

/// Drives the window's link into `state` for real (see the module docs).
fn drive(app: &mut App, fx: &Fixture, state: &LinkState) {
    match state {
        LinkState::Connected => {}
        LinkState::Stalled => {
            lifecycle::attach_with(app, || None);
            fx.handle.kill();
        }
        LinkState::Reconnecting { .. } => {
            supervise(app, fx, Box::new(NoMaster), Box::new(Hold { free: 0 }));
            fx.handle.kill();
        }
        LinkState::LoginNeeded => {
            supervise(app, fx, Box::new(NoMaster), Box::new(Hold { free: 1 }));
            fx.handle.kill();
        }
        LinkState::Failed(FailReason::GaveUp) => {
            let fail = || ConnectError::HashMismatch;
            supervise(app, fx, Box::new(Fails(fail)), Box::new(Hold { free: 99 }));
            fx.handle.kill();
        }
        LinkState::Failed(_) => {
            let fail = || ConnectError::NoHasher;
            supervise(app, fx, Box::new(Fails(fail)), Box::new(Hold { free: 99 }));
            fx.handle.kill();
        }
        LinkState::Closed => fx.remote.shutdown(false),
    }
    settle(app, &format!("{state:?}"), state_is(state.clone()));
}

/// Every state the status row shows, with the full text expected at 120 columns.
fn states() -> Vec<(LinkState, &'static str, Tone)> {
    vec![
        (LinkState::Connected, "SSH: bob@h ", Tone::Normal),
        (
            LinkState::Stalled,
            "SSH: bob@h — not responding",
            Tone::Warning,
        ),
        (
            LinkState::Reconnecting { n: 1 },
            "SSH: bob@h — disconnected, reconnecting (1)",
            Tone::Warning,
        ),
        (
            LinkState::LoginNeeded,
            "SSH: bob@h — login needed",
            Tone::Warning,
        ),
        (
            LinkState::Failed(FailReason::Connect(ConnectError::NoHasher)),
            "SSH: bob@h — failed",
            Tone::Error,
        ),
        (
            LinkState::Failed(FailReason::GaveUp),
            "SSH: bob@h — failed",
            Tone::Error,
        ),
        (LinkState::Closed, "SSH: bob@h — closed", Tone::Normal),
    ]
}

// ---- title (AC-R5, SEC-R21) -------------------------------------------------------------------

#[test]
fn remote_lifecycle_title_names_the_validated_target_and_the_folder() {
    let (mut app, fx) = window(&[]);
    assert_eq!(
        app.title(),
        format!("vr-ide — [SSH: bob@h] {}", fx.local.display())
    );
    assert!(!app.title().contains(SERVER_HOST));
    app.workspace = crate::workspace::Workspace::empty();
    assert_eq!(app.title(), "vr-ide — [SSH: bob@h]");
    drop(fx);
}

#[test]
fn remote_lifecycle_title_without_a_target_names_no_host() {
    // No validated target (a window made without the connect): no host at all.
    let (app, fx) = window_as(None, 1000, &[]);
    assert_eq!(
        app.title(),
        format!("vr-ide — [SSH] {}", fx.local.display())
    );
    // The status row has no segment then: nothing but the validated target may name it.
    assert!(lifecycle::segment(&app).is_none());
}

#[test]
fn remote_lifecycle_local_window_title_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = test_app(dir.path());
    assert_eq!(app.title(), format!("vr-ide — {}", app.workspace.label()));
    assert!(!app.title().contains("[SSH"));
    assert!(lifecycle::segment(&app).is_none());
}

// ---- status segment, every state (AC-R13) -----------------------------------------------------

#[test]
fn remote_lifecycle_status_row_shows_every_link_state() {
    let mut seen = 0;
    for (state, text, tone) in states() {
        let (mut app, fx) = window(&[]);
        drive(&mut app, &fx, &state);
        let seg = lifecycle::segment(&app).expect("a segment");
        assert_eq!(seg.tone, tone, "{state:?}");
        let status = status_row(&mut app, 120);
        assert!(
            status.starts_with(&format!(" {text}")),
            "{state:?}: {status:?}"
        );
        assert!(!status.contains(SERVER_HOST), "{status:?}");
        seen += 1;
    }
    assert_eq!(
        seen, 7,
        "connected, stalled, reconnecting, login, failed x2, closed"
    );
}

#[test]
fn remote_lifecycle_status_row_root_shows_root_at_host() {
    let (mut app, _fx) = window_as(Some("h"), 0, &[]);
    assert!(status_row(&mut app, 120).starts_with(" SSH: root@h "));
    // A target that names its user is shown as validated.
    let (mut app, _fx) = window_as(Some("admin@h"), 0, &[]);
    assert!(status_row(&mut app, 120).starts_with(" SSH: admin@h "));
}

#[test]
fn remote_lifecycle_status_segment_shrinks_and_keeps_the_file_name() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    drive(&mut app, &fx, &LinkState::Reconnecting { n: 1 });
    let wide = status_row(&mut app, 120);
    assert!(wide.contains("disconnected, reconnecting (1)"), "{wide:?}");
    let mid = status_row(&mut app, 60);
    assert!(mid.starts_with(" SSH: reconnecting (1) "), "{mid:?}");
    assert!(mid.contains("a.txt"), "{mid:?}");
    let narrow = status_row(&mut app, 30);
    assert!(narrow.starts_with(" SSH (1) "), "{narrow:?}");
    assert!(narrow.contains("a.txt"), "{narrow:?}");
}

#[test]
fn remote_lifecycle_status_texts_exist_in_vietnamese() {
    let (mut app, _fx) = window(&[]);
    app.settings.language = Lang::Vi;
    for (state, _, _) in states() {
        let seg = lifecycle::segment_for(&app, TARGET, &state);
        assert!(seg.tiers[0].starts_with("SSH"), "{state:?}: {seg:?}");
        if state != LinkState::Connected && state != LinkState::Closed {
            assert!(!seg.tiers[0].is_ascii(), "translated: {seg:?}");
        }
    }
}

fn screen(app: &mut App, fx: &Fixture, w: u16, h: u16) -> String {
    let t = draw(app, w, h);
    format!("{}", t.backend()).replace(fx.local.parent().unwrap().to_str().unwrap(), "<tmp>")
}

#[test]
fn remote_lifecycle_snapshots_connected_and_reconnecting_in_both_languages() {
    for (state, name) in [
        (LinkState::Connected, "connected"),
        (LinkState::Reconnecting { n: 1 }, "reconnecting"),
    ] {
        let (mut app, fx) = window_as(Some("h"), 0, &[("main.rs", "fn main() {}\n")]);
        open(&mut app, &fx.local.join("main.rs"));
        drive(&mut app, &fx, &state);
        app.notices.clear();
        for lang in [Lang::En, Lang::Vi] {
            app.settings.language = lang;
            for (w, h) in [(120, 40), (80, 24)] {
                let s = screen(&mut app, &fx, w, h);
                assert!(s.contains("root@h") || w < 100, "{s}");
                assert!(!s.contains(SERVER_HOST), "{s}");
                let l = if lang == Lang::En { "en" } else { "vi" };
                insta::assert_snapshot!(format!("remote_lifecycle_{name}_{l}_{w}x{h}"), s);
            }
        }
    }
}

// ---- events -> notices (AC-R13, AC-R14) -------------------------------------------------------

#[test]
fn remote_lifecycle_drop_and_reconnect_tell_once_and_recheck_changed_files() {
    let (mut app, fx) = window(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    open(&mut app, &fx.local.join("b.txt"));
    append(&mut app, "mine\n");
    // Changed on the server while nothing watches; then the link drops.
    fs::write(fx.server.join("a.txt"), "a2\n").unwrap();
    fs::write(fx.server.join("b.txt"), "b2\n").unwrap();
    lifecycle::attach_with(&mut app, || None);
    fx.handle.kill();
    settle(&mut app, "the drop", state_is(LinkState::Stalled));
    assert_eq!(
        notices(&app).matches("connection to bob@h lost").count(),
        1,
        "{}",
        notices(&app)
    );
    // The supervisor of the window reconnects (a fresh helper, same install and folders).
    let fs = fx.fs.clone();
    let conn = Again {
        dir: fx.install.path().to_path_buf(),
        prefix: fx.prefix.clone(),
        kept: Vec::new(),
    };
    let life = app.remote_ui.life.take();
    drop(life);
    lifecycle::attach_with(&mut app, move || {
        Some(Supervisor::start(
            fs,
            Box::new(conn),
            Box::new(Hold { free: 99 }),
        ))
    });
    settle(&mut app, "the reconnect", |a| {
        notices(a).contains("reconnected to bob@h") && crate::place_jobs::pending(a) == 0
    });
    settle(&mut app, "a.txt reloaded", |a| {
        a.docs.iter().any(|d| d.buffer.text() == "a2\n")
    });
    let doc = |name: &str| {
        let p = fx.local.join(name);
        app.docs
            .iter()
            .find(|d| d.path.as_deref() == Some(p.as_path()))
            .unwrap()
    };
    assert_eq!(doc("b.txt").buffer.text().to_string(), "b\nmine\n");
    assert_eq!(doc("b.txt").disk_state, DiskState::ChangedOnDisk);
    let n = notices(&app);
    assert!(n.contains("changed on the server:"), "{n}");
    assert!(n.contains("a.txt") && n.contains("b.txt"), "{n}");
    assert!(!n.contains(SERVER_HOST), "{n}");
    assert!(
        !n.contains("connection to bob@h lost"),
        "no stale drop notice: {n}"
    );
}

#[test]
fn remote_lifecycle_login_needed_and_failures_give_one_notice_each() {
    let (mut app, fx) = window(&[]);
    drive(&mut app, &fx, &LinkState::LoginNeeded);
    settle(&mut app, "the login notice", |a| {
        notices(a).contains("bob@h: ssh needs a new login")
    });
    assert!(
        notices(&app).contains("bob@h: ssh needs a new login"),
        "{}",
        notices(&app)
    );

    let (mut app, fx) = window(&[]);
    drive(&mut app, &fx, &LinkState::Failed(FailReason::GaveUp));
    settle(&mut app, "the gave-up notice", |a| {
        notices(a).contains("bob@h: could not reconnect after 10 tries")
    });
    let n = notices(&app);
    assert!(
        n.contains("bob@h: could not reconnect after 10 tries"),
        "{n}"
    );
    assert_eq!(n.matches("bob@h: could not reconnect").count(), 1, "{n}");
    assert!(
        !n.contains("connection to bob@h lost"),
        "the failure replaces it: {n}"
    );

    let (mut app, fx) = window(&[]);
    drive(
        &mut app,
        &fx,
        &LinkState::Failed(FailReason::Connect(ConnectError::NoHasher)),
    );
    let want = crate::remote::connect::error_text(Lang::En, &ConnectError::NoHasher);
    settle(&mut app, "the failure notice", |a| {
        notices(a).contains(&format!("bob@h: {want}"))
    });
    let n = notices(&app);
    assert!(n.contains(&format!("bob@h: {want}")), "{n}");
    assert!(
        !n.contains("connection to bob@h lost"),
        "replaced by the failure: {n}"
    );
}

#[test]
fn remote_lifecycle_every_failure_and_lost_terminals_have_a_text() {
    let (mut app, _fx) = window(&[]);
    lifecycle::attach_with(&mut app, || None);
    for (why, want) in [
        (
            FailReason::DifferentServer,
            "bob@h: not the same server as at the connect; nothing was sent",
        ),
        (
            FailReason::DifferentFolder,
            "bob@h: a workspace folder is not the same folder",
        ),
        (FailReason::Version { server: 7 }, "another version (7)"),
        (
            FailReason::Protocol(vr_remote::error::Violation::UnknownStream { stream: 9 }),
            "broke the protocol",
        ),
    ] {
        lifecycle::apply(&mut app, RemoteEvent::StateChanged(LinkState::Failed(why)));
        assert!(notices(&app).contains(want), "{want}: {}", notices(&app));
    }
    lifecycle::apply(&mut app, RemoteEvent::PtysLost(1));
    lifecycle::apply(&mut app, RemoteEvent::PtysLost(2));
    lifecycle::apply(&mut app, RemoteEvent::PtysLost(0));
    let n = notices(&app);
    assert!(n.contains("1 terminal or agent on bob@h ended"), "{n}");
    assert!(n.contains("2 terminals or agents on bob@h ended"), "{n}");
    for lang in [Lang::En, Lang::Vi] {
        app.settings.language = lang;
        let text = lifecycle::fail_text(&app, &FailReason::GaveUp);
        assert!(text.contains("10"), "{text}");
    }
}

// ---- deleted on the server (AC-R8 wording) ----------------------------------------------------

#[test]
fn remote_lifecycle_modified_tab_whose_server_file_was_deleted_names_the_server() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    let p = fx.local.join("a.txt");
    open(&mut app, &p);
    append(&mut app, "mine\n");
    fs::remove_file(fx.server.join("a.txt")).unwrap();
    crate::place_jobs::recheck_remote(&mut app, &p, false);
    settle(&mut app, "the question", |a| a.dialog.is_some());
    let Some(DialogWidget::Confirm(d)) = app.dialog.as_ref().map(|d| &d.widget) else {
        panic!("a confirm dialog");
    };
    assert_eq!(d.title, "File Deleted on bob@h");
    assert!(d.message.contains("was deleted on bob@h"), "{}", d.message);
    assert!(!d.message.contains("on disk"), "{}", d.message);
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
fn remote_lifecycle_kept_notices_name_the_server_and_stay_unchanged_locally() {
    let (app, _fx) = window(&[]);
    assert_eq!(
        lifecycle::kept_notice(&app, "a.txt", true),
        "a.txt was deleted on bob@h; the buffer is kept"
    );
    assert_eq!(
        lifecycle::kept_notice(&app, "a.txt", false),
        "a.txt changed on bob@h; your unsaved changes are kept"
    );
    let dir = tempfile::tempdir().unwrap();
    let (local, _) = test_app(dir.path());
    assert_eq!(
        lifecycle::kept_notice(&local, "a.txt", true),
        "a.txt was deleted on disk; the buffer is kept"
    );
    assert_eq!(
        lifecycle::kept_notice(&local, "a.txt", false),
        "a.txt changed on disk; your unsaved changes are kept"
    );
    assert!(lifecycle::deleted_wording(&local, "a.txt").is_none());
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

// ---- the connect flow attaches the lifecycle --------------------------------------------------

#[test]
fn remote_lifecycle_connect_attaches_the_link_and_the_window_close_stops_it() {
    use crate::remote_connect_tests::{Script, request};
    use crate::remote_connect_wiring_tests::{pick, picker_ready, run_until, world};
    let mut w = world(true, vec![Script::Ok]);
    let req = request(&w.fake, TARGET, "~/.vr-ide-server");
    assert!(crate::remote::start(&mut w.app, req));
    run_until(&mut w.app, "the picker", picker_ready);
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the remote window", |a| a.is_remote());
    assert_eq!(w.app.title(), "vr-ide — [SSH: bob@h] /home/bob/proj");
    let life = w.app.remote_ui.life.as_ref().expect("the link is watched");
    assert!(!life.supervised(), "the fake backend has no connector");
    assert!(status_row(&mut w.app, 120).starts_with(" SSH: bob@h "));
    crate::remote::shutdown(&mut w.app);
    assert!(w.app.remote_ui.life.is_none());
}
