//! Pictures and video covers for the editor's media tab: raster images decoded here, SVG drawn
//! in a child process, a video's first frame through the ffmpeg already on the machine. Every
//! input is untrusted: sizes are checked before memory is reserved, and every helper process is
//! bounded in time, memory and output. All calls block, so they belong on a worker thread.

mod error;
mod kind;
mod launch;
mod raster;
mod svg;
mod video;

use std::sync::Arc;
use std::time::Duration;

pub use error::MediaError;
pub use kind::{Kind, kind_of};
pub use raster::{MAX_IMAGE_FILE, decode_image};
pub use svg::{MAX_SVG_FILE, render_svg, svg_child_if_asked};
pub use video::{Cover, Tools, video_cover, video_cover_with};

/// One picture: straight-alpha RGBA, row by row, `width * height * 4` bytes.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// How long an animation shows it; zero for a still picture.
    pub delay: Duration,
}

#[derive(Clone, Debug)]
pub struct Image {
    /// A fixed name such as "PNG", never text from the file.
    pub format: &'static str,
    /// The picture's own size; for an SVG 0 x 0 when it has none worth showing.
    pub width: u32,
    pub height: u32,
    /// At least one; more than one is an animation that plays in a loop.
    pub frames: Vec<Frame>,
    /// The animation was over the limits: only its first frame is here.
    pub truncated: bool,
}
