# LT-SEARCH-SEL select the match when a late server open lands on a still-active untouched tab

Worktree `.worktrees/lt-search-sel`, branch `team/lt-search-sel` from master 7a7be4b8. Developer sonnet. No code changed yet.

## Paused
- 00:33 paused by the user. Finished: analysis only. Late path is `open_match` (commands/search.rs) `Ok(false)` returning without a selection; a late open lands through `open_at_then`'s `done` closure (place_jobs.rs, not edited); `finish_open` / `add_doc_at` always activate the landed tab; the late path is forced in tests with `place_jobs::hold(app, vec![At::new(place, path)])` (cfg(test)), so place_jobs.rs needs no change.
- Next: (1) splice the drafted tests below into remote_search_tests.rs in place of the old test; (2) red run via run-heavy; (3) add an `App.tab_switches` counter incremented in `App::set_active` when the index changes (app.rs — outside the brief's two files, not forbidden; leader to allow it in the resumed brief); (4) split the selection out of `open_match` into `select_match`; (5) `open_result_then` with a `done` that selects only when the counter moved by at most 1 since the open and the landed doc is unmodified with its cursor at 0; (6) rewrite the doc at search.rs ~1174; (7) remote_search tests + clippy + rustfmt, notes, commit.
- Drafted tests (not applied):

```rust
/// A search over a server folder whose one file holds a tab inside the match; the first hit is
/// selected in the list. `late` holds the file's open job so the open lands after the key.
fn hit_window(late: bool) -> (App, PlaceId, PathBuf, tempfile::TempDir, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("f.txt"), "ab needle\tend xyz\n").unwrap();
    let install = tempfile::tempdir().unwrap();
    let (r, _h) = vr_remote::testkit::remote(install.path());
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
    (app, place, path, tmp, install)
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
    let (mut app, ..) = hit_window(false);
    app.handle_key(key(KeyCode::Enter));
    jobs_done(&mut app);
    assert_eq!(selected_text(&app), "needle\tend");
}

#[test]
fn remote_search_a_late_open_of_a_hit_selects_the_real_match() {
    let (mut app, place, path, ..) = hit_window(true);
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
    let (mut app, place, path, ..) = hit_window(true);
    app.handle_key(key(KeyCode::Enter));
    assert!(crate::commands::search::tab_of(&app, place, &path).is_none());
    // The user opens another tab before the answer comes.
    let other = tempfile::tempdir().unwrap();
    let f = other.path().join("o.txt");
    std::fs::write(&f, "other\n").unwrap();
    app.open_path(&f).unwrap();
    jobs_done(&mut app);
    let i = crate::commands::search::tab_of(&app, place, &path).expect("the tab landed");
    let sel = app.docs[i].buffer.selection().primary();
    assert_eq!((sel.anchor, sel.head), (0, 0));
}

```
