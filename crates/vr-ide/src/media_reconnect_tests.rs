//! Picture and video tabs of a server whose link was down (AC-11): after the supervisor's own
//! reconnect and after a new connect of the place. The places here have no watcher while a file
//! changes, so only the way back can tell the tab.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::DiskState;
use vr_media::MediaError;
use vr_remote::error::ConnectError;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};

use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::commands::file;
use crate::media;
use crate::media::testing::{cover_with, decode_with, has_picture, opening, play_with, started};
use crate::media_copy::Store;
use crate::media_player;
use crate::media_tests::{by_len, quiet, show};
use crate::place_jobs;
use crate::places::{Live, NewSsh, PlaceId, SshState, SshWorkspace};
use crate::remote::lifecycle::life_with;
use crate::slash_tests::{notices, typ};

/// Only bounds a wait that never ends.
const PATIENCE: Duration = Duration::from_secs(30);
const TARGET: &str = "bob@devbox";
const MP4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0";
const MP4_NEW: &[u8] = b"\0\0\0\x20ftypmp42\0\0\x02\0";

/// The connections made so far; the last one is the live one.
type Links = Arc<Mutex<Vec<(Remote, ServerHandle)>>>;

/// Starts a fresh helper of the same install for each `go`.
struct Helpers {
    install: PathBuf,
    prefix: PathBuf,
    go: Receiver<()>,
    links: Links,
}

impl Connector for Helpers {
    fn master_alive(&mut self) -> bool {
        true
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Attempt {
        let result = match self.go.recv() {
            Ok(()) => {
                let (remote, handle) = testkit::remote_at(&self.install, &self.prefix);
                let started = (remote.session().unwrap(), remote.info().clone());
                self.links.lock().unwrap().push((remote, handle));
                Ok(started)
            }
            Err(_) => Err(ConnectError::Cancelled),
        };
        Attempt {
            result,
            installed: false,
        }
    }
}

struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

/// How the link comes back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// The supervisor of the place reconnects.
    Alone,
    /// The user connects the place again.
    Connect,
}

struct Fx {
    app: App,
    place: PlaceId,
    /// The folder as the app names it, and where the server keeps it.
    dir: PathBuf,
    disk: PathBuf,
    base: PathBuf,
    links: Links,
    go: Sender<()>,
    decoded: Arc<Mutex<Vec<Vec<u8>>>>,
    _dirs: [tempfile::TempDir; 2],
}

/// A window with a supervised SSH place that serves `files`.
fn server(files: &[(&str, &[u8])]) -> Fx {
    let (tmp, install) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let base = tmp.path().canonicalize().unwrap();
    let (dir, prefix) = (base.join("w"), base.join("srv"));
    let disk = prefix.join(dir.strip_prefix("/").unwrap());
    for d in [&dir, &disk, &base.join("run")] {
        fs::create_dir_all(d).unwrap();
    }
    for (name, body) in files {
        fs::write(disk.join(name), body).unwrap();
    }
    let mut app = test_app(&dir).0;
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    app.recovery_dir = Some(base.join("recovery"));
    media::start_with(&mut app, Store::at(vec![base.join("run")]));
    cover_with(&mut app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
    let decoded = Arc::new(Mutex::new(Vec::new()));
    let log = decoded.clone();
    decode_with(&mut app, move |ask| {
        log.lock().unwrap().push(ask.bytes.to_vec());
        Ok(by_len(ask.bytes))
    });

    let (remote, handle) = testkit::remote_at(install.path(), &prefix);
    let rfs = RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&dir).unwrap(), dir);
    let links = Links::default();
    links.lock().unwrap().push((remote.clone(), handle));
    let (go, wait) = mpsc::channel();
    let helpers = Helpers {
        install: install.path().to_path_buf(),
        prefix,
        go: wait,
        links: links.clone(),
    };
    let sup = Supervisor::start(rfs.clone(), Box::new(helpers), Box::new(NoWait));
    let place = app.places.reserve_id();
    let live = SshState::Live(Box::new(Live {
        life: Some(life_with(&remote, Some(sup))),
        remote,
        fs: vr_fs::PlaceFs::remote(place, Arc::new(rfs)).unwrap(),
        link: None,
    }));
    let mut ws = SshWorkspace::new(place, TARGET, "devbox", [0; 16], live);
    ws.ws.add_checked(dir.clone()).unwrap();
    app.places.insert(ws).unwrap();
    crate::commands::explorer::sync_places(&mut app);
    Fx {
        app,
        place,
        dir,
        disk,
        base,
        links,
        go,
        decoded,
        _dirs: [tmp, install],
    }
}

impl Fx {
    /// Opens `name` and draws it; the index of its tab.
    fn open(&mut self, name: &str) -> usize {
        let path = self.dir.join(name);
        place_jobs::open_at(&mut self.app, self.place, path, false);
        quiet(&mut self.app);
        show(&mut self.app);
        self.app.active
    }

    fn write(&self, name: &str, body: &[u8]) {
        fs::write(self.disk.join(name), body).unwrap();
    }

    fn delete(&self, name: &str) {
        fs::remove_file(self.disk.join(name)).unwrap();
    }

    /// The place's watcher tells of a change of `name`.
    fn event(&mut self, name: &str) {
        let ev = vr_core::FsEvent::Modified(self.dir.join(name));
        self.app.apply_place_event(self.place, ev);
        quiet(&mut self.app);
    }

    fn drop_link(&mut self) {
        self.links.lock().unwrap().last().unwrap().1.kill();
        let end = Instant::now() + PATIENCE;
        while place_jobs::connected(&self.app, self.place) {
            assert!(Instant::now() < end, "the link never went down");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Lets the supervisor's launch through and waits until the link is up and restored; the
    /// window has not taken the events yet.
    fn relaunch(&mut self) {
        let live = self.app.places.ssh(self.place).unwrap().live().unwrap();
        let events = live.remote.events();
        self.go.send(()).unwrap();
        let end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let ev = events.recv_timeout(left).expect("the link came back");
            if ev == vr_remote::remote::RemoteEvent::Reconnected {
                return;
            }
        }
    }

    /// Runs the window until it said that the link is back and every answer is in.
    fn settle(&mut self) {
        let said = self.app.tf("rlife.reconnected", &[("target", &TARGET)]);
        let end = Instant::now() + PATIENCE;
        while !self.app.notices.iter().any(|n| n.text == said) {
            assert!(Instant::now() < end, "{}", notices(&self.app));
            self.app.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        quiet(&mut self.app);
    }

    /// The link is lost, `meanwhile` happens on the server, and the link comes back.
    fn away(&mut self, way: Way, meanwhile: impl FnOnce(&Fx)) {
        self.drop_link();
        meanwhile(self);
        self.app.notices.clear();
        if way == Way::Alone {
            self.relaunch();
            return self.settle();
        }
        let state = SshState::Disconnected { gave_up: false };
        self.app.places.ssh_mut(self.place).unwrap().state = state;
        let (install, prefix) = (self._dirs[1].path(), self.base.join("srv"));
        let (remote, handle) = testkit::remote_at(install, &prefix);
        let server = RemoteFs::new(remote.clone());
        server.open_root(&self.dir).unwrap();
        self.links.lock().unwrap().push((remote.clone(), handle));
        let new = NewSsh {
            target: TARGET.into(),
            server,
            life: Some(life_with(&remote, None)),
            remote,
            link: None,
            folders: vec![self.dir.clone()],
            panel_tab: false,
        };
        assert!(self.app.refill_ssh(self.place, new, Vec::new()).is_ok());
        quiet(&mut self.app);
    }

    /// The names in the notices about files that changed while the link was down.
    fn told(&self) -> Vec<String> {
        let whole = self.app.tf("rfile.changed_list", &[("list", &"|")]);
        let (before, after) = whole.split_once('|').unwrap();
        self.app
            .notices
            .iter()
            .filter_map(|n| n.text.strip_prefix(before)?.strip_suffix(after))
            .map(String::from)
            .collect()
    }

    fn info(&self, i: usize) -> String {
        media::info(&self.app, i)
    }

    fn state(&self, i: usize) -> DiskState {
        self.app.docs[i].disk_state
    }

    fn decodes(&self) -> usize {
        self.decoded.lock().unwrap().len()
    }
}

/// How the info line of a picture made from `n` bytes begins.
fn made_from(n: usize) -> String {
    format!("{n} × 4 · TEST")
}

#[test]
fn pictures_changed_or_deleted_while_the_link_was_down_are_put_right_after_it() {
    for way in [Way::Alone, Way::Connect] {
        let names = ["hidden.png", "gone.png", "same.png", "shown.png"];
        let files = names.map(|n| (n, &b"old"[..]));
        let mut fx = server(&files);
        let [hidden, gone, same, shown] = names.map(|n| fx.open(n));
        assert_eq!(fx.decodes(), 4);
        fx.away(way, |fx| {
            fx.write("shown.png", b"newer");
            fx.write("hidden.png", b"newest");
            fx.delete("gone.png");
        });
        show(&mut fx.app);
        assert!(fx.info(shown).starts_with(&made_from(5)), "{way:?}");
        assert_eq!(fx.decodes(), 5, "{way:?}: a hidden tab decodes nothing");
        assert_eq!(fx.state(gone), DiskState::DeletedOnDisk, "{way:?}");
        assert!(has_picture(&fx.app, gone), "{way:?}: the last picture");
        for i in [hidden, same, shown] {
            assert_eq!(fx.state(i), DiskState::InSync, "{way:?}");
        }
        fx.app.set_active(hidden);
        show(&mut fx.app);
        assert!(fx.info(hidden).starts_with(&made_from(6)), "{way:?}");
        let before = fx.decodes();
        for i in [same, gone] {
            fx.app.set_active(i);
            show(&mut fx.app);
            assert!(fx.info(i).starts_with(&made_from(3)), "{way:?}");
        }
        assert_eq!(fx.decodes(), before, "{way:?}: nothing new to decode");
        assert_eq!(fx.state(gone), DiskState::DeletedOnDisk, "{way:?}");
        let told = match way {
            Way::Alone => vec!["gone.png, hidden.png, shown.png".to_string()],
            Way::Connect => Vec::new(),
        };
        assert_eq!(fx.told(), told, "{way:?}: {}", notices(&fx.app));

        // Back on the server, and nothing else: only its mark goes.
        fx.away(way, |fx| fx.write("gone.png", b"again"));
        assert_eq!(fx.state(gone), DiskState::InSync, "{way:?}");
        show(&mut fx.app);
        assert!(fx.info(gone).starts_with(&made_from(5)), "{way:?}");
        fx.app.notices.clear();
        fx.away(way, |_| {});
        let decodes = fx.decodes();
        show(&mut fx.app);
        assert_eq!(fx.decodes(), decodes, "{way:?}: unchanged");
        assert_eq!(fx.told(), Vec::<String>::new(), "{way:?}");
    }
}

/// The server never follows such a link to tell a version, so no list of changes names it.
#[test]
fn a_picture_behind_a_link_out_of_the_folder_is_read_again_after_the_link_was_down() {
    for way in [Way::Alone, Way::Connect] {
        let mut fx = server(&[]);
        let out = fx.disk.with_file_name("out.png");
        fs::write(&out, b"old").unwrap();
        symlink("../out.png", fx.disk.join("a.png")).unwrap();
        let path = fx.dir.join("a.png");
        place_jobs::open_at(&mut fx.app, fx.place, path, true);
        show(&mut fx.app);
        assert!(fx.info(0).starts_with(&made_from(3)), "{}", fx.info(0));
        fx.away(way, |_| fs::write(&out, b"newer").unwrap());
        show(&mut fx.app);
        assert!(fx.info(0).starts_with(&made_from(5)), "{way:?}");
        assert_eq!(fx.state(0), DiskState::InSync, "{way:?}");
    }
}

#[test]
fn a_video_changed_while_the_link_was_down_plays_and_covers_its_new_content() {
    for way in [Way::Alone, Way::Connect] {
        let mut fx = server(&[("a.mp4", MP4), ("b.txt", b"b\n")]);
        let covered = Arc::new(Mutex::new(Vec::new()));
        let log = covered.clone();
        cover_with(&mut fx.app, move |file, _| {
            log.lock().unwrap().push(fs::read(file).unwrap());
            Err(MediaError::ToolMissing("ffmpeg"))
        });
        let played = Arc::new(Mutex::new(Vec::new()));
        let log = played.clone();
        play_with(&mut fx.app, move |file| {
            let opener = media_player::launch(file)?;
            media_player::take_launched();
            let file = file.as_path().to_path_buf();
            log.lock().unwrap().push((fs::read(&file).unwrap(), file));
            Ok(opener)
        });
        let i = fx.open("a.mp4");
        fx.away(way, |fx| fx.write("a.mp4", MP4_NEW));
        // Before any frame: the player gets the new content although the cover is still old.
        let now = Instant::now();
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        fx.app.handle_key_at(enter, now);
        let end = Instant::now() + PATIENCE;
        while opening(&fx.app, i) {
            assert!(Instant::now() < end, "the launch never ended");
            std::thread::sleep(Duration::from_millis(1));
            fx.app.tick(Instant::now());
        }
        let (body, copy) = played.lock().unwrap().pop().expect("a player started");
        assert_eq!(body, MP4_NEW, "{way:?}");
        // The pause of a video that may still be written is over.
        fx.app.tick(Instant::now() + Duration::from_secs(3));
        show(&mut fx.app);
        assert_eq!(*covered.lock().unwrap(), [MP4, MP4_NEW], "{way:?}");
        // One copy per version, shared by the cover and the player (SEC-MP-12).
        let copies = fs::read_dir(copy.parent().unwrap()).unwrap();
        let videos = copies.filter(|e| e.as_ref().unwrap().path().extension().is_some());
        assert_eq!(videos.count(), 2, "{way:?}");
    }
}

#[test]
fn an_svg_that_was_text_before_is_named_only_when_it_changed_while_the_link_was_down() {
    let mut fx = server(&[("a.svg", b"<svg/>\n"), ("b.txt", b"b\n")]);
    let path = fx.dir.join("a.svg");
    file::open_as_text(&mut fx.app, fx.place, path, false);
    quiet(&mut fx.app);
    assert!(!media::is(&fx.app, 0));
    place_jobs::open_as_picture(&mut fx.app, 0);
    quiet(&mut fx.app);
    show(&mut fx.app);
    assert!(media::is(&fx.app, 0));
    // One change that the shown tab reads, and one that it hears of while it is hidden.
    fx.write("a.svg", b"<svg>1</svg>\n");
    fx.event("a.svg");
    show(&mut fx.app);
    fx.away(Way::Alone, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "read by the tab");
    fx.open("b.txt");
    fx.write("a.svg", b"<svg>22</svg>\n");
    fx.event("a.svg");
    fx.away(Way::Alone, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "heard of while hidden");
    fx.away(Way::Alone, |fx| fx.write("a.svg", b"<svg>333</svg>\n"));
    assert_eq!(fx.told(), ["a.svg"]);
    fx.away(Way::Alone, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "named once");
    fx.away(Way::Alone, |fx| fx.delete("a.svg"));
    assert_eq!(fx.told(), ["a.svg"]);
    assert_eq!(fx.state(0), DiskState::DeletedOnDisk);
    fx.away(Way::Alone, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "gone is named once too");
    // Never an editable document (SEC-MP-14).
    let doc = &fx.app.docs[0];
    assert!(media::is(&fx.app, 0) && doc.read_only && !doc.is_modified());
    assert_eq!(doc.buffer.text().len_chars(), 0);
}

/// The text stays in the tab, so the version the switch read must not count as seen.
#[test]
fn an_svg_whose_switch_to_the_picture_was_refused_is_still_told_and_saved_as_text() {
    let mut fx = server(&[("a.svg", b"<svg/>\n")]);
    let path = fx.dir.join("a.svg");
    file::open_as_text(&mut fx.app, fx.place, path, false);
    quiet(&mut fx.app);
    fx.write("a.svg", b"<svg>theirs</svg>\n");
    fx.links.lock().unwrap()[0].1.cut();
    place_jobs::open_as_picture(&mut fx.app, 0);
    assert!(place_jobs::pending(&fx.app) > 0, "the read is held");
    typ(&mut fx.app, "mine");
    fx.links.lock().unwrap()[0].1.heal();
    quiet(&mut fx.app);
    assert!(!media::is(&fx.app, 0) && fx.app.docs[0].is_modified());
    fx.away(Way::Alone, |_| {});
    assert_eq!(fx.told(), ["a.svg"]);
    assert_eq!(fx.state(0), DiskState::ChangedOnDisk);
    fx.app
        .run_command("file.save", crate::commands::CmdArgs::None);
    quiet(&mut fx.app);
    let there = fs::read(fx.disk.join("a.svg")).unwrap();
    assert_eq!(there, b"<svg>theirs</svg>\n", "nothing is overwritten");
}

#[test]
fn a_link_lost_again_during_the_look_leaves_it_to_the_next_reconnect() {
    let mut fx = server(&[("gone.png", b"old"), ("shown.png", b"old")]);
    let [gone, shown] = ["gone.png", "shown.png"].map(|n| fx.open(n));
    fx.drop_link();
    fx.relaunch();
    fx.drop_link();
    // The window hears of the reconnect only now, when nothing can answer any more.
    fx.app.tick(Instant::now());
    quiet(&mut fx.app);
    show(&mut fx.app);
    for i in [gone, shown] {
        assert!(has_picture(&fx.app, i));
        assert_eq!(fx.state(i), DiskState::InSync);
    }
    fx.write("shown.png", b"newer");
    fx.delete("gone.png");
    fx.app.notices.clear();
    fx.relaunch();
    fx.settle();
    show(&mut fx.app);
    // A read that met the lost link waits before it tries again.
    fx.app.tick(Instant::now() + Duration::from_secs(3));
    show(&mut fx.app);
    assert!(fx.info(shown).starts_with(&made_from(5)));
    assert_eq!(fx.state(gone), DiskState::DeletedOnDisk);
}

#[test]
fn a_tab_closed_or_renamed_during_the_look_gets_no_answer_of_another_file() {
    let names = ["closed.png", "moved.png", "same.png", "gone.png"];
    let mut fx = server(&names.map(|n| (n, &b"old"[..])));
    for n in names {
        fx.open(n);
    }
    fx.drop_link();
    fx.relaunch();
    for n in ["closed.png", "gone.png"] {
        fx.delete(n);
    }
    let (from, to) = (fx.disk.join("moved.png"), fx.disk.join("new.png"));
    fs::rename(from, to).unwrap();
    fx.links.lock().unwrap().last().unwrap().1.cut();
    // Takes the reconnect; the server's answers are held.
    fx.app.tick(Instant::now());
    assert!(place_jobs::pending(&fx.app) > 0);
    fx.app.docs[1].path = Some(fx.dir.join("new.png"));
    fx.app.close_doc(0);
    fx.links.lock().unwrap().last().unwrap().1.heal();
    quiet(&mut fx.app);
    let states = [0, 1, 2].map(|i| fx.state(i));
    assert_eq!(
        states,
        [
            DiskState::InSync,
            DiskState::InSync,
            DiskState::DeletedOnDisk
        ]
    );
}

#[test]
fn thirty_pictures_are_asked_for_in_one_job_that_starts_no_read_of_a_hidden_one() {
    let names: Vec<String> = (0..30).map(|n| format!("{n}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"old"[..])).collect();
    let mut fx = server(&files);
    for n in &names {
        fx.open(n);
    }
    let before = started(&fx.app);
    fx.drop_link();
    fx.relaunch();
    fx.links.lock().unwrap().last().unwrap().1.cut();
    fx.app.tick(Instant::now());
    assert_eq!(place_jobs::pending(&fx.app), 1);
    fx.links.lock().unwrap().last().unwrap().1.heal();
    quiet(&mut fx.app);
    show(&mut fx.app);
    assert_eq!(started(&fx.app), before + 1, "only the shown tab reads");
    assert_eq!(fx.decodes(), 30);
}
