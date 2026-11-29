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

use crate::app::App;
use crate::commands::registry::CmdArgs;
use crate::remote::connect::Stage;
use crate::remote::{self, Phase};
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

#[test]
fn remote_connect_wiring_palette_picker_and_switch_make_the_window_remote() {
    let mut w = world(true, vec![Script::Ok]);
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
    run_until(&mut w.app, "the remote window", |a| a.is_remote());
    assert_eq!(w.app.remote_target(), Some("bob@h"));
    assert_eq!(
        w.app.workspace.paths(),
        vec![PathBuf::from("/home/bob/proj")]
    );
    assert!(!remote::busy(&w.app), "the handover is over");
    // The window's file system is the server's: its folder exists there, not on this disk.
    assert!(w.app.fs().is_dir(Path::new("/home/bob/proj/src")));
    assert!(!Path::new("/home/bob/proj/src").exists());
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
        "the window owns the link"
    );
    assert!(w.app.remote_ui.link.is_some());
    drop(w.srv);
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
    run_until(&mut w.app, "the remote window", |a| a.is_remote());
    assert!(w.app.folder_picker.is_none(), "no picker for a recent row");
    assert_eq!(
        w.app.workspace.paths(),
        vec![
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert_eq!(
        crate::commands::remote::slash(&mut w.app, "#9").unwrap_err(),
        "SSH: this window is already connected to bob@h; open a new vr-ide window for another host"
    );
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
    assert!(!w.app.is_remote());
    assert_eq!(
        notices(&w.app),
        vec!["SSH bob@h: connecting cancelled; the window is unchanged".to_string()]
    );
}

#[test]
fn remote_connect_wiring_cancel_on_the_unsaved_question_keeps_the_local_window() {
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
    run_until(&mut w.app, "the unsaved question", |a| a.dialog.is_some());
    assert!(matches!(
        w.app.remote_ui.handover.as_ref().map(|h| &h.phase),
        Some(Phase::Switching(_))
    ));
    w.app.handle_key(key(KeyCode::Esc));
    run_until(&mut w.app, "the handover to end", |a| {
        a.remote_ui.handover.is_none()
    });
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
    assert!(!w.app.is_remote());
    assert!(
        w.app.active_doc().unwrap().is_modified(),
        "the edit is kept"
    );
    assert!(w.app.remote_ui.recent.is_empty(), "nothing recorded");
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
    // The switch closes every terminal, but not the hidden login.
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the remote window", |a| a.is_remote());
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 0);
    // Closing the window: the login goes back to the panel to be reaped.
    remote::shutdown(&mut w.app);
    assert_eq!(w.app.terminal.tabs.len(), 1);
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
    assert!(!w.app.is_remote());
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
fn remote_connect_wiring_a_remote_window_refuses_another_connect_and_names_the_target() {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the remote window", |a| a.is_remote());
    // The server calls itself something else: the dialog names the validated target.
    assert_ne!(w.app.remote().unwrap().info().host, "bob@h");
    assert_eq!(
        crate::commands::explorer::host(&w.app).as_deref(),
        Some("bob@h")
    );
    w.app.notices.clear();
    w.app.run_command("remote.connect", CmdArgs::None);
    assert!(w.app.palette.is_none());
    assert_eq!(
        notices(&w.app),
        vec![
            "SSH: this window is already connected to bob@h; open a new vr-ide window for another host"
                .to_string()
        ]
    );
    assert_eq!(w.fake.plans.load(Ordering::Relaxed), 1);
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

/// A window that cannot turn remote at the switch keeps its own folders and says why.
#[test]
fn remote_connect_wiring_a_refused_place_keeps_the_local_folders() {
    let mut w = world(true, vec![Script::Ok]);
    w.app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut w.app);
    assert_eq!(w.app.terminal.tabs.len(), 1);
    let roots = w.app.workspace.paths();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the sessions question", |a| a.dialog.is_some());
    // Something else turned the window remote meanwhile: become_remote now refuses.
    let other = w.fake.remote(1000);
    let fs = vr_remote::fs::RemoteFs::new(other.clone());
    w.app
        .become_remote(crate::place::RemotePlace::new(other, Arc::new(fs)))
        .unwrap();
    w.app.notices.clear();
    // Continue (Cancel is the default).
    w.app.handle_key(key(KeyCode::Left));
    w.app.handle_key(key(KeyCode::Enter));
    assert!(w.app.dialog.is_none());
    assert_eq!(w.app.workspace.paths(), roots, "no server path taken");
    assert!(w.app.remote_ui.handover.is_none());
    assert!(
        notices(&w.app).iter().any(|n| n
            == "SSH bob@h: the folder could not be opened (this window could not become an SSH workspace); the window is unchanged"),
        "{:?}",
        notices(&w.app)
    );
    wait_for(|| w.fake.closes.load(Ordering::Relaxed) == 1);
}
