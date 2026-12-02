//! The ai-dev-team plugin's commands in vr-ide (AW-4, AW-5; D202, D203).
//!
//! - "AI: Hang Up (ai-dev-team)" (`ai.team_hangs_up`, `/team hangs-up`) and "AI: I'm Back
//!   (ai-dev-team)" (`ai.team_iam_back`, `/team iam-back`) are shortcuts only: each types the
//!   plugin's command (`/ai-dev-team:hangs-up`, `/ai-dev-team:iam-back`) and Enter into the
//!   active AI tab, the way the account switch types its line ([`super::auto_clear::type_line`]).
//!   Hang-up mode is the plugin's own; vr-ide keeps no away state. The tab must be a running
//!   claude session on this machine, and claude's input box must be on screen, empty, with no
//!   dialog: vr-ide never types over a draft or answers a dialog with it. Otherwise one notice
//!   says why and nothing is typed. The same lines typed by the user go to claude like any other.
//! - A line `/ai-dev-team:update` (or `/update`) in a team tab is not sent: the plugin's own
//!   update script answers n-a for a `--plugin-dir` copy, so when claude's input box shows that
//!   line and no dialog, vr-ide clears it (ctrl+e, ctrl+u) and runs its own update
//!   ([`super::team_update`]).

use super::{AiSession, spawn};
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};

/// The plugin's hang-up command.
pub const HANGS_UP: &str = "/ai-dev-team:hangs-up";
/// The plugin's return command.
pub const IAM_BACK: &str = "/ai-dev-team:iam-back";
/// The plugin's update command (vr-ide runs its own instead).
pub const UPDATE: &str = "/ai-dev-team:update";
/// The palette command that types [`HANGS_UP`].
pub const HANGS_UP_COMMAND: &str = "ai.team_hangs_up";
/// The palette command that types [`IAM_BACK`].
pub const IAM_BACK_COMMAND: &str = "ai.team_iam_back";

/// What a shortcut types into the active claude tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    HangsUp,
    IamBack,
}

impl Cmd {
    /// The plugin command line.
    pub fn text(self) -> &'static str {
        match self {
            Cmd::HangsUp => HANGS_UP,
            Cmd::IamBack => IAM_BACK,
        }
    }

    /// The palette title in the UI language, for the notices.
    fn title(self, app: &App) -> &'static str {
        match self {
            Cmd::HangsUp => app.t("cmd.ai.team_hangs_up"),
            Cmd::IamBack => app.t("cmd.ai.team_iam_back"),
        }
    }
}

/// Why a shortcut typed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No active AI tab, or it is no running claude session on this machine.
    NotClaude,
    /// claude's input box holds text the user typed.
    Draft,
    /// claude's input box is not on screen (a dialog, a scrolled-back view, a start not done).
    NoInput,
}

/// The whole line (trimmed) is the plugin's update command, full or short.
pub fn is_update(line: &str) -> bool {
    matches!(line.trim(), UPDATE | "/update")
}

/// A start of this kind loads vr-ide's ai-dev-team snapshot as a team run, where a typed
/// `/ai-dev-team:update` is vr-ide's update.
pub(crate) fn hears(kind: spawn::Kind<'_>) -> bool {
    matches!(kind, spawn::Kind::Team { .. })
}

/// The session runs on a server (an SSH workspace, or this whole window is remote).
fn remote(app: &App, s: &AiSession) -> bool {
    app.is_remote() || s.tab.is_remote() || !super::session_place(app, s).is_local()
}

/// The session's current run is a team run on vr-ide's snapshot.
fn team_run(s: &AiSession) -> bool {
    s.usage_files.as_ref().is_some_and(|f| f.team_run)
}

/// A running claude session on this machine.
fn local_claude(app: &App, s: &AiSession) -> bool {
    s.tool == spawn::TEAM_TOOL && s.running() && !remote(app, s)
}

/// A local claude team session on vr-ide's snapshot (where the typed update is vr-ide's).
pub(crate) fn team_session(app: &App, s: &AiSession) -> bool {
    s.tool == spawn::TEAM_TOOL && !remote(app, s) && team_run(s)
}

/// The text on the prompt row of claude's input box on session `s`'s screen and whether the whole
/// box is empty, when the box shows and no dialog does.
fn input_line(s: &AiSession) -> Option<(String, bool)> {
    let (rows, _) = super::claude_screen::screen(s)?;
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    if super::claude_screen::dialog(&rows).is_some() {
        return None;
    }
    let text = super::claude_screen::input_text(&rows)?.to_owned();
    Some((text, super::claude_screen::input_empty(&rows)?))
}

/// Whether a shortcut may type into the active AI tab now: `Ok(index)` of the session, or why
/// not.
pub fn check(app: &App) -> Result<usize, Refused> {
    let s = app.ai.active_session().ok_or(Refused::NotClaude)?;
    let i = app.ai.active;
    if !local_claude(app, s) {
        return Err(Refused::NotClaude);
    }
    match input_line(s) {
        None => Err(Refused::NoInput),
        Some((_, false)) => Err(Refused::Draft),
        Some((_, true)) => Ok(i),
    }
}

/// Types `cmd` and Enter into the active claude tab, or shows one notice saying why it did not.
/// True when the line was written.
pub fn send(app: &mut App, cmd: Cmd) -> bool {
    let i = match check(app) {
        Ok(i) => i,
        Err(why) => {
            let title = cmd.title(app);
            let text = match why {
                Refused::NotClaude => app.tf("team_cmds.not_claude", &[("command", &title)]),
                Refused::Draft => app.tf("team_cmds.draft", &[("command", &title)]),
                Refused::NoInput => app.tf("team_cmds.no_input", &[("command", &title)]),
            };
            app.warn(text);
            return false;
        }
    };
    if super::auto_clear::type_line(&mut app.ai.sessions[i], cmd.text()) {
        return true;
    }
    let title = cmd.title(app);
    let text = app.tf("team_cmds.not_written", &[("command", &title)]);
    app.warn(text);
    false
}

/// "AI: Hang Up (ai-dev-team)" (palette only; the place table keeps it to local windows).
pub(crate) fn hangs_up_command(app: &mut App, _: CmdArgs) -> CmdResult {
    send(app, Cmd::HangsUp);
    Ok(())
}

/// "AI: I'm Back (ai-dev-team)" (palette only; the place table keeps it to local windows).
pub(crate) fn iam_back_command(app: &mut App, _: CmdArgs) -> CmdResult {
    send(app, Cmd::IamBack);
    Ok(())
}

/// Enter (`bytes`) in the active team tab while claude's input box shows `/ai-dev-team:update`
/// (or `/update`) and no dialog: the line is cleared in claude (ctrl+e to its end, ctrl+u)
/// instead of being sent, and vr-ide's own update runs. True when it took the key.
pub(crate) fn take_update(app: &mut App, bytes: &[u8]) -> bool {
    if bytes != b"\r" {
        return false;
    }
    let Some(s) = app.ai.active_session() else {
        return false;
    };
    if !team_session(app, s) || !input_line(s).is_some_and(|(l, _)| is_update(&l)) {
        return false;
    }
    let _ = s.tab.write(b"\x05\x15");
    app.run_command(super::team_update::COMMAND, CmdArgs::None);
    true
}
