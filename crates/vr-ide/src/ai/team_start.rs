//! "AI: Start Team" (T4a, D100) and the ai-dev-team snapshot of every local claude start
//! (P4-2a, spec Track T items 4–6).
//!
//! Every claude session vr-ide starts on the local place gets `--plugin-dir <snapshot>`, a
//! read-only ai-dev-team snapshot verified by [`super::plugin_src`]; a session on a server gets
//! none (AC-T11). "AI: Start Team" also gives a new conversation `/ai-dev-team:dev-team` as its
//! first prompt and starts a team run: the run pins the snapshot's commit in a run record
//! ([`super::run_record`]); the team tab's restarts, account switches and reopening, and every
//! worker of the run, use that commit, never a newer one (a newer pull applies to the next run).
//! An ordinary session takes the current snapshot each time it starts.
//!
//! With the AI panel focused on a plain local claude session of a workspace folder (D-WS2-6,
//! [`in_place`]), "AI: Start Team" opens no tab: that session's run is restarted as a team run
//! on its own account and conversation through the switch machine ([`super::switch::to_team`])
//! and gets the first prompt typed once, since a leader's grant, environment and settings exist
//! only from its process start.
//!
//! The account and the folder are chosen as for `/ai claude`, in the same picker, which then
//! lists only claude. The snapshot is obtained off the UI thread ([`check`]): it runs local git,
//! hashes the snapshot's files, may wait up to 2 s for a cleanup's lock and, before the very
//! first download, up to [`FIRST_WAIT`] for it. The loop picks up the answer in [`poll`] and
//! starts the session while the snapshot's spawn lock is still held. The lock is dropped as soon
//! as the child is spawned (T3 contract), and neither the lock nor the path is kept in the
//! session (SEC-T8). An ordinary session without a snapshot starts without the plugin, with the
//! source's one notice; a team run never starts without its snapshot.
//!
//! [`poll`] also runs the source's timer: at the first pass the cleanup of old snapshots (keeping
//! every run record's commit) and the release of kept tips, then a due fetch offered every
//! [`PREFETCH_EVERY`] (the source itself fetches at most once per `FETCH_EVERY`), and the
//! source's notices shown.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use vr_config::AiTool;

use super::plugin_src::{self, PluginError, PluginNotice, PluginSource, Snapshot};
use super::run_record::{self, RunId};
use super::spawn::{self, StartMode};
use super::team::TeamError;
use super::{accounts, picker};
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};
use crate::session::AiSession;
use crate::ui::safe_text::sanitize;

/// What the worker thread answers.
type Checked = Result<Got, Failed>;

/// A snapshot (or, for an ordinary session, none) and the run it belongs to.
struct Got {
    snapshot: Option<Snapshot>,
    /// The team run whose record names the snapshot's commit (team starts only).
    run: Option<RunId>,
    /// `run` was made by this check: once the start went on, a record no tab holds goes.
    fresh: bool,
    notes: Vec<Note>,
}

/// Why a team start cannot go on.
struct Failed {
    text: String,
    /// Another vr-ide's cleanup (or this one's at start) held the spawn lock: passing.
    busy: bool,
    notes: Vec<Note>,
}

/// One message of the plugin source for the notice path.
struct Note {
    warn: bool,
    text: String,
}

impl Note {
    fn of(n: PluginNotice) -> Note {
        Note {
            warn: !matches!(
                n,
                PluginNotice::Updated { .. } | PluginNotice::Reexported { .. }
            ),
            text: n.to_string(),
        }
    }
}

/// Which snapshot a start needs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Need {
    /// An ordinary session: the current one, or none.
    Current,
    /// A new team run (or a team tab from before run records): the current one, pinned now.
    NewRun,
    /// A team run's restart, switch or reopening: the commit its record names.
    Pinned(RunId),
}

/// How long a start waits for the very first download of ai-dev-team (AC-T3).
pub(crate) const FIRST_WAIT: Duration = plugin_src::FETCH_TIMEOUT;
/// How often [`poll`] offers the source a fetch. The source starts one only when the last was
/// at least `FETCH_EVERY` ago, so a remote commit reaches the next session within that period
/// plus this (AC-T2).
pub(crate) const PREFETCH_EVERY: Duration = Duration::from_secs(10);

/// A check that takes longer than this says so once ("starting…").
pub(crate) const STARTING_AFTER: Duration = Duration::from_millis(300);

/// The plugin source of this window and its timer.
#[derive(Default)]
pub(crate) struct PluginSlot {
    /// `None`: no state folder, settings refused, a remote window, or (tests) none installed.
    pub(crate) source: Option<PluginSource>,
    /// The state folder, repository and branch the source was made for.
    #[cfg_attr(test, allow(dead_code))]
    key: Option<(PathBuf, String, String)>,
    /// The start-time cleanup was started (once per window).
    pub(crate) started: bool,
    /// When [`poll`] next offers a fetch.
    pub(crate) next_prefetch: Option<Instant>,
}

/// What a check hands to the start it was for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ready<'a> {
    /// The verified snapshot, its spawn lock held by [`poll`] until the start returns.
    pub plugin_dir: Option<&'a Path>,
    /// The team run the snapshot was pinned for.
    pub run: Option<&'a RunId>,
}

impl<'a> Ready<'a> {
    /// A team start of a tab that is a team tab, else an ordinary one with or without the
    /// plugin.
    pub(crate) fn kind(self, team: bool) -> spawn::Kind<'a> {
        spawn::Kind::of(team, self.plugin_dir)
    }
}

/// What starts once the snapshot is obtained.
pub(crate) enum Then {
    /// A new tab of `tool` (claude) on `account` in `root`; `team`: "AI: Start Team".
    New {
        tool: String,
        account: Option<String>,
        root: PathBuf,
        mode: StartMode,
        team: bool,
    },
    /// Enter on the exited team tab `serial`: its run starts again ([`super::restart_team`]).
    Restart { serial: u64 },
    /// The switch of team tab `serial` starts its run on the next account
    /// ([`super::switch::ensured`]).
    Switch { serial: u64 },
    /// "AI: Start Team" in plain claude tab `serial` (D-WS2-6): its ended run starts again as a
    /// new team run on its own account ([`super::switch::to_team`], [`super::switch::ensured`]).
    Promote { serial: u64 },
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
    /// For a team tab (its slow check says so once).
    team: bool,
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
    start_at(app, arg, Instant::now())
}

/// [`start`] at `now`, the time the event loop passes its other steps: a promote of the focused
/// tab judges that tab's idle point on the same clock its screen reads were taken on.
pub(crate) fn start_at(app: &mut App, arg: &str, now: Instant) -> Result<(), String> {
    // place: local-only (SEC-O13); checked first, before the picker or any plugin source.
    // The team runs on this machine only (plan ssh-ws §3): refused while an SSH workspace is
    // the active place, with the table's own notice, before any picker or check.
    let rule = crate::place_table::command("ai.start_team");
    if let crate::place_table::Where::LocalOnly(feature) = rule
        && !crate::place::allowed_at(rule, app.active_place())
    {
        return Err(crate::place::not_available(app.lang(), feature));
    }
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
    if let Some(who) = waits_here(app) {
        app.info(waiting_text(app, &who));
        return Ok(());
    }
    // D-WS2-6: the focused plain claude session of a workspace folder becomes the leader, on
    // its own account and conversation, instead of a new tab.
    if let Some(i) = in_place(app, account.as_deref()) {
        // What can be checked now is checked before the user's run is touched (AC-T2): the
        // team's copy needs this window's plugin source.
        if plugin_source(app).is_none() {
            return Err(no_source());
        }
        super::switch::to_team(app, i, now)?;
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

/// D-WS2-6: the session "AI: Start Team" turns into the team leader in place, decided here and
/// never asked: the AI panel has the focus (the palette over it counts) on a claude session of
/// this machine that is not a team tab and has no switch under way, its folder is one of the
/// workspace's local folders, no team tab of that folder runs in this window, and `account`
/// (`/team @name`) is none or the session's own. Anything else starts a new team tab as before.
fn in_place(app: &App, account: Option<&str>) -> Option<usize> {
    if !super::has_focus(app) {
        return None;
    }
    let i = app.ai.active;
    let s = app.ai.active_session()?;
    if s.tool != spawn::TEAM_TOOL || s.team || s.switch.busy() {
        return None;
    }
    if !super::session_place(app, s).is_local() {
        return None;
    }
    if account.is_some_and(|a| s.account.as_deref() != Some(a)) {
        return None;
    }
    let root = s.root.as_path();
    // Both canonical: a root as it was added, a session's folder as it started.
    let in_workspace = app
        .workspace
        .roots()
        .iter()
        .any(|r| r.local_path() == Some(root));
    let team_runs = app
        .ai
        .sessions
        .iter()
        .any(|t| t.team && t.running() && t.root == root);
    (in_workspace && !team_runs).then_some(i)
}

/// The label of a tab of folder `root` whose promote waits for its idle point
/// ([`super::switch::to_team`], at most [`super::switch::IDLE_WAIT`]).
fn promote_waits(app: &App, root: &Path) -> Option<String> {
    let i = app
        .ai
        .sessions
        .iter()
        .position(|s| s.root == root && s.switch.waits_for_idle())?;
    Some(app.ai.label(i))
}

/// A second Start Team from a focused plain claude tab whose folder already has a promote
/// waiting for its idle point (that tab itself or another one of the folder): the label of the
/// waiting tab. Such a start waits with it and says so; a start for another folder goes on.
fn waits_here(app: &App) -> Option<String> {
    if !super::has_focus(app) {
        return None;
    }
    let s = app.ai.active_session()?;
    if s.tool != spawn::TEAM_TOOL || s.team {
        return None;
    }
    promote_waits(app, &s.root)
}

/// The notice for a Start Team held back by the promote of tab `who` waiting for its idle
/// point.
fn waiting_text(app: &App, who: &str) -> String {
    let minutes = super::switch::IDLE_WAIT.as_secs() / 60;
    app.tf(
        "team.in_place_waiting",
        &[("who", &who), ("minutes", &minutes)],
    )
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

/// A new team tab is waiting for its check (ordinary new tabs wait side by side), or a plain
/// tab is becoming the team leader ([`super::switch::to_team`]). A promote still waiting for
/// its tab's idle point holds back only a team of its own folder ([`promote_waits`]): that wait
/// can last up to [`super::switch::IDLE_WAIT`], the steps after it only seconds.
pub(crate) fn starting_new(app: &App) -> bool {
    app.ai
        .team_start
        .iter()
        .any(|p| matches!(p.then, Then::New { team: true, .. } | Then::Promote { .. }))
        || app
            .ai
            .sessions
            .iter()
            .any(|s| s.switch.promoting() && !s.switch.waits_for_idle())
}

/// A start of `tool` waits for a snapshot check before it runs: every local claude start of a
/// team tab, and of an ordinary tab while this window has a plugin source. A session on a
/// server never does (AC-T11: the callers ask for LOCAL starts only), nor a tool other than
/// claude.
pub(crate) fn needs_check(app: &mut App, tool: &str, team: bool) -> bool {
    if tool != spawn::TEAM_TOOL {
        return false;
    }
    team || plugin_source(app).is_some()
}

/// This window's plugin source, made from the settings' `[team]` values on first use and again
/// when they change. `None` without a state folder, or when the settings are refused (one
/// warning; sessions then start without the plugin).
#[cfg(not(test))]
pub(crate) fn plugin_source(app: &mut App) -> Option<PluginSource> {
    let state = app.ai.state_dir.clone()?;
    let team = app.settings.team.clone();
    let key = (
        state.clone(),
        team.plugin_repo.clone(),
        team.plugin_branch.clone(),
    );
    if app.ai.plugin.key.as_ref() != Some(&key) {
        app.ai.plugin.key = Some(key);
        match PluginSource::new(plugin_src::SourceConfig::new(&state, &team)) {
            Ok(s) => app.ai.plugin.source = Some(s),
            Err(e) => {
                app.ai.plugin.source = None;
                app.warn(format!(
                    "ai-dev-team: {}; Claude sessions start without the plugin",
                    sanitize(&e.to_string())
                ));
            }
        }
    }
    app.ai.plugin.source.clone()
}

/// Tests: only the source a test installed ([`super::plugin_fixture`]); never the network.
#[cfg(test)]
pub(crate) fn plugin_source(app: &mut App) -> Option<PluginSource> {
    app.ai.plugin.source.clone()
}

/// The source's timer, on each pass of the loop: the start-time cleanup once, a due fetch every
/// [`PREFETCH_EVERY`], and the notices a background fetch left. True when a notice was shown.
fn plugin_tick(app: &mut App, now: Instant) -> bool {
    // D160: no cleanup or download while the window holds an SSH place and no LOCAL session;
    // both run on the first pass after a LOCAL session is there.
    if !super::uses_local_state(app) {
        return false;
    }
    let Some(src) = plugin_source(app) else {
        return false;
    };
    if !app.ai.plugin.started {
        app.ai.plugin.started = true;
        if let Some(state) = app.ai.state_dir.clone() {
            start_cleanup(src.clone(), state);
        }
    }
    if app.ai.plugin.next_prefetch.is_none_or(|t| now >= t) {
        app.ai.plugin.next_prefetch = Some(now + PREFETCH_EVERY);
        src.prefetch();
    }
    let notes: Vec<Note> = src.take_notices().into_iter().map(Note::of).collect();
    let shown = !notes.is_empty();
    show(app, notes);
    shown
}

/// vr-ide start (SEC-T7): on a thread of its own, the commits of every run record are kept
/// first by `release_kept` (tips kept from replaced clones), then by the snapshot cleanup,
/// which also keeps every snapshot a running process names in `--plugin-dir` and the branch's
/// current one (the next tab starts on it at once, AC-T3).
fn start_cleanup(src: PluginSource, state: PathBuf) {
    let spawned = std::thread::Builder::new()
        .name("plugin-start".into())
        .spawn(move || {
            let pins = run_record::pins(&state);
            let mut keep = pins.clone();
            if let Some(tip) = src.current_commit()
                && !keep.contains(&tip)
            {
                keep.push(tip);
            }
            match src.release_kept(&pins) {
                Ok(gone) if !gone.is_empty() => {
                    tracing::info!("plugin: released kept tips {gone:?}");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("plugin: kept tips not released: {e}"),
            }
            drop(plugin_src::cleanup_at_start(&state, keep));
        });
    if let Err(e) = spawned {
        tracing::warn!("plugin: start cleanup not run: {e}");
    }
}

/// Shows the source's messages: failures and refusals as warnings, the rest as info.
fn show(app: &mut App, notes: Vec<Note>) {
    for n in notes {
        let text = sanitize(&n.text);
        if n.warn {
            app.warn(text);
        } else {
            app.info(text);
        }
    }
}

/// Removes the record of a team run that never started, off the UI thread.
pub(crate) fn forget_run(app: &App, run: RunId) {
    // Another tab of the same run (reopened from a session file) still needs its pin.
    if app.ai.sessions.iter().any(|s| s.run.as_ref() == Some(&run)) {
        return;
    }
    let Some(state) = app.ai.state_dir.clone() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("run-record".into())
        .spawn(move || run_record::remove(&state, &run));
    if let Err(e) = spawned {
        tracing::warn!("plugin: run record not removed: {e}");
    }
}

/// The run of team tab `serial` already waits for a check (an Enter-restart or its switch).
pub(crate) fn waits_for(app: &App, serial: u64) -> bool {
    app.ai.team_start.iter().any(|p| match p.then {
        Then::Restart { serial: s } | Then::Switch { serial: s } | Then::Promote { serial: s } => {
            s == serial
        }
        _ => false,
    })
}

/// A new team tab: the snapshot is obtained first, [`poll`] starts the session with it.
pub(crate) fn launch(app: &mut App, account: Option<String>, root: PathBuf) {
    if starting_new(app) {
        app.info(app.t("team.already"));
        return;
    }
    // A plain tab of this folder becomes its leader once idle: no second leader next to it.
    if let Some(who) = promote_waits(app, &root) {
        app.info(waiting_text(app, &who));
        return;
    }
    let then = Then::New {
        tool: spawn::TEAM_TOOL.to_string(),
        account,
        root,
        mode: StartMode::New,
        team: true,
    };
    if let Err(e) = check(app, then) {
        app.error(e);
    }
}

/// The snapshot `then` needs, decided on the UI thread from the tab it is for.
fn need_of(app: &App, then: &Then) -> Need {
    let team_need = |run: Option<RunId>| run.map_or(Need::NewRun, Need::Pinned);
    match then {
        Then::New { team: true, .. } | Then::Promote { .. } => Need::NewRun,
        Then::New { .. } => Need::Current,
        Then::Restart { serial } | Then::Switch { serial } => {
            match app.ai.sessions.iter().find(|s| s.serial == *serial) {
                Some(s) if s.team => team_need(s.run.clone()),
                _ => Need::Current,
            }
        }
        Then::Restore(job) if super::restore::is_team(&job.saved) => {
            team_need(RunId::new(&job.saved.run))
        }
        Then::Restore(_) => Need::Current,
    }
}

/// The notice when this window has no plugin source ([`plugin_source`]): nothing starts.
fn no_source() -> String {
    "AI: ai-dev-team is not available here (settings team.plugin_repo, team.plugin_branch); \
     nothing was started"
        .into()
}

/// Obtains the snapshot for `then` on a thread of its own; [`poll`] goes on with the answer.
/// Err: the notice text (nothing waits).
pub(crate) fn check(app: &mut App, then: Then) -> Result<(), String> {
    let Some(state) = app.ai.state_dir.clone() else {
        return Err(app.t("team.no_state").into());
    };
    let need = need_of(app, &then);
    let team = need != Need::Current;
    let Some(src) = plugin_source(app) else {
        return Err(no_source());
    };
    // A new team run moves the legacy state folder first (P4-3), on the same thread, so the
    // leader starts on the plugin's folder.
    let promoted_root = match &then {
        Then::Promote { serial } => app
            .ai
            .sessions
            .iter()
            .find(|s| s.serial == *serial)
            .map(|s| s.root.clone()),
        _ => None,
    };
    let migrate = match &then {
        Then::New {
            team: true, root, ..
        } => local_repo(app, root).map(|repo| (repo, run_active(app, root))),
        Then::Promote { .. } => promoted_root
            .as_deref()
            .and_then(|root| local_repo(app, root).map(|repo| (repo, run_active(app, root)))),
        _ => None,
    };
    let lang = app.lang();
    let git_opts = migrate_git_options();
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    let wait = super::team::seam_lock_wait();
    // When the window stops waiting (it quit), the send fails and the lock is dropped with it.
    let spawned = std::thread::Builder::new()
        .name("plugin-check".into())
        .spawn(move || {
            #[cfg(test)]
            super::team::seam_set_lock_wait(wait);
            let moved = migrate.and_then(|(repo, active)| {
                crate::orch::migrate::migrate(&repo, active, git_opts).notice(lang)
            });
            let mut checked = obtain(&src, &state, need);
            if let Some((warn, text)) = moved {
                let notes = match &mut checked {
                    Ok(got) => &mut got.notes,
                    Err(f) => &mut f.notes,
                };
                notes.insert(0, Note { warn, text });
            }
            let _ = tx.send(checked);
        });
    if let Err(e) = spawned {
        return Err(app.tf("team.err_thread", &[("error", &e)]));
    }
    app.ai.team_start.push(Pending {
        rx,
        then,
        since: Instant::now(),
        told: false,
        team,
    });
    Ok(())
}

#[cfg(test)]
type GitEnv = Vec<(std::ffi::OsString, std::ffi::OsString)>;

#[cfg(test)]
thread_local! {
    /// Tests: the environment git starts from in the migration (a scratch HOME keeps the
    /// user's git config out); `None` = this process's.
    pub(crate) static SEAM_MIGRATE_GIT_ENV: std::cell::RefCell<Option<GitEnv>> =
        const { std::cell::RefCell::new(None) };
}

/// The git options of the state folder migration: the defaults (this process's environment).
fn migrate_git_options() -> vr_git_write::Options {
    #[cfg(test)]
    if let Some(env) = SEAM_MIGRATE_GIT_ENV.with(|s| s.borrow().clone()) {
        return vr_git_write::Options {
            env: Some(env),
            ..vr_git_write::Options::default()
        };
    }
    vr_git_write::Options::default()
}

/// The team folder `root` as a local path: `None` when `root` is not in a LOCAL workspace
/// folder (a server folder is never migrated).
fn local_repo(app: &App, root: &Path) -> Option<vr_core::place::LocalPath> {
    app.workspace.roots().iter().find_map(|r| {
        let rest = root.strip_prefix(r.local_path()?).ok()?;
        Some(r.local()?.join(rest))
    })
}

/// A team run of `root` is active in this window: a team tab of that folder still runs. (Another
/// process's run is seen by the migration itself, through the legacy orchestrator lock.)
fn run_active(app: &App, root: &Path) -> bool {
    app.ai
        .sessions
        .iter()
        .any(|s| s.team && s.running() && s.root.starts_with(root))
}

/// The worker thread: the snapshot `need` asks for. A team run gets its pinned commit or
/// nothing (never another commit); an ordinary session gets the current snapshot or none.
fn obtain(src: &PluginSource, state: &Path, need: Need) -> Checked {
    match need {
        Need::Current => {
            let got = src.wait_first(FIRST_WAIT);
            Ok(Got {
                snapshot: got.snapshot,
                run: None,
                fresh: false,
                notes: got.notices.into_iter().map(Note::of).collect(),
            })
        }
        Need::NewRun => new_run(src, state, Vec::new()),
        Need::Pinned(run) => match run_record::read(state, &run) {
            Ok(Some(commit)) => {
                let snap = src.snapshot_for(&commit);
                let notes = src.take_notices().into_iter().map(Note::of).collect();
                match snap {
                    Ok(snap) => Ok(Got {
                        snapshot: Some(snap),
                        run: Some(run),
                        fresh: false,
                        notes,
                    }),
                    Err(e) => Err(Failed {
                        busy: e == PluginError::from(TeamError::Busy),
                        text: format!(
                            "AI team: not started: ai-dev-team {} pinned by this team run \
                             cannot be used ({e}); it never starts on another commit",
                            short(commit.as_str())
                        ),
                        notes,
                    }),
                }
            }
            // A record lost outside vr-ide: the tab goes on as a new run on today's snapshot,
            // with one notice, rather than never starting again.
            Ok(None) => new_run(
                src,
                state,
                vec![Note {
                    warn: true,
                    text: "AI team: the run record of this team tab is missing; it starts a \
                           new run on the current ai-dev-team snapshot"
                        .into(),
                }],
            ),
            Err(e) => Err(Failed {
                text: format!("AI team: not started: the run record cannot be read ({e})"),
                busy: false,
                notes: Vec::new(),
            }),
        },
    }
}

/// A new team run: the current snapshot (waiting for the very first download), pinned in a new
/// run record. Without a snapshot the run does not start: the source's "starts without the
/// plugin" notice becomes the failure's reason.
fn new_run(src: &PluginSource, state: &Path, mut notes: Vec<Note>) -> Checked {
    let got = src.wait_first(FIRST_WAIT);
    let mut reason = None;
    for n in got.notices {
        match n {
            PluginNotice::NoPlugin { reason: r } => reason = Some(r),
            n => notes.push(Note::of(n)),
        }
    }
    let Some(snap) = got.snapshot else {
        let reason = reason.unwrap_or_else(|| PluginError::NoSource.to_string());
        return Err(Failed {
            busy: reason == PluginError::from(TeamError::Busy).to_string(),
            text: format!("AI team: not started: ai-dev-team is not available ({reason})"),
            notes,
        });
    };
    let run = RunId::fresh();
    if let Err(e) = run_record::write(state, &run, &snap.commit) {
        return Err(Failed {
            text: format!("AI team: not started: the run record could not be written ({e})"),
            busy: false,
            notes,
        });
    }
    Ok(Got {
        snapshot: Some(snap),
        run: Some(run),
        fresh: true,
        notes,
    })
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

/// Run on each pass of the loop: the source's timer ([`plugin_tick`]); each check that
/// answered goes on with what it was for, or shows why it could not; a team check that takes
/// long says so once. True when something changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = plugin_tick(app, Instant::now());
    changed |= super::team_update::poll(app);
    let mut i = 0;
    while i < app.ai.team_start.len() {
        let p = &mut app.ai.team_start[i];
        let got = match p.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => {
                // One notice however many team checks wait; an ordinary tab says nothing.
                if p.team && !p.told && p.since.elapsed() >= STARTING_AFTER {
                    p.told = true;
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

/// Goes on with `then` on the obtained snapshot. `None`: the worker ended without an answer.
/// The spawn lock is held until the run has been spawned (or never will be), then dropped.
fn finish(app: &mut App, got: Option<Checked>, then: Then) {
    let new_team = matches!(then, Then::New { team: true, .. } | Then::Promote { .. });
    let mut fresh_run = None;
    let (checked, busy) = match got {
        Some(Ok(Got {
            snapshot,
            run,
            fresh,
            notes,
        })) => {
            show(app, notes);
            if fresh {
                fresh_run = run.clone();
            }
            (Ok((snapshot, run)), false)
        }
        Some(Err(f)) => {
            show(app, f.notes);
            // Git and fetch messages and paths of the fetched tree are foreign text (SEC-15).
            let text = if f.busy && new_team {
                app.t("team.err_busy").to_string()
            } else {
                sanitize(&f.text)
            };
            (Err(text), f.busy)
        }
        None => (Err(app.t("team.err_failed").to_string()), false),
    };
    let ready = checked
        .as_ref()
        .map(|(snap, run)| Ready {
            plugin_dir: snap.as_ref().map(|s| s.path.as_path()),
            run: run.as_ref(),
        })
        .map_err(Clone::clone);
    if new_team {
        // The check may have just moved the legacy state folder: the runtime starts on it now,
        // so the leader gets the native tools from its first start.
        app.orch.reprobe();
        crate::orch::runtime::tick(app, Instant::now());
    }
    match then {
        Then::New {
            tool,
            account,
            root,
            mode,
            team,
        } => start_new(app, ready, &tool, account, root, mode, team),
        Then::Restart { serial } => super::restart_checked(app, serial, ready),
        Then::Switch { serial } | Then::Promote { serial } => {
            super::switch::ensured(app, serial, Instant::now(), ready, busy);
        }
        Then::Restore(job) => super::restore::reopened(app, *job, ready, busy),
    }
    // A run made by this check whose tab never started, or was closed while it waited: its
    // record would keep a snapshot forever (no-op while a tab holds the run).
    if let Some(run) = fresh_run {
        forget_run(app, run);
    }
    // The child has been spawned, or never will be. Its cmdline now names the snapshot and
    // keeps cleanup away from it (SEC-T7).
    drop(checked);
}

/// Starts the new tab on the obtained snapshot: a team tab on its new run's pinned snapshot,
/// an ordinary claude tab with the current snapshot or without one.
#[allow(clippy::too_many_arguments)]
fn start_new(
    app: &mut App,
    ready: Result<Ready<'_>, String>,
    tool: &str,
    account: Option<String>,
    root: PathBuf,
    mode: StartMode,
    team: bool,
) {
    let ready = match ready {
        Ok(ready) => ready,
        Err(e) => {
            app.error(e);
            return;
        }
    };
    // The settings may have changed while the snapshot was obtained.
    let (found, name) = if team {
        (team_tool(app), Some(app.t("team.tab_name").to_string()))
    } else {
        (super::find_tool(app, tool), None)
    };
    let started = found.and_then(|tool| {
        super::spawn_kind(
            app,
            &tool,
            account,
            spawn::Start::Mode(mode),
            &root,
            name,
            ready.kind(team),
        )
    });
    match started {
        Ok(()) => {
            if let Some(s) = app.ai.sessions.last_mut()
                && s.team
            {
                s.run = ready.run.cloned();
            }
            app.ai.picker = None;
            app.ai.active = app.ai.sessions.len() - 1;
            super::reveal(app);
            if team {
                // R1, D154: the run report of this folder covers the events from here on.
                super::run_report::record_run(app, &root);
            }
        }
        Err(e) => {
            if team {
                app.error(app.tf("team.start_failed", &[("error", &e)]));
            } else {
                app.error(format!("AI: {e}"));
            }
        }
    }
}

/// Tests: waits for the answer of the first waiting check and goes on with it, whatever order
/// the threads answer in (the loop takes them as they come). The check runs a git clone, which
/// takes tens of seconds when the machine runs the whole suite; a timeout here would be
/// taken for "the worker ended without an answer" and fail the switch, so it is generous.
#[cfg(test)]
pub(crate) fn finish_first(app: &mut App) {
    let p = app.ai.team_start.remove(0);
    let got = p.rx.recv_timeout(Duration::from_secs(120)).ok();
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
    /// No team runtime with tools for this folder here (no `.ai-dev-team/` yet, another folder,
    /// the control socket did not start, or an SSH window).
    Off,
    /// The grant could not be set up.
    Failed(String),
}

/// A grant for a team leader starting in `root` (canonical): only when this process holds the
/// orchestrator lock of that repo with its server running (AC-O10..12, SEC-O13). A fresh
/// leader token on every call (start, restart, switch, restore).
// place: local-only (SEC-O13): only a LOCAL start asks (`ai::start_program` refuses another
// place first), so an SSH place's session never reaches the runtime.
pub(crate) fn leader_grant(app: &App, root: &Path) -> Result<Grant, Prose> {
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
