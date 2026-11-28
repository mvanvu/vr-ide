//! The welcome screen (no file open): project facts, the keys to start with and a live
//! resource monitor. Wide terminals get a two-column dashboard, narrow ones a short single
//! column; what does not fit is dropped, never wrapped.
//!
//! Drawing only reads what the app already holds (`App::monitor`, the file index, the recent
//! list); nothing here touches the file system or `/proc`.

use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use vr_syntax::Capture;

use vr_almanac::{Almanac, Day, LunarDate, Weekday};

use crate::ai::limits::Zone;
use crate::ai::usage::civil_from_days;
use crate::app::App;
use crate::i18n::{self, Lang};
use crate::monitor::{HISTORY, MemInfo, Monitor, Ring};
use crate::theme::Theme;

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Rows of the CPU history graph in the full layout.
const GRAPH_ROWS: u16 = 6;
const WARN_AT: f32 = 60.0;
const CRIT_AT: f32 = 85.0;

/// The command the welcome screen's Add workspace button runs (AC-2, D2).
pub const ADD_WORKSPACE_COMMAND: &str = "workspace.add_workspace";

/// The command the welcome screen's AI button runs (AC-9, D6): the AI picker, as `ctrl+f12`.
pub const AI_SESSION_COMMAND: &str = "ai.new";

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
    crit: Style,
    button: Style,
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
        Palette {
            name: fg_only(t.tab_active).add_modifier(bold),
            text: fg_only(t.text),
            dim: fg_only(t.dim),
            head: fg_only(t.info).add_modifier(bold),
            own_head: fg_only(t.syntax(Capture::VariableBuiltin)).add_modifier(bold),
            sep: fg_only(t.gutter),
            line: Style {
                fg: t.selection.bg,
                ..Style::default()
            },
            ok: fg_only(t.ok),
            warn: fg_only(t.warning),
            crit: fg_only(t.error),
            button: t.button_selected.add_modifier(bold),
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

fn name_line(pen: &mut Pen, row: u16, p: &Palette) {
    let x = pen.put(0, row, "vr-ide", p.name);
    pen.put(x, row, concat!(" v", env!("CARGO_PKG_VERSION")), p.dim);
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
    let mut hits = Vec::new();
    for (i, a) in actions.iter().enumerate() {
        let y = row + i as u16;
        if pen.top + y >= pen.bottom || pen.width == 0 {
            break;
        }
        let pad = usize::from(face_w - text_width(&a.face));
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
        let info = app.root_info.iter().find(|i| i.path == r.path);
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
    name_line(&mut pen, 0, p);
    if app.workspace.is_multi() {
        // Several roots: their count instead of one branch (the list needs a wider screen).
        pen.put(
            text_width(concat!("vr-ide v", env!("CARGO_PKG_VERSION"))) + 2,
            0,
            &app.tf("welcome.folders", &[("n", &app.workspace.len())]),
            p.dim,
        );
    } else if let Some(b) = &m.branch {
        pen.put(
            text_width(concat!("vr-ide v", env!("CARGO_PKG_VERSION"))) + 2,
            0,
            b,
            p.ok,
        );
    }
    // The blank row under the name takes the one date line (AC-18 "date lines only"): every
    // other row is spoken for by the actions, the meters and the hints.
    let date = today();
    if let Some(line) = date_line(date, almanac_day(date).as_ref(), pen.width) {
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
    let free = usize::from(pen.rows().saturating_sub(row));
    key_rows(&mut pen, row, &keep(hints(app), free), p);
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
    let hits = left_column(&mut left, app, p, mode);
    let rx = divider + 2;
    let width = area.width.saturating_sub(rx + 2).min(64);
    let mut right = Pen {
        buf,
        left: area.x + rx,
        width,
        top: area.y + 1,
        bottom,
    };
    right_column(&mut right, app, p, mode);
    hits
}

fn left_column(pen: &mut Pen, app: &App, p: &Palette, mode: Mode) -> Vec<(Rect, WelcomeHit)> {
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
    key_rows(pen, start, &keys, p);
    row = start + n + 1;
    let workspaces = other_workspaces(app);
    let cap = if full { 5 } else { 3 };
    // Rows the workspaces block below needs (rule, one entry, blank) stay free.
    let keep = if workspaces > 0 { 3 } else { 0 };
    let room = usize::from(pen.rows().saturating_sub(row + 1 + keep));
    let shown = cap.min(room).min(app.recent.len());
    // No rule over an empty block.
    if shown > 0 {
        pen.rule(row, app.t("welcome.section_recent"), p.head, p.line);
        recent_rows(pen, row + 1, app, shown, p);
        row += 1 + shown as u16 + 1;
    }
    if workspaces == 0 || row + 1 >= pen.rows() {
        return hits;
    }
    pen.rule(row, app.t("welcome.section_workspaces"), p.head, p.line);
    let cap = if full { 5 } else { 3 };
    let room = usize::from(pen.rows().saturating_sub(row + 1));
    hits.extend(workspace_rows(pen, row + 1, app, cap.min(room), p));
    hits
}

fn right_column(pen: &mut Pen, app: &App, p: &Palette, mode: Mode) {
    pen.rule(0, app.t("welcome.section_system"), p.head, p.line);
    let m = &app.monitor;
    if !m.supported() {
        pen.put(0, 1, app.t("welcome.monitor_linux_only"), p.dim);
        pen.put(0, 2, app.t("welcome.disk_na"), p.dim);
        calendar_block(pen, 3, p);
        return;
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
    if d.is_some() {
        pen.put_right(row + 3, &free_text(app.lang(), d), disk_style(d, p));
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
    calendar_block(pen, row + 2, p);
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

// ---- calendar (AC-18, D53, D54) ---------------------------------------------------------------

/// A solar date: year, month, day.
pub type Date = (i32, u32, u32);

/// The local calendar date at the instant `utc` (seconds since the epoch) in `zone`.
pub fn local_date(utc: i64, zone: &Zone) -> Date {
    let (y, m, d) = civil_from_days(utc.saturating_add(zone.offset(utc)).div_euclid(86_400));
    // A year past i32 is out of the almanac's range either way (D62).
    (i32::try_from(y).unwrap_or(i32::MAX), m as u32, d as u32)
}

/// The date every unit test sees unless it sets another one, so each screen with the welcome
/// behind it renders the same whatever the clock says.
#[cfg(test)]
pub const TEST_TODAY: Date = (2025, 1, 1);

#[cfg(test)]
thread_local! {
    static TODAY: std::cell::Cell<Date> = const { std::cell::Cell::new(TEST_TODAY) };
}

/// Sets the date the welcome screen shows on this test thread.
#[cfg(test)]
pub fn set_today(date: Date) {
    TODAY.with(|t| t.set(date));
}

#[cfg(test)]
fn today() -> Date {
    TODAY.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn today() -> Date {
    local_date(crate::ai::usage::now_secs(), Zone::local())
}

/// The almanac day of `date`, `None` outside its range (D62: the clock is input, so never
/// `for_date`). The last day is kept: the screen redraws every second while it shows.
fn almanac_day(date: Date) -> Option<Day> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(Date, Option<Day>)>> =
            const { std::cell::RefCell::new(None) };
    }
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((d, day)) = last.as_ref()
            && *d == date
        {
            return day.clone();
        }
        let day = Almanac::try_for_date(date.0, date.1, date.2);
        *last = Some((date, day.clone()));
        day
    })
}

fn solar_text((y, m, d): Date) -> String {
    format!("{d:02}/{m:02}/{y}")
}

fn lunar_text(l: &LunarDate) -> String {
    let leap = if l.leap { " (nhuận)" } else { "" };
    format!("{}/{}/{}{leap}", l.day, l.month, l.year)
}

/// "T2".."T7", "CN": the weekday as Vietnamese calendars abbreviate it.
fn weekday_short(w: Weekday) -> &'static str {
    match w {
        Weekday::Sunday => "CN",
        Weekday::Monday => "T2",
        Weekday::Tuesday => "T3",
        Weekday::Wednesday => "T4",
        Weekday::Thursday => "T5",
        Weekday::Friday => "T6",
        Weekday::Saturday => "T7",
    }
}

/// The one date line of the compact welcome (AC-18 "date lines only" at 40x12): the longest
/// of its forms that fits `w`, so it shortens instead of clipping.
fn date_line(date: Date, day: Option<&Day>, w: u16) -> Option<String> {
    let solar = solar_text(date);
    let forms = match day {
        Some(day) => {
            let lunar = lunar_text(&day.lunar);
            let short = format!("{}/{}", day.lunar.day, day.lunar.month);
            vec![
                format!("{} {solar}  ÂL {lunar}", day.weekday.name()),
                format!("{} {solar}  ÂL {lunar}", weekday_short(day.weekday)),
                format!("{solar}  ÂL {short}"),
                solar,
            ]
        }
        None => vec![solar],
    };
    forms.into_iter().find(|f| text_width(f) <= w)
}

/// One row of the calendar block: styled pieces from the left, one piece at the right edge.
#[derive(Default)]
struct CalLine {
    left: Vec<(String, Style)>,
    right: Option<(String, Style)>,
}

impl CalLine {
    fn of(parts: &[(&str, Style)]) -> CalLine {
        CalLine {
            left: parts.iter().map(|(s, st)| (s.to_string(), *st)).collect(),
            right: None,
        }
    }

    fn left_width(&self) -> u16 {
        self.left.iter().map(|(s, _)| text_width(s)).sum()
    }

    fn width(&self) -> u16 {
        let r = self.right.as_ref().map_or(0, |(s, _)| 2 + text_width(s));
        self.left_width() + r
    }
}

/// `left` with `right` at the right edge when both fit `w` on one row, else on two rows.
fn pair(left: CalLine, right: (String, Style), w: u16) -> Vec<CalLine> {
    let one = CalLine {
        left: left.left.clone(),
        right: Some(right.clone()),
    };
    if one.width() <= w {
        vec![one]
    } else {
        vec![
            left,
            CalLine {
                left: vec![right],
                right: None,
            },
        ]
    }
}

/// `label  a, b, c` wrapped at `w`, later rows under the first item.
fn wrap_list(label: &str, items: &[String], sep: &str, w: u16, p: &Palette) -> Vec<CalLine> {
    let indent = text_width(label) + 2;
    let mut lines = vec![CalLine::of(&[(label, p.dim), ("  ", p.dim)])];
    let mut x = indent;
    for (i, item) in items.iter().enumerate() {
        let last = i + 1 == items.len();
        let piece = if last {
            item.clone()
        } else {
            format!("{item}{}", sep.trim_end())
        };
        let pw = text_width(&piece);
        if x > indent && x + 1 + pw > w {
            lines.push(CalLine::of(&[(&" ".repeat(usize::from(indent)), p.dim)]));
            x = indent;
        } else if x > indent {
            lines.last_mut().unwrap().left.push((" ".into(), p.text));
            x += 1;
        }
        lines.last_mut().unwrap().left.push((piece, p.text));
        x += pw;
    }
    lines
}

/// `label  a, b, …` on one row: the whole items that fit `w`, a `…` when some are left out.
fn cut_list(label: &str, items: &[String], w: u16, p: &Palette) -> Vec<CalLine> {
    let mut line = CalLine::of(&[(label, p.dim), ("  ", p.dim)]);
    let mut shown = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let rest = i + 1 < items.len();
        let mut text = shown.clone();
        text.push(item.as_str());
        let joined = text.join(", ");
        let tail = if rest { ", …" } else { "" };
        if line.left_width() + text_width(&joined) + text_width(tail) > w {
            break;
        }
        shown.push(item.as_str());
    }
    if shown.is_empty() {
        return Vec::new();
    }
    let mut text = shown.join(", ");
    if shown.len() < items.len() {
        text.push_str(", …");
    }
    line.left.push((text, p.text));
    vec![line]
}

/// Words of `s` wrapped at `w` (a word wider than `w` leaves the text unshown).
fn wrap_words(s: &str, w: u16) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        let ww = text_width(word);
        if ww > w {
            return None;
        }
        match lines.last_mut() {
            Some(l) if text_width(l) + 1 + ww <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    Some(lines)
}

/// One part of the block, with its layouts from fewest rows to most.
struct CalItem {
    /// Lower is kept first when rows run out.
    priority: u8,
    forms: Vec<Vec<CalLine>>,
}

impl CalItem {
    /// Keeps only the forms whose every row fits `w`.
    fn new(priority: u8, forms: Vec<Vec<CalLine>>, w: u16) -> CalItem {
        let mut forms: Vec<Vec<CalLine>> = forms
            .into_iter()
            .filter(|f| !f.is_empty() && f.iter().all(|l| l.width() <= w))
            .collect();
        forms.sort_by_key(Vec::len);
        CalItem { priority, forms }
    }
}

/// The form each item gets in `rows` rows: first every item its smallest form by priority
/// (one that does not fit is left out), then the spare rows go to larger forms by priority.
fn fit(items: &[CalItem], rows: usize) -> Vec<Option<usize>> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| items[i].priority);
    let mut chosen = vec![None; items.len()];
    let mut free = rows;
    for &i in &order {
        if let Some(first) = items[i].forms.first()
            && first.len() <= free
        {
            chosen[i] = Some(0);
            free -= first.len();
        }
    }
    for &i in &order {
        let Some(f) = chosen[i] else { continue };
        let base = items[i].forms[f].len();
        if let Some(g) = (f + 1..items[i].forms.len())
            .rev()
            .find(|&g| items[i].forms[g].len() - base <= free)
        {
            free -= items[i].forms[g].len() - base;
            chosen[i] = Some(g);
        }
    }
    chosen
}

/// The parts of the block for `day` at width `w`, in display order.
fn calendar_items(date: Date, day: &Day, w: u16, p: &Palette) -> Vec<CalItem> {
    let solar = solar_text(date);
    let lunar = lunar_text(&day.lunar);
    let date_lines = {
        let left = || {
            CalLine::of(&[
                (day.weekday.name(), p.text),
                (" ", p.text),
                (&solar, p.name),
            ])
        };
        let long = (format!("Âm lịch {lunar}"), p.head);
        let short = (format!("ÂL {lunar}"), p.head);
        // One row with the long label, else one row with the short one, else two rows.
        let long_rows = pair(left(), long, w);
        let short_rows = pair(left(), short, w);
        if long_rows.len() == 1 || short_rows.len() > 1 {
            long_rows
        } else {
            short_rows
        }
    };
    let (dc, mc, yc) = (
        day.day_can_chi.to_string(),
        day.month_can_chi.to_string(),
        day.year_can_chi.to_string(),
    );
    let day_month = || {
        CalLine::of(&[
            ("Ngày ", p.dim),
            (&dc, p.text),
            (" · ", p.sep),
            ("Tháng ", p.dim),
            (&mc, p.text),
        ])
    };
    let year = || CalLine::of(&[("Năm ", p.dim), (&yc, p.text)]);
    let mut all_three = day_month();
    all_three.left.extend(CalLine::of(&[(" · ", p.sep)]).left);
    all_three.left.extend(year().left);
    let can_chi = if all_three.width() <= w {
        vec![vec![all_three]]
    } else {
        vec![vec![day_month()], vec![day_month(), year()]]
    };
    let spirit_style = if day.is_hoang_dao() { p.ok } else { p.warn };
    let spirit = pair(
        CalLine::of(&[("Tiết ", p.dim), (day.solar_term.name(), p.text)]),
        (day.spirit.label(), spirit_style),
        w,
    );
    let good: Vec<&vr_almanac::Hour> = day.auspicious_hours().collect();
    let names: Vec<String> = good
        .iter()
        .map(|h| h.can_chi.branch.name().to_string())
        .collect();
    let spans: Vec<String> = good
        .iter()
        .map(|h| format!("{} {}–{}", h.can_chi.branch.name(), h.start, h.end))
        .collect();
    let hours = vec![
        wrap_list("Giờ tốt", &names, " ", w, p),
        wrap_list("Giờ tốt", &spans, ", ", w, p),
    ];
    let clash = (format!("Xung tuổi {}", day.clashing_branch.name()), p.text);
    let mansion_style = if day.mansion.is_auspicious() {
        p.ok
    } else {
        p.warn
    };
    let verdict = if day.mansion.is_auspicious() {
        " (tốt)"
    } else {
        " (xấu)"
    };
    let officer = |star: &str| {
        CalLine::of(&[
            ("Trực ", p.dim),
            (day.officer.name(), p.text),
            (" · ", p.sep),
            ("Sao ", p.dim),
            (star, mansion_style),
        ])
    };
    let full_star = format!("{}{verdict}", day.mansion.full_name());
    let short_star = format!("{}{verdict}", day.mansion.name());
    let officer_forms = vec![
        pair(officer(&short_star), clash.clone(), w),
        pair(officer(&full_star), clash, w),
    ];
    let saying = wrap_words(&format!("“{}”", day.saying), w)
        .map(|rows| {
            rows.iter()
                .map(|r| CalLine::of(&[(r, p.dim.add_modifier(Modifier::ITALIC))]))
                .collect()
        })
        .unwrap_or_default();
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (good_for, avoid) = (list(day.good_for()), list(day.avoid()));
    let travel = {
        let joy = (day.joy_god.name(), day.wealth_god.name());
        let one = CalLine::of(&[
            ("Xuất hành  ", p.dim),
            ("Hỷ thần ", p.dim),
            (joy.0, p.text),
            (" · ", p.sep),
            ("Tài thần ", p.dim),
            (joy.1, p.text),
        ]);
        if one.width() <= w {
            vec![one]
        } else {
            pair(
                CalLine::of(&[("Hỷ thần ", p.dim), (joy.0, p.text)]),
                (format!("Tài thần {}", joy.1), p.text),
                w,
            )
        }
    };
    vec![
        CalItem::new(0, vec![date_lines], w),
        CalItem::new(1, can_chi, w),
        CalItem::new(2, vec![spirit], w),
        CalItem::new(3, hours, w),
        CalItem::new(4, officer_forms, w),
        CalItem::new(5, vec![saying], w),
        CalItem::new(
            6,
            vec![
                cut_list("Nên", &good_for, w, p),
                wrap_list("Nên", &good_for, ", ", w, p),
            ],
            w,
        ),
        CalItem::new(
            7,
            vec![
                cut_list("Kiêng", &avoid, w, p),
                wrap_list("Kiêng", &avoid, ", ", w, p),
            ],
            w,
        ),
        CalItem::new(8, vec![travel], w),
    ]
}

fn cal_line(pen: &mut Pen, row: u16, line: &CalLine) {
    let mut x = 0;
    for (s, st) in &line.left {
        x = pen.put(x, row, s, *st);
    }
    if let Some((s, st)) = &line.right {
        pen.put_right(row, s, *st);
    }
}

/// The calendar block from `row` down to the bottom of the column: a blank row, the `LỊCH`
/// rule, then as many parts as fit by priority. Nothing is drawn when not even the date fits.
fn calendar_block(pen: &mut Pen, row: u16, p: &Palette) {
    let rule = row + 1;
    let rows = usize::from(pen.rows().saturating_sub(rule + 1));
    let date = today();
    let lines: Vec<CalLine> = match almanac_day(date) {
        Some(day) => {
            let items = calendar_items(date, &day, pen.width, p);
            let chosen = fit(&items, rows);
            if chosen.first().copied().flatten().is_none() {
                return;
            }
            items
                .into_iter()
                .zip(chosen)
                .filter_map(|(item, f)| f.map(|f| item.forms.into_iter().nth(f).unwrap()))
                .flatten()
                .collect()
        }
        None => {
            let line = CalLine::of(&[(&solar_text(date), p.text), ("  không có lịch âm", p.dim)]);
            if rows == 0 || line.width() > pen.width {
                return;
            }
            vec![line]
        }
    };
    pen.rule(rule, "LỊCH", p.head, p.line);
    for (i, line) in lines.iter().enumerate() {
        cal_line(pen, rule + 1 + i as u16, line);
    }
}
