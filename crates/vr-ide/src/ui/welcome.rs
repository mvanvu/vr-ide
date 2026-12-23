//! The welcome screen (no tab open): one centred single-column pane with the project line, the
//! keys to start with, the recent files and a compact resource monitor. What does not fit is
//! dropped from the bottom, never wrapped.
//!
//! Drawing only reads what the app already holds (`App::monitor`, the file index, the recent
//! list); nothing here touches the file system or `/proc`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::app::App;
use crate::i18n::{self, Lang};
use crate::monitor::{DiskLevel, DiskUsage, Monitor};
use crate::theme::Theme;

/// Widest the pane gets; wider screens centre it.
const MAX_WIDTH: u16 = 72;
/// Two key columns need at least this pane width.
const TWO_COLUMNS_FROM: u16 = 56;
/// Recent files listed at most.
const RECENT_MAX: usize = 5;
/// Recent workspaces listed at most.
const WS_MAX: usize = 5;
/// Saved SSH hosts listed at most.
const SSH_MAX: usize = 5;
/// Gap between two buttons of one row.
const BUTTON_GAP: u16 = 2;
/// Monitor label column: the longest label plus two spaces.
const LABEL_W: u16 = 6;
/// Cells of a monitor meter.
const METER_W: u16 = 12;
const WARN_AT: f32 = 70.0;
const CRIT_AT: f32 = 90.0;

/// One button of the welcome screen's action list: its face and what a click on it reaches (the
/// add action, the folder picker).
pub struct Action {
    pub face: String,
    pub hit: WelcomeHit,
}

/// The Add workspace button's face in the language in use.
pub fn add_workspace_face(app: &App) -> String {
    format!(" {} ", app.t("welcome.add_workspace"))
}

/// The Connect SSH button's face in the language in use.
pub fn connect_ssh_face(app: &App) -> String {
    format!(" {} ", app.t("welcome.connect_ssh"))
}

/// The action list shown without a folder, in this order: the buttons share a row while they
/// fit.
fn actions(app: &App) -> Vec<Action> {
    let mut list = vec![Action {
        face: add_workspace_face(app),
        hit: WelcomeHit::AddWorkspace,
    }];
    if app.explorer.ssh.is_some() {
        list.push(Action {
            face: connect_ssh_face(app),
            hit: WelcomeHit::ConnectSsh,
        });
    }
    list
}

/// What a click on the welcome screen reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WelcomeHit {
    /// A recent workspace line: the entry itself, not its place in a list that may change.
    Workspace(vr_config::RecentWorkspace),
    /// A recent file row (index into `App::recent`).
    Recent(usize),
    /// A saved SSH host line (its connection id).
    Ssh(crate::ssh_conn::model::ConnId),
    /// The Add workspace button.
    AddWorkspace,
    /// The Connect SSH button.
    ConnectSsh,
}

/// Panels the screen may hold for the welcome to be one of them.
const MAX_PANELS: usize = 2;

/// The one rule every caller uses: no tab, no left column, and at most [`MAX_PANELS`] panels.
pub fn visible(app: &App) -> bool {
    if !app.docs.is_empty() || !app.terminal.editor.is_empty() {
        return false;
    }
    // A screen too narrow for the column does not show it, whatever was asked.
    let column = (app.changes.shown || app.explorer.visible)
        && app
            .frame_area
            .is_none_or(|a| crate::ui::layout::explorer_width(a.width) > 0);
    let panels = 1
        + usize::from(app.terminal.visible)
        + usize::from(crate::ui::find_bar::field_rows(app) > 0);
    !column && panels <= MAX_PANELS
}

struct Palette {
    name: Style,
    text: Style,
    dim: Style,
    head: Style,
    ok: Style,
    accent: Style,
    warn: Style,
    crit: Style,
    track: Style,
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
            ok: fg_only(t.ok),
            accent: fg_only(t.focus),
            warn: fg_only(t.warning),
            crit: fg_only(t.error),
            track: fg_only(t.meter_track),
            button: t.button_selected.add_modifier(bold),
        }
    }

    /// Colour of a number: the text colour below 70 %, warning to 89 %, error from 90 %.
    fn number(&self, pct: f32) -> Style {
        self.level(pct, self.text)
    }

    /// Colour of a meter fill: dim below 70 %, warning to 89 %, error from 90 %.
    fn fill(&self, pct: f32) -> Style {
        self.level(pct, self.dim)
    }

    fn level(&self, pct: f32, normal: Style) -> Style {
        if pct >= CRIT_AT {
            self.crit
        } else if pct >= WARN_AT {
            self.warn
        } else {
            normal
        }
    }
}

/// Draws inside the pane; everything is clipped to its right edge and the bottom.
struct Pen<'a> {
    buf: &'a mut Buffer,
    left: u16,
    width: u16,
    top: u16,
    bottom: u16,
}

impl Pen<'_> {
    /// Writes `s` at column `x` (relative to the pane) of row `row`, ending in `…` when it
    /// does not fit; returns the next x.
    fn put(&mut self, x: u16, row: u16, s: &str, style: Style) -> u16 {
        let y = self.top + row;
        if y >= self.bottom || x >= self.width {
            return x;
        }
        let room = usize::from(self.width - x);
        let s = crate::ui::tabs::truncate(s, room);
        let (nx, _) = self.buf.set_stringn(self.left + x, y, &s, room, style);
        nx - self.left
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

fn gib(kib: u64) -> f64 {
    kib as f64 / (1024.0 * 1024.0)
}

fn mem_pct(used: Option<u64>, total: Option<u64>) -> Option<f32> {
    let t = total.filter(|&t| t > 0)?;
    Some(used? as f32 * 100.0 / t as f32)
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

/// Bytes as GiB, or TiB from one TiB up.
fn size_text(bytes: u64, tib: bool) -> String {
    if tib {
        format!("{:.1}", bytes as f64 / (1u64 << 40) as f64)
    } else {
        format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
    }
}

/// `12.3 GiB free`.
fn free_text(lang: Lang, d: Option<&DiskUsage>) -> String {
    match d {
        Some(d) => {
            let tib = d.total >= 1 << 40;
            let unit = if tib { "TiB" } else { "GiB" };
            let size = format!("{} {unit}", size_text(d.free, tib));
            i18n::tf(lang, "welcome.free", &[("size", &size)])
        }
        None => "—".to_string(),
    }
}

struct Hint {
    key: String,
    title: &'static str,
    /// Lower is kept first when rows run out.
    priority: u8,
}

/// The keys that start things, from the keymap; a command without a key is left out.
fn hints(app: &App) -> Vec<Hint> {
    let all: [(&str, &'static str, u8); 6] = [
        ("file.goto", app.t("welcome.hint_goto"), 0),
        ("app.palette", app.t("welcome.hint_palette"), 1),
        ("explorer.toggle_focus", app.t("welcome.hint_explorer"), 2),
        ("file.open", app.t("welcome.hint_open"), 4),
        ("terminal.toggle", app.t("welcome.hint_terminal"), 5),
        ("app.quit", app.t("welcome.hint_quit"), 3),
    ];
    all.iter()
        .filter_map(|&(cmd, title, priority)| {
            let key = app.display_key(cmd)?;
            // Without the kitty protocol a key the terminal cannot send is not recommended.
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

/// The version the welcome shows. Tests render a fixed one so a version bump leaves the
/// snapshots alone.
fn version() -> &'static str {
    if cfg!(test) {
        "0.0.0-test"
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

/// The name plus the dim version; the version is dropped whole when it does not fit.
fn name_line(pen: &mut Pen, row: u16, p: &Palette) {
    let x = pen.put(0, row, "vr-ide", p.name);
    let v = format!(" v{}", version());
    if x + text_width(&v) <= pen.width {
        pen.put(x, row, &v, p.dim);
    }
}

/// The root (or the folder count) on the left, `branch · N files` right-aligned.
fn project_line(pen: &mut Pen, row: u16, app: &App, p: &Palette) {
    let files = match &app.file_index {
        Some(i) => Some(files_text(app.lang(), i.len(), i.truncated())),
        None if app.index_rx.is_some() => Some(app.t("welcome.indexing").to_string()),
        None => None,
    };
    let branch = app.monitor.branch.as_deref();
    let sep = if branch.is_some() && files.is_some() {
        " · "
    } else {
        ""
    };
    let info_w =
        branch.map_or(0, text_width) + text_width(sep) + files.as_deref().map_or(0, text_width);
    // The info is dropped whole when it would crowd the root.
    let info_w = if info_w * 2 > pen.width { 0 } else { info_w };
    let left_w = if info_w > 0 {
        pen.width - info_w - 2
    } else {
        pen.width
    };
    let left = if app.workspace.is_multi() {
        app.tf("welcome.folders", &[("n", &app.workspace.len())])
    } else {
        app.root()
            .map(|r| r.display().to_string())
            .unwrap_or_default()
    };
    pen.put(0, row, &clip_left(&left, left_w), p.dim);
    if info_w == 0 {
        return;
    }
    let mut x = pen.width - info_w;
    if let Some(b) = branch {
        x = pen.put(x, row, b, p.ok);
    }
    x = pen.put(x, row, sep, p.dim);
    if let Some(f) = &files {
        pen.put(x, row, f, p.dim);
    }
}

/// The action list from `row`: each button in the theme's button colours, padded to the
/// widest face. Returns the buttons' screen areas (rows drawn only) and the rows the list
/// takes.
fn action_rows(
    pen: &mut Pen,
    row: u16,
    p: &Palette,
    actions: &[Action],
) -> (Vec<(Rect, WelcomeHit)>, u16) {
    let mut hits = Vec::new();
    let (mut x, mut y) = (0u16, 0u16);
    for a in actions {
        let w = text_width(&a.face);
        if x > 0 && x + w > pen.width {
            x = 0;
            y += 1;
        }
        if pen.top + row + y >= pen.bottom || pen.width == 0 {
            break;
        }
        let end = pen.put(x, row + y, &a.face, p.button);
        hits.push((
            Rect::new(pen.left + x, pen.top + row + y, end - x, 1),
            a.hit.clone(),
        ));
        x = end + BUTTON_GAP;
    }
    (hits, if actions.is_empty() { 0 } else { y + 1 })
}

/// The START block's rows for `n` hints.
fn hint_rows(width: u16, n: usize) -> u16 {
    if width >= TWO_COLUMNS_FROM {
        n.div_ceil(2) as u16
    } else {
        n as u16
    }
}

/// Key/label pairs, column-major, in two columns when the pane is wide enough.
fn key_rows(pen: &mut Pen, row: u16, hints: &[Hint], p: &Palette) {
    let kw = hints.iter().map(|h| text_width(&h.key)).max().unwrap_or(0);
    let rows = usize::from(hint_rows(pen.width, hints.len()));
    for (i, h) in hints.iter().enumerate() {
        let (col, r) = (
            i.checked_div(rows).unwrap_or(0),
            i.checked_rem(rows).unwrap_or(0),
        );
        let x = if col == 0 { 0 } else { pen.width / 2 };
        let y = row + r as u16;
        let end = pen.put(x, y, &h.key, p.head);
        pen.put(end + (kw - text_width(&h.key)) + 2, y, h.title, p.text);
    }
}

/// One recent file per row, its folder dim and its name in the text colour; returns the
/// clickable rows.
fn recent_rows(
    pen: &mut Pen,
    row: u16,
    app: &App,
    n: usize,
    p: &Palette,
) -> Vec<(Rect, WelcomeHit)> {
    let mut hits = Vec::new();
    for (i, path) in app.recent.iter().take(n).enumerate() {
        let shown = clip_left(&app.display_path(path), pen.width);
        let cut = shown.rfind('/').map_or(0, |i| i + 1);
        let r = row + i as u16;
        pen.put(0, r, &shown[..cut], p.dim);
        let end = pen.put(text_width(&shown[..cut]), r, &shown[cut..], p.text);
        if pen.top + r < pen.bottom {
            hits.push((
                Rect::new(pen.left, pen.top + r, end, 1),
                WelcomeHit::Recent(i),
            ));
        }
    }
    hits
}

/// First item of a window of `n` rows that keeps the selected item (`sel`, an index into the
/// whole list) in view; the top of the list while nothing in it is selected.
fn window_start(sel: Option<usize>, n: usize) -> usize {
    sel.map_or(0, |i| (i + 1).saturating_sub(n))
}

/// What one list line shows.
struct Line<'a> {
    /// `●` in front: the open workspace or the connected host.
    open: bool,
    name: &'a str,
    name_style: Style,
    mark: Option<&'a str>,
    detail: &'a str,
    selected: bool,
}

/// One list line: `●` (accent) or two blanks, the name cut with `…`, an optional dim mark, the
/// detail dim and cut from the left; button colours when selected. Returns where the text ends.
fn list_line(pen: &mut Pen, r: u16, l: &Line, p: &Palette) -> u16 {
    if l.open {
        pen.put(0, r, "●", p.accent);
    }
    let mark_room = l.mark.map_or(0, |m| text_width(m) + 1);
    let name = crate::ui::tabs::truncate(
        &crate::ui::safe_text::sanitize(l.name),
        usize::from(pen.width.saturating_sub(2 + mark_room)),
    );
    let mut x = pen.put(2, r, &name, l.name_style);
    if let Some(m) = l.mark {
        x = pen.put(x + 1, r, m, p.dim);
    }
    let room = pen.width.saturating_sub(x + 2);
    if room >= 4 && !l.detail.is_empty() {
        let detail = crate::ui::safe_text::sanitize(l.detail);
        x = pen.put(x + 2, r, &clip_left(&detail, room), p.dim);
    }
    if l.selected && pen.top + r < pen.bottom {
        pen.buf
            .set_style(Rect::new(pen.left, pen.top + r, pen.width, 1), p.button);
    }
    x
}

/// Recent workspaces: `n` lines from the window that holds `sel`. The open one is not
/// clickable; a missing one is dim and marked. Returns the clickable lines.
fn workspace_rows(
    pen: &mut Pen,
    row: u16,
    app: &App,
    (n, sel): (usize, Option<usize>),
    p: &Palette,
) -> Vec<(Rect, WelcomeHit)> {
    let mut hits = Vec::new();
    let start = window_start(sel, n);
    for (k, (i, e)) in app
        .ws_list
        .entries
        .iter()
        .enumerate()
        .skip(start)
        .take(n)
        .enumerate()
    {
        let r = row + k as u16;
        let name_style = if e.current {
            p.name
        } else if e.missing {
            p.dim
        } else {
            p.text
        };
        let x = list_line(
            pen,
            r,
            &Line {
                open: e.current,
                name: &e.name,
                name_style,
                mark: e.missing.then(|| app.t("welcome.missing")),
                detail: &e.detail,
                selected: sel == Some(i),
            },
            p,
        );
        if !e.current && pen.top + r < pen.bottom {
            hits.push((
                Rect::new(pen.left, pen.top + r, x, 1),
                WelcomeHit::Workspace(e.entry.clone()),
            ));
        }
    }
    hits
}

/// Saved SSH hosts: `n` lines from the window that holds `sel`, name then `user@host:port`. A
/// connected one is marked like the open workspace; one that cannot be started is not clickable.
fn ssh_rows(
    pen: &mut Pen,
    row: u16,
    entries: &[crate::commands::welcome_ws::SshEntry],
    (n, sel): (usize, Option<usize>),
    p: &Palette,
) -> Vec<(Rect, WelcomeHit)> {
    let mut hits = Vec::new();
    let start = window_start(sel, n);
    for (k, (i, e)) in entries.iter().enumerate().skip(start).take(n).enumerate() {
        let r = row + k as u16;
        let x = list_line(
            pen,
            r,
            &Line {
                open: e.connected,
                name: &e.name,
                name_style: if e.connected { p.name } else { p.text },
                mark: None,
                detail: &e.detail,
                selected: sel == Some(i),
            },
            p,
        );
        if e.click.is_some() && pen.top + r < pen.bottom {
            hits.push((
                Rect::new(pen.left, pen.top + r, x, 1),
                WelcomeHit::Ssh(e.id),
            ));
        }
    }
    hits
}

/// The commands whose key a tip names, in tip order (see `tip_text`).
const TIPS: [&str; 6] = [
    "find.open",
    "nav.goto_line",
    "explorer.reveal",
    "terminal.full_screen",
    "edit.toggle_comment",
    "editor.toggle_blame",
];

/// The line that says what the key of `TIPS[i]` does.
fn tip_text(app: &App, i: usize) -> &'static str {
    match i {
        0 => app.t("welcome.tip_find"),
        1 => app.t("welcome.tip_line"),
        2 => app.t("welcome.tip_reveal"),
        3 => app.t("welcome.tip_full_screen"),
        4 => app.t("welcome.tip_comment"),
        _ => app.t("welcome.tip_blame"),
    }
}

/// The tip of this launch (`App::tip_seed` picks among the commands that have a key): the key as
/// the keymap has it and the text; `None` when no tip command has a key.
fn tip(app: &App) -> Option<(String, &'static str)> {
    let mut have: Vec<(String, &'static str)> = TIPS
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| Some((app.display_key(cmd)?, tip_text(app, i))))
        .collect();
    if have.is_empty() {
        return None;
    }
    let i = app.tip_seed % have.len();
    Some(have.swap_remove(i))
}

/// The tip line: dim label, the key, the text dim; what does not fit is cut at the pane edge.
fn tip_line(pen: &mut Pen, row: u16, app: &App, p: &Palette) {
    let Some((key, text)) = tip(app) else {
        return;
    };
    let x = pen.put(0, row, app.t("welcome.tip"), p.dim);
    let x = pen.put(x + 2, row, &key, p.head);
    pen.put(x + 2, row, text, p.dim);
}

/// One monitor row: label, value in coloured pieces (the number in its level colour, units dim),
/// and a meter when `pct` is the share to show (`None` for a row without a meter).
struct Meter {
    label: &'static str,
    meter: Option<Option<f32>>,
    /// Fill colour when it is not the one of the used share (the disk follows its free space).
    fill: Option<Style>,
    value: Vec<(String, Style)>,
    /// The value without its less important part, for a pane too narrow for `value`.
    short: Option<Vec<(String, Style)>>,
}

fn value_width(value: &[(String, Style)]) -> u16 {
    value.iter().map(|(s, _)| text_width(s)).sum()
}

/// `used / total GiB` pieces, both numbers padded to the given widths so rows line up.
fn mem_value(
    used: Option<u64>,
    total: Option<u64>,
    widths: (usize, usize),
    number: Style,
    p: &Palette,
) -> Vec<(String, Style)> {
    match (used, total) {
        (Some(u), Some(t)) => vec![
            (format!("{:>1$.1}", gib(u), widths.0), number),
            (format!(" / {:>1$.1} GiB", gib(t), widths.1), p.dim),
        ],
        _ => vec![("—".to_string(), p.dim)],
    }
}

/// The used size alone, with its unit: `12.3 GiB`.
fn used_value(used: Option<u64>, number: Style, p: &Palette) -> Option<Vec<(String, Style)>> {
    used.map(|u| {
        vec![
            (format!("{:.1}", gib(u)), number),
            (" GiB".to_string(), p.dim),
        ]
    })
}

/// A row's value and its shorter form.
type Value = (Vec<(String, Style)>, Option<Vec<(String, Style)>>);

/// `free 12.3 GiB`: the number in the level colour of the free space, the rest dim; the
/// short form is the size alone.
fn disk_value(lang: Lang, d: Option<&DiskUsage>, p: &Palette) -> Value {
    let Some(d) = d else {
        return (vec![("—".to_string(), p.dim)], None);
    };
    let tib = d.total >= 1 << 40;
    let number = size_text(d.free, tib);
    let text = free_text(lang, Some(d));
    let style = match d.level() {
        DiskLevel::Ok => p.text,
        DiskLevel::Warning => p.warn,
        DiskLevel::Error => p.crit,
    };
    let unit = if tib { " TiB" } else { " GiB" };
    let short = vec![(number.clone(), style), (unit.to_string(), p.dim)];
    let full = match text.find(&number) {
        Some(i) => vec![
            (text[..i].to_string(), p.dim),
            (number.clone(), style),
            (text[i + number.len()..].to_string(), p.dim),
        ],
        None => vec![(text, p.dim)],
    };
    (full, Some(short))
}

fn meters(app: &App, p: &Palette) -> Vec<Meter> {
    let r = &app.monitor.reading;
    let (ru, rt) = (r.mem.used(), r.mem.total);
    let has_swap = r.mem.swap_total.is_some_and(|t| t > 0);
    let (su, st) = (r.mem.swap_used(), r.mem.swap_total);
    // RAM and Swap pad their numbers to the same widths so the slash and unit line up.
    let digits = |v: Option<u64>| v.map_or(0, |v| format!("{:.1}", gib(v)).len());
    let widths = if has_swap {
        (digits(ru).max(digits(su)), digits(rt).max(digits(st)))
    } else {
        (digits(ru), digits(rt))
    };
    let mut rows = vec![
        Meter {
            label: "CPU",
            meter: Some(r.cpu),
            fill: None,
            value: match r.cpu {
                Some(v) => vec![
                    (format!("{}", v.round() as u32), p.number(v)),
                    ("%".to_string(), p.dim),
                ],
                None => vec![("—".to_string(), p.dim)],
            },
            short: None,
        },
        {
            let pct = mem_pct(ru, rt);
            let number = pct.map_or(p.dim, |v| p.number(v));
            Meter {
                label: "RAM",
                meter: Some(pct),
                fill: None,
                value: mem_value(ru, rt, widths, number, p),
                short: used_value(ru, number, p),
            }
        },
    ];
    if has_swap {
        let pct = mem_pct(su, st);
        let number = pct.map_or(p.dim, |v| p.number(v));
        rows.push(Meter {
            label: "Swap",
            meter: Some(pct),
            fill: None,
            value: mem_value(su, st, widths, number, p),
            short: used_value(su, number, p),
        });
    }
    let d = r.disk.as_ref();
    let (value, short) = disk_value(app.lang(), d, p);
    rows.push(Meter {
        label: "Disk",
        meter: Some(d.and_then(|d| d.used_pct())),
        fill: Some(d.map_or(p.dim, |d| match d.level() {
            DiskLevel::Ok => p.dim,
            DiskLevel::Warning => p.warn,
            DiskLevel::Error => p.crit,
        })),
        value,
        short,
    });
    rows.push(Meter {
        label: "Up",
        meter: None,
        fill: None,
        value: vec![(uptime_text(r.uptime), p.text)],
        short: None,
    });
    rows
}

/// Rows the monitor block takes below its blank row: the SYSTEM label and one per meter.
fn monitor_rows(app: &App) -> u16 {
    let m: &Monitor = &app.monitor;
    if !m.supported() {
        return 2;
    }
    let swap = m.reading.mem.swap_total.is_some_and(|t| t > 0);
    1 + 3 + u16::from(swap) + 1
}

/// A thin meter of `METER_W` cells at `x`: `━` filled, a `╸` for a half cell, `─` track.
fn draw_meter(
    pen: &mut Pen,
    (x, y): (u16, u16),
    pct: Option<f32>,
    fill: Option<Style>,
    p: &Palette,
) {
    let halves = pct.map_or(0, |v| {
        (v.clamp(0.0, 100.0) / 100.0 * f32::from(METER_W) * 2.0).round() as u16
    });
    let (full, half) = (halves / 2, halves % 2);
    let fill = fill.unwrap_or_else(|| pct.map_or(p.dim, |v| p.fill(v)));
    let x = pen.put(x, y, &"━".repeat(usize::from(full)), fill);
    let x = pen.put(x, y, if half == 1 { "╸" } else { "" }, fill);
    pen.put(
        x,
        y,
        &"─".repeat(usize::from(METER_W - full - half)),
        p.track,
    );
}

/// The SYSTEM label and one row per metric from `row`: a fixed label column, the value
/// right-aligned in one column, then a thin meter; the meters are left out when the pane is
/// too narrow for them.
fn monitor_block(pen: &mut Pen, row: u16, app: &App, p: &Palette) {
    pen.put(0, row, app.t("welcome.section_system"), p.head);
    if !app.monitor.supported() {
        pen.put(0, row + 1, app.t("welcome.monitor_linux_only"), p.dim);
        return;
    }
    // A value too wide for the pane drops its less important part, then ends in `…`.
    let room = pen.width.saturating_sub(LABEL_W);
    let mut rows = meters(app, p);
    for m in &mut rows {
        if value_width(&m.value) > room
            && let Some(short) = m.short.take()
        {
            m.value = short;
        }
        if value_width(&m.value) > room {
            let text: String = m.value.iter().map(|(s, _)| s.as_str()).collect();
            let style = m.value.first().map_or(p.dim, |v| v.1);
            m.value = vec![(crate::ui::tabs::truncate(&text, usize::from(room)), style)];
        }
    }
    let val_w = rows
        .iter()
        .map(|m| value_width(&m.value))
        .max()
        .unwrap_or(0);
    let with_meter = pen.width >= LABEL_W + val_w + 2 + METER_W;
    for (i, m) in rows.iter().enumerate() {
        let y = row + 1 + i as u16;
        pen.put(0, y, m.label, p.dim);
        let mut x = LABEL_W + val_w - value_width(&m.value);
        for (text, style) in &m.value {
            x = pen.put(x, y, text, *style);
        }
        if let (true, Some(pct)) = (with_meter, m.meter) {
            draw_meter(pen, (LABEL_W + val_w + 2, y), pct, m.fill, p);
        }
    }
}

/// Draws the screen; returns what a click reaches (screen area, target): the recent file rows
/// and, without a folder, the Add workspace button.
pub fn render(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) -> Vec<(Rect, WelcomeHit)> {
    let p = Palette::new(theme);
    app.welcome_drawn.set((false, false));
    let width = area.width.saturating_sub(2).min(MAX_WIDTH);
    if width == 0 || area.height == 0 {
        return Vec::new();
    }
    let mut pen = Pen {
        buf,
        left: area.x + (area.width - width) / 2,
        width,
        top: area.y + u16::from(area.height > 1),
        bottom: area.y + area.height,
    };
    let mut hits = Vec::new();
    name_line(&mut pen, 0, &p);
    let mut row = if app.workspace.is_empty() {
        pen.put(0, 1, app.t("welcome.no_folder"), p.dim);
        let (buttons, rows) = action_rows(&mut pen, 2, &p, &actions(app));
        hits = buttons;
        2 + rows
    } else {
        project_line(&mut pen, 1, app, &p);
        2
    };
    row += 1;
    // A section whose rows do not fit is skipped whole. START comes first: the monitor is shown
    // only when it fits with one START row.
    let monitor = monitor_rows(app);
    let show_monitor = pen.rows() >= row + 3 + monitor;
    let monitor = if show_monitor { monitor } else { 0 };
    let all = hints(app);
    let no_hints = all.is_empty();
    let cols: usize = if width >= TWO_COLUMNS_FROM { 2 } else { 1 };
    let room = pen.rows().saturating_sub(row + 1 + 1 + monitor);
    let shown = keep(all, usize::from(room) * cols);
    if !shown.is_empty() {
        pen.put(0, row, app.t("welcome.section_start"), p.head);
        key_rows(&mut pen, row + 1, &shown, &p);
        row += 1 + hint_rows(width, shown.len()) + 1;
    }
    // WORKSPACES: the recent workspaces, before the files; the rest is counted on the label.
    let total = app.ws_list.entries.len();
    let ssh = crate::commands::welcome_ws::ssh_entries(app);
    // The keyboard selection counts the workspaces first, then the hosts.
    let sel = crate::commands::welcome_ws::selection(app);
    let ws_sel = sel.filter(|&i| i < total);
    let ssh_sel = sel.and_then(|i| i.checked_sub(total));
    let free = usize::from(pen.rows().saturating_sub(row + 1 + 1 + monitor + 1));
    let n = WS_MAX.min(total).min(free);
    let mut drawn = (false, false);
    if n > 0 {
        let label = app.t("welcome.section_workspaces");
        drawn.0 = true;
        pen.put(0, row, label, p.head);
        if total > n {
            let more = app.tf("welcome.more", &[("n", &(total - n))]);
            pen.put(text_width(label) + 2, row, &more, p.dim);
        }
        hits.extend(workspace_rows(&mut pen, row + 1, app, (n, ws_sel), &p));
        row += 1 + n as u16 + 1;
    }
    // SSH: the saved hosts, after the workspaces.
    let total = ssh.len();
    let free = usize::from(pen.rows().saturating_sub(row + 1 + 1 + monitor + 1));
    let n = SSH_MAX.min(total).min(free);
    if n > 0 {
        let label = app.t("welcome.section_ssh");
        drawn.1 = true;
        pen.put(0, row, label, p.head);
        if total > n {
            let more = app.tf("welcome.more", &[("n", &(total - n))]);
            pen.put(text_width(label) + 2, row, &more, p.dim);
        }
        hits.extend(ssh_rows(&mut pen, row + 1, &ssh, (n, ssh_sel), &p));
        row += 1 + n as u16 + 1;
    }
    app.welcome_drawn.set(drawn);
    // RECENT: what is left after the monitor; the rest is counted on its label.
    let total = app.recent.len();
    let free = usize::from(pen.rows().saturating_sub(row + 1 + 1 + monitor + 1));
    let n = RECENT_MAX.min(total).min(free);
    if n > 0 {
        let label = app.t("welcome.section_recent");
        pen.put(0, row, label, p.head);
        if total > n {
            let more = app.tf("welcome.more", &[("n", &(total - n))]);
            pen.put(text_width(label) + 2, row, &more, p.dim);
        }
        hits.extend(recent_rows(&mut pen, row + 1, app, n, &p));
        row += 1 + n as u16 + 1;
    }
    // The tip goes last of the lists and is the first to give way: it needs its row and a blank
    // row before the monitor, and never shows where START was dropped.
    let tip_fits = (no_hints || !shown.is_empty())
        && if show_monitor {
            pen.rows() >= row + 2 + monitor
        } else {
            pen.rows() > row
        };
    if tip_fits && tip(app).is_some() {
        tip_line(&mut pen, row, app, &p);
        row += 2;
    }
    if show_monitor {
        monitor_block(&mut pen, row, app, &p);
    }
    hits
}
