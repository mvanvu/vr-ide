use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Svg,
    Video,
}

/// What the file name's extension (any case) says; the content is not looked at.
pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => Some(Kind::Image),
        "svg" => Some(Kind::Svg),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" => Some(Kind::Video),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_decides_in_any_case() {
        let kind = |name: &str| kind_of(Path::new(name));
        for name in [
            "a.png", "a.JPG", "a.jpeg", "a.Gif", "a.webp", "a.bmp", "a.ico",
        ] {
            assert_eq!(kind(name), Some(Kind::Image), "{name}");
        }
        assert_eq!(kind("dir.png/logo.SVG"), Some(Kind::Svg));
        for name in ["a.mp4", "a.M4V", "a.mov", "a.webm", "a.MKV", "a.avi"] {
            assert_eq!(kind(name), Some(Kind::Video), "{name}");
        }
        for name in ["a.ts", "png", ".png", "a.png.txt", "a.svgz", "a", ""] {
            assert_eq!(kind(name), None, "{name}");
        }
    }
}
