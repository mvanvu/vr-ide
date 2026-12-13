//! Tab completion in the palette input (D6, AC-7, 02_ui-spec.md S5).
//!
//! Sources: after `/` the command names; path arguments (`/ws add|open|save`, `/save-as`,
//! `/run` file arguments); the other slash arguments complete from the
//! values the slash list already offers.
//!
//! One candidate completes; several insert their common part (phase [`Phase::Common`]); a Tab
//! with nothing to add opens the list ([`Phase::List`]), where Tab / Shift+Tab step, Enter takes
//! the candidate (nothing runs), Esc restores the text from before the list and any edit
//! closes it.

use std::path::{Path, PathBuf};

use super::palette::{self, PaletteItem};
use super::slash::{self, ArgKind};
use crate::app::App;
use crate::ui::safe_text;
use vr_core::place::PlaceId;

/// Paths offered at most for one Tab.
pub const SHOWN_LIMIT: usize = 100;

/// What a candidate is; folders are drawn in the folder colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandKind {
    Folder,
    File,
    Other,
}

/// One candidate: the whole input it puts in place, its row label and where it comes from
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cand {
    pub fill: String,
    pub label: String,
    pub kind: CandKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The common part of several candidates was inserted; the next Tab opens the list.
    Common,
    /// The list is open on this candidate.
    List(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub cands: Vec<Cand>,
    pub phase: Phase,
    /// The input when the completion started (Esc in the list goes back to it).
    pub before: String,
    /// The typed word, for "esc back to …".
    pub back: String,
    /// Completing a slash command's argument: while the common part shows, the list row is
    /// the command's own.
    pub in_arg: bool,
}

impl Completion {
    /// Right of the input: `tab: list (N)` or `i/N`.
    pub fn tag(&self, lang: crate::i18n::Lang) -> String {
        match self.phase {
            Phase::Common => crate::i18n::tf(lang, "completion.tag", &[("n", &self.cands.len())]),
            Phase::List(i) => format!("{}/{}", i + 1, self.cands.len()),
        }
    }

    /// A shorter tag for a narrow input (`tab (N)`); `None` when there is none.
    pub fn short_tag(&self, lang: crate::i18n::Lang) -> Option<String> {
        match self.phase {
            Phase::Common => Some(crate::i18n::tf(
                lang,
                "completion.short_tag",
                &[("n", &self.cands.len())],
            )),
            _ => None,
        }
    }

    /// The text under the list, before wrapping.
    pub fn detail(&self, lang: crate::i18n::Lang) -> String {
        match self.phase {
            Phase::Common => {
                let names: Vec<String> = self.cands.iter().map(short_label).collect();
                crate::i18n::tf(lang, "completion.common", &[("names", &names.join("  "))])
            }
            Phase::List(_) => {
                let back = if self.back.is_empty() {
                    self.before.trim_end()
                } else {
                    self.back.as_str()
                };
                crate::i18n::tf(
                    lang,
                    "completion.keys",
                    &[("back", &safe_text::sanitize(back))],
                )
            }
        }
    }
}

/// The last name of a path candidate (`example/`), else the label.
fn short_label(c: &Cand) -> String {
    match c.kind {
        CandKind::Other => c.label.clone(),
        CandKind::Folder | CandKind::File => {
            let t = c.label.trim_end_matches('/');
            let name = t.rsplit('/').next().unwrap_or(t);
            let slash = if c.kind == CandKind::Folder { "/" } else { "" };
            format!("{name}{slash}")
        }
    }
}

/// Longest prefix every fill shares (whole chars).
pub fn common_prefix(fills: &[&str]) -> String {
    let Some(first) = fills.first() else {
        return String::new();
    };
    let mut end = first.len();
    for f in &fills[1..] {
        end = first[..end]
            .char_indices()
            .zip(f.chars())
            .find(|((_, a), b)| a != b)
            .map_or_else(|| end.min(f.len()), |((i, _), _)| i);
    }
    first[..end].to_string()
}

/// Words of a shell-like line with their byte start; `\ ` stays inside a word. A line that
/// ends in a space has an empty last word at its end (`/run` arguments).
fn words(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            start.get_or_insert(i);
        } else if ch.is_whitespace() {
            if let Some(s) = start.take() {
                out.push((s, &line[s..i]));
            }
        } else {
            start.get_or_insert(i);
        }
    }
    match start {
        Some(s) => out.push((s, &line[s..])),
        None => out.push((line.len(), "")),
    }
    out
}

// ---- words and paths -------------------------------------------------------------------------

/// Characters a shell-like split would read specially; escaped with `\` in a completed word.
const SPECIAL: &str = " \t\"'\\$`;&|()<>*?[]{}#!~";

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, ch) in s.char_indices() {
        // A leading `~` is the user's home on purpose; elsewhere it is a plain character.
        if SPECIAL.contains(ch) && !(ch == '~' && i == 0) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// `p` made absolute against `base`, `~` and `~/…` as `home` (the home of the place the path
/// is on).
fn resolve_from(base: &Path, p: &str, home: Option<PathBuf>) -> PathBuf {
    let expanded = match (p.strip_prefix('~'), home) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => {
            h.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(p),
    };
    crate::workspace::normalize(&base.join(expanded))
}

/// Which entries a path argument offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Dirs,
    /// Folders and `.vr-workspace` files (`/ws open`).
    Workspaces,
}

/// How a completed path word is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    /// The whole rest of a one-argument command, as typed (`/ws add my dir/`).
    Plain,
    /// One word of a shell-like line: special characters escaped, a finished file gets a space.
    Word,
}

/// Path candidates for the typed `word` on `place` (relative to `base`, a folder of `place`):
/// `(fill, label, kind)` where the fill is `lead` + the completed word. Listed through
/// `place`'s own file system only ([`slash::cached_listing`]).
fn path_cands(
    app: &mut App,
    place: PlaceId,
    base: &Path,
    lead: &str,
    word: &str,
    filter: Filter,
    style: Style,
) -> Vec<Cand> {
    let typed = match style {
        Style::Plain => word.to_string(),
        Style::Word => unescape(word),
    };
    let (raw_dir, typed_dir, prefix) = match (word.rfind('/'), typed.rfind('/')) {
        (Some(i), Some(j)) => (&word[..=i], &typed[..=j], &typed[j + 1..]),
        _ => ("", "", typed.as_str()),
    };
    let dir = if typed_dir.is_empty() {
        base.to_path_buf()
    } else {
        resolve_from(base, typed_dir, slash::home_of(app, place))
    };
    let entries = slash::cached_listing(app, place, &dir);
    entries
        .iter()
        .filter(|(name, is_dir)| {
            name.starts_with(prefix)
                && (!name.starts_with('.') || prefix.starts_with('.'))
                && !name.chars().any(safe_text::is_unsafe_char)
                && match filter {
                    Filter::All => true,
                    Filter::Dirs => *is_dir,
                    Filter::Workspaces => {
                        *is_dir || vr_config::is_workspace_file(Path::new(name.as_str()))
                    }
                }
        })
        .take(SHOWN_LIMIT)
        .map(|(name, is_dir)| {
            let slash = if *is_dir { "/" } else { "" };
            let (written, space) = match style {
                Style::Plain => (name.clone(), ""),
                Style::Word => (escape(name), if *is_dir { "" } else { " " }),
            };
            Cand {
                fill: format!("{lead}{raw_dir}{written}{slash}{space}"),
                label: safe_text::sanitize(&format!("{typed_dir}{name}{slash}")),
                kind: if *is_dir {
                    CandKind::Folder
                } else {
                    CandKind::File
                },
            }
        })
        .collect()
}

// ---- sources ---------------------------------------------------------------------------------

/// The candidates for an input, or `None` when the position completes nothing.
struct Found {
    cands: Vec<Cand>,
    back: String,
    in_arg: bool,
}

fn find(app: &mut App, input: &str) -> Option<Found> {
    slash::prepare(app, input);
    let Some((c, arg)) = slash::in_argument(input) else {
        let cands = slash::rows(app, input)
            .into_iter()
            .map(|r| Cand {
                fill: r.fill,
                label: r.title,
                kind: CandKind::Other,
            })
            .collect();
        return Some(Found {
            cands,
            back: input.to_string(),
            in_arg: false,
        });
    };
    let head = &input[..input.len() - arg.len()];
    let found = |cands, back: &str| Found {
        cands,
        back: back.to_string(),
        in_arg: true,
    };
    match (c.name, c.arg) {
        ("run", _) => {
            // The first word is the program; file arguments follow it.
            let ws = words(arg);
            let &(start, word) = ws.last()?;
            if ws.len() < 2 {
                return None;
            }
            // The files of the place the line runs on (USER-13: code picks it).
            let place = slash::arg_place(app, "run");
            let base = slash::place_base(app, place);
            let lead = format!("{head}{}", &arg[..start]);
            let cands = path_cands(app, place, &base, &lead, word, Filter::All, Style::Word);
            Some(found(cands, word))
        }
        (name, ArgKind::Path { dirs, .. }) => {
            let filter = match (dirs, name) {
                (true, _) => Filter::Dirs,
                (false, "ws open") => Filter::Workspaces,
                _ => Filter::All,
            };
            let place = slash::arg_place(app, name);
            let base = slash::place_base(app, place);
            let cands = path_cands(app, place, &base, head, arg, filter, Style::Plain);
            Some(found(cands, arg))
        }
        (_, ArgKind::None | ArgKind::Text) => None,
        _ => {
            let rows = slash::rows(app, input);
            // Nothing to offer: the slash list shows the command itself.
            if rows.len() == 1 && rows[0].title == c.usage() {
                return None;
            }
            let cands = rows
                .into_iter()
                .map(|r| Cand {
                    fill: r.fill,
                    label: r.title,
                    kind: CandKind::Other,
                })
                .collect();
            Some(found(cands, arg))
        }
    }
}

// ---- the palette -----------------------------------------------------------------------------

/// Whether the palette's list currently shows completion candidates.
pub fn list_open(app: &App) -> bool {
    app.palette
        .as_ref()
        .and_then(|p| p.completion.as_ref())
        .is_some_and(|c| matches!(c.phase, Phase::List(_)))
}

/// Tab (`back`: Shift+Tab) in the palette's slash mode.
pub fn tab(app: &mut App, back: bool) {
    let Some(p) = &app.palette else {
        return;
    };
    match p.completion.as_ref().map(|c| c.phase) {
        Some(Phase::List(_)) => return step(app, if back { -1 } else { 1 }),
        Some(Phase::Common) => return open_list(app, back),
        None => {}
    }
    if back {
        return;
    }
    let text = p.input.text().to_string();
    let kind = slash::in_argument(&text).map(|(c, _)| c.arg);
    // A row the user highlighted with the arrows is an explicit choice: Tab takes it.
    if p.moved && !matches!(kind, Some(ArgKind::Text | ArgKind::None)) && take_row(app, &text) {
        return;
    }
    let found = find(app, &text).filter(|f| !f.cands.is_empty());
    let Some(found) = found else {
        return;
    };
    let mut c = Completion {
        cands: found.cands,
        phase: Phase::Common,
        before: text.clone(),
        back: found.back,
        in_arg: found.in_arg,
    };
    match c.cands.len() {
        0 => {}
        1 => {
            let fill = c.cands[0].fill.clone();
            slash::set_input(app, &fill);
        }
        _ => {
            let fills: Vec<&str> = c.cands.iter().map(|x| x.fill.as_str()).collect();
            let common = common_prefix(&fills);
            if common.len() > text.len() && common.starts_with(&text) {
                c.back.push_str(&common[text.len()..]);
                slash::set_input(app, &common);
                c.before = common;
                show_common(app, c);
            } else {
                set(app, c);
                open_list(app, false);
            }
        }
    }
}

/// The highlighted row of the slash list in the input; false when there is none or it is
/// what is typed already.
fn take_row(app: &mut App, text: &str) -> bool {
    let Some(selected) = app.palette.as_ref().map(|p| p.selected) else {
        return false;
    };
    match slash::rows(app, text).get(selected) {
        // The command's own row (nothing listed for what is typed) must not erase the line.
        Some(row) if row.fill != text && !text.starts_with(&row.fill) => {
            let fill = row.fill.clone();
            slash::set_input(app, &fill);
            true
        }
        _ => false,
    }
}

fn set(app: &mut App, c: Completion) {
    if let Some(p) = &mut app.palette {
        p.completion = Some(c);
    }
}

/// The common part is in the input: the row is the command's own while an argument is
/// completed (the candidates are in the detail line).
fn show_common(app: &mut App, c: Completion) {
    if c.in_arg
        && let Some(p) = &app.palette
        && let Some((cmd, _)) = slash::lookup(p.input.text())
    {
        let item = PaletteItem {
            name: "",
            title: cmd.usage(),
            path: None,
            detail: cmd.describe(app.lang()).to_string(),
            keys: String::new(),
            hits: Vec::new(),
        };
        if let Some(p) = &mut app.palette {
            p.items = vec![item];
            p.selected = 0;
            p.top = 0;
        }
    }
    set(app, c);
    app.dirty = true;
}

fn open_list(app: &mut App, back: bool) {
    let Some(p) = &mut app.palette else {
        return;
    };
    let Some(c) = &mut p.completion else {
        return;
    };
    c.before = p.input.text().to_string();
    let i = if back { c.cands.len() - 1 } else { 0 };
    c.phase = Phase::List(i);
    p.items = c
        .cands
        .iter()
        .map(|x| PaletteItem {
            name: "",
            title: x.label.clone(),
            path: None,
            detail: String::new(),
            keys: String::new(),
            hits: Vec::new(),
        })
        .collect();
    p.top = 0;
    show(app, i);
}

/// Selects candidate `i`: the input shows it.
fn show(app: &mut App, i: usize) {
    let Some(p) = &mut app.palette else {
        return;
    };
    let Some(c) = &mut p.completion else {
        return;
    };
    let Some(cand) = c.cands.get(i) else {
        return;
    };
    p.input.set(&cand.fill);
    c.phase = Phase::List(i);
    p.selected = i;
    p.error = None;
    app.dirty = true;
}

/// Tab / Shift+Tab (and the arrows) in the list, wrapping.
pub fn step(app: &mut App, delta: isize) {
    let Some((i, n)) = app.palette.as_ref().and_then(|p| {
        let c = p.completion.as_ref()?;
        match c.phase {
            Phase::List(i) => Some((i, c.cands.len())),
            Phase::Common => None,
        }
    }) else {
        return;
    };
    if n == 0 {
        return;
    }
    let next = (i as isize + delta).rem_euclid(n as isize) as usize;
    show(app, next);
}

/// Selects candidate `i` (a page key or a click moved the list's highlight).
pub fn select(app: &mut App, i: usize) {
    show(app, i);
}

/// Enter in the list: the candidate stays in the input, the list closes, nothing runs.
pub fn take(app: &mut App) {
    if let Some(p) = &mut app.palette {
        p.completion = None;
    }
    palette::refilter(app);
}

/// Esc in the list: the text from before the list, the list closed.
pub fn cancel(app: &mut App) {
    let before = app
        .palette
        .as_mut()
        .and_then(|p| p.completion.take())
        .map(|c| c.before);
    if let Some(text) = before {
        slash::set_input(app, &text);
    }
}

/// Any edit of the input ends the completion.
pub fn clear(app: &mut App) -> bool {
    app.palette
        .as_mut()
        .and_then(|p| p.completion.take())
        .is_some()
}
