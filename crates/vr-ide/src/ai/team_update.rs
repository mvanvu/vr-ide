//! "AI: Update Team Plugin" (`ai.team_update`, `/team update`; AW-4, D187): vr-ide's sessions
//! load ai-dev-team from vr-ide's own snapshot (`--plugin-dir`), where the plugin's
//! `/ai-dev-team:update` answers n-a, so vr-ide offers the update itself. It downloads
//! `team.plugin_repo` now ([`PluginSource::update_now`]: `FETCH_EVERY` does not apply; the src
//! lock, timeouts, fast-forward rule and snapshot checks do) on a thread of its own, and shows
//! one line when it ends: `ai-dev-team: <old7> → <new7>`, `ai-dev-team: <commit7> is the
//! newest` or `ai-dev-team: update failed (…)`. The next session starts on the new snapshot; a
//! team run keeps its pinned commit.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use super::plugin_src::{PluginSource, Update};
use super::team_start;
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};
use crate::ui::safe_text::sanitize;

/// The command's name.
pub const COMMAND: &str = "ai.team_update";

/// The update under way (one at a time per window).
#[derive(Default)]
pub(crate) struct Updating {
    rx: Option<Receiver<Update>>,
}

fn short(c: &vr_git_write::Oid) -> &str {
    &c.as_str()[..c.as_str().len().min(7)]
}

/// The one line for `u`.
pub(crate) fn text(app: &App, u: &Update) -> String {
    match u {
        Update::Moved { old, new } => {
            let none = app.t("away_team.update_none");
            let old = old.as_ref().map_or(none, short);
            app.tf(
                "away_team.update_moved",
                &[("old", &old), ("new", &short(new))],
            )
        }
        Update::Newest(c) => app.tf("away_team.update_newest", &[("commit", &short(c))]),
        Update::Rewritten => {
            let why = app.t("away_team.update_rewritten");
            app.tf("away_team.update_failed", &[("reason", &why)])
        }
        Update::Failed(why) => app.tf("away_team.update_failed", &[("reason", &sanitize(why))]),
    }
}

/// The palette command (the place table keeps it to local windows).
pub(crate) fn command(app: &mut App, _: CmdArgs) -> CmdResult {
    run(app);
    Ok(())
}

/// `/team update` and the command: starts the update off the UI thread; [`poll`] shows its
/// line.
pub(crate) fn run(app: &mut App) {
    if app.ai.team_update.rx.is_some() {
        app.info(app.t("away_team.update_running"));
        return;
    }
    let Some(src) = team_start::plugin_source(app) else {
        let why = app.t("away_team.update_no_source");
        app.warn(app.tf("away_team.update_failed", &[("reason", &why)]));
        return;
    };
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("plugin-update".into())
        .spawn(move || {
            let _ = tx.send(worker(&src));
        });
    match spawned {
        Ok(_) => app.ai.team_update.rx = Some(rx),
        Err(e) => {
            let why = e.to_string();
            app.warn(app.tf("away_team.update_failed", &[("reason", &why)]));
        }
    }
}

fn worker(src: &PluginSource) -> Update {
    src.update_now()
}

/// On each pass of the loop: the line of an update that ended. True when one was shown.
pub(crate) fn poll(app: &mut App) -> bool {
    let Some(rx) = &app.ai.team_update.rx else {
        return false;
    };
    let got = match rx.try_recv() {
        Ok(u) => u,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Update::Failed("the update thread ended".into()),
    };
    app.ai.team_update.rx = None;
    let line = text(app, &got);
    match got {
        Update::Moved { .. } | Update::Newest(_) => app.info(line),
        Update::Rewritten | Update::Failed(_) => app.warn(line),
    }
    true
}
