//! The CHANGES list in the side column: a title row, then per folder its changed files as
//! `<letter> <name>  <folder>` (letter and folder dimmed, the name in its git status colour).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use crate::app::{App, Focus};
use crate::changes::Line;
use crate::theme::Theme;
use crate::ui::safe_text::sanitize;

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, theme: &Theme) {
    app.changes.area = area;
    if area.width < 3 || area.height == 0 {
        return;
    }
    let focused = app.focus == Focus::Changes;
    let inner = area.width - 1;
    buf.set_style(Rect::new(area.x, area.y, inner, area.height), theme.text);
    buf.set_stringn(
        area.x + 1,
        area.y,
        app.t("changes.title"),
        usize::from(inner.saturating_sub(1)),
        theme.dim.add_modifier(Modifier::BOLD),
    );
    let height = usize::from(area.height - 1);
    let lang = app.lang();
    let view = &mut app.changes;
    if view.cursor < view.top {
        view.top = view.cursor;
    } else if height > 0 && view.cursor >= view.top + height {
        view.top = view.cursor + 1 - height;
    }
    view.top = view.top.min(view.lines.len().saturating_sub(1));
    let width = usize::from(inner.saturating_sub(1));
    for (row, i) in (view.top..view.lines.len()).take(height).enumerate() {
        let y = area.y + 1 + row as u16;
        let on_cursor = view.cursor == i;
        // The explorer's selection by focus (X3): the accent while the list has the keys, the
        // neutral grey otherwise.
        let base = if on_cursor && focused {
            theme.list_selected
        } else if on_cursor {
            theme.list_idle
        } else {
            theme.text
        };
        buf.set_style(Rect::new(area.x, y, inner, 1), base);
        let dim = if on_cursor && focused {
            base
        } else {
            base.patch(theme.dim)
        };
        let x = area.x + 1;
        match &view.lines[i] {
            Line::Header(name) => {
                buf.set_stringn(
                    x,
                    y,
                    sanitize(name),
                    width,
                    base.add_modifier(Modifier::BOLD),
                );
            }
            Line::Loading => {
                buf.set_stringn(x, y, crate::i18n::t(lang, "changes.loading"), width, dim);
            }
            Line::NoRepo => {
                buf.set_stringn(x, y, crate::i18n::t(lang, "changes.no_repo"), width, dim);
            }
            Line::NoChanges => {
                buf.set_stringn(x, y, crate::i18n::t(lang, "changes.none"), width, dim);
            }
            Line::Truncated => {
                buf.set_stringn(x, y, crate::i18n::t(lang, "changes.truncated"), width, dim);
            }
            Line::Failed(e) => {
                buf.set_stringn(x, y, sanitize(e), width, base.patch(theme.error));
            }
            Line::File(k) => {
                let c = &view.changes[*k];
                let label = sanitize(&c.label());
                let (folder, name) = match label.rsplit_once('/') {
                    Some((d, n)) if !label.contains(" → ") => (d.to_string(), n.to_string()),
                    _ => (String::new(), label),
                };
                buf.set_stringn(x, y, c.letter().to_string(), width, dim);
                let nx = x + 2;
                let room = width.saturating_sub(2);
                // The name in the explorer's git status colour (X1); the focused cursor row
                // keeps the selected-row foreground.
                let tint = crate::ui::explorer::git_tint(theme, c.row_git()).and_then(|s| s.fg);
                let name_style = match tint {
                    Some(fg) if !(on_cursor && focused) => base.fg(fg),
                    _ => base,
                };
                let (end, _) = buf.set_stringn(nx, y, &name, room, name_style);
                let used = usize::from(end - nx);
                if !folder.is_empty() && used + 2 < room {
                    buf.set_stringn(end + 2, y, &folder, room - used - 2, dim);
                }
            }
        }
    }
}
