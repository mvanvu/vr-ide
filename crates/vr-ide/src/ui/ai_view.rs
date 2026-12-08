//! The AI panel (ui-spec S1, S2): a tab bar row of agent sessions, then the active session's
//! grid on the terminal panel's colours (the same renderer) or the session picker; its
//! separator; the status bar while it has the keys.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use crate::ai::{self, AiPanel, picker};
use crate::app::App;
use crate::theme::Theme;

/// The '+' at the right end of the bar (opens the picker).
pub const PLUS: &str = " + ";
pub const PLUS_WIDTH: u16 = 3;
/// The active tab's close button and its space.
const CLOSE: &str = "x ";
/// The attention mark (D9) after a label.
const MARK: &str = "◆ ";
/// After the number of a tab whose account is at 90 % or more while its percent is not shown.
const WARN_MARK: &str = "!";
/// Picker rows start on this line of the grid area (a blank line, the title, a blank line).
pub const PICKER_ROWS_AT: usize = 3;

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.height == 0 || area.width == 0 || !app.ai.visible {
        return;
    }
    let below_bar = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    // L2-A: the open changes list takes the top of the session's area.
    crate::ai::board_tab::sync(app);
    crate::ai::monitor_tab::sync(app);
    let board = crate::ai::board_tab::shown(app);
    let monitor = crate::ai::monitor_tab::shown(app);
    let list_rows = if app.ai.picker_active() || board || monitor {
        0
    } else {
        crate::ui::ai_changes::render_list(frame.buffer_mut(), below_bar, app, theme)
    };
    app.ai.list_rows = list_rows;
    let grid = Rect::new(
        below_bar.x,
        below_bar.y + list_rows,
        below_bar.width,
        below_bar.height - list_rows,
    );
    ai::fit(app, grid);
    ai::snapshot_active(app);
    let focused = ai::has_keys(app) && !ai::review::list_has_keys(app);
    let bar = tab_bar(app, area.width);
    let buf = frame.buffer_mut();
    render_tab_bar(buf, Rect { height: 1, ..area }, &app.ai, &bar, theme);
    if grid.height == 0 {
        return;
    }
    if board {
        crate::ui::orch_board::render(buf, grid, app, theme);
        return;
    }
    if monitor {
        crate::ui::orch_monitor::render(buf, grid, app, theme);
        return;
    }
    if app.ai.picker_active() {
        render_picker(buf, grid, app, theme);
        return;
    }
    let Some(s) = app.ai.active_session() else {
        return;
    };
    let reserved = reserved_rows(app, s, grid);
    let cells = Rect {
        height: grid.height - reserved,
        ..grid
    };
    let bar = bar_rect(s, grid, reserved);
    let cells = Rect {
        width: cells.width - u16::from(bar.is_some()),
        ..cells
    };
    if let Some(bar) = bar {
        crate::ui::scrollbar::render(buf, bar, s.tab.grid.scrollback_len, s.tab.scroll, theme);
    }
    let cursor = crate::ui::terminal_view::render_cells(
        buf,
        cells,
        Some(&s.tab),
        app.ai.selection,
        Some((&app.links, crate::links::Pane::Ai)),
        theme,
    );
    let exited = exited_lines(app, s, grid.width);
    if !exited.is_empty() {
        let below = if reserved > 0 {
            Rect::new(grid.x, cells.y + cells.height, grid.width, reserved)
        } else {
            cells
        };
        render_exited(buf, below, &exited, theme);
        return;
    }
    if let Some(pos) = cursor
        && focused
    {
        frame.set_cursor_position(pos);
    }
}

/// The tab menu (AC-12, AC-13): a box under the right-clicked tab, its border and title in the
/// AI accent; the usage lines, a rule, the accounts (the current one marked, each one's usage
/// on the right, dim), a rule, Rename / Close. Rows that cannot be chosen are never highlighted.
/// Drawn with the overlays, over the panel's separator and whatever lies left of the panel,
/// never over the notice and status rows below it.
pub fn render_menu(buf: &mut Buffer, app: &mut App, theme: &Theme) {
    let l = app.layout;
    let screen = Rect::new(0, 0, l.status.x + l.status.width, l.ai.y + l.ai.height);
    let p = &mut app.ai;
    let gone = p
        .menu
        .as_ref()
        .is_some_and(|m| !p.sessions.iter().any(|s| s.serial == m.serial));
    if !p.visible || gone || screen.height < 2 {
        p.menu = None;
    }
    let Some(menu) = &mut p.menu else {
        return;
    };
    menu.place(screen);
    let rect = menu.area;
    if rect.width < 4 || rect.height < 3 {
        return;
    }
    use ratatui::widgets::{Block, Clear, Widget};
    let accent = Style::default().fg(theme.ai_accent());
    Clear.render(rect, buf);
    Block::bordered()
        .title(Span::styled(format!(" {} ", menu.title), accent))
        .style(theme.popup)
        .border_style(theme.popup_border.patch(accent))
        .render(rect, buf);
    let x0 = rect.x + 1;
    let inner = rect.width - 2;
    let end = x0 + inner;
    let names = menu.name_width() as u16;
    let mark_w = width_of(ai::tab_menu::CURRENT) as u16;
    // Scrolled by `place` so the selected row is among the drawn ones (D58).
    for (i, row) in menu
        .rows
        .iter()
        .enumerate()
        .skip(menu.top)
        .take(menu.visible())
    {
        let y = rect.y + 1 + (i - menu.top) as u16;
        let sel = i == menu.selected && row.enabled();
        let base = if sel {
            theme.list_selected
        } else {
            theme.popup
        };
        let dim = if sel { base } else { base.patch(theme.dim) };
        buf.set_style(Rect::new(x0, y, inner, 1), base);
        let room = |x: u16| usize::from(end.saturating_sub(x + 1));
        let text_x = x0 + 1;
        match row {
            ai::tab_menu::Row::Info(t) => {
                buf.set_stringn(text_x, y, t, room(text_x), base);
            }
            ai::tab_menu::Row::Rule => {
                buf.set_string(x0, y, "─".repeat(usize::from(inner)), theme.popup_border);
            }
            ai::tab_menu::Row::Account {
                name,
                current,
                usage,
            } => {
                if *current {
                    buf.set_stringn(text_x, y, ai::tab_menu::CURRENT, room(text_x), accent);
                }
                let name_x = text_x + mark_w;
                buf.set_stringn(name_x, y, name, room(name_x), base);
                let uw = width_of(usage) as u16;
                let ux = end.saturating_sub(uw + 1);
                if uw > 0 && ux > text_x + names {
                    let style = if usage.starts_with("limited") && !sel {
                        base.patch(theme.warning)
                    } else {
                        dim
                    };
                    buf.set_string(ux, y, usage, style);
                }
            }
            ai::tab_menu::Row::RemoveAccount(name) => {
                let x = text_x + mark_w;
                buf.set_stringn(x, y, name, room(x), base);
            }
            ai::tab_menu::Row::Remove | ai::tab_menu::Row::Rename | ai::tab_menu::Row::Close => {
                let word = match row {
                    ai::tab_menu::Row::Remove => ai::tab_menu::REMOVE,
                    ai::tab_menu::Row::Rename => ai::tab_menu::RENAME,
                    _ => ai::tab_menu::CLOSE,
                };
                let x = text_x + mark_w;
                buf.set_stringn(x, y, word, room(x), base);
            }
        }
    }
}

/// The column left of the panel, in the AI accent, in the focus colour while the panel has the
/// keys. With the panel over the whole area the explorer's edge shows the focus instead.
pub fn render_separator(buf: &mut Buffer, app: &App, theme: &Theme) {
    let l = app.layout;
    let focus = ai::has_keys(app);
    if l.ai_sep.width > 0 {
        let style = if focus {
            theme.focus
        } else {
            Style::default().fg(theme.ai_accent())
        };
        for y in l.ai_sep.y..l.ai_sep.y + l.ai_sep.height {
            buf.set_string(l.ai_sep.x, y, "│", style);
        }
    } else if focus && l.ai.width > 0 && l.explorer.width > 0 {
        let x = l.explorer.x + l.explorer.width - 1;
        for y in l.explorer.y..l.explorer.y + l.explorer.height {
            buf.set_style(Rect::new(x, y, 1, 1), theme.focus);
        }
    }
}

/// `[exited 0] enter: start again (claude --continue)`, wrapped to `width`; empty while the
/// session's program runs.
pub(crate) fn exited_lines(app: &App, s: &ai::AiSession, width: u16) -> Vec<String> {
    let again = || {
        app.settings
            .ai_tools
            .iter()
            .find(|t| t.name == s.tool)
            .map(|t| {
                // The server runs its own `claude` / `codex`: a local command path means
                // nothing there and is not shown.
                if !ai::session_place(app, s).is_local() {
                    let server = vr_config::AiTool {
                        command: t.name.clone(),
                        ..t.clone()
                    };
                    return ai::spawn::command_line(&server, ai::spawn::again_mode(t));
                }
                ai::spawn::command_line(t, ai::spawn::again_mode(t))
            })
    };
    // An SSH workspace's session whose link dropped keeps its last screen (AC-R15, D32).
    if s.tab.status() == vr_term::TermStatus::ConnectionLost {
        let text = match again() {
            Some(command) => app.tf("remote_ai.lost_again", &[("command", &command)]),
            None => app.t("remote_ai.lost").to_string(),
        };
        return wrap(&text, usize::from(width));
    }
    let Some(code) = ai::exit_code(s) else {
        return Vec::new();
    };
    let again = again().map(|c| format!(" ({c})")).unwrap_or_default();
    wrap(
        &format!("[exited {code}] enter: start again{again}"),
        usize::from(width),
    )
}

/// The scroll bar's column at the right edge of the session's grid when there is history to
/// scroll through (none on the alternate screen, which has no scrollback of its own). The
/// program's PTY is one column narrower while it shows (`ai::fit`), so nothing wraps wrongly.
pub(crate) fn bar_rect(s: &ai::AiSession, grid: Rect, reserved: u16) -> Option<Rect> {
    let height = grid.height.saturating_sub(reserved);
    if s.tab.grid.scrollback_len > 0 && !s.tab.grid.modes.alt_screen {
        s.bar_latched.set(true);
    }
    let on = s.bar_latched.get() && !s.tab.grid.modes.alt_screen;
    (on && grid.width >= 3 && height >= 2)
        .then(|| Rect::new(grid.x + grid.width - 1, grid.y, 1, height))
}

/// Rows kept below an exited session's grid for its exited line (D15), so the line covers
/// nothing the program printed; the program keeps at least one row.
pub(crate) fn reserved_rows(app: &App, s: &ai::AiSession, grid: Rect) -> u16 {
    let n = exited_lines(app, s, grid.width).len();
    u16::try_from(n)
        .unwrap_or(u16::MAX)
        .min(grid.height.saturating_sub(1))
}

/// The exited line in `area`, the rows reserved for it (the grid's last row when there are
/// none).
fn render_exited(buf: &mut Buffer, area: Rect, lines: &[String], theme: &Theme) {
    let n = lines.len().min(usize::from(area.height.max(1)));
    let top = (area.y + area.height).saturating_sub(n as u16);
    for (i, line) in lines.iter().take(n).enumerate() {
        let y = top + i as u16;
        buf.set_style(Rect::new(area.x, y, area.width, 1), theme.popup);
        buf.set_stringn(area.x, y, line, usize::from(area.width), theme.popup);
    }
}

/// Greedy wrap at spaces; a word longer than a row is cut.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let last = lines.last_mut().expect("one line");
        let need = width_of(last) + usize::from(!last.is_empty()) + width_of(word);
        if need > width && !last.is_empty() {
            lines.push(word.to_string());
        } else {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        }
    }
    lines
}

// ---- tab bar ----------------------------------------------------------------------------------

/// One drawn tab: which one (a session, or the picker at `sessions.len()`), its text, where it
/// sits (offset from the bar's left edge), the offset of its 'x' and of its folder.
pub struct BarTab {
    pub index: usize,
    pub label: String,
    pub x: u16,
    pub width: u16,
    pub close: Option<u16>,
    folder: Option<(u16, u16)>,
    mark: Option<u16>,
    /// What is drawn in the warning colour (offset, width): the usage percent at 90 % or more,
    /// or the `!` after the number of such a tab whose percent is not shown.
    warn: Option<(u16, u16)>,
}

/// The tab bar laid out for a width; rendering and the mouse hit test use it.
pub struct TabBar {
    pub tabs: Vec<BarTab>,
    /// `+N` (`+N◆`) for tabs left out, and its offset.
    pub more: Option<(String, u16)>,
    /// Offset of the '+' (absent while the picker is open).
    pub plus: Option<u16>,
    /// `±N`, the active session's change count, and its offset (a click opens the list).
    pub changes: Option<(String, u16)>,
}

/// A tab's text, its folder (offset, width), its mark's offset, its 'x''s offset and the part
/// in the warning colour (offset, width).
struct TabText {
    text: String,
    folder: Option<(u16, u16)>,
    mark: Option<u16>,
    close: Option<u16>,
    warn: Option<(u16, u16)>,
}

struct Item {
    index: usize,
    num: usize,
    full: String,
    short: String,
    folder: Option<String>,
    mark: bool,
    active: bool,
    /// The usage suffix labelled, as the compact pair and with the window nearer its limit only
    /// (` 5h 63% wk 41%`, ` 63/41%`, ` 63%` or ` 91%w`), each with its part that warns (AC-4).
    usage: Option<[ai::usage::Suffix; 3]>,
    /// A window is at the warning percent: without a suffix that warns, a `!` tells it (D39).
    warns: bool,
    /// Auto-switch is off for a session that could switch (AC-7): the label is followed by
    /// [`ai::switch::OFF_MARK`], which gives way together with the usage suffix.
    off: bool,
}

/// The text of one tab at fit level `level` (ui-spec S1): 0 full; 1 inactive tabs drop the
/// folder; 2 the active tab drops its folder, inactive tabs show what tells them apart; 3 inactive
/// tabs show their number only. `form`: the usage suffix labelled (0), as the compact pair (1),
/// the window nearer its limit only (2) or none (3). `close`: past level 1, an active tab with usage still
/// shows its `x`.
fn tab_text(it: &Item, level: u8, form: usize, close: bool) -> TabText {
    let with_usage = form < 3;
    let label = match (it.active, level) {
        (false, 3) => String::new(),
        (false, 2) => it.short.clone(),
        _ => it.full.clone(),
    };
    let folder = it
        .folder
        .as_ref()
        .filter(|_| level == 0 || (it.active && level < 2));
    // The suffix follows any label that is shown, the short one included (it tells an account
    // near its limit apart); its leading space is not painted. Without it, a `!` after the
    // number carries the warning, so it is never told by colour alone (D39).
    let suffix = it
        .usage
        .as_ref()
        .and_then(|u| u.get(form))
        .filter(|_| !label.is_empty());
    let mut s = format!(" {}", it.num);
    let mut warn = None;
    if it.warns && suffix.is_none_or(|s| s.warn.is_none()) {
        warn = Some((width_of(&s) as u16, 1));
        s.push_str(WARN_MARK);
    }
    s.push(' ');
    s.push_str(&label);
    if it.off && with_usage && !label.is_empty() {
        s.push_str(ai::switch::OFF_MARK);
    }
    if let Some(suffix) = suffix {
        if let Some((at, n)) = suffix.warn {
            let cols = |k: usize| width_of(&suffix.text.chars().take(k).collect::<String>());
            let x = width_of(&s) + cols(at);
            warn = Some((x as u16, (cols(at + n) - cols(at)) as u16));
        }
        s.push_str(&suffix.text);
    }
    let mut folder_at = None;
    if let Some(f) = folder {
        s.push(' ');
        folder_at = Some((width_of(&s) as u16, width_of(f) as u16));
        s.push_str(f);
    }
    if !label.is_empty() {
        s.push(' ');
    }
    let mut mark_at = None;
    if it.mark {
        mark_at = Some(width_of(&s) as u16);
        s.push_str(MARK);
    }
    // Past level 1 only a tab with usage keeps its `x` (D97: the usage gives way first).
    let keeps_x = level < 2 || (close && it.usage.is_some());
    let close_at = (it.active && keeps_x).then(|| width_of(&s) as u16);
    if close_at.is_some() {
        s.push_str(CLOSE);
    }
    TabText {
        text: s,
        folder: folder_at,
        mark: mark_at,
        close: close_at,
        warn,
    }
}

pub fn tab_bar(app: &App, width: u16) -> TabBar {
    let p = &app.ai;
    let width = usize::from(width);
    // The empty state: one tab, `AI`.
    if p.sessions.is_empty() {
        let label = " AI ".to_string();
        let w = width_of(&label) as u16;
        return TabBar {
            tabs: vec![BarTab {
                index: 0,
                label,
                x: 0,
                width: w,
                close: None,
                folder: None,
                mark: None,
                warn: None,
            }],
            more: None,
            plus: None,
            changes: None,
        };
    }
    let names = [app.t("tabs.usage_5h"), app.t("tabs.usage_week")];
    let week_mark = app.t("tabs.usage_week_mark");
    let now = ai::usage::now_secs();
    let zone = ai::limits::Zone::local();
    let mut items: Vec<Item> = (0..p.sessions.len())
        .map(|i| Item {
            index: i,
            num: i + 1,
            full: p.label(i),
            short: p.short_label(i),
            folder: p.folder(i, app.workspace.is_multi()),
            mark: p.sessions[i].attention.is_some(),
            active: i == p.active && !p.picker_active(),
            usage: p.sessions[i].usage.as_ref().and_then(|u| {
                // A reading ten minutes old or more carries the time it was read, in every
                // form (AC-U2): ` 5h 42% wk 87% (as of 14:05)`, in parentheses because
                // `@` already joins tool and account (`claude@work`) in the same label.
                let age = ai::usage::old_reading(&u.at(now), p.sessions[i].usage_at, now, zone)
                    .map(|when| app.tf("tabs.usage_as_of", &[("when", &when)]))
                    .unwrap_or_default();
                let aged = |mut s: ai::usage::Suffix| {
                    s.text.push_str(&age);
                    s
                };
                Some([
                    aged(ai::usage::usage_suffix(u, names)?),
                    aged(ai::usage::compact_suffix(u, names)?),
                    aged(ai::usage::one_window_suffix(u, week_mark)?),
                ])
            }),
            warns: p.sessions[i]
                .usage
                .as_ref()
                .is_some_and(ai::usage::any_warns),
            off: !ai::switch::off_mark(&p.sessions[i]).is_empty(),
        })
        .collect();
    if p.picker.is_some() {
        let n = p.sessions.len();
        items.push(Item {
            index: n,
            num: n + 1,
            full: "new".into(),
            short: "new".into(),
            folder: None,
            mark: false,
            active: p.picker_active(),
            usage: None,
            warns: false,
            off: false,
        });
    }
    let plus_w = if p.picker.is_none() {
        usize::from(PLUS_WIDTH)
    } else {
        0
    };
    let avail = width.saturating_sub(plus_w);
    let total = |t: &[(usize, TabText)]| t.iter().map(|(_, t)| width_of(&t.text)).sum::<usize>();
    let all = vec![true; items.len()];
    // The change count keeps its place only while the labels are whole (fit steps 0 and 1).
    let badge = changes_badge(app);
    let badge_w = badge.as_deref().map_or(0, |b| width_of(b) + 1);
    // The fit steps (D97), one fixed order at every width so a wider bar never shows less than
    // a narrower one: (level, usage form, the active tab's `x`). The inactive folders go, the
    // usage turns into the compact pair, the inactive labels shrink, the usage shrinks to the
    // window nearer its limit and then goes; only then the active tab drops its `x`. The first that fits
    // gives the tabs and whether the badge shows (levels 0 and 1 only).
    const STEPS: [(u8, usize, bool); 8] = [
        (0, 0, true),
        (1, 0, true),
        (1, 1, true),
        (2, 1, true),
        (3, 1, true),
        (3, 2, true),
        (3, 3, true),
        (3, 3, false),
    ];
    let texts = |(level, form, close): (u8, usize, bool), keep: &[bool]| {
        items
            .iter()
            .zip(keep)
            .filter(|(_, k)| **k)
            .map(|(it, _)| (it.index, tab_text(it, level, form, close)))
            .collect::<Vec<_>>()
    };
    let fitted = STEPS.iter().find_map(|&step| {
        let room = if step.0 < 2 {
            avail.saturating_sub(badge_w)
        } else {
            avail
        };
        let t = texts(step, &all);
        (total(&t) <= room).then_some((t, None, step.0 < 2))
    });
    let (tabs, more, show_badge) = fitted.unwrap_or_else(|| {
        // Level 4: the last inactive, unmarked tabs go into `+N`; the active and marked tabs
        // stay.
        let mut keep = all.clone();
        let mut hidden = 0usize;
        loop {
            let t = texts((3, 3, false), &keep);
            let more = (hidden > 0).then(|| format!("+{hidden} "));
            let w = total(&t) + more.as_deref().map_or(0, width_of);
            let next = items
                .iter()
                .zip(&keep)
                .rposition(|(it, k)| *k && !it.active && !it.mark);
            match next {
                Some(j) if w > avail => {
                    keep[j] = false;
                    hidden += 1;
                }
                _ => return (t, more, false),
            }
        }
    });
    let mut x = 0u16;
    let tabs: Vec<BarTab> = tabs
        .into_iter()
        .map(|(index, t)| {
            let w = width_of(&t.text) as u16;
            let close = t.close.filter(|c| usize::from(x + c) < width);
            let t = BarTab {
                index,
                label: t.text,
                x,
                width: w,
                close,
                folder: t.folder,
                mark: t.mark,
                warn: t.warn,
            };
            x += w;
            t
        })
        .collect();
    let more = more.map(|m| (m, x));
    let plus = (plus_w > 0 && width >= usize::from(x) + plus_w)
        .then(|| (width - plus_w) as u16)
        .filter(|&p| p >= x + more.as_ref().map_or(0, |(m, _)| width_of(m) as u16));
    let changes = badge.filter(|_| show_badge).map(|b| {
        let end = plus.map_or(width.saturating_sub(1), usize::from);
        let at = end.saturating_sub(width_of(&b)) as u16;
        (b, at)
    });
    TabBar {
        tabs,
        more,
        plus,
        changes,
    }
}

/// `±N` for the tab bar: the active session's changes, while their list is closed.
fn changes_badge(app: &App) -> Option<String> {
    crate::ui::ai_changes::badge(app).filter(|_| app.ai.list.is_none())
}

fn render_tab_bar(buf: &mut Buffer, row: Rect, p: &AiPanel, bar: &TabBar, theme: &Theme) {
    buf.set_style(row, theme.tab_bar);
    let right = row.x + row.width;
    let active = if p.sessions.is_empty() { 0 } else { p.active };
    for t in &bar.tabs {
        let x = row.x + t.x;
        if x >= right {
            break;
        }
        let mut style = if t.index == active {
            theme.tab_active.fg(theme.ai_accent())
        } else {
            theme.tab_inactive
        };
        if p.sessions
            .get(t.index)
            .is_some_and(|s| ai::exit_code(s).is_some())
        {
            style = style.patch(theme.tab_warning);
        }
        buf.set_stringn(x, row.y, &t.label, usize::from(right - x), style);
        let paint = |buf: &mut Buffer, at: u16, w: u16, s: Style| {
            let from = x + at;
            if from < right {
                buf.set_style(Rect::new(from, row.y, w.min(right - from), 1), s);
            }
        };
        if let (Some((at, w)), Some(fg)) = (t.folder, theme.note.fg) {
            paint(buf, at, w, Style::default().fg(fg));
        }
        if let Some(at) = t.mark {
            paint(buf, at, 1, theme.attention);
        }
        if let (Some((at, w)), Some(fg)) = (t.warn, theme.warning.fg) {
            paint(buf, at, w, Style::default().fg(fg));
        }
        if let (Some(at), Some(fg)) = (t.close, theme.dim.fg) {
            paint(buf, at, 1, Style::default().fg(fg));
        }
    }
    if let Some((more, at)) = &bar.more {
        let x = row.x + at;
        if x < right {
            buf.set_stringn(x, row.y, more, usize::from(right - x), theme.dim);
        }
    }
    if let Some((text, at)) = &bar.changes {
        let x = row.x + at;
        if x < right {
            let style = theme.tab_bar.patch(theme.git_modified);
            buf.set_stringn(x, row.y, text, usize::from(right - x), style);
        }
    }
    if let Some(at) = bar.plus {
        let x = row.x + at;
        if x < right {
            buf.set_stringn(
                x,
                row.y,
                PLUS,
                usize::from(right - x),
                theme.tab_inactive.fg(theme.ai_accent()),
            );
        }
    }
}

// ---- picker -----------------------------------------------------------------------------------

fn render_picker(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    let Some(pk) = &app.ai.picker else {
        return;
    };
    buf.set_style(area, theme.text);
    let w = usize::from(area.width);
    let bottom = area.y + area.height;
    let put = |buf: &mut Buffer, y: u16, x: u16, text: &str, style: Style| {
        if y < bottom && x < area.x + area.width {
            let room = usize::from(area.x + area.width - x);
            buf.set_stringn(x, y, text, room, style);
        }
    };
    let empty = app.ai.sessions.is_empty();
    // The folder is asked after the tool (AC-5) when the workspace has several or none, so
    // the title names none before that step.
    let (lead, folder) = if pk.team {
        // The team picker says what Enter starts (T4a): only claude is listed.
        if pk.folders.is_some() {
            (app.t("team.picker_folder"), String::new())
        } else if picker::asks_folder_in(app, pk.place) {
            (app.t("team.picker_title"), String::new())
        } else {
            (
                app.t("team.picker_in"),
                folder_text(app, pk.place, &pk.folder),
            )
        }
    } else if pk.folders.is_some() && pk.second.is_none() {
        ("Choose a folder", String::new())
    } else if picker::asks_folder_in(app, pk.place) && pk.second.is_none() {
        let lead = if empty && pk.back.is_none() {
            "Start an AI session"
        } else {
            "New session"
        };
        (lead, String::new())
    } else if empty && pk.back.is_none() {
        let name = pk.folder.file_name().map_or_else(
            || pk.folder.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        ("Start in ", crate::ui::safe_text::sanitize(&name))
    } else {
        ("New session in ", folder_text(app, pk.place, &pk.folder))
    };
    // One free cell on the right; a long path is left-shortened so the folder name stays.
    let room = w.saturating_sub(2 + width_of(lead));
    let folder = crate::ui::status_bar::shorten_left(&folder, room);
    put(buf, area.y + 1, area.x + 1, lead, theme.text);
    put(
        buf,
        area.y + 1,
        area.x + 1 + width_of(lead) as u16,
        &folder,
        theme.info,
    );
    // Tool names in the active tab's accent (pink in synthwave), bold.
    let mut header = Style::default().add_modifier(ratatui::style::Modifier::BOLD);
    if let Some(fg) = theme.tab_active.fg {
        header = header.fg(fg);
    }
    let mut y = area.y + PICKER_ROWS_AT as u16;
    let row_line = |buf: &mut Buffer, y: u16, left: &str, right: &str, style: Style, sel: bool| {
        if y >= bottom {
            return;
        }
        if sel {
            buf.set_style(Rect::new(area.x, y, area.width, 1), theme.list_selected);
        }
        let base = if sel { theme.list_selected } else { theme.text };
        put(buf, y, area.x, left, base.patch(style));
        let rw = width_of(right);
        if rw + width_of(left) < w {
            let rs = if sel { theme.list_selected } else { theme.dim };
            put(buf, y, area.x + (w - rw - 1) as u16, right, rs);
        }
    };
    if let Some(sec) = &pk.second {
        put(buf, y, area.x + 1, &sec.tool, header);
        if let Some(a) = &sec.account {
            let x = area.x + 1 + width_of(&sec.tool) as u16;
            put(buf, y, x, &format!("@{a}"), account_style(theme));
        }
        y += 1;
        let tool = app.settings.ai_tools.iter().find(|t| t.name == sec.tool);
        for (i, mode) in sec.modes.iter().enumerate() {
            let extra = tool
                .map(|t| match mode {
                    ai::spawn::StartMode::New => String::new(),
                    ai::spawn::StartMode::Continue => t.continue_args.join(" "),
                    ai::spawn::StartMode::Resume => t.resume_args.join(" "),
                })
                .unwrap_or_default();
            let left = format!("   {}", mode.title());
            row_line(buf, y, &left, &extra, Style::default(), i == sec.selected);
            y += 1;
        }
    } else if let Some(step) = &pk.folders {
        // The tool (and its account) heads the step; each folder by name with its path on
        // the right, then `+ Add folder…`.
        put(buf, y, area.x + 1, &step.tool, header);
        if let Some(a) = &step.account {
            let x = area.x + 1 + width_of(&step.tool) as u16;
            put(buf, y, x, &format!("@{a}"), account_style(theme));
        }
        y += 1;
        for (i, (name, path)) in step.roots.iter().enumerate() {
            let left = format!("   {}", crate::ui::safe_text::sanitize(name));
            // The path gives way first; what is left of it keeps its tail.
            let room = w.saturating_sub(width_of(&left) + 3);
            let right =
                crate::ui::status_bar::shorten_left(&folder_text(app, pk.place, path), room);
            row_line(buf, y, &left, &right, Style::default(), i == step.selected);
            y += 1;
        }
        row_line(
            buf,
            y,
            "   + Add folder…",
            "",
            theme.note,
            step.selected == step.roots.len(),
        );
    } else {
        for (i, row) in pk.rows.iter().enumerate() {
            match row {
                picker::Row::Header { tool } => put(buf, y, area.x + 1, tool, header),
                picker::Row::Add { tool } => match pk.adding.as_ref().filter(|f| &f.tool == tool) {
                    Some(field) => {
                        // `name personal▌`, then the rule, or why Enter refused the name.
                        let label = "   name ";
                        put(buf, y, area.x, label, theme.dim);
                        let x = area.x + width_of(label) as u16;
                        let text = crate::ui::safe_text::sanitize(&field.text);
                        put(buf, y, x, &format!("{text}▌"), theme.text);
                        y += 1;
                        let (line, style) = match &field.error {
                            Some(e) => (format!("   {e}"), theme.error),
                            None => (format!("   a-z 0-9 - _, for {tool}"), theme.note),
                        };
                        put(buf, y, area.x, &line, style);
                    }
                    None => row_line(
                        buf,
                        y,
                        "   + Add account…",
                        "",
                        theme.note,
                        i == pk.selected,
                    ),
                },
                picker::Row::Choice {
                    tool,
                    account,
                    open,
                    single,
                } => {
                    let right = if *open > 0 {
                        format!("{open} open")
                    } else {
                        "new".to_string()
                    };
                    let (left, style) = if *single {
                        (format!(" {tool}"), header)
                    } else {
                        match account {
                            // Named accounts in the AI badge's purple, shown as validated.
                            Some(a) => (format!("   {a}"), account_style(theme)),
                            None => ("   default".to_string(), Style::default()),
                        }
                    };
                    row_line(buf, y, &left, &right, style, i == pk.selected);
                }
            }
            y += 1;
        }
        y += u16::from(!pk.rows.is_empty());
        let mut notes = Vec::new();
        if !pk.place.is_local() {
            notes = remote_notes(app, pk);
        } else if pk.rows.is_empty() {
            notes.push(format!(
                "No AI tool found on PATH (ai_tools: {})",
                pk.configured.join(", ")
            ));
        } else if !pk.missing.is_empty() {
            notes.push(format!("Not on PATH: {}", pk.missing.join(", ")));
            notes.push("(ai_tools in settings)".to_string());
        }
        for note in notes {
            for line in wrap(&note, w.saturating_sub(2)) {
                put(buf, y, area.x + 1, &line, theme.note);
                y += 1;
            }
        }
    }
    // The footer: keys in the warning colour, words dim.
    let fy = bottom - 1;
    // A list longer than the grid reaches this row: the footer replaces what was drawn there.
    buf.set_string(area.x, fy, " ".repeat(w), theme.text);
    let esc = if empty && pk.back.is_none() && pk.second.is_none() && pk.folders.is_none() {
        "hide"
    } else {
        "back"
    };
    // `del remove` only when there is a named account to remove.
    let accounts = pk.second.is_none()
        && pk.folders.is_none()
        && pk.rows.iter().any(|r| {
            matches!(
                r,
                picker::Row::Choice {
                    account: Some(_),
                    ..
                }
            )
        });
    let mut keys: Vec<(&str, &str)> = if pk.adding.is_some() {
        vec![("enter", "create + sign in"), ("esc", "cancel")]
    } else if accounts {
        vec![("enter", "start"), ("del", "remove"), ("esc", esc)]
    } else {
        vec![("enter", "start"), ("esc", esc)]
    };
    // Whole pairs only: the last ones give way when the row is too narrow (the first stays).
    let room = w.saturating_sub(2);
    let pairs_width = |keys: &[(&str, &str)]| -> usize {
        keys.iter()
            .map(|(k, word)| width_of(k) + 1 + width_of(word))
            .sum::<usize>()
            + 2 * keys.len().saturating_sub(1)
    };
    while keys.len() > 1 && pairs_width(&keys) > room {
        keys.pop();
    }
    let mut x = area.x + 1;
    for (k, word) in keys {
        put(buf, fy, x, k, theme.warning);
        x += width_of(k) as u16 + 1;
        put(buf, fy, x, word, theme.dim);
        x += width_of(word) as u16 + 2;
    }
}

/// A folder of `place` as the panel shows it: `~/…` under the home of the machine it is on. A
/// server folder (SSH place) is shortened by that server's home, never by this machine's, nor
/// by another server's; without the server's home it is shown whole.
fn folder_text(app: &App, place: crate::places::PlaceId, path: &std::path::Path) -> String {
    if place.is_local() {
        return crate::git::home_relative(path);
    }
    let live = app.places.ssh(place).and_then(|s| s.live());
    let Some(r) = live.map(|l| &l.remote) else {
        return crate::ui::safe_text::sanitize(&path.display().to_string());
    };
    let home = &r.info().home;
    let shown = match path.strip_prefix(home) {
        Ok(rest) if home.is_absolute() && rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) if home.is_absolute() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    crate::ui::safe_text::sanitize(&shown)
}

/// The picker's notes in an SSH workspace (R25, AC-R10): the server's lookup under way or why it
/// failed, the tools the server lacks (naming the host) or cannot run, and that accounts,
/// usage, history and change review are not available there.
fn remote_notes(app: &App, pk: &picker::Picker) -> Vec<String> {
    let host = ai::remote::host(app, pk.place);
    let lookup = ai::remote::lookup(app, pk.place);
    let mut notes = Vec::new();
    if let Some(why) = lookup.failure() {
        notes.push(app.tf(
            "remote_ai.lookup_failed",
            &[("host", &host), ("reason", &why)],
        ));
    } else if pk.rows.is_empty() && lookup.pending() {
        notes.push(app.tf("remote_ai.looking", &[("host", &host)]));
    } else {
        let (lacking, others): (Vec<&String>, Vec<&String>) = pk.missing.iter().partition(|m| {
            app.settings
                .ai_tools
                .iter()
                .any(|t| &t.name == *m && ai::remote::agent_of(t).is_some())
        });
        let list = |v: Vec<&String>| {
            v.iter()
                .map(|s| crate::ui::safe_text::sanitize(s))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if pk.rows.is_empty() {
            notes.push(app.tf("remote_ai.none_found", &[("host", &host)]));
        }
        if !lacking.is_empty() {
            let tools = list(lacking);
            notes.push(app.tf(
                "remote_ai.missing_line",
                &[("host", &host), ("tools", &tools)],
            ));
        }
        if !others.is_empty() {
            let tools = list(others);
            notes.push(app.tf("remote_ai.others_line", &[("tools", &tools)]));
        }
    }
    notes.push(app.t("remote_ai.not_available_note").to_string());
    notes
}

// ---- status bar -------------------------------------------------------------------------------

/// Status bar while the panel has the keys: the `AI` badge, the session (or the picker) and its
/// folder, then which tab of how many and the key that hides the panel (or restarts an exited
/// session). The folder gives way first, then the hide word.
pub fn render_status(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    let width = usize::from(area.width);
    let p = &app.ai;
    let badge = if width >= 50 { " AI " } else { " A " };
    buf.set_stringn(area.x, area.y, badge, width, theme.mode_ai);
    let bw = width_of(badge).min(width);
    let hide = app.key_hint("ai.toggle");
    let (what, folder) = match p.active_session() {
        Some(s) => {
            let state = if s.tab.status() == vr_term::TermStatus::ConnectionLost {
                app.t("remote_term.tab_lost").to_string()
            } else {
                ai::exit_code(s).map_or_else(String::new, |c| format!(" [exited {c}]"))
            };
            (
                format!("{}{state}", p.label(p.active)),
                folder_text(app, ai::session_place(app, s), &s.root),
            )
        }
        None => {
            // Before the folder step (AC-5) no folder is known; in it, the selected one.
            let folder = p
                .picker
                .as_ref()
                .and_then(|k| match &k.folders {
                    Some(f) => f.folder().map(|r| folder_text(app, k.place, r)),
                    None if k.second.is_none() && picker::asks_folder_in(app, k.place) => None,
                    None => Some(folder_text(app, k.place, &k.folder)),
                })
                .unwrap_or_default();
            let adding = p.picker.as_ref().is_some_and(|k| k.adding.is_some());
            let what = if adding {
                "new account"
            } else if p.sessions.is_empty() {
                "no session"
            } else {
                "new session"
            };
            (what.to_string(), folder)
        }
    };
    let exited = p.active_session().is_some_and(|s| {
        ai::exit_code(s).is_some() || s.tab.status() == vr_term::TermStatus::ConnectionLost
    });
    let pos = (!p.sessions.is_empty()).then(|| format!("{}/{}", p.active + 1, p.tab_count()));
    // `±N f6 · ` leads the right part while the session has changes.
    let changes = crate::ui::ai_changes::badge(app)
        .map(|b| format!("{b} {} · ", app.key_hint("ai.changes")))
        .unwrap_or_default();
    let tail = |words: bool| {
        let action = if exited {
            if words { "enter restart" } else { "enter" }.to_string()
        } else if words {
            format!("{hide} hide")
        } else {
            hide.clone()
        };
        match &pos {
            Some(n) if words => format!(" {changes}{n} · {action} "),
            Some(n) => format!(" {n} · {action} "),
            None => format!(" {action} "),
        }
    };
    let room = width - bw;
    let lefts = if folder.is_empty() {
        [format!(" {what}"), format!(" {what}")]
    } else {
        [format!(" {what} · {folder}"), format!(" {what}")]
    };
    let rights = [tail(true), tail(false)];
    let mut chosen = None;
    'fit: for r in &rights {
        for l in &lefts {
            if width_of(l) + width_of(r) <= room {
                chosen = Some((l.clone(), r.clone()));
                break 'fit;
            }
        }
    }
    let (left, right) = chosen.unwrap_or_else(|| {
        let r = rights[1].clone();
        let l = crate::ui::status_bar::shorten_left(&lefts[1], room.saturating_sub(width_of(&r)));
        (l, r)
    });
    let x = area.x + bw as u16;
    buf.set_stringn(x, area.y, &left, room, theme.status);
    let rw = width_of(&right).min(room);
    buf.set_stringn(
        area.x + (width - rw) as u16,
        area.y,
        &right,
        rw,
        theme.status,
    );
}

/// Named accounts in the picker: the `AI` badge's colour as text.
fn account_style(theme: &Theme) -> Style {
    theme
        .mode_ai
        .bg
        .map_or_else(Style::default, |c| Style::default().fg(c))
}
