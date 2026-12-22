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

/// A lossy picture of 16 383 x 16 383, cut after its size.
fn huge_lossy() -> (&'static [u8; 4], Vec<u8>) {
    let data = vec![0, 0, 0, 0x9d, 1, 0x2a, 0xff, 0x3f, 0xff, 0x3f];
    (b"VP8 ", data)
}

/// A lossy picture of 2 x 2 red pixels.
#[rustfmt::skip]
const RED_LOSSY: [u8; 48] = [
    0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00, 0x02, 0x00,
    0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03, 0xb0, 0x00,
    0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff,
    0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
];

/// A lossless picture of 1 x 1, cut after its size.
fn small_lossless() -> (&'static [u8; 4], Vec<u8>) {
    (b"VP8L", vec![0x2f, 0, 0, 0, 0, 0])
}

fn anmf(chunks: &[(&[u8; 4], Vec<u8>)]) -> (&'static [u8; 4], Vec<u8>) {
    let mut data = vec![0; 16];
    data.extend_from_slice(&riff(chunks)[12..]);
    (b"ANMF", data)
}

/// A 1 x 1 animation of these frames.
fn animated(frames: &[(&'static [u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut chunks = vec![vp8x(2, 1, 1), (b"ANIM", vec![0; 6])];
    chunks.extend_from_slice(frames);
    riff(&chunks)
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

/// The first frame has an odd size and no padding byte, where the decoder looks for the next one.
fn unpadded_second_frame() -> Vec<u8> {
    let (name, mut data) = anmf(&[small_lossless()]);
    data.push(0);
    let mut out = animated(&[(name, data)]);
    out.pop();
    out.extend_from_slice(&riff(&[anmf(&[huge_lossy()])])[12..]);
    out
}

/// A Windows bitmap as it stands in an ICO, 32 bits a pixel.
fn dib_icon(side: u8, bgra: [u8; 4]) -> Vec<u8> {
    let mut out = dib_header(side.into(), i32::from(side) * 2);
    out[14] = 32;
    out.extend(bgra.repeat(usize::from(side).pow(2)));
    out
}

/// Entries of (side, bits a pixel, content).
fn ico(entries: &[(u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0, entries.len() as u8, 0];
    let mut at = 6 + entries.len() * 16;
    for (side, bits, data) in entries {
        out.extend([*side, *side, 0, 0, 1, 0]);
        out.extend(bits.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += data.len();
    }
    for (_, _, data) in entries {
        out.extend_from_slice(data);
    }
    out
}

/// A zlib stream of `1 + runs * 258` zero bytes, 13 bits for each run.
fn packed_zeros(runs: usize) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let (mut bits, mut count) = (0_u32, 0);
    let mut push = |value: u32, width: u32| {
        bits |= value << count;
        count += width;
        while count >= 8 {
            out.push(bits as u8);
            bits >>= 8;
            count -= 8;
        }
    };
    // One last block with the fixed codes, a zero, then "258 more of the byte before".
    push(0b011, 3);
    push(0b0000_1100, 8);
    for _ in 0..runs {
        push(0b1010_0011, 13);
    }
    // The end code, then enough to fill the last byte.
    push(0, 7);
    push(0, 7);
    let adler = (((1 + runs as u32 * 258) % 65_521) << 16) | 1;
    out.extend(adler.to_be_bytes());
    out
}

/// `png` with a colour profile of that many runs of zeros.
fn with_profile(png: &[u8], runs: usize) -> Vec<u8> {
    let profile = [b"x\0\0".to_vec(), packed_zeros(runs)].concat();
    let (head, rest) = png.split_at(33);
    [head, &png_chunk(b"iCCP", &profile), rest].concat()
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
    let after_alpha = |name: &'static [u8; 4]| {
        animated(&[anmf(&[(b"ALPH", vec![0; 3]), (name, huge_lossy().1)])])
    };
    // The frame's own size, one less: it now ends before the last byte of the picture's size.
    let mut short_frame = after_alpha(b"JUNK");
    short_frame[48] -= 1;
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
        ("webp lossy", riff(&[huge_lossy()])),
        (
            "webp lossy on a small canvas",
            riff(&[vp8x(0, 1, 1), huge_lossy()]),
        ),
        (
            "webp lossless on a small canvas",
            riff(&[vp8x(0, 1, 1), (b"VP8L", vec![0x2f, 0xff, 0xff, 0xff, 0x0f])]),
        ),
        ("webp frame", animated(&[anmf(&[huge_lossy()])])),
        ("webp frame after alpha", after_alpha(b"VP8 ")),
        ("webp unknown name after alpha", after_alpha(b"JUNK")),
        ("webp lossless name after alpha", after_alpha(b"VP8L")),
        ("webp short frame with alpha", short_frame),
        (
            "webp second frame",
            animated(&[anmf(&[small_lossless()]), anmf(&[huge_lossy()])]),
        ),
        ("webp frame without padding", unpadded_second_frame()),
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
fn a_damaged_header_is_not_called_too_large() {
    let small = encoded(ImageFormat::Png, &halves(4, 2));
    // Where the size would stand, both hold numbers over every limit.
    let garbage = [&small[..8], b"nothing a decoder knows"].concat();
    let late_header = [&small[..8], &png_chunk(b"tEXt", &[0xff; 8]), &small[8..]].concat();
    let mut unknown_dib = dib_header(65_535, 65_535);
    unknown_dib[0] = 41;
    let unknown_bmp = [&bmp_header(1, 1)[..14], &unknown_dib].concat();
    for (name, bytes) in [
        ("png garbage", garbage.clone()),
        ("png late header", late_header.clone()),
        ("bmp header length", unknown_bmp),
        ("ico garbage", ico_of(&garbage)),
        ("ico late header", ico_of(&late_header)),
        ("ico header length", ico_of(&unknown_dib)),
    ] {
        let width = decode_image(&bytes).map(|image| image.width);
        let plain = matches!(width, Err(MediaError::Broken | MediaError::Unsupported));
        assert!(plain, "{name}: {width:?}");
    }
}

#[test]
fn a_packed_colour_profile_is_never_unpacked() {
    let png = encoded(ImageFormat::Png, &halves(16, 8));
    let small = with_profile(&png, 1_000);
    let profile = PngDecoder::new(Cursor::new(&small)).unwrap().icc_profile();
    assert_eq!(
        profile.unwrap(),
        Some(vec![0; 258_001]),
        "the sample is valid"
    );

    let bomb = with_profile(&png, (600 << 20) / 258);
    for (format, bytes) in [("ICO", ico_of(&bomb)), ("PNG", bomb)] {
        let (result, largest) = decode_and_largest(&bytes);
        let image = result.unwrap();
        assert_eq!(image.format, format);
        assert_eq!((image.width, image.height), (16, 8), "{format}");
        assert!(close(pixel(&image.frames[0], 2, 4), RED), "{format}");
        assert!(largest < 8 << 20, "{format}: allocated {largest} at once");
    }
}

#[test]
fn an_ico_shows_the_entry_its_decoder_would_choose() {
    let png = |side: u8, bits: u16, colour: [u8; 4]| {
        let picture = RgbaImage::from_pixel(side.into(), side.into(), Rgba(colour));
        (side, bits, encoded(ImageFormat::Png, &picture))
    };
    let green = [0, 255, 0, 255];
    let bitmap = || (3, 32, dib_icon(3, [0, 255, 0, 255]));
    let cases = [
        (vec![png(2, 32, RED), bitmap()], green),
        (vec![bitmap(), png(2, 32, RED)], green),
        (vec![bitmap(), png(4, 32, RED)], RED),
        (vec![png(2, 32, RED), png(4, 8, BLUE)], RED),
        (vec![png(4, 8, BLUE), png(2, 32, RED)], RED),
        (vec![png(3, 32, RED), png(3, 32, BLUE)], BLUE),
        (
            vec![png(3, 32, RED), png(3, 32, BLUE), png(2, 32, BLUE)],
            RED,
        ),
    ];
    for (n, (entries, colour)) in cases.iter().enumerate() {
        let bytes = ico(entries);
        let image = decode_image(&bytes).unwrap();
        assert_eq!(pixel(&image.frames[0], 0, 0), *colour, "case {n}");
        let theirs = IcoDecoder::new(Cursor::new(&bytes)).unwrap();
        let theirs = DynamicImage::from_decoder(theirs).unwrap().into_rgba8();
        assert_eq!(image.frames[0].rgba.to_vec(), theirs.into_raw(), "case {n}");
    }
}

#[test]
fn png_chunks_the_picture_needs_are_kept() {
    let chunks = |names: &[&[u8; 4]]| {
        let mut out = png_header(1, 1, 8);
        for name in names {
            out.extend(png_chunk(name, &[0; 5]));
        }
        out
    };
    let all: [&[u8; 4]; 9] = [
        b"iCCP", b"PLTE", b"tRNS", b"zTXt", b"eXIf", b"acTL", b"IDAT", b"fdAT", b"IEND",
    ];
    let needed: [&[u8; 4]; 5] = [b"PLTE", b"tRNS", b"eXIf", b"IDAT", b"IEND"];
    assert_eq!(container::png_picture(&chunks(&all)), chunks(&needed));
}

#[test]
fn an_exif_size_beyond_the_file_reserves_nothing() {
    let still = encoded(ImageFormat::WebP, &halves(16, 8));
    let picture = (b"VP8L", still[20..].to_vec());
    let claim = b"EXIF\xff\xff\xff\xff";
    let mut at_the_end = riff(&[vp8x(0x18, 16, 8), picture.clone()]);
    at_the_end.extend_from_slice(claim);
    let in_a_frame = riff(&[
        vp8x(0x10, 16, 8),
        picture,
        (b"ANMF", [&[0; 16][..], claim].concat()),
    ]);
    for (name, bytes) in [("at the end", at_the_end), ("in a frame", in_a_frame)] {
        let (result, largest) = decode_and_largest(&bytes);
        let image = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((image.width, image.height), (16, 8), "{name}");
        assert!(largest < 4 << 20, "{name}: allocated {largest} at once");
    }
}

#[test]
fn a_file_over_the_limit_is_not_decoded() {
    let bytes = vec![0; MAX_IMAGE_FILE as usize + 1];
    assert!(matches!(decode_image(&bytes), Err(MediaError::TooLarge)));
}

/// Orientation 6: the viewer turns the stored picture a quarter to the right.
const QUARTER_TURN: &[u8] = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";

fn jpeg_segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let length = (data.len() as u16 + 2).to_be_bytes();
    [&[0xff, marker][..], &length, data].concat()
}

#[test]
fn webp_orientation_is_applied() {
    let still = encoded(ImageFormat::WebP, &halves(16, 8));
    let bytes = riff(&[
        vp8x(0x18, 16, 8),
        (b"VP8L", still[20..].to_vec()),
        (b"EXIF", QUARTER_TURN.to_vec()),
    ]);
    let image = decode_image(&bytes).unwrap();
    assert_eq!((image.width, image.height), (8, 16));
    assert_eq!(
        pixel(&image.frames[0], 4, 2),
        RED,
        "the left side is on top"
    );
    assert_eq!(pixel(&image.frames[0], 4, 13), BLUE);
}

#[test]
fn jpeg_orientation_is_applied() {
    let mut jpeg = Vec::new();
    let picture = DynamicImage::from(halves(16, 8)).to_rgb8();
    JpegEncoder::new_with_quality(&mut jpeg, 95)
        .write_image(&picture, 16, 8, image::ExtendedColorType::Rgb8)
        .unwrap();
    let exif = jpeg_segment(0xe1, &[&b"Exif\0\0"[..], QUARTER_TURN].concat());
    let turned = [&jpeg[..2], &exif, &jpeg[2..]].concat();

    // Everything but the picture and its orientation is left out before the decoder sees it.
    let xmp = [&b"http://ns.adobe.com/xmp/extension/\0"[..], &[7; 41]].concat();
    let noisy = [
        &jpeg[..2],
        &jpeg_segment(0xe1, &xmp),
        &jpeg_segment(0xe2, b"ICC_PROFILE\0\x01\x01"),
        b"stray\xff\0ABC",
        &jpeg_segment(0xe1, &xmp),
        &[0xff, 0, 0xff],
        &exif,
        &jpeg_segment(0xfe, b"a comment"),
        &jpeg[2..],
    ]
    .concat();
    assert_eq!(container::jpeg_picture(&noisy).unwrap(), turned);

    let image = decode_image(&noisy).unwrap();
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
fn webp_frames_with_alpha_play_until_one_without_a_picture() {
    let frame = |chunks: &[(&[u8; 4], Vec<u8>)]| {
        let (name, mut data) = anmf(chunks);
        // 2 x 2 pixels, each one less.
        (data[6], data[9]) = (1, 1);
        (name, data)
    };
    let red = frame(&[
        (b"ALPH", vec![0, 255, 255, 255, 255]),
        (b"VP8 ", RED_LOSSY.to_vec()),
    ]);
    let only_alpha = frame(&[(b"ALPH", vec![0; 8])]);
    let last = anmf(&[small_lossless()]);
    for (frames, shown) in [
        (vec![red.clone(), red.clone()], 2),
        (vec![red, only_alpha, last], 1),
    ] {
        let mut chunks = vec![vp8x(0x12, 2, 2), (b"ANIM", vec![0; 6])];
        chunks.extend(frames);
        let image = decode_image(&riff(&chunks)).unwrap();
        assert_eq!((image.frames.len(), image.truncated), (shown, false));
        assert!(image.frames.iter().all(|f| close(pixel(f, 1, 1), RED)));
    }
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
fn a_gif_frame_larger_than_the_limits_is_not_decoded() {
    let small = gif_frame(0, 1, 0, ONE_RED);
    let mut huge = small.clone();
    // 11 500 x 11 500 pixels on a canvas of one.
    huge[13..17].copy_from_slice(&[0xec, 0x2c, 0xec, 0x2c]);

    let (result, largest) = decode_and_largest(&[gif_header(1, 1), huge.clone()].concat());
    assert!(matches!(result, Err(MediaError::TooLarge)), "{result:?}");
    assert!(largest < 1 << 20, "{largest}");

    let later = [gif_header(1, 1), small.clone(), small, huge].concat();
    let (result, largest) = decode_and_largest(&later);
    let image = result.unwrap();
    assert_eq!((image.frames.len(), image.truncated), (1, true));
    assert!(largest < 1 << 20, "{largest}");
}

#[test]
fn an_animation_past_its_deadline_is_its_first_frame() {
    let bytes = gif(1, 1, 3);
    let play = |deadline: Instant| {
        let decoder = GifDecoder::new(Cursor::new(&bytes)).unwrap();
        let image = animation("GIF", decoder.into_frames(), deadline).unwrap();
        (image.frames.len(), image.truncated)
    };
    let now = Instant::now();
    assert_eq!(play(now), (1, true));
    assert_eq!(play(now + Duration::from_secs(3600)), (3, false));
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

/// A JPEG whose three components share one table: `0` is no difference or the end of a block,
/// `10` and seven bits a first coefficient. `body` is everything from the first scan on.
fn plain_jpeg(frame: u8, width: u16, body: &[u8]) -> Vec<u8> {
    let table = |class: u8| {
        let mut data = [0; 19];
        data[0] = class;
        data[1] = 1;
        data[2] = 1;
        data[18] = 7;
        jpeg_segment(0xc4, &data)
    };
    let [high, low] = width.to_be_bytes();
    let size = [8, 0, 8, high, low, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0];
    [
        &b"\xff\xd8"[..],
        &jpeg_segment(0xdb, &[&[0][..], &[8; 64]].concat()),
        &jpeg_segment(frame, &size),
        &table(0x00),
        &table(0x10),
        body,
    ]
    .concat()
}

/// One scan of one component. The last byte is the end of the frequencies it holds.
fn scan(component: u8, last: u8, coded: &[u8]) -> Vec<u8> {
    let head = jpeg_segment(0xda, &[1, component, 0, 0, last, 0]);
    [&head, coded].concat()
}

#[test]
fn a_jpeg_with_very_many_scans_is_refused() {
    let of = |scans: usize| {
        let body = [&scan(1, 63, &[0]).repeat(scans)[..], b"\xff\xd9"].concat();
        decode_image(&plain_jpeg(0xc0, 64, &body))
    };
    assert_eq!(of(100).unwrap().width, 64);
    assert!(matches!(of(101), Err(MediaError::TooLarge)));
}

#[test]
fn a_jpeg_with_a_scan_for_each_component_decodes_whatever_its_comments_hold() {
    let false_scans = [0xff, 0xda].repeat(200);
    let comment = jpeg_segment(0xfe, &false_scans);
    let profile = jpeg_segment(0xe2, &false_scans);
    // The first coefficient of brightness and red is 100, that of blue 0.
    for (frame, last, bright, blue) in [
        (0xc0, 63, [0xb2, 0x3f], 0x3f),
        (0xc2, 0, [0xb2, 0x7f], 0x7f),
    ] {
        let scans = [
            scan(1, last, &bright),
            scan(2, last, &[blue]),
            scan(3, last, &bright),
        ];
        let [first, second, third] = &scans;
        let plain = [&scans.concat()[..], b"\xff\xd9"].concat();
        let padded = [
            &first[..],
            &comment,
            second,
            &profile,
            third,
            &[0xff, 0, 0xda].repeat(200),
            b"\xff\xd9",
            // Such as the second picture of a phone's photo.
            &false_scans,
        ]
        .concat();
        for body in [plain, padded] {
            let image = decode_image(&plain_jpeg(frame, 8, &body)).unwrap();
            assert_eq!((image.width, image.height), (8, 8));
            let shown = pixel(&image.frames[0], 3, 3);
            assert!(close(shown, [255, 157, 228, 255]), "{frame:x}: {shown:?}");
        }
    }
}

/// An application segment of four bytes. The decoder takes five from it, so that it looks for
/// markers inside the segment behind it.
fn short_app0() -> Vec<u8> {
    jpeg_segment(0xe0, &[0; 4])
}

#[test]
fn scans_hidden_in_a_header_segment_count_as_well() {
    let hidden = jpeg_segment(0xdb, &scan(1, 63, &[0]).repeat(101));
    let body = [&short_app0()[..], &hidden, b"\xff\xd9"].concat();
    let width = decode_image(&plain_jpeg(0xc0, 64, &body)).map(|image| image.width);
    assert!(matches!(width, Err(MediaError::TooLarge)), "{width:?}");
}

#[test]
fn a_short_application_segment_does_not_hide_the_next_one() {
    let scans = [1, 2, 3].map(|component| scan(component, 63, &[0xb2, 0x3f]));
    let jpeg = plain_jpeg(0xc0, 8, &[&scans.concat()[..], b"\xff\xd9"].concat());
    let with_short = [&jpeg[..2], &short_app0(), &jpeg[2..]].concat();
    let shown = |bytes: &[u8]| pixel(&decode_image(bytes).unwrap().frames[0], 3, 3);
    assert_eq!(shown(&with_short), shown(&jpeg));
}

#[test]
fn a_jpeg_with_a_thumbnail_and_restart_markers_decodes() {
    // A restart after every block; the first coefficients are those of the test above.
    let restart = jpeg_segment(0xdd, &[0, 1]);
    for (frame, last, bright, blue) in [
        (0xc0, 63, [0xb2, 0x3f], 0x3f),
        (0xc2, 0, [0xb2, 0x7f], 0x7f),
    ] {
        let twice = |block: &[u8]| [block, b"\xff\xd0", block].concat();
        let scans = [
            scan(1, last, &twice(&bright)),
            scan(2, last, &twice(&[blue])),
            scan(3, last, &twice(&bright)),
        ];
        let body = [&restart[..], &scans.concat(), b"\xff\xd9"].concat();
        let picture = plain_jpeg(frame, 16, &body);
        // The orientation says a quarter turn.
        let exif = [b"Exif\0\0", QUARTER_TURN, &picture].concat();
        let whole = [&picture[..2], &jpeg_segment(0xe1, &exif), &picture[2..]].concat();
        let image = decode_image(&whole).unwrap();
        assert_eq!((image.width, image.height), (8, 16));
        for y in [3, 11] {
            let shown = pixel(&image.frames[0], 3, y);
            assert!(close(shown, [255, 157, 228, 255]), "{frame:x}: {shown:?}");
        }
    }
}
