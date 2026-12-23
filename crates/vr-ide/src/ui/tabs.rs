//! Tab bar (the editor strip): one tab per open document with the modified marker `●`, `!`
//! when the file changed on disk under unsaved edits and `(deleted)` when it is gone, then one
//! tab per editor-strip terminal (D1).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use vr_core::DiskState;
use vr_term::TermStatus;

use crate::app::App;
use crate::commands::terminal;
use crate::theme::Theme;
use crate::ui::safe_text::sanitize;

/// The close button's glyph; it sits two cells before the label's end (`x` + a space).
pub(crate) const CLOSE: &str = "x";

fn close_style(active: bool, base: Style, theme: &Theme) -> Style {
    match (active, theme.dim.fg) {
        (false, Some(fg)) => base.fg(fg),
        _ => base,
    }
}

/// Widest place tag, `:` included (D128): a long ssh target never fills the tab bar. Also the
/// cut of an SSH tab's name in its label and its starting line (S6-b).
pub(crate) const TAG_WIDTH: usize = 16;

/// The place tag in front of each file tab's name, from the tab's own place (never the
/// focused one): every file of an SSH place carries [`place_tag_text`] (A8, AC-7); a tab
/// without a tag is this machine's. One pass over the tabs.
fn place_tags(app: &App) -> Vec<Option<String>> {
    (0..app.docs.len())
        .map(|j| {
            let file_tab = app.views.get(j).is_some_and(|v| v.title.is_none());
            file_tab
                .then(|| place_tag_text(app, crate::commands::file::doc_place(app, j)))
                .flatten()
        })
        .collect()
}

/// The text of the place tag of a file of `place`, shared by the tab bar and the search
/// panel (each decides when to show it): `<name>:` with the name of the saved connection the
/// place belongs to, else the validated ssh target (SEC-S8), made visible and cut to
/// [`TAG_WIDTH`] cells with `…`; `None` for LOCAL.
pub(crate) fn place_tag_text(app: &App, place: vr_core::place::PlaceId) -> Option<String> {
    let target = crate::commands::search::place_target(app, place)?;
    let saved = app.places.ssh(place).and_then(|s| s.conn).and_then(|c| {
        let list = crate::ssh_conn::registry::list(app);
        let view = list.iter().find(|v| v.entry.id == c)?;
        Some(crate::ui::safe_text::sanitize(&view.entry.name))
    });
    let shown = saved.unwrap_or(target);
    Some(format!("{}:", truncate(&shown, TAG_WIDTH - 1)))
}

/// `s` cut to at most `w` cells, `…` marking a cut.
pub fn truncate(s: &str, w: usize) -> String {
    let width_of = |s: &str| Span::raw(s).width();
    if width_of(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = width_of(&*c.encode_utf8(&mut [0; 4]));
        if used + cw + 1 > w {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// The pieces of strip entry `i`'s label with their styles: a document's tab, or after the
/// documents an editor-strip terminal's (D1); `tag` from [`place_tags`].
fn label<'a>(app: &'a App, i: usize, tag: Option<&str>, theme: &Theme) -> Vec<Span<'a>> {
    let current = terminal::strip_current(app);
    if let Some(k) = terminal::strip_terminal(app, i) {
        return term_label(app, k, current == Some(i), theme);
    }
    let doc = &app.docs[i];
    let base = if current == Some(i) {
        theme.tab_active
    } else {
        theme.tab_inactive
    };
    let name: std::borrow::Cow<str> = match app.views.get(i).and_then(|v| v.title) {
        // The diff tab is named after the file it shows.
        Some(title) if title == crate::changes::DIFF_TITLE => {
            crate::changes::diff_tab_name(app).map_or_else(|| title.into(), Into::into)
        }
        Some(title) => title.into(),
        None => doc.path.as_deref().and_then(|p| p.file_name()).map_or_else(
            || app.t("file.untitled").into(),
            |n| sanitize(&n.to_string_lossy()).into(),
        ),
    };
    let mut spans = match tag {
        Some(tag) => vec![
            Span::styled(" ", base),
            Span::styled(tag.to_string(), base.patch(theme.dim)),
            Span::styled(format!(" {name}"), base),
        ],
        None => vec![Span::styled(format!(" {name}"), base)],
    };
    if doc.is_modified() {
        spans.push(Span::styled(" ●", base.patch(theme.tab_modified)));
    }
    match doc.disk_state {
        DiskState::ChangedOnDisk => spans.push(Span::styled(" !", base.patch(theme.tab_warning))),
        DiskState::DeletedOnDisk => spans.push(Span::styled(
            app.t("tabs.deleted"),
            base.patch(theme.tab_warning),
        )),
        DiskState::InSync => {}
    }
    // The close button: dim on inactive tabs like the terminal tabs' 'x'.
    spans.push(Span::styled(" ", base));
    spans.push(Span::styled(
        CLOSE,
        close_style(current == Some(i), base, theme),
    ));
    spans.push(Span::styled(" ", base));
    spans
}

/// The n-th open editor-strip tab of terminal `k`'s connection (1 for the first).
pub fn term_ordinal(app: &App, k: usize) -> usize {
    let conn = app.terminal.editor[k].conn();
    app.terminal.editor[..=k]
        .iter()
        .filter(|t| t.conn() == conn)
        .count()
}

/// Editor-strip terminal `k` as the strip shows it, in plain text: `>_ <name>` and ` (n)` from
/// the second tab of the connection on (the strip's own name and ordinal, for dialogs).
pub fn term_text(app: &App, k: usize) -> String {
    let name = truncate(&app.terminal.editor[k].title(), TAG_WIDTH);
    match term_ordinal(app, k) {
        1 => format!(">_ {name}"),
        n => format!(">_ {name} ({n})"),
    }
}

/// Editor-strip terminal `k`'s label: ` >_ <name> x `, its saved connection name cut to
/// [`TAG_WIDTH`] cells (never the remote program's title, SEC-S2-24), ` (n)` for the n-th open
/// tab of the same connection from the second on, ` [starting]` until its shell shows something
/// (S6-a) and ` [connection lost]` once it is.
fn term_label<'a>(app: &'a App, k: usize, active: bool, theme: &Theme) -> Vec<Span<'a>> {
    let tab = &app.terminal.editor[k];
    let base = if active {
        theme.tab_active
    } else {
        theme.tab_inactive
    };
    // The mark in the accent on the shown terminal (AC-TM4), muted on the others.
    let mark = match (active, theme.focus.fg) {
        (true, Some(fg)) => base.fg(fg),
        _ => base.patch(theme.dim),
    };
    let mut spans = vec![Span::styled(" ", base), Span::styled(">_", mark)];
    // An open rename field takes the name's place (AC-TM6).
    if let Some(input) = app.terminal.rename_field(tab.id()) {
        let (text, _) = super::terminal_view::field_view(input);
        spans.push(Span::styled(" ", base));
        spans.push(Span::styled(text, theme.input));
        spans.extend(close_spans(active, base, theme));
        return spans;
    }
    spans.push(Span::styled(
        format!(" {}", truncate(&tab.title(), TAG_WIDTH)),
        base,
    ));
    let ordinal = term_ordinal(app, k);
    // A name the user gave is shown as typed.
    if ordinal > 1 && !tab.renamed() {
        spans.push(Span::styled(format!(" ({ordinal})"), base));
    }
    if tab.starting() {
        spans.push(Span::styled(app.t("ssh_conn.tab_starting"), base));
    }
    if tab.status() == TermStatus::ConnectionLost {
        spans.push(Span::styled(
            app.t("remote_term.tab_lost"),
            base.patch(theme.tab_warning),
        ));
    }
    spans.extend(close_spans(active, base, theme));
    spans
}

/// The end of a terminal tab's label: ` x `.
fn close_spans<'a>(active: bool, base: Style, theme: &Theme) -> [Span<'a>; 3] {
    [
        Span::styled(" ", base),
        Span::styled(CLOSE, close_style(active, base, theme)),
        Span::styled(" ", base),
    ]
}

/// Number of strip entries: the documents, then the editor-strip terminals.
fn entries(app: &App) -> usize {
    app.docs.len() + app.terminal.editor.len()
}

/// No tab at all: the bar shows the date and time.
pub(crate) fn is_empty(app: &App) -> bool {
    entries(app) == 0
}

/// The place tag of strip entry `i` (terminals have none).
fn tag_of(tags: &[Option<String>], i: usize) -> Option<&str> {
    tags.get(i).and_then(Option::as_deref)
}

fn label_width(app: &App, i: usize, tag: Option<&str>) -> u16 {
    let w: usize = label(app, i, tag, &Theme::default())
        .iter()
        .map(Span::width)
        .sum();
    w.min(usize::from(u16::MAX)) as u16
}

/// Fewest cells an entry cut by the bar's right edge is drawn with (its leading space and three
/// label cells); a narrower cut would be a sliver nobody can read or aim at, so the bar ends
/// before it.
const MIN_CUT: u16 = 4;

/// Visible strip entries as `(index, x offset, width)`: the leftmost start that keeps the
/// entry shown in the editor area on screen. An entry cut to fewer than [`MIN_CUT`] cells is
/// left out (never the shown entry).
pub fn positions(app: &App, width: u16) -> Vec<(usize, u16, u16)> {
    let tags = place_tags(app);
    let widths: Vec<u16> = (0..entries(app))
        .map(|i| label_width(app, i, tag_of(&tags, i)))
        .collect();
    let active = terminal::strip_current(app)
        .unwrap_or(0)
        .min(widths.len().saturating_sub(1));
    let mut first = 0;
    while first < active
        && widths[first..=active]
            .iter()
            .map(|w| u32::from(*w))
            .sum::<u32>()
            > u32::from(width)
    {
        first += 1;
    }
    let mut out = Vec::new();
    let mut x = 0u16;
    for (i, w) in widths.iter().enumerate().skip(first) {
        if x >= width {
            break;
        }
        let shown = (*w).min(width - x);
        if shown < *w && shown < MIN_CUT && i != active {
            break;
        }
        out.push((i, x, shown));
        x = x.saturating_add(*w);
    }
    out
}

/// Tab under column `x` (relative to the tab bar).
pub fn hit(app: &App, x: u16, width: u16) -> Option<usize> {
    positions(app, width)
        .into_iter()
        .find(|(_, start, w)| x >= *start && x < start + w)
        .map(|(i, ..)| i)
}

/// Offset (from the bar's left edge) of tab `i`'s `x`; `None` when the tab is off screen or
/// cut before its `x`, so a cut label never closes on a click.
pub fn close_offset(app: &App, i: usize, width: u16) -> Option<u16> {
    positions(app, width)
        .into_iter()
        .find(|(j, ..)| *j == i)
        .and_then(|(_, start, w)| {
            let tags = place_tags(app);
            let full = label_width(app, i, tag_of(&tags, i));
            (w == full).then(|| start + full - 2)
        })
}

/// What a click at bar column `x` lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Label(usize),
    Close(usize),
}

pub fn hit_part(app: &App, x: u16, width: u16) -> Option<Part> {
    let i = hit(app, x, width)?;
    Some(if close_offset(app, i, width) == Some(x) {
        Part::Close(i)
    } else {
        Part::Label(i)
    })
}

/// Draws the strip; returns the cell of the cursor of an editor-strip terminal's open rename
/// field (AC-TM6) when its tab is drawn whole.
pub fn render(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) -> Option<(u16, u16)> {
    if area.height == 0 {
        return None;
    }
    buf.set_style(area, theme.tab_bar);
    if is_empty(app) {
        let (main, lunar) = crate::clock::line(app, usize::from(area.width.saturating_sub(1)));
        let main = format!(" {main}");
        let text = Style::default().fg(theme.text.fg.unwrap_or_default());
        let (x, _) = buf.set_stringn(area.x, area.y, main, usize::from(area.width), text);
        let rest = usize::from((area.x + area.width).saturating_sub(x));
        buf.set_stringn(x, area.y, lunar, rest, theme.dim);
        return None;
    }
    let tags = place_tags(app);
    let mut cursor = None;
    for (i, x, w) in positions(app, area.width) {
        // ` >_ ` comes before the field.
        if let Some(k) = terminal::strip_terminal(app, i)
            && let Some(input) = app.terminal.rename_field(app.terminal.editor[k].id())
            && w == label_width(app, i, None)
        {
            let (_, at) = super::terminal_view::field_view(input);
            cursor = Some((area.x + x + 4 + at, area.y));
        }
        let mut cx = area.x + x;
        let end = cx + w;
        for span in label(app, i, tag_of(&tags, i), theme) {
            if cx >= end {
                break;
            }
            let style: Style = span.style;
            let (nx, _) = buf.set_stringn(cx, area.y, &span.content, usize::from(end - cx), style);
            cx = nx;
        }
    }
    cursor
}
