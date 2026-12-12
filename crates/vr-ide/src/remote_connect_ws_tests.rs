//! R28e on places (S10a2): Add Folder and Open of an SSH place (AC-R5, SEC-R8, SEC-R10,
//! SEC-S1, SEC-S2). With an SSH place active, `workspace.add_folder` and `workspace.open` open
//! that place's server picker: the helper lists the server, the pick goes to the place's own
//! section (Open: as its only folder), and LOCAL's workspace is never touched. A server folder
//! nested in (or holding) a folder of the same section is refused with one notice. A place
//! without a connection opens no picker and says so once. A LOCAL window keeps its own path.
//!
//! No test runs ssh: the fake backend of `remote_connect_tests` serves the in-process helper,
//! whose server paths (`/home/bob/...`) lie beneath a temp folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::App;
use crate::commands::registry::CmdArgs;
use crate::folder_picker::{Listing, PickFor, PickOutcome};
use crate::places::{PlaceId, SshState};
use crate::remote_connect_tests::{Script, notices};
use crate::remote_connect_wiring_tests::{World, pick, picker_ready, run_until, world};

/// A window holding the SSH place `bob@h` (a real connect over the fake backend) with
/// `/home/bob/proj` as the section's folder, the place active. Returns the place.
fn ssh_world() -> (World, PlaceId) {
    let mut w = world(true, vec![Script::Ok]);
    crate::commands::remote::slash(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the picker", |a| a.folder_picker.is_some());
    pick(&mut w.app, "/home/bob/proj");
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    let place = w.app.places.all()[0].id();
    assert_eq!(w.app.active_place(), place, "the new place is active");
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
    w.app.notices.clear();
    (w, place)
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

/// The connect's link is still held by the SSH place.
fn link_kept(app: &App) -> bool {
    (app.places.all().iter()).any(|s| s.live().is_some_and(|l| l.link.is_some()))
}

/// The folders of SSH place `place`'s section.
fn section(app: &App, place: PlaceId) -> Vec<PathBuf> {
    app.places
        .ssh(place)
        .map(|s| s.ws.paths())
        .unwrap_or_default()
}

fn picker_names(app: &App) -> Vec<String> {
    match app.folder_picker.as_ref().unwrap().0.listing() {
        Listing::Ready { entries, .. } => entries.iter().map(|e| e.label.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

/// The place's picker answered with `path`, its answer applied.
fn add_via_picker(app: &mut App, place: PlaceId, path: &str) {
    app.run_command("workspace.add_folder", CmdArgs::None);
    let (_, why) = app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::AddFolder(place));
    app.answer_folder_picker(PickOutcome::Picked(PathBuf::from(path)));
}

// ---- workspace.add_folder on an SSH place (the place's server picker) -------------------------

#[test]
fn remote_connect_ws_add_folder_opens_the_places_picker_and_adds_to_its_section_only() {
    let (mut w, place) = ssh_world();
    let local_recent = w.app.recent_workspaces.clone();
    let local_roots = w.app.workspace.paths();
    w.app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(w.app.palette.is_none(), "no local path completion");
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::AddFolder(place));
    assert_eq!(picker.title(), "Add Folder on bob@h");
    assert_eq!(
        picker.dir(),
        Path::new("/home/bob"),
        "the parent of the place's folder"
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
    settle(&mut w.app, "the added folder", |a| {
        section(a, place).len() == 2
    });
    assert_eq!(
        section(&w.app, place),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert_eq!(w.app.workspace.paths(), local_roots, "LOCAL is untouched");
    assert!(
        notices(&w.app).contains(&"workspace: added other".to_string()),
        "{:?}",
        notices(&w.app)
    );
    let live = w.app.places.ssh(place).and_then(|s| s.live()).unwrap();
    assert!(live.fs.is_dir(&vr_core::place::At::new(
        place,
        PathBuf::from("/home/bob/other")
    )));
    assert_eq!(
        w.app.recent_workspaces, local_recent,
        "no local recent entry"
    );
}

#[test]
fn remote_connect_ws_add_folder_esc_in_the_server_picker_keeps_the_section() {
    let (mut w, place) = ssh_world();
    w.app.run_command("workspace.add_folder", CmdArgs::None);
    assert!(w.app.folder_picker.is_some());
    w.app.answer_folder_picker(PickOutcome::Cancelled);
    assert!(w.app.folder_picker.is_none());
    assert!(link_kept(&w.app), "Esc does not end the place");
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
}

// ---- a nested server folder is refused (no Replace question for a section) -------------------

#[test]
fn remote_connect_ws_add_nested_server_folder_is_refused_with_one_notice() {
    nested_server_folder_is_refused_with_one_notice(Duration::from_secs(30));
}

/// The helper answers after the UI stopped waiting: the refusal reads as it does in time.
#[test]
fn remote_connect_ws_late_nested_server_folder_is_refused_with_the_same_notice() {
    nested_server_folder_is_refused_with_one_notice(Duration::ZERO);
}

/// `wait`: how long the UI waits for the helper's answer (30 s: always in time; zero: always
/// late, applied by `drain_ws_job`).
fn nested_server_folder_is_refused_with_one_notice(wait: Duration) {
    let (mut w, place) = ssh_world();
    w.app.ws_job_wait = wait;
    add_via_picker(&mut w.app, place, "/home/bob/proj/src");
    if wait.is_zero() {
        assert!(w.app.ws_job.is_some(), "the late path did not run");
    }
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    assert!(w.app.dialog.is_none(), "no D31 question for a section");
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
    let shown: Vec<String> = notices(&w.app)
        .into_iter()
        .filter(|n| n.contains("nested folders are not added"))
        .collect();
    assert_eq!(
        shown,
        [
            "Add Folder: /home/bob/proj/src is inside the workspace folder proj; nested folders are not added"
        ]
    );
}

#[test]
fn remote_connect_ws_add_server_folder_holding_the_folder_is_refused() {
    let (mut w, place) = ssh_world();
    add_via_picker(&mut w.app, place, "/home/bob");
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    assert!(w.app.dialog.is_none());
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
    let shown = notices(&w.app).join(" | ");
    assert!(
        shown.contains("/home/bob contains the workspace folder proj"),
        "{shown}"
    );
}

// ---- workspace.open on an SSH place ------------------------------------------------------------

/// Open replaces the place's folders only, records the recent remote row (never the local
/// list) and keeps the link.
#[test]
fn remote_connect_ws_open_replaces_the_sections_folders_only() {
    let (mut w, place) = ssh_world();
    let local_recent = w.app.recent_workspaces.clone();
    let local_roots = w.app.workspace.paths();
    w.app.run_command("workspace.open", CmdArgs::None);
    assert!(w.app.palette.is_none());
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::OpenServerFolder(place));
    assert_eq!(picker.title(), "Open Folder on bob@h");
    settle(&mut w.app, "the server listing", picker_ready);
    assert_eq!(picker_names(&w.app), ["other", "proj"]);
    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/other")));
    settle(&mut w.app, "the opened folder", |a| {
        section(a, place) == [PathBuf::from("/home/bob/other")]
    });
    assert_eq!(w.app.workspace.paths(), local_roots, "LOCAL is untouched");
    assert!(link_kept(&w.app), "the link stays");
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

// ---- a place without a connection ----------------------------------------------------------------

/// Add Folder and Open on a place that lost its connection open no picker and say once each
/// that the place is not connected; nothing is read on this disk instead.
#[test]
fn remote_connect_ws_not_connected_place_gives_one_notice_and_no_picker() {
    let (mut w, place) = ssh_world();
    w.app.places.ssh_mut(place).unwrap().state = SshState::Disconnected { gave_up: false };
    assert_eq!(w.app.active_place(), place);
    let want = "bob@h is not connected: its folders cannot be listed until the connection is back";
    for command in ["workspace.add_folder", "workspace.open"] {
        w.app.notices.clear();
        w.app.run_command(command, CmdArgs::None);
        assert!(w.app.folder_picker.is_none(), "{command}: no picker");
        assert!(
            w.app.palette.is_none(),
            "{command}: no local path completion"
        );
        let said: Vec<String> = notices(&w.app)
            .into_iter()
            .filter(|n| n.contains("not connected"))
            .collect();
        assert_eq!(said, [want], "{command}");
    }
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
}

// ---- a late answer goes to its own place --------------------------------------------------------

/// The helper answers after the UI stopped waiting and LOCAL became active meanwhile: the folder
/// still goes to the place that asked, never to LOCAL's workspace.
#[test]
fn remote_connect_ws_late_answer_is_added_to_the_place_that_asked() {
    let (mut w, place) = ssh_world();
    let local_roots = w.app.workspace.paths();
    w.app.ws_job_wait = Duration::ZERO;
    add_via_picker(&mut w.app, place, "/home/bob/other");
    assert!(w.app.ws_job.is_some(), "the answer is late");
    while !w.app.terminal.tabs.is_empty() {
        crate::commands::terminal::close_tab(&mut w.app, 0);
    }
    w.app.places.last = PlaceId::LOCAL;
    assert_eq!(w.app.active_place(), PlaceId::LOCAL);
    settle(&mut w.app, "the late answer", |a| a.ws_job.is_none());
    assert_eq!(
        section(&w.app, place),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert_eq!(w.app.workspace.paths(), local_roots, "LOCAL is untouched");
}

// ---- a local window is unchanged ------------------------------------------------------------

#[test]
fn remote_connect_ws_local_window_keeps_the_slash_path() {
    let w = world(true, vec![Script::Ok]);
    let mut app = w.app;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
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

// ---- Add Folder on an SSH place --------------------------------------------------------------------

/// AC-R5: Add Folder on an SSH place opens that place's server picker, never this disk's, and
/// its pick is added to the place's section.
#[test]
fn remote_connect_ws_add_folder_opens_the_places_picker() {
    let (mut w, place) = ssh_world();
    let local_roots = w.app.workspace.paths();
    assert!(crate::commands::workspace::server_picker(
        &mut w.app,
        place,
        PickFor::AddFolder(place)
    ));
    let (picker, why) = w.app.folder_picker.as_ref().expect("the server picker");
    assert_eq!(*why, PickFor::AddFolder(place));
    assert_eq!(picker.title(), "Add Folder on bob@h");
    assert_eq!(picker.dir(), Path::new("/home/bob"));
    settle(&mut w.app, "the server listing", picker_ready);
    assert_eq!(picker_names(&w.app), ["other", "proj"]);
    w.app
        .answer_folder_picker(PickOutcome::Picked(PathBuf::from("/home/bob/other")));
    settle(&mut w.app, "the added folder", |a| {
        section(a, place).len() == 2
    });
    assert_eq!(
        section(&w.app, place),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ]
    );
    assert_eq!(w.app.workspace.paths(), local_roots);
}

/// SEC-R10: a server folder whose name holds a bidi control shows it escaped in the notice,
/// and so does the refusal of the same folder again.
#[test]
fn remote_connect_ws_added_notice_shows_server_names_safely() {
    added_notice_shows_server_names_safely(Duration::from_secs(30));
}

/// The same with the helper's answers late: the "waiting" notice names the folder safely too.
#[test]
fn remote_connect_ws_late_added_notice_shows_server_names_safely() {
    added_notice_shows_server_names_safely(Duration::ZERO);
}

/// `wait`: as in `nested_server_folder_is_refused_with_one_notice`.
fn added_notice_shows_server_names_safely(wait: Duration) {
    let (mut w, place) = ssh_world();
    w.app.ws_job_wait = wait;
    let evil = "ev\u{202e}il";
    std::fs::create_dir(w.srv.path().join("home/bob").join(evil)).unwrap();
    let path = format!("/home/bob/{evil}");
    add_via_picker(&mut w.app, place, &path);
    if wait.is_zero() {
        assert!(w.app.ws_job.is_some(), "the late path did not run");
    }
    settle(&mut w.app, "the added folder", |a| {
        section(a, place).len() == 2
    });
    let shown = notices(&w.app).join(" | ");
    assert!(!shown.contains('\u{202e}'), "{shown:?}");
    assert!(shown.contains("U+202E"), "{shown:?}");
    w.app.notices.clear();
    add_via_picker(&mut w.app, place, &path);
    if wait.is_zero() {
        assert!(w.app.ws_job.is_some(), "the late path did not run");
    }
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    let refused = notices(&w.app).join(" | ");
    assert!(refused.contains("already in the workspace"), "{refused:?}");
    assert!(!refused.contains('\u{202e}'), "{refused:?}");
    assert!(refused.contains("U+202E"), "{refused:?}");
}

/// `~user` typed for an SSH place is another account's home: refused with a clear message,
/// nothing is sent to the helper.
#[test]
fn remote_connect_ws_tilde_user_is_refused_on_an_ssh_place() {
    let (w, place) = ssh_world();
    assert_eq!(
        crate::commands::slash::resolve_arg_at(&w.app, place, "~alice/src"),
        Err(
            "~alice names another account's home, which server folders do not support; type the full path"
                .to_string()
        )
    );
    assert_eq!(
        crate::commands::slash::resolve_arg_at(&w.app, place, "~/src"),
        Ok(PathBuf::from("/home/bob/src"))
    );
    assert!(w.app.ws_job.is_none(), "nothing sent to the helper");
}

// ---- an Add Folder of a server link ----------------------------------------------------------------

#[test]
fn remote_connect_ws_add_of_a_server_link_answered_late_lands_resolved() {
    let (mut w, place) = ssh_world();
    std::os::unix::fs::symlink("other", w.srv.path().join("home/bob/link")).unwrap();
    // The helper answers after the UI stopped waiting.
    w.app.ws_job_wait = Duration::ZERO;
    let _ = w
        .app
        .add_server_root(place, Path::new("/home/bob/link"), false);
    settle(&mut w.app, "the added folder", |a| {
        section(a, place).len() == 2
    });
    assert_eq!(
        section(&w.app, place),
        [
            PathBuf::from("/home/bob/proj"),
            PathBuf::from("/home/bob/other")
        ],
        "stored as the server resolved it"
    );
}

/// A server link resolving into the section's folder is refused like any nested folder.
#[test]
fn remote_connect_ws_add_of_a_nested_server_link_is_refused() {
    let (mut w, place) = ssh_world();
    std::os::unix::fs::symlink("proj/src", w.srv.path().join("home/bob/srclink")).unwrap();
    let _ = w
        .app
        .add_server_root(place, Path::new("/home/bob/srclink"), false);
    settle(&mut w.app, "the refusal", |a| a.ws_job.is_none());
    assert!(w.app.dialog.is_none());
    assert_eq!(section(&w.app, place), [PathBuf::from("/home/bob/proj")]);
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
    let local_roots = w.app.workspace.paths();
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
    assert_eq!(
        w.app.workspace.paths(),
        local_roots,
        "the window stays local"
    );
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
