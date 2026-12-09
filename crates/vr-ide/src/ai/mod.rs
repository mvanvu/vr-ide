//! The AI panel (D7, D14): a column right of the editor whose tabs are agent sessions (several
//! of one tool at once), each a terminal program from `ai_tools` run on vr-term through the
//! terminal panel's machinery ([`TermTab`]). The panel shows / hides without stopping them; a
//! picker in its own tab starts new ones; a focused session gets every key but the `[ai]`
//! table's.

pub mod accounts;
pub mod agent_tab;
pub mod attention;
pub mod auto_clear;
pub mod board_tab;
pub mod changes;
#[cfg(test)]
mod changes_tests;
pub mod claude_screen;
pub mod history;
pub mod limits;
pub mod login;
pub mod monitor_tab;
#[cfg(test)]
pub(crate) mod monitor_tab_tests;
pub mod picker;
#[cfg(test)]
pub(crate) mod plugin_fixture;
pub mod plugin_installs;
pub mod plugin_src;
pub mod remote;
pub mod restart;
pub mod restore;
pub mod review;
pub mod roots;
pub mod run_log;
pub mod run_record;
pub mod run_report;
pub mod spawn;
pub mod switch;
pub mod tab_menu;
pub mod team;
pub mod team_cmds;
pub mod team_start;
pub mod team_update;
pub mod usage;
pub mod usage_sync;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crossterm::event::{
    KeyCode as K, KeyEvent, KeyModifiers, MouseButton as MB, MouseEvent, MouseEventKind as MK,
};
use ratatui::layout::Rect;
use vr_config::{AiTool, Context};
use vr_term::{SpawnExtras, TermStatus, encode_key, encode_mouse, encode_paste};

use crate::app::{App, Focus, WHEEL_LINES};
use crate::commands::dialog::DialogAction;
use crate::commands::file::CANCEL;
use crate::commands::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::commands::terminal::{self as term, Selection, TermTab};
use crate::event_loop::chord_from_key;
use crate::orch::mon_override;
use crate::places::PlaceId;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use picker::Picker;
use spawn::StartMode;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "ai.toggle",
        title: "AI: Show / Hide Panel",
        run: toggle_cmd,
    },
    CommandSpec {
        name: "ai.new",
        title: "AI: New Session…",
        run: new_cmd,
    },
    CommandSpec {
        name: "ai.next",
        title: "AI: Next Session",
        run: next_cmd,
    },
    CommandSpec {
        name: "ai.prev",
        title: "AI: Previous Session",
        run: prev_cmd,
    },
    CommandSpec {
        name: "ai.grow",
        title: "AI: Increase Panel Width",
        run: grow_cmd,
    },
    CommandSpec {
        name: "ai.shrink",
        title: "AI: Decrease Panel Width",
        run: shrink_cmd,
    },
    CommandSpec {
        name: "ai.rename",
        title: "AI: Rename Session…",
        run: rename_cmd,
    },
    CommandSpec {
        name: "ai.close",
        title: "AI: Close Session",
        run: close_cmd,
    },
    CommandSpec {
        name: "ai.start_team",
        title: "AI: Start Team",
        run: team_start::command,
    },
    CommandSpec {
        name: team_update::COMMAND,
        title: "AI: Update Team Plugin",
        run: team_update::command,
    },
    CommandSpec {
        name: team_cmds::HANGS_UP_COMMAND,
        title: "AI: Hang Up (ai-dev-team)",
        run: team_cmds::hangs_up_command,
    },
    CommandSpec {
        name: team_cmds::IAM_BACK_COMMAND,
        title: "AI: I'm Back (ai-dev-team)",
        run: team_cmds::iam_back_command,
    },
    CommandSpec {
        name: "ai.clear_context",
        title: "AI: Clear Context Now",
        run: auto_clear::command,
    },
];

/// Width step of grow / shrink and the bounds of the setting, in percent.
pub const WIDTH_STEP: u16 = 5;
pub const WIDTH_MIN: u16 = 10;
pub const WIDTH_MAX: u16 = 90;

/// Longest name AI: Rename Session takes, in characters.
pub const NAME_MAX: usize = 32;

const CLOSE: &str = "Close";
const REMOVE: &str = "Remove";

/// One agent session: its program in a terminal tab and what started it.
pub struct AiSession {
    pub tab: TermTab,
    /// The tool's name in `ai_tools`.
    pub tool: String,
    /// The account it runs on (D11, T8); `None`: the tool's own config (`default`).
    pub account: Option<String>,
    /// The hold on that account (D17): no window removes it while this session is open.
    pub account_lock: Option<accounts::AccountLock>,
    /// The canonical workspace folder it started in.
    pub root: PathBuf,
    /// Set by AI: Rename Session; replaces the tool name in the label.
    pub name: Option<String>,
    /// How it was started last.
    pub mode: StartMode,
    /// The agent asked for the user (D9, T7 sets it): the order of the mark, oldest first.
    pub attention: Option<u64>,
    /// Tells this session from every other one of this run (dialogs and the diff tab name it).
    pub serial: u64,
    /// What changed in its folder while it ran (D8); `None`: not recorded.
    pub changes: Option<changes::Changes>,
    /// The tracker's list and banner as last read ([`review::refresh`]).
    pub records: Vec<changes::Record>,
    pub banner: Option<changes::Banner>,
    pub(crate) changes_version: Option<u64>,
    /// Rate limit and text of the current notice (SEC-14).
    pub notify: attention::NotifyState,
    /// Its history is the tool's shared one (AC-2): the default account, or a named account
    /// whose history entry links there; false for a tool without one, or when a warning said
    /// why not.
    pub shared: bool,
    /// The statusLine report of a claude session (AC-3, SEC-22); `None`: none asked for.
    pub usage_file: Option<PathBuf>,
    /// What its last valid report said, or the account's newer record from another session of
    /// the account ([`usage_sync`]).
    pub usage: Option<usage::Usage>,
    /// When `usage` was read (unix seconds): its own report, or the record it took. `None`:
    /// not read here (set by hand), never replaced by a record.
    pub(crate) usage_at: Option<i64>,
    /// What its own last valid report said, whatever `usage` shows now: a new report is
    /// compared with this, so claude re-running its statusLine with its last-known windows
    /// (a mode or model change, a redraw) neither brings back its older numbers over the
    /// account's newer record nor makes them look newer ([`read_usage`]).
    pub(crate) own_report: Option<usage::Usage>,
    /// The current run sent a valid report: its first one is acted on even when it says what
    /// `usage` already holds (a run started by id is seeded with that id).
    pub(crate) run_reported: bool,
    /// When the report was last looked at (SEC-25, SEC-39).
    pub(crate) usage_poll: usage::Poll,
    /// The settings and report files of the current run; dropping them removes both.
    pub(crate) usage_files: Option<usage::SessionFiles>,
    /// The tool showed its limit message and this event is not over yet (AC-5, SEC-26): set on a
    /// new hit, cleared once the user typed and the limit line is gone, or by a restart.
    pub limit_seen: bool,
    /// When its screen is read for limit and login messages.
    pub(crate) limit_watch: limits::Watch,
    /// The usage windows already warned about at 90 % (AC-4); kept across a restart on the
    /// same account, whose windows go on.
    pub(crate) high_warned: usage::Warned,
    /// A limit screen moves this session to another account (AC-6): the setting
    /// `ai_auto_switch` when it started, then `/ai autoswitch on|off`.
    pub auto_switch: bool,
    /// The switch in progress and what bounds the next one (SEC-28, SEC-29, SEC-30).
    pub(crate) switch: switch::State,
    /// The scroll bar showed once: its column stays reserved, so a program that clears its
    /// scrollback cannot flip the bar and the PTY width back and forth.
    pub(crate) bar_latched: std::cell::Cell<bool>,
    /// Started by "AI: Start Team" (T4b): every later run of this tab is a team run on the copy
    /// checked for that run (SEC-T8); the session file keeps only this kind (SEC-T9).
    pub team: bool,
    /// Its place in the session file it was reopened from: a saved team tab that reopens later
    /// (its copy check answered) goes in before the first tab saved after it.
    pub(crate) restore_pos: Option<usize>,
    /// The native leader grant of the current team run (P2-9): its token and config file, in
    /// memory only (never in the session file); replaced and revoked on every new run.
    pub(crate) team_grant: Option<team_start::Grant>,
    /// The run of a team tab (P4-2a): its record names the ai-dev-team commit every run of
    /// this tab and every worker of it use. `None` for an ordinary tab.
    pub(crate) run: Option<run_record::RunId>,
}

impl AiSession {
    pub fn new(
        tab: TermTab,
        tool: &str,
        account: Option<String>,
        root: PathBuf,
        mode: StartMode,
    ) -> AiSession {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        AiSession {
            tab,
            tool: tool.to_string(),
            account,
            account_lock: None,
            root,
            name: None,
            mode,
            attention: None,
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            changes: None,
            records: Vec::new(),
            banner: None,
            changes_version: None,
            notify: Default::default(),
            shared: false,
            usage_file: None,
            usage: None,
            usage_at: None,
            own_report: None,
            run_reported: false,
            usage_poll: Default::default(),
            usage_files: None,
            limit_seen: false,
            limit_watch: Default::default(),
            high_warned: Default::default(),
            auto_switch: true,
            bar_latched: std::cell::Cell::new(false),
            switch: Default::default(),
            team: false,
            restore_pos: None,
            team_grant: None,
            run: None,
        }
    }

    pub fn running(&self) -> bool {
        self.tab.running()
    }

    /// The conversation id its tool last reported, when it may be passed on (SEC-24).
    pub(crate) fn session_id(&self) -> Option<&str> {
        self.usage
            .as_ref()
            .and_then(|u| u.session_id.as_deref())
            .filter(|id| usage::valid_session_id(id))
    }

    /// The run in the tab was started by id and has ended showing that its tool did not find
    /// that conversation. claude reports at once, so an exit without a report says so; codex
    /// reports only after a finished turn (an exit without one is the usual quit), so only its
    /// own not-found line counts (D62).
    pub(crate) fn id_refused(&self) -> bool {
        if !self.switch.unconfirmed || self.running() {
            return false;
        }
        let said = |not_found: fn(&str, &str) -> bool| {
            self.session_id()
                .is_some_and(|id| not_found(&self.tab.screen_text(), id))
        };
        match self.tool.as_str() {
            "codex" => said(spawn::codex_not_found),
            _ if self.usage_file.is_some() => true,
            // A run with no report channel (its files could not be set up) never reports: its
            // silence says nothing about the id, only claude's own exit message does (D85).
            "claude" => said(spawn::claude_not_found),
            _ => false,
        }
    }

    /// A run was put in the tab with `start`: a start by id keeps that id until the run reports
    /// its own, and is unconfirmed until then; a run on an earlier conversation shows its tail
    /// again, so a limit line there is not this run's until something was sent to it.
    pub(crate) fn started(&mut self, start: spawn::Start<'_>) {
        if let spawn::Start::Id(id) = start {
            self.usage.get_or_insert_with(Default::default).session_id = Some(id.to_string());
        }
        self.switch.unconfirmed = matches!(start, spawn::Start::Id(_));
        self.run_reported = false;
        self.limit_watch.resumed = start.mode() != StartMode::New;
        self.limit_watch.picking = start.mode() == StartMode::Resume;
    }
}

/// State of the AI panel.
pub struct AiPanel {
    pub sessions: Vec<AiSession>,
    /// The active tab: a session, or the picker at `sessions.len()` while it is open.
    pub active: usize,
    pub visible: bool,
    /// The picker's tab (`ctrl+f12`, `+`) or the empty state; `None` while closed.
    pub picker: Option<Picker>,
    /// Width in percent of the area right of the explorer (setting `ai_width_percent`).
    pub width_percent: u16,
    /// Exact width in columns (separator included) set by a drag; grow / shrink clear it.
    pub width_cols: Option<u16>,
    pub selection: Option<Selection>,
    /// What the session store last got from [`restore::report`]; `None` until
    /// [`restore::from_session`] ran (no `--session`, or not restored yet).
    pub(crate) reported: Option<crate::session::AiSection>,
    pub(crate) selecting: bool,
    /// The program got a mouse press; drags and the release go to it until that release.
    captured: bool,
    /// The scroll bar is being dragged.
    pub(crate) bar_drag: bool,
    /// The separator is being dragged.
    resizing: bool,
    /// `state_dir()/ai`, where sessions keep earlier versions (D8); `None`: changes are not
    /// recorded (tests that do not set it).
    pub changes_dir: Option<PathBuf>,
    /// Bytes of every session's store (the total cap is shared).
    pub changes_total: Arc<std::sync::atomic::AtomicU64>,
    pub changes_limits: changes::Limits,
    /// Folders never recorded: the state folder, the config folder, the trash.
    pub changes_excluded: Vec<PathBuf>,
    /// The changes list of the active session while open (f6).
    pub list: Option<review::ChangeList>,
    /// What the editor's diff tab shows.
    pub diff: Option<review::DiffTab>,
    /// Rows the list took at the top of the session in the last frame.
    pub list_rows: u16,
    /// The state folder holding `accounts/` (D11); `None`: no account can be used (tests that
    /// do not set one never touch the real state folder).
    pub state_dir: Option<PathBuf>,
    /// The shared history folder of each tool that has one (AC-2, SEC-21), set at startup by
    /// [`history::configure`]; empty: no account shares history (tests that do not set it).
    pub history_dirs: std::collections::BTreeMap<String, PathBuf>,
    /// The login shell's `PATH`, read at startup for a launch without a terminal (A5); agents
    /// are looked up on it before vr-ide's own `PATH` ([`agent_path`]). Empty in tests that do
    /// not set one.
    pub login_path: spawn::LoginPath,
    /// The notice of a login shell `PATH` that could not be read was shown (once per run).
    pub(crate) login_path_noticed: bool,
    /// The program claude's statusLine runs (`vr-ide --ai-statusline`); `None`: this executable.
    /// Tests point it at a stand-in, the unit-test binary not being vr-ide.
    pub usage_exe: Option<PathBuf>,
    /// Old windows' usage files were swept (once, before the first claude session).
    pub(crate) usage_swept: bool,
    /// The "usage not available" notice was shown (once per run).
    pub(crate) usage_warned: bool,
    /// Accounts whose installed ai-dev-team could not be checked and got the notice (D118-6,
    /// once per account per window).
    pub(crate) plugin_install_warned: std::collections::BTreeSet<String>,
    /// vr-ide itself runs with a usable `CLAUDE_CONFIG_DIR` (set by [`history::configure`]): the
    /// default account's folder is that, so a command for it names it.
    pub(crate) claude_config_env: bool,
    /// A session's workspace roots file could not be kept current and got the notice (P4-6,
    /// once per window).
    pub(crate) roots_warned: bool,
    /// A session started without its workspace grant and got the notice (P4-6, once per
    /// window).
    pub(crate) grant_warned: bool,
    /// A session started without its workspace grant because its claude is too old or of an
    /// unknown version, and got the notice (P4-6, once per window).
    pub(crate) version_warned: bool,
    /// `tool@account` whose "history not shared" warning was shown (once per account per run:
    /// every start and switch attempt on it would repeat it).
    pub(crate) history_warned: std::collections::BTreeSet<String>,
    /// Account-state writes from the UI thread: backed off after a busy lock (D86), with what
    /// could not be written kept (D90).
    pub(crate) state_writes: limits::Writes,
    /// Report reads so far (SEC-39 test seam).
    pub usage_reads: u64,
    /// The read-only team board shown in place of the session (P2-11).
    pub board: Option<board_tab::BoardTab>,
    /// The read-only Monitor view shown in place of the session (P3 M8), and the monitor store
    /// reader it and the new-proposal notice share.
    pub monitor: Option<monitor_tab::MonitorTab>,
    pub(crate) mon_watch: monitor_tab::Watch,
    /// The open right-click menu of a tab (AC-12).
    pub menu: Option<tab_menu::Menu>,
    /// Each account's last report with usage windows this run, by [`limits::state_key`]: what
    /// the tab menu shows for an account no tab is on now (AC-13).
    pub account_usage: std::collections::BTreeMap<String, usage::Usage>,
    /// The shared per-account usage read back off the UI thread (D-WS2-10, AC-U1).
    pub(crate) usage_sync: usage_sync::UsageSync,
    /// A session waiting for its folder from `+ Add folder…` while the add is still checked
    /// off the UI thread or the nested-folder question is open (AC-8); started by
    /// [`roots_changed`] once that folder is a root.
    pub(crate) pending_add: Option<PendingAdd>,
    /// Team starts waiting for their copy check ([`team_start::poll`]): a new team tab, or the
    /// next run of a team tab (Enter-restart, switch, reopen).
    pub(crate) team_start: Vec<team_start::Pending>,
    /// Saved team tabs whose copy check stayed busy at reopen (another vr-ide's cleanup):
    /// kept in the session file at their place for the next start ([`restore::capture`]).
    pub(crate) restore_kept: Vec<team_start::Reopen>,
    /// The team view of the session file while saved team tabs wait for their copy check
    /// (AC-O9): reopened once none waits, so the tab they add does not move the panel off it,
    /// and kept in the session file meanwhile ([`restore::capture_view`]). Dropped when the
    /// user moves the panel or the focus first.
    pub(crate) restore_view: Option<restore::HeldView>,
    /// Each SSH place's server AI tools as last asked (R25; one lookup per place, S8a).
    pub(crate) remote_tools: std::collections::BTreeMap<PlaceId, remote::Lookup>,
    /// Hand-off files of the claude runs and each tab's auto-clear state (HU-0).
    pub(crate) auto_clear: auto_clear::Book,
    /// The ai-dev-team source of this window and its timer (P4-2a).
    pub(crate) plugin: team_start::PluginSlot,
    /// "AI: Update Team Plugin" under way (AW-4).
    pub(crate) team_update: team_update::Updating,
    /// Sessions to restart at their idle point (a workspace root they started with is gone).
    pub(crate) restarts: restart::Restarts,
    /// The run report's trigger (R1).
    pub(crate) run_report: run_report::Watch,
}

/// What `+ Add folder…` starts once its folder is added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingAdd {
    pub tool: String,
    pub account: Option<String>,
    /// The folder picked, as the picker gave it (links not resolved).
    pub picked: PathBuf,
    /// Started from the team picker: a team start.
    pub team: bool,
    /// The place the folder is added to and the session starts on.
    pub place: PlaceId,
}

impl AiPanel {
    pub fn new(width_percent: u16) -> AiPanel {
        AiPanel {
            sessions: Vec::new(),
            active: 0,
            visible: false,
            picker: None,
            width_percent: width_percent.clamp(WIDTH_MIN, WIDTH_MAX),
            width_cols: None,
            selection: None,
            reported: None,
            selecting: false,
            captured: false,
            bar_drag: false,
            resizing: false,
            changes_dir: None,
            changes_total: Arc::default(),
            changes_limits: changes::Limits::default(),
            changes_excluded: Vec::new(),
            list: None,
            diff: None,
            list_rows: 0,
            state_dir: None,
            history_dirs: Default::default(),
            login_path: Default::default(),
            login_path_noticed: false,
            usage_exe: None,
            usage_swept: false,
            usage_warned: false,
            plugin_install_warned: Default::default(),
            claude_config_env: false,
            roots_warned: false,
            grant_warned: false,
            version_warned: false,
            history_warned: Default::default(),
            state_writes: Default::default(),
            usage_reads: 0,
            board: None,
            monitor: None,
            mon_watch: Default::default(),
            menu: None,
            account_usage: Default::default(),
            usage_sync: Default::default(),
            pending_add: None,
            team_start: Vec::new(),
            restore_kept: Vec::new(),
            restore_view: None,
            remote_tools: Default::default(),
            auto_clear: Default::default(),
            plugin: Default::default(),
            team_update: Default::default(),
            restarts: Default::default(),
            run_report: Default::default(),
        }
    }

    /// Sessions plus the picker's tab.
    pub fn tab_count(&self) -> usize {
        self.sessions.len() + usize::from(self.picker.is_some())
    }

    /// The picker's tab is the one shown.
    pub fn picker_active(&self) -> bool {
        self.picker.is_some() && self.active >= self.sessions.len()
    }

    pub fn active_session(&self) -> Option<&AiSession> {
        if self.picker_active() {
            return None;
        }
        self.sessions.get(self.active)
    }

    fn active_session_mut(&mut self) -> Option<&mut AiSession> {
        if self.picker_active() {
            return None;
        }
        self.sessions.get_mut(self.active)
    }

    /// Sessions whose program still runs.
    pub fn running(&self) -> usize {
        self.sessions.iter().filter(|s| s.running()).count()
    }

    /// `tool[@account][·k]`, or `name[@account]` once renamed: `·k` numbers the 2nd, 3rd …
    /// session of the same tool and account (ui-spec S1).
    pub fn label(&self, i: usize) -> String {
        let s = &self.sessions[i];
        let account = s
            .account
            .as_deref()
            .map_or_else(String::new, |a| format!("@{a}"));
        if let Some(name) = &s.name {
            return format!("{name}{account}");
        }
        format!("{}{account}{}", s.tool, self.ordinal(i))
    }

    /// `·k` for the k-th session (k ≥ 2) of the same tool and account, else nothing.
    fn ordinal(&self, i: usize) -> String {
        let s = &self.sessions[i];
        let k = 1 + self.sessions[..i]
            .iter()
            .filter(|o| o.tool == s.tool && o.account == s.account)
            .count();
        if k > 1 {
            format!("·{k}")
        } else {
            String::new()
        }
    }

    /// What tells an inactive tab apart once labels must shrink: `@account` / `·k` when its tool
    /// is the active session's, else the tool (or the given name).
    pub fn short_label(&self, i: usize) -> String {
        let s = &self.sessions[i];
        if s.name.is_some() {
            return self.label(i);
        }
        let same_tool = self.active_session().is_some_and(|a| a.tool == s.tool);
        let account = s
            .account
            .as_deref()
            .map_or_else(String::new, |a| format!("@{a}"));
        let rest = format!("{account}{}", self.ordinal(i));
        if same_tool && !rest.is_empty() {
            rest
        } else {
            format!("{}{rest}", s.tool)
        }
    }

    /// The folder's name for the tab: always while the workspace has `several` folders
    /// (AC-5), else when it differs from the first session's.
    pub fn folder(&self, i: usize, several: bool) -> Option<String> {
        let first = &self.sessions.first()?.root;
        let root = &self.sessions[i].root;
        (several || root != first).then(|| {
            root.file_name().map_or_else(
                || root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
    }
}

// ---- state checks -----------------------------------------------------------------------------

/// The panel has the keys: focused, shown, no dialog or palette over it.
pub fn has_keys(app: &App) -> bool {
    app.focus == Focus::Ai && app.ai.visible && app.dialog.is_none() && app.palette.is_none()
}

/// The panel is where keys go, also while the palette is open over it (status bar).
pub fn has_focus(app: &App) -> bool {
    let focus = app.palette.as_ref().map_or(app.focus, |p| p.prev_focus);
    focus == Focus::Ai && app.ai.visible
}

/// The last frame gave the panel the whole area right of the explorer (no editor drawn).
pub fn covers_editor(app: &App) -> bool {
    app.ai.visible && app.layout.ai.width > 0 && app.layout.editor.width == 0
}

/// The session to show when `f12` opens the hidden panel: the oldest one marked (D9, T7).
pub fn attention_target(app: &App) -> Option<usize> {
    app.ai
        .sessions
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.attention.map(|order| (order, i)))
        .min()
        .map(|(_, i)| i)
}

// ---- commands ---------------------------------------------------------------------------------

/// f12: hidden → shown with the keys (on the session needing attention, else the active one; the
/// empty state when there is none); shown elsewhere → the keys; focused → hidden, the sessions
/// keep running and the keys go back to the editor.
fn toggle_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    if !app.ai.visible {
        if let Some(i) = attention_target(app) {
            app.ai.active = i;
        }
        reveal(app);
    } else if app.focus != Focus::Ai {
        reveal(app);
    } else {
        hide(app);
    }
    Ok(())
}

/// ctrl+f12: the picker in a new tab of the panel, shown with the keys.
fn new_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    board_tab::close(app);
    open_picker(app);
    Ok(())
}

fn next_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    board_tab::close(app);
    step(app, true);
    Ok(())
}

fn prev_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    board_tab::close(app);
    step(app, false);
    Ok(())
}

fn grow_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    step_width(app, true);
    Ok(())
}

fn shrink_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    step_width(app, false);
    Ok(())
}

/// The palette with `/ai rename ` typed, for the active session.
fn rename_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    if app.ai.active_session().is_none() {
        anyhow::bail!("no AI session is active");
    }
    crate::commands::palette::open(app);
    crate::commands::slash::set_input(app, "/ai rename ");
    Ok(())
}

/// The active session's 'x': asks first while its program runs; on the picker, closes it.
fn close_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    board_tab::close(app);
    if app.ai.picker_active() {
        close_picker(app);
        return Ok(());
    }
    if app.ai.sessions.is_empty() {
        anyhow::bail!("no AI session is open");
    }
    let i = app.ai.active;
    close_asking(app, i);
    Ok(())
}

/// Shows the panel with the keys; with no session the picker is its empty state.
pub fn reveal(app: &mut App) {
    if !app.ai.visible {
        // Hidden sessions were not snapshot after a wake (their Notify stays disarmed until
        // the next snapshot): take one of each, which also re-arms every Notify.
        for s in &mut app.ai.sessions {
            s.tab.refresh();
        }
    }
    if app.ai.sessions.is_empty() && app.ai.picker.is_none() {
        let place = new_place(app);
        if !place.is_local() {
            remote::ask(app, place);
        }
        let folder = start_at(app, place);
        app.ai.picker = Some(Picker::build_in(app, place, folder, None, None, false));
        app.ai.active = 0;
        if !place.is_local() {
            remote::notice_missing(app, place);
        }
    }
    app.ai.active = app.ai.active.min(app.ai.tab_count().saturating_sub(1));
    app.ai.visible = true;
    app.focus = Focus::Ai;
    app.dirty = true;
}

/// Hides the panel; sessions keep running. The editor gets the keys if the panel had them.
pub fn hide(app: &mut App) {
    let p = &mut app.ai;
    p.visible = false;
    p.selection = None;
    p.selecting = false;
    p.captured = false;
    p.resizing = false;
    // The empty state is rebuilt (the tools on PATH looked up again) when the panel shows.
    if p.sessions.is_empty() {
        p.picker = None;
    }
    if app.focus == Focus::Ai {
        crate::commands::search::focus_editor(app);
    }
    app.dirty = true;
}

// ---- places (plan ssh-ws §1, S8a) ------------------------------------------------------------
//
// Code decides where a session runs (USER-13): a new one on the place commands act on when it
// is asked for ([`new_place`]), kept by the picker that asks; from then on its tab's place
// ([`session_place`]). A session of an SSH place runs on that server with no local account,
// plugin snapshot or workspace grant; LOCAL ones start as before.

/// The place a new session starts on: the place commands act on now ([`App::active_place`]:
/// the active document's, tab's or session's, else the place last active).
pub(crate) fn new_place(app: &App) -> PlaceId {
    app.active_place()
}

/// The place session `s` runs on: its tab's, fixed when its program started.
pub(crate) fn session_place(_app: &App, s: &AiSession) -> PlaceId {
    s.tab.place()
}

/// Whether this window does local AI state work (the away state file, the plugin's start
/// cleanup and prefetch). D159, D160, SEC-R19: not while it holds an SSH place and no LOCAL
/// session; a window without SSH places keeps it (other windows' toggles, a restart).
pub(crate) fn uses_local_state(app: &App) -> bool {
    app.places.all().is_empty()
        || app
            .ai
            .sessions
            .iter()
            .any(|s| session_place(app, s).is_local())
}

/// The place of session `i` (LOCAL when there is none).
fn place_of(app: &App, i: usize) -> PlaceId {
    app.ai
        .sessions
        .get(i)
        .map_or(PlaceId::LOCAL, |s| session_place(app, s))
}

/// The folders of `place` a session may start in: LOCAL's are `App.workspace`; an SSH
/// place's its own; `None` for a place not in the window.
pub(crate) fn place_ws(app: &App, place: PlaceId) -> Option<&crate::workspace::Workspace> {
    if place.is_local() {
        return Some(&app.workspace);
    }
    app.places.ssh(place).map(|s| &s.ws)
}

/// The folder a new session starts in: the active file's workspace folder (D7), canonical.
/// Kept for the callers that start on the window's own place (team starts, LOCAL only).
pub(crate) fn start_folder(app: &App) -> PathBuf {
    start_at(app, PlaceId::LOCAL)
}

/// The folder a new session of `place` starts in. LOCAL: the active file's workspace folder
/// (D7), canonical. An SSH place: a folder of that place only, never looked up on this disk
/// (SEC-R8, SEC-S6): the active file's root when the file is on that place, else its first
/// root (empty without one: the picker then asks).
pub(crate) fn start_at(app: &App, place: PlaceId) -> PathBuf {
    if place.is_local() {
        let dir = term::new_tab_dir(app);
        // place: guarded (LOCAL: a folder of this machine, `new_tab_dir`)
        return dir.canonicalize().unwrap_or(dir);
    }
    term::server_root(app, place)
        // place: own-place (the session starts in that folder on the place's own server)
        .and_then(|r| r.on(place))
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// The picker in its own tab (or the open one again), preselecting the active session's tool,
/// on the place a new session starts on now ([`new_place`]).
pub fn open_picker(app: &mut App) {
    let place = new_place(app);
    open_picker_in(app, place);
}

/// [`open_picker`] for sessions of `place`.
fn open_picker_in(app: &mut App, place: PlaceId) {
    // A new intent: a session still waiting for an added folder no longer starts.
    app.ai.pending_add = None;
    let prefer = app
        .ai
        .active_session()
        .map(|s| (s.tool.clone(), s.account.clone()));
    let back = match &app.ai.picker {
        Some(p) => p.back,
        None => (!app.ai.sessions.is_empty()).then_some(app.ai.active),
    };
    if !place.is_local() {
        remote::ask(app, place);
    }
    let folder = start_at(app, place);
    let picker = Picker::build_in(
        app,
        place,
        folder,
        prefer.as_ref().map(|(t, a)| (t.as_str(), a.as_deref())),
        back,
        false,
    );
    app.ai.picker = Some(picker);
    app.ai.active = app.ai.sessions.len();
    reveal(app);
    if !place.is_local() {
        remote::notice_missing(app, place);
    }
}

/// Esc in the picker: back to the session it was opened from; the empty state hides the panel.
fn close_picker(app: &mut App) {
    let Some(picker) = app.ai.picker.take() else {
        return;
    };
    match picker.back {
        Some(b) if !app.ai.sessions.is_empty() => {
            app.ai.active = b.min(app.ai.sessions.len() - 1);
            app.dirty = true;
        }
        _ => {
            app.ai.picker = Some(picker);
            hide(app);
        }
    }
}

fn step(app: &mut App, forward: bool) {
    let n = app.ai.tab_count();
    if n == 0 {
        reveal(app);
        return;
    }
    let p = &mut app.ai;
    p.active = if forward {
        (p.active + 1) % n
    } else {
        (p.active + n - 1) % n
    };
    p.selection = None;
    p.captured = false;
    reveal(app);
}

/// Width of the area the panel shares with the editor (the screen right of the explorer), from
/// the last frame; 0 before it.
fn region_width(app: &App) -> u16 {
    let l = &app.layout;
    if l.ai.width == 0 {
        return 0;
    }
    l.tabs.width + l.ai_sep.width + l.ai.width
}

/// ctrl+f8 / ctrl+f9 while the panel has the keys: the stored share is clamped to what can be
/// drawn first, so each press changes the panel at once.
fn step_width(app: &mut App, up: bool) {
    use crate::ui::layout::{AI_EDITOR_MIN_COLS, AI_MIN_COLS};
    let region = region_width(app);
    let (lo, hi) = if region > AI_MIN_COLS + AI_EDITOR_MIN_COLS {
        (
            term::share(AI_MIN_COLS, region),
            term::share(region - AI_EDITOR_MIN_COLS, region),
        )
    } else {
        (WIDTH_MIN, WIDTH_MAX)
    };
    let lo = lo.clamp(WIDTH_MIN, WIDTH_MAX);
    let hi = hi.clamp(lo, WIDTH_MAX);
    let p = &mut app.ai;
    p.width_cols = None;
    let now = p.width_percent.clamp(lo, hi);
    p.width_percent = if up {
        (now + WIDTH_STEP).min(hi)
    } else {
        now.saturating_sub(WIDTH_STEP).max(lo)
    };
    app.dirty = true;
}

/// Dragging the separator: the panel reaches from the column after the mouse to the right edge.
fn resize_to(app: &mut App, column: u16) {
    use crate::ui::layout::{AI_EDITOR_MIN_COLS, AI_MIN_COLS};
    let region = region_width(app);
    if region < AI_MIN_COLS + AI_EDITOR_MIN_COLS {
        return;
    }
    let right = app.layout.ai.x + app.layout.ai.width;
    let total = right
        .saturating_sub(column)
        .clamp(AI_MIN_COLS, region - AI_EDITOR_MIN_COLS);
    app.ai.width_cols = Some(total);
    app.ai.width_percent = term::share(total, region).clamp(WIDTH_MIN, WIDTH_MAX);
    app.dirty = true;
}

// ---- sessions ---------------------------------------------------------------------------------

/// `/ai <tool> [@account]`: a new session of a tool of `ai_tools` in this panel (New).
pub fn open_tool(app: &mut App, arg: &str) -> Result<(), String> {
    let mut words = arg.split_whitespace();
    let name = words.next().ok_or("/ai needs <tool>")?;
    let account = words.next();
    if words.next().is_some() {
        return Err("/ai takes <tool> [@account]".into());
    }
    // An SSH place runs the server's tool on the server's own login: no local account is
    // named or read (D36 Q4, SEC-R19).
    let place = new_place(app);
    if !place.is_local() {
        if account.is_some() {
            return Err(crate::place::not_available(
                app.lang(),
                "AI accounts, usage and switching",
            ));
        }
        return remote::open_tool(app, place, name);
    }
    let account = match account {
        None => None,
        Some(a) => {
            let a = a.strip_prefix('@').ok_or("/ai takes <tool> [@account]")?;
            // `@default` is refused like any reserved name (D63): the tool's own config is no
            // account to pick.
            let a =
                accounts::validate(a).map_err(|e| format!("/ai: account name: {}", e.message()))?;
            Some(a.to_string())
        }
    };
    let tool = find_tool(app, name)?;
    let named = named_accounts(app, &tool.name);
    // With accounts, a start names one (D63): never the tool's own config by omission.
    if account.is_none() && !named.is_empty() {
        let list: Vec<String> = named.iter().map(|n| format!("@{n}")).collect();
        return Err(format!(
            "/ai: {} has accounts; name one: {}",
            tool.name,
            list.join(", ")
        ));
    }
    if let Some(a) = &account {
        if !picker::supports_accounts(&tool.name) {
            return Err(format!("/ai: {} cannot use accounts", tool.name));
        }
        if !named.contains(a) {
            return Err(format!("/ai: account {a} not found for {}", tool.name));
        }
    }
    let folder = start_at(app, place);
    // Two or more workspace folders, or none: the picker asks for the folder (AC-5).
    if picker::asks_folder_in(app, place) {
        open_picker_in(app, place);
        let mut step =
            picker::FolderStep::build_in(app, place, &tool.name, account.as_deref(), &folder);
        step.new_only = true;
        if let Some(p) = &mut app.ai.picker {
            p.folders = Some(step);
        }
        return Ok(());
    }
    open_new_in(app, place, &tool, account, StartMode::New, &folder)
}

/// A new tab of `tool` in place of the picker, made active. A local claude tab is started once
/// its ai-dev-team snapshot is obtained off the UI thread ([`team_start::check`]); a second
/// one meanwhile waits beside it (each opens its own tab). Any other start runs now.
pub(crate) fn open_new(
    app: &mut App,
    tool: &AiTool,
    account: Option<String>,
    mode: StartMode,
    root: &Path,
) -> Result<(), String> {
    open_new_in(app, PlaceId::LOCAL, tool, account, mode, root)
}

/// [`open_new`] on `place`: a session of an SSH place starts on its server at once, with no
/// snapshot check (AC-T11: the snapshot is a local path).
pub(crate) fn open_new_in(
    app: &mut App,
    place: PlaceId,
    tool: &AiTool,
    account: Option<String>,
    mode: StartMode,
    root: &Path,
) -> Result<(), String> {
    if place.is_local() && team_start::needs_check(app, &tool.name, false) {
        let then = team_start::Then::New {
            tool: tool.name.clone(),
            account,
            root: root.to_path_buf(),
            mode,
            team: false,
        };
        return team_start::check(app, then);
    }
    spawn_kind_in(
        app,
        place,
        tool,
        account,
        spawn::Start::Mode(mode),
        root,
        None,
        spawn::Kind::Ordinary,
    )?;
    app.ai.picker = None;
    app.ai.active = app.ai.sessions.len() - 1;
    reveal(app);
    Ok(())
}

/// `/ai rename <name>`: the active session's label shows `name`.
pub fn rename(app: &mut App, name: &str) -> Result<(), String> {
    let name = clean_name(name)?;
    let s = app
        .ai
        .active_session_mut()
        .ok_or("/ai rename: no AI session is active")?;
    s.name = Some(name);
    app.dirty = true;
    Ok(())
}

/// A session name as shown: one line, no control or direction characters, at most
/// [`NAME_MAX`] characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("/ai rename needs <name>".into());
    }
    if name.chars().count() > NAME_MAX {
        return Err(format!("/ai rename: at most {NAME_MAX} characters"));
    }
    let clean = crate::ui::safe_text::sanitize(name);
    if clean != name || name.chars().any(char::is_control) {
        return Err("/ai rename: the name has characters that cannot be shown".into());
    }
    Ok(clean)
}

fn find_tool(app: &App, name: &str) -> Result<AiTool, String> {
    app.settings
        .ai_tools
        .iter()
        .find(|t| t.name == name)
        .cloned()
        .ok_or_else(|| {
            let names: Vec<&str> = app
                .settings
                .ai_tools
                .iter()
                .map(|t| t.name.as_str())
                .collect();
            format!(
                "/ai: {} is not in ai_tools ({})",
                crate::ui::safe_text::sanitize(name),
                names.join(", ")
            )
        })
}

/// Starts `tool` as a new session in `root` (canonical) and adds it after the others; the
/// caller decides what becomes active. SEC-8: the program and its arguments come from
/// `ai_tools` only, found in the absolute `PATH` entries, started without a shell; its
/// environment loses `VR_IDE_*` and the relative `PATH` entries. Tests only: every start of the
/// app goes through [`spawn_kind_in`] with the place it was decided for (S8a).
#[cfg(test)]
pub(crate) fn spawn_session(
    app: &mut App,
    tool: &AiTool,
    account: Option<String>,
    mode: StartMode,
    root: &Path,
    name: Option<String>,
) -> Result<(), String> {
    let start = spawn::Start::Mode(mode);
    spawn_kind(app, tool, account, start, root, name, spawn::Kind::Ordinary)
}

/// A session of `kind` (a team session: "AI: Start Team") on the window's own place, for any
/// start: a picker mode, or one known conversation (a restored tab whose id the session file
/// kept, SEC-31).
pub(crate) fn spawn_kind(
    app: &mut App,
    tool: &AiTool,
    account: Option<String>,
    start: spawn::Start<'_>,
    root: &Path,
    name: Option<String>,
    kind: spawn::Kind<'_>,
) -> Result<(), String> {
    spawn_kind_in(app, PlaceId::LOCAL, tool, account, start, root, name, kind)
}

/// [`spawn_kind`] on `place` (`root` is a folder of that place).
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_kind_in(
    app: &mut App,
    place: PlaceId,
    tool: &AiTool,
    account: Option<String>,
    start: spawn::Start<'_>,
    root: &Path,
    name: Option<String>,
    kind: spawn::Kind<'_>,
) -> Result<(), String> {
    // A session of an SSH place starts the agent on that server and touches no local account,
    // history, usage, change data, plugin snapshot or workspace grant (R25, AC-T11, D131).
    if !place.is_local() {
        let team = matches!(kind, spawn::Kind::Team { .. });
        return remote::spawn(
            app,
            place,
            tool,
            account.as_deref(),
            start,
            root,
            name,
            team,
        );
    }
    let mode = start.mode();
    // Before the hold: a first migration needs the account to itself (SEC-20).
    let shared = share_history(app, &tool.name, account.as_deref());
    // The hold comes first: the folder checks in `start_program` then see what a removal left.
    let account_lock = match (&account, app.ai.state_dir.as_deref()) {
        (None, _) => None,
        (Some(a), Some(state)) => {
            Some(accounts::hold(state, a).map_err(|e| format!("account {a}: {e}"))?)
        }
        (Some(a), None) => return Err(format!("account {a}: account folder missing")),
    };
    // The tracker's start time must precede the program's first write (SEC-9).
    let tracker = review::start(app, root);
    let (tab_term, program, output, usage_files, grant) =
        start_program(app, place, tool, account.as_deref(), start, root, kind)?;
    let mut session = AiSession::new(
        TermTab::new(tab_term, program, output),
        &tool.name,
        account,
        root.to_path_buf(),
        mode,
    );
    session.account_lock = account_lock;
    session.shared = shared;
    session.name = name;
    session.changes = tracker;
    session.usage_file = usage_files.as_ref().map(|f| f.report.clone());
    session.usage_files = usage_files;
    session.team_grant = grant;
    session.auto_switch = app.settings.ai_auto_switch;
    // Only claude ever runs as the team (SEC-T12), so no other tool keeps the kind.
    session.team = matches!(kind, spawn::Kind::Team { .. }) && tool.name == spawn::TEAM_TOOL;
    session.started(start);
    app.ai.sessions.push(session);
    app.dirty = true;
    Ok(())
}

/// AC-2: a named claude / codex account's history entry is linked to the tool's shared folder
/// before its session starts ([`history::ensure`]); when it cannot be, the session still starts,
/// unshared, with one warning naming the reason. The default account is the shared folder.
fn share_history(app: &mut App, tool: &str, account: Option<&str>) -> bool {
    let Some(shared) = app.ai.history_dirs.get(tool).cloned() else {
        return false;
    };
    let Some(name) = account else {
        return true;
    };
    // A missing or invalid account is reported by the hold that follows.
    let Some(dir) = app
        .ai
        .state_dir
        .as_deref()
        .and_then(|s| accounts::path_of(s, name).ok())
        // place: local-state (account folder)
        .filter(|d| d.symlink_metadata().is_ok())
    else {
        return false;
    };
    match history::ensure(&dir, tool, &shared) {
        history::Shared::Linked => true,
        history::Shared::NotShared(why) => {
            if app.ai.history_warned.insert(format!("{tool}@{name}")) {
                app.warn(format!("{tool}@{name}: history not shared ({why})"));
            }
            false
        }
    }
}

/// The program, its tab output flag, the usage files of a claude session (AC-3), and the
/// native leader grant of a team run (P2-9).
pub(crate) type Started = (
    vr_term::Terminal,
    PathBuf,
    Arc<AtomicBool>,
    Option<usage::SessionFiles>,
    Option<team_start::Grant>,
);

/// Starts `tool` as a program on this machine for a session of `place`, which must be LOCAL
/// (SEC-S6, AC-T11): a session of an SSH place starts on its server ([`remote::spawn`]), so
/// this refuses before anything local is read, built or run (no account, snapshot or grant).
fn start_program(
    app: &mut App,
    place: PlaceId,
    tool: &AiTool,
    account: Option<&str>,
    start: spawn::Start<'_>,
    root: &Path,
    kind: spawn::Kind<'_>,
) -> Result<Started, String> {
    if !place.is_local() {
        return Err(app.t("ai_place.not_local").to_string());
    }
    start_run(app, tool, account, start, root, kind, true)
}

/// [`start_program`]; `native`: a claude team run may ask for the native tools (false: the
/// prose path, after a native start whose process could not be bound).
fn start_run(
    app: &mut App,
    tool: &AiTool,
    account: Option<&str>,
    start: spawn::Start<'_>,
    root: &Path,
    kind: spawn::Kind<'_>,
    native: bool,
) -> Result<Started, String> {
    let path = agent_path(app);
    let program = spawn::resolve(&tool.command, path.as_deref())
        .ok_or_else(|| format!("{} not on PATH (ai_tools in settings)", tool.name))?;
    let words = match start {
        spawn::Start::Mode(mode) => spawn::args(tool, mode),
        // SEC-24: the id is checked again where the arguments are built.
        spawn::Start::Id(id) => {
            spawn::args_by_id(tool, id).ok_or("the session id cannot be used")?
        }
    };
    let mut args: Vec<OsString> = words.into_iter().map(OsString::from).collect();
    // SEC-T8, SEC-T10..12: `--plugin-dir <snapshot>` for a local claude session with one, and
    // the first prompt of a new team conversation only.
    spawn::kind_args(&tool.name, kind, start, &mut args);
    // P2-9: a team leader gets the native tools only from the orchestrator of its repo (a new
    // token for every run); else it runs the prose path, with one notice.
    let mut grant = None;
    if native && matches!(kind, spawn::Kind::Team { .. }) && tool.name == spawn::TEAM_TOOL {
        match team_start::leader_grant(app, root) {
            Ok(g) => grant = Some(g),
            Err(why) => team_start::prose_notice(app, &why),
        }
    }
    // D118-6, AC-T9: the account's own ai-dev-team installs, turned off in the settings file
    // (read-only scan, on every start: a switch is a start on the new account).
    let plugins_off = plugin_installs::for_session(app, tool, account, kind);
    // P4-6 (D130–D132): every local root, granted in the same settings file; never to the
    // native leader, whose allow list holds only the team tools (D142, SEC-O9), nor through a
    // claude whose failed hook would not block (D141). `root` is the folder the process starts
    // in: the hook never takes it back (D-WS2-34).
    let granted = if grant.is_some() {
        None
    } else {
        roots::for_session(app, tool, root)
    };
    let granted = granted.filter(|_| roots::claude_supported(app, &program));
    // HU-0: a claude run's hand-off file, new for every run (an inherited one was removed with
    // the other VR_IDE_ variables).
    let handoff = if tool.name == spawn::TEAM_TOOL {
        let ai = &mut app.ai;
        ai.state_dir
            .as_deref()
            .and_then(|state| ai.auto_clear.new_path(state))
    } else {
        None
    };
    // The grant's hook keeps vr-ide's state folder unwritable; this run's own hand-off file is
    // the one exception (auto-clear), never another session's.
    let granted = granted.map(|mut g| {
        g.exempt.extend(handoff.iter().cloned());
        g
    });
    // M7b (AC-M12, SEC-M7): a native leader gets the user-level overrides the index vouches for,
    // as a 0400 snapshot beside its config (read-allowed in its settings, named in its env) and
    // as the same text in its system prompt. A prose leader gets none of it.
    let overrides = match &grant {
        Some(g) => leader_overrides(app, g),
        None => mon_override::ForLeader::default(),
    };
    let leader = grant.is_some().then_some(overrides.snapshot);
    // SEC-22, SEC-32: two argv elements, before the tool's own arguments.
    let mut usage_files = usage_files(app, tool, leader, &plugins_off, granted.as_ref());
    if grant.is_some() && usage_files.is_none() {
        // Without the settings file the allow-list is missing: all three or none.
        team_start::retire(app, grant.take());
        let why = team_start::Prose::Failed("no settings file".into());
        team_start::prose_notice(app, &why);
        // The prose start keeps its own settings (plugin off-list, statusLine).
        usage_files = self::usage_files(app, tool, None, &plugins_off, granted.as_ref());
    }
    if let Some(g) = &grant {
        spawn::native_args(&tool.name, kind, g.config(), &mut args);
        // One flag with one value in front of `--mcp-config`, which `--plugin-dir` still closes.
        if let Some(text) = overrides.prompt {
            let flag = OsString::from(mon_override::SYSTEM_PROMPT_FLAG);
            args.splice(0..0, [flag, OsString::from(text)]);
        }
    }
    if let Some(f) = &mut usage_files {
        // AW-4: a typed `/ai-dev-team:update` is vr-ide's update only in a team run.
        f.team_run = team_cmds::hears(kind);
    }
    if let Some(f) = &usage_files {
        args.splice(0..0, f.args.iter().cloned());
        // P4-6: before `--settings <file>`, a flag with one value, which ends claude's variadic
        // `--add-dir` whatever follows. No permission mode (D141): claude's own applies.
        if let Some(r) = &f.roots {
            args.splice(0..0, roots::start_args(&r.start));
        } else if f.grant_failed && !app.ai.grant_warned {
            app.ai.grant_warned = true;
            let text = app.t("ai_roots.grant_failed");
            app.warn(text);
        }
    }
    let mut env = Vec::new();
    if let Some(p) = &path {
        env.push((OsString::from("PATH"), spawn::absolute_path(p)));
    }
    env.extend(spawn::account_env(
        app.ai.state_dir.as_deref(),
        tool,
        account,
    )?);
    let mut env_remove = spawn::internal_vars(std::env::vars_os());
    // SEC-38: an inherited variable pointing at one of vr-ide's accounts never reaches an agent
    // started without that account (a named account's own variable is set after the removal).
    if let Some(state) = app.ai.state_dir.as_deref() {
        env_remove.extend(history::stray_vars(state, std::env::vars_os()));
    }
    if grant.is_some() {
        env.push((OsString::from(spawn::NATIVE_ENV), OsString::from("1")));
    } else {
        env_remove.push(OsString::from(spawn::NATIVE_ENV));
    }
    // Only a native leader's own snapshot; an inherited value is removed here
    // (`spawn::internal_vars`, which every child spawn shares) and set again only for that leader.
    let snapshot = grant
        .as_ref()
        .and(usage_files.as_ref())
        .and_then(|f| f.overrides.as_ref());
    match snapshot {
        Some(s) => env.push((
            OsString::from(mon_override::ENV),
            s.path().as_os_str().to_owned(),
        )),
        None => env_remove.push(OsString::from(mon_override::ENV)),
    }
    if let Some(p) = &handoff {
        env.push((
            OsString::from(spawn::HANDOFF_ENV),
            p.clone().into_os_string(),
        ));
    }
    let extras = SpawnExtras {
        marker: None,
        env_remove,
        attention: true,
        hosts_programs: false,
    };
    let output = Arc::new(AtomicBool::new(false));
    let size = grid_size(app);
    let t = match term::spawn_sized(app, &output, &program, args, root, extras, env, size) {
        Ok(t) => t,
        Err(e) => {
            team_start::retire(app, grant);
            return Err(e.to_string());
        }
    };
    if let (Some(p), Some(pid)) = (handoff, t.pid()) {
        app.ai.auto_clear.add_run(pid, p);
    }
    if let Some(g) = &mut grant {
        // SEC-O5: right after the spawn, the leader's tree becomes the token's root.
        team_start::bind(app, g, t.pid());
        if !g.bound {
            // An unbound grant must not outlive this start, and the run must not keep the
            // native env and config: it ends now and starts again on the prose path.
            t.force_kill();
            drop(t);
            drop(usage_files);
            team_start::retire(app, grant.take());
            let why = team_start::Prose::Failed("the leader process could not be bound".into());
            team_start::prose_notice(app, &why);
            return start_run(app, tool, account, start, root, kind, false);
        }
        let token = g.token().clone();
        // AC-M12: the monitor_status baseline is the listing the prompt was built from, also
        // when that listing failed (kept is then empty), never a later read.
        pin_workers(app, &token, kind, overrides.kept.into_iter().collect());
    }
    Ok((t, program, output, usage_files, grant))
}

/// The overrides of a native leader starting with `g` (M7b, AC-M12): its snapshot is
/// `<run>/<sid>-overrides.md`, `<run>/<sid>.json` being the grant's config. Entries left out are
/// logged here and listed by the Monitor view ([`mon_override::list`]).
fn leader_overrides(app: &App, g: &team_start::Grant) -> mon_override::ForLeader {
    let config = g.config();
    let sid = config.file_stem().and_then(|s| s.to_str());
    let (Some(state), Some(run), Some(sid)) = (app.ai.state_dir.as_deref(), config.parent(), sid)
    else {
        return mon_override::ForLeader::default();
    };
    let f = mon_override::for_leader(state, run, sid);
    for d in &f.dropped {
        tracing::warn!("overrides: {:?} left out ({})", d.heading, d.reason.text());
    }
    if let Some(e) = &f.error {
        tracing::warn!("overrides: {e}");
    }
    f
}

/// A native leader runs (P4-2a, spec Track T item 5): every worker this leader (its grant
/// `token`) starts uses this run's pinned snapshot, named by the snapshot folder
/// (`snap/<commit>`); another leader's workers keep their own run. `kept`: the overrides of the
/// leader's system prompt, the baseline of its monitor view, which starts even without a pin.
fn pin_workers(
    app: &mut App,
    token: &crate::orch::mcp::Token,
    kind: spawn::Kind<'_>,
    kept: crate::orch::tools::OverrideKeys,
) {
    let commit = match kind {
        spawn::Kind::Team { plugin_dir } => plugin_dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| vr_git_write::Oid::new(n).ok()),
        _ => None,
    };
    let source = team_start::plugin_source(app);
    let Some(o) = app.orch.get() else {
        tracing::warn!("plugin: the leader's snapshot was not pinned for its workers");
        return;
    };
    match (commit, source) {
        (Some(commit), Some(source)) => {
            let run = crate::orch::worker::PinnedRun { source, commit };
            if !o.pin_run_with_overrides(token, run, Some(kept)) {
                tracing::warn!("plugin: the leader's session ended before its snapshot was pinned");
            }
        }
        _ => {
            if o.start_leader_view(token, Some(kept)) {
                tracing::warn!(
                    "plugin: no snapshot to pin for the leader's workers; its monitor view started"
                );
            } else {
                tracing::warn!(
                    "plugin: no snapshot to pin for the leader's workers, and its session ended \
                     before its monitor view started"
                );
            }
        }
    }
}

/// AC-3, SEC-22: claude with a state folder reports through the statusLine helper, codex
/// (AC-8, SEC-32) its conversation id through the notify helper; the first one of a run sweeps
/// what ended windows left. A path the helper cannot be named by gives one notice per run and a
/// start without it.
/// `leader`: a native leader's start, with its overrides snapshot when it has one.
fn usage_files(
    app: &mut App,
    tool: &AiTool,
    leader: Option<Option<mon_override::SnapshotFile>>,
    plugins_off: &[String],
    granted: Option<&roots::Grant>,
) -> Option<usage::SessionFiles> {
    let claude = match tool.name.as_str() {
        "claude" => true,
        "codex" => false,
        _ => return None,
    };
    // P2-9, SEC-O9, M7b SEC-M7: a native leader's settings allow only the team server's tools
    // (and its snapshot) and deny writes under `<state>/team`.
    let prepare = |s: &Path, e: &Path| match (claude, leader) {
        (true, Some(snapshot)) => usage::prepare_leader(s, e, plugins_off, snapshot),
        (true, None) => usage::prepare_claude_granted(s, e, &[], plugins_off, granted),
        (false, _) => usage::prepare_codex(s, e),
    };
    let state = app.ai.state_dir.clone()?;
    if !app.ai.usage_swept {
        app.ai.usage_swept = true;
        usage::sweep(&state);
    }
    let exe = match app.ai.usage_exe.clone() {
        Some(e) => Ok(e),
        None => std::env::current_exe().map_err(|_| "vr-ide path unusable"),
    };
    match exe.and_then(|e| prepare(&state, &e)) {
        Ok(files) => Some(files),
        Err(why) => {
            if !app.ai.usage_warned {
                app.ai.usage_warned = true;
                let what = if tool.name == "codex" {
                    "codex session id"
                } else {
                    "claude usage"
                };
                app.warn(format!("{what} not available ({why})"));
            }
            None
        }
    }
}

/// Reads the reports that changed, on every loop pass (claude may report while silent or while
/// the panel is hidden; SEC-25 / SEC-39 bound it: an `lstat` per session at most every 250 ms, a
/// read at most once a second); true when a session's usage changed.
pub(crate) fn read_usage(app: &mut App, now: std::time::Instant) -> bool {
    let p = &mut app.ai;
    let mut reported = Vec::new();
    let wall = usage::now_secs();
    for (i, s) in p.sessions.iter_mut().enumerate() {
        let Some(path) = &s.usage_file else {
            continue;
        };
        let Some(read) = s.usage_poll.check(path, now) else {
            continue;
        };
        p.usage_reads += 1;
        // A bad or missing report is ignored, without a notice (SEC-25).
        if let Some(u) = read {
            // The run reports: a conversation resumed by id was found.
            s.switch.unconfirmed = false;
            let first = !s.run_reported;
            // claude rewrites the report on every statusLine run, also with no new answer from
            // the provider: the same report again changes nothing, not even its time, so the
            // account's newer record from another session stays or still comes.
            if !first && s.own_report.as_ref() == Some(&u) {
                continue;
            }
            let windows = |u: &usage::Usage| (u.five_hour, u.seven_day);
            let has = u.five_hour.is_some() || u.seven_day.is_some();
            let new_windows =
                has && (first || s.own_report.as_ref().map(windows) != Some(windows(&u)));
            s.run_reported = true;
            s.own_report = Some(u.clone());
            let shown = if new_windows {
                // Its own read is the newest of its account until another session's record
                // is newer ([`usage_sync::apply`]).
                s.usage_at = Some(wall);
                u
            } else {
                // Only its id or model changed, or it reports no window yet: the windows
                // shown, perhaps the account's newer record, stay with their time.
                let cur = s.usage.clone().unwrap_or_default();
                usage::Usage {
                    five_hour: cur.five_hour,
                    seven_day: cur.seven_day,
                    ..u
                }
            };
            if s.usage.as_ref() != Some(&shown) || first {
                // Kept past a switch or a close: the tab menu's last known usage (AC-13).
                if (shown.five_hour.is_some() || shown.seven_day.is_some())
                    && let Some(key) = limits::state_key(&s.tool, s.account.as_deref())
                {
                    p.account_usage.insert(key, shown.clone());
                }
                s.usage = Some(shown);
                reported.push(i);
            }
        }
    }
    // Whether the account works and is limited (SEC-27).
    let secs = usage::now_secs();
    for &i in &reported {
        limits::on_report(app, i);
        usage::warn_high(app, i, secs, now);
    }
    !reported.is_empty()
}

/// The session grid's size: the panel's last frame, else where the next frame puts it.
fn grid_size(app: &App) -> (u16, u16) {
    let grid = |r: Rect| (r.height > 1 && r.width > 0).then(|| (r.width, r.height - 1));
    if let Some(size) = grid(app.layout.ai) {
        return size;
    }
    let mut l = app.layout;
    if l.status.height > 0 {
        crate::ui::layout::place_ai(&mut l, app.ai.width_percent, app.ai.width_cols);
        if let Some(size) = grid(l.ai) {
            return size;
        }
    }
    (80, 24)
}

/// Starts the picker's choice: the second step when the tool resumes, else a new session.
fn picker_enter(app: &mut App) {
    let Some(p) = &mut app.ai.picker else {
        return;
    };
    if p.adding.is_some() {
        add_account(app);
        return;
    }
    if let Some(tool) = p.add_tool() {
        p.adding = Some(picker::AddField {
            tool: tool.to_string(),
            text: String::new(),
            error: None,
        });
        app.dirty = true;
        return;
    }
    // The team picker lists only claude and always starts a new conversation (SEC-T11).
    let team = p.team;
    // The place the picker was opened for: the session starts there, wherever the focus went.
    let place = p.place;
    let (tool, account, mode) = if let Some(s) = &p.second {
        (s.tool.clone(), s.account.clone(), s.modes[s.selected])
    } else if let Some(f) = &p.folders {
        let (tool, account, new_only) = (f.tool.clone(), f.account.clone(), f.new_only);
        let Some(folder) = f.folder().cloned() else {
            add_folder(app, tool, account);
            return;
        };
        p.folder = folder;
        if !new_only && !team && open_second(app, &tool, &account) {
            return;
        }
        (tool, account, StartMode::New)
    } else {
        let Some((tool, account)) = p.choice() else {
            return;
        };
        let (tool, account) = (tool.to_string(), account.map(str::to_string));
        // Two or more workspace folders, or none: the folder comes next (AC-5, D3).
        if picker::asks_folder_in(app, place) {
            let start = start_at(app, place);
            let mut step =
                picker::FolderStep::build_in(app, place, &tool, account.as_deref(), &start);
            step.new_only = team;
            if let Some(p) = &mut app.ai.picker {
                p.folders = Some(step);
            }
            app.dirty = true;
            return;
        }
        if !team && open_second(app, &tool, &account) {
            return;
        }
        (tool, account, StartMode::New)
    };
    let Some(folder) = app.ai.picker.as_ref().map(|p| p.folder.clone()) else {
        return;
    };
    if team {
        team_start::launch(app, account, folder);
        return;
    }
    let started =
        find_tool(app, &tool).and_then(|t| open_new_in(app, place, &t, account, mode, &folder));
    if let Err(e) = started {
        app.error(format!("AI: {e}"));
    }
}

/// The second step (D14) for `tool` when it can pick up an earlier conversation: true when it
/// opened, false when the tool only starts New.
fn open_second(app: &mut App, tool: &str, account: &Option<String>) -> bool {
    let Ok(t) = find_tool(app, tool) else {
        return false;
    };
    let place = app.ai.picker.as_ref().map_or(PlaceId::LOCAL, |p| p.place);
    // A server start offers New and Continue last only (R25).
    let modes = if !place.is_local() {
        spawn::remote_modes(&t)
    } else {
        spawn::modes(&t)
    };
    if modes.len() < 2 {
        return false;
    }
    if let Some(p) = &mut app.ai.picker {
        p.second = Some(picker::Second {
            tool: tool.to_string(),
            account: account.clone(),
            modes,
            selected: 0,
        });
    }
    app.dirty = true;
    true
}

/// `+ Add folder…` (AC-8, D5): the folder picker popup over the AI picker, which stays open
/// under it (Esc in the popup comes back to the folder step).
pub(crate) fn add_folder(app: &mut App, tool: String, account: Option<String>) {
    app.ai.pending_add = None;
    let place = app.ai.picker.as_ref().map_or(PlaceId::LOCAL, |p| p.place);
    let why = crate::folder_picker::PickFor::AiAddFolder {
        tool,
        account,
        place,
    };
    // A server session adds a folder of its own place: that place's server picker, never this
    // disk's (AC-R5, SEC-S1).
    if !place.is_local() {
        crate::commands::workspace::server_picker(app, place, why);
        return;
    }
    app.open_folder_picker("Add Folder", why);
}

/// The folder picked from `+ Add folder…`: added with the `/ws add` rules, then a New session
/// of `tool` starts there. While the add is still checked, the session waits for that folder
/// ([`roots_changed`]); a refused folder (a nested one included, D-WS2-2) says why.
pub(crate) fn add_folder_picked(
    app: &mut App,
    place: PlaceId,
    tool: String,
    account: Option<String>,
    picked: PathBuf,
) {
    // The picker stays open under the folder popup: a team picker adds a team start.
    let team = app.ai.picker.as_ref().is_some_and(|p| p.team);
    let wait = PendingAdd {
        tool: tool.clone(),
        account: account.clone(),
        picked: picked.clone(),
        team,
        place,
    };
    // A server folder waits before the check: the path the helper resolves (a link's target)
    // replaces `picked` in it ([`folder_resolved`]), and the session starts when that folder
    // becomes a root of its place, whether the answer comes at once or late.
    let remote = !place.is_local();
    if remote {
        app.ai.pending_add = Some(wait.clone());
    }
    let added = if remote {
        app.add_server_root(place, &picked, false)
    } else {
        app.add_root_checked(&picked)
    };
    match added {
        // Remote: the roots change already started it in the resolved folder.
        Some(Ok(_)) if remote => {}
        Some(Ok(id)) => {
            let root = app.workspace.get(id).and_then(|r| r.local_path());
            let Some(root) = root.map(Path::to_path_buf) else {
                return;
            };
            start_new_in(app, &tool, account, &root, team);
        }
        Some(Err(e)) => {
            if remote {
                app.ai.pending_add = None;
            }
            app.error(format!("AI: Add Folder: {e}"));
        }
        None if remote => {}
        None => app.ai.pending_add = Some(wait),
    }
}

/// The helper resolved the server folder `asked` to `real` (R28e): an AI add waiting for `asked`
/// now waits for `real`, the path the root is stored under.
pub(crate) fn folder_resolved(app: &mut App, asked: &Path, real: &Path) {
    if let Some(wait) = &mut app.ai.pending_add
        && wait.picked == asked
    {
        wait.picked = real.to_path_buf();
    }
}

/// The workspace folders changed: a session waiting for an added folder starts once that
/// folder is a root. Any other change drops the wait, so a later, unrelated add never starts
/// a session.
pub(crate) fn roots_changed(app: &mut App) {
    // P4-6 (D132): running sessions follow the workspace at once.
    roots::sync(app);
    refresh_folder_step(app);
    let Some(wait) = app.ai.pending_add.take() else {
        return;
    };
    // The picked folder passed the add check a moment ago, so resolving its links answers at
    // once; roots are stored resolved.
    // A server folder is never resolved on this disk (SEC-S1): the helper's answer replaced it.
    let canon = if wait.place.is_local() {
        // place: guarded (a LOCAL folder only)
        wait.picked.canonicalize().ok()
    } else {
        None
    };
    // Only a root of the wait's own place: a folder of the same path on another place is
    // another folder (SEC-S2).
    let root = place_ws(app, wait.place).and_then(|ws| {
        ws.roots().iter().find_map(|r| {
            // place: own-place (a root of the wait's place, started on that same place)
            let p = r.on(wait.place)?;
            (p == wait.picked.as_path() || canon.as_deref() == Some(p)).then(|| p.to_path_buf())
        })
    });
    if let Some(root) = root {
        if wait.place.is_local() {
            start_new_in(app, &wait.tool, wait.account, &root, wait.team);
        } else {
            start_new_at(app, wait.place, &wait.tool, wait.account, &root, wait.team);
        }
    }
}

/// An open folder step lists the workspace folders as they are now, keeping the selected
/// folder (or `+ Add folder…`) when it is still there; a second step on a folder that left
/// the workspace goes back to the folder step. A session only starts in a workspace folder
/// (D3: only those are restored).
fn refresh_folder_step(app: &mut App) {
    let Some(old) = app.ai.picker.as_ref().and_then(|p| p.folders.clone()) else {
        return;
    };
    let keep = old.folder().cloned();
    let place = app.ai.picker.as_ref().map_or(PlaceId::LOCAL, |p| p.place);
    let mut step = picker::FolderStep::build_in(
        app,
        place,
        &old.tool,
        old.account.as_deref(),
        keep.as_deref().unwrap_or(Path::new("")),
    );
    step.new_only = old.new_only;
    if keep.is_none() {
        step.selected = step.roots.len();
    }
    let roots: Vec<PathBuf> = step.roots.iter().map(|(_, p)| p.clone()).collect();
    if let Some(p) = &mut app.ai.picker {
        if p.second.is_some() && !roots.contains(&p.folder) {
            p.second = None;
        }
        p.folders = Some(step);
    }
    app.dirty = true;
}

/// A New session of `tool` on `account` in `root`, in place of the picker; `team`: a team
/// start (its copy is checked first, [`team_start::launch`]).
/// [`start_new_in`] on SSH place `place`: a New session of `tool` on that server in `root` (a
/// folder of that place). The AI team runs on this machine only: a team start is refused with
/// the table's notice.
fn start_new_at(
    app: &mut App,
    place: PlaceId,
    tool: &str,
    account: Option<String>,
    root: &Path,
    team: bool,
) {
    if team {
        app.warn(crate::place::not_available(app.lang(), "The AI team"));
        return;
    }
    let started = find_tool(app, tool)
        .and_then(|t| open_new_in(app, place, &t, account, StartMode::New, root));
    if let Err(e) = started {
        app.error(format!("AI: {e}"));
    }
}

fn start_new_in(app: &mut App, tool: &str, account: Option<String>, root: &Path, team: bool) {
    if team {
        team_start::launch(app, account, root.to_path_buf());
        return;
    }
    let started =
        find_tool(app, tool).and_then(|t| open_new(app, &t, account, StartMode::New, root));
    if let Err(e) = started {
        app.error(format!("AI: {e}"));
    }
}

/// Enter on an exited session: its tool again in the same tab, with the continue arguments
/// when the tool has them. A local claude tab obtains its ai-dev-team snapshot first, off the
/// UI thread ([`team_start::check`]): a team tab its run's pinned one, an ordinary tab the
/// current one; it starts once that answered ([`restart_checked`]).
fn restart(app: &mut App) {
    let i = app.ai.active;
    let Some(s) = app.ai.active_session_mut() else {
        return;
    };
    // A switch owns the tab until its new run is in it (SEC-28).
    if s.switch.busy() {
        return;
    }
    let (team, serial, tool) = (s.team, s.serial, s.tool.clone());
    // A session of an SSH place has no snapshot (AC-T11): it starts again as a plain session
    // on its server, with no check.
    if !place_of(app, i).is_local() || !team_start::needs_check(app, &tool, team) {
        restart_in(app, i, spawn::Kind::Ordinary);
        return;
    }
    if team_start::waits_for(app, serial) {
        if team {
            app.info(app.t("team.already"));
        }
        return;
    }
    if let Err(e) = team_start::check(app, team_start::Then::Restart { serial }) {
        app.error(e);
    }
}

/// The snapshot check for the Enter-restart of tab `serial` answered: the tab starts again on
/// that snapshot (a team tab as a team run, an ordinary one with or without the plugin), or
/// the check's one notice says why not. A tab that was closed, or got a run of its own
/// meanwhile, is left as it is.
pub(crate) fn restart_checked(
    app: &mut App,
    serial: u64,
    ready: Result<team_start::Ready<'_>, String>,
) {
    let Some(i) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
        return;
    };
    match ready {
        Ok(ready) => {
            let team = app.ai.sessions[i].team;
            if team && let Some(run) = ready.run {
                app.ai.sessions[i].run = Some(run.clone());
            }
            restart_in(app, i, ready.kind(team));
        }
        Err(e) => app.error(e),
    }
}

/// [`restart`] of session `i` as `kind`.
pub(crate) fn restart_in(app: &mut App, i: usize, kind: spawn::Kind<'_>) {
    // A session of an SSH place starts again on its server (AC-R15).
    let place = place_of(app, i);
    if !place.is_local() {
        if app.ai.sessions.get(i).is_some_and(|s| !s.running()) {
            remote::restart(app, i);
        }
        return;
    }
    let Some(s) = app.ai.sessions.get_mut(i) else {
        return;
    };
    if s.switch.busy() || s.running() {
        return;
    }
    // A run started by id that did not find the conversation: the id is given up, so this
    // start is not the same failure again.
    let refused = s.id_refused();
    if refused && let Some(u) = &mut s.usage {
        u.session_id = None;
    }
    // It then starts a new conversation: codex's `resume --last` and, with shared history,
    // claude's `--continue` could pick another tab's (D62, D88). codex without any id does too
    // ([`spawn::new_without_id`]).
    let fresh = refused;
    let (name, account, root) = (s.tool.clone(), s.account.clone(), s.root.clone());
    let id = s.session_id().map(str::to_string);
    let unheld = account.is_some() && s.account_lock.is_none();
    // A new run: what the folder holds now is its starting point.
    if let Some(c) = &s.changes {
        c.resume();
    }
    // A failed switch let the account go (SEC-28): no run on it without the hold.
    let lock = match (&account, app.ai.state_dir.as_deref()) {
        (Some(a), Some(state)) if unheld => match accounts::hold(state, a) {
            Ok(lock) => Some(lock),
            Err(e) => {
                app.error(format!("AI: account {a}: {e}"));
                return;
            }
        },
        _ => None,
    };
    let with_accounts = !named_accounts(app, &name).is_empty();
    let result = find_tool(app, &name).and_then(|tool| {
        // SEC-31: the known conversation, not the folder's latest one.
        let start = if fresh {
            spawn::Start::Mode(StartMode::New)
        } else {
            spawn::again(&tool, id.as_deref(), with_accounts)
        };
        let unknown = start == spawn::Start::Mode(StartMode::New)
            && (fresh || spawn::new_without_id(&tool, with_accounts));
        // A team tab: `--plugin-dir` on every start, the first prompt only on a new
        // conversation (fresh, or no usable id) (SEC-T8, SEC-T11).
        start_program(app, place, &tool, account.as_deref(), start, &root, kind).map(|r| {
            let by_id = matches!(start, spawn::Start::Id(_));
            (r, start.mode(), by_id, unknown)
        })
    });
    match result {
        Ok(((t, program, output, usage_files, grant), mode, by_id, unknown)) => {
            if unknown {
                app.info(format!(
                    "{}: conversation id not known; started a new conversation",
                    usage::account_name(&name, account.as_deref())
                ));
            }
            if let Some(s) = app.ai.sessions.get_mut(i) {
                // The run before has exited: nothing overlaps (SEC-28).
                s.tab.replace(t, program, output);
                s.mode = mode;
                if lock.is_some() {
                    s.account_lock = lock;
                }
                // The last run's files go; the usage it reported stays until a new report, but
                // a New run is another conversation: the old id must not be resumed for it.
                if mode == StartMode::New
                    && let Some(u) = &mut s.usage
                {
                    u.session_id = None;
                }
                s.usage_file = usage_files.as_ref().map(|f| f.report.clone());
                s.usage_files = usage_files;
                s.usage_poll = Default::default();
                s.limit_seen = false;
                s.limit_watch.restarted();
                s.started(match id.as_deref() {
                    Some(id) if by_id => spawn::Start::Id(id),
                    _ => spawn::Start::Mode(mode),
                });
                // P2-9: the last run's token is revoked, the new run's kept.
                let old = std::mem::replace(&mut s.team_grant, grant);
                team_start::retire(app, old);
            } else {
                team_start::retire(app, grant);
            }
            app.dirty = true;
        }
        Err(e) => app.error(format!("AI: {e}")),
    }
}

/// Closes session `i` at once when its program has exited; else "Close session?" asks first,
/// Cancel selected.
pub fn close_asking(app: &mut App, i: usize) {
    let Some(s) = app.ai.sessions.get(i) else {
        return;
    };
    if !s.running() {
        close(app, i);
        return;
    }
    let message = format!(
        "{} is running; closing the session ends it.",
        app.ai.label(i)
    );
    let mut dialog = ConfirmDialog::new("Close session?", message, &[CLOSE, CANCEL]);
    dialog.selected = 1;
    let action = DialogAction::CloseAiSession {
        serial: s.serial,
        pid: s.tab.pid(),
    };
    app.open_dialog(DialogWidget::Confirm(dialog), action);
}

/// Close was chosen: the session asked about goes when it is still on the run it was asked
/// about, or that run simply ended (an exited tab needs no asking); a run that replaced it
/// stays with a notice. A session already gone is nothing to do.
pub fn answer_close(app: &mut App, serial: u64, pid: Option<u32>) {
    let Some(i) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
        return;
    };
    let s = &app.ai.sessions[i];
    if s.running() && s.tab.pid() != pid {
        let label = app.ai.label(i);
        app.warn(format!("{label}: its run changed; not closed"));
        return;
    }
    close(app, i);
}

/// Closes session `i` without asking (its process group is hung up). The last one leaves the
/// empty state while the panel shows.
pub fn close(app: &mut App, i: usize) {
    let Some(serial) = app.ai.sessions.get(i).map(|s| s.serial) else {
        return;
    };
    review::session_closing(app, serial);
    let p = &mut app.ai;
    // Dropping the session ends its tracker and deletes its store (SEC-10).
    let mut s = p.sessions.remove(i);
    s.tab.close_later();
    let grant = s.team_grant.take();
    // The team run ends with its tab: its record no longer keeps its snapshot.
    let run = s.run.take();
    p.selection = None;
    p.captured = false;
    if let Some(picker) = &mut p.picker
        && let Some(b) = &mut picker.back
    {
        *b = b.saturating_sub(usize::from(i <= *b && *b > 0));
    }
    if p.sessions.is_empty() {
        p.active = 0;
        if p.picker.is_none() && p.visible {
            reveal(app);
        }
    } else if i < p.active || p.active >= p.tab_count() {
        p.active = p.active.saturating_sub(1);
    }
    team_start::retire(app, grant);
    if let Some(run) = run {
        team_start::forget_run(app, run);
    }
    app.dirty = true;
}

// ---- accounts (D11) ---------------------------------------------------------------------------

/// Enter in the name field (D64): the account folder is made (SEC-15, SEC-16) and the tool's
/// own login runs in a new terminal tab on that folder ([`login_tab`]); vr-ide shows no sign-in
/// window of its own. A refused name stays in the field with the reason under it.
fn add_account(app: &mut App) {
    let Some(p) = &app.ai.picker else {
        return;
    };
    let Some(field) = &p.adding else {
        return;
    };
    let (tool, name, folder) = (field.tool.clone(), field.text.clone(), p.folder.clone());
    let team = p.team;
    let made = match app.ai.state_dir.as_deref() {
        Some(state) => accounts::create(state, &tool, &name),
        None => Err("account folders are not available".to_string()),
    };
    if let Err(e) = made {
        if let Some(f) = app.ai.picker.as_mut().and_then(|p| p.adding.as_mut()) {
            f.error = Some(e);
        }
        app.dirty = true;
        return;
    }
    let opened = find_tool(app, &tool).and_then(|t| login_tab(app, &t, &name, &folder));
    match opened {
        Ok(hint) => {
            close_picker(app);
            let who = usage::account_name(&tool, Some(&name));
            // The login tab now has the focus, so the team picker cannot wait for it: the
            // team starts on the new account once it is signed in, by name.
            if team {
                app.info(app.tf("team.account_added", &[("name", &name), ("hint", &hint)]));
            } else {
                app.info(format!(
                    "Account {name} created: {hint}, then pick {who} in the AI panel"
                ));
            }
        }
        Err(e) => {
            rebuild_picker(app);
            app.error(format!(
                "AI: account {name} created; its sign-in did not start: {e}"
            ));
        }
    }
}

/// The `PATH` every agent is looked up on and started with (A5): the login shell's, then
/// vr-ide's own, so the tools and their accounts are the same whatever launched vr-ide.
pub(crate) fn agent_path(app: &App) -> Option<OsString> {
    spawn::tool_path(app.ai.login_path.get(), std::env::var_os("PATH").as_deref())
}

/// [`agent_path`] without waiting for the login shell: `None` while it is still read (then
/// vr-ide's own `PATH` alone, and `pending` true).
pub(crate) fn agent_path_now(app: &App) -> (Option<OsString>, bool) {
    let own = std::env::var_os("PATH");
    match app.ai.login_path.try_get() {
        Some(login) => (spawn::tool_path(login, own.as_deref()), false),
        None => (spawn::tool_path(None, own.as_deref()), true),
    }
}

/// One warning when the login shell's `PATH` could not be read (A5): agents are then looked up
/// on vr-ide's own `PATH` only, which from the desktop icon may not find them. Run each pass
/// of the loop; true when it warned.
pub fn login_path_notice(app: &mut App) -> bool {
    if app.ai.login_path_noticed {
        return false;
    }
    let Some(why) = app.ai.login_path.failure().map(str::to_string) else {
        return false;
    };
    app.ai.login_path_noticed = true;
    app.warn(format!(
        "AI: the login shell's PATH was not read ({why}); agents are looked up on vr-ide's own PATH"
    ));
    true
}

/// The named accounts of `tool` (D63): once there is one, the tool's own config is offered nowhere.
pub(crate) fn named_accounts(app: &App, tool: &str) -> Vec<String> {
    match app.ai.state_dir.as_deref() {
        Some(s) if picker::supports_accounts(tool) => accounts::for_tool(s, tool),
        _ => Vec::new(),
    }
}

/// D64: the tool's own login for account `name` in a new terminal tab of the panel, started in
/// `root`: the tool's program (found as a session's is, SEC-8) with its fixed login words
/// ([`accounts::login`]), the account's variable in that tab's environment only (SEC-18), no
/// `VR_IDE_*` and no inherited account variable (SEC-38). The history entry is linked first, as
/// a session start does (AC-2). Returns what the user does in the tab.
fn login_tab(
    app: &mut App,
    tool: &AiTool,
    name: &str,
    root: &Path,
) -> Result<&'static str, String> {
    let (words, hint) = accounts::login(&tool.name).ok_or("no login for this tool")?;
    let path = agent_path(app);
    let program = spawn::resolve(&tool.command, path.as_deref())
        .ok_or_else(|| format!("{} not on PATH (ai_tools in settings)", tool.name))?;
    share_history(app, &tool.name, Some(name));
    // SEC-37: held for as long as the login runs, so the folder cannot be removed under it
    // (taken after the history link, which needs the account to itself).
    let state = app.ai.state_dir.clone().ok_or("no state folder")?;
    let hold = accounts::hold(&state, name)?;
    let mut env = Vec::new();
    if let Some(p) = &path {
        env.push((OsString::from("PATH"), spawn::absolute_path(p)));
    }
    env.extend(spawn::account_env(
        app.ai.state_dir.as_deref(),
        tool,
        Some(name),
    )?);
    let extras = SpawnExtras {
        marker: None,
        env_remove: spawn::internal_vars(std::env::vars_os()),
        attention: false,
        hosts_programs: false,
    };
    let args = words.iter().map(OsString::from).collect();
    let output = Arc::new(AtomicBool::new(false));
    let t = term::spawn_program_env(app, &output, &program, args, root, extras, env)
        .map_err(|e| e.to_string())?;
    term::push_tab(app, t, program, output, None, true);
    if let Some(tab) = app.terminal.tabs.last_mut() {
        tab.cwd = Some(root.to_path_buf());
        tab.login = Some((name.to_string(), hold));
    }
    term::reveal(app);
    Ok(hint)
}

/// Why account `name` cannot be removed now: sessions are open on it (running or not; names are
/// unique across tools), its login runs in a terminal tab (SEC-37), or another session holds it,
/// in another vr-ide window or not on a tab of this one (D-WS2-11).
pub(crate) fn account_busy(app: &App, name: &str) -> Option<String> {
    if let Some(at) = app
        .terminal
        .tabs
        .iter()
        .position(|t| t.running() && t.login.as_ref().is_some_and(|(n, _)| n == name))
    {
        return Some(format!(
            "Not removed: the login of {name} runs in terminal tab {}; finish it or close the tab first",
            at + 1
        ));
    }
    let tabs: Vec<String> = app
        .ai
        .sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| s.account.as_deref() == Some(name))
        .map(|(i, _)| (i + 1).to_string())
        .collect();
    match tabs.as_slice() {
        [] => {}
        [one] => {
            return Some(format!(
                "Not removed: close the session on {name} first, tab {one}"
            ));
        }
        _ => {
            return Some(format!(
                "Not removed: close the {} sessions on {name} first, tabs {}",
                tabs.len(),
                tabs.join(", ")
            ));
        }
    }
    // D-WS2-11: another session holds the account (D17): one of another vr-ide window, or one of
    // this window that no tab shows on it (a switch moving to it, a team); refused before the
    // question, so nothing is asked that the removal would refuse.
    app.ai
        .state_dir
        .as_deref()
        .filter(|state| accounts::in_use(state, name))
        .map(|_| app.tf("ai_switch.remove_in_use_other", &[("name", &name)]))
}

/// Delete on a picker row: a named account asks first ([`ask_remove_account`]); the tool's own
/// config (the single row of a tool without accounts) stays.
fn ask_remove_picked(app: &mut App) {
    // The server's own login: no local account is listed or removed there (D36 Q4).
    let place = app.ai.picker.as_ref().map_or(PlaceId::LOCAL, |p| p.place);
    if !place.is_local() {
        app.warn(crate::place::not_available(
            app.lang(),
            "AI accounts, usage and switching",
        ));
        return;
    }
    let Some(p) = &app.ai.picker else {
        return;
    };
    if p.second.is_some() || p.folders.is_some() {
        return;
    }
    let Some((tool, account)) = p.choice() else {
        return;
    };
    let tool = tool.to_string();
    let Some(name) = account.map(str::to_string) else {
        if picker::supports_accounts(&tool) {
            app.info(format!("{tool}'s own config is no account to remove"));
        }
        return;
    };
    ask_remove_account(app, &tool, &name);
}

/// Remove for account `name` of `tool` (the picker's Delete, the tab menu's Remove account…):
/// asks first, Cancel selected (SEC-17), unless a session is open on it.
pub(crate) fn ask_remove_account(app: &mut App, tool: &str, name: &str) {
    term::release_login_holds(app);
    if let Some(why) = account_busy(app, name) {
        app.warn(why);
        return;
    }
    let Some(path) = app
        .ai
        .state_dir
        .as_deref()
        .and_then(|s| accounts::path_of(s, name).ok())
    else {
        return;
    };
    let shown = crate::git::home_relative(&path);
    // The history entry itself, never what is behind it: a link is the shared history.
    // place: local-state (account folder)
    let history = match history::entry(tool).map(|e| path.join(e).symlink_metadata()) {
        Some(Ok(m)) if m.file_type().is_symlink() => {
            "The shared conversation history stays; only this account's link to it goes.\n"
        }
        Some(Ok(_)) => "Its conversation history is not shared and is deleted too.\n",
        _ => "",
    };
    let message = format!(
        "Deletes {shown}/ for good: its {tool} login and settings.\n\
         {history}\
         The sign-in stays valid at the provider; to end it, run /logout in a session on \
         {name} first.\n\
         Other accounts and {tool}'s own config stay."
    );
    let mut dialog = ConfirmDialog::new(
        format!("Remove account {name}?"),
        message,
        &[REMOVE, CANCEL],
    );
    dialog.selected = 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoveAiAccount(name.to_string()),
    );
}

/// Remove was chosen: checked again (a session may have started on it meanwhile), then the
/// folder is deleted for good (SEC-17) and the picker lists what is left.
pub fn answer_remove_account(app: &mut App, name: &str) {
    term::release_login_holds(app);
    if let Some(why) = account_busy(app, name) {
        app.warn(why);
        return;
    }
    let Some(state) = app.ai.state_dir.clone() else {
        return;
    };
    let removed = accounts::remove(&state, name);
    if removed.is_ok() {
        // Not written later either: the removed account's limit must not come back (D91).
        app.ai.state_writes.forget(name);
    }
    match removed {
        Ok(None) => app.info(format!("Account {name} removed")),
        Ok(Some(why)) => app.warn(format!("Account {name} removed; {why}")),
        Err(e) => app.error(format!("Not removed: {name}, {e}")),
    }
    rebuild_picker(app);
}

/// The open picker listed again (accounts changed), on the same tool's first row.
fn rebuild_picker(app: &mut App) {
    let Some(old) = app.ai.picker.take() else {
        return;
    };
    let tool = old.rows.get(old.selected).and_then(|r| match r {
        picker::Row::Choice { tool, .. } | picker::Row::Add { tool } => Some(tool.clone()),
        picker::Row::Header { .. } => None,
    });
    let prefer = tool.as_deref().map(|t| (t, None));
    // On the picker's own place: an SSH place's picker lists its server's tools again.
    let picker = Picker::build_in(app, old.place, old.folder, prefer, old.back, old.team);
    app.ai.picker = Some(picker);
    app.dirty = true;
}

// ---- event loop, layout -----------------------------------------------------------------------

/// After a wake: other sessions' tabs are refreshed while the panel shows (the active one is
/// snapshot by the next frame). True when the panel must be redrawn.
pub fn refresh(app: &mut App) -> bool {
    let mut changed = attention::collect(app);
    let p = &mut app.ai;
    let active = if p.picker_active() {
        usize::MAX
    } else {
        p.active
    };
    for (i, s) in p.sessions.iter_mut().enumerate() {
        if !s.tab.take_output() {
            continue;
        }
        s.limit_watch.output();
        if i == active {
            p.selection = None;
        }
        // A hidden panel draws nothing; not re-arming the Notify keeps a busy agent from
        // waking the loop.
        if p.visible && i != active {
            s.tab.refresh();
        }
        changed |= p.visible;
    }
    let listed = review::refresh(app);
    changed || listed
}

/// Gives every session the grid size, an exited one less the rows of its exited line (after
/// each layout change; a no-op when equal).
pub fn fit(app: &mut App, grid: Rect) {
    if grid.width == 0 || grid.height == 0 {
        return;
    }
    for s in &app.ai.sessions {
        let reserved = crate::ui::ai_view::reserved_rows(app, s, grid);
        let width =
            grid.width - u16::from(crate::ui::ai_view::bar_rect(s, grid, reserved).is_some());
        s.tab.resize(width, grid.height - reserved, app.cell_px);
    }
}

/// Snapshot of the active session for this frame.
pub fn snapshot_active(app: &mut App) {
    if let Some(s) = app.ai.active_session_mut() {
        s.tab.refresh();
    }
}

/// Stops the Monitor view's job, then ends every session and waits for them, in parallel.
pub fn shutdown(app: &mut App) {
    monitor_tab::shutdown(app);
    let sessions = std::mem::take(&mut app.ai.sessions);
    app.ai.visible = false;
    let handles: Vec<_> = sessions
        .into_iter()
        .filter_map(|s| s.tab.into_terminal())
        .filter_map(|t| {
            std::thread::Builder::new()
                .name("vr-term-quit".into())
                .spawn(move || drop(t))
                .ok()
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
}

// ---- keys, paste ------------------------------------------------------------------------------

/// Keys while the panel has the focus: the `[ai]` table runs its commands; in the picker the
/// arrows, Enter and Esc work it; every other key goes to the session's program. Built in:
/// shift+pageup / pagedown scroll back, ctrl+shift+c copies the selection, ctrl+shift+v pastes; on an exited session Enter starts
/// it again and the close-file keys close it. False when the panel does not have the focus.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if app.dialog.is_some() {
        return false;
    }
    // The tab menu takes the keys it uses while it is open (AC-12).
    if tab_menu::handle_key(app, key) {
        return true;
    }
    // A panel over the whole editor area leaves nothing else to type into.
    if covers_editor(app) && matches!(app.focus, Focus::Editor | Focus::FindBar | Focus::Search) {
        app.focus = Focus::Ai;
    }
    if app.focus != Focus::Ai {
        return false;
    }
    if !app.ai.visible {
        crate::commands::search::focus_editor(app);
        return false;
    }
    let chord = chord_from_key(key, app.keyboard_enhanced);
    if let Some(cmd) = chord
        .as_ref()
        .and_then(|c| app.keymap.command_for_in(Context::Ai, c))
    {
        let cmd = cmd.to_owned();
        app.run_command(&cmd, CmdArgs::None);
        return true;
    }
    if term::nul_toggles_in_terminal(app)
        && term::is_nul(key)
        && let Some(cmd) = app.keymap.command_for_in(Context::Ai, &term::tick_chord())
    {
        let cmd = cmd.to_owned();
        app.run_command(&cmd, CmdArgs::None);
        return true;
    }
    if board_tab::handle_key(app, key) || monitor_tab::handle_key(app, key) {
        return true;
    }
    if app.ai.picker_active() {
        picker_key(app, key);
        return true;
    }
    if review::handle_key(app, key) {
        return true;
    }
    if chord.as_ref() == Some(&term::copy_chord()) {
        copy_chord_selection(app);
        return true;
    }
    app.ai.selection = None;
    let Some(s) = app.ai.active_session_mut() else {
        return true;
    };
    s.tab.refresh();
    let modes = s.tab.grid.modes;
    let shift_only = key.modifiers == KeyModifiers::SHIFT;
    // Scrolling back works on an exited session too: its output stays to be read.
    if shift_only && matches!(key.code, K::PageUp | K::PageDown) && !modes.alt_screen {
        let lines = s.tab.grid.rows.saturating_sub(1).max(1) as isize;
        let up = key.code == K::PageUp;
        s.tab.scroll_by(if up { lines } else { -lines });
        app.dirty = true;
        return true;
    }
    // Typed while a switch replaces the run: the user took over, whichever run got the key
    // (SEC-30).
    if s.switch.busy() {
        s.switch.typed = true;
    }
    if !s.running() {
        let closes = chord
            .as_ref()
            .is_some_and(|c| app.keymap.keys_for("file.close").contains(c));
        if key.code == K::Enter && key.modifiers.is_empty() {
            restart(app);
        } else if closes {
            let i = app.ai.active;
            close(app, i);
        }
        return true;
    }
    if chord.as_ref() == Some(&term::paste_chord()) {
        if let Some(text) = app.clipboard.get() {
            paste(app, &text);
        }
        return true;
    }
    if let Some(k) = term::term_key(key) {
        let bytes = encode_key(k, modes);
        s.tab.scroll_to_bottom();
        send_typed(app, &bytes);
    }
    true
}

fn picker_key(app: &mut App, key: &KeyEvent) {
    if !key.modifiers.is_empty() && key.modifiers != KeyModifiers::SHIFT {
        return;
    }
    if let Some(field) = app.ai.picker.as_mut().and_then(|p| p.adding.as_mut()) {
        match key.code {
            K::Char(c) if field.text.chars().count() < picker::FIELD_MAX => {
                field.text.push(c);
                field.error = None;
            }
            K::Backspace => {
                field.text.pop();
                field.error = None;
            }
            K::Enter => add_account(app),
            K::Esc => {
                if let Some(p) = &mut app.ai.picker {
                    p.adding = None;
                }
            }
            _ => {}
        }
        app.dirty = true;
        return;
    }
    match key.code {
        K::Delete => ask_remove_picked(app),
        K::Up | K::Down => {
            if let Some(p) = &mut app.ai.picker {
                p.step(key.code == K::Down);
            }
        }
        K::Enter => picker_enter(app),
        // Esc steps back: second step → folder step → tools → closed.
        K::Esc => {
            let back = app
                .ai
                .picker
                .as_mut()
                .is_some_and(|p| p.second.take().is_some() || p.folders.take().is_some());
            if !back {
                close_picker(app);
            }
        }
        _ => {}
    }
    app.dirty = true;
}

/// Pasted text for the focused session, bracketed when the program enabled it.
pub fn paste(app: &mut App, text: &str) {
    if app.ai.picker_active()
        && let Some(field) = app.ai.picker.as_mut().and_then(|p| p.adding.as_mut())
    {
        // One line, as typed; the validator judges the rest.
        let line = text.lines().next().unwrap_or("");
        let room = picker::FIELD_MAX.saturating_sub(field.text.chars().count());
        field.text.extend(line.chars().take(room));
        field.error = None;
        app.dirty = true;
        return;
    }
    let Some(s) = app.ai.active_session_mut() else {
        return;
    };
    s.tab.refresh();
    if s.switch.busy() {
        s.switch.typed = true;
    }
    if !s.running() {
        return;
    }
    s.tab.scroll_to_bottom();
    let bytes = encode_paste(text, s.tab.grid.modes);
    app.ai.selection = None;
    send_typed(app, &bytes);
}

/// Keys or a paste for the active session: input that ends a limit event once answered.
fn send_typed(app: &mut App, bytes: &[u8]) {
    // AW-4: `/ai-dev-team:update` in a team tab is vr-ide's update, never sent to claude (nor
    // recorded as a line sent).
    if team_cmds::take_update(app, bytes) {
        return;
    }
    if let Some(s) = app.ai.active_session_mut() {
        s.limit_watch.typed_input(bytes);
        s.switch.typed = true;
        let serial = s.serial;
        // HU-0: no auto-clear while the user works in the tab.
        app.ai.auto_clear.typed(serial, std::time::Instant::now());
    }
    send(app, bytes);
}

/// Writes to the active session; a program that stopped reading gets one warning.
fn send(app: &mut App, bytes: &[u8]) {
    let Some(s) = app.ai.active_session() else {
        return;
    };
    match s.tab.write(bytes) {
        Ok(()) | Err(vr_term::TermError::Closed) => {}
        Err(e) => {
            let text = format!("AI: {e}");
            if !app.notices.iter().any(|n| n.text == text) {
                app.warn(text);
            }
        }
    }
}

// ---- mouse ------------------------------------------------------------------------------------

/// A left click on the tab bar's `hit`. The `±N` count opens the change review, which an SSH
/// workspace refuses as it refuses `ai.changes` (SEC-R8: the review reads this disk).
pub(crate) fn bar_action(app: &mut App, hit: BarHit) {
    match hit {
        BarHit::New => open_picker(app),
        BarHit::Changes => {
            if app.place_allows(crate::place_table::command("ai.changes")) {
                review::open_list(app);
            }
        }
        BarHit::Close(i) if i >= app.ai.sessions.len() => close_picker(app),
        BarHit::Close(i) => close_asking(app, i),
        BarHit::Tab(i) => {
            app.ai.active = i;
            app.ai.selection = None;
            reveal(app);
        }
    }
}

/// What a click on the tab bar hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarHit {
    New,
    /// The `±N` count: opens the changes list.
    Changes,
    Close(usize),
    Tab(usize),
}

/// Mouse on the panel: the separator resizes it; a tab is chosen, its 'x' closes it, '+' opens
/// the picker; in the picker a click starts a row; in a session the mouse goes to the program
/// when it asked for it (shift bypasses that), otherwise a drag selects and copies and the wheel
/// scrolls back. False for events outside the panel.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    // An open tab menu sees every mouse event first (AC-12).
    if tab_menu::handle_mouse(app, ev) {
        return true;
    }
    if app.ai.resizing {
        match ev.kind {
            MK::Drag(MB::Left) => resize_to(app, ev.column),
            MK::Up(MB::Left) => app.ai.resizing = false,
            _ => {}
        }
        return true;
    }
    if board_tab::handle_mouse(app, ev) || monitor_tab::handle_mouse(app, ev) {
        return true;
    }
    let area = app.layout.ai;
    // The open changes list sits between the tab bar and the session.
    let list_rows = if app.ai.list.is_some() && !app.ai.picker_active() {
        app.ai.list_rows.min(area.height.saturating_sub(1))
    } else {
        0
    };
    let grid_area = Rect::new(
        area.x,
        area.y + 1 + list_rows,
        area.width,
        area.height.saturating_sub(1 + list_rows),
    );
    if app.ai.bar_drag {
        let bar = app.ai.active_session().and_then(|s| {
            let reserved = crate::ui::ai_view::reserved_rows(app, s, grid_area);
            crate::ui::ai_view::bar_rect(s, grid_area, reserved)
        });
        match (ev.kind, bar) {
            (MK::Drag(MB::Left), Some(bar)) => bar_scroll_to(app, bar, ev.row),
            // Anything else means the left button is up (a missed release included).
            _ => app.ai.bar_drag = false,
        }
        app.dirty = true;
        return true;
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.ai.captured = false;
    }
    if app.ai.captured && matches!(ev.kind, MK::Drag(_) | MK::Up(_)) {
        let (row, col) = term::clamp_cell(cell_area(app, grid_area), ev.column, ev.row);
        if matches!(ev.kind, MK::Up(_)) {
            app.ai.captured = false;
        }
        forward_mouse(app, ev, col as u16, row as u16);
        return true;
    }
    if app.ai.selecting && matches!(ev.kind, MK::Drag(MB::Left) | MK::Up(MB::Left)) {
        let cell = term::clamp_cell(cell_area(app, grid_area), ev.column, ev.row);
        if let Some(sel) = &mut app.ai.selection {
            sel.head = cell;
        }
        if matches!(ev.kind, MK::Up(_)) {
            app.ai.selecting = false;
            copy_selection(app);
        }
        app.dirty = true;
        return true;
    }
    let inside = |r: Rect| {
        ev.column >= r.x && ev.column < r.x + r.width && ev.row >= r.y && ev.row < r.y + r.height
    };
    if !app.ai.visible {
        return false;
    }
    if inside(app.layout.ai_sep) {
        if ev.kind == MK::Down(MB::Left) {
            app.ai.resizing = true;
        }
        return true;
    }
    if !inside(area) {
        return false;
    }
    app.dirty = true;
    if ev.row == area.y {
        if ev.kind == MK::Down(MB::Left) {
            match bar_hit(app, ev.column - area.x) {
                Some(hit) => bar_action(app, hit),
                None => app.focus = Focus::Ai,
            }
        } else if ev.kind == MK::Down(MB::Right)
            && let Some(BarHit::Tab(i) | BarHit::Close(i)) = bar_hit(app, ev.column - area.x)
            && i < app.ai.sessions.len()
        {
            tab_menu::open(app, i, (ev.column, ev.row));
        }
        return true;
    }
    if ev.row < grid_area.y {
        if ev.kind == MK::Down(MB::Left)
            && let Some(row) = crate::ui::ai_changes::row_at(app, ev.row - area.y - 1)
        {
            review::click_row(app, row);
        }
        return true;
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.focus = Focus::Ai;
        if let Some(l) = &mut app.ai.list {
            l.focused = false;
        }
    }
    if app.ai.picker_active() {
        if ev.kind == MK::Down(MB::Left) {
            picker_click(app, ev.row.saturating_sub(grid_area.y));
        }
        return true;
    }
    let bar = app.ai.active_session().and_then(|s| {
        let reserved = crate::ui::ai_view::reserved_rows(app, s, grid_area);
        crate::ui::ai_view::bar_rect(s, grid_area, reserved)
    });
    if let Some(bar) = bar
        && ev.column == bar.x
        && ev.row >= bar.y
        && ev.row < bar.y + bar.height
    {
        match ev.kind {
            MK::Down(MB::Left) => {
                app.ai.bar_drag = true;
                bar_scroll_to(app, bar, ev.row);
            }
            MK::ScrollUp | MK::ScrollDown => {
                let lines = WHEEL_LINES as isize;
                if let Some(s) = app.ai.active_session_mut() {
                    s.tab.scroll_by(if ev.kind == MK::ScrollUp {
                        lines
                    } else {
                        -lines
                    });
                }
            }
            _ => {}
        }
        if matches!(ev.kind, MK::Down(MB::Left) | MK::ScrollUp | MK::ScrollDown) {
            app.ai.selection = None;
        }
        return true;
    }
    if crate::links::mouse(app, crate::links::Pane::Ai, ev, grid_area) {
        return true;
    }
    let Some(s) = app.ai.active_session_mut() else {
        return true;
    };
    s.tab.refresh();
    let modes = s.tab.grid.modes;
    let (col, row) = (ev.column - grid_area.x, ev.row - grid_area.y);
    let reporting = modes.mouse_reporting && s.tab.scroll == 0 && s.running();
    if reporting && !ev.modifiers.contains(KeyModifiers::SHIFT) {
        if matches!(ev.kind, MK::Down(_)) {
            app.ai.captured = true;
        }
        forward_mouse(app, ev, col, row);
        return true;
    }
    match ev.kind {
        MK::Down(MB::Left) => {
            let cell = (usize::from(row), usize::from(col));
            app.ai.selection = Some(Selection {
                anchor: cell,
                head: cell,
            });
            app.ai.selecting = true;
        }
        MK::ScrollUp | MK::ScrollDown => {
            let up = ev.kind == MK::ScrollUp;
            if modes.alt_screen {
                if s.running() {
                    let k = vr_term::KeyEvent::plain(if up {
                        vr_term::KeyCode::Up
                    } else {
                        vr_term::KeyCode::Down
                    });
                    let bytes = encode_key(k, modes).repeat(WHEEL_LINES);
                    send(app, &bytes);
                }
            } else {
                let lines = WHEEL_LINES as isize;
                s.tab.scroll_by(if up { lines } else { -lines });
                app.ai.selection = None;
            }
        }
        _ => {}
    }
    true
}

/// `grid_area` without the scroll bar's column: the cells the program can be told about.
fn cell_area(app: &App, grid_area: Rect) -> Rect {
    let bar = app.ai.active_session().and_then(|s| {
        let reserved = crate::ui::ai_view::reserved_rows(app, s, grid_area);
        crate::ui::ai_view::bar_rect(s, grid_area, reserved)
    });
    Rect::new(
        grid_area.x,
        grid_area.y,
        grid_area.width - u16::from(bar.is_some()),
        grid_area.height,
    )
}

/// Scrolls the active session so the scroll bar's thumb sits at screen row `row`.
fn bar_scroll_to(app: &mut App, bar: Rect, row: u16) {
    let Some(s) = app.ai.active_session_mut() else {
        return;
    };
    let rel = row.clamp(bar.y, bar.y + bar.height - 1) - bar.y;
    let want = crate::ui::scrollbar::scroll_at(bar.height, s.tab.grid.scrollback_len, rel);
    s.tab.scroll_by(want as isize - s.tab.scroll as isize);
}

fn bar_hit(app: &App, x: u16) -> Option<BarHit> {
    let bar = crate::ui::ai_view::tab_bar(app, app.layout.ai.width);
    if bar
        .changes
        .as_ref()
        .is_some_and(|(text, at)| x >= *at && usize::from(x - *at) < text.chars().count())
    {
        return Some(BarHit::Changes);
    }
    if bar
        .plus
        .is_some_and(|p| x >= p && x < p + crate::ui::ai_view::PLUS_WIDTH)
    {
        return Some(BarHit::New);
    }
    bar.tabs
        .iter()
        .find(|t| x >= t.x && x < t.x + t.width)
        .map(|t| match t.close {
            Some(c) if x == t.x + c => BarHit::Close(t.index),
            _ => BarHit::Tab(t.index),
        })
}

/// A click on picker line `line` (0 = the grid's first row) selects that row and starts it.
fn picker_click(app: &mut App, line: u16) {
    let Some(p) = &mut app.ai.picker else {
        return;
    };
    // The name field shifts the rows under it; clicks wait until it is closed.
    if p.adding.is_some() {
        return;
    }
    let Some(i) = usize::from(line).checked_sub(crate::ui::ai_view::PICKER_ROWS_AT) else {
        return;
    };
    if let Some(s) = &mut p.second {
        // The tool's name heads the second step.
        let Some(m) = i.checked_sub(1).filter(|&m| m < s.modes.len()) else {
            return;
        };
        s.selected = m;
    } else if let Some(f) = &mut p.folders {
        // The tool's name heads the folder step too.
        let Some(r) = i.checked_sub(1).filter(|&r| r < f.rows()) else {
            return;
        };
        f.selected = r;
    } else {
        if !matches!(
            p.rows.get(i),
            Some(picker::Row::Choice { .. } | picker::Row::Add { .. })
        ) {
            return;
        }
        p.selected = i;
    }
    picker_enter(app);
}

fn forward_mouse(app: &mut App, ev: &MouseEvent, col: u16, row: u16) {
    let (Some(kind), Some(s)) = (term::mouse_kind(ev.kind), app.ai.active_session()) else {
        return;
    };
    let m = vr_term::MouseEvent {
        kind,
        col,
        row,
        mods: vr_term::Modifiers {
            shift: false,
            alt: ev.modifiers.contains(KeyModifiers::ALT),
            ctrl: ev.modifiers.contains(KeyModifiers::CONTROL),
        },
    };
    let bytes = encode_mouse(m, s.tab.grid.modes);
    // A mouse report is input too: no continue prompt is typed over it (SEC-30).
    if !bytes.is_empty()
        && let Some(s) = app.ai.active_session_mut()
    {
        s.switch.typed = true;
        let serial = s.serial;
        app.ai.auto_clear.typed(serial, std::time::Instant::now());
    }
    send(app, &bytes);
}

/// Copies the selection for ctrl+shift+c; the key never reaches the agent.
fn copy_chord_selection(app: &mut App) {
    let text = match (app.ai.selection, app.ai.active_session()) {
        (Some(sel), Some(s)) if sel.anchor != sel.head => term::selected_text(&s.tab.grid, sel),
        _ => String::new(),
    };
    if text.is_empty() {
        app.info(app.t("terminal.nothing_to_copy"));
    } else if let Err(e) = app.clipboard.set(&text) {
        app.error(format!("AI: copy failed: {e}"));
    }
}

fn copy_selection(app: &mut App) {
    let (Some(sel), Some(s)) = (app.ai.selection, app.ai.active_session()) else {
        return;
    };
    // A click (press and release on one cell) only gives the focus: it selects nothing and
    // leaves what the user copied elsewhere on the clipboard (AC-P3).
    if sel.anchor == sel.head {
        app.ai.selection = None;
        return;
    }
    let text = term::selected_text(&s.tab.grid, sel);
    if text.is_empty() {
        app.ai.selection = None;
        return;
    }
    if let Err(e) = app.clipboard.set(&text) {
        app.error(format!("AI: copy failed: {e}"));
    }
}

/// An exited session's status (`[exited 0]`), `None` while it runs.
pub fn exit_code(s: &AiSession) -> Option<i32> {
    match s.tab.status() {
        TermStatus::Exited(c) => Some(c),
        TermStatus::Running | TermStatus::ConnectionLost => None,
    }
}
