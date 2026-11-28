//! The session picker (ui-spec S2, D14): the installed tools of `ai_tools`, grouped by tool,
//! then the folder when the workspace has several or none (AC-5), then — for a tool that can
//! pick up an earlier conversation — New / Continue last / Choose earlier. It only
//! looks for the programs on `PATH`; it never reads the tools' history.

use std::path::{Path, PathBuf};

use super::spawn::{self, StartMode};
use crate::app::App;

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
        let roots: Vec<(String, PathBuf)> = app
            .workspace
            .roots()
            .iter()
            .map(|r| (r.name.clone(), r.path.clone()))
            .collect();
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
    app.workspace.len() != 1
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
    /// Where the session starts: the active file's workspace folder (canonical when it exists).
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
        let path = std::env::var_os("PATH");
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for tool in &app.settings.ai_tools {
            if spawn::resolve(&tool.command, path.as_deref()).is_none() {
                missing.push(tool.name.clone());
                continue;
            }
            let open = |account: Option<&str>| {
                app.ai
                    .sessions
                    .iter()
                    .filter(|s| s.tool == tool.name && s.account.as_deref() == account)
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
