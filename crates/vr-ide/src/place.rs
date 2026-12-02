//! The command guard by place (SEC-S3).
//!
//! A connect adds an SSH place to the window, which stays local ([`App::add_ssh`]); the
//! command guard ([`App::place_allows`]) refuses a local-only feature while the active place
//! is an SSH place. vr-ide does not arm the process fence of `vr_core::fence`: typed
//! per-place paths (`At`, `LocalPath`, `PlaceFs`) keep server paths off local I/O (S12
//! deletes the fence).

use std::path::PathBuf;

use crate::app::App;
use crate::place_table::Where;

/// The notice of a refused command: "<feature> is not available in an SSH workspace yet".
pub fn not_available(lang: crate::i18n::Lang, feature: &str) -> String {
    use crate::i18n::{t, tf};
    // The table names each feature in English; the entry of the same text is its translation.
    let name = match feature {
        "Replace in files" => t(lang, "place.f_replace_files"),
        "AI change review" => t(lang, "place.f_ai_changes"),
        "Saving a workspace file" => t(lang, "place.f_workspace_file"),
        "Opening a recent workspace" => t(lang, "place.f_recent_workspace"),
        "A plain SSH tab" => t(lang, "place.f_plain_ssh"),
        "Replace in folder" => t(lang, "place.f_replace_folder"),
        "Opening a recent file" => t(lang, "place.f_recent_file"),
        "Opening a local folder" => t(lang, "place.f_local_folder"),
        "Editing settings.toml" => t(lang, "place.f_settings"),
        "Editing keymap.toml" => t(lang, "place.f_keymap"),
        "The key table" => t(lang, "place.f_keys"),
        "AI accounts, usage and switching" => t(lang, "place.f_ai_accounts"),
        "The AI team" => t(lang, "place.f_ai_team"),
        "This command" => t(lang, "place.f_command"),
        "The team board" => t(lang, "place.f_team_board"),
        "The team agent view" => t(lang, "place.f_team_agent"),
        "The team monitor" => t(lang, "place.f_team_monitor"),
        "Clearing an AI session's context" => t(lang, "place.f_ai_clear"),
        other => other,
    };
    tf(lang, "place.not_available", &[("feature", &name)])
}

/// Whether `rule` lets a command run while `active` is the active place: a local-only feature
/// runs only while LOCAL is active (SEC-S3); everything else runs on any place.
pub fn allowed_at(rule: Where, active: vr_core::place::PlaceId) -> bool {
    match rule {
        Where::LocalOnly(_) => active.is_local(),
        Where::Any | Where::Placed => true,
    }
}

/// What stays usable on the local disk while the fence is armed: vr-ide's own config and
/// state folders (settings, keymap, themes, recovery, recent lists, the ssh login tab's cwd).
/// vr-ide itself never arms the fence; the guard harness (`tests/remote_guard.rs`) arms it
/// with this list as an extra detector until S12 deletes the fence.
pub fn fence_allowed() -> Vec<PathBuf> {
    vec![vr_config::config_dir(), vr_config::state_dir()]
}

impl App {
    /// The command guard: `true` when `rule` lets the command run while the active place
    /// ([`App::active_place`], decided by code) is what it is, else the refusal notice is
    /// shown: a local-only feature runs only while LOCAL is active (SEC-S3).
    pub(crate) fn place_allows(&mut self, rule: Where) -> bool {
        if allowed_at(rule, self.active_place()) {
            return true;
        }
        if let Where::LocalOnly(feature) = rule {
            self.warn(not_available(self.lang(), feature));
        }
        false
    }
}
