//! The SSH workspace of a window (02_plan-remote.md): connecting, the window's remote state
//! and its life after a drop. The place itself (`App::place`) and the command guard live in
//! [`crate::place`] and [`crate::place_table`].
//!
//! R20 registers the hooks; the connect flow (R28) and the lifecycle (R29) fill these files.
//! The connect core here is driven by the app wiring: [`start`] on a user action, [`tick`]
//! from `App::tick`, the input functions while the popup is modal, and [`take_events`] for
//! what the window must do (login tab, switch of the window).

pub mod connect;
pub mod lifecycle;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseEvent};

use crate::app::{App, NoticeLevel};
use crate::ssh::remote_recent;
use crate::ui::dialog::Outcome as DialogOutcome;
use connect::{Backend, Connect, Event, Notice, Outcome, Request, SshBackend, Stage, StartError};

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
}

impl Default for RemoteUi {
    fn default() -> Self {
        RemoteUi {
            connect: None,
            backend: Arc::new(SshBackend),
            events: Vec::new(),
            recent_file: None,
            recent: Vec::new(),
        }
    }
}

impl std::fmt::Debug for RemoteUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteUi")
            .field("connecting", &self.connect.as_ref().map(|c| &c.target))
            .field("recent", &self.recent.len())
            .finish_non_exhaustive()
    }
}

impl RemoteUi {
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
}

/// Starts a connect the user asked for. A bad target or install folder, or a connect already
/// in progress, gives one notice and starts nothing.
pub fn start(app: &mut App, req: Request) -> bool {
    if app.remote_ui.connect.is_some() {
        let text = app.t("rconnect.busy");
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

/// One pass of the remote side, from `App::tick`: connection progress, link events.
pub fn tick(app: &mut App, _now: Instant) {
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
/// progress); the event loop then polls at the terminal rate.
pub fn busy(app: &App) -> bool {
    app.remote_ui.connect.is_some()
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

/// The host list for `typed`: a typed valid target first (or the "not a valid target" row when
/// it names no listed host), then recent remote workspaces, then the hosts of the ssh config,
/// each filtered by the typed text. With nothing to list: the empty-state row.
pub fn host_rows(app: &App, config_hosts: &[String], typed: &str) -> Vec<HostRow> {
    let typed = typed.trim();
    let needle = typed.to_lowercase();
    let matches = |s: &str| needle.is_empty() || s.to_lowercase().contains(&needle);
    let mut rows = Vec::new();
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
        let folders: Vec<String> = e
            .folders
            .iter()
            .map(|f| crate::ui::safe_text::sanitize(&f.to_string_lossy()))
            .collect();
        rows.push(HostRow {
            label: format!("{}  {}", e.host, folders.join(", ")),
            hint: app.t("ssh.row_recent").to_string(),
            pick: HostPick::Recent(i),
        });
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
