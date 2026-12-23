//! The recent workspaces the welcome screen lists: the recent-workspaces list without the older,
//! smaller versions of a listed entry, the open one marked, each opened by a click. The entries
//! are looked up on disk off the UI thread, so a missing folder is marked without a frame waiting
//! for it. Code decides every action (USER-13); the list is shown only in a window whose own
//! folders are this disk's (SEC-R8).

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use vr_config::RecentWorkspace;

use crate::app::App;
use crate::commands::explorer_ssh::{SshRequest, plan};
use crate::ssh_conn::model::{ConnId, ConnState, SshAction};
use crate::ssh_conn::store::DEFAULT_PORT;
use crate::workspace::Workspace;

/// One recent workspace as its welcome row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsEntry {
    pub entry: RecentWorkspace,
    /// The workspace file's stem, else the folder name; several folders: the first one's name
    /// and `+n` for the others.
    pub name: String,
    /// The workspace file or the folder, `~` for the home folder; for several folders their
    /// count, then the folders that tell it apart from a line that would read the same.
    pub detail: String,
    /// It is the open workspace.
    pub current: bool,
    /// Its file or one of its folders is gone (known from the last check of the list).
    pub missing: bool,
}

/// What the welcome screen lists, in recent-list order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WsView {
    pub entries: Vec<WsEntry>,
}

/// `path` with the home folder shown as `~`.
fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn base_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The name and detail of an entry's row.
fn describe(app: &App, e: &RecentWorkspace, home: Option<&Path>) -> (String, String) {
    match (&e.file, e.roots.as_slice()) {
        (Some(f), _) => {
            let name = f
                .file_stem()
                .map_or_else(|| base_name(f), |s| s.to_string_lossy().into_owned());
            (name, tilde(f, home))
        }
        (None, [one]) => (base_name(one), tilde(one, home)),
        (None, many) => {
            let first = many.first().map(|p| base_name(p)).unwrap_or_default();
            let name = Workspace::folders_label(&first, many.len());
            (name, app.tf("welcome.folders", &[("n", &many.len())]))
        }
    }
}

/// Whether the list leaves `e` out: it has no file, is not the open workspace and all its
/// folders are in a newer entry that has none missing.
fn superseded(
    e: &RecentWorkspace,
    newer: &[RecentWorkspace],
    open: Option<&RecentWorkspace>,
    missing: &[RecentWorkspace],
) -> bool {
    e.file.is_none()
        && !open.is_some_and(|o| o.same(e))
        && newer
            .iter()
            .any(|o| !missing.contains(o) && e.roots.iter().all(|r| o.roots.contains(r)))
}

/// Gives lines of several folders that read the same a detail naming, for each, folders the
/// others do not all have (the rarest first).
fn tell_apart(entries: &mut [WsEntry], home: Option<&Path>) {
    let mut marks: Vec<(usize, String)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if e.entry.file.is_some() || e.entry.roots.len() < 2 {
            continue;
        }
        let mut others: Vec<&[PathBuf]> = entries
            .iter()
            .enumerate()
            .filter(|(j, o)| {
                *j != i && o.entry.file.is_none() && o.name == e.name && o.detail == e.detail
            })
            .map(|(_, o)| o.entry.roots.as_slice())
            .collect();
        let mut roots: Vec<&PathBuf> = e.entry.roots.iter().collect();
        roots.sort_by_key(|r| others.iter().filter(|o| o.contains(r)).count());
        let mut mark = String::new();
        for r in roots {
            let before = others.len();
            others.retain(|o| o.contains(r));
            if others.len() < before {
                mark.push_str(" · ");
                mark.push_str(&tilde(r, home));
            }
            if others.is_empty() {
                break;
            }
        }
        marks.push((i, mark));
    }
    for (i, mark) in marks {
        entries[i].detail.push_str(&mark);
    }
}

/// The list as the app's state has it; empty in a window whose own folders are on a server
/// (recent workspaces are this disk's).
pub fn view(app: &App) -> WsView {
    if !app.explorer.place.is_local() {
        return WsView::default();
    }
    let home = crate::session::home_dir();
    let open = open_entry_of(app);
    let missing = &app.ws_sync.missing;
    let all = &app.recent_workspaces.entries;
    let mut entries: Vec<WsEntry> = all
        .iter()
        .enumerate()
        .filter(|&(i, e)| !superseded(e, &all[..i], open.as_ref(), missing))
        .map(|(_, e)| {
            let (name, detail) = describe(app, e, home.as_deref());
            WsEntry {
                entry: e.clone(),
                name,
                detail,
                current: open.as_ref().is_some_and(|o| o.same(e)),
                missing: missing.iter().any(|m| m == e),
            }
        })
        .collect();
    tell_apart(&mut entries, home.as_deref());
    WsView { entries }
}

fn open_entry_of(app: &App) -> Option<RecentWorkspace> {
    (!app.workspace.is_empty()).then(|| app.workspace.recent_entry())
}

/// What the list was last built from, and the off-thread check of its entries on disk.
#[derive(Debug, Default)]
pub struct WsSync {
    /// The inputs of the view last built (`None`: none yet).
    key: Option<WsKey>,
    /// The entries the last finished check found missing.
    missing: Vec<RecentWorkspace>,
    /// The recent list the running or last check was started for.
    checked: Vec<RecentWorkspace>,
    /// The answer of the running check.
    rx: Option<std::sync::mpsc::Receiver<Vec<RecentWorkspace>>>,
    /// The look at one entry marked missing, started by a click on it.
    recheck: Option<Recheck>,
}

/// The off-thread look at one entry a user asked to open although it was marked missing.
#[derive(Debug)]
struct Recheck {
    entry: RecentWorkspace,
    name: String,
    /// Whether the entry is still missing.
    rx: std::sync::mpsc::Receiver<bool>,
}

impl WsSync {
    /// Whether a check of the entries is still running.
    pub fn checking(&self) -> bool {
        self.rx.is_some()
    }

    /// Whether the look at one entry the user asked to open is still running.
    pub fn rechecking(&self) -> bool {
        self.recheck.is_some()
    }

    /// Test seam: a running check whose thread ended without an answer, for `checked`.
    #[cfg(test)]
    pub fn fake_dead_check(&mut self, checked: Vec<RecentWorkspace>) {
        let (_tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        self.checked = checked;
    }

    /// Test seam: the list the last check was started for.
    #[cfg(test)]
    pub fn checked_len(&self) -> usize {
        self.checked.len()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct WsKey {
    recent: Vec<RecentWorkspace>,
    open: Option<RecentWorkspace>,
    lang: crate::i18n::Lang,
}

/// Whether an entry's file, or any of its folders, is gone.
fn is_missing(e: &RecentWorkspace) -> bool {
    match &e.file {
        // place: guarded (recent workspaces are this disk's; the list is shown only in a local window)
        Some(f) => std::fs::metadata(f).is_err(),
        None => e
            .roots
            .iter()
            // place: guarded (same: this disk's recent folders)
            .any(|r| !std::fs::metadata(r).is_ok_and(|m| m.is_dir())),
    }
}

/// Brings the list in step with the recent list and the open workspace. The view is built
/// only when one of its inputs changed (not on every tick), and the entries are looked up on
/// disk off the UI thread only when the list itself changed.
pub fn sync(app: &mut App) {
    if !app.explorer.place.is_local() {
        app.ws_sync = WsSync::default();
        app.ws_list = WsView::default();
        return;
    }
    let mut changed = false;
    if finish_recheck(app) {
        changed = true;
    }
    if let Some(rx) = &app.ws_sync.rx {
        match rx.try_recv() {
            Ok(missing) => {
                app.ws_sync.missing = missing;
                app.ws_sync.rx = None;
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The check died without an answer: the list counts as not checked.
                app.ws_sync.rx = None;
                app.ws_sync.checked = Vec::new();
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    let open = open_entry_of(app);
    let same_inputs = app.ws_sync.key.as_ref().is_some_and(|k| {
        k.recent == app.recent_workspaces.entries && k.open == open && k.lang == app.lang()
    });
    if same_inputs && !changed {
        return;
    }
    if app.ws_sync.checked != app.recent_workspaces.entries {
        let list = app.recent_workspaces.entries.clone();
        app.ws_sync.checked = list.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        app.ws_sync.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(list.into_iter().filter(is_missing).collect());
        });
    }
    app.ws_sync.key = Some(WsKey {
        recent: app.recent_workspaces.entries.clone(),
        open,
        lang: app.lang(),
    });
    let v = view(app);
    if app.ws_list != v {
        show(app, v);
        app.dirty = true;
    }
}

/// Takes `v` as the shown list. The keyboard selection stays on its workspace or host line
/// when lines above it come or go.
fn show(app: &mut App, v: WsView) {
    if let Some(sel) = app.welcome_sel {
        let old = &app.ws_list.entries;
        app.welcome_sel = match old.get(sel) {
            Some(e) => (v.entries.iter())
                .position(|n| n.entry.same(&e.entry))
                .or(Some(sel)),
            None => Some(sel - old.len() + v.entries.len()),
        };
    }
    app.ws_list = v;
}

/// A click on a recent workspace's line: opens `entry` in place of the open workspace
/// (terminals, then unsaved files, ask first); the open one is only named in a notice, nothing
/// closes. The entry is carried by the click, so a recent list that changed since the draw
/// opens what was drawn, or nothing.
pub fn open(app: &mut App, entry: &RecentWorkspace) {
    let Some(e) = app
        .ws_list
        .entries
        .iter()
        .find(|e| e.entry.same(entry))
        .cloned()
    else {
        return;
    };
    if e.current {
        app.info(app.tf(
            "ws.already_open",
            &[("label", &app.workspace.short_label())],
        ));
        return;
    }
    if e.missing {
        // The mark is from the last check: look at this one entry again, off the UI thread;
        // `finish_recheck` opens it or says it is missing when the answer comes.
        if app.ws_sync.recheck.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let entry = e.entry.clone();
            let looked = entry.clone();
            std::thread::spawn(move || {
                let _ = tx.send(is_missing(&looked));
            });
            app.ws_sync.recheck = Some(Recheck {
                entry,
                name: e.name.clone(),
                rx,
            });
        }
        return;
    }
    open_checked(app, &e.entry);
    app.dirty = true;
}

fn open_checked(app: &mut App, entry: &RecentWorkspace) {
    if let Err(msg) = open_entry(app, entry) {
        app.warn(app.tf("ws.error", &[("error", &msg)]));
    }
}

/// Takes the answer of the one-entry look started by `open`, if it has come: a folder that
/// is back opens and ends its missing notice, otherwise the missing notice shows. Returns
/// whether it finished.
fn finish_recheck(app: &mut App) -> bool {
    let Some(r) = &app.ws_sync.recheck else {
        return false;
    };
    let missing = match r.rx.try_recv() {
        Ok(m) => m,
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        // The look died without an answer: treated as missing, a new click looks again.
        Err(std::sync::mpsc::TryRecvError::Disconnected) => true,
    };
    let Some(r) = app.ws_sync.recheck.take() else {
        return false;
    };
    let gone = app.tf("ws.missing_open", &[("name", &r.name)]);
    if missing {
        app.warn(gone);
        return true;
    }
    app.ws_sync.missing.retain(|m| m != &r.entry);
    // The restored folder ends the notice that it was missing.
    app.notices.retain(|n| n.text != gone);
    let v = view(app);
    show(app, v);
    open_checked(app, &r.entry);
    app.dirty = true;
    true
}

/// Opens a recent-list entry in place of the open workspace; its file or folders are read off
/// the UI thread.
pub fn open_entry(app: &mut App, entry: &RecentWorkspace) -> Result<(), String> {
    let lang = app.lang();
    app.open_workspace_from(entry.file.clone(), entry.roots.clone())
        .map_err(|e| e.message(lang))
}

/// One saved SSH host as its welcome line shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshEntry {
    pub id: ConnId,
    pub name: String,
    /// `user@host`, with `:port` when it is not the default one; empty when it only repeats the
    /// name.
    pub detail: String,
    /// The connection is up.
    pub connected: bool,
    /// What a click on the line does; `None` while the connection is busy or up.
    pub click: Option<SshAction>,
}

/// `user@host:port` as the line shows it: the user and the port only when there are some.
pub fn host_text(user: Option<&str>, host: &str, port: u16) -> String {
    let at = user.map_or_else(|| host.to_string(), |u| format!("{u}@{host}"));
    if port == DEFAULT_PORT {
        at
    } else {
        format!("{at}:{port}")
    }
}

/// The saved hosts as the explorer's SSH section has them (the one record of saved
/// connections, in its order); empty while the store is refused.
pub fn ssh_entries(app: &App) -> Vec<SshEntry> {
    let Some(view) = &app.explorer.ssh else {
        return Vec::new();
    };
    view.conns
        .iter()
        .map(|c| {
            let port = (app.ssh.registry.list().iter())
                .find(|v| v.entry.id == c.id)
                .map_or(DEFAULT_PORT, |v| v.shown().port);
            let detail = host_text(c.user.as_deref(), &c.host, port);
            SshEntry {
                id: c.id,
                name: c.name.clone(),
                detail: if detail == c.name {
                    String::new()
                } else {
                    detail
                },
                connected: matches!(c.state, ConnState::Connected { .. }),
                click: plan(&c.state).click,
            }
        })
        .collect()
}

/// Lines the keyboard can reach: the recent workspaces, then the saved hosts, each list only
/// while the last draw showed it (a section dropped for lack of rows is not reachable).
fn reachable_lines(app: &App) -> usize {
    let (ws_drawn, ssh_drawn) = app.welcome_drawn.get();
    let ws = app.ws_list.entries.len();
    if ws > 0 && !ws_drawn {
        return 0;
    }
    let ssh = if ssh_drawn { ssh_entries(app).len() } else { 0 };
    ws + ssh
}

/// All lines of the list, as the draw numbers them.
fn line_count(app: &App) -> usize {
    app.ws_list.entries.len() + ssh_entries(app).len()
}

/// The selected line, kept inside a list that may have shrunk.
pub fn selection(app: &App) -> Option<usize> {
    let n = line_count(app);
    app.welcome_sel.filter(|_| n > 0).map(|i| i.min(n - 1))
}

/// Up / down move the selection through the workspace lines then the host lines, Enter opens
/// the selected one. Only while the welcome has the keys (no modifier, editor focus, nothing
/// else bound to the key in the keymap, and only the lines the last draw showed); returns whether
/// the key was used.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    use crate::app::Focus;
    if app.focus != Focus::Editor || !crate::ui::welcome::visible(app) {
        return false;
    }
    if !key.modifiers.is_empty() {
        return false;
    }
    let bound = crate::event_loop::chord_from_key(key, app.keyboard_enhanced).is_some_and(|c| {
        (app.keymap)
            .command_for_in(app.focus.context(), &c)
            .is_some()
    });
    if bound {
        return false;
    }
    let n = reachable_lines(app);
    if n == 0 {
        return false;
    }
    let cur = app.welcome_sel.map(|i| i.min(n - 1));
    match key.code {
        KeyCode::Down => app.welcome_sel = Some(cur.map_or(0, |i| (i + 1).min(n - 1))),
        KeyCode::Up => app.welcome_sel = Some(cur.map_or(n - 1, |i| i.saturating_sub(1))),
        KeyCode::Enter => {
            let Some(i) = cur else {
                return false;
            };
            activate(app, i);
        }
        _ => return false,
    }
    app.dirty = true;
    true
}

/// Opens line `i` of the keyboard list.
fn activate(app: &mut App, i: usize) {
    let ws = app.ws_list.entries.len();
    if let Some(e) = app.ws_list.entries.get(i).map(|e| e.entry.clone()) {
        open(app, &e);
    } else if let Some(s) = ssh_entries(app).get(i - ws) {
        open_ssh(app, s.id);
    }
}

/// A click or Enter on a host line: asks for what the connection's state offers (connect or
/// retry); a host that left the saved list since the draw, or one already up, does nothing.
pub fn open_ssh(app: &mut App, id: ConnId) {
    let Some(action) = ssh_entries(app)
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.click)
    else {
        return;
    };
    app.explorer.ssh_requests.push(SshRequest::Do(action, id));
    app.dirty = true;
}

/// The Connect SSH button: the add-connection form, unless the saved-connection store is refused.
pub fn connect_ssh(app: &mut App) {
    if app
        .explorer
        .ssh
        .as_ref()
        .is_some_and(|v| v.store_refused.is_some())
    {
        app.warn(app.t("ssh_conn.row_store_refused_add"));
    } else {
        app.explorer.ssh_requests.push(SshRequest::Add);
    }
    app.dirty = true;
}
