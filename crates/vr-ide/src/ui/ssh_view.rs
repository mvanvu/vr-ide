//! A terminal tab in full screen: any tab on f11 (Track F, AC-F1). The tab's grid covers the whole window, drawn by the terminal panel's own
//! grid renderer (so it has the panel's colours), and vr-ide draws one status row below it.
//!
//! The PTY is sized to the window minus that row, so nothing the program prints can reach it.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::layout::AppLayout;
use super::terminal_view;
use crate::app::App;
use crate::commands::terminal as term;
use crate::theme::Theme;

/// The tab's grid on every row but the last; the status row there. No other part of the
/// IDE is laid out, so the mouse reaches only the tab.
pub fn layout(area: Rect) -> AppLayout {
    let rows = area.height.saturating_sub(1);
    AppLayout {
        terminal: Rect::new(area.x, area.y, area.width, rows),
        status: Rect::new(area.x, area.y + rows, area.width, area.height - rows),
        ..AppLayout::default()
    }
}

pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let layout = layout(area);
    app.layout = layout;
    let grid = layout.terminal;
    // The panel's active tab, or the editor-strip terminal full screen was chosen for.
    let slot = term::focus_slot(app);
    if grid.width > 0 && grid.height > 0 {
        match slot {
            Some(s @ term::Slot::Editor(_)) => {
                term::fit_slot(app, s, grid);
                term::snapshot_slot(app, s);
            }
            _ => {
                term::fit(app, grid);
                term::snapshot_active(app);
            }
        }
        let close = app.key_hint("file.close");
        let cursor = match slot {
            Some(s @ term::Slot::Editor(_)) => terminal_view::render_tab_grid(
                frame.buffer_mut(),
                grid,
                app.terminal.tab(s),
                app.terminal.selection,
                // An editor-strip terminal's links are not the panel's (SEC-S2-24).
                None,
                &close,
                app.lang(),
                theme,
            ),
            _ => terminal_view::render_grid(
                frame.buffer_mut(),
                grid,
                &app.terminal,
                &app.links,
                &close,
                app.lang(),
                theme,
            ),
        };
        if let Some(pos) = cursor
            && term::key_slot(app).is_some()
        {
            frame.set_cursor_position(pos);
        }
    }
    render_status(frame.buffer_mut(), layout.status, app, theme);
}

/// ` TERM  <title>`, and on the right the key that leaves full screen (`f11 exit`).
fn render_status(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    buf.set_style(area, theme.status);
    let tab = term::focus_slot(app).and_then(|s| app.terminal.tab(s));
    let badge = " TERM ";
    buf.set_stringn(area.x, area.y, badge, width, theme.mode_term);
    let used = Span::raw(badge).width().min(width);
    let room = width - used;
    let target = tab.map(|t| t.title()).unwrap_or_default();
    // The way out outranks a long title: the title is cut first.
    let hint = format!(
        " {} ",
        app.tf(
            "terminal.full_exit",
            &[("key", &app.key_hint("terminal.full_screen"))],
        )
    );
    let hint_w = Span::raw(hint.as_str()).width();
    let hint_w = if hint_w + 2 <= room { hint_w } else { 0 };
    // Notices wait for the IDE layout (D325); the count says there is something to read.
    let count = match app.notices.len() {
        0 => String::new(),
        1 => format!(" {} ", app.t("terminal.ssh_one_notice")),
        n => format!(" {} ", app.tf("terminal.ssh_notices", &[("n", &n)])),
    };
    let count_w = Span::raw(count.as_str()).width();
    // The way back outranks the count: no count without the hint.
    let count_w = if hint_w > 0 && hint_w + count_w + 2 <= room {
        count_w
    } else {
        0
    };
    let right_w = hint_w + count_w;
    let name = format!(
        " {}",
        super::status_bar::shorten_left(&target, (room - right_w).saturating_sub(1))
    );
    buf.set_stringn(
        area.x + used as u16,
        area.y,
        &name,
        room - right_w,
        theme.status,
    );
    if count_w > 0 {
        buf.set_stringn(
            area.x + (width - right_w) as u16,
            area.y,
            &count,
            count_w,
            theme.mode_term,
        );
    }
    if hint_w > 0 {
        buf.set_stringn(
            area.x + (width - hint_w) as u16,
            area.y,
            &hint,
            hint_w,
            theme.status,
        );
    }
}
