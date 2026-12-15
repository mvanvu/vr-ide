//! The explorer's WORKSPACES section (D-UI3-4): one row per entry of the recent-workspaces
//! list, the open one marked, and a header whose `+` adds a folder through the folder picker.
//! Built like the SSH section: its rows are section rows of the explorer (no selection, no file
//! command) with their own Enter, click and menu. Code decides every action (USER-13); the
//! section is shown only in a window whose own folders are this disk's (SEC-R8).

use std::path::{Path, PathBuf};

use vr_config::{RecentWorkspace, RecentWorkspaces};
use vr_core::place::At;

use super::dialog::DialogAction;
use super::explorer_menu::{Item, MenuAction};
use super::explorer_ssh::SshRowKind;
use crate::app::App;
use crate::ui::dialog::{DialogWidget, PromptDialog};

/// One recent workspace as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsEntry {
    pub entry: RecentWorkspace,
    /// The workspace file's stem, else the folder names.
    pub name: String,
    /// The workspace file or the folder, `~` for the home folder; for several folders their
    /// count.
    pub detail: String,
    /// It is the open workspace.
    pub current: bool,
    /// Its file or one of its folders is gone (known from the last check of the list).
    pub missing: bool,
}

/// What the explorer's WORKSPACES section shows, in recent-list order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WsView {
    pub entries: Vec<WsEntry>,
}

/// What an item of a WORKSPACES or root-folder menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsAction {
    /// The folder picker; the folder picked is added as one more root.
    AddFolder,
    /// Opens entry `i` of the section in place of the open workspace.
    Open(usize),
    /// Asks for a `.vr-workspace` file and saves the open workspace's folders to it.
    SaveAs,
    /// Takes entry `i` off the recent list (nothing on disk is touched).
    Forget(usize),
    /// Takes the root under the explorer cursor out of the workspace (files are never touched).
    RemoveRoot,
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
            let names: Vec<String> = many.iter().map(|p| base_name(p)).collect();
            let n = many.len();
            (names.join(", "), app.tf("ws.section_folders", &[("n", &n)]))
        }
    }
}

/// The section as the app's state has it; `None` in a window whose own folders are on a
/// server (recent workspaces are this disk's).
pub fn view(app: &App) -> Option<WsView> {
    if !app.explorer.place.is_local() {
        return None;
    }
    let home = crate::session::home_dir();
    let open = open_entry_of(app);
    let missing = &app.explorer.ws_sync.missing;
    let entries = app
        .recent_workspaces
        .entries
        .iter()
        .map(|e| {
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
    Some(WsView { entries })
}

fn open_entry_of(app: &App) -> Option<RecentWorkspace> {
    (!app.workspace.is_empty()).then(|| app.workspace.recent_entry())
}

/// What the section was last built from, and the off-thread check of its entries on disk.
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
    /// The look at one row marked missing, started by its Enter / click / menu Open.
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

/// A copy has no running check: its list counts as not checked yet, so the next sync checks it.
impl Clone for WsSync {
    fn clone(&self) -> Self {
        WsSync {
            key: None,
            missing: self.missing.clone(),
            checked: Vec::new(),
            rx: None,
            recheck: None,
        }
    }
}

impl WsSync {
    /// Whether a check of the entries is still running.
    pub fn checking(&self) -> bool {
        self.rx.is_some()
    }

    /// Whether the look at one row the user asked to open is still running.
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
        // place: guarded (recent workspaces are this disk's; the section is shown only in a local window)
        Some(f) => std::fs::metadata(f).is_err(),
        None => e
            .roots
            .iter()
            // place: guarded (same: this disk's recent folders)
            .any(|r| !std::fs::metadata(r).is_ok_and(|m| m.is_dir())),
    }
}

/// Brings the section in step with the recent list and the open workspace. The view is built
/// only when one of its inputs changed (not on every tick), and the entries are looked up on
/// disk off the UI thread only when the list itself changed.
pub fn sync(app: &mut App) {
    if !app.explorer.place.is_local() {
        app.explorer.ws_sync = WsSync::default();
        app.explorer.set_ws(None);
        return;
    }
    let mut changed = false;
    if finish_recheck(app) {
        changed = true;
    }
    if let Some(rx) = &app.explorer.ws_sync.rx {
        match rx.try_recv() {
            Ok(missing) => {
                app.explorer.ws_sync.missing = missing;
                app.explorer.ws_sync.rx = None;
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The check died without an answer: the list counts as not checked.
                app.explorer.ws_sync.rx = None;
                app.explorer.ws_sync.checked = Vec::new();
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    let open = open_entry_of(app);
    let same_inputs = app.explorer.ws_sync.key.as_ref().is_some_and(|k| {
        k.recent == app.recent_workspaces.entries && k.open == open && k.lang == app.lang()
    });
    if same_inputs && !changed {
        return;
    }
    if app.explorer.ws_sync.checked != app.recent_workspaces.entries {
        let list = app.recent_workspaces.entries.clone();
        app.explorer.ws_sync.checked = list.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        app.explorer.ws_sync.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(list.into_iter().filter(is_missing).collect());
        });
    }
    app.explorer.ws_sync.key = Some(WsKey {
        recent: app.recent_workspaces.entries.clone(),
        open,
        lang: app.lang(),
    });
    let v = view(app);
    app.explorer.set_ws(v);
}

fn entry(app: &App, i: usize) -> Option<WsEntry> {
    app.explorer.ws.as_ref()?.entries.get(i).cloned()
}

/// Enter, or a left click, on a row of the section.
pub fn activate(app: &mut App, kind: &SshRowKind) {
    match kind {
        SshRowKind::WsHeader | SshRowKind::WsAddRow => run(app, WsAction::AddFolder),
        SshRowKind::Workspace(i) => run(app, WsAction::Open(*i)),
        _ => {}
    }
}

/// The menu items of a row of the section, in menu order.
pub fn menu_items(app: &App, kind: &SshRowKind) -> Vec<Item> {
    let item = |label: &'static str, action: WsAction, enabled: bool| Item {
        label,
        action: MenuAction::Ws(action),
        key: String::new(),
        enabled,
    };
    match kind {
        SshRowKind::Workspace(i) => {
            let open = entry(app, *i).is_some_and(|e| e.current);
            vec![
                item(app.t("ws.menu_open"), WsAction::Open(*i), !open),
                item(
                    app.t("ws.menu_save_as"),
                    WsAction::SaveAs,
                    !app.workspace.is_empty(),
                ),
                // The open workspace goes back on the list at its next change: not offered.
                item(app.t("ws.menu_forget"), WsAction::Forget(*i), !open),
            ]
        }
        SshRowKind::WsHeader | SshRowKind::WsAddRow => {
            vec![item(app.t("ws.menu_add"), WsAction::AddFolder, true)]
        }
        _ => Vec::new(),
    }
}

/// Runs a menu item or a row's Enter / click.
pub fn run(app: &mut App, action: WsAction) {
    match action {
        WsAction::AddFolder => app.add_workspace_action(),
        WsAction::Open(i) => open(app, i),
        WsAction::SaveAs => prompt_save(app),
        WsAction::Forget(i) => forget(app, i),
        WsAction::RemoveRoot => remove_root(app),
    }
    app.dirty = true;
}

/// Opens entry `i` in place of the open workspace (terminals, then unsaved files, ask first);
/// the open one is only named in a notice, nothing closes.
fn open(app: &mut App, i: usize) {
    let Some(e) = entry(app, i) else {
        return;
    };
    if e.current {
        app.info(app.tf("ws.already_open", &[("label", &app.workspace.label())]));
        return;
    }
    if e.missing {
        // The mark is from the last check: look at this one entry again, off the UI thread;
        // `finish_recheck` opens it or says it is missing when the answer comes.
        if app.explorer.ws_sync.recheck.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let entry = e.entry.clone();
            let looked = entry.clone();
            std::thread::spawn(move || {
                let _ = tx.send(is_missing(&looked));
            });
            app.explorer.ws_sync.recheck = Some(Recheck {
                entry,
                name: e.name.clone(),
                rx,
            });
        }
        return;
    }
    open_checked(app, &e.entry);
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
    let Some(r) = &app.explorer.ws_sync.recheck else {
        return false;
    };
    let missing = match r.rx.try_recv() {
        Ok(m) => m,
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        // The look died without an answer: treated as missing, a new Enter looks again.
        Err(std::sync::mpsc::TryRecvError::Disconnected) => true,
    };
    let Some(r) = app.explorer.ws_sync.recheck.take() else {
        return false;
    };
    let gone = app.tf("ws.missing_open", &[("name", &r.name)]);
    if missing {
        app.warn(gone);
        return true;
    }
    app.explorer.ws_sync.missing.retain(|m| m != &r.entry);
    // The restored folder ends the notice that it was missing.
    app.notices.retain(|n| n.text != gone);
    let v = view(app);
    app.explorer.set_ws(v);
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

/// Takes entry `i` off the recent list. The list file is read again first, so workspaces
/// another vr-ide recorded meanwhile are kept.
fn forget(app: &mut App, i: usize) {
    let Some(e) = entry(app, i).filter(|e| !e.current) else {
        return;
    };
    match app.recent_workspaces_file.clone() {
        None => app.recent_workspaces.entries.retain(|x| !x.same(&e.entry)),
        Some(file) => {
            let (mut list, _) = RecentWorkspaces::load(&file);
            list.entries.retain(|x| !x.same(&e.entry));
            if let Err(err) = list.save(&file) {
                app.warn(app.tf(
                    "ws.recent_write",
                    &[("path", &file.display()), ("error", &err)],
                ));
                return;
            }
            app.recent_workspaces = list;
        }
    }
    app.info(app.tf("ws.forgotten", &[("name", &e.name)]));
    sync(app);
}

/// The root under the explorer cursor leaves the workspace; nothing on disk is touched and no
/// tab closes (W-1). Only a row of the window's own tree names one of its roots: a folder row
/// of another place's section is refused with one notice naming that place, so a server folder
/// never removes the local root of the same path (SEC-S2).
fn remove_root(app: &mut App) {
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

/// The file the save prompt starts with: the workspace's own file, else
/// `<parent of the first folder>/<its name>.vr-workspace`.
fn default_save_path(app: &App) -> String {
    let home = crate::session::home_dir();
    let path = app.workspace.file().map(Path::to_path_buf).or_else(|| {
        let first = app.workspace.local_paths().into_iter().next()?;
        let parent = first.parent().unwrap_or(&first).to_path_buf();
        Some(parent.join(format!(
            "{}.{}",
            base_name(&first),
            vr_config::WORKSPACE_EXT
        )))
    });
    path.map(|p| tilde(&p, home.as_deref())).unwrap_or_default()
}

/// Save current as…: the file-name prompt (nothing to save without a folder).
fn prompt_save(app: &mut App) {
    if !app.place_allows(crate::place_table::WORKSPACE_FILE) {
        return;
    }
    if app.workspace.is_empty() {
        app.warn(app.t("ws.save_no_folder"));
        return;
    }
    let initial = default_save_path(app);
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("ws.save_title"),
            app.t("ws.save_label"),
            &initial,
        )),
        DialogAction::SaveWorkspace,
    );
}

/// The save prompt's answer: saved, or the prompt again with the reason under the input.
pub fn answer_save(app: &mut App, widget: DialogWidget, text: &str) {
    if let Err(e) = save_current(app, text.trim()) {
        super::dialog::reopen_with_error(app, widget, DialogAction::SaveWorkspace, e);
    }
}

/// Saves the open workspace's folders to `arg`. The workspace's own file replaces only the
/// version opened or saved last (a later change is refused); a name gets the `.vr-workspace`
/// extension when it has none; another existing file is never replaced.
pub fn save_current(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        return Err(app.t("ws.save_needs_name").to_string());
    }
    let own = app.workspace.file().map(Path::to_path_buf);
    let p = super::slash::resolve_arg(app, arg);
    let path = if vr_config::is_workspace_file(&p) {
        p
    } else {
        let mut s = p.into_os_string();
        s.push(format!(".{}", vr_config::WORKSPACE_EXT));
        PathBuf::from(s)
    };
    // The file is on the active place's disk: a server's is `NotLocal` before any I/O.
    let local = At::new(app.active_place(), &path)
        .local()
        .ok_or_else(|| format!("{}: {}", path.display(), vr_core::DocError::NotLocal))?;
    // place: guarded (the WORKSPACES section is shown only in a local window)
    let is_own = own.is_some_and(|f| f == path || path.canonicalize().is_ok_and(|p| p == f));
    // Its own file: only the version read or written last is replaced (D244); a hand edit or
    // another window's save since then is refused, never overwritten.
    let changed = app.tf("ws.changed_on_disk", &[("path", &path.display())]);
    let seen = if is_own {
        Some(
            *app.workspace
                .file_version()
                .ok_or_else(|| changed.clone())?,
        )
    } else {
        None
    };
    app.save_workspace(&local, seen.as_ref()).map_err(|e| {
        if is_own && e.ends_with(&vr_core::DocError::ChangedOnDisk.to_string()) {
            changed
        } else {
            e
        }
    })?;
    app.info(app.tf("ws.saved", &[("path", &path.display())]));
    sync(app);
    Ok(())
}
