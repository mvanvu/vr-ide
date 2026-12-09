//! R28d: the connect wired into the window — `remote.connect` / `/remote`, the login tab, the
//! modal popup's input, the server's folder picker, the switch of the window, the recent remote
//! list, the settings read into the request, `[remote]` reload, the delete dialog's target and
//! the window closing mid-connect (AC-R1, AC-R2, AC-R5, AC-R20, SEC-R1, SEC-R8, SEC-R10).
//!
//! No test runs ssh or touches `~/.ssh`: the fake backend of `remote_connect_tests` returns
//! real `Remote`s from the in-process helper, whose server paths resolve beneath a temp folder;
//! the login tab runs `/bin/sh`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_remote::error::ConnectError;
use vr_remote::remote::{FailReason, LinkState};
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};

use crate::app::App;
use crate::commands::registry::CmdArgs;
use crate::commands::terminal::TermRole;
use crate::places::PlaceId;
use crate::remote;
use crate::remote::connect::Stage;
use crate::remote_connect_tests::{
    Fake, Script, app_with, key, notices, popup, stage_is, wait_for,
};
use crate::ssh::remote_recent;

/// A fake whose server keeps `/home/bob/proj` (with `main.rs`) and `/home/bob/other` beneath a
/// temp folder, and an app with its state folder loaded. The temp dirs live in the result.
pub(crate) struct World {
    pub(crate) fake: Arc<Fake>,
    pub(crate) app: App,
    _dir: tempfile::TempDir,
    pub(crate) srv: tempfile::TempDir,
}

pub(crate) fn world(alive: bool, scripts: Vec<Script>) -> World {
    let fake = Fake::new(alive, scripts);
    let srv = tempfile::tempdir().unwrap();
    let home = srv.path().join("home/bob");
    std::fs::create_dir_all(home.join("proj/src")).unwrap();
    std::fs::create_dir_all(home.join("other")).unwrap();
    std::fs::write(home.join("proj/main.rs"), "fn main() {}\n").unwrap();
    *fake.prefix.lock().unwrap() = Some(srv.path().canonicalize().unwrap());
    let (mut app, dir) = app_with(&fake);
    app.remote_ui.load(fake.state.path());
    World {
        fake,
        app,
        _dir: dir,
        srv,
    }
}

/// Runs the window's loop parts the connect uses (tick with the drain, the picker's reads)
/// until `done` holds, at most 10 s.
pub(crate) fn run_until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        if let Some((p, _)) = app.folder_picker.as_mut() {
            p.poll();
        }
        if done(app) {
            return;
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}; notices {:?}",
            notices(app)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn picker_ready(app: &App) -> bool {
    app.folder_picker
        .as_ref()
        .is_some_and(|(p, _)| matches!(p.listing(), crate::folder_picker::Listing::Ready { .. }))
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

/// The palette path: ctrl+f1, the host typed, Enter.
fn connect_from_palette(app: &mut App, target: &str) {
    app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::CONTROL));
    assert_eq!(
        app.palette.as_ref().map(|p| p.input.text().to_string()),
        Some("/remote ".to_string()),
        "ctrl+f1 opens the host list"
    );
    for c in target.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.palette.is_none(), "{:?}", notices(app));
}

// ---- the whole flow (AC-R1, AC-R5, AC-R20) --------------------------------------------------

/// S10a (AC-S1, spec Track S 2): the connect adds an `SSH: bob@h` section with the picked server
/// folder and opens its `SSH: bob@h` server tab, active; the window stays local and its own
/// folder, open file and recent lists are untouched; the place owns the link, its supervisor
/// and the hidden login tab.
#[test]
fn connect_adds_section_and_ssh_tab_keeps_local() {
    let mut w = world(true, vec![Script::Ok]);
    let local_root = w._dir.path().canonicalize().unwrap();
    let local_file = local_root.join("a.txt");
    std::fs::write(&local_file, "x\n").unwrap();
    w.app
        .open_workspace(crate::workspace::Workspace::single(local_root.clone()));
    w.app.open_path(&local_file).unwrap();
    let local_recent = w.app.recent_workspaces.clone();
    connect_from_palette(&mut w.app, "bob@h");
    assert_eq!(
        w.app.remote_ui.connect.as_ref().map(|c| c.target.as_str()),
        Some("bob@h")
    );
    // The settings went into the request (SEC-R1 setting, AC-R21 download switch).
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    assert_eq!(
        w.fake.connects.lock().unwrap().as_slice(),
        &[(false, "~/.vr-ide-server".to_string())]
    );
    let (picker, _) = w.app.folder_picker.as_ref().unwrap();
    assert_eq!(picker.title(), "Open Folder on bob@h");
    assert_eq!(picker.dir(), Path::new("/home/bob"), "server home first");
    run_until(&mut w.app, "the server listing", picker_ready);
    let names: Vec<String> = match w.app.folder_picker.as_ref().unwrap().0.listing() {
        crate::folder_picker::Listing::Ready { entries, .. } => {
            entries.iter().map(|e| e.label.clone()).collect()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        names,
        ["other", "proj"],
        "the server's folders, not the local disk"
    );
    insta::assert_snapshot!(
        "remote_connect_wiring_server_picker_70x16",
        picker_screen(&mut w.app, 70, 16)
    );
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(!remote::busy(&w.app), "the handover is over");
    // The window stays local: its folder and its open file are untouched.
    assert_eq!(w.app.places.all().len(), 1, "one SSH section");
    assert_eq!(w.app.workspace.paths(), vec![local_root.clone()]);
    assert_eq!(w.app.docs.len(), 1, "the local file stays open");
    assert!(w.app.views[0].place.is_local());
    // One SSH place on the validated target with the picked server folder.
    let [ssh] = w.app.places.all() else {
        panic!("one SSH place: {}", w.app.places.all().len());
    };
    let id = ssh.id();
    assert_eq!(ssh.target, "bob@h");
    assert_eq!(ssh.ws.place(), id);
    assert_eq!(ssh.ws.paths(), vec![PathBuf::from("/home/bob/proj")]);
    let live = ssh.live().expect("live");
    assert!(live.link.is_some(), "the place owns the link");
    assert!(live.life.is_some(), "and its reconnect supervisor's events");
    // (A master that answered at once needed no login tab; the hidden-login case is
    // `remote_connect_wiring_the_login_tab_is_visible_then_kept_out_of_view`.)
    assert!(!w.app.remote_ui.login_hidden(), "the window keeps no login");
    // Its file system is the server's: the folder exists there, not on this disk.
    let at = vr_core::place::At::new(id, PathBuf::from("/home/bob/proj/src"));
    assert!(w.app.places.fs(id).unwrap().is_dir(&at));
    assert!(!Path::new("/home/bob/proj/src").exists());
    // The explorer has its `SSH: bob@h` section.
    let sections: Vec<(PlaceId, String)> = (w.app.explorer.sections.iter())
        .map(|s| (s.place, s.title.clone()))
        .collect();
    assert_eq!(sections, vec![(id, "SSH: bob@h".to_string())]);
    // Its server tab is the active one, on the place, with the fixed label.
    let tab = w.app.terminal.active_tab().expect("the SSH tab");
    assert_eq!(tab.role(), TermRole::SshMain(id));
    assert_eq!(tab.place(), id);
    assert_eq!(tab.title(), "SSH: bob@h");
    assert_eq!(tab.cwd.as_deref(), Some(Path::new("/home/bob/proj")));
    assert_eq!(w.app.active_place(), id, "the SSH place is active");
    // Recent remote list recorded (0600 file), local recents untouched (AC-R20).
    assert_eq!(
        w.app.remote_ui.recent,
        vec![remote_recent::Entry::new("bob@h", vec![PathBuf::from("/home/bob/proj")]).unwrap()]
    );
    let file = w.fake.state.path().join(remote_recent::FILE);
    assert_eq!(
        remote_recent::load(&file),
        w.app.remote_ui.recent,
        "written to disk"
    );
    assert_eq!(w.app.recent_workspaces, local_recent);
    assert_eq!(
        w.fake.closes.load(Ordering::Relaxed),
        0,
        "the place owns the link"
    );
    // The window's close ends the place's master (SEC-R24) and reaps its login tab.
    remote::shutdown(&mut w.app);
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 1);
    let ssh = w.app.places.ssh(id).unwrap();
    assert!(ssh.live().unwrap().link.is_none());
    assert!(ssh.live().unwrap().life.is_none(), "the supervisor stopped");
    drop(w.srv);
}

/// S10a (SEC-S7): a second connect to a target that already has a live place is refused by
/// code before anything runs, with one notice naming the place; the window and the place are
/// unchanged.
#[test]
fn same_target_twice_refused() {
    let mut w = world(true, vec![Script::Ok, Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    w.app.notices.clear();
    let connects = w.fake.connects.lock().unwrap().len();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    assert!(w.app.remote_ui.connect.is_none(), "nothing started");
    assert_eq!(w.fake.connects.lock().unwrap().len(), connects);
    assert_eq!(
        notices(&w.app),
        vec!["already connected to bob@h".to_string()]
    );
    assert_eq!(w.app.places.all().len(), 1);
    // Another target is a second place of the same window.
    crate::commands::remote::slash(&mut w.app, "alice@h").unwrap();
    assert!(w.app.remote_ui.connect.is_some(), "another host connects");
    remote::shutdown(&mut w.app);
}

/// Every wait passes at once (the supervisor runs its whole retry ladder).
struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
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

/// The place of the first connect to `bob@h`, live, with its link's state.
fn connected_place(w: &mut World) -> PlaceId {
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    w.app.places.all()[0].id()
}

fn link_state(app: &App, id: PlaceId) -> Option<LinkState> {
    app.places
        .ssh(id)
        .and_then(|s| s.live())
        .map(|l| l.remote.state())
}

/// A second connect to the target of a dropped place starts: the place's link `drop`s into a
/// state it cannot serve from by itself, and `/remote bob@h` is not refused (review S10a: a
/// dropped place never blocks its target). The place's events are drained meanwhile.
fn second_connect_after(drop: impl FnOnce(&mut World, PlaceId), want: LinkState) {
    let mut w = world(true, vec![Script::Ok, Script::Ok]);
    let id = connected_place(&mut w);
    drop(&mut w, id);
    run_until(&mut w.app, "the dropped link", |a| {
        link_state(a, id).as_ref() == Some(&want)
    });
    // The state is set before its event is sent: one more tick takes it too.
    std::thread::sleep(Duration::from_millis(30));
    w.app.tick(Instant::now());
    let queued = w
        .app
        .places
        .ssh(id)
        .and_then(|s| s.live())
        .and_then(|l| l.life.as_ref())
        .map(|l| l.queued());
    assert_eq!(
        queued,
        Some(0),
        "the place's events are drained by the tick"
    );
    w.app.notices.clear();
    let connects = w.fake.connects.lock().unwrap().len();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    assert!(
        w.app.remote_ui.connect.is_some(),
        "the second connect starts; notices {:?}",
        notices(&w.app)
    );
    run_until(&mut w.app, "the second connect", |a| {
        a.places.all().len() == 2 || a.folder_picker.is_some()
    });
    assert!(w.fake.connects.lock().unwrap().len() > connects);
    remote::shutdown(&mut w.app);
}

#[test]
fn a_closed_place_does_not_block_a_second_connect() {
    second_connect_after(
        |w, id| {
            let remote = w.app.places.ssh(id).unwrap().live().unwrap().remote.clone();
            remote.shutdown(false);
        },
        LinkState::Closed,
    );
}

#[test]
fn a_failed_place_does_not_block_a_second_connect() {
    second_connect_after(
        |w, id| {
            let live = match &mut w.app.places.ssh_mut(id).unwrap().state {
                crate::places::SshState::Live(l) => l,
                _ => unreachable!("connected"),
            };
            let fs = live.server.clone().unwrap();
            let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
            live.life = Some(remote::lifecycle::life_with(&live.remote, Some(sup)));
            for h in w.fake.handles.lock().unwrap().iter() {
                h.kill();
            }
        },
        LinkState::Failed(FailReason::GaveUp),
    );
}

/// The "Open this folder" of the picker on `path` (the key path is covered by the picker's own
/// tests; this is the same outcome the key gives).
pub(crate) fn pick(app: &mut App, path: &str) {
    app.answer_folder_picker(crate::folder_picker::PickOutcome::Picked(PathBuf::from(
        path,
    )));
}

fn picker_screen(app: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    let theme = crate::theme::Theme::dark();
    let lang = app.lang();
    let (p, _) = app.folder_picker.as_mut().unwrap();
    term.draw(|f| crate::ui::folder_picker::render(f, f.area(), p, &theme, lang))
        .unwrap();
    let buf = term.backend().buffer();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn remote_connect_wiring_a_recent_row_opens_its_folders_without_the_picker() {
    let mut w = world(true, vec![Script::Ok]);
    let file = w.fake.state.path().join(remote_recent::FILE);
    let e = remote_recent::Entry::new(
        "bob@h",
        vec![
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other"),
        ],
    )
    .unwrap();
    remote_recent::record(&file, &e).unwrap();
    w.app.remote_ui.load(w.fake.state.path());
    // The list shows the recent row first; `#1` is its value.
    let own_roots = w.app.workspace.paths();
    let rows = crate::commands::remote::rows(&w.app, "", &["box1".to_string()]);
    assert_eq!(rows[0].0, "#1");
    assert!(
        rows[0]
            .1
            .starts_with("bob@h  /home/bob/proj, /home/bob/other"),
        "{rows:?}"
    );
    assert_eq!(rows[1].0, "box1");
    crate::commands::remote::slash(&mut w.app, "#1").unwrap();
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(w.app.folder_picker.is_none(), "no picker for a recent row");
    assert_eq!(
        w.app.places.all()[0].ws.paths(),
        vec![
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert_eq!(
        w.app.workspace.paths(),
        own_roots,
        "the window's own folders stay"
    );
    remote::shutdown(&mut w.app);
}

// ---- endings that leave the window unchanged (AC-R2, SEC-R24) -------------------------------

#[test]
fn remote_connect_wiring_esc_in_the_server_picker_closes_the_master() {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    w.app.handle_key(key(KeyCode::Esc));
    assert!(w.app.folder_picker.is_none());
    assert!(w.app.remote_ui.handover.is_none());
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
    assert!(w.app.places.all().is_empty(), "no SSH place");
    assert_eq!(
        notices(&w.app),
        vec!["SSH bob@h: connecting cancelled; the window is unchanged".to_string()]
    );
}

#[test]
fn remote_connect_wiring_an_unsaved_local_file_asks_nothing_and_stays() {
    let mut w = world(true, vec![Script::Ok]);
    let local = w._dir.path().join("a.txt");
    std::fs::write(&local, "x\n").unwrap();
    w.app.open_path(&local).unwrap();
    w.app.handle_key(ctrl('i'));
    w.app.handle_paste("edit ");
    assert!(w.app.active_doc().unwrap().is_modified());
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    // S10a: the window stays local, so no switch question is asked.
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(w.app.dialog.is_none(), "no unsaved question");
    assert!(w.app.docs[0].is_modified(), "the edit is kept");
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 0);
    remote::shutdown(&mut w.app);
}

#[test]
fn remote_connect_wiring_the_login_tab_is_visible_then_kept_out_of_view() {
    let mut w = world(false, vec![Script::Ok]);
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec![OsString::from("-c"), OsString::from("sleep 30")],
    ));
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the login tab", |a| {
        stage_is(a, |s| matches!(s, Stage::Login)) && !a.terminal.tabs.is_empty()
    });
    let tab = &w.app.terminal.tabs[w.app.terminal.active];
    assert_eq!(tab.title(), "SSH login: bob@h");
    assert!(w.app.terminal.visible, "the tab is shown with the keys");
    assert_eq!(w.app.focus, crate::app::Focus::Terminal);
    // Keys go to the tab, not to a popup.
    assert!(!remote::modal(&w.app));
    w.fake.alive.store(true, Ordering::Relaxed);
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    assert!(
        w.app.terminal.tabs.is_empty(),
        "the login left the panel (it keeps the master alive)"
    );
    // The place keeps the hidden login; its SSH tab is the panel's only tab.
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 0);
    assert!(w.app.places.all()[0].login_tab.is_some());
    assert_eq!(w.app.terminal.tabs.len(), 1);
    // Closing the window: the login goes back to the panel to be reaped.
    remote::shutdown(&mut w.app);
    assert_eq!(w.app.terminal.tabs.len(), 2);
    crate::commands::terminal::shutdown(&mut w.app);
}

#[test]
fn remote_connect_wiring_a_login_that_ends_leaves_the_window_unchanged() {
    let mut w = world(false, vec![]);
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec![OsString::from("-c"), OsString::from("exit 3")],
    ));
    let roots = w.app.workspace.paths();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the connect to end", |a| {
        a.remote_ui.connect.is_none()
    });
    assert!(w.app.terminal.tabs.is_empty(), "the login tab closed");
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
    assert_eq!(
        notices(&w.app),
        vec!["SSH bob@h: login cancelled or failed; the window is unchanged".to_string()]
    );
    assert_eq!(w.app.workspace.paths(), roots);
    assert!(w.app.places.all().is_empty(), "no SSH place");
}

#[test]
fn remote_connect_wiring_closing_the_window_mid_login_closes_tab_and_master() {
    let mut w = world(false, vec![]);
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec![OsString::from("-c"), OsString::from("sleep 30")],
    ));
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the login tab", |a| !a.terminal.tabs.is_empty());
    remote::shutdown(&mut w.app);
    assert!(w.app.remote_ui.connect.is_none());
    // The master is closed before shutdown returns (the control folder goes with it), and the
    // login stays in the panel for the terminal shutdown to hang up and reap.
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 1);
    assert_eq!(w.app.terminal.tabs.len(), 1);
    crate::commands::terminal::shutdown(&mut w.app);
    assert!(w.app.terminal.tabs.is_empty());
}

// ---- input while the popup shows (EASE) -----------------------------------------------------

#[test]
fn remote_connect_wiring_the_popup_takes_keys_mouse_and_paste() {
    let mut w = world(true, vec![Script::UntilCancelled]);
    let local = w._dir.path().join("a.txt");
    std::fs::write(&local, "x\n").unwrap();
    w.app.open_path(&local).unwrap();
    w.app.handle_key(ctrl('i'));
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the install", |a| {
        stage_is(a, |s| matches!(s, Stage::Progress(_)))
    });
    w.app.handle_key(key(KeyCode::Char('z')));
    w.app.handle_paste("pasted");
    w.app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        w.app.active_doc().unwrap().buffer.text(),
        "x\n",
        "nothing behind it acted"
    );
    w.app.handle_key(key(KeyCode::Esc));
    assert!(stage_is(&w.app, |s| matches!(s, Stage::Cancelling(_))));
    run_until(&mut w.app, "the connect to end", |a| {
        a.remote_ui.connect.is_none()
    });
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
}

// ---- remote window, settings, delete dialog (SEC-R1, SEC-R8, R22 rider) ---------------------

#[test]
fn remote_connect_wiring_a_window_with_a_place_connects_another_host_and_names_the_target() {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    // The server calls itself something else: the section names the validated target.
    let ssh = &w.app.places.all()[0];
    assert_ne!(ssh.live().unwrap().remote.info().host, "bob@h");
    assert_eq!(w.app.explorer.sections[0].title, "SSH: bob@h");
    w.app.notices.clear();
    // S10a: one window holds several SSH places, so the host list opens.
    w.app.run_command("remote.connect", CmdArgs::None);
    assert_eq!(
        w.app.palette.as_ref().map(|p| p.input.text().to_string()),
        Some("/remote ".to_string())
    );
    assert!(notices(&w.app).is_empty());
    remote::shutdown(&mut w.app);
}

#[test]
fn remote_connect_wiring_a_bad_install_dir_setting_starts_nothing() {
    let mut w = world(true, vec![]);
    w.app.settings.remote.install_dir = "/tmp/x".into();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), 0);
    assert!(notices(&w.app)[0].starts_with("SSH: remote.install_dir is not allowed"));
    assert!(!notices(&w.app)[0].contains("/tmp/x"));
}

#[test]
fn remote_connect_wiring_helper_download_off_reaches_the_request() {
    let mut w = world(true, vec![]);
    w.app.settings.remote.helper_download = false;
    w.app.settings.remote.install_dir = "~/tools/vr".into();
    let req = remote::request_for(&w.app, "bob@h", Vec::new());
    assert!(!req.helper.download);
    assert_eq!(req.install_dir, "~/tools/vr");
    assert_eq!(req.state_dir, w.fake.state.path());
}

#[test]
fn remote_connect_wiring_a_bad_typed_target_keeps_the_window_open_with_the_message() {
    let mut w = world(true, vec![]);
    w.app.run_command("remote.connect", CmdArgs::None);
    for c in "-oProxyCommand=x".chars() {
        w.app.handle_key(key(KeyCode::Char(c)));
    }
    w.app.handle_key(key(KeyCode::Enter));
    let p = w.app.palette.as_ref().expect("the window stays open");
    assert_eq!(p.error.as_deref(), Some("SSH: not a valid target"));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), 0);
}

#[test]
fn remote_connect_wiring_a_failure_reads_in_the_language_in_use() {
    let mut w = world(
        true,
        vec![Script::Err(ConnectError::Unsupported {
            os: "FreeBSD".into(),
            arch: "amd64".into(),
        })],
    );
    w.app.settings.language = vr_config::UiLanguage::Vi;
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the failure", |a| {
        stage_is(a, |s| matches!(s, Stage::Failed { .. }))
    });
    let shown = popup(&w.app, 70, 9);
    assert!(shown.contains("máy chủ chạy FreeBSD trên amd64"), "{shown}");
    w.app.handle_key(key(KeyCode::Esc));
}

/// Every ConnectError has its own catalog text in both languages (D102).
#[test]
fn remote_connect_wiring_every_connect_error_has_a_catalog_text() {
    use crate::i18n::Lang;
    use crate::remote::connect::error_text;
    use vr_remote::error::Step;
    let all = [
        ConnectError::NoHelperBuild,
        ConnectError::HelperFileMismatch,
        ConnectError::PackageHelperMismatch,
        ConnectError::ExeReplaced,
        ConnectError::HelperFileChanged {
            path: PathBuf::from("/x/vr-server"),
        },
        ConnectError::DownloadOff,
        ConnectError::DownloadFailed { why: "w".into() },
        ConnectError::DownloadMismatch,
        ConnectError::NoCurl,
        ConnectError::StartGarbage {
            details: String::new(),
        },
        ConnectError::Proto { server: 9 },
        ConnectError::Timeout(Step::Probing),
        ConnectError::Ssh {
            code: Some(255),
            tail: String::new(),
        },
        ConnectError::Ssh {
            code: None,
            tail: String::new(),
        },
        ConnectError::Cancelled,
        ConnectError::BadInstallDir,
        ConnectError::NoSsh,
        ConnectError::LocalDir {
            dir: PathBuf::from("/s/cm"),
            why: "is a link",
        },
        ConnectError::Unsupported {
            os: "o".into(),
            arch: "a".into(),
        },
        ConnectError::NoExec { dir: "~/d".into() },
        ConnectError::BadDir {
            dir: "~/d".into(),
            why: "link",
        },
        ConnectError::NoParent { dir: "~/d".into() },
        ConnectError::InstallIdRefused { dir: "~/d".into() },
        ConnectError::NotWritable { dir: "~/d".into() },
        ConnectError::NoSpace { dir: "~/d".into() },
        ConnectError::NoHasher,
        ConnectError::HashMismatch,
        ConnectError::AuthNeeded,
        ConnectError::MasterGone,
        ConnectError::RootRefused,
        ConnectError::Elevated,
    ];
    for e in &all {
        let en = error_text(Lang::En, e);
        let vi = error_text(Lang::Vi, e);
        assert!(!en.is_empty() && !en.contains('{'), "{e:?}: {en}");
        assert!(!vi.contains('{'), "{e:?}: {vi}");
        assert_ne!(en, vi, "{e:?} has a Vietnamese text");
    }
}

/// A window left open across an upgrade is told to restart, not to reinstall (PK4); a broken
/// install keeps reinstall advice that names how vr-ide was installed.
#[test]
fn remote_connect_wiring_helper_mismatch_texts_say_restart_or_how_to_reinstall() {
    use crate::i18n::Lang;
    use crate::remote::connect::error_text;
    let restart_en = error_text(Lang::En, &ConnectError::ExeReplaced);
    assert!(restart_en.contains("restart vr-ide"), "{restart_en}");
    assert!(restart_en.contains("/reload"), "{restart_en}");
    assert!(!restart_en.contains("install"), "{restart_en}");
    let restart_vi = error_text(Lang::Vi, &ConnectError::ExeReplaced);
    assert!(restart_vi.contains("khởi động lại vr-ide"), "{restart_vi}");
    assert!(!restart_vi.contains("install"), "{restart_vi}");
    for lang in [Lang::En, Lang::Vi] {
        let package = error_text(lang, &ConnectError::PackageHelperMismatch);
        assert!(
            package.contains("sudo apt install --reinstall vr-ide"),
            "{package}"
        );
        assert!(!package.contains("scripts/install.sh"), "{package}");
        let script = error_text(lang, &ConnectError::HelperFileMismatch);
        assert!(script.contains("scripts/install.sh"), "{script}");
    }
}

#[test]
fn remote_connect_wiring_saving_a_valid_remote_table_applies_it() {
    let (d, _p, mut app, _) = crate::app_tests::app_with_file("one\n");
    let cfg = d.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    let file = cfg.join("settings.toml");
    std::fs::write(&file, "").unwrap();
    app.config_dir = Some(cfg.clone());
    app.open_path(&file).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    crate::app_tests::press(&mut app, "ctrl+a");
    app.handle_paste("[remote]\ninstall_dir = \"~/tools/vr\"\nhelper_download = false\n");
    crate::app_tests::press(&mut app, "ctrl+s");
    assert_eq!(
        app.settings.remote.install_dir,
        "~/tools/vr",
        "{:?}",
        notices(&app)
    );
    assert!(!app.settings.remote.helper_download);
    assert!(
        notices(&app).iter().any(|n| n.contains("remote")),
        "{:?}",
        notices(&app)
    );
    // A bad value keeps the old table and says why (vr-config's per-key check).
    crate::app_tests::press(&mut app, "ctrl+a");
    app.handle_paste("[remote]\ninstall_dir = \"/tmp/x\"\n");
    crate::app_tests::press(&mut app, "ctrl+s");
    assert_eq!(app.settings.remote.install_dir, "~/tools/vr");
}

// ---- review round 1 -------------------------------------------------------------------------

/// The login tab runs in vr-ide's state folder for this connect only: no session save keeps it
/// (it would come back as a local shell there).
#[test]
fn remote_connect_wiring_the_login_tab_is_not_saved_in_the_session() {
    let mut w = world(false, vec![]);
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec![OsString::from("-c"), OsString::from("sleep 30")],
    ));
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the login tab", |a| !a.terminal.tabs.is_empty());
    let s = crate::session::snapshot(&w.app);
    assert!(
        s.terminal.folders.is_empty(),
        "login tab saved: {:?}",
        s.terminal.folders
    );
    remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

/// S10a: a running local terminal stays through the connect (no sessions question); the
/// window's folders are unchanged and the SSH tab is added beside the local one.
#[test]
fn remote_connect_wiring_a_local_terminal_stays_through_the_connect() {
    let mut w = world(true, vec![Script::Ok]);
    w.app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut w.app);
    assert_eq!(w.app.terminal.tabs.len(), 1);
    let roots = w.app.workspace.paths();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(w.app.dialog.is_none(), "no sessions question");
    assert_eq!(w.app.workspace.paths(), roots, "no server path taken");
    let places: Vec<PlaceId> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    let id = w.app.places.all()[0].id();
    assert_eq!(places, vec![PlaceId::LOCAL, id]);
    assert!(w.app.terminal.tabs[0].running(), "the local shell runs on");
    remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

// ---- the new place in view (BUG-SSHSEC: AC-1, AC-4) -----------------------------------------

/// The text of the explorer column of the whole window drawn at `w`×`h` (the component the
/// screen renders, not the explorer's rows): empty when the explorer is not shown.
fn explorer_column(app: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| crate::ui::render(f, app)).unwrap();
    let area = app.layout.explorer;
    let buf = term.backend().buffer();
    (area.y..area.y + area.height)
        .map(|y| {
            (area.x..area.x + area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

/// The palette path of the report: `user@host` typed in the host list, the server folder typed
/// in the picker and opened with ctrl+o.
fn connect_and_pick(app: &mut App, target: &str, folder: &str) {
    connect_from_palette(app, target);
    run_until(app, "the picker", picker_ready);
    for c in folder.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    app.handle_key(ctrl('o'));
    run_until(app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(
        !remote::busy(app),
        "the handover is over: {:?}",
        notices(app)
    );
}

/// BUG-SSHSEC (AC-1, AC-4): a window whose own tree is taller than the explorer connects to
/// `user@host`; the new `SSH: user@host` section with the picked folder is in view right after
/// the connect (not below the local rows), and SSH: Forget Target… reaches it from there.
#[test]
fn remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree() {
    let mut w = world(true, vec![Script::Ok]);
    let local_root = w._dir.path().canonicalize().unwrap();
    for i in 0..60 {
        std::fs::write(local_root.join(format!("file{i:02}.txt")), "x\n").unwrap();
    }
    assert!(w.app.run_command("explorer.focus", CmdArgs::None));
    assert!(w.app.explorer.visible);
    let before = explorer_column(&mut w.app, 100, 30);
    assert!(before.contains("file00.txt"), "{before}");
    connect_and_pick(&mut w.app, "bob@h", "/home/bob/proj");
    let id = w.app.places.all()[0].id();
    let shown = explorer_column(&mut w.app, 100, 30);
    assert!(
        shown.contains("SSH: bob@h"),
        "the section header shows:\n{shown}"
    );
    assert!(shown.contains("proj"), "with the picked folder:\n{shown}");
    assert_eq!(
        w.app.terminal.active_tab().map(|t| t.role()),
        Some(TermRole::SshMain(id)),
        "the place's SSH tab keeps the keys"
    );
    // From the section shown, Forget asks about this place.
    w.app.focus = crate::app::Focus::Explorer;
    assert_eq!(
        w.app.explorer.cursor_place(),
        id,
        "the cursor is on the section"
    );
    assert!(w.app.run_command("remote.forget", CmdArgs::None));
    assert!(
        w.app.dialog.is_some(),
        "the forget question: {:?}",
        notices(&w.app)
    );
    remote::shutdown(&mut w.app);
}

/// BUG-SSHSEC (AC-1): a window without a folder (the welcome screen, explorer hidden) connects
/// to `user@host`; the explorer comes up with the new `SSH: user@host` section and its folder.
#[test]
fn remote_connect_wiring_a_window_without_a_folder_shows_the_new_section() {
    let mut w = world(true, vec![Script::Ok]);
    let mut app = crate::app_tests::empty_app();
    app.remote_ui.backend = w.fake.clone();
    app.remote_ui.load(w.fake.state.path());
    w.app = app;
    assert!(!w.app.explorer.visible);
    assert_eq!(
        explorer_column(&mut w.app, 100, 30),
        "",
        "no explorer before"
    );
    connect_and_pick(&mut w.app, "dev@192.0.2.10", "/home/bob/proj");
    let shown = explorer_column(&mut w.app, 100, 30);
    assert!(
        shown.contains("SSH: dev@192.0.2.10"),
        "the section header shows:\n{shown}"
    );
    assert!(shown.contains("proj"), "with the picked folder:\n{shown}");
    assert_eq!(w.app.places.all()[0].target, "dev@192.0.2.10");
    remote::shutdown(&mut w.app);
}

/// BUG-SSHSEC (AC-2): a connect whose opening brought no folder for a new place ends with one
/// notice naming the target, its master closed, and adds nothing.
#[test]
fn remote_connect_wiring_a_connect_that_opened_no_folder_says_so() {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    w.app.folder_picker = None;
    w.app.notices.clear();
    remote::open_no_folder(&mut w.app);
    run_until(&mut w.app, "the end of the handover", |a| {
        a.remote_ui.handover.is_none()
    });
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
    assert!(w.app.places.all().is_empty(), "no SSH place");
    assert!(w.app.explorer.sections.is_empty());
    assert_eq!(
        notices(&w.app),
        vec![
            "SSH bob@h: the folder could not be opened (no folder was opened); the window is \
             unchanged"
                .to_string()
        ]
    );
}
