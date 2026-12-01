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
        // A workspace job's late answer, applied as the event loop does.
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
    // The state is set before its event is sent: one more tick after it applies the event.
    std::thread::sleep(Duration::from_millis(30));
    app.tick(Instant::now());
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
    // The state is set before its event reaches the window: the notice follows on a tick.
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

/// Since S10a the connect adds an SSH place (the window stays local): the place holds the
/// link and its watched events; the window's close stops them and closes the master.
#[test]
fn remote_lifecycle_connect_attaches_the_link_and_the_window_close_stops_it() {
    use crate::remote_connect_tests::{Script, request};
    use crate::remote_connect_wiring_tests::{pick, picker_ready, run_until, world};
    let mut w = world(true, vec![Script::Ok]);
    let req = request(&w.fake, TARGET, "~/.vr-ide-server");
    assert!(crate::remote::start(&mut w.app, req));
    run_until(&mut w.app, "the picker", picker_ready);
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    let id = live_place(&w.app);
    assert!(!w.app.is_remote(), "the window stays local");
    assert!(!w.app.title().contains("SSH"), "{}", w.app.title());
    let live = w.app.places.ssh(id).unwrap().live().unwrap();
    assert!(live.link.is_some(), "the place holds the link");
    let life = live.life.as_ref().expect("the link is watched");
    assert!(!life.supervised(), "the fake backend has no connector");
    assert!(w.app.remote_ui.life.is_none(), "the window watches no link");
    crate::remote::shutdown(&mut w.app);
    let live = w.app.places.ssh(id).unwrap().live().unwrap();
    assert!(live.life.is_none() && live.link.is_none(), "stopped");
    assert_eq!(
        w.fake.closes.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "ssh -O exit on the master"
    );
    crate::commands::terminal::shutdown(&mut w.app);
}

/// The SSH place a connect just added (S10a, AC-S1): live, with its `SSH: bob@h` explorer
/// section and its `SSH: bob@h` server tab, active.
fn live_place(app: &App) -> crate::places::PlaceId {
    use crate::commands::terminal::TermRole;
    let [ssh] = app.places.all() else {
        panic!("one SSH place: {}", app.places.all().len());
    };
    let id = ssh.id();
    assert_eq!(ssh.target, TARGET);
    assert!(ssh.is_live(), "the place is live");
    assert!(
        (app.explorer.sections.iter()).any(|s| s.place == id && s.title == "SSH: bob@h"),
        "its section"
    );
    let tab = app.terminal.active_tab().expect("the SSH tab");
    assert_eq!(tab.role(), TermRole::SshMain(id));
    assert_eq!(tab.title(), "SSH: bob@h");
    assert_eq!(app.active_place(), id);
    id
}

/// Waits (at most 10 s) until no process runs in `dir` (the testkit "server" runs on this
/// machine, so its shells are local processes).
fn wait_no_process_in(dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive: Vec<u32> = fs::read_dir("/proc")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
            .filter(|pid: &u32| fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|c| c == dir))
            .collect();
        if alive.is_empty() {
            return;
        }
        assert!(Instant::now() < deadline, "left on the server: {alive:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The old remote window over SSH place `id`'s connection, as the connect built it until S10a
/// (the removed `take_place`): the place's link, its watched events and its folder move to the
/// window. The old window's lifecycle (`RemoteUi::life`, `remote.disconnect`, the login tab
/// opened again) is still the code these cases cover; S10b moves it to each place and rewrites
/// them on the place (see the S10a notes).
fn into_old_window(w: &mut crate::remote_connect_wiring_tests::World, id: crate::places::PlaceId) {
    let app = &mut w.app;
    // The place's SSH tab leaves the panel (these cases count the old window's own terminals)
    // but keeps running on the helper, as the old window's server processes would: closing it
    // here would race its kill ladder against the cases' own shells and the helper shutdown.
    while let Some(tab) = crate::commands::terminal::take_tab(app, 0) {
        w.kept_tabs.push(tab);
    }
    let ws = app.places.remove(id).expect("the place");
    assert!(ws.login_tab.is_none(), "the master answered: no login tab");
    let folders = ws.ws.paths();
    let crate::places::SshState::Live(live) = ws.state else {
        panic!("not live");
    };
    let server = live.server.clone().expect("typed fs");
    let place = RemotePlace::new(live.remote.clone(), Arc::new(server.clone()))
        .with_server(server)
        .with_target(ws.target.clone());
    app.become_remote(place).expect("the old remote window");
    app.remote_ui.link = live.link;
    app.remote_ui.life = live.life;
    app.open_workspace(crate::workspace::Workspace::single(folders[0].clone()));
    assert!(app.is_remote() && app.places.all().len() == 1);
}

// ---- R29b: login again, fence question, retry, close question, disconnect, session -----------

fn confirm(app: &App) -> crate::ui::dialog::ConfirmDialog {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Confirm(c)) => c.clone(),
        _ => panic!("no confirm dialog: {}", notices(app)),
    }
}

/// Answers the open confirm dialog with the button `label` (Right moves, Enter answers).
fn choose(app: &mut App, label: &str) {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let c = confirm(app);
    let i = c.buttons.iter().position(|b| b == label).unwrap();
    let n = c.buttons.len();
    for _ in 0..(i + n - c.selected) % n {
        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

fn dialog_action(app: &App) -> Option<String> {
    app.dialog.as_ref().map(|d| format!("{:?}", d.action))
}

/// A connect-flow window (fake ssh backend, testkit helper) on /home/bob/proj whose login
/// program is `login` (a stand-in for ssh's login).
fn connected(login: &str) -> crate::remote_connect_wiring_tests::World {
    use crate::remote_connect_tests::Script;
    use crate::remote_connect_wiring_tests::{pick, picker_ready, run_until, world};
    let w = world(true, vec![Script::Ok]);
    *w.fake.login_cmd.lock().unwrap() =
        Some((PathBuf::from("/bin/sh"), vec!["-c".into(), login.into()]));
    let mut w = w;
    crate::commands::remote::slash(&mut w.app, TARGET).unwrap();
    run_until(&mut w.app, "the picker", picker_ready);
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    let id = live_place(&w.app);
    into_old_window(&mut w, id);
    w.app.notices.clear();
    w
}

fn login_tabs(app: &App) -> usize {
    (app.terminal.tabs.iter())
        .filter(|t| t.connect_login.is_some())
        .count()
}

/// Counts launches; every launch fails (a dead helper file, say).
struct CountFails(Arc<std::sync::atomic::AtomicUsize>);

impl Connector for CountFails {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Attempt {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }
}

/// The master is gone until `back` is set; then launches use `Again`.
struct LoginThenAgain {
    back: Arc<std::sync::atomic::AtomicBool>,
    again: Again,
}

impl Connector for LoginThenAgain {
    fn master_alive(&mut self) -> bool {
        self.back.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn launch(&mut self, may_install: bool, stop: &Stop) -> Attempt {
        self.again.launch(may_install, stop)
    }
}

/// The first wait holds until `open` is set (or the supervisor stops); later ones pass.
struct Gate {
    open: Arc<std::sync::atomic::AtomicBool>,
}

impl Clock for Gate {
    fn wait(&mut self, _: Duration, stop: &Stop) {
        while !self.open.load(std::sync::atomic::Ordering::SeqCst) && !stop.is_set() {
            stop.wait(Duration::from_millis(5));
        }
    }
}

/// A launch that waits for the stop; `ended` is set when the supervisor's thread drops it.
struct Waits {
    ended: Arc<std::sync::atomic::AtomicBool>,
    hang: bool,
}

impl Connector for Waits {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _: bool, stop: &Stop) -> Attempt {
        if self.hang {
            // Ignores the stop: the window's close must not wait for it past its bound.
            std::thread::sleep(Duration::from_secs(8));
        } else {
            stop.wait(Duration::from_secs(600));
            // The cancel path takes a moment (killing and reaping the launch's ssh): the
            // close must wait for it, not just set the stop.
            std::thread::sleep(Duration::from_millis(300));
        }
        Attempt {
            result: Err(ConnectError::Cancelled),
            installed: false,
        }
    }
}

impl Drop for Waits {
    fn drop(&mut self) {
        self.ended.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

// -- m3: one Life, distinct notices across a drop and a reconnect --

#[test]
fn remote_lifecycle_one_supervisor_drop_then_reconnect_leaves_one_current_notice() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    let open_gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let conn = Again {
        dir: fx.install.path().to_path_buf(),
        prefix: fx.prefix.clone(),
        kept: Vec::new(),
    };
    supervise(
        &mut app,
        &fx,
        Box::new(conn),
        Box::new(Gate {
            open: open_gate.clone(),
        }),
    );
    fx.handle.kill();
    settle(
        &mut app,
        "reconnecting",
        state_is(LinkState::Reconnecting { n: 1 }),
    );
    let lost: Vec<String> = (app.notices.iter())
        .map(|n| n.text.clone())
        .filter(|t| t.contains("connection to bob@h lost"))
        .collect();
    assert_eq!(lost.len(), 1, "exactly one drop notice: {}", notices(&app));
    open_gate.store(true, std::sync::atomic::Ordering::SeqCst);
    settle(&mut app, "the reconnect", |a| {
        notices(a).contains("reconnected to bob@h")
    });
    let texts: Vec<String> = app.notices.iter().map(|n| n.text.clone()).collect();
    assert_eq!(
        texts
            .iter()
            .filter(|t| t.contains("connection to bob@h lost"))
            .count(),
        0,
        "the same Life replaced its drop notice: {texts:?}"
    );
    assert_eq!(
        texts.iter().filter(|t| t.contains("reconnected")).count(),
        1,
        "{texts:?}"
    );
}

// -- login needed: the login tab opens again once per cycle (AC-R13) --

#[test]
fn remote_lifecycle_login_needed_opens_the_login_tab_once_then_hides_it() {
    let mut w = connected("sleep 30");
    // The master answered at once: the connect needed no login tab.
    assert!(!w.app.remote_ui.login_hidden());
    assert_eq!(login_tabs(&w.app), 0);
    let fs = w.app.server_fs().unwrap();
    let back = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let conn = LoginThenAgain {
        back: back.clone(),
        again: Again {
            dir: w.fake.install.path().to_path_buf(),
            prefix: w.fake.prefix.lock().unwrap().clone().unwrap(),
            kept: Vec::new(),
        },
    };
    // Each wait passes after a pause, so the cycle runs its tries for real (10 tries take
    // about 3 s: the login below lands well inside the cycle).
    struct Short;
    impl Clock for Short {
        fn wait(&mut self, _: Duration, stop: &Stop) {
            stop.wait(Duration::from_millis(300));
        }
    }
    lifecycle::attach_with(&mut w.app, move || {
        Some(Supervisor::start(fs, Box::new(conn), Box::new(Short)))
    });
    w.fake.handles.lock().unwrap()[0].kill();
    settle(&mut w.app, "the login tab", |a| login_tabs(a) == 1);
    let tab = w
        .app
        .terminal
        .tabs
        .iter()
        .find(|t| t.connect_login.is_some())
        .unwrap();
    assert_eq!(tab.title(), "SSH login: bob@h");
    assert!(tab.running(), "the login program runs on this machine");
    assert!(w.app.terminal.visible, "shown, so ssh's questions are seen");
    assert!(
        notices(&w.app).contains("bob@h: ssh needs a new login; answer it in the SSH login tab"),
        "{}",
        notices(&w.app)
    );
    // More tries of the same cycle: no second tab.
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(700) {
        w.app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(login_tabs(&w.app), 1, "once per cycle, not in a loop");
    // The user logged in: the master answers, the tab leaves the panel, the link is back.
    back.store(true, std::sync::atomic::Ordering::SeqCst);
    settle(&mut w.app, "the reconnect", |a| {
        notices(a).contains("reconnected to bob@h")
    });
    assert_eq!(login_tabs(&w.app), 0, "kept out of view");
    assert!(w.app.remote_ui.login_hidden());
    crate::remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

#[test]
fn remote_lifecycle_a_login_tab_that_ends_closes_with_one_notice() {
    let mut w = connected("exit 1");
    lifecycle::attach_with(&mut w.app, || None);
    lifecycle::apply(
        &mut w.app,
        RemoteEvent::StateChanged(LinkState::LoginNeeded),
    );
    assert_eq!(login_tabs(&w.app), 1);
    settle(&mut w.app, "the ended login closes", |a| login_tabs(a) == 0);
    let n = notices(&w.app);
    assert_eq!(n.matches("the SSH login to bob@h ended").count(), 1, "{n}");
    crate::remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

// -- the fence refusal asks (AC-R18, SEC-R16) --

#[test]
fn remote_lifecycle_not_the_same_server_or_folder_asks_keep_open_first() {
    for (why, title) in [
        (FailReason::DifferentServer, "Not the Same Server"),
        (FailReason::DifferentFolder, "Not the Same Folder"),
    ] {
        let (mut app, _fx) = window(&[]);
        lifecycle::attach_with(&mut app, || None);
        lifecycle::apply(&mut app, RemoteEvent::StateChanged(LinkState::Failed(why)));
        let c = confirm(&app);
        assert_eq!(c.title, title);
        assert!(c.message.contains("bob@h"), "{}", c.message);
        assert!(c.message.contains("nothing was sent"), "{}", c.message);
        assert!(!c.message.contains(SERVER_HOST), "{}", c.message);
        assert_eq!(c.buttons, ["Disconnect", "Keep open"]);
        assert_eq!(c.selected, 1, "Keep open: nothing is closed by default");
        choose(&mut app, "Keep open");
        assert!(app.is_remote(), "kept");
        lifecycle::apply(
            &mut app,
            RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
        );
        choose(&mut app, "Disconnect");
        assert!(!app.is_remote(), "nothing to ask: disconnected at once");
    }
}

// -- remote.retry --

#[test]
fn remote_lifecycle_retry_after_the_tries_ran_out_runs_one_more_cycle() {
    let (mut app, fx) = window(&[]);
    let launches = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    supervise(
        &mut app,
        &fx,
        Box::new(CountFails(launches.clone())),
        Box::new(Hold { free: 99 }),
    );
    fx.handle.kill();
    settle(
        &mut app,
        "gave up",
        state_is(LinkState::Failed(FailReason::GaveUp)),
    );
    assert_eq!(launches.load(std::sync::atomic::Ordering::SeqCst), 10);
    assert!(
        notices(&app).contains(
            "bob@h: could not reconnect after 10 tries; run SSH: Retry Connection to try again"
        ),
        "{}",
        notices(&app)
    );
    app.run_command("remote.retry", CmdArgs::None);
    assert!(notices(&app).contains("trying to reconnect to bob@h"));
    settle(&mut app, "the second cycle", |_| {
        launches.load(std::sync::atomic::Ordering::SeqCst) == 20
    });
    settle(
        &mut app,
        "gave up again",
        state_is(LinkState::Failed(FailReason::GaveUp)),
    );
}

#[test]
fn remote_lifecycle_retry_in_other_states_says_why_nothing_happens() {
    let (mut app, _fx) = window(&[]);
    lifecycle::attach_with(&mut app, || None);
    app.run_command("remote.retry", CmdArgs::None);
    assert!(notices(&app).contains("already connected to bob@h"));

    let (mut app, fx) = window(&[]);
    drive(&mut app, &fx, &LinkState::Reconnecting { n: 1 });
    app.run_command("remote.retry", CmdArgs::None);
    assert!(notices(&app).contains("already reconnecting to bob@h"));

    let (mut app, _fx) = window(&[]);
    lifecycle::attach_with(&mut app, || None);
    let dir = tempfile::tempdir().unwrap();
    let (mut local, _) = test_app(dir.path());
    local.run_command("remote.retry", CmdArgs::None);
    assert!(notices(&local).contains("this window is not connected to an SSH host"));
    local.run_command("remote.disconnect", CmdArgs::None);
    assert!(
        notices(&local)
            .matches("not connected to an SSH host")
            .count()
            == 2
    );
    drop(app);
}

// -- the close question with counts (AC-R16, SEC-R20) --

#[test]
fn remote_lifecycle_counts_text_names_files_terminals_and_agents() {
    let (app, _fx) = window(&[]);
    let c = lifecycle::Counts {
        unsaved: vec!["a.txt".into()],
        remote_terminals: 2,
        local_terminals: 0,
        agents: 1,
    };
    assert_eq!(
        lifecycle::counts_text(&app, &c),
        "1 unsaved file (a.txt), 2 remote terminals, 1 agent"
    );
    let c = lifecycle::Counts {
        unsaved: vec!["a.txt".into(), "b.txt".into()],
        remote_terminals: 1,
        local_terminals: 3,
        agents: 2,
    };
    assert_eq!(
        lifecycle::counts_text(&app, &c),
        "2 unsaved files (a.txt, b.txt), 1 remote terminal, 3 local terminals, 2 agents"
    );
}

#[test]
fn remote_lifecycle_quit_asks_once_and_save_all_waits_for_the_server_save() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    app.run_command("app.quit", CmdArgs::None);
    let c = confirm(&app);
    assert_eq!(c.title, "Close SSH Workspace");
    assert_eq!(
        c.message,
        "Closing the window ends the SSH workspace on bob@h: 1 unsaved file (a.txt). \
         Discard keeps a copy in the recovery folder."
    );
    assert_eq!(c.buttons, ["Save all", "Discard", "Cancel"]);
    assert_eq!(c.selected, 2, "Cancel selected");
    assert_eq!(
        dialog_action(&app).as_deref(),
        Some("RemoteLeave(Quit)"),
        "one question, not the terminal question then the files question"
    );
    choose(&mut app, "Cancel");
    assert!(!app.quit);
    app.run_command("app.quit", CmdArgs::None);
    choose(&mut app, "Save all");
    settle(&mut app, "the quit after the save", |a| a.quit);
    assert_eq!(
        fs::read_to_string(fx.server.join("a.txt")).unwrap(),
        "a\nmine\n",
        "written on the server first"
    );
    assert!(
        fs::metadata(fx.local.join("a.txt")).is_err(),
        "nothing local"
    );
}

#[test]
fn remote_lifecycle_quit_with_nothing_open_quits_at_once() {
    let (mut app, _fx) = window(&[]);
    app.run_command("app.quit", CmdArgs::None);
    assert!(app.quit);
    assert!(app.dialog.is_none());
}

#[test]
fn remote_lifecycle_save_all_that_is_refused_does_not_close() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    app.run_command("app.quit", CmdArgs::None);
    // The link goes down before the save: it is not written, the window stays.
    fx.handle.kill();
    settle(&mut app, "the drop", |a| {
        a.remote()
            .is_some_and(|r| r.state() != LinkState::Connected)
    });
    choose(&mut app, "Save all");
    settle(&mut app, "the refused save", |a| {
        crate::place_jobs::pending(a) == 0 && a.remote_ui.leaving.is_none()
    });
    assert!(!app.quit, "{}", notices(&app));
    assert!(app.docs[0].is_modified());
}

// -- disconnect (AC-R16): one question, then everything ends and the window is local --

#[test]
fn remote_lifecycle_disconnect_ends_terminals_helper_and_master_and_goes_local() {
    let mut w = connected("sleep 30");
    let server_proj = w.srv.path().canonicalize().unwrap().join("home/bob/proj");
    w.app.run_command("terminal.new", CmdArgs::None);
    settle(&mut w.app, "the remote shell", |a| {
        lifecycle::counts(a).remote_terminals == 1
    });
    // The shell has finished starting and answers a line: a shell still starting under load
    // takes the helper's kill ladder past `CLOSE_WAIT`, which is not what this case measures.
    crate::commands::terminal::type_line(
        &mut w.app,
        "echo VRREADY$((6*7))",
        crate::commands::terminal::LineTarget::Active,
    )
    .unwrap();
    crate::terminal_tests::wait_text(&w.app, "VRREADY42");
    w.app.run_command("remote.disconnect", CmdArgs::None);
    let c = confirm(&w.app);
    assert_eq!(c.title, "Disconnect from bob@h");
    assert_eq!(
        c.message,
        "Disconnecting ends the SSH workspace on bob@h: 1 remote terminal."
    );
    assert_eq!(c.buttons, ["Disconnect", "Cancel"]);
    assert_eq!(c.selected, 1);
    choose(&mut w.app, "Cancel");
    assert!(w.app.is_remote(), "Cancel keeps everything");
    assert_eq!(lifecycle::counts(&w.app).remote_terminals, 1);
    let remote = w.app.remote().unwrap().clone();
    w.app.run_command("remote.disconnect", CmdArgs::None);
    choose(&mut w.app, "Disconnect");
    assert!(!w.app.is_remote(), "local again");
    assert_eq!(w.app.fs().kind(), vr_fs::PlaceKind::Local);
    assert!(w.app.workspace.is_empty(), "the empty welcome state");
    assert!(w.app.docs.is_empty() && w.app.terminal.tabs.is_empty());
    // The disconnect waits for the helper at most `CLOSE_WAIT` and goes on; under a loaded
    // parallel run its kill ladder can finish after that (a shell answers HUP late), so the
    // end is awaited here, bounded.
    let deadline = Instant::now() + Duration::from_secs(10);
    while remote.state() != LinkState::Closed && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        remote.state(),
        LinkState::Closed,
        "the helper was told to end"
    );
    assert_eq!(
        w.fake.closes.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "ssh -O exit on the master"
    );
    assert!(w.app.remote_ui.life.is_none() && !w.app.remote_ui.login_hidden());
    assert!(w.app.remote_ui.link.is_none());
    assert!(notices(&w.app).contains("disconnected from bob@h"));
    assert_eq!(w.app.title(), "vr-ide");
    // The server's shell is gone (the testkit "server" runs on this machine).
    wait_no_process_in(&server_proj);
    // A second connect is possible from the welcome state.
    assert!(
        w.app
            .remote_ui
            .recent
            .first()
            .is_some_and(|e| e.host == TARGET)
    );
}

#[test]
fn remote_lifecycle_disconnect_with_unsaved_text_keeps_a_recovery_copy_on_discard() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    append(&mut app, "mine\n");
    app.run_command("remote.disconnect", CmdArgs::None);
    let c = confirm(&app);
    assert_eq!(c.buttons, ["Save all", "Discard", "Cancel"]);
    choose(&mut app, "Discard");
    assert!(!app.is_remote());
    assert!(app.docs.is_empty());
    let n = notices(&app);
    assert!(n.contains("recovery folder"), "{n}");
    assert_eq!(
        fs::read_to_string(fx.server.join("a.txt")).unwrap(),
        "a\n",
        "nothing written on the server"
    );
    assert!(
        fs::metadata(fx.local.join("a.txt")).is_err(),
        "nothing local"
    );
}

// -- m2: the window's close stops the supervisor within a bound --

#[test]
fn remote_lifecycle_window_close_waits_for_the_supervisor_within_a_bound() {
    for hang in [false, true] {
        let (mut app, fx) = window(&[]);
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        supervise(
            &mut app,
            &fx,
            Box::new(Waits {
                ended: ended.clone(),
                hang,
            }),
            Box::new(Hold { free: 99 }),
        );
        fx.handle.kill();
        settle(
            &mut app,
            "a launch is out",
            state_is(LinkState::Reconnecting { n: 1 }),
        );
        std::thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        crate::remote::shutdown(&mut app);
        let took = t0.elapsed();
        assert!(
            took < crate::remote::CLOSE_WAIT * 3,
            "hang={hang}: the close took {took:?}"
        );
        assert!(app.remote_ui.life.is_none());
        if !hang {
            assert!(
                ended.load(std::sync::atomic::Ordering::SeqCst),
                "the supervisor's thread was joined (its launch cancelled)"
            );
        }
    }
}

// -- the session's [remote] section (AC-R20, SEC-R9) --

#[test]
fn remote_lifecycle_session_keeps_only_the_remote_section() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    app.explorer.expanded.insert(fx.local.join("sub"));
    let s = crate::session::snapshot(&app);
    assert!(s.roots.is_empty(), "{s:?}");
    assert!(s.tabs.is_empty() && s.expanded.is_empty(), "{s:?}");
    assert!(s.terminal.folders.is_empty() && s.ai.sessions.is_empty());
    assert_eq!(
        s.remote,
        Some(crate::session::RemoteSection {
            host: TARGET.into(),
            folders: vec![fx.local.clone()],
        })
    );
    let text = toml::to_string(&s).unwrap();
    assert!(text.contains("[remote]"), "{text}");
    assert_eq!(
        text.matches(fx.local.to_str().unwrap()).count(),
        1,
        "the server folder only in [remote]: {text}"
    );
    // A window without a validated target keeps nothing at all.
    let (app, _fx) = window_as(None, 1000, &[]);
    let s = crate::session::snapshot(&app);
    assert!(s.remote.is_none() && s.roots.is_empty());
}

#[test]
fn remote_lifecycle_session_remote_section_clears_local_fields_on_load() {
    let s = crate::session::Session {
        roots: vec![PathBuf::from("/home/bob/proj")],
        tabs: vec![crate::session::TabState {
            path: PathBuf::from("/home/bob/proj/a.txt"),
            ..Default::default()
        }],
        expanded: vec![PathBuf::from("/home/bob/proj/src")],
        remote: Some(crate::session::RemoteSection {
            host: TARGET.into(),
            folders: vec![PathBuf::from("/home/bob/proj")],
        }),
        ..Default::default()
    };
    let s = crate::session::sanitize(s);
    assert!(s.roots.is_empty() && s.tabs.is_empty() && s.expanded.is_empty());
    assert_eq!(s.remote.as_ref().unwrap().host, TARGET);
    let bad = crate::session::Session {
        roots: vec![PathBuf::from("/home/bob/proj")],
        remote: Some(crate::session::RemoteSection {
            host: "-oProxyCommand=x".into(),
            folders: vec![PathBuf::from("/home/bob/proj")],
        }),
        ..Default::default()
    };
    let bad = crate::session::sanitize(bad);
    assert!(bad.remote.is_none(), "a bad target is dropped");
    assert!(bad.roots.is_empty(), "and the local fields stay empty");
}

#[test]
fn remote_lifecycle_session_restore_of_a_remote_window_opens_nothing_and_lists_the_row() {
    let state = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    // The same path string exists on this disk: it must not be opened.
    let decoy = local.path().canonicalize().unwrap();
    fs::write(decoy.join("a.txt"), "local\n").unwrap();
    let text = format!(
        "roots = [{p:?}]\n[[tabs]]\npath = {f:?}\n[remote]\nhost = \"bob@h\"\nfolders = [{p:?}]\n",
        p = decoy.to_str().unwrap(),
        f = decoy.join("a.txt").to_str().unwrap()
    );
    let file = state.path().join(crate::session::SESSION_FILE);
    fs::write(&file, text).unwrap();
    fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let started = crate::session::start(state.path());
    assert!(
        started.workspace.is_empty(),
        "no root from a remote session"
    );
    let (mut app, _) = test_app(state.path());
    app.workspace = started.workspace;
    app.remote_ui.load(state.path());
    crate::session::restore(&mut app, started.restore);
    assert!(!app.is_remote());
    assert!(
        app.remote_ui.connect.is_none(),
        "no automatic connection (D36 Q3)"
    );
    assert!(app.docs.is_empty(), "the decoy file is not opened");
    let first = app.remote_ui.recent.first().expect("a recent remote row");
    assert_eq!(first.host, TARGET);
    assert_eq!(first.folders, vec![decoy.clone()]);
    assert_eq!(fs::read_to_string(decoy.join("a.txt")).unwrap(), "local\n");
}

// -- rider R28e: server folders let go are closed on the helper --

#[test]
fn remote_lifecycle_server_folders_let_go_are_closed_on_the_helper() {
    let (mut app, fx) = window(&[]);
    fs::create_dir_all(fx.server.join("sub")).unwrap();
    fs::create_dir_all(
        fx.prefix
            .join(fx.local.parent().unwrap().strip_prefix("/").unwrap())
            .join("other"),
    )
    .unwrap();
    let helper_roots =
        |fx: &Fixture| -> Vec<PathBuf> { fx.fs.roots().into_iter().map(|r| r.path).collect() };
    let sub = fx.local.join("sub");
    // D31 cancelled: the folder the helper opened for the question is closed again.
    let _ = app.add_root_checked(&sub);
    settle(&mut app, "the D31 question", |a| a.dialog.is_some());
    assert!(helper_roots(&fx).contains(&sub), "opened for the question");
    choose(&mut app, "Cancel");
    settle(&mut app, "the close on the helper", |_| {
        !helper_roots(&fx).contains(&sub)
    });
    // Removed: closed.
    let other = fx.local.parent().unwrap().join("other");
    let _ = app.add_root_checked(&other);
    settle(&mut app, "the added folder", |a| {
        a.workspace.paths().contains(&other)
    });
    assert!(helper_roots(&fx).contains(&other));
    let id = (app.workspace.roots().iter())
        .find(|r| r.path == other)
        .unwrap()
        .id;
    app.remove_root(id).unwrap();
    settle(&mut app, "the removed folder closed", |_| {
        !helper_roots(&fx).contains(&other)
    });
    // D31 Replace: the replaced root is closed, the new one stays.
    let _ = app.add_root_checked(&sub);
    settle(&mut app, "the D31 question", |a| a.dialog.is_some());
    choose(&mut app, "Replace");
    settle(&mut app, "the replaced folder closed", |_| {
        let r = helper_roots(&fx);
        !r.contains(&fx.local) && r.contains(&sub)
    });
    assert_eq!(app.workspace.paths(), vec![sub.clone()]);
}

// -- snapshots: the close question and the fence question --

#[test]
fn remote_lifecycle_snapshots_of_the_leave_and_not_same_questions() {
    for name in ["leave", "not_same"] {
        let (mut app, fx) = window_as(Some("h"), 1000, &[("main.rs", "fn main() {}\n")]);
        open(&mut app, &fx.local.join("main.rs"));
        lifecycle::attach_with(&mut app, || None);
        if name == "leave" {
            append(&mut app, "// mine\n");
        }
        for lang in [Lang::En, Lang::Vi] {
            app.settings.language = lang;
            app.dialog = None;
            app.notices.clear();
            if name == "leave" {
                app.run_command("remote.disconnect", CmdArgs::None);
            } else {
                lifecycle::apply(
                    &mut app,
                    RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentFolder)),
                );
            }
            assert!(app.dialog.is_some(), "{}", notices(&app));
            for (w, h) in [(120, 40), (80, 24)] {
                let s = screen(&mut app, &fx, w, h);
                assert!(!s.contains(SERVER_HOST), "{s}");
                let l = if lang == Lang::En { "en" } else { "vi" };
                insta::assert_snapshot!(format!("remote_lifecycle_q_{name}_{l}_{w}x{h}"), s);
            }
        }
    }
}

// ---- R29b round 1: going local is a reset to a fresh empty local window -----------------------

#[test]
fn remote_lifecycle_not_same_over_a_server_picker_closes_it_and_nothing_local_follows() {
    let (mut app, fx) = window(&[]);
    lifecycle::attach_with(&mut app, || None);
    app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(
        app.folder_picker.is_some(),
        "the server folder picker is open"
    );
    lifecycle::apply(
        &mut app,
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentFolder)),
    );
    assert!(
        app.folder_picker.is_none(),
        "it listed a server that is not the same"
    );
    choose(&mut app, "Disconnect");
    assert!(!app.is_remote());
    assert!(app.folder_picker.is_none() && app.dialog.is_none() && app.palette.is_none());
    // A pick that would still come in (the same path exists on this disk as a decoy) does
    // nothing: there is no picker to answer.
    app.answer_folder_picker(crate::folder_picker::PickOutcome::Picked(fx.local.clone()));
    settle(&mut app, "nothing pending", |a| a.ws_job.is_none());
    assert!(app.workspace.is_empty(), "no local folder was opened");
    assert!(app.docs.is_empty());
}

#[test]
fn remote_lifecycle_going_local_is_refused_while_anything_is_open() {
    let (mut app, fx) = window(&[("a.txt", "a\n")]);
    open(&mut app, &fx.local.join("a.txt"));
    assert!(!app.become_local());
    assert!(app.is_remote(), "still fenced");
    let n = notices(&app);
    assert!(
        n.contains("still an SSH workspace: server folders, tabs still open"),
        "{n}"
    );
}

#[test]
fn remote_lifecycle_disconnect_resets_git_watcher_explorer_and_jobs_for_the_next_connect() {
    use crate::remote_connect_wiring_tests::{pick, picker_ready, run_until};
    let mut w = connected("sleep 30");
    crate::git::start(&mut w.app);
    assert_eq!(crate::git::server_binding(&w.app), Some(true));
    assert!(w.app.place_watcher.is_some());
    w.app.run_command("remote.disconnect", CmdArgs::None);
    assert!(!w.app.is_remote());
    assert_eq!(
        crate::git::server_binding(&w.app),
        None,
        "git is local again"
    );
    assert!(w.app.place_watcher.is_none(), "the server watch set went");
    assert_eq!(w.app.explorer.fs.0.kind(), vr_fs::PlaceKind::Local);
    assert!(w.app.explorer.fs.1.is_none());
    assert_eq!(crate::place_jobs::pending(&w.app), 0);
    assert!(w.app.remote_ui.connect.is_none() && w.app.remote_ui.leaving.is_none());

    // A local repo is read on this disk again.
    let repo = tempfile::tempdir().unwrap();
    let repo_path = repo.path().canonicalize().unwrap();
    let ok = std::process::Command::new("git")
        .args(["init", "-q", "-b", "trunk"])
        .current_dir(&repo_path)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "git init");
    w.app.add_root(&repo_path).unwrap();
    settle(&mut w.app, "the local branch", |a| {
        a.git.branch_of_root(&repo_path).as_deref() == Some("trunk")
    });
    let id = w.app.workspace.roots()[0].id;
    let _ = w.app.workspace.remove(id);
    w.app.roots_changed();

    // A second connect binds everything to the new link.
    crate::commands::remote::slash(&mut w.app, TARGET).unwrap();
    run_until(&mut w.app, "the picker", picker_ready);
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the second SSH place", |a| {
        !a.places.all().is_empty()
    });
    let id = live_place(&w.app);
    into_old_window(&mut w, id);
    assert_eq!(
        crate::git::server_binding(&w.app),
        Some(true),
        "git runs on the new link"
    );
    assert!(
        Arc::ptr_eq(&w.app.explorer.fs.0, &w.app.fs()),
        "the explorer lists through the new link"
    );
    assert!(w.app.place_watcher.is_some(), "a new server watch set");
    // A change on the server is announced in the second window (its watch set is live).
    let main = PathBuf::from("/home/bob/proj/main.rs");
    open(&mut w.app, &main);
    let srv = w
        .srv
        .path()
        .canonicalize()
        .unwrap()
        .join("home/bob/proj/main.rs");
    fs::write(&srv, "fn main() { changed() }\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !w
        .app
        .docs
        .iter()
        .any(|d| d.buffer.text() == "fn main() { changed() }\n")
    {
        assert!(
            Instant::now() < deadline,
            "no reload from the new watch set: {}",
            notices(&w.app)
        );
        // The event loop's two steps: the watch events, then the tick.
        w.app.drain_fs_events();
        w.app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    crate::remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

// ---- QC R29b: a remote tab's path is never resolved on this disk (SEC-R8, AC-R17) ------------

#[test]
fn remote_lifecycle_closing_a_remote_tab_never_resolves_its_server_path_locally() {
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
        !app.is_config_file(&p),
        "a server path is not resolved locally"
    );
    assert!(
        app.is_config_file(&settings),
        "the config file's own path still is one"
    );
    open(&mut app, &p);
    let before = app.settings.language;
    app.close_doc(0);
    assert!(app.docs.is_empty());
    // A server watch event on that path does not read the settings either.
    fs::write(&settings, "language = \"vi\"\n").unwrap();
    app.handle_fs_event(vr_core::FsEvent::Modified(p.clone()));
    assert_eq!(
        app.settings.language, before,
        "nothing was read through the link"
    );
    // A local window still resolves links to its configuration files (T24 unchanged).
    let dir = tempfile::tempdir().unwrap();
    let (mut local, _) = test_app(dir.path());
    local.config_dir = Some(cfg_dir.clone());
    let link = dir.path().canonicalize().unwrap().join("link.toml");
    std::os::unix::fs::symlink(&settings, &link).unwrap();
    assert!(local.is_config_file(&link));
}
