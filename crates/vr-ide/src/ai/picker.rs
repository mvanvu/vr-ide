//! The session picker (ui-spec S2, D14): the installed tools of `ai_tools`, grouped by tool,
//! then the folder when the workspace has several or none (AC-5), then — for a tool that can
//! pick up an earlier conversation — New / Continue last / Choose earlier. It only
//! looks for the programs on `PATH`; it never reads the tools' history.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::spawn::{self, StartMode};
use crate::app::App;
use crate::places::PlaceId;

/// One row of the first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A tool's name above its account rows (not selectable).
    Header { tool: String },
    /// `+ Add account…` under a tool that can take accounts.
    Add { tool: String },
    /// A start: `tool` on `account` (`None`: the tool's own config, offered only while the tool
    /// has no accounts, D63). `single`: drawn as one row with the tool's name. `open`: its
    /// sessions now.
    Choice {
        tool: String,
        account: Option<String>,
        open: usize,
        single: bool,
    },
}

/// The folder step (AC-5, D3) after the tool: the workspace folders, then `+ Add folder…`.
/// Shown with two or more workspace folders, or with none (then only `+ Add folder…`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderStep {
    pub tool: String,
    pub account: Option<String>,
    /// Each workspace folder: its name and path.
    pub roots: Vec<(String, PathBuf)>,
    /// A root, or `roots.len()` for `+ Add folder…`.
    pub selected: usize,
    /// Opened by `/ai <tool>`: the folder starts a New session, with no second step.
    pub new_only: bool,
}

impl FolderStep {
    /// The step for `tool` on `account` over the workspace's folders now; the folder `prefer`
    /// (where the session would start) is preselected when it is one of them.
    pub fn build(app: &App, tool: &str, account: Option<&str>, prefer: &Path) -> Self {
        FolderStep::build_in(app, PlaceId::LOCAL, tool, account, prefer)
    }

    /// [`FolderStep::build`] over the folders of `place` only (S8a: a session starts in a
    /// folder of its own place, never another place's).
    pub fn build_in(
        app: &App,
        place: PlaceId,
        tool: &str,
        account: Option<&str>,
        prefer: &Path,
    ) -> Self {
        let roots: Vec<(String, PathBuf)> = super::place_ws(app, place)
            .map(|ws| {
                ws.roots()
                    .iter()
                    // place: own-place (the folders of `place`, picked to start on that place)
                    .filter_map(|r| Some((r.name.clone(), r.on(place)?.to_path_buf())))
                    .collect()
            })
            .unwrap_or_default();
        let selected = roots.iter().position(|(_, p)| p == prefer).unwrap_or(0);
        FolderStep {
            tool: tool.to_string(),
            account: account.map(str::to_string),
            roots,
            selected,
            new_only: false,
        }
    }

    /// The selected folder; `None` on `+ Add folder…`.
    pub fn folder(&self) -> Option<&PathBuf> {
        self.roots.get(self.selected).map(|(_, p)| p)
    }

    /// Rows: the folders, then `+ Add folder…`.
    pub fn rows(&self) -> usize {
        self.roots.len() + 1
    }
}

/// The folder step is asked when the workspace does not have exactly one folder (AC-5).
pub fn asks_folder(app: &App) -> bool {
    asks_folder_in(app, PlaceId::LOCAL)
}

/// [`asks_folder`] for a session of `place`: its own folders count.
pub fn asks_folder_in(app: &App, place: PlaceId) -> bool {
    super::place_ws(app, place).map_or(0, |ws| ws.len()) != 1
}

/// The second step for the chosen tool and account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Second {
    pub tool: String,
    pub account: Option<String>,
    pub modes: Vec<StartMode>,
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    /// The place the session starts on, decided by code when the picker opened
    /// ([`super::new_place`]): moving the focus meanwhile does not change it.
    pub place: PlaceId,
    /// Where the session starts: the active file's workspace folder (canonical when it exists),
    /// a folder of `place`.
    pub folder: PathBuf,
    pub rows: Vec<Row>,
    /// Tools of `ai_tools` not found on `PATH`, by name.
    pub missing: Vec<String>,
    /// Every name of `ai_tools`, for the "no tool found" line.
    pub configured: Vec<String>,
    pub selected: usize,
    pub second: Option<Second>,
    /// The folder step while it is open; it stays under an open second step, so Esc there
    /// comes back to it.
    pub folders: Option<FolderStep>,
    /// The name field of `+ Add account…` while it is open.
    pub adding: Option<AddField>,
    /// The tab to go back to on Esc; `None`: the picker is the empty state (Esc hides).
    pub back: Option<usize>,
    /// The account store as it was when the rows were read ([`sync`]).
    pub stamp: StoreStamp,
    /// When [`sync`] last looked at the store; `None`: not yet.
    pub checked: Option<Instant>,
    /// The rows were read while the login shell's `PATH` was not known yet (A5).
    pub path_pending: bool,
    /// Opened by "AI: Start Team": only claude is listed, and the choice starts the team
    /// (a new conversation, no second step).
    pub team: bool,
}

/// The name field of `+ Add account…`: what is typed and why Enter refused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddField {
    pub tool: String,
    pub text: String,
    pub error: Option<String>,
}

/// Longest text the name field takes; the validator refuses past 32 anyway.
pub const FIELD_MAX: usize = 64;

/// Tools whose config folder can be swapped per session (D11: `CLAUDE_CONFIG_DIR`,
/// `CODEX_HOME`); they list their accounts under a header.
pub fn supports_accounts(tool: &str) -> bool {
    super::accounts::var_for(tool).is_some()
}

impl Picker {
    /// The rows for the tools installed now; `prefer` (the active session's tool and account)
    /// is preselected when listed, else the first start.
    pub fn build(
        app: &App,
        folder: PathBuf,
        prefer: Option<(&str, Option<&str>)>,
        back: Option<usize>,
    ) -> Picker {
        Picker::build_for(app, folder, prefer, back, false)
    }

    /// [`Picker::build`]; `team`: the team picker, which lists only claude. On the window's
    /// own place (LOCAL; until S10a the old remote window's).
    pub fn build_for(
        app: &App,
        folder: PathBuf,
        prefer: Option<(&str, Option<&str>)>,
        back: Option<usize>,
        team: bool,
    ) -> Picker {
        Picker::build_in(app, PlaceId::LOCAL, folder, prefer, back, team)
    }

    /// [`Picker::build_for`] for sessions of `place`: an SSH place lists its server's tools.
    pub fn build_in(
        app: &App,
        place: PlaceId,
        folder: PathBuf,
        prefer: Option<(&str, Option<&str>)>,
        back: Option<usize>,
        team: bool,
    ) -> Picker {
        if !place.is_local() {
            return Picker::build_remote(app, place, folder, prefer, back);
        }
        // Taken before the rows are read: a change made meanwhile is seen by the next [`sync`].
        let stamp = store_stamp(app.ai.state_dir.as_deref());
        // Never waits for the login shell: while it is read the rows come from vr-ide's own
        // PATH and [`sync`] reads them again once it is known.
        let (path, path_pending) = super::agent_path_now(app);
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for tool in &app.settings.ai_tools {
            if team && tool.name != spawn::TEAM_TOOL {
                continue;
            }
            if spawn::resolve(&tool.command, path.as_deref()).is_none() {
                missing.push(tool.name.clone());
                continue;
            }
            // Sessions of this place only: a server session is not this machine's tool.
            let open = |account: Option<&str>| {
                app.ai
                    .sessions
                    .iter()
                    .filter(|s| s.tool == tool.name && s.account.as_deref() == account)
                    .filter(|s| super::session_place(app, s) == place)
                    .count()
            };
            let named = if supports_accounts(&tool.name) {
                app.ai
                    .state_dir
                    .as_deref()
                    .map(|s| super::accounts::for_tool(s, &tool.name))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            // The tool's own config only while it has no accounts (D63): with accounts, each
            // row runs exactly the account it names.
            if named.is_empty() {
                rows.push(Row::Choice {
                    tool: tool.name.clone(),
                    account: None,
                    open: open(None),
                    single: true,
                });
                if supports_accounts(&tool.name) {
                    rows.push(Row::Add {
                        tool: tool.name.clone(),
                    });
                }
                continue;
            }
            rows.push(Row::Header {
                tool: tool.name.clone(),
            });
            for name in named {
                rows.push(Row::Choice {
                    tool: tool.name.clone(),
                    open: open(Some(&name)),
                    account: Some(name),
                    single: false,
                });
            }
            rows.push(Row::Add {
                tool: tool.name.clone(),
            });
        }
        let first = rows
            .iter()
            .position(|r| matches!(r, Row::Choice { .. }))
            .unwrap_or(0);
        let selected = prefer
            .and_then(|(t, a)| {
                rows.iter().position(|r| {
                    matches!(r, Row::Choice { tool, account, .. }
                        if tool == t && account.as_deref() == a)
                })
            })
            .unwrap_or(first);
        Picker {
            place,
            folder,
            rows,
            missing,
            configured: app
                .settings
                .ai_tools
                .iter()
                .map(|t| t.name.clone())
                .collect(),
            selected,
            second: None,
            folders: None,
            adding: None,
            back,
            stamp,
            checked: None,
            path_pending,
            team,
        }
    }

    /// The rows of SSH place `place` (R25, AC-R10): one row per tool its server has, from the
    /// last answer of that server's lookup ([`super::remote::Lookup`]), on the server's own login
    /// (no account rows, no `+ Add account…`, D36 Q4). Nothing of this machine is looked up:
    /// neither its `PATH` nor its account store.
    fn build_remote(
        app: &App,
        place: PlaceId,
        folder: PathBuf,
        prefer: Option<(&str, Option<&str>)>,
        back: Option<usize>,
    ) -> Picker {
        let lookup = super::remote::lookup(app, place);
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for tool in &app.settings.ai_tools {
            if lookup.found(tool) != super::remote::Found::Yes {
                missing.push(tool.name.clone());
                continue;
            }
            let open = app
                .ai
                .sessions
                .iter()
                .filter(|s| s.tool == tool.name && super::session_place(app, s) == place)
                .count();
            rows.push(Row::Choice {
                tool: tool.name.clone(),
                account: None,
                open,
                single: true,
            });
        }
        let selected = prefer
            .and_then(|(t, _)| {
                rows.iter()
                    .position(|r| matches!(r, Row::Choice { tool, .. } if tool == t))
            })
            .unwrap_or(0);
        Picker {
            place,
            folder,
            rows,
            missing,
            configured: app
                .settings
                .ai_tools
                .iter()
                .map(|t| t.name.clone())
                .collect(),
            selected,
            second: None,
            folders: None,
            adding: None,
            back,
            stamp: StoreStamp::default(),
            checked: None,
            path_pending: lookup.pending(),
            team: false,
        }
    }

    /// The selected start of the first step.
    pub fn choice(&self) -> Option<(&str, Option<&str>)> {
        match self.rows.get(self.selected)? {
            Row::Choice { tool, account, .. } => Some((tool, account.as_deref())),
            Row::Header { .. } | Row::Add { .. } => None,
        }
    }

    /// The tool of the selected `+ Add account…` row.
    pub fn add_tool(&self) -> Option<&str> {
        match self.rows.get(self.selected)? {
            Row::Add { tool } => Some(tool),
            _ => None,
        }
    }

    /// Up / down to the next selectable row (headers are skipped); stops at the ends.
    pub fn step(&mut self, down: bool) {
        if let Some(s) = &mut self.second {
            s.selected = if down {
                (s.selected + 1).min(s.modes.len().saturating_sub(1))
            } else {
                s.selected.saturating_sub(1)
            };
            return;
        }
        if let Some(f) = &mut self.folders {
            f.selected = if down {
                (f.selected + 1).min(f.rows() - 1)
            } else {
                f.selected.saturating_sub(1)
            };
            return;
        }
        let mut i = self.selected;
        loop {
            let next = if down {
                i.checked_add(1).filter(|&n| n < self.rows.len())
            } else {
                i.checked_sub(1)
            };
            let Some(n) = next else {
                return;
            };
            i = n;
            if !matches!(self.rows[i], Row::Header { .. }) {
                self.selected = i;
                return;
            }
        }
    }
}

/// How often an open picker looks at the account store again. Accounts are global: another
/// window can add or remove one at any time, and the store is the only thing they share.
pub const STORE_CHECK: Duration = Duration::from_secs(1);

/// The file and folder of the account store as they are on disk (inode, size, change times):
/// any account added, removed or re-recorded changes one of them (the record is replaced by a
/// rename, a folder made or removed changes `accounts/`). Nothing inside the folders is looked at
/// (SEC-16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreStamp(Vec<Option<[i64; 7]>>);

/// The [`StoreStamp`] of the store under `state` now; empty without a state folder.
pub fn store_stamp(state: Option<&Path>) -> StoreStamp {
    use std::os::unix::fs::MetadataExt;
    let Some(state) = state else {
        return StoreStamp::default();
    };
    let of = |p: PathBuf| {
        // place: local-state (account store)
        std::fs::symlink_metadata(p).ok().map(|m| {
            [
                m.dev() as i64,
                m.ino() as i64,
                m.size() as i64,
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            ]
        })
    };
    StoreStamp(vec![
        of(state.join(super::accounts::INDEX_FILE)),
        of(super::accounts::accounts_dir(state)),
    ])
}

/// The open picker, at most every [`STORE_CHECK`], takes in accounts other windows added or
/// removed since its rows were read (run each pass of the loop). The rows are read again; the
/// selected row, an open name field, folder step or second step and the tab to go back to stay.
/// Rows read before the login shell's `PATH` was known are read again once it is (A5).
/// True when the rows changed.
pub fn sync(app: &mut App, now: Instant) -> bool {
    // Every SSH place's lookup that answered is taken in, picker open or not (a waiting
    // `/ai <tool>` starts then).
    let answered = super::remote::poll(app);
    // A picker of an SSH place has no local account store to watch: its rows change when its
    // server's tool lookup answers (R25).
    let place = app.ai.picker.as_ref().map(|p| p.place);
    if place.is_some_and(|p| !p.is_local()) {
        if answered {
            rebuild(app, now);
        }
        return answered;
    }
    let Some(p) = app.ai.picker.as_mut() else {
        return answered;
    };
    if p.checked
        .is_some_and(|t| now.saturating_duration_since(t) < STORE_CHECK)
    {
        return answered;
    }
    p.checked = Some(now);
    let path_known = p.path_pending && app.ai.login_path.try_get().is_some();
    if !path_known && store_stamp(app.ai.state_dir.as_deref()) == p.stamp {
        return answered;
    }
    rebuild(app, now) || answered
}

/// Reads the open picker's rows again, keeping its selection, open steps and the tab to go back
/// to; true when the rows changed.
fn rebuild(app: &mut App, now: Instant) -> bool {
    let Some(old) = app.ai.picker.take() else {
        return false;
    };
    let mut new = Picker::build_in(app, old.place, old.folder.clone(), None, old.back, old.team);
    let same = |r: &Row| match (r, old.rows.get(old.selected)) {
        (
            Row::Choice { tool, account, .. },
            Some(Row::Choice {
                tool: t,
                account: a,
                ..
            }),
        ) => tool == t && account == a,
        (Row::Add { tool }, Some(Row::Add { tool: t })) => tool == t,
        _ => false,
    };
    // The selected account may be gone: then the first start of the same tool.
    let tool = old.rows.get(old.selected).and_then(|r| match r {
        Row::Choice { tool, .. } | Row::Add { tool } => Some(tool.as_str()),
        Row::Header { .. } => None,
    });
    let same_tool = |r: &Row| match r {
        Row::Choice { tool: t, .. } => Some(t.as_str()) == tool,
        _ => false,
    };
    if let Some(i) = new
        .rows
        .iter()
        .position(same)
        .or_else(|| new.rows.iter().position(same_tool))
    {
        new.selected = i;
    }
    new.second = old.second;
    new.folders = old.folders;
    new.adding = old.adding;
    new.checked = Some(now);
    let changed = new.rows != old.rows;
    app.ai.picker = Some(new);
    changed
}
