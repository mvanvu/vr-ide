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

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use vr_config::AiTool;

use super::spawn::{self, StartMode};
use super::team::{self, TeamError, TeamLock};
use super::{accounts, picker};
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};
use crate::ui::safe_text::sanitize;

/// What the worker thread answers: the verified copy and the shared team lock, or why not.
type Checked = Result<(PathBuf, TeamLock), TeamError>;

/// A team start waiting for its copy check.
pub(crate) struct Pending {
    rx: Receiver<Checked>,
    account: Option<String>,
    root: PathBuf,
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
    if app.ai.team_start.is_some() {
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
fn team_tool(app: &App) -> Result<AiTool, String> {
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

/// Checks the copy on a thread of its own; [`poll`] starts the session with its answer.
pub(crate) fn launch(app: &mut App, account: Option<String>, root: PathBuf) {
    if app.ai.team_start.is_some() {
        app.info(app.t("team.already"));
        return;
    }
    let Some(state) = app.ai.state_dir.clone() else {
        app.error(app.t("team.no_state"));
        return;
    };
    let (tx, rx) = mpsc::channel();
    // When the window stops waiting (it quit), the send fails and the lock is dropped with it.
    let spawned = std::thread::Builder::new()
        .name("team-ensure".into())
        .spawn(move || {
            let _ = tx.send(team::ensure_locked(&state));
        });
    if let Err(e) = spawned {
        app.error(app.tf("team.err_thread", &[("error", &e)]));
        return;
    }
    app.ai.team_start = Some(Pending { rx, account, root });
}

/// Run on each pass of the loop: a copy check that answered starts its session, or shows why
/// it could not. True when something changed.
pub fn poll(app: &mut App) -> bool {
    let Some(p) = &app.ai.team_start else {
        return false;
    };
    let got = match p.rx.try_recv() {
        Ok(r) => Some(r),
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => None,
    };
    let Some(p) = app.ai.team_start.take() else {
        return false;
    };
    finish(app, got, p.account, p.root);
    true
}

/// Starts the team session on the checked copy. `None`: the worker ended without an answer.
fn finish(app: &mut App, got: Option<Checked>, account: Option<String>, root: PathBuf) {
    let (dir, lock) = match got {
        Some(Ok(checked)) => checked,
        Some(Err(e)) => {
            app.error(error_text(app, &e));
            return;
        }
        None => {
            app.error(app.t("team.err_failed"));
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
            spawn::Kind::Team { plugin_dir: &dir },
        )
    });
    // The child has been spawned, or never will be. Its cmdline now names the copy and keeps
    // cleanup away from it (SEC-T7).
    drop(lock);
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
