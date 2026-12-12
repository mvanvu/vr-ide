//! R26: project search in a remote window runs on the server, streams its hits, cancels with
//! the next query and shows only sanitized server text (AC-R11, SEC-R10). Every test name
//! starts with `remote_search_`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::search::Status;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

struct Fixture {
    _tmp: tempfile::TempDir,
    _install: tempfile::TempDir,
    _handle: vr_remote::testkit::ServerHandle,
    /// The workspace folder as the window knows it (a decoy on the local disk).
    local: PathBuf,
    /// The same folder on the "server": a path under the testkit prefix.
    remote: PathBuf,
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// A remote window whose folder `W` holds `local_files` on this disk and `remote_files` on the
/// server (the same path string `W`, so only a search that really runs there finds the second).
fn window(local_files: &[(&str, &str)], remote_files: &[(&str, &[u8])]) -> (App, Fixture) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let local = base.join("ws");
    let prefix = base.join("srv");
    let remote = prefix.join(local.strip_prefix("/").unwrap());
    for dir in [&local, &remote] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (name, body) in local_files {
        std::fs::write(local.join(name), body).unwrap();
    }
    for (name, body) in remote_files {
        std::fs::create_dir_all(remote.join(name).parent().unwrap()).unwrap();
        std::fs::write(remote.join(name), body).unwrap();
    }
    let install = tempfile::tempdir().unwrap();
    let (r, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let fs = vr_remote::fs::RemoteFs::new(r.clone());
    // LOCAL holds the decoy `W` too: only the active SSH place's server is searched.
    let (mut app, _) = test_app(&local);
    crate::app_tests::ssh_place(&mut app, "devbox", r, fs, vec![local.clone()]);
    (
        app,
        Fixture {
            _tmp: tmp,
            _install: install,
            _handle: handle,
            local,
            remote,
        },
    )
}

fn type_query(app: &mut App, text: &str) {
    crate::app_tests::run(app, "search.project");
    app.search.input.set(text);
    app.handle_key(key(KeyCode::Enter));
}

fn wait_done(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.drain_search();
        if !app.search.running() {
            return;
        }
        assert!(Instant::now() < deadline, "the remote search did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Runs the loop until the place jobs (a server open) are applied.
fn jobs_done(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while crate::place_jobs::pending(app) > 0 {
        assert!(Instant::now() < deadline, "a place job never finished");
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn names(app: &App) -> Vec<String> {
    let mut v: Vec<String> = app
        .search
        .groups
        .iter()
        .map(|g| g.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn remote_search_runs_on_the_server_and_lists_its_hits() {
    let (mut app, fx) = window(
        &[("local.txt", "needle on this disk\n")],
        &[
            ("remote.txt", b"one\nneedle here\n"),
            ("other.txt", b"needle needle\n"),
        ],
    );
    type_query(&mut app, "needle");
    wait_done(&mut app);
    assert_eq!(names(&app), vec!["other.txt", "remote.txt"]);
    assert!(matches!(app.search.status, Status::Done { matches: 3, .. }));
    // Hits carry the folder the window knows, so a click opens it there (R23's fs).
    assert!(
        app.search
            .groups
            .iter()
            .all(|g| g.path.starts_with(&fx.local))
    );
    let hit = app
        .search
        .groups
        .iter()
        .find(|g| g.path.ends_with("remote.txt"))
        .unwrap();
    assert_eq!((hit.matches[0].line, hit.matches[0].col), (2, 1));
}

#[test]
fn remote_search_a_new_query_cancels_the_old_one() {
    let (mut app, _fx) = window(&[], &[("a.txt", b"alpha\n"), ("b.txt", b"beta\n")]);
    type_query(&mut app, "alpha");
    let first = app.search.run.as_ref().expect("running").cancel.clone();
    app.search.input.set("beta");
    app.handle_key(key(KeyCode::Enter));
    assert!(first.load(std::sync::atomic::Ordering::SeqCst));
    wait_done(&mut app);
    assert_eq!(names(&app), vec!["b.txt"]);
    // An empty query cancels the running one and clears the list.
    app.search.input.set("beta");
    app.handle_key(key(KeyCode::Enter));
    let second = app.search.run.as_ref().map(|r| r.cancel.clone());
    app.search.input.set("");
    app.handle_key(key(KeyCode::Enter));
    if let Some(c) = second {
        assert!(c.load(std::sync::atomic::Ordering::SeqCst));
    }
    assert!(app.search.groups.is_empty());
    assert!(!app.search.running());
}

#[test]
fn remote_search_hit_text_is_shown_sanitized_with_the_match_range_kept() {
    let body = b"\tx\x1b[2Jneedle\xe2\x80\xaeevil\n";
    let (mut app, _fx) = window(&[], &[("t.txt", body)]);
    type_query(&mut app, "needle");
    wait_done(&mut app);
    let m = &app.search.groups[0].matches[0];
    assert!(!m.line_text.contains('\u{1b}') && !m.line_text.contains('\u{202e}'));
    assert_eq!(m.line_text, "    x^[[2Jneedle<U+202E>evil");
    let chars: Vec<char> = m.line_text.chars().collect();
    let hit: String = chars[m.match_range.0..m.match_range.1].iter().collect();
    assert_eq!(hit, "needle");
}

#[test]
fn remote_search_file_names_and_server_errors_are_shown_sanitized() {
    let (mut app, fx) = window(&[], &[("ok.txt", b"needle\n")]);
    std::fs::write(fx.remote.join("a\u{1b}[2Jb\u{202e}.txt"), b"needle\n").unwrap();
    type_query(&mut app, "needle");
    wait_done(&mut app);
    assert_eq!(app.search.groups.len(), 2);
    let mut t = Terminal::new(TestBackend::new(100, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let shown: String = t
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
        "{shown}"
    );
    assert!(shown.contains("a^[[2Jb<U+202E>.txt"), "{shown}");
    // Errors the server sends reach the panel through the same filter.
    let (tx, rx) = std::sync::mpsc::channel();
    let place = app.active_place();
    crate::commands::search::attach_at(&mut app, place, rx, Default::default());
    tx.send(vr_search::SearchMsg::Error("bad\u{1b}[31m\u{202e}".into()))
        .unwrap();
    tx.send(vr_search::SearchMsg::Done {
        files: 0,
        matches: 0,
        elapsed: Duration::ZERO,
    })
    .unwrap();
    app.drain_search();
    assert_eq!(app.search.errors, vec!["bad^[[31m<U+202E>".to_string()]);
}

#[test]
fn remote_search_a_folder_scope_inside_the_workspace_is_kept() {
    // The server's folder does not exist on this disk: the scope check must not ask it.
    let (mut app, fx) = window(&[], &[("sub/a.txt", b"needle\n")]);
    std::fs::create_dir_all(fx.remote.join("sub")).unwrap();
    std::fs::write(fx.remote.join("sub/a.txt"), b"needle\n").unwrap();
    let folder = fx.local.join("sub");
    let place = app.active_place();
    crate::commands::search::open_folder_at(&mut app, place, &folder, false);
    app.search.input.set("needle");
    app.handle_key(key(KeyCode::Enter));
    wait_done(&mut app);
    assert_eq!(app.search.folder.as_deref(), Some(folder.as_path()));
    assert_eq!(names(&app), vec!["a.txt"]);
}

#[test]
fn remote_search_enter_on_a_hit_opens_its_file_at_the_match() {
    // Without a prefix the server's path is the local one, so the open itself can be seen.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("f.txt"), "one\ntwo needle\n").unwrap();
    let install = tempfile::tempdir().unwrap();
    let (r, _h) = vr_remote::testkit::remote(install.path());
    let fs = vr_remote::fs::RemoteFs::new(r.clone());
    // The server opens the folder, as a connect does.
    fs.open_root(&root).expect("the server opens the folder");
    let mut app = crate::app_tests::empty_app();
    crate::app_tests::ssh_place(&mut app, "devbox", r, fs, vec![root.clone()]);
    type_query(&mut app, "needle");
    wait_done(&mut app);
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Enter));
    jobs_done(&mut app);
    let shown = crate::slash_tests::notices(&app);
    let path: &Path = app
        .active_doc()
        .and_then(|d| d.path.as_deref())
        .unwrap_or_else(|| panic!("no tab opened: {shown}"));
    assert_eq!(path, root.join("f.txt"));
}

#[test]
fn remote_search_a_hit_that_cannot_open_shows_its_name_sanitized() {
    // The decoy folder has no such file locally, so the open fails and names the path.
    let (mut app, _fx) = window(&[], &[("a\u{1b}[2Jb\u{202e}.txt", b"needle\n")]);
    type_query(&mut app, "needle");
    wait_done(&mut app);
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Enter));
    let shown = crate::slash_tests::notices(&app);
    assert!(!shown.is_empty(), "the failed open says so");
    assert!(
        !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
        "{shown:?}"
    );
}

#[test]
fn remote_search_a_folder_scope_with_dot_dot_is_refused() {
    let (app, fx) = window(&[], &[]);
    let place = app.active_place();
    let inside = |p: &Path| crate::commands::search::in_workspace_at(&app, place, p);
    assert!(inside(&fx.local.join("sub")));
    assert!(!inside(&fx.local.join("../x")));
    assert!(!inside(&fx.local.join("sub/../../x")));
}

/// A search over a server folder whose one file holds a tab inside the match; the first hit is
/// selected in the list. `late` holds the file's open job so the open lands after the key.
type HitWindow = (App, PlaceId, PathBuf, Box<dyn std::any::Any>);

fn hit_window(late: bool) -> HitWindow {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("f.txt"), "ab needle\tend xyz\n").unwrap();
    let install = tempfile::tempdir().unwrap();
    let (r, h) = vr_remote::testkit::remote(install.path());
    let fs = vr_remote::fs::RemoteFs::new(r.clone());
    // The server opens the folder, as a connect does.
    fs.open_root(&root).expect("the server opens the folder");
    let mut app = crate::app_tests::empty_app();
    crate::app_tests::ssh_place(&mut app, "devbox", r, fs, vec![root.clone()]);
    // The match holds a tab, which the display filter widens to spaces.
    type_query(&mut app, "/needle\\tend/");
    wait_done(&mut app);
    let m = &app.search.groups[0].matches[0];
    assert!(m.match_range.1 - m.match_range.0 > "needle\tend".chars().count());
    let place = app.search.groups[0].place;
    let path = app.search.groups[0].matches[0].path.clone();
    if late {
        crate::place_jobs::hold(&mut app, vec![At::new(place, path.clone())]);
    }
    app.handle_key(key(KeyCode::Down));
    (app, place, path, Box::new((tmp, install, h)))
}

fn selected_text(app: &App) -> String {
    let doc = app.active_doc().unwrap();
    let sel = doc.buffer.selection().primary();
    doc.buffer
        .text()
        .slice(sel.anchor.min(sel.head)..sel.anchor.max(sel.head))
        .to_string()
}

#[test]
fn remote_search_opening_a_hit_selects_the_real_match_not_the_sanitized_width() {
    let (mut app, _, _, _guard) = hit_window(false);
    app.handle_key(key(KeyCode::Enter));
    jobs_done(&mut app);
    assert_eq!(selected_text(&app), "needle\tend");
}

#[test]
fn remote_search_a_late_open_of_a_hit_selects_the_real_match() {
    let (mut app, place, path, _guard) = hit_window(true);
    app.handle_key(key(KeyCode::Enter));
    // The open is still on its way: the late path really runs.
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    assert!(crate::place_jobs::pending(&app) > 0);
    jobs_done(&mut app);
    assert!(crate::commands::search::tab_of(&app, place, &path).is_some());
    assert_eq!(selected_text(&app), "needle\tend");
}

#[test]
fn remote_search_a_late_open_leaves_the_cursor_when_the_user_went_to_another_tab() {
    let (mut app, place, path, _guard) = hit_window(true);
    // A tab of the user's own is open when the hit is asked for.
    let other = tempfile::tempdir().unwrap();
    let f = other.path().join("o.txt");
    std::fs::write(&f, "other text\n").unwrap();
    app.open_path(&f).unwrap();
    app.handle_key(key(KeyCode::Enter));
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    // The user opens a second tab, then comes back, before the answer arrives.
    let f2 = other.path().join("p.txt");
    std::fs::write(&f2, "more\n").unwrap();
    app.open_path(&f2).unwrap();
    app.set_active(0);
    jobs_done(&mut app);
    let i = crate::commands::search::tab_of(&app, place, &path).expect("the tab landed");
    let sel = app.docs[i].buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (0, 0));
}

#[test]
fn remote_search_a_late_open_leaves_the_cursor_when_the_user_moved_the_cursor() {
    let (mut app, place, path, _guard) = hit_window(true);
    let other = tempfile::tempdir().unwrap();
    let f = other.path().join("o.txt");
    std::fs::write(&f, "other text\n").unwrap();
    app.open_path(&f).unwrap();
    app.handle_key(key(KeyCode::Enter));
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    app.active_doc_mut()
        .unwrap()
        .buffer
        .set_selection(vr_core::Selection::single(3, 3));
    jobs_done(&mut app);
    let i = crate::commands::search::tab_of(&app, place, &path).expect("the tab landed");
    let sel = app.docs[i].buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (0, 0));
}

#[test]
fn remote_search_a_late_open_into_an_empty_editor_selects_after_earlier_tab_switches() {
    let (mut app, place, path, _guard) = hit_window(true);
    // Earlier in the session the user switched tabs several times, then closed them all.
    let other = tempfile::tempdir().unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        let f = other.path().join(name);
        std::fs::write(&f, "same\n").unwrap();
        app.open_path(&f).unwrap();
    }
    while !app.docs.is_empty() {
        app.close_doc(0);
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    jobs_done(&mut app);
    assert_eq!(selected_text(&app), "needle\tend");
}

#[test]
fn remote_search_a_late_open_leaves_the_cursor_when_a_tab_before_the_active_one_was_closed() {
    let (mut app, place, path, _guard) = hit_window(true);
    let other = tempfile::tempdir().unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        let f = other.path().join(name);
        std::fs::write(&f, "same\n").unwrap();
        app.open_path(&f).unwrap();
    }
    app.set_active(1);
    app.handle_key(key(KeyCode::Enter));
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    // The closed tab shifts the indexes: the marked index now holds another, alike tab.
    app.close_doc(0);
    jobs_done(&mut app);
    let i = crate::commands::search::tab_of(&app, place, &path).expect("the tab landed");
    let sel = app.docs[i].buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (0, 0));
}

#[test]
fn remote_search_esc_cancels_a_running_remote_search() {
    let (mut app, _fx) = window(&[], &[("a.txt", b"needle\n")]);
    type_query(&mut app, "needle");
    // Nothing was drained yet, so the run is still the app's running search.
    let cancel = app.search.run.as_ref().expect("running").cancel.clone();
    app.handle_key(key(KeyCode::Esc));
    assert!(
        cancel.load(std::sync::atomic::Ordering::SeqCst),
        "Esc set the cancel flag"
    );
    assert!(!app.search.running());
}

// ---- search per place (plan ssh-ws S7) ------------------------------------------------------

use vr_core::place::{At, PlaceId};

/// Folder `W` holds `local_files` on this disk (the decoy) and `remote_files` on the server,
/// which serves the same path string through a real `RemoteFs`, so only a server read sees
/// the server's bytes: a LOCAL window on `W` with a live SSH place `bob@devbox` whose folder
/// is `W`. Returns the SSH place.
fn two_places(
    local_files: &[(&str, &str)],
    remote_files: &[(&str, &[u8])],
) -> (App, PlaceId, Fixture) {
    use crate::places::{Live, SshState, SshWorkspace};
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let local = base.join("ws");
    let prefix = base.join("srv");
    let remote = prefix.join(local.strip_prefix("/").unwrap());
    for dir in [&local, &remote] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (name, body) in local_files {
        std::fs::write(local.join(name), body).unwrap();
    }
    for (name, body) in remote_files {
        std::fs::write(remote.join(name), body).unwrap();
    }
    let install = tempfile::tempdir().unwrap();
    let (r, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let rfs = vr_remote::fs::RemoteFs::new(r.clone());
    assert_eq!(rfs.open_root(&local).unwrap(), local);
    let (mut app, _) = test_app(&local);
    let place = {
        let id = app.places.reserve_id();
        let fs = vr_fs::PlaceFs::remote(id, std::sync::Arc::new(rfs)).expect("a server fs");
        let live = Live {
            remote: r,
            fs,
            server: None,
            link: None,
            life: None,
        };
        let mut ws = SshWorkspace::new(
            id,
            "bob@devbox",
            "devbox",
            [0; 16],
            SshState::Live(Box::new(live)),
        );
        ws.ws.add_checked(local.clone()).unwrap();
        app.places.insert(ws).unwrap()
    };
    assert!(!place.is_local());
    (
        app,
        place,
        Fixture {
            _tmp: tmp,
            _install: install,
            _handle: handle,
            local,
            remote,
        },
    )
}

/// A tab of this machine's file `p`, active with the editor focused.
fn local_tab(app: &mut App, p: &Path) -> usize {
    let doc = vr_core::Document::open_local(&crate::workspace::test_local(p), u64::MAX).unwrap();
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        place: PlaceId::LOCAL,
        ..Default::default()
    });
    let i = app.docs.len() - 1;
    app.set_active(i);
    app.focus = crate::app::Focus::Editor;
    i
}

/// Runs the loop's background work until no place job is pending (a server open slower than
/// the job wait answers later); false after 10 s.
fn settle_jobs(app: &mut App) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while crate::place_jobs::pending(app) > 0 {
        if Instant::now() > deadline {
            return false;
        }
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn active_text(app: &App) -> String {
    app.active_doc().unwrap().buffer.text().to_string()
}

/// AC-S2 / SEC-S2 in a LOCAL window: with an SSH place active the search walks that place's
/// server, its rows keep the place (`At`) and carry its target; opened after the focus moved
/// to this machine's tab of the same path, a row opens the server's file in a tab of its own
/// place and leaves the local tab and the decoy as they were.
#[test]
fn remote_search_ssh_place_searches_its_server_and_opens_there() {
    let (mut app, ssh, fx) = two_places(
        &[("a.txt", "needle decoy\n")],
        &[("a.txt", b"needle server\n")],
    );
    let path = fx.local.join("a.txt");
    // No document: the active place is the one focused last.
    app.places.last = ssh;
    type_query(&mut app, "needle");
    assert_eq!(app.search.place, ssh);
    wait_done(&mut app);
    let shown = crate::slash_tests::notices(&app);
    assert_eq!(app.search.groups.len(), 1, "{shown}");
    assert_eq!(app.search.groups[0].at(), At::new(ssh, path.clone()));
    assert_eq!(app.search.groups[0].matches[0].line_text, "needle server");
    let mut t = Terminal::new(TestBackend::new(100, 24)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    let drawn: String = t
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(drawn.contains("bob@devbox: a.txt"), "{drawn}");

    let l = local_tab(&mut app, &path);
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    crate::app_tests::run(&mut app, "search.next_result");
    assert!(settle_jobs(&mut app));
    let s = app.active;
    assert_ne!(s, l, "{}", crate::slash_tests::notices(&app));
    assert_eq!(app.views[s].place, ssh);
    assert_eq!(active_text(&app), "needle server\n");
    assert_eq!(app.docs[l].buffer.text().to_string(), "needle decoy\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "needle decoy\n");
    // Again from the local tab: the row's place's tab is found, no third tab.
    app.set_active(l);
    crate::app_tests::run(&mut app, "search.next_result");
    assert!(settle_jobs(&mut app));
    assert_eq!((app.active, app.docs.len()), (s, 2));
}

// ---- adopted from QC S7 ---------------------------------------------------------------------

fn count(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

/// Every match row as (row place, line text).
fn placed_hits(app: &App) -> Vec<(PlaceId, String)> {
    app.search
        .groups
        .iter()
        .flat_map(|g| {
            g.matches
                .iter()
                .map(move |m| (g.at().place(), m.line_text.clone()))
        })
        .collect()
}

/// AC-S2: the active place decides the scope. A LOCAL tab active (although the SSH place was
/// focused last) finds only this disk's files; the SSH place active finds only the server's
/// file (no decoy, no local-only file); its row, opened while a LOCAL tab of the same path is
/// focused, opens the server's file in a tab of the SSH place and leaves the local tab and the
/// local file as they were.
#[test]
fn remote_search_ssh_active_finds_only_server_and_opens_server_file() {
    let (mut app, ssh, fx) = two_places(
        &[
            ("a.txt", "needle LOCALDECOY\n"),
            ("only_local.txt", "needle onlylocal\n"),
        ],
        &[("a.txt", b"needle SERVERCONTENT\n")],
    );
    let path = fx.local.join("a.txt");
    local_tab(&mut app, &path);
    app.places.last = ssh;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    type_query(&mut app, "needle");
    wait_done(&mut app);
    let hits = placed_hits(&app);
    assert!(hits.iter().all(|(p, _)| *p == PlaceId::LOCAL), "{hits:?}");
    assert!(
        hits.iter().all(|(_, t)| !t.contains("SERVERCONTENT")),
        "{hits:?}"
    );
    assert!(
        hits.iter().any(|(_, t)| t.contains("LOCALDECOY")),
        "{hits:?}"
    );

    // The SSH place focused last with no document tab.
    app.docs.clear();
    app.views.clear();
    app.places.last = ssh;
    assert_eq!(app.active_place(), ssh);
    type_query(&mut app, "needle");
    assert_eq!(app.search.place, ssh);
    wait_done(&mut app);
    let hits = placed_hits(&app);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].0, ssh);
    assert!(hits[0].1.contains("SERVERCONTENT"), "{hits:?}");

    let l = local_tab(&mut app, &path);
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    crate::app_tests::run(&mut app, "search.next_result");
    assert!(settle_jobs(&mut app));
    assert_ne!(app.active, l);
    assert_eq!(app.views[app.active].place, ssh);
    assert!(active_text(&app).contains("SERVERCONTENT"));
    assert_eq!(app.docs[l].buffer.text().to_string(), "needle LOCALDECOY\n");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "needle LOCALDECOY\n"
    );
}

/// SEC-S2: Replace on a server place's results is refused with exactly one notice; no
/// preview, `apply` does nothing, no tab opens, and neither the local nor the server file
/// changes (bytes and mtimes).
#[test]
fn remote_search_replace_on_server_results_refused_once_writes_nothing() {
    let (mut app, ssh, fx) = two_places(
        &[("a.txt", "needle LOCALDECOY\n")],
        &[("a.txt", b"needle SERVERCONTENT\n")],
    );
    app.places.last = ssh;
    type_query(&mut app, "needle");
    wait_done(&mut app);
    assert_eq!(app.search.groups.len(), 1);
    assert_eq!(app.search.groups[0].at().place(), ssh);
    let (loc, srv) = (fx.local.join("a.txt"), fx.remote.join("a.txt"));
    let state = || {
        let mtime = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        (
            std::fs::read(&loc).unwrap(),
            std::fs::read(&srv).unwrap(),
            mtime(&loc),
            mtime(&srv),
        )
    };
    let before = state();
    let n0 = count(&crate::slash_tests::notices(&app), "cannot be replaced");
    app.search.replace_mode = true;
    app.search.replace.set("REPLACED");
    app.search.field = crate::commands::search::Field::Replace;
    app.focus = crate::app::Focus::Search;
    app.handle_key(key(KeyCode::Enter));
    assert!(app.search.preview.is_none());
    let n = crate::slash_tests::notices(&app);
    assert_eq!(count(&n, "cannot be replaced") - n0, 1, "{n}");
    crate::commands::search::apply(&mut app);
    assert!(app.docs.is_empty());
    assert_eq!(state(), before);
}

/// SEC-S2: a search on an SSH place that is not connected is refused with one notice and
/// lists nothing; it is never run on this disk. (QC proved the zero local reads with strace
/// around this call; the plain test keeps the assertions that need no tracer.)
#[test]
fn remote_search_disconnected_ssh_place_one_notice_no_results() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("a.txt"), "needle LOCALDECOY\n").unwrap();
    let (mut app, _) = test_app(&root);
    let ssh = app.places.test_add("bob@devbox");
    // A place that dropped keeps its folders (only its link is gone).
    let ws = &mut app.places.ssh_mut(ssh).unwrap().ws;
    ws.add_checked(PathBuf::from("/srv/w")).unwrap();
    app.places.last = ssh;
    assert_eq!(app.active_place(), ssh);
    type_query(&mut app, "needle");
    wait_done(&mut app);
    let n = crate::slash_tests::notices(&app);
    assert!(app.search.groups.is_empty());
    assert_eq!(
        count(&n, "is not connected; nothing was searched"),
        1,
        "{n}"
    );
    assert!(!app.search.running());
    assert_eq!(app.search.place, ssh);
}
