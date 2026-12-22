# Plan — media preview

Data flow: explorer → App::open_path / place_jobs::open_at → media kind by extension → media tab (a View marked as media over an empty read-only document with the path) → a worker loads through WorkspaceFs::read_bytes (images, SVG) or vr_media::video_cover (videos) → ui draws the info line and, in the window, places a picture on PixelBackend; in --tui it writes half blocks.

## Contracts
### vr-window (MP-1) — crates/vr-window/src/picture.rs, re-exported from lib.rs
    /// Straight-alpha RGBA, row-major. rgba.len() == width * height * 4.
    pub struct Picture { /* private: width, height, rgba: Arc<[u8]> */ }
    impl Picture { pub fn new(width: u32, height: u32, rgba: Arc<[u8]>) -> Option<Self>; pub fn width(&self) -> u32; pub fn height(&self) -> u32; }
    #[derive(Clone)] pub struct PlacedPicture {
        pub picture: Arc<Picture>,
        pub area: ratatui::layout::Rect,   // cells; the picture is clipped to it
        pub offset: (i32, i32),            // device px of the drawn picture's top-left from the area's top-left
        pub size: (u32, u32),              // drawn size in device px
        pub checker: Option<(Rgb, Rgb)>,   // squares behind transparent pixels
    }
    impl PixelBackend { pub fn set_pictures(&mut self, pictures: Vec<PlacedPicture>); }
Same value (same Arc pointer and geometry) = no repaint; a change damages only the areas touched. Cells under a popup keep the popup; card borders and gaps stay on top; the cells repaint their text when a picture leaves. Memory is bounded by the visible area, never by size (zoom 1600 %); shrinking reads the source pixels under the visible part once per size (at most 67 Mpx, SEC-MP-2). Averaging when shrinking, bilinear under 200 %, nearest from 200 %.

### vr-media (MP-2) — new crate crates/vr-media, no knowledge of the app
    pub enum Kind { Image, Svg, Video }
    pub fn kind_of(path: &Path) -> Option<Kind>;             // extension, any case
    pub struct Frame { pub width: u32, pub height: u32, pub rgba: Arc<[u8]>, pub delay: Duration }
    pub struct Image { pub format: &'static str, pub width: u32, pub height: u32, pub frames: Vec<Frame> }
    pub fn decode_image(bytes: &[u8]) -> Result<Image, MediaError>;   // blocking: call on a worker
    /// max: the box in device px the drawing is rendered into (aspect kept); width/height = the SVG's own size.
    pub fn render_svg(bytes: &[u8], max: (u32, u32)) -> Result<Image, MediaError>;   // blocking
    pub struct Cover { pub frame: Option<Frame>, pub width: u32, pub height: u32, pub duration: Option<Duration> }
    /// First frame of a local video through the ffmpeg / ffprobe already on the machine. Blocking;
    /// cancel set to true ends and reaps the child processes promptly.
    pub fn video_cover(path: &Path, max: (u32, u32), cancel: &AtomicBool) -> Result<Cover, MediaError>;
    pub enum MediaError { Unsupported, Broken, TooLarge, ToolMissing(&'static str), TimedOut, Cancelled, Io(io::Error) }  // thiserror
Tests give video_cover its programs as an injected path pair (fake scripts); otherwise PATH lookup.

## Tasks
MP-1 (vr-window) and MP-2 (vr-media) share no file. MP-2 owns the root Cargo.toml / Cargo.lock and adds vr-media to vr-ide's dependencies. MP-3 (tab, images, SVG picture, both frontends, save guards) follows; MP-4 (video cover and player link, remote video copy, SVG as text, docs) follows MP-3 because both edit the same files.
One queued cargo check per task, then one batch gate (build + full test), then qc on the built window.

## Reuse
WorkspaceFs::read_bytes, place_jobs::{open_at, run_on} (queueing, late answers), View, Step.next_wake, GridLayout, set_popups / card clipping, the link opener (xdg-open) in links.rs, i18n tables, tests/window/run.sh, vr_core::testutil.

## Risks
Data loss through an empty document saved over a media file (AC-9); a hostile file exhausting memory, or making ffmpeg or the SVG renderer read other files or the network (threat model); left-over ffmpeg processes; UI stalls at large window sizes.

## Contract changes after the threat model (02_threat-model-media.md; these win over the text above)
1. render_svg(bytes: &[u8], max: (u32, u32), program: &Path, cancel: &AtomicBool) -> Result<Image, MediaError>; pub fn svg_child_if_asked() -> Option<i32>, called first in vr-ide's main (MP-3 wires it).
2. Image gains pub truncated: bool.
3. New in vr-core (MP-5): pub fn open_regular(path: &Path) -> io::Result<File> — O_NONBLOCK | O_CLOEXEC, links followed, fstat; not a regular file = ErrorKind::InvalidInput. vr-media uses it and maps InvalidInput to Unsupported; it does not define its own.
4. New WorkspaceFs::read_media(&self, path: &Path, max: u64, allow_outside: bool) -> Result<(Vec<u8>, Seen), DocError> plus the PlaceFs method read_media(&self, at: &At, max: u64, allow_outside: bool) (MP-5): local = open_regular, size checked by fstat before any read, read capped at max + 1, links followed; server = existing read with the "link leads outside" question kept, limit min(max, MAX_FILE). Too large = Io(FileTooLarge).
5. The media tab loads on its own worker for both places, never through place_jobs::run_on for LOCAL (MP-3).
6. links.rs opener takes the target as OsStr and an absolute program path (MP-4).
7. vr-media also exports MAX_IMAGE_FILE, MAX_SVG_FILE, Tools (injected program paths) and video_cover_with (video_cover with given Tools). An SVG whose own size is unknown or under 1 px reports 0 x 0: callers do not show a size.
8. ffprobe also asks stream_side_data=rotation; a cover turned by ±90° has width and height swapped for the box and for the shown size (SEC-MP-6 list updated).
