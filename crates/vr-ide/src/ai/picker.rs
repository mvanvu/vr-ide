//! The session picker (ui-spec S2, D14): the installed tools of `ai_tools`, then the folder when
//! the workspace has several or none (AC-5), then — for a tool that can pick up an earlier
//! conversation — New / Continue last / Choose earlier. It only looks for the programs on
//! `PATH`; it never reads the tools' history.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::spawn::{self, StartMode};
use crate::app::App;
use crate::places::PlaceId;

/// One row of the first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A start of `tool`, drawn as one row with the tool's name. `open`: its sessions now.
    Choice { tool: String, open: usize },
}

/// The folder step (AC-5, D3) after the tool: the workspace folders, then `+ Add folder…`.
/// Shown with two or more workspace folders, or with none (then only `+ Add folder…`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderStep {
    pub tool: String,
    /// Each workspace folder: its name and path.
    pub roots: Vec<(String, PathBuf)>,
    /// A root, or `roots.len()` for `+ Add folder…`.
    pub selected: usize,
    /// Opened by `/ai <tool>`: the folder starts a New session, with no second step.
    pub new_only: bool,
}

impl FolderStep {
    /// The step for `tool` over the workspace's folders now; the folder `prefer` (where the
    /// session would start) is preselected when it is one of them.
    pub fn build(app: &App, tool: &str, prefer: &Path) -> Self {
        FolderStep::build_in(app, PlaceId::LOCAL, tool, prefer)
    }

    /// [`FolderStep::build`] over the folders of `place` only (S8a: a session starts in a
    /// folder of its own place, never another place's).
    pub fn build_in(app: &App, place: PlaceId, tool: &str, prefer: &Path) -> Self {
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

/// The second step for the chosen tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Second {
    pub tool: String,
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
    /// The tab to go back to on Esc; `None`: the picker is the empty state (Esc hides).
    pub back: Option<usize>,
    /// When [`sync`] last looked at the login shell's `PATH`; `None`: not yet.
    pub checked: Option<Instant>,
    /// The rows were read while the login shell's `PATH` was not known yet (A5).
    pub path_pending: bool,
}

impl Picker {
    /// The rows for the tools installed now; `prefer` (the active session's tool) is
    /// preselected when listed, else the first start.
    pub fn build(app: &App, folder: PathBuf, prefer: Option<&str>, back: Option<usize>) -> Picker {
        Picker::build_for(app, folder, prefer, back)
    }

    /// [`Picker::build`] on the window's own place (LOCAL).
    pub fn build_for(
        app: &App,
        folder: PathBuf,
        prefer: Option<&str>,
        back: Option<usize>,
    ) -> Picker {
        Picker::build_in(app, PlaceId::LOCAL, folder, prefer, back)
    }

    /// [`Picker::build_for`] for sessions of `place`: an SSH place lists its server's tools.
    pub fn build_in(
        app: &App,
        place: PlaceId,
        folder: PathBuf,
        prefer: Option<&str>,
        back: Option<usize>,
    ) -> Picker {
        if !place.is_local() {
            return Picker::build_remote(app, place, folder, prefer, back);
        }
        // Never waits for the login shell: while it is read the rows come from vr-ide's own
        // PATH and [`sync`] reads them again once it is known.
        let (path, path_pending) = super::agent_path_now(app);
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for tool in &app.settings.ai_tools {
            if spawn::resolve(&tool.command, path.as_deref()).is_none() {
                missing.push(tool.name.clone());
                continue;
            }
            // Sessions of this place only: a server session is not this machine's tool.
            let open = app
                .ai
                .sessions
                .iter()
                .filter(|s| s.tool == tool.name)
                .filter(|s| super::session_place(app, s) == place)
                .count();
            rows.push(Row::Choice {
                tool: tool.name.clone(),
                open,
            });
        }
        let selected = prefer
            .and_then(|t| {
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
            back,
            checked: None,
            path_pending,
        }
    }

    /// The rows of SSH place `place` (R25, AC-R10): one row per tool its server has, from the
    /// last answer of that server's lookup ([`super::remote::Lookup`]), on the server's own login
    /// (D36 Q4). Nothing of this machine is looked up.
    fn build_remote(
        app: &App,
        place: PlaceId,
        folder: PathBuf,
        prefer: Option<&str>,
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
                open,
            });
        }
        let selected = prefer
            .and_then(|t| {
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
            back,
            checked: None,
            path_pending: lookup.pending(),
        }
    }

    /// The tool of the selected start of the first step.
    pub fn choice(&self) -> Option<&str> {
        match self.rows.get(self.selected)? {
            Row::Choice { tool, .. } => Some(tool),
        }
    }

    /// Up / down to the next row; stops at the ends.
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
        self.selected = if down {
            (self.selected + 1).min(self.rows.len().saturating_sub(1))
        } else {
            self.selected.saturating_sub(1)
        };
    }
}

/// How often an open picker looks at the login shell's `PATH` again.
pub const STORE_CHECK: Duration = Duration::from_secs(1);

/// The open picker, at most every [`STORE_CHECK`], reads its rows again once the login shell's
/// `PATH` is known (run each pass of the loop); the selected row, an open folder step or second
/// step and the tab to go back to stay. A picker of an SSH place changes when its server's tool
/// lookup answers (R25). True when the rows changed.
pub fn sync(app: &mut App, now: Instant) -> bool {
    // Every SSH place's lookup that answered is taken in, picker open or not (a waiting
    // `/ai <tool>` starts then).
    let answered = super::remote::poll(app);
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
    if !path_known {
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
    let mut new = Picker::build_in(app, old.place, old.folder.clone(), None, old.back);
    let tool = old.rows.get(old.selected).map(|Row::Choice { tool, .. }| tool.as_str());
    if let Some(i) = new
        .rows
        .iter()
        .position(|Row::Choice { tool: t, .. }| Some(t.as_str()) == tool)
    {
        new.selected = i;
    }
    new.second = old.second;
    new.folders = old.folders;
    new.checked = Some(now);
    let changed = new.rows != old.rows;
    app.ai.picker = Some(new);
    changed
}
