//! A window with SSH places (AC-R5, SEC-R20, SEC-R24): a local window's Add Folder and Open keep
//! the path completion, and closing the window ends each place.
//!
//! No test runs ssh: the fake backend of `remote_connect_tests` serves the in-process helper,
//! whose server paths (`/home/bob/...`) lie beneath a temp folder.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::commands::registry::CmdArgs;
use crate::places::PlaceId;
use crate::remote_connect_tests::{Script, connect_to, run_until, world};

// ---- a local window ----------------------------------------------------------------------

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

/// The processes (but this one) whose folder lies beneath `cwd_under`.
fn procs_in(cwd_under: &Path) -> Vec<u32> {
    let me = std::process::id();
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|p| *p != me)
        .filter(|p| {
            let cwd = std::fs::read_link(format!("/proc/{p}/cwd")).ok();
            cwd.is_some_and(|c| c.starts_with(cwd_under))
        })
        .collect()
}

/// SEC-R20/R24: closing the window ends each of two places.
#[test]
fn remote_connect_ws_window_close_ends_each_place() {
    use std::sync::atomic::Ordering;
    use vr_remote::remote::LinkState;

    let mut w = world(true, vec![Script::Ok, Script::Ok]);
    let srv = w.srv.path().canonicalize().unwrap();
    let local_roots = w.app.workspace.paths();
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "place 1", |a| a.places.all().len() == 1);
    connect_to(&mut w.app, "alice@h").unwrap();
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
    assert!(!procs_in(&srv).is_empty(), "the server shells run");
    crate::remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 2, "ssh -O exit x2");
    assert!(w.app.terminal.tabs.is_empty(), "the server tabs reaped");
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
    while !procs_in(&srv).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(procs_in(&srv), Vec::<u32>::new(), "no process left");
}
