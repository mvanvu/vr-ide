//! The explorer's right-click menu (T23, D262): the explorer key actions for the row under
//! the pointer. An item only runs the `explorer.*` command its key runs, on the row the
//! right click selected, so the menu and the keys can never act differently. Drawn by
//! `ui::explorer_menu`.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::text::Span;
use vr_fs::{NodeKind, SymlinkTarget};

use super::explorer::Row;
use super::explorer_ssh::{SshRequest, SshRowKind};
use super::file::OPEN_AS_TEXT;
use super::registry::CmdArgs;
use crate::app::App;
use crate::ssh_conn::model::{ConnId, SshAction, TermId};

/// Cells between the longest label and the key column.
const KEY_GAP: u16 = 3;

/// What an item does when chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    /// Runs the `explorer.*` command its key runs.
    Command(&'static str),
    /// Opens the row's SVG in the editor instead of as a picture.
    OpenAsText,
    /// Add Folder (a root row) or Add Workspace (the WORKSPACES header): the folder picker.
    AddRoot,
    /// A root row's Remove Folder.
    RemoveRoot,
    /// An action of a saved connection: a request to the owner of the SSH section.
    Ssh(SshAction, ConnId),
    /// Add Connection: a request for the add form.
    AddConnection,
    /// An action of a terminal tab's menu (AC-TM6).
    Terminal(TermAction, TermId),
}

/// The items of a terminal tab's right-click menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermAction {
    Rename,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: &'static str,
    pub action: MenuAction,
    /// The command's key as the keymap has it (empty when unbound).
    pub key: String,
    /// False: drawn dimmed, skipped by the arrows, a click does nothing.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<Item>,
    /// Highlighted item; always an enabled one when any is.
    pub selected: usize,
    /// Pointer cell of the right click (the menu's preferred top-left corner).
    pub at: (u16, u16),
    /// Box on screen, borders included: placed at open and again each frame (same result
    /// for the same screen), so clicks hit what is drawn.
    pub area: Rect,
}

impl Menu {
    /// Width and height of the box, borders included.
    fn size(&self) -> (u16, u16) {
        let w = |s: &str| Span::raw(s).width() as u16;
        let label = self.items.iter().map(|i| w(i.label)).max().unwrap_or(0);
        let key = self.items.iter().map(|i| w(&i.key)).max().unwrap_or(0);
        // Border, a space, label, gap, key, a space, border.
        (label + KEY_GAP + key + 4, self.items.len() as u16 + 2)
    }

    /// Places the box just under the pointer's row (that row stays readable), or just above
    /// it when there is no room below; moved left / up as needed to stay inside `screen`.
    pub fn place(&mut self, screen: Rect) {
        let (w, h) = self.size();
        let (w, h) = (w.min(screen.width), h.min(screen.height));
        let right = screen.x + screen.width;
        let bottom = screen.y + screen.height;
        let (col, row) = self.at;
        let x = col.clamp(screen.x, right - w);
        let y = if row + 1 + h <= bottom {
            row + 1
        } else if row >= screen.y + h {
            row - h
        } else {
            bottom - h
        };
        self.area = Rect::new(x, y.max(screen.y), w, h);
    }

    /// Item index under the screen cell, when it is drawn.
    fn item_at(&self, column: u16, row: u16) -> Option<usize> {
        let a = self.area;
        let inside =
            column > a.x && column + 1 < a.x + a.width && row > a.y && row + 1 < a.y + a.height;
        inside.then(|| usize::from(row - a.y - 1))
    }

    /// An enabled item is under the cell.
    pub(crate) fn click_target(&self, column: u16, row: u16) -> bool {
        self.item_at(column, row)
            .and_then(|i| self.items.get(i))
            .is_some_and(|i| i.enabled)
    }

    /// A terminal tab's menu: it belongs to the tab bars, not to the explorer, so it stays
    /// open whatever has the focus and whether the explorer is shown.
    pub fn is_terminal(&self) -> bool {
        self.items
            .iter()
            .any(|i| matches!(i.action, MenuAction::Terminal(..)))
    }

    fn contains(&self, column: u16, row: u16) -> bool {
        let a = self.area;
        column >= a.x && column < a.x + a.width && row >= a.y && row < a.y + a.height
    }

    /// Next enabled item from `selected` in direction `step` (stays when there is none).
    fn step(&mut self, step: isize) {
        let mut i = self.selected as isize;
        loop {
            i += step;
            if i < 0 || i as usize >= self.items.len() {
                return;
            }
            if self.items[i as usize].enabled {
                self.selected = i as usize;
                return;
            }
        }
    }
}

/// The screen as the last frame laid it out (the status row spans its whole width and is
/// its last row).
fn screen(app: &App) -> Rect {
    let l = app.layout;
    let width = [l.status, l.explorer, l.editor, l.tabs, l.terminal]
        .iter()
        .map(|r| r.x + r.width)
        .max()
        .unwrap_or(0);
    let height = [l.status, l.explorer, l.editor, l.notice, l.terminal]
        .iter()
        .map(|r| r.y + r.height)
        .max()
        .unwrap_or(0);
    Rect::new(0, 0, width, height)
}

/// Opens the menu at the pointer cell for the explorer's current row and selection (the
/// caller selected them). Actions the target refuses are dimmed: the root row is never
/// renamed, copied, cut or deleted; Paste needs something copied or cut.
pub fn open(app: &mut App, column: u16, row: u16) {
    if let Some(kind) = app.explorer.current().and_then(|r| r.ssh.clone()) {
        match kind {
            SshRowKind::WorkspacesHeader | SshRowKind::WorkspacesAdd => {
                open_add_workspace(app, column, row);
            }
            SshRowKind::Header | SshRowKind::AddRow => open_add(app, column, row),
            SshRowKind::Connection(id) | SshRowKind::Status(id) => {
                open_ssh(app, id, false, column, row);
            }
            SshRowKind::StoreError | SshRowKind::FolderError => {}
        }
        return;
    }
    let ex = &app.explorer;
    // Every file command acts on the row's own place; the rows of a disconnected section
    // (its folder names only) take none, so they are dimmed there.
    let row_place = ex.cursor_place();
    let here = row_place == ex.place;
    let live = here || ex.section(row_place).is_some_and(|s| s.live);
    let rename = live && ex.current().is_some_and(|r| r.depth > 0);
    let (paths, _) = super::explorer::targets(app);
    let paste = live && !ex.copied.is_empty();
    // A root row of the window's own tree adds one more root; with several roots it also
    // takes that root out of the workspace (W-2); the last root stays (D241), so one root never
    // offers it. Only the window's own roots: a section's folders are its place's.
    let own_root = here && ex.current().is_some_and(|r| r.depth == 0);
    let remove_root = own_root && ex.is_multi();
    let common = [
        (app.t("explorer.menu_new"), "explorer.new"),
        (app.t("explorer.menu_rename"), "explorer.rename"),
        (app.t("explorer.menu_copy"), "explorer.copy"),
        (app.t("explorer.menu_cut"), "explorer.cut"),
        (app.t("explorer.menu_paste"), "explorer.paste"),
        (app.t("explorer.menu_delete"), "explorer.delete"),
    ];
    let mut items: Vec<Item> = common
        .iter()
        .map(|&(label, command)| Item {
            label,
            action: MenuAction::Command(command),
            key: app.display_key(command).unwrap_or_default(),
            enabled: match command {
                "explorer.new" => live,
                "explorer.rename" => rename,
                "explorer.paste" => paste,
                "explorer.copy" | "explorer.cut" => !paths.is_empty(),
                _ => live && !paths.is_empty(),
            },
        })
        .collect();
    // D328: a root or a folder (not a file) can be searched / replaced in.
    if super::explorer::folder_under_cursor(app).is_some() {
        // Items of a folder or root row (D328), after the common ones.
        let folder = [
            (
                app.t("explorer.menu_search_folder"),
                "explorer.search_folder",
            ),
            (
                app.t("explorer.menu_replace_folder"),
                "explorer.replace_folder",
            ),
        ];
        for (label, command) in folder {
            items.push(Item {
                label,
                action: MenuAction::Command(command),
                key: app.display_key(command).unwrap_or_default(),
                // Replace in Folder is local only for now (place table): dimmed on a server
                // folder (a row of an SSH section).
                enabled: !(!row_place.is_local() && command == "explorer.replace_folder"),
            });
        }
    }
    if app.explorer.current().is_some_and(is_svg) {
        items.push(Item {
            label: app.cmd_title(&OPEN_AS_TEXT),
            action: MenuAction::OpenAsText,
            // The command's key acts on the active tab, not on this row.
            key: String::new(),
            enabled: live,
        });
    }
    let root_items = [
        (
            app.t("explorer.menu_add_folder"),
            MenuAction::AddRoot,
            own_root,
        ),
        // A root row of a workspace with several roots (W-2): files on disk are never touched.
        (
            app.t("explorer.menu_remove_folder"),
            MenuAction::RemoveRoot,
            remove_root,
        ),
    ];
    for (label, a, shown) in root_items {
        if shown {
            items.push(Item {
                label,
                action: a,
                key: String::new(),
                enabled: true,
            });
        }
    }
    show(app, items, column, row);
}

/// A row Enter would open as an SVG's picture; a server's link is never followed.
fn is_svg(row: &Row) -> bool {
    let file = matches!(
        row.kind,
        NodeKind::File | NodeKind::Symlink(SymlinkTarget::File)
    );
    file && !row.link && !row.header && !row.reading && crate::media::svg_name(&row.path)
}

/// Puts the menu of `items` at the pointer cell (the first enabled item highlighted).
fn show(app: &mut App, items: Vec<Item>, column: u16, row: u16) {
    let selected = items.iter().position(|i| i.enabled).unwrap_or(0);
    let mut menu = Menu {
        items,
        selected,
        at: (column, row),
        area: Rect::default(),
    };
    menu.place(screen(app));
    app.explorer.menu = Some(menu);
    // Enter right after the menu appears was typed for something else (as for dialogs).
    app.modal_since = Some(app.now());
    app.dirty = true;
}

pub fn close(app: &mut App) {
    if app.explorer.menu.take().is_some() {
        app.dirty = true;
    }
}

/// Runs item `i` when it is enabled: the menu closes, then its command runs as its key would.
fn choose(app: &mut App, i: usize) {
    let Some(item) = app.explorer.menu.as_ref().and_then(|m| m.items.get(i)) else {
        return;
    };
    if !item.enabled {
        return;
    }
    let action = item.action;
    close(app);
    match action {
        MenuAction::Command(command) => {
            app.run_command(command, CmdArgs::None);
        }
        MenuAction::OpenAsText => {
            let row = app.explorer.current().filter(|r| is_svg(r));
            if let Some((place, path)) = row.map(|r| (r.place, r.path.clone())) {
                super::file::open_as_text(app, place, path, false);
            }
        }
        MenuAction::AddRoot => app.add_workspace_action(),
        MenuAction::RemoveRoot => remove_root(app),
        MenuAction::Ssh(a, id) => app.explorer.ssh_requests.push(SshRequest::Do(a, id)),
        MenuAction::AddConnection => app.explorer.ssh_requests.push(SshRequest::Add),
        MenuAction::Terminal(TermAction::Rename, id) => super::terminal::start_rename(app, id),
        MenuAction::Terminal(TermAction::Close, id) => super::terminal::close_asking(app, id),
    }
    app.dirty = true;
}

/// Keys while the menu is open: Up/Down/Home/End move over the enabled items, Enter runs
/// one, Esc closes. Any other key closes the menu and is handled as usual (false), so an
/// explorer key pressed instead of choosing still does its job.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    let Some(menu) = &mut app.explorer.menu else {
        return false;
    };
    if !key.modifiers.is_empty() {
        close(app);
        return false;
    }
    app.dirty = true;
    match key.code {
        KeyCode::Up => menu.step(-1),
        KeyCode::Down => menu.step(1),
        KeyCode::Home => {
            menu.selected = menu.items.iter().position(|i| i.enabled).unwrap_or(0);
        }
        KeyCode::End => {
            menu.selected = menu.items.iter().rposition(|i| i.enabled).unwrap_or(0);
        }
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

/// Mouse while the menu is open; true when the event is used up. Pointer motion highlights
/// an enabled item, a left press runs one (a dimmed one does nothing). A press outside
/// closes the menu and does nothing else, except a right press in the explorer, which goes
/// on to open the menu there (false).
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    let Some(menu) = &mut app.explorer.menu else {
        return false;
    };
    let on = menu.item_at(ev.column, ev.row);
    match ev.kind {
        MouseEventKind::Moved => {
            if let Some(i) = on
                && menu.items[i].enabled
                && menu.selected != i
            {
                menu.selected = i;
                app.dirty = true;
            }
        }
        MouseEventKind::Down(button) if !menu.contains(ev.column, ev.row) => {
            close(app);
            let a = app.explorer.area;
            let in_explorer = ev.column >= a.x
                && ev.column < a.x + a.width
                && ev.row >= a.y
                && ev.row < a.y + a.height;
            return !(button == MouseButton::Right && in_explorer);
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

/// The menu of terminal `id`'s tab, in the panel's tab bar or the editor strip (AC-TM6):
/// Rename, then Close.
pub fn open_terminal(app: &mut App, id: TermId, column: u16, row: u16) {
    let item = |label: &'static str, a: TermAction| Item {
        label,
        action: MenuAction::Terminal(a, id),
        key: String::new(),
        enabled: true,
    };
    let items = vec![
        item(app.t("terminal.menu_rename"), TermAction::Rename),
        item(app.t("terminal.menu_close"), TermAction::Close),
    ];
    show(app, items, column, row);
}

/// The menu of the SSH header and the add row: Add Connection… (dimmed while the store file
/// is refused).
fn open_add(app: &mut App, column: u16, row: u16) {
    let refused = app
        .explorer
        .ssh
        .as_ref()
        .is_some_and(|v| v.store_refused.is_some());
    let items = vec![Item {
        label: app.t("ssh_conn.menu_add"),
        action: MenuAction::AddConnection,
        key: String::new(),
        enabled: !refused,
    }];
    show(app, items, column, row);
}

/// The menu of the WORKSPACES header and add row: Add Workspace… (the folder picker the
/// welcome button opens), dimmed where this disk's folders cannot be picked (a remote window).
fn open_add_workspace(app: &mut App, column: u16, row: u16) {
    let items = vec![Item {
        label: app.t("explorer.menu_add_workspace"),
        action: MenuAction::AddRoot,
        key: String::new(),
        enabled: !app.explorer.is_remote(),
    }];
    show(app, items, column, row);
}

/// The menu of a saved connection's row (fixed order, UI spec S1): the state's main action,
/// New Terminal when connected, Edit…, Details… in an error state, Remove…. `enter`: opened
/// with Enter, so the item Enter highlights for the state is the selected one.
pub fn open_ssh(app: &mut App, id: ConnId, enter: bool, column: u16, row: u16) {
    use super::explorer_ssh::plan;
    let Some(state) = app
        .explorer
        .ssh
        .as_ref()
        .and_then(|v| v.conns.iter().find(|c| c.id == id))
        .map(|c| (c.state.clone(), c.place.is_some()))
    else {
        return;
    };
    let (state, keeps_place) = state;
    let p = plan(&state);
    let connected = matches!(state, crate::ssh_conn::model::ConnState::Connected { .. });
    let item = |label: &'static str, a: SshAction, enabled: bool| Item {
        label,
        action: MenuAction::Ssh(a, id),
        key: String::new(),
        enabled,
    };
    let first_label = match p.first {
        SshAction::Stop => app.t("ssh_conn.menu_stop"),
        SshAction::Disconnect => app.t("ssh_conn.menu_disconnect"),
        SshAction::Retry => app.t("ssh_conn.menu_retry"),
        _ => app.t("ssh_conn.menu_connect"),
    };
    let mut items = vec![item(first_label, p.first, p.first_enabled)];
    // A failed row that keeps its place and tabs can still be ended (AC-9).
    if keeps_place && matches!(state, crate::ssh_conn::model::ConnState::Failed { .. }) {
        items.push(item(
            app.t("ssh_conn.menu_disconnect"),
            SshAction::Disconnect,
            true,
        ));
    }
    items.extend([
        item(
            app.t("ssh_conn.menu_new_terminal"),
            SshAction::NewTerminal,
            connected,
        ),
        item(app.t("ssh_conn.menu_edit"), SshAction::Edit, true),
    ]);
    if p.details {
        items.push(item(
            app.t("ssh_conn.menu_details"),
            SshAction::Details,
            true,
        ));
    }
    items.push(item(app.t("ssh_conn.menu_remove"), SshAction::Remove, true));
    let wanted = enter.then(|| {
        items
            .iter()
            .position(|i| i.enabled && i.action == MenuAction::Ssh(p.enter, id))
    });
    show(app, items, column, row);
    if let Some(Some(i)) = wanted
        && let Some(m) = &mut app.explorer.menu
    {
        m.selected = i;
    }
}

/// The root under the explorer cursor leaves the workspace; nothing on disk is touched and no
/// tab closes (W-1). Only a row of the window's own tree names one of its roots: a folder row
/// of another place's section is refused with one notice naming that place, so a server folder
/// never removes the local root of the same path (SEC-S2).
pub(crate) fn remove_root(app: &mut App) {
    let Some(r) = app.explorer.current().filter(|r| r.depth == 0).cloned() else {
        return;
    };
    if r.place != app.explorer.place {
        super::explorer::refuse_other_place(app, r.place);
        return;
    }
    let Some(id) = app
        .workspace
        .roots()
        .iter()
        .find(|root| root.local_path() == Some(r.path.as_path()))
        .map(|root| root.id)
    else {
        return;
    };
    match app.remove_root(id) {
        Ok(root) => app.info(app.tf("ws.removed", &[("name", &root.name)])),
        Err(e) => app.warn(e.message(app.lang())),
    }
}
