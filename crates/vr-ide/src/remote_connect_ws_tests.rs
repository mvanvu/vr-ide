//! R28e: Add Folder and Open in a remote window (AC-R5, D31, SEC-R8). `workspace.add_folder`,
//! `workspace.open`, `/ws add` and `/ws open` take server folders: the picker lists the server
//! through its helper, typed paths are server paths, the helper opens them, and a folder nested
//! in (or holding) a root asks the D31 question. A local window keeps its own path.
//!
//! No test runs ssh: the fake backend of `remote_connect_tests` serves the in-process helper,
//! whose server paths (`/home/bob/...`) lie beneath a temp folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::app::App;
use crate::commands::registry::CmdArgs;
use crate::folder_picker::{Listing, PickFor, PickOutcome};
use crate::remote_connect_tests::{Script, key, notices};
use crate::remote_connect_wiring_tests::{World, pick, picker_ready, run_until, world};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};

/// The old remote window on `bob@h`, with `/home/bob/proj` as its folder. Since S10a a connect
/// adds an SSH place and the window stays local; these cases cover the old window's Add Folder
/// and Open, still in the tree until S10a2 routes them per place, so the window is turned
/// remote over the connection the connect made.
fn remote_world() -> World {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    let live = w.app.places.all()[0].live().expect("a live place");
    let (remote, server) = (live.remote.clone(), live.server.clone().expect("typed fs"));
    let place = crate::place::RemotePlace::new(remote, std::sync::Arc::new(server.clone()))
        .with_server(server)
        .with_target("bob@h");
    w.app.become_remote(place).expect("the old remote window");
    // The place's SSH tab would make the switch below ask about running terminals.
    while !w.app.terminal.tabs.is_empty() {
        crate::commands::terminal::close_tab(&mut w.app, 0);
    }
    w.app
        .open_workspace(crate::workspace::Workspace::single(PathBuf::from(
            "/home/bob/proj",
        )));
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
    w.app.notices.clear();
    w
}

/// Like `run_until`, with the workspace job's late answer applied as the event loop does.
fn settle(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        app.drain_ws_job();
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

/// The connect's link is still held (by the SSH place the connect added, since S10a).
fn link_kept(app: &App) -> bool {
    (app.places.all().iter()).any(|s| s.live().is_some_and(|l| l.link.is_some()))
}

fn roots(app: &App) -> Vec<PathBuf> {
    app.workspace.paths()
}

fn picker_names(app: &App) -> Vec<String> {
    match app.folder_picker.as_ref().unwrap().0.listing() {
        Listing::Ready { entries, .. } => entries.iter().map(|e| e.label.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

fn confirm(app: &App) -> ConfirmDialog {
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(DialogWidget::Confirm(c)) => c.clone(),
        _ => panic!("no confirm dialog: {:?}", notices(app)),
    }
}

/// Moves the selection to the button `label` and presses Enter.
fn choose(app: &mut App, label: &str) {
    let c = confirm(app);
    let i = c.buttons.iter().position(|b| b == label).unwrap();
    let n = c.buttons.len();
    for _ in 0..(i + n - c.selected) % n {
        app.handle_key(key(KeyCode::Right));
    }
    app.handle_key(key(KeyCode::Enter));
}

/// `text` typed in the F1 window and run.
fn run_slash(app: &mut App, text: &str) {
    crate::slash_tests::slash(app, text);
    app.handle_key(key(KeyCode::Enter));
}

fn palette_error(app: &App) -> Option<String> {
    app.palette.as_ref().and_then(|p| p.error.clone())
}

// ---- workspace.add_folder (the server picker) -----------------------------------------------

#[test]
fn remote_connect_ws_add_folder_opens_the_server_picker_and_adds_the_pick() {
    let mut w = remote_world();
    let local_recent = w.app.recent_workspaces.clone();
    w.app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(w.app.palette.is_none(), "no local path completion");
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::AddFolder);
    assert_eq!(picker.title(), "Add Folder on bob@h");
    assert_eq!(
        picker.dir(),
        Path::new("/home/bob"),
        "the parent of the active folder"
    );
    settle(&mut w.app, "the server listing", picker_ready);
    assert_eq!(
        picker_names(&w.app),
        ["other", "proj"],
        "the server's folders, not the local disk"
    );
    assert!(!Path::new("/home/bob/other").exists());

    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/other")));
    settle(&mut w.app, "the added folder", |a| a.workspace.len() == 2);
    assert_eq!(
        roots(&w.app),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert!(w.app.is_remote());
    assert_eq!(w.app.remote_target(), Some("bob@h"));
    assert!(
        notices(&w.app).contains(&"workspace: added other".to_string()),
        "{:?}",
        notices(&w.app)
    );
    // The window's file system reaches the new folder on the server.
    assert!(w.app.fs().is_dir(Path::new("/home/bob/other")));
    assert_eq!(
        w.app.recent_workspaces, local_recent,
        "no local recent entry"
    );
}

#[test]
fn remote_connect_ws_add_folder_esc_in_the_server_picker_keeps_the_window() {
    let mut w = remote_world();
    w.app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(w.app.folder_picker.is_some());
    w.app.answer_folder_picker(PickOutcome::Cancelled);
    assert!(w.app.folder_picker.is_none());
    assert!(w.app.is_remote(), "Esc does not end the remote window");
    assert!(link_kept(&w.app));
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
}

// ---- D31 on server paths --------------------------------------------------------------------

#[test]
fn remote_connect_ws_add_nested_server_folder_asks_d31_and_replace_swaps_the_root() {
    let mut w = remote_world();
    w.app.run_command("workspace.add_folder", CmdArgs::None);
    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/proj/src")));
    settle(&mut w.app, "the D31 question", |a| a.dialog.is_some());
    let c = confirm(&w.app);
    assert_eq!(c.title, "Add Folder");
    assert_eq!(
        c.message,
        "/home/bob/proj/src is inside workspace folder proj. Replace proj with /home/bob/proj/src?"
    );
    assert_eq!(c.buttons, ["Replace", "Cancel"]);
    assert_eq!(c.selected, 1, "Cancel selected");
    choose(&mut w.app, "Replace");
    assert!(w.app.dialog.is_none(), "{:?}", notices(&w.app));
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj/src")]);
    assert!(w.app.is_remote());
    assert_eq!(w.app.remote_target(), Some("bob@h"));
}

#[test]
fn remote_connect_ws_add_server_folder_holding_the_root_asks_and_cancel_keeps_it() {
    let mut w = remote_world();
    run_slash(&mut w.app, "/ws add ~");
    settle(&mut w.app, "the D31 question", |a| a.dialog.is_some());
    let c = confirm(&w.app);
    assert_eq!(c.message, "Replace proj with /home/bob?");
    choose(&mut w.app, "Cancel");
    assert!(w.app.dialog.is_none());
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
}

// ---- /ws add and /ws open typed: server paths -------------------------------------------------

#[test]
fn remote_connect_ws_slash_add_takes_a_server_path() {
    let mut w = remote_world();
    run_slash(&mut w.app, "/ws add ../other");
    settle(&mut w.app, "the added folder", |a| a.workspace.len() == 2);
    assert_eq!(
        roots(&w.app),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ],
        "relative to the active server folder"
    );
    assert!(w.app.palette.is_none(), "{:?}", palette_error(&w.app));
}

/// SEC-R8: a folder that exists on this disk but not on the server is refused by the server;
/// the local folder is never stat-ed into the workspace.
#[test]
fn remote_connect_ws_slash_add_and_open_never_take_a_local_folder() {
    let mut w = remote_world();
    let local = tempfile::tempdir().unwrap();
    let local_path = local.path().canonicalize().unwrap();
    std::fs::create_dir(local_path.join("inside")).unwrap();
    let before = std::fs::read_dir(&local_path).unwrap().count();

    run_slash(&mut w.app, &format!("/ws add {}", local_path.display()));
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
    let shown = palette_error(&w.app).unwrap_or_default() + &notices(&w.app).join(" | ");
    assert!(
        shown.contains(&local_path.display().to_string()),
        "the refusal names the path: {shown}"
    );

    w.app.palette = None;
    run_slash(&mut w.app, &format!("/ws open {}", local_path.display()));
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
    assert!(w.app.is_remote());
    assert_eq!(std::fs::read_dir(&local_path).unwrap().count(), before);
}

#[test]
fn remote_connect_ws_slash_open_replaces_the_folder_with_another_server_folder() {
    let mut w = remote_world();
    run_slash(&mut w.app, "/ws open /home/bob/other");
    settle(&mut w.app, "the opened folder", |a| {
        a.workspace.paths() == [PathBuf::from("/home/bob/other")]
    });
    assert!(w.app.is_remote(), "the same server's window");
    assert_eq!(w.app.remote_target(), Some("bob@h"));
    assert!(link_kept(&w.app), "the link stays");
    assert!(w.app.fs().is_dir(Path::new("/home/bob/other")));
}

#[test]
fn remote_connect_ws_open_command_opens_the_server_picker() {
    let mut w = remote_world();
    w.app.run_command("workspace.open", CmdArgs::None);
    assert!(w.app.palette.is_none());
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::OpenWorkspace);
    assert_eq!(picker.title(), "Open Folder on bob@h");
    settle(&mut w.app, "the server listing", picker_ready);
    assert_eq!(picker_names(&w.app), ["other", "proj"]);
    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/other")));
    settle(&mut w.app, "the opened folder", |a| {
        a.workspace.paths() == [PathBuf::from("/home/bob/other")]
    });
    assert!(w.app.is_remote());
}

// ---- a local window is unchanged ------------------------------------------------------------

#[test]
fn remote_connect_ws_local_window_keeps_the_slash_path() {
    let w = world(true, vec![Script::Ok]);
    let mut app = w.app;
    assert!(!app.is_remote());
    app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(app.folder_picker.is_none(), "no server picker");
    assert_eq!(
        app.palette.as_ref().map(|p| p.input.text().to_string()),
        Some("/ws add ".to_string())
    );
    app.palette = None;
    app.run_command("workspace.open", CmdArgs::None);
    assert!(app.folder_picker.is_none());
    assert_eq!(
        app.palette.as_ref().map(|p| p.input.text().to_string()),
        Some("/ws open ".to_string())
    );
}

// ---- round 1 ----------------------------------------------------------------------------------

/// AC-R5: the AI picker's `+ Add folder…` in a remote window lists the server, never this disk,
/// and its pick is added as a server folder.
#[test]
fn remote_connect_ws_ai_add_folder_opens_the_server_picker() {
    let mut w = remote_world();
    crate::ai::add_folder(&mut w.app, "gemini".into(), None);
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(
        *why,
        PickFor::AiAddFolder {
            tool: "gemini".into(),
            account: None
        }
    );
    assert_eq!(picker.title(), "Add Folder on bob@h");
    assert_eq!(picker.dir(), Path::new("/home/bob"));
    settle(&mut w.app, "the server listing", picker_ready);
    assert_eq!(picker_names(&w.app), ["other", "proj"]);
    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/other")));
    settle(&mut w.app, "the added folder", |a| a.workspace.len() == 2);
    assert_eq!(
        roots(&w.app),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert!(w.app.is_remote());
}

/// SEC-R10: a server folder whose name holds a bidi control shows it escaped in the notice.
#[test]
fn remote_connect_ws_added_notice_shows_server_names_safely() {
    let mut w = remote_world();
    let evil = "ev\u{202e}il";
    std::fs::create_dir(w.srv.path().join("home/bob").join(evil)).unwrap();
    run_slash(&mut w.app, &format!("/ws add ~/{evil}"));
    settle(&mut w.app, "the added folder", |a| a.workspace.len() == 2);
    let shown = notices(&w.app).join(" | ");
    assert!(!shown.contains('\u{202e}'), "{shown:?}");
    assert!(shown.contains("U+202E"), "{shown:?}");
    // A refusal naming it is safe too (already a root).
    w.app.notices.clear();
    run_slash(&mut w.app, &format!("/ws add ~/{evil}"));
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    let refused = palette_error(&w.app).unwrap_or_default() + &notices(&w.app).join(" | ");
    assert!(!refused.contains('\u{202e}'), "{refused:?}");
    assert!(refused.contains("U+202E"), "{refused:?}");
}

/// `/ws open` of another server folder goes first in the recent remote list (never the local one).
#[test]
fn remote_connect_ws_slash_open_records_the_recent_remote_row() {
    let mut w = remote_world();
    let local_recent = w.app.recent_workspaces.clone();
    run_slash(&mut w.app, "/ws open /home/bob/other");
    settle(&mut w.app, "the opened folder", |a| {
        a.workspace.paths() == [PathBuf::from("/home/bob/other")]
    });
    let first = w.app.remote_ui.recent.first().cloned();
    assert_eq!(
        first,
        crate::ssh::remote_recent::Entry::new("bob@h", vec![PathBuf::from("/home/bob/other")])
    );
    let file = w.fake.state.path().join(crate::ssh::remote_recent::FILE);
    assert_eq!(
        crate::ssh::remote_recent::load(&file),
        w.app.remote_ui.recent
    );
    assert_eq!(w.app.recent_workspaces, local_recent);
}

/// `~user` is another account's home: refused with a clear message, nothing is opened.
#[test]
fn remote_connect_ws_tilde_user_is_refused() {
    let mut w = remote_world();
    run_slash(&mut w.app, "/ws add ~alice/src");
    assert_eq!(
        palette_error(&w.app).as_deref(),
        Some(
            "~alice names another account's home, which server folders do not support; type the full path"
        )
    );
    assert!(w.app.ws_job.is_none(), "nothing sent to the helper");
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
    w.app.palette = None;
    run_slash(&mut w.app, "/ws open ~alice");
    assert!(palette_error(&w.app).is_some_and(|e| e.starts_with("~alice ")));
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj")]);
}

// ---- quick pass: an AI add of a server link --------------------------------------------------

/// The AI session's start was tried (the test world has no AI tool, so the start itself reports
/// that); before this fix the wait never matched the resolved folder and nothing was said.
fn ai_start_tried(app: &App) -> bool {
    notices(app)
        .iter()
        .any(|n| n.starts_with("AI: ") && !n.starts_with("AI: Add Folder:"))
}

#[test]
fn remote_connect_ws_ai_add_of_a_server_link_answered_late_starts_the_session() {
    let mut w = remote_world();
    std::os::unix::fs::symlink("other", w.srv.path().join("home/bob/link")).unwrap();
    // The helper answers after the UI stopped waiting.
    w.app.ws_job_wait = Duration::ZERO;
    crate::ai::add_folder_picked(&mut w.app, "gemini".into(), None, "/home/bob/link".into());
    settle(&mut w.app, "the added folder", |a| a.workspace.len() == 2);
    assert_eq!(
        roots(&w.app),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ],
        "stored as the server resolved it"
    );
    assert!(ai_start_tried(&w.app), "{:?}", notices(&w.app));
    assert!(w.app.ai.pending_add.is_none());
}

#[test]
fn remote_connect_ws_ai_add_of_a_nested_server_link_starts_after_replace() {
    let mut w = remote_world();
    std::os::unix::fs::symlink("proj/src", w.srv.path().join("home/bob/srclink")).unwrap();
    crate::ai::add_folder_picked(
        &mut w.app,
        "gemini".into(),
        None,
        "/home/bob/srclink".into(),
    );
    settle(&mut w.app, "the D31 question", |a| a.dialog.is_some());
    assert!(!ai_start_tried(&w.app));
    choose(&mut w.app, "Replace");
    assert_eq!(roots(&w.app), [PathBuf::from("/home/bob/proj/src")]);
    assert!(ai_start_tried(&w.app), "{:?}", notices(&w.app));
    assert!(w.app.ai.pending_add.is_none());
}

fn proc_with(needle: &str, cwd_under: &Path) -> Vec<u32> {
    let me = std::process::id();
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|p| *p != me)
        .filter(|p| {
            let cmd = std::fs::read(format!("/proc/{p}/cmdline")).unwrap_or_default();
            let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
            let cwd = std::fs::read_link(format!("/proc/{p}/cwd")).ok();
            cmd.contains(needle) || cwd.is_some_and(|c| c.starts_with(cwd_under))
        })
        .collect()
}

/// SEC-R20/R24: closing the window ends each of two places.
#[test]
fn remote_connect_ws_window_close_ends_each_place() {
    use std::ffi::OsString;
    use std::sync::atomic::Ordering;
    use vr_remote::remote::LinkState;

    let mut w = world(false, vec![Script::Ok, Script::Ok]);
    let marker = "sleep 47113";
    *w.fake.login_cmd.lock().unwrap() = Some((
        PathBuf::from("/bin/sh"),
        vec![OsString::from("-c"), OsString::from(marker)],
    ));
    let srv = w.srv.path().canonicalize().unwrap();
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the login tab", |a| !a.terminal.tabs.is_empty());
    w.fake.alive.store(true, Ordering::Relaxed);
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "place 1", |a| a.places.all().len() == 1);
    assert!(w.app.places.all()[0].login_tab.is_some());
    crate::commands::remote::slash(&mut w.app, "alice@h").unwrap();
    run_until(&mut w.app, "the picker 2", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/other");
    run_until(&mut w.app, "place 2", |a| a.places.all().len() == 2);
    assert!(!w.app.is_remote());
    let remotes: Vec<_> = w
        .app
        .places
        .all()
        .iter()
        .map(|p| p.live().unwrap().remote.clone())
        .collect();
    assert_eq!(remotes.len(), 2);
    assert!(
        !proc_with(marker, &srv).is_empty(),
        "login + server shells run"
    );
    crate::remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 2, "ssh -O exit x2");
    assert!(w.app.terminal.tabs.is_empty(), "login and SSH tabs reaped");
    for p in w.app.places.all() {
        let l = p.live().unwrap();
        assert!(l.link.is_none() && l.life.is_none());
    }
    let end = Instant::now() + Duration::from_secs(10);
    while remotes.iter().any(|r| r.state() != LinkState::Closed) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    for r in &remotes {
        assert_eq!(r.state(), LinkState::Closed, "helper ended");
    }
    let end = Instant::now() + Duration::from_secs(10);
    while !proc_with(marker, &srv).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        proc_with(marker, &srv),
        Vec::<u32>::new(),
        "no process left"
    );
}
