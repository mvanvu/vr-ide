//! The places of a window (plan ssh-ws §1): this machine ([`PlaceId::LOCAL`]) and each SSH
//! workspace, under an id that is never reused while vr-ide runs.
//!
//! Which place a command acts on is decided here by code ([`App::active_place`]), never left
//! to the user or the model (USER-13): the focused terminal tab's place, the AI session's, the
//! explorer row's, else the active document's [`crate::app::View::place`], else the place last
//! active ([`Places::last`]).
//!
//! Transition (until S10a): the window still runs the old single-place mode of
//! [`crate::place`] — one remote window at a time, its roots in `App.workspace`, the command
//! guard deciding by `App::is_remote`. [`App::become_remote`] maps that remote window onto one
//! SSH place here ([`Places::window`]) and [`App::become_local`] removes it, so the code that
//! already routes by place sees the same place the old mode acts on.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use vr_core::FsEvent;
use vr_fs::{LocalFs, PlaceFs, PlaceWatch};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;

pub use vr_core::place::PlaceId;

use crate::app::{App, Focus};
use crate::commands::terminal::TermTab;
use crate::workspace::Workspace;

/// The shown name of a place made without a validated ssh target (only places built outside
/// the connect flow): fixed text, never the server's word for itself (SEC-S8).
pub const NO_TARGET: &str = "(ssh)";

/// Whether an SSH workspace has a connection.
pub enum SshState {
    /// Connected (or reconnecting under its supervisor).
    Live(Box<Live>),
    /// No connection: restored from a session, or the reconnects gave up (`gave_up`). Its
    /// documents and held saves stay; Enter or a click reconnects.
    Disconnected { gave_up: bool },
}

/// The connection of a live SSH workspace.
pub struct Live {
    pub remote: Remote,
    /// The server's file system under this place's id: takes only this place's paths.
    pub fs: PlaceFs,
    /// The typed server file system for helper calls (open a server folder as a root, the
    /// server folder picker); `None` for a place made without the connect flow (tests).
    pub server: Option<RemoteFs>,
    /// The ssh link and the reconnect supervisor. `None` while the window runs the old
    /// single-place mode, where `RemoteUi.link` / `RemoteUi.life` hold them (S10a moves them).
    pub link: Option<crate::remote::connect::Link>,
    pub life: Option<crate::remote::lifecycle::Life>,
}

/// One SSH workspace of the window (plan ssh-ws §1). Only server paths are kept here.
pub struct SshWorkspace {
    /// Fixed at [`SshWorkspace::new`]: read through [`SshWorkspace::id`], never changed, so
    /// a place in [`Places`] cannot take another id.
    id: PlaceId,
    /// The ssh target as the target validator accepted it: the only name shown for the place
    /// (never the server's own word for itself).
    pub target: String,
    /// The host as the server reported it, and the helper's install id: the recovery-name
    /// prefix of this place's buffers ([`crate::recovery::place_prefix`]).
    pub host: String,
    pub install_id: [u8; 16],
    pub state: SshState,
    /// The place's folders (`ws.place() == id`). Empty while the window runs the old
    /// single-place mode, where `App.workspace` holds the server folders (S10a moves them).
    pub ws: Workspace,
    /// The connect's ssh login, hidden and owned by the place (`ControlPersist=no` ties the
    /// master to it), and the serial of its `SSH: <host>` server tab. Filled by S10a.
    pub login_tab: Option<TermTab>,
    pub main_tab: Option<u64>,
    /// The place's git context (S6) and its server watches with their own receiver (S10a).
    pub git: crate::git::GitState,
    pub watch: Option<PlaceWatch>,
    pub watch_rx: Option<Receiver<FsEvent>>,
    /// Explorer folders shown expanded, and saved folders missing on the server (S11).
    pub expanded: BTreeSet<PathBuf>,
    pub missing: Vec<PathBuf>,
}

impl SshWorkspace {
    /// A place `id` on `target` in `state`, with no folders yet.
    pub fn new(
        id: PlaceId,
        target: impl Into<String>,
        host: impl Into<String>,
        install_id: [u8; 16],
        state: SshState,
    ) -> SshWorkspace {
        SshWorkspace {
            id,
            target: target.into(),
            host: host.into(),
            install_id,
            state,
            ws: Workspace::empty_in(id),
            login_tab: None,
            main_tab: None,
            git: Default::default(),
            watch: None,
            watch_rx: None,
            expanded: BTreeSet::new(),
            missing: Vec::new(),
        }
    }

    pub fn id(&self) -> PlaceId {
        self.id
    }

    pub fn live(&self) -> Option<&Live> {
        match &self.state {
            SshState::Live(l) => Some(l),
            SshState::Disconnected { .. } => None,
        }
    }

    /// Whether the place has a connection.
    pub fn is_live(&self) -> bool {
        self.live().is_some()
    }

    /// The prefix of this place's recovery files (plan ssh-ws §2 Recovery).
    pub fn recovery_prefix(&self) -> String {
        crate::recovery::place_prefix(&self.host, &self.install_id)
    }
}

/// Why [`Places::insert`] refused a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertError {
    /// The id is this machine's, was not handed out by [`Places::reserve_id`], or was already
    /// used by a place (an id is good for exactly one place, even after that place is gone).
    NotReserved,
    /// A place with this id is already in the window.
    Taken,
}

/// The places of one window.
pub struct Places {
    /// This machine's file system.
    pub local: PlaceFs,
    /// Private: places come in only through [`Places::insert`] (read with [`Places::all`],
    /// [`Places::ssh`], [`Places::ssh_mut`]).
    ssh: Vec<SshWorkspace>,
    /// The place last active (see [`App::active_place`]); starts LOCAL.
    pub last: PlaceId,
    /// The next SSH id: ids come from this counter only and are never reused.
    next: u32,
    /// Ids handed out by [`Places::reserve_id`] and not yet used: [`Places::insert`] takes an
    /// id out of here, so each id is used by at most one place for the life of the process.
    reserved: BTreeSet<PlaceId>,
    /// The SSH place the old single-place remote window maps onto (until S10a).
    window: Option<PlaceId>,
}

impl Default for Places {
    fn default() -> Places {
        Places {
            // place: local (this machine's file system, the LOCAL place's own)
            local: PlaceFs::Local(Arc::new(LocalFs::new())),
            ssh: Vec::new(),
            last: PlaceId::LOCAL,
            next: 1,
            reserved: BTreeSet::new(),
            window: None,
        }
    }
}

impl Places {
    /// A new SSH id, never handed out before in this process's window. Running out takes about
    /// four billion places in one process: it stops there rather than wrap around to an id
    /// already used (a release build would wrap silently).
    pub fn reserve_id(&mut self) -> PlaceId {
        let next = self.next.checked_add(1).expect("SSH place ids used up");
        let id = PlaceId(self.next);
        self.next = next;
        self.reserved.insert(id);
        id
    }

    /// Adds `ws` under its id, which must come from [`Places::reserve_id`] and never have been
    /// used by a place before (a removed place's id stays retired).
    pub fn insert(&mut self, ws: SshWorkspace) -> Result<PlaceId, InsertError> {
        let id = ws.id;
        if self.ssh(id).is_some() {
            return Err(InsertError::Taken);
        }
        if !self.reserved.remove(&id) {
            return Err(InsertError::NotReserved);
        }
        self.ssh.push(ws);
        Ok(id)
    }

    /// Removes the SSH place `id`; the place last active falls back to LOCAL when it was this
    /// one. Its id is never handed out again.
    pub fn remove(&mut self, id: PlaceId) -> Option<SshWorkspace> {
        let i = self.ssh.iter().position(|s| s.id == id)?;
        if self.last == id {
            self.last = PlaceId::LOCAL;
        }
        if self.window == Some(id) {
            self.window = None;
        }
        Some(self.ssh.remove(i))
    }

    /// Every SSH place of the window, in the order they were added.
    pub fn all(&self) -> &[SshWorkspace] {
        &self.ssh
    }

    pub fn ssh(&self, id: PlaceId) -> Option<&SshWorkspace> {
        self.ssh.iter().find(|s| s.id == id)
    }

    pub fn ssh_mut(&mut self, id: PlaceId) -> Option<&mut SshWorkspace> {
        self.ssh.iter_mut().find(|s| s.id == id)
    }

    /// Whether `id` is a place of this window (LOCAL always is).
    pub fn has(&self, id: PlaceId) -> bool {
        id.is_local() || self.ssh(id).is_some()
    }

    /// The file system of place `id`: LOCAL's, or a live SSH place's; `None` for a place that
    /// is disconnected or not in the window.
    pub fn fs(&self, id: PlaceId) -> Option<PlaceFs> {
        if id.is_local() {
            return Some(self.local.clone());
        }
        self.ssh(id).and_then(|s| s.live()).map(|l| l.fs.clone())
    }

    /// Every place id of the window, LOCAL first.
    pub fn ids(&self) -> Vec<PlaceId> {
        std::iter::once(PlaceId::LOCAL)
            .chain(self.ssh.iter().map(|s| s.id))
            .collect()
    }

    /// The SSH place the old single-place remote window maps onto.
    pub fn window(&self) -> Option<PlaceId> {
        self.window
    }

    /// A disconnected SSH place on `target` (tests: no connection, no I/O).
    #[cfg(test)]
    pub(crate) fn test_add(&mut self, target: &str) -> PlaceId {
        let id = self.reserve_id();
        let ws = SshWorkspace::new(
            id,
            target,
            target,
            [0; 16],
            SshState::Disconnected { gave_up: false },
        );
        self.insert(ws).expect("a reserved id")
    }

    /// Makes the test place `id` live over the testkit helper (no ssh, no network). The returned
    /// guards keep that helper running; drop them last.
    #[cfg(test)]
    pub(crate) fn test_set_live(
        &mut self,
        id: PlaceId,
    ) -> (tempfile::TempDir, vr_remote::testkit::ServerHandle) {
        let install = tempfile::tempdir().unwrap();
        let (remote, handle) = vr_remote::testkit::remote(install.path());
        let fs = RemoteFs::new(remote.clone());
        let live = Live {
            remote,
            fs: PlaceFs::remote(id, Arc::new(fs.clone())).expect("a server fs"),
            server: Some(fs),
            link: None,
            life: None,
        };
        self.ssh_mut(id).expect("a test place").state = SshState::Live(Box::new(live));
        (install, handle)
    }
}

/// What a finished connect hands to [`App::add_ssh`]: the connection, its typed server file
/// system, the ssh link with its supervisor, the hidden login tab and the opened server
/// folders (server paths only).
pub(crate) struct NewSsh {
    /// The ssh target as the one target validator accepted it.
    pub target: String,
    pub remote: Remote,
    pub server: RemoteFs,
    pub link: Option<crate::remote::connect::Link>,
    pub life: Option<crate::remote::lifecycle::Life>,
    pub login_tab: Option<TermTab>,
    pub folders: Vec<PathBuf>,
}

impl App {
    /// A connect finished (plan ssh-ws §2 Connect): the window stays local and gains SSH place
    /// `id` — (1) the place with its explorer section `SSH: <target>`, (2) the login tab kept
    /// out of view by the place, (3) its git and its link with the reconnect supervisor, and
    /// (5) its `SSH: <target>` server tab in the first folder, active. The local workspace,
    /// its tabs and every other place are untouched. `Err`: the server's file system was
    /// refused as a place; nothing was added and the connection comes back whole, for the
    /// caller to end (its login tab, helper, supervisor and master).
    pub(crate) fn add_ssh(&mut self, new: NewSsh) -> Result<PlaceId, Box<NewSsh>> {
        let id = self.places.reserve_id();
        let Some(fs) = PlaceFs::remote(id, Arc::new(new.server.clone())) else {
            return Err(Box::new(new));
        };
        let info = new.remote.info();
        let (host, install_id) = (info.host.clone(), info.install_id);
        // The place goes in before it takes the connection, so a refusal hands it back.
        let mut ws = SshWorkspace::new(
            id,
            new.target.clone(),
            host,
            install_id,
            SshState::Disconnected { gave_up: false },
        );
        for folder in &new.folders {
            // Compared as stored: a server path is never looked up on this disk.
            let _ = ws.ws.add_checked(folder.clone());
        }
        let first = ws.ws.paths().into_iter().next();
        let label = crate::commands::explorer::section_title(&ws.target);
        if self.places.insert(ws).is_err() {
            return Err(Box::new(new));
        }
        let Some(ws) = self.places.ssh_mut(id) else {
            return Err(Box::new(new));
        };
        ws.state = SshState::Live(Box::new(Live {
            remote: new.remote,
            fs,
            server: Some(new.server),
            link: new.link,
            life: new.life,
        }));
        ws.login_tab = new.login_tab;
        self.places.last = id;
        crate::commands::explorer::sync_places(self);
        crate::git::roots_changed(self);
        let dir = first.map(|p| vr_core::place::At::new(id, p));
        crate::commands::terminal::add_ssh_main_tab(self, id, dir, label);
        self.dirty = true;
        Ok(id)
    }

    /// The old single-place remote window becomes SSH place `id`'s: [`App::become_remote`]
    /// calls it with the connection it took, and the place becomes the active one.
    pub(crate) fn map_window_place(
        &mut self,
        target: Option<&str>,
        remote: &Remote,
        fs: Arc<dyn vr_fs::WorkspaceFs>,
        server: Option<RemoteFs>,
    ) -> Option<PlaceId> {
        let id = self.places.reserve_id();
        // `become_remote` checked the kind, so the server's file system takes this id.
        let fs = PlaceFs::remote(id, fs)?;
        let info = remote.info();
        let live = Live {
            remote: remote.clone(),
            fs,
            server,
            link: None,
            life: None,
        };
        let ws = SshWorkspace::new(
            id,
            // The shown name is the validated target only (SEC-S8), never the server's host.
            target.unwrap_or(NO_TARGET),
            info.host.clone(),
            info.install_id,
            SshState::Live(Box::new(live)),
        );
        let id = self.places.insert(ws).ok()?;
        self.places.window = Some(id);
        self.places.last = id;
        Some(id)
    }

    /// [`App::become_local`]: the old remote window's place goes; LOCAL is active again.
    pub(crate) fn unmap_window_place(&mut self) {
        if let Some(id) = self.places.window {
            self.places.remove(id);
        }
        self.places.last = PlaceId::LOCAL;
    }

    /// The place the old single-place window acts on: its SSH place while it is remote, else
    /// LOCAL.
    pub fn window_place(&self) -> PlaceId {
        match self.places.window {
            Some(id) if self.is_remote() => id,
            _ => PlaceId::LOCAL,
        }
    }

    /// The place commands that take no object act on (plan ssh-ws §1 table), decided by code:
    ///
    /// | Focus | Active place |
    /// |---|---|
    /// | Terminal | the active tab's place |
    /// | AI | the active session's place (picker: `last`) |
    /// | Explorer | the cursor row's section |
    /// | Anything else | the active document's `View.place` |
    /// | No document | `last` |
    ///
    /// The palette answers for the focus it was opened from. Commands that act on an object
    /// (save, close, reload, open a result, paste) use that object's place instead.
    pub fn active_place(&self) -> PlaceId {
        let focus = match &self.palette {
            Some(p) => p.prev_focus,
            None => self.focus,
        };
        let found = match focus {
            Focus::Terminal => self.terminal.active_tab().map(|t| self.tab_place(t)),
            // The active session's own place (S8a); the picker has none of its own.
            Focus::Ai => self
                .ai
                .active_session()
                .map(|s| crate::ai::session_place(self, s)),
            // The cursor row's place: a row (or header) of an `SSH: <target>` section is that
            // place's; a row of the window's own tree, or no row, is the window's (the old
            // remote window's tree may not be re-listed yet, so its own place is asked for).
            Focus::Explorer => Some(match self.explorer.cursor_place() {
                p if p == self.explorer.place => self.window_place(),
                p => p,
            }),
            Focus::Editor | Focus::FindBar | Focus::Search | Focus::Palette => self.doc_place(),
        };
        found
            .filter(|p| self.places.has(*p))
            .unwrap_or(self.places.last)
    }

    /// The active document's place; `None` without one (a generated tab such as `/keys` or a
    /// diff has no file and no place).
    fn doc_place(&self) -> Option<PlaceId> {
        let view = self.views.get(self.active)?;
        (self.active < self.docs.len() && view.title.is_none()).then_some(view.place)
    }

    /// The place a terminal tab runs in: its own ([`TermTab::place`]); a shell, an `/ssh`
    /// session and a login are programs on this machine (LOCAL).
    pub fn tab_place(&self, tab: &TermTab) -> PlaceId {
        tab.place()
    }

    /// Keeps [`Places::last`] on the place the focus is on (each case of the table sets it).
    pub(crate) fn note_active_place(&mut self) {
        self.places.last = self.active_place();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last id handed out is `u32::MAX - 1`; the next reservation stops instead of
    /// wrapping around to an id already used.
    #[test]
    fn places_reserve_id_stops_instead_of_wrapping() {
        let mut p = Places {
            next: u32::MAX - 1,
            ..Places::default()
        };
        let last = p.reserve_id();
        assert_eq!(last, PlaceId(u32::MAX - 1));
        let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.reserve_id()));
        // Stopped by the bound check itself, not by an overflow that a release build wraps.
        let why = again.expect_err("no id past the last one");
        let why = (why.downcast_ref::<&str>().map(|s| s.to_string()))
            .or_else(|| why.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        assert_eq!(why, "SSH place ids used up");
        assert_eq!(p.reserved.len(), 1, "only the id handed out is reserved");
    }
}
