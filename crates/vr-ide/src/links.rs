//! Ctrl+click on a link in a terminal tab (D-WS2-4). A plain click keeps its
//! old meaning (selection, or the program's own mouse); a ctrl+left press on a link opens it and
//! neither half of that click reaches the program.
//!
//! What opens, all decided here:
//! - `http://` / `https://` URLs (in the text or as OSC 8 hyperlinks) go to the desktop opener,
//!   exec'd directly with the URL as its one argument (no shell), detached and reaped off the
//!   UI thread; any other scheme, a control character, an invisible format character (bidi
//!   override, zero-width) or a space in the URL refuses it (AC-L4);
//! - file references (`path`, `path:line`, `path:line:col`) and `file://` OSC 8 hyperlinks open
//!   in the editor at that line, only when the path is an existing regular file under the
//!   session's folder (a terminal: the workspace folders and the folder it started in) on this
//!   machine; relative paths start in the folder of the foreground program of the terminal (the
//!   shell, or the program it runs); a session on an SSH place (an SSH tab included), or a
//!   terminal whose foreground program is a remote login (`ssh`, `mosh`, ...) never opens a path
//!   locally (AC-L3, AC-L4).
//!
//! With ctrl held, the link under the pointer is underlined (AC-L5), and an OSC 8 link whose
//! target is not its visible text shows the target over the grid's edge row (the scheme and host
//! whole, only the path shortened). Such a link opens only when a frame already showed that
//! target: a ctrl+click on it otherwise shows the target and opens nothing, and the next one
//! opens it. A ctrl press alone gives no pointer event in `--tui` (and the window sends one only
//! when it learns of the press), so a link drawn as one address never opens another one unseen.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

pub(crate) use vr_core::find_program;

use crossterm::event::{KeyModifiers, MouseButton as MB, MouseEvent, MouseEventKind as MK};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use vr_term::{Grid, LinkSpan, LinkTarget};

use crate::app::App;
use crate::commands::registry::CmdArgs;

/// The kind of terminal view a link can be clicked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// The active tab of the terminal panel.
    Terminal,
    /// The editor-strip terminal shown in the editor area or full screen: a shell on a server,
    /// whose links open URLs only (SEC-S2-24).
    Ssh,
}

/// Link state of the window (`App.links`).
#[derive(Debug, Default)]
pub struct Links {
    /// The pane whose ctrl+press opened a link: its drags and release are swallowed too, so
    /// no half of the click reaches the program or starts a selection.
    pub(crate) pressed: Option<Pane>,
    /// The link under the pointer while ctrl is held.
    pub(crate) hover: Option<Hover>,
    /// `hover` as it was before the mouse event being handled (`App::route_mouse` moves it
    /// here): what the last frame showed, which a ctrl+press compares its link with.
    pub(crate) before: Option<Hover>,
    /// Where each pane's grid cells were drawn in the last frame (`None`: not drawn): a
    /// modifier-only pointer update finds its pane here.
    term_grid: Cell<Option<Rect>>,
    ssh_grid: Cell<Option<Rect>>,
    /// [`click_target`]'s last cell and answer: a lookup reads `/proc` and the disk, and the
    /// pointer is asked on every step of the event loop.
    asked: Cell<Option<(Position, bool)>>,
}

impl Links {
    /// Where `pane`'s grid cells were drawn in the last frame.
    pub(crate) fn grid_rect(&self, pane: Pane) -> Option<Rect> {
        self.grid_cell(pane).get()
    }

    fn grid_cell(&self, pane: Pane) -> &Cell<Option<Rect>> {
        match pane {
            Pane::Terminal => &self.term_grid,
            Pane::Ssh => &self.ssh_grid,
        }
    }
}

/// The " → <target>" line as `underline` wrote it: checked against the finished frame.
#[derive(Debug, Clone)]
struct TargetLine {
    x: u16,
    y: u16,
    width: u16,
    text: String,
}

impl TargetLine {
    /// Every cell the line wrote still holds its symbol in `buf`.
    fn shown_in(&self, buf: &Buffer) -> bool {
        let mut want = Buffer::empty(Rect::new(self.x, self.y, self.width, 1));
        let (end, _) = want.set_stringn(
            self.x,
            self.y,
            &self.text,
            usize::from(self.width),
            Style::default(),
        );
        (self.x..end).all(|x| {
            let at = Position::new(x, self.y);
            matches!((buf.cell(at), want.cell(at)), (Some(a), Some(b)) if a.symbol() == b.symbol())
        })
    }
}

/// An underlined link: its cells and the text they held, so a screen that changed under a
/// still pointer loses the underline instead of underlining other text.
#[derive(Debug, Clone)]
pub(crate) struct Hover {
    pane: Pane,
    cells: Vec<(LinkSpan, String)>,
    /// The OSC 8 target when it is not the text drawn: drawn inside the grid by `underline`, scheme and host whole.
    target: Option<String>,
    /// The last finished frame showed `target` whole, scheme and host included, with nothing
    /// drawn over it (set by `frame_end`; the renderer reads `&Links`).
    drawn: Cell<bool>,
    /// Where `underline` wrote `target` in the frame being drawn, checked at its end.
    line: RefCell<Option<TargetLine>>,
}

impl Hover {
    /// The hovered cells still hold the text they held.
    fn holds(&self, grid: &Grid) -> bool {
        self.cells
            .iter()
            .all(|(s, text)| span_text(grid, s) == *text)
    }

    /// What [`Hover::same`] compares, as a value to keep.
    pub(crate) fn key(&self) -> String {
        format!("{:?}{:?}{:?}", self.pane, self.cells, self.target)
    }

    /// The same link: the same pane, cells, text and target.
    pub(crate) fn same(&self, other: &Hover) -> bool {
        self.pane == other.pane && self.cells == other.cells && self.target == other.target
    }
}

/// What a click on a link does once it passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Open {
    /// Hand an http(s) URL to the desktop opener.
    Url(String),
    /// Open a local file in the editor, at a line (and column) when given.
    File {
        path: PathBuf,
        line: Option<u32>,
        col: Option<u32>,
    },
}

/// Longest URL handed to the opener (the snapshot keeps no longer OSC 8 URI either).
pub(crate) const MAX_URL: usize = vr_term::MAX_LINK_LEN;

/// Foreground programs whose output names files on another machine or in a container: their
/// paths are never opened on this disk.
const REMOTE_PROGRAMS: &[&str] = &[
    "ssh",
    "mosh",
    "mosh-client",
    "autossh",
    "sshpass",
    "telnet",
    "docker",
    "podman",
    "kubectl",
];

/// The mouse hook of a terminal view, called before the view forwards the event to its
/// program or starts a selection. `grid` is where its grid is drawn.
/// True when the event was a link's and is used up.
pub fn mouse(app: &mut App, pane: Pane, ev: &MouseEvent, grid: Rect) -> bool {
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    match ev.kind {
        MK::Down(MB::Left) if ctrl => {
            app.links.pressed = None;
            let shown = app.links.before.take();
            let Some((open, hover)) = hit(app, pane, ev, grid) else {
                return false;
            };
            app.links.pressed = Some(pane);
            // A target that differs from the text opens only after a frame showed it for
            // this very link: this press shows it (and is used up), the next one opens it.
            let seen = shown.is_some_and(|s| s.drawn.get() && s.same(&hover));
            if hover.target.is_some() && !seen {
                app.links.hover = Some(hover);
                return true;
            }
            app.links.hover = None;
            run(app, open);
            true
        }
        // A new press: a release vr-ide never saw ended the last one.
        MK::Down(_) => {
            app.links.pressed = None;
            false
        }
        MK::Drag(MB::Left) | MK::Up(MB::Left) if app.links.pressed == Some(pane) => {
            // A target the press put on screen stays there for the next click.
            app.links.hover = app.links.before.take();
            if matches!(ev.kind, MK::Up(_)) {
                app.links.pressed = None;
            }
            true
        }
        MK::Moved if ctrl => {
            app.links.hover = hit(app, pane, ev, grid).map(|(_, hover)| hover);
            false
        }
        _ => false,
    }
}

/// Underlines the hovered link of `pane`, whose `grid` is drawn in `area` (the grid's cells),
/// and when it is an OSC 8 link whose target is not its text, draws " → <target>" in `label`
/// style over the grid's bottom row (its top row when the link is on the bottom one), as VTE
/// does: the click never opens an address the user did not see. Inside the grid, not in a
/// status row: a terminal's status row shows only what vr-ide validated (SEC-S12).
/// Called by the grid renderer before anything is drawn over the cells (the exited banner,
/// the scrollback indicator), so every view of a terminal shows it; whether the target stayed
/// visible is decided by [`frame_end`] once the whole frame is drawn.
pub(crate) fn underline(
    buf: &mut Buffer,
    area: Rect,
    links: &Links,
    pane: Pane,
    grid: &Grid,
    label: Style,
) {
    links.grid_cell(pane).set(Some(area));
    let Some(h) = links.hover.as_ref().filter(|h| h.pane == pane) else {
        return;
    };
    if !h.holds(grid) {
        return;
    }
    let style = Style::new().add_modifier(Modifier::UNDERLINED);
    for (s, _) in &h.cells {
        if s.row >= usize::from(area.height) {
            continue;
        }
        for c in s.start..s.end.min(usize::from(area.width)) {
            buf[(area.x + c as u16, area.y + s.row as u16)].set_style(style);
        }
    }
    let Some(target) = &h.target else {
        return;
    };
    if area.width == 0 || area.height == 0 {
        return;
    }
    let bottom = area.height - 1;
    let on_bottom = h.cells.iter().any(|(s, _)| s.row == usize::from(bottom));
    let y = area.y + if on_bottom { 0 } else { bottom };
    let (text, whole) = target_line(target, area.width);
    buf.set_stringn(area.x, y, &text, usize::from(area.width), label);
    // A target whose scheme or host had to be cut was not shown: it can never count as seen.
    if whole {
        *h.line.borrow_mut() = Some(TargetLine {
            x: area.x,
            y,
            width: area.width,
            text,
        });
    }
}

/// Before a frame is drawn: no pane grid and no target line is known yet.
pub(crate) fn frame_start(links: &Links) {
    links.term_grid.set(None);
    links.ssh_grid.set(None);
    links.asked.set(None);
    if let Some(h) = &links.hover {
        h.line.borrow_mut().take();
    }
}

/// After every part of a frame is drawn (the exited banner and lines, the scrollback
/// indicator, menus and dialogs): the hovered target counts as seen only when every cell of
/// its line still holds what `underline` wrote there.
pub(crate) fn frame_end(buf: &Buffer, links: &Links) {
    if let Some(h) = &links.hover {
        let line = h.line.borrow_mut().take();
        h.drawn.set(line.is_some_and(|l| l.shown_in(buf)));
    }
}

/// Marks a `Moved` that only tells of a modifier change under a still pointer (the window
/// sends it, `vr_window::input::MODIFIERS_ONLY`): only the link hover follows it, no menu,
/// dialog or program sees it. No real mouse event has hyper and meta together: the window
/// maps shift, ctrl, alt and super, and terminal mouse reports carry shift, alt and ctrl.
pub(crate) const MODIFIERS_ONLY: KeyModifiers = KeyModifiers::HYPER.union(KeyModifiers::META);

#[cfg(feature = "window")]
const _: () = assert!(MODIFIERS_ONLY.bits() == vr_window::input::MODIFIERS_ONLY.bits());

/// A modifier-only pointer update (see [`MODIFIERS_ONLY`]).
pub(crate) fn modifiers_only(ev: &MouseEvent) -> bool {
    ev.kind == MK::Moved && ev.modifiers.contains(MODIFIERS_ONLY)
}

/// A modifier-only pointer update: with ctrl now held, the link under the pointer in the
/// terminal grid drawn there is hovered again; otherwise (and under a modal popup or a
/// menu) nothing is. `App::route_mouse` already moved the old hover away and stops after this.
pub(crate) fn follow_modifiers(app: &mut App, ev: &MouseEvent) {
    let covered = app.dialog.is_some()
        || app.folder_picker.is_some()
        || app.palette.is_some()
        || app.explorer.menu.is_some();
    if covered || !ev.modifiers.contains(KeyModifiers::CONTROL) {
        return;
    }
    let at = Position::new(ev.column, ev.row);
    for pane in [Pane::Terminal, Pane::Ssh] {
        if let Some(r) = app.links.grid_rect(pane)
            && r.contains(at)
        {
            app.links.hover = hit(app, pane, ev, r).map(|(_, h)| h);
            return;
        }
    }
}

/// With ctrl held, a left click at the cell of a drawn terminal grid would open a link.
pub(crate) fn click_target(app: &App, column: u16, row: u16, mods: KeyModifiers) -> bool {
    if !mods.contains(KeyModifiers::CONTROL) {
        return false;
    }
    let at = Position::new(column, row);
    if let Some((cell, found)) = app.links.asked.get()
        && cell == at
    {
        return found;
    }
    let ev = MouseEvent {
        kind: MK::Down(MB::Left),
        column,
        row,
        modifiers: mods,
    };
    let found = [Pane::Terminal, Pane::Ssh].into_iter().any(|pane| {
        app.links
            .grid_rect(pane)
            .is_some_and(|r| r.contains(at) && hit(app, pane, &ev, r).is_some())
    });
    app.links.asked.set(Some((at, found)));
    found
}

/// `target` cut to what fits a row of `width` cells beside the " → " marker: the scheme and host
/// (the part a lookalike spoofs) stay whole and only the path is shortened with an ellipsis; when
/// even those do not fit, the right-most part of the host is kept (it holds the registrable
/// domain) behind a leading ellipsis.
pub(crate) fn fit_target(target: &str, width: usize) -> String {
    use ratatui::text::Span;
    let cells = |s: &str| Span::raw(s).width();
    let avail = width.saturating_sub(4);
    if cells(target) <= avail {
        return target.to_string();
    }
    let head = head_len(target);
    let host_end = host_end(target);
    if cells(&target[..host_end]) <= avail {
        let room = avail - cells(&target[..host_end]);
        let path = &target[host_end..];
        let cut = if cells(path) <= room {
            path.to_string()
        } else if room == 0 {
            String::new()
        } else {
            format!("{}…", take_cells(path, room - 1, false))
        };
        return format!("{}{cut}", &target[..host_end]);
    }
    let host = &target[head..host_end];
    format!("…{}", take_cells(host, avail.saturating_sub(1), true))
}

/// Bytes of `target`'s `scheme://` (0 without one).
fn head_len(target: &str) -> usize {
    target.find("://").map_or(0, |i| i + 3)
}

/// Bytes of `target`'s scheme and host (up to its path, query or fragment).
fn host_end(target: &str) -> usize {
    let head = head_len(target);
    let rest = &target[head..];
    head + rest.find(['/', '?', '#']).unwrap_or(rest.len())
}

/// The " → <target>" text `underline` draws in a row of `width` cells, or `None` when that row
/// cannot hold the target's scheme and host whole (such a target is never counted as seen).
#[cfg(test)]
pub(crate) fn target_text(target: &str, width: u16) -> Option<String> {
    let (text, whole) = target_line(target, width);
    whole.then_some(text)
}

/// The " → <target>" text for a row of `width` cells (the target cleaned of what the screen
/// must not show), and whether it holds the scheme and host whole.
fn target_line(target: &str, width: u16) -> (String, bool) {
    let target = crate::ui::safe_text::sanitize(target);
    let shown = fit_target(&target, usize::from(width));
    let whole = shown.starts_with(&target[..host_end(&target)]);
    (format!(" → {shown} "), whole)
}

/// The longest start (or end, when `from_end`) of `s` within `max` cells.
fn take_cells(s: &str, max: usize, from_end: bool) -> String {
    use ratatui::text::Span;
    let mut used = 0;
    let mut kept: Vec<char> = Vec::new();
    let chars: Box<dyn Iterator<Item = char>> = if from_end {
        Box::new(s.chars().rev())
    } else {
        Box::new(s.chars())
    };
    for c in chars {
        let w = Span::raw(c.to_string()).width();
        if used + w > max {
            break;
        }
        used += w;
        kept.push(c);
    }
    if from_end {
        kept.reverse();
    }
    kept.into_iter().collect()
}

/// The link under the event's cell, checked and resolved, with what to underline.
fn hit(app: &App, pane: Pane, ev: &MouseEvent, area: Rect) -> Option<(Open, Hover)> {
    let col = ev.column.checked_sub(area.x)?;
    let row = ev.row.checked_sub(area.y)?;
    let grid = grid_of(app, pane)?;
    let found = vr_term::link_at(grid, usize::from(row), usize::from(col))?;
    let local = local_of(app, pane);
    let open = resolve(&found.target, local.as_ref(), host_name)?;
    let cells: Vec<(LinkSpan, String)> = found
        .spans
        .into_iter()
        .map(|s| {
            let text = span_text(grid, &s);
            (s, text)
        })
        .collect();
    let target = match &found.target {
        LinkTarget::Hyperlink(uri) => {
            let text: String = cells.iter().map(|(_, t)| t.as_str()).collect();
            (text.trim() != uri).then(|| uri.clone())
        }
        LinkTarget::Url(_) | LinkTarget::Path { .. } => None,
    };
    Some((
        open,
        Hover {
            pane,
            cells,
            target,
            drawn: Cell::new(false),
            line: RefCell::new(None),
        },
    ))
}

fn grid_of(app: &App, pane: Pane) -> Option<&Grid> {
    match pane {
        Pane::Terminal => app.terminal.active_tab().map(|t| &t.grid),
        Pane::Ssh => {
            let k = crate::commands::terminal::shown_editor(app)?;
            app.terminal.editor.get(k).map(|t| &t.grid)
        }
    }
}

fn span_text(grid: &Grid, s: &LinkSpan) -> String {
    (s.start..s.end)
        .filter_map(|c| grid.cell(s.row, c))
        .map(|c| c.ch.as_str())
        .collect()
}

/// Where a pane's relative paths start and the folders a path must be under; `None` when its
/// program does not run on this machine, so its paths are never opened here.
#[derive(Debug, Clone)]
pub(crate) struct Local {
    pub(crate) base: PathBuf,
    pub(crate) roots: Vec<PathBuf>,
}

fn local_of(app: &App, pane: Pane) -> Option<Local> {
    match pane {
        // A shell on a server: its paths are never this machine's.
        Pane::Ssh => None,
        Pane::Terminal => {
            let tab = app.terminal.active_tab()?;
            if tab.is_remote() {
                return None;
            }
            let mut roots = app.workspace.local_paths();
            roots.extend(tab.cwd.clone());
            let base = match tab.pid() {
                // Another program holds the terminal (`make -C sub`, a typed `ssh host`): its
                // paths are relative to its own folder, and a remote login's are not on this
                // disk. When that program or its folder cannot be told, no path opens.
                Some(_) if tab.running() && !tab.shell_in_foreground() => {
                    let pgid = tab.foreground_pgid()?;
                    let name = tab.foreground_name()?;
                    if REMOTE_PROGRAMS.contains(&name.as_str()) {
                        return None;
                    }
                    // place: local (a program here: remote tabs returned above)
                    std::fs::read_link(format!("/proc/{pgid}/cwd")).ok()?
                }
                // The shell's folder now, as `cd` left it; the folder it started in otherwise.
                pid => pid
                    // place: local (a shell on this machine: remote tabs returned above)
                    .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok())
                    .or_else(|| tab.cwd.clone())
                    .or_else(|| roots.first().cloned())?,
            };
            Some(Local { base, roots })
        }
    }
}

/// What `target` opens, or `None` when it may not: the scheme and character checks for URLs,
/// the local-file checks for paths. `host` names this machine (asked only for a `file://`
/// URI with a host part).
pub(crate) fn resolve(
    target: &LinkTarget,
    local: Option<&Local>,
    host: impl FnOnce() -> Option<String>,
) -> Option<Open> {
    match target {
        LinkTarget::Url(url) => web_url(url).then(|| Open::Url(url.clone())),
        LinkTarget::Hyperlink(uri) => {
            if web_url(uri) {
                return Some(Open::Url(uri.clone()));
            }
            let path = file_uri_path(uri, host)?;
            let path = local_file(&path, local?)?;
            Some(Open::File {
                path,
                line: None,
                col: None,
            })
        }
        LinkTarget::Path { path, line, col } => {
            let path = local_file(Path::new(path), local?)?;
            Some(Open::File {
                path,
                line: *line,
                col: *col,
            })
        }
    }
}

/// An `http://` or `https://` URL (scheme in any case) with something after the scheme, no
/// control character, invisible format character or space, at most [`MAX_URL`] bytes. It
/// starts with a letter, so the opener never reads it as an option.
pub(crate) fn web_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.is_empty()
        && url.len() <= MAX_URL
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || is_format(c))
}

/// Unicode format characters (general category Cf): bidi overrides and isolates, zero-width
/// joiners and spaces, the BOM, tag characters. They draw as nothing or reorder the text
/// around them, so a link holding one is not what it looks like.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{ad}'
        | '\u{600}'..='\u{605}'
        | '\u{61c}'
        | '\u{6dd}'
        | '\u{70f}'
        | '\u{890}'..='\u{891}'
        | '\u{8e2}'
        | '\u{180e}'
        | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206f}'
        | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{110bd}'
        | '\u{110cd}'
        | '\u{13430}'..='\u{1343f}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0001}'
        | '\u{e0020}'..='\u{e007f}')
}

/// The path of a `file://` URI on this machine: no host, `localhost` or this machine's name;
/// percent escapes decoded, query and fragment dropped. `None` for another host, a bad escape,
/// a NUL, a control or a format character.
pub(crate) fn file_uri_path(uri: &str, host: impl FnOnce() -> Option<String>) -> Option<PathBuf> {
    let scheme = uri.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &uri[7..];
    let (authority, path) = rest.split_at(rest.find('/')?);
    let here = authority.is_empty()
        || authority.eq_ignore_ascii_case("localhost")
        || host().is_some_and(|h| h.eq_ignore_ascii_case(authority));
    if !here || uri.chars().any(|c| c.is_control() || is_format(c)) {
        return None;
    }
    let path = path.split(['?', '#']).next()?;
    let bytes = percent_decode(path)?;
    if bytes.contains(&0) {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// `%XX` escapes decoded; `None` unless both `X` are hex digits (`from_str_radix` alone would
/// take a sign: `%+1`).
fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// `raw` (relative to `local.base` unless absolute) when it is an existing regular file whose
/// real path is under the real path of one of `local.roots`.
/// Returns the path as written, cleaned of `.` and `..`, when that names the same file, else
/// the real path: what opens is always the file that was checked. `~` is not expanded.
pub(crate) fn local_file(raw: &Path, local: &Local) -> Option<PathBuf> {
    if raw.as_os_str().is_empty() || raw.starts_with("~") {
        return None;
    }
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        local.base.join(raw)
    };
    let clean = lexical(&joined);
    // place: local (only a pane whose program runs here has a `Local`)
    let real = std::fs::canonicalize(&joined).ok()?;
    // place: local (the file just resolved on this disk)
    if !std::fs::metadata(&real).ok()?.is_file() {
        return None;
    }
    let inside = local
        .roots
        .iter()
        // place: local (the pane's folders on this disk)
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .any(|r| real.starts_with(&r));
    if !inside {
        return None;
    }
    // place: local (the same file, written as the user wrote it)
    if std::fs::canonicalize(&clean).ok().as_ref() == Some(&real) {
        Some(clean)
    } else {
        Some(real)
    }
}

/// `p` with `.` dropped and each `..` taking off the name before it (no disk access).
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// This machine's name, for `file://<host>/…` hyperlinks (`ls --hyperlink` writes them).
fn host_name() -> Option<String> {
    // place: local (this machine's own name)
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn run(app: &mut App, open: Open) {
    match open {
        Open::Url(url) => open_url(app, &url),
        Open::File { path, line, col } => {
            // A line is a place in the text, also in an SVG's.
            let opened = match line {
                Some(_) => app.open_text(&path),
                None => app.open_path(&path),
            };
            if let Err(e) = opened {
                app.error(e.to_string());
                return;
            }
            if let Some(line) = line {
                let at = match col {
                    Some(col) => format!("{line}:{col}"),
                    None => line.to_string(),
                };
                if let Err(e) = crate::commands::nav::goto(app, &at) {
                    app.error(e);
                }
            }
            app.run_command("focus.editor", CmdArgs::None);
        }
    }
}

#[cfg(not(test))]
fn open_url(app: &mut App, url: &str) {
    let opened = match opener() {
        Some(program) => spawn_opener(&program, OsStr::new(url)).map(drop),
        None => Err(rustix::io::Errno::NOENT.into()),
    };
    if let Err(e) = opened {
        let msg = app.tf("nav.link_failed", &[("error", &e)]);
        app.error(msg);
    }
}

#[cfg(test)]
thread_local! {
    static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Tests never start a browser: the URLs a click would hand to the opener are kept here.
#[cfg(test)]
fn open_url(_app: &mut App, url: &str) {
    OPENED.with(|o| o.borrow_mut().push(url.to_string()));
}

/// The URLs handed to the opener on this thread since the last call (tests).
#[cfg(test)]
pub(crate) fn take_opened() -> Vec<String> {
    OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// The name of the system opener.
#[cfg(not(test))]
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// Where the system opener is installed.
#[cfg(not(test))]
pub(crate) fn opener() -> Option<PathBuf> {
    find_program(OPENER, &std::env::var_os("PATH")?)
}

/// `target` for the system opener, unchanged, as one argument and without a shell. `BROWSER`
/// is removed: `xdg-open` reads it too and would start the launcher again.
pub(crate) fn opener_command(program: &Path, target: &OsStr) -> std::process::Command {
    // place: local-state (the system opener: a program on this machine, never a server path)
    let mut c = std::process::Command::new(program);
    c.arg(target).env_remove("BROWSER");
    c
}

/// The thread that waits for a started opener; it gives the opener's exit status.
pub type Opener = std::thread::JoinHandle<Option<std::process::ExitStatus>>;

/// Starts `program target` ([`opener_command`]) in `/`, with no terminal input or output, in a
/// process group of its own, and reaps it on a thread of its own so the UI never waits for it.
pub(crate) fn spawn_opener(program: &Path, target: &OsStr) -> std::io::Result<Opener> {
    let waiter = std::thread::Builder::new().name("vr-link-open".into());
    spawn_opener_on(waiter, program, target)
}

/// The thread starts before the opener: at the thread limit nothing runs and an error comes
/// back, instead of an opener that nobody reaps.
pub(crate) fn spawn_opener_on(
    waiter: std::thread::Builder,
    program: &Path,
    target: &OsStr,
) -> std::io::Result<Opener> {
    let (tx, rx) = std::sync::mpsc::channel::<std::process::Child>();
    let waiter = waiter.spawn(move || rx.recv().ok()?.wait().ok())?;
    let mut cmd = opener_command(program, target);
    cmd.current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let _ = tx.send(cmd.spawn()?);
    Ok(waiter)
}
