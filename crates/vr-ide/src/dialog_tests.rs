//! T6: palette, dialogs, go-to-line, external-change prompt and the quit guard, driven
//! through the `App` API (no terminal).

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Focus};
use crate::app_tests::{app_with_file, test_app};
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::ui::dialog::DialogWidget;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

fn text(app: &App) -> String {
    app.active_doc().unwrap().buffer.text().to_string()
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn palette_filters_by_fuzzy_name_and_shows_keys() {
    let (mut app, _) = test_app(Path::new("/p"));
    // Opened by its keymap keys (ctrl+shift+p, f1 by default), never a hard-coded one.
    app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
    assert_eq!(app.focus, Focus::Palette);
    let all = app.palette.as_ref().unwrap().items.len();
    assert!(all > 10, "{all}");
    typ(&mut app, "sav");
    let p = app.palette.as_ref().unwrap();
    assert!(p.items.len() < all);
    let save = p.items.iter().find(|i| i.name == "file.save").unwrap();
    assert_eq!(save.keys, "ctrl+s");
    assert!(
        p.items.iter().all(|i| i.name != "edit.undo"),
        "{:?}",
        p.items
    );
    // Matched by command name as well as title.
    let p = app.palette.as_mut().unwrap();
    p.input.set("nav.goto");
    crate::commands::palette::refilter(&mut app);
    assert_eq!(app.palette.as_ref().unwrap().items[0].name, "nav.goto_line");
    // The search commands are listed by their names.
    app.palette
        .as_mut()
        .unwrap()
        .input
        .set("search.replace_project");
    crate::commands::palette::refilter(&mut app);
    assert_eq!(
        app.palette.as_ref().unwrap().items[0].name,
        "search.replace_project"
    );
}

#[test]
fn palette_enter_runs_command() {
    let (_d, path, mut app, _) = app_with_file("hello\n");
    typ(&mut app, "x");
    app.run_command("app.palette", CmdArgs::None);
    typ(&mut app, "save");
    // "Save" ranks above "Save As" for "save".
    assert_eq!(app.palette.as_ref().unwrap().items[0].name, "file.save");
    app.handle_key(key(KeyCode::Enter));
    assert!(app.palette.is_none());
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xhello\n");
    // Up/Down pick another row; Enter runs that one.
    app.run_command("app.palette", CmdArgs::None);
    typ(&mut app, "line");
    let names: Vec<&str> = app
        .palette
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.name)
        .collect();
    let dup = names
        .iter()
        .position(|n| *n == "edit.duplicate_line")
        .unwrap();
    for _ in 0..dup {
        app.handle_key(key(KeyCode::Down));
    }
    app.handle_key(key(KeyCode::Up));
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(text(&app), "xhello\nxhello\n");
}

#[test]
fn palette_escape_closes() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    app.handle_key(key(KeyCode::F(1)));
    assert!(app.palette.is_some(), "f1 opens the palette");
    typ(&mut app, "zz");
    app.handle_key(key(KeyCode::Esc));
    assert!(app.palette.is_none());
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(
        text(&app),
        "a\n",
        "typing went to the palette, not the buffer"
    );
}

fn prompt_text(app: &App) -> Option<String> {
    match &app.dialog.as_ref()?.widget {
        DialogWidget::Prompt(p) => Some(p.input.text().to_string()),
        DialogWidget::Confirm(_) => None,
    }
}

fn submit(app: &mut App, s: &str) {
    for _ in 0..prompt_text(app).unwrap().chars().count() {
        app.handle_key(key(KeyCode::Backspace));
    }
    typ(app, s);
    app.handle_key(key(KeyCode::Enter));
}

fn cursor(app: &App) -> vr_core::Pos {
    let doc = app.active_doc().unwrap();
    vr_core::text::char_to_pos(doc.buffer.text(), doc.buffer.selection().primary().head)
}

#[test]
fn goto_line_asks_nothing_over_a_picture() {
    let (d, _p, mut app, _) = app_with_file("one\ntwo\n");
    std::fs::write(d.path().join("p.svg"), "<svg/>").unwrap();
    app.open_path(&d.path().join("p.svg")).unwrap();
    app.run_command("nav.goto_line", CmdArgs::None);
    assert!(app.dialog.is_none());
    assert_eq!(app.notices.back().unwrap().text, app.t("nav.no_file"));
}

#[test]
fn goto_line_moves_cursor_and_clamps() {
    let (_d, _p, mut app, _) = app_with_file("one\ntwo\nthree\n");
    app.handle_key(ctrl('g'));
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::GotoLine)
    ));
    submit(&mut app, "2");
    assert!(app.dialog.is_none());
    assert_eq!(cursor(&app), vr_core::Pos { line: 1, col: 0 });
    app.handle_key(ctrl('g'));
    submit(&mut app, "3:4");
    assert_eq!(cursor(&app), vr_core::Pos { line: 2, col: 3 });
    // Clamped to the last line and to the line's end.
    app.handle_key(ctrl('g'));
    submit(&mut app, "99:99");
    assert_eq!(cursor(&app), vr_core::Pos { line: 3, col: 0 });
    app.handle_key(ctrl('g'));
    submit(&mut app, "1:99");
    assert_eq!(cursor(&app), vr_core::Pos { line: 0, col: 3 });
    // Not a number: the prompt stays with an error.
    app.handle_key(ctrl('g'));
    submit(&mut app, "abc");
    match &app.dialog.as_ref().unwrap().widget {
        DialogWidget::Prompt(p) => assert!(p.error.is_some()),
        DialogWidget::Confirm(_) => panic!("prompt expected"),
    }
    app.handle_key(key(KeyCode::Esc));
    assert!(app.dialog.is_none());
    assert_eq!(cursor(&app), vr_core::Pos { line: 0, col: 3 });
}

fn confirm_buttons(app: &App) -> Vec<String> {
    match &app.dialog.as_ref().expect("a dialog").widget {
        DialogWidget::Confirm(c) => c.buttons.clone(),
        DialogWidget::Prompt(_) => panic!("confirm dialog expected"),
    }
}

/// Chooses the button labelled `label` with the keyboard.
fn choose(app: &mut App, label: &str) {
    let i = confirm_buttons(app)
        .iter()
        .position(|b| b == label)
        .unwrap_or_else(|| panic!("no {label:?} in {:?}", confirm_buttons(app)));
    for _ in 0..8 {
        app.handle_key(key(KeyCode::Left));
    }
    let selected = match &app.dialog.as_ref().unwrap().widget {
        DialogWidget::Confirm(c) => c.selected,
        DialogWidget::Prompt(_) => unreachable!(),
    };
    let n = confirm_buttons(app).len();
    for _ in 0..(i + n - selected) % n {
        app.handle_key(key(KeyCode::Right));
    }
    app.handle_key(key(KeyCode::Enter));
}

fn two_modified() -> (tempfile::TempDir, App) {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::write(d.path().join("b.txt"), "b\n").unwrap();
    typ(&mut app, "1");
    app.open_path(Path::new("b.txt")).unwrap();
    typ(&mut app, "2");
    (d, app)
}

#[test]
fn quit_with_unsaved_asks() {
    // Cancel: nothing happens.
    let (d, mut app) = two_modified();
    app.handle_key(ctrl('q'));
    assert!(!app.quit);
    assert_eq!(confirm_buttons(&app), ["Save all", "Discard", "Cancel"]);
    choose(&mut app, "Cancel");
    assert!(!app.quit && app.dialog.is_none());
    // Esc is Cancel too; a held ctrl+q does not answer the dialog.
    app.handle_key(ctrl('q'));
    app.handle_key(ctrl('q'));
    assert!(!app.quit);
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.quit && app.dialog.is_none());

    // Save all writes every modified file, then quits.
    app.handle_key(ctrl('q'));
    choose(&mut app, "Save all");
    assert!(app.quit);
    assert_eq!(
        std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
        "1a\n"
    );
    assert_eq!(
        std::fs::read_to_string(d.path().join("b.txt")).unwrap(),
        "2b\n"
    );

    // Discard keeps the buffers in recovery and says where after the terminal is restored.
    let state = tempfile::tempdir().unwrap();
    let (d, mut app) = two_modified();
    app.recovery_dir = Some(state.path().join("recovery"));
    app.handle_key(ctrl('q'));
    choose(&mut app, "Discard");
    assert!(app.quit);
    assert_eq!(
        std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
        "a\n"
    );
    let kept = std::fs::read_dir(state.path().join("recovery"))
        .unwrap()
        .count();
    assert_eq!(kept, 2);
    let msg = app.exit_messages.join("\n");
    assert!(
        msg.contains(&state.path().join("recovery").display().to_string()),
        "{msg}"
    );

    // Recovery cannot be written: the app does not quit and shows the error.
    let (_d, mut app) = two_modified();
    let blocker = tempfile::NamedTempFile::new().unwrap();
    app.recovery_dir = Some(blocker.path().join("recovery"));
    app.handle_key(ctrl('q'));
    choose(&mut app, "Discard");
    assert!(!app.quit);
    assert_eq!(app.docs.len(), 2);
    assert!(
        notices(&app).contains("nothing was discarded"),
        "{}",
        notices(&app)
    );

    // Nothing unsaved: quit at once.
    let (_d, _p, mut app, _) = app_with_file("a\n");
    app.handle_key(ctrl('q'));
    assert!(app.quit && app.dialog.is_none());
}

#[test]
fn close_with_unsaved_asks() {
    let state = tempfile::tempdir().unwrap();
    let (d, mut app) = two_modified();
    app.recovery_dir = Some(state.path().join("recovery"));
    app.handle_key(ctrl('w'));
    assert_eq!(confirm_buttons(&app), ["Save", "Discard", "Cancel"]);
    choose(&mut app, "Cancel");
    assert_eq!(app.docs.len(), 2);
    // Save writes and closes the tab.
    app.handle_key(ctrl('w'));
    choose(&mut app, "Save");
    assert_eq!(app.docs.len(), 1);
    assert_eq!(
        std::fs::read_to_string(d.path().join("b.txt")).unwrap(),
        "2b\n"
    );
    // Recovery write fails: the tab stays open.
    app.recovery_dir = Some(d.path().join("a.txt").join("not-a-dir"));
    app.handle_key(ctrl('w'));
    choose(&mut app, "Discard");
    assert_eq!(app.docs.len(), 1);
    assert!(
        notices(&app).contains("nothing was discarded"),
        "{}",
        notices(&app)
    );
    // Discard keeps a recovery copy and closes.
    app.recovery_dir = Some(state.path().join("recovery"));
    app.handle_key(ctrl('w'));
    choose(&mut app, "Discard");
    assert!(app.docs.is_empty());
    assert_eq!(
        std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
        "a\n"
    );
    let files: Vec<_> = std::fs::read_dir(state.path().join("recovery"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "1a\n");
    assert!(notices(&app).contains("recovery"), "{}", notices(&app));
}

fn prompt_error(app: &App) -> Option<String> {
    match &app.dialog.as_ref()?.widget {
        DialogWidget::Prompt(p) => p.error.clone(),
        DialogWidget::Confirm(_) => None,
    }
}

#[test]
fn save_as_prompt() {
    let (d, path, mut app, _) = app_with_file("one\n");
    typ(&mut app, "x");
    crate::app_tests::run(&mut app, "file.save_as");
    assert_eq!(
        prompt_text(&app).as_deref(),
        Some("a.txt"),
        "starts from the current name"
    );
    // A folder or an empty name is refused in the prompt.
    std::fs::create_dir(d.path().join("sub")).unwrap();
    submit(&mut app, "sub");
    assert!(prompt_error(&app).is_some(), "folder accepted");
    submit(&mut app, "  ");
    assert!(prompt_error(&app).is_some(), "empty name accepted");
    submit(&mut app, "sub/copy.txt");
    assert!(app.dialog.is_none());
    assert_eq!(
        std::fs::read_to_string(d.path().join("sub/copy.txt")).unwrap(),
        "xone\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\n");
    assert_eq!(app.active_name(), "sub/copy.txt");
    // An existing file is replaced only after a confirmation.
    std::fs::write(d.path().join("other.txt"), "keep\n").unwrap();
    typ(&mut app, "y");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "other.txt");
    assert_eq!(confirm_buttons(&app), ["Replace", "Cancel"]);
    choose(&mut app, "Cancel");
    assert_eq!(
        std::fs::read_to_string(d.path().join("other.txt")).unwrap(),
        "keep\n"
    );
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "other.txt");
    choose(&mut app, "Replace");
    assert_eq!(
        std::fs::read_to_string(d.path().join("other.txt")).unwrap(),
        "xyone\n"
    );
    assert_eq!(app.active_name(), "other.txt");
}

#[test]
fn open_file_prompt() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    std::fs::write(d.path().join("b.txt"), "b\n").unwrap();
    app.handle_key(ctrl('o'));
    submit(&mut app, "missing.txt");
    assert!(prompt_error(&app).is_some());
    submit(&mut app, "b.txt");
    assert!(app.dialog.is_none());
    assert_eq!(app.active_name(), "b.txt");
}

fn ev_modified(app: &mut App, path: &Path) {
    app.handle_fs_event(vr_core::FsEvent::Modified(path.to_path_buf()));
}

fn is_external(app: &App, want_on_save: bool) -> bool {
    matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::ExternalChange { on_save, .. }) if *on_save == want_on_save
    )
}

#[test]
fn modified_doc_changed_on_disk_prompts() {
    // Reload: the disk text replaces the buffer as one undo step.
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "theirs\n").unwrap();
    ev_modified(&mut app, &path);
    assert!(is_external(&app, false));
    assert_eq!(confirm_buttons(&app), ["Reload", "Keep mine"]);
    choose(&mut app, "Reload");
    assert_eq!(text(&app), "theirs\n");
    assert!(!app.active_doc().unwrap().is_modified());
    app.handle_key(ctrl('z'));
    assert_eq!(text(&app), "mine old\n");

    // Keep mine: the buffer stays, the tab is marked, and saving asks before replacing.
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "theirs\n").unwrap();
    ev_modified(&mut app, &path);
    choose(&mut app, "Keep mine");
    assert!(app.dialog.is_none());
    assert_eq!(text(&app), "mine old\n");
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        vr_core::DiskState::ChangedOnDisk
    );
    app.handle_key(ctrl('s'));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
    assert!(is_external(&app, true));
    assert_eq!(confirm_buttons(&app), ["Keep mine", "Reload", "Cancel"]);
    choose(&mut app, "Cancel");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
    app.handle_key(ctrl('s'));
    choose(&mut app, "Keep mine");
    assert!(app.dialog.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine old\n");
    assert!(!app.active_doc().unwrap().is_modified());
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        vr_core::DiskState::InSync
    );
}

#[test]
fn keep_mine_replaces_only_the_version_shown() {
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "v2\n").unwrap();
    app.handle_key(ctrl('s'));
    assert!(is_external(&app, true));
    // A newer version lands while the prompt is open (same length: only content differs).
    std::fs::write(&path, "v3\n").unwrap();
    choose(&mut app, "Keep mine");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "v3\n",
        "unseen version replaced"
    );
    assert!(
        is_external(&app, true),
        "asks again about the newer version"
    );
    assert!(notices(&app).contains("changed again"), "{}", notices(&app));
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine old\n");
    // The file deleted while the prompt is open is a newer version too.
    typ(&mut app, "x");
    std::fs::write(&path, "v4\n").unwrap();
    app.handle_key(ctrl('s'));
    std::fs::remove_file(&path).unwrap();
    choose(&mut app, "Keep mine");
    assert!(!path.exists());
    assert!(is_external(&app, true));
}

#[test]
fn deleted_on_disk_marks_tab() {
    // Unmodified: marked, no prompt.
    let (_d, path, mut app, _) = app_with_file("keep\n");
    std::fs::remove_file(&path).unwrap();
    app.handle_fs_event(vr_core::FsEvent::Removed(path.clone()));
    assert!(app.dialog.is_none());
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        vr_core::DiskState::DeletedOnDisk
    );

    // Modified: Save (recreate) / Close.
    let (_d, path, mut app, _) = app_with_file("keep\n");
    typ(&mut app, "x");
    std::fs::remove_file(&path).unwrap();
    app.handle_fs_event(vr_core::FsEvent::Removed(path.clone()));
    assert_eq!(confirm_buttons(&app), ["Save (recreate)", "Close", "Keep"]);
    choose(&mut app, "Save (recreate)");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xkeep\n");
    assert_eq!(
        app.active_doc().unwrap().disk_state,
        vr_core::DiskState::InSync
    );

    let state = tempfile::tempdir().unwrap();
    let (_d, path, mut app, _) = app_with_file("keep\n");
    app.recovery_dir = Some(state.path().join("recovery"));
    typ(&mut app, "x");
    std::fs::remove_file(&path).unwrap();
    app.handle_fs_event(vr_core::FsEvent::Removed(path.clone()));
    choose(&mut app, "Close");
    assert!(app.docs.is_empty());
    assert_eq!(
        std::fs::read_dir(state.path().join("recovery"))
            .unwrap()
            .count(),
        1
    );
    // Esc keeps the buffer (marked).
    let (_d, path, mut app, _) = app_with_file("keep\n");
    typ(&mut app, "x");
    std::fs::remove_file(&path).unwrap();
    app.handle_fs_event(vr_core::FsEvent::Removed(path.clone()));
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.docs.len(), 1);
    assert_eq!(text(&app), "xkeep\n");
}

/// Races a writer against one Enter that writes the file: `prepare` leaves `shown` on disk
/// and the dialog ready for Enter. Asserts the strict D77 rule (conflict copies count as
/// kept), that a refused write asks again, and that both outcomes occurred. `held`: Enter
/// reaches the commit seam (`seam::on_next_commit`), see [`race_enter_on`].
fn race_enter(name: &str, shown: &[u8], held: bool, prepare: impl Fn(&mut App, &Path)) {
    use vr_core::testutil::WriterMode;
    race_enter_on(
        name,
        &[WriterMode::InPlace, WriterMode::TempRename],
        shown,
        std::time::Duration::ZERO,
        held,
        |app, path| {
            prepare(app, path);
            path.to_path_buf()
        },
        |app| is_external(app, true),
    );
}

/// [`race_enter`] on the file `prepare` returns (it may be another file, or one that does
/// not exist: `shown` empty), with the writer started up to `lead` before Enter, while the
/// prompt is still open. Success means the active document is saved to that file; a refusal
/// must leave `asks_again` true. `held`: Enter passes the commit seam, so some runs also hold
/// Enter at its commit until a writer version is in place.
fn race_enter_on(
    name: &str,
    modes: &[vr_core::testutil::WriterMode],
    shown: &[u8],
    lead: std::time::Duration,
    held: bool,
    prepare: impl Fn(&mut App, &Path) -> std::path::PathBuf,
    asks_again: impl Fn(&App) -> bool,
) {
    use std::time::Duration;
    use vr_core::testutil::{
        RacingWriter, assert_exchange_proofs_known, assert_no_lost_write_swapping, timed,
    };
    const STEPS: u32 = 40;
    const MIN_STEP: Duration = Duration::from_micros(300);
    const HELD_RUNS: u32 = 8;
    // How a run places the writer against Enter. `Sweep` races them at an offset; the others
    // fix the order, so each outcome and the race are reached without relying on scheduling:
    // `Before` waits until the writer has put a version in place (the save must be refused),
    // `After` starts the writer once Enter has returned (the save must succeed), `Held(n)`
    // starts a writer of `n` versions from inside Enter, at the commit seam, and holds Enter
    // there until its first version is in place (the save must be refused). That version is
    // complete before the save's own freshness check, so the save is refused there, before a
    // temp file is written. With one version nothing else changes the file, so a save that
    // replaces it always fails; with more, later versions keep changing the file while the
    // refusal and the prompt shown again read it.
    #[derive(Clone, Copy)]
    enum Place {
        Sweep(Duration),
        Before,
        After,
        Held(usize),
    }
    for &mode in modes {
        // Writer-start-to-Enter-end time of every sweep run.
        let spans = std::cell::RefCell::new(Vec::<Duration>::new());
        // (saved, a writer version began while Enter ran): the second shows the run raced Enter.
        let run_one = |place: Place| -> (bool, bool) {
            let (d, own, mut app, _) = app_with_file("old\n");
            let path = prepare(&mut app, &own);
            if shown.is_empty() {
                assert!(!path.exists());
            } else {
                assert_eq!(std::fs::read(&path).unwrap(), shown);
            }
            let ours = text(&app).into_bytes();
            let started = std::time::Instant::now();
            let start = |offset| {
                RacingWriter::start_after(offset, &path, mode, Duration::from_micros(300), 6)
            };
            // `Held`: the writer the commit seam started.
            let held_writer: std::rc::Rc<std::cell::RefCell<Option<RacingWriter>>> =
                Default::default();
            let mut writer = match place {
                Place::Sweep(offset) => Some(start(offset)),
                Place::Before => {
                    let w = start(Duration::ZERO);
                    w.wait_for_versions(1, Duration::from_secs(30));
                    Some(w)
                }
                Place::After => None,
                Place::Held(n) => {
                    let (slot, target) = (held_writer.clone(), path.clone());
                    crate::commands::file::seam::on_next_commit(move || {
                        let w = RacingWriter::start(&target, mode, Duration::from_micros(300), n);
                        w.wait_for_versions(1, Duration::from_secs(30));
                        *slot.borrow_mut() = Some(w);
                    });
                    None
                }
            };
            // A lead makes some writes land before Enter, while the prompt is still open.
            std::thread::sleep(lead);
            let enter_at = std::time::Instant::now();
            let (_, run) = timed(
                || {
                    app.handle_key(key(KeyCode::Enter));
                    let doc = app.active_doc().unwrap();
                    !doc.is_modified() && doc.path.as_deref() == Some(path.as_path())
                },
                |saved| *saved,
            );
            if matches!(place, Place::Sweep(_)) {
                spans
                    .borrow_mut()
                    .push(run.finished.duration_since(started));
            }
            if matches!(place, Place::After) {
                writer = Some(start(Duration::ZERO));
            }
            if matches!(place, Place::Held(_)) {
                writer = held_writer.borrow_mut().take();
                assert!(
                    writer.is_some(),
                    "{name} {mode:?}: Enter never reached the commit seam"
                );
            }
            let versions = writer.unwrap().stop();
            assert_exchange_proofs_known(d.path(), &versions);
            let final_bytes = std::fs::read(&path).unwrap();
            let kept: Vec<Vec<u8>> = std::fs::read_dir(d.path())
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.to_string_lossy().contains(".vr-ide-conflict-"))
                .map(|p| std::fs::read(p).unwrap())
                .collect();
            assert_no_lost_write_swapping(shown, &final_bytes, &ours, &versions, run, &kept);
            if !run.ok {
                // A writer landing inside the restore step of the protocol leaves a conflict
                // copy (`Outcome::Kept`): the save then ends with an error notice that says where
                // the other version is kept, not with the prompt again. Both tell the user.
                let told_of_copy = !kept.is_empty() && notices(&app).contains("kept at");
                assert!(
                    asks_again(&app) || told_of_copy,
                    "a refused write asks again; dialog: {:?}; notices: {}",
                    app.dialog.as_ref().map(|d| &d.widget),
                    notices(&app)
                );
            }
            let raced = versions
                .iter()
                .any(|v| enter_at <= v.begun && v.begun < run.finished);
            (run.ok, raced)
        };
        let (mut ok_count, mut refused, mut raced) = (0, 0, 0);
        // Success needs the writer's first write to land after Enter has put our bytes in
        // place. Under load (fsyncs queued behind other tests) Enter can take longer than a
        // fixed sweep spans, so each sweep (up to 5) spans twice the median writer-start-to-
        // Enter-end time of the sweep runs so far (the median: one run stalled by the load
        // must not stretch every later step past Enter), and stops once both outcomes
        // occurred and a write began while Enter ran (the only window where one can be lost).
        // The first sweep keeps the fine step around Enter. Every run is checked.
        let mut step = MIN_STEP;
        for i in 0..5 * STEPS {
            if i > 0 && i % STEPS == 0 {
                if ok_count > 0 && refused > 0 && raced > 0 {
                    break;
                }
                let mut sorted = spans.borrow().clone();
                sorted.sort_unstable();
                step = MIN_STEP.max(sorted[sorted.len() / 2] * 2 / STEPS);
            }
            let (ok, during) = run_one(Place::Sweep(step * (i % STEPS)));
            if ok {
                ok_count += 1;
            } else {
                refused += 1;
            }
            if during {
                raced += 1;
            }
        }
        let (swept, swept_refused) = (raced, refused);
        // With every core busy and a tmpfs (fsync returns at once), Enter is a short call that
        // never blocks and the writer thread gets no core while it runs: the sweep can then
        // miss Enter in every run. These runs put a version inside Enter whatever the load,
        // between taking the version to replace and the commit, where it must be refused.
        let held_runs = if held { HELD_RUNS } else { 0 };
        for i in 0..held_runs {
            let (ok, during) = run_one(Place::Held(if i % 2 == 0 { 1 } else { 6 }));
            assert!(
                !ok,
                "{name} {mode:?}: saved over a version created while Enter ran"
            );
            assert!(
                during,
                "{name} {mode:?}: the held writer's version began outside Enter"
            );
            refused += 1;
            raced += 1;
        }
        // The other fixed-order runs below cannot put a write inside Enter: the sweep or the
        // held runs must have.
        assert!(
            raced > 0,
            "{name} {mode:?}: no writer version began while Enter ran (ok={ok_count} \
             refused={refused})"
        );
        // An outcome the sweep never reached is produced with the order fixed. A held run puts
        // its version in place only once Enter runs, so it does not stand in for `Before` (a
        // version already in place when Enter begins).
        if ok_count == 0 {
            assert!(
                run_one(Place::After).0,
                "{name} {mode:?}: refused with no writer running"
            );
            ok_count += 1;
        }
        if swept_refused == 0 {
            assert!(
                !run_one(Place::Before).0,
                "{name} {mode:?}: saved over a version the writer had put in place"
            );
            refused += 1;
        }
        eprintln!(
            "{name} {mode:?}: ok={ok_count} refused={refused} raced={raced} (sweep {swept}, \
             held {held_runs})"
        );
    }
}

/// D64 through the App: "Keep mine" on the save prompt, with a writer rewriting the file while
/// the choice is carried out, never replaces a version the user was not shown.
#[test]
fn keep_mine_never_loses_a_concurrent_write() {
    const SHOWN: &[u8] = b"agent v1\n";
    race_enter("keep_mine", SHOWN, true, |app, path| {
        typ(app, "mine ");
        std::fs::write(path, SHOWN).unwrap();
        app.handle_key(ctrl('s'));
        assert!(is_external(app, true));
        // Select Keep mine now so only Enter runs while the writer is active.
        app.handle_key(key(KeyCode::Left));
        app.handle_key(key(KeyCode::Left));
        assert_eq!(
            match &app.dialog.as_ref().unwrap().widget {
                DialogWidget::Confirm(c) => c.buttons[c.selected].as_str(),
                DialogWidget::Prompt(_) => "",
            },
            "Keep mine"
        );
    });
}

// ---- fix round 1 -------------------------------------------------------------------------

/// Save As with the prefilled name (the document's own path) is a Save: a file changed on
/// disk is never replaced without the external-change prompt (D64).
#[test]
fn save_as_to_own_path_checks_freshness_like_save() {
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "agent\n").unwrap();
    app.run_command("file.save_as", CmdArgs::None);
    assert_eq!(prompt_text(&app).as_deref(), Some("a.txt"));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "agent\n",
        "Save As replaced an unseen version"
    );
    assert!(is_external(&app, true), "the D81 prompt opens");
    // The same path spelled differently is still the own path.
    app.handle_key(key(KeyCode::Esc));
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "./a.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "agent\n");
    assert!(is_external(&app, true));
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine old\n");
    // Unchanged on disk: saved at once.
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text(&app));
    assert!(!app.active_doc().unwrap().is_modified());
}

/// Save As + Enter on the prefilled name with a writer racing it: same rule as Save.
#[test]
fn save_as_to_own_path_never_loses_a_concurrent_write() {
    race_enter("save_as_own", b"old\n", true, |app, _| {
        typ(app, "mine ");
        app.run_command("file.save_as", CmdArgs::None);
        assert_eq!(prompt_text(app).as_deref(), Some("a.txt"));
    });
}

fn recovery_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
                .collect()
        })
        .unwrap_or_default()
}

/// Reload replaces unsaved edits only after they are in the recovery folder; a failed
/// recovery write leaves the buffer as it was (M1).
#[test]
fn reload_keeps_unsaved_edits_in_recovery() {
    let state = tempfile::tempdir().unwrap();
    let rec = state.path().join("recovery");
    // From the event prompt.
    let (_d, path, mut app, _) = app_with_file("old\n");
    app.recovery_dir = Some(rec.clone());
    typ(&mut app, "mine ");
    std::fs::write(&path, "theirs\n").unwrap();
    ev_modified(&mut app, &path);
    choose(&mut app, "Reload");
    assert_eq!(text(&app), "theirs\n");
    assert_eq!(recovery_files(&rec), ["mine old\n"]);
    assert!(notices(&app).contains("recovery"), "{}", notices(&app));
    // A later quit has nothing unsaved, and the edits are still in recovery.
    app.handle_key(ctrl('q'));
    assert!(app.quit);

    // From the file.reload command.
    let rec2 = state.path().join("recovery2");
    let (_d, path, mut app, _) = app_with_file("old\n");
    app.recovery_dir = Some(rec2.clone());
    typ(&mut app, "x");
    std::fs::write(&path, "new\n").unwrap();
    app.run_command("file.reload", CmdArgs::None);
    assert_eq!(text(&app), "new\n");
    assert_eq!(recovery_files(&rec2), ["xold\n"]);

    // Recovery cannot be written: no reload.
    let (_d, path, mut app, _) = app_with_file("old\n");
    let blocker = tempfile::NamedTempFile::new().unwrap();
    app.recovery_dir = Some(blocker.path().join("recovery"));
    typ(&mut app, "mine ");
    std::fs::write(&path, "theirs\n").unwrap();
    app.handle_key(ctrl('s'));
    choose(&mut app, "Reload");
    assert_eq!(text(&app), "mine old\n");
    assert!(app.active_doc().unwrap().is_modified());
    assert!(
        notices(&app).contains("nothing was discarded"),
        "{}",
        notices(&app)
    );
    app.run_command("file.reload", CmdArgs::None);
    assert_eq!(text(&app), "mine old\n");
}

fn at(app: &mut App, k: KeyEvent, t: std::time::Instant) {
    app.handle_key_at(k, t);
}

/// Legacy terminals report a held key's auto-repeat as presses, and an Enter typed just as
/// a prompt opens was meant for the editor: neither answers a dialog (M2, D80).
#[test]
fn held_or_in_flight_enter_never_answers_a_dialog() {
    use std::time::{Duration as D, Instant};
    let enter = key(KeyCode::Enter);

    // Palette "close" + Enter held: the Close dialog opens, repeats choose nothing.
    let (_d, path, mut app, _) = app_with_file("a\n");
    app.enter_settle = crate::app::ENTER_SETTLE;
    app.enter_repeat_gap = crate::app::ENTER_REPEAT_GAP;
    typ(&mut app, "x");
    let t0 = Instant::now();
    at(
        &mut app,
        KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
        t0,
    );
    for c in "close file".chars() {
        at(&mut app, key(KeyCode::Char(c)), t0 + D::from_secs(1));
    }
    let mut t = t0 + D::from_secs(2);
    at(&mut app, enter, t);
    assert_eq!(confirm_buttons(&app), ["Save", "Discard", "Cancel"]);
    t += D::from_millis(500);
    for _ in 0..40 {
        at(&mut app, enter, t);
        t += D::from_millis(33);
    }
    assert!(
        app.dialog.is_some(),
        "a held Enter answered the Close dialog"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    // Released, then pressed on purpose.
    at(&mut app, enter, t + D::from_secs(1));
    assert!(app.dialog.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xa\n");

    // The palette ignores an Enter that arrives right after it opened.
    let (_d, _path, mut app, _) = app_with_file("a\n");
    app.enter_settle = crate::app::ENTER_SETTLE;
    app.enter_repeat_gap = crate::app::ENTER_REPEAT_GAP;
    typ(&mut app, "x");
    let t0 = Instant::now();
    at(
        &mut app,
        KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
        t0,
    );
    // An Enter right after the palette opened (meant for the editor) runs nothing.
    at(&mut app, enter, t0 + D::from_millis(100));
    assert!(app.palette.is_some());

    // A watcher prompt opening while the user types Enter in the editor.
    let (_d, path2, mut app2, _) = app_with_file("keep\n");
    app2.enter_settle = crate::app::ENTER_SETTLE;
    app2.enter_repeat_gap = crate::app::ENTER_REPEAT_GAP;
    typ(&mut app2, "x");
    let t0 = Instant::now();
    at(&mut app2, enter, t0);
    std::fs::remove_file(&path2).unwrap();
    app2.handle_fs_event(vr_core::FsEvent::Removed(path2.clone()));
    assert!(app2.dialog.is_some());
    at(&mut app2, enter, t0 + D::from_millis(150));
    assert!(
        app2.dialog.is_some(),
        "an in-flight Enter answered the prompt"
    );
    assert!(
        !path2.exists(),
        "an in-flight Enter recreated a deleted file"
    );
    // The default of a prompt that opens by itself writes nothing.
    at(&mut app2, enter, t0 + D::from_secs(2));
    assert!(app2.dialog.is_none());
    assert!(!path2.exists());
    assert_eq!(app2.docs.len(), 1);
}

/// An open dialog takes every key, paste and chord: none of them reaches the buffer.
#[test]
fn input_while_a_dialog_is_open_never_edits_the_buffer() {
    let (_d, _p, mut app, _) = app_with_file("a\n");
    typ(&mut app, "x");
    app.handle_key(ctrl('q'));
    assert!(app.dialog.is_some());
    typ(&mut app, "abc");
    app.handle_paste("pasted");
    app.handle_key(ctrl('z'));
    app.handle_key(ctrl('v'));
    app.handle_key(key(KeyCode::Backspace));
    assert_eq!(text(&app), "xa\n");
    assert!(app.dialog.is_some() && !app.quit);
    // The same for a prompt: the text goes into its input only.
    app.handle_key(key(KeyCode::Esc));
    app.run_command("file.save_as", CmdArgs::None);
    app.handle_paste("zz");
    typ(&mut app, "q");
    app.handle_key(ctrl('z'));
    assert_eq!(prompt_text(&app).as_deref(), Some("a.txtzzq"));
    assert_eq!(text(&app), "xa\n");
}

/// Save As onto a file open in another tab never leaves two tabs on one path: an unmodified
/// tab is closed after the write; a modified one makes the prompt refuse the name.
#[test]
fn save_as_onto_a_file_open_in_another_tab() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    let b = d.path().join("b.txt");
    std::fs::write(&b, "b\n").unwrap();
    app.open_path(&b).unwrap();
    app.set_active(0);
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "b.txt");
    choose(&mut app, "Replace");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "xa\n");
    let paths: Vec<_> = app.docs.iter().map(|d| d.path.clone().unwrap()).collect();
    assert_eq!(paths, std::slice::from_ref(&b), "one tab per path");
    assert_eq!(text(&app), "xa\n");

    // The other tab has unsaved changes: refused, nothing written.
    let (d, _p, mut app, _) = app_with_file("a\n");
    let b = d.path().join("b.txt");
    std::fs::write(&b, "b\n").unwrap();
    app.open_path(&b).unwrap();
    typ(&mut app, "y");
    app.set_active(0);
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "b.txt");
    assert!(
        prompt_error(&app).is_some_and(|e| e.contains("unsaved")),
        "{:?}",
        prompt_error(&app)
    );
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b\n");
    assert_eq!(app.docs.len(), 2);
}

/// Replace overwrites only the version of the target that existed when the Replace prompt
/// opened; a newer one asks again (B2, D87).
#[test]
fn replace_never_overwrites_a_version_written_after_the_prompt() {
    let (d, _p, mut app, _) = app_with_file("a\n");
    let other = d.path().join("other.txt");
    std::fs::write(&other, "keep\n").unwrap();
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "other.txt");
    assert_eq!(confirm_buttons(&app), ["Replace", "Cancel"]);
    std::fs::write(&other, "agent v2\n").unwrap();
    choose(&mut app, "Replace");
    assert_eq!(
        std::fs::read_to_string(&other).unwrap(),
        "agent v2\n",
        "Replace overwrote a version the user was not asked about"
    );
    assert!(
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::ReplaceFile { .. })
        ),
        "asks again"
    );
    assert!(notices(&app).contains("changed"), "{}", notices(&app));
    assert_eq!(app.active_name(), "a.txt");
    choose(&mut app, "Replace");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "xa\n");
    assert_eq!(app.active_name(), "other.txt");
}

fn is_replace(app: &App) -> bool {
    matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::ReplaceFile { .. })
    )
}

/// Replace with a writer rewriting the target while the choice is carried out: only the
/// version the prompt was about is ever replaced; a refusal asks again (B2, D87).
#[test]
fn replace_never_loses_a_concurrent_write() {
    use vr_core::testutil::WriterMode;
    const SHOWN: &[u8] = b"agent v1\n";
    race_enter_on(
        "replace",
        &[WriterMode::InPlace, WriterMode::TempRename],
        SHOWN,
        std::time::Duration::from_millis(3),
        true,
        |app, own| {
            let other = own.with_file_name("other.txt");
            std::fs::write(&other, SHOWN).unwrap();
            typ(app, "mine ");
            app.run_command("file.save_as", CmdArgs::None);
            submit(app, "other.txt");
            assert!(is_replace(app));
            app.handle_key(key(KeyCode::Left));
            assert_eq!(
                match &app.dialog.as_ref().unwrap().widget {
                    DialogWidget::Confirm(c) => c.buttons[c.selected].as_str(),
                    DialogWidget::Prompt(_) => "",
                },
                "Replace"
            );
            other
        },
        is_replace,
    );
}

/// Save As to a new name with a writer creating that file while Enter is handled: a file
/// created meanwhile is never replaced; the Replace prompt asks about it. Any refusal leaves a
/// prompt open.
#[test]
fn save_as_new_name_never_loses_a_concurrent_create() {
    use vr_core::testutil::WriterMode;
    race_enter_on(
        "save_as_new",
        &[WriterMode::TempRename],
        b"",
        std::time::Duration::from_millis(1),
        true,
        |app, own| {
            typ(app, "mine ");
            app.run_command("file.save_as", CmdArgs::None);
            for _ in 0.."a.txt".len() {
                app.handle_key(key(KeyCode::Backspace));
            }
            typ(app, "new.txt");
            own.with_file_name("new.txt")
        },
        // Back in a prompt with the reason: Replace (created meanwhile) or the name prompt
        // with its error (the version could not be read at submit, or the create failed).
        |app| is_replace(app) || prompt_error(app).is_some(),
    );
}

/// A target that is not a regular file (a device) is refused in the prompt.
#[test]
fn save_as_refuses_a_non_regular_target() {
    let (_d, path, mut app, _) = app_with_file("a\n");
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "/dev/null");
    assert!(prompt_error(&app).is_some(), "{:?}", app.dialog);
    assert_eq!(app.active_name(), "a.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
}

fn confirm_message(app: &App) -> String {
    match &app.dialog.as_ref().expect("a dialog").widget {
        DialogWidget::Confirm(c) => c.message.clone(),
        DialogWidget::Prompt(_) => panic!("confirm dialog expected"),
    }
}

/// (a) After a refusal no fresh version can be read (the file keeps changing): the prompt
/// comes back with the error in it, the choice writes nothing until a version is taken.
#[test]
fn refused_choice_reprompts_when_no_version_can_be_taken() {
    use crate::commands::file::seam;
    // Replace.
    let (d, _p, mut app, _) = app_with_file("a\n");
    let other = d.path().join("other.txt");
    std::fs::write(&other, "keep\n").unwrap();
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "other.txt");
    std::fs::write(&other, "agent v2\n").unwrap();
    seam::fail_next_versions(1);
    choose(&mut app, "Replace");
    assert!(is_replace(&app), "no prompt; notices: {}", notices(&app));
    assert!(
        confirm_message(&app).contains("keeps changing"),
        "{}",
        confirm_message(&app)
    );
    // Without a version Replace writes nothing; it takes one and asks again.
    choose(&mut app, "Replace");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "agent v2\n");
    assert!(is_replace(&app), "no prompt; notices: {}", notices(&app));
    choose(&mut app, "Replace");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "xa\n");
    assert!(app.dialog.is_none());

    // Keep mine.
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "v2\n").unwrap();
    app.handle_key(ctrl('s'));
    std::fs::write(&path, "v3 longer\n").unwrap();
    seam::fail_next_versions(1);
    choose(&mut app, "Keep mine");
    assert!(
        is_external(&app, true),
        "no prompt; notices: {}",
        notices(&app)
    );
    assert!(
        confirm_message(&app).contains("keeps changing"),
        "{}",
        confirm_message(&app)
    );
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v3 longer\n");
    assert!(
        is_external(&app, true),
        "no prompt; notices: {}",
        notices(&app)
    );
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine old\n");

    // The save prompt itself cannot read a version: it opens anyway, writing nothing.
    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "v2\n").unwrap();
    seam::fail_next_versions(1);
    app.handle_key(ctrl('s'));
    assert!(
        is_external(&app, true),
        "no prompt; notices: {}",
        notices(&app)
    );
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2\n");
    assert!(
        is_external(&app, true),
        "no prompt; notices: {}",
        notices(&app)
    );
}

/// (b) The commit ends with a conflict copy (or any other error): the same prompt comes back
/// with the error in it.
#[test]
fn refused_choice_with_an_error_reprompts_with_it() {
    use crate::commands::file::seam;
    let (d, _p, mut app, _) = app_with_file("a\n");
    let other = d.path().join("other.txt");
    std::fs::write(&other, "keep\n").unwrap();
    typ(&mut app, "x");
    app.run_command("file.save_as", CmdArgs::None);
    submit(&mut app, "other.txt");
    seam::fail_next_commit("another version was kept at other.txt.vr-ide-conflict-1-1");
    choose(&mut app, "Replace");
    assert!(is_replace(&app), "no prompt; notices: {}", notices(&app));
    assert!(
        confirm_message(&app).contains("kept at"),
        "{}",
        confirm_message(&app)
    );
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep\n");
    choose(&mut app, "Replace");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "xa\n");

    let (_d, path, mut app, _) = app_with_file("old\n");
    typ(&mut app, "mine ");
    std::fs::write(&path, "v2\n").unwrap();
    app.handle_key(ctrl('s'));
    seam::fail_next_commit("another version was kept at a.txt.vr-ide-conflict-1-1");
    choose(&mut app, "Keep mine");
    assert!(
        is_external(&app, true),
        "no prompt; notices: {}",
        notices(&app)
    );
    assert!(
        confirm_message(&app).contains("kept at"),
        "{}",
        confirm_message(&app)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2\n");
}

/// FR-8: Keep mine that recreates a file deleted while the prompt was open brings its
/// explorer row back although the watcher drops the event of that (own) write.
#[test]
fn keep_mine_recreating_a_deleted_file_brings_its_row_back() {
    let (d, path, mut app, _) = app_with_file("old\n");
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut app);
    app.start_watcher();
    app.watch_root();
    let listed = |app: &App| app.explorer.rows.iter().any(|r| r.path == path);
    assert!(listed(&app));
    typ(&mut app, "mine ");
    std::fs::write(&path, "agent v2\n").unwrap();
    app.handle_key(ctrl('s'));
    assert!(is_external(&app, true), "notices: {}", notices(&app));
    std::fs::remove_file(&path).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while listed(&app) {
        assert!(std::time::Instant::now() < deadline, "row never dropped");
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.drain_fs_events();
    }
    // The first choice is refused (the version changed), the second recreates the file.
    choose(&mut app, "Keep mine");
    assert!(is_external(&app, true), "notices: {}", notices(&app));
    choose(&mut app, "Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine old\n");
    assert!(listed(&app), "no row after Keep mine recreated the file");
    drop(d);
}

/// T21: the palette's key column shows each command's one key, in both keyboard modes;
/// palette-only commands show none.
#[test]
fn palette_key_column_shows_the_one_key() {
    for enhanced in [true, false] {
        let (mut app, _) = test_app(Path::new("/p"));
        app.keyboard_enhanced = enhanced;
        app.run_command("app.palette", CmdArgs::None);
        let items = app.palette.as_ref().unwrap().items.clone();
        let keys = |name: &str| items.iter().find(|i| i.name == name).unwrap().keys.clone();
        // The palette does not list itself.
        for &(_, k, cmd) in crate::app_tests::KEYSET_V2
            .iter()
            .filter(|e| e.2 != "app.palette")
        {
            assert_eq!(keys(cmd), k, "{cmd} {enhanced}");
        }
        assert_eq!(keys("edit.indent"), "tab", "{enhanced}");
        for cmd in [
            "search.project",
            "focus.cycle",
            "search.replace_project",
            "file.reload",
            "explorer.new_folder",
        ] {
            assert_eq!(keys(cmd), "", "{cmd} {enhanced}");
        }
        assert_eq!(keys("explorer.toggle"), "", "{enhanced}");
        assert_eq!(keys("terminal.toggle"), "ctrl+`", "{enhanced}");
        assert_eq!(keys("edit.redo"), "ctrl+y", "{enhanced}");
        assert_eq!(keys("file.save"), "ctrl+s", "{enhanced}");
        assert!(items.iter().all(|i| !i.keys.contains(" / ")));
        assert!(items.iter().all(|i| !i.keys.contains("alt")));
    }
}

/// S2-12: the SSH dialog widgets — secret input (SEC-S2-8), secret prompt, guarded and timed
/// confirm (SEC-S2-17, D-SSH2-4) and the form dialog (UI spec S3).
mod widgets {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Position;
    use ratatui::text::Span;

    use crate::app_tests::test_app;
    use crate::commands::dialog::DialogAction;
    use crate::i18n::Lang;
    use crate::ssh_conn::secret_store::MAX_SECRET_LEN;
    use crate::theme::Theme;
    use crate::ui::dialog::{
        ConfirmDialog, DialogWidget, FormDialog, FormEvent, FormField, FormFocus, FormLine,
        Outcome, PromptDialog, SECRET_MASK, SecretInput, SecretKey, Tone,
    };

    const CANARY: &str = "CANARY-PW-s2-12";
    const GUARD: Duration = Duration::from_millis(500);
    const TIMEOUT: Duration = Duration::from_secs(120);

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn held_enter() -> KeyEvent {
        let mut k = key(KeyCode::Enter);
        k.kind = KeyEventKind::Repeat;
        k
    }

    fn click(x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    fn type_secret(s: &mut SecretInput, text: &str) {
        for c in text.chars() {
            assert_eq!(s.handle_key(&key(KeyCode::Char(c))), SecretKey::Edited);
        }
    }

    /// The typed value, moved out of the field.
    fn value(s: &mut SecretInput) -> String {
        s.take()
            .map(|v| String::from_utf8(v.expose().to_vec()).unwrap())
            .unwrap_or_default()
    }

    fn rows(t: &Terminal<TestBackend>) -> Vec<String> {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect())
            .collect()
    }

    /// Cell coordinates of the first `needle` on screen.
    fn find(t: &Terminal<TestBackend>, needle: &str) -> Option<(u16, u16)> {
        rows(t).iter().enumerate().find_map(|(y, r)| {
            let at = r.find(needle)?;
            Some((r[..at].chars().count() as u16, y as u16))
        })
    }

    fn draw_widget(w: &mut DialogWidget, cols: u16, h: u16, now: Instant) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(cols, h)).unwrap();
        t.draw(|f| w.render_at(f, f.area(), &Theme::default(), Lang::En, now))
            .unwrap();
        t
    }

    fn draw_form(f: &mut FormDialog, cols: u16, h: u16) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(cols, h)).unwrap();
        t.draw(|fr| f.render(fr, fr.area(), &Theme::default()))
            .unwrap();
        t
    }

    fn cursor(t: &Terminal<TestBackend>) -> Position {
        t.backend().cursor_position()
    }

    fn host_key(t0: Instant) -> ConfirmDialog {
        ConfirmDialog::new(
            "Unknown Host Key",
            "First connection to web-prod: host.example, port 22. Check that the server's \
             fingerprint is:\n\nED25519 SHA256:Xk3fV0mQ0c3m5kq1Y7m3Gq6S2V0d8b1Y5H4kR9wQe2A",
            &["Accept", "Cancel"],
        )
        .starting_on(1)
        .guarded(0, GUARD, t0)
        .timing_out(TIMEOUT, Outcome::Cancelled, t0)
    }

    /// The S3-a add form: Password chosen, the key-file rows hidden.
    fn s3_form() -> FormDialog {
        let fields = vec![
            FormField::text("Name", "", "same as host"),
            FormField::text("Host", "", ""),
            FormField::number("Port", "22", 6),
            FormField::text("User", "", "from ssh config"),
            FormField::radio("Sign in", &["Default", "Password", "Key file"], 1),
            FormField::secret("Password", false, "", "saved (type to replace)"),
            FormField::text("Key file", "", "~/.ssh/id_ed25519"),
            FormField::secret("Passphrase", false, "none", "saved (type to replace)"),
            FormField::text("Start folder", "", "home folder"),
        ];
        let mut f = FormDialog::new(
            "Add SSH Connection",
            fields,
            &["Test connection", "Save", "Cancel"],
            1,
        );
        f.fields[6].hidden = true;
        f.fields[7].hidden = true;
        f.left_buttons = 1;
        f.footer = vec![FormLine::new("Kept in the system keyring.", Tone::Dim)];
        f.keys_hint = "Tab: next field · Enter: Save · Esc: Cancel".into();
        f
    }

    // ---- SecretInput and the secret prompt (SEC-S2-8) -------------------------------------

    #[test]
    fn secret_mask_hides_the_length() {
        let t0 = Instant::now();
        let long: String = CANARY.chars().cycle().take(400).collect();
        for (cols, h) in [(80, 24), (40, 12)] {
            let mut seen = None;
            for n in [1, 3, 40, 400] {
                let mut w = DialogWidget::Prompt(PromptDialog::secret(
                    "Password for web-prod",
                    "Password for deploy@host.example.",
                ));
                for c in long.chars().take(n) {
                    w.handle_key(&key(KeyCode::Char(c)));
                }
                let t = draw_widget(&mut w, cols, h, t0);
                let screen = rows(&t).join("\n");
                assert_eq!(screen.matches(SECRET_MASK).count(), 1, "{screen}");
                assert!(!screen.contains("CANARY"), "{screen}");
                let (mx, my) = find(&t, SECRET_MASK).unwrap();
                assert_eq!(
                    cursor(&t),
                    Position::new(mx + 8, my),
                    "still cursor after the mask"
                );
                let drawn = (t.backend().buffer().clone(), cursor(&t));
                match &seen {
                    None => seen = Some(drawn),
                    Some(first) => assert!(*first == drawn, "{n} chars draw other cells"),
                }
            }
        }
        // Empty: no mask, the cursor at the first cell of the input.
        let mut w = DialogWidget::Prompt(PromptDialog::secret(
            "Password for web-prod",
            "Password for deploy@host.example.",
        ));
        let t = draw_widget(&mut w, 80, 24, t0);
        assert!(find(&t, SECRET_MASK).is_none());
        let (lx, ly) = find(&t, "Password for deploy").unwrap();
        assert_eq!(
            cursor(&t),
            Position::new(lx, ly + 1),
            "input row under the label"
        );
    }

    #[test]
    fn secret_keys_append_or_clear_only() {
        let mut s = SecretInput::new();
        type_secret(&mut s, "ab");
        for k in [KeyCode::Left, KeyCode::Home, KeyCode::Right, KeyCode::End] {
            assert_eq!(
                s.handle_key(&key(k)),
                SecretKey::Kept,
                "{k:?} moves nothing"
            );
        }
        type_secret(&mut s, "c");
        assert_eq!(value(&mut s), "abc", "typing after Left/Home still appends");
        assert!(s.is_empty(), "take empties the field");

        type_secret(&mut s, "xyz");
        assert_eq!(s.handle_key(&key(KeyCode::Backspace)), SecretKey::Edited);
        assert!(s.is_empty(), "Backspace clears the whole value");
        assert_eq!(s.handle_key(&key(KeyCode::Backspace)), SecretKey::Kept);
        type_secret(&mut s, "xyz");
        s.handle_key(&key(KeyCode::Home));
        assert_eq!(s.handle_key(&key(KeyCode::Delete)), SecretKey::Edited);
        assert!(s.is_empty(), "Delete clears the whole value");

        // No undo: ctrl+z (or any other chord) is not the field's and brings nothing back.
        type_secret(&mut s, "pq");
        s.handle_key(&key(KeyCode::Backspace));
        assert_eq!(s.handle_key(&ctrl('z')), SecretKey::NotMine);
        assert!(s.is_empty());
        type_secret(&mut s, "pq");
        assert_eq!(value(&mut s), "pq");

        // Paste appends without control characters.
        assert!(s.insert_str("ab\ncd\r\t"));
        assert!(!s.insert_str("\n"));
        assert_eq!(value(&mut s), "abcd");
    }

    #[test]
    fn secret_copy_and_cut_are_refused_and_the_clipboard_untouched() {
        let mut s = SecretInput::new();
        type_secret(&mut s, CANARY);
        for k in [
            ctrl('c'),
            ctrl('x'),
            KeyEvent::new(
                KeyCode::Char('C'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            ),
        ] {
            assert_eq!(s.handle_key(&k), SecretKey::CopyRefused, "{k:?}");
        }
        assert_eq!(value(&mut s), CANARY, "the value stays");

        // Through the app: the open secret prompt takes the keys; the clipboard stays empty.
        let (mut app, clip) = test_app(Path::new("/p"));
        app.open_dialog(
            DialogWidget::Prompt(PromptDialog::secret("Password for web-prod", "Password")),
            DialogAction::GotoLine,
        );
        for c in CANARY.chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        app.handle_key(ctrl('c'));
        app.handle_key(ctrl('x'));
        assert_eq!(
            clip.contents(),
            None,
            "copy / cut never reach the clipboard"
        );
        let d = app.dialog.as_mut().expect("the prompt stays open");
        assert!(
            d.widget.take_copy_refused(),
            "the owner learns the copy was refused"
        );
        assert!(!d.widget.take_copy_refused(), "once");
        let DialogWidget::Prompt(p) = &mut d.widget else {
            unreachable!()
        };
        let v = p.take_secret().unwrap();
        assert_eq!(v.expose(), CANARY.as_bytes());
    }

    #[test]
    fn secret_never_leaves_through_debug_clone_or_outcome() {
        let mut s = SecretInput::new();
        type_secret(&mut s, CANARY);
        assert_eq!(format!("{s:?}"), "SecretInput(***)");
        let mut copy = s.clone();
        assert!(
            copy.is_empty() && copy.take().is_none(),
            "a clone holds no value"
        );

        let mut p = PromptDialog::secret("Password for web-prod", "Password");
        assert_eq!(p.handle_key(&key(KeyCode::Char('x'))), Outcome::Pending);
        p.handle_key(&key(KeyCode::Backspace));
        for c in CANARY.chars() {
            p.handle_key(&key(KeyCode::Char(c)));
        }
        let mut w = DialogWidget::Prompt(p);
        w.handle_paste("-tail");
        let out = w.handle_key(&key(KeyCode::Enter));
        assert_eq!(
            out,
            Outcome::SubmittedSecret,
            "the value never travels in the outcome"
        );
        assert_eq!(w.handle_key(&held_enter()), Outcome::Pending);
        let cloned = w.clone();
        for text in [format!("{w:?}"), format!("{cloned:?}"), format!("{out:?}")] {
            assert!(!text.contains("CANARY") && !text.contains("tail"), "{text}");
        }
        let DialogWidget::Prompt(mut c) = cloned else {
            unreachable!()
        };
        assert!(c.take_secret().is_none(), "a cloned dialog holds no value");
        let DialogWidget::Prompt(p) = &mut w else {
            unreachable!()
        };
        let v = p.take_secret().unwrap();
        assert_eq!(v.expose(), format!("{CANARY}-tail").as_bytes());
        assert_eq!(format!("{v:?}"), "Secret(***)");
        assert!(p.take_secret().is_none(), "moved out, not copied");
        assert_eq!(w.handle_key(&key(KeyCode::Esc)), Outcome::Cancelled);

        let mut f = s3_form();
        f.set_focus(FormFocus::Field(5));
        f.handle_paste(CANARY);
        assert!(!format!("{f:?}").contains("CANARY"));
        assert_eq!(f.take_secret(5).unwrap().expose(), CANARY.as_bytes());
        f.handle_paste(CANARY);
        f.clear_secrets();
        assert!(
            f.secret(5).unwrap().is_empty(),
            "clear wipes the typed value"
        );
    }

    #[test]
    fn secret_buffer_is_never_reallocated() {
        let mut s = SecretInput::new();
        let at = s.buffer_ptr();
        // 3-byte characters up to the cap, then single bytes to fill it exactly.
        for _ in 0..MAX_SECRET_LEN / 3 {
            assert_eq!(s.handle_key(&key(KeyCode::Char('ệ'))), SecretKey::Edited);
        }
        for _ in 0..MAX_SECRET_LEN % 3 {
            assert_eq!(s.handle_key(&key(KeyCode::Char('a'))), SecretKey::Edited);
        }
        assert_eq!(
            s.handle_key(&key(KeyCode::Char('a'))),
            SecretKey::Kept,
            "full"
        );
        assert!(!s.insert_str("a"), "full");
        assert_eq!(s.buffer_ptr(), at, "typing never moved the buffer");
        let v = s.take().unwrap();
        assert_eq!(
            (v.len(), v.expose().as_ptr()),
            (MAX_SECRET_LEN, at),
            "moved, not copied"
        );

        let big = "b".repeat(MAX_SECRET_LEN + 1);
        assert!(!s.insert_str(&big), "a paste over the cap adds nothing");
        assert!(s.is_empty());
    }

    #[test]
    fn secret_saved_mark_and_replace() {
        let mut s = SecretInput::saved();
        assert!(s.is_saved() && s.is_empty());
        type_secret(&mut s, "x");
        assert!(
            !s.is_saved(),
            "the first typed character starts a new value"
        );
        assert_eq!(value(&mut s), "x");

        let mut s = SecretInput::saved();
        assert_eq!(s.handle_key(&key(KeyCode::Backspace)), SecretKey::Edited);
        assert!(
            !s.is_saved() && s.is_empty(),
            "Backspace clears the saved mark"
        );
        s.set_saved(true);
        assert!(s.is_saved(), "the binding put back shows it again");
        s.set_saved(false);
        type_secret(&mut s, "y");
        s.set_saved(true);
        assert!(!s.is_saved(), "a typed value is never covered by the mark");
        assert_eq!(value(&mut s), "y");

        // Drawn: mask + dim note inside the input, cursor still after the mask.
        let mut f = s3_form();
        f.fields[5] = FormField::secret("Password", true, "", "saved (type to replace)");
        f.set_focus(FormFocus::Field(5));
        let t = draw_form(&mut f, 80, 24);
        let (x, y) = find(&t, "•••••••• saved (type to replace)").expect("saved mark");
        assert_eq!(cursor(&t), Position::new(x + 8, y));
        let note = t.backend().buffer()[(x + 9, y)].style();
        assert_eq!(note.fg, Theme::default().dim.fg, "the suffix is dim");
    }

    // ---- Guarded, timed confirm (SEC-S2-17, D-SSH2-4) -------------------------------------

    #[test]
    fn host_key_enter_on_the_default_cancels() {
        let t0 = Instant::now();
        let mut d = host_key(t0);
        assert_eq!(d.selected, 1, "starts on Cancel");
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 100)),
            Outcome::Pending
        );
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 600)),
            Outcome::Chosen(1)
        );

        // Even a dialog built to start on the guarded button never accepts by Enter there.
        let mut d = ConfirmDialog::new("Unknown Host Key", "x", &["Accept", "Cancel"])
            .starting_on(0)
            .guarded(0, GUARD, t0);
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 600)),
            Outcome::Pending
        );
        // Esc and a click still answer Cancel / the clicked button after the guard.
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Esc), ms(t0, 700)),
            Outcome::Cancelled
        );
    }

    #[test]
    fn host_key_guard_restarts_on_each_focus_move() {
        let t0 = Instant::now();
        let mut d = host_key(t0);
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Left), ms(t0, 600)),
            Outcome::Pending
        );
        assert_eq!(d.selected, 0, "Left reaches Accept");
        for at in [700, 900, 1099] {
            let out = d.handle_key_at(&key(KeyCode::Enter), ms(t0, at));
            assert_eq!(
                out,
                Outcome::Pending,
                "Enter {at} ms after open, inside the new guard"
            );
        }
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 1100)),
            Outcome::Chosen(0)
        );

        // Moving back to Cancel restarts it too; Right on the last button moves nothing.
        let mut d = host_key(t0);
        d.handle_key_at(&key(KeyCode::Left), ms(t0, 600));
        d.handle_key_at(&key(KeyCode::Right), ms(t0, 1100));
        assert_eq!(d.selected, 1);
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Esc), ms(t0, 1500)),
            Outcome::Pending
        );
        d.handle_key_at(&key(KeyCode::Right), ms(t0, 1600));
        assert_eq!(d.selected, 1, "arrows do not wrap to Accept");
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 1601)),
            Outcome::Chosen(1)
        );

        // Tab and Shift+Tab reach Accept as well, each with a new guard.
        for k in [
            key(KeyCode::Tab),
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        ] {
            let mut d = host_key(t0);
            d.handle_key_at(&k, ms(t0, 600));
            assert_eq!(d.selected, 0, "{k:?}");
            assert_eq!(
                d.handle_key_at(&key(KeyCode::Enter), ms(t0, 800)),
                Outcome::Pending
            );
            assert_eq!(
                d.handle_key_at(&key(KeyCode::Enter), ms(t0, 1100)),
                Outcome::Chosen(0)
            );
        }
    }

    #[test]
    fn host_key_guard_start_ignores_builder_order() {
        let t0 = Instant::now();
        let buttons = &["Accept", "Cancel"];
        // Each script: (key, ms after open); the outcomes and the focus after each key.
        let run = |mut d: ConfirmDialog, script: &[(KeyCode, u64)]| {
            script
                .iter()
                .map(|(k, at)| (d.handle_key_at(&key(*k), ms(t0, *at)), d.selected))
                .collect::<Vec<_>>()
        };
        let scripts: &[&[(KeyCode, u64)]] = &[
            &[(KeyCode::Enter, 100), (KeyCode::Enter, 600)],
            &[
                (KeyCode::Left, 600),
                (KeyCode::Enter, 800),
                (KeyCode::Enter, 1100),
            ],
        ];
        for (start, want) in [
            (1, [Outcome::Chosen(1), Outcome::Chosen(0)]),
            (0, [Outcome::Pending, Outcome::Pending]),
        ] {
            for script in scripts {
                let before = ConfirmDialog::new("Unknown Host Key", "x", buttons)
                    .starting_on(start)
                    .guarded(0, GUARD, t0);
                let after = ConfirmDialog::new("Unknown Host Key", "x", buttons)
                    .guarded(0, GUARD, t0)
                    .starting_on(start);
                // Started on the other button before the guard and moved after it: the last
                // `starting_on` is the start in both orders.
                let twice = ConfirmDialog::new("Unknown Host Key", "x", buttons)
                    .starting_on(1 - start)
                    .guarded(0, GUARD, t0)
                    .starting_on(start);
                let expected = run(before, script);
                assert_eq!(run(after, script), expected, "start {start}, {script:?}");
                assert_eq!(run(twice, script), expected, "start {start}, {script:?}");
            }
            // The last key of each script: Enter after the guard on the focused button.
            let last = |script: &[(KeyCode, u64)]| {
                let d = ConfirmDialog::new("Unknown Host Key", "x", buttons)
                    .guarded(0, GUARD, t0)
                    .starting_on(start);
                run(d, script).pop().unwrap().0
            };
            let got = [last(scripts[0]), last(scripts[1])];
            if start == 1 {
                assert_eq!(
                    got, want,
                    "from Cancel: Enter cancels, Left then Enter accepts"
                );
            } else {
                assert_eq!(got[0], want[0], "Enter on the start button never accepts");
            }
        }
    }

    #[test]
    fn host_key_input_in_the_guard_is_dropped() {
        let t0 = Instant::now();
        let mut d = host_key(t0);
        // Typed inside the guard: dropped, not kept for later.
        for k in [KeyCode::Left, KeyCode::Tab, KeyCode::Esc, KeyCode::Enter] {
            assert_eq!(
                d.handle_key_at(&key(k), ms(t0, 100)),
                Outcome::Pending,
                "{k:?}"
            );
        }
        assert_eq!(d.selected, 1, "the Left typed in the guard moved nothing");
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 600)),
            Outcome::Chosen(1)
        );

        // A key handled late but typed inside the guard is judged by when it was typed.
        let mut d = host_key(t0);
        d.handle_key_at(&key(KeyCode::Left), ms(t0, 600));
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 1000)),
            Outcome::Pending
        );
        assert_eq!(d.selected, 0);
        // Nothing queued: the next deliberate Enter after the guard is the first answer.
        assert_eq!(
            d.handle_key_at(&key(KeyCode::Enter), ms(t0, 1200)),
            Outcome::Chosen(0)
        );
    }

    #[test]
    fn host_key_timeout_is_cancel_even_on_accept() {
        let t0 = Instant::now();
        let mut d = host_key(t0);
        assert_eq!(
            d.next_wake(t0),
            Some(ms(t0, 500)),
            "redraw when the guard ends"
        );
        d.handle_key_at(&key(KeyCode::Left), ms(t0, 600));
        assert_eq!(d.next_wake(ms(t0, 600)), Some(ms(t0, 1100)));
        assert_eq!(d.next_wake(ms(t0, 1100)), Some(t0 + TIMEOUT));
        assert_eq!(
            d.tick(t0 + TIMEOUT - Duration::from_millis(1)),
            Outcome::Pending
        );
        assert_eq!(
            d.tick(t0 + TIMEOUT),
            Outcome::Cancelled,
            "focus on Accept, still Cancel"
        );
        assert_eq!(d.tick(t0 + TIMEOUT * 2), Outcome::Pending, "answers once");

        // A timeout configured as the guarded button still answers Cancel.
        let mut d = ConfirmDialog::new("t", "m", &["Accept", "Cancel"])
            .starting_on(1)
            .guarded(0, GUARD, t0)
            .timing_out(TIMEOUT, Outcome::Chosen(0), t0);
        let mut w = DialogWidget::Confirm(d.clone());
        assert_eq!(d.tick(t0 + TIMEOUT), Outcome::Cancelled);
        assert_eq!(
            w.tick(t0 + TIMEOUT),
            Outcome::Cancelled,
            "through the widget"
        );
    }

    #[test]
    fn host_key_click_and_held_enter() {
        let t0 = Instant::now();
        let mut w = DialogWidget::Confirm(host_key(t0));
        draw_widget(&mut w, 80, 24, t0);
        let DialogWidget::Confirm(d) = &mut w else {
            unreachable!()
        };
        let accept = d.button_areas[0];
        let at = click(accept.x + 1, accept.y);
        assert_eq!(
            d.handle_mouse_at(&at, ms(t0, 100)),
            Outcome::Pending,
            "click in the guard"
        );
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            ..at
        };
        d.handle_mouse_at(&wheel, ms(t0, 100));
        assert_eq!(d.scroll, 0, "the wheel is dropped too");
        assert_eq!(
            d.handle_mouse_at(&at, ms(t0, 600)),
            Outcome::Chosen(0),
            "click after it"
        );

        let mut d = host_key(t0);
        d.handle_key_at(&key(KeyCode::Left), ms(t0, 600));
        assert_eq!(
            d.handle_key_at(&held_enter(), ms(t0, 1200)),
            Outcome::Pending,
            "held Enter"
        );
    }

    #[test]
    fn host_key_accept_is_dim_while_guarded() {
        let t0 = Instant::now();
        let theme = Theme::default();
        let fg_at = |w: &mut DialogWidget, now: Instant| {
            let t = draw_widget(w, 80, 24, now);
            let (x, y) = find(&t, "[Accept]").unwrap();
            t.backend().buffer()[(x + 1, y)].style()
        };
        let mut w = DialogWidget::Confirm(host_key(t0));
        assert_eq!(
            fg_at(&mut w, ms(t0, 100)).fg,
            theme.dim.fg,
            "dim in the guard"
        );
        assert_eq!(
            fg_at(&mut w, ms(t0, 600)).fg,
            theme.button.fg,
            "plain after it"
        );
        w.handle_key_at(&key(KeyCode::Left), ms(t0, 600));
        let s = fg_at(&mut w, ms(t0, 700));
        assert_eq!(s.fg, theme.dim.fg, "dim again after the focus move");
        assert_eq!(s.bg, theme.button_selected.bg, "the focus still shows");
        let s = fg_at(&mut w, ms(t0, 1100));
        assert_eq!(
            (s.fg, s.bg),
            (theme.button_selected.fg, theme.button_selected.bg)
        );
    }

    #[test]
    fn footer_is_a_dim_row_under_the_buttons_and_a_dim_note_is_dim() {
        let theme = Theme::default();
        let mut d = ConfirmDialog::new("Trust", "body\n", &["Accept", "Cancel"]);
        d.note = Some("ssh said: x".into());
        d.note_dim = true;
        let hint = "Left, then Enter: Accept · Enter or Esc: Cancel";
        d.footer = Some(hint.into());
        let mut w = DialogWidget::Confirm(d);
        let t = draw_widget(&mut w, 80, 24, Instant::now());
        let (_, by) = find(&t, "[Accept] [Cancel]").unwrap();
        let (fx, fy) = find(&t, hint).expect("the footer is shown whole: it sets the width");
        assert_eq!(fy, by + 1, "the footer is the row under the buttons");
        let b = t.backend().buffer();
        assert_eq!(b[(fx, fy)].style().fg, theme.dim.fg, "footer dim");
        let (nx, ny) = find(&t, "ssh said:").unwrap();
        assert_eq!(b[(nx, ny)].style().fg, theme.dim.fg, "note dim");
        assert!(
            rows(&t)[usize::from(ny) - 1]
                .trim_matches(|c| c == ' ' || c == '│')
                .is_empty()
        );
        assert_eq!(ny + 2, by, "one blank row between the note and the buttons");
        // A short screen keeps the buttons and the footer; the message scrolls.
        let mut d = ConfirmDialog::new(
            "T",
            (0..30).map(|i| format!("l{i}\n")).collect::<String>(),
            &["OK"],
        );
        d.footer = Some("hint".into());
        let mut w = DialogWidget::Confirm(d);
        let t = draw_widget(&mut w, 40, 12, Instant::now());
        let (_, by) = find(&t, "[OK]").unwrap();
        assert_eq!(find(&t, "hint").map(|p| p.1), Some(by + 1));
        assert!(rows(&t).concat().contains("↑↓"));
    }

    #[test]
    fn unguarded_confirm_renders_and_answers_as_before() {
        let d = ConfirmDialog::new(
            "Quit",
            "2 unsaved files",
            &["Save all", "Discard", "Cancel"],
        );
        let mut a = DialogWidget::Confirm(d.clone());
        let mut b = DialogWidget::Confirm(d.clone());
        let mut ta = Terminal::new(TestBackend::new(80, 24)).unwrap();
        ta.draw(|f| a.render(f, f.area(), &Theme::default(), Lang::En))
            .unwrap();
        let tb = draw_widget(&mut b, 80, 24, Instant::now() + Duration::from_secs(3600));
        assert!(ta.backend().buffer() == tb.backend().buffer());
        assert_eq!(a.tick(Instant::now() + TIMEOUT * 10), Outcome::Pending);
        assert_eq!(a.next_wake(Instant::now()), None);
        let mut d = d;
        d.handle_key(&key(KeyCode::Left));
        assert_eq!(d.selected, 2, "Left still wraps");
        assert_eq!(
            d.handle_key(&key(KeyCode::Enter)),
            Outcome::Chosen(2),
            "at once"
        );
    }

    // ---- FormDialog (UI spec S3) ---------------------------------------------------------

    #[test]
    fn form_draws_the_s3_layout() {
        for (cols, h) in [(80, 24), (160, 48)] {
            let mut f = s3_form();
            let t = draw_form(&mut f, cols, h);
            let screen = rows(&t);
            let all = screen.join("\n");
            let (left, top) = find(&t, "┌").unwrap();
            let right = screen[top as usize].chars().position(|c| c == '┐').unwrap() as u16;
            assert_eq!(right - left + 1, 64, "inner 60 + borders + padding");
            assert!(screen[top as usize].contains(" Add SSH Connection "));
            let x0 = left + 2;
            let (nx, ny) = find(&t, "›Name").unwrap();
            assert_eq!(nx, x0 - 1, "focus mark in the padding cell");
            assert_eq!(
                cursor(&t),
                Position::new(x0 + 14, ny),
                "cursor in the Name input"
            );
            let (px, _) = find(&t, "same as host").unwrap();
            assert_eq!(px, x0 + 14, "14-cell label column");
            let input = t.backend().buffer()[(x0 + 14 + 40, ny)].style();
            assert_eq!(input.bg, Theme::default().input.bg, "46-cell input");
            for row in [
                "Host",
                "Port          22",
                "User          from ssh config",
                "Sign in       ( ) Default  (•) Password  ( ) Key file",
                "Password",
                "Start folder  home folder",
                "Kept in the system keyring.",
                "Tab: next field · Enter: Save · Esc: Cancel",
            ] {
                assert!(all.contains(row), "{row:?}\n{all}");
            }
            assert!(
                !all.contains("│ Key file") && !all.contains("Passphrase"),
                "hidden rows"
            );
            let (bx, by) = find(&t, "[Test connection]").unwrap();
            assert_eq!(bx, x0);
            let (sx, sy) = find(&t, "[Save] [Cancel]").unwrap();
            assert_eq!(
                (sy, sx + 15),
                (by, x0 + 60),
                "right group ends at the inner edge"
            );
            assert_eq!(
                screen[by as usize - 1].trim_matches(['│', ' ']),
                "",
                "blank above"
            );
            assert!(
                screen[ny as usize - 1].trim_matches(['│', ' ']).is_empty(),
                "blank under the title"
            );
        }
    }

    #[test]
    fn form_tab_order_skips_hidden_rows_and_wraps() {
        let mut f = s3_form();
        let mut seen = vec![f.focus()];
        for _ in 0..10 {
            assert_eq!(f.handle_key(&key(KeyCode::Tab)), FormEvent::None);
            seen.push(f.focus());
        }
        use FormFocus::{Button as B, Field as F};
        assert_eq!(
            seen,
            [
                F(0),
                F(1),
                F(2),
                F(3),
                F(4),
                F(5),
                F(8),
                B(0),
                B(1),
                B(2),
                F(0)
            ]
        );
        f.handle_key(&KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(f.focus(), B(2), "Shift+Tab wraps back");
        f.set_focus(F(6));
        assert_eq!(f.focus(), B(2), "a hidden field takes no focus");
        // Key file chosen: its rows show, the password row goes.
        f.fields[5].hidden = true;
        f.fields[6].hidden = false;
        f.fields[7].hidden = false;
        f.set_focus(F(4));
        let order: Vec<_> = (0..4)
            .map(|_| {
                f.handle_key(&key(KeyCode::Tab));
                f.focus()
            })
            .collect();
        assert_eq!(order, [F(6), F(7), F(8), B(0)]);
        // A focused row that becomes hidden hands the focus to the first stop.
        f.set_focus(F(7));
        f.fields[7].hidden = true;
        draw_form(&mut f, 80, 24);
        assert_eq!(f.focus(), F(0));
    }

    #[test]
    fn form_keys_and_buttons() {
        let mut f = s3_form();
        for c in "web".chars() {
            assert_eq!(f.handle_key(&key(KeyCode::Char(c))), FormEvent::Changed(0));
        }
        assert_eq!(
            f.handle_key(&key(KeyCode::Left)),
            FormEvent::None,
            "cursor move"
        );
        f.handle_key(&key(KeyCode::Char('-')));
        assert_eq!(f.text(0), Some("we-b"), "Left moves a text cursor");
        f.set_focus(FormFocus::Field(2));
        assert_eq!(
            f.handle_key(&key(KeyCode::Char('x'))),
            FormEvent::None,
            "digits only"
        );
        assert_eq!(
            f.handle_key(&key(KeyCode::Char('2'))),
            FormEvent::Changed(2)
        );
        assert_eq!(f.text(2), Some("222"));
        f.set_focus(FormFocus::Field(4));
        assert_eq!(f.handle_key(&key(KeyCode::Left)), FormEvent::Changed(4));
        assert_eq!(f.chosen(4), Some(0));
        assert_eq!(
            f.handle_key(&key(KeyCode::Left)),
            FormEvent::None,
            "stops at the end"
        );
        assert_eq!(f.handle_key(&key(KeyCode::Right)), FormEvent::Changed(4));
        f.set_focus(FormFocus::Field(5));
        type_secret(f.secret_mut(5).unwrap(), "pw");
        assert_eq!(f.handle_key(&key(KeyCode::Left)), FormEvent::None);
        assert_eq!(f.handle_key(&ctrl('c')), FormEvent::CopyRefused);
        assert_eq!(f.handle_key(&ctrl('x')), FormEvent::CopyRefused);
        assert_eq!(
            f.handle_key(&key(KeyCode::Char('d'))),
            FormEvent::Changed(5)
        );
        // Enter: Save from a field, the focused button otherwise; a held Enter does nothing.
        assert_eq!(f.handle_key(&key(KeyCode::Enter)), FormEvent::Pressed(1));
        assert_eq!(f.handle_key(&held_enter()), FormEvent::None);
        f.set_focus(FormFocus::Button(0));
        assert_eq!(f.handle_key(&key(KeyCode::Enter)), FormEvent::Pressed(0));
        f.disabled = vec![0];
        assert_eq!(
            f.handle_key(&key(KeyCode::Enter)),
            FormEvent::None,
            "dimmed button"
        );
        f.handle_key(&key(KeyCode::Right));
        assert_eq!(f.focus(), FormFocus::Button(1));
        f.handle_key(&key(KeyCode::Right));
        f.handle_key(&key(KeyCode::Right));
        assert_eq!(f.focus(), FormFocus::Button(2), "stops at the last button");
        assert_eq!(f.handle_key(&key(KeyCode::Enter)), FormEvent::Pressed(2));
        assert_eq!(f.handle_key(&key(KeyCode::Esc)), FormEvent::Cancelled);
        assert_eq!(f.take_secret(5).unwrap().expose(), b"pwd");
        // Paste: digits only into a number, appended to a secret.
        f.set_focus(FormFocus::Field(2));
        assert_eq!(f.handle_paste("2a2"), FormEvent::Changed(2));
        assert_eq!(f.text(2), Some("22222"));
        assert_eq!(f.handle_paste("ab"), FormEvent::None);
        f.set_focus(FormFocus::Field(4));
        assert_eq!(
            f.handle_paste("x"),
            FormEvent::None,
            "a radio takes no paste"
        );
    }

    #[test]
    fn form_errors_mark_and_clear_on_edit() {
        let mut f = s3_form();
        let msg = "Host: ASCII without spaces or @ % $ ' \" ` ; / \\, not starting with -.";
        f.fields[1].invalid = true;
        f.fields[1].messages = vec![FormLine::new(msg, Tone::Error)];
        f.fields[2].invalid = true;
        f.fields[3].messages = vec![FormLine::new(
            "The helper runs as root on this server.",
            Tone::Warning,
        )];
        f.set_focus(FormFocus::Field(1));
        let t = draw_form(&mut f, 80, 24);
        let (hx, hy) = find(&t, "›Host !").expect("mark after the label");
        let (mx, my) = find(&t, "Host: ASCII").unwrap();
        assert_eq!((mx, my), (hx + 1 + 14, hy + 1), "message under the input");
        assert!(find(&t, "\\, not starting").is_some(), "wrapped, not cut");
        assert_eq!(
            t.backend().buffer()[(mx, my)].style().fg,
            Theme::default().error.fg
        );
        assert!(find(&t, "Port !").is_some());
        assert_eq!(
            f.handle_key(&key(KeyCode::Char('h'))),
            FormEvent::Changed(1)
        );
        assert!(
            !f.fields[1].invalid && f.fields[1].messages.is_empty(),
            "edit clears"
        );
        assert!(f.fields[2].invalid, "other fields keep their mark");
        f.set_focus(FormFocus::Field(3));
        f.handle_key(&key(KeyCode::Char('r')));
        assert_eq!(
            f.fields[3].messages.len(),
            1,
            "a warning stays for the owner"
        );
    }

    #[test]
    fn form_mark_shows_after_every_label_length() {
        // 12-cell labels: "Start folder" (en f_start) and "Cụm mật khẩu" (vi f_passphrase).
        let vi_passphrase = "C\u{1ee5}m m\u{1ead}t kh\u{1ea9}u";
        assert_eq!(Span::raw(vi_passphrase).width(), 12);
        for cols in [80, 60] {
            for invalid in [false, true] {
                let mut f = s3_form();
                f.fields[7].hidden = false;
                f.fields[7].label = vi_passphrase.into();
                f.fields[2].invalid = invalid;
                f.fields[7].invalid = invalid;
                f.fields[8].invalid = invalid;
                let t = draw_form(&mut f, cols, 24);
                let (left, _) = find(&t, "┌").unwrap();
                let xi = left + 2 + 14;
                // Name stays valid: its row must not move when other rows are marked. A
                // 12-cell label is cut to 11 cells with its mark, so one gap cell stays.
                for (label, cut, input, marked) in [
                    ("Name", "Name", "same as host", false),
                    ("Port", "Port", "22", invalid),
                    (vi_passphrase, "C\u{1ee5}m m\u{1ead}t kh…", "none", invalid),
                    ("Start folder", "Start fold…", "home folder", invalid),
                ] {
                    let shown = if marked {
                        format!("{cut} !")
                    } else {
                        label.to_owned()
                    };
                    let (lx, ly) = find(&t, &shown).unwrap_or_else(|| {
                        panic!("{cols} cols: {shown:?}\n{}", rows(&t).join("\n"))
                    });
                    assert_eq!(lx, left + 2, "{shown:?} at the label column");
                    let row = &rows(&t)[ly as usize];
                    let at = row.chars().skip(usize::from(xi)).collect::<String>();
                    assert!(
                        at.starts_with(input),
                        "{cols} cols, {shown:?}: the input stays at the 14-cell column: {row}"
                    );
                    let gap = row.chars().nth(usize::from(xi) - 1);
                    assert_eq!(gap, Some(' '), "{cols} cols, {shown:?}: gap cell: {row}");
                }
                if invalid {
                    assert!(find(&t, "Name !").is_none(), "only invalid rows are marked");
                }
            }
        }
        // A narrow form (label column 13): the label is cut with `…`, the mark and the gap
        // cell are kept.
        let mut f = s3_form();
        f.fields[8].invalid = true;
        let t = draw_form(&mut f, 30, 24);
        let (lx, ly) =
            find(&t, "Start fol… !").unwrap_or_else(|| panic!("{}", rows(&t).join("\n")));
        let row = &rows(&t)[ly as usize];
        let after = row.chars().nth(usize::from(lx) + 12);
        assert_eq!(after, Some(' '), "gap before the input: {row}");
    }

    #[test]
    fn form_result_line_takes_up_to_two_rows() {
        let mut f = s3_form();
        let h0 = {
            let t = draw_form(&mut f, 80, 24);
            rows(&t).iter().filter(|r| r.contains('│')).count()
        };
        f.result = vec![
            FormLine::new("✓ Connected as root to host.example.", Tone::Ok),
            FormLine::new("  The helper runs as root on this server.", Tone::Warning),
            FormLine::new("third line", Tone::Plain),
        ];
        f.disabled = vec![0];
        let t = draw_form(&mut f, 80, 24);
        let h1 = rows(&t).iter().filter(|r| r.contains('│')).count();
        assert_eq!(h1, h0 + 1, "2 rows replace the blank one");
        let (_, ry) = find(&t, "✓ Connected as root").unwrap();
        let (_, wy) = find(&t, "The helper runs as root").unwrap();
        let (bx, by) = find(&t, "[Test connection]").unwrap();
        assert_eq!((wy, by), (ry + 1, ry + 2), "right above the buttons");
        assert!(find(&t, "third line").is_none());
        let dim = t.backend().buffer()[(bx + 1, by)].style();
        assert_eq!(dim.fg, Theme::default().dim.fg, "a disabled button is dim");
    }

    #[test]
    fn form_scroll_keeps_the_focus_visible() {
        let mut f = s3_form();
        f.top = vec![FormLine::new(
            "Connected now: changes apply at the next connect.",
            Tone::Plain,
        )];
        for (focus, needle) in [
            (FormFocus::Field(0), "›Name"),
            (FormFocus::Field(8), "›Start folder"),
            (FormFocus::Button(1), "Tab: next field"),
            (FormFocus::Field(3), "›User"),
            (FormFocus::Field(0), "Connected now"),
        ] {
            f.set_focus(focus);
            let t = draw_form(&mut f, 80, 10);
            assert!(
                find(&t, needle).is_some(),
                "{focus:?}: {needle}\n{}",
                rows(&t).join("\n")
            );
            assert!(rows(&t).iter().filter(|r| r.contains('│')).count() <= 8);
        }
    }

    #[test]
    fn form_secret_mask_hides_the_length() {
        let long: String = CANARY.chars().cycle().take(40).collect();
        let mut seen = None;
        for n in [3, 40] {
            let mut f = s3_form();
            f.set_focus(FormFocus::Field(5));
            for c in long.chars().take(n) {
                f.handle_key(&key(KeyCode::Char(c)));
            }
            let t = draw_form(&mut f, 80, 24);
            let (x, y) = find(&t, SECRET_MASK).unwrap();
            assert_eq!(cursor(&t), Position::new(x + 8, y));
            assert!(!rows(&t).join("").contains("CAN"));
            let drawn = (t.backend().buffer().clone(), cursor(&t));
            match &seen {
                None => seen = Some(drawn),
                Some(first) => assert!(*first == drawn, "{n} chars draw other cells"),
            }
        }
    }

    #[test]
    fn form_mouse_focuses_chooses_and_presses() {
        let mut f = s3_form();
        let t = draw_form(&mut f, 80, 24);
        let (dx, dy) = find(&t, "( ) Default").unwrap();
        assert_eq!(f.handle_mouse(&click(dx + 4, dy)), FormEvent::Changed(4));
        assert_eq!((f.chosen(4), f.focus()), (Some(0), FormFocus::Field(4)));
        let (hx, hy) = find(&t, "Host").unwrap();
        assert_eq!(f.handle_mouse(&click(hx, hy)), FormEvent::None);
        assert_eq!(f.focus(), FormFocus::Field(1));
        let (sx, sy) = find(&t, "[Save]").unwrap();
        assert_eq!(f.handle_mouse(&click(sx + 1, sy)), FormEvent::Pressed(1));
        f.disabled = vec![0];
        let (bx, by) = find(&t, "[Test connection]").unwrap();
        assert_eq!(f.handle_mouse(&click(bx + 1, by)), FormEvent::None);
        assert_eq!(f.handle_mouse(&click(0, 0)), FormEvent::None, "outside");
    }
}
