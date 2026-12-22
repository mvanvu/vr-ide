//! Video tabs: the cover, the link to the desktop's player and the copies of server videos. No
//! test starts ffmpeg or a player: both are replaced through `media::testing`.

use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::{Terminal, backend::TestBackend};
use vr_core::{DiskState, FsEvent};
use vr_media::{Cover, Frame, MediaError};
use vr_remote::fs::RemoteFs;
use vr_remote::testkit::{self, ServerHandle};
use vr_term::TermStatus;

use crate::app::{App, ENTER_REPEAT_GAP, Focus};
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::palette::{self, PaletteItem};
use crate::folder_picker::DOUBLE_CLICK;
use crate::media;
use crate::media::testing::{
    cancelled, cover_with, decode_with, has_picture, image, kept_tabs, opening, play_with,
    set_end_wait, settle, started, working,
};
use crate::media_copy::Store;
use crate::media_player::{self, LaunchError};
use crate::place_jobs;
use crate::places::{Live, PlaceId, SshState, SshWorkspace};
use crate::slash_tests::notices;
use crate::terminal_tests::fake_tab;
use crate::theme::{ColorDepth, Theme};
use crate::ui::dialog::DialogWidget;
use crate::ui::safe_text::is_unsafe_char;
use crate::ui::terminal_view::tab_bar;

const MP4: &[u8] = b"\0\0\0\x20ftypisom\0\0\x02\0";
/// The same length with another content.
const MP4_NEW: &[u8] = b"\0\0\0\x20ftypmp42\0\0\x02\0";
/// Only bounds a wait that never ends.
const PATIENCE: Duration = Duration::from_secs(20);
const LINK: &str = "Open in the player on this computer";

struct Fx {
    app: App,
    place: PlaceId,
    link: Option<ServerHandle>,
    /// The folder as the app names it, and where the place keeps it.
    dir: PathBuf,
    disk: PathBuf,
    /// Holds the copies of server videos.
    copies: PathBuf,
    _dirs: Vec<tempfile::TempDir>,
}

/// A window on a folder with the video `name`; covers fail as on a machine without ffmpeg.
fn local(name: &str, body: &[u8]) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (dir, copies) = (base.join("w"), base.join("run"));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&copies).unwrap();
    fs::write(dir.join(name), body).unwrap();
    let mut app = test_app(&dir).0;
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    // A busy machine must not end the waits of the exit early.
    let mut store = Store::at(vec![copies.clone()]);
    store.exit_wait = PATIENCE;
    media::start_with(&mut app, store);
    let real = set_end_wait(&mut app, PATIENCE);
    assert_eq!(real, Duration::from_millis(500));
    cover_with(&mut app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
    Fx {
        app,
        place: PlaceId::LOCAL,
        link: None,
        disk: dir.clone(),
        dir,
        copies,
        _dirs: vec![tmp],
    }
}

/// [`local`] with the video on a server, under the path of the window's own folder.
fn server(name: &str, body: &[u8]) -> Fx {
    let mut fx = local("other.txt", b"");
    let prefix = fx.copies.with_file_name("srv");
    fx.disk = prefix.join(fx.dir.strip_prefix("/").unwrap());
    fs::create_dir_all(&fx.disk).unwrap();
    fs::write(fx.disk.join(name), body).unwrap();
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote_at(install.path(), &prefix);
    let rfs = RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&fx.dir).unwrap(), fx.dir);
    fx.place = fx.app.places.reserve_id();
    let live = SshState::Live(Box::new(Live {
        remote,
        fs: vr_fs::PlaceFs::remote(fx.place, Arc::new(rfs)).unwrap(),
        link: None,
        life: None,
    }));
    let mut ws = SshWorkspace::new(fx.place, "bob@devbox", "devbox", [0; 16], live);
    ws.ws.add_checked(fx.dir.clone()).unwrap();
    fx.app.places.insert(ws).unwrap();
    crate::commands::explorer::sync_places(&mut fx.app);
    fx._dirs.push(install);
    fx.link = Some(handle);
    fx
}

impl Fx {
    fn open(&mut self, name: &str) {
        let r = place_jobs::open_at(&mut self.app, self.place, self.dir.join(name), false);
        assert_eq!(r, Some(Ok(())), "{name}");
    }

    /// Opens `name` with a press on its row in the file palette at `at`.
    fn press_in_palette(&mut self, name: &str, at: Instant) {
        self.app.index_place = self.place;
        let app = &mut self.app;
        press_row(app, "", Some(self.dir.join(name)), at);
        let path = app.docs[app.active].path.as_deref();
        assert_eq!(path, Some(self.dir.join(name).as_path()));
    }

    /// Opens a text file of this machine in a new, active tab.
    fn open_note(&mut self) {
        let note = self.dir.join("n.txt");
        fs::write(&note, "n").unwrap();
        self.app.open_path(&note).unwrap();
    }

    /// The copies there are, as paths.
    fn copied(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(folders) = fs::read_dir(self.copies.join("vr-ide")) else {
            return out;
        };
        for folder in folders {
            for e in fs::read_dir(folder.unwrap().path()).unwrap() {
                let p = e.unwrap().path();
                if p.extension().is_some() {
                    out.push(p);
                }
            }
        }
        out
    }
}

fn draw(app: &mut App) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    t.draw(|f| crate::ui::render_with(f, app, &theme)).unwrap();
    t.backend().buffer().clone()
}

/// Draws and takes the answers until a frame starts no more work.
fn show(app: &mut App) -> String {
    for _ in 0..10 {
        let buf = draw(app);
        if !working(app, app.active) {
            return text(&buf);
        }
        settle(app, app.active);
    }
    panic!("every frame starts new work");
}

fn text(buf: &Buffer) -> String {
    let rows = 0..buf.area.height;
    let row = |y| (0..buf.area.width).map(move |x| buf[(x, y)].symbol());
    rows.map(|y| row(y).collect::<String>() + "\n").collect()
}

fn wait(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + PATIENCE;
    while !done(app) {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(1));
        app.tick(Instant::now());
    }
}

/// Waits for the click under way to reach its player or to fail.
fn landed(app: &mut App) {
    wait(app, "the launch never ended", |app| {
        !opening(app, app.active)
    });
}

fn cover(own: (u32, u32), length: Option<u64>) -> Cover {
    Cover {
        frame: Some(Frame {
            width: own.0,
            height: own.1,
            rgba: vec![255; own.0 as usize * own.1 as usize * 4].into(),
            delay: Duration::ZERO,
        }),
        width: own.0,
        height: own.1,
        duration: length.map(Duration::from_secs),
    }
}

type Played = Arc<Mutex<Vec<PathBuf>>>;

/// A player that opens everything the real checks let through and notes the files.
fn note_plays(app: &mut App) -> Played {
    let played = Played::default();
    let to = played.clone();
    play_with(app, move |file| {
        let opener = media_player::launch(file)?;
        media_player::take_launched();
        to.lock().unwrap().push(file.as_path().to_path_buf());
        Ok(opener)
    });
    played
}

fn plays(played: &Played) -> usize {
    played.lock().unwrap().len()
}

fn enter_at(app: &mut App, at: Instant) {
    app.handle_key_at(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), at);
}

fn mouse_at(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16), at: Instant) {
    let modifiers = KeyModifiers::NONE;
    app.handle_mouse_at(
        MouseEvent {
            kind,
            column,
            row,
            modifiers,
        },
        at,
    );
}

/// Presses the only row of an open palette: the command `name`, or the file `path`.
fn press_row(app: &mut App, name: &'static str, path: Option<PathBuf>, at: Instant) {
    palette::open(app);
    app.palette.as_mut().unwrap().items = vec![PaletteItem {
        name,
        title: "row".into(),
        path,
        detail: String::new(),
        keys: String::new(),
        hits: Vec::new(),
    }];
    draw(app);
    let list = app.palette.as_ref().unwrap().list_area;
    mouse_at(app, PRESS, (list.x + 1, list.y), at);
    assert!(app.palette.is_none());
}

fn middle(r: Rect) -> (u16, u16) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

const PRESS: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

/// Held covers: each says it began and ends only once its worker is cancelled. Counts the ends
/// that came while the file was still there.
fn hold_covers(app: &mut App) -> (Receiver<()>, Arc<AtomicUsize>) {
    let (tell, began) = mpsc::channel();
    let tell = Mutex::new(tell);
    let ended = Arc::new(AtomicUsize::new(0));
    let count = ended.clone();
    cover_with(app, move |file: &Path, cancel: &AtomicBool| {
        let _ = tell.lock().unwrap().send(());
        let end = Instant::now() + PATIENCE;
        while !cancel.load(Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        // Long enough for an exit that does not wait to delete the server video's copy first.
        std::thread::sleep(Duration::from_millis(200));
        if file.exists() {
            count.fetch_add(1, Ordering::SeqCst);
        }
        Err(MediaError::Cancelled)
    });
    (began, ended)
}

// ---- what the tab shows --------------------------------------------------------------------------

#[test]
fn a_cover_is_drawn_with_the_link_and_what_is_known_of_the_video() {
    let mut fx = local("a.mp4", MP4);
    cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), Some(83))));
    fx.open("a.mp4");
    let screen = show(&mut fx.app);
    assert!(has_picture(&fx.app, 0));
    assert_eq!(media::info(&fx.app, 0), "40 × 20 · 1:23 · 16 B");
    assert!(screen.contains(LINK), "{screen}");
    assert!(screen.contains("40 × 20 · 1:23 · 16 B"), "{screen}");
    assert!(screen.contains('▀'), "{screen}");
    // 20 half blocks centred in 50 start in the middle of a row: they touch 11 rows, not 10.
    let [cover, link] = fx.app.media.play_at[..] else {
        panic!("{:?}", fx.app.media.play_at);
    };
    assert_eq!((cover.width, cover.height), (40, 11));
    assert!(cover.bottom() < link.y, "{cover:?} {link:?}");
}

#[test]
fn without_a_cover_the_tab_has_the_name_the_size_and_the_link() {
    let failures: [fn() -> Result<Cover, MediaError>; 5] = [
        || Err(MediaError::ToolMissing("ffmpeg")),
        || Err(MediaError::Broken),
        || Err(MediaError::TimedOut),
        || {
            Ok(Cover {
                frame: None,
                ..cover((40, 20), Some(5))
            })
        },
        || panic!("a cover that panics"),
    ];
    for (n, fail) in failures.into_iter().enumerate() {
        let mut fx = local("clip.mp4", MP4);
        cover_with(&mut fx.app, move |_, _| fail());
        fx.open("clip.mp4");
        let screen = show(&mut fx.app);
        assert_eq!(media::message(&fx.app, 0), "", "{n}");
        let [link] = fx.app.media.play_at[..] else {
            panic!("{n}: {:?}", fx.app.media.play_at);
        };
        let rows: Vec<&str> = screen.lines().collect();
        let y = usize::from(link.y);
        assert!(rows[y].contains(LINK), "{n}: {screen}");
        assert!(rows[y - 1].contains("clip.mp4"), "{n}: {screen}");
        let known = if n == 3 { "40 × 20 · 0:05 · " } else { "" };
        assert_eq!(media::info(&fx.app, 0), format!("{known}16 B"), "{n}");
        assert!(fx.app.notices.is_empty(), "{n}: {}", notices(&fx.app));
        // Every further frame starts nothing.
        let before = started(&fx.app);
        show(&mut fx.app);
        assert_eq!(started(&fx.app), before, "{n}");
    }
}

#[test]
fn a_name_with_control_characters_is_cleaned_in_the_tab_and_in_the_message() {
    let name = "a\u{1b}[2J\u{202e}b\u{7}.mp4";
    let mut fx = local(name, b"#EXTM3U\nhttp://example.com/a\n");
    let played = note_plays(&mut fx.app);
    fx.open(name);
    let screen = show(&mut fx.app);
    enter_at(&mut fx.app, Instant::now());
    landed(&mut fx.app);
    let said = notices(&fx.app);
    assert!(said.contains("is not a video"), "{said}");
    for text in [screen, said] {
        let bad = text.chars().find(|&c| c != '\n' && is_unsafe_char(c));
        assert_eq!(bad, None);
    }
    assert_eq!(plays(&played), 0);
}

#[test]
fn a_tab_in_few_rows_keeps_the_link() {
    let mut fx = local("a.mp4", MP4);
    cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
    fx.open("a.mp4");
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    for height in 1..12 {
        let mut t = Terminal::new(TestBackend::new(60, height)).unwrap();
        for _ in 0..2 {
            let area = Rect::new(0, 0, 60, height);
            t.draw(|f| crate::ui::media_view::render(f, area, &mut fx.app, &theme))
                .unwrap();
            settle(&mut fx.app, 0);
        }
        let screen = text(t.backend().buffer());
        assert_eq!(screen.contains(LINK), height > 1, "{height}: {screen}");
    }
}

// ---- the player starts on a press only -----------------------------------------------------------

#[test]
fn enter_and_a_press_on_the_link_or_the_cover_open_the_player_once_per_pause() {
    let mut fx = local("a.mp4", MP4);
    cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
    let played = note_plays(&mut fx.app);
    fx.open("a.mp4");
    show(&mut fx.app);
    let app = &mut fx.app;
    let [cover, link] = app.media.play_at[..] else {
        panic!("no cover and link");
    };
    let mut now = Instant::now();
    let mut later = |ms: u64| {
        now += Duration::from_millis(ms);
        now
    };
    enter_at(app, later(0));
    landed(app);
    assert_eq!(plays(&played), 1);
    mouse_at(app, PRESS, middle(link), later(500));
    landed(app);
    assert_eq!(plays(&played), 1, "within the pause");
    mouse_at(app, PRESS, middle(link), later(1100));
    landed(app);
    assert_eq!(plays(&played), 2);
    mouse_at(app, PRESS, middle(cover), later(1100));
    landed(app);
    assert_eq!(plays(&played), 3);
    assert_eq!(played.lock().unwrap()[0], fx.dir.join("a.mp4"));

    // Beside both, the other buttons, the wheel, a move and a release open nothing.
    let beside = (cover.x - 2, link.y - 1);
    let on = middle(link);
    for (kind, at) in [
        (PRESS, beside),
        (MouseEventKind::Down(MouseButton::Right), on),
        (MouseEventKind::ScrollUp, on),
        (MouseEventKind::Moved, on),
        (MouseEventKind::Up(MouseButton::Left), on),
    ] {
        mouse_at(app, kind, at, later(1100));
        landed(app);
        assert_eq!(plays(&played), 3, "{kind:?}");
    }
    assert_eq!(notices(app), "");
}

/// The first press took a row of the palette, the second lands on what the new tab shows there.
#[test]
fn the_second_press_of_a_double_click_that_opened_the_tab_starts_no_player() {
    for make in [local, server] {
        let mut fx = make("a.mp4", MP4);
        cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
        let played = note_plays(&mut fx.app);
        let mut now = Instant::now();
        // Opened, then opened again while its tab is a hidden one.
        for round in 1..=2 {
            fx.press_in_palette("a.mp4", now);
            show(&mut fx.app);
            let app = &mut fx.app;
            let [cover, link] = app.media.play_at[..] else {
                panic!("no cover and link");
            };
            for part in [cover, link] {
                mouse_at(app, PRESS, middle(part), now + Duration::from_millis(200));
                assert!(!opening(app, app.active), "{round}: {part:?}");
            }
            mouse_at(app, PRESS, middle(link), now + Duration::from_secs(1));
            landed(app);
            assert_eq!(plays(&played), round);
            fx.open_note();
            now += Duration::from_secs(10);
        }
    }
}

/// The video was opened long before; the first press took away what covered part of its place.
#[test]
fn the_second_press_of_a_double_click_that_uncovered_the_tab_starts_no_player() {
    for front in ["dialog", "palette", "terminal"] {
        let mut fx = local("a.mp4", MP4);
        cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
        let played = note_plays(&mut fx.app);
        fx.open_note();
        fx.open("a.mp4");
        let app = &mut fx.app;
        let now = Instant::now() + Duration::from_secs(60);
        if front == "dialog" {
            app.set_active(0);
            app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
            app.run_command("file.close", CmdArgs::None);
            draw(app);
            let Some(DialogWidget::Confirm(d)) = app.dialog.as_ref().map(|d| &d.widget) else {
                panic!("no question");
            };
            let discard = middle(d.button_areas[1]);
            mouse_at(app, PRESS, discard, now);
            assert!(app.dialog.is_none() && app.docs.len() == 1);
        } else if front == "palette" {
            app.set_active(0);
            press_row(app, "tab.next", None, now);
            assert_eq!(app.active, 1);
        } else {
            // An ended shell: its x asks nothing.
            let tab = fake_tab("sh", TermStatus::Exited(0));
            app.terminal.tabs.push(tab);
            app.terminal.visible = true;
            draw(app);
            let panel = app.layout.terminal;
            let bar = tab_bar(app, panel.width);
            let x = panel.x + bar.tabs[0].x + bar.tabs[0].close.unwrap();
            mouse_at(app, PRESS, (x, panel.y), now);
            assert!(app.terminal.tabs.is_empty() && !app.terminal.visible);
        }
        show(app);
        let [cover, link] = app.media.play_at[..] else {
            panic!("no cover and link");
        };
        for part in [cover, link] {
            mouse_at(app, PRESS, middle(part), now + Duration::from_millis(200));
            assert!(!opening(app, app.active), "{front}: {part:?}");
        }
        let after = now + DOUBLE_CLICK + Duration::from_millis(1);
        mouse_at(app, PRESS, middle(cover), after);
        landed(app);
        assert_eq!(plays(&played), 1, "{front}");
    }
}

#[test]
fn the_second_press_of_a_double_click_that_opened_an_svg_keeps_the_picture() {
    let mut fx = local("a.svg", b"<svg/>");
    decode_with(&mut fx.app, |_| Ok(image((10, 10), (10, 10), 1)));
    let now = Instant::now();
    fx.press_in_palette("a.svg", now);
    show(&mut fx.app);
    let app = &mut fx.app;
    let label = middle(app.media.text_at);
    mouse_at(app, PRESS, label, now + Duration::from_millis(200));
    assert!(media::svg_picture(app, 0));
    mouse_at(app, PRESS, label, now + Duration::from_secs(1));
    assert!(media::svg_text(app, 0));
}

#[test]
fn nothing_but_a_press_starts_the_player() {
    let mut fx = local("a.mp4", MP4);
    let played = note_plays(&mut fx.app);
    let now = Instant::now();
    // The gap the real program has; the test app has none.
    fx.app.enter_repeat_gap = ENTER_REPEAT_GAP;
    // An Enter typed just before the tab came up is still held.
    fx.open_note();
    enter_at(&mut fx.app, now);
    fx.open("a.mp4");
    show(&mut fx.app);
    let app = &mut fx.app;
    let mut at = now + Duration::from_millis(600);
    for _ in 0..100 {
        enter_at(app, at);
        at += Duration::from_millis(30);
    }
    for _ in 0..3 {
        at += Duration::from_secs(5);
        let mut repeat = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        repeat.kind = KeyEventKind::Repeat;
        app.handle_key_at(repeat, at);
    }
    media::reload(app, 1);
    show(app);
    let path = app.docs[1].path.clone().unwrap();
    app.open_path(&path).unwrap();
    app.handle_fs_event(FsEvent::Modified(path));
    show(app);
    assert_eq!(plays(&played), 0);
    assert!(!opening(app, 1));
    enter_at(app, at + Duration::from_secs(5));
    landed(app);
    assert_eq!(plays(&played), 1, "a press of its own");
}

#[test]
fn a_file_that_is_no_video_is_not_handed_on() {
    for body in [
        &b"#EXTM3U\n#EXTINF:1,\nhttp://example.com/a\n"[..],
        b"[Desktop Entry]\nType=Application\nExec=id\n",
        b"#!/bin/sh\nid; id; id\n",
        b"",
    ] {
        let mut fx = local("a.mp4", body);
        let played = note_plays(&mut fx.app);
        fx.open("a.mp4");
        show(&mut fx.app);
        enter_at(&mut fx.app, Instant::now());
        landed(&mut fx.app);
        assert_eq!(plays(&played), 0);
        let said = notices(&fx.app);
        assert_eq!(said, "a.mp4 is not a video, so it was not opened");
    }
}

thread_local! {
    /// Dropped when the thread that set it ends.
    static ALIVE: Cell<Option<Sender<()>>> = const { Cell::new(None) };
}

#[test]
fn a_missing_player_is_told_and_one_that_ran_is_not() {
    let status = |code: i32| ExitStatus::from_raw(code << 8);
    for (exit, want) in [
        (None, "No player on this computer could open a.mp4"),
        (
            Some(status(3)),
            "No player on this computer could open a.mp4",
        ),
        (Some(status(0)), ""),
    ] {
        let mut fx = local("a.mp4", MP4);
        let (alive, over) = mpsc::channel::<()>();
        let alive = Mutex::new(Some(alive));
        play_with(&mut fx.app, move |_| {
            ALIVE.set(alive.lock().unwrap().take());
            let status = exit.ok_or(LaunchError::NoOpener)?;
            Ok(std::thread::spawn(move || Some(status)))
        });
        fx.open("a.mp4");
        show(&mut fx.app);
        enter_at(&mut fx.app, Instant::now());
        // The launch's thread is gone, so it said all it ever will.
        assert_eq!(
            over.recv_timeout(PATIENCE),
            Err(RecvTimeoutError::Disconnected)
        );
        fx.app.tick(Instant::now());
        assert!(!opening(&fx.app, 0));
        assert_eq!(notices(&fx.app), want, "{exit:?}");
    }
}

/// A slow disk or a slow opener: the window goes on, and more presses start no second player.
#[test]
fn a_slow_launch_holds_neither_the_window_nor_a_second_player() {
    let mut fx = local("a.mp4", MP4);
    let (tell, began) = mpsc::channel();
    let (go, held) = mpsc::channel::<()>();
    let (tell, held) = (Mutex::new(tell), Mutex::new(held));
    play_with(&mut fx.app, move |_| {
        let _ = tell.lock().unwrap().send(());
        let _ = held.lock().unwrap().recv_timeout(PATIENCE);
        Ok(std::thread::spawn(|| None))
    });
    fx.open("a.mp4");
    show(&mut fx.app);
    let now = Instant::now();
    enter_at(&mut fx.app, now);
    began.recv_timeout(PATIENCE).unwrap();
    let screen = text(&draw(&mut fx.app));
    assert!(screen.contains("Opening…"), "{screen}");
    assert!(!screen.contains(LINK), "{screen}");
    enter_at(&mut fx.app, now + Duration::from_secs(5));
    assert!(opening(&fx.app, 0));
    go.send(()).unwrap();
    landed(&mut fx.app);
    assert!(began.try_recv().is_err(), "a second player");
    let screen = show(&mut fx.app);
    assert!(screen.contains(LINK), "{screen}");
}

// ---- changes of the file ---------------------------------------------------------------------------

#[test]
fn a_changed_video_gets_a_new_cover_once_it_is_no_longer_written() {
    let mut fx = local("a.mp4", MP4);
    cover_with(&mut fx.app, |path, _| {
        let long = fs::metadata(path).unwrap().len() > 16;
        Ok(cover(if long { (30, 10) } else { (40, 20) }, None))
    });
    fx.open("a.mp4");
    show(&mut fx.app);
    let path = fx.dir.join("a.mp4");
    let before = started(&fx.app);
    for n in 1..20 {
        fs::write(&path, [MP4, &vec![0; n]].concat()).unwrap();
        fx.app.handle_fs_event(FsEvent::Modified(path.clone()));
        draw(&mut fx.app);
    }
    assert_eq!(started(&fx.app), before, "no cover per change");
    assert!(has_picture(&fx.app, 0), "the old cover stays meanwhile");
    let later = Instant::now() + Duration::from_secs(3);
    fx.app.dirty = false;
    fx.app.tick(later);
    assert!(fx.app.dirty, "a frame is asked for");
    show(&mut fx.app);
    assert_eq!(started(&fx.app), before + 1);
    assert_eq!(media::info(&fx.app, 0), "30 × 10 · 35 B");
}

#[test]
fn a_cover_of_the_old_file_never_lands_after_a_change() {
    let mut fx = local("a.mp4", MP4);
    let (tell, began) = mpsc::channel();
    let (go, held) = mpsc::channel::<(u32, u32)>();
    let (tell, held) = (Mutex::new(tell), Mutex::new(held));
    cover_with(&mut fx.app, move |_, _| {
        let _ = tell.lock().unwrap().send(());
        let own = held.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        Ok(cover(own, None))
    });
    fx.open("a.mp4");
    draw(&mut fx.app);
    began.recv_timeout(PATIENCE).unwrap();
    media::reload(&mut fx.app, 0);
    go.send((40, 20)).unwrap();
    settle(&mut fx.app, 0);
    assert!(!has_picture(&fx.app, 0), "the answer of the old file");
    go.send((30, 10)).unwrap();
    show(&mut fx.app);
    assert_eq!(media::info(&fx.app, 0), "30 × 10 · 16 B");
}

#[test]
fn a_deleted_video_keeps_its_cover_and_says_so_on_a_press() {
    let mut fx = local("a.mp4", MP4);
    cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
    let played = note_plays(&mut fx.app);
    fx.open("a.mp4");
    show(&mut fx.app);
    let path = fx.dir.join("a.mp4");
    fs::remove_file(&path).unwrap();
    fx.app.handle_fs_event(FsEvent::Removed(path));
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0));
    assert_eq!(fx.app.docs[0].disk_state, DiskState::DeletedOnDisk);
    fx.app.notices.clear();
    enter_at(&mut fx.app, Instant::now());
    landed(&mut fx.app);
    assert_eq!(notices(&fx.app), "a.mp4: This file no longer exists");
    assert_eq!(plays(&played), 0);
}

#[test]
fn a_video_that_lost_its_permission_says_so_in_the_language_of_the_interface() {
    let mut fx = local("a.mp4", MP4);
    let played = note_plays(&mut fx.app);
    fx.app.settings.language = crate::i18n::Lang::Vi;
    fx.open("a.mp4");
    show(&mut fx.app);
    let path = fx.dir.join("a.mp4");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_ok() {
        return; // root reads it all the same
    }
    enter_at(&mut fx.app, Instant::now());
    landed(&mut fx.app);
    let app = &fx.app;
    let error = app.tf("doc.permission_denied", &[("path", &path.display())]);
    assert!(!error.contains("permission denied"), "{error}");
    let want = app.tf("media.failed", &[("error", &error)]);
    assert_eq!(notices(app), format!("a.mp4: {want}"));
    assert_eq!(plays(&played), 0);
}

// ---- a server's video ------------------------------------------------------------------------------

#[test]
fn the_cover_and_the_player_of_a_server_video_use_one_private_copy() {
    let mut fx = server("a.mp4", MP4);
    let seen = Played::default();
    let to = seen.clone();
    cover_with(&mut fx.app, move |path, _| {
        to.lock().unwrap().push(path.to_path_buf());
        Ok(cover((40, 20), None))
    });
    let played = note_plays(&mut fx.app);
    fx.open("a.mp4");
    show(&mut fx.app);
    let copies = fx.copied();
    assert_eq!(copies.len(), 1);
    assert_eq!(fs::read(&copies[0]).unwrap(), MP4);
    assert_eq!(*seen.lock().unwrap(), copies);
    let now = Instant::now();
    enter_at(&mut fx.app, now);
    landed(&mut fx.app);
    // Without the server the copy still opens.
    fx.link.as_ref().unwrap().kill();
    let place = fx.place;
    wait(&mut fx.app, "the link never went down", |app| {
        !place_jobs::connected(app, place)
    });
    enter_at(&mut fx.app, now + Duration::from_secs(5));
    landed(&mut fx.app);
    assert_eq!(
        *played.lock().unwrap(),
        [copies[0].clone(), copies[0].clone()]
    );
}

#[test]
fn a_copy_that_is_gone_is_made_again_and_a_changed_video_gets_its_own() {
    let mut fx = server("a.mp4", MP4);
    let played = note_plays(&mut fx.app);
    fx.open("a.mp4");
    show(&mut fx.app);
    fs::remove_file(&fx.copied()[0]).unwrap();
    let now = Instant::now();
    enter_at(&mut fx.app, now);
    landed(&mut fx.app);
    assert_eq!(notices(&fx.app), "");
    assert_eq!(fs::read(&played.lock().unwrap()[0]).unwrap(), MP4);
    // Changed, and the tab has not read it yet: the press must not play the old one.
    fs::write(fx.disk.join("a.mp4"), MP4_NEW).unwrap();
    media::reload(&mut fx.app, 0);
    enter_at(&mut fx.app, now + Duration::from_secs(5));
    landed(&mut fx.app);
    assert_eq!(fs::read(&played.lock().unwrap()[1]).unwrap(), MP4_NEW);
}

#[test]
fn a_server_video_over_the_limit_says_so_and_offers_no_player() {
    let mut fx = server("a.mp4", b"");
    let played = note_plays(&mut fx.app);
    let file = fs::File::create(fx.disk.join("a.mp4")).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    fx.open("a.mp4");
    let screen = show(&mut fx.app);
    assert!(
        screen.contains("This file is too large to show"),
        "{screen}"
    );
    assert!(!screen.contains(LINK), "{screen}");
    enter_at(&mut fx.app, Instant::now());
    assert!(!opening(&fx.app, 0));
    assert_eq!((plays(&played), fx.copied().len()), (0, 0));
}

#[test]
fn a_server_video_opened_without_a_link_says_so() {
    let mut fx = server("a.mp4", MP4);
    fx.link.as_ref().unwrap().kill();
    let place = fx.place;
    wait(&mut fx.app, "the link never went down", |app| {
        !place_jobs::connected(app, place)
    });
    fx.open("a.mp4");
    let screen = show(&mut fx.app);
    assert!(screen.contains("Not connected to the server"), "{screen}");
    assert!(!screen.contains(LINK), "{screen}");
}

// ---- close, switch, quit -----------------------------------------------------------------------------

#[test]
fn closing_the_tab_or_switching_the_workspace_ends_the_cover() {
    for switch in [false, true] {
        let mut fx = local("a.mp4", MP4);
        let (began, ended) = hold_covers(&mut fx.app);
        fx.open("a.mp4");
        draw(&mut fx.app);
        began.recv_timeout(PATIENCE).unwrap();
        if switch {
            fx.app
                .open_workspace(crate::workspace::Workspace::single(fx.copies.clone()));
        } else {
            fx.app.close_doc(0);
        }
        assert_eq!(kept_tabs(&fx.app), 0);
        wait(&mut fx.app, "the cover goes on", |_| {
            ended.load(Ordering::SeqCst) == 1
        });
    }
}

#[test]
fn the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop() {
    for failed in [false, true] {
        let mut fx = server("a.mp4", MP4);
        let (began, ended) = hold_covers(&mut fx.app);
        fx.open("a.mp4");
        draw(&mut fx.app);
        began.recv_timeout(PATIENCE).unwrap();
        assert_eq!(fx.copied().len(), 1);
        // A quit that is still a question keeps the copies and the cover's worker.
        fx.open_note();
        fx.app
            .handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(fx.app.docs[1].is_modified());
        fx.app.run_command("app.quit", CmdArgs::None);
        assert!(fx.app.dialog.is_some() && !fx.app.quit);
        assert_eq!(fx.copied().len(), 1);
        assert_eq!(cancelled(&fx.app, 0), Some(false));
        let result = if failed {
            Err(anyhow::anyhow!("the terminal went away"))
        } else {
            Ok(())
        };
        let dir = fx.copies.with_file_name("recovery");
        let r = crate::event_loop::exit(result, &mut fx.app, &dir, &mut || {}, Duration::ZERO);
        assert_eq!(r.is_err(), failed);
        assert_eq!(ended.load(Ordering::SeqCst), 1, "waited for its end");
        let left: Vec<_> = fs::read_dir(fx.copies.join("vr-ide")).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

/// A worker that does not end (a hung disk) must not hold the exit.
#[test]
fn the_exit_does_not_wait_for_a_worker_that_hangs() {
    let mut fx = local("a.mp4", MP4);
    let (tell, began) = mpsc::channel();
    let (go, held) = mpsc::channel::<()>();
    let (tell, held) = (Mutex::new(tell), Mutex::new(held));
    let ended = Arc::new(AtomicBool::new(false));
    let end = ended.clone();
    cover_with(&mut fx.app, move |_, _| {
        let _ = tell.lock().unwrap().send(());
        let _ = held.lock().unwrap().recv_timeout(PATIENCE);
        end.store(true, Ordering::SeqCst);
        Err(MediaError::Cancelled)
    });
    set_end_wait(&mut fx.app, Duration::from_millis(1));
    fx.open("a.mp4");
    draw(&mut fx.app);
    began.recv_timeout(PATIENCE).unwrap();
    media::shutdown(&mut fx.app);
    assert!(!ended.load(Ordering::SeqCst), "waited for the worker");
    let _ = go.send(());
}

#[test]
fn the_start_deletes_what_a_killed_run_left_and_nothing_else() {
    let mut fx = local("a.mp4", MP4);
    let base = fx.copies.with_file_name("run2");
    let old = base.join("vr-ide").join("media-0123456789abcdef");
    let other = base.join("vr-ide").join("other");
    for dir in [&old, &other] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("video-1.mp4"), MP4).unwrap();
        fs::write(dir.join("lock"), "").unwrap();
    }
    let private = fs::Permissions::from_mode(0o700);
    fs::set_permissions(base.join("vr-ide"), private.clone()).unwrap();
    fs::set_permissions(&old, private).unwrap();
    media::start_with(&mut fx.app, Store::at(vec![base]));
    wait(&mut fx.app, "the leftovers stay", |_| !old.exists());
    assert!(other.join("video-1.mp4").exists());
}

#[test]
fn thirty_open_videos_make_one_cover_and_start_no_player() {
    let mut fx = local("v0.mp4", MP4);
    cover_with(&mut fx.app, |_, _| Ok(cover((40, 20), None)));
    let played = note_plays(&mut fx.app);
    for n in 0..30 {
        let name = format!("v{n}.mp4");
        fs::write(fx.dir.join(&name), MP4).unwrap();
        fx.open(&name);
    }
    show(&mut fx.app);
    fx.app.tick(Instant::now());
    assert_eq!(started(&fx.app), 1);
    assert_eq!(plays(&played), 0);
}
