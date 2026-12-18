//! Explorer name styles (AC-F5): one token per kind of entry; only generated and hidden rows differ.

use ratatui::style::{Color, Modifier, Style};

/// What an explorer row is, for colouring its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerKind {
    Folder,
    /// Compiled and systems languages (Rust, C, Go, Java, ...).
    CodeNative,
    /// Scripting, web and markup languages (JS, TS, Python, PHP, HTML, CSS, shell, ...).
    CodeScript,
    /// Config and data files (toml, json, yaml, ...).
    Config,
    /// Documents and plain text.
    Docs,
    /// Images, audio, video, fonts.
    Media,
    /// Archives and binaries.
    Archive,
    /// Lock files and generated output.
    Generated,
    /// Dotfiles without a more specific kind.
    Hidden,
    /// Anything else: the plain text colour.
    Plain,
}

impl ExplorerKind {
    pub const ALL: [ExplorerKind; 10] = [
        ExplorerKind::Folder,
        ExplorerKind::CodeNative,
        ExplorerKind::CodeScript,
        ExplorerKind::Config,
        ExplorerKind::Docs,
        ExplorerKind::Media,
        ExplorerKind::Archive,
        ExplorerKind::Generated,
        ExplorerKind::Hidden,
        ExplorerKind::Plain,
    ];
}

pub(super) type Table = [Style; ExplorerKind::ALL.len()];

/// A table from a style per kind.
pub(super) fn table(style: impl Fn(ExplorerKind) -> Style) -> Table {
    let mut out = [Style::default(); ExplorerKind::ALL.len()];
    for k in ExplorerKind::ALL {
        out[k as usize] = style(k);
    }
    out
}

/// Explorer name styles: every kind uses the plain text style; generated files and hidden
/// entries are dim (`dim` is fitted to the explorer backgrounds by the caller), hidden ones italic.
pub(super) fn quiet(text: Style, dim: Color) -> Table {
    table(|k| match k {
        ExplorerKind::Generated => text.fg(dim),
        ExplorerKind::Hidden => text.fg(dim).add_modifier(Modifier::ITALIC),
        _ => text,
    })
}

/// Icon colours: six desaturated hues for the kinds that carry a meaning, and the dim tone for
/// generated, hidden and plain files. `fit` moves a hue to hold 3:1 on every explorer background.
pub(super) fn icon_tones(
    fit: impl Fn(u32) -> Color,
    dim: Color,
) -> [Color; ExplorerKind::ALL.len()] {
    let mut out = [dim; ExplorerKind::ALL.len()];
    for k in ExplorerKind::ALL {
        if let Some(rgb) = icon_rgb(k) {
            out[k as usize] = fit(rgb);
        }
    }
    out
}

/// The hue of a kind's icon; `None` for the kinds that use the dim tone.
fn icon_rgb(kind: ExplorerKind) -> Option<u32> {
    match kind {
        ExplorerKind::CodeNative => Some(0xd2a06e),
        ExplorerKind::CodeScript => Some(0x8ab4d6),
        ExplorerKind::Config => Some(0xc9bb78),
        ExplorerKind::Docs => Some(0x8fbf9a),
        ExplorerKind::Media => Some(0xb897cc),
        ExplorerKind::Archive => Some(0xcb8f8f),
        ExplorerKind::Folder
        | ExplorerKind::Generated
        | ExplorerKind::Hidden
        | ExplorerKind::Plain => None,
    }
}
