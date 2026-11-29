//! The Board view of the AI panel (P2-11, AC-O8, AC-O11): a read-only table of the task board
//! (ID, task, owner, status, rounds) coloured by status, a one-line summary by state, and the
//! ask notice line. State and refresh live in `ai::board_tab`.
//!
//! Every cell is board text written by agents or by hand: it is data (SEC-O6) and goes through
//! `ui::safe_text::sanitize` before it is measured or drawn.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::app::App;
use crate::orch::board::{Row, Status};
use crate::theme::Theme;
use crate::ui::safe_text::sanitize;

/// Under this many columns the owner column is left out.
const OWNER_MIN_WIDTH: u16 = 60;
/// Widest owner and status columns.
const OWNER_MAX: usize = 10;
const STATUS_MAX: usize = 16;
/// Smallest task column; under it the layout drops the owner first.
const TASK_MIN: usize = 12;
/// Rows the summary line needs on the screen to be worth its space.
const SUMMARY_MIN_HEIGHT: u16 = 10;

const STATES: [Status; 14] = [
    Status::InProgress,
    Status::Running,
    Status::Review,
    Status::Qc,
    Status::Fix,
    Status::Merging,
    Status::Blocked,
    Status::Stalled,
    Status::Paused,
    Status::Waiting,
    Status::Queued,
    Status::Done,
    Status::Split,
    Status::Dropped,
];

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

/// `s` cut to at most `w` cells, `…` marking a cut.
pub fn truncate(s: &str, w: usize) -> String {
    if width_of(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = width_of(c.encode_utf8(&mut [0; 4]));
        if used + cw + 1 > w {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// `s` cut or padded with spaces to exactly `w` cells.
fn cell(s: &str, w: usize) -> String {
    let mut out = truncate(s, w);
    let pad = w.saturating_sub(width_of(&out));
    out.extend(std::iter::repeat_n(' ', pad));
    out
}

/// Column widths for a view `width` cells wide: (id, task, owner, status, rounds). Owner 0 means
/// the column is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cols {
    pub id: usize,
    pub task: usize,
    pub owner: usize,
    pub status: usize,
    pub rounds: usize,
}

/// `status` is the width of the status column, fitted by the caller to its longest shown text.
pub fn columns(rows: &[Row], width: u16, status: usize) -> Cols {
    let longest = |f: fn(&Row) -> &str, max: usize| {
        rows.iter()
            .map(|r| width_of(&sanitize(f(r))))
            .max()
            .unwrap_or(0)
            .min(max)
    };
    let id = longest(|r| &r.id, 16).max(2);
    let status = status.clamp(6, STATUS_MAX);
    let rounds = 2;
    let mut owner = if width >= OWNER_MIN_WIDTH {
        longest(|r| &r.owner, OWNER_MAX).max(5)
    } else {
        0
    };
    // One margin cell on the left, one space between columns.
    let fixed =
        |owner: usize| 1 + id + 1 + status + 1 + rounds + 1 + if owner > 0 { owner + 1 } else { 0 };
    let room = |owner: usize| usize::from(width).saturating_sub(fixed(owner));
    if room(owner) < TASK_MIN {
        owner = 0;
    }
    Cols {
        id,
        task: room(owner),
        owner,
        status,
        rounds,
    }
}

/// The status as shown: the state word in the interface language (the free note after it, such
/// as `(round 2)`, is the rounds column's business); text no state matches is shown as written.
/// The ask notice line: the open question (filtered by `sanitize`, one line) in the attention
/// colour, or the dim placeholder.
fn ask_line(app: &App, ask: Option<&str>, theme: &Theme) -> (String, Style) {
    match ask {
        Some(q) => (
            app.tf(
                "orch_board.ask",
                &[("text", &sanitize(q).replace(['\n', '\r'], " "))],
            ),
            theme.attention,
        ),
        None => (app.t("orch_board.no_ask").to_string(), theme.dim),
    }
}

fn status_text(app: &App, row: &Row) -> String {
    match row.status_kind() {
        Some(s) => status_label(app, s).to_string(),
        None => sanitize(&row.status),
    }
}

fn status_style(row: &Row, theme: &Theme) -> Style {
    match row.status_kind() {
        Some(Status::Done) => theme.ok,
        Some(Status::Blocked | Status::Stalled) | None => theme.error,
        Some(Status::Paused | Status::Fix) => theme.warning,
        Some(
            Status::InProgress | Status::Running | Status::Review | Status::Qc | Status::Merging,
        ) => Style::default().fg(theme.ai_accent()),
        Some(Status::Queued | Status::Waiting | Status::Dropped | Status::Split) => theme.dim,
    }
}

fn status_label(app: &App, s: Status) -> &'static str {
    match s {
        Status::Queued => app.t("orch_board.s_queued"),
        Status::Waiting => app.t("orch_board.s_waiting"),
        Status::InProgress => app.t("orch_board.s_in_progress"),
        Status::Running => app.t("orch_board.s_running"),
        Status::Review => app.t("orch_board.s_review"),
        Status::Qc => app.t("orch_board.s_qc"),
        Status::Fix => app.t("orch_board.s_fix"),
        Status::Merging => app.t("orch_board.s_merging"),
        Status::Paused => app.t("orch_board.s_paused"),
        Status::Blocked => app.t("orch_board.s_blocked"),
        Status::Stalled => app.t("orch_board.s_stalled"),
        Status::Done => app.t("orch_board.s_done"),
        Status::Dropped => app.t("orch_board.s_dropped"),
        Status::Split => app.t("orch_board.s_split"),
    }
}

/// Rows per state, in display order, empty states left out; the last item counts rows with a
/// status no state matches.
pub fn counts(rows: &[Row]) -> (Vec<(Status, usize)>, usize) {
    let by_state = STATES
        .iter()
        .filter_map(|s| {
            let n = rows.iter().filter(|r| r.status_kind() == Some(*s)).count();
            (n > 0).then_some((*s, n))
        })
        .collect();
    let unknown = rows.iter().filter(|r| r.status_kind().is_none()).count();
    (by_state, unknown)
}

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let base = theme.text;
    for y in area.y..area.y + area.height {
        buf.set_stringn(
            area.x,
            y,
            " ".repeat(usize::from(area.width)),
            usize::from(area.width),
            base,
        );
    }
    // The Agent pane (P2-13) takes the whole area while it is open.
    if app.ai.board.as_ref().is_some_and(|t| t.agent.is_some()) {
        super::orch_agent::render(buf, area, app, theme);
        return;
    }
    let Some(tab) = &app.ai.board else {
        return;
    };
    // With a question open the keys line names `a` (answer).
    let hint = match (tab.ask.is_some(), tab.features.len() > 1) {
        (true, true) => app.t("orch_board.hint_ask_boards"),
        (true, false) => app.t("orch_board.hint_ask"),
        (false, true) => app.t("orch_board.hint_boards"),
        (false, false) => app.t("orch_board.hint"),
    };
    let title = app.t("orch_board.title");
    let w = usize::from(area.width);
    let mut y = area.y;
    let line = |buf: &mut Buffer, y: u16, x: u16, text: &str, max: usize, style: Style| {
        buf.set_stringn(x, y, text, max, style);
    };

    // Header: the title and the board's revision, the keys on the right when there is room.
    // Several boards: which one, and its place among them (QC D2).
    let which = match tab.features.iter().position(|f| *f == tab.feature) {
        Some(i) if tab.features.len() > 1 => format!(
            " · {} ({}/{})",
            sanitize(&tab.feature),
            i + 1,
            tab.features.len()
        ),
        _ if tab.feature != crate::orch::store::MAIN_FEATURE => {
            format!(" · {}", sanitize(&tab.feature))
        }
        _ => String::new(),
    };
    let rev = tab.board.as_ref().map(|b| b.revision);
    let head = match rev {
        Some(r) => format!(" {title}{which} · rev {r}"),
        None => format!(" {title}{which}"),
    };
    line(buf, y, area.x, &head, w, base.add_modifier(Modifier::BOLD));
    let hint_w = width_of(hint);
    if w > width_of(&head) + hint_w + 2 {
        line(
            buf,
            y,
            area.x + (w - hint_w - 1) as u16,
            hint,
            hint_w,
            theme.dim,
        );
    }
    y += 1;

    let Some(board) = &tab.board else {
        let why = match &tab.error {
            Some(e) if e != "no board yet" => {
                app.tf("orch_board.unreadable", &[("error", &sanitize(e))])
            }
            _ => app.t("orch_board.no_board").to_string(),
        };
        if y < area.y + area.height {
            line(
                buf,
                y,
                area.x + 1,
                &truncate(&why, w.saturating_sub(2)),
                w,
                theme.dim,
            );
        }
        // A question is shown even without a board (the asking session needs its answer).
        if tab.ask.is_some() && y + 1 < area.y + area.height {
            let (text, style) = ask_line(app, tab.ask.as_deref(), theme);
            line(
                buf,
                y + 1,
                area.x + 1,
                &truncate(&text, w.saturating_sub(2)),
                w,
                style,
            );
        }
        return;
    };

    if area.height >= SUMMARY_MIN_HEIGHT {
        let (by_state, unknown) = counts(&board.rows);
        let mut x = area.x + 1;
        let end = area.x + area.width;
        for (state, n) in by_state {
            let text = format!("{} {n}  ", status_label(app, state));
            let style = status_style(
                &Row {
                    status: status_label_key(state).into(),
                    ..Row::default()
                },
                theme,
            );
            if usize::from(end - x) < width_of(&text) {
                break;
            }
            line(buf, y, x, &text, usize::from(end - x), style);
            x += width_of(&text) as u16;
        }
        if unknown > 0 && x < end {
            let text = format!("? {unknown}");
            line(buf, y, x, &text, usize::from(end - x), theme.error);
        }
        y += 1;
    }

    // The ask notice (AC-O11): the pending question, or the placeholder the tools fill.
    if y < area.y + area.height {
        let (text, style) = ask_line(app, tab.ask.as_deref(), theme);
        line(
            buf,
            y,
            area.x + 1,
            &truncate(&text, w.saturating_sub(2)),
            w,
            style,
        );
        y += 1;
    }

    let status_w = board
        .rows
        .iter()
        .map(|r| match r.status_kind() {
            Some(s) => width_of(status_label(app, s)),
            None => width_of(&sanitize(&r.status)),
        })
        .max()
        .unwrap_or(0);
    let cols = columns(&board.rows, area.width, status_w);
    if y >= area.y + area.height {
        return;
    }
    // Column titles.
    let mut head = String::from(" ");
    head += &cell(app.t("orch_board.col_id"), cols.id);
    head += " ";
    head += &cell(app.t("orch_board.col_task"), cols.task);
    head += " ";
    if cols.owner > 0 {
        head += &cell(app.t("orch_board.col_owner"), cols.owner);
        head += " ";
    }
    head += &cell(app.t("orch_board.col_status"), cols.status);
    head += " ";
    head += &cell(app.t("orch_board.col_rounds"), cols.rounds);
    line(
        buf,
        y,
        area.x,
        &head,
        w,
        theme.dim.add_modifier(Modifier::BOLD),
    );
    y += 1;

    let room = usize::from(area.y + area.height - y.min(area.y + area.height));
    let empty = board.rows.is_empty();
    tab.page.set(room);
    let scroll = tab.scroll.min(board.rows.len().saturating_sub(room.max(1)));
    if empty && room > 0 {
        line(
            buf,
            y,
            area.x + 1,
            &truncate(app.t("orch_board.empty"), w.saturating_sub(2)),
            w,
            theme.dim,
        );
        return;
    }
    for row in board.rows.iter().skip(scroll).take(room) {
        let status = status_text(app, row);
        draw_row(buf, area.x, y, w, &cols, row, &status, theme, base);
        y += 1;
    }
}

/// A status word of `s` that [`Status::parse`] reads back as `s`, for colouring the summary.
fn status_label_key(s: Status) -> &'static str {
    match s {
        Status::Queued => "queued",
        Status::Waiting => "waiting",
        Status::InProgress => "in progress",
        Status::Running => "running",
        Status::Review => "review",
        Status::Qc => "qc",
        Status::Fix => "fix",
        Status::Merging => "merging",
        Status::Paused => "paused",
        Status::Blocked => "blocked",
        Status::Stalled => "stalled",
        Status::Done => "done",
        Status::Dropped => "dropped",
        Status::Split => "split",
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    buf: &mut Buffer,
    x0: u16,
    y: u16,
    w: usize,
    cols: &Cols,
    row: &Row,
    status: &str,
    theme: &Theme,
    base: Style,
) {
    // A row the parser kept verbatim has no cells: its source line stands in for the task.
    let (id, task) = match &row.raw_line {
        Some(raw) => (String::new(), sanitize(raw)),
        None => (sanitize(&row.id), sanitize(&row.task)),
    };
    let problem = !row.problems.is_empty();
    let mut x = x0 + 1;
    let mut put = |text: String, width: usize, style: Style| {
        let text = cell(&text, width);
        buf.set_stringn(x, y, &text, w.saturating_sub(usize::from(x - x0)), style);
        x += width as u16 + 1;
    };
    let id_style = if problem {
        theme.error
    } else {
        base.add_modifier(Modifier::BOLD)
    };
    put(id, cols.id, id_style);
    put(task, cols.task, base);
    if cols.owner > 0 {
        put(sanitize(&row.owner), cols.owner, theme.dim);
    }
    put(status.to_string(), cols.status, status_style(row, theme));
    let rounds = if row.rounds == 0 {
        String::new()
    } else {
        row.rounds.to_string()
    };
    put(rounds, cols.rounds, theme.dim);
}
