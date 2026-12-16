//! File-type icon glyphs the window draws from its bundled icon font (a subset of Symbols Nerd
//! Font Mono, `assets/fonts/VrIdeIcons.ttf`, embedded in the binary). The codepoints are Nerd
//! Font private-use characters; the font serves nothing else.

/// Family name of the bundled face.
pub(crate) const FAMILY: &str = "Symbols Nerd Font Mono";

/// The bundled font file.
pub(crate) const FONT: &[u8] = include_bytes!("../../../assets/fonts/VrIdeIcons.ttf");

pub const RUST: char = '\u{e68b}';
pub const C: char = '\u{e649}';
pub const CPP: char = '\u{e646}';
pub const GO: char = '\u{e627}';
pub const JAVA: char = '\u{e66d}';
pub const PYTHON: char = '\u{e606}';
pub const JAVASCRIPT: char = '\u{e60c}';
pub const TYPESCRIPT: char = '\u{e628}';
pub const HTML: char = '\u{e60e}';
pub const CSS: char = '\u{e614}';
pub const SHELL: char = '\u{e691}';
pub const MARKDOWN: char = '\u{e609}';
pub const JSON: char = '\u{e80b}';
/// Gear: toml and other configuration files.
pub const CONFIG: char = '\u{e615}';
pub const YAML: char = '\u{e6a8}';
pub const DOCKER: char = '\u{e650}';
pub const GIT: char = '\u{e702}';
pub const LOCK: char = '\u{e672}';
pub const IMAGE: char = '\u{e60d}';
pub const AUDIO: char = '\u{e638}';
pub const VIDEO: char = '\u{e69f}';
pub const ARCHIVE: char = '\u{e6aa}';
pub const TEXT: char = '\u{e64e}';
/// A file of no known kind.
pub const FILE: char = '\u{e612}';

/// Every bundled icon as (name, codepoint).
pub const ALL: [(&str, char); 24] = [
    ("rust", RUST),
    ("c", C),
    ("cpp", CPP),
    ("go", GO),
    ("java", JAVA),
    ("python", PYTHON),
    ("javascript", JAVASCRIPT),
    ("typescript", TYPESCRIPT),
    ("html", HTML),
    ("css", CSS),
    ("shell", SHELL),
    ("markdown", MARKDOWN),
    ("json", JSON),
    ("config", CONFIG),
    ("yaml", YAML),
    ("docker", DOCKER),
    ("git", GIT),
    ("lock", LOCK),
    ("image", IMAGE),
    ("audio", AUDIO),
    ("video", VIDEO),
    ("archive", ARCHIVE),
    ("text", TEXT),
    ("file", FILE),
];

/// Whether `cluster` is exactly one of the bundled icons.
pub(crate) fn is_icon(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if ALL.iter().any(|(_, i)| *i == c))
}
