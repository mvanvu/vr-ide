//! An SVG as text and as picture (AC-14, SEC-MP-14): a switch keeps one tab per file, loses no
//! text and writes nothing; late answers find only the document they were asked for; each way in
//! opens the right form; the session keeps the choice. Also: a restored video starts no player.
//!
//! Every window has its own folder and an SSH place on the same path string, so the other
//! place's file is the decoy that must stay as it was. Disk changes are reported by hand and
//! decoders are fakes, held on channels where order matters.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::{Terminal, backend::TestBackend};
use vr_core::place::At;
use vr_core::{DiskState, FsEvent};
use vr_media::{Image, MediaError};
use vr_remote::testkit::ServerHandle;
use vr_term::{Cell, Grid, TermStatus};

use crate::app::{App, Focus};
use crate::app_tests::run;
use crate::commands::dialog::DialogAction;
use crate::commands::file::{self, OPEN_AS_TEXT};
use crate::commands::find;
use crate::commands::terminal::TermTab;
use crate::explorer_tests::{TwoPlaces, two_places};
use crate::media;
use crate::media::testing::{
    cover_with, decode_with, has_picture, image, kept_tabs, opening, play_with, settle, working,
};
use crate::place_jobs;
use crate::places::{Live, PlaceId, SshState};
use crate::recovery;
use crate::remote_explorer_tests::snapshot as tree_of;
use crate::search_tests::wait_search;
use crate::session;
use crate::slash_tests::{key, notices, titles, typ};
use crate::ui::dialog::Outcome;

/// "needle" is in line 2, from column 10.
const SVG: &str = "<svg width=\"4\" height=\"4\">\n  <title>needle</title>\n</svg>\n";
/// Another length, so a picture tells which of the two it was made from.
const NEW: &str = "<svg width=\"4\" height=\"4\">\n  <title>changed needle</title>\n</svg>\n";
const DECOY: &str = "decoy";
/// Only bounds a wait that never ends.
const PATIENCE: Duration = Duration::from_secs(20);

const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);
const NONE: KeyModifiers = KeyModifiers::NONE;

struct Fx {
    t: TwoPlaces,
    /// The place under test.
    place: PlaceId,
    /// Where that place keeps the folder, and where the other one does.
    disk: PathBuf,
    other: PathBuf,
}

/// `a.svg` holds [`SVG`] on the place under test and [`DECOY`] on the other one.
fn window(ssh: bool) -> Fx {
    let mut t = two_places("bob@devbox", "devbox");
    let (local, server) = (t.local.clone(), t.server.clone());
    let (place, disk, other) = if ssh {
        (t.ssh, server, local)
    } else {
        (PlaceId::LOCAL, local, server)
    };
    fs::write(disk.join("a.svg"), SVG).unwrap();
    fs::write(other.join("a.svg"), DECOY).unwrap();
    fs::write(disk.join("n.txt"), "notes\n").unwrap();
    // Beside the folder: a copy of unsaved text never shows up in a comparison of the folders.
    t.app.recovery_dir = Some(t.local.with_file_name("recovery"));
    t.app.explorer.visible = false;
    t.app.focus = Focus::Editor;
    decode_with(&mut t.app, |ask| Ok(by_len(ask.bytes)));
    Fx {
        t,
        place,
        disk,
        other,
    }
}

fn both() -> [Fx; 2] {
    [window(false), window(true)]
}

impl Fx {
    fn path(&self, name: &str) -> PathBuf {
        self.t.local.join(name)
    }

    fn write(&self, name: &str, body: &str) {
        fs::write(self.disk.join(name), body).unwrap();
    }

    fn delete(&self) {
        fs::remove_file(self.disk.join("a.svg")).unwrap();
    }

    /// Opens `name` the way a click in the explorer does.
    fn open(&mut self, name: &str) {
        let path = self.path(name);
        let r = place_jobs::open_at(&mut self.t.app, self.place, path, false);
        assert!(!matches!(r, Some(Err(_))), "{r:?}");
        quiet(&mut self.t.app);
    }

    /// `a.svg` as a picture, drawn, in the active tab.
    fn picture(&mut self) {
        self.open("a.svg");
        show(&mut self.t.app);
        self.is_picture(self.t.app.active, SVG);
    }

    /// `a.svg` as text in the active tab.
    fn text(&mut self) {
        let path = self.path("a.svg");
        file::open_as_text(&mut self.t.app, self.place, path, false);
        quiet(&mut self.t.app);
        self.is_text(self.t.app.active, SVG);
    }

    fn command(&mut self, name: &str) {
        run(&mut self.t.app, name);
        quiet(&mut self.t.app);
    }

    fn as_text(&mut self) {
        self.command("file.open_as_text");
    }

    fn as_picture(&mut self) {
        self.command("file.open_as_picture");
    }

    /// Keeps `a.svg` busy until the app runs its jobs ([`quiet`]).
    fn hold(&mut self) {
        let at = At::new(self.place, self.path("a.svg"));
        place_jobs::hold(&mut self.t.app, vec![at]);
    }

    /// Reports what happened to `a.svg`, as the place's watcher does, without waiting for the
    /// place's answer.
    fn tell(&mut self) {
        let path = self.path("a.svg");
        let ev = if self.disk.join("a.svg").exists() {
            FsEvent::Modified(path)
        } else {
            FsEvent::Removed(path)
        };
        if self.place.is_local() {
            self.t.app.handle_fs_event(ev);
        } else {
            self.t.app.apply_place_event(self.place, ev);
        }
    }

    fn event(&mut self) {
        self.tell();
        quiet(&mut self.t.app);
    }

    /// The list of files that changed while the server was away, which a reconnect brings.
    fn listed_as_changed(&mut self) {
        let path = self.path("a.svg");
        place_jobs::files_changed(&mut self.t.app, self.place, vec![path]);
        quiet(&mut self.t.app);
    }

    /// Takes the server's connection away; [`Fx::reconnect`] gives it back.
    fn disconnect(&mut self) -> SshState {
        let down = SshState::Disconnected { gave_up: false };
        let ws = self.t.app.places.ssh_mut(self.place).unwrap();
        std::mem::replace(&mut ws.state, down)
    }

    fn reconnect(&mut self, live: SshState) {
        self.t.app.places.ssh_mut(self.place).unwrap().state = live;
        assert!(place_jobs::connected(&self.t.app, self.place));
    }

    /// Tab `i` is `a.svg` of the place under test, an editable document that holds `text`.
    #[track_caller]
    fn is_text(&self, i: usize, text: &str) {
        self.is_text_of("a.svg", i, text);
    }

    #[track_caller]
    fn is_text_of(&self, name: &str, i: usize, text: &str) {
        let app = &self.t.app;
        let said = notices(app);
        assert!(app.docs.len() > i, "no tab {i}: {said}");
        assert!(media::svg_text(app, i), "tab {i} is no SVG text: {said}");
        assert_eq!(app.docs[i].path, Some(self.path(name)));
        assert_eq!(app.views[i].place, self.place);
        assert!(!app.docs[i].read_only, "{said}");
        assert_eq!(app.docs[i].buffer.text().to_string(), text, "{said}");
    }

    /// Tab `i` shows the picture of `a.svg` made from `body`.
    #[track_caller]
    fn is_picture(&self, i: usize, body: &str) {
        let app = &self.t.app;
        self.is_picture_tab(i);
        assert!(has_picture(app, i), "{}", media::message(app, i));
        let info = media::info(app, i);
        let made = format!("{} × 4 · TEST", body.len());
        assert!(info.starts_with(&made), "{info}");
    }

    /// Tab `i` is `a.svg` of the place under test as a picture, loaded or not: it holds no text
    /// and cannot be edited.
    #[track_caller]
    fn is_picture_tab(&self, i: usize) {
        self.is_picture_tab_of("a.svg", i);
    }

    #[track_caller]
    fn is_picture_tab_of(&self, name: &str, i: usize) {
        let app = &self.t.app;
        let said = notices(app);
        assert!(app.docs.len() > i, "no tab {i}: {said}");
        assert!(media::svg_picture(app, i), "tab {i} is no picture: {said}");
        assert_eq!(app.docs[i].path, Some(self.path(name)));
        assert_eq!(app.views[i].place, self.place);
        let doc = &app.docs[i];
        assert!(doc.read_only && !doc.is_modified(), "{said}");
        assert_eq!(doc.buffer.text().len_chars(), 0, "{said}");
    }

    /// The files of both places.
    fn disks(&self) -> [BTreeMap<PathBuf, Vec<u8>>; 2] {
        [tree_of(&self.disk), tree_of(&self.other)]
    }
}

/// Runs the app until every place job is applied.
fn quiet(app: &mut App) {
    let end = Instant::now() + PATIENCE;
    while place_jobs::pending(app) > 0 {
        assert!(Instant::now() < end, "a place job never finished");
        std::thread::sleep(Duration::from_millis(1));
        app.tick(Instant::now());
    }
}

fn draw_in(app: &mut App, w: u16, h: u16) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t.backend().buffer().clone()
}

fn draw(app: &mut App) -> Buffer {
    draw_in(app, 100, 30)
}

/// Draws and takes the answers until a frame starts no more work.
fn show_in(app: &mut App, w: u16) -> Buffer {
    for _ in 0..10 {
        let buf = draw_in(app, w, 30);
        if !working(app, app.active) {
            return buf;
        }
        settle(app, app.active);
    }
    panic!("every frame starts new work");
}

fn show(app: &mut App) -> Buffer {
    show_in(app, 100)
}

fn screen(buf: &Buffer) -> String {
    let row = |y| (0..buf.area.width).map(move |x| buf[(x, y)].symbol());
    let rows: Vec<String> = (0..buf.area.height).map(|y| row(y).collect()).collect();
    rows.join("\n")
}

/// A picture that tells which bytes it was made from: as wide as they are many.
fn by_len(bytes: &[u8]) -> Image {
    let own = (bytes.len() as u32, 4);
    image(own, own, 1)
}

/// Decoders that wait until this is finished or dropped.
struct Held {
    began: Receiver<()>,
    go: Sender<()>,
    /// Alive while the app or a worker still holds the decoder.
    worker: Weak<()>,
}

fn hold_decodes(app: &mut App) -> Held {
    let (tell, began) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let (tell, wait) = (Mutex::new(tell), Mutex::new(wait));
    let alive = Arc::new(());
    let worker = Arc::downgrade(&alive);
    decode_with(app, move |ask| {
        let _alive = &alive;
        let _ = tell.lock().unwrap().send(());
        let _ = wait.lock().unwrap().recv();
        Ok(by_len(ask.bytes))
    });
    Held { began, go, worker }
}

impl Held {
    fn wait(&self) {
        self.began.recv_timeout(PATIENCE).expect("a decode began");
    }

    /// Lets the held decode end, and returns once the app got its answer. A worker drops its
    /// decoder only after it answered; the app gets another one first.
    fn finish(self, app: &mut App) {
        decode_with(app, |ask| Ok(by_len(ask.bytes)));
        drop(self.go);
        let end = Instant::now() + PATIENCE;
        while self.worker.upgrade().is_some() {
            assert!(Instant::now() < end, "the worker never ended");
            std::thread::sleep(Duration::from_millis(1));
        }
        app.tick(Instant::now());
    }
}

/// A second later than now: a press right after an open may be the end of a double click.
fn mouse(app: &mut App, kind: MouseEventKind, at: (u16, u16), modifiers: KeyModifiers) {
    let ev = MouseEvent {
        kind,
        column: at.0,
        row: at.1,
        modifiers,
    };
    app.handle_mouse_at(ev, Instant::now() + Duration::from_secs(1));
}

fn click(app: &mut App, at: (u16, u16)) {
    mouse(app, DOWN, at, NONE);
    mouse(app, UP, at, NONE);
}

fn answer(app: &mut App, button: usize) {
    let d = app.dialog.take().expect("a dialog");
    crate::commands::dialog::answer(app, d, Outcome::Chosen(button));
    quiet(app);
}

/// The text selected in the active tab.
fn selected(app: &App) -> String {
    let doc = app.active_doc().expect("a tab");
    let sel = doc.buffer.selection().primary();
    let (from, to) = (sel.anchor.min(sel.head), sel.anchor.max(sel.head));
    doc.buffer.text().slice(from..to).to_string()
}

/// The identity of each tab's document: every switch gives the tab another one.
fn documents(app: &App) -> Vec<u64> {
    app.docs.iter().map(|d| d.id()).collect()
}

// ---- the explorer's menu -------------------------------------------------------------------------

fn find_row(fx: &Fx, name: &str) -> Option<usize> {
    let path = fx.path(name);
    let rows = &fx.t.app.explorer.rows;
    rows.iter()
        .position(|r| r.place == fx.place && !r.header && r.path == path)
}

/// The explorer row of `name` in the place under test, once its folder is listed. A server's
/// late listing is announced to a watch only, so the folder is asked again after the watch is
/// there.
fn listed_row(fx: &mut Fx, name: &str) -> usize {
    fx.t.app.explorer.visible = true;
    fx.t.app.ensure_place_watches();
    fx.t.app.explorer.reload_all();
    let end = Instant::now() + PATIENCE;
    loop {
        if let Some(i) = find_row(fx, name) {
            return i;
        }
        assert!(Instant::now() < end, "{name} was never listed");
        std::thread::sleep(Duration::from_millis(1));
        fx.t.app.drain_fs_events();
    }
}

/// Right-clicks the drawn row of `name`.
fn open_menu(fx: &mut Fx, name: &str) {
    let i = listed_row(fx, name);
    let (path, place) = (fx.path(name), fx.place);
    let app = &mut fx.t.app;
    app.explorer.cursor = i;
    app.explorer.follow_cursor = true;
    draw(app);
    let area = app.explorer.area;
    let at = (area.x + 3, area.y + (i - app.explorer.drawn_top) as u16);
    mouse(app, MouseEventKind::Down(MouseButton::Right), at, NONE);
    mouse(app, MouseEventKind::Up(MouseButton::Right), at, NONE);
    let row = app.explorer.current().expect("a row");
    assert_eq!((row.place, &row.path), (place, &path), "the wrong row");
    assert!(app.explorer.menu.is_some(), "{name}: no menu");
}

/// Whether the open menu's "Open as Text" can be chosen; `None` when it is not there.
fn menu_offer(app: &App) -> Option<bool> {
    let menu = app.explorer.menu.as_ref().expect("a menu");
    let label = app.cmd_title(&OPEN_AS_TEXT);
    let item = menu.items.iter().find(|i| i.label == label)?;
    Some(item.enabled)
}

/// Clicks the menu's "Open as Text".
fn choose_as_text(app: &mut App) {
    let menu = app.explorer.menu.as_ref().expect("a menu");
    let label = app.cmd_title(&OPEN_AS_TEXT);
    let i = (menu.items.iter())
        .position(|i| i.label == label)
        .expect("the item");
    let at = (menu.area.x + 2, menu.area.y + 1 + i as u16);
    click(app, at);
    quiet(app);
}

// ---- the switch ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Way {
    Menu,
    Palette,
    Label,
}

#[test]
fn every_way_to_the_text_keeps_the_tab_and_the_files_and_the_text_can_be_saved() {
    for way in [Way::Menu, Way::Palette, Way::Label] {
        for mut fx in both() {
            fx.write("z.txt", "last\n");
            let before = fx.disks();
            fx.open("n.txt");
            fx.picture();
            fx.open("z.txt");
            fx.t.app.set_active(1);
            show(&mut fx.t.app);
            match way {
                Way::Menu => {
                    open_menu(&mut fx, "a.svg");
                    choose_as_text(&mut fx.t.app);
                }
                Way::Palette => {
                    run(&mut fx.t.app, "app.palette");
                    typ(&mut fx.t.app, "Open as Text");
                    assert_eq!(titles(&fx.t.app)[0], "Open as Text");
                    key(&mut fx.t.app, KeyCode::Enter);
                }
                Way::Label => {
                    let at = fx.t.app.media.text_at;
                    click(&mut fx.t.app, (at.x, at.y));
                }
            }
            quiet(&mut fx.t.app);
            fx.is_text(1, SVG);
            let app = &fx.t.app;
            assert_eq!((app.docs.len(), app.active), (3, 1), "{way:?}");
            assert_eq!(app.focus, Focus::Editor, "{way:?}");
            assert_eq!(kept_tabs(app), 0, "{way:?}");
            assert_eq!(fx.disks(), before, "{way:?}: a file changed");

            typ(&mut fx.t.app, "x");
            fx.command("file.save");
            let saved = fs::read_to_string(fx.disk.join("a.svg")).unwrap();
            assert_eq!(saved, format!("x{SVG}"), "{}", notices(&fx.t.app));
            assert_eq!(tree_of(&fx.other), before[1], "{way:?}: the other place");
        }
    }
}

#[test]
fn the_text_becomes_a_picture_in_the_same_tab_and_nothing_is_written() {
    for mut fx in both() {
        let before = fx.disks();
        fx.text();
        fx.open("n.txt");
        fx.t.app.set_active(0);
        fx.as_picture();
        show(&mut fx.t.app);
        fx.is_picture(0, SVG);
        assert_eq!((fx.t.app.docs.len(), fx.t.app.active), (2, 0));
        fx.as_text();
        fx.is_text(0, SVG);
        assert_eq!(fx.t.app.docs.len(), 2);
        assert_eq!(fx.disks(), before);
    }
}

#[test]
fn a_switch_acts_only_on_the_tab_of_its_place() {
    for ssh_is_active in [false, true] {
        let mut fx = window(ssh_is_active);
        fs::write(fx.other.join("a.svg"), NEW).unwrap();
        let path = fx.path("a.svg");
        for place in [PlaceId::LOCAL, fx.t.ssh] {
            place_jobs::open_at(&mut fx.t.app, place, path.clone(), false);
            quiet(&mut fx.t.app);
            show(&mut fx.t.app);
        }
        let mine = usize::from(ssh_is_active);
        let theirs = 1 - mine;
        fx.t.app.set_active(mine);
        fx.as_text();
        fx.is_text(mine, SVG);
        assert!(media::svg_picture(&fx.t.app, theirs));
        // Both as text, then only one back.
        fx.t.app.set_active(theirs);
        fx.as_text();
        assert_eq!(fx.t.app.docs[theirs].buffer.text().to_string(), NEW);
        fx.t.app.set_active(mine);
        fx.as_picture();
        fx.is_picture_tab(mine);
        assert!(media::svg_text(&fx.t.app, theirs));
        assert_eq!(fx.t.app.docs.len(), 2);
    }
}

#[test]
fn a_switch_to_a_file_that_is_gone_leaves_the_picture_and_says_so_once() {
    for mut fx in both() {
        fx.picture();
        fx.delete();
        fx.t.app.notices.clear();
        fx.as_text();
        fx.is_picture(0, SVG);
        let app = &fx.t.app;
        assert_eq!(app.docs.len(), 1);
        assert_eq!(app.notices.len(), 1, "{}", notices(app));
        assert!(notices(app).contains("a.svg"), "{}", notices(app));
        fx.write("a.svg", SVG);
        fx.as_text();
        fx.is_text(0, SVG);
    }
}

#[test]
fn a_switch_to_the_text_without_a_connection_leaves_the_picture() {
    let mut fx = window(true);
    fx.picture();
    let live = fx.disconnect();
    fx.t.app.notices.clear();
    fx.as_text();
    fx.is_picture(0, SVG);
    let app = &fx.t.app;
    assert_eq!(app.docs.len(), 1, "the decoy of this machine opened");
    assert_eq!(app.notices.len(), 1, "{}", notices(app));
    fx.reconnect(live);
    fx.as_text();
    fx.is_text(0, SVG);
}

/// The connection is gone when the switch is asked for, or only once its turn comes.
#[test]
fn a_switch_to_the_picture_without_a_connection_leaves_the_text() {
    for (waits, deleted) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("waits: {waits}, deleted: {deleted}");
        let mut fx = window(true);
        fx.text();
        let before = documents(&fx.t.app);
        if waits {
            fx.hold();
            run(&mut fx.t.app, "file.open_as_picture");
        }
        let live = fx.disconnect();
        if deleted {
            fx.delete();
        }
        fx.t.app.notices.clear();
        if !waits {
            run(&mut fx.t.app, "file.open_as_picture");
        }
        quiet(&mut fx.t.app);
        fx.is_text(0, SVG);
        assert_eq!(documents(&fx.t.app), before, "{what}");
        let said = notices(&fx.t.app);
        assert_eq!(fx.t.app.notices.len(), 1, "{what}: {said}");
        fx.reconnect(live);
        if deleted {
            fx.listed_as_changed();
            fx.as_picture();
            fx.is_text(0, SVG);
            assert_eq!(documents(&fx.t.app), before, "{what}");
        } else {
            fx.as_picture();
            show(&mut fx.t.app);
            fx.is_picture(0, SVG);
        }
    }
}

#[test]
fn the_text_in_place_of_a_picture_is_the_newest_recent_file() {
    let mut fx = window(false);
    fx.picture();
    fx.open("n.txt");
    assert_eq!(fx.t.app.recent.first(), Some(&fx.path("n.txt")));
    fx.text();
    assert_eq!(fx.t.app.docs.len(), 2);
    assert_eq!(fx.t.app.recent.first(), Some(&fx.path("a.svg")));
}

#[test]
fn a_command_for_the_form_a_tab_already_has_changes_nothing() {
    for mut fx in both() {
        let svg_only = fx.t.app.t("media.svg_only");
        fx.picture();
        let before = documents(&fx.t.app);
        fx.t.app.notices.clear();
        fx.as_picture();
        fx.is_picture(0, SVG);
        assert_eq!(documents(&fx.t.app), before);
        assert!(!notices(&fx.t.app).contains(svg_only), "picture");

        fx.as_text();
        typ(&mut fx.t.app, "x");
        let before = documents(&fx.t.app);
        fx.t.app.notices.clear();
        fx.as_text();
        fx.is_text(0, &format!("x{SVG}"));
        assert_eq!(documents(&fx.t.app), before);
        assert!(!notices(&fx.t.app).contains(svg_only), "text");
    }
}

// ---- opens and switches that overlap -------------------------------------------------------------

#[test]
fn opens_of_one_svg_that_wait_together_end_in_one_text_tab() {
    let orders: [&[bool]; 4] = [
        &[false, true],
        &[true, false],
        &[true, true],
        &[false, true, false],
    ];
    for order in orders {
        for mut fx in both() {
            let path = fx.path("a.svg");
            fx.hold();
            for &as_text in order {
                let app = &mut fx.t.app;
                let r = if as_text {
                    place_jobs::open_text_at_then(app, fx.place, path.clone(), false, |_, _| {})
                } else {
                    place_jobs::open_at(app, fx.place, path.clone(), false)
                };
                assert_eq!(r, None, "it did not wait");
            }
            quiet(&mut fx.t.app);
            assert_eq!(fx.t.app.docs.len(), 1, "{order:?}");
            fx.is_text(0, SVG);
        }
    }
}

#[test]
fn a_switch_asked_twice_while_the_file_is_busy_gives_one_text_tab() {
    let mut fx = window(true);
    fx.picture();
    fx.hold();
    let label = fx.t.app.media.text_at;
    run(&mut fx.t.app, "file.open_as_text");
    click(&mut fx.t.app, (label.x, label.y));
    // The held file, the command and the label's press.
    assert_eq!(place_jobs::pending(&fx.t.app), 3, "the press asked nothing");
    // The picture stays until the text is there.
    fx.is_picture(0, SVG);
    quiet(&mut fx.t.app);
    assert_eq!(fx.t.app.docs.len(), 1);
    fx.is_text(0, SVG);
}

#[test]
fn opening_an_svg_again_never_replaces_unsaved_text() {
    for mut fx in both() {
        fx.text();
        typ(&mut fx.t.app, "x");
        let path = fx.path("a.svg");
        fx.open("a.svg");
        file::open_as_text(&mut fx.t.app, fx.place, path.clone(), false);
        quiet(&mut fx.t.app);
        if fx.place.is_local() {
            fx.t.app.open_path(&path).unwrap();
            fx.t.app.open_text(&path).unwrap();
        }
        assert_eq!(fx.t.app.docs.len(), 1);
        fx.is_text(0, &format!("x{SVG}"));
        assert!(fx.t.app.docs[0].is_modified());
    }
}

// ---- refusals ------------------------------------------------------------------------------------

#[test]
fn unsaved_text_is_never_given_up_for_the_picture() {
    let typed = format!("x{SVG}");
    for mut fx in both() {
        let before = fx.disks();
        fx.text();
        typ(&mut fx.t.app, "x");
        fx.as_picture();
        fx.is_text(0, &typed);
        assert!(fx.t.app.docs[0].is_modified());
        let said = notices(&fx.t.app);
        assert!(said.contains("a.svg has unsaved changes"), "{said}");
        assert_eq!(fx.disks(), before);
        fx.command("file.save");
        fx.as_picture();
        show(&mut fx.t.app);
        fx.is_picture(0, &typed);
    }
}

/// The deletion was reported before the switch, or nobody told the app.
#[test]
fn the_last_copy_of_a_deleted_file_is_never_given_up_for_the_picture() {
    for reported in [true, false] {
        for mut fx in both() {
            fx.text();
            fx.delete();
            if reported {
                fx.event();
                assert_eq!(fx.t.app.docs[0].disk_state, DiskState::DeletedOnDisk);
            }
            let before = documents(&fx.t.app);
            fx.t.app.notices.clear();
            fx.as_picture();
            fx.is_text(0, SVG);
            assert_eq!(documents(&fx.t.app), before);
            assert_ne!(notices(&fx.t.app), "", "reported: {reported}");
            assert_eq!(kept_tabs(&fx.t.app), 0);
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Meanwhile {
    Typed,
    Deleted,
    Closed,
    Moved,
    /// The connection breaks.
    Lost,
}

#[test]
fn a_switch_to_the_picture_that_waited_looks_at_the_tab_again() {
    use Meanwhile::*;
    for then in [Typed, Deleted, Closed, Moved] {
        for mut fx in both() {
            fx.open("n.txt");
            fx.text();
            fx.hold();
            run(&mut fx.t.app, "file.open_as_picture");
            fx.is_text(1, SVG);
            let app = &mut fx.t.app;
            match then {
                Typed => typ(app, "x"),
                Deleted => app.docs[1].set_disk_state(DiskState::DeletedOnDisk),
                Closed => app.close_doc(1),
                Moved => app.close_doc(0),
                Lost => unreachable!("not in the list"),
            }
            quiet(app);
            let said = notices(app);
            match then {
                Typed => {
                    fx.is_text(1, &format!("x{SVG}"));
                    assert!(said.contains("a.svg has unsaved changes"), "{said}");
                }
                Deleted => {
                    fx.is_text(1, SVG);
                    assert!(said.contains(fx.t.app.t("media.gone")), "{said}");
                }
                Closed => {
                    assert_eq!((app.docs.len(), kept_tabs(app)), (1, 0));
                    assert_eq!(app.docs[0].buffer.text().to_string(), "notes\n");
                }
                Moved => {
                    assert_eq!(app.docs.len(), 1);
                    fx.is_picture_tab(0);
                }
                Lost => {}
            }
        }
    }
}

// ---- while the switch reads the server's file ----------------------------------------------------

/// The server's connection of a [`server_window`]; dropping it ends the server.
struct Link {
    handle: ServerHandle,
    _install: tempfile::TempDir,
}

/// [`window`] on the server, over a connection the test can hold.
fn server_window() -> (Fx, Link) {
    let mut fx = window(true);
    let install = tempfile::tempdir().unwrap();
    let prefix = fx.t.local.with_file_name("srv");
    let (remote, handle) = vr_remote::testkit::remote_at(install.path(), &prefix);
    let rfs = vr_remote::fs::RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&fx.t.local).unwrap(), fx.t.local);
    fx.reconnect(SshState::Live(Box::new(Live {
        remote,
        fs: vr_fs::PlaceFs::remote(fx.place, Arc::new(rfs)).unwrap(),
        link: None,
        life: None,
    })));
    let link = Link {
        handle,
        _install: install,
    };
    (fx, link)
}

impl Link {
    /// Asks for the picture of the active text, and returns while the read for it runs.
    #[track_caller]
    fn hold_switch(&self, app: &mut App) {
        self.handle.cut();
        app.notices.clear();
        run(app, "file.open_as_picture");
        assert_eq!(place_jobs::pending(app), 1);
        let said = notices(app);
        assert!(said.contains("waiting for the server"), "{said}");
    }

    fn release(&self, app: &mut App) {
        self.handle.heal();
        quiet(app);
    }
}

#[test]
fn a_switch_whose_read_runs_looks_at_the_tab_again() {
    use Meanwhile::*;
    for then in [Typed, Deleted, Closed, Moved, Lost] {
        let (mut fx, link) = server_window();
        fx.open("n.txt");
        fx.text();
        let before = documents(&fx.t.app);
        link.hold_switch(&mut fx.t.app);
        fx.is_text(1, SVG);
        match then {
            Typed => typ(&mut fx.t.app, "x"),
            Deleted => fx.delete(),
            Closed => fx.t.app.close_doc(1),
            Moved => fx.t.app.close_doc(0),
            Lost => link.handle.kill(),
        }
        link.release(&mut fx.t.app);
        let app = &fx.t.app;
        let said = notices(app);
        let messages = usize::from(!matches!(then, Closed | Moved));
        assert_eq!(app.notices.len(), messages, "{then:?}: {said}");
        match then {
            Typed => {
                fx.is_text(1, &format!("x{SVG}"));
                assert!(app.docs[1].is_modified());
                assert!(said.contains("a.svg has unsaved changes"), "{said}");
            }
            Deleted => {
                fx.is_text(1, SVG);
                assert_eq!(app.docs[1].disk_state, DiskState::DeletedOnDisk);
                assert!(said.contains(app.t("media.gone")), "{said}");
            }
            Closed => {
                assert_eq!(documents(app), before[..1]);
                assert_eq!(kept_tabs(app), 0);
            }
            Moved => {
                assert_eq!(app.docs.len(), 1);
                fx.is_picture_tab(0);
            }
            Lost => {
                fx.is_text(1, SVG);
                assert!(said.contains("a.svg"), "{said}");
            }
        }
        if matches!(then, Typed | Deleted | Lost) {
            assert_eq!(documents(&fx.t.app), before, "{then:?}");
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ToText {
    SearchResult,
    OpenAsText,
    Command,
}

/// The newest request wins: the text asked for while the picture was on its way stays.
#[test]
fn text_asked_for_while_the_switch_reads_is_not_covered_by_the_picture() {
    for way in [ToText::SearchResult, ToText::OpenAsText, ToText::Command] {
        let (mut fx, link) = server_window();
        fx.text();
        search_needle(&mut fx);
        let before = documents(&fx.t.app);
        link.hold_switch(&mut fx.t.app);
        match way {
            ToText::SearchResult => key(&mut fx.t.app, KeyCode::Enter),
            ToText::OpenAsText => {
                let path = fx.path("a.svg");
                file::open_as_text(&mut fx.t.app, fx.place, path, false);
            }
            ToText::Command => run(&mut fx.t.app, "file.open_as_text"),
        }
        link.release(&mut fx.t.app);
        fx.is_text(0, SVG);
        assert_eq!(documents(&fx.t.app), before, "{way:?}");
        if matches!(way, ToText::SearchResult) {
            assert_eq!(selected(&fx.t.app), "needle");
        }
        // Only that request was given up.
        fx.as_picture();
        show(&mut fx.t.app);
        fx.is_picture(0, SVG);
    }
}

#[test]
fn the_picture_chosen_again_while_the_text_is_read_stays() {
    let (mut fx, link) = server_window();
    fx.picture();
    let before = documents(&fx.t.app);
    link.handle.cut();
    run(&mut fx.t.app, "file.open_as_text");
    assert_eq!(place_jobs::pending(&fx.t.app), 1);
    run(&mut fx.t.app, "file.open_as_picture");
    link.release(&mut fx.t.app);
    fx.is_picture(0, SVG);
    assert_eq!(documents(&fx.t.app), before);
    fx.as_text();
    fx.is_text(0, SVG);
}

#[test]
fn a_late_picture_leaves_the_tab_the_user_went_to() {
    let (mut fx, link) = server_window();
    fx.open("n.txt");
    fx.text();
    link.hold_switch(&mut fx.t.app);
    // Asked twice: one of the two is done.
    run(&mut fx.t.app, "file.open_as_picture");
    fx.t.app.set_active(0);
    link.release(&mut fx.t.app);
    assert_eq!((fx.t.app.docs.len(), fx.t.app.active), (2, 0));
    fx.is_picture_tab(1);
}

#[test]
fn a_save_asked_while_the_switch_reads_is_done_before_the_picture() {
    let typed = format!("x{SVG}");
    let (mut fx, link) = server_window();
    fx.text();
    link.hold_switch(&mut fx.t.app);
    typ(&mut fx.t.app, "x");
    run(&mut fx.t.app, "file.save");
    link.release(&mut fx.t.app);
    let saved = fs::read_to_string(fx.disk.join("a.svg")).unwrap();
    assert_eq!(saved, typed, "{}", notices(&fx.t.app));
    show(&mut fx.t.app);
    fx.is_picture(0, &typed);
}

/// Types `name` in the Save As dialog, without waiting for the server.
fn save_as(app: &mut App, name: &str) {
    run(app, "file.save_as");
    let d = app.dialog.take().expect("the name dialog");
    crate::commands::dialog::answer(app, d, Outcome::Submitted(name.into()));
}

/// Asks for the picture and for Save As `name` while the server's answers are held.
fn picture_and_save_as(name: &str, picture_first: bool) -> (Fx, Link) {
    let (mut fx, link) = server_window();
    fx.text();
    if picture_first {
        link.hold_switch(&mut fx.t.app);
        save_as(&mut fx.t.app, name);
    } else {
        link.handle.cut();
        save_as(&mut fx.t.app, name);
        run(&mut fx.t.app, "file.open_as_picture");
    }
    assert_eq!(place_jobs::pending(&fx.t.app), 2, "{name}");
    // The second of the two waits for the first; side by side, both would say "waiting".
    let said = notices(&fx.t.app);
    let queued = said.matches("waits for the earlier server call").count();
    assert_eq!(queued, 1, "{name}, picture first: {picture_first}: {said}");
    (fx, link)
}

#[test]
fn save_as_and_the_picture_asked_together_are_both_done() {
    for picture_first in [true, false] {
        let (mut fx, link) = picture_and_save_as("copy.svg", picture_first);
        link.release(&mut fx.t.app);
        let copy = fs::read_to_string(fx.disk.join("copy.svg"));
        let said = notices(&fx.t.app);
        assert_eq!(copy.ok().as_deref(), Some(SVG), "{picture_first}: {said}");
        assert!(!fx.other.join("copy.svg").exists());
        assert_eq!(fx.t.app.docs.len(), 1);
        fx.is_picture_tab_of("copy.svg", 0);

        // Under a name that has no picture the tab stays text and says so.
        let (mut fx, link) = picture_and_save_as("copy.txt", picture_first);
        link.release(&mut fx.t.app);
        let app = &fx.t.app;
        let said = notices(app);
        let copy = fs::read_to_string(fx.disk.join("copy.txt"));
        assert_eq!(copy.ok().as_deref(), Some(SVG), "{picture_first}: {said}");
        assert_eq!((app.docs.len(), media::is(app, 0)), (1, false));
        assert_eq!(app.docs[0].path, Some(fx.path("copy.txt")));
        assert_eq!(app.docs[0].buffer.text().to_string(), SVG);
        assert_eq!(said.matches(app.t("media.svg_only")).count(), 1, "{said}");
    }
}

#[test]
fn a_replace_question_between_the_two_is_answered_before_the_picture() {
    for picture_first in [true, false] {
        for replace in [true, false] {
            let what = format!("picture first: {picture_first}, replace: {replace}");
            let (mut fx, link) = picture_and_save_as("old.svg", picture_first);
            fx.write("old.svg", "old");
            link.handle.heal();
            let end = Instant::now() + PATIENCE;
            while fx.t.app.dialog.is_none() {
                let said = notices(&fx.t.app);
                assert!(place_jobs::pending(&fx.t.app) > 0, "{what}: {said}");
                assert!(Instant::now() < end, "{what}: no question");
                std::thread::sleep(Duration::from_millis(1));
                fx.t.app.tick(Instant::now());
            }
            fx.is_text(0, SVG);
            answer(&mut fx.t.app, usize::from(!replace));
            let (name, body) = if replace {
                ("old.svg", SVG)
            } else {
                ("a.svg", "old")
            };
            let old = fs::read_to_string(fx.disk.join("old.svg")).unwrap();
            assert_eq!(old, body, "{what}: {}", notices(&fx.t.app));
            assert_eq!(fx.t.app.docs.len(), 1, "{what}");
            fx.is_picture_tab_of(name, 0);
        }
    }
}

/// A job on `name` that no server answers: it ends when the returned sender is dropped.
fn busy(fx: &mut Fx, name: &str) -> Sender<()> {
    let (go, wait) = mpsc::channel::<()>();
    let keys = vec![fx.path(name)];
    let work = move || {
        let _ = wait.recv();
    };
    let app = &mut fx.t.app;
    let r = place_jobs::run_paths(app, fx.place, keys, "busy".into(), work, |_, _, _| ());
    assert!(r.is_none(), "{name} was not kept busy");
    go
}

/// Runs the app until tab 0 has the name `name`.
fn until_named(fx: &mut Fx, name: &str) {
    let (path, end) = (Some(fx.path(name)), Instant::now() + PATIENCE);
    while fx.t.app.docs[0].path != path {
        assert!(Instant::now() < end, "never {name}: {}", notices(&fx.t.app));
        std::thread::sleep(Duration::from_millis(1));
        fx.t.app.tick(Instant::now());
    }
}

/// `rename` asks for the name `b.svg` for the tab of `a.svg` while that file is busy; then the
/// picture is asked for, then Save As `copy.svg`. The Save As waits with the name the tab had
/// when it was asked, and the picture still goes behind it.
fn a_new_name_then_the_picture_then_save_as(rename: impl FnOnce(&mut Fx)) {
    let mut fx = window(true);
    fx.text();
    let before = documents(&fx.t.app);
    let own = busy(&mut fx, "a.svg");
    rename(&mut fx);
    run(&mut fx.t.app, "file.open_as_picture");
    let target = busy(&mut fx, "copy.svg");
    save_as(&mut fx.t.app, "copy.svg");
    assert_eq!(place_jobs::pending(&fx.t.app), 5, "{}", notices(&fx.t.app));
    fx.t.app.notices.clear();
    drop(own);
    until_named(&mut fx, "b.svg");
    // The picture had its turn in the same pass: it is neither shown nor being read.
    fx.is_text_of("b.svg", 0, SVG);
    assert_eq!(documents(&fx.t.app), before);
    let said = notices(&fx.t.app);
    let waits = "b.svg: waits for the earlier server call";
    assert!(said.contains(waits), "{said}");
    drop(target);
    quiet(&mut fx.t.app);
    let said = notices(&fx.t.app);
    for name in ["b.svg", "copy.svg"] {
        let file = fs::read_to_string(fx.disk.join(name));
        assert_eq!(file.ok().as_deref(), Some(SVG), "{name}: {said}");
    }
    assert!(!fx.other.join("copy.svg").exists());
    assert_eq!(fx.t.app.docs.len(), 1);
    fx.is_picture_tab_of("copy.svg", 0);
}

#[test]
fn a_save_as_asked_after_the_picture_is_done_when_a_rename_came_first() {
    a_new_name_then_the_picture_then_save_as(|fx| {
        let (dir, path) = (fx.t.local.clone(), fx.path("a.svg"));
        let app = &mut fx.t.app;
        let r = crate::commands::explorer::rename_in_at(app, fx.place, &dir, &path, "b.svg");
        assert_eq!(r, Ok(None), "the rename did not wait");
    });
}

#[test]
fn a_second_save_as_asked_after_the_picture_is_done_too() {
    a_new_name_then_the_picture_then_save_as(|fx| save_as(&mut fx.t.app, "b.svg"));
}

#[test]
fn an_svg_too_large_for_a_picture_keeps_its_text() {
    let limit = vr_media::MAX_SVG_FILE as usize;
    for (len, fits) in [(limit, true), (limit + 1, false)] {
        for mut fx in both() {
            fx.write("a.svg", &(SVG.to_string() + &" ".repeat(len - SVG.len())));
            let path = fx.path("a.svg");
            file::open_as_text(&mut fx.t.app, fx.place, path, false);
            quiet(&mut fx.t.app);
            assert!(media::svg_text(&fx.t.app, 0), "{}", notices(&fx.t.app));
            let before = documents(&fx.t.app);
            fx.t.app.notices.clear();
            fx.as_picture();
            if fits {
                fx.is_picture_tab(0);
                continue;
            }
            let app = &fx.t.app;
            let said = notices(app);
            assert!(media::svg_text(app, 0), "{said}");
            assert_eq!(documents(app), before);
            assert_eq!(app.docs[0].buffer.text().len_chars(), len);
            assert_eq!(app.notices.len(), 1, "{said}");
            assert!(said.contains(app.t("media.too_large")), "{said}");
        }
    }
}

// ---- late answers --------------------------------------------------------------------------------

#[test]
fn a_pictures_late_answer_changes_nothing_in_the_text() {
    for mut fx in both() {
        let held = hold_decodes(&mut fx.t.app);
        fx.open("a.svg");
        draw(&mut fx.t.app);
        held.wait();
        fx.as_text();
        fx.is_text(0, SVG);
        held.finish(&mut fx.t.app);
        draw(&mut fx.t.app);
        fx.is_text(0, SVG);
        assert_eq!((fx.t.app.docs.len(), kept_tabs(&fx.t.app)), (1, 0));
    }
}

#[test]
fn a_late_answer_for_the_first_picture_never_fills_the_second() {
    for mut fx in both() {
        let held = hold_decodes(&mut fx.t.app);
        fx.open("a.svg");
        draw(&mut fx.t.app);
        held.wait();
        fx.as_text();
        fx.write("a.svg", NEW);
        fx.as_picture();
        held.finish(&mut fx.t.app);
        assert!(!has_picture(&fx.t.app, 0), "the old picture is shown");
        show(&mut fx.t.app);
        fx.is_picture(0, NEW);
    }
}

/// A check of the changed file and the switch wait behind the same job, in either order.
#[test]
fn a_check_of_the_file_around_a_switch_never_mixes_the_two_forms() {
    for (to_picture, check_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut fx = window(true);
        let command = if to_picture {
            fx.text();
            "file.open_as_picture"
        } else {
            fx.picture();
            "file.open_as_text"
        };
        fx.write("a.svg", NEW);
        fx.hold();
        if check_first {
            fx.tell();
        }
        run(&mut fx.t.app, command);
        if !check_first {
            fx.tell();
        }
        assert!(place_jobs::pending(&fx.t.app) >= 3, "a step did not wait");
        quiet(&mut fx.t.app);
        if to_picture {
            show(&mut fx.t.app);
            fx.is_picture(0, NEW);
        } else {
            fx.is_text(0, NEW);
            assert_eq!(kept_tabs(&fx.t.app), 0);
        }
        assert_eq!(fx.t.app.docs[0].disk_state, DiskState::InSync);
        assert!(fx.t.app.dialog.is_none());
    }
}

// ---- an SVG open as text stays text --------------------------------------------------------------

#[test]
fn changes_on_disk_and_a_reload_keep_the_text_form() {
    for mut fx in both() {
        fx.text();
        fx.write("a.svg", NEW);
        fx.event();
        fx.is_text(0, NEW);
        fx.write("a.svg", SVG);
        fx.command("file.reload");
        fx.is_text(0, SVG);
        fx.delete();
        fx.event();
        fx.is_text(0, SVG);
        fx.write("a.svg", NEW);
        fx.event();
        fx.is_text(0, NEW);
        if !fx.place.is_local() {
            fx.write("a.svg", SVG);
            fx.listed_as_changed();
            fx.is_text(0, SVG);
        }
        assert_eq!(kept_tabs(&fx.t.app), 0);
    }
}

#[test]
fn unsaved_svg_text_is_recovered_like_any_other_text() {
    let typed = format!("x{SVG}");
    for mut fx in both() {
        fx.text();
        typ(&mut fx.t.app, "x");
        let entries = recovery::app_entries(&fx.t.app, true);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text.to_string(), typed);
        fx.write("a.svg", NEW);
        fx.event();
        fx.is_text(0, &typed);
        // Reload: the tab takes the file's text, the typed one is kept in a copy.
        answer(&mut fx.t.app, 0);
        fx.is_text(0, NEW);
        let copies = tree_of(fx.t.app.recovery_dir.as_ref().unwrap());
        let kept: Vec<Vec<u8>> = copies.into_values().collect();
        assert_eq!(kept, [typed.clone().into_bytes()]);
    }
}

// ---- search results and links --------------------------------------------------------------------

/// Searches the active place for "needle" and puts the list on its one result.
fn search_needle(fx: &mut Fx) {
    let place = fx.place;
    let app = &mut fx.t.app;
    // With no tab open the place focused last is searched.
    app.places.last = place;
    run(app, "search.project");
    app.search.input.set("needle");
    key(app, KeyCode::Enter);
    assert_eq!(app.search.place, place);
    wait_search(app);
    assert_eq!(app.search.groups.len(), 1, "{}", notices(app));
    key(app, KeyCode::Down);
}

#[test]
fn a_search_result_in_an_svg_opens_its_text_with_the_match_selected() {
    for picture_open in [false, true] {
        for mut fx in both() {
            if picture_open {
                fx.picture();
            }
            search_needle(&mut fx);
            key(&mut fx.t.app, KeyCode::Enter);
            quiet(&mut fx.t.app);
            assert_eq!(fx.t.app.docs.len(), 1, "picture open: {picture_open}");
            fx.is_text(0, SVG);
            assert_eq!(selected(&fx.t.app), "needle");
        }
    }
}

/// The answer comes after the key, while the picture is still the active tab.
#[test]
fn a_late_search_result_over_a_servers_picture_selects_the_match() {
    let mut fx = window(true);
    fx.picture();
    search_needle(&mut fx);
    fx.hold();
    key(&mut fx.t.app, KeyCode::Enter);
    fx.is_picture(0, SVG);
    quiet(&mut fx.t.app);
    fx.is_text(0, SVG);
    assert_eq!(fx.t.app.docs.len(), 1);
    assert_eq!(selected(&fx.t.app), "needle");
}

/// The first tab on the path is the server's: the local result must not take it.
#[test]
fn a_local_search_result_leaves_the_servers_picture_of_the_same_path() {
    let mut fx = window(false);
    let (path, ssh) = (fx.path("a.svg"), fx.t.ssh);
    place_jobs::open_at(&mut fx.t.app, ssh, path, false);
    quiet(&mut fx.t.app);
    show(&mut fx.t.app);
    fx.picture();
    search_needle(&mut fx);
    key(&mut fx.t.app, KeyCode::Enter);
    quiet(&mut fx.t.app);
    assert_eq!(fx.t.app.docs.len(), 2);
    fx.is_text(1, SVG);
    assert_eq!(selected(&fx.t.app), "needle");
    assert!(media::svg_picture(&fx.t.app, 0));
    assert_eq!(fx.t.app.views[0].place, ssh);
}

/// Shows a terminal of this machine that printed `line`, and ctrl+clicks on "pic.svg" in it.
fn ctrl_click_link(app: &mut App, line: &str) {
    let (cols, rows) = (60, 5);
    let blank = Cell {
        ch: " ".into(),
        ..Cell::default()
    };
    let mut cells = vec![blank; cols * rows];
    for (cell, ch) in cells.iter_mut().zip(line.chars()) {
        cell.ch = ch.to_string();
    }
    let grid = Grid {
        cols,
        rows,
        cells,
        ..Grid::default()
    };
    app.terminal.tabs = vec![TermTab::fake(grid, "sh", TermStatus::Running)];
    app.terminal.visible = true;
    app.focus = Focus::Terminal;
    let buf = draw_in(app, 120, 40);
    let start = (0..buf.area.height).find_map(|y| {
        let row: Vec<&str> = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
        let x = (0..row.len()).find(|&x| row[x..].concat().starts_with(line))?;
        Some((x as u16, y))
    });
    let (x, y) = start.expect("the line is on the screen");
    let at = (x + line.find("pic.svg").unwrap() as u16, y);
    mouse(app, DOWN, at, KeyModifiers::CONTROL);
    mouse(app, UP, at, KeyModifiers::CONTROL);
}

#[test]
fn a_terminal_link_with_a_line_opens_the_text_there_and_one_without_the_picture() {
    for picture_open in [false, true] {
        let mut fx = window(false);
        fx.write("src/pic.svg", SVG);
        if picture_open {
            fx.open("src/pic.svg");
            show(&mut fx.t.app);
        }
        ctrl_click_link(&mut fx.t.app, "error in src/pic.svg:2:10 here");
        assert_eq!(fx.t.app.docs.len(), 1, "{}", notices(&fx.t.app));
        fx.is_text_of("src/pic.svg", 0, SVG);
        let doc = &fx.t.app.docs[0];
        let head = doc.buffer.selection().primary().head;
        let pos = vr_core::text::char_to_pos(doc.buffer.text(), head);
        assert_eq!((pos.line, pos.col), (1, 9));
    }
    let mut fx = window(false);
    fx.write("src/pic.svg", SVG);
    ctrl_click_link(&mut fx.t.app, "wrote src/pic.svg today");
    assert_eq!(fx.t.app.docs.len(), 1, "{}", notices(&fx.t.app));
    assert!(media::svg_picture(&fx.t.app, 0));
}

#[test]
fn a_link_out_of_the_servers_folder_is_asked_about_and_a_yes_opens_its_text() {
    let mut fx = window(true);
    fs::write(fx.disk.with_file_name("out.svg"), SVG).unwrap();
    symlink("../out.svg", fx.disk.join("k.svg")).unwrap();
    fx.open("k.svg");
    show(&mut fx.t.app);
    // No to the picture: its tab stays and says why it is empty.
    answer(&mut fx.t.app, 1);
    for yes in [false, true] {
        fx.as_text();
        let asked = match fx.t.app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::OpenOutsideText(place, path)) => (*place, path.clone()),
            _ => panic!("no question: {}", notices(&fx.t.app)),
        };
        assert_eq!(asked, (fx.place, fx.path("k.svg")));
        assert!(media::svg_picture(&fx.t.app, 0));
        answer(&mut fx.t.app, usize::from(!yes));
        assert_eq!(fx.t.app.docs.len(), 1);
        assert_eq!(media::svg_picture(&fx.t.app, 0), !yes);
    }
    fx.is_text_of("k.svg", 0, SVG);
}

#[test]
fn a_new_svg_file_opens_as_text_on_the_place_of_the_active_file() {
    for mut fx in both() {
        fx.picture();
        run(&mut fx.t.app, "explorer.new_file");
        typ(&mut fx.t.app, "new.svg");
        key(&mut fx.t.app, KeyCode::Enter);
        quiet(&mut fx.t.app);
        assert_eq!(fx.t.app.docs.len(), 2, "{}", notices(&fx.t.app));
        fx.is_text_of("new.svg", 1, "");
        assert_eq!((fx.t.app.active, fx.t.app.focus), (1, Focus::Editor));
        typ(&mut fx.t.app, "x");
        fx.command("file.save");
        let saved = fs::read_to_string(fx.disk.join("new.svg")).unwrap();
        assert!(saved.starts_with('x'), "{saved:?}");
        assert!(!fx.other.join("new.svg").exists(), "made on both places");
        fx.is_picture_tab(0);
    }
}

// ---- where the commands are offered --------------------------------------------------------------

#[test]
fn the_palette_offers_each_command_only_for_its_form_of_an_svg() {
    for mut fx in both() {
        cover_with(&mut fx.t.app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
        fx.write("p.png", "png");
        fx.write("v.mp4", "mp4");
        let cases = [
            (None, false, [false, false]),
            (Some("n.txt"), false, [false, false]),
            (Some("p.png"), false, [false, false]),
            (Some("v.mp4"), false, [false, false]),
            (Some("a.svg"), false, [true, false]),
            (Some("a.svg"), true, [false, true]),
        ];
        for (name, as_text, offered) in cases {
            let what = format!("{name:?} as text: {as_text}");
            match name {
                Some(_) if as_text => fx.text(),
                Some(name) => fx.open(name),
                None => {}
            }
            let app = &mut fx.t.app;
            run(app, "app.palette");
            let listed = titles(app);
            key(app, KeyCode::Esc);
            assert!(app.palette.is_none());
            assert!(listed.iter().any(|t| t == "Save"), "{what}: {listed:?}");
            for (title, offered) in ["Open as Text", "Open as Picture"].iter().zip(offered) {
                let found = listed.iter().any(|t| t == title);
                assert_eq!(found, offered, "{what}: {title}");
            }
            if name != Some("a.svg") {
                // A key still runs them.
                let before = documents(app);
                for command in ["file.open_as_text", "file.open_as_picture"] {
                    app.notices.clear();
                    run(app, command);
                    quiet(app);
                    assert_eq!(notices(app), app.t("media.svg_only"), "{what}: {command}");
                    assert_eq!(documents(app), before, "{what}: {command}");
                }
            }
            if name.is_some() {
                app.close_doc(0);
            }
            assert!(app.docs.is_empty());
        }
    }
}

#[test]
fn the_menu_offers_the_text_only_on_an_svg_file_that_can_be_opened() {
    for mut fx in both() {
        fs::create_dir(fx.disk.join("folder.svg")).unwrap();
        symlink("a.svg", fx.disk.join("link.svg")).unwrap();
        fx.write("p.png", "png");
        // A server's link is never followed from its row.
        let link = fx.place.is_local().then_some(true);
        for (name, offer) in [
            ("a.svg", Some(true)),
            ("folder.svg", None),
            ("link.svg", link),
            ("n.txt", None),
            ("p.png", None),
        ] {
            open_menu(&mut fx, name);
            assert_eq!(menu_offer(&fx.t.app), offer, "{name}");
            key(&mut fx.t.app, KeyCode::Esc);
        }
        // Chosen without an open tab: the text opens in a new one.
        open_menu(&mut fx, "a.svg");
        choose_as_text(&mut fx.t.app);
        assert_eq!(fx.t.app.docs.len(), 1);
        fx.is_text(0, SVG);
    }
}

#[test]
fn the_menu_opens_no_other_row_and_nothing_without_a_connection() {
    let mut fx = window(true);
    open_menu(&mut fx, "a.svg");
    // The row under the open menu became another one.
    fx.t.app.explorer.cursor = find_row(&fx, "n.txt").expect("a row");
    choose_as_text(&mut fx.t.app);
    assert!(fx.t.app.docs.is_empty(), "another row's file opened");

    let row = find_row(&fx, "a.svg").expect("a row");
    let app = &mut fx.t.app;
    app.explorer.cursor = row;
    for s in &mut app.explorer.sections {
        s.live = false;
    }
    crate::commands::explorer_menu::open(app, 5, 5);
    assert_eq!(menu_offer(app), Some(false), "not connected");
    choose_as_text(app);
    assert!(app.docs.is_empty(), "the dimmed item was run");
}

// ---- the label -----------------------------------------------------------------------------------

/// The label's cells hold its whole title, in the last row of the editor.
#[track_caller]
fn label_shown(app: &App, buf: &Buffer) -> (u16, u16) {
    let (at, editor) = (app.media.text_at, app.layout.editor);
    assert!(!at.is_empty(), "no label:\n{}", screen(buf));
    assert_eq!(at.y, editor.bottom() - 1);
    assert!(at.x >= editor.x && at.right() <= editor.right());
    let cells = at.x..at.right();
    let drawn: String = cells.map(|x| buf[(x, at.y)].symbol()).collect();
    assert_eq!(drawn, "Open as Text", "\n{}", screen(buf));
    (at.x, at.y)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Body {
    Loading,
    Drawn,
    Failed,
}

#[test]
fn the_label_works_in_every_state_of_the_picture_and_in_a_narrow_window() {
    for body in [Body::Loading, Body::Drawn, Body::Failed] {
        for width in [100, 24] {
            for mut fx in both() {
                let held = (body == Body::Loading).then(|| hold_decodes(&mut fx.t.app));
                if body == Body::Failed {
                    decode_with(&mut fx.t.app, |_| Err(MediaError::Broken));
                }
                fx.open("a.svg");
                let app = &mut fx.t.app;
                let buf = match &held {
                    Some(held) => {
                        draw_in(app, width, 30);
                        held.wait();
                        draw_in(app, width, 30)
                    }
                    None => show_in(app, width),
                };
                assert_eq!(has_picture(app, 0), body == Body::Drawn);
                let at = label_shown(app, &buf);
                mouse(app, DOWN, at, NONE);
                assert_eq!(app.media.drag, None, "{body:?}: the press began a pan");
                mouse(app, UP, at, NONE);
                quiet(app);
                fx.is_text(0, SVG);
            }
        }
    }
}

#[test]
fn only_the_label_of_an_svg_opens_the_text() {
    let mut fx = window(false);
    fx.write("p.png", "png");
    fx.write("v.mp4", "mp4");
    cover_with(&mut fx.t.app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
    fx.picture();
    let buf = show(&mut fx.t.app);
    let label = label_shown(&fx.t.app, &buf);
    // The rest of the info line belongs to the picture.
    let beside = (label.0 - 1, label.1);
    mouse(&mut fx.t.app, DOWN, beside, NONE);
    assert!(fx.t.app.media.drag.is_some());
    mouse(&mut fx.t.app, UP, beside, NONE);
    fx.is_picture(0, SVG);

    fx.open("p.png");
    let buf = show(&mut fx.t.app);
    assert!(!screen(&buf).contains("Open as Text"), "{}", screen(&buf));
    fx.t.app.notices.clear();
    click(&mut fx.t.app, label);
    assert!(media::is(&fx.t.app, 1));
    assert_eq!(notices(&fx.t.app), "", "the label's command ran");
    fx.open("v.mp4");
    let buf = show(&mut fx.t.app);
    assert!(!screen(&buf).contains("Open as Text"), "{}", screen(&buf));
}

// ---- what else holds on to a tab -----------------------------------------------------------------

/// Two switches between two searches of the find box: the tab, the path, the length and the
/// version of the text are the same, only the text is not.
#[test]
fn the_find_box_searches_the_text_a_switch_read_again() {
    let first = "<svg><!-- needle ...... --></svg>\n";
    let second = "<svg><!-- ...... needle --></svg>\n";
    assert_eq!(first.len(), second.len());
    let found = |body: &str| {
        let from = body.find("needle").unwrap();
        vec![(from, from + 6)]
    };
    for mut fx in both() {
        fx.write("a.svg", first);
        fx.open("a.svg");
        fx.as_text();
        let app = &mut fx.t.app;
        run(app, "find.open");
        app.find.input.set("needle");
        find::refresh(app);
        assert_eq!(app.find.matches, found(first));
        fx.write("a.svg", second);
        fx.as_picture();
        fx.is_picture_tab(0);
        fx.as_text();
        fx.is_text(0, second);
        find::refresh(&mut fx.t.app);
        assert_eq!(fx.t.app.find.matches, found(second));
    }
}

#[test]
fn a_pan_ends_with_the_button_when_the_text_replaced_the_picture() {
    for mut fx in both() {
        fx.picture();
        let e = fx.t.app.layout.editor;
        let from = (e.x + e.width / 2, e.y + 1);
        let to = (e.x + 12, e.y);
        mouse(&mut fx.t.app, DOWN, from, NONE);
        assert!(fx.t.app.media.drag.is_some());
        fx.as_text();
        let app = &mut fx.t.app;
        draw(app);
        mouse(app, DRAG, to, NONE);
        assert_eq!(selected(app), "", "the pan selects text");
        mouse(app, UP, to, NONE);
        assert_eq!(app.media.drag, None);
        mouse(app, DRAG, from, NONE);
        assert_eq!(selected(app), "", "after the release");
        fx.is_text(0, SVG);
    }
}

// ---- session -------------------------------------------------------------------------------------

/// A window as a start with the session kept in `state` makes it; `before` sets the fakes ahead
/// of the restore.
fn session_window(state: &Path, before: impl FnOnce(&mut App)) -> App {
    let started = session::start(state);
    let mut app = App::with_workspace(
        started.workspace,
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    decode_with(&mut app, |ask| Ok(by_len(ask.bytes)));
    before(&mut app);
    session::restore(&mut app, started.restore);
    app
}

fn quit(mut app: App) {
    session::save_on_quit(&mut app);
    crate::commands::terminal::shutdown(&mut app);
}

/// A temporary folder with the project `w`, and the folder for the session file.
fn project() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let dir = base.join("w");
    fs::create_dir(&dir).unwrap();
    (tmp, dir, base.join("state"))
}

#[test]
fn a_session_brings_an_svg_back_in_the_form_it_had() {
    let (_tmp, dir, state) = project();
    for (name, body) in [
        ("a.svg", SVG),
        ("b.svg", SVG),
        ("p.png", "png"),
        ("n.txt", "notes\n"),
    ] {
        fs::write(dir.join(name), body).unwrap();
    }
    let mut app = session_window(&state, |_| {});
    app.add_root(&dir).unwrap();
    app.open_text(&dir.join("a.svg")).unwrap();
    let doc = app.active_doc_mut().unwrap();
    let head = doc.buffer.text().line_to_char(1) + 9;
    doc.buffer
        .set_selection(vr_core::Selection::single(head, head));
    for name in ["b.svg", "p.png", "n.txt"] {
        app.open_path(&dir.join(name)).unwrap();
    }
    quit(app);
    let file = state.join(session::SESSION_FILE);
    let saved = fs::read_to_string(&file).unwrap();
    assert_eq!(saved.matches("as_text").count(), 1, "{saved}");

    let forms = |app: &App| -> Vec<(bool, bool)> {
        (0..app.docs.len())
            .map(|i| (media::svg_text(app, i), media::is(app, i)))
            .collect()
    };
    let (text, picture, other) = ((true, false), (false, true), (false, false));
    let app = session_window(&state, |_| {});
    let said = notices(&app);
    assert_eq!(forms(&app), [text, picture, picture, other], "{said}");
    assert_eq!(app.docs[0].buffer.text().to_string(), SVG);
    assert!(!app.docs[0].read_only);
    assert_eq!(app.docs[0].buffer.selection().primary().head, head);
    quit(app);

    // A file without the field.
    let old: Vec<&str> = saved.lines().filter(|l| !l.contains("as_text")).collect();
    fs::write(&file, old.join("\n")).unwrap();
    let app = session_window(&state, |_| {});
    let said = notices(&app);
    assert_eq!(forms(&app), [picture, picture, picture, other], "{said}");
    quit(app);
}

#[test]
fn a_restored_video_starts_no_player_until_it_is_asked_for() {
    let (_tmp, dir, state) = project();
    fs::write(dir.join("v.mp4"), b"\0\0\0\x20ftypisom\0\0\x02\0").unwrap();
    let plays = Arc::new(AtomicUsize::new(0));
    let fakes = |app: &mut App| {
        cover_with(app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
        let count = plays.clone();
        play_with(app, move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(std::thread::spawn(|| None))
        });
    };
    let mut app = session_window(&state, fakes);
    app.add_root(&dir).unwrap();
    app.open_path(&dir.join("v.mp4")).unwrap();
    quit(app);

    let mut app = session_window(&state, fakes);
    assert_eq!(app.docs.len(), 1, "{}", notices(&app));
    assert!(media::is(&app, 0) && !opening(&app, 0));
    show(&mut app);
    assert!(!opening(&app, 0), "a frame asked for the player");
    app.tick(Instant::now());
    assert!(!opening(&app, 0));
    // The fake is the one a real press reaches, and that press is the only one.
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Enter);
    assert!(opening(&app, 0));
    let end = Instant::now() + PATIENCE;
    while opening(&app, 0) {
        assert!(Instant::now() < end, "the launch never ended");
        std::thread::sleep(Duration::from_millis(1));
        app.tick(Instant::now());
    }
    assert_eq!(plays.load(Ordering::SeqCst), 1);
    quit(app);
}
