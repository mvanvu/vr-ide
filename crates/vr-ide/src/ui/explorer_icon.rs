//! The icon before an explorer file name: which bundled glyph a file gets. The codepoints are
//! those of the window's icon font (`vr_window::icons`); the terminal draws a coloured dot
//! unless the setting asks for glyphs.

const RUST: char = '\u{e68b}';
const C: char = '\u{e649}';
const CPP: char = '\u{e646}';
const GO: char = '\u{e627}';
const JAVA: char = '\u{e66d}';
const PYTHON: char = '\u{e606}';
const JAVASCRIPT: char = '\u{e60c}';
const TYPESCRIPT: char = '\u{e628}';
const HTML: char = '\u{e60e}';
const CSS: char = '\u{e614}';
const SHELL: char = '\u{e691}';
const MARKDOWN: char = '\u{e609}';
const JSON: char = '\u{e80b}';
const CONFIG: char = '\u{e615}';
const YAML: char = '\u{e6a8}';
const DOCKER: char = '\u{e650}';
const GIT: char = '\u{e702}';
const LOCK: char = '\u{e672}';
const IMAGE: char = '\u{e60d}';
const AUDIO: char = '\u{e638}';
const VIDEO: char = '\u{e69f}';
const ARCHIVE: char = '\u{e6aa}';
const TEXT: char = '\u{e64e}';
const FILE: char = '\u{e612}';

/// What the terminal draws when it does not draw glyphs.
pub(super) const DOT: char = '●';

/// Every glyph this module can return.
#[cfg(test)]
pub(super) const ALL: [char; 24] = [
    RUST, C, CPP, GO, JAVA, PYTHON, JAVASCRIPT, TYPESCRIPT, HTML, CSS, SHELL, MARKDOWN, JSON,
    CONFIG, YAML, DOCKER, GIT, LOCK, IMAGE, AUDIO, VIDEO, ARCHIVE, TEXT, FILE,
];

/// The glyph of a file by its name (case-insensitive); the generic file glyph when the name has
/// no specific one.
pub(super) fn glyph_of(name: &str) -> char {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "dockerfile" | ".dockerignore" => return DOCKER,
        ".gitignore" | ".gitattributes" | ".gitmodules" => return GIT,
        "makefile" | "justfile" | ".editorconfig" => return CONFIG,
        "readme" | "license" | "licence" | "changelog" | "authors" | "notice" | "copying" => {
            return TEXT;
        }
        _ => {}
    }
    // A leading dot is not an extension separator: ".bashrc" has none.
    let ext = match lower.rfind('.') {
        Some(0) | None => "",
        Some(i) => &lower[i + 1..],
    };
    match ext {
        "rs" => RUST,
        "c" | "h" => C,
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => CPP,
        "go" => GO,
        "java" => JAVA,
        "py" => PYTHON,
        "js" | "mjs" | "cjs" | "jsx" => JAVASCRIPT,
        "ts" | "tsx" => TYPESCRIPT,
        "html" | "htm" => HTML,
        "css" | "scss" | "sass" | "less" => CSS,
        "sh" | "bash" | "zsh" | "fish" => SHELL,
        "md" | "markdown" => MARKDOWN,
        "json" | "jsonc" | "json5" => JSON,
        "toml" | "ini" | "cfg" | "conf" | "properties" => CONFIG,
        "yml" | "yaml" => YAML,
        "lock" => LOCK,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif" => IMAGE,
        "mp3" | "wav" | "flac" | "ogg" => AUDIO,
        "mp4" | "mkv" | "webm" | "mov" | "avi" => VIDEO,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" => ARCHIVE,
        "txt" | "rst" | "adoc" | "org" | "log" => TEXT,
        _ => FILE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_to_their_glyphs() {
        for (name, want) in [
            ("main.rs", RUST),
            ("MAIN.RS", RUST),
            ("app.tsx", TYPESCRIPT),
            ("Dockerfile", DOCKER),
            (".gitignore", GIT),
            ("Cargo.lock", LOCK),
            ("Cargo.toml", CONFIG),
            ("logo.png", IMAGE),
            ("notes.txt", TEXT),
            (".bashrc", FILE),
            ("weird.zzz", FILE),
        ] {
            assert_eq!(glyph_of(name), want, "{name}");
        }
    }

    /// Every glyph is one the window's icon font holds.
    #[cfg(feature = "window")]
    #[test]
    fn every_glyph_is_in_the_window_icon_font() {
        let font: Vec<char> = vr_window::icons::ALL.iter().map(|(_, c)| *c).collect();
        assert_eq!(font.len(), ALL.len());
        for c in ALL {
            assert!(font.contains(&c), "{c:?}");
        }
    }
}
