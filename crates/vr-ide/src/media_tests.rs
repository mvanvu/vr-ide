//! Media tabs through the app: a tab never changes its file (SEC-MP-13, 14, AC-9), the ways to
//! open one (AC-1), loading and disk changes (AC-8, 10, 11, SEC-MP-1, 3), keys, mouse and
//! animation (AC-4, 5) and what a frame shows (AC-2, 3, SEC-MP-15).
//!
//! Disk changes are reported to the app by hand and decoders are held on channels, so no test
//! depends on a watcher or on time. An SSH place serves the same path string as the window's own
//! folder, which is the decoy that must stay as it was.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use ratatui::{Terminal, backend::TestBackend};
use vr_core::{DiskState, FsEvent};
use vr_media::{Image, Kind, MediaError};
use vr_remote::fs::RemoteFs;
use vr_remote::testkit::{self, ServerHandle};

use crate::app::{App, Focus};
use crate::app_tests::{press, run, test_app};
use crate::commands::CmdArgs;
use crate::commands::dialog::{DialogAction, DocRef};
use crate::commands::explorer;
use crate::commands::file::{self, SaveOutcome};
use crate::commands::{find, search};
use crate::media;
use crate::media::testing::{
    decode_with, frame, has_picture, image, kept_tabs, settle, started, working,
};
use crate::place_jobs::{self, AfterSave};
use crate::places::{Live, PlaceId, SshState, SshWorkspace};
use crate::recovery;
use crate::slash_tests::{key, notices, set_input_and_enter, typ};
use crate::theme::{ColorDepth, Theme};
use crate::ui::dialog::{DialogWidget, Outcome, PromptDialog};
use crate::ui::safe_text::is_unsafe_char;
use crate::ui::tabs::{Part, hit_part};

/// Valid text too: the kind of picture a save or a reload could turn into an editable document.
const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>\n";
/// Only bounds a wait that never ends.
const PATIENCE: Duration = Duration::from_secs(20);
/// Escape, right-to-left override and bell in a name.
const NASTY: &str = "a\u{1b}[2J\u{202e}b\u{7}.png";

struct Fx {
    link: Option<ServerHandle>,
    app: App,
    place: PlaceId,
    /// The folder as the app names it.
    dir: PathBuf,
    /// The same folder where the place keeps it.
    disk: PathBuf,
    /// What the server's paths resolve beneath.
    prefix: PathBuf,
    recovery: PathBuf,
    _dirs: Vec<tempfile::TempDir>,
}

/// A window whose own folder holds `files`.
fn local(files: &[(&str, &[u8])]) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let dir = base.join("w");
    fs::create_dir(&dir).unwrap();
    write_all(&dir, files);
    let mut app = test_app(&dir).0;
    let recovery = base.join("recovery");
    app.recovery_dir = Some(recovery.clone());
    explorer::ensure_loaded(&mut app);
    // The whole width for the picture and its messages.
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    Fx {
        link: None,
        app,
        place: PlaceId::LOCAL,
        disk: dir.clone(),
        dir,
        prefix: base.join("srv"),
        recovery,
        _dirs: vec![tmp],
    }
}

/// [`local`] with an SSH place that serves `files` under the path of the window's own folder,
/// which holds other bytes under the same names.
fn server(files: &[(&str, &[u8])]) -> Fx {
    let decoys: Vec<(&str, &[u8])> = files.iter().map(|(n, _)| (*n, &b"decoy"[..])).collect();
    let mut fx = local(&decoys);
    fx.disk = fx.prefix.join(fx.dir.strip_prefix("/").unwrap());
    fs::create_dir_all(&fx.disk).unwrap();
    write_all(&fx.disk, files);
    let live = connect(&mut fx);
    fx.place = fx.app.places.reserve_id();
    let live = live(fx.place);
    let mut ws = SshWorkspace::new(fx.place, "bob@devbox", "devbox", [0; 16], live);
    ws.ws.add_checked(fx.dir.clone()).unwrap();
    fx.app.places.insert(ws).unwrap();
    explorer::sync_places(&mut fx.app);
    quiet(&mut fx.app);
    fx
}

/// Both places with the same files.
fn both(files: &[(&str, &[u8])]) -> [Fx; 2] {
    [local(files), server(files)]
}

fn write_all(dir: &Path, files: &[(&str, &[u8])]) {
    for (name, body) in files {
        fs::write(dir.join(name), body).unwrap();
    }
}

/// A new connection to the server's folders, as the state of a place.
fn connect(fx: &mut Fx) -> impl FnOnce(PlaceId) -> SshState + use<> {
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote_at(install.path(), &fx.prefix);
    let rfs = RemoteFs::new(remote.clone());
    assert_eq!(rfs.open_root(&fx.dir).unwrap(), fx.dir);
    fx._dirs.push(install);
    fx.link = Some(handle);
    move |id| {
        SshState::Live(Box::new(Live {
            remote,
            fs: vr_fs::PlaceFs::remote(id, Arc::new(rfs)).unwrap(),
            link: None,
            life: None,
        }))
    }
}

impl Fx {
    fn at(&self) -> &'static str {
        if self.place.is_local() {
            "local"
        } else {
            "server"
        }
    }

    fn open(&mut self, name: &str) {
        let path = self.dir.join(name);
        let r = place_jobs::open_at(&mut self.app, self.place, path, false);
        assert_eq!(r, Some(Ok(())), "{name}");
    }

    /// Reports what happened to `name`, as the place's watcher does.
    fn event(&mut self, name: &str) {
        let path = self.dir.join(name);
        let ev = if self.disk.join(name).exists() {
            FsEvent::Modified(path)
        } else {
            FsEvent::Removed(path)
        };
        if self.place.is_local() {
            self.app.handle_fs_event(ev);
        } else {
            self.app.apply_place_event(self.place, ev);
        }
        quiet(&mut self.app);
    }

    fn write(&self, name: &str, body: &[u8]) {
        fs::write(self.disk.join(name), body).unwrap();
    }

    fn rename(&mut self, from: &str, to: &str) {
        let (dir, path) = (self.dir.clone(), self.dir.join(from));
        let _ = explorer::rename_in_at(&mut self.app, self.place, &dir, &path, to);
        quiet(&mut self.app);
        assert!(self.disk.join(to).exists(), "{}", notices(&self.app));
    }

    fn drop_link(&self) {
        self.link.as_ref().unwrap().kill();
        let end = Instant::now() + PATIENCE;
        while place_jobs::connected(&self.app, self.place) {
            assert!(Instant::now() < end, "the link never went down");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn reconnect(&mut self) {
        let state = connect(self)(self.place);
        self.app.places.ssh_mut(self.place).unwrap().state = state;
        assert!(place_jobs::connected(&self.app, self.place));
    }

    /// Both folders: the place's own and, for a server, the decoy.
    fn disks(&self) -> [Snap; 2] {
        [snap(&self.disk), snap(&self.dir)]
    }

    /// The tab still is a picture that holds no text, nothing asks and nothing was written.
    fn untouched(&mut self, before: &[Snap; 2], what: &str) {
        quiet(&mut self.app);
        let app = &self.app;
        assert_eq!(self.disks(), *before, "{what}");
        assert!(app.dialog.is_none(), "{what}: a question opened");
        assert_eq!(app.docs.len(), 1, "{what}");
        assert!(media::is(app, 0), "{what}");
        let doc = &app.docs[0];
        assert!(doc.read_only && !doc.is_modified(), "{what}");
        assert_eq!(doc.buffer.text().len_chars(), 0, "{what}");
        assert!(recovery::app_entries(app, false).is_empty(), "{what}");
        assert!(!self.recovery.exists(), "{what}: a recovery file");
    }
}

/// A file's bytes, inode and time of its last change; no bytes for what is not a file.
type Stamp = (Option<Vec<u8>>, u64, i64, i64);
type Snap = BTreeMap<PathBuf, Stamp>;

fn snap(dir: &Path) -> Snap {
    let mut out = Snap::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let m = fs::symlink_metadata(&p).unwrap();
        let bytes = m.is_file().then(|| fs::read(&p).unwrap());
        out.insert(p, (bytes, m.ino(), m.mtime(), m.mtime_nsec()));
    }
    out
}

/// Runs the app until every place job is applied.
pub(crate) fn quiet(app: &mut App) {
    let end = Instant::now() + PATIENCE;
    while place_jobs::pending(app) > 0 {
        assert!(Instant::now() < end, "a place job never finished");
        std::thread::sleep(Duration::from_millis(1));
        app.tick(Instant::now());
    }
}

pub(crate) fn draw_in(app: &mut App, theme: &Theme, w: u16, h: u16) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render_with(f, app, theme)).unwrap();
    t.backend().buffer().clone()
}

pub(crate) fn draw(app: &mut App) -> Buffer {
    draw_in(app, &Theme::with_depth(ColorDepth::TrueColor), 100, 30)
}

/// Draws and takes the answers until a frame starts no more work.
pub(crate) fn show_in(app: &mut App, w: u16) -> Buffer {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    for _ in 0..10 {
        let buf = draw_in(app, &theme, w, 30);
        if !working(app, app.active) {
            return buf;
        }
        settle(app, app.active);
    }
    panic!("every frame starts new work");
}

pub(crate) fn show(app: &mut App) -> Buffer {
    show_in(app, 100)
}

fn row(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
}

pub(crate) fn screen(buf: &Buffer) -> String {
    let rows: Vec<String> = (0..buf.area.height).map(|y| row(buf, y)).collect();
    rows.join("\n")
}

fn unsafe_text(s: &str) -> bool {
    s.chars().any(|c| c != '\n' && is_unsafe_char(c))
}

/// A picture that tells which bytes it was made from: as wide as they are many.
pub(crate) fn by_len(bytes: &[u8]) -> Image {
    let own = (bytes.len() as u32, 4);
    image(own, own, 1)
}

/// How the info line of [`by_len`]'s picture begins.
fn made_from(bytes: &[u8]) -> String {
    format!("{} × 4 · TEST", bytes.len())
}

type Log = Arc<Mutex<Vec<Vec<u8>>>>;

/// Decodes with [`by_len`]; the log holds the bytes of every decode.
fn log_decodes(app: &mut App) -> Log {
    let log = Log::default();
    let to = log.clone();
    decode_with(app, move |ask| {
        to.lock().unwrap().push(ask.bytes.to_vec());
        Ok(by_len(ask.bytes))
    });
    log
}

fn decodes(log: &Log) -> usize {
    log.lock().unwrap().len()
}

/// Decoders that wait: each says it began, then waits for one `go`. Dropping `go` lets every
/// decode through, so a failed test leaves no thread behind.
struct Held {
    began: Receiver<()>,
    go: Sender<()>,
}

impl Held {
    fn wait(&self) {
        self.began.recv_timeout(PATIENCE).expect("a decode began");
    }
}

fn hold_decodes(app: &mut App) -> Held {
    let (tell, began) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let (tell, wait) = (Mutex::new(tell), Mutex::new(wait));
    decode_with(app, move |ask| {
        let _ = tell.lock().unwrap().send(());
        let _ = wait.lock().unwrap().recv();
        Ok(by_len(ask.bytes))
    });
    Held { began, go }
}

pub(crate) fn answer(app: &mut App, button: usize) {
    let d = app.dialog.take().expect("a dialog");
    crate::commands::dialog::answer(app, d, Outcome::Chosen(button));
    quiet(app);
}

fn refused(app: &App) -> bool {
    notices(app).contains(&media::refusal(app, 0).unwrap())
}

// ---- nothing changes the file (SEC-MP-13, AC-9) ------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Disk {
    Same,
    Changed,
    /// Changed, and no watcher told the app.
    Unseen,
    Deleted,
}

fn beside(app: &App, name: &str) -> PathBuf {
    app.docs[0].path.as_ref().unwrap().with_file_name(name)
}

fn save_as_widget(app: &App) -> DialogWidget {
    DialogWidget::Prompt(PromptDialog::new("t", "l", &app.active_name()))
}

/// Fields of the find box a replace in this file could work with.
fn fill_find(app: &mut App) {
    app.find.input.set("svg");
    app.find.replace.set("thread");
}

/// Runs a "replace this match", which has to stop because a picture holds no text.
fn replace_no_match(app: &mut App, replace: fn(&mut App)) {
    fill_find(app);
    replace(app);
    let said = notices(app);
    assert!(said.contains(app.t("find.no_file")), "{said}");
}

type Op = (&'static str, bool, fn(&mut App));

/// Everything that saves or edits; the flag: the user is told why it does nothing.
const OPS: &[Op] = &[
    ("ctrl+s", true, |a| press(a, "ctrl+s")),
    ("save", true, |a| run(a, "file.save")),
    ("save over", true, |a| run(a, "file.save_overwrite")),
    ("save_doc", true, |a| {
        assert_eq!(file::save_doc(a, 0), SaveOutcome::Failed)
    }),
    ("save_remote", true, |a| {
        let r = place_jobs::save_remote(a, 0, AfterSave::Close);
        assert_eq!(r, SaveOutcome::Failed);
    }),
    ("save as", true, |a| run(a, "file.save_as")),
    ("save as a new file", true, |a| {
        a.run_command("file.save_as", CmdArgs::Path("new.svg".into()));
    }),
    ("save as itself", true, |a| {
        let own = a.docs[0].path.clone().unwrap();
        a.run_command("file.save_as", CmdArgs::Path(own));
    }),
    ("save as over another file", true, |a| {
        a.run_command("file.save_as", CmdArgs::Path("other.txt".into()));
    }),
    ("a late Save As answer", true, |a| {
        let (w, doc) = (save_as_widget(a), DocRef::of(a, 0));
        file::answer_save_as(a, w, doc, "new.svg");
    }),
    ("a late Save As answer of a server", true, |a| {
        let (w, doc, to) = (save_as_widget(a), DocRef::of(a, 0), beside(a, "new.svg"));
        place_jobs::save_as_remote(a, w, doc, 0, to);
    }),
    ("a confirmed Save As of a server", true, |a| {
        let to = beside(a, "other.txt");
        place_jobs::save_as_confirmed(a, 0, to);
    }),
    ("a late Replace answer", true, |a| {
        let (doc, to) = (DocRef::of(a, 0), beside(a, "other.txt"));
        file::answer_replace(a, &doc, to, None);
    }),
    ("a late Keep mine answer", true, |a| {
        let doc = DocRef::of(a, 0);
        file::answer_external_change(a, &doc, None, true, 0);
    }),
    ("a late Recreate answer", true, |a| {
        let doc = DocRef::of(a, 0);
        file::answer_deleted(a, &doc, 0);
    }),
    ("the changed question", false, |a| {
        file::prompt_external_change(a, 0, true)
    }),
    ("the deleted question", false, |a| {
        file::prompt_deleted(a, 0)
    }),
    ("typing", true, |a| typ(a, "x<")),
    ("Enter", false, |a| key(a, KeyCode::Enter)),
    ("Backspace", false, |a| key(a, KeyCode::Backspace)),
    ("Delete", false, |a| key(a, KeyCode::Delete)),
    ("Tab", false, |a| key(a, KeyCode::Tab)),
    ("pasted text", false, |a| a.handle_paste("pasted\ntext")),
    ("paste", true, |a| {
        a.clipboard.set("copied\ntext").unwrap();
        run(a, "edit.paste");
    }),
    ("replace in the file", false, |a| {
        fill_find(a);
        run(a, "find.replace_open");
        assert!(a.find.project(), "a replace box for the picture");
    }),
    ("replace one", false, |a| {
        replace_no_match(a, |a| run(a, "find.replace_one"))
    }),
    ("replace all", true, |a| {
        fill_find(a);
        run(a, "find.replace_all");
    }),
    ("a late Replace One answer", false, |a| {
        replace_no_match(a, |a| find::answer_replace(a, Some(0)))
    }),
    ("a late Replace All answer", true, |a| {
        fill_find(a);
        find::answer_replace(a, Some(1));
    }),
    ("cut", false, |a| run(a, "edit.cut")),
    ("undo", false, |a| run(a, "edit.undo")),
    ("redo", false, |a| run(a, "edit.redo")),
    ("delete line", false, |a| run(a, "edit.delete_line")),
    ("duplicate line", false, |a| run(a, "edit.duplicate_line")),
    ("move line", false, |a| run(a, "edit.move_line_up")),
    ("comment", false, |a| run(a, "edit.toggle_comment")),
    ("indent", false, |a| run(a, "edit.indent")),
    ("/eol", true, |a| set_input_and_enter(a, "/eol crlf")),
    ("/sort", true, |a| set_input_and_enter(a, "/sort")),
    ("/trim", true, |a| set_input_and_enter(a, "/trim")),
    ("/upper", true, |a| set_input_and_enter(a, "/upper")),
    ("/indent", true, |a| set_input_and_enter(a, "/indent 2")),
    ("/save-as", true, |a| {
        set_input_and_enter(a, "/save-as new.svg")
    }),
    ("save after all of it", true, |a| press(a, "ctrl+s")),
];

#[test]
fn no_save_and_no_edit_reaches_the_file_of_a_media_tab() {
    for disk in [Disk::Same, Disk::Changed, Disk::Unseen, Disk::Deleted] {
        for name in ["a.svg", "a.png"] {
            for mut fx in both(&[(name, SVG.as_bytes()), ("other.txt", b"other\n")]) {
                log_decodes(&mut fx.app);
                fx.open(name);
                show(&mut fx.app);
                match disk {
                    Disk::Same => {}
                    Disk::Changed | Disk::Unseen => fx.write(name, b"<svg>changed</svg>"),
                    Disk::Deleted => fs::remove_file(fx.disk.join(name)).unwrap(),
                }
                if !matches!(disk, Disk::Same | Disk::Unseen) {
                    fx.event(name);
                }
                show(&mut fx.app);
                let before = fx.disks();
                for (what, says, op) in OPS {
                    let what = format!("{what}, {name} {disk:?}, {}", fx.at());
                    fx.app.notices.clear();
                    op(&mut fx.app);
                    fx.untouched(&before, &what);
                    assert!(!says || refused(&fx.app), "{what}: {}", notices(&fx.app));
                    crate::commands::palette::close(&mut fx.app);
                    find::close_box(&mut fx.app);
                    fx.app.focus = Focus::Editor;
                }
                show(&mut fx.app);
                fx.untouched(&before, "the next frames");
            }
        }
    }
}

#[test]
fn a_media_tab_never_holds_up_quitting_and_leaves_no_recovery_file() {
    for mut fx in both(&[("a.svg", SVG.as_bytes())]) {
        log_decodes(&mut fx.app);
        fx.open("a.svg");
        show(&mut fx.app);
        typ(&mut fx.app, "x");
        fx.write("a.svg", b"<svg>changed</svg>");
        fx.event("a.svg");
        let before = fx.disks();
        for button in [0, 1] {
            crate::commands::app::answer_quit(&mut fx.app, button);
            assert!(fx.app.quit, "{} button {button}", fx.at());
            assert!(fx.app.exit_messages.is_empty());
            fx.app.quit = false;
        }
        if fx.place.is_local() {
            run(&mut fx.app, "app.quit");
            assert!(fx.app.quit, "a question about nothing unsaved");
            fx.app.quit = false;
        }
        let state = recovery::RecoveryState::new();
        recovery::publish_app(&state, &fx.app);
        assert!(state.snapshot().is_empty());
        assert!(recovery::write_app(&fx.app, &fx.recovery).is_empty());
        assert_eq!(fx.app.keep_discarded(&[0]), Ok(Vec::new()));
        assert_eq!(fx.disks(), before);
    }
}

/// A replace of "needle" by "thread" in the project, previewed.
fn preview_replace(app: &mut App) {
    run(app, "search.replace_project");
    typ(app, "needle");
    key(app, KeyCode::Tab);
    typ(app, "thread");
    key(app, KeyCode::Enter);
    crate::search_tests::wait_search(app);
}

fn confirm_replace(app: &mut App) {
    key(app, KeyCode::Enter);
    assert!(matches!(
        app.dialog.as_ref().expect("the replace question").action,
        DialogAction::ReplaceInFiles
    ));
    answer(app, 0);
}

#[test]
fn replace_in_the_project_skips_an_svg_shown_as_a_picture() {
    let svg = b"<svg><title>needle</title></svg>\n";
    let mut fx = local(&[("a.svg", svg), ("b.txt", b"needle\n")]);
    log_decodes(&mut fx.app);
    fx.open("a.svg");
    show(&mut fx.app);
    let before = snap(&fx.disk);
    preview_replace(&mut fx.app);
    confirm_replace(&mut fx.app);
    crate::search_tests::wait_search(&mut fx.app);
    assert_eq!(fs::read(fx.disk.join("b.txt")).unwrap(), b"thread\n");
    let svg_path = fx.disk.join("a.svg");
    assert_eq!(snap(&fx.disk)[&svg_path], before[&svg_path]);
    assert!(!fx.app.docs[0].is_modified() && fx.app.docs[0].read_only);
}

/// The window's own folder holds the same files with the same match, so a replace planned on
/// either disk would show.
#[test]
fn replace_in_the_project_changes_nothing_behind_a_servers_picture() {
    let files: [(&str, &[u8]); 2] = [
        ("a.svg", b"<svg><title>needle</title></svg>\n"),
        ("b.txt", b"needle\n"),
    ];
    let mut fx = server(&files);
    write_all(&fx.dir, &files);
    log_decodes(&mut fx.app);
    fx.open("a.svg");
    show(&mut fx.app);
    let before = fx.disks();
    run(&mut fx.app, "search.replace_project");
    assert!(!fx.app.search.replace_mode, "the replace row opened");

    run(&mut fx.app, "search.project");
    typ(&mut fx.app, "needle");
    key(&mut fx.app, KeyCode::Enter);
    crate::search_tests::wait_search(&mut fx.app);
    let picture = fx.dir.join("a.svg");
    let found = &fx.app.search.groups;
    assert!(
        (found.iter()).any(|g| g.place == fx.place && g.path == picture),
        "{}",
        notices(&fx.app)
    );
    fx.app.notices.clear();
    fx.app.search.replace_mode = true;
    fx.app.search.field = search::Field::Replace;
    typ(&mut fx.app, "thread");
    key(&mut fx.app, KeyCode::Enter);
    assert!(fx.app.search.preview.is_none(), "a plan for server files");
    let why = fx
        .app
        .tf("search.replace_local_only", &[("target", &"bob@devbox")]);
    assert!(notices(&fx.app).contains(&why), "{}", notices(&fx.app));
    fx.untouched(&before, "a replace over SSH");
}

/// The picture is away while it is opened, so no tab comes of it, and back before the held
/// worker reaches it: the replace still owns the file.
#[test]
fn a_picture_that_does_not_open_stays_in_a_running_replace() {
    let mut fx = local(&[("a.svg", b"<svg>needle</svg>\n")]);
    preview_replace(&mut fx.app);
    let hold = Arc::new(AtomicUsize::new(0));
    fx.app.search.hold = Some(hold.clone());
    confirm_replace(&mut fx.app);
    let (here, away) = (fx.disk.join("a.svg"), fx.prefix.with_file_name("away"));
    fs::rename(&here, &away).unwrap();
    assert!(fx.app.open_path(&here).is_err());
    fs::rename(&away, &here).unwrap();
    hold.store(usize::MAX, Ordering::SeqCst);
    crate::search_tests::wait_search(&mut fx.app);
    let said = notices(&fx.app);
    assert_eq!(fs::read(&here).unwrap(), b"<svg>thread</svg>\n", "{said}");
    assert_eq!(kept_tabs(&fx.app), 0);
}

// ---- reload and disk changes (SEC-MP-14, AC-11) ------------------------------------------------

#[test]
fn a_changed_svg_is_drawn_again_and_never_becomes_text() {
    for mut fx in both(&[("a.svg", SVG.as_bytes())]) {
        let log = log_decodes(&mut fx.app);
        fx.open("a.svg");
        show(&mut fx.app);
        assert!(media::info(&fx.app, 0).starts_with(&made_from(SVG.as_bytes())));
        type Tell = fn(&mut Fx);
        let ways: [(&str, Tell); 4] = [
            ("event", |fx| fx.event("a.svg")),
            ("reload command", |fx| run(&mut fx.app, "file.reload")),
            ("a late Reload answer", |fx| {
                let doc = DocRef::of(&fx.app, 0);
                file::answer_external_change(&mut fx.app, &doc, None, true, 1);
            }),
            ("the list after a reconnect", |fx| {
                if fx.place.is_local() {
                    return fx.event("a.svg");
                }
                let path = fx.dir.join("a.svg");
                place_jobs::files_changed(&mut fx.app, fx.place, vec![path]);
            }),
        ];
        for (n, (way, tell)) in ways.into_iter().enumerate() {
            let new = format!("<svg>{}</svg>\n", "n".repeat(n + 1));
            fx.write("a.svg", new.as_bytes());
            let before = fx.disks();
            tell(&mut fx);
            quiet(&mut fx.app);
            show(&mut fx.app);
            let what = format!("{way}, {}", fx.at());
            let info = media::info(&fx.app, 0);
            assert!(
                info.starts_with(&made_from(new.as_bytes())),
                "{what}: {info}"
            );
            assert_eq!(log.lock().unwrap().last().unwrap(), new.as_bytes());
            fx.untouched(&before, &what);
            typ(&mut fx.app, "typed");
            press(&mut fx.app, "ctrl+s");
            fx.untouched(&before, &what);
            assert_eq!(fx.app.docs[0].disk_state, DiskState::InSync, "{what}");
        }
    }
}

#[test]
fn an_unchanged_file_is_not_decoded_again() {
    for mut fx in both(&[("a.png", b"one")]) {
        let log = log_decodes(&mut fx.app);
        fx.open("a.png");
        show(&mut fx.app);
        fx.event("a.png");
        show(&mut fx.app);
        assert_eq!(started(&fx.app), 2, "{}: the file was looked at", fx.at());
        assert_eq!(decodes(&log), 1, "{}", fx.at());
        assert!(has_picture(&fx.app, 0));
        for _ in 0..5 {
            draw(&mut fx.app);
        }
        assert_eq!(started(&fx.app), 2, "{}: a repaint reads nothing", fx.at());
    }
}

#[test]
fn a_deleted_file_keeps_its_picture_and_is_marked_until_it_is_back() {
    for mut fx in both(&[("a.png", b"one")]) {
        log_decodes(&mut fx.app);
        fx.open("a.png");
        show(&mut fx.app);
        fs::remove_file(fx.disk.join("a.png")).unwrap();
        fx.event("a.png");
        fx.event("a.png");
        show(&mut fx.app);
        let at = fx.at();
        assert_eq!(fx.app.docs[0].disk_state, DiskState::DeletedOnDisk, "{at}");
        assert!(media::info(&fx.app, 0).starts_with(&made_from(b"one")));
        let warned =
            (fx.app.notices.iter()).filter(|n| n.level == crate::app::NoticeLevel::Warning);
        assert_eq!(warned.count(), 1, "{at}: {}", notices(&fx.app));
        run(&mut fx.app, "file.reload");
        show(&mut fx.app);
        assert_eq!(fx.app.docs[0].disk_state, DiskState::DeletedOnDisk, "{at}");
        assert!(has_picture(&fx.app, 0), "{at}: the last picture stays");
        fx.write("a.png", b"it is back");
        fx.event("a.png");
        show(&mut fx.app);
        assert_eq!(fx.app.docs[0].disk_state, DiskState::InSync, "{at}");
        assert!(media::info(&fx.app, 0).starts_with(&made_from(b"it is back")));
    }
}

#[test]
fn a_file_changed_while_it_loads_never_shows_the_old_picture() {
    for mut fx in both(&[("a.png", b"old")]) {
        let held = hold_decodes(&mut fx.app);
        fx.open("a.png");
        draw(&mut fx.app);
        held.wait();
        fx.write("a.png", b"newer bytes");
        fx.event("a.png");
        drop(held.go);
        settle(&mut fx.app, 0);
        assert!(!has_picture(&fx.app, 0), "{}: a stale answer", fx.at());
        show(&mut fx.app);
        assert!(media::info(&fx.app, 0).starts_with(&made_from(b"newer bytes")));
    }
}

#[test]
fn a_file_renamed_while_it_loads_is_read_under_its_new_name() {
    for (to, kind) in [("b.png", Kind::Image), ("b.svg", Kind::Svg)] {
        for mut fx in both(&[("a.png", b"old")]) {
            let held = hold_decodes(&mut fx.app);
            fx.open("a.png");
            draw(&mut fx.app);
            held.wait();
            fx.rename("a.png", to);
            assert_eq!(fx.app.docs[0].path, Some(fx.dir.join(to)), "{}", fx.at());
            // The path holds another picture now: only a read of the new name is right.
            fx.write(to, b"under the new name");
            drop(held.go);
            show(&mut fx.app);
            assert_eq!(media::tab(&fx.app, 0).unwrap().kind, kind);
            let info = media::info(&fx.app, 0);
            assert!(
                info.starts_with(&made_from(b"under the new name")),
                "{to} {}: {info}",
                fx.at()
            );
        }
    }
}

// ---- ways to open one (AC-1) -------------------------------------------------------------------

/// The explorer row of `path` in `place`, once its folder is listed. A server's late listing is
/// announced to a watch only, so the folder is asked again after the watch is there.
pub(crate) fn listed_row(app: &mut App, place: PlaceId, path: &Path) -> usize {
    app.ensure_place_watches();
    app.explorer.reload_all();
    let end = Instant::now() + PATIENCE;
    loop {
        let row = (app.explorer.rows.iter())
            .position(|r| r.place == place && !r.header && r.path == path);
        if let Some(i) = row {
            return i;
        }
        assert!(Instant::now() < end, "{path:?} was never listed");
        std::thread::sleep(Duration::from_millis(1));
        app.drain_fs_events();
    }
}

/// What the tab bar shows, without the explorer beside it.
fn tab_bar(app: &App, buf: &Buffer) -> String {
    let t = app.layout.tabs_strip();
    (t.left()..t.right())
        .map(|x| buf[(x, t.y)].symbol())
        .collect()
}

#[test]
fn enter_on_an_explorer_row_opens_the_picture_of_its_place() {
    for mut fx in both(&[("photo.png", b"the right bytes")]) {
        log_decodes(&mut fx.app);
        fx.app.explorer.visible = true;
        let path = fx.dir.join("photo.png");
        fx.app.explorer.cursor = listed_row(&mut fx.app, fx.place, &path);
        fx.app.focus = Focus::Explorer;
        key(&mut fx.app, KeyCode::Enter);
        quiet(&mut fx.app);
        assert_eq!(fx.app.docs.len(), 1, "{}", notices(&fx.app));
        assert_eq!(fx.app.views[0].place, fx.place);
        let buf = show(&mut fx.app);
        assert!(media::info(&fx.app, 0).starts_with(&made_from(b"the right bytes")));
        let tabs = tab_bar(&fx.app, &buf);
        assert!(tabs.contains(" photo.png "), "{}: {tabs}", fx.at());
    }
}

/// The cell of the explorer row `name`, once drawn.
fn row_cell(app: &App, name: &str) -> (u16, u16) {
    let i = (app.explorer.rows.iter())
        .position(|r| r.name() == name)
        .unwrap();
    let a = app.explorer.area;
    (a.x + 3, a.y + (i - app.explorer.top) as u16)
}

fn click(app: &mut App, (x, y): (u16, u16)) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(app, MouseEventKind::Up(MouseButton::Left), x, y);
}

#[test]
fn a_click_on_an_explorer_row_opens_the_picture() {
    let mut fx = local(&[("photo.png", b"one")]);
    log_decodes(&mut fx.app);
    fx.app.explorer.visible = true;
    draw(&mut fx.app);
    let at = row_cell(&fx.app, "photo.png");
    click(&mut fx.app, at);
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0), "{}", notices(&fx.app));
}

#[test]
fn the_file_palette_and_the_open_command_show_the_picture_in_one_tab() {
    let mut fx = local(&[("photo.png", b"one"), ("notes.txt", b"n\n")]);
    log_decodes(&mut fx.app);
    press(&mut fx.app, "ctrl+p");
    let end = Instant::now() + PATIENCE;
    while fx.app.index_rx.is_some() {
        assert!(Instant::now() < end, "the file index never finished");
        std::thread::sleep(Duration::from_millis(1));
        fx.app.drain_index();
    }
    typ(&mut fx.app, "photo");
    key(&mut fx.app, KeyCode::Enter);
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0), "{}", notices(&fx.app));
    for path in [PathBuf::from("photo.png"), fx.dir.join("./photo.png")] {
        fx.app.run_command("file.open", CmdArgs::Path(path));
        assert_eq!(fx.app.docs.len(), 1, "one tab per file");
    }
    fx.app.open_path(Path::new("notes.txt")).unwrap();
    assert!(!media::is(&fx.app, 1), "a text file stays text");
}

#[test]
fn a_picture_named_on_the_command_line_opens() {
    let fx = local(&[("photo.png", b"one")]);
    let args = [fx.dir.join("photo.png").into_os_string()];
    let launch = crate::cli::resolve(&args, &fx.dir).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(launch.open_files.len(), 1);
    let mut app = test_app(&fx.dir).0;
    log_decodes(&mut app);
    for f in &launch.open_files {
        app.open_path(f).unwrap();
    }
    show(&mut app);
    assert!(has_picture(&app, 0));
}

#[test]
fn a_missing_local_picture_gives_an_error_and_no_tab() {
    let mut fx = local(&[]);
    let e = fx.app.open_path(Path::new("gone.png")).unwrap_err();
    assert!(e.to_string().contains("gone.png"), "{e}");
    assert!(fx.app.docs.is_empty());
    assert_eq!(kept_tabs(&fx.app), 0);
}

#[test]
fn a_missing_server_picture_says_so_in_its_tab() {
    let mut fx = server(&[]);
    log_decodes(&mut fx.app);
    fx.open("gone.png");
    show(&mut fx.app);
    assert_eq!(media::message(&fx.app, 0), fx.app.t("media.gone"));
    fx.write("gone.png", b"now it is there");
    fx.open("gone.png");
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0), "opening it again tries again");
    assert_eq!(fx.app.docs.len(), 1);
}

#[test]
fn an_open_waits_behind_a_job_on_the_same_file() {
    let mut fx = server(&[("a.png", b"one")]);
    log_decodes(&mut fx.app);
    let path = fx.dir.join("a.png");
    let at = vr_core::place::At::new(fx.place, path.clone());
    place_jobs::hold(&mut fx.app, vec![at]);
    let r = place_jobs::open_at(&mut fx.app, fx.place, path, false);
    assert_eq!(r, None);
    assert!(fx.app.docs.is_empty());
    quiet(&mut fx.app);
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0));
}

#[test]
fn one_path_on_two_places_gives_two_pictures() {
    let mut t = crate::explorer_tests::two_places("bob@devbox", "devbox");
    fs::write(t.local.join("p.png"), b"mine").unwrap();
    fs::write(t.server.join("p.png"), b"of the server").unwrap();
    log_decodes(&mut t.app);
    let path = t.local.join("p.png");
    t.app.open_path(&path).unwrap();
    show(&mut t.app);
    let r = place_jobs::open_at(&mut t.app, t.ssh, path, false);
    assert_eq!(r, Some(Ok(())));
    show(&mut t.app);
    assert_eq!(t.app.docs.len(), 2);
    assert!(media::info(&t.app, 0).starts_with(&made_from(b"mine")));
    assert!(media::info(&t.app, 1).starts_with(&made_from(b"of the server")));
}

#[test]
fn a_link_out_of_the_servers_folder_is_read_only_after_a_yes() {
    let mut fx = server(&[]);
    let log = log_decodes(&mut fx.app);
    fs::write(fx.disk.parent().unwrap().join("out.png"), b"outside").unwrap();
    symlink("../out.png", fx.disk.join("k.png")).unwrap();
    let asked = |app: &App| {
        matches!(
            app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::OpenOutside(..))
        )
    };
    // No, then opened again: asked again each time, and nothing is shown.
    for _ in 0..2 {
        fx.open("k.png");
        show(&mut fx.app);
        assert!(asked(&fx.app), "{}", media::message(&fx.app, 0));
        answer(&mut fx.app, 1);
        for _ in 0..3 {
            show(&mut fx.app);
        }
        assert!(fx.app.dialog.is_none(), "a repaint asks nothing");
        assert_eq!(media::message(&fx.app, 0), fx.app.t("media.outside"));
        assert_eq!(decodes(&log), 0);
    }
    fx.open("k.png");
    show(&mut fx.app);
    answer(&mut fx.app, 0);
    show(&mut fx.app);
    assert!(media::info(&fx.app, 0).starts_with(&made_from(b"outside")));
    assert_eq!(fx.app.docs.len(), 1);
    // The link was agreed to: closed and opened again, it asks no more.
    fx.app.close_doc(0);
    fx.open("k.png");
    show(&mut fx.app);
    assert!(fx.app.dialog.is_none() && has_picture(&fx.app, 0));
}

/// A window as a start with the session kept in `state` makes it; `before` sets fakes ahead of
/// the restore.
pub(crate) fn session_window(state: &Path, before: impl FnOnce(&mut App)) -> App {
    let started = crate::session::start(state);
    let mut app = App::with_workspace(
        started.workspace,
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    before(&mut app);
    crate::session::restore(&mut app, started.restore);
    app
}

#[test]
fn thirty_restored_pictures_decode_only_the_one_shown() {
    let names: Vec<String> = (0..30).map(|n| format!("p{n:02}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), n.as_bytes())).collect();
    let fx = local(&files);
    let state = fx.dir.parent().unwrap().join("state");
    let mut app = session_window(&state, |_| {});
    app.add_root(&fx.dir).unwrap();
    for n in &names {
        app.open_path(&fx.dir.join(n)).unwrap();
    }
    app.set_active(7);
    crate::session::save_on_quit(&mut app);
    crate::commands::terminal::shutdown(&mut app);
    drop(app);

    let mut app = session_window(&state, |_| {});
    let log = log_decodes(&mut app);
    assert_eq!(app.docs.len(), 30, "{}", notices(&app));
    assert!((0..30).all(|i| media::is(&app, i)));
    assert_eq!(app.docs[app.active].path, Some(fx.dir.join("p07.png")));
    assert_eq!(started(&app), 0, "nothing is read before a frame shows it");
    for _ in 0..5 {
        show(&mut app);
        app.tick(Instant::now());
    }
    assert_eq!((started(&app), decodes(&log)), (1, 1));
    app.set_active(8);
    show(&mut app);
    assert_eq!((started(&app), decodes(&log)), (2, 2));
    crate::commands::terminal::shutdown(&mut app);
}

// ---- loading (AC-8, AC-10, SEC-MP-1, 3) --------------------------------------------------------

#[test]
fn what_is_no_file_or_too_large_says_so_without_being_read() {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    for mut fx in both(&[]) {
        let log = log_decodes(&mut fx.app);
        for (name, kind) in [("pipe.png", FileType::Fifo), ("sock.png", FileType::Socket)] {
            mknodat(CWD, fx.disk.join(name), kind, Mode::from_raw_mode(0o600), 0).unwrap();
        }
        fs::create_dir(fx.disk.join("folder.png")).unwrap();
        // Sparse: they take no room, and reading the first one would.
        let image_max = if fx.place.is_local() {
            vr_media::MAX_IMAGE_FILE
        } else {
            16 << 20
        };
        for (name, len) in [
            ("huge.png", 10 << 30),
            ("over.png", image_max + 1),
            ("over.svg", vr_media::MAX_SVG_FILE + 1),
        ] {
            let f = fs::File::create(fx.disk.join(name)).unwrap();
            f.set_len(len).unwrap();
        }
        // Local tabs need their file on this disk; a server's decoy folder has none of them.
        let (none, large) = (fx.app.t("media.unsupported"), fx.app.t("media.too_large"));
        for (i, (name, want)) in [
            ("pipe.png", none),
            ("sock.png", none),
            ("folder.png", none),
            ("huge.png", large),
            ("over.png", large),
            ("over.svg", large),
        ]
        .into_iter()
        .enumerate()
        {
            fx.open(name);
            assert_eq!(fx.app.active, i);
            let buf = show(&mut fx.app);
            assert_eq!(media::message(&fx.app, i), want, "{name}, {}", fx.at());
            assert!(screen(&buf).contains(want), "{name}: {}", screen(&buf));
            let before = started(&fx.app);
            draw(&mut fx.app);
            assert_eq!(started(&fx.app), before, "{name}: a repaint tries again");
        }
        assert_eq!(decodes(&log), 0, "{}", fx.at());
        if fx.place.is_local() {
            assert_eq!(media::info(&fx.app, 3), "10 GB");
        }
    }
}

/// A 2 x 2 bitmap of 24 bits, red above blue.
fn bitmap() -> Vec<u8> {
    let mut b = b"BM".to_vec();
    for n in [70u32, 0, 54, 40, 2, 2] {
        b.extend(n.to_le_bytes());
    }
    b.extend([1, 0, 24, 0]);
    for n in [0u32, 16, 2835, 2835, 0, 0] {
        b.extend(n.to_le_bytes());
    }
    // Rows go from the bottom up, in blue, green, red, each padded to four bytes.
    b.extend([255, 0, 0, 255, 0, 0, 0, 0]);
    b.extend([0, 0, 255, 0, 0, 255, 0, 0]);
    b
}

#[test]
fn the_real_decoder_draws_a_bitmap_and_reports_damaged_files() {
    let bmp = bitmap();
    let files: [(&str, &[u8]); 4] = [
        ("ok.bmp", &bmp),
        ("cut.bmp", &bmp[..40]),
        ("damaged.png", b"\x89PNG\r\n\x1a\nnothing a decoder knows"),
        ("empty.png", b""),
    ];
    for mut fx in both(&files) {
        fx.open("ok.bmp");
        let buf = show(&mut fx.app);
        let info = media::info(&fx.app, 0);
        assert_eq!(info, "2 × 2 · BMP · 70 B · 100 %");
        let cells = blocks(&buf);
        for colour in [Color::Rgb(255, 0, 0), Color::Rgb(0, 0, 255)] {
            let n = halves(&buf, &cells, colour);
            assert_eq!(n, 2, "{colour:?}:\n{}", screen(&buf));
        }
        for (i, name) in ["cut.bmp", "damaged.png", "empty.png"].iter().enumerate() {
            fx.open(name);
            show(&mut fx.app);
            let said = media::message(&fx.app, i + 1);
            let plain = [fx.app.t("media.broken"), fx.app.t("media.unsupported")];
            assert!(plain.contains(&said.as_str()), "{name}: {said}");
        }
    }
}

#[test]
fn a_decoder_that_panics_leaves_the_other_tabs_working() {
    let names = ["p1.png", "p2.png", "p3.png", "ok.png"];
    let mut fx = local(&names.map(|n| (n, n.as_bytes())));
    decode_with(&mut fx.app, |ask| {
        assert!(ask.bytes == b"ok.png", "a decoder's own panic");
        Ok(by_len(ask.bytes))
    });
    // One more than the decodes that may run at once: a turn never given back would show.
    for (i, name) in names.iter().enumerate() {
        fx.open(name);
        show(&mut fx.app);
        let want = if i < 3 { fx.app.t("media.broken") } else { "" };
        assert_eq!(media::message(&fx.app, i), want, "{name}");
    }
    assert!(has_picture(&fx.app, 3));
}

#[test]
fn at_most_two_pictures_are_decoded_at_once() {
    let names = ["1.png", "2.png", "3.png"];
    let mut fx = local(&names.map(|n| (n, n.as_bytes())));
    let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (tell, began) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let (tell, wait) = (Mutex::new(tell), Mutex::new(wait));
    let seen = most.clone();
    decode_with(&mut fx.app, move |ask| {
        seen.fetch_max(busy.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        let _ = tell.lock().unwrap().send(());
        let _ = wait.lock().unwrap().recv();
        busy.fetch_sub(1, Ordering::SeqCst);
        Ok(by_len(ask.bytes))
    });
    for name in names {
        fx.open(name);
        draw(&mut fx.app);
    }
    assert_eq!(started(&fx.app), 3);
    for _ in 0..2 {
        began.recv_timeout(PATIENCE).expect("two decodes began");
    }
    let third = began.recv_timeout(Duration::from_millis(500));
    assert!(third.is_err(), "a third decode began");
    drop(go);
    for (i, name) in names.iter().enumerate() {
        // A tab that was waiting for its turn when it was hidden gave up: show it again.
        fx.open(name);
        show(&mut fx.app);
        assert!(has_picture(&fx.app, i), "{name}");
    }
    assert_eq!(most.load(Ordering::SeqCst), 2);
}

#[test]
fn typing_in_another_tab_goes_on_while_a_picture_loads() {
    let mut fx = local(&[("a.png", b"one"), ("b.txt", b"")]);
    let held = hold_decodes(&mut fx.app);
    fx.open("a.png");
    let buf = draw(&mut fx.app);
    assert!(screen(&buf).contains(fx.app.t("media.loading")));
    held.wait();
    fx.open("b.txt");
    draw(&mut fx.app);
    typ(&mut fx.app, "typed");
    assert_eq!(fx.app.docs[1].buffer.text().to_string(), "typed");
    assert!(working(&fx.app, 0));
    // A decode that runs when its tab is hidden may finish.
    drop(held.go);
    settle(&mut fx.app, 0);
    assert!(has_picture(&fx.app, 0));
}

#[test]
fn a_tab_closed_while_it_loads_cancels_its_worker_and_its_answer_changes_nothing() {
    let mut fx = local(&[("a.png", b"one"), ("b.txt", b"text\n")]);
    fx.open("b.txt");
    fx.open("a.png");
    let (tell, told) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let (tell, wait) = (Mutex::new(tell), Mutex::new(wait));
    decode_with(&mut fx.app, move |ask| {
        let tell = tell.lock().unwrap();
        let _ = tell.send(false);
        let _ = wait.lock().unwrap().recv();
        let _ = tell.send(ask.cancel.load(Ordering::SeqCst));
        Ok(by_len(ask.bytes))
    });
    draw(&mut fx.app);
    told.recv_timeout(PATIENCE).expect("the decode began");
    fx.app.close_doc(1);
    assert_eq!(kept_tabs(&fx.app), 0);
    drop(go);
    assert!(told.recv_timeout(PATIENCE).unwrap(), "not cancelled");
    draw(&mut fx.app);
    media::tick(&mut fx.app, Instant::now());
    assert_eq!(fx.app.docs.len(), 1);
    assert_eq!(fx.app.docs[0].buffer.text().to_string(), "text\n");
    assert_eq!((kept_tabs(&fx.app), started(&fx.app)), (0, 1));
}

#[test]
fn a_tab_opened_without_a_link_loads_after_the_reconnect() {
    let mut fx = server(&[("a.png", b"one")]);
    log_decodes(&mut fx.app);
    fx.drop_link();
    fx.open("a.png");
    for _ in 0..3 {
        let buf = draw(&mut fx.app);
        assert!(screen(&buf).contains(fx.app.t("media.not_connected")));
    }
    assert_eq!(started(&fx.app), 0, "nothing is asked of a dead link");
    fx.reconnect();
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0), "{}", media::message(&fx.app, 0));
}

#[test]
fn a_picture_stays_while_the_link_is_down_and_is_read_again_after_it() {
    let mut fx = server(&[("a.png", b"one")]);
    log_decodes(&mut fx.app);
    fx.open("a.png");
    show(&mut fx.app);
    fx.drop_link();
    run(&mut fx.app, "file.reload");
    show(&mut fx.app);
    assert!(media::info(&fx.app, 0).starts_with(&made_from(b"one")));
    fx.write("a.png", b"changed meanwhile");
    fx.reconnect();
    show(&mut fx.app);
    assert!(media::info(&fx.app, 0).starts_with(&made_from(b"changed meanwhile")));
}

#[test]
fn a_read_the_link_dropped_starts_again_after_the_reconnect() {
    let mut fx = server(&[("a.png", b"one")]);
    log_decodes(&mut fx.app);
    fx.open("a.png");
    fx.link.as_ref().unwrap().cut();
    draw(&mut fx.app);
    assert!(working(&fx.app, 0));
    fx.drop_link();
    settle(&mut fx.app, 0);
    assert_eq!(media::message(&fx.app, 0), fx.app.t("media.not_connected"));
    fx.reconnect();
    // The pause after a failed read is over.
    media::tick(&mut fx.app, Instant::now() + Duration::from_secs(10));
    show(&mut fx.app);
    assert!(has_picture(&fx.app, 0), "{}", media::message(&fx.app, 0));
}

// ---- keys, mouse, animation (AC-4, AC-5) -------------------------------------------------------

/// A window on `a.png`, a picture of 400 x 400 already drawn, and `b.txt`.
fn large_picture() -> Fx {
    let mut fx = local(&[("a.png", b"one"), ("b.txt", b"text\n")]);
    decode_with(&mut fx.app, |_| Ok(image((400, 400), (400, 400), 1)));
    fx.open("a.png");
    show(&mut fx.app);
    fx
}

/// Offset and size of the drawn picture.
fn place(app: &App) -> ((i32, i32), (u32, u32)) {
    let (_, offset, size) = media::placement(app, 0).unwrap();
    (offset, size)
}

fn zoom(app: &App) -> String {
    let info = media::info(app, 0);
    info.rsplit(" · ").next().unwrap().to_string()
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

fn middle(app: &App) -> (u16, u16) {
    let e = app.layout.editor;
    (e.x + e.width / 2, e.y + e.height / 2)
}

#[test]
fn the_zoom_keys_step_between_their_limits_and_zero_fits() {
    let mut fx = large_picture();
    let app = &mut fx.app;
    let fitted = place(app);
    let e = app.layout.editor;
    let (w, h) = (u32::from(e.width), 2 * (u32::from(e.height) - 1));
    assert_eq!(
        fitted.1,
        (w.min(h), w.min(h)),
        "as large as the area allows"
    );
    typ(app, "1");
    assert_eq!((zoom(app).as_str(), place(app).1), ("100 %", (400, 400)));
    typ(app, "+");
    assert_eq!(zoom(app), "125 %");
    app.handle_key(KeyEvent::new(KeyCode::Char('+'), KeyModifiers::SHIFT));
    assert_eq!(zoom(app), "150 %");
    typ(app, "---");
    assert_eq!(zoom(app), "75 %");
    typ(app, &"+".repeat(30));
    assert_eq!(zoom(app), "1600 %");
    typ(app, &"-".repeat(30));
    assert_eq!(zoom(app), "10 %");
    typ(app, "0");
    assert_eq!(place(app), fitted);
    show(app);
    assert_eq!(started(app), 1, "a zoom decodes nothing");
}

#[test]
fn the_arrows_move_the_view_by_cells() {
    for (px, step) in [((0, 0), (4, 4)), ((8, 16), (32, 32))] {
        let mut fx = large_picture();
        let app = &mut fx.app;
        app.cell_px = px;
        // Larger than the window's area too, which has many more pixels than cells.
        typ(app, "1+++++");
        show(app);
        let from = place(app).0;
        for (code, dx, dy) in [
            (KeyCode::Left, step.0, 0),
            (KeyCode::Right, 0, 0),
            (KeyCode::Up, 0, step.1),
            (KeyCode::Down, 0, 0),
        ] {
            key(app, code);
            assert_eq!(place(app).0, (from.0 + dx, from.1 + dy), "{code:?} {px:?}");
        }
    }
}

type Take = fn(&mut App);

/// The popups that take the keys and the mouse from the picture.
const POPUPS: [(&str, Take); 3] = [
    ("palette", |a| {
        run(a, "app.palette");
        assert!(a.palette.is_some());
    }),
    ("a dialog", |a| {
        a.run_command("file.open", CmdArgs::None);
        assert!(a.dialog.is_some());
    }),
    ("the explorer's menu", |a| {
        a.explorer.visible = true;
        show(a);
        let (x, y) = row_cell(a, "b.txt");
        mouse(a, MouseEventKind::Down(MouseButton::Right), x, y);
        assert!(a.explorer.menu.is_some());
    }),
];

#[test]
fn keys_that_belong_elsewhere_leave_the_picture_alone() {
    let other: [(&str, Take); 2] = [
        ("explorer", |a| {
            a.explorer.visible = true;
            a.focus = Focus::Explorer;
        }),
        ("the find box", |a| {
            run(a, "find.open");
            assert_ne!(a.focus, Focus::Editor);
        }),
    ];
    for (who, take) in POPUPS.into_iter().chain(other) {
        let mut fx = large_picture();
        let app = &mut fx.app;
        typ(app, "1");
        take(app);
        let before = place(app);
        typ(app, "1+-0+");
        for code in [KeyCode::Left, KeyCode::Up, KeyCode::Right, KeyCode::Right] {
            key(app, code);
        }
        assert_eq!(place(app), before, "{who}");
    }
}

#[test]
fn the_mouse_under_a_popup_leaves_the_picture_alone() {
    for (who, take) in POPUPS {
        let mut fx = large_picture();
        let app = &mut fx.app;
        typ(app, "1");
        take(app);
        show(app);
        let before = place(app);
        // Under the popup and in a corner of the picture beside it.
        let e = app.layout.editor;
        for (x, y) in [middle(app), (e.right() - 8, e.bottom() - 4)] {
            mouse(app, MouseEventKind::ScrollUp, x, y);
            assert_eq!(place(app), before, "{who}: wheel at {x},{y}");
        }
        let (x, y) = middle(app);
        mouse(app, MouseEventKind::Down(MouseButton::Left), x, y);
        mouse(app, MouseEventKind::Drag(MouseButton::Left), x + 3, y + 1);
        assert_eq!(place(app), before, "{who}: drag");
    }
}

#[test]
fn the_wheel_zooms_only_over_the_picture() {
    let mut fx = large_picture();
    let app = &mut fx.app;
    app.explorer.visible = true;
    typ(app, "1");
    show(app);
    let (x, y) = middle(app);
    mouse(app, MouseEventKind::ScrollUp, x, y);
    assert_eq!(zoom(app), "125 %");
    mouse(app, MouseEventKind::ScrollDown, x, y);
    assert_eq!(zoom(app), "100 %");
    let tree = app.explorer.area;
    mouse(app, MouseEventKind::ScrollUp, tree.x + 1, tree.y + 1);
    assert_eq!(zoom(app), "100 %", "over the explorer");
}

#[test]
fn a_drag_pans_until_the_button_or_the_focus_is_gone() {
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let mut fx = large_picture();
    let app = &mut fx.app;
    typ(app, "1");
    let (x, y) = middle(app);
    let (from, _) = place(app);
    mouse(app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(app, drag, x + 3, y + 1);
    assert_eq!(place(app).0, (from.0 + 3, from.1 + 2));
    mouse(app, MouseEventKind::Up(MouseButton::Left), x + 3, y + 1);
    mouse(app, drag, x, y);
    assert_eq!(place(app).0, (from.0 + 3, from.1 + 2), "after the release");
    mouse(app, MouseEventKind::Down(MouseButton::Left), x, y);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    crate::event_loop::step(
        &mut t,
        &mut crate::frontend::tests::FakeFrontend::default(),
        &mut crate::event_loop::StepState::default(),
        app,
        [Event::FocusLost],
        Instant::now(),
    )
    .unwrap();
    mouse(app, drag, x + 5, y + 5);
    assert_eq!(
        place(app).0,
        (from.0 + 3, from.1 + 2),
        "after another window"
    );
    assert!(!app.docs[0].is_modified());
}

/// A window on an animation of three frames, each shown for `delay`, already drawn, and `b.txt`.
fn animation(delay: Duration) -> Fx {
    let mut fx = local(&[("a.gif", b"one"), ("b.txt", b"text\n")]);
    decode_with(&mut fx.app, move |_| {
        let mut i = image((4, 4), (4, 4), 3);
        for f in &mut i.frames {
            f.delay = delay;
        }
        Ok(i)
    });
    fx.open("a.gif");
    show(&mut fx.app);
    fx
}

#[test]
fn an_animation_loops_and_wakes_the_loop_for_its_next_frame() {
    let ms = Duration::from_millis;
    for (delay, kept) in [(ms(50), ms(50)), (Duration::ZERO, ms(20))] {
        let mut fx = animation(delay);
        let app = &mut fx.app;
        // Later than any time the drawing used; from here on time is the test's own.
        let mut now = Instant::now() + Duration::from_secs(60);
        media::tick(app, now);
        let first = frame(app, 0);
        for n in 1..=6 {
            assert_eq!(media::next_wake(app, now), Some(kept), "{delay:?}");
            app.dirty = false;
            media::tick(app, now + kept - ms(1));
            assert_eq!(frame(app, 0), (first + n - 1) % 3);
            assert!(!app.dirty, "nothing to draw before the time");
            now += kept;
            media::tick(app, now);
            assert_eq!(frame(app, 0), (first + n) % 3);
            assert!(app.dirty);
        }
        assert_eq!(started(app), 1, "frames are decoded once");
    }
}

#[test]
fn a_hidden_animation_neither_moves_nor_wakes_the_loop() {
    let mut fx = animation(Duration::from_millis(50));
    let later = Instant::now() + Duration::from_secs(60);
    media::tick(&mut fx.app, later);
    assert!(media::next_wake(&fx.app, later).is_some());
    fx.open("b.txt");
    draw(&mut fx.app);
    let at = frame(&fx.app, 0);
    fx.app.dirty = false;
    media::tick(&mut fx.app, later + Duration::from_secs(60));
    assert_eq!(media::next_wake(&fx.app, later), None);
    assert_eq!(frame(&fx.app, 0), at);
    assert!(!fx.app.dirty);
}

/// What the window system says about the window, through the window's own handler.
#[cfg(feature = "window")]
fn occluded(app: &mut App, occluded: bool) {
    use vr_window::app::WindowHandler;
    crate::window_frontend::WindowApp::new(app).occluded(occluded);
}

#[cfg(feature = "window")]
#[test]
fn a_window_nobody_sees_moves_no_animation_until_it_is_seen_again() {
    let delay = Duration::from_millis(50);
    let mut fx = animation(delay);
    let app = &mut fx.app;
    let mut now = Instant::now() + Duration::from_secs(60);
    media::tick(app, now);
    assert_eq!(
        media::next_wake(app, now),
        Some(delay),
        "visible until the system says otherwise"
    );
    let at = frame(app, 0);
    occluded(app, true);
    app.dirty = false;
    for _ in 0..3 {
        now += Duration::from_secs(1);
        media::tick(app, now);
        assert_eq!(media::next_wake(app, now), None);
        assert_eq!(frame(app, 0), at);
        assert!(!app.dirty);
    }
    occluded(app, false);
    media::tick(app, now);
    assert_eq!(frame(app, 0), (at + 1) % 3);
    assert!(app.dirty, "drawn at once");
    assert_eq!(media::next_wake(app, now), Some(delay));
    media::tick(app, now + delay);
    assert_eq!(frame(app, 0), (at + 2) % 3);
}

#[test]
fn a_window_nobody_sees_keeps_its_other_timers() {
    let mut fx = animation(Duration::from_millis(20));
    let app = &mut fx.app;
    app.media.window_unseen = true;
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let out = crate::event_loop::step(
        &mut t,
        &mut crate::frontend::tests::FakeFrontend::default(),
        &mut crate::event_loop::StepState::default(),
        app,
        [],
        Instant::now() + Duration::from_secs(60),
    )
    .unwrap();
    assert_eq!(out.next_wake, crate::event_loop::poll_interval(app));
}

#[test]
fn a_still_picture_never_wakes_the_loop() {
    let mut fx = large_picture();
    let now = Instant::now();
    media::tick(&mut fx.app, now);
    assert_eq!(media::next_wake(&fx.app, now), None);
}

#[test]
fn a_hidden_tab_reads_its_changed_file_only_when_it_is_shown() {
    for mut fx in both(&[("a.png", b"one"), ("b.png", b"another")]) {
        let log = log_decodes(&mut fx.app);
        fx.open("a.png");
        show(&mut fx.app);
        fx.open("b.png");
        show(&mut fx.app);
        fx.write("a.png", b"changed");
        fx.event("a.png");
        for _ in 0..3 {
            show(&mut fx.app);
            fx.app.tick(Instant::now());
        }
        assert_eq!((started(&fx.app), decodes(&log)), (2, 2), "{}", fx.at());
        fx.app.set_active(0);
        show(&mut fx.app);
        assert_eq!((started(&fx.app), decodes(&log)), (3, 3), "{}", fx.at());
        assert!(media::info(&fx.app, 0).starts_with(&made_from(b"changed")));
    }
}

// ---- what a frame shows (AC-2, AC-3, SEC-MP-15) ------------------------------------------------

/// The cells drawn with half blocks.
fn blocks(buf: &Buffer) -> Vec<(u16, u16)> {
    let a = buf.area;
    (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .filter(|&at| matches!(buf[at].symbol(), "▀" | "▄"))
        .collect()
}

/// How many halves of `cells` have the colour: its pixels on the screen.
fn halves(buf: &Buffer, cells: &[(u16, u16)], colour: Color) -> usize {
    let lit = |c: Color| usize::from(c == colour);
    cells
        .iter()
        .map(|&at| lit(buf[at].fg) + lit(buf[at].bg))
        .sum()
}

#[test]
fn a_terminal_gets_half_blocks_in_the_themes_colour_depth() {
    let mut fx = local(&[("a.png", b"12345")]);
    decode_with(&mut fx.app, |_| Ok(image((4, 4), (4, 4), 1)));
    fx.open("a.png");
    let buf = show(&mut fx.app);
    let cells = blocks(&buf);
    let white = halves(&buf, &cells, Color::Rgb(255, 255, 255));
    assert_eq!(white, 16, "4 x 4 pixels, not enlarged:\n{}", screen(&buf));
    let e = fx.app.layout.editor;
    assert!(cells.iter().all(|&at| e.contains(at.into())));
    let left = cells.iter().map(|c| c.0).min().unwrap() - e.x;
    assert_eq!(left, (e.width - 4) / 2, "in the middle");
    // The info line is the last row of the area, under the picture.
    let info = row(&buf, e.bottom() - 1);
    assert!(info.contains("4 × 4 · TEST · 5 B · 100 %"), "{info}");
    let basic = Theme::with_depth(ColorDepth::Indexed256);
    let buf = draw_in(&mut fx.app, &basic, 100, 30);
    let cells = blocks(&buf);
    assert!(!cells.is_empty());
    for at in cells {
        assert!(!matches!(buf[at].fg, Color::Rgb(..)), "{:?}", buf[at]);
        assert!(!matches!(buf[at].bg, Color::Rgb(..)), "{:?}", buf[at]);
    }
}

#[test]
fn transparent_pixels_show_only_theme_colours() {
    let mut fx = local(&[("a.png", b"one")]);
    decode_with(&mut fx.app, |_| {
        let mut i = image((8, 8), (8, 8), 1);
        i.frames[0].rgba = vec![0; 8 * 8 * 4].into();
        Ok(i)
    });
    fx.open("a.png");
    let buf = show(&mut fx.app);
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let quiet = [theme.text.bg.unwrap(), theme.panel_bg];
    let cells = blocks(&buf);
    assert!(!cells.is_empty());
    for at in cells {
        assert!(quiet.contains(&buf[at].fg) && quiet.contains(&buf[at].bg));
    }
}

#[test]
fn the_window_gets_the_pixels_over_blank_cells_only_while_the_tab_is_shown() {
    let mut fx = local(&[("a.png", b"one"), ("b.txt", b"text\n")]);
    decode_with(&mut fx.app, |_| Ok(image((4, 4), (4, 4), 1)));
    fx.app.cell_px = (8, 16);
    fx.open("a.png");
    let buf = show(&mut fx.app);
    let e = fx.app.layout.editor;
    let placed = fx.app.media.placed.clone().expect("a picture to draw");
    assert_eq!((placed.area.x, placed.area.y), (e.x, e.y));
    assert_eq!(
        (placed.area.width, placed.area.height),
        (e.width, e.height - 1),
        "the info line stays free"
    );
    let (w, h) = (i32::from(e.width) * 8, (i32::from(e.height) - 1) * 16);
    assert_eq!(placed.size, (4, 4));
    assert_eq!(placed.offset, ((w - 4) / 2, (h - 4) / 2));
    for y in placed.area.top()..placed.area.bottom() {
        for x in placed.area.left()..placed.area.right() {
            assert_eq!(buf[(x, y)].symbol(), " ");
        }
    }
    fx.open("b.txt");
    draw(&mut fx.app);
    assert!(fx.app.media.placed.is_none(), "over another tab");
}

#[test]
fn every_failure_is_one_plain_line_in_the_tab() {
    type Fail = fn() -> MediaError;
    type Text = fn(&App) -> &'static str;
    let cases: [(Fail, Text); 5] = [
        (|| MediaError::Broken, |a| a.t("media.broken")),
        (|| MediaError::Unsupported, |a| a.t("media.unsupported")),
        (|| MediaError::TooLarge, |a| a.t("media.too_large")),
        (|| MediaError::TimedOut, |a| a.t("media.timed_out")),
        (
            || MediaError::Io(std::io::Error::other("bad\u{1b}[2J\u{202e}disk")),
            |_| "",
        ),
    ];
    for (fail, want) in cases {
        let mut fx = local(&[("a.png", b"12345")]);
        decode_with(&mut fx.app, move |_| Err(fail()));
        fx.open("a.png");
        let buf = show(&mut fx.app);
        let text = media::message(&fx.app, 0);
        let want = want(&fx.app);
        if !want.is_empty() {
            assert_eq!(text, want);
        }
        assert!(!text.is_empty() && !unsafe_text(&text), "{text:?}");
        assert!(screen(&buf).contains(&text), "{text}:\n{}", screen(&buf));
        assert_eq!(media::info(&fx.app, 0), "5 B");
        assert!(fx.app.notices.is_empty(), "{}", notices(&fx.app));
    }
}

#[test]
fn a_cut_animation_says_that_only_its_first_frame_is_shown() {
    let mut fx = local(&[("a.gif", b"one")]);
    decode_with(&mut fx.app, |_| {
        let mut i = image((4, 4), (4, 4), 1);
        i.truncated = true;
        Ok(i)
    });
    fx.open("a.gif");
    let buf = show(&mut fx.app);
    assert!(screen(&buf).contains(fx.app.t("media.first_frame")));
}

/// Draws a frame and checks that neither it nor a notice holds a control or direction character.
fn safe_screen(fx: &mut Fx, what: &str) -> String {
    let shown = screen(&show(&mut fx.app));
    assert!(!unsafe_text(&shown), "{what}, {}: {shown:?}", fx.at());
    let said = notices(&fx.app);
    assert!(!unsafe_text(&said), "{what}, {}: {said:?}", fx.at());
    shown
}

#[test]
fn control_and_direction_characters_of_a_name_never_reach_the_screen() {
    for mut fx in both(&[(NASTY, b"one")]) {
        log_decodes(&mut fx.app);
        fx.open(NASTY);
        // A frame drops what it cannot draw: only the visible form proves the cleaning.
        let shown = safe_screen(&mut fx, "open");
        assert!(shown.contains("a^[[2J<U+202E>b^G.png"), "{shown}");
        // The status bar shows the name too, so the tab's own cells are asked.
        let buf = draw(&mut fx.app);
        let tabs = tab_bar(&fx.app, &buf);
        assert!(tabs.contains("a^[[2J<U+202E>b^G.png"), "{tabs}");
        press(&mut fx.app, "ctrl+s");
        assert!(refused(&fx.app));
        safe_screen(&mut fx, "refused save");
        fs::remove_file(fx.disk.join(NASTY)).unwrap();
        fx.event(NASTY);
        safe_screen(&mut fx, "deleted");
    }
}

#[test]
fn a_link_targets_control_characters_never_reach_the_question() {
    let mut fx = server(&[]);
    log_decodes(&mut fx.app);
    let target = "o\u{1b}[2J\u{202e}ut.png";
    fs::write(fx.disk.parent().unwrap().join(target), b"outside").unwrap();
    symlink(Path::new("..").join(target), fx.disk.join("k.png")).unwrap();
    fx.open("k.png");
    show(&mut fx.app);
    let asked = fx.app.dialog.as_ref().map(|d| &d.widget);
    let Some(DialogWidget::Confirm(asked)) = asked else {
        panic!("no question: {}", media::message(&fx.app, 0));
    };
    // The frame drops what it cannot draw, so the text given to it is what tells.
    let text = &asked.message;
    assert!(text.contains("o^[[2J<U+202E>ut.png"), "{text:?}");
    assert!(!unsafe_text(text), "{text:?}");
    safe_screen(&mut fx, "the question");
}

/// The strip is measured and drawn from the same cleaned name: a click lands where the eye
/// sees the label or the close button.
#[test]
fn tabs_are_hit_where_they_are_drawn_whatever_the_name_holds() {
    let mut fx = local(&[(NASTY, b"one"), ("b.png", b"two")]);
    log_decodes(&mut fx.app);
    fx.open(NASTY);
    fx.open("b.png");
    let buf = show(&mut fx.app);
    let app = &mut fx.app;
    let (tabs, width) = (app.layout.tabs, app.layout.tabs_strip().width);
    let part = |app: &App, x: u16| hit_part(app, x, width);
    let close = |app: &App, i: usize| {
        (0..width)
            .find(|&x| part(app, x) == Some(Part::Close(i)))
            .expect("a close button on the screen")
    };
    for i in [0, 1] {
        let x = close(app, i);
        assert_eq!(buf[(tabs.x + x, tabs.y)].symbol(), "x", "tab {i}");
    }
    let first = (0..width)
        .find(|&x| part(app, x) == Some(Part::Label(1)))
        .unwrap();
    // A label is a space, then the name.
    let name: String = (1..=5)
        .map(|n| buf[(tabs.x + first + n, tabs.y)].symbol())
        .collect();
    assert_eq!(name, "b.png");
    click(app, (tabs.x + 2, tabs.y));
    assert_eq!(app.active, 0, "a click on the first name");
    show(app);
    let x = close(app, 0);
    click(app, (tabs.x + x, tabs.y));
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.docs[0].path, Some(fx.dir.join("b.png")));
}

#[test]
fn a_tiny_window_draws_without_a_panic() {
    let mut fx = large_picture();
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    for px in [(0, 0), (8, 16)] {
        fx.app.cell_px = px;
        for (w, h) in [(1, 1), (2, 2), (3, 3), (5, 4), (12, 5), (100, 30)] {
            draw_in(&mut fx.app, &theme, w, h);
            typ(&mut fx.app, "+");
        }
        typ(&mut fx.app, "0");
    }
    assert!(has_picture(&fx.app, 0));
}
