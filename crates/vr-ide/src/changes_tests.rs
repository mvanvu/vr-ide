//! The changes review: list, diff tab, Keep and Revert (`crate::changes`). Temp repos come
//! from the git tests' hermetic fixture; the trash is a `vr_fs::FakeTrash`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::place::PlaceId;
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

/// LOCAL and an SSH place each have a repo at the same path: each section is listed by its own
/// place's git, so the SSH folder never reaches this machine's git.
#[test]
fn ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git() {
    let local = Fixture::new();
    local.commit("a.txt", "one\n", "l1");
    local.write("only-local.txt", "l\n");
    let srv = Fixture::new();
    srv.commit("a.txt", "one\n", "s1");
    srv.write("only-server.txt", "s\n");
    let (mut app, _server, id) = crate::remote_git_tests::same_path_places(&local, &srv);
    open_list(&mut app);
    let listed = |place: PlaceId| -> Vec<String> {
        app.changes
            .changes
            .iter()
            .filter(|c| c.place == place)
            .map(|c| c.rel.display().to_string())
            .collect()
    };
    assert_eq!(listed(PlaceId::LOCAL), ["only-local.txt"]);
    assert_eq!(listed(id), ["only-server.txt"]);
    assert!(
        !app.changes
            .lines
            .iter()
            .any(|l| matches!(l, Line::Failed(_)))
    );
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

fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn set_mode(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A repo with `run.sh` committed as an executable.
fn repo_with_script() -> Fixture {
    let f = repo();
    let p = f.write("run.sh", "echo hi\n");
    set_mode(&p, 0o755);
    f.git(&["add", "run.sh"]);
    f.git(&["commit", "-q", "-m", "script"]);
    f
}

#[test]
fn mode_only_change_is_reverted_not_hidden() {
    let f = repo();
    let a = f.dir.join("a.txt");
    set_mode(&a, 0o755);
    let mut app = review_app(&f);
    assert_eq!(rows(&app), ["M a.txt"]);
    revert_row(&mut app, "a.txt");
    assert_eq!(mode(&a) & 0o111, 0, "the exec bit is gone");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\ntwo\nthree\n");
    assert!(texts(&app, NoticeLevel::Warning).is_empty());
    assert_eq!(app.changes.kept_count(), 0, "never turned into a keep");
    assert!(rows(&app).is_empty(), "git agrees: {:?}", rows(&app));
}

#[test]
fn deleted_executable_comes_back_executable() {
    let f = repo_with_script();
    let p = f.dir.join("run.sh");
    std::fs::remove_file(&p).unwrap();
    let mut app = review_app(&f);
    revert_row(&mut app, "run.sh");
    assert_ne!(mode(&p) & 0o100, 0, "{:o}", mode(&p));
    assert!(rows(&app).is_empty(), "{:?}", rows(&app));
}

#[test]
fn deleted_filtered_file_is_refused() {
    let f = Fixture::new();
    f.commit("a.txt", "ABC\n", "upper");
    f.commit(".gitattributes", "a.txt filter=low\n", "attr");
    std::fs::remove_file(f.dir.join("a.txt")).unwrap();
    let mut app = review_app(&f);
    assert_eq!(rows(&app), ["D a.txt"]);
    revert_row(&mut app, "a.txt");
    assert!(
        !f.dir.join("a.txt").exists(),
        "no pointer or ciphertext written"
    );
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
    assert_eq!(rows(&app), ["D a.txt"]);
}

#[test]
fn symlinked_folder_is_never_written_through() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "head\n", "sub");
    f.commit("sub/b.txt", "head b\n", "sub b");
    let outside = f.base.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("b.txt"), "theirs\n").unwrap();
    std::fs::remove_dir_all(f.dir.join("sub")).unwrap();
    std::os::unix::fs::symlink(&outside, f.dir.join("sub")).unwrap();
    let mut app = review_app(&f);
    // git lists the link itself as a new file and the paths below it as deleted.
    assert_eq!(rows(&app), ["D sub/a.txt", "D sub/b.txt", "U sub"]);
    revert_row(&mut app, "sub/a.txt");
    revert_row(&mut app, "sub/b.txt");
    assert!(!outside.join("a.txt").exists(), "nothing made outside");
    assert_eq!(
        std::fs::read_to_string(outside.join("b.txt")).unwrap(),
        "theirs\n"
    );
    assert!(copies(&app).is_empty(), "nothing read from outside");
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 2);
}

#[test]
fn symlinked_folder_of_a_rename_is_never_written_through() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "head\n", "sub");
    f.git(&["mv", "sub/a.txt", "c.txt"]);
    let outside = f.base.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let _ = std::fs::remove_dir_all(f.dir.join("sub"));
    std::os::unix::fs::symlink(&outside, f.dir.join("sub")).unwrap();
    let mut app = review_app(&f);
    revert_row(&mut app, "sub/a.txt → c.txt");
    assert!(!outside.join("a.txt").exists());
    assert!(f.dir.join("c.txt").exists(), "the new path stays");
    assert!(copies(&app).is_empty());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn folder_swapped_for_a_link_after_the_check_is_never_written_through() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "head\n", "sub");
    std::fs::remove_file(f.dir.join("sub/a.txt")).unwrap();
    let outside = f.base.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let mut app = review_app(&f);
    let (sub, moved, out) = (f.dir.join("sub"), f.base.join("moved"), outside.clone());
    // After every check passed, `sub` becomes a link to a folder out of the work tree.
    app.changes.before_write = Some(Arc::new(move |_: &Path| {
        std::fs::rename(&sub, &moved).unwrap();
        std::os::unix::fs::symlink(&out, &sub).unwrap();
    }));
    revert_row(&mut app, "sub/a.txt");
    assert!(
        std::fs::read_dir(&outside).unwrap().next().is_none(),
        "nothing made outside, not even a temp file"
    );
    assert!(!f.base.join("moved/a.txt").exists());
    let warned = texts(&app, NoticeLevel::Warning);
    assert_eq!(warned.len(), 1);
    assert!(
        warned[0].contains("is under a linked folder or outside the repository"),
        "{warned:?}"
    );
}

#[test]
fn folder_swapped_for_a_file_after_the_check_is_left_to_git() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "head\n", "sub");
    std::fs::remove_file(f.dir.join("sub/a.txt")).unwrap();
    let mut app = review_app(&f);
    let sub = f.dir.join("sub");
    // After every check passed, a plain file takes the folder's place.
    app.changes.before_write = Some(Arc::new(move |_: &Path| {
        std::fs::remove_dir(&sub).unwrap();
        std::fs::write(&sub, "a file\n").unwrap();
    }));
    revert_row(&mut app, "sub/a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("sub")).unwrap(),
        "a file\n"
    );
    let warned = texts(&app, NoticeLevel::Warning);
    assert_eq!(warned.len(), 1);
    assert!(warned[0].contains("cannot be reverted here"), "{warned:?}");
}

#[test]
fn file_of_a_deleted_folder_comes_back() {
    let f = Fixture::new();
    f.commit("d/e/a.txt", "deep\n", "deep");
    std::fs::remove_dir_all(f.dir.join("d")).unwrap();
    let mut app = review_app(&f);
    revert_row(&mut app, "d/e/a.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("d/e/a.txt")).unwrap(),
        "deep\n"
    );
    assert!(texts(&app, NoticeLevel::Warning).is_empty());
}

#[test]
fn rename_whose_new_path_is_refused_writes_nothing() {
    let f = repo();
    f.git(&["mv", "a.txt", "b.txt"]);
    let big = "x".repeat(9 << 20);
    f.write("b.txt", &big);
    let mut app = review_app(&f);
    revert_row(&mut app, "a.txt → b.txt");
    assert!(
        !f.dir.join("a.txt").exists(),
        "the old path is not written first"
    );
    assert_eq!(std::fs::read_to_string(f.dir.join("b.txt")).unwrap(), big);
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn rename_whose_removal_fails_says_what_was_done() {
    let f = repo();
    f.git(&["mv", "a.txt", "b.txt"]);
    f.write("b.txt", "renamed and edited\n");
    let mut app = review_app(&f);
    let plain = f.base.join("plain");
    std::fs::write(&plain, "").unwrap();
    app.trash = Box::new(vr_fs::FakeTrash::new(plain.join("trash")));
    revert_row(&mut app, "a.txt → b.txt");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(f.dir.join("b.txt").exists());
    let warned = texts(&app, NoticeLevel::Warning);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("partly reverted"), "{warned:?}");
    assert!(warned[0].contains("b.txt"), "{warned:?}");
    assert!(!warned[0].contains("nothing was written"), "{warned:?}");
}

#[test]
fn untracked_file_written_after_the_copy_stays_out_of_the_trash() {
    let f = repo();
    let u = f.write("u.txt", "scratch\n");
    let mut app = review_app(&f);
    app.changes.before_write = Some(Arc::new(|p: &Path| {
        std::fs::write(p, "newer, longer\n").unwrap();
    }));
    revert_row(&mut app, "u.txt");
    assert_eq!(std::fs::read_to_string(&u).unwrap(), "newer, longer\n");
    let held = std::fs::read_dir(f.base.join("trash")).map_or(0, |d| d.count());
    assert_eq!(held, 0);
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn keep_whose_version_cannot_be_read_is_not_kept() {
    let f = repo();
    f.commit("d/a.txt", "head\n", "d");
    f.write("d/a.txt", "mine\n");
    let mut app = review_app(&f);
    let d = f.dir.join("d");
    set_mode(&d, 0o000);
    if std::fs::read_dir(&d).is_ok() {
        // Permissions do not hold for this user: nothing can make the version read fail.
        set_mode(&d, 0o755);
        return;
    }
    select(&mut app, "d/a.txt");
    app.focus = Focus::Changes;
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    set_mode(&d, 0o755);
    assert_eq!(rows(&app), ["M d/a.txt"]);
    assert_eq!(app.changes.kept_count(), 0);
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

/// An SSH place on the fixture's repo with the list shown and the server's rows in.
fn ssh_review(
    f: &Fixture,
) -> (
    App,
    crate::remote_git_tests::Server,
    vr_core::place::PlaceId,
) {
    let (mut app, server, _runs, id) = crate::remote_git_tests::remote_single(&f.dir);
    app.recovery_dir = Some(f.base.join("recovery"));
    app.trash = Box::new(vr_fs::FakeTrash::new(f.base.join("trash")));
    open_list(&mut app);
    wait(&mut app, "the server's list", |a| {
        !a.changes.busy() && a.changes.changes.iter().any(|c| c.place == id)
    });
    (app, server, id)
}

/// Names in `dir` that a server removal moved aside and left behind.
fn left_aside(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".vr-ide-revert-"))
        .collect()
}

#[test]
fn ssh_removal_keeps_a_write_made_before_the_delete() {
    let f = repo();
    let u = f.write("u.txt", "scratch\n");
    let (mut app, _server, _id) = ssh_review(&f);
    app.changes.before_delete = Some(Arc::new(|p: &Path| {
        std::fs::write(p, "newer\n").unwrap();
    }));
    revert_row(&mut app, "u.txt");
    assert_eq!(std::fs::read_to_string(&u).unwrap(), "newer\n");
    assert_eq!(copies(&app)[0].1, b"scratch\n");
    assert!(left_aside(&f.dir).is_empty(), "{:?}", left_aside(&f.dir));
}

#[test]
fn ssh_removal_of_a_file_that_changed_puts_it_back() {
    let f = repo();
    let u = f.write("u.txt", "scratch\n");
    let (mut app, _server, _id) = ssh_review(&f);
    app.changes.before_write = Some(Arc::new(|p: &Path| {
        std::fs::write(p, "newer\n").unwrap();
    }));
    revert_row(&mut app, "u.txt");
    assert_eq!(std::fs::read_to_string(&u).unwrap(), "newer\n");
    assert!(left_aside(&f.dir).is_empty(), "{:?}", left_aside(&f.dir));
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn ssh_diff_and_revert_reads_leave_the_open_tab_state_alone() {
    let f = repo();
    let a = f.dir.join("a.txt");
    f.write("a.txt", "remote edit\n");
    let (mut app, _server, id) = ssh_review(&f);
    let fs = app.places.fs(id).unwrap();
    let doc = fs
        .open_doc(
            &vr_core::place::At::new(id, &a),
            app.settings.max_highlight_bytes,
            false,
        )
        .unwrap();
    assert!(doc.highlight);
    app.add_doc(doc, &a);
    let i = app.active;
    app.views[i].place = id;
    // The diff read, then a revert that reads and is refused.
    select(&mut app, "a.txt");
    changes::open(&mut app);
    settle(&mut app);
    app.changes.before_write = Some(Arc::new(|p: &Path| {
        std::fs::write(p, "another writer\n").unwrap();
    }));
    revert_row(&mut app, "a.txt");
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
    // The state the tab shares with the server file is the one its own open left: a reload
    // keeps the highlight limit it was opened with.
    let at = vr_core::place::At::new(id, &a);
    fs.reload_doc(&at, &mut app.docs[i]).unwrap();
    let doc = &app.docs[i];
    assert_eq!(doc.buffer.text().to_string(), "another writer\n");
    assert!(doc.highlight, "the tab keeps its highlighting");
}

#[test]
fn ssh_revert_over_the_size_cap_is_refused() {
    let f = repo();
    let big = "y".repeat(9 << 20);
    f.write("a.txt", &big);
    let (mut app, _server, _id) = ssh_review(&f);
    revert_row(&mut app, "a.txt");
    assert_eq!(std::fs::read_to_string(f.dir.join("a.txt")).unwrap(), big);
    assert!(copies(&app).is_empty());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

#[test]
fn ssh_mode_changes_are_refused_with_a_notice() {
    let f = repo_with_script();
    std::fs::remove_file(f.dir.join("run.sh")).unwrap();
    set_mode(&f.dir.join("a.txt"), 0o755);
    let (mut app, _server, _id) = ssh_review(&f);
    revert_row(&mut app, "run.sh");
    revert_row(&mut app, "a.txt");
    assert!(
        !f.dir.join("run.sh").exists(),
        "never made without its exec bit"
    );
    let warned = texts(&app, NoticeLevel::Warning);
    assert_eq!(warned.len(), 2, "{warned:?}");
    assert!(warned.iter().all(|w| w.contains("file mode")), "{warned:?}");
    assert_eq!(app.changes.kept_count(), 0);
}

#[test]
fn ssh_symlinked_folder_is_refused() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "head\n", "sub");
    f.commit("other/keep.txt", "keep\n", "other");
    std::fs::remove_dir_all(f.dir.join("sub")).unwrap();
    std::os::unix::fs::symlink(f.dir.join("other"), f.dir.join("sub")).unwrap();
    let (mut app, _server, _id) = ssh_review(&f);
    revert_row(&mut app, "sub/a.txt");
    assert!(!f.dir.join("other/a.txt").exists());
    assert_eq!(texts(&app, NoticeLevel::Warning).len(), 1);
}

/// A repo with `a.txt`, `b.txt` and `c.txt` committed, each then edited.
fn three_edited() -> Fixture {
    let f = Fixture::new();
    for name in ["a.txt", "b.txt", "c.txt"] {
        f.commit(name, "head\n", name);
        f.write(name, "edited\n");
    }
    f
}

fn diff_tabs(app: &App) -> usize {
    app.views
        .iter()
        .filter(|v| v.title == Some(DIFF_TITLE))
        .count()
}

/// Opens the diff of `label` from the list: the diff tab gets the keys.
fn open_diff_of(app: &mut App, label: &str) {
    app.focus = Focus::Changes;
    select(app, label);
    press(app, KeyCode::Enter);
    settle(app);
    assert!(changes::diff_active(app));
}

/// `r` in the diff tab, then the dialog's Revert button, then waits for the answer.
fn revert_from_diff(app: &mut App) {
    press(app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "r asks first");
    press(app, KeyCode::Left);
    press(app, KeyCode::Enter);
    settle(app);
}

fn selected_label(app: &App) -> Option<String> {
    app.changes.selected().map(changes::Change::label)
}

#[test]
fn revert_from_the_diff_tab_gives_the_keys_back_to_the_list() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "b.txt");
    revert_from_diff(&mut app);
    assert_eq!(rows(&app), ["M a.txt", "M c.txt"]);
    assert_eq!(diff_tabs(&app), 0);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(
        selected_label(&app).as_deref(),
        Some("c.txt"),
        "the next row"
    );
    press(&mut app, KeyCode::Up);
    assert_eq!(selected_label(&app).as_deref(), Some("a.txt"));
    press(&mut app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "r works on the list again");
}

#[test]
fn revert_of_the_last_row_from_the_diff_tab_selects_the_row_before() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "c.txt");
    revert_from_diff(&mut app);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(selected_label(&app).as_deref(), Some("b.txt"));
}

#[test]
fn keep_closes_the_diff_tab_of_the_kept_file() {
    let f = three_edited();
    let mut app = review_app(&f);
    // From the diff tab: the tab closes and the list gets the keys, on the next row.
    open_diff_of(&mut app, "a.txt");
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(rows(&app), ["M b.txt", "M c.txt"]);
    assert_eq!(diff_tabs(&app), 0);
    assert!(app.changes.diff.is_none());
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(selected_label(&app).as_deref(), Some("b.txt"));
    // From the list, with that file's diff open behind it.
    open_diff_of(&mut app, "b.txt");
    app.focus = Focus::Changes;
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(diff_tabs(&app), 0);
    assert_eq!(app.focus, Focus::Changes);
}

#[test]
fn keep_of_another_file_leaves_the_diff_tab_open() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "a.txt");
    app.focus = Focus::Changes;
    select(&mut app, "c.txt");
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(rows(&app), ["M a.txt", "M b.txt"]);
    assert_eq!(diff_tabs(&app), 1);
    assert_eq!(app.focus, Focus::Changes);
}

/// A terminal tab (no process) in the shown panel.
fn fake_terminal(app: &mut App) {
    app.terminal.tabs.push(crate::terminal_tests::fake_tab(
        "sh",
        vr_term::TermStatus::Running,
    ));
    app.terminal.visible = true;
}

/// The diff of `label` asked from the list; the answer is not taken in yet.
fn ask_diff(app: &mut App, label: &str) {
    app.focus = Focus::Changes;
    select(app, label);
    press(app, KeyCode::Enter);
    assert!(app.changes.busy(), "the answer is still to come");
}

/// `k` and `r` typed where the keys are reach neither Keep nor Revert of the diff tab.
fn stray_keys_keep_and_revert_nothing(app: &mut App) {
    let before = rows(app);
    press(app, KeyCode::Char('k'));
    press(app, KeyCode::Char('r'));
    settle(app);
    assert_eq!(app.changes.kept_count(), 0);
    assert_eq!(rows(app), before);
    assert!(
        !app.dialog.as_ref().is_some_and(|d| matches!(
            d.action,
            crate::commands::dialog::DialogAction::ChangesRevert(_)
        )),
        "no Revert confirm"
    );
}

/// The terminal took the keys before the diff answer came: the answer fills the diff tab in
/// the background; the terminal and the active tab keep the keys.
fn late_answer_leaves_the_terminal_its_keys(app: &mut App, label: &str) {
    let tab = app.active;
    fake_terminal(app);
    ask_diff(app, label);
    app.focus = Focus::Terminal;
    settle(app);
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), label);
    assert_eq!(diff_tabs(app), 1, "filled in the background");
    assert_eq!(app.focus, Focus::Terminal);
    assert_eq!(app.active, tab, "the active tab stays");
    assert!(!changes::diff_active(app));
    stray_keys_keep_and_revert_nothing(app);
    assert_eq!(app.focus, Focus::Terminal);
}

#[test]
fn late_diff_answer_leaves_the_terminal_its_keys() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    late_answer_leaves_the_terminal_its_keys(&mut app, "a.txt");
    // A second late answer replaces the background tab's content, still without the keys.
    app.focus = Focus::Changes;
    ask_diff(&mut app, "b.txt");
    app.focus = Focus::Terminal;
    settle(&mut app);
    assert_eq!(diff_tabs(&app), 1);
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), "b.txt");
    assert_eq!(app.focus, Focus::Terminal);
}

#[test]
fn ssh_late_diff_answer_leaves_the_terminal_its_keys() {
    let f = repo();
    f.write("a.txt", "remote edit\n");
    let (mut app, _server, _id) = ssh_review(&f);
    late_answer_leaves_the_terminal_its_keys(&mut app, "a.txt");
}

#[test]
fn late_diff_answer_under_the_palette_stays_in_the_background() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    let tab = app.active;
    ask_diff(&mut app, "a.txt");
    crate::commands::palette::open(&mut app);
    settle(&mut app);
    assert_eq!(app.focus, Focus::Palette);
    assert!(app.palette.is_some());
    assert_eq!(app.active, tab);
    assert_eq!(diff_tabs(&app), 1);
    stray_keys_keep_and_revert_nothing(&mut app);
    assert!(app.palette.is_some(), "the keys went to the palette");
    // Closing the palette gives the keys back to the list it was opened from.
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.active, tab);
}

#[test]
fn late_diff_answer_under_a_dialog_stays_in_the_background() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    let tab = app.active;
    ask_diff(&mut app, "a.txt");
    select(&mut app, "b.txt");
    press(&mut app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "the Revert confirm of b.txt");
    settle(&mut app);
    assert!(app.dialog.is_some(), "the dialog stays");
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.active, tab);
    assert!(!changes::diff_active(&app));
    press(&mut app, KeyCode::Esc);
    assert!(app.dialog.is_none());
    assert_eq!(
        std::fs::read_to_string(f.dir.join("b.txt")).unwrap(),
        "edited\n"
    );
}

#[test]
fn diff_asked_with_no_input_since_comes_forward() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    app.focus = Focus::Editor;
    select(&mut app, "a.txt");
    // As from the palette: the keys are in the editor and stay there until the answer.
    app.run_command("changes.open", CmdArgs::None);
    settle(&mut app);
    assert!(changes::diff_active(&app));
    // A key typed in the editor before the answer: the answer stays in the background.
    app.set_active(0);
    app.focus = Focus::Editor;
    select(&mut app, "b.txt");
    app.run_command("changes.open", CmdArgs::None);
    let tab = app.active;
    press(&mut app, KeyCode::Right);
    settle(&mut app);
    assert_eq!(app.active, tab);
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), "b.txt");
}

#[test]
fn edit_in_the_diff_tab_names_the_tab_as_shown() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "a.txt");
    press(&mut app, KeyCode::Char('x'));
    let warned = texts(&app, NoticeLevel::Warning);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].starts_with("± a.txt:"), "{warned:?}");
    assert!(!warned[0].contains(DIFF_TITLE), "{warned:?}");
}

#[test]
fn focus_next_part_goes_to_the_changes_list_where_it_is_drawn() {
    let f = three_edited();
    let mut app = review_app(&f);
    // The explorer was shown before the list took its column.
    app.explorer.visible = true;
    app.open_path(&f.dir.join("c.txt")).unwrap();
    // Focus Next Part from the editor: the list, then back to the editor (no terminal).
    app.focus = Focus::Editor;
    app.run_command("focus.cycle", CmdArgs::None);
    assert_eq!(app.focus, Focus::Changes);
    app.run_command("focus.cycle", CmdArgs::None);
    assert_eq!(app.focus, Focus::Editor);
    // With a terminal: the list hands on to it.
    fake_terminal(&mut app);
    app.focus = Focus::Changes;
    app.run_command("focus.cycle", CmdArgs::None);
    assert_eq!(app.focus, Focus::Terminal);
}

/// The New Folder prompt's answer `name` in `dir`.
fn new_folder(app: &mut App, dir: &Path, name: &str) {
    crate::commands::explorer::answer_new(
        app,
        crate::ui::dialog::DialogWidget::Prompt(crate::ui::dialog::PromptDialog::new(
            "New", "name", "",
        )),
        dir.to_path_buf(),
        true,
        name,
    );
}

#[test]
fn new_folder_made_while_the_list_is_shown_takes_the_column_back() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.focus = Focus::Editor;
    new_folder(&mut app, &f.dir, "made");
    assert!(f.dir.join("made").is_dir());
    // The explorer takes the side column back and shows the new folder with the keys.
    assert_eq!(app.focus, Focus::Explorer);
    assert!(!app.changes.shown);
    assert!(app.explorer.visible);
    assert!(app.explorer.current().unwrap().path.ends_with("made"));
}

#[test]
fn ssh_late_new_folder_leaves_the_keys_where_the_user_types() {
    let f = repo();
    f.write("a.txt", "remote edit\n");
    let (mut app, server, _id) = ssh_review(&f);
    assert!(app.changes.shown);
    app.focus = Focus::Editor;
    let tab = app.active;
    server.link().cut();
    new_folder(&mut app, &f.dir, "made");
    assert_eq!(crate::place_jobs::pending(&app), 1, "the answer is late");
    // The user goes on typing in the editor; then the answer comes.
    press(&mut app, KeyCode::Right);
    server.link().heal();
    wait(&mut app, "the new folder", |a| {
        crate::place_jobs::pending(a) == 0
    });
    assert!(f.dir.join("made").is_dir());
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.active, tab);
    // The explorer still takes the column back (D-UX4-16), without the keys.
    assert!(!app.changes.shown);
    assert!(app.explorer.visible);
    stray_keys_keep_and_revert_nothing(&mut app);
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn late_diff_answer_after_the_cursor_moved_leaves_the_list_its_keys() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    let tab = app.active;
    ask_diff(&mut app, "a.txt");
    press(&mut app, KeyCode::Down);
    assert_eq!(selected_label(&app).as_deref(), Some("b.txt"));
    settle(&mut app);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.active, tab);
    assert!(!changes::diff_active(&app));
    assert_eq!(
        app.changes.diff.as_ref().unwrap().change.label(),
        "a.txt",
        "filled in the background"
    );
    // `k` keeps the row the cursor is on, never the diff's file.
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(rows(&app), ["M a.txt", "M c.txt"]);
    // Asked from the editor, then the list took the keys and moved: the answer stays behind.
    app.focus = Focus::Editor;
    select(&mut app, "a.txt");
    app.run_command("changes.open", CmdArgs::None);
    app.focus = Focus::Changes;
    press(&mut app, KeyCode::Down);
    assert_eq!(selected_label(&app).as_deref(), Some("c.txt"));
    settle(&mut app);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.active, tab);
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(rows(&app), ["M a.txt"]);
}

#[test]
fn diff_answer_during_an_ime_composition_stays_in_the_background() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("c.txt")).unwrap();
    app.focus = Focus::Editor;
    let tab = app.active;
    select(&mut app, "a.txt");
    // As from the palette: the keys stay in the editor; then an input method starts a word,
    // which reaches the app as no key until it is committed.
    app.run_command("changes.open", CmdArgs::None);
    app.ime_input(true);
    settle(&mut app);
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.active, tab);
    assert!(!changes::diff_active(&app));
    // The committed word arrives as keys: they go to the file, not to Keep or Revert.
    app.ime_input(false);
    stray_keys_keep_and_revert_nothing(&mut app);
    assert_eq!(app.active, tab);
    // A composition still open when the diff is asked (a click on a row): it stays behind too.
    app.ime_input(true);
    ask_diff(&mut app, "b.txt");
    settle(&mut app);
    assert_eq!(app.focus, Focus::Changes);
    assert_eq!(app.active, tab);
    assert!(!changes::diff_active(&app));
}

#[test]
fn list_rows_follow_the_explorer_selection_and_status_colours() {
    let f = repo();
    f.write("a.txt", "changed\n");
    f.write("u.txt", "new\n");
    let mut app = review_app(&f);
    crate::app_tests::keep_editor_shown(&mut app);
    let theme = crate::theme::Theme::default();
    select(&mut app, "a.txt");
    // (x, y) of the first cell of `name` in the side column.
    let at = |t: &ratatui::Terminal<ratatui::backend::TestBackend>, name: &str| {
        let buf = t.backend().buffer();
        (0..buf.area.height)
            .find_map(|y| {
                let r: Vec<String> = (0..30).map(|x| buf[(x, y)].symbol().to_string()).collect();
                let s = r.concat();
                s.find(name).map(|i| (s[..i].chars().count() as u16, y))
            })
            .unwrap_or_else(|| panic!("no {name}"))
    };
    // The list has the keys: the cursor row in the accent, the other name in its colour.
    let t = crate::git_tests::draw(&mut app, 80, 12);
    let buf = t.backend().buffer();
    let (x, y) = at(&t, "a.txt");
    assert_eq!(buf[(x, y)].bg, theme.list_selected.bg.unwrap());
    let (x, y) = at(&t, "u.txt");
    assert_eq!(buf[(x, y)].fg, theme.git_name_ok.fg.unwrap());
    // The editor has the keys: the cursor row turns grey and its name takes its colour.
    app.focus = Focus::Editor;
    let t = crate::git_tests::draw(&mut app, 80, 12);
    let buf = t.backend().buffer();
    let (x, y) = at(&t, "a.txt");
    assert_eq!(buf[(x, y)].bg, theme.list_idle.bg.unwrap());
    assert_eq!(buf[(x, y)].fg, theme.warning.fg.unwrap());
}

#[test]
fn diff_tab_draws_no_indent_guides_and_no_bracket_box() {
    let f = Fixture::new();
    f.commit(
        "a.rs",
        "fn f() {\n        x();\n\n        y();\n}\n",
        "code",
    );
    f.write(
        "a.rs",
        "fn f() {\n        x();\n\n        y();\n        z();\n}\n",
    );
    let mut app = review_app(&f);
    open_diff_of(&mut app, "a.rs");
    let text = app.active_doc().unwrap().buffer.text().to_string();
    // The cursor just after `(` of `x();`.
    let at = text.find("x(").unwrap() + 2;
    let at = text[..at].chars().count();
    let i = app.active;
    app.docs[i]
        .buffer
        .set_selection(vr_core::Selection::point(at));
    let t = crate::git_tests::draw(&mut app, 60, 14);
    let theme = crate::theme::Theme::default();
    let buf = t.backend().buffer();
    let editor = app.layout.editor;
    for y in editor.y..editor.y + editor.height {
        for x in editor.x..editor.x + editor.width {
            let cell = &buf[(x, y)];
            assert_ne!(
                cell.symbol(),
                "│",
                "guide at {x},{y}: {}",
                crate::git_tests::row(&t, y)
            );
            assert_ne!(
                Some(cell.bg),
                theme.bracket_match.bg,
                "bracket box at {x},{y}"
            );
        }
    }
}

#[test]
fn ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer() {
    let f = repo();
    f.write("a.txt", "remote edit\n");
    let (mut app, server, _id) = ssh_review(&f);
    app.focus = Focus::Editor;
    server.link().cut();
    new_folder(&mut app, &f.dir, "made");
    assert_eq!(crate::place_jobs::pending(&app), 1, "the answer is late");
    // Meanwhile the user goes to the list and opens the palette from there.
    app.focus = Focus::Changes;
    crate::commands::palette::open(&mut app);
    server.link().heal();
    // The server answers while the palette is open: the answer waits for the palette.
    let end = std::time::Instant::now() + crate::git_tests::WAIT;
    while crate::place_jobs::answered(&mut app) == 0 {
        assert!(
            std::time::Instant::now() < end,
            "timed out waiting for the server's answer"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.tick(std::time::Instant::now());
    assert_eq!(
        crate::place_jobs::pending(&app),
        1,
        "held under the palette"
    );
    assert!(app.changes.shown);
    assert_eq!(app.focus, Focus::Palette, "the palette keeps the keys");
    // Esc gives the keys back to the list; the held answer then hides it, and the keys go
    // to the part drawn in the list's place.
    press(&mut app, KeyCode::Esc);
    assert!(app.palette.is_none());
    wait(&mut app, "the new folder", |a| {
        crate::place_jobs::pending(a) == 0
    });
    assert!(f.dir.join("made").is_dir());
    assert!(!app.changes.shown, "the explorer took the column back");
    assert_eq!(app.focus, Focus::Explorer);
    stray_keys_keep_and_revert_nothing(&mut app);
    assert_eq!(app.focus, Focus::Explorer);
    // The list has the keys and its cursor moved when the answer comes: the keys go along
    // with the column to the explorer.
    open_list(&mut app);
    assert!(app.changes.shown);
    assert_eq!(app.focus, Focus::Changes);
    server.link().cut();
    new_folder(&mut app, &f.dir, "made2");
    assert!(crate::place_jobs::pending(&app) >= 1, "the answer is late");
    press(&mut app, KeyCode::Down);
    server.link().heal();
    wait(&mut app, "the second folder", |a| {
        crate::place_jobs::pending(a) == 0
    });
    assert!(f.dir.join("made2").is_dir());
    assert!(!app.changes.shown);
    assert_eq!(app.focus, Focus::Explorer);
    stray_keys_keep_and_revert_nothing(&mut app);
}

#[test]
fn keys_never_reach_a_hidden_changes_list() {
    let f = three_edited();
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    // The focus left on the list after it gave its column away, by whatever route.
    app.changes.shown = false;
    app.focus = Focus::Changes;
    stray_keys_keep_and_revert_nothing(&mut app);
}

fn keep_key(app: &mut App) {
    press(app, KeyCode::Char('k'));
}

/// Keep as the palette and a keymap chord run it.
fn keep_command(app: &mut App) {
    app.run_command("changes.keep", CmdArgs::None);
}

fn revert_key(app: &mut App) {
    press(app, KeyCode::Char('r'));
}

/// Revert as the palette and a keymap chord run it.
fn revert_command(app: &mut App) {
    app.run_command("changes.revert", CmdArgs::None);
}

/// The diff tab of `x` has the keys back from the list (list Esc) when the diff of `a`, asked
/// from the list before, lands in that tab: the first `keep`, meant for `x`, names `a` and
/// keeps nothing; the next one keeps `a`, the file shown.
fn swap_under_the_keys_names_the_file_first(app: &mut App, x: &str, a: &str, keep: fn(&mut App)) {
    open_diff_of(app, x);
    ask_diff(app, a);
    // Esc dismisses a notice before it reaches the list.
    app.notices.clear();
    press(app, KeyCode::Esc);
    assert!(
        changes::diff_active(app),
        "Esc gave the keys to the diff of {x}"
    );
    settle(app);
    assert!(changes::diff_active(app));
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), a);
    let before = rows(app);
    let named = |app: &App| {
        texts(app, NoticeLevel::Info)
            .iter()
            .filter(|t| t.contains(a))
            .count()
    };
    let said = named(app);
    keep(app);
    settle(app);
    assert_eq!(
        app.changes.kept_count(),
        0,
        "the k meant for {x} keeps nothing"
    );
    assert_eq!(rows(app), before);
    assert_eq!(named(app), said + 1, "{:?}", texts(app, NoticeLevel::Info));
    keep(app);
    settle(app);
    assert_eq!(app.changes.kept_count(), 1);
    let gone = format!(" {a}");
    assert!(
        !rows(app).iter().any(|r| r.ends_with(&gone)),
        "{:?}",
        rows(app)
    );
}

/// The same swap of `b.txt` under the keys of `c.txt`'s diff, for Revert: the first `revert`
/// names the file shown and asks nothing, the next asks to revert that one; nothing is
/// written without the confirm. `dir` is the repo's folder.
fn swap_under_the_keys_asks_no_revert_first(app: &mut App, dir: &Path, revert: fn(&mut App)) {
    open_diff_of(app, "c.txt");
    ask_diff(app, "b.txt");
    app.notices.clear();
    press(app, KeyCode::Esc);
    settle(app);
    assert!(changes::diff_active(app));
    revert(app);
    assert!(app.dialog.is_none(), "the r meant for c.txt asks nothing");
    assert!(
        texts(app, NoticeLevel::Info)
            .iter()
            .any(|t| t.contains("b.txt")),
        "{:?}",
        texts(app, NoticeLevel::Info)
    );
    revert(app);
    let asked = app.dialog.as_ref().map(|d| match &d.action {
        crate::commands::dialog::DialogAction::ChangesRevert(c) => c.label(),
        _ => String::new(),
    });
    assert_eq!(asked.as_deref(), Some("b.txt"));
    press(app, KeyCode::Esc);
    assert!(app.dialog.is_none());
    assert_eq!(
        std::fs::read_to_string(dir.join("b.txt")).unwrap(),
        "edited\n"
    );
}

#[test]
fn diff_swapped_under_the_keys_names_the_file_first() {
    let f = three_edited();
    let mut app = review_app(&f);
    swap_under_the_keys_names_the_file_first(&mut app, "c.txt", "a.txt", keep_key);
    // `r` the same: the first names the file shown, the next asks to revert that one.
    swap_under_the_keys_asks_no_revert_first(&mut app, &f.dir, revert_key);
}

#[test]
fn ssh_diff_swapped_under_the_keys_names_the_file_first() {
    let f = three_edited();
    let (mut app, _server, _id) = ssh_review(&f);
    swap_under_the_keys_names_the_file_first(&mut app, "c.txt", "a.txt", keep_key);
}

/// The palette's "Changes: Keep" and a keymap chord bound to it run the command, not the diff
/// tab's `k`: a swapped diff is named first on that way in too.
#[test]
fn keep_command_names_a_swapped_diff_first() {
    let f = three_edited();
    let mut app = review_app(&f);
    swap_under_the_keys_names_the_file_first(&mut app, "c.txt", "a.txt", keep_command);
}

#[test]
fn revert_command_names_a_swapped_diff_first() {
    let f = three_edited();
    let mut app = review_app(&f);
    swap_under_the_keys_asks_no_revert_first(&mut app, &f.dir, revert_command);
}

#[test]
fn ssh_keep_command_names_a_swapped_diff_first() {
    let f = three_edited();
    let (mut app, _server, _id) = ssh_review(&f);
    swap_under_the_keys_names_the_file_first(&mut app, "c.txt", "a.txt", keep_command);
}

#[test]
fn ssh_revert_command_names_a_swapped_diff_first() {
    let f = three_edited();
    let (mut app, _server, _id) = ssh_review(&f);
    swap_under_the_keys_asks_no_revert_first(&mut app, &f.dir, revert_command);
}

/// The diff of `a.txt` lands in the tab under the open palette, where the user picks
/// "Changes: Keep" for the diff of `c.txt` they opened it on.
#[test]
fn keep_picked_in_the_palette_names_a_diff_swapped_under_it() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "c.txt");
    ask_diff(&mut app, "a.txt");
    app.notices.clear();
    press(&mut app, KeyCode::Esc);
    assert!(changes::diff_active(&app));
    crate::commands::palette::open(&mut app);
    settle(&mut app);
    assert_eq!(app.focus, Focus::Palette);
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), "a.txt");
    let before = rows(&app);
    // Enter on the row: the palette closes, then the command runs.
    crate::commands::palette::close(&mut app);
    keep_command(&mut app);
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 0, "c.txt was meant");
    assert_eq!(rows(&app), before);
    assert!(
        texts(&app, NoticeLevel::Info)
            .iter()
            .any(|t| t.contains("a.txt")),
        "{:?}",
        texts(&app, NoticeLevel::Info)
    );
    keep_command(&mut app);
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
    assert_eq!(rows(&app), ["M b.txt", "M c.txt"]);
}

#[test]
fn a_diff_asked_and_waited_for_acts_at_once() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "c.txt");
    // Back to the list, Enter on a.txt, and nothing else until it shows.
    open_diff_of(&mut app, "a.txt");
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
    assert_eq!(rows(&app), ["M b.txt", "M c.txt"]);
}

/// `changes.keep` then `changes.revert` run as commands find no file to act on: nothing is
/// kept, nothing is asked, and each says so.
fn commands_act_on_nothing(app: &mut App) {
    let before = rows(app);
    let runs: [fn(&mut App); 2] = [keep_command, revert_command];
    for run in runs {
        app.notices.clear();
        run(app);
        assert_eq!(
            texts(app, NoticeLevel::Info),
            ["No changed file selected"],
            "one notice says why nothing was done"
        );
    }
    settle(app);
    assert_eq!(app.changes.kept_count(), 0);
    assert_eq!(rows(app), before);
    assert!(app.dialog.is_none(), "no Revert confirm");
}

#[test]
fn keep_and_revert_commands_need_a_drawn_file() {
    let f = three_edited();
    let mut app = review_app(&f);
    select(&mut app, "a.txt");
    // The explorer took the side column: the list and its cursor row are not drawn.
    app.run_command("explorer.focus", CmdArgs::None);
    assert!(!app.changes.shown);
    commands_act_on_nothing(&mut app);
    // The list is shown again, under a full-screen terminal that has the keys.
    open_list(&mut app);
    select(&mut app, "a.txt");
    fake_terminal(&mut app);
    app.focus = Focus::Terminal;
    app.terminal.full = true;
    assert!(crate::commands::terminal::full_screen(&app));
    commands_act_on_nothing(&mut app);
    assert!(crate::commands::terminal::full_screen(&app));
}

/// An editor-strip terminal tab (no process) drawn in the editor area with the keys, as after
/// a click on its tab.
fn strip_terminal(app: &mut App) {
    let conn = crate::ssh_conn::model::ConnId([7; 16]);
    let tab = crate::commands::terminal::TermTab::fake_editor(conn, "shell", PlaceId::LOCAL);
    app.terminal.editor.push(tab);
    let last = app.terminal.editor.len() - 1;
    crate::commands::terminal::show_editor_tab(app, last);
}

#[test]
fn late_diff_answer_leaves_an_editor_strip_terminal_its_keys() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "c.txt");
    ask_diff(&mut app, "a.txt");
    // The user goes to a terminal drawn over the diff tab; then the answer comes.
    strip_terminal(&mut app);
    settle(&mut app);
    assert!(
        crate::commands::terminal::editor_has_keys(&app),
        "the terminal keeps the editor area and the keys"
    );
    assert!(!changes::diff_active(&app));
    assert_eq!(
        app.changes.diff.as_ref().unwrap().change.label(),
        "a.txt",
        "filled in the background"
    );
    stray_keys_keep_and_revert_nothing(&mut app);
    assert!(crate::commands::terminal::editor_has_keys(&app));
    // A command there acts on the list's cursor row, which is drawn, never on the covered
    // diff's file.
    select(&mut app, "b.txt");
    keep_command(&mut app);
    settle(&mut app);
    assert_eq!(rows(&app), ["M a.txt", "M c.txt"]);
}

#[test]
fn revert_answer_leaves_an_editor_strip_terminal_its_keys() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "b.txt");
    press(&mut app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "r asks first");
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    // The user goes to a terminal drawn over the diff tab; then the revert's answer closes
    // that tab.
    strip_terminal(&mut app);
    settle(&mut app);
    assert_eq!(
        std::fs::read_to_string(f.dir.join("b.txt")).unwrap(),
        "head\n"
    );
    assert_eq!(diff_tabs(&app), 0);
    assert_eq!(app.focus, Focus::Editor, "the keys stay off the list");
    assert!(crate::commands::terminal::editor_has_keys(&app));
    stray_keys_keep_and_revert_nothing(&mut app);
}

#[test]
fn diff_tab_that_gets_the_keys_unasked_names_its_file_first() {
    let f = three_edited();
    let u = f.write("u.txt", "scratch\n");
    let mut app = review_app(&f);
    app.open_path(&u).unwrap();
    let file_tab = app.active;
    open_diff_of(&mut app, "a.txt");
    // Revert of the untracked file is confirmed from the list; its answer is still to come.
    select(&mut app, "u.txt");
    app.focus = Focus::Changes;
    press(&mut app, KeyCode::Char('r'));
    assert!(app.dialog.is_some(), "r asks first");
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    // The user goes back to the file's tab and moves in it; then the answer closes that tab
    // and the diff tab next to it gets the keys.
    app.set_active(file_tab);
    app.focus = Focus::Editor;
    press(&mut app, KeyCode::Right);
    settle(&mut app);
    assert!(!u.exists());
    assert!(
        app.docs
            .iter()
            .all(|d| d.path.as_deref() != Some(u.as_path())),
        "the removed file's tab closed"
    );
    assert!(changes::diff_active(&app));
    assert_eq!(app.changes.diff.as_ref().unwrap().change.label(), "a.txt");
    let named = |app: &App| {
        texts(app, NoticeLevel::Info)
            .iter()
            .filter(|t| t.contains("a.txt"))
            .count()
    };
    let said = named(&app);
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(
        app.changes.kept_count(),
        0,
        "the k meant for u.txt keeps nothing"
    );
    assert_eq!(
        named(&app),
        said + 1,
        "{:?}",
        texts(&app, NoticeLevel::Info)
    );
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
    assert!(
        !rows(&app).iter().any(|r| r.ends_with(" a.txt")),
        "{:?}",
        rows(&app)
    );
}

/// Records the layout a frame of a `w` x `h` window lays out with the side column shown,
/// without drawing it: the key router reads only the recorded layout.
fn lay_out(app: &mut App, w: u16, h: u16) {
    use crate::ui::layout;
    let area = ratatui::layout::Rect::new(0, 0, w, h);
    app.layout = layout::compute(area, 0, layout::Side::Explorer);
    app.frame_area = Some(area);
}

#[test]
fn keys_of_a_list_with_no_cells_go_to_the_editor_and_come_back_with_the_room() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("a.txt")).unwrap();
    select(&mut app, "b.txt");
    // Two rows give the side column no cells; nor do 24 columns.
    for (w, h) in [(80, 2), (24, 12)] {
        app.focus = Focus::Changes;
        crate::git_tests::draw(&mut app, w, h);
        let before = rows(&app);
        press(&mut app, KeyCode::Char('k'));
        press(&mut app, KeyCode::Char('r'));
        settle(&mut app);
        assert_eq!(app.changes.kept_count(), 0, "{w}x{h}");
        assert_eq!(rows(&app), before, "{w}x{h}");
        assert!(app.dialog.is_none(), "{w}x{h}: no Revert confirm");
        assert_eq!(
            app.focus,
            Focus::Editor,
            "{w}x{h}: the drawn editor took the keys"
        );
        let text = app.active_doc().unwrap().buffer.text().to_string();
        assert!(text.starts_with("kr"), "{w}x{h}: {text:?}");
        // The list keeps the user's choice until the window gives it room again.
        app.tick(std::time::Instant::now());
        assert_eq!(app.focus, Focus::Editor, "{w}x{h}");
    }
    crate::git_tests::draw(&mut app, 80, 24);
    app.tick(std::time::Instant::now());
    assert_eq!(app.focus, Focus::Changes, "the list gets its keys back");
    assert_eq!(selected_label(&app).as_deref(), Some("b.txt"));
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
}

#[test]
fn keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "a.txt");
    // No rows, no columns, neither: nothing is drawn, every key is dropped.
    for (w, h) in [(80, 0), (0, 24), (0, 0)] {
        lay_out(&mut app, w, h);
        assert!(!changes::diff_active(&app), "{w}x{h}");
        stray_keys_keep_and_revert_nothing(&mut app);
        app.run_command("changes.keep", CmdArgs::None);
        app.run_command("changes.revert", CmdArgs::None);
        settle(&mut app);
        assert_eq!(app.changes.kept_count(), 0, "{w}x{h}");
        assert!(app.dialog.is_none(), "{w}x{h}");
        assert_eq!(app.focus, Focus::Editor, "{w}x{h}: the keys stay put");
        assert_eq!(app.unseen_focus, None, "{w}x{h}");
    }
    // Room again: the diff tab came under the keys with no key of the user's, so the first
    // `k` names its file and the second keeps it.
    crate::git_tests::draw(&mut app, 80, 24);
    app.tick(std::time::Instant::now());
    assert!(changes::diff_active(&app));
    let infos = texts(&app, NoticeLevel::Info).len();
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 0);
    let named = texts(&app, NoticeLevel::Info);
    assert_eq!(named.len(), infos + 1, "{named:?}");
    assert!(named.last().unwrap().contains("a.txt"), "{named:?}");
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
}

#[test]
fn diff_keys_go_to_the_panel_that_took_the_editor_area_and_come_back() {
    let f = three_edited();
    let mut app = review_app(&f);
    open_diff_of(&mut app, "a.txt");
    app.terminal.tabs.push(crate::terminal_tests::fake_tab(
        "sh",
        vr_term::TermStatus::Running,
    ));
    app.terminal.visible = true;
    // Seven rows: the panel takes every row of the editor area.
    crate::git_tests::draw(&mut app, 80, 7);
    assert_eq!(app.layout.editor.height, 0, "{:?}", app.layout);
    assert!(!changes::diff_active(&app));
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 0);
    assert_eq!(app.focus, Focus::Terminal, "the drawn panel took the keys");
    assert_eq!(app.unseen_focus, Some((Focus::Editor, Focus::Terminal)));
    // A taller window gives the editor rows: the diff tab gets the keys back, its file named
    // by the first `k`.
    crate::git_tests::draw(&mut app, 80, 40);
    app.tick(std::time::Instant::now());
    assert_eq!(app.focus, Focus::Editor);
    assert!(changes::diff_active(&app));
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 0);
    press(&mut app, KeyCode::Char('k'));
    settle(&mut app);
    assert_eq!(app.changes.kept_count(), 1);
}

#[test]
fn a_part_shown_by_a_key_takes_the_next_key_before_the_next_frame() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.run_command("changes.review", CmdArgs::None);
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    crate::git_tests::draw(&mut app, 80, 24);
    assert_eq!(app.layout.explorer.width, 0);
    // Both keys of one batch: the explorer shown by the first is drawn for the second.
    app.run_command("explorer.toggle_focus", CmdArgs::None);
    assert_eq!(app.focus, Focus::Explorer);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.focus, Focus::Explorer);
    assert_eq!(app.unseen_focus, None);
}

#[test]
fn a_moved_focus_forgets_the_part_that_had_no_cells() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.focus = Focus::Changes;
    crate::git_tests::draw(&mut app, 80, 2);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.unseen_focus, Some((Focus::Changes, Focus::Editor)));
    // The user puts the keys elsewhere: the list does not take them back with the room.
    app.focus = Focus::Explorer;
    app.tick(std::time::Instant::now());
    crate::git_tests::draw(&mut app, 80, 24);
    app.focus = Focus::Editor;
    app.tick(std::time::Instant::now());
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.unseen_focus, None);
}

#[test]
fn a_click_or_a_command_in_the_stand_in_forgets_the_part_with_no_cells() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("a.txt")).unwrap();
    select(&mut app, "b.txt");
    let mouse = |kind, at: ratatui::layout::Rect| MouseEvent {
        kind,
        column: at.x + 1,
        row: at.y,
        modifiers: KeyModifiers::NONE,
    };
    for how in ["click", "focus.editor"] {
        app.focus = Focus::Changes;
        crate::git_tests::draw(&mut app, 24, 12);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.unseen_focus,
            Some((Focus::Changes, Focus::Editor)),
            "{how}"
        );
        // The user chooses the part that already has the keys.
        if how == "click" {
            let e = app.layout.editor;
            app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), e));
            app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), e));
        } else {
            app.run_command(how, CmdArgs::None);
        }
        assert_eq!(app.unseen_focus, None, "{how}");
        // Room again: the keys stay in the editor, a `k` keeps nothing.
        crate::git_tests::draw(&mut app, 80, 24);
        app.tick(std::time::Instant::now());
        assert_eq!(app.focus, Focus::Editor, "{how}");
        press(&mut app, KeyCode::Char('k'));
        settle(&mut app);
        assert_eq!(app.changes.kept_count(), 0, "{how}");
    }
}

#[test]
fn a_paste_reaches_no_document_with_no_cells() {
    let f = three_edited();
    let mut app = review_app(&f);
    app.open_path(&f.dir.join("a.txt")).unwrap();
    app.focus = Focus::Editor;
    let text = |app: &App| app.active_doc().unwrap().buffer.text().to_string();
    for (w, h) in [(80, 0), (0, 0)] {
        lay_out(&mut app, w, h);
        app.handle_paste("pasted");
        assert_eq!(text(&app), "edited\n", "{w}x{h}");
        assert_eq!(app.focus, Focus::Editor, "{w}x{h}");
    }
    // The panel takes every row of the editor area: the paste goes to the drawn panel.
    app.terminal.tabs.push(crate::terminal_tests::fake_tab(
        "sh",
        vr_term::TermStatus::Running,
    ));
    app.terminal.visible = true;
    crate::git_tests::draw(&mut app, 80, 7);
    assert_eq!(app.layout.editor.height, 0, "{:?}", app.layout);
    app.handle_paste("pasted");
    assert_eq!(text(&app), "edited\n");
    assert_eq!(app.focus, Focus::Terminal);
}
