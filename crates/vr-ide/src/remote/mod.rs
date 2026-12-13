//! The SSH workspace of a window (02_plan-remote.md): connecting, the window's remote state
//! and its life after a drop. The place itself (`App::place`) and the command guard live in
//! [`crate::place`] and [`crate::place_table`].
//!
//! R20 registers the hooks; the connect flow (R28) and the lifecycle (R29) fill these files.
//! The connect core here is driven by the app wiring: [`start`] on a user action, [`tick`]
//! from `App::tick`, the input functions while the popup is modal, and [`take_events`] for
//! what the window must do (login tab, switch of the window).

pub mod connect;
pub mod forget;
pub mod lifecycle;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseEvent};

use crate::app::{App, NoticeLevel};
use crate::ssh::remote_recent;
use crate::ui::dialog::Outcome as DialogOutcome;
use connect::{
    Backend, Connect, Connected, Event, Link, Notice, Outcome, Request, SshBackend, Stage,
    StartError,
};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{LinkState, Remote};
use vr_remote::ssh::scripts::InstallDir;

use crate::commands::terminal::{self, TermTab};
use crate::folder_picker::{FolderPicker, PickFor, ReadResult, Reader};

/// What the remote side of the UI shows besides the workspace (progress popup, link state),
/// kept on `App::remote_ui`.
pub struct RemoteUi {
    /// The connect in progress, if any.
    pub connect: Option<Connect>,
    /// Runs ssh; tests put a fake here.
    pub backend: Arc<dyn Backend>,
    /// What the window must do, oldest first ([`take_events`]).
    events: Vec<Event>,
    /// The recent remote list file (`<state dir>/remote-recent`); `None`: nothing is kept.
    pub recent_file: Option<PathBuf>,
    /// The recent remote workspaces, most recent first.
    pub recent: Vec<remote_recent::Entry>,
    /// vr-ide's state folder (`RemoteUi::load`): ssh's working folder and the control folder.
    pub state_dir: Option<PathBuf>,
    /// A started helper on its way into the window (folder picker, opening, switch).
    pub handover: Option<Handover>,
    /// The connect's login tab once the master answered: out of the panel, still running
    /// (`ControlPersist=no` ties the master to it).
    login_tab: Option<TermTab>,
    /// A quit or a place close whose Save all still waits for server saves (R29).
    pub leaving: Option<lifecycle::Leave>,
    /// SSH places whose link needs a new login while a connect runs (plan ssh-ws §2 m3): their
    /// login tab opens once that connect has ended, whichever way ([`lifecycle::tick`]).
    pub(crate) pending_login: Vec<crate::places::PlaceId>,
    /// The ends of closed places still running on their workers ([`end_place_then`]): the
    /// window's close waits for them, so no `ssh -O exit` is cut off by the exit.
    closing: Vec<Receiver<()>>,
    /// Set when the window closes: the ends still running stop waiting for their helpers past
    /// [`CLOSE_WAIT`] ([`end_later`]).
    window_closing: Arc<AtomicBool>,
    /// The install folder each SSH place's helper was started from (its connect's
    /// `remote.install_dir`): what Forget SSH target removes on the server ([`forget`]).
    pub(crate) helper_dirs: Vec<(crate::places::PlaceId, InstallDir)>,
    /// Helper removals of forgotten targets still running on their workers ([`forget::tick`]).
    pub(crate) removals: Vec<forget::Removal>,
}

impl Default for RemoteUi {
    fn default() -> Self {
        RemoteUi {
            connect: None,
            backend: Arc::new(SshBackend),
            events: Vec::new(),
            recent_file: None,
            recent: Vec::new(),
            state_dir: None,
            handover: None,
            login_tab: None,
            leaving: None,
            pending_login: Vec::new(),
            closing: Vec::new(),
            window_closing: Arc::new(AtomicBool::new(false)),
            helper_dirs: Vec::new(),
            removals: Vec::new(),
        }
    }
}

impl std::fmt::Debug for RemoteUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteUi")
            .field("connecting", &self.connect.as_ref().map(|c| &c.target))
            .field("recent", &self.recent.len())
            .field("handover", &self.handover.as_ref().map(|h| &h.target))
            .field("login_hidden", &self.login_tab.is_some())
            .finish_non_exhaustive()
    }
}

impl RemoteUi {
    /// Whether a login tab of the link runs out of view (it holds the master).
    pub fn login_hidden(&self) -> bool {
        self.login_tab.is_some()
    }

    /// What the window keeps for SSH workspaces in `state_dir`: the recent remote list (read
    /// only, SEC-R17) and the folder ssh runs in.
    pub fn load(&mut self, state_dir: &Path) {
        self.state_dir = Some(state_dir.to_path_buf());
        self.load_recent(state_dir);
    }

    /// Reads the recent remote list of `state_dir`. Reading the list never connects
    /// (SEC-R17, D36 Q3): a row connects only when the user picks it.
    pub fn load_recent(&mut self, state_dir: &Path) {
        let file = state_dir.join(remote_recent::FILE);
        self.recent = remote_recent::load(&file);
        self.recent_file = Some(file);
    }

    /// Puts a remote workspace first in the recent remote list (its own 0600 file; never the
    /// local recent files or workspaces, AC-R20, SEC-R27). Returns whether it was written.
    pub fn record_recent(&mut self, host: &str, folders: Vec<PathBuf>) -> bool {
        let (Some(file), Some(entry)) =
            (&self.recent_file, remote_recent::Entry::new(host, folders))
        else {
            return false;
        };
        match remote_recent::record(file, &entry) {
            Ok(list) => {
                self.recent = list;
                true
            }
            Err(_) => false,
        }
    }

    /// Takes every entry of `target` out of the recent remote list, in memory and in its file
    /// (Forget SSH target, AC-S7). `false`: the file could not be rewritten (the entries are
    /// gone from this window's list all the same).
    pub fn forget_recent(&mut self, target: &crate::ssh::Target) -> bool {
        self.recent
            .retain(|e| !crate::ssh::Target::parse(&e.host).is_some_and(|t| t.same_place(target)));
        match &self.recent_file {
            Some(file) => match remote_recent::remove_target(file, target) {
                Ok(list) => {
                    self.recent = list;
                    true
                }
                Err(_) => false,
            },
            None => true,
        }
    }
}

/// Starts a connect the user asked for. A bad target or install folder, or a connect already
/// in progress, gives one notice and starts nothing.
pub fn start(app: &mut App, req: Request) -> bool {
    if app.remote_ui.connect.is_some() || app.remote_ui.handover.is_some() {
        let text = app.t("rconnect.busy");
        app.notify(NoticeLevel::Warning, text);
        return false;
    }
    // One live place per target (SEC-S7: a second connect would share or fight over the same
    // master); decided by code on the validated target, before anything runs.
    if let Some(target) = crate::ssh::Target::parse(&req.target)
        && let Some(open) = live_place_of(app, target.as_str())
    {
        // "already connected to <target>" (the Retry notice's text, which says the same).
        let text = app.tf("rleave.retry_connected", &[("target", &open)]);
        app.notify(NoticeLevel::Warning, text);
        return false;
    }
    let backend = Arc::clone(&app.remote_ui.backend);
    match Connect::start(backend, req, app.lang()) {
        Ok(c) => {
            app.remote_ui.connect = Some(c);
            true
        }
        Err(e) => {
            let text = match e {
                StartError::NotValid => app.t("ssh.err_not_valid").to_string(),
                StartError::BadInstallDir => app.t("rconnect.bad_install_dir").to_string(),
            };
            app.notify(NoticeLevel::Warning, text);
            false
        }
    }
}

/// The validated target of the SSH place on `target` whose link can still serve, if the window
/// has one. A disconnected place, or one whose link failed, closed or needs a login again, does
/// not count: connecting the target again is allowed and fills that same place
/// ([`place_of_target`]), so a dropped place is never a dead end.
fn live_place_of(app: &App, target: &str) -> Option<String> {
    app.places
        .all()
        .iter()
        .find(|s| s.target == target && s.live().is_some_and(|l| link_serves(&l.remote.state())))
        .map(|s| s.target.clone())
}

/// Whether a link in `state` is up or may still come back by itself (the supervisor retries).
pub(crate) fn link_serves(state: &LinkState) -> bool {
    !matches!(
        state,
        LinkState::Failed(_) | LinkState::Closed | LinkState::LoginNeeded
    )
}

/// One pass of the remote side, from `App::tick`: connection progress, link events.
pub fn tick(app: &mut App, _now: Instant) {
    // Ended closes are let go, so the list holds only the ones still running.
    app.remote_ui
        .closing
        .retain(|rx| matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    lifecycle::tick(app);
    forget::tick(app);
    let Some(c) = app.remote_ui.connect.as_mut() else {
        return;
    };
    let was_forwarding = c.forward_agent_seen;
    let outcome = c.tick();
    let target = c.target.clone();
    if !was_forwarding && c.forward_agent_seen {
        let text = app.tf("rconnect.forward_agent", &[("target", &target)]);
        app.notify(NoticeLevel::Info, text);
    }
    settle(app, outcome);
}

/// Takes the connect's events and, when it ended, the connect itself with its notice.
fn settle(app: &mut App, outcome: Outcome) {
    let Some(c) = app.remote_ui.connect.as_mut() else {
        return;
    };
    let events = c.take_events();
    let target = c.target.clone();
    app.remote_ui.events.extend(events);
    if let Outcome::Ended(notice) = outcome {
        app.remote_ui.connect = None;
        if let Some(n) = notice {
            let text = match n {
                Notice::LoginFailed => app.tf("rconnect.login_failed", &[("target", &target)]),
                Notice::Cancelled => app.tf("rconnect.cancelled", &[("target", &target)]),
            };
            app.notify(NoticeLevel::Info, text);
        }
    }
}

/// What the window must do for the connect, oldest first.
pub fn take_events(app: &mut App) -> Vec<Event> {
    std::mem::take(&mut app.remote_ui.events)
}

/// The login tab of the connect ended (its process exited or the user closed it).
pub fn login_exited(app: &mut App) {
    let Some(c) = app.remote_ui.connect.as_mut() else {
        return;
    };
    let outcome = c.login_exited();
    settle(app, outcome);
}

/// The window closes while connecting: the workers stop, the login tab and the master close.
pub fn abort(app: &mut App) {
    if let Some(c) = app.remote_ui.connect.take() {
        app.remote_ui.events.extend(c.abort());
    }
}

/// Whether the remote side waits for something the loop should look at soon (a connect in
/// progress, or a server file call whose answer is still to be applied); the event loop then
/// polls at the terminal rate.
pub fn busy(app: &App) -> bool {
    app.remote_ui.connect.is_some()
        || app.remote_ui.handover.is_some()
        || crate::place_jobs::pending(app) > 0
}

/// Whether the connect popup takes the input (every stage but the login, whose tab does).
pub fn modal(app: &App) -> bool {
    app.remote_ui
        .connect
        .as_ref()
        .is_some_and(|c| c.stage.modal())
}

/// A key while the popup is modal: Esc cancels or closes, Enter shows the details of a
/// failure, the root question takes its own keys; every other key is swallowed so nothing
/// behind the popup acts. `false`: not modal, the key goes on.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if !modal(app) {
        return false;
    }
    if key.kind == KeyEventKind::Release {
        return true;
    }
    let Some(c) = app.remote_ui.connect.as_mut() else {
        return false;
    };
    let outcome = match &c.stage {
        Stage::Root(d) => {
            let answer = d.borrow_mut().handle_key(key);
            root_answer(c, answer)
        }
        Stage::Failed { .. } if key.code == KeyCode::Enter => {
            if key.kind != KeyEventKind::Repeat {
                c.toggle_details();
            }
            Outcome::Going
        }
        _ if key.code == KeyCode::Esc => c.escape(),
        _ => Outcome::Going,
    };
    settle(app, outcome);
    true
}

/// A mouse event while the popup is modal: the root question's buttons answer, the rest is
/// swallowed.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    if !modal(app) {
        return false;
    }
    let Some(c) = app.remote_ui.connect.as_mut() else {
        return false;
    };
    let outcome = match &c.stage {
        Stage::Root(d) => {
            let answer = d.borrow_mut().handle_mouse(ev);
            root_answer(c, answer)
        }
        _ => Outcome::Going,
    };
    settle(app, outcome);
    true
}

/// A paste while the popup is modal goes nowhere (it must not reach a buffer behind it).
pub fn handle_paste(app: &mut App, _text: &str) -> bool {
    modal(app)
}

fn root_answer(c: &mut Connect, answer: DialogOutcome) -> Outcome {
    match answer {
        DialogOutcome::Chosen(0) => {
            c.confirm_root();
            Outcome::Going
        }
        DialogOutcome::Chosen(_) | DialogOutcome::Cancelled => c.escape(),
        _ => Outcome::Going,
    }
}

/// What a row of the host list does when chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPick {
    /// Connect to this target (typed or a config host).
    Host(String),
    /// Open this recent remote workspace (index into `RemoteUi::recent`).
    Recent(usize),
    /// Nothing: the typed text is not a valid target, or the list is empty.
    None,
}

/// One row of the host list (AC-R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRow {
    /// The target, or for a recent row the target and its folders.
    pub label: String,
    /// The kind on the right: recent, ssh config, connect; or the message of an info row.
    pub hint: String,
    pub pick: HostPick,
}

/// The connection of SSH place `place`, while it has one.
pub(crate) fn remote_of(app: &App, place: crate::places::PlaceId) -> Option<&Remote> {
    app.places.ssh(place)?.live().map(|l| &l.remote)
}

/// The server of `place` as notices name it: its validated ssh target, else the host the
/// server reported (sanitized: never raw server text, SEC-R10/SEC-R21/SEC-S8).
pub(crate) fn host(app: &App, place: crate::places::PlaceId) -> String {
    let target = app
        .places
        .ssh(place)
        .map(|s| s.target.as_str())
        .filter(|t| *t != crate::places::NO_TARGET);
    match (target, remote_of(app, place)) {
        (Some(t), _) => crate::ui::safe_text::sanitize(t),
        (None, Some(r)) => crate::ui::safe_text::sanitize(&r.info().host),
        (None, None) => "?".to_string(),
    }
}

/// The host list for `typed`: `#n` alone is the n-th recent remote workspace (or says there is
/// none with that number); otherwise a typed valid target first (or the "not a valid target"
/// row when it names no listed host), then recent remote workspaces, then the hosts of the ssh
/// config, each filtered by the typed text. With nothing to list: the empty-state row.
pub fn host_rows(app: &App, config_hosts: &[String], typed: &str) -> Vec<HostRow> {
    let typed = typed.trim();
    let needle = typed.to_lowercase();
    let matches = |s: &str| needle.is_empty() || s.to_lowercase().contains(&needle);
    let mut rows = Vec::new();
    // `#n` names the n-th recent row, as Enter resolves it (`#` is outside the target charset).
    if let Some(n) = typed.strip_prefix('#') {
        let i = (n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .filter(|&i| i < app.remote_ui.recent.len());
        return match i {
            Some(i) => vec![recent_row(app, i, &app.remote_ui.recent[i])],
            None => vec![HostRow {
                label: crate::ui::safe_text::sanitize(typed),
                hint: app.t("rconnect.no_recent").to_string(),
                pick: HostPick::None,
            }],
        };
    }
    let recent: Vec<(usize, &remote_recent::Entry)> = app
        .remote_ui
        .recent
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            matches(&e.host) || e.folders.iter().any(|f| matches(&f.to_string_lossy()))
        })
        .collect();
    let hosts: Vec<&String> = config_hosts
        .iter()
        .filter(|h| crate::ssh::Target::parse(h).is_some() && matches(h))
        .collect();
    if !typed.is_empty() && !config_hosts.iter().any(|h| h == typed) {
        match crate::ssh::Target::parse(typed) {
            Some(t) => rows.push(HostRow {
                label: t.as_str().to_string(),
                hint: app.t("ssh.row_connect").to_string(),
                pick: HostPick::Host(t.as_str().to_string()),
            }),
            None if recent.is_empty() && hosts.is_empty() => rows.push(HostRow {
                label: crate::ui::safe_text::sanitize(typed),
                hint: app.t("ssh.err_not_valid").to_string(),
                pick: HostPick::None,
            }),
            None => {}
        }
    }
    for (i, e) in recent {
        rows.push(recent_row(app, i, e));
    }
    for h in hosts {
        rows.push(HostRow {
            label: h.clone(),
            hint: app.t("ssh.row_config").to_string(),
            pick: HostPick::Host(h.clone()),
        });
    }
    if rows.is_empty() && typed.is_empty() {
        rows.push(HostRow {
            label: String::new(),
            hint: app.t("rconnect.no_hosts").to_string(),
            pick: HostPick::None,
        });
    }
    rows
}

/// The row of recent remote workspace `i` (`e`): its target and server folders.
fn recent_row(app: &App, i: usize, e: &remote_recent::Entry) -> HostRow {
    let folders: Vec<String> = e
        .folders
        .iter()
        .map(|f| crate::ui::safe_text::sanitize(&f.to_string_lossy()))
        .collect();
    HostRow {
        label: format!("{}  {}", e.host, folders.join(", ")),
        hint: app.t("ssh.row_recent").to_string(),
        pick: HostPick::Recent(i),
    }
}

// ---- the window's side of the connect (R28d) ------------------------------------------------

/// A started helper on its way into the window.
pub struct Handover {
    /// The validated target (title of the picker, the place, the recent list).
    pub target: String,
    link: Link,
    remote: Remote,
    /// The server's file system the window will use; the folders are opened in it.
    fs: RemoteFs,
    /// The connect's options, for the reconnect supervisor of the window.
    reconnect: vr_remote::ssh::install::ConnectOptions,
    pub phase: Phase,
}

/// Where a [`Handover`] is.
pub enum Phase {
    /// The folder picker on the server is open.
    Picking,
    /// The folders are being opened on the helper (off the UI thread); once open they become
    /// a new SSH place of the window (`add_place`).
    Opening(Receiver<Result<Opened, String>>),
}

/// What the helper made of a connect's folders: those it opened (their real paths), and those
/// the server does not have (never created), each with its error text.
pub struct Opened {
    folders: Vec<PathBuf>,
    missing: Vec<(PathBuf, String)>,
}

/// Reconnects SSH place `id`, which has no connection (restored from a session) or whose link
/// cannot come back ([`lifecycle::reconnect_place`] decides): a new connect to its target with
/// its folders (those found missing before too), the visible login first; when it finishes the
/// same place takes the connection (plan ssh-ws §2 Restore, D118-4). `false`: nothing started
/// (one notice says why).
pub(crate) fn reconnect(app: &mut App, id: crate::places::PlaceId) -> bool {
    let Some(s) = app.places.ssh(id) else {
        return false;
    };
    // place: own-place (the folders the place reconnects to on its server)
    let mut folders = s.ws.on(id);
    for m in &s.missing {
        if !folders.contains(m) {
            folders.push(m.clone());
        }
    }
    let target = s.target.clone();
    let req = request_for(app, &target, folders);
    start(app, req)
}

/// The SSH place already on `target`: a connect to that target fills it again instead of
/// adding a second place (one place per target, SEC-S7). A connect starts only while that
/// place cannot serve ([`start`]); one whose dropped link came back meanwhile (a shared user
/// ControlPath answers the old supervisor too) is filled all the same, so the window never
/// holds two live places on one target ([`add_place`] retires the old link).
fn place_of_target(app: &App, target: &str) -> Option<crate::places::PlaceId> {
    app.places
        .all()
        .iter()
        .find(|s| s.target == target)
        .map(|s| s.id())
}

/// `remote.connect` / `/remote`: the request for `target` (a recent row's `folders`, else the
/// picker follows) with `remote.install_dir` and `remote.helper_download` of the settings.
pub fn request_for(app: &App, target: &str, folders: Vec<PathBuf>) -> Request {
    let state = app
        .remote_ui
        .state_dir
        .clone()
        .unwrap_or_else(vr_config::state_dir);
    Request::from_env(
        target,
        folders,
        &app.settings.remote.install_dir,
        app.settings.remote.helper_download,
        state,
    )
}

/// What the window does for the connect, after each tick: the login tab, the picker, the
/// opening of the folders and the switch.
pub fn drain(app: &mut App) {
    for ev in take_events(app) {
        apply_event(app, ev);
    }
    // The login tab ended (ssh exited, or the user closed the tab) before the master answered.
    if app
        .remote_ui
        .connect
        .as_ref()
        .is_some_and(|c| matches!(c.stage, Stage::Login))
        && !app
            .terminal
            .tabs
            .iter()
            .any(|t| t.connect_login.is_some() && t.login_of.is_none() && t.running())
    {
        login_exited(app);
        // The ended tab goes too: Enter there would start a local shell in its place, and the
        // notice already says the login ended (the window is as before the connect).
        close_login(app);
        for ev in take_events(app) {
            apply_event(app, ev);
        }
    }
    poll_handover(app);
}

fn apply_event(app: &mut App, ev: Event) {
    match ev {
        Event::OpenLogin {
            label,
            program,
            args,
            cwd,
            path_env,
            env_remove,
        } => open_login(app, label, program, args, &cwd, path_env, env_remove),
        Event::HideLogin => {
            if let Some(i) = login_index(app)
                && let Some(tab) = terminal::take_tab(app, i)
                && let Some(old) = app.remote_ui.login_tab.replace(tab)
            {
                old.close_later();
            }
        }
        Event::CloseLogin => close_login(app),
        Event::Connected(c) => start_handover(app, *c),
    }
}

/// The connect's own visible login (a place's login opened again is not it).
fn login_index(app: &App) -> Option<usize> {
    app.terminal
        .tabs
        .iter()
        .position(|t| t.connect_login.is_some() && t.login_of.is_none())
}

/// The login tab opened again for SSH place `id`'s link, if one is in the panel.
fn relogin_index(app: &App, id: crate::places::PlaceId) -> Option<usize> {
    app.terminal
        .tabs
        .iter()
        .position(|t| t.login_of == Some(id))
}

/// The visible login (AC-R2): ssh asks its own questions in a terminal tab that has the keys;
/// nothing typed there is read by vr-ide.
#[allow(clippy::too_many_arguments)]
fn open_login(
    app: &mut App,
    label: String,
    program: PathBuf,
    args: Vec<std::ffi::OsString>,
    cwd: &Path,
    path_env: std::ffi::OsString,
    env_remove: Vec<std::ffi::OsString>,
) {
    let output = Arc::new(AtomicBool::new(false));
    let extras = vr_term::SpawnExtras {
        env_remove,
        hosts_programs: true,
        ..Default::default()
    };
    let env = vec![(std::ffi::OsString::from("PATH"), path_env)];
    match terminal::spawn_link_login(app, &output, &program, args, cwd, extras, env) {
        Ok(term) => {
            terminal::push_tab(app, term, program, output, None, true);
            if let Some(tab) = app.terminal.tabs.last_mut() {
                tab.connect_login = Some(label);
            }
            terminal::reveal_panel(app);
        }
        // No tab: the next drain sees the login gone and ends the connect with its notice.
        Err(e) => {
            let text = app.tf("ssh.error", &[("error", &e)]);
            app.error(text);
        }
    }
}

/// What [`reopen_login`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reopen {
    /// The place's login tab is open in the panel, with the keys.
    Opened,
    /// A connect runs (its popup or its own login has the keys): the place waits in
    /// [`RemoteUi::pending_login`] until that connect ends.
    Queued,
    /// Nothing opened: a login tab of the place already runs, the place has no ssh link of its
    /// own, or ssh could not start (which one notice says).
    Not,
}

/// Whether SSH place `id`'s link waits for a new login now (LinkState::LoginNeeded): only then
/// does a login of it open again (a queued one, or Enter on its ended login tab).
pub(crate) fn waits_for_login(app: &App, id: crate::places::PlaceId) -> bool {
    (app.places.ssh(id).and_then(|s| s.live()))
        .is_some_and(|l| l.remote.state() == LinkState::LoginNeeded)
}

/// The link of SSH place `id` needs a new login (LoginNeeded, once per reconnect cycle): its
/// login tab opens again with the same ssh, master and options as its connect, and the user
/// answers ssh there (AC-R13). While a connect runs the login is queued behind it (plan ssh-ws
/// §2 m3), so two logins never ask for the keys at once.
pub(crate) fn reopen_login(app: &mut App, id: crate::places::PlaceId) -> Reopen {
    let Some(s) = app.places.ssh(id) else {
        return Reopen::Not;
    };
    let Some(link) = s.live().and_then(|l| l.link.clone()) else {
        return Reopen::Not;
    };
    if app.remote_ui.connect.is_some() {
        if !app.remote_ui.pending_login.contains(&id) {
            app.remote_ui.pending_login.push(id);
        }
        return Reopen::Queued;
    }
    match relogin_index(app, id) {
        Some(i) if app.terminal.tabs[i].running() => return Reopen::Not,
        // An ended one goes: Enter there would start a local shell in its place.
        Some(i) => terminal::close_tab(app, i),
        None => {}
    }
    let (program, args) = app.remote_ui.backend.login(&link);
    let target = host(app, id);
    let label = app.tf("rconnect.login_label", &[("target", &target)]);
    let before = app.terminal.tabs.len();
    open_login(
        app,
        label,
        program,
        args,
        &link.ep.cwd,
        link.ep.path_env.clone(),
        link.ep.env_remove.clone(),
    );
    if app.terminal.tabs.len() == before {
        return Reopen::Not;
    }
    if let Some(tab) = app.terminal.tabs.last_mut() {
        tab.login_of = Some(id);
    }
    Reopen::Opened
}

/// The master of SSH place `id` answers again: the login tab opened for its reconnect leaves
/// the panel and keeps running out of view as the place's own (`ControlPersist=no` ties the
/// master to it), as after the connect.
pub(crate) fn hide_login(app: &mut App, id: crate::places::PlaceId) {
    let Some(i) = relogin_index(app, id) else {
        return;
    };
    if !app.terminal.tabs[i].running() || app.places.ssh(id).is_none() {
        return;
    }
    let Some(tab) = terminal::take_tab(app, i) else {
        return;
    };
    match app.places.ssh_mut(id) {
        Some(ws) => {
            if let Some(old) = ws.login_tab.replace(tab) {
                old.close_later();
            }
        }
        None => tab.close_later(),
    }
}

/// Closes the connect's login tab, in the panel or kept out of view.
fn close_login(app: &mut App) {
    if let Some(i) = login_index(app) {
        terminal::close_tab(app, i);
    }
    if let Some(tab) = app.remote_ui.login_tab.take() {
        tab.close_later();
    }
}

/// The helper runs: the folder picker on the server's home, or a recent row's folders.
fn start_handover(app: &mut App, c: Connected) {
    let Connected {
        target,
        link,
        remote,
        folders,
        reconnect,
        ..
    } = c;
    let fs = RemoteFs::new(remote.clone());
    let home = remote.info().home.clone();
    app.remote_ui.handover = Some(Handover {
        target: target.clone(),
        link,
        remote,
        fs: fs.clone(),
        reconnect,
        phase: Phase::Picking,
    });
    if !folders.is_empty() {
        open_folders(app, folders);
        return;
    }
    let reader: Reader = Arc::new(move |dir: &Path| browse(&fs, dir));
    let picker = FolderPicker::with_reader(&home, &home, reader, crate::folder_picker::LOAD_WAIT)
        .titled(app.tf("rconnect.picker_title", &[("target", &target)]));
    app.show_folder_picker(picker, PickFor::RemoteConnect);
}

/// The sub-folders of a server folder, for the picker (runs on the picker's thread). The error
/// text is the helper's, made safe to show.
pub(crate) fn browse(fs: &RemoteFs, dir: &Path) -> ReadResult {
    let list = fs.browse(dir, true).map_err(|e| {
        format!(
            "cannot read: {}",
            crate::ui::safe_text::sanitize(&e.to_string())
        )
    })?;
    Ok(crate::folder_picker::folders_of(list))
}

/// A folder of the server was picked: it is opened on the helper, then the window switches.
pub fn folder_picked(app: &mut App, path: PathBuf) {
    if app
        .remote_ui
        .handover
        .as_ref()
        .is_some_and(|h| matches!(h.phase, Phase::Picking))
    {
        open_folders(app, vec![path]);
    }
}

/// Esc in the server's folder picker: the connect ends, the window is unchanged.
pub fn picker_cancelled(app: &mut App) {
    end_handover(app, true);
}

/// Opens `folders` on the helper off the UI thread (a slow link must not freeze the window).
fn open_folders(app: &mut App, folders: Vec<PathBuf>) {
    let Some(h) = app.remote_ui.handover.as_mut() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let fs = h.fs.clone();
    std::thread::spawn(move || {
        let _ = tx.send(open_each(&fs, &folders));
    });
    h.phase = Phase::Opening(rx);
    app.dirty = true;
}

/// Opens each folder on the helper (a worker's call): a folder the server does not have (not
/// found, or not a folder) is set aside as missing and never created; any other error ends
/// the opening with its text (made safe to show).
fn open_each(fs: &RemoteFs, folders: &[PathBuf]) -> Result<Opened, String> {
    use vr_proto::msg::RpcError;
    use vr_remote::error::RemoteError;
    let mut out = Opened {
        folders: Vec::new(),
        missing: Vec::new(),
    };
    for f in folders {
        match fs.open_root(f) {
            Ok(real) => out.folders.push(real),
            Err(e) => {
                let text = format!(
                    "{}: {}",
                    crate::ui::safe_text::sanitize(&f.to_string_lossy()),
                    crate::ui::safe_text::sanitize(&e.to_string())
                );
                if !matches!(e, RemoteError::Rpc(RpcError::NotFound | RpcError::NotDir)) {
                    return Err(text);
                }
                out.missing.push((f.clone(), text));
            }
        }
    }
    Ok(out)
}

/// The opened folders become the SSH place (`add_place`). A connect that fills a place
/// without a connection again keeps going with the folders the server has, the others shown
/// missing (none at all: the place's tab starts in the server home); a new place needs every
/// folder, else the connect ends with the first missing one named.
fn poll_handover(app: &mut App) {
    let lang = app.lang();
    let Some(h) = app.remote_ui.handover.as_mut() else {
        return;
    };
    match &h.phase {
        Phase::Picking => {}
        Phase::Opening(rx) => {
            let opened = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(crate::i18n::t(lang, "rconnect.err_worker").to_string())
                }
            };
            let target = h.target.clone();
            let refill = place_of_target(app, &target);
            let opened = opened.and_then(|o| match (refill, o.missing.first()) {
                (None, Some((_, e))) => Err(e.clone()),
                _ => Ok(o),
            });
            match opened {
                Ok(o) => {
                    let folders = distinct_folders(o.folders);
                    let missing = o.missing.into_iter().map(|(p, _)| p).collect();
                    match (refill, folders) {
                        (Some(id), folders) => {
                            add_place(app, Some(id), folders.unwrap_or_default(), missing)
                        }
                        (None, Some(folders)) => add_place(app, None, folders, missing),
                        // A new place needs a folder: the connect ends and says so.
                        (None, None) => {
                            let e = app.t("rconnect.err_no_folder").to_string();
                            open_failed(app, &target, &e);
                        }
                    }
                }
                Err(e) => open_failed(app, &target, &e),
            }
        }
    }
}

/// The connect's folders did not become a place: the handover ends (its master closes) and
/// one error notice names the target and why.
fn open_failed(app: &mut App, target: &str, error: &str) {
    let text = app.tf(
        "rconnect.open_failed",
        &[("target", &target), ("error", &error)],
    );
    end_handover(app, false);
    app.error(text);
}

/// Opens no folder on the handover's helper (tests: the end of a connect that opened none).
#[cfg(test)]
pub(crate) fn open_no_folder(app: &mut App) {
    open_folders(app, Vec::new());
}

/// The opened folders without the file system (they are server paths, compared as stored like
/// `Workspace::add_checked`): a folder that repeats, sits in or holds an earlier one is left
/// out by the workspace's own nesting rule (`workspace::check_against`). `None` without a
/// folder. Never a `Workspace`: that would be LOCAL's, and its folders would come out as
/// paths of this disk.
fn distinct_folders(paths: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for p in paths {
        let earlier = kept.iter().map(|k| (k.clone(), ""));
        if crate::workspace::check_against(&p, earlier).is_ok() {
            kept.push(p);
        }
    }
    (!kept.is_empty()).then_some(kept)
}

/// Ends a handover that did not reach the window: the master closes (on a worker), the login
/// tab closes; `cancelled`: the user ended it, which one notice says.
fn end_handover(app: &mut App, cancelled: bool) {
    let Some(h) = app.remote_ui.handover.take() else {
        return;
    };
    let backend = Arc::clone(&app.remote_ui.backend);
    let link = h.link;
    std::thread::spawn(move || backend.close(&link));
    close_login(app);
    if cancelled {
        let text = app.tf("rconnect.cancelled", &[("target", &h.target)]);
        app.notify(NoticeLevel::Info, text);
    }
    app.dirty = true;
}

/// The connect's folders are open on the helper (plan ssh-ws §2 Connect): the window stays
/// local and gains an SSH place for the target ([`App::add_ssh`]) with these folders, the
/// hidden login tab, the link and its reconnect supervisor, and its `SSH: <target>` tab; the
/// folders go first in the recent remote list (AC-S1, AC-R20). No question is asked: the local
/// workspace and its tabs are untouched. `refill`: the place already on this target takes it
/// instead ([`App::refill_ssh`]), with `missing` as its folders the server does not have; a
/// link it still holds (dropped, or back by itself meanwhile) is ended first.
fn add_place(
    app: &mut App,
    refill: Option<crate::places::PlaceId>,
    folders: Vec<PathBuf>,
    missing: Vec<PathBuf>,
) {
    let Some(h) = app.remote_ui.handover.take() else {
        return;
    };
    if let Some(id) = refill {
        retire_link(app, id);
    }
    let helper_dir = h.reconnect.install_dir.clone();
    let connector = app.remote_ui.backend.connector(&h.link, h.reconnect);
    let life = lifecycle::life_of(&h.remote, h.fs.clone(), connector);
    let login_tab = app.remote_ui.login_tab.take();
    let new = crate::places::NewSsh {
        target: h.target.clone(),
        remote: h.remote,
        server: h.fs,
        link: Some(h.link.clone()),
        life: Some(life),
        login_tab,
        folders: folders.clone(),
    };
    let added = match refill {
        Some(id) => app.refill_ssh(id, new, missing),
        None => app.add_ssh(new),
    };
    let refused = match added {
        Ok(id) => {
            app.remote_ui.helper_dirs.retain(|(p, _)| *p != id);
            app.remote_ui.helper_dirs.push((id, helper_dir));
            app.remote_ui.record_recent(&h.target, folders);
            crate::commands::explorer::reveal_section(app, id);
            return;
        }
        Err(refused) => *refused,
    };
    // Never reached with a server file system; ends the whole connection like a refused
    // place: the login tab is closed and reaped, then on a worker the supervisor stops, the
    // helper ends and the master closes.
    app.remote_ui.login_tab = refused.login_tab;
    close_login(app);
    let backend = Arc::clone(&app.remote_ui.backend);
    let link = h.link;
    let sup = refused.life.and_then(|mut l| l.take_supervisor());
    let remote = refused.remote;
    std::thread::spawn(move || {
        if let Some(sup) = sup {
            sup.stop();
        }
        remote.shutdown(true);
        backend.close(&link);
    });
    let error = app.t("rconnect.err_place").to_string();
    let text = app.tf(
        "rconnect.open_failed",
        &[("target", &h.target), ("error", &error)],
    );
    app.error(text);
}

/// How long the window's close waits for each `ssh -O exit` (it stays on this machine; a hung
/// one must not hold the exit).
pub const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Runs `f` on a thread and waits for it at most [`CLOSE_WAIT`] (a hung ssh or helper must
/// not hold the window).
fn bounded(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(CLOSE_WAIT);
}

/// How long a closed place's end waits for its helper to end every process of the place
/// (`Shutdown`): the call's own deadline, which covers the helper's whole kill ladder (SIGKILL
/// 5 s after the hang-up, SEC-R20), so the link closes, a forgotten helper is removed and the
/// login is hung up only once the helper ended (SEC-S4).
const HELPER_END_WAIT: Duration = vr_remote::session::SHUTDOWN_DEADLINE;

/// How often the wait for a helper's end looks whether the window closes.
const WINDOW_CHECK: Duration = Duration::from_millis(50);

/// The longest a closed place's end runs on its worker ([`end_later`]): its supervisor's stop,
/// its helper's end, its watches and its link's close.
#[cfg(test)]
const END_WAIT: Duration = HELPER_END_WAIT.saturating_add(CLOSE_WAIT.saturating_mul(3));

/// Runs the helper's end `f` on a thread and waits for it at most [`HELPER_END_WAIT`]; once
/// `window_closing` is set, at most [`CLOSE_WAIT`] from the start, like every other step of the
/// window's close.
fn bounded_helper_end(window_closing: &AtomicBool, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    let started = Instant::now();
    loop {
        let limit = if window_closing.load(Ordering::Acquire) {
            CLOSE_WAIT
        } else {
            HELPER_END_WAIT
        };
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return;
        }
        match rx.recv_timeout(left.min(WINDOW_CHECK)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Runs `backend.close(link)` and waits for it at most [`CLOSE_WAIT`].
fn close_now(backend: &Arc<dyn Backend>, link: Link) {
    let backend = Arc::clone(backend);
    bounded(move || backend.close(&link));
}

/// What ends with a place's connection, taken out of it on the UI thread: its supervisor, its
/// `Remote` (the helper and every process of the place), its ssh link, its watches and git
/// (each release on a live link is a server call, so they go only once the helper is gone) and
/// vr-ide's own login ssh of it (with vr-ide's master that ssh is the master: it is hung up
/// last, after the helper's shutdown and `-O exit` went over it, SEC-S4).
struct Ending {
    supervisor: Option<vr_remote::supervisor::Supervisor>,
    remote: Remote,
    link: Option<Link>,
    watch: Option<crate::git::PlaceGitWatch>,
    git: Option<crate::git::GitState>,
    login: Option<vr_term::Terminal>,
    /// Forget SSH target: the helper is removed over the link once it ended, before the link
    /// closes ([`forget`]).
    uninstall: Option<forget::Uninstall>,
}

/// Takes the connection of a live place apart for [`end_later`].
fn ending_of(live: crate::places::Live) -> Ending {
    let mut live = live;
    Ending {
        supervisor: live.life.take().and_then(|mut l| l.take_supervisor()),
        remote: live.remote.clone(),
        link: live.link.take(),
        watch: None,
        git: None,
        login: None,
        uninstall: None,
    }
}

/// Ends a place's connection on a worker (plan ssh-ws §2 Close), in this order: the supervisor
/// stops, the helper ends every process of the place (`remote.shutdown`), the watches and git
/// let go (the session is closed: nothing waits on the server), a forgotten target's helper is
/// removed over the link (its own deadline; its outcome goes back to [`forget::tick`]), the
/// backend closes the link, which sends `ssh -O exit` only to a master vr-ide owns (with the
/// user's own ControlPath nothing is sent, m1), and last vr-ide's login ssh is hung up. The
/// helper's end is bounded by [`HELPER_END_WAIT`] (by [`CLOSE_WAIT`] once the window closes),
/// each other server step by [`CLOSE_WAIT`]; the window's close waits for the worker
/// ([`shutdown`]).
fn end_later(app: &mut App, end: Ending) {
    let backend = Arc::clone(&app.remote_ui.backend);
    let window_closing = Arc::clone(&app.remote_ui.window_closing);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ending {
            supervisor,
            remote,
            link,
            watch,
            git,
            login,
            uninstall,
        } = end;
        if let Some(sup) = supervisor {
            bounded(move || sup.stop());
        }
        bounded_helper_end(&window_closing, move || remote.shutdown(true));
        bounded(move || drop((watch, git)));
        if let (Some(u), Some(link)) = (uninstall, link.as_ref()) {
            let _ = u.done.send(backend.uninstall(link, &u.dir).ok());
        }
        if let Some(link) = link {
            close_now(&backend, link);
        }
        let _ = tx.send(());
        drop(login);
    });
    app.remote_ui.closing.push(rx);
}

/// SSH place `ws`, already out of the window, ends: its connection, watches, git and vr-ide's
/// own login ssh of it, all on a worker ([`end_later`]). With `then` (Forget SSH target) the
/// place's helper is removed over its link once the helper ended; a place without a connection
/// has no link to remove it over: `then` is dropped, which its receiver reads as "not removed".
pub(crate) fn end_place_then(
    app: &mut App,
    ws: crate::places::SshWorkspace,
    then: Option<forget::Uninstall>,
) {
    let mut ws = ws;
    let login = ws.login_tab.take().and_then(TermTab::into_terminal);
    let watch = ws.watch.take();
    ws.watch_rx = None;
    let git = std::mem::take(&mut ws.git);
    let state = std::mem::replace(
        &mut ws.state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    let end = match state {
        crate::places::SshState::Live(live) => ending_of(*live),
        // No connection: only what it still holds goes, off the UI thread all the same.
        crate::places::SshState::Disconnected { .. } => {
            drop_later((watch, git, login));
            return;
        }
    };
    end_later(
        app,
        Ending {
            watch,
            git: Some(git),
            login,
            uninstall: then,
            ..end
        },
    );
}

/// Drops `held` on a thread of its own (a watch release or a terminal's reaping must not hold
/// the UI thread).
fn drop_later(held: impl Send + 'static) {
    std::thread::spawn(move || drop(held));
}

/// SSH place `id` is about to take a new connection to its target: the link it still holds
/// (dropped, needing a login, or back by itself) ends, with its watches (released on the
/// worker, started again on the new link), the login tab opened again for it and its old `SSH:`
/// tab (a server PTY is never reattached after a drop, D32; the new connection opens the
/// place's tab again), so one place never has two connections.
fn retire_link(app: &mut App, id: crate::places::PlaceId) {
    app.remote_ui.pending_login.retain(|p| *p != id);
    for i in (0..app.terminal.tabs.len()).rev() {
        let t = &app.terminal.tabs[i];
        if t.login_of == Some(id) || t.role() == terminal::TermRole::SshMain(id) {
            terminal::close_tab(app, i);
        }
    }
    let Some(ws) = app.places.ssh_mut(id) else {
        return;
    };
    let state = std::mem::replace(
        &mut ws.state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    let crate::places::SshState::Live(live) = state else {
        return;
    };
    let watch = ws.watch.take();
    ws.watch_rx = None;
    ws.watch_failed = false;
    crate::commands::explorer::forget_section_watches(app, id);
    let end = ending_of(*live);
    end_later(app, Ending { watch, ..end });
}

/// The window closes with SSH places open (plan ssh-ws §2, SEC-R20, SEC-R24): each place's
/// supervisor stops and is waited for, its helper ends every process of the place, then its
/// watches and git let go on that same worker (each release on a live link is a server call,
/// so none runs on the UI thread or before the helper is gone), and its hidden login tab goes
/// to the panel so the terminal shutdown hangs it up and reaps it. Each step is bounded by
/// [`CLOSE_WAIT`]. Returns the places' links for `ssh -O exit`.
fn end_places(app: &mut App) -> Vec<Link> {
    let mut links = Vec::new();
    let mut logins = Vec::new();
    for id in app.places.ids() {
        let Some(ws) = app.places.ssh_mut(id) else {
            continue;
        };
        logins.extend(ws.login_tab.take());
        let watch = ws.watch.take();
        ws.watch_rx = None;
        let git = std::mem::take(&mut ws.git);
        let crate::places::SshState::Live(live) = &mut ws.state else {
            bounded(move || drop((watch, git)));
            continue;
        };
        if let Some(sup) = live.life.take().and_then(|mut l| l.take_supervisor()) {
            bounded(move || sup.stop());
        }
        let remote = live.remote.clone();
        bounded(move || {
            remote.shutdown(true);
            drop((watch, git));
        });
        links.extend(live.link.take());
    }
    app.terminal.tabs.extend(logins);
    links
}

/// Waits for the ends of closed places still on their workers, each at most `each`.
fn wait_closing(app: &mut App, each: Duration) {
    for rx in std::mem::take(&mut app.remote_ui.closing) {
        let _ = rx.recv_timeout(each);
    }
}

/// The ends of the places closed so far have run (tests: their spies are read after this).
#[cfg(test)]
pub(crate) fn wait_closed(app: &mut App) {
    wait_closing(app, END_WAIT);
}

/// The window closes: the master of a connect in progress, of a handover or of an SSH place is
/// closed before the process goes (`-O exit`, which also removes the control folder, each
/// bounded by [`CLOSE_WAIT`]); every login tab, shown or kept out of view, is put in the panel
/// so the terminal shutdown hangs it up and reaps it. Places closed earlier finish their own
/// ends first, their helpers' ends now bounded by [`CLOSE_WAIT`] like each of their other
/// steps.
pub fn shutdown(app: &mut App) {
    app.remote_ui.leaving = None;
    app.remote_ui.pending_login.clear();
    app.remote_ui.window_closing.store(true, Ordering::Release);
    wait_closing(app, CLOSE_WAIT * 4);
    let backend = Arc::clone(&app.remote_ui.backend);
    // No reconnect may start while the master closes, and none may outlive the window.
    let mut links = end_places(app);
    if let Some(mut c) = app.remote_ui.connect.take() {
        links.extend(c.take_link());
        // Workers stop; CloseLogin is not acted on here: the tab stays for the reaping.
        drop(c.abort());
    }
    if let Some(h) = app.remote_ui.handover.take() {
        links.push(h.link);
    }
    if let Some(tab) = app.remote_ui.login_tab.take() {
        app.terminal.tabs.push(tab);
    }
    for link in links {
        close_now(&backend, link);
    }
}

#[cfg(test)]
mod distinct_folders_tests {
    use super::*;

    /// S13c: the opened server folders are deduplicated as stored, like `add_checked`: a
    /// repeat, a folder inside and a folder holding an earlier one are left out.
    #[test]
    fn distinct_folders_keeps_the_first_of_overlapping_server_folders() {
        let p = |s: &str| PathBuf::from(s);
        let got = distinct_folders(vec![
            p("/home/bob/proj"),
            p("/home/bob/proj/src"),
            p("/home/bob/web"),
            p("/home/bob/proj"),
            p("/home/bob"),
            p("/home/bob/projects"),
        ]);
        assert_eq!(
            got,
            Some(vec![
                p("/home/bob/proj"),
                p("/home/bob/web"),
                p("/home/bob/projects")
            ])
        );
        assert_eq!(distinct_folders(Vec::new()), None);
    }
}
