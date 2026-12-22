//! Raster pictures, decoded in this process: every size is checked before memory is reserved for
//! the pixels, and a decoder that panics is an answer like any other.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::codecs::bmp::BmpDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::ico::IcoDecoder;
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::Orientation;
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageError, ImageFormat, Limits,
};

use crate::launch::RUN_TIME;
use crate::{Frame, Image, MediaError};

mod container;

/// The largest picture file worth reading.
pub const MAX_IMAGE_FILE: u64 = 64 << 20;

const MAX_SIDE: u64 = 32_767;
const MAX_PIXELS: u64 = 67_108_864;
/// Decoded bytes of one picture, or of all frames of an animation.
const MAX_BYTES: u64 = 256 << 20;
const MAX_ALLOC: u64 = 512 << 20;
const MAX_FRAMES: usize = 2_000;
/// A shorter delay means "as fast as possible" in old files; browsers show those at this pace.
const SHORTEST_DELAY: Duration = Duration::from_millis(20);
const DEFAULT_DELAY: Duration = Duration::from_millis(100);

/// Decodes a PNG, JPEG, GIF, WebP, BMP or ICO, told apart by its bytes. Blocking.
pub fn decode_image(bytes: &[u8]) -> Result<Image, MediaError> {
    contain(|| decode(bytes))
}

/// A panic in a decoder says the same as an error: the file is damaged.
fn contain<T>(work: impl FnOnce() -> Result<T, MediaError>) -> Result<T, MediaError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(MediaError::Broken))
}

fn decode(bytes: &[u8]) -> Result<Image, MediaError> {
    if bytes.len() as u64 > MAX_IMAGE_FILE {
        return Err(MediaError::TooLarge);
    }
    let format = image::guess_format(bytes).map_err(|_| MediaError::Unsupported)?;
    check_claimed_size(format, bytes)?;
    let input = Cursor::new(bytes);
    match format {
        ImageFormat::Png => png("PNG", bytes),
        ImageFormat::Jpeg => {
            let input = Cursor::new(container::jpeg_picture(bytes)?);
            still("JPEG", JpegDecoder::new(input))
        }
        ImageFormat::Bmp => still("BMP", BmpDecoder::new(input)),
        ImageFormat::Ico => match container::shown_icon(bytes) {
            // `IcoDecoder` would decode this one without any limit.
            Some(icon) if icon.starts_with(container::PNG_SIGNATURE) => png("ICO", icon),
            _ => still("ICO", IcoDecoder::new(input)),
        },
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(input).map_err(reason)?;
            check_output(&decoder)?;
            // The canvas is taken from this first; the rest is for one frame, which may claim to
            // be larger than the canvas.
            let limits = limits(decoder.total_bytes() + MAX_BYTES);
            decoder.set_limits(limits).map_err(reason)?;
            animation("GIF", decoder.into_frames(), Instant::now() + RUN_TIME)
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(input).map_err(reason)?;
            if decoder.has_animation() {
                check_output(&decoder)?;
                animation("WebP", decoder.into_frames(), Instant::now() + RUN_TIME)
            } else {
                let turn = container::webp_exif(bytes).and_then(Orientation::from_exif_chunk);
                turned("WebP", decoder, turn)
            }
        }
        _ => Err(MediaError::Unsupported),
    }
}

fn png(format: &'static str, bytes: &[u8]) -> Result<Image, MediaError> {
    let input = Cursor::new(container::png_picture(bytes));
    // Its limits must be there from the start: a later `set_limits` does not reach the decoder
    // inside.
    still(format, PngDecoder::with_limits(input, limits(MAX_ALLOC)))
}

fn limits(max_alloc: u64) -> Limits {
    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(MAX_SIDE as u32);
    limits.max_image_height = Some(MAX_SIDE as u32);
    limits.max_alloc = Some(max_alloc);
    limits
}

fn reason(e: ImageError) -> MediaError {
    match e {
        ImageError::Limits(_) => MediaError::TooLarge,
        ImageError::Unsupported(_) => MediaError::Unsupported,
        _ => MediaError::Broken,
    }
}

fn check_size(width: u64, height: u64) -> Result<(), MediaError> {
    if width == 0 || height == 0 {
        return Err(MediaError::Broken);
    }
    if width > MAX_SIDE || height > MAX_SIDE || width * height > MAX_PIXELS {
        return Err(MediaError::TooLarge);
    }
    Ok(())
}

/// Several decoders ignore the allocation limit, so this check is the one that counts.
fn check_output(decoder: &impl ImageDecoder) -> Result<(), MediaError> {
    let (width, height) = decoder.dimensions();
    check_size(width.into(), height.into())?;
    if decoder.total_bytes() > MAX_BYTES {
        return Err(MediaError::TooLarge);
    }
    Ok(())
}

fn still(
    format: &'static str,
    decoder: Result<impl ImageDecoder, ImageError>,
) -> Result<Image, MediaError> {
    let mut decoder = decoder.map_err(reason)?;
    let turn = decoder.orientation().ok();
    turned(format, decoder, turn)
}

fn turned(
    format: &'static str,
    decoder: impl ImageDecoder,
    turn: Option<Orientation>,
) -> Result<Image, MediaError> {
    check_output(&decoder)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(reason)?;
    picture.apply_orientation(turn.unwrap_or(Orientation::NoTransforms));
    let frame = frame(picture.into_rgba8(), Duration::ZERO);
    Ok(Image {
        format,
        width: frame.width,
        height: frame.height,
        frames: vec![frame],
        truncated: false,
    })
}

/// The decoders hand out fully composed frames. A file that breaks off after its first frame
/// plays the frames it has; one that goes over a limit or the deadline is its first frame.
fn animation(
    format: &'static str,
    source: Frames<'_>,
    deadline: Instant,
) -> Result<Image, MediaError> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut bytes = 0;
    let mut truncated = false;
    for next in source {
        let next = match next {
            Ok(next) => Some(next),
            Err(e) if frames.is_empty() => return Err(reason(e)),
            Err(ImageError::Limits(_)) => None,
            Err(_) => break,
        };
        let next = next.filter(|next| {
            bytes += next.buffer().len() as u64;
            let in_time = frames.is_empty() || Instant::now() < deadline;
            in_time && frames.len() < MAX_FRAMES && bytes <= MAX_BYTES
        });
        let Some(next) = next else {
            truncated = true;
            frames.truncate(1);
            break;
        };
        let delay = Duration::from(next.delay());
        let delay = if delay < SHORTEST_DELAY {
            DEFAULT_DELAY
        } else {
            delay
        };
        frames.push(frame(next.into_buffer(), delay));
    }
    let first = frames.first().ok_or(MediaError::Broken)?;
    Ok(Image {
        format,
        width: first.width,
        height: first.height,
        frames,
        truncated,
    })
}

fn frame(pixels: image::RgbaImage, delay: Duration) -> Frame {
    let (width, height) = pixels.dimensions();
    Frame {
        width,
        height,
        rgba: Arc::from(pixels.into_raw()),
        delay,
    }
}

/// Refuses the sizes a header claims before any decoder sees the file.
pub(crate) fn check_claimed_size(format: ImageFormat, bytes: &[u8]) -> Result<(), MediaError> {
    if format == ImageFormat::WebP {
        return container::check_webp(bytes);
    }
    match claimed_size(format, bytes) {
        Some((width, height)) => check_size(width, height),
        // The header is cut short or odd, or the format has no fixed place for the size: the
        // decoder says what is wrong, or its own numbers are checked.
        None => Ok(()),
    }
}

fn claimed_size(format: ImageFormat, bytes: &[u8]) -> Option<(u64, u64)> {
    let two = |at: usize| Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    let four = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    match format {
        ImageFormat::Png => {
            if bytes.get(12..16)? != b"IHDR" {
                return None;
            }
            let side = |at: usize| Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?));
            Some((side(16)?.into(), side(20)?.into()))
        }
        ImageFormat::Gif => Some((two(6)?.into(), two(8)?.into())),
        ImageFormat::Bmp => dib_size(bytes.get(14..)?),
        ImageFormat::Ico => (0..usize::from(two(4)?))
            .filter_map(|n| {
                let entry = bytes.get(four(6 + n * 16 + 12)? as usize..)?;
                if entry.starts_with(container::PNG_SIGNATURE) {
                    return claimed_size(ImageFormat::Png, entry);
                }
                // The height covers the picture and its mask.
                dib_size(entry).map(|(width, height)| (width, height / 2))
            })
            .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1))),
        _ => None,
    }
}

/// Width and height of a Windows bitmap header, if its length is one the decoder knows. A negative
/// height means top-down rows.
fn dib_size(header: &[u8]) -> Option<(u64, u64)> {
    let two = |at: usize| Some(u16::from_le_bytes(*header.get(at..)?.first_chunk()?));
    let four = |at: usize| Some(i32::from_le_bytes(*header.get(at..)?.first_chunk()?));
    let side = |at: usize| Some(u64::from(four(at)?.unsigned_abs()));
    match four(0)? {
        12 => Some((two(4)?.into(), two(6)?.into())),
        40 | 52 | 56 | 108 | 124 => Some((side(4)?, side(8)?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
