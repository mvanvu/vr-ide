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

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use vr_core::place::{At, PlaceId};
use vr_core::{DiskState, DocError, Document};
use vr_fs::{PlaceFs, Seen};
use vr_media::{Image, Kind, MediaError};
use vr_remote::fs::{FsFailure, doc_failure};

use crate::app::{App, Focus};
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

/// The media tabs of the window and their workers.
pub struct Media {
    /// By document id: tab indices move, ids do not.
    tabs: BTreeMap<u64, Tab>,
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    gate: Arc<Gate>,
    decode: Arc<Decode>,
    budget: usize,
    /// Counts drawn frames of media tabs: the order hidden tabs give their pixels back in.
    clock: u64,
    next_job: u64,
    /// The last cell of a pan by mouse.
    pub(crate) drag: Option<(u16, u16)>,
    /// The picture of the last frame, for the window to draw over its cells.
    pub(crate) placed: Option<Placed>,
}

impl Default for Media {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Media {
            tabs: BTreeMap::new(),
            tx,
            rx,
            gate: Arc::default(),
            decode: Arc::new(decode),
            budget: MAX_PIXELS,
            clock: 0,
            next_job: 0,
            drag: None,
            placed: None,
        }
    }
}

/// Lets [`MAX_DECODES`] workers decode at once; a slow read holds no turn.
#[derive(Default)]
struct Gate {
    busy: Mutex<usize>,
    free: Condvar,
}

struct Turn<'a>(&'a Gate);

impl Gate {
    fn enter(&self) -> Turn<'_> {
        let mut busy = self.busy.lock().unwrap_or_else(|p| p.into_inner());
        while *busy >= MAX_DECODES {
            busy = self.free.wait(busy).unwrap_or_else(|p| p.into_inner());
        }
        *busy += 1;
        Turn(self)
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

/// Where the last frame put its picture: `offset` and `size` in device pixels of the window.
#[derive(Clone)]
pub struct Placed {
    pub pixels: Pixels,
    pub area: Rect,
    pub offset: (i32, i32),
    pub size: (u32, u32),
    /// The two colours behind transparent pixels.
    pub checker: Option<((u8, u8, u8), (u8, u8, u8))>,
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
    Picture(Shown),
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
    cancel: Arc<AtomicBool>,
}

/// A closed tab's worker has nobody to answer.
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(crate) struct Tab {
    pub(crate) kind: Kind,
    /// The file must be read, as soon as the tab is drawn.
    load: bool,
    /// `load` waits until then. Set by an answer, never by the state of the link: a read can fail
    /// before the place reports the drop, or after it is back.
    retry_at: Option<Instant>,
    job: Option<Job>,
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
}

impl Tab {
    fn new(kind: Kind, size: Option<u64>, allow_outside: bool) -> Tab {
        Tab {
            kind,
            load: true,
            retry_at: None,
            job: None,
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
        }
    }

    fn picture(&self) -> Option<&Shown> {
        match &self.body {
            Body::Picture(s) => Some(s),
            _ => None,
        }
    }

    /// Reads the file again at the next frame that shows the tab.
    fn read_again(&mut self) {
        self.load = true;
        self.retry_at = None;
        if let Some(job) = &mut self.job {
            job.stale = true;
            job.cancel.store(true, Ordering::SeqCst);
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
    let doc = Document::from_bytes(path, Vec::new(), 0).map(|mut doc| {
        doc.read_only = true;
        app.media
            .tabs
            .insert(doc.id(), Tab::new(kind, size, allow_outside));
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
    if let Some(tab) = tab_mut(app, i) {
        tab.allow_outside = true;
        reload(app, i);
    }
}

/// The open file of tab `i` was opened again: a tab that shows why there is no picture tries
/// again (and asks again about a link that leads outside).
pub(crate) fn opened_again(app: &mut App, i: usize) {
    if tab(app, i).is_some_and(|t| t.job.is_none() && matches!(t.body, Body::Failed(_))) {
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
            *tab = Tab::new(kind, tab.size, tab.allow_outside);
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
    app.docs[i].set_disk_state(state);
    app.dirty = true;
    if gone {
        // A read begun before the deletion must not clear the mark: its answer is dropped.
        if let Some(tab) = tab_mut(app, i).filter(|t| t.job.is_some()) {
            tab.read_again();
        }
        if before != state && !quiet {
            let name = name(app, i);
            let place = app.views[i].place;
            let text = crate::remote::lifecycle::kept_notice(app, place, &name, true);
            app.warn(text);
        }
        return;
    }
    if let Some(tab) = tab_mut(app, i) {
        tab.read_again();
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
    app.warn(text);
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
    Cancelled,
    Failed(Failure),
    /// The link's target.
    Outside(Vec<u8>),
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
    cancel: &AtomicBool,
) -> Out {
    let (bytes, read): (Arc<[u8]>, _) = match work {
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
    let turn = gate.enter();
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
    if tab.kind == Kind::Video || area.0 == 0 || area.1 == 0 {
        return;
    }
    let max = tab.svg_box();
    if let Some(job) = &tab.job {
        if job.render.is_some_and(|asked| asked != max) {
            job.cancel.store(true, Ordering::SeqCst);
        }
        return;
    }
    let work = if tab.load {
        let Some(fs) = fs.filter(|_| connected) else {
            // `load` stays set: the first frame after the reconnect reads it.
            if tab.picture().is_none() {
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
        Work::Read {
            fs,
            at: At::new(place, path.clone()),
            max: if tab.kind == Kind::Svg {
                vr_media::MAX_SVG_FILE
            } else {
                vr_media::MAX_IMAGE_FILE
            },
            allow_outside: tab.allow_outside,
            known: tab.seen.clone().filter(|_| tab.picture().is_some()),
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
    let cancel = Arc::new(AtomicBool::new(false));
    let kind = tab.kind;
    let before = std::mem::replace(&mut tab.rendered, max);
    tab.job = Some(Job {
        id,
        render: matches!(work, Work::Render(_)).then_some(max),
        before,
        stale: false,
        cancel: cancel.clone(),
    });
    let (tx, gate, decode) = (
        app.media.tx.clone(),
        app.media.gate.clone(),
        app.media.decode.clone(),
    );
    let spawned = std::thread::Builder::new()
        .name("vr-media".into())
        .spawn(move || {
            let out = std::panic::catch_unwind(AssertUnwindSafe(|| {
                run(work, kind, max, &gate, &*decode, &cancel)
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
        if tab.picture().is_none() {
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
        return;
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
            if !(keep && tab.picture().is_some()) {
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
                crate::place_jobs::ask_outside(app, place, &a.path, &target);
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
    while let Ok(a) = app.media.rx.try_recv() {
        apply(app, a);
    }
    let Some(tab) = visible(app).and_then(|i| tab_mut(app, i)) else {
        return;
    };
    // Taken, so a link that is still down is not drawn again and again.
    if tab.retry_at.take_if(|at| *at <= now).is_some() {
        app.dirty = true;
        return;
    }
    if tab.next_frame.is_some_and(|at| at > now) {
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

/// When the shown animation needs its next frame; `None` for a still picture or a hidden tab.
pub(crate) fn next_wake(app: &App, now: Instant) -> Option<Duration> {
    let tab = tab(app, visible(app)?)?;
    tab.picture().filter(|s| s.frames.len() > 1)?;
    Some(tab.next_frame?.saturating_duration_since(now))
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
pub(crate) fn placement(app: &App, i: usize) -> Option<(Pixels, (i32, i32), (u32, u32))> {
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
    let text = match &tab.body {
        Body::Picture(_) => "",
        Body::Empty => app.t("media.loading"),
        Body::Failed(f) => match f {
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
        },
    };
    text.to_string()
}

/// `1920 × 1080 · PNG · 412 KB · 63 %`; of a file without a picture, its size when known.
pub(crate) fn info(app: &App, i: usize) -> String {
    let Some(tab) = tab(app, i) else {
        return String::new();
    };
    let mut parts = Vec::new();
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

/// The keys of a picture with the focus; true when used.
pub(crate) fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    let Some(i) = active(app).filter(|_| app.focus == Focus::Editor) else {
        return false;
    };
    let (w, h) = cell_px(app);
    let (dx, dy) = (4 * w as i32, 2 * h as i32);
    // `+` needs shift on most keyboards.
    let typed = (key.modifiers - KeyModifiers::SHIFT).is_empty();
    let plain = key.modifiers.is_empty();
    let Some(tab) = tab_mut(app, i).filter(|t| t.kind != Kind::Video) else {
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

/// The wheel zooms and a drag pans in the editor area of a media tab; true when the event was
/// the tab's (nothing reaches the empty document under it).
pub(crate) fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    // A release that ends no pan ends a text selection begun before this tab came up.
    if ev.kind == MouseEventKind::Up(MouseButton::Left) && app.media.drag.take().is_none() {
        return false;
    }
    let Some(i) = active(app) else {
        return false;
    };
    let inside = app.layout.editor.contains((ev.column, ev.row).into());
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
            cancel: Arc::default(),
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
