//! Overlays of the SSH workspace (R28): the connect progress popup and its details.
//!
//! Layout (USER-3, the style of `ui/dialog.rs`): a bordered popup centred on the screen, at
//! most 60 cells of text, titled ` SSH: <target> `. The steps are listed in their order with
//! `✓` for done, `›` for the current one and dim text for those still to come; downloading and
//! copying appear only once they happen. A failure shows its message in the error colour and,
//! after Enter, the newest lines of the sanitized Details. The root question is the shared
//! confirm dialog. The last row names the keys. Nothing is drawn during the login, whose
//! terminal tab must stay usable.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use vr_remote::error::Step;

use crate::app::App;
use crate::i18n::{Lang, t, tf};
use crate::remote::connect::{Progress, Stage};
use crate::theme::Theme;
use crate::ui::dialog::{DialogWidget, wrap};

/// Widest text of the popup, in cells.
const MAX_INNER: u16 = 60;

/// Draws the remote overlays over `area`; nothing while no connect is in progress.
pub fn render(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(c) = &app.remote_ui.connect else {
        return;
    };
    let lang = app.lang();
    let title = tf(lang, "rconnect.title", &[("target", &c.target)]);
    let rows = match &c.stage {
        Stage::Login => return,
        Stage::Root(d) => {
            let mut widget = DialogWidget::Confirm(d.borrow().clone());
            widget.render(frame, area, theme, lang);
            if let DialogWidget::Confirm(drawn) = widget {
                d.borrow_mut().button_areas = drawn.button_areas;
            }
            return;
        }
        Stage::Planning => {
            let mut rows = step_rows(lang, None, theme);
            rows.push(Row::blank());
            rows.push(Row::new(t(lang, "rconnect.keys_progress"), theme.dim));
            rows
        }
        Stage::Progress(p) => {
            let mut rows = step_rows(lang, Some(p), theme);
            rows.push(Row::blank());
            rows.push(Row::new(t(lang, "rconnect.keys_progress"), theme.dim));
            rows
        }
        Stage::Cancelling(p) => {
            let mut rows = step_rows(lang, Some(p), theme);
            rows.push(Row::blank());
            rows.push(Row::new(t(lang, "rconnect.cancelling"), theme.dim));
            rows
        }
        Stage::Failed {
            message,
            details,
            open,
        } => {
            let mut rows = vec![Row::wrapped(message, theme.error)];
            if let (Some(d), true) = (details, *open) {
                rows.push(Row::blank());
                rows.push(Row::new(t(lang, "rconnect.details"), Style::default()));
                rows.push(Row::details(d, theme.dim));
            }
            rows.push(Row::blank());
            let keys = match (details.is_some(), *open) {
                (false, _) => t(lang, "rconnect.keys_failed_plain"),
                (true, false) => t(lang, "rconnect.keys_failed"),
                (true, true) => t(lang, "rconnect.keys_details"),
            };
            rows.push(Row::new(keys, theme.dim));
            rows
        }
    };
    // The step list keeps one width from the first step to the last (no border jumps while
    // rows appear and percentages grow); a failure is as wide as its text.
    let fixed = match &c.stage {
        Stage::Planning | Stage::Progress(_) | Stage::Cancelling(_) => progress_width(lang),
        _ => 0,
    };
    draw(frame, area, &title, rows, fixed, theme);
}

/// The widest row the step list can show: every step at 100 %, the keys and the cancel row.
fn progress_width(lang: Lang) -> usize {
    let full = Progress {
        step: Step::Ready,
        download: Some(100),
        upload: Some(100),
    };
    let theme = Theme::dark();
    step_rows(lang, None, &theme)
        .iter()
        .chain(step_rows(lang, Some(&full), &theme).iter())
        .map(|r| width(&r.text))
        .chain([
            width(t(lang, "rconnect.keys_progress")),
            width(t(lang, "rconnect.cancelling")),
        ])
        .max()
        .unwrap_or(0)
}

/// One logical row: its text is wrapped to the popup width when drawn.
struct Row {
    text: String,
    style: Style,
    /// Details: only the newest lines that fit are kept on a short screen.
    tail: bool,
}

impl Row {
    fn new(text: &str, style: Style) -> Row {
        Row {
            text: text.to_string(),
            style,
            tail: false,
        }
    }

    fn wrapped(text: &str, style: Style) -> Row {
        Row::new(text, style)
    }

    fn blank() -> Row {
        Row::new("", Style::default())
    }

    fn details(text: &str, style: Style) -> Row {
        Row {
            text: text.to_string(),
            style,
            tail: true,
        }
    }
}

/// The step list: checking, downloading (once seen), copying (once seen), starting.
fn step_rows(lang: Lang, p: Option<&Progress>, theme: &Theme) -> Vec<Row> {
    // Position of the current step in the full order, and the rows to list.
    let rank = |s: Step| match s {
        Step::Probing => 0,
        Step::Locating | Step::Downloading { .. } => 1,
        Step::Uploading { .. } => 2,
        Step::Starting => 3,
        Step::Ready => 4,
    };
    let current = p.map(|p| rank(p.step));
    let mut list: Vec<(usize, String)> = vec![(0, t(lang, "rconnect.checking").to_string())];
    if let Some(n) = p.and_then(|p| p.download) {
        list.push((1, tf(lang, "rconnect.downloading", &[("pct", &n)])));
    }
    if let Some(n) = p.and_then(|p| p.upload) {
        list.push((2, tf(lang, "rconnect.copying", &[("pct", &n)])));
    }
    list.push((3, t(lang, "rconnect.starting").to_string()));
    let mut rows = Vec::new();
    if current.is_none() {
        rows.push(Row::new(
            &format!("› {}", t(lang, "rconnect.planning")),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    }
    for (r, text) in list {
        let row = match current {
            Some(c) if r < c => Row::new(&format!("✓ {text}"), theme.ok),
            Some(c) if r == c => Row::new(
                &format!("› {text}"),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            _ => Row::new(&format!("  {text}"), theme.dim),
        };
        rows.push(row);
    }
    rows
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

fn draw(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    rows: Vec<Row>,
    min_inner: usize,
    theme: &Theme,
) {
    if area.width < 8 || area.height < 3 {
        return;
    }
    let max_inner = area.width.saturating_sub(4).clamp(1, MAX_INNER);
    let wanted = rows
        .iter()
        .flat_map(|r| r.text.split('\n'))
        .map(width)
        .max()
        .unwrap_or(0)
        .max(width(title) + 2)
        .max(min_inner);
    let inner_w = (wanted.min(usize::from(MAX_INNER)) as u16).clamp(1, max_inner);
    let max_lines = usize::from(area.height.saturating_sub(2)).max(1);

    let mut head: Vec<(String, Style)> = Vec::new();
    let mut tail: Vec<(String, Style)> = Vec::new();
    let mut detail: Vec<(String, Style)> = Vec::new();
    let mut seen_detail = false;
    for r in &rows {
        let mut lines = Vec::new();
        for l in r.text.split('\n') {
            // A line that fits keeps its leading blanks (the mark column of a pending step).
            if width(l) <= usize::from(inner_w) {
                lines.push(l.to_string());
            } else {
                lines.extend(wrap(l, inner_w));
            }
        }
        let target = if r.tail {
            seen_detail = true;
            &mut detail
        } else if seen_detail {
            &mut tail
        } else {
            &mut head
        };
        target.extend(lines.into_iter().map(|l| (l, r.style)));
    }
    // On a short screen the key row and the message stay; the details keep their newest lines.
    let room = max_lines.saturating_sub(head.len() + tail.len());
    if detail.len() > room {
        detail.drain(..detail.len() - room);
    }
    let mut lines: Vec<(String, Style)> = head;
    lines.extend(detail);
    lines.extend(tail);
    while lines.len() > max_lines {
        // Keep the key row (last): drop from just above it.
        let at = lines.len().saturating_sub(2);
        lines.remove(at);
    }

    let w = inner_w + 4;
    let h = lines.len() as u16 + 2;
    let rect = Rect::new(
        area.x + (area.width - w.min(area.width)) / 2,
        area.y + (area.height - h.min(area.height)) / 2,
        w.min(area.width),
        h.min(area.height),
    );
    let buf = frame.buffer_mut();
    ratatui::widgets::Widget::render(ratatui::widgets::Clear, rect, buf);
    let block = ratatui::widgets::Block::bordered()
        .title(format!(" {title} "))
        .style(theme.popup)
        .border_style(theme.popup_border);
    ratatui::widgets::Widget::render(block, rect, buf);
    for (i, (text, style)) in lines.iter().enumerate() {
        let y = rect.y + 1 + i as u16;
        buf.set_stringn(
            rect.x + 2,
            y,
            text,
            usize::from(inner_w),
            theme.popup.patch(*style),
        );
    }
}
