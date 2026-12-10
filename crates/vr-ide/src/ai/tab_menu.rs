//! The AI tab's right-click menu (AC-12, AC-13, D14, D15, D63, D65): the tab's usage on top
//! (what `/ai usage` says), its tool's named accounts (never the tool's own config) with the
//! current one marked and each one's last known usage, Remove account…, then Rename / Close.
//! Choosing another account moves the tab there at once, busy or not, through the automatic
//! switch's steps ([`super::switch::to_account`]). Remove account… lists the named accounts;
//! choosing one asks the remove question ([`super::ask_remove_account`]). Drawn by
//! `ui::ai_view::render_menu`; its keys work only while it is open.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::limits;
use crate::time::Zone;
use super::{accounts, switch, usage};
use crate::app::{App, Focus};
/// Cells between an account's name and its usage.
const GAP: usize = 3;
/// The current account's mark.
pub const CURRENT: &str = "● ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A line of the tab's usage, or why there is none.
    Info(String),
    /// A rule between the parts.
    Rule,
    /// One named account of the tab's tool and its last known usage (the tool's own config is
    /// never listed: D63).
    Account {
        name: String,
        current: bool,
        usage: String,
    },
    /// Opens the list of the accounts to remove.
    Remove,
    /// One account of that list.
    RemoveAccount(String),
    Rename,
    Close,
}

impl Row {
    /// Rows the arrows and the pointer stop on.
    pub fn enabled(&self) -> bool {
        match self {
            Row::Account { current, .. } => !current,
            Row::Remove | Row::RemoveAccount(_) | Row::Rename | Row::Close => true,
            Row::Info(_) | Row::Rule => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    /// The session it is for ([`super::AiSession::serial`]): a tab closed or moved meanwhile
    /// is never acted on by mistake.
    pub serial: u64,
    /// The box's title: the tab's account (`claude@work`).
    pub title: String,
    pub rows: Vec<Row>,
    /// Always an enabled row (Rename and Close always are).
    pub selected: usize,
    /// First row drawn: a box cut by a short screen scrolls so `selected` is always drawn
    /// (D58); set by [`Menu::place`].
    pub top: usize,
    /// Pointer cell of the right click.
    pub at: (u16, u16),
    /// Box on screen, borders included, as the last frame placed it.
    pub area: Rect,
}

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

impl Menu {
    /// The width of an account's name column (mark included).
    pub fn name_width(&self) -> usize {
        self.rows
            .iter()
            .filter_map(|r| match r {
                Row::Account { name, .. } => Some(width_of(CURRENT) + width_of(name)),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Width and height of the box, borders included.
    fn size(&self) -> (u16, u16) {
        let names = self.name_width();
        let inner = self
            .rows
            .iter()
            .map(|r| match r {
                Row::Info(t) => width_of(t),
                Row::Rule => 0,
                Row::Account { usage, .. } if usage.is_empty() => names,
                Row::Account { usage, .. } => names + GAP + width_of(usage),
                Row::Remove => width_of(CURRENT) + width_of(REMOVE),
                Row::RemoveAccount(name) => width_of(CURRENT) + width_of(name),
                Row::Rename => width_of(CURRENT) + width_of(RENAME),
                Row::Close => width_of(CURRENT) + width_of(CLOSE),
            })
            .chain([width_of(&self.title) + 2])
            .max()
            .unwrap_or(0);
        // Border and a space on each side.
        let w = u16::try_from(inner + 4).unwrap_or(u16::MAX);
        (w, u16::try_from(self.rows.len() + 2).unwrap_or(u16::MAX))
    }

    /// Rows the box has room for (borders left out).
    pub fn visible(&self) -> usize {
        usize::from(self.area.height.saturating_sub(2))
    }

    /// Just under the pointer's row (the tab bar stays readable), moved left as needed to stay
    /// inside `screen`, cut at its bottom and scrolled so the selected row is drawn (D58).
    pub fn place(&mut self, screen: Rect) {
        let room = (screen.y + screen.height).saturating_sub(self.at.1 + 1);
        if self.size().1 > room && self.rows.contains(&Row::Rule) {
            // A short screen: the rules give way so Close stays (none of them is selectable).
            let chosen = self.rows[self.selected].clone();
            self.rows.retain(|r| *r != Row::Rule);
            self.selected = self.rows.iter().position(|r| *r == chosen).unwrap_or(0);
        }
        let (w, h) = self.size();
        let w = w.min(screen.width);
        let right = screen.x + screen.width;
        let bottom = screen.y + screen.height;
        let x = self.at.0.clamp(screen.x, right.saturating_sub(w));
        let y = (self.at.1 + 1).clamp(screen.y, bottom.saturating_sub(1));
        self.area = Rect::new(x, y, w, h.min(bottom - y));
        let shown = self.visible().max(1);
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + shown {
            self.top = self.selected + 1 - shown;
        }
        self.top = self.top.min(self.rows.len().saturating_sub(shown));
    }

    /// Row index under the screen cell, when it is drawn.
    fn row_at(&self, column: u16, row: u16) -> Option<usize> {
        let a = self.area;
        let inside =
            column > a.x && column + 1 < a.x + a.width && row > a.y && row + 1 < a.y + a.height;
        inside
            .then(|| self.top + usize::from(row - a.y - 1))
            .filter(|&i| i < self.rows.len())
    }

    fn contains(&self, column: u16, row: u16) -> bool {
        let a = self.area;
        column >= a.x && column < a.x + a.width && row >= a.y && row < a.y + a.height
    }

    /// Next enabled row from `selected` in direction `step` (stays when there is none).
    fn step(&mut self, step: isize) {
        let mut i = self.selected as isize;
        loop {
            i += step;
            if i < 0 || i as usize >= self.rows.len() {
                return;
            }
            if self.rows[i as usize].enabled() {
                self.selected = i as usize;
                return;
            }
        }
    }
}

pub const REMOVE: &str = "Remove account…";
pub const RENAME: &str = "Rename…";
pub const CLOSE: &str = "Close";

/// `5h 63% · wk 41%`: an account row's usage, its windows named `names` (the tab's words, in
/// the language in use); the windows not reported are left out.
pub fn short_usage(u: &usage::Usage, names: [&str; 2]) -> Option<String> {
    let parts: Vec<String> = names
        .into_iter()
        .zip([u.five_hour, u.seven_day])
        .filter_map(|(name, w)| w.map(|w| format!("{name} {}%", w.used_percentage.floor() as u32)))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn has_windows(u: &usage::Usage) -> bool {
    u.five_hour.is_some() || u.seven_day.is_some()
}

/// Opens the menu of session `i` with its pointer cell `at`; the tab becomes the active one.
pub fn open(app: &mut App, i: usize, at: (u16, u16)) {
    let Some(s) = app.ai.sessions.get(i) else {
        return;
    };
    let tool = s.tool.clone();
    let now = crate::time::now_secs();
    let zone = Zone::local();
    let mut rows = Vec::new();
    // An SSH workspace runs the agent on the server's own login (D36 Q4): this machine's
    // accounts, their usage and the switch are not listed, nor read (SEC-R19). Decided by the
    // session's own place (S8b), not the window's.
    let remote = !super::session_place(app, s).is_local();
    if remote {
        rows.push(Row::Info(app.t("remote_ai.menu_not_available").to_string()));
    }
    let reports = usage::reports_usage(&tool);
    // The tab's usage: what `/ai usage` says, one window a line.
    if !reports && !remote {
        rows.push(Row::Info(format!("{tool} does not report usage")));
    } else if !remote {
        match s
            .usage
            .as_ref()
            .filter(|u| has_windows(u))
            .map(|u| u.at(now))
        {
            Some(u) => {
                rows.extend(
                    usage::window_texts(&u, now, zone)
                        .into_iter()
                        .map(Row::Info),
                );
                // A reading ten minutes old or more says when it was read (AC-U2).
                if let Some(when) = usage::old_reading(&u, s.usage_at, now, zone) {
                    rows.push(Row::Info(app.tf("welcome.acct_as_of", &[("when", &when)])));
                }
            }
            None => rows.push(Row::Info("no usage reported yet".into())),
        }
    }
    // The tool's named accounts, in the picker's order; never its own config (D63): picking an
    // account runs exactly that account.
    let state = app.state_dir.clone();
    if let Some(state) = state
        .as_deref()
        .filter(|_| !remote && accounts::var_for(&tool).is_some())
    {
        let known = limits::known(app);
        let names = accounts::for_tool(state, &tool);
        if !names.is_empty() {
            rows.push(Row::Rule);
        }
        let any = !names.is_empty();
        for name in names {
            let current = s.account.as_deref() == Some(name.as_str());
            let usage = if !reports {
                String::new()
            } else {
                account_usage(app, s, &name, &known, now, zone)
            };
            rows.push(Row::Account {
                name,
                current,
                usage,
            });
        }
        if any {
            rows.push(Row::Remove);
        }
    }
    rows.push(Row::Rule);
    rows.push(Row::Rename);
    rows.push(Row::Close);
    let selected = rows.iter().position(Row::enabled).unwrap_or(0);
    let mut menu = Menu {
        serial: s.serial,
        title: usage::account_name(&tool, s.account.as_deref()),
        rows,
        selected,
        top: 0,
        at,
        area: Rect::default(),
    };
    // Placed now as the next frame will place it, so a click before that frame hits a row.
    let l = app.layout;
    menu.place(Rect::new(
        0,
        0,
        l.status.x + l.status.width,
        l.ai.y + l.ai.height,
    ));
    app.ai.menu = Some(menu);
    app.ai.active = i;
    app.ai.selection = None;
    super::reveal(app);
}

/// An account's last known usage as it stands now (a window past its reset reads as reset,
/// A6), the newest read of any session of the account (D-WS2-10): the tab's own report for its
/// account unless the shared state (D92, from any window or an earlier run) holds a newer one,
/// else that record, else the last report any tab of this run had on it; with its time once it
/// is older than [`super::usage_sync::OLD_AFTER`] (AC-U2). Else its limit, else that none is known.
fn account_usage(
    app: &App,
    s: &super::AiSession,
    name: &str,
    known: &std::collections::BTreeMap<String, limits::AccountState>,
    now: i64,
    zone: &Zone,
) -> String {
    let key = limits::state_key(&s.tool, Some(name));
    let record = key.as_ref().and_then(|k| known.get(k)?.usage);
    let own = s
        .usage
        .as_ref()
        .filter(|u| s.account.as_deref() == Some(name) && has_windows(u))
        .map(|u| (u.clone(), s.usage_at));
    let from_record = record.map(|l| (l.usage(), Some(l.as_of)));
    let last = match (own, from_record) {
        (Some(o), Some(r)) if r.1 > o.1 && o.1.is_some() => Some(r),
        (Some(o), _) => Some(o),
        (None, Some(r)) => Some(r),
        (None, None) => key
            .as_ref()
            .and_then(|k| app.ai.account_usage.get(k))
            .map(|u| (u.clone(), None)),
    }
    .map(|(u, at)| (u.at(now), at));
    let names = [app.t("tabs.usage_5h"), app.t("tabs.usage_week")];
    if let Some((u, at)) = &last
        && let Some(mut text) = short_usage(u, names)
    {
        // A window that reset since reads 0 % whatever its age; only a reading still in its
        // window carries the time it was read.
        if let Some(when) = usage::old_reading(u, *at, now, zone) {
            text.push_str(&format!(
                " ({})",
                app.tf("welcome.acct_as_of", &[("when", &when)])
            ));
        }
        return text;
    }
    match key.and_then(|k| known.get(&k).copied()) {
        Some(a) if a.limited_until.is_some_and(|t| t > now) => match a.limited_until {
            Some(t) if !a.guessed => format!("limited until {}", usage::reset_clock(t, now, zone)),
            _ => "limited".into(),
        },
        _ => "no usage yet".into(),
    }
}

pub fn close(app: &mut App) {
    if app.ai.menu.take().is_some() {
        app.dirty = true;
    }
}

/// Runs row `i` when it is enabled: the menu closes first (Remove account… replaces it with the
/// list of accounts to remove).
fn choose(app: &mut App, i: usize) {
    let Some(menu) = app.ai.menu.as_ref() else {
        return;
    };
    let Some(row) = menu.rows.get(i).filter(|r| r.enabled()).cloned() else {
        return;
    };
    let (serial, pointer) = (menu.serial, menu.at);
    close(app);
    let Some(at) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
        return;
    };
    match row {
        // D65: at once, busy or not; nothing is asked.
        Row::Account { name, .. } => {
            let now = app.now();
            switch_now(app, at, Some(name), now);
        }
        Row::Remove => open_remove(app, at, pointer),
        Row::RemoveAccount(name) => {
            let tool = app.ai.sessions[at].tool.clone();
            super::ask_remove_account(app, &tool, &name);
        }
        Row::Rename => {
            app.ai.active = at;
            app.run_command("ai.rename", crate::commands::registry::CmdArgs::None);
        }
        Row::Close => super::close_asking(app, at),
        Row::Info(_) | Row::Rule => {}
    }
}

/// The title of the list of accounts to remove.
pub const REMOVE_TITLE: &str = "Remove account";

/// The menu of session `i` becomes the list of its tool's named accounts to remove, in the
/// picker's order, where the menu was. An account a session uses, in this window or another
/// (D17), or whose login runs in a terminal tab, is left out (D-WS2-11, AC-U4): removing it
/// would be refused. With every account left out, one notice says so and no list opens.
fn open_remove(app: &mut App, i: usize, at: (u16, u16)) {
    let tool = app.ai.sessions[i].tool.clone();
    let all = app
        .state_dir
        .as_deref()
        .map(|state| accounts::for_tool(state, &tool))
        .unwrap_or_default();
    if all.is_empty() {
        return;
    }
    // An exited login tab lets go of its account first, as the removal itself does: its hold
    // would leave the account out of the list.
    crate::commands::terminal::release_login_holds(app);
    let names: Vec<String> = all
        .into_iter()
        .filter(|n| super::account_busy(app, n).is_none())
        .collect();
    if names.is_empty() {
        let text = app.tf("ai_switch.remove_all_in_use", &[("tool", &tool)]);
        app.warn(text);
        app.dirty = true;
        return;
    }
    let s = &app.ai.sessions[i];
    let mut menu = Menu {
        serial: s.serial,
        title: REMOVE_TITLE.to_string(),
        rows: names.into_iter().map(Row::RemoveAccount).collect(),
        selected: 0,
        top: 0,
        at,
        area: Rect::default(),
    };
    let l = app.layout;
    menu.place(Rect::new(
        0,
        0,
        l.status.x + l.status.width,
        l.ai.y + l.ai.height,
    ));
    app.ai.menu = Some(menu);
    app.dirty = true;
}

fn switch_now(app: &mut App, i: usize, to: Option<String>, now: Instant) {
    if let Err(e) = switch::to_account(app, i, to, now) {
        app.error(format!("AI: {e}"));
    }
    app.dirty = true;
}

/// Keys while the menu is open: Up/Down/Home/End move over the rows that can be chosen, Enter
/// runs one, Esc closes. Any other key closes the menu and is handled as usual (false).
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if app.ai.menu.is_none() {
        return false;
    }
    if app.focus != Focus::Ai || !app.ai.visible || !key.modifiers.is_empty() {
        close(app);
        return false;
    }
    let Some(menu) = &mut app.ai.menu else {
        return false;
    };
    app.dirty = true;
    match key.code {
        KeyCode::Up => menu.step(-1),
        KeyCode::Down => menu.step(1),
        KeyCode::Home => menu.selected = menu.rows.iter().position(Row::enabled).unwrap_or(0),
        KeyCode::End => menu.selected = menu.rows.iter().rposition(Row::enabled).unwrap_or(0),
        // A held Enter never chooses.
        KeyCode::Enter if key.kind == KeyEventKind::Repeat => {}
        KeyCode::Enter => {
            let i = menu.selected;
            choose(app, i);
        }
        KeyCode::Esc => close(app),
        _ => {
            close(app);
            return false;
        }
    }
    true
}

/// Mouse while the menu is open; true when the event is used up. Motion highlights a row that
/// can be chosen, a left press runs it; a press outside closes the menu and does nothing else,
/// except a right press on the AI tab bar, which goes on to open the menu there (false).
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    let Some(menu) = &mut app.ai.menu else {
        return false;
    };
    let on = menu.row_at(ev.column, ev.row);
    match ev.kind {
        MouseEventKind::Moved => {
            if let Some(i) = on
                && menu.rows[i].enabled()
                && menu.selected != i
            {
                menu.selected = i;
                app.dirty = true;
            }
        }
        MouseEventKind::Down(button) if !menu.contains(ev.column, ev.row) => {
            close(app);
            let a = app.layout.ai;
            let on_bar = ev.row == a.y && ev.column >= a.x && ev.column < a.x + a.width;
            return !(button == MouseButton::Right && on_bar);
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some(i) = on {
                choose(app, i);
            }
        }
        _ => {}
    }
    true
}

#[cfg(test)]
#[path = "tab_menu_remove_tests.rs"]
mod remove_tests;
