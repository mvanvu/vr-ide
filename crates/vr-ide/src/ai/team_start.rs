//! "AI: Start Team" (T4a, D100): a claude session in the workspace folder with the team built
//! into vr-ide. The session gets `--plugin-dir <verified copy>` and, for a new conversation,
//! `/vr-team:dev-team` as its first prompt.
//!
//! The account and the folder are chosen as for `/ai claude`, in the same picker, which then
//! lists only claude. The copy is checked off the UI thread, because `team::ensure_locked` can
//! wait up to 2 s for another vr-ide's cleanup. The loop picks up the answer in [`poll`] and
//! starts the session while the team lock is still held. The lock is dropped as soon as the
//! child is spawned (T3 contract), and neither the lock nor the path is kept in the session
//! (SEC-T8).
//!
//! A team tab stays a team tab (T4b, AC-T3): its Enter-restart, its account switch and its
//! reopening from the session file check the copy the same way ([`Then`]) before the run starts.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use vr_config::AiTool;

use super::spawn::{self, StartMode};
use super::team::{self, TeamError, TeamLock};
use super::{accounts, picker};
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};
use crate::session::AiSession;
use crate::ui::safe_text::sanitize;

/// What the worker thread answers: the verified copy and the shared team lock, or why not.
type Checked = Result<(PathBuf, TeamLock), TeamError>;

/// A copy check that takes longer than this says so once ("starting…").
pub(crate) const STARTING_AFTER: Duration = Duration::from_millis(300);

/// What starts once the copy is checked.
pub(crate) enum Then {
    /// "AI: Start Team": a new tab on `account` in `root`.
    New {
        account: Option<String>,
        root: PathBuf,
    },
    /// Enter on the exited team tab `serial`: its run starts again ([`super::restart_team`]).
    Restart { serial: u64 },
    /// The switch of team tab `serial` starts its run on the next account
    /// ([`super::switch::ensured`]).
    Switch { serial: u64 },
    /// A team tab of the session file reopens ([`super::restore::reopened`]).
    Restore(Box<Reopen>),
}

/// A saved team tab waiting for its copy check, already checked for its tool, account and
/// folder. While it waits, the session file keeps it as it was read.
pub(crate) struct Reopen {
    pub saved: AiSession,
    /// Its place in the saved list ([`super::AiSession::restore_pos`]).
    pub pos: usize,
    pub root: PathBuf,
    pub account: Option<String>,
    /// Checks already answered busy (another vr-ide's cleanup held the lock).
    pub tries: u8,
}

/// A team start waiting for its copy check.
pub(crate) struct Pending {
    rx: Receiver<Checked>,
    pub(crate) then: Then,
    since: Instant,
    told: bool,
}

/// The palette's "AI: Start Team": `/team` without an account.
pub(super) fn command(app: &mut App, _: CmdArgs) -> CmdResult {
    // The texts already name the command, so the palette's title prefix is not added again.
    if let Err(e) = start(app, "") {
        app.error(e);
    }
    Ok(())
}

/// `/team [@account]`. Without an account, a claude that has accounts opens the picker on its
/// accounts, like the picker of `/ai`. A workspace with two folders or none asks for the folder
/// first. Otherwise the start goes straight to the copy check.
pub fn start(app: &mut App, arg: &str) -> Result<(), String> {
    let mut words = arg.split_whitespace();
    let account = words.next();
    if words.next().is_some() {
        return Err(app.t("team.takes").into());
    }
    let tool = team_tool(app)?;
    if app.ai.state_dir.is_none() {
        return Err(app.t("team.no_state").into());
    }
    let named = super::named_accounts(app, &tool.name);
    let account = match account {
        None => None,
        Some(a) => {
            // `@name` as in `/ai claude @name`; the bare name is taken too.
            let a = a.strip_prefix('@').unwrap_or(a);
            let a = accounts::validate(a)
                .map_err(|e| app.tf("team.bad_account", &[("error", &e.message())]))?;
            if !named.iter().any(|n| n == a) {
                return Err(app.tf("team.no_account", &[("name", &sanitize(a))]));
            }
            Some(a.to_string())
        }
    };
    if starting_new(app) {
        app.info(app.t("team.already"));
        return Ok(());
    }
    // With accounts, a start names one (D63): never claude's own config by omission.
    if account.is_none() && !named.is_empty() {
        open_picker(app, None, false);
        return Ok(());
    }
    if picker::asks_folder(app) {
        open_picker(app, account, true);
        return Ok(());
    }
    let root = super::start_folder(app);
    launch(app, account, root);
    Ok(())
}

/// The `claude` entry of `ai_tools`, found on `PATH` (SEC-T12). No other entry is ever used.
pub(crate) fn team_tool(app: &App) -> Result<AiTool, String> {
    let Some(tool) = app
        .settings
        .ai_tools
        .iter()
        .find(|t| t.name == spawn::TEAM_TOOL)
        .cloned()
    else {
        return Err(app.t("team.no_claude").into());
    };
    let path = super::agent_path(app);
    if spawn::resolve(&tool.command, path.as_deref()).is_none() {
        return Err(app.tf("team.not_on_path", &[("command", &sanitize(&tool.command))]));
    }
    Ok(tool)
}

/// The picker in team mode, which lists only claude. With `folder_step`, it opens on the folder
/// step for `account`.
fn open_picker(app: &mut App, account: Option<String>, folder_step: bool) {
    app.ai.pending_add = None;
    let back = match &app.ai.picker {
        Some(p) => p.back,
        None => (!app.ai.sessions.is_empty()).then_some(app.ai.active),
    };
    let folder = super::start_folder(app);
    let prefer = account.as_deref().map(|a| (spawn::TEAM_TOOL, Some(a)));
    let mut p = picker::Picker::build_for(app, folder.clone(), prefer, back, true);
    if folder_step {
        let mut step =
            picker::FolderStep::build(app, spawn::TEAM_TOOL, account.as_deref(), &folder);
        step.new_only = true;
        p.folders = Some(step);
    }
    app.ai.picker = Some(p);
    app.ai.active = app.ai.sessions.len();
    super::reveal(app);
}

/// An "AI: Start Team" for a new tab is waiting for its check.
fn starting_new(app: &App) -> bool {
    app.ai
        .team_start
        .iter()
        .any(|p| matches!(p.then, Then::New { .. }))
}

/// The run of team tab `serial` already waits for a check (an Enter-restart or its switch).
pub(crate) fn waits_for(app: &App, serial: u64) -> bool {
    app.ai.team_start.iter().any(|p| match p.then {
        Then::Restart { serial: s } | Then::Switch { serial: s } => s == serial,
        _ => false,
    })
}

/// A new team tab: the copy is checked first, [`poll`] starts the session with its answer.
pub(crate) fn launch(app: &mut App, account: Option<String>, root: PathBuf) {
    if starting_new(app) {
        app.info(app.t("team.already"));
        return;
    }
    if let Err(e) = check(app, Then::New { account, root }) {
        app.error(e);
    }
}

/// Checks the copy on a thread of its own for `then`; [`poll`] goes on with its answer. Err:
/// the notice text (nothing waits).
pub(crate) fn check(app: &mut App, then: Then) -> Result<(), String> {
    let Some(state) = app.ai.state_dir.clone() else {
        return Err(app.t("team.no_state").into());
    };
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    let wait = team::seam_lock_wait();
    // When the window stops waiting (it quit), the send fails and the lock is dropped with it.
    let spawned = std::thread::Builder::new()
        .name("team-ensure".into())
        .spawn(move || {
            #[cfg(test)]
            team::seam_set_lock_wait(wait);
            let _ = tx.send(team::ensure_locked(&state));
        });
    if let Err(e) = spawned {
        return Err(app.tf("team.err_thread", &[("error", &e)]));
    }
    app.ai.team_start.push(Pending {
        rx,
        then,
        since: Instant::now(),
        told: false,
    });
    Ok(())
}

/// Run on each pass of the loop: each copy check that answered goes on with what it was for,
/// or shows why it could not; one that takes long says so once. True when something changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    let mut i = 0;
    while i < app.ai.team_start.len() {
        let p = &mut app.ai.team_start[i];
        let got = match p.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => {
                if !p.told && p.since.elapsed() >= STARTING_AFTER {
                    p.told = true;
                    // One notice however many checks wait.
                    let shown = app.ai.team_start.iter().filter(|p| p.told).count();
                    if shown == 1 {
                        app.info(app.t("team.starting"));
                        changed = true;
                    }
                }
                i += 1;
                continue;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        let p = app.ai.team_start.remove(i);
        finish(app, got, p.then);
        changed = true;
    }
    changed
}

/// Goes on with `then` on the checked copy. `None`: the worker ended without an answer. The
/// lock is held until the run has been spawned (or never will be), then dropped.
fn finish(app: &mut App, got: Option<Checked>, then: Then) {
    let busy = matches!(got, Some(Err(TeamError::Busy)));
    let checked = match got {
        Some(Ok(checked)) => Ok(checked),
        Some(Err(e)) => Err(error_text(app, &e)),
        None => Err(app.t("team.err_failed").to_string()),
    };
    let dir = checked
        .as_ref()
        .map(|(d, _)| d.as_path())
        .map_err(Clone::clone);
    match then {
        Then::New { account, root } => start_new(app, dir, account, root),
        Then::Restart { serial } => super::restart_team(app, serial, dir),
        Then::Switch { serial } => super::switch::ensured(app, serial, Instant::now(), dir, busy),
        Then::Restore(job) => super::restore::reopened(app, *job, dir, busy),
    }
    // The child has been spawned, or never will be. Its cmdline now names the copy and keeps
    // cleanup away from it (SEC-T7).
    drop(checked);
}

/// Starts the new team tab on the checked copy.
fn start_new(app: &mut App, dir: Result<&Path, String>, account: Option<String>, root: PathBuf) {
    let dir = match dir {
        Ok(dir) => dir,
        Err(e) => {
            app.error(e);
            return;
        }
    };
    // The settings may have changed while the copy was checked.
    let name = Some(app.t("team.tab_name").to_string());
    let started = team_tool(app).and_then(|tool| {
        super::spawn_kind(
            app,
            &tool,
            account,
            spawn::Start::Mode(StartMode::New),
            &root,
            name,
            spawn::Kind::Team { plugin_dir: dir },
        )
    });
    match started {
        Ok(()) => {
            app.ai.picker = None;
            app.ai.active = app.ai.sessions.len() - 1;
            super::reveal(app);
        }
        Err(e) => app.error(app.tf("team.start_failed", &[("error", &e)])),
    }
}

/// One notice per [`TeamError`]; the details come from the check and are shown sanitized.
fn error_text(app: &App, e: &TeamError) -> String {
    match e {
        TeamError::StateDir(m) => app.tf("team.err_state_dir", &[("detail", &sanitize(m))]),
        TeamError::TeamDir(m) => app.tf("team.err_team_dir", &[("detail", &sanitize(m))]),
        TeamError::Symlink(p) => app.tf("team.err_symlink", &[("path", &sanitize(p))]),
        TeamError::Write(m) => app.tf("team.err_write", &[("detail", &sanitize(m))]),
        TeamError::Unverified(m) => app.tf("team.err_unverified", &[("detail", &sanitize(m))]),
        TeamError::Busy => app.t("team.err_busy").to_string(),
    }
}

/// Tests: waits for the answer of the first waiting check and goes on with it, whatever order
/// the threads answer in (the loop takes them as they come).
#[cfg(test)]
pub(crate) fn finish_first(app: &mut App) {
    let p = app.ai.team_start.remove(0);
    let got = p.rx.recv_timeout(Duration::from_secs(10)).ok();
    finish(app, got, p.then);
}

// ---------------------------------------------------------------- native leader (P2-9)

/// One native leader run's grant (P2-9, SEC-O4, SEC-O5): the leader token the team server
/// issued for this run and the `--mcp-config` file that hands it to the bridge. Held by the
/// session in memory only, never in the session file; a new run gets a new grant and the old
/// token is revoked ([`retire`]). Dropping it removes the config file.
pub(crate) struct Grant {
    token: crate::orch::mcp::Token,
    config: PathBuf,
    /// The leader's process was bound as the token's root (its tree gets the leader role).
    pub(crate) bound: bool,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("config", &self.config)
            .field("bound", &self.bound)
            .finish_non_exhaustive()
    }
}

impl Grant {
    /// The `--mcp-config` file of this run.
    pub(crate) fn config(&self) -> &Path {
        &self.config
    }

    #[cfg(test)]
    pub(crate) fn token(&self) -> &crate::orch::mcp::Token {
        &self.token
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        crate::orch::runtime::remove_leader_config(&self.config);
    }
}

/// Why a team leader starts on the prose path (AC-O10, AC-O12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Prose {
    /// Another vr-ide holds this repo's orchestrator lock.
    Viewer,
    /// No team runtime with tools for this folder here (no `.vr-team/` yet, another folder,
    /// the control socket did not start, or an SSH window).
    Off,
    /// The grant could not be set up.
    Failed(String),
}

/// A grant for a team leader starting in `root` (canonical): only when this window is local and
/// this process holds the orchestrator lock of that repo with its server running (AC-O10..12,
/// SEC-O13). A fresh leader token on every call (start, restart, switch, restore).
// place: local-only (SEC-O13): an SSH window never reaches the runtime.
pub(crate) fn leader_grant(app: &App, root: &Path) -> Result<Grant, Prose> {
    if app.is_remote() {
        return Err(Prose::Off);
    }
    let Some(o) = app.orch.get() else {
        return Err(Prose::Off);
    };
    if !o.serves(root) {
        return Err(Prose::Off);
    }
    if o.role() == crate::orch::runtime::Role::Viewer {
        return Err(Prose::Viewer);
    }
    let Some(server) = o.server() else {
        return Err(Prose::Off);
    };
    let exe = match app.ai.usage_exe.clone() {
        Some(e) => e,
        None => std::env::current_exe().map_err(|e| Prose::Failed(e.to_string()))?,
    };
    let token = server
        .issue(crate::orch::mcp::Role::Leader)
        .map_err(|e| Prose::Failed(e.to_string()))?;
    match crate::orch::runtime::write_leader_config(server.socket_path(), &exe, &token) {
        Ok(config) => Ok(Grant {
            token,
            config,
            bound: false,
        }),
        Err(e) => {
            server.revoke(&token);
            Err(Prose::Failed(e))
        }
    }
}

/// The one notice of a leader that starts on the prose path.
pub(crate) fn prose_notice(app: &mut App, why: &Prose) {
    let text = match why {
        Prose::Viewer => app.t("team_native.viewer").to_string(),
        Prose::Off => app.t("team_native.off").to_string(),
        Prose::Failed(e) => app.tf("team_native.failed", &[("error", &sanitize(e))]),
    };
    app.info(text);
}

/// Binds the grant's token to the leader's PTY child `pid` right after the spawn (SEC-O5):
/// its process tree, and only it, gets the leader role.
pub(crate) fn bind(app: &App, grant: &mut Grant, pid: Option<u32>) {
    #[cfg(test)]
    let pid = pid.filter(|_| !FAIL_BIND.with(std::cell::Cell::get));
    let server = app.orch.get().and_then(|o| o.server());
    grant.bound = match (server, pid) {
        (Some(s), Some(pid)) => s.bind_root(&grant.token, pid),
        _ => false,
    };
}

#[cfg(test)]
thread_local! {
    /// Test seam: [`bind`] fails as for a leader process already gone.
    pub(crate) static FAIL_BIND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Ends a grant: its token is revoked (open bridge connections close) and its config file goes.
pub(crate) fn retire(app: &App, grant: Option<Grant>) {
    let Some(grant) = grant else {
        return;
    };
    if let Some(server) = app.orch.get().and_then(|o| o.server()) {
        server.revoke(&grant.token);
    }
    drop(grant);
}

#[cfg(test)]
#[path = "team_native_tests.rs"]
mod native_tests;
