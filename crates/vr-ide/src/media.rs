//! Media tabs: a picture or a video of the workspace shown instead of its bytes.
//!
//! A media tab is an ordinary tab ([`crate::app::View::media`]) over an empty read-only
//! `Backing::External` document that only carries the path, so no save, reload, replace or
//! recovery route can reach the file's bytes through it. What it shows is a [`Tab`], kept by the
//! document's id.
//!
//! Drawing drives the work: [`ensure`] runs for the tab a frame shows and starts its one worker
//! when something is missing, so a hidden tab never reads or decodes. Workers read through the
//! tab's place, decode at most [`MAX_DECODES`] at a time and answer over a channel that [`tick`]
//! drains.
//!
//! A video is never played here: its tab shows the first frame and a link that [`play`] opens in
//! the desktop's own player. A server's video is copied to this machine for both.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use vr_core::place::{At, LocalPath, PlaceId};
use vr_core::{DiskState, DocError, Document};
use vr_fs::{PlaceFs, Seen};
use vr_media::{Cover, Image, Kind, MediaError};
use vr_remote::fs::{FsFailure, doc_failure};

use crate::app::{App, Focus};
use crate::commands::CmdArgs;
use crate::commands::file::OPEN_AS_TEXT;
use crate::folder_picker::DOUBLE_CLICK;
use crate::links::Opener;
use crate::media_copy::{CopyError, Store};
use crate::media_player::{self, LaunchError, Limiter};
use crate::ui::safe_text::sanitize;

/// Decodes running at once, over all tabs.
const MAX_DECODES: usize = 2;
/// Decoded pixels kept over all tabs.
const MAX_PIXELS: usize = 512 << 20;
/// Longest side an SVG is rendered at; a larger zoom enlarges that picture.
const MAX_SVG_SIDE: u32 = 4096;
/// Shortest time a frame of an animation stays.
const MIN_DELAY: Duration = Duration::from_millis(20);
/// How long a tab waits after a read that found no connection.
const RETRY: Duration = Duration::from_secs(2);
/// The box a cover is made for. Fixed, so a resized window needs no new one.
const COVER_BOX: (u32, u32) = (4096, 4096);
/// An opener that fails later than this after its start had a player that ran.
const PLAYER_STARTS: Duration = Duration::from_secs(5);
/// How long leaving vr-ide waits for the programs of cancelled workers to be gone.
const END_WAIT: Duration = Duration::from_millis(500);
/// What `+`, `-` and the wheel step through, in percent.
const ZOOMS: [u32; 16] = [
    10, 25, 33, 50, 67, 75, 100, 125, 150, 200, 300, 400, 600, 800, 1200, 1600,
];

/// One decode: what [`Media::decode`] gets.
pub(crate) struct Ask<'a> {
    pub kind: Kind,
    pub bytes: &'a [u8],
    /// The box an SVG is rendered into.
    pub max: (u32, u32),
    pub cancel: &'a AtomicBool,
}

type Decode = dyn Fn(&Ask<'_>) -> Result<Image, MediaError> + Send + Sync;

fn decode(ask: &Ask<'_>) -> Result<Image, MediaError> {
    match ask.kind {
        Kind::Image => vr_media::decode_image(ask.bytes),
        // This binary again, as the drawing's child process (`svg_child_if_asked` in main).
        Kind::Svg => {
            vr_media::render_svg(ask.bytes, ask.max, Path::new("/proc/self/exe"), ask.cancel)
        }
        Kind::Video => Err(MediaError::Unsupported),
    }
}

type MakeCover = dyn Fn(&Path, &AtomicBool) -> Result<Cover, MediaError> + Send + Sync;
type StartPlayer = dyn Fn(&LocalPath) -> Result<Opener, LaunchError> + Send + Sync;

/// What the workers of videos share.
#[derive(Clone)]
struct Videos {
    cover: Arc<MakeCover>,
    /// The copies of server videos. Without a folder until [`start`]: no test finds the real one.
    store: Arc<Store>,
    /// Upgraded by a worker while it may have a program running: [`Media::children`].
    children: Weak<()>,
    /// Turns of their own: covers of slow videos keep no picture waiting.
    covers: Arc<Gate>,
}

/// The media tabs of the window and their workers.
pub struct Media {
    /// By document id: tab indices move, ids do not.
    tabs: BTreeMap<u64, Tab>,
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    gate: Arc<Gate>,
    decode: Arc<Decode>,
    videos: Videos,
    /// Its strong count is one more than the workers that may have a program running.
    children: Arc<()>,
    /// [`END_WAIT`], unless a test sets another.
    end_wait: Duration,
    player: Arc<StartPlayer>,
    limiter: Limiter,
    launched: (Sender<Launched>, Receiver<Launched>),
    /// The cover and the link of the last frame: a click there opens the player.
    pub(crate) play_at: Vec<Rect>,
    /// The "Open as Text" label of an SVG's info line in the last frame.
    pub(crate) text_at: Rect,
    budget: usize,
    /// Counts drawn frames of media tabs: the order hidden tabs give their pixels back in.
    clock: u64,
    next_job: u64,
    /// The last cell of a pan by mouse.
    pub(crate) drag: Option<(u16, u16)>,
    /// The last left press on something in front of the tabs (a dialog, a menu, the palette) or
    /// in the terminal panel, which a press can hide.
    pub(crate) overlay_press: Option<Instant>,
    /// The picture of the last frame, for the window to draw over its cells.
    pub(crate) placed: Option<Placed>,
    /// The system said that nothing of the window is on the screen; `false` when it never says.
    pub(crate) window_unseen: bool,
}

impl Default for Media {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let children = Arc::new(());
        Media {
            tabs: BTreeMap::new(),
            tx,
            rx,
            gate: Arc::default(),
            decode: Arc::new(decode),
            videos: Videos {
                cover: Arc::new(|path, cancel| vr_media::video_cover(path, COVER_BOX, cancel)),
                store: Arc::new(Store::at(Vec::new())),
                children: Arc::downgrade(&children),
                covers: Arc::default(),
            },
            children,
            end_wait: END_WAIT,
            player: Arc::new(media_player::launch),
            limiter: Limiter::default(),
            launched: mpsc::channel(),
            play_at: Vec::new(),
            text_at: Rect::default(),
            budget: MAX_PIXELS,
            clock: 0,
            next_job: 0,
            drag: None,
            overlay_press: None,
            placed: None,
            window_unseen: false,
        }
    }
}

/// Lets [`MAX_DECODES`] workers decode at once. A read holds no turn, since one from a hung
/// folder never ends.
#[derive(Default)]
struct Gate {
    busy: Mutex<usize>,
    free: Condvar,
}

struct Turn<'a>(&'a Gate);

impl Gate {
    /// Waits for a turn; `None` once nobody wants what it is for.
    fn enter(&self, signals: &Signals) -> Option<Turn<'_>> {
        let mut busy = self.busy.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if signals.cancel.load(Ordering::SeqCst) || signals.hidden.load(Ordering::SeqCst) {
                return None;
            }
            if *busy < MAX_DECODES {
                *busy += 1;
                return Some(Turn(self));
            }
            // The signals wake nobody, so the wait looks at them now and then.
            let wait = self.free.wait_timeout(busy, Duration::from_millis(20));
            busy = wait.unwrap_or_else(|p| p.into_inner()).0;
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.free.notify_one();
    }
}

/// One decoded picture, straight-alpha RGBA.
#[derive(Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    delay: Duration,
}

type Checker = ((u8, u8, u8), (u8, u8, u8));
type Placement = (Pixels, (i32, i32), (u32, u32));

/// Where the last frame put its picture: `offset` and `size` in device pixels of the window.
#[derive(Clone)]
pub struct Placed {
    pub pixels: Pixels,
    pub area: Rect,
    pub offset: (i32, i32),
    pub size: (u32, u32),
    /// The two colours behind transparent pixels.
    pub checker: Option<Checker>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Zoom {
    Fit,
    /// 1.0 = one picture pixel per device pixel.
    At(f64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    Broken,
    Unsupported,
    TooLarge,
    TimedOut,
    Gone,
    NotConnected,
    /// No permission to read the file.
    Denied(PathBuf),
    /// A link that leads out of a server's folders; the user is asked before it is read.
    Outside,
    Other(String),
}

/// The picture a tab holds.
struct Shown {
    format: &'static str,
    /// The picture's own size, whatever it is drawn at.
    own: (u32, u32),
    /// The file says `own` (an SVG may not: `own` is then its first drawing's size, not shown).
    sized: bool,
    frames: Vec<Pixels>,
    truncated: bool,
}

impl Shown {
    fn new(image: Image) -> Option<Shown> {
        let frames: Vec<Pixels> = image
            .frames
            .into_iter()
            .map(|f| Pixels {
                width: f.width,
                height: f.height,
                rgba: f.rgba,
                delay: f.delay.max(MIN_DELAY),
            })
            .collect();
        if frames.iter().any(|f| f.width == 0 || f.height == 0) {
            return None;
        }
        let first = frames.first()?;
        let sized = image.width > 0 && image.height > 0;
        let own = if sized {
            (image.width, image.height)
        } else {
            (first.width, first.height)
        };
        Some(Shown {
            format: image.format,
            own,
            sized,
            frames,
            truncated: image.truncated,
        })
    }

    fn bytes(&self) -> usize {
        self.frames.iter().map(|f| f.rgba.len()).sum()
    }
}

enum Body {
    /// Nothing yet, or its pixels were given back while it was hidden.
    Empty,
    /// A picture, or a video's cover.
    Picture(Shown),
    /// A video there is no cover of, and its size when known.
    NoCover(Option<(u32, u32)>),
    Failed(Failure),
}

struct Job {
    id: u64,
    /// `None` for a job that reads the file; the box of a job that only renders an SVG again.
    render: Option<(u32, u32)>,
    /// [`Tab::rendered`] before it, still true when the file turns out to be the same.
    before: (u32, u32),
    /// What it reads changed meanwhile: its answer is dropped and the file read again.
    stale: bool,
    /// The file was deleted meanwhile: a picture of it is never shown, even if it is back.
    gone: bool,
    signals: Arc<Signals>,
}

/// What the event loop tells a worker.
#[derive(Default)]
struct Signals {
    /// Nobody waits for the answer.
    cancel: AtomicBool,
    /// Its tab is not shown: it starts no decode and no cover, but one that runs may finish.
    hidden: AtomicBool,
}

/// A closed tab's worker has nobody to answer.
impl Drop for Job {
    fn drop(&mut self) {
        self.signals.cancel.store(true, Ordering::SeqCst);
    }
}

/// A click whose player has not started yet. A tab closed meanwhile starts none.
struct Launch {
    cancel: Arc<AtomicBool>,
}

impl Drop for Launch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(crate) struct Tab {
    pub(crate) kind: Kind,
    /// The file must be read, as soon as the tab is drawn.
    load: bool,
    /// `load` waits until then. Never set by the state of the link: a read can fail before the
    /// place reports the drop, or after it is back.
    retry_at: Option<Instant>,
    /// The last read of a picture was overtaken by a change of the file.
    overtaken: bool,
    job: Option<Job>,
    launch: Option<Launch>,
    /// A video's length, when known.
    length: Option<Duration>,
    body: Body,
    /// The version of the file `body` was read from.
    seen: Option<Seen>,
    /// The file's size, once known.
    size: Option<u64>,
    /// An SVG's text, to render it at another size without reading it again.
    source: Option<Arc<[u8]>>,
    /// The box the last read or render asked for.
    rendered: (u32, u32),
    zoom: Zoom,
    pan: (i32, i32),
    /// The picture's area of the last frame, in device pixels.
    area: (u32, u32),
    frame: usize,
    next_frame: Option<Instant>,
    shown_at: u64,
    allow_outside: bool,
    /// When the file was last opened, also while this tab already had it.
    opened: Instant,
}

impl Tab {
    fn new(kind: Kind, size: Option<u64>, allow_outside: bool, opened: Instant) -> Tab {
        Tab {
            kind,
            load: true,
            retry_at: None,
            overtaken: false,
            job: None,
            launch: None,
            length: None,
            body: Body::Empty,
            seen: None,
            size,
            source: None,
            rendered: (0, 0),
            zoom: Zoom::Fit,
            pan: (0, 0),
            area: (0, 0),
            frame: 0,
            next_frame: None,
            shown_at: 0,
            allow_outside,
            opened,
        }
    }

    /// Whether a press at `now` can be the second one of the double click that opened the file:
    /// it was meant for the list or the link that was there before.
    fn just_opened(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.opened) <= DOUBLE_CLICK
    }

    fn picture(&self) -> Option<&Shown> {
        match &self.body {
            Body::Picture(s) => Some(s),
            _ => None,
        }
    }

    /// Whether the file was read and can be shown, with a picture or without.
    fn loaded(&self) -> bool {
        matches!(self.body, Body::Picture(_) | Body::NoCover(_))
    }

    /// Whether the desktop's player may be asked to open it.
    pub(crate) fn playable(&self) -> bool {
        self.kind == Kind::Video && !matches!(self.body, Body::Failed(_))
    }

    /// Whether a click is on its way to the player.
    pub(crate) fn opening(&self) -> bool {
        self.launch.is_some()
    }

    /// Reads the file again at the next frame that shows the tab. A second read in a row is not
    /// stopped, or a file that keeps changing would never be shown.
    fn read_again(&mut self) {
        self.load = true;
        self.retry_at = None;
        if let Some(job) = &mut self.job {
            job.stale = true;
            if self.overtaken && !job.gone {
                return;
            }
            job.signals.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The box this tab's SVG is to be rendered into now. A read of one without a size of its
    /// own takes the area again: its first drawing is what the zoom counts from.
    fn svg_box(&self) -> (u32, u32) {
        let (w, h) = match self.picture() {
            Some(s) if s.sized || !self.load => geometry(s.own, self.area, self.zoom, self.pan).1,
            _ => self.area,
        };
        let side = f64::from(MAX_SVG_SIDE);
        let k = (side / f64::from(w.max(1)))
            .min(side / f64::from(h.max(1)))
            .min(1.0);
        let cut = |n: u32| ((f64::from(n) * k).round() as u32).clamp(1, MAX_SVG_SIDE);
        (cut(w), cut(h))
    }

    /// Whether there is nothing to draw, or it is drawn as large as in the box `max` already.
    fn drawn_at(&self, max: (u32, u32)) -> bool {
        self.picture()
            .and_then(|s| s.frames.first())
            .is_none_or(|f| f.width.abs_diff(max.0) <= 1 && f.height.abs_diff(max.1) <= 1)
    }

    /// Changes the zoom and keeps the middle of the area on the same spot of the picture.
    fn set_zoom(&mut self, zoom: Zoom) {
        let Some(own) = self.picture().map(|s| s.own) else {
            return;
        };
        let k = scale(own, self.area, zoom) / scale(own, self.area, self.zoom);
        self.zoom = zoom;
        let moved = |p: i32| (f64::from(p) * k).round() as i32;
        self.pan = clamp_pan(
            geometry(own, self.area, zoom, (0, 0)).1,
            self.area,
            (moved(self.pan.0), moved(self.pan.1)),
        );
    }

    fn step_zoom(&mut self, up: bool) {
        let Some(own) = self.picture().map(|s| s.own) else {
            return;
        };
        let now = scale(own, self.area, self.zoom) * 100.0;
        let next = if up {
            ZOOMS.iter().find(|&&z| f64::from(z) > now + 0.01)
        } else {
            ZOOMS.iter().rev().find(|&&z| f64::from(z) < now - 0.01)
        };
        if let Some(&z) = next {
            self.set_zoom(Zoom::At(f64::from(z) / 100.0));
        }
    }

    fn pan_by(&mut self, dx: i32, dy: i32) {
        let Some(own) = self.picture().map(|s| s.own) else {
            return;
        };
        let size = geometry(own, self.area, self.zoom, (0, 0)).1;
        let to = (self.pan.0.saturating_add(dx), self.pan.1.saturating_add(dy));
        self.pan = clamp_pan(size, self.area, to);
    }
}

/// Drawn size over own size.
fn scale(own: (u32, u32), area: (u32, u32), zoom: Zoom) -> f64 {
    match zoom {
        Zoom::At(z) => z,
        // Never enlarged; at least one pixel stays in a tiny area.
        Zoom::Fit => (f64::from(area.0.max(1)) / f64::from(own.0.max(1)))
            .min(f64::from(area.1.max(1)) / f64::from(own.1.max(1)))
            .min(1.0),
    }
}

/// How far the picture may move from the middle of the area: until its edge is there.
fn clamp_pan(size: (u32, u32), area: (u32, u32), pan: (i32, i32)) -> (i32, i32) {
    let one = |s: u32, a: u32, p: i32| {
        let most = (s.saturating_sub(a).div_ceil(2)).min(i32::MAX as u32) as i32;
        p.clamp(-most, most)
    };
    (one(size.0, area.0, pan.0), one(size.1, area.1, pan.1))
}

/// The drawn picture's top-left from the area's, and its size.
fn geometry(
    own: (u32, u32),
    area: (u32, u32),
    zoom: Zoom,
    pan: (i32, i32),
) -> ((i32, i32), (u32, u32)) {
    let k = scale(own, area, zoom);
    let side = |n: u32| (f64::from(n) * k).round().clamp(1.0, f64::from(1 << 28)) as u32;
    let size = (side(own.0), side(own.1));
    let pan = clamp_pan(size, area, pan);
    let at = |s: u32, a: u32, p: i32| {
        let free = i64::from(a) - i64::from(s);
        let off = free.div_euclid(2) + i64::from(p);
        // An odd remainder never leaves a gap at an edge.
        let off = if free < 0 { off.clamp(free, 0) } else { off };
        off.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    ((at(size.0, area.0, pan.0), at(size.1, area.1, pan.1)), size)
}

// ---- which tabs --------------------------------------------------------------------------------

/// Whether tab `i` is a media tab.
pub fn is(app: &App, i: usize) -> bool {
    app.views.get(i).is_some_and(|v| v.media)
}

/// Whether `path` names an SVG: the one kind of file that opens as a picture or as text.
pub(crate) fn svg_name(path: &Path) -> bool {
    vr_media::kind_of(path) == Some(Kind::Svg)
}

/// Whether tab `i` shows an SVG as a picture.
pub(crate) fn svg_picture(app: &App, i: usize) -> bool {
    tab(app, i).is_some_and(|t| t.kind == Kind::Svg)
}

/// Whether tab `i` is an SVG open as text.
pub(crate) fn svg_text(app: &App, i: usize) -> bool {
    let path = app.docs.get(i).and_then(|d| d.path.as_deref());
    path.is_some_and(svg_name) && !is(app, i)
}

/// The active tab holds no text to search or copy: there is no tab, or it is a media tab.
pub fn no_text(app: &App) -> bool {
    app.active_doc().is_none() || is(app, app.active)
}

pub(crate) fn tab(app: &App, i: usize) -> Option<&Tab> {
    app.media.tabs.get(&app.docs.get(i)?.id())
}

fn tab_mut(app: &mut App, i: usize) -> Option<&mut Tab> {
    let id = app.docs.get(i)?.id();
    app.media.tabs.get_mut(&id)
}

/// The media tab the editor area shows, whatever has the focus.
fn active(app: &App) -> Option<usize> {
    let hidden = crate::commands::terminal::shown_editor(app).is_some()
        || crate::commands::terminal::full_screen(app);
    (is(app, app.active) && !hidden).then_some(app.active)
}

/// [`active`] when the last frame gave it cells.
fn visible(app: &App) -> Option<usize> {
    active(app).filter(|_| !app.layout.editor.is_empty())
}

// ---- open, close, change -----------------------------------------------------------------------

/// For the real program, once: copies of server videos go to the user's own folder, and what a
/// killed vr-ide left there is deleted.
pub fn start(app: &mut App) {
    start_with(app, Store::new());
}

pub(crate) fn start_with(app: &mut App, store: Store) {
    let store = Arc::new(store);
    app.media.videos.store = store.clone();
    // Leftovers that stay for want of a thread go at the next start.
    let _ = std::thread::Builder::new()
        .name("vr-media-sweep".into())
        .spawn(move || store.sweep());
}

/// Ends every worker and deletes the copies of server videos. Only once vr-ide really ends: the
/// copies cannot be made again. The user's own player keeps running.
pub(crate) fn shutdown(app: &mut App) {
    for tab in app.media.tabs.values_mut() {
        tab.launch = None;
        if let Some(job) = &tab.job {
            job.signals.cancel.store(true, Ordering::SeqCst);
        }
    }
    // A reload in a terminal keeps this process: a program not reaped now would stay in it.
    let end = Instant::now() + app.media.end_wait;
    while Arc::strong_count(&app.media.children) > 1 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    app.media.videos.store.remove_all();
}

/// The document of a new tab on `path` when it names a picture or a video, decided before
/// anything is read; `None` for every other file. The caller puts it in a tab as any document.
pub(crate) fn open(
    app: &mut App,
    place: PlaceId,
    path: &Path,
    allow_outside: bool,
) -> Option<Result<Document, DocError>> {
    let kind = vr_media::kind_of(path)?;
    let mut size = None;
    if place.is_local() {
        // place: guarded (LOCAL's file only; a server's file is read by the tab's worker)
        match std::fs::metadata(path) {
            Ok(m) => size = Some(m.len()),
            Err(e) => return Some(Err(DocError::Io(e))),
        }
    }
    let tab = Tab::new(kind, size, allow_outside, app.now());
    let doc = Document::from_bytes(path, Vec::new(), 0).map(|mut doc| {
        doc.read_only = true;
        app.media.tabs.insert(doc.id(), tab);
        doc
    });
    Some(doc)
}

/// Whether `doc`, about to get its tab, came from [`open`].
pub(crate) fn holds(app: &App, doc: &Document) -> bool {
    app.media.tabs.contains_key(&doc.id())
}

/// The tab of document `id` closed: its worker ends and its pixels go.
pub(crate) fn closed(app: &mut App, id: u64) {
    app.media.tabs.remove(&id);
}

/// The yes to the question about a link out of a server's folders.
pub(crate) fn allow_outside(app: &mut App, i: usize) {
    let now = app.now();
    if let Some(tab) = tab_mut(app, i) {
        tab.allow_outside = true;
        tab.opened = now;
        reload(app, i);
    }
}

/// The open file of tab `i` was opened again: a tab that shows why there is no picture tries
/// again (and asks again about a link that leads outside).
pub(crate) fn opened_again(app: &mut App, i: usize) {
    let now = app.now();
    let Some(tab) = tab_mut(app, i) else {
        return;
    };
    tab.opened = now;
    if tab.job.is_none() && matches!(tab.body, Body::Failed(_)) {
        reload(app, i);
    }
}

/// Reload File from Disk.
pub fn reload(app: &mut App, i: usize) {
    if let Some(tab) = tab_mut(app, i) {
        tab.seen = None;
        tab.read_again();
    }
    app.dirty = true;
}

/// The files of open tabs were renamed or moved: a tab whose kind changed with the name reads
/// the file as that kind; any other keeps its picture.
pub(crate) fn renamed(app: &mut App) {
    for i in 0..app.docs.len() {
        let kind = app.docs[i].path.as_deref().and_then(vr_media::kind_of);
        if let (Some(kind), Some(tab)) = (kind, tab_mut(app, i))
            && tab.kind != kind
        {
            *tab = Tab::new(kind, tab.size, tab.allow_outside, tab.opened);
        }
    }
}

/// A watcher event about the LOCAL file of media tab `i`.
pub(crate) fn recheck(app: &mut App, i: usize) {
    let Some(path) = app.docs.get(i).and_then(|d| d.path.clone()) else {
        return;
    };
    // place: guarded (the local watcher's tab: a LOCAL file)
    let found = std::fs::metadata(&path);
    let gone = matches!(&found, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    if let (Ok(m), Some(tab)) = (&found, tab_mut(app, i)) {
        tab.size = Some(m.len());
    }
    checked(app, i, gone, false);
}

/// What a disk check of media tab `i` found: the file is `gone` (the last picture stays and the
/// tab is marked like any other), or it is there and is read again once the tab is drawn (an
/// unchanged one is not decoded again). `quiet`: the caller tells the user itself.
pub(crate) fn checked(app: &mut App, i: usize, gone: bool, quiet: bool) {
    let state = if gone {
        DiskState::DeletedOnDisk
    } else {
        DiskState::InSync
    };
    let before = app.docs[i].disk_state;
    let now = app.now();
    app.docs[i].set_disk_state(state);
    app.dirty = true;
    if gone {
        // A read begun before the deletion must not clear the mark: its answer is dropped.
        if let Some(tab) = tab_mut(app, i)
            && let Some(job) = &mut tab.job
        {
            job.gone = true;
            tab.read_again();
        }
        if before != state && !quiet {
            app.warn(deleted_notice(app, i));
        }
        return;
    }
    if let Some(tab) = tab_mut(app, i) {
        // The pause of a file that keeps changing outlasts its next change.
        let pause = tab.retry_at.filter(|_| tab.overtaken);
        tab.read_again();
        tab.retry_at = pause;
        // A video still being written changes all the time: one cover once that stops, not one
        // per change.
        if tab.kind == Kind::Video && !matches!(tab.body, Body::Failed(_)) {
            tab.retry_at = Some(now + RETRY);
        }
    }
}

/// The notice for the deleted file of media tab `i`.
fn deleted_notice(app: &App, i: usize) -> String {
    let name = name(app, i);
    let place = app.views[i].place;
    let pictured = tab(app, i).is_some_and(|t| t.picture().is_some());
    let local: [(&str, &dyn std::fmt::Display); 1] = [("name", &name)];
    if place.is_local() {
        return if pictured {
            app.tf("media.deleted", &local)
        } else {
            app.tf("media.deleted_bare", &local)
        };
    }
    let host = crate::remote::host(app, place);
    let remote: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("host", &host)];
    if pictured {
        app.tf("media.deleted_remote", &remote)
    } else {
        app.tf("media.deleted_bare_remote", &remote)
    }
}

fn name(app: &App, i: usize) -> String {
    app.docs
        .get(i)
        .and_then(|d| d.path.as_deref())
        .map(|p| sanitize(&app.display_path(p)))
        .unwrap_or_default()
}

/// Why nothing in media tab `i` can be edited or saved; `None` for every other tab. Every
/// saving and editing route asks this first.
pub fn refusal(app: &App, i: usize) -> Option<String> {
    is(app, i).then(|| app.tf("media.refused", &[("name", &name(app, i))]))
}

/// [`refusal`] shown as a warning; true when the route must stop.
pub fn refuse(app: &mut App, i: usize) -> bool {
    let Some(text) = refusal(app, i) else {
        return false;
    };
    // Every key asks again: pushing each time would queue one Esc per key.
    if !app.notices.iter().any(|n| n.text == text) {
        app.warn(text);
    }
    true
}

// ---- workers -----------------------------------------------------------------------------------

enum Work {
    Read {
        fs: PlaceFs,
        at: At,
        max: u64,
        allow_outside: bool,
        known: Option<Seen>,
    },
    Render(Arc<[u8]>),
    Video(Source),
}

/// Where a video comes from.
enum Source {
    Local(LocalPath),
    Server {
        /// `None` without a connection.
        fs: Option<PlaceFs>,
        at: At,
        allow_outside: bool,
        /// The version the tab shows.
        known: Option<Seen>,
    },
}

enum Out {
    /// The file is still the version the tab shows.
    Same,
    Read {
        seen: Seen,
        size: u64,
        source: Option<Arc<[u8]>>,
        image: Image,
    },
    Rendered(Image),
    Video {
        /// `None` for a file of this machine: it is never read whole.
        seen: Option<Seen>,
        size: u64,
        /// `None` without the programs that make one, or when they failed.
        cover: Option<Cover>,
    },
    Cancelled,
    Failed(Failure),
    /// The link's target.
    Outside(Vec<u8>),
}

/// Why no player opened a video.
enum Trouble {
    NotVideo,
    NoPlayer,
    Failed(Failure),
    /// The tab or vr-ide is gone: nobody is told.
    Cancelled,
}

impl From<CopyError> for Trouble {
    fn from(e: CopyError) -> Self {
        match e {
            CopyError::NotVideo => Trouble::NotVideo,
            CopyError::TooLarge => Trouble::Failed(Failure::TooLarge),
            CopyError::Closed => Trouble::Cancelled,
            CopyError::Io(e) => Trouble::Failed(Failure::Other(sanitize(&e.to_string()))),
        }
    }
}

impl From<LaunchError> for Trouble {
    fn from(e: LaunchError) -> Self {
        match e {
            LaunchError::NotVideo => Trouble::NotVideo,
            LaunchError::NoOpener => Trouble::NoPlayer,
            LaunchError::Failed(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Trouble::Failed(Failure::Gone)
            }
            LaunchError::Failed(e) => Trouble::Failed(Failure::Other(sanitize(&e.to_string()))),
        }
    }
}

/// What the thread of a launch reports.
struct Launched {
    /// The tab whose launch is over; `None` for a player that failed after its start.
    doc: Option<u64>,
    /// The file's name as shown: the tab may be closed by then.
    name: String,
    trouble: Option<Trouble>,
}

struct Answer {
    doc: u64,
    job: u64,
    path: PathBuf,
    out: Out,
}

fn read_failure(e: DocError) -> Out {
    // First: this one arrives inside an `Io` error of kind `PermissionDenied`.
    if let Some(FsFailure::OutsideRoot { target, .. }) = doc_failure(&e) {
        return Out::Outside(target.clone());
    }
    use std::io::ErrorKind as K;
    let kind = match &e {
        DocError::Io(io) => io.kind(),
        DocError::PermissionDenied(p) => return Out::Failed(Failure::Denied(p.clone())),
        _ => K::Other,
    };
    Out::Failed(match kind {
        K::NotFound => Failure::Gone,
        K::FileTooLarge => Failure::TooLarge,
        // A folder is `InvalidInput` on this disk and `IsADirectory` on a server.
        K::InvalidInput | K::IsADirectory => Failure::Unsupported,
        K::NotConnected => Failure::NotConnected,
        _ => Failure::Other(sanitize(&e.to_string())),
    })
}

fn decode_failure(e: MediaError) -> Out {
    Out::Failed(match e {
        MediaError::Cancelled => return Out::Cancelled,
        MediaError::Broken => Failure::Broken,
        MediaError::TooLarge => Failure::TooLarge,
        MediaError::TimedOut => Failure::TimedOut,
        MediaError::Unsupported | MediaError::ToolMissing(_) => Failure::Unsupported,
        MediaError::Io(e) => Failure::Other(sanitize(&e.to_string())),
    })
}

fn run(
    work: Work,
    kind: Kind,
    max: (u32, u32),
    gate: &Gate,
    decode: &Decode,
    videos: &Videos,
    signals: &Signals,
) -> Out {
    let (bytes, read): (Arc<[u8]>, _) = match work {
        Work::Video(from) => return run_video(from, videos, signals),
        Work::Render(bytes) => (bytes, None),
        Work::Read {
            fs,
            at,
            max,
            allow_outside,
            known,
        } => match fs.read_media(&at, max, allow_outside) {
            Ok((_, seen)) if known.as_ref() == Some(&seen) => return Out::Same,
            Ok((bytes, seen)) => (bytes.into(), Some(seen)),
            Err(e) => return read_failure(e),
        },
    };
    let Some(turn) = gate.enter(signals) else {
        return Out::Cancelled;
    };
    let cancel = &signals.cancel;
    // Before the look at `cancel`, so `shutdown` waits for a program started right after it.
    let _child = (kind == Kind::Svg).then(|| videos.children.upgrade());
    if cancel.load(Ordering::SeqCst) {
        return Out::Cancelled;
    }
    let ask = Ask {
        kind,
        bytes: &bytes,
        max,
        cancel,
    };
    let image = std::panic::catch_unwind(AssertUnwindSafe(|| decode(&ask)))
        .unwrap_or(Err(MediaError::Broken));
    drop(turn);
    match (image, read) {
        (Err(e), _) => decode_failure(e),
        (Ok(image), None) => Out::Rendered(image),
        (Ok(image), Some(seen)) => Out::Read {
            seen,
            size: bytes.len() as u64,
            source: (kind == Kind::Svg).then_some(bytes),
            image,
        },
    }
}

/// Looks at a video and makes its cover. A cover that cannot be made is no failure: the player
/// may still open the file.
fn run_video(from: Source, videos: &Videos, signals: &Signals) -> Out {
    let cancel = &signals.cancel;
    let (file, seen, size) = match from {
        Source::Local(file) => {
            let opened = vr_core::open_regular(file.as_path());
            // place: local (a file of this machine by type)
            match opened.and_then(|f| f.metadata()) {
                Ok(m) => (file, None, m.len()),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Out::Failed(Failure::Denied(file.as_path().to_path_buf()));
                }
                Err(e) => return read_failure(DocError::Io(e)),
            }
        }
        Source::Server {
            fs,
            at,
            allow_outside,
            known,
        } => {
            let Some(fs) = fs else {
                return Out::Failed(Failure::NotConnected);
            };
            let (bytes, seen) = match fs.read_media(&at, vr_media::MAX_IMAGE_FILE, allow_outside) {
                Ok((_, seen)) if known.as_ref() == Some(&seen) => return Out::Same,
                Ok(read) => read,
                Err(e) => return read_failure(e),
            };
            if cancel.load(Ordering::SeqCst) {
                return Out::Cancelled;
            }
            match videos.store.copy(&at, &seen, &bytes).map_err(Trouble::from) {
                Ok(file) => (file, Some(seen), bytes.len() as u64),
                Err(Trouble::Failed(f)) => return Out::Failed(f),
                Err(Trouble::Cancelled) => return Out::Cancelled,
                Err(_) => return Out::Failed(Failure::Unsupported),
            }
        }
    };
    let Some(_turn) = videos.covers.enter(signals) else {
        return Out::Cancelled;
    };
    let _child = videos.children.upgrade();
    if cancel.load(Ordering::SeqCst) {
        return Out::Cancelled;
    }
    let made =
        std::panic::catch_unwind(AssertUnwindSafe(|| (videos.cover)(file.as_path(), cancel)));
    let cover = match made {
        Ok(Err(MediaError::Cancelled)) => return Out::Cancelled,
        Ok(Ok(cover)) => Some(cover),
        _ => None,
    };
    Out::Video { seen, size, cover }
}

/// Called for the tab a frame shows, with the picture's area in device pixels: starts the read
/// or the render it is missing. One worker per tab; a newer need waits for its answer.
pub(crate) fn ensure(app: &mut App, i: usize, area: (u32, u32)) {
    app.media.clock += 1;
    let clock = app.media.clock;
    let place = app.views[i].place;
    let connected = crate::place_jobs::connected(app, place);
    let fs = app.places.fs(place);
    let now = app.now();
    let Some(path) = app.docs[i].path.clone() else {
        return;
    };
    let doc = app.docs[i].id();
    let Some(tab) = app.media.tabs.get_mut(&doc) else {
        return;
    };
    tab.shown_at = clock;
    tab.area = area;
    if area.0 == 0 || area.1 == 0 {
        return;
    }
    let max = tab.svg_box();
    if let Some(job) = &tab.job {
        if job.render.is_some_and(|asked| asked != max) {
            job.signals.cancel.store(true, Ordering::SeqCst);
        }
        return;
    }
    let work = if tab.load {
        let Some(fs) = fs.filter(|_| connected) else {
            // `load` stays set: the first frame after the reconnect reads it.
            if !tab.loaded() {
                tab.body = Body::Failed(Failure::NotConnected);
            }
            return;
        };
        if tab.retry_at.is_some_and(|at| at > now) {
            return;
        }
        tab.retry_at = None;
        tab.load = false;
        if matches!(tab.body, Body::Failed(_)) {
            tab.body = Body::Empty;
        }
        let at = At::new(place, path.clone());
        let allow_outside = tab.allow_outside;
        let known = tab.seen.clone().filter(|_| tab.loaded());
        match (tab.kind, at.local()) {
            (Kind::Video, Some(file)) => Work::Video(Source::Local(file)),
            (Kind::Video, None) => Work::Video(Source::Server {
                fs: Some(fs),
                at,
                allow_outside,
                known,
            }),
            (kind, _) => Work::Read {
                fs,
                at,
                max: if kind == Kind::Svg {
                    vr_media::MAX_SVG_FILE
                } else {
                    vr_media::MAX_IMAGE_FILE
                },
                allow_outside,
                known,
            },
        }
    } else {
        match &tab.source {
            Some(source) if tab.rendered != max && !tab.drawn_at(max) => {
                Work::Render(source.clone())
            }
            _ => return,
        }
    };
    app.media.next_job += 1;
    let id = app.media.next_job;
    let signals = Arc::<Signals>::default();
    let kind = tab.kind;
    let before = std::mem::replace(&mut tab.rendered, max);
    tab.job = Some(Job {
        id,
        render: matches!(work, Work::Render(_)).then_some(max),
        before,
        stale: false,
        gone: false,
        signals: signals.clone(),
    });
    let (tx, gate, decode, videos) = (
        app.media.tx.clone(),
        app.media.gate.clone(),
        app.media.decode.clone(),
        app.media.videos.clone(),
    );
    let spawned = std::thread::Builder::new()
        .name("vr-media".into())
        .spawn(move || {
            let out = std::panic::catch_unwind(AssertUnwindSafe(|| {
                run(work, kind, max, &gate, &*decode, &videos, &signals)
            }))
            .unwrap_or(Out::Failed(Failure::Broken));
            let _ = tx.send(Answer {
                doc,
                job: id,
                path,
                out,
            });
        });
    if let Err(e) = spawned
        && let Some(tab) = app.media.tabs.get_mut(&doc)
    {
        tab.job = None;
        if !tab.loaded() {
            tab.body = Body::Failed(Failure::Other(e.to_string()));
        }
    }
}

fn apply(app: &mut App, a: Answer) {
    let Some(i) = app.docs.iter().position(|d| d.id() == a.doc) else {
        return;
    };
    let same_path = app.docs[i].path.as_deref() == Some(a.path.as_path());
    let place = app.views[i].place;
    let now = app.now();
    let Some(tab) = app.media.tabs.get_mut(&a.doc) else {
        return;
    };
    let Some(job) = tab.job.take_if(|j| j.id == a.job) else {
        return;
    };
    app.dirty = true;
    let reads = job.render.is_none();
    if reads && (job.stale || !same_path) {
        tab.load = true;
        let overtaken = job.stale && tab.kind != Kind::Video;
        let again = overtaken && std::mem::replace(&mut tab.overtaken, true);
        if !again || !same_path || job.gone || matches!(a.out, Out::Cancelled) {
            return;
        }
        // The second in a row: the file keeps changing, so this one is shown and the next waits.
        tab.retry_at = Some(now + RETRY);
        if !matches!(a.out, Out::Read { .. }) {
            return;
        }
    } else if reads {
        tab.overtaken = false;
    }
    let mut state = reads.then_some(DiskState::InSync);
    match a.out {
        Out::Same => tab.rendered = job.before,
        Out::Cancelled if reads => {
            tab.load = true;
            state = None;
        }
        // The next frame renders it for the size asked by then.
        Out::Cancelled => tab.rendered = (0, 0),
        Out::Rendered(image) => {
            // The zoom counts from the first drawing's size: a sharper one keeps it.
            if let (Some(mut shown), Some(own)) = (Shown::new(image), tab.picture().map(|s| s.own))
            {
                shown.own = own;
                tab.body = Body::Picture(shown);
            }
        }
        Out::Read {
            seen,
            size,
            source,
            image,
        } => {
            tab.seen = Some(seen);
            tab.size = Some(size);
            tab.source = source;
            tab.frame = 0;
            tab.next_frame = None;
            tab.body = match Shown::new(image) {
                Some(shown) => Body::Picture(shown),
                None => Body::Failed(Failure::Broken),
            };
        }
        Out::Video { seen, size, cover } => {
            tab.seen = seen;
            tab.size = Some(size);
            tab.length = cover.as_ref().and_then(|c| c.duration);
            let own = cover.as_ref().map(|c| (c.width, c.height));
            let shown = cover.and_then(|c| {
                Shown::new(Image {
                    format: "",
                    width: c.width,
                    height: c.height,
                    frames: vec![c.frame?],
                    truncated: false,
                })
            });
            tab.body = match shown {
                Some(shown) => Body::Picture(shown),
                None => Body::NoCover(own.filter(|&(w, h)| w > 0 && h > 0)),
            };
        }
        // An SVG that rendered before stays as it was.
        Out::Failed(_) if !reads => {}
        Out::Failed(f) => {
            match f {
                Failure::Gone => state = Some(DiskState::DeletedOnDisk),
                Failure::NotConnected => {
                    tab.load = true;
                    tab.retry_at = Some(now + RETRY);
                    state = None;
                }
                _ => {}
            }
            let keep = matches!(f, Failure::Gone | Failure::NotConnected);
            if !(keep && tab.loaded()) {
                tab.seen = None;
                tab.source = None;
                tab.body = Body::Failed(f);
            }
        }
        Out::Outside(target) => {
            tab.seen = None;
            tab.source = None;
            tab.body = Body::Failed(Failure::Outside);
            if app.dialog.is_none() && active(app) == Some(i) {
                crate::place_jobs::ask_outside(app, place, &a.path, &target, false);
            }
        }
    }
    if let Some(state) = state {
        app.docs[i].set_disk_state(state);
    }
    give_back(app);
}

/// Keeps the decoded pixels of all tabs under the budget: the hidden tabs shown longest ago give
/// theirs back first and read the file again when shown; a deleted file's go last.
fn give_back(app: &mut App) {
    let shown = active(app).map(|i| app.docs[i].id());
    loop {
        let used: usize = app
            .media
            .tabs
            .values()
            .filter_map(|t| t.picture().map(Shown::bytes))
            .sum();
        if used <= app.media.budget {
            return;
        }
        let deleted = |id: u64| {
            app.docs
                .iter()
                .any(|d| d.id() == id && d.disk_state == DiskState::DeletedOnDisk)
        };
        let oldest = app
            .media
            .tabs
            .iter()
            .filter(|(id, t)| Some(**id) != shown && t.picture().is_some())
            .min_by_key(|(id, t)| (deleted(**id), t.shown_at))
            .map(|(id, _)| *id);
        let Some(tab) = oldest.and_then(|id| app.media.tabs.get_mut(&id)) else {
            return;
        };
        tab.body = Body::Empty;
        tab.source = None;
        tab.seen = None;
        tab.load = true;
    }
}

/// Takes the workers' answers and moves a shown animation on (event loop, `App::tick`).
pub(crate) fn tick(app: &mut App, now: Instant) {
    let shown = active(app).map(|i| app.docs[i].id());
    for (id, tab) in &app.media.tabs {
        if let Some(job) = &tab.job {
            let hidden = Some(*id) != shown;
            job.signals.hidden.store(hidden, Ordering::SeqCst);
        }
    }
    while let Ok(a) = app.media.rx.try_recv() {
        apply(app, a);
    }
    while let Ok(l) = app.media.launched.1.try_recv() {
        launch_over(app, l);
    }
    let unseen = app.media.window_unseen;
    let Some(tab) = visible(app).and_then(|i| tab_mut(app, i)) else {
        return;
    };
    // Taken, so a link that is still down is not drawn again and again.
    if tab.retry_at.take_if(|at| *at <= now).is_some() {
        app.dirty = true;
        return;
    }
    if unseen || tab.next_frame.is_some_and(|at| at > now) {
        return;
    }
    let step = usize::from(tab.next_frame.is_some());
    let Body::Picture(shown) = &tab.body else {
        return;
    };
    let n = shown.frames.len();
    if n < 2 {
        return;
    }
    tab.frame = (tab.frame + step) % n;
    tab.next_frame = Some(now + shown.frames[tab.frame].delay);
    app.dirty |= step > 0;
}

/// When the shown animation needs its next frame; `None` for a still picture, a hidden tab or a
/// window that is not on the screen.
pub(crate) fn next_wake(app: &App, now: Instant) -> Option<Duration> {
    if app.media.window_unseen {
        return None;
    }
    let tab = tab(app, visible(app)?)?;
    tab.picture().filter(|s| s.frames.len() > 1)?;
    Some(tab.next_frame?.saturating_duration_since(now))
}

// ---- the desktop's player ------------------------------------------------------------------------

/// Opens the video of tab `i` in the desktop's own player. Only a click or a press of Enter
/// comes here.
fn play(app: &mut App, i: usize) {
    let now = app.now();
    let place = app.views[i].place;
    let connected = crate::place_jobs::connected(app, place);
    let fs = app.places.fs(place).filter(|_| connected);
    let name = name(app, i);
    let doc = app.docs[i].id();
    let Some(path) = app.docs[i].path.clone() else {
        return;
    };
    let Some(tab) = app.media.tabs.get_mut(&doc).filter(|t| t.playable()) else {
        return;
    };
    // Asked during a launch too: every press in between moves the pause on.
    if !app.media.limiter.allow(now) || tab.launch.is_some() {
        return;
    }
    let at = At::new(place, path);
    let from = match at.local() {
        Some(file) => Source::Local(file),
        None => Source::Server {
            // The copy of an older version only while no newer one can be read.
            known: tab
                .seen
                .clone()
                .filter(|_| !connected || (tab.job.is_none() && !tab.load)),
            fs,
            at,
            allow_outside: tab.allow_outside,
        },
    };
    let cancel = Arc::new(AtomicBool::new(false));
    tab.launch = Some(Launch {
        cancel: cancel.clone(),
    });
    app.dirty = true;
    let (tx, store, player) = (
        app.media.launched.0.clone(),
        app.media.videos.store.clone(),
        app.media.player.clone(),
    );
    let spawned = std::thread::Builder::new()
        .name("vr-media-play".into())
        .spawn(move || {
            // `move`: the store is let go before the wait for the opener below.
            let started = std::panic::catch_unwind(AssertUnwindSafe(move || {
                start_player(from, &store, &*player, &cancel)
            }))
            .unwrap_or(Err(Trouble::Failed(Failure::Broken)));
            let began = Instant::now();
            let (opener, trouble) = match started {
                Ok(opener) => (Some(opener), None),
                Err(t) => (None, Some(t)),
            };
            let _ = tx.send(Launched {
                doc: Some(doc),
                name: name.clone(),
                trouble,
            });
            // Without a player installed the opener starts and then fails; some openers stay
            // until the user closes the player.
            let status = opener.and_then(|o| o.join().ok()).flatten();
            if status.is_some_and(|s| !s.success()) && began.elapsed() < PLAYER_STARTS {
                let _ = tx.send(Launched {
                    doc: None,
                    name,
                    trouble: Some(Trouble::NoPlayer),
                });
            }
        });
    if let Err(e) = spawned {
        if let Some(tab) = app.media.tabs.get_mut(&doc) {
            tab.launch = None;
        }
        let text = failure_text(app, &Failure::Other(sanitize(&e.to_string())));
        app.error(text);
    }
}

/// On the launch's own thread: finds the file, or copies it from the server, and starts the
/// player on it.
fn start_player(
    from: Source,
    store: &Store,
    player: &StartPlayer,
    cancel: &AtomicBool,
) -> Result<Opener, Trouble> {
    let start = |file: &LocalPath| {
        if cancel.load(Ordering::SeqCst) {
            return Err(Trouble::Cancelled);
        }
        player(file).map_err(|e| match e {
            LaunchError::Failed(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Trouble::Failed(Failure::Denied(file.as_path().to_path_buf()))
            }
            e => Trouble::from(e),
        })
    };
    let (fs, at, allow_outside, known) = match from {
        Source::Local(file) => return start(&file),
        Source::Server {
            fs,
            at,
            allow_outside,
            known,
        } => (fs, at, allow_outside, known),
    };
    if let Some(file) = known.and_then(|seen| store.get(&at, &seen)) {
        match start(&file) {
            // Deleted between the two calls: copied again.
            Err(Trouble::Failed(Failure::Gone)) => {}
            done => return done,
        }
    }
    let fs = fs.ok_or(Trouble::Failed(Failure::NotConnected))?;
    let (bytes, seen) = fs
        .read_media(&at, vr_media::MAX_IMAGE_FILE, allow_outside)
        .map_err(|e| match read_failure(e) {
            Out::Failed(f) => Trouble::Failed(f),
            _ => Trouble::Failed(Failure::Outside),
        })?;
    start(&store.copy(&at, &seen, &bytes)?)
}

fn launch_over(app: &mut App, l: Launched) {
    if let Some(tab) = l.doc.and_then(|id| app.media.tabs.get_mut(&id)) {
        tab.launch = None;
        app.dirty = true;
    }
    let text = match l.trouble {
        None | Some(Trouble::Cancelled) => return,
        Some(Trouble::NotVideo) => app.tf("media.not_video", &[("name", &l.name)]),
        Some(Trouble::NoPlayer) => app.tf("media.no_player", &[("name", &l.name)]),
        Some(Trouble::Failed(f)) => format!("{}: {}", l.name, failure_text(app, &f)),
    };
    app.error(text);
}

// ---- what a frame shows ----------------------------------------------------------------------------

/// Whether the window draws the pixels itself; a terminal gets half blocks.
pub(crate) fn in_window(app: &App) -> bool {
    app.cell_px.0 > 0 && app.cell_px.1 > 0
}

/// Device pixels of a cell: the window's, or in a terminal the two half blocks of a cell.
pub(crate) fn cell_px(app: &App) -> (u32, u32) {
    if in_window(app) {
        (u32::from(app.cell_px.0), u32::from(app.cell_px.1))
    } else {
        (1, 2)
    }
}

/// The picture of media tab `i` and where it goes in its area: offset and size in device pixels.
pub(crate) fn placement(app: &App, i: usize) -> Option<Placement> {
    let tab = tab(app, i)?;
    let shown = tab.picture()?;
    let (offset, size) = geometry(shown.own, tab.area, tab.zoom, tab.pan);
    let at = tab.frame % shown.frames.len();
    Some((shown.frames[at].clone(), offset, size))
}

/// The one line in the middle of a tab that shows no picture.
pub(crate) fn message(app: &App, i: usize) -> String {
    let Some(tab) = tab(app, i) else {
        return String::new();
    };
    match &tab.body {
        Body::Picture(_) | Body::NoCover(_) => String::new(),
        Body::Empty => app.t("media.loading").to_string(),
        Body::Failed(f) => failure_text(app, f),
    }
}

fn failure_text(app: &App, f: &Failure) -> String {
    let text = match f {
        Failure::Broken => app.t("media.broken"),
        Failure::Unsupported => app.t("media.unsupported"),
        Failure::TooLarge => app.t("media.too_large"),
        Failure::TimedOut => app.t("media.timed_out"),
        Failure::Gone => app.t("media.gone"),
        Failure::NotConnected => app.t("media.not_connected"),
        Failure::Denied(path) => {
            let e = DocError::PermissionDenied(path.clone());
            let error = sanitize(&crate::i18n::doc_error(app.lang(), &e));
            return app.tf("media.failed", &[("error", &error)]);
        }
        Failure::Outside => app.t("media.outside"),
        Failure::Other(e) => return app.tf("media.failed", &[("error", e)]),
    };
    text.to_string()
}

/// `1920 × 1080 · PNG · 412 KB · 63 %`, of a video `1920 × 1080 · 1:23 · 412 KB`; what is not
/// known is left out.
pub(crate) fn info(app: &App, i: usize) -> String {
    let Some(tab) = tab(app, i) else {
        return String::new();
    };
    let mut parts = Vec::new();
    if tab.kind == Kind::Video {
        let own = match &tab.body {
            Body::NoCover(own) => *own,
            _ => tab.picture().map(|s| s.own),
        };
        parts.extend(own.map(|(w, h)| format!("{w} × {h}")));
        parts.extend(tab.length.map(length_text));
        parts.extend(tab.size.map(size_text));
        return parts.join(" · ");
    }
    if let Some(s) = tab.picture() {
        if s.sized {
            parts.push(format!("{} × {}", s.own.0, s.own.1));
        }
        parts.push(s.format.to_string());
    }
    parts.extend(tab.size.map(size_text));
    if let Some(s) = tab.picture() {
        let percent = scale(s.own, tab.area, tab.zoom) * 100.0;
        parts.push(format!("{} %", (percent.round() as u64).max(1)));
        if s.truncated {
            parts.push(app.t("media.first_frame").to_string());
        }
    }
    parts.join(" · ")
}

/// `1:23`, from an hour on `1:02:03`.
fn length_text(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn size_text(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1023.5 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if v < 9.95 {
        format!("{v:.1} {}", UNITS[unit])
    } else {
        format!("{v:.0} {}", UNITS[unit])
    }
}

// ---- keys and mouse --------------------------------------------------------------------------------

/// The keys of a picture or a video with the focus; true when used. `held`: an Enter that is
/// still down from an earlier press, which may have opened this very tab; it starts no player.
pub(crate) fn handle_key(app: &mut App, key: &KeyEvent, held: bool) -> bool {
    let Some(i) = active(app).filter(|_| app.focus == Focus::Editor) else {
        return false;
    };
    if tab(app, i).is_some_and(|t| t.kind == Kind::Video) {
        if key.code != KeyCode::Enter || !key.modifiers.is_empty() {
            return false;
        }
        if !held {
            play(app, i);
        }
        return true;
    }
    let (w, h) = cell_px(app);
    let (dx, dy) = (4 * w as i32, 2 * h as i32);
    // `+` needs shift on most keyboards.
    let typed = (key.modifiers - KeyModifiers::SHIFT).is_empty();
    let plain = key.modifiers.is_empty();
    let Some(tab) = tab_mut(app, i) else {
        return false;
    };
    match key.code {
        KeyCode::Char('+') if typed => tab.step_zoom(true),
        KeyCode::Char('-') if typed => tab.step_zoom(false),
        KeyCode::Char('0') if typed => tab.set_zoom(Zoom::Fit),
        KeyCode::Char('1') if typed => tab.set_zoom(Zoom::At(1.0)),
        // An arrow moves the view, so the picture goes the other way.
        KeyCode::Left if plain => tab.pan_by(dx, 0),
        KeyCode::Right if plain => tab.pan_by(-dx, 0),
        KeyCode::Up if plain => tab.pan_by(0, dy),
        KeyCode::Down if plain => tab.pan_by(0, -dy),
        _ => return false,
    }
    app.dirty = true;
    true
}

/// A left click at the cell would start the video or open the SVG picture as text.
pub(crate) fn click_target(app: &App, column: u16, row: u16) -> bool {
    let at = (column, row).into();
    let Some(i) = active(app) else {
        return false;
    };
    if tab(app, i).is_some_and(|t| t.kind == Kind::Video) {
        app.layout.editor.contains(at) && app.media.play_at.iter().any(|r| r.contains(at))
    } else {
        svg_picture(app, i) && app.media.text_at.contains(at)
    }
}

/// The wheel zooms, a drag pans, a press on a video's cover or link plays it and one on an SVG's
/// label opens its text, but not the second press of a double click that opened or uncovered the
/// tab; true when the event was the tab's, so nothing reaches the empty document under it.
pub(crate) fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    // A release that ends no pan ends a text selection begun before this tab came up.
    if ev.kind == MouseEventKind::Up(MouseButton::Left) && app.media.drag.take().is_none() {
        return false;
    }
    let Some(i) = active(app) else {
        return false;
    };
    let at = (ev.column, ev.row).into();
    let inside = app.layout.editor.contains(at);
    let press = inside && ev.kind == MouseEventKind::Down(MouseButton::Left);
    let now = app.now();
    let uncovered = (app.media.overlay_press)
        .is_some_and(|at| now.saturating_duration_since(at) <= DOUBLE_CLICK);
    let meant = !uncovered && tab(app, i).is_some_and(|t| !t.just_opened(now));
    if tab(app, i).is_some_and(|t| t.kind == Kind::Video) {
        if press && meant && app.media.play_at.iter().any(|r| r.contains(at)) {
            play(app, i);
        }
        return inside;
    }
    if press && svg_picture(app, i) && app.media.text_at.contains(at) {
        if meant {
            app.run_command(OPEN_AS_TEXT.name, CmdArgs::None);
        }
        return true;
    }
    let (w, h) = cell_px(app);
    match (ev.kind, app.media.drag) {
        (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown, _) if inside => {
            if let Some(tab) = tab_mut(app, i) {
                tab.step_zoom(ev.kind == MouseEventKind::ScrollUp);
            }
        }
        (MouseEventKind::Down(MouseButton::Left), _) if inside => {
            app.media.drag = Some((ev.column, ev.row));
        }
        (MouseEventKind::Drag(MouseButton::Left), Some((x, y))) => {
            app.media.drag = Some((ev.column, ev.row));
            if let Some(tab) = tab_mut(app, i) {
                tab.pan_by(
                    (i32::from(ev.column) - i32::from(x)) * w as i32,
                    (i32::from(ev.row) - i32::from(y)) * h as i32,
                );
            }
        }
        (MouseEventKind::Up(MouseButton::Left), _) => {}
        _ => return inside,
    }
    app.dirty = true;
    true
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Decodes with `f` instead of the real decoders.
    pub(crate) fn decode_with(
        app: &mut App,
        f: impl Fn(&Ask<'_>) -> Result<Image, MediaError> + Send + Sync + 'static,
    ) {
        app.media.decode = Arc::new(f);
    }

    /// Makes covers with `f` instead of the programs of this machine.
    pub(crate) fn cover_with(
        app: &mut App,
        f: impl Fn(&Path, &AtomicBool) -> Result<Cover, MediaError> + Send + Sync + 'static,
    ) {
        app.media.videos.cover = Arc::new(f);
    }

    /// Starts players with `f`; it runs on the launch's own thread.
    pub(crate) fn play_with(
        app: &mut App,
        f: impl Fn(&LocalPath) -> Result<Opener, LaunchError> + Send + Sync + 'static,
    ) {
        app.media.player = Arc::new(f);
    }

    pub(crate) fn opening(app: &App, i: usize) -> bool {
        tab(app, i).is_some_and(Tab::opening)
    }

    /// Sets how long [`shutdown`] waits for programs, and gives the limit there was.
    pub(crate) fn set_end_wait(app: &mut App, wait: Duration) -> Duration {
        std::mem::replace(&mut app.media.end_wait, wait)
    }

    pub(crate) fn set_budget(app: &mut App, bytes: usize) {
        app.media.budget = bytes;
    }

    /// Workers started so far.
    pub(crate) fn started(app: &App) -> u64 {
        app.media.next_job
    }

    pub(crate) fn working(app: &App, i: usize) -> bool {
        tab(app, i).is_some_and(|t| t.job.is_some())
    }

    /// Whether the worker of tab `i` was told to stop; `None` without a worker.
    pub(crate) fn cancelled(app: &App, i: usize) -> Option<bool> {
        let job = tab(app, i)?.job.as_ref()?;
        Some(job.signals.cancel.load(Ordering::SeqCst))
    }

    pub(crate) fn frame(app: &App, i: usize) -> usize {
        tab(app, i).map_or(0, |t| t.frame)
    }

    pub(crate) fn has_picture(app: &App, i: usize) -> bool {
        tab(app, i).is_some_and(|t| t.picture().is_some())
    }

    pub(crate) fn kept_tabs(app: &App) -> usize {
        app.media.tabs.len()
    }

    /// Takes the answers of tab `i` until its worker is done.
    pub(crate) fn settle(app: &mut App, i: usize) {
        let end = Instant::now() + Duration::from_secs(20);
        while working(app, i) {
            assert!(Instant::now() < end, "the media worker never answered");
            std::thread::sleep(Duration::from_millis(1));
            tick(app, Instant::now());
        }
    }

    /// A picture of `own` size with `frames` frames of `size`.
    pub(crate) fn image(own: (u32, u32), size: (u32, u32), frames: usize) -> Image {
        let frame = vr_media::Frame {
            width: size.0,
            height: size.1,
            rgba: vec![255; size.0 as usize * size.1 as usize * 4].into(),
            delay: Duration::from_millis(50),
        };
        Image {
            format: "TEST",
            width: own.0,
            height: own.1,
            frames: vec![frame; frames],
            truncated: false,
        }
    }

    fn app_with(names: &[&str]) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut app = crate::app_tests::test_app(&root).0;
        app.layout.editor = Rect::new(0, 0, 80, 20);
        for name in names {
            std::fs::write(root.join(name), *name).unwrap();
            app.open_path(&root.join(name)).unwrap();
        }
        (dir, app)
    }

    #[test]
    fn an_svg_without_a_size_shows_none_and_keeps_its_zoom_when_drawn_sharper() {
        let (_dir, mut app) = app_with(&["a.svg"]);
        decode_with(&mut app, |ask| {
            let side = ask.max.0.min(ask.max.1);
            Ok(image((0, 0), (side, side), 1))
        });
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert_eq!(info(&app, 0), "TEST · 5 B · 100 %");
        tab_mut(&mut app, 0).unwrap().set_zoom(Zoom::At(4.0));
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        let (pixels, _, size) = placement(&app, 0).unwrap();
        assert_eq!((pixels.width, size), (160, (160, 160)));
        assert_eq!(started(&app), 2);
        ensure(&mut app, 0, (80, 40));
        assert!(!working(&app, 0), "nothing is left to draw");
    }

    #[test]
    fn a_file_deleted_while_it_loads_stays_marked_as_deleted() {
        let (_dir, mut app) = app_with(&["a.png"]);
        let (entered, inside) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let (entered, wait) = (Mutex::new(entered), Mutex::new(wait));
        decode_with(&mut app, move |_| {
            entered.lock().unwrap().send(()).unwrap();
            wait.lock().unwrap().recv().unwrap();
            Ok(image((4, 4), (4, 4), 1))
        });
        ensure(&mut app, 0, (80, 40));
        inside.recv_timeout(Duration::from_secs(20)).unwrap();
        std::fs::remove_file(app.docs[0].path.clone().unwrap()).unwrap();
        recheck(&mut app, 0);
        go.send(()).unwrap();
        settle(&mut app, 0);
        assert_eq!(app.docs[0].disk_state, DiskState::DeletedOnDisk);
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert_eq!(app.docs[0].disk_state, DiskState::DeletedOnDisk);
        assert_eq!(message(&app, 0), app.t("media.gone"));
    }

    /// Pictures and covers without waiting; the count is of those begun.
    fn count_work(app: &mut App) -> Arc<Mutex<usize>> {
        let begun = Arc::<Mutex<usize>>::default();
        let (pictures, covers) = (begun.clone(), begun.clone());
        decode_with(app, move |ask| {
            *pictures.lock().unwrap() += 1;
            Ok(image((8, 8), (ask.max.0.min(64), ask.max.1.min(64)), 1))
        });
        cover_with(app, move |_, _| {
            *covers.lock().unwrap() += 1;
            Ok(Cover {
                frame: image((4, 4), (4, 4), 1).frames.pop(),
                width: 4,
                height: 4,
                duration: None,
            })
        });
        begun
    }

    /// Both gates with no turn left while `then` runs.
    fn without_turns(app: &mut App, then: impl FnOnce(&mut App)) {
        let gates = [app.media.gate.clone(), app.media.videos.covers.clone()];
        let wanted = Signals::default();
        let turns: Vec<_> = (gates.iter())
            .flat_map(|g| [g.enter(&wanted), g.enter(&wanted)])
            .collect();
        assert!(turns.iter().all(Option::is_some));
        then(app);
        for gate in &gates {
            assert_eq!(*gate.busy.lock().unwrap(), MAX_DECODES);
        }
        drop(turns);
        for gate in &gates {
            assert_eq!(*gate.busy.lock().unwrap(), 0);
        }
    }

    #[test]
    fn a_turn_is_given_only_for_a_tab_that_is_open_and_shown() {
        let gate = Gate::default();
        let wanted = Signals::default();
        for (cancel, hidden) in [(true, false), (false, true)] {
            let unwanted = Signals {
                cancel: cancel.into(),
                hidden: hidden.into(),
            };
            assert!(gate.enter(&unwanted).is_none(), "{cancel} {hidden}");
        }
        let turns = [gate.enter(&wanted), gate.enter(&wanted)];
        assert_eq!(*gate.busy.lock().unwrap(), MAX_DECODES);
        drop(turns);
        assert_eq!(*gate.busy.lock().unwrap(), 0);
    }

    #[test]
    fn a_tab_hidden_before_its_turn_starts_nothing_and_loads_when_shown_again() {
        for name in ["a.png", "a.svg", "a.mp4"] {
            let (_dir, mut app) = app_with(&[name, "b.txt"]);
            let begun = count_work(&mut app);
            without_turns(&mut app, |app| {
                app.set_active(0);
                ensure(app, 0, (80, 40));
                app.set_active(1);
                // Ends only when the worker gives up its place without a turn.
                settle(app, 0);
            });
            assert_eq!(*begun.lock().unwrap(), 0, "{name}");
            app.set_active(0);
            ensure(&mut app, 0, (80, 40));
            settle(&mut app, 0);
            assert_eq!(*begun.lock().unwrap(), 1, "{name}");
            assert!(has_picture(&app, 0), "{name}: {}", message(&app, 0));
        }
    }

    #[test]
    fn a_hidden_svg_is_drawn_for_its_new_zoom_only_when_shown_again() {
        let (_dir, mut app) = app_with(&["a.svg", "b.txt"]);
        let begun = count_work(&mut app);
        app.set_active(0);
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        tab_mut(&mut app, 0).unwrap().set_zoom(Zoom::At(4.0));
        without_turns(&mut app, |app| {
            ensure(app, 0, (80, 40));
            assert!(working(app, 0));
            app.set_active(1);
            settle(app, 0);
        });
        assert_eq!(*begun.lock().unwrap(), 1);
        assert!(has_picture(&app, 0), "the last drawing stays");
        app.set_active(0);
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert_eq!(*begun.lock().unwrap(), 2);
        assert_eq!(placement(&app, 0).unwrap().0.width, 32);
    }

    #[test]
    fn a_waiting_worker_of_a_closed_tab_ends_without_a_turn() {
        for name in ["a.png", "a.svg", "a.mp4"] {
            let (_dir, mut app) = app_with(&["b.txt", name]);
            let begun = count_work(&mut app);
            without_turns(&mut app, |app| {
                ensure(app, 1, (80, 40));
                let job = tab(app, 1).unwrap().job.as_ref().unwrap();
                // The worker's own share goes with the last of what it holds.
                let worker = Arc::downgrade(&job.signals);
                app.close_doc(1);
                let end = Instant::now() + Duration::from_secs(20);
                while worker.strong_count() > 0 {
                    assert!(Instant::now() < end, "{name}: the worker still waits");
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            assert_eq!(*begun.lock().unwrap(), 0, "{name}");
        }
    }

    /// Pictures as wide as their file has bytes. Each decode says that it began, waits for one
    /// `go` and gives up when it was cancelled by then.
    fn held_decodes(app: &mut App) -> (Receiver<()>, Sender<()>) {
        let (tell, began) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let (tell, wait) = (Mutex::new(tell), Mutex::new(wait));
        decode_with(app, move |ask| {
            let _ = tell.lock().unwrap().send(());
            let _ = wait.lock().unwrap().recv();
            if ask.cancel.load(Ordering::SeqCst) {
                return Err(MediaError::Cancelled);
            }
            Ok(image((ask.bytes.len() as u32, 4), (4, 4), 1))
        });
        (began, go)
    }

    /// One read of tab 0 that `meanwhile` happens to while it decodes.
    fn load_while(
        app: &mut App,
        (began, go): &(Receiver<()>, Sender<()>),
        meanwhile: impl FnOnce(&mut App),
    ) {
        ensure(app, 0, (80, 40));
        began.recv_timeout(Duration::from_secs(20)).unwrap();
        meanwhile(app);
        go.send(()).unwrap();
        settle(app, 0);
    }

    fn rewrite(app: &mut App, text: &str) {
        std::fs::write(app.docs[0].path.clone().unwrap(), text).unwrap();
        recheck(app, 0);
    }

    fn shown_width(app: &App) -> Option<u32> {
        Some(tab(app, 0)?.picture()?.own.0)
    }

    #[test]
    fn a_picture_that_keeps_changing_is_shown_with_pauses_and_ends_with_its_last_content() {
        for name in ["a.png", "a.svg"] {
            let (_dir, mut app) = app_with(&[name]);
            let held = held_decodes(&mut app);
            load_while(&mut app, &held, |app| rewrite(app, "22"));
            assert_eq!(shown_width(&app), None, "{name}: overtaken once");
            load_while(&mut app, &held, |app| rewrite(app, "333"));
            assert_eq!(shown_width(&app), Some(2), "{name}: the newest one read");
            // Far away, so the test does not depend on how fast it runs.
            let later = Instant::now() + Duration::from_secs(3600);
            let pause = tab_mut(&mut app, 0).unwrap().retry_at.replace(later);
            assert!(pause.is_some(), "{name}: the next read does not wait");
            for text in ["4444", "55555"] {
                rewrite(&mut app, text);
                ensure(&mut app, 0, (80, 40));
                assert_eq!(started(&app), 2, "{name}: a read in the pause");
            }
            app.dirty = false;
            tick(&mut app, later);
            assert!(app.dirty, "{name}: a frame is drawn for the next read");
            load_while(&mut app, &held, |_| {});
            assert_eq!(shown_width(&app), Some(5), "{name}");
            ensure(&mut app, 0, (80, 40));
            assert_eq!((started(&app), working(&app, 0)), (3, false), "{name}");
            // A single change after that is read at once again.
            rewrite(&mut app, "666666");
            load_while(&mut app, &held, |_| {});
            assert_eq!(shown_width(&app), Some(6), "{name}");
        }
    }

    #[test]
    fn a_picture_deleted_while_it_is_read_is_not_shown_although_the_file_is_back() {
        let (_dir, mut app) = app_with(&["a.png"]);
        let held = held_decodes(&mut app);
        load_while(&mut app, &held, |app| rewrite(app, "22"));
        load_while(&mut app, &held, |app| {
            std::fs::remove_file(app.docs[0].path.clone().unwrap()).unwrap();
            recheck(app, 0);
            assert_eq!(app.docs[0].disk_state, DiskState::DeletedOnDisk);
            rewrite(app, "4444");
        });
        assert_eq!(shown_width(&app), None);
        load_while(&mut app, &held, |_| {});
        assert_eq!(shown_width(&app), Some(4));
        assert_eq!(app.docs[0].disk_state, DiskState::InSync);
    }

    #[test]
    fn hidden_tabs_give_their_pixels_back_and_a_closed_tab_leaves_nothing() {
        let (_dir, mut app) = app_with(&["a.png", "b.gif"]);
        decode_with(&mut app, |_| Ok(image((4, 4), (4, 4), 3)));
        set_budget(&mut app, 4 * 4 * 4 * 3);
        app.set_active(0);
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert!(has_picture(&app, 0));
        app.set_active(1);
        ensure(&mut app, 1, (80, 40));
        settle(&mut app, 1);
        assert_eq!((has_picture(&app, 0), has_picture(&app, 1)), (false, true));
        let now = Instant::now() + Duration::from_secs(1);
        tick(&mut app, now);
        assert_eq!(frame(&app, 1), 1);
        assert_eq!(kept_tabs(&app), 2);
        app.close_doc(0);
        assert_eq!(kept_tabs(&app), 1);
    }

    /// Gives tab `i` the answer `out` of a read, as its worker would.
    fn answer(app: &mut App, i: usize, out: Out) {
        let doc = app.docs[i].id();
        let path = app.docs[i].path.clone().unwrap();
        let tab = tab_mut(app, i).unwrap();
        tab.load = false;
        tab.job = Some(Job {
            id: u64::MAX,
            render: None,
            before: (0, 0),
            stale: false,
            gone: false,
            signals: Arc::default(),
        });
        let job = u64::MAX;
        app.media
            .tx
            .send(Answer {
                doc,
                job,
                path,
                out,
            })
            .unwrap();
    }

    /// A drop fails the reads of a place before the place says that it is not connected.
    #[test]
    fn a_read_without_a_connection_is_tried_again_after_a_pause() {
        let (_dir, mut app) = app_with(&["a.png"]);
        decode_with(&mut app, |_| Ok(image((4, 4), (4, 4), 1)));
        assert!(crate::place_jobs::connected(&app, PlaceId::LOCAL));
        answer(&mut app, 0, Out::Failed(Failure::NotConnected));
        tick(&mut app, Instant::now());
        assert_eq!(message(&app, 0), app.t("media.not_connected"));
        ensure(&mut app, 0, (80, 40));
        assert_eq!(started(&app), 0, "no read before the pause is over");
        app.dirty = false;
        tick(&mut app, Instant::now() + RETRY);
        assert!(app.dirty, "a frame is drawn for the next try");
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert!(has_picture(&app, 0));
    }

    #[test]
    fn a_read_is_tried_again_also_while_nobody_sees_the_window() {
        let (_dir, mut app) = app_with(&["a.png"]);
        answer(&mut app, 0, Out::Failed(Failure::NotConnected));
        app.media.window_unseen = true;
        tick(&mut app, Instant::now());
        assert_eq!(message(&app, 0), app.t("media.not_connected"));
        app.dirty = false;
        tick(&mut app, Instant::now() + RETRY);
        assert!(app.dirty, "a frame is drawn for the next try");
    }

    #[test]
    fn reload_does_not_wait_for_the_pause_after_a_lost_connection() {
        let (_dir, mut app) = app_with(&["a.png"]);
        decode_with(&mut app, |_| Ok(image((4, 4), (4, 4), 1)));
        answer(&mut app, 0, Out::Failed(Failure::NotConnected));
        tick(&mut app, Instant::now());
        reload(&mut app, 0);
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        assert!(has_picture(&app, 0));
    }

    #[test]
    fn a_link_that_stays_down_is_not_read_and_not_drawn_again_and_again() {
        let (dir, mut app) = app_with(&[]);
        let ssh = app.places.test_add("bob@devbox");
        crate::place_jobs::open_at(&mut app, ssh, dir.path().join("a.png"), false);
        let i = app.active;
        answer(&mut app, i, Out::Failed(Failure::NotConnected));
        tick(&mut app, Instant::now());
        let later = Instant::now() + RETRY;
        tick(&mut app, later);
        ensure(&mut app, i, (80, 40));
        assert_eq!(started(&app), 0);
        assert_eq!(message(&app, i), app.t("media.not_connected"));
        app.dirty = false;
        tick(&mut app, later + RETRY);
        assert!(!app.dirty, "nothing changed on the screen");
        assert!(tab(&app, i).unwrap().load, "read once the link is back");
    }

    #[test]
    fn a_picture_without_permission_says_so_in_the_language_of_the_interface() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, mut app) = app_with(&["a.png"]);
        app.settings.language = crate::i18n::Lang::Vi;
        let path = app.docs[0].path.clone().unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&path).is_ok() {
            return; // root reads it all the same
        }
        ensure(&mut app, 0, (80, 40));
        settle(&mut app, 0);
        let error = app.tf("doc.permission_denied", &[("path", &path.display())]);
        assert!(!error.contains("permission denied"), "{error}");
        let want = app.tf("media.failed", &[("error", &error)]);
        assert_eq!(message(&app, 0), want);
    }

    #[test]
    fn a_release_over_a_picture_ends_the_text_selection_begun_before_it() {
        let (_dir, mut app) = app_with(&["a.txt", "a.png"]);
        decode_with(&mut app, |_| Ok(image((4, 4), (4, 4), 1)));
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let mut show = |app: &mut App, i: usize| {
            app.set_active(i);
            t.draw(|f| crate::ui::render(f, app)).unwrap();
            app.layout.editor
        };
        let mouse = |app: &mut App, kind: MouseEventKind, at: Rect| {
            app.handle_mouse(MouseEvent {
                kind,
                column: at.x + at.width / 2,
                row: at.y,
                modifiers: KeyModifiers::NONE,
            });
        };
        let (down, up) = (
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        );
        let at = show(&mut app, 0);
        mouse(&mut app, down, at);
        assert!(app.dragging);
        let at = show(&mut app, 1);
        mouse(&mut app, up, at);
        assert!(!app.dragging);
        // The same the other way round: a pan begun over the picture.
        mouse(&mut app, down, at);
        assert!(app.media.drag.is_some());
        let at = show(&mut app, 0);
        mouse(&mut app, up, at);
        assert!(app.media.drag.is_none());
    }

    #[test]
    fn a_small_picture_is_centred_at_its_own_size() {
        let (off, size) = geometry((10, 6), (100, 50), Zoom::Fit, (0, 0));
        assert_eq!((off, size), ((45, 22), (10, 6)));
    }

    #[test]
    fn a_large_picture_is_fitted_with_its_aspect_ratio() {
        let (off, size) = geometry((1000, 500), (100, 100), Zoom::Fit, (0, 0));
        assert_eq!((off, size), ((0, 25), (100, 50)));
    }

    #[test]
    fn a_pan_stops_at_the_edges_of_the_picture() {
        for pan in [(i32::MAX, i32::MAX), (i32::MIN, i32::MIN)] {
            let (off, size) = geometry((101, 7), (50, 20), Zoom::At(1.0), pan);
            assert_eq!(size, (101, 7));
            assert_eq!(off.0, if pan.0 > 0 { 0 } else { -51 });
            assert_eq!(off.1, 6, "it fits this way: centred");
        }
    }

    #[test]
    fn an_empty_area_and_the_largest_zoom_stay_in_range() {
        assert_eq!(geometry((9, 9), (0, 0), Zoom::Fit, (0, 0)).1, (1, 1));
        let (_, size) = geometry((32_767, 32_767), (10, 10), Zoom::At(16.0), (5, 5));
        assert_eq!(size, (524_272, 524_272));
    }

    #[test]
    fn a_launch_of_a_closed_tab_starts_no_player() {
        let (_dir, mut app) = app_with(&["a.mp4"]);
        let cancel = Arc::new(AtomicBool::new(false));
        tab_mut(&mut app, 0).unwrap().launch = Some(Launch {
            cancel: cancel.clone(),
        });
        let path = app.docs[0].path.clone().unwrap();
        let file = At::new(PlaceId::LOCAL, path).local().unwrap();
        app.close_doc(0);
        let store = Store::at(Vec::new());
        let player = |_: &LocalPath| -> Result<Opener, LaunchError> { panic!("a player started") };
        let r = start_player(Source::Local(file), &store, &player, &cancel);
        assert!(matches!(r, Err(Trouble::Cancelled)));
    }

    #[test]
    fn the_exit_waits_only_for_workers_that_may_run_a_program() {
        for (file, waited_for) in [("a.png", 0), ("a.svg", 1)] {
            let (_dir, mut app) = app_with(&[file]);
            let (entered, inside) = mpsc::channel();
            let (go, wait) = mpsc::channel::<()>();
            let (entered, wait) = (Mutex::new(entered), Mutex::new(wait));
            decode_with(&mut app, move |_| {
                entered.lock().unwrap().send(()).unwrap();
                let _ = wait.lock().unwrap().recv();
                Err(MediaError::Cancelled)
            });
            ensure(&mut app, 0, (80, 40));
            inside.recv_timeout(Duration::from_secs(20)).unwrap();
            let running = Arc::strong_count(&app.media.children) - 1;
            drop(go);
            assert_eq!(running, waited_for, "{file}");
        }
    }

    #[test]
    fn lengths_read_like_a_player() {
        for (secs, want) in [(0, "0:00"), (83, "1:23"), (3723, "1:02:03")] {
            assert_eq!(length_text(Duration::from_secs(secs)), want);
        }
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        for (n, want) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1536, "1.5 KB"),
            (412 * 1024, "412 KB"),
            (1024 * 1024, "1.0 MB"),
            (u64::MAX, "16777216 TB"),
        ] {
            assert_eq!(size_text(n), want);
        }
    }
}
