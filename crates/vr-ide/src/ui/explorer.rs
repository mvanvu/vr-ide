//! Explorer panel: the project tree with folders expanded in place (AC-1). Each workspace
//! root is a top-level row (W-2; a missing one is marked); a column on the right separates
//! the panel from the editor.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use vr_fs::{NodeKind, SymlinkTarget};

use crate::app::{App, Focus};
use crate::commands::explorer::{Explorer, Row};
use crate::commands::explorer_ssh::{self as es, SshRowKind};
use crate::i18n::Lang;
use crate::ssh_conn::model::ConnState;
use crate::theme::{ExplorerKind, Theme};

/// Cells of indentation per tree level.
const INDENT: usize = 2;

/// After the name of a workspace root whose folder is gone (W-2).
const MISSING_MARK: &str = " (missing)";

/// The column of the SSH header's + button: two cells left of the separator, so a space keeps
/// it off the border; `None` when the panel is too narrow to hold the title and the button.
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
    let ex = &mut app.explorer;
    let hint = ex.hint_rows();
    let height = usize::from(area.height).saturating_sub(hint).max(1);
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
    let no_section = ex.ssh.is_none() && ex.ws.is_none();
    if ex.roots.is_empty() && ex.sections.is_empty() && no_section {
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
    if hint > 0 {
        // No folder: the hint names the WORKSPACES section's `+` when it is drawn.
        let add = if ex.ws.is_some() {
            app.t("explorer.add_one")
        } else {
            ""
        };
        for (dy, text) in [app.t("welcome.no_folder"), add].into_iter().enumerate() {
            buf.set_stringn(
                area.x + 1,
                area.y + dy as u16,
                text,
                usize::from(inner.saturating_sub(1)),
                theme.dim,
            );
        }
    }
    let ex = &mut app.explorer;
    for (row_y, (i, row)) in ex
        .rows
        .iter()
        .enumerate()
        .skip(ex.top)
        .take(height)
        .enumerate()
    {
        let y = area.y + (hint + row_y) as u16;
        let mut style = if ex.cursor == i && focused {
            theme.list_selected
        } else if ex.cursor == i || ex.is_selected(row) {
            theme.selection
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
            continue;
        }
        // The focused row keeps the selected-row foreground: the kind colours are only checked
        // against the editor and selection backgrounds.
        if !(ex.cursor == i && focused) {
            let kind = kind_of(&row.name(), row.expandable());
            if let Some(fg) = theme.explorer(kind).fg {
                style = style.fg(fg);
            }
            style = style.add_modifier(theme.explorer(kind).add_modifier);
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
        buf.set_stringn(area.x, y, shown, usize::from(inner), style);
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
    }
    let sep = if focused { theme.focus } else { theme.dim };
    for y in area.y..area.y + area.height {
        buf.set_string(area.x + inner, y, "│", sep);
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

/// One row of the SSH section (UI spec S1).
fn ssh_line(buf: &mut Buffer, p: &Paint, ex: &Explorer, row: &Row, kind: &SshRowKind) {
    let theme = p.theme;
    let inner = usize::from(p.area.width - 1);
    match kind {
        SshRowKind::Header => {
            let refused = ex.ssh.as_ref().is_some_and(|v| v.store_refused.is_some());
            let name = crate::i18n::t(p.lang, "ssh_conn.section");
            section_header(buf, p, name, !refused);
        }
        SshRowKind::WsHeader => {
            section_header(buf, p, crate::i18n::t(p.lang, "ws.section"), true);
        }
        SshRowKind::WsAddRow => {
            let text = format!("  {}", crate::i18n::t(p.lang, "ws.add_row"));
            buf.set_stringn(p.area.x, p.y, fit(&text, inner), inner, p.tone(theme.dim));
        }
        SshRowKind::Workspace(i) => {
            let Some(e) = ex.ws.as_ref().and_then(|v| v.entries.get(*i)) else {
                return;
            };
            ws_row(buf, p, e);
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

/// One row of the WORKSPACES section: the open one marked `●` in the accent tone with its
/// name bold; the file or folder after the name in the dim tone while it fits (the SSH row's
/// truncation rules).
fn ws_row(buf: &mut Buffer, p: &Paint, e: &crate::commands::explorer_ws::WsEntry) {
    let theme = p.theme;
    let inner = usize::from(p.area.width - 1);
    let name = crate::ui::safe_text::sanitize(&e.name);
    let mut detail = crate::ui::safe_text::sanitize(&e.detail);
    let w = |s: &str| Span::raw(s).width();
    // The missing mark leads the detail and is kept when the row is narrow: the name gives up
    // cells for it, then the path is cut first.
    let mut name_cap = usize::MAX;
    let marker = if e.missing {
        crate::i18n::t(p.lang, "ws.missing_marker")
    } else {
        ""
    };
    if e.missing {
        name_cap = inner.saturating_sub(4 + 2 + w(marker)).max(1);
        detail = format!("{marker} · {detail}");
    }
    let (name_w, mut detail_w) = es::row_layout(inner, w(&name).min(name_cap), w(&detail));
    if e.missing && detail_w.is_none() {
        let left = inner.saturating_sub(4 + name_w);
        detail_w = left.checked_sub(2).filter(|d| *d > 0);
    }
    let mut x = p.area.x + 2;
    if e.current {
        buf.set_string(x, p.y, "● ", p.tone(theme.focus));
    }
    x += 2;
    let shown = fit(&name, name_w);
    let style = if e.current {
        p.style.add_modifier(Modifier::BOLD)
    } else if e.missing {
        p.tone(theme.dim)
    } else {
        p.style
    };
    buf.set_stringn(x, p.y, &shown, name_w, style);
    if let Some(dw) = detail_w {
        let dx = x + w(&shown) as u16 + 2;
        buf.set_stringn(
            dx,
            p.y,
            fit_detail(&detail, marker, dw),
            dw,
            p.tone(theme.dim),
        );
    }
}

/// A missing row's detail (`marker · path`) cut to `width`: the path goes first, the marker whole.
fn fit_detail(detail: &str, marker: &str, width: usize) -> String {
    let mw = Span::raw(marker).width();
    if marker.is_empty() || width >= Span::raw(detail).width() {
        return fit(detail, width);
    }
    if width < mw + 4 {
        return fit(marker, width);
    }
    let rest = detail.strip_prefix(marker).unwrap_or("");
    format!("{marker}{}", fit(rest, width - mw))
}

/// A row's name as drawn: names may come from a server, so control and direction characters
/// are made visible (SEC-R10) and bytes that are not UTF-8 show as `?`.
fn display_name(row: &Row) -> String {
    crate::ui::safe_text::sanitize(&row.name()).replace('\u{FFFD}', "?")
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
