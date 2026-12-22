//! The places of a window (plan ssh-ws §1): this machine ([`PlaceId::LOCAL`]) and each SSH
//! workspace, under an id that is never reused while vr-ide runs.
//!
//! Which place a command acts on is decided here by code ([`App::active_place`]), never left
//! to the user or the model (USER-13): the focused terminal tab's place, the
//! explorer row's, else the active document's [`crate::app::View::place`], else the place last
//! active ([`Places::last`]).
//!
//! The window itself is always LOCAL's: `App.workspace` holds this machine's folders, and
//! each SSH place keeps its own folders, watches and git in its [`SshWorkspace`].

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use vr_core::FsEvent;
use vr_fs::{LocalFs, PlaceFs};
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
    /// Connected, reconnecting under its supervisor, or given up: a place whose reconnects
    /// gave up stays `Live` and only its link has given up (`Remote::state` is Failed or
    /// Closed, `lifecycle::link_given_up`); its section shows it disconnected, its documents
    /// and held saves stay, and Enter or Retry retries its own link.
    Live(Box<Live>),
    /// No connection at all: the connection already taken out to end on a worker or to be
    /// replaced by a new one. Every path sets `gave_up` to false: a give-up is the `Live` case
    /// above.
    Disconnected { gave_up: bool },
}

/// The connection of a live SSH workspace.
pub struct Live {
    pub remote: Remote,
    /// The server's file system under this place's id: takes only this place's paths.
    pub fs: PlaceFs,
    /// The ssh link and the reconnect supervisor; `None` for a saved connection's place (the
    /// registry keeps its link) and for a place made without the connect flow
    /// ([`App::add_server_place`], tests and the guard harness).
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
    /// The place's folders (`ws.place() == id`), server paths only.
    pub ws: Workspace,
    /// The place's git context (S6).
    pub git: crate::git::GitState,
    /// The place's folder and document watches on the server ([`App::ensure_place_watches`]),
    /// which take only this place's paths, with their own receiver: late listings of the
    /// place's section are announced there too. `watch_failed`: starting them failed once
    /// (named once; tried again only on the next connection).
    pub(crate) watch: Option<crate::git::PlaceGitWatch>,
    pub watch_rx: Option<Receiver<FsEvent>>,
    pub watch_failed: bool,
    /// Explorer folders shown expanded, and saved folders missing on the server (S11).
    pub expanded: BTreeSet<PathBuf>,
    pub missing: Vec<PathBuf>,
    /// The saved connection this place belongs to; `None` for a place of a typed target.
    pub conn: Option<crate::ssh_conn::model::ConnId>,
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
            git: Default::default(),
            watch: None,
            watch_rx: None,
            watch_failed: false,
            expanded: BTreeSet::new(),
            missing: Vec::new(),
            conn: None,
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
    /// The same file system untyped, for the code that takes LOCAL's paths as plain paths
    /// (the window's own explorer tree, LOCAL's documents): [`App::local_fs`].
    disk: Arc<LocalFs>,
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
}

impl Default for Places {
    fn default() -> Places {
        // place: local (this machine's file system, the LOCAL place's own)
        let disk = Arc::new(LocalFs::new());
        Places {
            local: PlaceFs::Local(disk.clone()),
            disk,
            ssh: Vec::new(),
            last: PlaceId::LOCAL,
            next: 1,
            reserved: BTreeSet::new(),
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

    /// Every SSH place, to change (their ids stay fixed: [`SshWorkspace::id`]).
    pub(crate) fn ssh_all_mut(&mut self) -> impl Iterator<Item = &mut SshWorkspace> {
        self.ssh.iter_mut()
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
}

/// What a finished connect hands to [`App::add_ssh`]: the connection, its typed server file
/// system, the ssh link with its supervisor and the opened server folders (server paths only).
pub(crate) struct NewSsh {
    /// The ssh target as the one target validator accepted it.
    pub target: String,
    pub remote: Remote,
    pub server: RemoteFs,
    pub link: Option<crate::remote::connect::Link>,
    pub life: Option<crate::remote::lifecycle::Life>,
    pub folders: Vec<PathBuf>,
    /// Whether the place gets a server tab in the terminal panel when it comes up, set by each
    /// constructor. Never for a saved connection's place: its terminal is its SSH tab in the
    /// editor strip, opened by the connection's owner once the registry shows it connected
    /// (`ssh_conn::actions`, AC-8, SEC-S2-25).
    pub panel_tab: bool,
}

impl App {
    /// LOCAL's file system, taking plain paths: only ever this machine's disk.
    pub fn local_fs(&self) -> Arc<dyn vr_fs::WorkspaceFs> {
        self.places.disk.clone()
    }

    /// A connect finished (plan ssh-ws §2 Connect): the window stays local and gains SSH place
    /// `id` — (1) the place with its explorer section `SSH: <target>`, (2) its git and its link
    /// with the reconnect supervisor, and (3) a server tab in the first folder, active (not for
    /// a saved connection's place, see [`NewSsh::panel_tab`]). The
    /// local workspace, its tabs and every other place are untouched. `Err`: the server's file
    /// system was refused as a place; nothing was added and the connection comes back whole,
    /// for the caller to end (its helper, supervisor and master).
    pub(crate) fn add_ssh(&mut self, new: NewSsh) -> Result<PlaceId, Box<NewSsh>> {
        let id = self.places.reserve_id();
        let Some(fs) = PlaceFs::remote(id, Arc::new(new.server.clone())) else {
            return Err(Box::new(new));
        };
        let info = new.remote.info();
        let (host, install_id) = (info.host.clone(), info.install_id);
        let panel_tab = new.panel_tab;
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
        // place: own-place (the place's first folder, for its own tabs)
        let first = ws.ws.on(id).into_iter().next();
        if self.places.insert(ws).is_err() {
            return Err(Box::new(new));
        }
        let Some(ws) = self.places.ssh_mut(id) else {
            return Err(Box::new(new));
        };
        ws.state = SshState::Live(Box::new(Live {
            remote: new.remote,
            fs,
            link: new.link,
            life: new.life,
        }));
        self.place_up(id, first, panel_tab);
        Ok(id)
    }

    /// A connect to the target of SSH place `id`, which has no connection or whose
    /// reconnects gave up, finished (plan ssh-ws §2 Drop): the same
    /// place takes the connection, `new.folders` as its folders and `missing` as the saved
    /// folders the server does not have (shown `name (missing)`, never created); its open
    /// server tabs are watched again, and a server tab starts in the first folder
    /// (the server home when none opened; not for a saved connection's place, see
    /// [`NewSsh::panel_tab`]). `Err`: the place is gone, live again or on another
    /// target, or the file system was refused; nothing changed and the connection comes back
    /// whole for the caller to end.
    pub(crate) fn refill_ssh(
        &mut self,
        id: PlaceId,
        new: NewSsh,
        missing: Vec<PathBuf>,
    ) -> Result<PlaceId, Box<NewSsh>> {
        let Some(fs) = PlaceFs::remote(id, Arc::new(new.server.clone())) else {
            return Err(Box::new(new));
        };
        let info = new.remote.info();
        let (host, install_id) = (info.host.clone(), info.install_id);
        let panel_tab = new.panel_tab;
        let Some(ws) = self
            .places
            .ssh_mut(id)
            .filter(|s| !s.is_live() && s.target == new.target)
        else {
            return Err(Box::new(new));
        };
        ws.host = host;
        ws.install_id = install_id;
        ws.ws = Workspace::empty_in(id);
        for folder in &new.folders {
            // Compared as stored: a server path is never looked up on this disk.
            let _ = ws.ws.add_checked(folder.clone());
        }
        ws.missing = missing;
        ws.watch_failed = false;
        // place: own-place (the place's first folder, for its own tabs)
        let first = ws.ws.on(id).into_iter().next();
        ws.state = SshState::Live(Box::new(Live {
            remote: new.remote,
            fs,
            link: new.link,
            life: new.life,
        }));
        self.place_up(id, first, panel_tab);
        self.rewatch_place_tabs(id);
        crate::place_jobs::recheck_media_tabs(self, id);
        Ok(id)
    }

    /// SSH place `id` has its connection: it becomes the place last active, its section and
    /// watches follow, its git reads its folders, and with `panel_tab` a server tab of the
    /// place starts in `first` (the server home without one), active. A saved connection's
    /// place has none here: its SSH tab opens once the registry shows it connected.
    fn place_up(&mut self, id: PlaceId, first: Option<PathBuf>, panel_tab: bool) {
        self.places.last = id;
        crate::commands::explorer::sync_places(self);
        // The section's folders are watched on the server from the start: late listings and
        // changes made there reach the section and the place's open files.
        self.ensure_place_watches();
        self.sync_explorer_watches();
        crate::git::roots_changed(self);
        if panel_tab {
            let dir = first.map(|p| vr_core::place::At::new(id, p));
            crate::commands::terminal::add_place_tab(self, id, dir);
        }
        self.dirty = true;
    }

    /// The open file tabs of SSH place `id` are watched by its new watches (R23), as a tab
    /// opened there is: a place that lost its connection lost its watches with it.
    fn rewatch_place_tabs(&mut self, id: PlaceId) {
        let tabs: Vec<(usize, PathBuf)> = (self.docs.iter().zip(&self.views).enumerate())
            .filter(|(_, (_, v))| v.place == id && v.title.is_none())
            .filter_map(|(i, (d, _))| d.path.clone().map(|p| (i, p)))
            .collect();
        let Some(w) = self.watcher_of(id) else {
            return;
        };
        let own = w.own_writes();
        for (_, p) in &tabs {
            // place: guarded (`watcher_of(id)`: the reconnected place's own watches, its tabs)
            let _ = w.watch(p);
        }
        for (i, _) in tabs {
            if let Some(d) = self.docs.get_mut(i) {
                d.set_own_writes(own.clone());
            }
        }
    }

    /// An SSH place over `remote` without the connect flow (no ssh link, no
    /// supervisor): the tests' and the guard harness's way to put a server's folders in the
    /// window as a section, the same way a connect does ([`App::add_ssh`]). `None`: `server`
    /// is not a server's file system.
    pub fn add_server_place(
        &mut self,
        target: &str,
        remote: Remote,
        server: RemoteFs,
        folders: Vec<PathBuf>,
    ) -> Option<PlaceId> {
        let new = NewSsh {
            target: target.to_string(),
            remote,
            server,
            link: None,
            life: None,
            folders,
            panel_tab: true,
        };
        self.add_ssh(new).ok()
    }

    /// Starts the watches of every live SSH place that has none, each on a receiver of its
    /// own ([`App::drain_fs_events`] reads them by place). A place whose watches cannot start
    /// is named once (the server's text sanitized) and tried again only after a new
    /// connection. A place without a connection has none: its section's folders are watched
    /// again once it is live.
    pub(crate) fn ensure_place_watches(&mut self) {
        let mut failed = Vec::new();
        let mut offline = Vec::new();
        for s in self.places.ssh_all_mut() {
            let Some(fs) = s.live().map(|l| l.fs.clone()) else {
                if s.watch.is_some() || s.watch_failed {
                    s.watch = None;
                    s.watch_rx = None;
                    s.watch_failed = false;
                    offline.push(s.id());
                }
                continue;
            };
            if s.watch.is_some() || s.watch_failed {
                continue;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            match fs.watcher(tx) {
                Ok(w) => {
                    s.watch = Some(crate::git::PlaceGitWatch(w));
                    s.watch_rx = Some(rx);
                }
                Err(e) => {
                    s.watch_failed = true;
                    failed.push(crate::ui::safe_text::sanitize(&e.to_string()));
                }
            }
        }
        for id in offline {
            crate::commands::explorer::forget_section_watches(self, id);
        }
        for error in failed {
            self.warn(self.tf("app.watch_off", &[("error", &error)]));
        }
    }

    /// The place commands that take no object act on (plan ssh-ws §1 table), decided by code:
    ///
    /// | Focus | Active place |
    /// |---|---|
    /// | Terminal | the active tab's place |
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
            // The cursor row's place: a row (or header) of an `SSH: <target>` section is that
            // place's; a row of the window's own tree, or no row, is LOCAL's.
            Focus::Explorer => Some(self.explorer.cursor_place()),
            // The changes list: the cursor row's place; no file row, the active document's.
            Focus::Changes => self
                .changes
                .selected()
                .map(|c| c.place)
                .or_else(|| self.doc_place()),
            Focus::Editor | Focus::FindBar | Focus::Search | Focus::Palette => {
                // An SSH tab shown in the editor area is the active tab: its connection's
                // place, kept even while that place is gone, so it never falls back to LOCAL
                // (SEC-S2-25).
                if let Some(k) = crate::commands::terminal::shown_editor(self) {
                    return self.terminal.editor[k].place();
                }
                self.doc_place()
            }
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

    /// The place a terminal tab runs in: its own ([`TermTab::place`]); a shell
    /// is a program on this machine (LOCAL).
    pub fn tab_place(&self, tab: &TermTab) -> PlaceId {
        tab.place()
    }

    /// Keeps [`Places::last`] on the place the focus is on (each case of the table sets it);
    /// a place that is gone (an SSH tab that outlived its connection's place) is never kept.
    pub(crate) fn note_active_place(&mut self) {
        let place = self.active_place();
        if self.places.has(place) {
            self.places.last = place;
        }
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

    /// A place's panel server tab follows the constructor's `panel_tab` alone: a place without
    /// a link or a supervisor opens none unless its constructor asks for one (SEC-S2-25).
    #[test]
    fn places_panel_tab_is_the_constructors_choice() {
        let install = tempfile::tempdir().unwrap();
        let (local, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut app, _clip) = crate::app_tests::test_app(local.path());
        let mut handles = Vec::new();
        let mut new = |target: &str, panel_tab: bool| {
            let (remote, handle) = vr_remote::testkit::remote(install.path());
            handles.push(handle);
            let server = RemoteFs::new(remote.clone());
            let root = server.open_root(folder.path()).expect("the folder opens");
            NewSsh {
                target: target.to_string(),
                remote,
                server,
                link: None,
                life: None,
                folders: vec![root],
                panel_tab,
            }
        };

        let quiet = app.add_ssh(new("web-prod", false)).ok().expect("a place");
        assert!(app.places.ssh(quiet).is_some_and(|s| s.is_live()));
        assert!(app.terminal.tabs.is_empty(), "no panel server shell");

        let asked = app
            .add_ssh(new("user@host.example", true))
            .ok()
            .expect("a place");
        let places: Vec<PlaceId> = app.terminal.tabs.iter().map(|t| t.place()).collect();
        assert_eq!(
            places,
            vec![asked],
            "one panel server tab, of the place that asked"
        );
    }
}
