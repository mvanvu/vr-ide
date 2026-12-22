//! Saves of server files whose answer was lost with the link: what the tab shows once the save
//! was sent again, and what its next save asks.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vr_core::place::At;
use vr_core::{DiskState, FsEvent};

use crate::app::App;
use crate::commands::dialog::{DialogAction, DocRef};
use crate::commands::file;
use crate::media_reconnect_tests::{Fx, Gate, Way, server, server_with};
use crate::media_tests::{answer, quiet};
use crate::place_jobs;
use crate::slash_tests::{notices, typ};

/// Only bounds a wait that never ends.
const PATIENCE: Duration = Duration::from_secs(30);

/// A place with `a.txt` ("one") open, and "two " typed in front of it.
fn edited() -> (Fx, usize) {
    let mut fx = server(&[("a.txt", b"one\n"), ("b.txt", b"bee\n")]);
    let i = fx.open("a.txt");
    typ(&mut fx.app, "two ");
    (fx, i)
}

fn text(fx: &Fx, i: usize) -> String {
    fx.app.docs[i].buffer.text().to_string()
}

fn disk(fx: &Fx, name: &str) -> String {
    fs::read_to_string(fx.disk.join(name)).unwrap()
}

/// Waits until the server's `name` has `want`.
fn until_on_disk(fx: &Fx, name: &str, want: &str) {
    let end = Instant::now() + PATIENCE;
    while disk(fx, name) != want {
        assert!(Instant::now() < end, "the save never reached the server");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Ticks until the question about the drop, and answers "Not now": the answers of the jobs the
/// drop ended are applied then.
fn not_now(fx: &mut Fx) {
    let end = Instant::now() + PATIENCE;
    while fx.app.dialog.is_none() {
        assert!(Instant::now() < end, "no question: {}", notices(&fx.app));
        fx.app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    let asked = matches!(
        fx.app.dialog.as_ref().unwrap().action,
        DialogAction::Reconnect(_)
    );
    assert!(asked, "another question opened");
    answer(&mut fx.app, 1);
}

/// `save` writes the text of tab `i` to the server's `name`, and its answer is lost with the
/// link. `landed`: the server keeps it; else it has what it had before.
fn lose(fx: &mut Fx, i: usize, name: &str, landed: bool, save: impl FnOnce(&mut App)) {
    let (before, want) = (disk(fx, name), text(fx, i));
    fx.links.lock().unwrap().last().unwrap().1.cut_answers();
    save(&mut fx.app);
    until_on_disk(fx, name, &want);
    fx.drop_link();
    if !landed {
        fx.write(name, before.as_bytes());
    }
    not_now(fx);
    assert!(fx.app.docs[i].is_modified(), "not saved without an answer");
}

fn lose_own(fx: &mut Fx, i: usize, landed: bool) {
    lose(fx, i, "a.txt", landed, |app| {
        file::save_doc(app, i);
    });
}

fn undo(fx: &mut Fx, i: usize) {
    fx.app.docs[i].buffer.undo();
}

/// The link comes back and everything that follows from it is done.
fn back(fx: &mut Fx) {
    fx.app.notices.clear();
    fx.relaunch();
    fx.settle();
}

/// Saves tab `i`, which must ask nothing.
fn saves_unasked(fx: &mut Fx, i: usize) {
    file::save_doc(&mut fx.app, i);
    quiet(&mut fx.app);
    assert!(fx.app.dialog.is_none(), "asked: {}", notices(&fx.app));
    assert!(!fx.app.docs[i].is_modified());
    assert_eq!(disk(fx, "a.txt"), text(fx, i));
}

/// Saves tab `i`, which must ask about the server's version and write nothing.
fn save_asks(fx: &mut Fx, i: usize) {
    let before = disk(fx, "a.txt");
    file::save_doc(&mut fx.app, i);
    quiet(&mut fx.app);
    let asked = matches!(
        fx.app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::RemoteChange { .. })
    );
    assert!(asked, "not asked: {}", notices(&fx.app));
    assert_eq!(disk(fx, "a.txt"), before);
}

/// [`edited`], saved with no answer before the deadline; the link stays up. `landed`: the server
/// has the save, else what it had before.
fn timed_out(landed: bool) -> (Fx, usize) {
    let files: [(&str, &[u8]); 2] = [("a.txt", b"one\n"), ("c.txt", b"sea\n")];
    let mut fx = server_with(&files, Duration::from_secs(2));
    let i = fx.open("a.txt");
    typ(&mut fx.app, "two ");
    fx.links.lock().unwrap().last().unwrap().1.cut_answers();
    file::save_doc(&mut fx.app, i);
    until_on_disk(&fx, "a.txt", "two one\n");
    quiet(&mut fx.app);
    if !landed {
        fx.write("a.txt", b"one\n");
    }
    fx.links.lock().unwrap().last().unwrap().1.heal();
    assert!(place_jobs::connected(&fx.app, fx.place));
    assert!(fx.app.docs[i].is_modified(), "not saved without an answer");
    (fx, i)
}

/// A folder the helper cannot write to until this is dropped. Root can write all the same.
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn new(dir: &Path) -> ReadOnly {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(dir.to_path_buf())
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// Opens the gate however the test ends: the window's end waits for the threads held at it.
struct Opener(Arc<Gate>);

impl Drop for Opener {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// The link is up, the lost save landed and is not sent again yet, and the watcher tells of the
/// file.
#[test]
fn lost_save_seen_by_a_check_before_the_resend_asks_nothing() {
    for undone in [true, false] {
        let mut fx = server(&[("a.txt", b"one\n"), ("b.txt", b"bee\n")]);
        fx.open("b.txt");
        let i = fx.open("a.txt");
        typ(&mut fx.app, "two ");
        lose_own(&mut fx, i, true);
        if undone {
            undo(&mut fx, i);
        }
        fx.gate.hold_restore(fx.dir.join("b.txt"));
        let _open = Opener(fx.gate.clone());
        fx.up();
        fx.event("a.txt");
        assert!(fx.app.dialog.is_none(), "asked: {}", notices(&fx.app));
        assert_eq!(fx.state(i), DiskState::InSync, "undone {undone}");
        assert_eq!(text(&fx, i), "two one\n", "undone {undone}");
        assert_eq!(fx.app.docs[i].is_modified(), !undone);
        fx.gate.open();
        fx.settle();
        assert_eq!(fx.told(), Vec::<String>::new());
        assert!(!fx.app.docs[i].is_modified(), "undone {undone}");
        typ(&mut fx.app, "x");
        saves_unasked(&mut fx, i);
    }
}

/// As above, undone, and typed into while the check reads the file.
#[test]
fn lost_save_typed_into_while_a_check_reads_it_keeps_the_typed_text() {
    let mut fx = server(&[("a.txt", b"one\n"), ("b.txt", b"bee\n")]);
    fx.open("b.txt");
    let i = fx.open("a.txt");
    typ(&mut fx.app, "two ");
    lose_own(&mut fx, i, true);
    undo(&mut fx, i);
    fx.gate.hold_restore(fx.dir.join("b.txt"));
    let _open = Opener(fx.gate.clone());
    fx.up();
    fx.gate.close();
    let changed = FsEvent::Modified(fx.dir.join("a.txt"));
    fx.app.apply_place_event(fx.place, changed);
    assert_eq!(place_jobs::pending(&fx.app), 1, "the check is held");
    typ(&mut fx.app, "x");
    fx.gate.open_jobs();
    quiet(&mut fx.app);
    assert!(fx.app.dialog.is_none(), "asked: {}", notices(&fx.app));
    assert_eq!(text(&fx, i), "xone\n");
    assert!(fx.app.docs[i].is_modified());
    assert_eq!(
        fx.state(i),
        DiskState::InSync,
        "the server has its own save"
    );
    fx.gate.open();
    fx.settle();
    saves_unasked(&mut fx, i);
}

/// No reconnect follows that would tell the tab what the server has.
#[test]
fn lost_save_on_a_link_that_stays_up_reads_as_modified_once_undone() {
    for (landed, undone_first) in [(true, false), (true, true), (false, false)] {
        let (mut fx, i) = timed_out(landed);
        if undone_first {
            undo(&mut fx, i);
        }
        fx.event("a.txt");
        if !undone_first {
            undo(&mut fx, i);
        }
        let case = format!("landed {landed}, undone first {undone_first}");
        assert!(fx.app.dialog.is_none(), "{case}: {}", notices(&fx.app));
        assert_eq!(text(&fx, i), "one\n", "{case}");
        assert!(fx.app.docs[i].is_modified(), "{case}");
        assert_eq!(fx.state(i), DiskState::InSync, "{case}");
        saves_unasked(&mut fx, i);
    }
}

#[test]
fn lost_save_on_a_link_that_stays_up_is_settled_by_a_reload_or_a_reconnect() {
    let (mut fx, i) = timed_out(true);
    undo(&mut fx, i);
    file::reload_doc(&mut fx.app, i);
    quiet(&mut fx.app);
    assert_eq!(text(&fx, i), "two one\n");
    assert!(!fx.app.docs[i].is_modified(), "the server has this text");
    typ(&mut fx.app, "x");
    saves_unasked(&mut fx, i);

    for undone in [false, true] {
        let (mut fx, i) = timed_out(true);
        fx.drop_link();
        not_now(&mut fx);
        if undone {
            undo(&mut fx, i);
        }
        back(&mut fx);
        assert_eq!(text(&fx, i), if undone { "one\n" } else { "two one\n" });
        assert_eq!(fx.app.docs[i].is_modified(), undone);
        assert_eq!(fx.told(), Vec::<String>::new());
        typ(&mut fx.app, "x");
        saves_unasked(&mut fx, i);
    }
}

/// The folder cannot be written any more, so the save is refused when it is sent again.
#[test]
fn lost_save_that_cannot_be_sent_again_leaves_no_tab_that_looks_saved() {
    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    for landed in [true, false] {
        let (mut fx, i) = edited();
        lose_own(&mut fx, i, landed);
        undo(&mut fx, i);
        let locked = ReadOnly::new(&fx.disk);
        back(&mut fx);
        drop(locked);
        assert!(fx.app.dialog.is_none(), "asked: {}", notices(&fx.app));
        assert_eq!(fx.state(i), DiskState::InSync, "landed {landed}");
        if landed {
            assert_eq!(text(&fx, i), "two one\n");
            assert!(!fx.app.docs[i].is_modified());
            assert_eq!(fx.told(), ["a.txt"]);
            typ(&mut fx.app, "x");
        } else {
            assert_eq!(text(&fx, i), "one\n");
            assert!(fx.app.docs[i].is_modified(), "the save may still land");
        }
        saves_unasked(&mut fx, i);
    }
}

/// Without a word about the file, any tab on it is looked at as after a change.
#[test]
fn lost_save_sent_again_without_an_answer_has_the_file_looked_at() {
    for typed in [false, true] {
        let mut fx = server(&[("a.txt", b"one\n")]);
        let i = fx.open("a.txt");
        if typed {
            typ(&mut fx.app, "x");
        }
        fx.write("a.txt", b"theirs\n");
        let saves = vec![(fx.dir.join("a.txt"), None)];
        place_jobs::saves_resent(&mut fx.app, fx.place, saves);
        quiet(&mut fx.app);
        if typed {
            assert_eq!(text(&fx, i), "xone\n");
            assert_eq!(fx.state(i), DiskState::ChangedOnDisk);
            save_asks(&mut fx, i);
        } else {
            assert_eq!(text(&fx, i), "theirs\n");
            assert!(!fx.app.docs[i].is_modified());
        }
    }
}

/// The file goes after its save was sent again, and the window hears of the save only then.
#[test]
fn lost_save_of_a_file_deleted_since_keeps_the_deleted_mark() {
    for recreated in [false, true] {
        // Lost first, so it is the first one sent again.
        let (mut fx, i) = timed_out(false);
        let c = fx.open("c.txt");
        typ(&mut fx.app, "my ");
        lose(&mut fx, c, "c.txt", false, |app| {
            file::save_doc(app, c);
        });
        fx.gate.hold_restore(fx.dir.join("c.txt"));
        let _open = Opener(fx.gate.clone());
        fx.up();
        until_on_disk(&fx, "a.txt", "two one\n");
        // Answered once the save under way is.
        fx.event("a.txt");
        assert_eq!(fx.state(i), DiskState::InSync);
        fx.delete("a.txt");
        fx.event("a.txt");
        assert_eq!(fx.state(i), DiskState::DeletedOnDisk);
        // Keep.
        answer(&mut fx.app, 2);
        if recreated {
            fx.write("a.txt", b"two one\n");
        }
        fx.gate.open();
        fx.settle();
        let want = if recreated {
            DiskState::InSync
        } else {
            DiskState::DeletedOnDisk
        };
        assert_eq!(fx.state(i), want);
        assert!(!fx.app.docs[i].is_modified(), "this text was saved");
        assert!(!fx.app.docs[c].is_modified());
        assert!(fx.app.dialog.is_none(), "asked: {}", notices(&fx.app));
    }
}

#[test]
fn lost_save_undone_before_the_reconnect_shows_the_servers_text() {
    for landed in [true, false] {
        let (mut fx, i) = edited();
        lose_own(&mut fx, i, landed);
        undo(&mut fx, i);
        assert_eq!(text(&fx, i), "one\n");
        assert!(!fx.app.docs[i].is_modified());
        back(&mut fx);
        assert_eq!(disk(&fx, "a.txt"), "two one\n", "landed {landed}");
        assert_eq!(text(&fx, i), "two one\n", "landed {landed}");
        assert!(!fx.app.docs[i].is_modified());
        assert_eq!(fx.state(i), DiskState::InSync);
        assert_eq!(fx.told(), ["a.txt"], "landed {landed}");
        undo(&mut fx, i);
        assert_eq!(text(&fx, i), "one\n");
        assert!(fx.app.docs[i].is_modified(), "the server has another text");
        saves_unasked(&mut fx, i);
    }
}

#[test]
fn lost_save_undone_after_the_reconnect_reads_as_modified() {
    for landed in [true, false] {
        let (mut fx, i) = edited();
        lose_own(&mut fx, i, landed);
        back(&mut fx);
        assert!(!fx.app.docs[i].is_modified(), "the server has this text");
        assert_eq!(fx.told(), Vec::<String>::new());
        undo(&mut fx, i);
        assert_eq!(text(&fx, i), "one\n");
        assert!(fx.app.docs[i].is_modified(), "landed {landed}");
        saves_unasked(&mut fx, i);
    }
}

#[test]
fn lost_save_of_a_tab_typed_into_since_keeps_the_text_and_asks_nothing() {
    for landed in [true, false] {
        let (mut fx, i) = edited();
        lose_own(&mut fx, i, landed);
        typ(&mut fx.app, "x");
        back(&mut fx);
        assert_eq!(text(&fx, i), "two xone\n", "landed {landed}");
        assert!(fx.app.docs[i].is_modified());
        assert_eq!(fx.told(), Vec::<String>::new());
        saves_unasked(&mut fx, i);
    }
}

/// Undone, then typed into: the last saved text of the tab is not what the server has.
#[test]
fn lost_save_undone_and_typed_over_keeps_the_text_and_asks_nothing() {
    let (mut fx, i) = edited();
    lose_own(&mut fx, i, true);
    undo(&mut fx, i);
    typ(&mut fx.app, "x");
    back(&mut fx);
    assert_eq!(text(&fx, i), "xone\n");
    undo(&mut fx, i);
    assert!(fx.app.docs[i].is_modified(), "the server has another text");
    typ(&mut fx.app, "y");
    saves_unasked(&mut fx, i);
}

#[test]
fn lost_save_of_a_closed_tab_is_sent_and_told_to_nobody() {
    let (mut fx, i) = edited();
    lose_own(&mut fx, i, false);
    fx.app.close_doc(i);
    back(&mut fx);
    assert_eq!(disk(&fx, "a.txt"), "two one\n");
    assert_eq!(fx.told(), Vec::<String>::new());
    let i = fx.open("a.txt");
    assert_eq!(text(&fx, i), "two one\n");
    typ(&mut fx.app, "x");
    saves_unasked(&mut fx, i);
}

/// The answer of the lost save is still held by an open dialog when the link is back.
#[test]
fn lost_save_sent_again_before_the_tab_took_its_failure_is_not_forgotten() {
    let (mut fx, i) = edited();
    fx.links.lock().unwrap().last().unwrap().1.cut_answers();
    file::save_doc(&mut fx.app, i);
    let end = Instant::now() + PATIENCE;
    while disk(&fx, "a.txt") != "two one\n" {
        assert!(Instant::now() < end, "the save never reached the server");
        std::thread::sleep(Duration::from_millis(1));
    }
    fx.drop_link();
    undo(&mut fx, i);
    assert_eq!(place_jobs::pending(&fx.app), 1);
    back(&mut fx);
    assert_eq!(text(&fx, i), "two one\n");
    assert!(!fx.app.docs[i].is_modified());
}

#[test]
fn lost_save_typed_into_while_the_reload_runs_keeps_the_typed_text() {
    let (mut fx, i) = edited();
    lose_own(&mut fx, i, true);
    undo(&mut fx, i);
    fx.back_held(Way::Agree);
    assert_eq!(place_jobs::pending(&fx.app), 1, "the reload is held");
    typ(&mut fx.app, "x");
    fx.gate.open();
    quiet(&mut fx.app);
    assert_eq!(text(&fx, i), "xone\n");
    assert!(fx.app.docs[i].is_modified());
    assert_eq!(
        fx.state(i),
        DiskState::InSync,
        "the server has its own save"
    );
    saves_unasked(&mut fx, i);
}

/// As above, but the server's file changed once more before the reload read it.
#[test]
fn lost_save_typed_into_while_the_reload_reads_a_foreign_text_asks() {
    let (mut fx, i) = edited();
    lose_own(&mut fx, i, true);
    undo(&mut fx, i);
    fx.back_held(Way::Agree);
    typ(&mut fx.app, "x");
    fx.write("a.txt", b"theirs\n");
    fx.gate.open();
    quiet(&mut fx.app);
    assert_eq!(text(&fx, i), "xone\n");
    save_asks(&mut fx, i);
}

#[test]
fn lost_save_whose_reload_meets_a_second_drop_does_not_look_saved() {
    let (mut fx, i) = edited();
    lose_own(&mut fx, i, true);
    undo(&mut fx, i);
    fx.back_held(Way::Agree);
    assert_eq!(fx.told(), ["a.txt"]);
    fx.drop_link();
    fx.gate.open();
    not_now(&mut fx);
    assert_eq!(text(&fx, i), "one\n");
    assert!(fx.app.docs[i].is_modified(), "the server has another text");
    back(&mut fx);
    assert_eq!(text(&fx, i), "one\n");
    assert!(fx.app.docs[i].is_modified(), "the server has another text");
    saves_unasked(&mut fx, i);
}

#[test]
fn lost_save_as_of_another_tab_is_not_the_tabs_own() {
    for typed in [false, true] {
        let mut fx = server(&[("a.txt", b"one\n"), ("b.txt", b"bee\n")]);
        let a = fx.open("a.txt");
        let b = fx.open("b.txt");
        typ(&mut fx.app, "my ");
        let target = fx.dir.join("a.txt");
        let doc = DocRef::of(&fx.app, b);
        let fs = fx.app.places.fs(fx.place).unwrap();
        let seen = fs.seen(&At::new(fx.place, target.clone())).unwrap();
        lose(&mut fx, b, "a.txt", true, |app| {
            place_jobs::answer_replace(app, &doc, target, Some(seen));
        });
        if typed {
            fx.app.set_active(a);
            typ(&mut fx.app, "x");
        }
        back(&mut fx);
        assert_eq!(fx.told(), ["a.txt"], "typed {typed}");
        assert_eq!(text(&fx, b), "my bee\n");
        if typed {
            assert_eq!(text(&fx, a), "xone\n");
            save_asks(&mut fx, a);
        } else {
            assert_eq!(text(&fx, a), "my bee\n");
            assert!(!fx.app.docs[a].is_modified());
        }
    }
}

#[test]
fn lost_save_refused_for_a_foreign_change_shows_it_or_asks() {
    for undone in [true, false] {
        let (mut fx, i) = edited();
        lose_own(&mut fx, i, false);
        fx.write("a.txt", b"theirs\n");
        if undone {
            undo(&mut fx, i);
        }
        back(&mut fx);
        assert_eq!(fx.told(), ["a.txt"], "undone {undone}");
        if undone {
            assert_eq!(text(&fx, i), "theirs\n");
            assert!(!fx.app.docs[i].is_modified());
        } else {
            assert_eq!(text(&fx, i), "two one\n");
            save_asks(&mut fx, i);
        }
        assert_eq!(disk(&fx, "a.txt"), "theirs\n");
    }
}
