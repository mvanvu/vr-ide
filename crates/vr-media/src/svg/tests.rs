use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

use image::{DynamicImage, Rgba, RgbaImage};

use super::*;

/// Only a drawing that waits for something outside itself takes this long.
const HANG_GUARD: Duration = Duration::from_secs(120);

const RED: [u8; 4] = [255, 0, 0, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn svg(attributes: &str, content: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attributes}>{content}</svg>"#
    )
}

/// Ten units square, drawn one to one.
fn small(content: &str) -> String {
    svg(r#"width="10" height="10""#, content)
}

fn drawn(text: &str) -> Drawing {
    draw(text.as_bytes(), (10, 10)).unwrap()
}

fn pixel(drawing: &Drawing, x: u32, y: u32) -> [u8; 4] {
    let at = (y * drawing.size.0 + x) as usize * 4;
    drawing.rgba[at..at + 4].try_into().unwrap()
}

fn is_blank(drawing: &Drawing) -> bool {
    drawing.rgba.iter().all(|&b| b == 0)
}

fn encoded(format: ImageFormat) -> Vec<u8> {
    let picture = DynamicImage::from(RgbaImage::from_pixel(10, 10, Rgba(RED)));
    let picture = match format {
        ImageFormat::Jpeg => picture.to_rgb8().into(),
        _ => picture,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// An `<image>` over the whole drawing. Percent-encoding needs no base64 encoder here.
fn image(href: &str) -> String {
    small(&format!(
        r#"<image width="10" height="10" xlink:href="{href}"/>"#
    ))
}

fn data_url(mime: &str, data: &[u8]) -> String {
    let data: String = data.iter().map(|b| format!("%{b:02X}")).collect();
    format!("data:{mime},{data}")
}

#[test]
fn a_drawing_fills_the_box_and_keeps_its_proportions() {
    let text = svg(
        r#"viewBox="0 0 20 10""#,
        r#"<rect width="10" height="10" fill="red"/>"#,
    );
    let drawing = draw(text.as_bytes(), (100, 100)).unwrap();
    assert_eq!(drawing.size, (100, 50));
    assert_eq!(drawing.own, (20, 10));
    assert_eq!(drawing.rgba.len(), 100 * 50 * 4);
    assert_eq!(pixel(&drawing, 0, 0), RED);
    assert_eq!(pixel(&drawing, 49, 49), RED);
    assert_eq!(pixel(&drawing, 50, 0), CLEAR);
}

#[test]
fn colours_are_not_multiplied_by_their_alpha() {
    let drawing = drawn(&small(
        r##"<rect width="10" height="10" fill="#ff8000" fill-opacity="0.5"/>"##,
    ));
    let [r, g, b, a] = pixel(&drawing, 5, 5);
    assert!(a.abs_diff(128) <= 1, "{a}");
    assert!(r == 255 && g.abs_diff(128) <= 2 && b == 0, "{r} {g} {b}");
}

#[test]
fn the_drawn_size_stays_inside_the_box() {
    assert_eq!(fit_drawing((20.0, 10.0), (100, 100)), (100, 50));
    assert_eq!(fit_drawing((10.0, 20.0), (100, 100)), (50, 100));
    assert_eq!(fit_drawing((1e6, 1e-3), (100, 100)), (100, 1));
    assert_eq!(fit_drawing((1.0, 1.0), (0, 0)), (1, 1));
    assert_eq!(fit_drawing((1.0, 1.0), (u32::MAX, u32::MAX)), (4096, 4096));
}

#[test]
fn an_image_that_names_a_file_or_an_address_is_not_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("red.png");
    std::fs::write(&picture, encoded(ImageFormat::Png)).unwrap();
    let fifo = dir.path().join("fifo.png");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();

    let up = "../".repeat(std::env::current_dir().unwrap().components().count());
    let picture = picture.display();
    let relative = format!("{up}{}", picture.to_string().trim_start_matches('/'));
    assert!(Path::new(&relative).is_file());
    for href in [
        picture.to_string(),
        relative,
        format!("file://{picture}"),
        fifo.display().to_string(),
        format!("file://{}", fifo.display()),
        format!("http://{address}/red.png"),
    ] {
        let (tx, rx) = mpsc::channel();
        let text = image(&href);
        thread::spawn(move || tx.send(is_blank(&drawn(&text))));
        assert_eq!(rx.recv_timeout(HANG_GUARD), Ok(true), "{href}");
    }
    let asked = listener.accept().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(asked, Err(std::io::ErrorKind::WouldBlock));
}

#[test]
fn an_embedded_picture_is_drawn_when_its_type_and_bytes_agree() {
    let formats = [
        ("image/png", ImageFormat::Png),
        ("image/jpeg", ImageFormat::Jpeg),
        ("image/gif", ImageFormat::Gif),
        ("image/webp", ImageFormat::WebP),
    ];
    for (mime, format) in formats {
        let drawing = drawn(&image(&data_url(mime, &encoded(format))));
        let [r, g, b, a] = pixel(&drawing, 5, 5);
        assert!(r > 240 && g < 15 && b < 15 && a == 255, "{mime}");
    }
    let png = encoded(ImageFormat::Png);
    let inner = small(r#"<rect width="10" height="10" fill="red"/>"#);
    for (mime, data) in [
        ("image/jpeg", &png[..]),
        ("text/plain", &png),
        ("image/bmp", &encoded(ImageFormat::Bmp)),
        ("image/svg+xml", inner.as_bytes()),
        ("text/plain", inner.as_bytes()),
        ("image/png", inner.as_bytes()),
        ("image/png", b"\x1f\x8b\x08"),
    ] {
        let drawing = drawn(&image(&data_url(mime, data)));
        assert!(is_blank(&drawing), "{mime}");
    }
}

#[test]
fn an_embedded_picture_that_claims_too_much_is_refused() {
    let mut png = encoded(ImageFormat::Png);
    png[16..20].copy_from_slice(&50_000_u32.to_be_bytes());
    png[20..24].copy_from_slice(&50_000_u32.to_be_bytes());
    let r = draw(image(&data_url("image/png", &png)).as_bytes(), (10, 10));
    assert!(matches!(r, Err(MediaError::TooLarge)));
}

#[test]
fn packed_or_damaged_text_is_broken() {
    let good = small("");
    for bytes in [
        &b"\x1f\x8b\x08\x00\x00\x00\x00\x00"[..],
        b"",
        b"\xff\xfe<svg/>",
        b"<html/>",
        &good.as_bytes()[..good.len() - 3],
    ] {
        assert!(matches!(draw(bytes, (10, 10)), Err(MediaError::Broken)));
    }
}

#[test]
fn a_document_type_is_allowed_but_names_no_file() {
    let body = small(r#"<rect width="10" height="10" fill="red"/>"#);
    let public = format!(
        r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">{body}"#
    );
    assert_eq!(pixel(&drawn(&public), 5, 5), RED);

    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret");
    std::fs::write(&secret, r#"<rect width="10" height="10" fill="red"/>"#).unwrap();
    let entity = format!(
        r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file://{}">]>{}"#,
        secret.display(),
        small("&x;")
    );
    match draw(entity.as_bytes(), (10, 10)) {
        Ok(drawing) => assert!(is_blank(&drawing)),
        Err(e) => assert!(matches!(e, MediaError::Broken), "{e}"),
    }
}

#[test]
fn fonts_are_loaded_only_for_text() {
    let faces = |content: &str| {
        let tree = parse(&small(content), &AtomicBool::new(false)).unwrap();
        tree.fontdb().len()
    };
    assert_eq!(faces(r#"<rect width="10" height="10"/>"#), 0);
    let mut installed = fontdb::Database::new();
    installed.load_system_fonts();
    let text = r#"<text y="9" font-family="No Such Font">A</text>"#;
    assert_eq!(faces(text), installed.len());
    if installed.is_empty() {
        println!("skipped: no fonts are installed");
        return;
    }
    assert!(!is_blank(&drawn(&small(text))), "drawn in another font");
}

#[test]
fn a_size_that_makes_no_sense_is_refused() {
    let r = |attributes: &str| {
        let text = svg(attributes, r#"<rect width="1" height="1"/>"#);
        draw(text.as_bytes(), (10, 10)).map(|d| (d.size, d.own))
    };
    assert!(matches!(
        r(r#"width="1e30" height="10""#),
        Err(MediaError::TooLarge)
    ));
    for attributes in [
        r#"viewBox="0 0 0 0""#,
        r#"width="10" height="10" viewBox="0,0,0,5""#,
        r#"viewBox="0 0 -5 5""#,
        r#"width="0" height="10""#,
    ] {
        assert!(
            matches!(r(attributes), Err(MediaError::Broken)),
            "{attributes}"
        );
    }
    // Drawn, but its own size is not worth showing.
    let tiny = r(r#"width="0.5" height="0.5""#);
    assert!(matches!(tiny, Ok(((10, 10), (0, 0)))));
}

fn answer_of(numbers: [u32; 4], pixels: usize) -> Vec<u8> {
    let mut out: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
    out.resize(HEADER + pixels, 7);
    out
}

#[test]
fn only_an_answer_of_the_exact_form_counts() {
    let read = |answer: Vec<u8>| read_answer(&answer, (4, 3));
    let image = read(answer_of([4, 3, 40, 30], 48)).unwrap();
    assert_eq!((image.width, image.height), (40, 30));
    let frame = &image.frames[0];
    assert_eq!((frame.width, frame.height), (4, 3));
    assert_eq!(frame.rgba[..], [7; 48]);
    // An own size out of its range is not shown.
    for own in [[0, 30], [40, 0], [1_000_001, 1], [1, u32::MAX]] {
        let image = read(answer_of([4, 3, own[0], own[1]], 48)).unwrap();
        assert_eq!((image.width, image.height), (0, 0));
    }
    for (size, pixels) in [
        ([4, 3], 47),
        ([4, 3], 49),
        ([5, 2], 40),
        ([2, 4], 32),
        ([0, 3], 0),
        ([4, 0], 0),
        ([u32::MAX, u32::MAX], 4),
    ] {
        let r = read(answer_of([size[0], size[1], 40, 30], pixels));
        assert!(matches!(r, Err(MediaError::Broken)), "{size:?} {pixels}");
    }
    assert!(matches!(read(vec![0; HEADER - 1]), Err(MediaError::Broken)));
}

#[test]
fn a_file_over_the_limit_starts_no_child() {
    let bytes = vec![b' '; MAX_SVG_FILE as usize + 1];
    // Starting this program would answer `Io`.
    let none = Path::new("/nonexistent/program");
    let r = render_svg(&bytes, (10, 10), none, &AtomicBool::new(false));
    assert!(matches!(r, Err(MediaError::TooLarge)));
    let r = render_svg(b"<svg/>", (10, 10), none, &AtomicBool::new(false));
    assert!(matches!(r, Err(MediaError::Io(_))));
}
