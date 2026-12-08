//! The Disk Cleanup view (02_plan-cleanup.md §3) over the editor area: a title row with the
//! pass's state, the list by category (checkbox, what it is, size, and under it the exact
//! command or the reason it is blocked; "measuring…" for a category the scan has not reported
//! yet), the total line (what every item frees before a run, what was really freed during and
//! after it, AC-D1, AC-D3), and a footer with the buttons and the keys. Drawing reads only the
//! view's state (`commands::cleanup`); nothing here touches a file or a process.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::app::App;
use crate::cleanup::cat::Outcome;
use crate::cleanup::janitor::size_label;
use crate::cleanup::throttle::Flow;
use crate::commands::cleanup::{
    Entry, Hit, Mark, Phase, View, action_text, age_text, category_name, count_text, freed_text,
    item_label, items_size, items_total_size, short_action, size_text,
};
use crate::i18n::{self, Lang};
use crate::theme::Theme;
use crate::ui::orch_board::truncate;
use crate::ui::palette::keep_end;

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

/// The view's styles, from the theme.
struct Styles {
    text: Style,
    dim: Style,
    head: Style,
    title: Style,
    ok: Style,
    warn: Style,
    error: Style,
    cursor: Style,
    button: Style,
    rule: Style,
}

impl Styles {
    fn new(t: &Theme) -> Styles {
        let fg = |s: Style| Style {
            fg: s.fg,
            ..Style::default()
        };
        Styles {
            text: t.text,
            dim: t.text.patch(fg(t.dim)),
            head: t.text.patch(fg(t.info)).add_modifier(Modifier::BOLD),
            title: t.text.patch(fg(t.tab_active)).add_modifier(Modifier::BOLD),
            ok: t.text.patch(fg(t.ok)),
            warn: t.text.patch(fg(t.warning)),
            error: t.text.patch(fg(t.error)),
            cursor: t.list_selected,
            button: t.button_selected.add_modifier(Modifier::BOLD),
            rule: t.text.patch(fg(t.dim)),
        }
    }
}

/// One list line: text pieces on the left, one on the right, the item it belongs to.
struct Line {
    left: Vec<(String, Style)>,
    right: Option<(String, Style)>,
    item: Option<usize>,
    /// The cursor's item: the whole line in the selection colours.
    hot: bool,
    /// The left text keeps its end when cut (a path).
    path: bool,
    /// The first line of an item or a pending path: what the "more" cues count.
    count: bool,
}

impl Line {
    fn new(left: Vec<(String, Style)>) -> Line {
        Line {
            left,
            right: None,
            item: None,
            hot: false,
            path: false,
            count: false,
        }
    }
}

/// The check column: the box, a dash for a blocked row, or after the run the result (an ended
/// item is no longer checked).
fn checkbox(e: &Entry) -> &'static str {
    match &e.mark {
        Some(Mark::Ended(Outcome::Done)) => " ✓ ",
        Some(Mark::Ended(Outcome::Failed(_) | Outcome::Refused(_))) => " ✗ ",
        Some(Mark::Ended(Outcome::Stopped | Outcome::NoTime)) => " ! ",
        _ if !e.checkable() => " - ",
        _ if e.checked => "[x]",
        _ => "[ ]",
    }
}

/// The result line of an item in the confirmed run, with what it really freed (AC-D3): a
/// removed item always says it ("not measured" when it could not be), another one only when
/// something went.
fn mark_text(lang: Lang, e: &Entry, mark: &Mark, s: &Styles) -> (String, Style) {
    let (text, style) = outcome_text(lang, mark, s);
    let freed = match (mark, e.freed) {
        (Mark::Ended(Outcome::Done), Some(b)) => Some(i18n::tf(
            lang,
            "cleanup.mark_freed",
            &[("size", &size_label(b))],
        )),
        (Mark::Ended(Outcome::Done), None) => {
            Some(i18n::t(lang, "cleanup.mark_freed_unknown").to_string())
        }
        (Mark::Ended(_), Some(b)) if b > 0 => Some(i18n::tf(
            lang,
            "cleanup.mark_freed",
            &[("size", &size_label(b))],
        )),
        _ => None,
    };
    match freed {
        Some(f) => (format!("{text} · {f}"), style),
        None => (text, style),
    }
}

fn outcome_text(lang: Lang, mark: &Mark, s: &Styles) -> (String, Style) {
    match mark {
        Mark::Waiting => (i18n::t(lang, "cleanup.mark_waiting").to_string(), s.dim),
        Mark::Running => (i18n::t(lang, "cleanup.mark_running").to_string(), s.head),
        Mark::Ended(Outcome::Done) => (i18n::t(lang, "cleanup.mark_done").to_string(), s.ok),
        Mark::Ended(Outcome::Failed(why) | Outcome::Refused(why)) => (
            i18n::tf(
                lang,
                "cleanup.mark_failed",
                &[("reason", &crate::cleanup::cat::display(why))],
            ),
            s.error,
        ),
        Mark::Ended(Outcome::Stopped) => {
            (i18n::t(lang, "cleanup.mark_stopped").to_string(), s.warn)
        }
        Mark::Ended(Outcome::NoTime) => (i18n::t(lang, "cleanup.mark_no_time").to_string(), s.warn),
    }
}

/// Every line of the list, in order.
fn list_lines(view: &View, lang: Lang, s: &Styles) -> Vec<Line> {
    let mut out = Vec::new();
    let mut n = 0usize;
    for g in &view.groups {
        let mut head = Line::new(vec![(category_name(lang, g.id), s.head)]);
        if g.not_measured {
            head.right = Some((i18n::t(lang, "cleanup.not_measured").to_string(), s.warn));
        }
        out.push(head);
        for e in &g.entries {
            let hot = n == view.cursor;
            let label = item_label(lang, &e.item);
            let mut first = Line::new(vec![
                (format!(" {} ", checkbox(e)), s.text),
                (label, if e.checkable() { s.text } else { s.dim }),
            ]);
            // Right column: the age when the category knows it (D218), then the size.
            let size = size_text(lang, &e.item);
            let right = match age_text(lang, &e.item) {
                Some(age) => format!("{age} · {size}"),
                None => size,
            };
            first.right = Some((right, s.text));
            first.item = Some(n);
            first.hot = hot;
            first.path = true;
            first.count = true;
            out.push(first);
            let style = if e.item.blocked.is_some() {
                s.warn
            } else {
                s.dim
            };
            let mut second = Line::new(vec![
                ("     ".to_string(), s.dim),
                (action_text(lang, &e.item), style),
            ]);
            second.item = Some(n);
            out.push(second);
            if let Some(mark) = &e.mark {
                let (text, style) = mark_text(lang, e, mark, s);
                let mut third = Line::new(vec![("     ".to_string(), s.dim), (text, style)]);
                third.item = Some(n);
                out.push(third);
            }
            n += 1;
        }
    }
    // AC-D1: categories the scan is still measuring, in the scan's order after those it has
    // reported.
    if matches!(view.phase, Phase::Scanning(..)) {
        for id in &view.measuring {
            let mut head = Line::new(vec![(category_name(lang, id), s.head)]);
            head.right = Some((i18n::t(lang, "cleanup.measuring").to_string(), s.dim));
            out.push(head);
        }
    }
    if !view.pending.is_empty() {
        let mut head = Line::new(vec![(i18n::t(lang, "cleanup.pending").to_string(), s.head)]);
        head.right = Some((i18n::t(lang, "cleanup.pending_note").to_string(), s.dim));
        out.push(head);
        for p in &view.pending {
            let mut l = Line::new(vec![("     ".to_string(), s.dim), (p.clone(), s.dim)]);
            l.path = true;
            l.count = true;
            out.push(l);
        }
    }
    out
}

/// Fewer cells than this for the running item's action: the progress line leaves it out (the
/// item's row shows it) rather than show a stub of it.
const MIN_WHAT: usize = 8;

/// The right half of the title row: what the pass is doing, in at most `room` cells when it
/// can. The run's count, the freed size and the throttle reason must stay readable at 80x24,
/// so the running item's action is the part shortened or left out to make them fit.
fn status(view: &View, lang: Lang, room: usize) -> String {
    let busy = match view.flow {
        Flow::Slowed | Flow::PausedBusy => i18n::t(lang, "cleanup.throttled"),
        Flow::PausedInput => i18n::t(lang, "cleanup.paused_input"),
        Flow::Running => "",
    };
    let busy_w = if busy.is_empty() {
        0
    } else {
        width_of(" · ") + width_of(busy)
    };
    let main = match &view.phase {
        Phase::Scanning(..) if view.waiting() => i18n::t(lang, "cleanup.finishing").to_string(),
        Phase::Scanning(i, n) => i18n::tf(lang, "cleanup.scanning", &[("i", i), ("n", n)]),
        // Nothing can be checked (an empty list, only blocked rows): no selection to report.
        Phase::Listed if !can_clean(view) => String::new(),
        Phase::Listed => listed_text(view, lang, room),
        Phase::Running => {
            let (ended, total) = view.progress();
            let freed = freed_text(lang, view.freed());
            // Without the action: the full words where they fit, else only the figures, so the
            // freed size is never the part that is cut.
            let between = |i: usize| {
                let full = i18n::tf(
                    lang,
                    "cleanup.progress_between",
                    &[("i", &i), ("n", &total), ("freed", &freed)],
                );
                if width_of(&full) <= room {
                    full
                } else {
                    i18n::tf(
                        lang,
                        "cleanup.progress_min",
                        &[("i", &i), ("n", &total), ("freed", &freed)],
                    )
                }
            };
            match view.current() {
                Some((i, e)) => {
                    let line = |what: &str| {
                        i18n::tf(
                            lang,
                            "cleanup.progress",
                            &[
                                ("i", &(i + 1)),
                                ("n", &total),
                                ("what", &what),
                                ("freed", &freed),
                            ],
                        )
                    };
                    let what = short_action(lang, &e.item);
                    let avail = room
                        .saturating_sub(busy_w)
                        .saturating_sub(width_of(&line("")));
                    if width_of(&what) <= avail {
                        line(&what)
                    } else if avail >= MIN_WHAT {
                        // The template's own "…" marks the cut.
                        let cut = truncate(&what, avail + 1);
                        line(cut.strip_suffix('…').unwrap_or(&cut))
                    } else {
                        between(i + 1)
                    }
                }
                None => between(ended),
            }
        }
        Phase::Done => {
            let (full, min) = finished_texts(view, lang);
            // Too wide: the size alone, since the cut falls at the end and the item rows already
            // show what was removed.
            if width_of(&full) <= room { full } else { min }
        }
        Phase::Busy | Phase::Failed(_) => String::new(),
    };
    // The reason goes before any of the main text is cut: the freed size must stay whole.
    if main.is_empty() {
        busy.to_string()
    } else if busy.is_empty() || width_of(&main) + busy_w > room {
        main
    } else {
        format!("{main} · {busy}")
    }
}

/// The Done sentence in full and its size-only form.
fn finished_texts(view: &View, lang: Lang) -> (String, String) {
    let (_, total) = view.progress();
    let removed = removed_count(view);
    let freed = freed_text(lang, view.freed());
    (
        i18n::tf(
            lang,
            "cleanup.finished",
            &[("removed", &removed), ("n", &total), ("freed", &freed)],
        ),
        i18n::tf(lang, "cleanup.finished_min", &[("freed", &freed)]),
    )
}

/// The Listed forms, widest first: count and size with the word, count and size, the size.
fn listed_forms(view: &View, lang: Lang) -> [String; 3] {
    let items = view.checked();
    let size = items_size(lang, &items);
    let n = items.len();
    [
        i18n::tf(lang, "cleanup.selected", &[("count", &n), ("size", &size)]),
        i18n::tf(
            lang,
            "cleanup.selected_min",
            &[("count", &n), ("size", &size)],
        ),
        size,
    ]
}

/// The first Listed form that fits `room`; the size alone when none does, so the size is the
/// last thing given up.
fn listed_text(view: &View, lang: Lang, room: usize) -> String {
    let [full, short, size] = listed_forms(view, lang);
    [full, short]
        .into_iter()
        .find(|f| width_of(f) <= room)
        .unwrap_or(size)
}

/// Run items that ended removed.
fn removed_count(view: &View) -> usize {
    view.run
        .iter()
        .filter(|&&(g, e)| view.groups[g].entries[e].mark == Some(Mark::Ended(Outcome::Done)))
        .count()
}

/// The total line above the footer: before a run, what every item that can be checked frees
/// (what Clean all takes, AC-D1), "so far" while the scan measures; during and after a run,
/// what was really freed (AC-D3). None: no line (nothing that can be checked).
fn total_line(view: &View, lang: Lang) -> Option<(String, String)> {
    match &view.phase {
        Phase::Scanning(..) => {
            let items = view.cleanable();
            let count = count_text(lang, items.len());
            Some((
                i18n::tf(lang, "cleanup.total_scanning", &[("items", &count)]),
                items_total_size(lang, &items),
            ))
        }
        Phase::Listed => {
            let items = view.cleanable();
            if items.is_empty() {
                return None;
            }
            let count = count_text(lang, items.len());
            Some((
                i18n::tf(lang, "cleanup.total", &[("items", &count)]),
                items_total_size(lang, &items),
            ))
        }
        // The freed size is already in the title row; repeating it would cost a list row.
        Phase::Running | Phase::Done | Phase::Busy | Phase::Failed(_) => None,
    }
}

/// The text shown instead of a list (busy, failed, empty, scanning with nothing yet).
fn body_text(view: &View, lang: Lang) -> Option<String> {
    match &view.phase {
        Phase::Busy => Some(i18n::t(lang, "cleanup.busy").to_string()),
        Phase::Failed(e) if e.is_empty() => Some(i18n::t(lang, "cleanup.ended").to_string()),
        Phase::Failed(e) => Some(i18n::tf(lang, "cleanup.failed", &[("error", e)])),
        Phase::Scanning(..) if view.groups.is_empty() && view.measuring.is_empty() => {
            Some(i18n::t(lang, "cleanup.scanning_first").to_string())
        }
        Phase::Listed | Phase::Done if view.groups.is_empty() && view.pending.is_empty() => {
            Some(i18n::t(lang, "cleanup.empty").to_string())
        }
        _ => None,
    }
}

/// Some row can be checked: "Clean selected…" has something to act on.
fn can_clean(view: &View) -> bool {
    view.entries().any(Entry::checkable)
}

/// The footer's buttons in this phase.
fn buttons(view: &View, lang: Lang) -> Vec<(String, Hit)> {
    let b = |text: &str, hit: Hit| (format!(" {text} "), hit);
    match view.phase {
        Phase::Scanning(..) | Phase::Running => {
            vec![b(i18n::t(lang, "cleanup.button_stop"), Hit::Stop)]
        }
        Phase::Listed if can_clean(view) => vec![
            b(i18n::t(lang, "cleanup.button_clean"), Hit::Clean),
            b(i18n::t(lang, "cleanup.button_clean_all"), Hit::CleanAll),
            b(i18n::t(lang, "cleanup.button_rescan"), Hit::Rescan),
            b(i18n::t(lang, "cleanup.button_close"), Hit::Close),
        ],
        Phase::Listed | Phase::Done | Phase::Busy | Phase::Failed(_) => vec![
            b(i18n::t(lang, "cleanup.button_rescan"), Hit::Rescan),
            b(i18n::t(lang, "cleanup.button_close"), Hit::Close),
        ],
    }
}

/// The footer's key help in this phase, and a shorter one for where it does not fit.
fn keys_text(view: &View, lang: Lang) -> (&'static str, Option<&'static str>) {
    match view.phase {
        Phase::Scanning(..) | Phase::Running => (i18n::t(lang, "cleanup.keys_running"), None),
        Phase::Listed if can_clean(view) => (
            i18n::t(lang, "cleanup.keys_list"),
            Some(i18n::t(lang, "cleanup.keys_list_short")),
        ),
        Phase::Listed | Phase::Done | Phase::Busy | Phase::Failed(_) => {
            (i18n::t(lang, "cleanup.keys_done"), None)
        }
    }
}

fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, w: u16, style: Style) -> u16 {
    if w == 0 {
        return x;
    }
    let (end, _) = buf.set_stringn(x, y, s, usize::from(w), style);
    end
}

/// Draws the view over `area` (the editor area); records the click targets.
pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, theme: &Theme) {
    let lang = app.lang();
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    view.hits.clear();
    if area.width < 8 || area.height == 0 {
        return;
    }
    let s = Styles::new(theme);
    buf.set_style(area, s.text);
    for y in area.y..area.y + area.height {
        buf.set_stringn(
            area.x,
            y,
            " ".repeat(usize::from(area.width)),
            usize::from(area.width),
            s.text,
        );
    }
    let (x0, w) = (area.x + 1, area.width.saturating_sub(2));
    let wu = usize::from(w);
    // Title row: the name, and on the right what the pass is doing.
    let title = i18n::t(lang, "cleanup.title");
    let beside = wu.saturating_sub(width_of(title)).saturating_sub(2);
    let mut room = beside;
    let mut st = status(view, lang, room);
    // While running, the freed size is the only total there is: when it does not fit beside the
    // name, the name gives way and the status takes the row.
    // Done also takes the row when its whole sentence fits only without the name, and Listed
    // when even the count without the word does not fit beside it: the name gives way before
    // the words do.
    let yields = match view.phase {
        Phase::Running => width_of(&st) > beside,
        Phase::Done => {
            let (full, _) = finished_texts(view, lang);
            width_of(&st) > beside || (width_of(&full) > beside && width_of(&full) <= wu)
        }
        Phase::Listed if can_clean(view) => {
            let [_, short, _] = listed_forms(view, lang);
            width_of(&short) > beside
        }
        _ => false,
    };
    if yields {
        room = wu;
        st = status(view, lang, room);
    } else {
        put(buf, x0, area.y, title, w, s.title);
    }
    if room > 0 && !st.is_empty() {
        let st = truncate(&st, room);
        let sx = x0 + w - width_of(&st) as u16;
        let style = if matches!(view.flow, Flow::Running) {
            s.dim
        } else {
            s.warn
        };
        put(buf, sx, area.y, &st, w, style);
    }
    if area.height < 4 {
        return;
    }
    let rule = "─".repeat(wu);
    put(buf, x0, area.y + 1, &rule, w, s.rule);
    let foot = area.y + area.height - 1;
    put(buf, x0, foot - 1, &rule, w, s.rule);
    // Footer: the buttons, then the keys when they fit. Where they do not all fit, the lower
    // priority ones go first (Rescan, Clean all, Clean selected): Close always stays.
    let mut btns = buttons(view, lang);
    let used = |b: &[(String, Hit)]| b.iter().map(|(f, _)| width_of(f) + 1).sum::<usize>();
    for drop in [Hit::Rescan, Hit::CleanAll, Hit::Clean] {
        if used(&btns) <= wu + 1 {
            break;
        }
        btns.retain(|(_, h)| *h != drop);
    }
    let mut x = x0;
    for (face, hit) in btns {
        let fw = width_of(&face) as u16;
        if x + fw > x0 + w {
            break;
        }
        put(buf, x, foot, &face, fw, s.button);
        view.hits.push((Rect::new(x, foot, fw, 1), hit));
        x += fw + 1;
    }
    // The key help beside the buttons; when it does not fit there, on the rule above them, so
    // it never disappears: in full where it fits (120 columns), else the short one (80).
    let (keys, short) = keys_text(view, lang);
    let left = usize::from((x0 + w).saturating_sub(x + 1));
    if width_of(keys) <= left {
        put(buf, x0 + w - width_of(keys) as u16, foot, keys, w, s.dim);
    } else {
        // The left of that rule is kept for the "↓ n more" cue.
        let room = wu.saturating_sub(14);
        let keys = match short {
            Some(short) if width_of(keys) + 2 > room => short,
            _ => keys,
        };
        // Cut from the front: the closing hint (esc) is the one that must stay.
        let shown = keep_end(&format!(" {keys} "), room);
        let kx = x0 + w - width_of(&shown) as u16;
        put(buf, kx, foot - 1, &shown, w, s.dim);
    }
    // The list between the rules.
    let top = area.y + 2;
    let mut rows = usize::from(foot.saturating_sub(1).saturating_sub(top));
    if rows == 0 {
        return;
    }
    if let Some(text) = body_text(view, lang) {
        for (i, l) in crate::ui::dialog::wrap(&text, w)
            .iter()
            .take(rows)
            .enumerate()
        {
            put(buf, x0, top + i as u16, l, w, s.text);
        }
        return;
    }
    // The total line, right above the rule, its size under the size column; the list keeps
    // at least two rows.
    if rows >= 3
        && let Some((left, right)) = total_line(view, lang)
    {
        rows -= 1;
        let y = foot - 2;
        let right = truncate(&right, wu);
        let right_w = width_of(&right);
        let left_room = wu.saturating_sub(right_w + 2);
        put(
            buf,
            x0,
            y,
            &truncate(&left, left_room),
            left_room as u16,
            s.head,
        );
        put(buf, x0 + w - right_w as u16, y, &right, w, s.head);
    }
    let lines = list_lines(view, lang, &s);
    // Keep the cursor's lines (and its category head above the first item) in view.
    if let Some(first) = lines.iter().position(|l| l.item == Some(view.cursor)) {
        let last = lines
            .iter()
            .rposition(|l| l.item == Some(view.cursor))
            .unwrap_or(first);
        let first = if first > 0 && lines[first - 1].item.is_none() {
            first - 1
        } else {
            first
        };
        if first < view.scroll {
            view.scroll = first;
        } else if last >= view.scroll + rows {
            view.scroll = last + 1 - rows;
        }
    }
    view.scroll = view.scroll.min(lines.len().saturating_sub(rows));
    for (i, line) in lines.iter().skip(view.scroll).take(rows).enumerate() {
        let y = top + i as u16;
        let right_w = line.right.as_ref().map_or(0, |(t, _)| width_of(t));
        let left_room = if right_w > 0 {
            wu.saturating_sub(right_w + 2)
        } else {
            wu
        };
        if line.hot {
            let fill = " ".repeat(wu);
            put(buf, x0, y, &fill, w, s.cursor);
        }
        let mut x = x0;
        let mut used = 0usize;
        let n = line.left.len();
        for (k, (text, style)) in line.left.iter().enumerate() {
            let room = left_room.saturating_sub(used);
            let shown = if k + 1 == n && line.path {
                keep_end(text, room)
            } else {
                truncate(text, room)
            };
            let style = if line.hot { s.cursor } else { *style };
            x = put(buf, x, y, &shown, room as u16, style);
            used += width_of(&shown);
        }
        if let Some((text, style)) = &line.right {
            let t = truncate(text, wu);
            let rx = x0 + w - width_of(&t) as u16;
            let style = if line.hot { s.cursor } else { *style };
            put(buf, rx, y, &t, w, style);
        }
        if let Some(n) = line.item {
            view.hits.push((Rect::new(x0, y, w, 1), Hit::Item(n)));
        }
    }
    // What the window leaves out, on the rules around it: "↑ 2 more" above, "↓ 5 more" below
    // (items and pending paths; the wheel, the arrows or PageDown bring them in).
    let above = lines[..view.scroll].iter().filter(|l| l.count).count();
    let below = lines
        .iter()
        .skip(view.scroll + rows)
        .filter(|l| l.count)
        .count();
    let cues = [
        (
            above,
            i18n::tf(lang, "cleanup.more_above", &[("count", &above)]),
            area.y + 1,
        ),
        (
            below,
            i18n::tf(lang, "cleanup.more_below", &[("count", &below)]),
            foot - 1,
        ),
    ];
    for (n, text, y) in cues {
        if n > 0 {
            put(
                buf,
                x0 + 1,
                y,
                &format!(" {text} "),
                w.saturating_sub(1),
                s.warn,
            );
        }
    }
}
