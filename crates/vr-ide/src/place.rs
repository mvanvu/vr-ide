//! Where this window's workspace lives (SEC-R8, D11: one window is one place).
//!
//! A window starts local. [`App::become_remote`] turns it into an SSH workspace once, for the
//! rest of the process: from then on [`App::fs`] answers with the server's file system, the
//! command guard ([`crate::place_table`]) refuses what only works on the local disk, and the
//! process fence of `vr_core::fence` refuses local I/O on any path outside vr-ide's own state.
//!
//! Arming policy: the fence is process-global and a crate's unit tests run as threads of one
//! process, so [`FENCE_ENABLED`] is false in vr-ide's unit tests; production and the
//! integration-test binaries (`tests/remote_guard.rs`, one process each) arm it.

use std::path::PathBuf;
use std::sync::Arc;

use vr_fs::{LocalFs, PlaceKind, WorkspaceFs};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;

use crate::app::App;
use crate::place_table::Where;

/// Whether [`App::become_remote`] arms the process fence (see the module docs).
pub const FENCE_ENABLED: bool = cfg!(not(test));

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

/// The server side of a remote window: the connection and the file system on top of it.
pub struct RemotePlace {
    remote: Remote,
    fs: Arc<dyn WorkspaceFs>,
    /// The ssh target the user connected to, as the one target validator accepted it (R28);
    /// `None` for a place made without the connect flow (tests).
    target: Option<String>,
    /// The same file system as `fs`, typed: opening another server folder as a root (add
    /// folder, `/ws open`) and the server folder picker need its helper calls (R28e).
    server: Option<RemoteFs>,
}

impl RemotePlace {
    /// `fs` is the server's file system over `remote` (vr-remote's `RemoteFs`, filled in by the
    /// connect flow); it must report [`PlaceKind::Remote`].
    pub fn new(remote: Remote, fs: Arc<dyn WorkspaceFs>) -> RemotePlace {
        RemotePlace {
            remote,
            fs,
            target: None,
            server: None,
        }
    }

    /// The place with the validated ssh target the connect used.
    pub fn with_target(mut self, target: impl Into<String>) -> RemotePlace {
        self.target = Some(target.into());
        self
    }

    /// The place with the typed server file system (the one `fs` wraps).
    pub fn with_server(mut self, fs: RemoteFs) -> RemotePlace {
        self.server = Some(fs);
        self
    }

    /// The validated ssh target, when the window came from the connect flow.
    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    pub fn remote(&self) -> &Remote {
        &self.remote
    }

    /// The host as the server reported it, for the status bar and notices.
    pub fn host(&self) -> &str {
        &self.remote.info().host
    }
}

/// The place of a window.
pub enum Place {
    Local(Arc<LocalFs>),
    Remote(Box<RemotePlace>),
}

impl Default for Place {
    fn default() -> Place {
        Place::Local(Arc::new(LocalFs::new()))
    }
}

impl Place {
    pub fn fs(&self) -> Arc<dyn WorkspaceFs> {
        match self {
            Place::Local(fs) => fs.clone(),
            Place::Remote(r) => r.fs.clone(),
        }
    }

    pub fn remote(&self) -> Option<&Remote> {
        match self {
            Place::Local(_) => None,
            Place::Remote(r) => Some(&r.remote),
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Place::Remote(_))
    }
}

/// The place as `App` holds it: anyone reads it, only [`App::become_remote`] changes it (arming
/// the fence first), and only [`App::become_local`] sets it back, after `remote.disconnect`
/// emptied the window.
#[derive(Default)]
pub struct PlaceSlot(Place);

impl PlaceSlot {
    pub fn get(&self) -> &Place {
        &self.0
    }
}

/// What stays usable on the local disk while the fence is armed: vr-ide's own config and
/// state folders (settings, keymap, themes, recovery, recent lists, the ssh login tab's cwd).
/// vr-ide keeps no cache folder (vr-config has no cache path), so none is allowed: an allowed
/// folder nothing uses would only widen what a server path may reach.
pub fn fence_allowed() -> Vec<PathBuf> {
    vec![vr_config::config_dir(), vr_config::state_dir()]
}

/// Why [`App::become_remote`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BecomeRemoteError {
    /// The window is already an SSH workspace (one window, one place).
    AlreadyRemote,
    /// The file system given does not report a remote place.
    NotRemoteFs,
}

impl App {
    /// The workspace file system of this window: the local disk, or the server's.
    pub fn fs(&self) -> Arc<dyn WorkspaceFs> {
        self.place.0.fs()
    }

    /// The connection of a remote window.
    pub fn remote(&self) -> Option<&Remote> {
        self.place.0.remote()
    }

    pub fn is_remote(&self) -> bool {
        self.place.0.is_remote()
    }

    /// The validated ssh target of a remote window that came from the connect flow (the delete
    /// dialog, and later the title and status row, name the server by it, never by the
    /// server's own word).
    pub fn remote_target(&self) -> Option<&str> {
        match &self.place.0 {
            Place::Remote(r) => r.target(),
            Place::Local(_) => None,
        }
    }

    /// The server file system of a remote window that came from the connect flow: its helper
    /// opens and lists server folders (never a local path).
    pub fn server_fs(&self) -> Option<RemoteFs> {
        match &self.place.0 {
            Place::Remote(r) => r.server.clone(),
            Place::Local(_) => None,
        }
    }

    /// Turns this window into an SSH workspace. Arms the process fence when [`FENCE_ENABLED`];
    /// only `remote.disconnect` turns it back ([`App::become_local`]).
    pub fn become_remote(&mut self, place: RemotePlace) -> Result<(), BecomeRemoteError> {
        if self.is_remote() {
            return Err(BecomeRemoteError::AlreadyRemote);
        }
        if place.fs.kind() != PlaceKind::Remote {
            return Err(BecomeRemoteError::NotRemoteFs);
        }
        // The window's SSH place in `places` (S2), which becomes the active one.
        let Some(id) = self.map_window_place(
            place.target(),
            &place.remote,
            place.fs.clone(),
            place.server.clone(),
        ) else {
            return Err(BecomeRemoteError::NotRemoteFs);
        };
        // The fence first: from the moment the window is remote, no lower-crate entry point may
        // reach a local path the server named.
        if FENCE_ENABLED {
            vr_core::fence::arm(fence_allowed());
        }
        self.place.0 = Place::Remote(Box::new(place));
        // In the single-place window every open tab is the place's (as the old code reads it).
        for v in &mut self.views {
            v.place = id;
        }
        // A Replace in Project opened while local would write local files on its next Enter: the
        // row closes and its preview goes (a replace already writing keeps its job; the fence
        // stops its local writes from here on).
        self.search.replace_mode = false;
        self.search.field = crate::commands::search::Field::Query;
        if !crate::commands::search::replacing(self) {
            self.search.preview = None;
        }
        // What the window learnt about the local disk is not the server's.
        self.monitor.branch = None;
        self.dirty = true;
        Ok(())
    }

    /// `remote.disconnect` (R29): the window becomes a fresh, empty local window. Refused with
    /// one notice (the window stays fenced) while anything of the SSH workspace is still open:
    /// a folder, a tab, a terminal, an AI session or a pending server job. Otherwise every modal
    /// closes (dialog, palette, folder pickers, explorer menu) and every place-bound part is
    /// dropped and made new: git and its server binding, the server watch set, the explorer's
    /// file system and listings, the place jobs and the remote side (its recent list read
    /// again); only then is the fence taken down. Returns whether the window is local now.
    pub(crate) fn become_local(&mut self) -> bool {
        if !self.is_remote() {
            return true;
        }
        let left = self.place_leftovers();
        if !left.is_empty() {
            let text = self.tf("rleave.not_empty", &[("what", &left.join(", "))]);
            self.error(text);
            return false;
        }
        self.dialog = None;
        crate::commands::palette::close(self);
        self.folder_picker = None;
        self.explorer.menu = None;
        self.modal_since = None;
        self.place.0 = Place::default();
        self.unmap_window_place();
        if FENCE_ENABLED {
            vr_core::fence::disarm();
        }
        crate::git::reset_place(self);
        self.place_watcher = None;
        self.explorer.watched.clear();
        crate::commands::explorer::attach(self);
        self.place_jobs = Default::default();
        crate::remote::reset(self);
        self.monitor.branch = None;
        self.dirty = true;
        true
    }

    /// What of the SSH workspace is still open, named for the refusal of [`App::become_local`].
    fn place_leftovers(&self) -> Vec<String> {
        let mut out: Vec<&str> = Vec::new();
        if !self.workspace.is_empty() {
            out.push(self.t("rleave.left_folders"));
        }
        if !self.docs.is_empty() {
            out.push(self.t("rleave.left_tabs"));
        }
        if !self.terminal.tabs.is_empty() {
            out.push(self.t("rleave.left_terminals"));
        }
        if !self.ai.sessions.is_empty() {
            out.push(self.t("rleave.left_agents"));
        }
        if crate::place_jobs::pending(self) > 0 || self.ws_job.is_some() {
            out.push(self.t("rleave.left_jobs"));
        }
        out.into_iter().map(str::to_string).collect()
    }

    /// The command guard: `true` when `rule` lets the command run in this window, else the
    /// refusal notice is shown.
    ///
    /// Still decided by [`App::is_remote`] (review_S0 B5): the explorer sections and terminal
    /// places that [`App::active_place`] reads land in S3–S5, so in the old remote window with
    /// no document open it would fall back to LOCAL and let local-only commands through. S10a
    /// switches this to `allowed_at(rule, self.active_place())`.
    pub(crate) fn place_allows(&mut self, rule: Where) -> bool {
        match rule {
            Where::LocalOnly(feature) if self.is_remote() => {
                self.warn(not_available(self.lang(), feature));
                false
            }
            _ => true,
        }
    }
}
