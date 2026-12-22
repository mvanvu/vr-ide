//! Picture and video tabs of a server whose link was down (AC-11): after a reconnect the user
//! agreed to and after a new connect of the place. The places here have no watcher while a file
//! changes, so only the way back can tell the tab.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::DiskState;
use vr_media::MediaError;
use vr_remote::error::ConnectError;
use vr_remote::fs::{CALL_DEADLINE, RemoteFs};
use vr_remote::remote::{LinkState, Remote};
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};

use crate::app::{App, Focus};
use crate::app_tests::{press, test_app};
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
pub(crate) type Links = Arc<Mutex<Vec<(Remote, ServerHandle)>>>;

/// Starts a fresh helper of the same install for each `go`.
struct Helpers {
    install: PathBuf,
    prefix: PathBuf,
    go: Receiver<()>,
    pub(crate) links: Links,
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

/// Holds the workers of place jobs at each file they ask the server for, and lists those files.
#[derive(Default)]
pub(crate) struct Gate {
    state: Mutex<Held>,
    moved: Condvar,
}

#[derive(Default)]
struct Held {
    asked: Vec<PathBuf>,
    /// Askers from this number on wait; `None`: nobody but `only`.
    from: Option<usize>,
    /// The one asker that waits although the gate is open.
    only: Option<usize>,
    /// Where the supervisor waits as it restores the place after a reconnect.
    restore_at: Option<PathBuf>,
}

impl Gate {
    fn ask(&self, path: &Path) {
        let mut s = self.state.lock().unwrap();
        match std::thread::current().name() {
            Some("vr-place-job") => {}
            Some("vr-remote-supervisor") => {
                while s.restore_at.as_deref() == Some(path) {
                    s = self.moved.wait(s).unwrap();
                }
                return;
            }
            _ => return,
        }
        let me = s.asked.len();
        s.asked.push(path.to_path_buf());
        while s.only == Some(me) || s.from.is_some_and(|from| me >= from) {
            s = self.moved.wait(s).unwrap();
        }
    }

    /// Whoever asks from now on waits.
    pub(crate) fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.from = Some(s.asked.len());
    }

    /// The next reconnect looks at the open file `path` only once the gate opens, and does what
    /// follows that look only then. `path` must be the one file it looks at.
    pub(crate) fn hold_restore(&self, path: PathBuf) {
        self.state.lock().unwrap().restore_at = Some(path);
    }

    pub(crate) fn open(&self) {
        self.open_but(None);
    }

    /// Lets the place jobs go on; the supervisor stays where it is held.
    pub(crate) fn open_jobs(&self) {
        self.state.lock().unwrap().from = None;
        self.moved.notify_all();
    }

    /// Lets every asker go on but number `only`.
    fn open_but(&self, only: Option<usize>) {
        let mut s = self.state.lock().unwrap();
        (s.from, s.only, s.restore_at) = (None, only, None);
        self.moved.notify_all();
    }

    fn asked(&self) -> Vec<PathBuf> {
        self.state.lock().unwrap().asked.clone()
    }
}

/// A server file system whose place jobs wait at `gate`, with the base deadline `base`.
fn gated(remote: &Remote, gate: &Arc<Gate>, base: Duration) -> RemoteFs {
    let rfs = RemoteFs::with_deadline(remote.clone(), base);
    let gate = gate.clone();
    rfs.set_locate_hook(move |path| gate.ask(path));
    rfs
}

/// How the link comes back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Way {
    /// The user agrees to the reconnect of the place.
    Agree,
    /// The user connects the place again.
    Connect,
}

pub(crate) struct Fx {
    pub(crate) app: App,
    pub(crate) place: PlaceId,
    /// The folder as the app names it, and where the server keeps it.
    pub(crate) dir: PathBuf,
    pub(crate) disk: PathBuf,
    base: PathBuf,
    pub(crate) links: Links,
    go: Sender<()>,
    decoded: Arc<Mutex<Vec<Vec<u8>>>>,
    pub(crate) gate: Arc<Gate>,
    _dirs: [tempfile::TempDir; 2],
}

/// A window with a supervised SSH place that serves `files`.
pub(crate) fn server(files: &[(&str, &[u8])]) -> Fx {
    server_with(files, CALL_DEADLINE)
}

/// [`server`] whose requests get no answer after `deadline` (and a little more per size).
pub(crate) fn server_with(files: &[(&str, &[u8])], deadline: Duration) -> Fx {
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
    let gate = Arc::default();
    let rfs = gated(&remote, &gate, deadline);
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
        gate,
        _dirs: [tmp, install],
    }
}

impl Fx {
    /// Opens `name` and draws it; the index of its tab.
    pub(crate) fn open(&mut self, name: &str) -> usize {
        let path = self.dir.join(name);
        place_jobs::open_at(&mut self.app, self.place, path, false);
        quiet(&mut self.app);
        show(&mut self.app);
        self.app.active
    }

    pub(crate) fn write(&self, name: &str, body: &[u8]) {
        fs::write(self.disk.join(name), body).unwrap();
    }

    pub(crate) fn delete(&self, name: &str) {
        fs::remove_file(self.disk.join(name)).unwrap();
    }

    /// The place's watcher tells of a change of `name`.
    pub(crate) fn event(&mut self, name: &str) {
        let ev = vr_core::FsEvent::Modified(self.dir.join(name));
        self.app.apply_place_event(self.place, ev);
        quiet(&mut self.app);
    }

    pub(crate) fn drop_link(&mut self) {
        self.links.lock().unwrap().last().unwrap().1.kill();
        let end = Instant::now() + PATIENCE;
        while place_jobs::connected(&self.app, self.place) {
            assert!(Instant::now() < end, "the link never went down");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The user agrees to the reconnect: the supervisor's launch goes through, and the link is
    /// up and restored; the window has not taken the events yet.
    pub(crate) fn relaunch(&mut self) {
        let live = self.app.places.ssh(self.place).unwrap().live().unwrap();
        let events = live.remote.events();
        self.launch();
        let end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let ev = events.recv_timeout(left).expect("the link came back");
            if ev == vr_remote::remote::RemoteEvent::Reconnected {
                return;
            }
        }
    }

    /// The user agrees to the reconnect, and the supervisor's launch goes through.
    fn launch(&mut self) {
        let live = self.app.places.ssh(self.place).unwrap().live().unwrap();
        assert_eq!(live.remote.state(), LinkState::Stalled);
        crate::remote::lifecycle::retry_place(&mut self.app, self.place);
        self.go.send(()).unwrap();
    }

    /// The user agrees to the reconnect; the link is up, and the supervisor waits where the gate
    /// holds it ([`Gate::hold_restore`]).
    pub(crate) fn up(&mut self) {
        self.app.notices.clear();
        self.launch();
        let end = Instant::now() + PATIENCE;
        while !place_jobs::connected(&self.app, self.place) {
            assert!(Instant::now() < end, "the link never came up");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Runs the window until it said that the link is back and every answer is in.
    pub(crate) fn settle(&mut self) {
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
        if way == Way::Agree {
            self.relaunch();
            return self.settle();
        }
        self.connect(vec![self.dir.clone()], Vec::new());
        quiet(&mut self.app);
    }

    /// The user connects the place, whose link is down, again: the server has `folders` and
    /// no longer `missing`.
    fn connect(&mut self, folders: Vec<PathBuf>, missing: Vec<PathBuf>) {
        let state = SshState::Disconnected { gave_up: false };
        self.app.places.ssh_mut(self.place).unwrap().state = state;
        let (install, prefix) = (self._dirs[1].path(), self.base.join("srv"));
        let (remote, handle) = testkit::remote_at(install, &prefix);
        let server = gated(&remote, &self.gate, CALL_DEADLINE);
        for dir in &folders {
            server.open_root(dir).unwrap();
        }
        for dir in &missing {
            assert!(server.open_root(dir).is_err());
        }
        self.links.lock().unwrap().push((remote.clone(), handle));
        let new = NewSsh {
            target: TARGET.into(),
            server,
            life: Some(life_with(&remote, None)),
            remote,
            link: None,
            folders,
            panel_tab: false,
        };
        assert!(self.app.refill_ssh(self.place, new, missing).is_ok());
    }

    /// The link comes back while every place job is held; the window has taken it.
    pub(crate) fn back_held(&mut self, way: Way) {
        self.app.notices.clear();
        self.gate.close();
        match way {
            Way::Agree => {
                self.relaunch();
                self.app.tick(Instant::now());
            }
            Way::Connect => self.connect(vec![self.dir.clone()], Vec::new()),
        }
    }

    /// Waits until a place job has its answer, which the window has not taken yet.
    fn answered(&mut self) {
        let end = Instant::now() + PATIENCE;
        while place_jobs::answered(&mut self.app) == 0 {
            assert!(Instant::now() < end, "no answer came");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Shows tab `i` and draws it.
    fn show(&mut self, i: usize) {
        self.app.set_active(i);
        show(&mut self.app);
    }

    /// The names in the notices about files that changed while the link was down.
    pub(crate) fn told(&self) -> Vec<String> {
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

    pub(crate) fn state(&self, i: usize) -> DiskState {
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
    for way in [Way::Agree, Way::Connect] {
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
            Way::Agree => vec!["gone.png, hidden.png, shown.png".to_string()],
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
    for way in [Way::Agree, Way::Connect] {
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
    for way in [Way::Agree, Way::Connect] {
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
    fx.away(Way::Agree, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "read by the tab");
    fx.open("b.txt");
    fx.write("a.svg", b"<svg>22</svg>\n");
    fx.event("a.svg");
    fx.away(Way::Agree, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "heard of while hidden");
    fx.away(Way::Agree, |fx| fx.write("a.svg", b"<svg>333</svg>\n"));
    assert_eq!(fx.told(), ["a.svg"]);
    fx.away(Way::Agree, |_| {});
    assert_eq!(fx.told(), Vec::<String>::new(), "named once");
    fx.away(Way::Agree, |fx| fx.delete("a.svg"));
    assert_eq!(fx.told(), ["a.svg"]);
    assert_eq!(fx.state(0), DiskState::DeletedOnDisk);
    fx.away(Way::Agree, |_| {});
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
    fx.away(Way::Agree, |_| {});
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

#[test]
fn thirty_changed_deleted_or_returned_pictures_never_start_more_than_one_job() {
    let names: Vec<String> = (0..30).map(|n| format!("{n}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"old"[..])).collect();
    for way in [Way::Agree, Way::Connect] {
        let mut fx = server(&files);
        for n in &names {
            fx.open(n);
        }
        for what in ["changed", "deleted", "returned"] {
            let at = format!("{way:?}, {what}");
            let gone = what == "deleted";
            fx.drop_link();
            for n in &names {
                match gone {
                    true => fx.delete(n),
                    false => fx.write(n, what.as_bytes()),
                }
            }
            fx.back_held(way);
            assert_eq!(place_jobs::pending(&fx.app), 1, "{at}: one look");
            fx.gate.open();
            fx.answered();
            fx.gate.close();
            fx.app.tick(Instant::now());
            // Only wrong marks need the second job.
            let marks = usize::from(what != "changed");
            assert_eq!(place_jobs::pending(&fx.app), marks, "{at}: one more");
            fx.gate.open();
            if marks > 0 {
                fx.answered();
                fx.app.tick(Instant::now());
            }
            assert_eq!(place_jobs::pending(&fx.app), 0, "{at}: nothing after it");
            for i in 0..names.len() {
                assert_eq!(fx.state(i) == DiskState::DeletedOnDisk, gone, "{at}: {i}");
            }
            let told: Vec<usize> = fx.told().iter().map(|l| l.split(", ").count()).collect();
            match way {
                Way::Agree => assert_eq!(told, [30], "{at}: {}", notices(&fx.app)),
                Way::Connect => assert!(told.is_empty(), "{at}: {}", notices(&fx.app)),
            }
        }
    }
}

#[test]
fn the_reconnect_asks_for_no_picture_and_the_look_for_no_closed_one() {
    let names = ["closed.png", "hidden.png", "shown.png"];
    let mut fx = server(&names.map(|n| (n, &b"old"[..])));
    for n in names {
        fx.open(n);
    }
    fx.app.close_doc(0);
    let before = fx.gate.asked().len();
    fx.drop_link();
    fx.relaunch();
    assert_eq!(fx.gate.asked().len(), before);
    fx.settle();
    let open = ["hidden.png", "shown.png"].map(|n| fx.dir.join(n));
    assert_eq!(fx.gate.asked()[before..], open);
}

/// The server never follows such a link for a look, so only the tab's own read can tell.
#[test]
fn a_picture_behind_a_link_out_is_marked_and_put_right_when_its_file_goes_and_comes_back() {
    for way in [Way::Agree, Way::Connect] {
        for hidden in [false, true] {
            let at = format!("{way:?}, hidden: {hidden}");
            let mut fx = server(&[("b.png", b"other")]);
            let out = fx.disk.with_file_name("out.png");
            fs::write(&out, b"old").unwrap();
            symlink("../out.png", fx.disk.join("a.png")).unwrap();
            let path = fx.dir.join("a.png");
            place_jobs::open_at(&mut fx.app, fx.place, path, true);
            show(&mut fx.app);
            assert!(fx.info(0).starts_with(&made_from(3)), "{}", fx.info(0));
            fx.open("b.png");
            let rest = usize::from(hidden);
            fx.show(rest);
            fx.away(way, |_| fs::remove_file(&out).unwrap());
            fx.show(0);
            assert_eq!(fx.state(0), DiskState::DeletedOnDisk, "{at}");
            assert!(has_picture(&fx.app, 0), "{at}: the last picture");
            fx.show(rest);
            fx.away(way, |_| fs::write(&out, b"newer").unwrap());
            assert_eq!(fx.state(0), DiskState::InSync, "{at}: the mark goes");
            fx.show(0);
            assert!(fx.info(0).starts_with(&made_from(5)), "{at}");
            assert_eq!(fx.state(0), DiskState::InSync, "{at}");
        }
    }
}

#[test]
fn the_last_picture_stays_marked_when_its_folder_is_gone_at_a_connect() {
    let names = ["hidden.png", "waits.png", "shown.png"];
    let mut fx = server(&names.map(|n| (n, &b"old"[..])));
    let tabs = names.map(|n| fx.open(n));
    // Hidden, so it reads its file only when it is shown.
    fx.write("waits.png", b"newer");
    fx.event("waits.png");
    fx.drop_link();
    fs::remove_dir_all(&fx.disk).unwrap();
    fx.connect(Vec::new(), vec![fx.dir.clone()]);
    quiet(&mut fx.app);
    show(&mut fx.app);
    for i in tabs {
        assert_eq!(fx.state(i), DiskState::DeletedOnDisk, "{}", names[i]);
        fx.show(i);
        assert_eq!(fx.state(i), DiskState::DeletedOnDisk, "{}", names[i]);
        let said = media::message(&fx.app, i);
        assert!(has_picture(&fx.app, i), "{}: {said}", names[i]);
    }
    fx.drop_link();
    fs::create_dir_all(&fx.disk).unwrap();
    for n in names {
        fx.write(n, b"restored");
    }
    fx.connect(vec![fx.dir.clone()], Vec::new());
    quiet(&mut fx.app);
    for i in tabs {
        assert_eq!(fx.state(i), DiskState::InSync, "{}", names[i]);
        fx.show(i);
        assert!(fx.info(i).starts_with(&made_from(8)), "{}", names[i]);
    }
}

#[test]
fn a_picture_of_a_folder_that_is_not_open_any_more_stays_as_it_is() {
    let mut fx = server(&[("hidden.png", b"old"), ("shown.png", b"old")]);
    let tabs = ["hidden.png", "shown.png"].map(|n| fx.open(n));
    let reads = started(&fx.app);
    fx.drop_link();
    fx.connect(Vec::new(), Vec::new());
    quiet(&mut fx.app);
    for i in tabs {
        fx.show(i);
        assert!(has_picture(&fx.app, i), "{}", media::message(&fx.app, i));
        assert_eq!(fx.state(i), DiskState::InSync);
    }
    assert_eq!(started(&fx.app), reads);
}

#[test]
fn a_declined_link_is_asked_about_only_when_the_file_is_opened_again() {
    for way in [Way::Agree, Way::Connect] {
        let mut fx = server(&[]);
        fs::write(fx.disk.with_file_name("out.png"), b"old").unwrap();
        symlink("../out.png", fx.disk.join("a.png")).unwrap();
        fx.open("a.png");
        assert!(fx.app.dialog.is_some());
        // Cancel is selected.
        press(&mut fx.app, "enter");
        assert!(fx.app.dialog.is_none());
        fx.away(way, |_| {});
        show(&mut fx.app);
        assert!(fx.app.dialog.is_none(), "{way:?}: nobody asked");
        let path = fx.dir.join("a.png");
        place_jobs::files_changed(&mut fx.app, fx.place, vec![path]);
        show(&mut fx.app);
        assert!(fx.app.dialog.is_none(), "{way:?}: nor after a list");
        assert_eq!(media::message(&fx.app, 0), fx.app.t("media.outside"));
        fx.open("a.png");
        assert!(fx.app.dialog.is_some(), "{way:?}: opened again");
    }
}

#[test]
fn a_change_the_shown_tab_read_before_the_look_is_still_named() {
    let mut fx = server(&[("a.png", b"old")]);
    let i = fx.open("a.png");
    fx.drop_link();
    fx.write("a.png", b"newer");
    fx.back_held(Way::Agree);
    show(&mut fx.app);
    assert!(fx.info(i).starts_with(&made_from(5)), "{}", fx.info(i));
    assert_eq!(fx.told(), Vec::<String>::new(), "the look is held");
    fx.gate.open();
    quiet(&mut fx.app);
    assert_eq!(fx.told(), ["a.png"]);
}

#[test]
fn a_file_that_is_back_before_the_mark_is_confirmed_gets_no_mark() {
    for way in [Way::Agree, Way::Connect] {
        let mut fx = server(&[("a.png", b"old")]);
        let i = fx.open("a.png");
        fx.drop_link();
        fx.delete("a.png");
        fx.back_held(way);
        fx.gate.open();
        fx.answered();
        fx.gate.close();
        fx.write("a.png", b"newer");
        fx.app.tick(Instant::now());
        assert_eq!(place_jobs::pending(&fx.app), 1, "{way:?}: asked again");
        assert_eq!(fx.state(i), DiskState::InSync, "{way:?}");
        fx.gate.open();
        quiet(&mut fx.app);
        assert_eq!(fx.state(i), DiskState::InSync, "{way:?}");
    }
}

#[test]
fn a_mark_is_confirmed_only_after_the_earlier_check_of_the_same_file() {
    let mut fx = server(&[("a.png", b"old")]);
    let i = fx.open("a.png");
    fx.drop_link();
    fx.delete("a.png");
    fx.relaunch();
    fx.gate.close();
    let first = fx.gate.asked().len();
    let ev = vr_core::FsEvent::Modified(fx.dir.join("a.png"));
    fx.app.apply_place_event(fx.place, ev);
    fx.app.tick(Instant::now());
    assert_eq!(place_jobs::pending(&fx.app), 2, "the check and the look");
    fx.gate.open_but(Some(first));
    fx.answered();
    fx.app.tick(Instant::now());
    assert_eq!(place_jobs::pending(&fx.app), 2, "the confirmation waits");
    assert_eq!(fx.state(i), DiskState::InSync);
    fx.gate.open();
    quiet(&mut fx.app);
    assert_eq!(fx.state(i), DiskState::DeletedOnDisk);
}
