//! SVG drawings. Nothing bounds the time or memory one can take, and running out of either ends
//! the process, so this program is started again as a child that only draws: the SVG on its
//! stdin, the size and the pixels on its stdout.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::ImageFormat;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{
    self, FontResolver, ImageHrefResolver, ImageKind, Options, Tree, fontdb, roxmltree,
};

use crate::launch::{Job, RUN_TIME, run};
use crate::raster::check_claimed_size;
use crate::{Frame, Image, MediaError};

/// The largest SVG file worth reading.
pub const MAX_SVG_FILE: u64 = 8 << 20;

const MAX_SIDE: u32 = 4096;
const MAX_OWN_SIDE: f32 = 1_000_000.0;
const MEMORY: u64 = 2 << 30;
const CPU_SECONDS: u64 = 10;

/// The child's only argument, followed by the box as `<width>x<height>`.
const CHILD_ARG: &str = "--vr-media-svg-child=";
/// Four little-endian u32: the drawn width and height, then the SVG's own (0 = none to show).
const HEADER: usize = 16;
const EXIT_BROKEN: i32 = 2;
const EXIT_TOO_LARGE: i32 = 3;

struct Drawing {
    size: (u32, u32),
    own: (u32, u32),
    rgba: Vec<u8>,
}

/// Draws the SVG as large as fits into `max` (device pixels, at most 4096 a side), keeping its
/// proportions. `program` must be one that calls [`svg_child_if_asked`] first, for vr-ide its
/// own `/proc/self/exe`. Blocking, at most 10 s.
pub fn render_svg(
    bytes: &[u8],
    max: (u32, u32),
    program: &Path,
    cancel: &AtomicBool,
) -> Result<Image, MediaError> {
    if bytes.len() as u64 > MAX_SVG_FILE {
        return Err(MediaError::TooLarge);
    }
    let (max_width, max_height) = (max.0.clamp(1, MAX_SIDE), max.1.clamp(1, MAX_SIDE));
    let stdin = rustix::fs::memfd_create("vr-media-svg", rustix::fs::MemfdFlags::CLOEXEC)
        .map_err(std::io::Error::from)?;
    let mut stdin = File::from(stdin);
    stdin.write_all(bytes)?;
    stdin.rewind()?;
    let job = Job {
        program,
        args: &[format!("{CHILD_ARG}{max_width}x{max_height}")],
        stdin,
        memory: MEMORY,
        cpu_seconds: Some(CPU_SECONDS),
        max_stdout: HEADER + max_width as usize * max_height as usize * 4,
        deadline: Instant::now() + RUN_TIME,
    };
    let done = run(job, cancel)?;
    if done.status.signal() == Some(libc::SIGXCPU) {
        return Err(MediaError::TimedOut);
    }
    match done.status.code() {
        Some(0) => read_answer(&done.stdout, (max_width, max_height)),
        Some(EXIT_TOO_LARGE) => Err(MediaError::TooLarge),
        _ => Err(MediaError::Broken),
    }
}

/// The child may have been taken over by the file it drew: only an answer of exactly the
/// expected form counts.
fn read_answer(answer: &[u8], max: (u32, u32)) -> Result<Image, MediaError> {
    let (header, rgba) = answer
        .split_first_chunk::<HEADER>()
        .ok_or(MediaError::Broken)?;
    let number = |n: usize| {
        let at = n * 4;
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    let (width, height) = (number(0), number(1));
    if !(1..=max.0).contains(&width)
        || !(1..=max.1).contains(&height)
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err(MediaError::Broken);
    }
    let own = (number(2), number(3));
    let largest = MAX_OWN_SIDE as u32;
    let own = if (1..=largest).contains(&own.0) && (1..=largest).contains(&own.1) {
        own
    } else {
        (0, 0)
    };
    Ok(Image {
        format: "SVG",
        width: own.0,
        height: own.1,
        frames: vec![Frame {
            width,
            height,
            rgba: Arc::from(rgba),
            delay: Duration::ZERO,
        }],
        truncated: false,
    })
}

/// The exit code when this process was started by [`render_svg`], after it has done its whole
/// job; `None` for every other start. `main` calls it before anything else runs.
pub fn svg_child_if_asked() -> Option<i32> {
    let arg = std::env::args_os().nth(1)?;
    let size = arg.to_str()?.strip_prefix(CHILD_ARG)?;
    std::panic::set_hook(Box::new(|_| {}));
    let drawn = std::panic::catch_unwind(|| {
        let (width, height) = size.split_once('x').ok_or(MediaError::Broken)?;
        let side = |s: &str| s.parse::<u32>().map_err(|_| MediaError::Broken);
        answer((side(width)?, side(height)?))
    });
    Some(match drawn {
        Ok(Ok(())) => 0,
        Ok(Err(MediaError::TooLarge)) => EXIT_TOO_LARGE,
        _ => EXIT_BROKEN,
    })
}

fn answer(max: (u32, u32)) -> Result<(), MediaError> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_SVG_FILE + 1)
        .read_to_end(&mut bytes)?;
    let drawing = draw(&bytes, max)?;
    let mut out = std::io::stdout().lock();
    for n in [drawing.size.0, drawing.size.1, drawing.own.0, drawing.own.1] {
        out.write_all(&n.to_le_bytes())?;
    }
    out.write_all(&drawing.rgba)?;
    out.flush()?;
    Ok(())
}

fn draw(bytes: &[u8], max: (u32, u32)) -> Result<Drawing, MediaError> {
    // Not `Tree::from_data`: it unpacks gzip without a limit.
    let text = std::str::from_utf8(bytes).map_err(|_| MediaError::Broken)?;
    let embedded_too_large = AtomicBool::new(false);
    let tree = parse(text, &embedded_too_large)?;
    if embedded_too_large.into_inner() {
        return Err(MediaError::TooLarge);
    }
    let own = tree.size();
    if own.width() > MAX_OWN_SIDE || own.height() > MAX_OWN_SIDE {
        return Err(MediaError::TooLarge);
    }
    let size = fit_drawing((own.width(), own.height()), max);
    let mut pixels = Pixmap::new(size.0, size.1).ok_or(MediaError::TooLarge)?;
    let scale = Transform::from_scale(size.0 as f32 / own.width(), size.1 as f32 / own.height());
    resvg::render(&tree, scale, &mut pixels.as_mut());
    let shown = if own.width() >= 1.0 && own.height() >= 1.0 {
        (own.width().round() as u32, own.height().round() as u32)
    } else {
        (0, 0)
    };
    Ok(Drawing {
        size,
        own: shown,
        rgba: straight_alpha(pixels),
    })
}

/// The largest size of the same proportions inside `max`, at least one pixel a side.
fn fit_drawing(own: (f32, f32), max: (u32, u32)) -> (u32, u32) {
    let (max_width, max_height) = (max.0.clamp(1, MAX_SIDE), max.1.clamp(1, MAX_SIDE));
    let (width, height) = (f64::from(own.0), f64::from(own.1));
    let scale = (f64::from(max_width) / width).min(f64::from(max_height) / height);
    (
        ((width * scale).round() as u32).clamp(1, max_width),
        ((height * scale).round() as u32).clamp(1, max_height),
    )
}

fn straight_alpha(pixels: Pixmap) -> Vec<u8> {
    let mut rgba = pixels.take();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for colour in &mut pixel[..3] {
                *colour = ((u32::from(*colour) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    rgba
}

fn parse(text: &str, embedded_too_large: &AtomicBool) -> Result<Tree, MediaError> {
    // The same reading as `Tree::from_str`, with the root element in sight.
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let xml =
        roxmltree::Document::parse_with_options(text, options).map_err(|_| MediaError::Broken)?;
    if empty_view_box(xml.root_element().attribute("viewBox")) {
        return Err(MediaError::Broken);
    }
    Tree::from_xmltree(&xml, &closed_options(embedded_too_large)).map_err(|e| match e {
        usvg::Error::ElementsLimitReached
        | usvg::Error::ParsingFailed(roxmltree::Error::NodesLimitReached) => MediaError::TooLarge,
        _ => MediaError::Broken,
    })
}

/// usvg falls back to a made-up size for a view box without an area, which by the SVG rules
/// shows nothing.
fn empty_view_box(view_box: Option<&str>) -> bool {
    let sides = view_box.unwrap_or_default();
    sides
        .split([' ', ',', '\t', '\r', '\n'])
        .filter(|s| !s.is_empty())
        .skip(2)
        .take(2)
        .any(|s| s.parse::<f64>().is_ok_and(|n| n <= 0.0))
}

/// Options that reach nothing outside the drawing but the installed fonts, and those only when
/// it has text. The defaults open every local path an `<image>` names.
fn closed_options(embedded_too_large: &AtomicBool) -> Options<'_> {
    let fonts_loaded = AtomicBool::new(false);
    let choose = FontResolver::default_font_selector();
    Options {
        resources_dir: None,
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, _| {
                let format = image::guess_format(&data).ok()?;
                let kind = match (mime, format) {
                    ("image/png", ImageFormat::Png) => ImageKind::PNG,
                    ("image/jpeg" | "image/jpg", ImageFormat::Jpeg) => ImageKind::JPEG,
                    ("image/gif", ImageFormat::Gif) => ImageKind::GIF,
                    ("image/webp", ImageFormat::WebP) => ImageKind::WEBP,
                    _ => return None,
                };
                if let Err(MediaError::TooLarge) = check_claimed_size(format, &data) {
                    embedded_too_large.store(true, Ordering::Relaxed);
                    return None;
                }
                Some(kind(data))
            }),
            resolve_string: Box::new(|_, _| None),
        },
        font_resolver: FontResolver {
            select_font: Box::new(move |font, fonts| {
                if !fonts_loaded.swap(true, Ordering::Relaxed) {
                    Arc::make_mut(fonts).load_system_fonts();
                }
                // Text without its font is drawn in another one, not left out.
                choose(font, fonts).or_else(|| any_font(fonts))
            }),
            select_fallback: FontResolver::default_fallback_selector(),
        },
        ..Options::default()
    }
}

fn any_font(fonts: &fontdb::Database) -> Option<fontdb::ID> {
    let upright = |f: &&fontdb::FaceInfo| {
        f.style == fontdb::Style::Normal && f.weight == fontdb::Weight::NORMAL
    };
    let face = fonts.faces().find(upright).or_else(|| fonts.faces().next());
    face.map(|f| f.id)
}

#[cfg(test)]
mod tests;
