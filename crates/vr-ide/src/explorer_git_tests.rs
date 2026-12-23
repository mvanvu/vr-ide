//! X1: git decorations in the explorer — file names tinted by their git status with a dim
//! letter badge at the right edge, a dim dot on folders holding changes (their name colour
//! unchanged), the status asked when the tree loads and again after file events once the tree
//! is quiet.

use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use vr_core::FsEvent;

use crate::app::App;
use crate::commands::explorer;
use crate::git::RowGit;
use crate::git_tests::{Fixture, draw, single, wait};
use crate::theme::Theme;

/// An app on the fixture's repo with the explorer shown (ignored entries listed) and the first
/// status answer in.
fn shown(f: &Fixture) -> App {
    let mut app = single(f, &f.dir);
    app.explorer.visible = true;
    app.explorer.tree.set_show_ignored(true);
    explorer::ensure_loaded(&mut app);
    wait(&mut app, "the first status", |a| a.git.has_status(&f.dir));
    app
}

/// One explorer row as drawn: its text left of the badge column, the glyph in the badge cell
/// and the colour of the name's first letter.
struct Drawn {
    text: String,
    badge: String,
    name_fg: Color,
    badge_fg: Color,
}

fn drawn(t: &Terminal<TestBackend>, app: &App, name: &str) -> Drawn {
    let buf = t.backend().buffer();
    let area = app.explorer.area;
    let inner = area.width - 1;
    for y in area.y..area.y + area.height {
        let text: String = (area.x..area.x + inner)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect();
        let Some(at) = text.find(name) else {
            continue;
        };
        let col = text[..at].chars().count() as u16;
        let bx = area.x + inner - 2;
        return Drawn {
            text: text.trim_end().to_string(),
            badge: buf[(bx, y)].symbol().to_string(),
            name_fg: buf[(area.x + col, y)].fg,
            badge_fg: buf[(bx, y)].fg,
        };
    }
    panic!("no row with {name:?} in the explorer");
}

fn theme() -> Theme {
    Theme::default()
}

#[test]
fn explorer_tints_files_and_badges_them_by_git_status() {
    let f = Fixture::new();
    f.write(".gitignore", "*.log\nbuild/\n");
    f.write("mod.txt", "1\n");
    f.write("old.txt", "old\n");
    f.write("sub/inner.txt", "1\n");
    f.write("clean/kept.txt", "1\n");
    f.git(&["add", "-A"]);
    f.git(&["commit", "-q", "-m", "init"]);
    f.write("mod.txt", "2\n");
    f.write("new.txt", "u\n");
    f.write("staged.txt", "a\n");
    f.git(&["add", "staged.txt"]);
    f.git(&["mv", "old.txt", "moved.txt"]);
    f.write("x.log", "ignored\n");
    f.write("build/deep/out.bin", "x\n");
    f.write("sub/inner.txt", "2\n");
    let mut app = shown(&f);
    let t = draw(&mut app, 100, 30);
    let th = theme();
    let fg = |s: ratatui::style::Style| s.fg.unwrap();

    let row = drawn(&t, &app, "mod.txt");
    assert_eq!((row.badge.as_str(), row.name_fg), ("M", fg(th.warning)));
    assert_eq!(row.badge_fg, fg(th.dim), "the badge is dim");
    for (name, letter) in [("new.txt", "U"), ("staged.txt", "A"), ("moved.txt", "R")] {
        let row = drawn(&t, &app, name);
        assert_eq!(
            (row.badge.as_str(), row.name_fg),
            (letter, fg(th.git_name_ok)),
            "{name}"
        );
    }
    // The rename shows on its new path; the old path is gone from the tree.
    assert!(
        app.explorer.rows.iter().all(|r| r.name() != "old.txt"),
        "old path listed"
    );
    let row = drawn(&t, &app, "x.log");
    assert_eq!(
        (row.badge.as_str(), row.name_fg),
        (" ", fg(th.dim)),
        "ignored"
    );

    // Folders: a dim dot when a change lies below, the name keeps the folder colour.
    let plain = drawn(&t, &app, "clean");
    let sub = drawn(&t, &app, "sub");
    assert_eq!(sub.badge, "●");
    assert_eq!(sub.badge_fg, fg(th.dim));
    assert_eq!(plain.badge, " ");
    assert_eq!(sub.name_fg, plain.name_fg, "folder names are not tinted");
    let root = drawn(&t, &app, "repo");
    assert_eq!(root.badge, "●", "the root holds changes");

    // Lookups straight from the git state, as the explorer asks them.
    assert_eq!(
        app.git.row_git(&f.dir.join("sub"), true),
        Some(RowGit::FolderChanged)
    );
    assert_eq!(app.git.row_git(&f.dir.join("clean"), true), None);
    assert_eq!(
        app.git.row_git(&f.dir.join("build/deep/out.bin"), false),
        Some(RowGit::Ignored),
        "a file under an ignored folder, read without listing the folder"
    );
    assert_eq!(app.git.row_git(&f.dir.join("clean/kept.txt"), false), None);
}

#[test]
fn narrow_explorer_drops_the_badge_before_cutting_the_name() {
    let f = Fixture::new();
    f.commit("fits_8.t", "1\n", "a");
    f.commit("ten_chars1", "1\n", "b");
    f.commit("a_very_long_file_name.txt", "1\n", "c");
    for n in ["fits_8.t", "ten_chars1", "a_very_long_file_name.txt"] {
        f.write(n, "2\n");
    }
    let mut app = shown(&f);
    crate::app_tests::keep_editor_shown(&mut app);
    let t = draw(&mut app, 40, 12);
    // 40 columns: a 16-cell explorer, 15 inside the separator; a file at depth 1 starts at 4.
    assert_eq!(app.explorer.area.width, 16);
    let short = drawn(&t, &app, "fits_8.t");
    assert_eq!(short.badge, "M", "room for name and badge");
    // Fits alone, not with the badge: the name stays whole and the badge goes.
    let mid = drawn(&t, &app, "ten_chars1");
    // The indent holds the root's guide `│`; the name after it is whole.
    assert_eq!(mid.text.trim_start_matches(['│', ' ', '●']), "ten_chars1");
    assert_ne!(mid.badge, "M");
    // Too long either way: cut as before, no badge.
    let long = drawn(&t, &app, "a_very_lon");
    assert!(long.text.ends_with('…'), "{:?}", long.text);
    assert!(!long.text.contains('M'), "{:?}", long.text);
}

#[test]
fn file_events_ask_for_status_once_after_a_quiet_pause() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "1\n", "a");
    let mut app = shown(&f);
    app.git.status_debounce = Duration::from_millis(250);
    let asked = app.git.status_requests();
    let t0 = Instant::now();
    app.tick(t0);
    assert_eq!(app.git.status_requests(), asked, "nothing changed");

    let ev = FsEvent::Modified(p.clone());
    crate::git::on_fs_event(&mut app, &ev);
    app.tick(t0);
    app.tick(t0 + Duration::from_millis(100));
    assert_eq!(app.git.status_requests(), asked, "asked during the burst");
    crate::git::on_fs_event(&mut app, &ev);
    app.tick(t0 + Duration::from_millis(200));
    app.tick(t0 + Duration::from_millis(400));
    assert_eq!(app.git.status_requests(), asked, "the pause restarts");
    app.tick(t0 + Duration::from_millis(460));
    assert_eq!(
        app.git.status_requests(),
        asked + 1,
        "one request per burst"
    );
    app.tick(t0 + Duration::from_millis(900));
    assert_eq!(app.git.status_requests(), asked + 1);

    // A tree that never goes quiet (a build writing files) is still asked within the cap.
    let t1 = t0 + Duration::from_secs(1);
    let mut asked_at = None;
    for step in 0..20u64 {
        let now = t1 + Duration::from_millis(200 * step);
        crate::git::on_fs_event(&mut app, &ev);
        app.tick(now);
        if app.git.status_requests() == asked + 2 {
            asked_at = Some(step);
            break;
        }
    }
    let step = asked_at.expect("asked while events keep coming");
    assert!(step >= 9, "asked before the cap: step {step}");

    // A change made on disk reaches the drawn status through the debounced read.
    app.git.status_debounce = Duration::ZERO;
    f.write("a.txt", "2\n");
    crate::git::on_fs_event(&mut app, &ev);
    wait(&mut app, "a.txt modified", |a| {
        a.git.row_git(&p, false) == Some(RowGit::Modified)
    });
}

#[test]
fn an_older_status_answer_never_replaces_a_newer_one() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "1\n", "a");
    f.write("a.txt", "2\n");
    let mut app = shown(&f);
    assert_eq!(app.git.row_git(&p, false), Some(RowGit::Modified));
    // An answer to an earlier request (id 0) arriving late is dropped.
    assert!(!app.git.take_status_answer(&p, 0, vr_git::Status::default()));
    assert_eq!(app.git.row_git(&p, false), Some(RowGit::Modified));
    assert!(
        app.git
            .take_status_answer(&p, u64::MAX, vr_git::Status::default())
    );
    assert_eq!(app.git.row_git(&p, false), None, "a newer answer is drawn");
}

#[test]
fn a_status_of_a_removed_root_is_never_drawn() {
    let a = Fixture::new();
    let pa = a.commit("a.txt", "1\n", "a");
    a.write("a.txt", "2\n");
    let b = Fixture::new();
    b.commit("b.txt", "1\n", "b");
    let (ws, _) = crate::workspace::Workspace::from_paths(&[a.dir.clone(), b.dir.clone()]).unwrap();
    let mut app = single(&a, &a.dir);
    app.workspace = ws;
    app.roots_changed();
    wait(&mut app, "both statuses", |x| {
        x.git.has_status(&a.dir) && x.git.has_status(&b.dir)
    });
    assert_eq!(app.git.row_git(&pa, false), Some(RowGit::Modified));
    let id = app.workspace.root_of(&a.dir).unwrap().id;
    app.remove_root(id).unwrap();
    app.tick(Instant::now());
    assert_eq!(app.git.row_git(&pa, false), None);
    assert!(!app.git.has_status(&a.dir));
}

#[test]
fn the_roots_of_one_repo_share_one_status_request() {
    let f = Fixture::new();
    f.commit("one/a.txt", "1\n", "a");
    f.commit("two/b.txt", "1\n", "b");
    f.write("two/b.txt", "2\n");
    let (ws, _) =
        crate::workspace::Workspace::from_paths(&[f.dir.join("one"), f.dir.join("two")]).unwrap();
    let mut app = single(&f, &f.dir.join("one"));
    app.workspace = ws;
    app.roots_changed();
    wait(&mut app, "the status of both roots", |x| {
        x.git.row_git(&f.dir.join("two/b.txt"), false) == Some(RowGit::Modified)
    });
    assert_eq!(app.git.repo_count(), 1);
    assert_eq!(
        app.git.row_git(&f.dir.join("two"), true),
        Some(RowGit::FolderChanged)
    );
    assert_eq!(app.git.row_git(&f.dir.join("one"), true), None);
}

#[test]
fn events_under_ignored_output_never_ask_for_status() {
    let f = Fixture::new();
    f.write(".gitignore", "build/\n");
    let p = f.commit("a.txt", "1\n", "a");
    f.write("build/out.bin", "x\n");
    let out = f.dir.join("build/out.bin");
    let mut app = shown(&f);
    app.git.status_debounce = Duration::ZERO;
    assert!(app.git.row_git(&out, false) == Some(RowGit::Ignored));
    let asked = app.git.status_requests();
    let t0 = Instant::now();
    for step in 0..30u64 {
        crate::git::on_fs_event(&mut app, &FsEvent::Modified(out.clone()));
        app.tick(t0 + Duration::from_millis(200 * step));
    }
    assert_eq!(app.git.status_requests(), asked, "a build asked for status");
    // A tracked file still does.
    crate::git::on_fs_event(&mut app, &FsEvent::Modified(p));
    app.tick(t0 + Duration::from_secs(10));
    assert_eq!(app.git.status_requests(), asked + 1);
}

#[test]
fn a_truncated_status_is_not_drawn_as_clean() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "1\n", "a");
    for i in 0..200 {
        f.write(
            &format!("many/untracked-file-with-a-long-name-{i:04}.txt"),
            "x\n",
        );
    }
    f.write("a.txt", "2\n");
    let mut app = shown(&f);
    assert_eq!(app.git.row_git(&p, false), Some(RowGit::Modified));
    let opts = vr_git::Options {
        max_output: 4096,
        ..f.options()
    };
    let repo = vr_git::Repo::discover_with(&f.dir, opts).unwrap().unwrap();
    let cut = repo.status().unwrap();
    assert!(cut.truncated());
    assert!(!app.git.take_status_answer(&p, u64::MAX, cut));
    assert_eq!(
        app.git.row_git(&p, false),
        Some(RowGit::Modified),
        "the last answer stays"
    );
}
