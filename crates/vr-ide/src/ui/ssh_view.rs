//! A terminal tab in full screen: any tab on f11 (Track F, AC-F1). The first row is the tab bar
//! of every terminal tab, the panel's and the editor strip's (AC-TM3, D-UI3-11). The tab's grid
//! covers the rest of the window, drawn by the terminal panel's own grid renderer (so it has the
//! panel's colours), and vr-ide draws one status row below it: the tab's title, or for an SSH
//! tab its saved connection and that connection's state.
//!
//! The PTY is sized to the window minus those two rows, so nothing the program prints can reach
//! them.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;
use vr_remote::supervisor::MAX_TRIES;

use super::layout::AppLayout;
use super::terminal_view;
use crate::app::App;
use crate::commands::ssh_dialogs;
use crate::commands::terminal as term;
use crate::ssh_conn::model::{Busy, ConnId, ConnState, Fail};
use crate::ssh_conn::registry;
use crate::ssh_conn::store::DEFAULT_PORT;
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
    // The panel's active tab, or the editor-strip terminal full screen was chosen for.
    let slot = term::focus_slot(app);
    // The tab bar of every terminal tab above the grid (AC-TM3): each panel tab and each
    // editor-strip terminal stays one click away, whichever of them is in full screen.
    let mut grid = layout.terminal;
    let bar = (grid.height > 1).then(|| {
        grid.y += 1;
        grid.height -= 1;
        Rect {
            height: 1,
            ..layout.terminal
        }
    });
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
                // An SSH tab's links open URLs only (SEC-S2-24).
                Some((&app.links, crate::links::Pane::Ssh)),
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
    // Drawn after the snapshot, so the labels show the folders it read.
    if let Some(bar) = bar
        && let Some(pos) = terminal_view::render_bar(frame.buffer_mut(), bar, app, theme)
    {
        // An open rename field has the keys: the cursor is its own.
        frame.set_cursor_position(pos);
    }
    render_status(frame.buffer_mut(), layout.status, app, theme);
}

/// The status row: ` TERM  <title>` for a panel tab, ` SSH  <name>  user@host[:port]` and the
/// connection's reconnect / offline state for an SSH tab ([`ssh_left`]); on the right the
/// notice count and the key that leaves full screen (`f11 exit`).
fn render_status(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    buf.set_style(area, theme.status);
    let tab = term::focus_slot(app).and_then(|s| app.terminal.tab(s));
    let ssh = tab.and_then(term::TermTab::conn);
    let badge = if ssh.is_some() { " SSH " } else { " TERM " };
    buf.set_stringn(area.x, area.y, badge, width, theme.mode_term);
    let used = Span::raw(badge).width().min(width);
    let room = width - used;
    let target = match term::focus_slot(app) {
        // A panel tab as its tab bar names it (a numbered folder title, D-UI3-6).
        Some(term::Slot::Panel(i)) => app.terminal.label(i),
        _ => tab.map(|t| t.title()).unwrap_or_default(),
    };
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
    // The copied message takes the title's place; the count, then the hint, give way to it.
    let copied = app.terminal.copied_until.map(|_| app.t("terminal.copied"));
    let need = copied.map_or(0, |c| Span::raw(c).width() + 1);
    let hint_w = if need + hint_w <= room { hint_w } else { 0 };
    let (name, count_w) = match (copied, ssh) {
        (Some(text), _) => {
            let fits = need + hint_w + count_w <= room;
            (format!(" {text}"), if fits { count_w } else { 0 })
        }
        (None, Some(conn)) => ssh_left(app, conn, &target, room - hint_w, count_w),
        (None, None) => {
            let left = room - hint_w - count_w;
            let name = super::status_bar::shorten_left(&target, left.saturating_sub(1));
            (format!(" {name}"), count_w)
        }
    };
    let style = copied.map_or(theme.status, |_| theme.status.patch(theme.info));
    let right_w = hint_w + count_w;
    buf.set_stringn(area.x + used as u16, area.y, &name, room - right_w, style);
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

/// The left part of an SSH tab's status row in `avail` cells (beside the hint) and the cells
/// the notice count keeps (`count_w` when it still fits): ` <name>  user@host[:port]` then
/// ` · reconnecting (n/3)` or ` · offline`. Every part comes from the saved entry and vr-ide's
/// own connection state, never from the server (S6-a, SEC-S2-24). The name and the state
/// outrank the count; `user@host` is cut first, keeping its end.
fn ssh_left(app: &App, conn: ConnId, name: &str, avail: usize, count_w: usize) -> (String, usize) {
    let w = |s: &str| Span::raw(s).width();
    let view = registry::list(app).iter().find(|v| v.entry.id == conn);
    let state = view.and_then(|v| match &v.state {
        ConnState::Busy(Busy::Reconnecting { n }) => {
            let a: [(&str, &dyn std::fmt::Display); 2] = [("n", n), ("max", &MAX_TRIES)];
            Some(app.tf("ssh_conn.term_reconnecting", &a))
        }
        ConnState::Failed {
            fail: Fail::Offline,
            ..
        } => Some(app.t("ssh_conn.st_offline").to_string()),
        _ => None,
    });
    let state = state.map(|s| format!(" · {s}")).unwrap_or_default();
    // The name keeps a few cells before the state gives way.
    let state = if w(&state) + 5 <= avail {
        state
    } else {
        String::new()
    };
    let name = format!(
        " {}",
        super::tabs::truncate(name, avail.saturating_sub(w(&state) + 1))
    );
    let rest = avail.saturating_sub(w(&name) + w(&state));
    let count_w = if count_w <= rest { count_w } else { 0 };
    let rest = rest - count_w;
    let host = match view {
        Some(v) if rest > 2 => {
            let e = v.shown();
            let mut at = ssh_dialogs::target(&e);
            if e.port != DEFAULT_PORT {
                at.push_str(&format!(":{}", e.port));
            }
            format!("  {}", super::status_bar::shorten_left(&at, rest - 2))
        }
        _ => String::new(),
    };
    (format!("{name}{host}{state}"), count_w)
}
