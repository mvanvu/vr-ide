//! Explorer panel: the project tree with folders expanded in place (AC-1). Each workspace
//! root is a top-level row (W-2; a missing one is marked), under the WORKSPACES header when
//! the sections are drawn; a blank gap column on the right sets the panel apart from the editor.

use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use vr_fs::{NodeKind, SymlinkTarget};

use super::explorer_icon;
use crate::app::{App, Focus};
use crate::commands::explorer::{Explorer, Row};
use crate::commands::explorer_ssh::{self as es, SshRowKind};
use crate::git::RowGit;

/// Cells an icon glyph is drawn across.
const ICON_CELLS: std::num::NonZeroU16 = std::num::NonZeroU16::new(2).unwrap();
use crate::i18n::Lang;
use crate::ssh_conn::model::ConnState;
use crate::theme::{ExplorerKind, Theme};

/// Cells of indentation per tree level.
const INDENT: usize = 2;

/// After the name of a workspace root whose folder is gone (W-2).
const MISSING_MARK: &str = " (missing)";

/// Cells the git badge takes at the right edge of a row: a blank, the letter or dot, a blank
/// before the gap column.
const BADGE_CELLS: usize = 3;

/// The column of a section header's + button: two cells left of the gap column, so a space keeps
/// it off the panel edge; `None` when the panel is too narrow to hold the title and the button.
pub(crate) fn close_x(area: Rect) -> Option<u16> {
    (area.width >= 8).then(|| area.x + area.width - 3)
}

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, theme: &Theme) {
    app.explorer.area = area;
    if area.width < 3 || area.height == 0 {
        return;
    }
    let focused = app.focus == Focus::Explorer;
    // Fetched before the explorer is borrowed for the rows.
    let reading = app.t("rexplorer.reading");
    let lang = app.lang();
    let glyphs = match app.settings.explorer_icons {
        vr_config::ExplorerIcons::Glyphs => true,
        vr_config::ExplorerIcons::Dots => false,
        vr_config::ExplorerIcons::Auto => crate::theme::ColorDepth::in_window(),
    };
    let ex = &mut app.explorer;
    let height = usize::from(area.height).max(1);
    // Keep the cursor visible, unless the wheel moved the view away from it.
    if ex.follow_cursor {
        if ex.cursor < ex.top {
            ex.top = ex.cursor;
        } else if ex.cursor >= ex.top + height {
            ex.top = ex.cursor + 1 - height;
        }
    }
    ex.top = ex.top.min(ex.rows.len().saturating_sub(1));
    ex.drawn_top = ex.top;
    let inner = area.width - 1;
    buf.set_style(Rect::new(area.x, area.y, inner, area.height), theme.text);
    if ex.roots.is_empty() && ex.sections.is_empty() && ex.ssh.is_none() {
        // No folder and no section (AC-1): the short hint alone.
        buf.set_stringn(
            area.x + 1,
            area.y,
            app.t("welcome.no_folder"),
            usize::from(inner.saturating_sub(1)),
            theme.dim,
        );
        return;
    }
    // Git decorations of the drawn rows, read before the explorer is borrowed for drawing.
    let marks: Vec<Option<RowGit>> = {
        let ex = &app.explorer;
        ex.rows
            .iter()
            .skip(ex.top)
            .take(height)
            .map(|row| row_git(app, row))
            .collect()
    };
    let ex = &mut app.explorer;
    let active = active_guide(&ex.rows, ex.cursor);
    for ((row_y, (i, row)), mark) in ex
        .rows
        .iter()
        .enumerate()
        .skip(ex.top)
        .take(height)
        .enumerate()
        .zip(marks)
    {
        let y = area.y + row_y as u16;
        let mut style = if ex.cursor == i && focused {
            theme.list_selected
        } else if ex.cursor == i || ex.is_selected(row) {
            if focused {
                theme.selection
            } else {
                theme.list_idle
            }
        } else {
            theme.text
        };
        buf.set_style(Rect::new(area.x, y, inner, 1), style);
        if let Some(kind) = &row.ssh {
            let paint = Paint {
                area,
                y,
                style,
                on_cursor: ex.cursor == i,
                theme,
                lang,
            };
            ssh_line(buf, &paint, ex, row, kind);
            if matches!(kind, SshRowKind::FolderError) {
                guides(buf, area, y, row.depth, guide_at(active, i), style, theme);
            }
            continue;
        }
        // The row's own background and colour, for the git badge.
        let base = style;
        // The focused row keeps the selected-row foreground: the kind and git colours are only
        // checked against the editor and selection backgrounds.
        if !(ex.cursor == i && focused) {
            let kind = kind_of(&row.name(), row.expandable());
            if let Some(fg) = theme.explorer(kind).fg {
                style = style.fg(fg);
            }
            style = style.add_modifier(theme.explorer(kind).add_modifier);
            if let Some(fg) = mark.and_then(|g| git_tint(theme, g)).and_then(|s| s.fg) {
                style = style.fg(fg);
            }
        }
        if row.ignored
            || row.missing
            || matches!(
                row.kind,
                NodeKind::Symlink(SymlinkTarget::Broken | SymlinkTarget::Loop)
            )
        {
            style = style.patch(theme.dim);
        }
        if row.depth == 0 {
            style = style.add_modifier(Modifier::BOLD);
        }
        if row.reading {
            style = style.patch(theme.dim).add_modifier(Modifier::ITALIC);
        }
        let text = format!(
            "{}{}{}",
            " ".repeat(INDENT * row.depth),
            icon(row, ex.is_expanded(row)),
            if row.reading {
                reading.to_string()
            } else {
                display_name(row)
            }
        );
        // A missing root is also marked in text, so the flag shows without colours; the marker
        // is kept when a long name is cut. Ignored rows are only dimmed (REQ-UI3 14).
        let marker = if row.missing { MISSING_MARK } else { "" };
        let room = usize::from(inner).saturating_sub(marker.chars().count());
        let shown = format!("{}{marker}", fit(&text, room));
        // The git badge (or a folder's dot) sits one cell left of the separator with a blank
        // before it; it is left out rather than cutting the name.
        let badge = mark.and_then(badge_of).filter(|_| {
            Span::raw(text.as_str()).width() + marker.chars().count() + BADGE_CELLS
                <= usize::from(inner)
        });
        buf.set_stringn(area.x, y, shown, usize::from(inner), style);
        if let Some(glyph) = badge {
            let tone = if ex.cursor == i && focused {
                base
            } else {
                base.patch(theme.dim)
            };
            let x = area.x + inner - (BADGE_CELLS as u16 - 1);
            buf.set_string(x, y, glyph.to_string(), tone);
        }
        // A file gets its icon in the two cells a folder keeps for its chevron, so names stay
        // aligned and the badge column does not move.
        if icon(row, false) == "  " && !row.reading && !row.missing && !row.expandable() {
            let x = INDENT * row.depth;
            if x + 1 < usize::from(inner) {
                let name = row.name();
                let kind = kind_of(&name, false);
                let tone = if row.ignored {
                    theme.dim.fg
                } else {
                    Some(theme.explorer_icon(kind))
                };
                let tone = tone.unwrap_or_default();
                let symbol = if glyphs {
                    explorer_icon::glyph_of(&name)
                } else {
                    explorer_icon::DOT
                };
                let cell = &mut buf[(area.x + x as u16, y)];
                cell.set_char(symbol).set_style(base.fg(tone));
                if glyphs {
                    cell.set_diff_option(CellDiffOption::ForcedWidth(
                        ICON_CELLS,
                    ));
                }
            }
        }
        // Folders are told apart by their glyph, drawn in the dim tone.
        if row.expandable() && !(ex.cursor == i && focused) {
            let x = INDENT * row.depth;
            let w = icon(row, ex.is_expanded(row)).chars().count();
            let w = w.min(usize::from(inner).saturating_sub(x));
            if w > 0 {
                let r = Rect::new(area.x + x as u16, y, w as u16, 1);
                buf.set_style(r, Style::default().fg(theme.dim.fg.unwrap_or_default()));
            }
        }
        guides(buf, area, y, row.depth, guide_at(active, i), base, theme);
    }
}

/// The folder whose indent guide is drawn brighter, as `(row, depth)`: the cursor row itself
/// when it is an open folder with rows under it, else the folder holding it (VS Code's
/// `_onDidChangeActiveNodes`). `None` on a root row with nothing open under it and on section
/// rows.
fn active_guide(rows: &[Row], cursor: usize) -> Option<ActiveGuide> {
    let row = rows.get(cursor).filter(|r| in_tree(r))?;
    let (start, depth) = if rows
        .get(cursor + 1)
        .is_some_and(|n| in_tree(n) && n.depth > row.depth)
    {
        (cursor, row.depth)
    } else {
        let depth = row.depth.checked_sub(1)?;
        let start = rows[..cursor]
            .iter()
            .rposition(|r| in_tree(r) && r.depth == depth)?;
        (start, depth)
    };
    // The folder's rows run until the first row that is not deeper than it.
    let end = rows[start + 1..]
        .iter()
        .position(|r| !in_tree(r) || r.depth <= depth)
        .map_or(rows.len(), |n| start + 1 + n);
    Some(ActiveGuide { start, end, depth })
}

/// The open folder whose guide is drawn brighter: its rows `start + 1 .. end`, its `depth`.
#[derive(Clone, Copy)]
struct ActiveGuide {
    start: usize,
    end: usize,
    depth: usize,
}

/// The level of the bright guide on row `i`, when `i` lies under the active folder.
fn guide_at(active: Option<ActiveGuide>, i: usize) -> Option<usize> {
    active.filter(|a| i > a.start && i < a.end).map(|a| a.depth)
}

/// A row of a folder tree (rows that carry indent guides): files, folders, the "reading…"
/// placeholder, a connected connection's row and a folder's error row; not the section
/// headers, add rows or status lines.
fn in_tree(row: &Row) -> bool {
    match row.ssh {
        None => true,
        Some(SshRowKind::Connection(_)) => !row.header,
        Some(SshRowKind::FolderError) => true,
        Some(_) => false,
    }
}

/// The indent guides of a row at `depth`: a dim `│` under the chevron of each folder holding
/// it, the one at level `bright` (the active folder) in the brighter tone. Drawn only in the
/// blank indent, never over the name.
fn guides(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    depth: usize,
    bright: Option<usize>,
    base: Style,
    theme: &Theme,
) {
    let inner = usize::from(area.width.saturating_sub(1));
    for level in 0..depth {
        let x = INDENT * level;
        if x >= inner {
            break;
        }
        let tone = if bright == Some(level) {
            theme.indent_guide_active
        } else {
            theme.indent_guide
        };
        buf.set_string(area.x + x as u16, y, "│", base.patch(tone));
    }
}

/// The git decoration of an explorer row: a file's status or a folder's change dot; none for
/// SSH section rows, placeholders and missing roots.
fn row_git(app: &App, row: &Row) -> Option<RowGit> {
    if row.ssh.is_some() || row.header || row.reading || row.missing {
        return None;
    }
    // A compact row rolls up everything under its first folder.
    let at = vr_core::place::At::new(row.place, row.first_path().to_path_buf());
    crate::git::row_git_at(app, &at, row.kind.is_expandable())
}

/// A file name's colour by its git status (D-UX4-1: the status colours of the theme); folders
/// keep theirs (D-UX3-8).
pub(crate) fn git_tint(theme: &Theme, g: RowGit) -> Option<Style> {
    match g {
        RowGit::Modified => Some(theme.warning),
        RowGit::Added | RowGit::Untracked | RowGit::Renamed => Some(theme.git_name_ok),
        RowGit::Deleted | RowGit::Conflict => Some(theme.git_name_error),
        RowGit::Ignored => Some(theme.dim),
        RowGit::FolderChanged => None,
    }
}

/// The glyph at the right edge of a row: the status letter of a file, a dot on a folder.
fn badge_of(g: RowGit) -> Option<char> {
    match g {
        RowGit::FolderChanged => Some('●'),
        _ => g.letter(),
    }
}

/// What one SSH row is painted with.
struct Paint<'a> {
    area: Rect,
    y: u16,
    /// The row's base style (cursor, selection or plain).
    style: Style,
    on_cursor: bool,
    theme: &'a Theme,
    lang: Lang,
}

impl Paint<'_> {
    /// `tone` on a plain row; the cursor row keeps the selection's own colours (focused or
    /// not: the state colours are too faint on the selection), the shape of the glyph stays.
    fn tone(&self, tone: Style) -> Style {
        if self.on_cursor {
            self.style
        } else {
            self.style.patch(tone)
        }
    }
}

/// A status-like line (`forms`, longest first): the first that fits after the indent is
/// drawn; when none does, the shortest is cut.
fn forms_line(buf: &mut Buffer, p: &Paint, forms: &[Vec<es::Piece>], style: Style) {
    let inner = usize::from(p.area.width - 1);
    if let Some((text, _)) = es::pick_status(forms, 2, inner) {
        buf.set_stringn(p.area.x, p.y, fit(&text, inner), inner, style);
    }
}

/// One section row: the WORKSPACES header and add row, the SSH section's rows (UI spec S1).
fn ssh_line(buf: &mut Buffer, p: &Paint, ex: &Explorer, row: &Row, kind: &SshRowKind) {
    let theme = p.theme;
    let inner = usize::from(p.area.width - 1);
    match kind {
        SshRowKind::WorkspacesHeader => {
            let name = crate::i18n::t(p.lang, "welcome.section_workspaces");
            section_header(buf, p, name, !ex.is_remote());
        }
        SshRowKind::WorkspacesAdd => {
            let text = format!("  {}", crate::i18n::t(p.lang, "welcome.add_workspace"));
            buf.set_stringn(p.area.x, p.y, fit(&text, inner), inner, p.tone(theme.dim));
        }
        SshRowKind::Header => {
            let refused = ex.ssh.as_ref().is_some_and(|v| v.store_refused.is_some());
            let name = crate::i18n::t(p.lang, "ssh_conn.section");
            section_header(buf, p, name, !refused);
        }
        SshRowKind::AddRow => {
            let text = format!("  {}", crate::i18n::t(p.lang, "ssh_conn.add_row"));
            buf.set_stringn(p.area.x, p.y, fit(&text, inner), inner, p.tone(theme.dim));
        }
        SshRowKind::StoreError => {
            forms_line(buf, p, &es::store_error_forms(p.lang), p.tone(theme.error));
        }
        SshRowKind::Status(id) => {
            let Some(c) = ex.conn(*id) else { return };
            let tone = if matches!(c.state, ConnState::Busy(_)) {
                theme.warning
            } else {
                theme.error
            };
            forms_line(buf, p, &es::status_forms(p.lang, &c.state), p.tone(tone));
        }
        SshRowKind::FolderError => {
            let reason = crate::ui::safe_text::sanitize(row.label.as_deref().unwrap_or_default());
            let long = crate::i18n::tf(p.lang, "ssh_conn.row_folder_error", &[("reason", &reason)]);
            let indent = " ".repeat(INDENT * row.depth);
            let text = if Span::raw(format!("{indent}{long}")).width() <= inner {
                format!("{indent}{long}")
            } else {
                let short = crate::i18n::t(p.lang, "ssh_conn.row_folder_error_short");
                format!("{indent}{short}")
            };
            buf.set_stringn(
                p.area.x,
                p.y,
                fit(&text, inner),
                inner,
                p.tone(theme.warning),
            );
        }
        SshRowKind::Connection(id) => {
            let Some(c) = ex.conn(*id) else { return };
            let (glyph, tone) = match &c.state {
                ConnState::Idle => ("○", theme.dim),
                ConnState::Busy(_) => ("◌", theme.warning),
                ConnState::Connected { .. } => ("●", theme.ok),
                ConnState::Failed { .. } => ("!", theme.error),
            };
            let chevron = if !row.header && ex.is_expanded(row) {
                "▾"
            } else {
                "▸"
            };
            let name = crate::ui::safe_text::sanitize(&c.name);
            let target = crate::ui::safe_text::sanitize(&c.target());
            let w = |s: &str| Span::raw(s).width();
            let (name_w, target_w) = es::row_layout(inner, w(&name), w(&target));
            let mut x = p.area.x;
            buf.set_string(x, p.y, format!("{chevron} "), p.style);
            x += 2;
            buf.set_string(x, p.y, format!("{glyph} "), p.tone(tone));
            x += 2;
            let shown = fit(&name, name_w);
            let bold = p.style.add_modifier(Modifier::BOLD);
            buf.set_stringn(x, p.y, &shown, name_w, bold);
            if let Some(tw) = target_w {
                let tx = x + w(&shown) as u16 + 2;
                buf.set_stringn(tx, p.y, fit(&target, tw), tw, p.tone(theme.dim));
            }
        }
    }
}

/// A section header: its title in the dim tone, bold, and the `+` two cells left of the
/// separator (`plus_on`: drawn in the text tone, else dimmed).
fn section_header(buf: &mut Buffer, p: &Paint, name: &str, plus_on: bool) {
    let theme = p.theme;
    let room = match close_x(p.area) {
        Some(x) => usize::from(x.saturating_sub(p.area.x + 1)),
        None => usize::from(p.area.width - 1),
    };
    let title = p.tone(theme.dim).add_modifier(Modifier::BOLD);
    buf.set_stringn(p.area.x, p.y, fit(name, room), room, title);
    if let Some(x) = close_x(p.area) {
        let plus = if plus_on { theme.text } else { theme.dim };
        buf.set_string(x, p.y, "+", p.tone(plus));
    }
}

/// A row's name as drawn: names may come from a server, so control and direction characters
/// are made visible (SEC-R10) and bytes that are not UTF-8 show as `?`.
fn display_name(row: &Row) -> String {
    crate::ui::safe_text::sanitize(&row.shown_name()).replace('\u{FFFD}', "?")
}

fn icon(row: &Row, expanded: bool) -> &'static str {
    if row.missing {
        return "✗ ";
    }
    // Every server link gets the link mark: the helper reports a folder link that leaves the
    // root as `Loop` and one it cannot resolve outside as `Broken`, so those kinds do not mean
    // "loop" or "broken" there. Such rows stay dimmed (see `render`).
    if row.link {
        return "↗ ";
    }
    match row.kind {
        NodeKind::Symlink(SymlinkTarget::Loop) => "↻ ",
        NodeKind::Symlink(SymlinkTarget::Broken) => "✗ ",
        _ if row.expandable() && expanded => "▾ ",
        _ if row.expandable() => "▸ ",
        _ => "  ",
    }
}

/// `text` cut to `width` cells, ending in "…" when it did not fit.
pub(crate) fn fit(text: &str, width: usize) -> String {
    use ratatui::text::Span;
    if Span::raw(text).width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = Span::raw(ch.to_string()).width();
        if used + w + 1 > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// The kind of an explorer row from its name (extension, case-insensitive) and whether it is
/// a folder (AC-F5).
pub fn kind_of(name: &str, is_dir: bool) -> ExplorerKind {
    if is_dir {
        return ExplorerKind::Folder;
    }
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "package-lock.json" | "go.sum" | "npm-shrinkwrap.json" => return ExplorerKind::Generated,
        "makefile" | "dockerfile" | "justfile" | "cmakelists.txt" | "gemfile" | "rakefile"
        | ".gitignore" | ".gitattributes" | ".gitmodules" | ".dockerignore" | ".editorconfig" => {
            return ExplorerKind::Config;
        }
        "readme" | "license" | "licence" | "changelog" | "authors" | "notice" | "copying" => {
            return ExplorerKind::Docs;
        }
        _ => {}
    }
    if lower.ends_with(".min.js") || lower.ends_with(".min.css") {
        return ExplorerKind::Generated;
    }
    // A leading dot is not an extension separator: ".bashrc" has none.
    let ext = match lower.rfind('.') {
        Some(0) | None => "",
        Some(i) => &lower[i + 1..],
    };
    match ext {
        "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "go" | "java" | "kt" | "kts"
        | "swift" | "cs" | "zig" | "dart" | "scala" | "hs" | "ml" | "m" | "mm" | "nim" => {
            ExplorerKind::CodeNative
        }
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "vue" | "svelte" | "php" | "py" | "rb"
        | "pl" | "lua" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "html" | "htm" | "css"
        | "scss" | "sass" | "less" | "twig" | "blade" | "sql" | "r" | "ex" | "exs" => {
            ExplorerKind::CodeScript
        }
        "toml" | "json" | "jsonc" | "json5" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "xml"
        | "env" | "csv" | "tsv" | "properties" | "dtd" => ExplorerKind::Config,
        "md" | "markdown" | "txt" | "rst" | "adoc" | "org" | "pdf" | "doc" | "docx" | "odt"
        | "rtf" | "log" => ExplorerKind::Docs,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "tiff" | "avif"
        | "mp3" | "wav" | "flac" | "ogg" | "mp4" | "mkv" | "webm" | "mov" | "avi" | "ttf"
        | "otf" | "woff" | "woff2" => ExplorerKind::Media,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "jar" | "war"
        | "exe" | "dll" | "so" | "dylib" | "a" | "o" | "bin" | "wasm" | "deb" | "rpm" | "iso" => {
            ExplorerKind::Archive
        }
        "lock" | "map" | "lockb" | "pyc" | "class" => ExplorerKind::Generated,
        _ if lower.starts_with('.') => ExplorerKind::Hidden,
        _ => ExplorerKind::Plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ExplorerKind::*;

    #[test]
    fn git_status_picks_the_name_colour_and_the_badge() {
        let t = Theme::default();
        for (g, tint, badge) in [
            (RowGit::Modified, Some(t.warning), Some('M')),
            (RowGit::Added, Some(t.git_name_ok), Some('A')),
            (RowGit::Untracked, Some(t.git_name_ok), Some('U')),
            (RowGit::Renamed, Some(t.git_name_ok), Some('R')),
            (RowGit::Deleted, Some(t.git_name_error), Some('D')),
            (RowGit::Conflict, Some(t.git_name_error), Some('C')),
            (RowGit::Ignored, Some(t.dim), None),
            (RowGit::FolderChanged, None, Some('●')),
        ] {
            assert_eq!(git_tint(&t, g), tint, "{g:?}");
            assert_eq!(badge_of(g), badge, "{g:?}");
        }
    }

    #[test]
    fn kinds_by_extension_name_and_case() {
        for (name, dir, want) in [
            ("src", true, Folder),
            (".github", true, Folder),
            ("main.rs", false, CodeNative),
            ("MAIN.RS", false, CodeNative),
            ("app.Tsx", false, CodeScript),
            ("index.php", false, CodeScript),
            ("Cargo.toml", false, Config),
            ("composer.json", false, Config),
            ("README.md", false, Docs),
            ("LICENSE", false, Docs),
            ("logo.PNG", false, Media),
            ("release.tar.gz", false, Archive),
            ("tool.exe", false, Archive),
            ("Cargo.lock", false, Generated),
            ("package-lock.json", false, Generated),
            ("yarn.lock", false, Generated),
            ("app.min.js", false, Generated),
            ("Makefile", false, Config),
            ("Dockerfile", false, Config),
            (".gitignore", false, Config),
            (".bashrc", false, Hidden),
            (".env.local", false, Hidden),
            ("notes", false, Plain),
            ("weird.zzz", false, Plain),
            ("trailing.", false, Plain),
        ] {
            assert_eq!(kind_of(name, dir), want, "{name}");
        }
    }
}
