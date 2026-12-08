//! The welcome screen (no file open): project facts, the keys to start with and a live
//! resource monitor. Wide terminals get a two-column dashboard, narrow ones a short single
//! column; what does not fit is dropped, never wrapped.
//!
//! Drawing only reads what the app already holds (`App::monitor`, the file index, the recent
//! list); nothing here touches the file system or `/proc`.

use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use vr_syntax::Capture;

use crate::app::App;
use crate::i18n::{self, Lang};
use crate::monitor::{HISTORY, MemInfo, Monitor, Ring};
use crate::theme::Theme;

#[path = "welcome_accounts.rs"]
pub(super) mod accounts;
#[path = "welcome_calendar.rs"]
mod calendar;

pub use calendar::{CalHit, CalView, Date, Shown, local_date};
#[cfg(test)]
pub use calendar::{TEST_TODAY, set_today};

/// The local date the calendar card counts from (a fixed date in unit tests, `set_today`).
pub fn calendar_today() -> Date {
    calendar::today()
}

/// The first and the last month (year, month) the calendar card can show: the almanac's range.
pub fn calendar_range() -> ((i32, u32), (i32, u32)) {
    calendar::month_range()
}

/// What the calendar card shows now: the session's view (`App::cal_view`) on today's date.
fn calendar_shown(app: &App) -> Shown {
    Shown {
        // Only the window (it knows its cell size) draws the meet colour of the grid's lines.
        meet: app.cell_px != (0, 0),
        ..app.cal_view.shown(calendar::today())
    }
}

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Rows of the CPU history graph in the full layout.
const GRAPH_ROWS: u16 = 6;
const WARN_AT: f32 = 60.0;
const CRIT_AT: f32 = 85.0;

/// The command the welcome screen's Add workspace button runs (AC-2, D2).
pub const ADD_WORKSPACE_COMMAND: &str = "workspace.add_workspace";

/// The command the welcome screen's SSH entry runs (AC-R1): the host list of `/remote`.
pub const REMOTE_CONNECT_COMMAND: &str = "remote.connect";

/// The command the welcome screen's AI button runs (AC-9, D6): the AI picker, as `ctrl+f12`.
pub const AI_SESSION_COMMAND: &str = "ai.new";

/// The command the welcome screen's Disk Cleanup button runs (02_plan-cleanup.md §3).
pub const DISK_CLEANUP_COMMAND: &str = crate::commands::cleanup::OPEN;

/// One button of the welcome screen's action list: its face, the command whose key is shown
/// beside it, and what a click on it reaches.
pub struct Action {
    pub face: String,
    pub command: &'static str,
    pub hit: WelcomeHit,
}

/// The Add workspace button's face in the language in use.
pub fn add_workspace_face(app: &App) -> String {
    format!(" {} ", app.t("welcome.add_workspace"))
}

fn ai_session_action(app: &App) -> Action {
    Action {
        face: format!(" {} ", app.t("welcome.ai_session")),
        command: AI_SESSION_COMMAND,
        hit: WelcomeHit::AiSession,
    }
}

/// The action list shown without a folder, one button per row in this order. Rows suit any
/// width (40 columns too); the layout below keeps room for three of them at 80x24 and 40x12.
fn actions(app: &App) -> Vec<Action> {
    vec![
        Action {
            face: add_workspace_face(app),
            command: ADD_WORKSPACE_COMMAND,
            hit: WelcomeHit::AddWorkspace,
        },
        ai_session_action(app),
        Action {
            face: format!(" {} ", app.t("welcome.remote_connect")),
            command: REMOTE_CONNECT_COMMAND,
            hit: WelcomeHit::RemoteConnect,
        },
    ]
}

/// The buttons shown while the workspace has folders (AC-9, D77): the AI button, at the head
/// of the START list (in the compact layout, above the meters).
fn folder_actions(app: &App) -> Vec<Action> {
    vec![ai_session_action(app)]
}

/// What a click on the welcome screen reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeHit {
    /// A recent workspace row (index into `recent_workspaces.entries`).
    Recent(usize),
    /// The Add workspace button.
    AddWorkspace,
    /// The AI button: the AI picker (AC-9).
    AiSession,
    /// The SSH entry: `remote.connect` (AC-R1).
    RemoteConnect,
    /// The Disk Cleanup button beside the free space (`cleanup.open`); never shown while an
    /// SSH place is active (LocalOnly).
    DiskCleanup,
    /// A target of the calendar card or strip (D-WS2-24).
    Cal(CalHit),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// One column: name, root, CPU and RAM lines, a few keys.
    Compact,
    /// Two columns, one-row CPU history, per-core glyph row.
    Medium,
    /// Two columns with the history graph and per-core bars.
    Full,
}

fn mode_for(area: Rect) -> Mode {
    if area.width < 64 || area.height < 16 {
        Mode::Compact
    } else if area.width >= 110 && area.height >= 26 {
        Mode::Full
    } else {
        Mode::Medium
    }
}

struct Palette {
    name: Style,
    text: Style,
    dim: Style,
    head: Style,
    own_head: Style,
    sep: Style,
    line: Style,
    ok: Style,
    warn: Style,
    /// The card's orange (bad day values) and the hour boxes' time range: the ANSI Yellow / Red
    /// and the dim grey of the plain themes fall under 4.5:1 there, so they get 256-colour
    /// stand-ins; palettes that set their own colours keep them.
    orange: Style,
    hour_span: Style,
    crit: Style,
    button: Style,
    /// The card's hot pink (Sunday, CN, big numeral, Kiêng) as a text colour: never the header's
    /// colour, as in the image.
    pink: Style,
    /// The today block: the button's text on the card's pink.
    today: Style,
    /// The card's purple accent (moon marks, legend marks, the proverb).
    accent: Style,
    /// The picked day of the calendar (D-WS2-24) when it is not today: the accent filling its
    /// cell ([`picked_fill`]), the today block's text colour on it, so it is filled like today in
    /// another tone.
    picked: Style,
    /// Fill of the card's hour boxes: the popup surface, a step above the screen.
    surface: Style,
}

/// The theme's dim, except where it is too pale for the labels and day numbers drawn in it: the
/// light theme's grey is 3.95:1 on white, so the welcome uses #767676 (4.54:1). Only this screen
/// is changed, not the shared token.
fn welcome_dim(t: &Theme) -> Style {
    match t.dim.fg {
        Some(Color::Gray) => Style {
            fg: Some(Color::Indexed(243)),
            ..Style::default()
        },
        _ => fg_only(t.dim),
    }
}

/// The picked day's fill: the accent, unless the theme's accent is also its today pink (dracula
/// fills the selected button, and so today, with its purple accent); then the header's colour,
/// so the picked square never looks like today.
fn picked_fill(t: &Theme, today: Option<Color>) -> Option<Color> {
    [t.syntax(Capture::VariableBuiltin).fg, t.info.fg, t.error.fg]
        .into_iter()
        .flatten()
        .find(|&c| Some(c) != today)
}

fn fg_only(s: Style) -> Style {
    Style {
        fg: s.fg,
        ..Style::default()
    }
}

impl Palette {
    fn new(t: &Theme) -> Palette {
        let bold = Modifier::BOLD;
        // The image's pink differs from its cyan header (and Nên): the selected button's fill,
        // unless the theme fills that button with the header's colour (dark, light); then the
        // error colour.
        let pink = t
            .button_selected
            .bg
            .filter(|&c| Some(c) != t.info.fg)
            .or(t.error.fg);
        let dark_ansi = t.dim.fg == Some(Color::DarkGray);
        let pink = match pink {
            Some(Color::Red) if dark_ansi => Some(Color::Indexed(205)),
            other => other,
        };
        let orange = match t.warning.fg {
            Some(Color::Yellow) if dark_ansi => Style::default().fg(Color::Indexed(208)),
            _ => fg_only(t.warning),
        };
        let hour_span = match t.dim.fg {
            Some(Color::DarkGray) => Style::default().fg(Color::Indexed(248)),
            Some(Color::Gray) => Style::default().fg(Color::Indexed(240)),
            _ => welcome_dim(t),
        };
        Palette {
            name: fg_only(t.tab_active).add_modifier(bold),
            text: fg_only(t.text),
            dim: welcome_dim(t),
            head: fg_only(t.info).add_modifier(bold),
            own_head: fg_only(t.syntax(Capture::VariableBuiltin)).add_modifier(bold),
            sep: match t.gutter.fg {
                // Index 7 is ~1.2:1 on the light page; the welcome's dim is 4.5:1.
                Some(Color::Gray) => welcome_dim(t),
                _ => fg_only(t.gutter),
            },
            line: Style {
                fg: t.selection.bg,
                ..Style::default()
            },
            ok: fg_only(t.ok),
            warn: fg_only(t.warning),
            orange,
            hour_span,
            crit: fg_only(t.error),
            button: t.button_selected.add_modifier(bold),
            pink: pink.map_or(fg_only(t.error), |c| Style::default().fg(c)),
            today: Style {
                fg: t.button_selected.fg,
                bg: pink,
                ..Style::default()
            }
            .add_modifier(bold),
            accent: fg_only(t.syntax(Capture::VariableBuiltin)),
            picked: Style {
                fg: t.button_selected.fg,
                bg: picked_fill(t, pink),
                ..Style::default()
            }
            .add_modifier(bold),
            surface: Style {
                bg: t.popup.bg,
                ..Style::default()
            },
        }
    }

    /// Colour of a meter value: green below 60 %, orange to 84 %, red from 85 %.
    fn level(&self, pct: f32) -> Style {
        if pct >= CRIT_AT {
            self.crit
        } else if pct >= WARN_AT {
            self.warn
        } else {
            self.ok
        }
    }

    /// Colour of a history glyph: the normal tone, then the two warning levels.
    fn trace(&self, pct: f32) -> Style {
        if pct >= CRIT_AT {
            self.crit
        } else if pct >= WARN_AT {
            self.warn
        } else {
            self.head
        }
    }
}

/// Draws inside one column; everything is clipped to its right edge and the bottom.
struct Pen<'a> {
    buf: &'a mut Buffer,
    left: u16,
    width: u16,
    top: u16,
    bottom: u16,
}

impl Pen<'_> {
    /// Writes `s` at column `x` (relative to the column) of row `row`; returns the next x.
    fn put(&mut self, x: u16, row: u16, s: &str, style: Style) -> u16 {
        let y = self.top + row;
        if y >= self.bottom || x >= self.width {
            return x;
        }
        let (nx, _) = self
            .buf
            .set_stringn(self.left + x, y, s, usize::from(self.width - x), style);
        nx - self.left
    }

    /// Writes `s` ending at the right edge of the column.
    fn put_right(&mut self, row: u16, s: &str, style: Style) {
        let w = text_width(s);
        self.put(self.width.saturating_sub(w), row, s, style);
    }

    fn rule(&mut self, row: u16, label: &str, label_style: Style, line: Style) {
        let x = self.put(0, row, label, label_style) + 1;
        let fill = "─".repeat(usize::from(self.width.saturating_sub(x)));
        self.put(x, row, &fill, line);
    }

    fn rows(&self) -> u16 {
        self.bottom.saturating_sub(self.top)
    }
}

fn text_width(s: &str) -> u16 {
    Span::raw(s).width().min(usize::from(u16::MAX)) as u16
}

/// `s` cut from the left with a leading `…` when it is wider than `w`.
fn clip_left(s: &str, w: u16) -> String {
    if text_width(s) <= w {
        return s.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = text_width(c.encode_utf8(&mut [0; 4]));
        if used + cw > w {
            break;
        }
        used += cw;
        kept.push(c);
    }
    kept.push('…');
    kept.iter().rev().collect()
}

fn pct_cell(p: Option<f32>) -> String {
    match p {
        Some(v) => format!("{:>3}%", v.round() as u32),
        None => format!("{:>4}", "—"),
    }
}

fn gib(kib: u64) -> f64 {
    kib as f64 / (1024.0 * 1024.0)
}

fn mem_text(used: Option<u64>, total: Option<u64>) -> String {
    match (used, total) {
        (Some(u), Some(t)) => format!("{:.1}/{:.1} GiB", gib(u), gib(t)),
        _ => "—".to_string(),
    }
}

fn mem_pct(used: Option<u64>, total: Option<u64>) -> Option<f32> {
    let t = total.filter(|&t| t > 0)?;
    Some(used? as f32 * 100.0 / t as f32)
}

fn rss_text(kib: Option<u64>) -> String {
    match kib {
        Some(k) if k >= 1024 * 1024 => format!("{:.1} GiB", gib(k)),
        Some(k) => format!("{} MiB", k / 1024),
        None => "—".to_string(),
    }
}

fn uptime_text(secs: Option<u64>) -> String {
    let Some(s) = secs else {
        return "—".to_string();
    };
    let (d, h, m) = (s / 86_400, s / 3600 % 24, s / 60 % 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 file", "1,284 files"; `more` (the index stopped at its cap) adds a "+" and is plural.
fn files_text(lang: Lang, n: usize, more: bool) -> String {
    let plus = if more { "+" } else { "" };
    let n_text = format!("{}{plus}", thousands(n));
    if n == 1 && !more {
        i18n::tf(lang, "welcome.files_one", &[("n", &n_text)])
    } else {
        i18n::tf(lang, "welcome.files_other", &[("n", &n_text)])
    }
}

fn block_for(pct: f32) -> char {
    BLOCKS[((pct.clamp(0.0, 100.0) / 100.0 * 7.0).round() as usize).min(7)]
}

/// One glyph per sample, newest at the right edge; older samples fall off the left.
fn spark(pen: &mut Pen, x: u16, row: u16, w: u16, ring: &Ring, scale: f32, p: &Palette) {
    let n = ring.len().min(usize::from(w));
    let skip = ring.len() - n;
    let start = w - n as u16;
    for (i, v) in ring.iter().skip(skip).enumerate() {
        pen.put(
            x + start + i as u16,
            row,
            block_for(v * 100.0 / scale).encode_utf8(&mut [0; 4]),
            p.trace(v),
        );
    }
}

/// A true percentage: filled cells in the level colour, the rest as a track.
fn bar(pen: &mut Pen, x: u16, row: u16, w: u16, pct: Option<f32>, p: &Palette) {
    let style = pct.map_or(p.dim, |v| p.level(v));
    bar_styled(pen, x, row, w, pct, style, p);
}

fn bar_styled(
    pen: &mut Pen,
    x: u16,
    row: u16,
    w: u16,
    pct: Option<f32>,
    style: Style,
    p: &Palette,
) {
    let filled = pct.map_or(0, |v| {
        ((v.clamp(0.0, 100.0) / 100.0 * f32::from(w)).round() as u16).min(w)
    });
    pen.put(x, row, &"█".repeat(usize::from(filled)), style);
    pen.put(
        x + filled,
        row,
        &"░".repeat(usize::from(w - filled)),
        p.line,
    );
}

fn pct_value(pen: &mut Pen, x: u16, row: u16, v: Option<f32>, p: &Palette) {
    let style = v.map_or(p.dim, |v| p.level(v));
    pen.put(x, row, &pct_cell(v), style);
}

/// `LABEL spark  pct` over the column width.
fn cpu_trace_row(pen: &mut Pen, row: u16, m: &Monitor, p: &Palette) {
    pen.put(0, row, "CPU ", p.dim);
    let w = pen.width.saturating_sub(4 + 1 + 4);
    spark(pen, 4, row, w, &m.cpu_history, 100.0, p);
    pct_value(pen, pen.width.saturating_sub(4), row, m.reading.cpu, p);
}

/// `LABEL bar used/total  pct`; `mem_w` is the width of the figures column.
fn mem_row(
    pen: &mut Pen,
    row: u16,
    label: &str,
    used: Option<u64>,
    total: Option<u64>,
    mem_w: u16,
    p: &Palette,
) {
    let pct = mem_pct(used, total);
    pen.put(0, row, label, p.dim);
    let bar_w = pen.width.saturating_sub(4 + 1 + mem_w + 1 + 4);
    bar(pen, 4, row, bar_w, pct, p);
    let text = mem_text(used, total);
    let tx = 4 + bar_w + 1 + mem_w.saturating_sub(text_width(&text));
    pen.put(tx, row, &text, p.text);
    pct_value(pen, pen.width.saturating_sub(4), row, pct, p);
}

/// Bytes as GiB, or TiB from one TiB up.
fn size_text(bytes: u64, tib: bool) -> String {
    if tib {
        format!("{:.1}", bytes as f64 / (1u64 << 40) as f64)
    } else {
        format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
    }
}

fn disk_unit(d: &crate::monitor::DiskUsage) -> &'static str {
    if d.total >= 1 << 40 { "TiB" } else { "GiB" }
}

/// `used/total GiB`.
fn disk_text(d: Option<&crate::monitor::DiskUsage>) -> String {
    match d {
        Some(d) => {
            let tib = d.total >= 1 << 40;
            format!(
                "{}/{} {}",
                size_text(d.used, tib),
                size_text(d.total, tib),
                disk_unit(d)
            )
        }
        None => "—".to_string(),
    }
}

/// `12.3 GiB free`.
fn free_text(lang: Lang, d: Option<&crate::monitor::DiskUsage>) -> String {
    match d {
        Some(d) => {
            let size = format!("{} {}", size_text(d.free, d.total >= 1 << 40), disk_unit(d));
            i18n::tf(lang, "welcome.free", &[("size", &size)])
        }
        None => "—".to_string(),
    }
}

/// Colour of the disk row: it warns on low free space, not on high use (D52).
fn disk_style(d: Option<&crate::monitor::DiskUsage>, p: &Palette) -> Style {
    use crate::monitor::DiskLevel;
    match d.map(|d| d.level()) {
        None => p.dim,
        Some(DiskLevel::Ok) => p.ok,
        Some(DiskLevel::Warning) => p.warn,
        Some(DiskLevel::Error) => p.crit,
    }
}

/// `DSK bar figures  pct`, the bar and percentage coloured by free space. `figures` is the
/// text and `fig_w` its column width.
fn disk_row(
    pen: &mut Pen,
    row: u16,
    d: Option<&crate::monitor::DiskUsage>,
    figures: &str,
    fig_w: u16,
    p: &Palette,
) {
    let pct = d.and_then(|d| d.used_pct());
    let style = disk_style(d, p);
    pen.put(0, row, "DSK ", p.dim);
    let bar_w = pen.width.saturating_sub(4 + 1 + fig_w + 1 + 4);
    bar_styled(pen, 4, row, bar_w, pct, style, p);
    let tx = 4 + bar_w + 1 + fig_w.saturating_sub(text_width(figures));
    pen.put(tx, row, figures, p.text);
    pen.put(pen.width.saturating_sub(4), row, &pct_cell(pct), style);
}

fn mem_widths(mem: &MemInfo) -> u16 {
    text_width(&mem_text(mem.used(), mem.total))
        .max(text_width(&mem_text(mem.swap_used(), mem.swap_total)))
}

struct Hint {
    key: String,
    title: &'static str,
    /// Lower is kept first when rows run out.
    priority: u8,
}

/// The keys that start things, from the keymap (USER-5); a command without a key is left out.
fn hints(app: &App) -> Vec<Hint> {
    let all: [(&str, &'static str, u8); 7] = [
        ("file.goto", app.t("welcome.hint_goto"), 0),
        ("app.palette", app.t("welcome.hint_palette"), 1),
        ("explorer.toggle_focus", app.t("welcome.hint_explorer"), 2),
        ("file.open", app.t("welcome.hint_open"), 4),
        ("terminal.toggle", app.t("welcome.hint_terminal"), 5),
        ("ai.toggle", app.t("welcome.hint_ai"), 6),
        ("app.quit", app.t("welcome.hint_quit"), 3),
    ];
    all.iter()
        .filter_map(|&(cmd, title, priority)| {
            // The display key (D261); without the kitty protocol a key the terminal cannot send
            // is not recommended, so a command with only such keys is left out (D223).
            let key = app.display_key(cmd)?;
            if !app.keyboard_enhanced
                && key
                    .parse::<vr_config::KeyChord>()
                    .is_ok_and(|k| crate::event_loop::legacy_unreachable(&k))
            {
                return None;
            }
            Some(Hint {
                key,
                title,
                priority,
            })
        })
        .collect()
}

/// The first `n` hints by priority, in display order.
fn keep(hints: Vec<Hint>, n: usize) -> Vec<Hint> {
    if n >= hints.len() {
        return hints;
    }
    let mut by_priority: Vec<u8> = hints.iter().map(|h| h.priority).collect();
    by_priority.sort_unstable();
    let limit = by_priority.get(n.saturating_sub(1)).copied();
    hints
        .into_iter()
        .filter(|h| n > 0 && limit.is_some_and(|l| h.priority <= l))
        .collect()
}

fn key_rows(pen: &mut Pen, row: u16, hints: &[Hint], p: &Palette) {
    let kw = hints.iter().map(|h| text_width(&h.key)).max().unwrap_or(0);
    for (i, h) in hints.iter().enumerate() {
        let r = row + i as u16;
        pen.put(0, r, &h.key, p.head);
        pen.put(kw + 2, r, h.title, p.text);
    }
}

/// Where the second column of the hints starts when they go two to a row (row by row in display
/// order, keys aligned); `None` when two do not fit `width`.
fn paired_keys_x(hints: &[Hint], width: u16) -> Option<u16> {
    let kw = hints.iter().map(|h| text_width(&h.key)).max().unwrap_or(0);
    let col = |odd: usize| {
        hints
            .iter()
            .skip(odd)
            .step_by(2)
            .map(|h| kw + 2 + text_width(h.title))
            .max()
            .unwrap_or(0)
    };
    let x = col(0) + 3;
    (x + col(1) <= width).then_some(x)
}

/// The hints two to a row, the second column at `x`; returns the rows used.
fn key_rows_paired(pen: &mut Pen, row: u16, hints: &[Hint], x: u16, p: &Palette) -> u16 {
    let kw = hints.iter().map(|h| text_width(&h.key)).max().unwrap_or(0);
    for (i, h) in hints.iter().enumerate() {
        let (r, hx) = (row + (i / 2) as u16, if i % 2 == 0 { 0 } else { x });
        pen.put(hx, r, &h.key, p.head);
        pen.put(hx + kw + 2, r, h.title, p.text);
    }
    hints.len().div_ceil(2) as u16
}

/// The version the welcome shows. Tests render a fixed one so a version bump leaves the
/// snapshots alone.
fn version() -> &'static str {
    if cfg!(test) {
        "0.0.0-test"
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

/// The header is the name plus the dim version; the version is dropped whole when it does
/// not fit, never cut. Returns the header's width.
fn name_line(pen: &mut Pen, row: u16, p: &Palette) -> u16 {
    let x = pen.put(0, row, "vr-ide", p.name);
    let v = format!(" v{}", version());
    if x + text_width(&v) > pen.width {
        return x;
    }
    pen.put(x, row, &v, p.dim)
}

fn root_line(pen: &mut Pen, row: u16, root: &Path, p: &Palette) {
    let s = clip_left(&root.display().to_string(), pen.width);
    pen.put(0, row, &s, p.dim);
}

/// `branch · N files` (either part may be missing).
fn project_line(pen: &mut Pen, row: u16, app: &App, p: &Palette) {
    let files = match &app.file_index {
        Some(i) => Some(files_text(app.lang(), i.len(), i.truncated())),
        None if app.index_rx.is_some() => Some(app.t("welcome.indexing").to_string()),
        None => None,
    };
    let mut x = 0;
    if let Some(b) = &app.monitor.branch {
        x = pen.put(x, row, b, p.ok);
        if files.is_some() {
            x = pen.put(x, row, " · ", p.sep);
        }
    }
    if let Some(f) = files {
        pen.put(x, row, &f, p.dim);
    }
}

fn recent_rows(pen: &mut Pen, row: u16, app: &App, n: usize, p: &Palette) {
    for (i, path) in app.recent.iter().take(n).enumerate() {
        let shown = clip_left(&app.display_path(path), pen.width);
        let cut = shown.rfind('/').map_or(0, |i| i + 1);
        let r = row + i as u16;
        pen.put(0, r, &shown[..cut], p.dim);
        pen.put(text_width(&shown[..cut]), r, &shown[cut..], p.text);
    }
}

/// Draws the screen; returns what a click reaches (screen area, target): the recent
/// workspace rows and, without a folder, the Add workspace button.
pub fn render(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) -> Vec<(Rect, WelcomeHit)> {
    let p = Palette::new(theme);
    let mode = mode_for(area);
    if mode == Mode::Compact {
        compact(buf, area, app, &p)
    } else {
        columns(buf, area, app, &p, mode)
    }
}

/// The action list from `row` (AC-2): each button in the theme's button colours, padded to
/// the widest face so they line up, then the key that does the same when the keymap has one.
/// Returns the buttons' screen areas (rows drawn only) and the rows the list takes.
fn action_rows(
    pen: &mut Pen,
    row: u16,
    app: &App,
    p: &Palette,
    actions: &[Action],
) -> (Vec<(Rect, WelcomeHit)>, u16) {
    let face_w = actions
        .iter()
        .map(|a| text_width(&a.face))
        .max()
        .unwrap_or(0);
    // Faces line up only while every key still fits beside the widest one.
    let key_w = actions
        .iter()
        .filter_map(|a| app.display_key(a.command))
        .map(|k| text_width(&k))
        .max()
        .unwrap_or(0);
    let aligned = usize::from(face_w) + 2 + usize::from(key_w) <= usize::from(pen.width);
    let mut hits = Vec::new();
    for (i, a) in actions.iter().enumerate() {
        let y = row + i as u16;
        if pen.top + y >= pen.bottom || pen.width == 0 {
            break;
        }
        let pad = if aligned {
            usize::from(face_w - text_width(&a.face))
        } else {
            0
        };
        let end = pen.put(0, y, &format!("{}{}", a.face, " ".repeat(pad)), p.button);
        if let Some(key) = app.display_key(a.command) {
            pen.put(end + 2, y, &key, p.head);
        }
        hits.push((Rect::new(pen.left, pen.top + y, end, 1), a.hit));
    }
    (hits, actions.len() as u16)
}

/// `name  branch · N files` per root (several roots, W-2), at most `cap` of them; the rest
/// as `+N more`. Returns the rows used.
fn root_rows(pen: &mut Pen, row: u16, app: &App, cap: usize, p: &Palette) -> u16 {
    let roots = app.workspace.roots();
    let shown = if roots.len() > cap {
        cap.saturating_sub(1)
    } else {
        roots.len()
    };
    let name_w = roots
        .iter()
        .take(shown)
        .map(|r| text_width(&r.name))
        .max()
        .unwrap_or(0)
        .min(pen.width / 2);
    for (i, r) in roots.iter().take(shown).enumerate() {
        let y = row + i as u16;
        let name = clip_left(&r.name, name_w);
        pen.put(0, y, &name, p.text);
        let mut x = name_w + 2;
        let info = app
            .root_info
            .iter()
            .find(|i| r.local_path() == Some(i.path.as_path()));
        if info.is_some_and(|i| i.missing) {
            pen.put(x, y, app.t("welcome.missing"), p.warn);
            continue;
        }
        let files = match app.root_files.get(&r.name) {
            Some(n) => Some(files_text(app.lang(), *n, false)),
            None if app.index_rx.is_some() => Some(app.t("welcome.indexing").to_string()),
            None => None,
        };
        if let Some(b) = info.and_then(|i| i.branch.as_deref()) {
            x = pen.put(x, y, b, p.ok);
            if files.is_some() {
                x = pen.put(x, y, " · ", p.sep);
            }
        }
        if let Some(f) = files {
            pen.put(x, y, &f, p.dim);
        }
    }
    let mut used = shown as u16;
    if shown < roots.len() {
        pen.put(
            0,
            row + used,
            &app.tf("welcome.more", &[("n", &(roots.len() - shown))]),
            p.dim,
        );
        used += 1;
    }
    used
}

/// What a recent workspace is called on the welcome screen: its file's name, else its
/// folder names.
fn recent_workspace_label(e: &vr_config::RecentWorkspace) -> String {
    if let Some(stem) = e.file.as_deref().and_then(Path::file_stem) {
        return stem.to_string_lossy().into_owned();
    }
    e.roots
        .iter()
        .map(|r| {
            r.file_name().map_or_else(
                || r.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `n  label` for up to `n` recent workspaces other than the one open (the number is the
/// one `/ws recent` takes); returns the clickable rows.
fn workspace_rows(
    pen: &mut Pen,
    row: u16,
    app: &App,
    n: usize,
    p: &Palette,
) -> Vec<(Rect, WelcomeHit)> {
    let current = app.workspace.recent_entry();
    let mut hits = Vec::new();
    let others = app
        .recent_workspaces
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.same(&current))
        .take(n);
    for (k, (i, e)) in others.enumerate() {
        let y = row + k as u16;
        if pen.top + y >= pen.bottom {
            break;
        }
        let num = format!("{}", i + 1);
        pen.put(0, y, &num, p.head);
        let x = text_width(&num) + 2;
        let label = recent_workspace_label(e);
        let end = pen.put(x, y, &label, p.text);
        // The row adds the folders to this window (D-WS2-1a); "Open Recent" opens or switches.
        let cue = format!("  {}", app.t("welcome.recent_add"));
        let end = pen.put(end, y, &cue, p.dim);
        hits.push((
            Rect::new(pen.left, pen.top + y, end.max(x), 1),
            WelcomeHit::Recent(i),
        ));
    }
    hits
}

/// Recent workspaces other than the one open.
fn other_workspaces(app: &App) -> usize {
    let current = app.workspace.recent_entry();
    app.recent_workspaces
        .entries
        .iter()
        .filter(|e| !e.same(&current))
        .count()
}

fn compact(buf: &mut Buffer, area: Rect, app: &App, p: &Palette) -> Vec<(Rect, WelcomeHit)> {
    let pad = if area.width < 50 { 1 } else { 2 };
    let mut pen = Pen {
        buf,
        left: area.x + pad,
        width: area.width.saturating_sub(2 * pad),
        top: area.y,
        bottom: area.y + area.height,
    };
    let m = &app.monitor;
    let head = name_line(&mut pen, 0, p);
    if app.workspace.is_multi() {
        // Several roots: their count instead of one branch (the list needs a wider screen).
        pen.put(
            head + 2,
            0,
            &app.tf("welcome.folders", &[("n", &app.workspace.len())]),
            p.dim,
        );
    } else if let Some(b) = &m.branch {
        pen.put(head + 2, 0, b, p.ok);
    }
    // The blank row under the name takes the one date line (AC-18 "date lines only"): every
    // other row is spoken for by the actions, the meters and the hints.
    let date = calendar::today();
    if let Some(line) = calendar::date_line(date, calendar::almanac_day(date).as_ref(), pen.width) {
        pen.put(0, 1, &line, p.dim);
    }
    // The root is in the status bar; its row goes to the hints. The action list comes first:
    // every action without a folder (AC-2), the AI button with folders (AC-9, D77).
    let actions = if app.workspace.is_empty() {
        actions(app)
    } else {
        folder_actions(app)
    };
    let (hits, rows) = action_rows(&mut pen, 2, app, p, &actions);
    // The one AI row sits on the meters (no blank row): the hints keep their room at 40x12.
    let mut row = 2 + rows + u16::from(app.workspace.is_empty());
    if m.supported() {
        cpu_trace_row(&mut pen, row, m, p);
        let (used, total) = (m.reading.mem.used(), m.reading.mem.total);
        mem_row(
            &mut pen,
            row + 1,
            "RAM ",
            used,
            total,
            text_width(&mem_text(used, total)),
            p,
        );
        let d = m.reading.disk.as_ref();
        let free = free_text(app.lang(), d);
        disk_row(&mut pen, row + 2, d, &free, text_width(&free), p);
        row += 3;
    } else {
        pen.put(0, row, app.t("welcome.monitor_linux_only"), p.dim);
        pen.put(0, row + 1, app.t("welcome.disk_na"), p.dim);
        row += 2;
    }
    let mut hits = hits;
    let all_hints = hints(app);
    // The Disk Cleanup button (LOCAL only) goes under DSK only when every hint still keeps its
    // row; the hints give way to nothing here.
    if m.supported()
        && app.active_place().is_local()
        && usize::from(pen.rows().saturating_sub(row)) > all_hints.len()
    {
        let face = format!(" {} ", app.t("cleanup.welcome_button"));
        let end = pen.put(0, row, &face, p.button);
        hits.push((
            Rect::new(pen.left, pen.top + row, end, 1),
            WelcomeHit::DiskCleanup,
        ));
        row += 1;
    }
    let free = usize::from(pen.rows().saturating_sub(row));
    key_rows(&mut pen, row, &keep(all_hints, free), p);
    hits
}

fn columns(
    buf: &mut Buffer,
    area: Rect,
    app: &App,
    p: &Palette,
    mode: Mode,
) -> Vec<(Rect, WelcomeHit)> {
    let divider = if area.width >= 110 {
        58
    } else {
        area.width / 2
    };
    let bottom = area.y + area.height;
    for y in area.y..bottom {
        buf.set_stringn(area.x + divider, y, "│", 1, p.line);
    }
    let mut left = Pen {
        buf,
        left: area.x + 2,
        width: divider.saturating_sub(4),
        top: area.y + 1,
        bottom,
    };
    let (mut hits, left_end) = left_column(&mut left, app, p, mode);
    // The month grid and the day's page go under the left column's last block when that has the
    // rows (D91); else a week strip goes under the monitor on the right.
    let shown = calendar_shown(app);
    let page = calendar::left_bottom(&mut left, left_end, shown, app.lang(), p, &mut hits);
    let (accounts, now) = accounts::rows(app);
    let zone = crate::ai::limits::Zone::local();
    if !page {
        // The week strip is on the right: the accounts take what the left column has left.
        accounts::draw(&mut left, left_end, &accounts, app.lang(), now, zone, p);
    }
    let rx = divider + 2;
    let width = area.width.saturating_sub(rx + 2).min(64);
    let mut right = Pen {
        buf,
        left: area.x + rx,
        width,
        top: area.y + 1,
        bottom,
    };
    let end = right_column(&mut right, app, p, mode, !page, &mut hits);
    if page {
        // The calendar took the left bottom: the accounts go under the monitor, after a blank row.
        accounts::draw(&mut right, end + 1, &accounts, app.lang(), now, zone, p);
    }
    hits
}

/// Draws the left column; returns the clickable rows and the row where it ends (a blank row
/// after its last block).
fn left_column(
    pen: &mut Pen,
    app: &App,
    p: &Palette,
    mode: Mode,
) -> (Vec<(Rect, WelcomeHit)>, u16) {
    name_line(pen, 0, p);
    let full = mode == Mode::Full;
    let mut hits = Vec::new();
    let mut row = if app.workspace.is_empty() {
        // No folder (AC-1, AC-2): the action list in place of the root path and its branch
        // line.
        pen.put(0, 1, app.t("welcome.no_folder"), p.dim);
        let (buttons, rows) = action_rows(pen, 2, app, p, &actions(app));
        hits = buttons;
        2 + rows + 1
    } else if app.workspace.is_multi() {
        // Several roots (W-2): one row each instead of the root path and its branch line.
        pen.rule(2, app.t("welcome.section_project"), p.head, p.line);
        let cap = if full { 6 } else { 3 };
        3 + root_rows(pen, 3, app, cap, p) + 1
    } else {
        if let Some(root) = app.root() {
            root_line(pen, 1, root, p);
        }
        project_line(pen, 2, app, p);
        4
    };
    let keys = hints(app);
    let n = keys.len() as u16;
    pen.rule(row, app.t("welcome.section_start"), p.head, p.line);
    let mut start = row + 1;
    // With folders the AI button heads the START list (AC-9, D77); without, it is in the action
    // list above.
    if !app.workspace.is_empty() {
        let (buttons, rows) = action_rows(pen, start, app, p, &folder_actions(app));
        hits.extend(buttons);
        start += rows;
    }
    // D183: when the whole card does not fit under the START block, its hints go two to a row
    // (every key stays, the AI button keeps its row) so the card shows as far down as it can;
    // not when the card cannot show under them either (the strip goes right instead).
    let (least, whole) = calendar::page_reserve(pen.width, calendar_shown(app), p);
    let rows = pen.rows();
    let paired =
        (least > 0 && rows < start + n + 1 + whole && rows >= start + n.div_ceil(2) + 1 + least)
            .then(|| paired_keys_x(&keys, pen.width))
            .flatten();
    let key_n = match paired {
        Some(x) => key_rows_paired(pen, start, &keys, x, p),
        None => {
            key_rows(pen, start, &keys, p);
            n
        }
    };
    row = start + key_n + 1;
    let workspaces = other_workspaces(app);
    let recent = app.recent.len();
    // Where the lists end for the given caps: (recent shown, workspaces shown, end row). Rows
    // the workspaces block needs (rule, one entry, blank) stay free of the recent files.
    let place = |rcap: usize, wcap: usize| {
        let keep = if workspaces > 0 { 3 } else { 0 };
        let room = usize::from(rows.saturating_sub(row + 1 + keep));
        let r = rcap.min(room).min(recent);
        let mut end = row;
        if r > 0 {
            end += 1 + r as u16 + 1;
        }
        if workspaces == 0 || end + 1 >= rows {
            return (r, 0, end);
        }
        let room = usize::from(rows.saturating_sub(end + 1));
        let w = wcap.min(room).min(workspaces);
        // A block that is never drawn reserves no rule and no blank row.
        if w == 0 {
            return (r, 0, end);
        }
        (r, w, end + 1 + w as u16 + 1)
    };
    let cap = if full { 5 } else { 3 };
    // The month grid and the day's page need `reserve` rows under the lists: the lists shrink
    // (workspaces first, then recent files, down to two recent files and one workspace) before the calendar gives way to the week strip.
    // The hidden entries stay reachable: `/ws recent` and the open-recent command list every
    // workspace (the numbers shown are its numbers); ctrl+p and ctrl+o reach every file.
    // D177: the page has priority over the recent files. The lists stay only when the whole page
    // still fits under them; else the recent files give way, as long as the page then fits at all.
    let fits = |end: u16, need: u16| rows.saturating_sub(end) >= need;
    let (shown_r, shown_w, end) = if least == 0 {
        place(cap, cap)
    } else {
        [(cap, cap), (cap, 3), (cap, 2), (3, 2), (2, 2), (2, 1)]
            .into_iter()
            .map(|(r, w)| place(r.min(cap), w.min(cap)))
            .find(|&(_, _, end)| fits(end, whole))
            .unwrap_or_else(|| {
                // The recent files go; one other workspace stays (its row is clickable).
                [place(0, 1), place(0, 0)]
                    .into_iter()
                    .find(|&(_, _, end)| fits(end, least))
                    .unwrap_or_else(|| place(cap, cap))
            })
    };
    // No rule over an empty block.
    if shown_r > 0 {
        let hidden = recent.saturating_sub(shown_r);
        section_rule(pen, row, app, app.t("welcome.section_recent"), hidden, p);
        recent_rows(pen, row + 1, app, shown_r, p);
        row += 1 + shown_r as u16 + 1;
    }
    if workspaces == 0 || shown_w == 0 || row + 1 >= rows {
        return (hits, row);
    }
    let hidden = workspaces.saturating_sub(shown_w);
    section_rule(
        pen,
        row,
        app,
        app.t("welcome.section_workspaces"),
        hidden,
        p,
    );
    hits.extend(workspace_rows(pen, row + 1, app, shown_w, p));
    (hits, end)
}

/// A section rule; when entries are left out it says how many (`WORKSPACES · +4 more`) so the
/// rest can be found (`/ws recent`), without costing a row.
fn section_rule(pen: &mut Pen, row: u16, app: &App, label: &str, hidden: usize, p: &Palette) {
    if hidden == 0 {
        pen.rule(row, label, p.head, p.line);
    } else {
        let more = app.tf("welcome.more", &[("n", &hidden)]);
        pen.rule(row, &format!("{label} · {more}"), p.head, p.line);
    }
}

/// Draws the right column; returns the row after its last line.
fn right_column(
    pen: &mut Pen,
    app: &App,
    p: &Palette,
    mode: Mode,
    strip: bool,
    hits: &mut Vec<(Rect, WelcomeHit)>,
) -> u16 {
    pen.rule(0, app.t("welcome.section_system"), p.head, p.line);
    let m = &app.monitor;
    if !m.supported() {
        pen.put(0, 1, app.t("welcome.monitor_linux_only"), p.dim);
        pen.put(0, 2, app.t("welcome.disk_na"), p.dim);
        if strip {
            calendar::strip(pen, 3, calendar_shown(app), app.lang(), p, hits);
        }
        return 3;
    }
    let r = &m.reading;
    let mem_w = mem_widths(&r.mem);
    let mut row = 1;
    if mode == Mode::Full {
        pen.put(0, row, "CPU ", p.dim);
        let now = r
            .cpu
            .map_or("—".to_string(), |v| format!("{}%", v.round() as u32));
        pen.put(4, row, &now, r.cpu.map_or(p.dim, |v| p.level(v)));
        pen.put_right(
            row,
            &format!("{} s", HISTORY.min(usize::from(pen.width))),
            p.dim,
        );
        row += 1;
        graph(pen, row, m, p);
        row += GRAPH_ROWS + 1;
        row += core_bars(pen, row, &r.cores, p);
    } else {
        cpu_trace_row(pen, row, m, p);
        row += 1;
        core_glyphs(pen, row, &r.cores, p);
        row += 1;
    }
    mem_row(pen, row, "RAM ", r.mem.used(), r.mem.total, mem_w, p);
    mem_row(
        pen,
        row + 1,
        "SWP ",
        r.mem.swap_used(),
        r.mem.swap_total,
        mem_w,
        p,
    );
    let d = r.disk.as_ref();
    let figures = disk_text(d);
    disk_row(
        pen,
        row + 2,
        d,
        &figures,
        mem_w.max(text_width(&figures)),
        p,
    );
    // The row under the disk meter: the Disk Cleanup button on the left (LOCAL only), the free
    // space on the right when both fit.
    let free = d.map(|_| free_text(app.lang(), d));
    let mut free_room = pen.width;
    if app.active_place().is_local() && row + 3 < pen.rows() {
        let face = format!(" {} ", app.t("cleanup.welcome_button"));
        let end = pen.put(0, row + 3, &face, p.button);
        hits.push((
            Rect::new(pen.left, pen.top + row + 3, end, 1),
            WelcomeHit::DiskCleanup,
        ));
        free_room = pen.width.saturating_sub(end + 1);
    }
    if let Some(free) = free
        && text_width(&free) <= free_room
    {
        pen.put_right(row + 3, &free, disk_style(d, p));
    }
    row += 4;
    let load = match r.load {
        Some([a, b, c]) => format!("{a:.2} {b:.2} {c:.2}"),
        None => "—".to_string(),
    };
    let up = uptime_text(r.uptime);
    if mode == Mode::Full {
        row += 1;
        pen.put(0, row, "LOAD ", p.dim);
        pen.put(5, row, &load, p.text);
        pen.put_right(row, &up, p.text);
        pen.put(
            pen.width.saturating_sub(text_width(&up) + 3),
            row,
            "UP",
            p.dim,
        );
        row += 2;
    } else {
        pen.put(0, row, "LOAD", p.dim);
        pen.put_right(row, &load, p.text);
        pen.put(0, row + 1, "UP", p.dim);
        pen.put_right(row + 1, &up, p.text);
        row += 3;
    }
    pen.rule(row, "VR-IDE", p.own_head, p.line);
    row += 1;
    let own = r.own_cpu.map_or("—".to_string(), |v| format!("{v:.1}%"));
    let own_style = r.own_cpu.map_or(p.dim, |v| p.level(v));
    if mode == Mode::Full {
        pen.put(0, row, "CPU ", p.dim);
        let w = pen.width.saturating_sub(4 + 1 + 5);
        // Own load is a few percent: scaled to its recent peak (at least 5 %) so the trace shows.
        let peak = m.own_history.iter().fold(5.0_f32, f32::max);
        spark(pen, 4, row, w, &m.own_history, peak, p);
        pen.put_right(row, &format!("{own:>5}"), own_style);
    } else {
        pen.put(0, row, "CPU", p.dim);
        pen.put_right(row, &own, own_style);
    }
    pen.put(0, row + 1, "RSS", p.dim);
    let rss = rss_text(r.own_rss);
    if mode == Mode::Full {
        let share = mem_pct(r.own_rss, r.mem.total).map_or(String::new(), |v| {
            app.tf("welcome.of_ram", &[("pct", &format!("{v:.1}"))])
        });
        let sw = text_width(&share);
        pen.put_right(row + 1, &share, p.dim);
        let gap = if sw > 0 { sw + 2 } else { 0 };
        pen.put(
            pen.width.saturating_sub(gap + text_width(&rss)),
            row + 1,
            &rss,
            p.text,
        );
    } else {
        pen.put_right(row + 1, &rss, p.text);
    }
    if strip {
        calendar::strip(pen, row + 2, calendar_shown(app), app.lang(), p, hits);
    }
    row + 2
}

/// CPU history as stacked blocks, one column per sample, newest at the right.
fn graph(pen: &mut Pen, row: u16, m: &Monitor, p: &Palette) {
    let units_total = f32::from(GRAPH_ROWS) * 8.0;
    let n = m.cpu_history.len().min(usize::from(pen.width));
    let skip = m.cpu_history.len() - n;
    let start = pen.width - n as u16;
    for (i, v) in m.cpu_history.iter().skip(skip).enumerate() {
        let mut units = (v.clamp(0.0, 100.0) / 100.0 * units_total).round() as i32;
        if v > 0.0 {
            units = units.max(1);
        }
        for r in 0..GRAPH_ROWS {
            let cell = (units - i32::from(r) * 8).clamp(0, 8);
            if cell == 0 {
                break;
            }
            let y = row + GRAPH_ROWS - 1 - r;
            pen.put(
                start + i as u16,
                y,
                BLOCKS[cell as usize - 1].encode_utf8(&mut [0; 4]),
                p.trace(v),
            );
        }
    }
}

/// Two columns of `Cn bar  pct`; returns the rows used (a blank row follows).
fn core_bars(pen: &mut Pen, row: u16, cores: &[f32], p: &Palette) -> u16 {
    if cores.is_empty() {
        pen.put(0, row, "CORE —", p.dim);
        return 2;
    }
    let cell = pen.width.saturating_sub(2) / 2;
    // "C0 " or, from ten cores on, "C10 ".
    let label_w = 1 + (cores.len() - 1).to_string().len() as u16 + 1;
    let bar_w = cell.saturating_sub(label_w + 1 + 4);
    let rows = (cores.len() as u16).div_ceil(2).min(6);
    for (i, &v) in cores.iter().take(usize::from(rows) * 2).enumerate() {
        let (r, c) = (row + i as u16 / 2, i as u16 % 2);
        let x = c * (cell + 2);
        pen.put(x, r, &format!("C{i}"), p.dim);
        bar(pen, x + label_w, r, bar_w, Some(v), p);
        pct_value(pen, x + label_w + bar_w + 1, r, Some(v), p);
    }
    let drawn = usize::from(rows) * 2;
    if cores.len() > drawn {
        pen.put(0, row + rows, &format!("+{}", cores.len() - drawn), p.dim);
    }
    rows + 1
}

/// `CORE 0▄ 1▂ …`: one glyph per core, cut at the last whole entry that fits.
fn core_glyphs(pen: &mut Pen, row: u16, cores: &[f32], p: &Palette) {
    let mut x = pen.put(0, row, "CORE", p.dim);
    if cores.is_empty() {
        pen.put(x + 1, row, "—", p.dim);
        return;
    }
    // Room for a trailing " +NN" is kept back whenever some cores will not fit.
    let marker = 4;
    let mut shown = 0;
    for (i, &v) in cores.iter().enumerate() {
        let idx = i.to_string();
        let need = 1 + text_width(&idx) + 1;
        let reserve = if i + 1 < cores.len() { marker } else { 0 };
        if x + need + reserve > pen.width {
            break;
        }
        x = pen.put(x + 1, row, &idx, p.dim);
        x = pen.put(x, row, block_for(v).encode_utf8(&mut [0; 4]), p.trace(v));
        shown += 1;
    }
    if shown < cores.len() {
        pen.put(x + 1, row, &format!("+{}", cores.len() - shown), p.dim);
    }
}
