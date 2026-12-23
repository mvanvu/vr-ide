//! The terminal panel (M5): a tab bar row, then the active terminal's grid in the theme's ANSI
//! palette, with the selection, a scrollback indicator, the exited banner and the program's
//! cursor while the panel has the keys. Also the status bar while the terminal is focused.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use vr_term::{Cell, Color as TermColor, CommandMark, CommandState, TermStatus};

use crate::app::App;
use crate::commands::terminal::{self as term, TerminalPanel};
use crate::divider::Divider;
use crate::theme::{AnsiPalette, ColorDepth, Theme};

pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.height == 0 || area.width == 0 || !app.terminal.visible {
        return;
    }
    let grid_area = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    term::fit(app, grid_area);
    term::snapshot_active(app);
    let focused = term::has_keys(app);
    let field = render_bar(frame.buffer_mut(), Rect { height: 1, ..area }, app, theme);
    if grid_area.height > 0 {
        let close = first_key(app, "file.close");
        let cursor = render_grid(
            frame.buffer_mut(),
            grid_area,
            &app.terminal,
            &app.links,
            &close,
            app.lang(),
            theme,
        );
        if let Some(pos) = cursor
            && focused
        {
            frame.set_cursor_position(pos);
        }
    }
    // An open rename field has the keys: the cursor is its own.
    if let Some(pos) = field {
        frame.set_cursor_position(pos);
    }
}

/// Draws the panel's tab bar in `row` (the panel's first row, or full screen's, AC-TM3);
/// returns the cell of the rename field's cursor while a tab's field is open and fully drawn.
pub(crate) fn render_bar(
    buf: &mut Buffer,
    row: Rect,
    app: &App,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let bar = tab_bar(app, row.width);
    render_tab_bar(buf, row, &app.terminal, &bar, theme)
}

/// The column between the editor and a panel on the right (T19): the gap between the two panels,
/// the window's background; dragging it sets the panel's width. Hovered or dragged it shows the
/// sash ([`divider_look`]).
pub fn render_separator(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || !app.terminal.visible {
        return;
    }
    let (style, glyph) = divider_look(app, theme, Divider::Vertical);
    for y in area.y..area.y + area.height {
        buf.set_string(area.x, y, glyph, style);
    }
}

/// The style and glyph of a panel divider: the gap (a blank cell of the window's background) at
/// rest; hovered or dragged, the sash colour, as a line of pixels in a window and as a heavy
/// line character in a terminal.
fn divider_look(app: &App, theme: &Theme, which: Divider) -> (Style, &'static str) {
    let gap = Style::default().bg(theme.text.bg.unwrap_or(Color::Reset));
    if app.divider_active() != Some(which) {
        return (gap, " ");
    }
    let glyph = match (app.pixel_window(), which) {
        (true, Divider::Vertical) => "\u{2590}",
        (true, Divider::Horizontal) => "\u{2584}",
        (false, Divider::Vertical) => "┃",
        (false, Divider::Horizontal) => "━",
    };
    (gap.patch(theme.sash), glyph)
}

/// The row between the editor and a panel at the bottom: the gap, like the right panel's column.
pub fn render_top_divider(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.height == 0 || !app.terminal.visible {
        return;
    }
    let (style, glyph) = divider_look(app, theme, Divider::Horizontal);
    for x in area.x..area.x + area.width {
        buf.set_string(x, area.y, glyph, style);
    }
}

/// The key shown for `cmd` (hints never hard-code keys, USER-1; D261).
fn first_key(app: &App, cmd: &str) -> String {
    app.key_hint(cmd)
}

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

/// How a focused terminal gives the keys back (D280): ctrl+` hides the panel; it reaches vr-ide
/// from a focused terminal always with the kitty protocol and, in a legacy terminal, while NUL is
/// not passed to the program (D214); otherwise only a click on the editor does.
fn leave_text(app: &App) -> String {
    if term::hide_key_works(app) {
        leave_hide(app)
    } else {
        app.t("terminal.view_click_editor").to_string()
    }
}

fn leave_hide(app: &App) -> String {
    app.tf(
        "terminal.view_hide",
        &[("key", &first_key(app, "terminal.toggle"))],
    )
}

/// What the panel's key hint says, in the state the panel is in: ctrl+` hides a shown panel
/// wherever the keys are (D280).
fn hint(app: &App) -> String {
    if !term::has_keys(app) {
        format!("{} ", leave_hide(app))
    } else {
        format!("{} ", leave_text(app))
    }
}

/// One drawn tab of the bar: which terminal, its label and where it sits (offset from the
/// bar's left edge, in cells); `close` is the offset of its 'x' inside the label, `None` when
/// the label is cut before it.
pub struct BarTab {
    /// Its place in the bar's list ([`term::bar_slots`]): a panel tab's index in the panel, as
    /// the panel tabs come first.
    pub index: usize,
    /// The terminal: a panel tab or, in full screen, an editor-strip terminal.
    pub slot: term::Slot,
    /// The tab of the terminal in view (marked in the accent, AC-TM4).
    pub active: bool,
    pub label: String,
    pub x: u16,
    pub width: u16,
    pub close: Option<u16>,
    /// The tab's open rename field (AC-TM6): its offset in the label and the cursor's offset
    /// in it; `None` when no field is open here or the label is cut through it.
    pub field: Option<(u16, u16)>,
}

/// The tab bar laid out for a width: the tabs drawn, a `+N` marker for those left out, the '+'
/// (new terminal, D280) and the hint when it fits. Rendering and the mouse hit test both use
/// it.
pub struct TabBar {
    pub tabs: Vec<BarTab>,
    pub more: Option<String>,
    /// Offset of the '+' button from the bar's left edge, [`PLUS_WIDTH`] cells wide.
    pub plus: Option<u16>,
    pub hint: Option<String>,
}

/// The '+' button after the tabs.
pub const PLUS: &str = " + ";
pub const PLUS_WIDTH: u16 = 3;
/// The end of each tab label: its close button and a space.
const CLOSE: &str = "x ";
/// The mark in front of every terminal tab's title (AC-TM4), as in the editor strip.
pub const GLYPH: &str = ">_";

/// A label never gets narrower than this while another layout is possible (" >_ …/alpha x ").
const MIN_LABEL: usize = 14;
/// A title alone never takes more than this, so one long title does not fill the bar.
const TITLE_MAX: usize = 32;
/// Cells of an open rename field (AC-TM6): fixed, so the tabs do not move while typing.
pub const FIELD_WIDTH: u16 = 16;

/// " >_ shop x ", " >_ htop [0] x " (exited with code 0; 'x' closes it); the title is cut
/// keeping its end (a numbered title keeps its number) so the label is at most `cap` cells wide.
fn tab_label(title: &str, exit: &str, cap: usize) -> String {
    let fixed = width_of(&format!(" {GLYPH} {exit} {CLOSE}"));
    let room = cap.saturating_sub(fixed).min(TITLE_MAX);
    let title = crate::ui::status_bar::shorten_left(title, room);
    format!(" {GLYPH} {title}{exit} {CLOSE}")
}

/// What an open rename field shows: the part of the text around the cursor, padded to
/// [`FIELD_WIDTH`] cells, and the cursor's offset in it.
pub fn field_view(input: &crate::ui::dialog::LineInput) -> (String, u16) {
    let (text, cursor) = input.view(FIELD_WIDTH);
    let pad = usize::from(FIELD_WIDTH).saturating_sub(width_of(&text));
    (format!("{text}{}", " ".repeat(pad)), cursor)
}

/// Labels for tabs `range` within `avail` cells, all cut to one common cap (the widest that
/// fits); `None` when that cap would be under [`MIN_LABEL`].
fn fit_labels(
    items: &[(String, String)],
    range: std::ops::Range<usize>,
    avail: usize,
) -> Option<Vec<String>> {
    let natural = |i: usize, cap: usize| {
        let (title, exit) = &items[i];
        tab_label(title, exit, cap)
    };
    let widest = range
        .clone()
        .map(|i| width_of(&natural(i, usize::MAX)))
        .max()
        .unwrap_or(0);
    let mut cap = widest;
    loop {
        let labels: Vec<String> = range.clone().map(|i| natural(i, cap)).collect();
        if labels.iter().map(|l| width_of(l)).sum::<usize>() <= avail {
            return Some(labels);
        }
        if cap <= MIN_LABEL {
            return None;
        }
        cap -= 1;
    }
}

/// Editor-strip terminal `k`'s title as the strip names it: its saved connection name (never
/// the server's title, SEC-S2-24) cut to the strip's cells with `…`, and ` (n)` from the
/// connection's second tab on.
fn strip_title(app: &App, k: usize) -> String {
    use crate::ui::tabs::{TAG_WIDTH, term_ordinal, truncate};
    let tab = &app.terminal.editor[k];
    let name = truncate(&tab.title(), TAG_WIDTH);
    match term_ordinal(app, k) {
        n if n > 1 && !tab.renamed() => format!("{name} ({n})"),
        _ => name,
    }
}

pub fn tab_bar(app: &App, width: u16) -> TabBar {
    let panel = &app.terminal;
    let slots = term::bar_slots(app);
    // The tab whose rename field is open shows the field in place of its title (AC-TM6).
    let mut field: Option<(usize, String, u16)> = None;
    let items: Vec<(String, String)> = slots
        .iter()
        .enumerate()
        .map(|(i, &slot)| {
            // Every slot names a tab (the list was just read from the panel).
            let Some(t) = panel.tab(slot) else {
                return (String::new(), String::new());
            };
            if let Some(input) = panel.rename_field(t.id()) {
                let (text, cursor) = field_view(input);
                field = Some((i, text.clone(), cursor));
                return (text, String::new());
            }
            let mut exit = match t.status() {
                TermStatus::Exited(code) => format!(" [{code}]"),
                TermStatus::ConnectionLost => app.t("remote_term.tab_lost").to_string(),
                TermStatus::Running => String::new(),
            };
            let title = match slot {
                term::Slot::Panel(i) => panel.label(i),
                term::Slot::Editor(k) => {
                    // As the strip says it: an SSH shell that has shown nothing yet (S6-a).
                    if t.starting() {
                        exit.insert_str(0, app.t("ssh_conn.tab_starting"));
                    }
                    strip_title(app, k)
                }
            };
            (title, exit)
        })
        .collect();
    let n = items.len();
    let width = usize::from(width);
    let shown = term::bar_active(app);
    let active = slots
        .iter()
        .position(|s| *s == shown)
        .unwrap_or(0)
        .min(n.saturating_sub(1));
    // Full screen says its way out on its status row.
    let hint = (!term::full_screen(app)).then(|| hint(app));
    let plus_w = usize::from(PLUS_WIDTH);
    let build = |range: std::ops::Range<usize>,
                 labels: Vec<String>,
                 more: Option<String>,
                 hint: Option<String>| {
        let mut x = 0u16;
        let tabs: Vec<BarTab> = range
            .zip(labels)
            .map(|(index, label)| {
                let w = width_of(&label) as u16;
                // The 'x' is clickable only when the whole label is drawn.
                let close = (label.ends_with(CLOSE) && usize::from(x + w) <= width)
                    .then(|| w - width_of(CLOSE) as u16);
                let field = field
                    .as_ref()
                    .filter(|(i, ..)| *i == index && usize::from(x + w) <= width)
                    .and_then(|(_, text, cursor)| {
                        let head = format!(" {GLYPH} ");
                        let whole = label
                            .strip_prefix(head.as_str())?
                            .starts_with(text.as_str());
                        whole.then(|| (width_of(&head) as u16, *cursor))
                    });
                let t = BarTab {
                    index,
                    slot: slots[index],
                    active: slots[index] == shown,
                    label,
                    x,
                    width: w,
                    close,
                    field,
                };
                x += w;
                t
            })
            .collect();
        let end = usize::from(x) + more.as_deref().map_or(0, width_of);
        let plus = (end + plus_w <= width).then_some(end as u16);
        TabBar {
            tabs,
            more,
            plus,
            hint,
        }
    };
    // The '+' always keeps its cells. Detail gives way in this order: long titles (cut keeping
    // the end), the hint, then tabs other than the active one (behind a `+N` marker), then the
    // hint again.
    let avail_with = |hint: &Option<String>| {
        width.saturating_sub(plus_w + hint.as_ref().map_or(0, |h| width_of(h) + 1))
    };
    for hint in [hint.clone(), None] {
        if let Some(labels) = fit_labels(&items, 0..n, avail_with(&hint)) {
            return build(0..n, labels, None, hint);
        }
    }
    for hint in [hint, None] {
        let avail = avail_with(&hint);
        for k in (1..n).rev() {
            let more = format!(" +{} ", n - k);
            let Some(room) = avail.checked_sub(width_of(&more)) else {
                continue;
            };
            let start = (active + 1).saturating_sub(k).min(n - k);
            if let Some(labels) = fit_labels(&items, start..start + k, room) {
                return build(start..start + k, labels, Some(more), hint);
            }
        }
    }
    // Narrower than one short label: the active tab alone, cut by the bar's edge (the '+' too
    // when it does not fit after it).
    let labels = items
        .get(active)
        .map(|(title, exit)| vec![tab_label(title, exit, width.saturating_sub(plus_w))])
        .unwrap_or_default();
    build(active..active + labels.len(), labels, None, None)
}

fn render_tab_bar(
    buf: &mut Buffer,
    row: Rect,
    panel: &TerminalPanel,
    bar: &TabBar,
    theme: &Theme,
) -> Option<(u16, u16)> {
    buf.set_style(row, theme.tab_bar);
    let right = row.x + row.width;
    let mut x = row.x;
    let mut cursor = None;
    for t in &bar.tabs {
        x = row.x + t.x;
        if x >= right {
            break;
        }
        let active = t.active;
        let style = if active {
            theme.tab_active
        } else {
            theme.tab_inactive
        };
        let exited = panel
            .tab(t.slot)
            .is_some_and(|t| matches!(t.status(), TermStatus::Exited(c) if c != 0));
        let style = if exited {
            style.patch(theme.tab_warning)
        } else {
            style
        };
        let (nx, _) = buf.set_stringn(x, row.y, &t.label, usize::from(right - x), style);
        // The `>_` mark: in the accent on the active tab (AC-TM4), muted on the others.
        let mark = if active { theme.focus.fg } else { theme.dim.fg };
        if let Some(fg) = mark {
            let w = (width_of(GLYPH) as u16).min(right.saturating_sub(x + 1));
            buf.set_style(Rect::new(x + 1, row.y, w, 1), Style::default().fg(fg));
        }
        // The close button in the muted colour, apart from the title (" >_ tmux x ").
        if let (Some(c), Some(fg)) = (t.close, theme.dim.fg)
            && x + c < right
        {
            buf.set_style(Rect::new(x + c, row.y, 1, 1), Style::default().fg(fg));
        }
        if let Some((at, cur)) = t.field {
            buf.set_style(Rect::new(x + at, row.y, FIELD_WIDTH, 1), theme.input);
            cursor = Some((x + at + cur, row.y));
        }
        x = nx;
    }
    if let Some(more) = &bar.more
        && x < right
    {
        let (nx, _) = buf.set_stringn(x, row.y, more, usize::from(right - x), theme.dim);
        x = nx;
    }
    if let Some(p) = bar.plus {
        let px = row.x + p;
        if px < right {
            let (nx, _) =
                buf.set_stringn(px, row.y, PLUS, usize::from(right - px), theme.tab_inactive);
            x = nx;
        }
    }
    if let Some(hint) = &bar.hint {
        let hw = width_of(hint) as u16;
        if x + 1 + hw <= right {
            buf.set_stringn(right - hw, row.y, hint, usize::from(hw), theme.dim);
        }
    }
    cursor
}

/// Draws the active terminal, with the ctrl+hovered link of `links` underlined (AC-L5) in the
/// panel and in full screen alike; returns where its cursor is when it should be shown.
pub(crate) fn render_grid(
    buf: &mut Buffer,
    area: Rect,
    panel: &TerminalPanel,
    links: &crate::links::Links,
    close_key: &str,
    lang: crate::i18n::Lang,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let hover = Some((links, crate::links::Pane::Terminal));
    render_tab_grid(buf, area, panel.active_tab(), hover, close_key, lang, theme)
}

/// Draws `tab` (the panel background alone without one) with its selection, the ctrl+hovered
/// link of `hover` and, on an ended program, its banner; returns where its cursor is when it
/// should be shown. The panel, the full-screen view and the editor area draw through it.
pub(crate) fn render_tab_grid(
    buf: &mut Buffer,
    area: Rect,
    tab: Option<&term::TermTab>,
    hover: Option<(&crate::links::Links, crate::links::Pane)>,
    close_key: &str,
    lang: crate::i18n::Lang,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let Some(tab) = tab else {
        render_cells(buf, area, None, None, theme);
        return None;
    };
    let cursor = render_cells(buf, area, Some(tab), hover, theme);
    render_mark_hover(buf, area, tab, lang, theme);
    let w = usize::from(area.width);
    // An SSH tab whose shell has shown nothing yet says what it waits for (S6-a), dim, on
    // its first row; the name is the saved connection's, never the server's, cut as the tab
    // label cuts it (16 cells with `…`).
    if tab.starting() && tab.conn().is_some() && area.height > 0 {
        let name = crate::ui::tabs::truncate(&tab.title(), crate::ui::tabs::TAG_WIDTH);
        let text = crate::i18n::tf(lang, "ssh_conn.term_starting", &[("name", &name)]);
        // A cut name already ends with `…`; the text's own one is not doubled.
        let text = match text.strip_suffix('…') {
            Some(head) if name.ends_with('…') => head.to_string(),
            _ => text,
        };
        buf.set_stringn(area.x, area.y, text, w, theme.dim);
        return None;
    }
    let status = tab.status();
    if status != TermStatus::Running {
        let y = area.y + area.height - 1;
        let row = Rect::new(area.x, y, area.width, 1);
        // VS Code's `formatMessageForTerminal`: a reversed ` * ` badge, then the message in the
        // terminal's own colours. The banner covers a hovered link on this row: its underline
        // goes with it.
        let plain = Style::new().fg(theme.terminal_fg).bg(theme.terminal_bg);
        buf.set_style(row, plain.remove_modifier(Modifier::UNDERLINED));
        // Both actions stay visible: the wording shortens before anything is cut.
        let code = match status {
            TermStatus::Exited(code) => code,
            _ => 0,
        };
        let args: [(&str, &dyn std::fmt::Display); 2] =
            [("code", &code), ("close_key", &close_key)];
        use crate::i18n::tf;
        let forms = if status == TermStatus::ConnectionLost {
            // A server PTY whose link dropped (AC-R15, D32).
            vec![
                tf(lang, "remote_term.lost_long", &args),
                tf(lang, "remote_term.lost_mid", &args),
                tf(lang, "remote_term.lost_short", &args),
            ]
        } else {
            // The verbs stay while a form with them fits (D-UX4-29).
            vec![
                tf(lang, "terminal.exit_long", &args),
                tf(lang, "terminal.exit_mid", &args),
                tf(lang, "terminal.exit_tight", &args),
                tf(lang, "terminal.exit_short", &args),
            ]
        };
        let room = w.saturating_sub(BADGE_WIDTH);
        let text = forms
            .iter()
            .find(|t| width_of(t) <= room)
            .or(forms.last())
            .expect("forms");
        let badge = Style::new().fg(theme.terminal_bg).bg(theme.terminal_fg);
        let (x, _) = buf.set_stringn(area.x, y, BADGE, w, badge);
        buf.set_stringn(x, y, text, room, plain);
        return None;
    }
    cursor
}

/// Draws `tab`'s grid (the panel background alone without a tab) with its selection and the
/// scrollback indicator; returns where the program's cursor is when it is shown. The terminal
/// panel and the full-screen view both draw through it. `hover` underlines the
/// ctrl+hovered link of that pane, under the indicator and any banner drawn after.
pub(crate) fn render_cells(
    buf: &mut Buffer,
    area: Rect,
    tab: Option<&term::TermTab>,
    hover: Option<(&crate::links::Links, crate::links::Pane)>,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let depth = ColorDepth::detect();
    let blank = Cell {
        ch: " ".into(),
        ..Cell::default()
    };
    buf.set_style(area, theme_cell_style(&blank, theme, depth));
    let tab = tab?;
    render_marks(buf, area, tab, theme);
    let area = term::cells_area(Some(tab), area);
    let g = &tab.grid;
    let (w, h) = (usize::from(area.width), usize::from(area.height));
    for r in 0..g.rows.min(h) {
        let y = area.y + r as u16;
        for c in 0..g.cols.min(w) {
            let Some(cell) = g.cell(r, c) else {
                continue;
            };
            let x = area.x + c as u16;
            let mut style = theme_cell_style(cell, theme, depth);
            if g.selection.is_some_and(|s| s.contains(r, c)) {
                style = style.bg(theme.terminal_selection);
            }
            // The spacer of a wide character is covered by it; a wide character that would
            // stick out of the panel is drawn as a blank.
            // Concealed text (SGR 8) is not drawn at all, whatever its colours.
            let blank = cell.flags.wide_spacer || cell.ch.is_empty() || cell.flags.hidden;
            let symbol = if blank || (cell.flags.wide && c + 1 >= w) {
                " "
            } else {
                cell.ch.as_str()
            };
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
    // http(s) URLs are always underlined in the link colour (AC-TM2); concealed cells stay
    // blank. The spans come with the snapshot, so a frame does no text scan.
    let link = Style::new()
        .fg(theme.info.fg.unwrap_or(theme.terminal_fg))
        .add_modifier(Modifier::UNDERLINED);
    for s in tab.urls().iter().filter(|s| s.row < h) {
        for c in s.start..s.end.min(w).min(g.cols) {
            if g.cell(s.row, c).is_some_and(|cell| !cell.flags.hidden) {
                buf[(area.x + c as u16, area.y + s.row as u16)].set_style(link);
            }
        }
    }
    if let Some((links, pane)) = hover {
        crate::links::underline(buf, area, links, pane, g, theme.popup);
    }
    if tab.scroll > 0 {
        let text = format!(" ↑ {}/{} ", tab.scroll, g.scrollback_len);
        let tw = width_of(&text).min(w) as u16;
        let style = theme.popup.patch(theme.info);
        buf.set_stringn(area.x + area.width - tw, area.y, &text, w, style);
    }
    let cur = g.cursor;
    (tab.scroll == 0 && cur.visible && cur.row < h && cur.col < w)
        .then(|| (area.x + cur.col as u16, area.y + cur.row as u16))
}

/// The badge in front of the exited line (VS Code's `formatMessageForTerminal`).
const BADGE: &str = " * ";
const BADGE_WIDTH: usize = 3;

/// Mark of a command whose prompt is shown and whose end is not known (VS Code's `circle`).
pub const MARK_PENDING: &str = "○";
/// Mark of a command that ended with exit code 0 (VS Code's `circle-filled`).
pub const MARK_SUCCESS: &str = "●";
/// Mark of a command that failed (VS Code's `error-small`).
pub const MARK_ERROR: &str = "×";

/// The command marks in `tab`'s gutter, the first column of `area`: one on the first row of each
/// prompt, in VS Code's decoration colours; the target of the last jump in the focus colour.
fn render_marks(buf: &mut Buffer, area: Rect, tab: &term::TermTab, theme: &Theme) {
    if tab.gutter() == 0 || area.width <= tab.gutter() {
        return;
    }
    for m in tab
        .commands
        .iter()
        .filter(|m| m.row < usize::from(area.height))
    {
        let (symbol, colour) = match m.state {
            CommandState::Pending | CommandState::Running => {
                (MARK_PENDING, theme.term_mark_default)
            }
            CommandState::Success => (MARK_SUCCESS, theme.term_mark_success),
            CommandState::Failed(_) => (MARK_ERROR, theme.term_mark_error),
        };
        let style = match (m.current, theme.focus.fg) {
            (true, Some(focus)) => Style::new().fg(theme.terminal_bg).bg(focus),
            _ => Style::new().fg(colour).bg(theme.terminal_bg),
        };
        buf[(area.x, area.y + m.row as u16)]
            .set_symbol(symbol)
            .set_style(style);
    }
}

/// The hover of the command mark under the pointer: one row under the mark (over it on the
/// last row), right of the gutter, cut to the area's width.
fn render_mark_hover(
    buf: &mut Buffer,
    area: Rect,
    tab: &term::TermTab,
    lang: crate::i18n::Lang,
    theme: &Theme,
) {
    let Some(row) = tab.mark_hover else {
        return;
    };
    let Some(mark) = tab.commands.iter().find(|m| m.row == row) else {
        return;
    };
    let Some(text) = command_hover(lang, mark, std::time::Instant::now()) else {
        return;
    };
    let cells = term::cells_area(Some(tab), area);
    let h = usize::from(area.height);
    let y = if row + 1 < h {
        row + 1
    } else {
        row.saturating_sub(1)
    };
    if cells.width == 0 || y >= h {
        return;
    }
    let text = format!(" {text} ");
    let w = width_of(&text).min(usize::from(cells.width)) as u16;
    let y = area.y + y as u16;
    buf.set_style(Rect::new(cells.x, y, w, 1), theme.popup);
    buf.set_stringn(cells.x, y, &text, usize::from(w), theme.popup);
}

/// What a command mark's hover says (VS Code's `getTerminalDecorationHoverContent`): when the
/// command ran, how long it took and how it failed; nothing while it runs or before it ran.
pub fn command_hover(
    lang: crate::i18n::Lang,
    mark: &CommandMark,
    now: std::time::Instant,
) -> Option<String> {
    use crate::i18n::tf;
    let code = match mark.state {
        CommandState::Success => None,
        CommandState::Failed(code) => Some(code),
        CommandState::Pending | CommandState::Running => return None,
    };
    let ago = from_now(lang, now.saturating_duration_since(mark.started?));
    let took = mark.took.map(|d| duration_text(lang, d));
    Some(match (took, code) {
        (Some(took), Some(-1)) => tf(
            lang,
            "terminal.cmd_failed_took",
            &[("ago", &ago), ("took", &took)],
        ),
        (Some(took), Some(code)) => tf(
            lang,
            "terminal.cmd_failed_code_took",
            &[("ago", &ago), ("took", &took), ("code", &code)],
        ),
        (Some(took), None) => tf(
            lang,
            "terminal.cmd_success_took",
            &[("ago", &ago), ("took", &took)],
        ),
        (None, Some(-1)) => tf(lang, "terminal.cmd_failed", &[("ago", &ago)]),
        (None, Some(code)) => tf(
            lang,
            "terminal.cmd_failed_code",
            &[("ago", &ago), ("code", &code)],
        ),
        (None, None) => tf(lang, "terminal.cmd_success", &[("ago", &ago)]),
    })
}

/// JavaScript's `Math.round` of a non-negative value.
fn round(v: f64) -> u64 {
    (v + 0.5).floor() as u64
}

/// How long ago, as VS Code's `fromNow(date, true)` (src/vs/base/common/date.ts) words it.
pub fn from_now(lang: crate::i18n::Lang, elapsed: std::time::Duration) -> String {
    use crate::i18n::{pick, tf};
    const MINUTE: u64 = 60;
    const HOUR: u64 = MINUTE * 60;
    const DAY: u64 = HOUR * 24;
    const WEEK: u64 = DAY * 7;
    const MONTH: u64 = DAY * 30;
    const YEAR: u64 = DAY * 365;
    let seconds = round(elapsed.as_millis() as f64 / 1000.0);
    if seconds < 30 {
        return crate::i18n::t(lang, "terminal.ago_now").to_string();
    }
    let per = |unit: u64| round(seconds as f64 / unit as f64);
    let n = match seconds {
        s if s < MINUTE => s,
        s if s < HOUR => per(MINUTE),
        s if s < DAY => per(HOUR),
        s if s < WEEK => per(DAY),
        s if s < MONTH => per(WEEK),
        s if s < YEAR => per(MONTH),
        _ => per(YEAR),
    };
    let a: [(&str, &dyn std::fmt::Display); 1] = [("n", &n)];
    let c = n as usize;
    match seconds {
        s if s < MINUTE => pick(
            c,
            tf(lang, "terminal.ago_sec", &a),
            tf(lang, "terminal.ago_secs", &a),
        ),
        s if s < HOUR => pick(
            c,
            tf(lang, "terminal.ago_min", &a),
            tf(lang, "terminal.ago_mins", &a),
        ),
        s if s < DAY => pick(
            c,
            tf(lang, "terminal.ago_hr", &a),
            tf(lang, "terminal.ago_hrs", &a),
        ),
        s if s < WEEK => pick(
            c,
            tf(lang, "terminal.ago_day", &a),
            tf(lang, "terminal.ago_days", &a),
        ),
        s if s < MONTH => pick(
            c,
            tf(lang, "terminal.ago_wk", &a),
            tf(lang, "terminal.ago_wks", &a),
        ),
        s if s < YEAR => pick(
            c,
            tf(lang, "terminal.ago_mo", &a),
            tf(lang, "terminal.ago_mos", &a),
        ),
        _ => pick(
            c,
            tf(lang, "terminal.ago_yr", &a),
            tf(lang, "terminal.ago_yrs", &a),
        ),
    }
}

/// A duration as VS Code's `getDurationString(ms)` (src/vs/base/common/date.ts) words it.
pub fn duration_text(lang: crate::i18n::Lang, took: std::time::Duration) -> String {
    use crate::i18n::tf;
    let ms = took.as_millis() as u64;
    let seconds = ms as f64 / 1000.0;
    if seconds < 1.0 {
        tf(lang, "terminal.took_ms", &[("n", &ms)])
    } else if seconds < 60.0 {
        tf(lang, "terminal.took_s", &[("n", &seconds)])
    } else if seconds < 3600.0 {
        tf(lang, "terminal.took_mins", &[("n", &round(seconds / 60.0))])
    } else if seconds < 86400.0 {
        tf(
            lang,
            "terminal.took_hrs",
            &[("n", &round(seconds / 3600.0))],
        )
    } else {
        tf(
            lang,
            "terminal.took_days",
            &[("n", &round(seconds / 86400.0))],
        )
    }
}

/// Status bar while the terminal has the focus: the TERM badge, its title, and which terminal of
/// how many at what size.
pub fn render_status(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    let p = &app.terminal;
    let copied = p.copied_until.map(|_| app.t("terminal.copied"));
    // A remote window's link segment sits left of `area`: it gives way when the message would be cut.
    let area = match copied {
        Some(c) if usize::from(area.width) < width_of(" TERM ") + width_of(c) + 1 => {
            app.layout.status
        }
        _ => area,
    };
    let width = usize::from(area.width);
    // The terminal with the keys: the panel's active tab, or the SSH tab shown in the editor area.
    let slot = term::focus_slot(app);
    let Some(tab) = slot.and_then(|s| p.tab(s)) else {
        return;
    };
    let badge = if width >= 20 { " TERM " } else { " T " };
    buf.set_stringn(area.x, area.y, badge, width, theme.mode_term);
    let bw = width_of(badge).min(width);
    let (cols, rows) = tab.size();
    let state = match tab.status() {
        TermStatus::Running => String::new(),
        TermStatus::Exited(code) => app.tf("terminal.view_exited", &[("code", &code)]),
        TermStatus::ConnectionLost => app.t("terminal.view_lost").to_string(),
    };
    let ((i, n), out, label) = match slot {
        // An SSH tab in the strip is left by a click or f1 like the editor (S6-d): no hint.
        Some(term::Slot::Editor(k)) => ((k + 1, p.editor.len()), None, tab.title()),
        _ => (
            (p.active + 1, p.tabs.len()),
            Some(leave_text(app)),
            p.label(p.active),
        ),
    };
    // The way out of a focused terminal outranks its size: the size gives way first.
    let rights: Vec<(String, usize)> = match out {
        Some(out) => vec![
            (format!(" {i}/{n} · {cols}×{rows} · {out} "), 6),
            (format!(" {i}/{n} · {out} "), 2),
            (format!(" {i}/{n} · {cols}×{rows} "), 6),
            (format!(" {i}/{n} "), 0),
        ],
        None => vec![
            (format!(" {i}/{n} · {cols}×{rows} "), 6),
            (format!(" {i}/{n} "), 0),
        ],
    };
    let room = width - bw;
    let x = area.x + bw as u16;
    // The copied message takes the title's place and is never cut for the right side.
    let need = |title_min: usize| copied.map_or(title_min, |c| width_of(c) + 1);
    // Which terminal of how many always shows (the size first gives way); the title is cut
    // keeping its end, the directory of `user@host: dir`.
    let right = rights
        .iter()
        .find(|(r, title_min)| width_of(r) + need(*title_min) <= room)
        .or_else(|| {
            let fits = |(r, _): &&(String, usize)| copied.is_none() && width_of(r) <= room;
            rights.iter().find(fits)
        })
        .map(|(r, _)| r);
    let rw = right.map_or(0, |r| width_of(r));
    let title = copied.map_or_else(|| format!("{label}{state}"), str::to_string);
    let style = copied.map_or(theme.status, |_| theme.status.patch(theme.info));
    let left = format!(
        " {}",
        crate::ui::status_bar::shorten_left(&title, (room - rw).saturating_sub(1))
    );
    buf.set_stringn(x, area.y, &left, room - rw, style);
    if let Some(right) = right {
        buf.set_stringn(
            area.x + (width - rw) as u16,
            area.y,
            right,
            rw,
            theme.status,
        );
    }
}

/// Style of one terminal cell: ANSI 0-15 and the default colours through the theme (FR-26:
/// default-coloured cells take `terminal_fg` / `terminal_bg`), 256-colour values as they are,
/// true-colour values at the depth of vr-ide's own terminal. Every terminal view (the panel, the
/// full-screen view) draws through this.
pub fn theme_cell_style(cell: &Cell, theme: &Theme, depth: ColorDepth) -> Style {
    style_with(
        cell,
        theme.ansi_palette(),
        (theme.terminal_fg, theme.terminal_bg),
        depth,
    )
}

/// Palette-only variant for unit tests of the colour mapping; not for drawing.
#[cfg(test)]
pub(crate) fn cell_style(cell: &Cell, palette: Option<&AnsiPalette>, depth: ColorDepth) -> Style {
    let defaults = palette.map_or((Color::Reset, Color::Reset), |p| (p.fg, p.bg));
    style_with(cell, palette, defaults, depth)
}

fn style_with(
    cell: &Cell,
    palette: Option<&AnsiPalette>,
    (default_fg, default_bg): (Color, Color),
    depth: ColorDepth,
) -> Style {
    let resolve = |c: TermColor, fg: bool| match (c, palette) {
        (TermColor::Default, _) => {
            if fg {
                default_fg
            } else {
                default_bg
            }
        }
        (TermColor::Indexed(i), Some(p)) if i < 16 => p.colors[usize::from(i)],
        (TermColor::Indexed(i), _) => Color::Indexed(i),
        (TermColor::Rgb(r, g, b), _) => {
            depth.color(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
        }
    };
    let f = cell.flags;
    // Bold text in a base colour (0-7) draws in its bright pair, as VS Code does by default
    // (`terminal.integrated.drawBoldTextInBrightColors`): xterm.js brightens the colour the text
    // is drawn in, so under inverse that is the cell's background colour.
    let bright = |c: TermColor, fg: bool| match (c, palette) {
        (TermColor::Indexed(i), Some(p)) if f.bold && i < 8 && fg != f.inverse => p.bold_colour(i),
        _ => resolve(c, fg),
    };
    let (mut fg, mut bg) = (bright(cell.fg, true), bright(cell.bg, false));
    let mut m = Modifier::empty();
    if f.inverse {
        // The terminal's own default colours are unknown here; it swaps them itself.
        if fg == Color::Reset || bg == Color::Reset {
            m |= Modifier::REVERSED;
        } else {
            std::mem::swap(&mut fg, &mut bg);
        }
    }
    if f.hidden {
        fg = bg;
    }
    for (on, flag) in [
        (f.bold, Modifier::BOLD),
        (f.italic, Modifier::ITALIC),
        (f.underline, Modifier::UNDERLINED),
        (f.dim, Modifier::DIM),
        (f.strikeout, Modifier::CROSSED_OUT),
    ] {
        if on {
            m |= flag;
        }
    }
    Style::default().fg(fg).bg(bg).add_modifier(m)
}
