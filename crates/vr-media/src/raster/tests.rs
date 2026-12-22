use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageEncoder, Rgba, RgbaImage};

use super::*;

/// Records the largest single allocation of each thread, so a test sees only its own.
struct Recording;

thread_local! {
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call goes to the system allocator unchanged; the thread local is a plain cell
// without a destructor, so using it here never allocates.
unsafe impl GlobalAlloc for Recording {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(layout.size())));
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(layout.size())));
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(size)));
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static RECORDING: Recording = Recording;

fn decode_and_largest(bytes: &[u8]) -> (Result<Image, MediaError>, usize) {
    LARGEST.set(0);
    let result = decode_image(bytes);
    (result, LARGEST.get())
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Left half red, right half blue.
fn halves(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _| {
        Rgba(if x < width / 2 { RED } else { BLUE })
    })
}

fn encoded(format: ImageFormat, picture: &RgbaImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let picture = DynamicImage::from(picture.clone());
    let picture = match format {
        ImageFormat::Jpeg => picture.to_rgb8().into(),
        _ => picture,
    };
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let at = (y * frame.width + x) as usize * 4;
    frame.rgba[at..at + 4].try_into().unwrap()
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 40)
}

fn png_chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    let mut crc = u32::MAX;
    for &byte in &out[4..] {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
    out
}

fn png_header(width: u32, height: u32, bits: u8) -> Vec<u8> {
    let mut head = [width.to_be_bytes(), height.to_be_bytes()].concat();
    head.extend([bits, 6, 0, 0, 0]);
    [b"\x89PNG\r\n\x1a\n".to_vec(), png_chunk(b"IHDR", &head)].concat()
}

fn dib_header(width: i32, height: i32) -> Vec<u8> {
    let mut out = 40_u32.to_le_bytes().to_vec();
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend([1, 0, 24, 0]);
    out.resize(40, 0);
    out
}

fn bmp_header(width: i32, height: i32) -> Vec<u8> {
    let mut out = b"BM".to_vec();
    out.extend([0; 8]);
    out.extend(54_u32.to_le_bytes());
    out.extend(dib_header(width, height));
    out
}

fn gif_header(width: u16, height: u16) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    // Four colours: red, blue, black, black.
    out.extend([0x81, 0, 0]);
    out.extend([255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0]);
    out
}

/// One frame of `width` pixels in a row, at column `x`; `data` is its compressed form.
fn gif_frame(x: u16, width: u16, hundredths: u16, data: [u8; 2]) -> Vec<u8> {
    let mut out = vec![0x21, 0xf9, 4, 4];
    out.extend(hundredths.to_le_bytes());
    out.extend([0, 0, 0x2c]);
    for n in [x, 0, width, 1] {
        out.extend(n.to_le_bytes());
    }
    out.extend([0, 2, 2, data[0], data[1], 0]);
    out
}

const ONE_RED: [u8; 2] = [0x44, 0x01];
const ONE_BLUE: [u8; 2] = [0x4c, 0x01];
const TWO_RED: [u8; 2] = [0x04, 0x0a];

fn gif(width: u16, height: u16, frames: usize) -> Vec<u8> {
    let mut out = gif_header(width, height);
    out.extend(gif_frame(0, 1, 0, ONE_RED).repeat(frames));
    out.push(0x3b);
    out
}

fn ico_of(entry: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
    out.extend((entry.len() as u32).to_le_bytes());
    out.extend(22_u32.to_le_bytes());
    out.extend_from_slice(entry);
    out
}

fn riff(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (name, data) in chunks {
        body.extend_from_slice(*name);
        body.extend((data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn three_bytes(n: u32) -> [u8; 3] {
    let b = n.to_le_bytes();
    [b[0], b[1], b[2]]
}

fn vp8x(flags: u8, width: u32, height: u32) -> (&'static [u8; 4], Vec<u8>) {
    let mut data = vec![flags, 0, 0, 0];
    data.extend(three_bytes(width - 1));
    data.extend(three_bytes(height - 1));
    (b"VP8X", data)
}

/// A 4 x 1 animation: a 2 x 1 red frame on the left, then a 2 x 1 blue one on the right.
fn webp_animation() -> Vec<u8> {
    let frame = |x: u32, millis: u32, colour: [u8; 4]| {
        let still = encoded(
            ImageFormat::WebP,
            &RgbaImage::from_pixel(2, 1, Rgba(colour)),
        );
        let mut data = Vec::new();
        for n in [x / 2, 0, 1, 0, millis] {
            data.extend(three_bytes(n));
        }
        data.push(0);
        data.extend_from_slice(&still[12..]);
        (b"ANMF", data)
    };
    riff(&[
        vp8x(0x12, 4, 1),
        (b"ANIM", vec![0; 6]),
        frame(0, 0, RED),
        frame(2, 50, BLUE),
    ])
}

fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let picture = halves(16, 8);
    vec![
        ("PNG", encoded(ImageFormat::Png, &picture)),
        ("JPEG", encoded(ImageFormat::Jpeg, &picture)),
        ("GIF", encoded(ImageFormat::Gif, &picture)),
        ("WebP", encoded(ImageFormat::WebP, &picture)),
        ("BMP", encoded(ImageFormat::Bmp, &picture)),
        ("ICO", encoded(ImageFormat::Ico, &picture)),
    ]
}

#[test]
fn every_format_is_recognised_by_its_bytes_and_shows_its_pixels() {
    for (format, bytes) in samples() {
        let image = decode_image(&bytes).unwrap_or_else(|e| panic!("{format}: {e}"));
        assert_eq!(image.format, format);
        assert_eq!((image.width, image.height), (16, 8), "{format}");
        assert!(!image.truncated);
        let [frame] = &image.frames[..] else {
            panic!("{format}: {} frames", image.frames.len())
        };
        assert_eq!(frame.rgba.len(), 16 * 8 * 4, "{format}");
        assert!(close(pixel(frame, 2, 4), RED), "{format}");
        assert!(close(pixel(frame, 13, 4), BLUE), "{format}");
    }
}

#[test]
fn other_content_is_unsupported() {
    for bytes in [
        &b""[..],
        b"<svg/>",
        b"II*\0\x08\0\0\0",
        b"\x7fELF",
        b"P6 1 1 255 abc",
    ] {
        assert!(matches!(decode_image(bytes), Err(MediaError::Unsupported)));
    }
}

#[test]
fn a_header_that_claims_too_much_is_refused_before_any_large_allocation() {
    let cases = [
        ("png side", png_header(32_768, 1, 8)),
        ("png square", png_header(65_535, 65_535, 8)),
        ("png overflow", png_header(0x7fff_ffff, 0x7fff_ffff, 8)),
        ("png pixels", png_header(16_384, 8_192, 8)),
        (
            "png 16 bit bytes",
            [png_header(8_192, 8_192, 16), png_chunk(b"IDAT", &[0; 8])].concat(),
        ),
        ("bmp side", bmp_header(32_768, 1)),
        ("bmp square", bmp_header(65_535, -65_535)),
        ("bmp overflow", bmp_header(i32::MAX, i32::MIN)),
        ("gif side", gif_header(1, 32_768)),
        ("gif square", gif_header(65_535, 65_535)),
        ("webp side", riff(&[vp8x(0, 32_768, 1)])),
        ("webp square", riff(&[vp8x(0, 65_535, 65_535)])),
        ("webp overflow", riff(&[vp8x(0, 1 << 24, 1 << 24)])),
        (
            "webp lossless",
            riff(&[(b"VP8L", vec![0x2f, 0xff, 0xff, 0xff, 0x0f])]),
        ),
        (
            "webp lossy",
            riff(&[(
                b"VP8 ",
                vec![0, 0, 0, 0x9d, 1, 0x2a, 0xff, 0x3f, 0xff, 0x3f],
            )]),
        ),
        ("ico side", ico_of(&dib_header(32_768, 2))),
        ("ico square", ico_of(&png_header(65_535, 65_535, 8))),
        ("ico overflow", ico_of(&dib_header(i32::MAX, i32::MAX))),
    ];
    for (name, bytes) in cases {
        let (result, largest) = decode_and_largest(&bytes);
        assert!(
            matches!(result, Err(MediaError::TooLarge)),
            "{name}: {result:?}"
        );
        assert!(
            largest < 4 << 20,
            "{name}: allocated {largest} bytes at once"
        );
    }
}

#[test]
fn a_file_over_the_limit_is_not_decoded() {
    let bytes = vec![0; MAX_IMAGE_FILE as usize + 1];
    assert!(matches!(decode_image(&bytes), Err(MediaError::TooLarge)));
}

#[test]
fn jpeg_orientation_is_applied() {
    let mut jpeg = Vec::new();
    let picture = DynamicImage::from(halves(16, 8)).to_rgb8();
    JpegEncoder::new_with_quality(&mut jpeg, 95)
        .write_image(&picture, 16, 8, image::ExtendedColorType::Rgb8)
        .unwrap();
    // Orientation 6: the viewer turns the stored picture a quarter to the right.
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut turned = jpeg[..2].to_vec();
    turned.extend([0xff, 0xe1]);
    turned.extend((exif.len() as u16 + 2).to_be_bytes());
    turned.extend(exif);
    turned.extend_from_slice(&jpeg[2..]);

    let image = decode_image(&turned).unwrap();
    assert_eq!((image.width, image.height), (8, 16));
    let frame = &image.frames[0];
    assert_eq!((frame.width, frame.height), (8, 16));
    assert!(close(pixel(frame, 4, 2), RED), "the left side is on top");
    assert!(close(pixel(frame, 4, 13), BLUE));
}

#[test]
fn gif_frames_are_composed_and_a_zero_delay_is_slowed_down() {
    let mut bytes = gif_header(2, 1);
    bytes.extend(gif_frame(0, 2, 0, TWO_RED));
    bytes.extend(gif_frame(1, 1, 5, ONE_BLUE));
    bytes.push(0x3b);
    let image = decode_image(&bytes).unwrap();
    let frames: Vec<_> = image
        .frames
        .iter()
        .map(|f| (f.rgba.to_vec(), f.delay.as_millis()))
        .collect();
    assert_eq!(
        frames,
        [
            ([RED, RED].concat(), 100),
            // The second frame holds only its right pixel; the left one stays.
            ([RED, BLUE].concat(), 50),
        ]
    );
}

#[test]
fn webp_frames_are_composed() {
    let image = decode_image(&webp_animation()).unwrap();
    assert_eq!((image.format, image.width, image.height), ("WebP", 4, 1));
    assert_eq!(image.frames.len(), 2);
    assert_eq!(image.frames[0].delay, DEFAULT_DELAY);
    assert_eq!(image.frames[1].delay, Duration::from_millis(50));
    assert_eq!(pixel(&image.frames[0], 0, 0), RED);
    assert_eq!(pixel(&image.frames[0], 3, 0)[3], 0, "not drawn yet");
    assert_eq!(
        image.frames[1].rgba.to_vec(),
        [RED, RED, BLUE, BLUE].concat()
    );
}

#[test]
fn an_animation_over_the_limits_is_its_first_frame() {
    let all = decode_image(&gif(1, 1, MAX_FRAMES)).unwrap();
    assert_eq!((all.frames.len(), all.truncated), (MAX_FRAMES, false));

    let (result, largest) = decode_and_largest(&gif(1, 1, 100_000));
    let many = result.unwrap();
    assert_eq!((many.frames.len(), many.truncated), (1, true));
    assert!(largest < 1 << 20, "{largest}");

    // Four frames of 4100 x 4100 pixels are just over 256 MiB.
    let large = decode_image(&gif(4_100, 4_100, 4)).unwrap();
    assert_eq!((large.frames.len(), large.truncated), (1, true));
    assert_eq!((large.width, large.height), (4_100, 4_100));
}

#[test]
fn an_animation_that_breaks_off_plays_what_it_has() {
    let bytes = gif(1, 1, 3);
    let image = decode_image(&bytes[..bytes.len() - 10]).unwrap();
    assert_eq!((image.frames.len(), image.truncated), (2, false));
}

#[test]
fn damaged_files_of_every_format_only_answer() {
    let mut all = samples();
    all.push(("GIF", gif(2, 1, 3)));
    all.push(("WebP", webp_animation()));
    for (format, bytes) in all {
        let look = |bytes: &[u8]| {
            if let Ok(image) = decode_image(bytes) {
                for f in &image.frames {
                    let expected = u64::from(f.width) * u64::from(f.height) * 4;
                    assert_eq!(f.rgba.len() as u64, expected, "{format}");
                }
            }
        };
        for end in 0..bytes.len() {
            look(&bytes[..end]);
        }
        for at in 0..bytes.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut bad = bytes.clone();
                bad[at] ^= flip;
                look(&bad);
            }
        }
    }
}

#[test]
fn a_panicking_decoder_means_a_damaged_file() {
    let result = contain(|| -> Result<Image, MediaError> { panic!("decoder bug") });
    assert!(matches!(result, Err(MediaError::Broken)));
}
