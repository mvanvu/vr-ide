//! The changes review: list, diff tab, Keep and Revert (`crate::changes`). Temp repos come
//! from the git tests' hermetic fixture; the trash is a `vr_fs::FakeTrash`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_git::{DiffKind, FileStatus};

use crate::app::{App, Focus, NoticeLevel};
use crate::changes::{self, DIFF_TITLE, Line};
use crate::commands::CmdArgs;
use crate::git_tests::{Fixture, single, wait};

/// An app on the fixture's repo with a recovery folder and a fake trash under `f.base`.
fn review_app(f: &Fixture) -> App {
    let mut app = single(f, &f.dir);
    app.recovery_dir = Some(f.base.join("recovery"));
    app.trash = Box::new(vr_fs::FakeTrash::new(f.base.join("trash")));
    open_list(&mut app);
    app
}

/// Shows the list and waits until every folder's part of it arrived.
fn open_list(app: &mut App) {
    app.run_command("changes.review", CmdArgs::None);
    settle(app);
}

/// Ticks until no answer is pending and no folder is still loading.
fn settle(app: &mut App) {
    wait(app, "the changes list", |a| {
        !a.changes.busy() && !a.changes.lines.contains(&Line::Loading)
    });
}

/// Asks the list again and waits for the answer.
fn refresh(app: &mut App) {
    changes::refresh(app);
    settle(app);
}

/// The list as `letter path` rows.
fn rows(app: &App) -> Vec<String> {
    app.changes
        .lines
        .iter()
        .filter_map(|l| match l {
            Line::File(i) => {
                let c = &app.changes.changes[*i];
                Some(format!("{} {}", c.letter(), c.label()))
            }
            _ => None,
        })
        .collect()
}

/// Puts the list cursor on the row of `label`.
fn select(app: &mut App, label: &str) {
    let i = app
        .changes
        .lines
        .iter()
        .position(|l| matches!(l, Line::File(i) if app.changes.changes[*i].label() == label))
        .unwrap_or_else(|| panic!("no row {label}: {:?}", rows(app)));
    app.changes.cursor = i;
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// `r` on the row of `label`, then the dialog's Revert button, then waits for the answer.
fn revert_row(app: &mut App, label: &str) {
    select(app, label);
    app.focus = Focus::Changes;
    press(app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "r asks first");
    press(app, KeyCode::Left);
    press(app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    settle(app);
}

/// Every file under the recovery folder, with its bytes.
fn copies(app: &App) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(app.recovery_dir.as_deref().unwrap(), &mut out);
    out
}

fn texts(app: &App, level: NoticeLevel) -> Vec<String> {
    app.notices
        .iter()
        .filter(|n| n.level == level)
        .map(|n| n.text.clone())
        .collect()
}

/// A repo with `a.txt` committed as `one\ntwo\nthree\n`.
fn repo() -> Fixture {
    let f = Fixture::new();
    f.commit("a.txt", "one\ntwo\nthree\n", "first");
    f
}

#[test]
fn every_status_letter_is_listed() {
    let f = Fixture::new();
    for n in ["m.txt", "d.txt", "r.txt"] {
        f.write(n, &format!("{n}\n"));
    }
    f.git(&["add", "."]);
    f.git(&["commit", "-q", "-m", "base"]);
    f.write("m.txt", "changed\n");
    std::fs::remove_file(f.dir.join("d.txt")).unwrap();
    f.git(&["mv", "r.txt", "r2.txt"]);
    f.write("a.txt", "added\n");
    f.git(&["add", "a.txt"]);
    f.write("u.txt", "untracked\n");
    let app = review_app(&f);
    let mut got = rows(&app);
    got.sort();
    assert_eq!(
        got,
        [
            "A a.txt",
            "D d.txt",
            "M m.txt",
            "R r.txt → r2.txt",
            "U u.txt"
        ],
        "{got:?}"
    );
    assert_eq!(app.focus, Focus::Changes);
}

#[test]
fn review_key_opens_the_list_and_again_goes_back() {
    let f = repo();
    let mut app = review_app(&f);
    assert!(app.changes.shown);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.changes.lines, [Line::NoChanges]);
    app.run_command("changes.review", CmdArgs::None);
    assert!(!app.changes.shown);
    assert_ne!(app.focus, Focus::Changes);
    // The explorer takes the side column back.
    app.run_command("changes.review", CmdArgs::None);
    app.run_command("explorer.toggle_focus", CmdArgs::None);
    assert!(!app.changes.shown);
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
}

#[test]
fn enter_opens_the_diff_with_line_kinds() {
    let f = repo();
    f.write("a.txt", "one\nTWO\nthree\n");
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    let view = &app.views[app.active];
    assert_eq!(view.title, Some(DIFF_TITLE));
    let text = app.active_doc().unwrap().buffer.text().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("M  a.txt"), "{text}");
    assert!(
        lines[0].contains("k keep") && lines[0].contains("r revert"),
        "{text}"
    );
    assert_eq!(
        &lines[1..],
        ["@@ -1,3 +1,3 @@", " one", "-two", "+TWO", " three"]
    );
    let kinds = &app.changes.diff.as_ref().unwrap().kinds;
    assert_eq!(
        kinds.as_slice(),
        [
            None,
            Some(DiffKind::Hunk),
            Some(DiffKind::Context),
            Some(DiffKind::Removed),
            Some(DiffKind::Added),
            Some(DiffKind::Context),
        ]
    );
    // The tab is named after the file; added and removed rows get their backgrounds.
    let t = crate::git_tests::draw(&mut app, 60, 12);
    let tabs = crate::git_tests::row(&t, 0);
    assert!(tabs.contains("± a.txt"), "{tabs}");
    let theme = crate::theme::Theme::default();
    let buf = t.backend().buffer();
    let bg_of = |needle: &str| {
        let y = (0..buf.area.height)
            .find(|&y| crate::git_tests::row(&t, y).contains(needle))
            .unwrap_or_else(|| panic!("no row {needle}"));
        let x = buf.area.width - 2;
        buf[(x, y)].bg
    };
    assert_eq!(bg_of("+TWO"), theme.diff_added_bg);
    assert_eq!(bg_of("-two"), theme.diff_removed_bg);
}

#[test]
fn only_the_latest_diff_is_shown() {
    let f = repo();
    f.commit("b.txt", "bee\n", "second");
    f.write("a.txt", "A\n");
    f.write("b.txt", "B\n");
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    changes::open(&mut app);
    select(&mut app, "b.txt");
    changes::open(&mut app);
    settle(&mut app);
    let diff = app.changes.diff.as_ref().unwrap();
    assert_eq!(diff.change.label(), "b.txt");
    let text = app.active_doc().unwrap().buffer.text().to_string();
    assert!(text.contains("+B") && !text.contains("+A"), "{text}");
    assert_eq!(
        app.views
            .iter()
            .filter(|v| v.title == Some(DIFF_TITLE))
            .count(),
        1
    );
}

#[test]
fn keep_hides_until_the_content_changes() {
    let f = repo();
    f.write("a.txt", "kept\n");
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert!(rows(&app).is_empty(), "{:?}", rows(&app));
    refresh(&mut app);
    assert!(
        rows(&app).is_empty(),
        "same content stays hidden: {:?}",
        rows(&app)
    );
    f.write("a.txt", "kept, then changed again\n");
    refresh(&mut app);
    assert_eq!(rows(&app), ["M a.txt"]);
    assert_eq!(app.changes.kept_count(), 0);
}

#[test]
fn revert_of_a_modified_file_writes_head_and_keeps_a_recovery_copy() {
    let f = repo();
    f.write("a.txt", "mine\n");
    f.git(&["add", "a.txt"]);
    f.write("a.txt", "mine, more\n");
    let mut app = review_app(&f);
    revert_row(&mut app, "a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    let kept = copies(&app);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].1, b"mine, more\n");
    let info = texts(&app, NoticeLevel::Info).join("\n");
    assert!(info.contains(&kept[0].0.display().to_string()), "{info}");
    // The index is not touched: the staged change stays staged.
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "a.txt\n");
}

#[test]
fn revert_of_a_deleted_file_brings_it_back() {
    let f = repo();
    std::fs::remove_file(f.dir.join("a.txt")).unwrap();
    let mut app = review_app(&f);
    assert_eq!(rows(&app), ["D a.txt"]);
    revert_row(&mut app, "a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(texts(&app, NoticeLevel::Warning).is_empty());
}

#[test]
fn revert_of_a_rename_restores_the_old_name() {
    let f = repo();
    f.git(&["mv", "a.txt", "b.txt"]);
    f.write("b.txt", "renamed and edited\n");
    let mut app = review_app(&f);
    revert_row(&mut app, "a.txt → b.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    let kept: Vec<Vec<u8>> = copies(&app).into_iter().map(|c| c.1).collect();
    assert!(kept.contains(&b"renamed and edited\n".to_vec()), "{kept:?}");
}

#[test]
fn untracked_revert_goes_to_the_trash() {
    let f = repo();
    let u = f.write("u.txt", "scratch\n");
    let a = f.write("n.txt", "new\n");
    f.git(&["add", "n.txt"]);
    let mut app = review_app(&f);
    revert_row(&mut app, "u.txt");
    revert_row(&mut app, "n.txt");
    assert!(!u.exists() && !a.exists());
    let trash = f.base.join("trash");
    let held: Vec<_> = std::fs::read_dir(&trash).unwrap().flatten().collect();
    assert_eq!(held.len(), 2, "both moved to the trash, never unlinked");
    assert_eq!(copies(&app).len(), 2);
}

#[test]
fn cancel_changes_nothing() {
    let f = repo();
    f.write("a.txt", "mine\n");
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    changes::revert(&mut app);
    assert!(app.dialog.is_some());
    press(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "mine\n"
    );
    assert!(copies(&app).is_empty());
    assert_eq!(rows(&app), ["M a.txt"]);
}

#[test]
fn revert_refuses_when_the_status_changed_since_the_list_was_drawn() {
    let f = repo();
    f.write("a.txt", "mine\n");
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    let change = app.changes.selected().unwrap().clone();
    assert_eq!(change.status, FileStatus::Modified);
    // Committed in a terminal after the list was drawn: the row is stale.
    f.git(&["commit", "-q", "-am", "mine"]);
    changes::answer_revert(&mut app, change);
    settle(&mut app);
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "mine\n"
    );
    assert!(copies(&app).is_empty());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn revert_refused_by_safe_save_leaves_everything_as_it_was() {
    let f = repo();
    f.write("a.txt", "mine\n");
    let mut app = review_app(&f);
    app.changes.before_write = Some(Arc::new(|p: &Path| {
        std::fs::write(p, "another writer\n").unwrap();
    }));
    revert_row(&mut app, "a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "another writer\n"
    );
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn revert_without_a_recovery_copy_writes_nothing() {
    let f = repo();
    f.write("a.txt", "mine\n");
    let u = f.write("u.txt", "scratch\n");
    let mut app = review_app(&f);
    let plain = f.base.join("plain");
    std::fs::write(&plain, "").unwrap();
    app.recovery_dir = Some(plain.join("recovery"));
    revert_row(&mut app, "a.txt");
    revert_row(&mut app, "u.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "mine\n"
    );
    assert!(u.exists());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 2);
}

#[test]
fn second_revert_while_one_runs_is_refused() {
    let f = repo();
    f.write("a.txt", "mine\n");
    let mut app = review_app(&f);
    let (tx, rx) = mpsc::channel::<()>();
    let rx = Mutex::new(rx);
    app.changes.before_write = Some(Arc::new(move |_: &Path| {
        let _ = rx.lock().unwrap().recv();
    }));
    select(&mut app, "a.txt");
    let change = app.changes.selected().unwrap().clone();
    changes::answer_revert(&mut app, change.clone());
    changes::answer_revert(&mut app, change.clone());
    changes::revert(&mut app);
    assert!(app.dialog.is_none(), "no second question while one runs");
    assert_eq!(texts(&app, NoticeLevel::Info).len(), 2);
    tx.send(()).unwrap();
    settle(&mut app);
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert_eq!(copies(&app).len(), 1);
}

#[test]
fn binary_file_shows_binary_and_reverts() {
    let f = Fixture::new();
    let bytes: Vec<u8> = vec![0, 1, 2, 0xff, 0, b'\n', 7];
    std::fs::write(f.dir.join("b.bin"), &bytes).unwrap();
    f.git(&["add", "b.bin"]);
    f.git(&["commit", "-q", "-m", "bin"]);
    std::fs::write(f.dir.join("b.bin"), [0u8, 9, 9]).unwrap();
    let mut app = review_app(&f);
    select(&mut app, "b.bin");
    changes::open(&mut app);
    settle(&mut app);
    let text = app.active_doc().unwrap().buffer.text().to_string();
    assert!(text.contains("binary file"), "{text}");
    revert_row(&mut app, "b.bin");
    assert_eq!(std::fs::read(f.dir.join("b.bin")).unwrap(), bytes);
    assert_eq!(copies(&app)[0].1, [0u8, 9, 9]);
}

#[test]
fn filtered_file_identical_to_head_is_not_listed() {
    let f = Fixture::new();
    f.commit("a.txt", "ABC\n", "upper");
    f.commit(".gitattributes", "a.txt filter=low\n", "attr");
    f.git(&["config", "filter.low.clean", "tr A-Z a-z"]);
    // Rewritten with the same bytes. git run by the user would clean it to "abc" and call it
    // modified; vr-git blanks filter programs, so it compares the bytes and lists nothing.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    f.write("a.txt", "ABC\n");
    let app = review_app(&f);
    assert!(rows(&app).is_empty(), "{:?}", rows(&app));
    assert_eq!(app.changes.lines, [Line::NoChanges]);
}

#[test]
fn filtered_file_that_differs_is_refused() {
    let f = Fixture::new();
    f.commit("a.txt", "ABC\n", "upper");
    f.commit(".gitattributes", "a.txt filter=low\n", "attr");
    f.git(&["config", "filter.low.clean", "tr A-Z a-z"]);
    f.write("a.txt", "XYZ\n");
    let mut app = review_app(&f);
    revert_row(&mut app, "a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "XYZ\n"
    );
    assert!(copies(&app).is_empty());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn ssh_revert_writes_through_the_helper() {
    let f = repo();
    f.write("a.txt", "remote edit\n");
    let (mut app, _server, _runs, id) = crate::remote_git_tests::remote_single(&f.dir);
    app.recovery_dir = Some(f.base.join("recovery"));
    app.trash = Box::new(vr_fs::FakeTrash::new(f.base.join("trash")));
    open_list(&mut app);
    wait(&mut app, "the server's list", |a| {
        !a.changes.busy() && a.changes.changes.iter().any(|c| c.place == id)
    });
    revert_row(&mut app, "a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert_eq!(copies(&app)[0].1, b"remote edit\n");
    let held = std::fs::read_dir(f.base.join("trash")).map_or(0, |d| d.count());
    assert_eq!(held, 0, "a server file never goes to this machine's trash");
}
