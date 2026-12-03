//! Workspace operations of the app (W-1): add / remove a root, open another workspace, save
//! the roots to a `.vr-workspace` file, the recent-workspaces list. W-2: the checks of Add
//! Folder and the reading of a workspace to open run off the UI thread ([`WsJob`]).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use vr_core::place::{At, LocalPath, PlaceId};
use vr_core::{DiskVersion, Document};
use vr_remote::fs::RemoteFs;

use crate::app::{App, RootInfo};
use crate::commands;
use crate::commands::dialog::DialogAction;
use crate::commands::file::{SaveOutcome, save_doc};
use crate::folder_picker::{FolderPicker, PickFor, PickOutcome, start_dir};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::workspace::{Root, RootId, Workspace, WorkspaceError};

/// How long Add Folder / Open Workspace wait for their file-system checks on the UI thread.
/// A local disk answers well within it, so the result (or the error under the F1 input)
/// comes at once; a hung mount leaves the UI responsive and the result comes later.
pub const JOB_WAIT: Duration = Duration::from_millis(300);

/// Opens the server folder `path` on the helper (runs on a workspace job's thread) and returns
/// the path the server resolved; the helper's error text is made safe to show (SEC-R10).
fn open_server_root(fs: &RemoteFs, path: &Path) -> Result<PathBuf, WorkspaceError> {
    let real = fs.open_root(path).map_err(|e| {
        WorkspaceError::Io(
            path.to_path_buf(),
            crate::ui::safe_text::sanitize(&e.to_string()),
        )
    })?;
    // Workspace files and the recent lists are TOML: such a folder would come back as another.
    if real.to_str().is_none() {
        return Err(WorkspaceError::NotUtf8(real));
    }
    Ok(real)
}

/// An SSH place without a live connection (or made without the connect flow) has no helper
/// to ask: refused with one notice naming the place.
fn no_server(app: &App, place: PlaceId) -> WorkspaceError {
    let target = crate::ai::remote::host(app, place);
    WorkspaceError::File(app.tf("ai_place.not_connected", &[("target", &target)]))
}

/// What a workspace job found.
#[derive(Debug)]
pub enum JobDone {
    /// Add Folder: the folder with links resolved, or why it is refused.
    Add(Result<PathBuf, WorkspaceError>),
    /// Open Workspace / Open Recent: the workspace read, with the folders it left out.
    Open(Result<(Workspace, Vec<WorkspaceError>), WorkspaceError>),
    /// A recent workspace row of the welcome screen: the workspace read, whose folders are
    /// added to the open ones ([`App::add_recent_workspace`]).
    AddAll(Result<(Workspace, Vec<WorkspaceError>), WorkspaceError>),
}

/// A file-system check running on its own thread. Only the newest is kept: a second
/// request replaces it, and whatever the old thread finds is never read.
#[derive(Debug)]
pub struct WsJob {
    /// For the "still waiting" notice ("Add Folder /mnt/x").
    pub what: String,
    rx: Receiver<JobDone>,
    /// The answer, kept while a dialog or the palette is open (applying it then would
    /// replace what the user is doing).
    held: Option<JobDone>,
    /// A server Add Folder: the server path asked for, so the path the helper resolved can be
    /// matched to it when the answer comes late (an AI add waiting for its folder).
    asked: Option<PathBuf>,
    /// The SSH place whose section a server folder job adds to (`replace`: the folder becomes
    /// the place's only one, Open); `None` for LOCAL's own jobs.
    server: Option<(PlaceId, bool)>,
}

#[cfg(test)]
impl WsJob {
    /// Whether the answer has come in and waits to be applied.
    pub fn has_answer(&self) -> bool {
        self.held.is_some()
    }
}

impl App {
    /// What the welcome screen's Add workspace button and its key do (AC-2, D5): the one
    /// entry point both reach. Opens the folder picker popup; the folder picked is added as
    /// one more root with the `/ws add` rules ([`App::answer_folder_picker`], D-WS2-1).
    pub fn add_workspace_action(&mut self) {
        // The key, the palette and the welcome click share this guard (SEC-R8).
        if !self.place_allows(crate::place_table::LOCAL_FOLDER) {
            return;
        }
        self.open_folder_picker(self.t("ws.add_workspace_title"), PickFor::AddWorkspace);
    }

    /// Opens the folder picker popup (AC-8) in the parent of the active workspace folder,
    /// else the home folder; `why` says what the pick does. Run from the command line, the
    /// popup replaces it.
    pub fn open_folder_picker(&mut self, title: &str, why: PickFor) {
        // The picker lists this disk (SEC-R8): a remote window never opens it, whoever asks.
        if !self.place_allows(crate::place_table::LOCAL_FOLDER) {
            return;
        }
        commands::palette::close(self);
        self.explorer.menu = None;
        let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let start = start_dir(&home, self.active_root().and_then(|r| r.local_path()));
        // Nothing in the AI accounts folder is listed, not even names (SEC-16).
        let state = self
            .ai
            .state_dir
            .clone()
            .unwrap_or_else(vr_config::state_dir);
        let private = vec![crate::ai::accounts::accounts_dir(&state)];
        let picker = FolderPicker::new(&start, &home, private).titled(title);
        self.show_folder_picker(picker, why);
    }

    /// Shows `picker` as the modal folder picker popup (the palette and the explorer menu
    /// close); `why` says what the pick does.
    pub(crate) fn show_folder_picker(&mut self, picker: FolderPicker, why: PickFor) {
        let adds = matches!(
            why,
            PickFor::AddWorkspace | PickFor::AddFolder(_) | PickFor::AiAddFolder { .. }
        );
        let picker = picker.adding(adds);
        commands::palette::close(self);
        self.explorer.menu = None;
        self.folder_picker = Some((picker, why));
        self.modal_since = Some(self.now());
        self.dirty = true;
    }

    /// Applies what a key, click or paste did to the folder picker: a pick closes it and goes
    /// through the rules of what it was opened for; Esc closes it.
    pub(crate) fn answer_folder_picker(&mut self, outcome: PickOutcome) {
        let picked = match outcome {
            PickOutcome::Pending => return,
            PickOutcome::Cancelled => None,
            PickOutcome::Picked(path) => Some(path),
        };
        let Some((_, why)) = self.folder_picker.take() else {
            return;
        };
        self.dirty = true;
        // The SSH connect's picker (R28): Esc ends the connect too, closing its master.
        if why == PickFor::RemoteConnect {
            match picked {
                Some(path) => crate::remote::folder_picked(self, path),
                None => crate::remote::picker_cancelled(self),
            }
            return;
        }
        let Some(path) = picked else {
            return;
        };
        match why {
            // The `/ws add` code path (D-WS2-1): one more root, no question, nothing closed.
            PickFor::AddWorkspace => {
                if let Some(e) = self.add_root_checked(&path).and_then(Result::err) {
                    self.error(self.tf("ws.add_failed", &[("error", &e.message(self.lang()))]));
                }
            }
            PickFor::AiAddFolder {
                tool,
                account,
                place,
            } => {
                crate::ai::add_folder_picked(self, place, tool, account, path);
            }
            PickFor::AddFolder(place) => {
                if let Some(Err(e)) = self.add_server_root(place, &path, false) {
                    self.error(
                        self.tf("ws.add_folder_error", &[("error", &e.message(self.lang()))]),
                    );
                }
            }
            PickFor::OpenServerFolder(place) => {
                if let Some(Err(e)) = self.add_server_root(place, &path, true) {
                    self.error(self.tf("ws.add_failed", &[("error", &e.message(self.lang()))]));
                }
            }
            PickFor::RemoteConnect => {}
        }
    }

    /// Runs `work` on its own thread and waits [`App::ws_job_wait`] for it: `Some` with the
    /// result when it came in time, else `None` (a notice says it is still waiting, and
    /// [`App::drain_ws_job`] applies the result when it arrives).
    pub(crate) fn run_ws_job(
        &mut self,
        what: String,
        work: impl FnOnce() -> JobDone + Send + 'static,
    ) -> Option<JobDone> {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("vr-ws-check".into())
            .spawn(move || {
                let _ = tx.send(work());
            });
        if let Err(e) = spawned {
            self.error(self.tf("ws.no_thread", &[("what", &what), ("error", &e)]));
            return None;
        }
        // A request made while another waits replaces it; the user was promised the old
        // one, so say it will not come (D292).
        if let Some(old) = self.ws_job.take() {
            self.info(self.tf("ws.cancelled_by", &[("old", &old.what), ("what", &what)]));
        }
        match rx.recv_timeout(self.ws_job_wait) {
            Ok(done) => Some(done),
            Err(RecvTimeoutError::Disconnected) => {
                self.error(self.tf("ws.check_stopped", &[("what", &what)]));
                None
            }
            Err(RecvTimeoutError::Timeout) => {
                self.info(self.tf("ws.waiting_fs", &[("what", &what)]));
                self.ws_job = Some(WsJob {
                    what,
                    rx,
                    held: None,
                    asked: None,
                    server: None,
                });
                None
            }
        }
    }

    /// Applies the result of a workspace job that outlasted [`App::ws_job_wait`] (event
    /// loop; never blocks).
    /// While a dialog, the palette or the folder picker is open the answer is held and applied on the first
    /// pass after both are closed (D292): an Open would otherwise replace a typed Rename or
    /// a pending Save/Discard question.
    pub fn drain_ws_job(&mut self) {
        let busy = self.dialog.is_some() || self.palette.is_some() || self.folder_picker.is_some();
        let Some(job) = &mut self.ws_job else {
            return;
        };
        if job.held.is_none() {
            match job.rx.try_recv() {
                Ok(d) => job.held = Some(d),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    let what = job.what.clone();
                    self.ws_job = None;
                    self.error(self.tf("ws.check_stopped", &[("what", &what)]));
                    return;
                }
            }
        }
        if busy {
            return;
        }
        let Some((done, asked, server)) = self
            .ws_job
            .take()
            .and_then(|j| j.held.map(|d| (d, j.asked, j.server)))
        else {
            return;
        };
        let result = match done {
            JobDone::Add(r) => {
                if let (Some(asked), Ok(real)) = (&asked, &r) {
                    crate::ai::folder_resolved(self, asked, real);
                }
                match server {
                    Some((place, replace)) => self.finish_server_add(place, r, replace).map(|_| ()),
                    None => self.finish_add(r).map(|_| ()),
                }
            }
            JobDone::Open(r) => self.finish_open(r),
            JobDone::AddAll(r) => self.finish_add_all(r),
        };
        if let Err(e) = result {
            self.warn(self.tf("ws.error", &[("error", &e.message(self.lang()))]));
        }
        self.dirty = true;
    }

    /// Add Folder as the user asks for it: the checks that stat run off the UI thread.
    /// `None` while they still run (the result comes as a notice).
    pub fn add_root_checked(&mut self, path: &Path) -> Option<Result<RootId, WorkspaceError>> {
        // No add path may take the accounts folder in (SEC-16): the picker does not list it,
        // but a typed path can name it.
        if crate::commands::slash::in_accounts(self, path) {
            return Some(Err(WorkspaceError::Private(path.to_path_buf())));
        }
        // LOCAL's folders (`App.workspace`); an SSH place's go through `add_server_root`.
        let roots = self.workspace.local_named_paths();
        let target = path.to_path_buf();
        #[cfg(test)]
        let gate = self.ws_check_gate.take();
        let done = self.run_ws_job(
            self.tf("ws.job_add_folder", &[("path", &path.display())]),
            move || {
                #[cfg(test)]
                if let Some(g) = gate {
                    let _ = g.recv_timeout(Duration::from_secs(20));
                }
                JobDone::Add(Workspace::check_folder(&target, &roots))
            },
        )?;
        match done {
            JobDone::Add(r) => Some(self.finish_add(r)),
            JobDone::Open(_) | JobDone::AddAll(_) => None,
        }
    }

    /// Add Folder (or Open, `replace`) on SSH place `place`: its helper opens the server folder
    /// `path` off the UI thread (a missing folder or a file is refused by the server); the
    /// folder it resolved then goes to the place's own section ([`App::finish_server_add`]).
    /// Nothing is looked up on this disk and `App.workspace` (LOCAL's) is never touched.
    pub(crate) fn add_server_root(
        &mut self,
        place: PlaceId,
        path: &Path,
        replace: bool,
    ) -> Option<Result<RootId, WorkspaceError>> {
        let fs = self
            .places
            .ssh(place)
            .and_then(|s| s.live())
            .and_then(|l| l.server.clone());
        let Some(fs) = fs else {
            return Some(Err(no_server(self, place)));
        };
        let target = path.to_path_buf();
        let done = self.run_ws_job(
            self.tf("ws.job_add_folder", &[("path", &path.display())]),
            move || JobDone::Add(open_server_root(&fs, &target)),
        );
        let Some(done) = done else {
            // Still checked: the late answer is matched to this path and this place
            // (`drain_ws_job`).
            if let Some(job) = &mut self.ws_job {
                job.asked = Some(path.to_path_buf());
                job.server = Some((place, replace));
            }
            return None;
        };
        match done {
            JobDone::Add(r) => {
                if let Ok(real) = &r {
                    crate::ai::folder_resolved(self, path, real);
                }
                self.finish_server_add(place, r, replace).transpose()
            }
            JobDone::Open(_) | JobDone::AddAll(_) => None,
        }
    }

    /// Adds the server folder the helper resolved to SSH place `place`'s section (`replace`:
    /// as its only folder). Compared with the place's stored folders only; a folder nested in
    /// (or holding) one of them, or already there, is refused with one notice (no Replace
    /// question for a section). Server-named text is made safe to show (SEC-R10). Then the
    /// section, its watches and its git follow, and an AI add waiting for the folder starts.
    fn finish_server_add(
        &mut self,
        place: PlaceId,
        checked: Result<PathBuf, WorkspaceError>,
        replace: bool,
    ) -> Result<Option<RootId>, WorkspaceError> {
        let lang = self.lang();
        let safe = |e: WorkspaceError| {
            WorkspaceError::File(crate::ui::safe_text::sanitize(&e.message(lang)))
        };
        let canon = checked.map_err(safe)?;
        let Some(s) = self.places.ssh_mut(place) else {
            return Err(no_server(self, place));
        };
        let mut next = if replace {
            Workspace::empty_in(place)
        } else {
            s.ws.clone()
        };
        let id = next.add_checked(canon).map_err(safe)?;
        let name = next.get(id).map(|r| r.name.clone()).unwrap_or_default();
        // place: own-place (the place's recent list, under its own target)
        let paths = next.on(place);
        // place: own-place (released on the place's own helper)
        let old = std::mem::replace(&mut s.ws, next).on(place);
        // The place's folders go first in the recent remote list (never the local one,
        // AC-R20, SEC-R27), under the validated target only.
        let target = s.target.clone();
        if target != crate::places::NO_TARGET {
            self.remote_ui.record_recent(&target, paths);
        }
        // Folders an Open replaced are closed on the place's helper.
        crate::remote::lifecycle::release_place_roots(self, place, old);
        self.place_roots_changed();
        let msg = crate::ui::safe_text::sanitize(&self.tf("ws.added", &[("name", &name)]));
        self.info(msg);
        Ok(Some(id))
    }

    /// An SSH place's folders changed: its section is listed again, its folders are watched on
    /// the server, its git follows them and an AI add waiting for one of them starts.
    pub(crate) fn place_roots_changed(&mut self) {
        commands::explorer::sync_places(self);
        self.ensure_place_watches();
        self.sync_explorer_watches();
        crate::git::roots_changed(self);
        crate::ai::roots_changed(self);
        self.dirty = true;
    }

    /// Adds the checked folder as one more root (D-WS2-1): nothing is replaced or closed, so
    /// every open tab, terminal and AI session keeps its folder. A folder nested in (or
    /// holding) a root is refused with the error naming that root (D-WS2-2), never asked
    /// about: replacing the root would move the sessions running in it.
    fn finish_add(
        &mut self,
        checked: Result<PathBuf, WorkspaceError>,
    ) -> Result<RootId, WorkspaceError> {
        // The roots may have changed since the check ran off the UI thread, so the stored
        // ones are asked again (add_checked) before anything is added.
        let id = checked.and_then(|canon| self.workspace.add_checked(canon))?;
        self.roots_changed();
        self.remember_first_folder();
        if let Some(r) = self.workspace.get(id) {
            let msg = self.tf("ws.added", &[("name", &r.name)]);
            self.info(msg);
        }
        Ok(id)
    }

    /// Reads the workspace of a `.vr-workspace` file (`Some(file)`) or a folder list off the
    /// UI thread (a FIFO or a dead mount must not hang it), then opens it like
    /// [`App::open_workspace`]. `Err` when it cannot be read in time to say so now.
    pub fn open_workspace_from(
        &mut self,
        file: Option<PathBuf>,
        roots: Vec<PathBuf>,
    ) -> Result<(), WorkspaceError> {
        // The file and folders are read on this disk (SEC-R8): refused in a remote window here,
        // not only by the callers.
        if !self.place_allows(crate::place_table::RECENT_WORKSPACES) {
            return Ok(());
        }
        self.open_workspace_read(file, roots)
    }

    /// The read of [`App::open_workspace_from`] past its command guard. `file` and `roots` are
    /// paths of the active place: the file becomes a `LocalPath` here, so while an SSH place
    /// is active it is `NotLocal` and nothing is read, whoever calls.
    pub(crate) fn open_workspace_read(
        &mut self,
        file: Option<PathBuf>,
        roots: Vec<PathBuf>,
    ) -> Result<(), WorkspaceError> {
        self.read_workspace(file, roots, false)
    }

    /// The welcome screen's recent workspace row (D-WS2-1): the entry's `.vr-workspace` file
    /// or folders are read off the UI thread like [`App::open_workspace_from`], then added to
    /// the open roots ([`App::finish_add_all`]). Nothing asks and nothing closes: terminals and
    /// AI sessions keep the folders they run in.
    pub fn add_recent_workspace(
        &mut self,
        entry: &vr_config::RecentWorkspace,
    ) -> Result<(), WorkspaceError> {
        // Recent workspaces are folders of this disk (SEC-R8): refused in a remote window here,
        // not only by the caller.
        if !self.place_allows(crate::place_table::RECENT_WORKSPACES) {
            return Ok(());
        }
        self.read_workspace(entry.file.clone(), entry.roots.clone(), true)
    }

    /// Reads a workspace file or folder list of the active place off the UI thread; `add`:
    /// its folders join the open roots, else it replaces them ([`App::open_workspace`]).
    fn read_workspace(
        &mut self,
        file: Option<PathBuf>,
        roots: Vec<PathBuf>,
        add: bool,
    ) -> Result<(), WorkspaceError> {
        let place = self.active_place();
        let not_local = |p: &Path| {
            WorkspaceError::File(format!("{}: {}", p.display(), vr_core::DocError::NotLocal))
        };
        let file = match file {
            Some(f) => Some(At::new(place, &f).local().ok_or_else(|| not_local(&f))?),
            None => None,
        };
        if let Some(r) = roots.first().filter(|_| !place.is_local()) {
            return Err(not_local(r));
        }
        let what = match (&file, add) {
            (Some(f), false) => self.tf("ws.job_open_file", &[("path", &f.as_path().display())]),
            (None, false) => self.t("ws.job_open").to_string(),
            (Some(f), true) => self.tf("ws.job_add_folder", &[("path", &f.as_path().display())]),
            (None, true) => {
                let shown: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
                self.tf("ws.job_add_folder", &[("path", &shown.join(", "))])
            }
        };
        #[cfg(test)]
        let gate = self.ws_check_gate.take();
        let Some(done) = self.run_ws_job(what, move || {
            #[cfg(test)]
            if let Some(g) = gate {
                let _ = g.recv_timeout(Duration::from_secs(20));
            }
            let read = match &file {
                Some(f) => Workspace::from_file(f),
                None => Workspace::from_paths(&roots),
            };
            if add {
                JobDone::AddAll(read)
            } else {
                JobDone::Open(read)
            }
        }) else {
            return Ok(());
        };
        match done {
            JobDone::Open(r) => self.finish_open(r),
            JobDone::AddAll(r) => self.finish_add_all(r),
            JobDone::Add(_) => Ok(()),
        }
    }

    /// Adds the folders of a workspace read for [`App::add_recent_workspace`]. A window
    /// without a folder takes it whole, its `.vr-workspace` file included (so `/ws save`
    /// writes back to it); otherwise each folder is added as one more root, and one that
    /// repeats, sits in or holds a root is refused with one notice naming that root
    /// (D-WS2-2). Nothing is replaced or closed.
    fn finish_add_all(
        &mut self,
        read: Result<(Workspace, Vec<WorkspaceError>), WorkspaceError>,
    ) -> Result<(), WorkspaceError> {
        let (ws, refused) = read?;
        let lang = self.lang();
        for e in refused {
            self.warn(self.tf("ws.error", &[("error", &e.message(lang))]));
        }
        // A folder of the accounts store is never taken in (SEC-16): such an entry goes through
        // the per-folder loop below, which refuses it, instead of being adopted whole.
        let private = ws
            .local_paths()
            .iter()
            .any(|p| crate::commands::slash::in_accounts(self, p));
        if self.workspace.is_empty() && !private {
            self.workspace = ws;
            self.roots_changed();
            self.sync_mode();
            self.remember_workspace();
            return Ok(());
        }
        let mut added = Vec::new();
        for path in ws.local_paths() {
            if crate::commands::slash::in_accounts(self, &path) {
                let e = WorkspaceError::Private(path);
                self.warn(self.tf("ws.error", &[("error", &e.message(lang))]));
                continue;
            }
            // A folder that is gone is not worth a root in a live window: refused like the
            // other add paths (a window without a folder keeps it, to hold its file whole).
            // place: local (a folder picked on this disk)
            if !path.is_dir() {
                let e = WorkspaceError::NotFound(path);
                self.warn(self.tf("ws.error", &[("error", &e.message(lang))]));
                continue;
            }
            match self.workspace.add_checked(path) {
                Ok(id) => added.push(id),
                Err(e) => self.warn(self.tf("ws.error", &[("error", &e.message(lang))])),
            }
        }
        if added.is_empty() {
            return Ok(());
        }
        self.roots_changed();
        // Names are read once every folder is in: adding one can disambiguate another's.
        let names: Vec<String> = added
            .iter()
            .filter_map(|id| self.workspace.get(*id).map(|r| r.name.clone()))
            .collect();
        self.info(self.tf("ws.added", &[("name", &names.join(", "))]));
        Ok(())
    }

    /// `/ws open <path>`: a folder becomes the only root, a `.vr-workspace` file opens its
    /// roots; anything else is refused. Checked off the UI thread like
    /// [`App::open_workspace_from`]. `file` is already a path of this disk: the caller decides
    /// its place (`/ws open` by `slash::arg_place`, the Open picker lists LOCAL's folders), so
    /// nothing here assumes one.
    pub fn open_folder_or_workspace(&mut self, file: LocalPath) -> Result<(), WorkspaceError> {
        // LOCAL's folders only: an SSH place's Open goes through its own server picker
        // (`PickFor::OpenServerFolder`).
        // The picker does not list the accounts folder; typing its path must not open it (SEC-16).
        if crate::commands::slash::in_accounts(self, file.as_path()) {
            return Err(WorkspaceError::Private(file.as_path().to_path_buf()));
        }
        let what = self.tf("ws.job_open_file", &[("path", &file.as_path().display())]);
        let Some(done) = self.run_ws_job(what, move || {
            JobDone::Open(Workspace::from_folder_or_file(&file))
        }) else {
            return Ok(());
        };
        match done {
            JobDone::Open(r) => self.finish_open(r),
            JobDone::Add(_) | JobDone::AddAll(_) => Ok(()),
        }
    }

    fn finish_open(
        &mut self,
        read: Result<(Workspace, Vec<WorkspaceError>), WorkspaceError>,
    ) -> Result<(), WorkspaceError> {
        let (ws, refused) = read?;
        for e in refused {
            self.warn(self.tf("ws.error", &[("error", &e)]));
        }
        // The same folders and no file to read again: switching would only close the tabs.
        // A workspace file is still reopened, which takes its current version for /ws save.
        if ws.file().is_none() && ws.local_paths() == self.workspace.local_paths() {
            let msg = self.tf("ws.already_open", &[("label", &ws.label())]);
            self.info(msg);
            return Ok(());
        }
        self.open_workspace(ws);
        Ok(())
    }

    /// Reads each root's branch and whether its folder is there, for the welcome screen
    /// (with the monitor's samples and when the roots change; a frame reads only the cache).
    pub(crate) fn refresh_root_info(&mut self) {
        self.root_info = self
            .workspace
            .roots()
            .iter()
            .filter_map(|r| {
                let path = r.local_path()?;
                Some(RootInfo {
                    path: path.to_path_buf(),
                    branch: self.git.branch_of_root(path),
                    missing: r.missing(),
                })
            })
            .collect();
    }

    /// Counts the files of each root in the go-to-file index (several roots: the index
    /// names them `root-name/relative`).
    pub fn count_root_files(&mut self) {
        self.root_files.clear();
        let Some(index) = &self.file_index else {
            return;
        };
        if !self.workspace.is_multi() {
            return;
        }
        for f in index.files() {
            if let Some(std::path::Component::Normal(name)) = f.components().next()
                && let Some(name) = name.to_str()
            {
                *self.root_files.entry(name.to_string()).or_default() += 1;
            }
        }
    }

    /// Adds the folder `path` as the last root: go to file, project search and the folder
    /// watches include it at once. Nested or repeated folders are refused.
    pub fn add_root(&mut self, path: &Path) -> Result<RootId, WorkspaceError> {
        let id = self.workspace.add(path)?;
        self.roots_changed();
        self.remember_first_folder();
        Ok(id)
    }

    /// The first folder of a window that had none (AC-3): that workspace goes in front of the
    /// recent list, as an opened one does.
    fn remember_first_folder(&mut self) {
        if self.workspace.len() == 1 {
            self.remember_workspace();
        }
    }

    /// Removes a root from the workspace. Nothing on disk is touched and nothing is closed:
    /// tabs on its files keep working (shown with their full path). The last root stays.
    pub fn remove_root(&mut self, id: RootId) -> Result<Root, WorkspaceError> {
        let root = self.workspace.remove(id)?;
        self.roots_changed();
        Ok(root)
    }

    /// Replaces the roots with `ws`. Two questions come first, each only when it applies:
    /// open terminals and AI sessions (Continue / Cancel; they run in the old folders and
    /// close with the switch), then the unsaved-files question quit asks (Save all / Discard /
    /// Cancel). The first only asks; nothing closes before the last answer, so Cancel at
    /// either step leaves everything as it was. Every tab, terminal and AI session is closed.
    /// Refused while a project replace writes files.
    pub fn open_workspace(&mut self, ws: Workspace) {
        if !self.replace_allows_switch(self.t("ws.open_title")) {
            return;
        }
        if let Some(message) = self.sessions_closing_message() {
            let mut dialog = ConfirmDialog::new(
                self.t("ws.open_title"),
                message,
                &[self.t("ws.continue"), self.t("dialog.cancel")],
            );
            dialog.selected = 1;
            self.open_dialog(
                DialogWidget::Confirm(dialog),
                DialogAction::OpenWorkspaceSessions(Box::new(ws)),
            );
            return;
        }
        self.open_workspace_closing_sessions(ws);
    }

    /// "Switching workspace closes 2 terminals and 1 AI session." for every terminal tab and
    /// AI session open, running or exited (an exited one still shows the old folder's output);
    /// `None` when there is none.
    fn sessions_closing_message(&self) -> Option<String> {
        let parts: Vec<String> = [
            match self.terminal.tabs.len() {
                0 => None,
                n => Some(crate::i18n::pick(
                    n,
                    self.tf("ws.count_terminal_one", &[("n", &n)]),
                    self.tf("ws.count_terminal_other", &[("n", &n)]),
                )),
            },
            match self.ai.sessions.len() {
                0 => None,
                n => Some(crate::i18n::pick(
                    n,
                    self.tf("ws.count_ai_one", &[("n", &n)]),
                    self.tf("ws.count_ai_other", &[("n", &n)]),
                )),
            },
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| {
            self.tf(
                "ws.switching_closes",
                &[("parts", &parts.join(self.t("ws.and")))],
            )
        })
    }

    /// [`App::open_workspace`] once the terminals and AI sessions may close (Continue, or none
    /// open): the unsaved-files question, then the switch.
    pub(crate) fn open_workspace_closing_sessions(&mut self, ws: Workspace) {
        if !self.replace_allows_switch(self.t("ws.open_title")) {
            return;
        }
        let unsaved: Vec<String> = self
            .docs
            .iter()
            .filter(|d| d.is_modified())
            .map(|d| {
                d.path.as_deref().map_or_else(
                    || self.t("file.untitled").to_string(),
                    |p| self.display_path(p),
                )
            })
            .collect();
        if unsaved.is_empty() {
            self.switch_workspace(ws);
            return;
        }
        let message = self.tf(
            "quit.unsaved",
            &[("n", &unsaved.len()), ("files", &unsaved.join(", "))],
        );
        self.open_dialog(
            DialogWidget::Confirm(ConfirmDialog::new(
                self.t("ws.open_title"),
                message,
                &[
                    self.t("quit.save_all"),
                    self.t("dialog.discard"),
                    self.t("dialog.cancel"),
                ],
            )),
            DialogAction::OpenWorkspace(Box::new(ws)),
        );
    }

    /// The answer to [`App::open_workspace`]'s question. Save all: switches once every
    /// modified file is saved (stops at a failure or a prompt). Discard: switches once the
    /// buffers are in the recovery folder; when that write fails nothing is discarded.
    pub(crate) fn answer_open_workspace(&mut self, ws: Workspace, button: usize) {
        if !self.replace_allows_switch(self.t("ws.open_title")) {
            return;
        }
        match button {
            0 => {
                for i in 0..self.docs.len() {
                    if self.docs[i].is_modified() && save_doc(self, i) != SaveOutcome::Saved {
                        return;
                    }
                }
                self.switch_workspace(ws);
            }
            1 => {
                let all: Vec<usize> = (0..self.docs.len()).collect();
                match self.keep_discarded(&all) {
                    Ok(files) => {
                        self.switch_workspace(ws);
                        if !files.is_empty() {
                            let list: Vec<String> =
                                files.iter().map(|f| f.display().to_string()).collect();
                            self.info(self.tf("quit.kept", &[("files", &list.join(", "))]));
                        }
                    }
                    Err(e) => self.error(e),
                }
            }
            _ => {}
        }
    }

    /// Writes the roots to the workspace file `path`. `seen`: the version of the file the
    /// user agreed to replace (take it with `DiskVersion::of_local` when asking); `None`
    /// creates the file and refuses an existing one. A file changed since `seen` is never
    /// overwritten (vr-core's freshness-checked Save As does the write). `local`: the caller
    /// made it for the place the path was given on (`/ws save`: the active place), so a
    /// server's path never gets here.
    pub fn save_workspace(
        &mut self,
        local: &LocalPath,
        seen: Option<&DiskVersion>,
    ) -> Result<(), String> {
        // LOCAL's folders (`App.workspace` never holds a server folder) to a file on this disk.
        let path = local.as_path();
        let shown = path.display();
        if let Some(p) = self.workspace.non_utf8_root() {
            return Err(self.tf(
                "ws.not_written",
                &[
                    ("path", &shown),
                    (
                        "why",
                        &WorkspaceError::NotUtf8(p.to_path_buf()).message(self.lang()),
                    ),
                ],
            ));
        }
        let fresh;
        let seen = match seen {
            Some(v) => v,
            None => {
                // place: local (a LocalPath: the workspace file on this disk)
                if path.symlink_metadata().is_ok() {
                    return Err(format!(
                        "{shown} exists; /ws save does not replace another file"
                    ));
                }
                // place: local (a LocalPath: the workspace file on this disk)
                // An absent file is a version too: one created meanwhile is refused.
                fresh = DiskVersion::of_local(local).map_err(|e| format!("{shown}: {e}"))?;
                &fresh
            }
        };
        // Roots are canonical; the file's folder is taken the same way, so roots inside it are
        // written relative even when it is reached through a link.
        let base = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            // place: local (a LocalPath: the workspace file on this disk)
            .and_then(|d| d.canonicalize().ok())
            .zip(path.file_name())
            .map_or_else(|| path.to_path_buf(), |(d, n)| d.join(n));
        let mut doc = Document::untitled();
        doc.buffer.insert_text(&self.workspace.to_toml(&base));
        // place: local (a LocalPath: the workspace file on this disk)
        doc.save_as_seen_local(local, seen)
            .map_err(|e| format!("{shown}: {e}"))?;
        // place: local (a LocalPath: the workspace file on this disk)
        let file = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        // place: local (a LocalPath: the workspace file on this disk)
        // What was just written is the version the next save onto this file may replace.
        // (A write landing between the save and this read would be taken as ours.)
        let version = DiskVersion::of_local(local).ok();
        self.workspace.set_file_with_version(file, version);
        self.remember_workspace();
        self.dirty = true;
        Ok(())
    }

    /// Puts the current workspace in front of the recent list and writes the list. The file
    /// is read again first, so workspaces another vr-ide recorded meanwhile are kept.
    pub fn remember_workspace(&mut self) {
        // No folder: nothing to come back to.
        if self.workspace.is_empty() {
            return;
        }
        // `App.workspace` is LOCAL's: a server folder never goes to the local list (AC-R20,
        // SEC-R27).
        // TOML cannot hold such a path: the entry would fail the whole list's write (or
        // come back as another, missing folder), so this workspace is not listed.
        if let Some(p) = self.workspace.non_utf8_root() {
            let msg = self.tf(
                "ws.recent_not_listed",
                &[(
                    "why",
                    &WorkspaceError::NotUtf8(p.to_path_buf()).message(self.lang()),
                )],
            );
            self.info(msg);
            return;
        }
        let entry = self.workspace.recent_entry();
        let Some(file) = self.recent_workspaces_file.clone() else {
            self.recent_workspaces.push(entry);
            return;
        };
        let (mut list, _) = vr_config::RecentWorkspaces::load(&file);
        list.push(entry);
        if let Err(e) = list.save(&file) {
            self.warn(self.tf(
                "ws.recent_write",
                &[("path", &file.display()), ("error", &e)],
            ));
        }
        self.recent_workspaces = list;
    }

    /// Brings the explorer, the folder watches, go to file and a shown search in step with
    /// the roots.
    pub(crate) fn roots_changed(&mut self) {
        // Folders of removed roots leave `expanded`, so their watches end here too.
        commands::explorer::sync_roots(self);
        self.sync_explorer_watches();
        if self.index_wanted || self.file_index.is_some() || self.index_rx.is_some() {
            // Dropping the receiver stops a build of the old roots.
            self.file_index = None;
            self.index_rx = None;
            self.start_index();
            if self.palette.is_some() {
                commands::palette::refresh_keeping_selection(self);
            }
        }
        commands::search::roots_changed(self);
        // Removed roots stop their git worker; new ones are discovered off the UI thread.
        crate::git::roots_changed(self);
        self.root_files.clear();
        // Branches and missing marks of new roots come with the next monitor sample.
        let paths = self.workspace.local_paths();
        self.root_info.retain(|i| paths.contains(&i.path));
        crate::ai::roots_changed(self);
        self.dirty = true;
    }

    fn switch_workspace(&mut self, ws: Workspace) {
        self.close_sessions();
        for i in (0..self.docs.len()).rev() {
            self.close_doc(i);
        }
        // Late answers are about files of the folder left: none lands in the new workspace.
        self.place_jobs.clear();
        self.workspace = ws;
        self.roots_changed();
        // Results of the old workspace that were not searched again over the new one.
        commands::search::clear_stale(self);
        self.sync_mode();
        self.remember_workspace();
    }

    /// Closes every terminal and AI session through their own close paths (process groups
    /// hung up off the UI thread; a session's account hold, change tracker and store go with
    /// it) and hides both panels. The AI picker is dropped too: it names a folder of the old
    /// workspace. The session store's next save holds none of them.
    pub(crate) fn close_sessions(&mut self) {
        // Hidden first: closing the last session of a shown panel would build the empty
        // state on the old folder.
        crate::ai::hide(self);
        for i in (0..self.ai.sessions.len()).rev() {
            crate::ai::close(self, i);
        }
        self.ai.picker = None;
        self.ai.active = 0;
        // The last one hides the panel.
        for i in (0..self.terminal.tabs.len()).rev() {
            commands::terminal::close_tab(self, i);
        }
    }

    /// Roots are not replaced while a project replace writes files: the tabs it hands
    /// buffers to would close under it.
    fn replace_allows_switch(&mut self, action: &str) -> bool {
        if commands::search::quit_block(self).is_none() {
            return true;
        }
        self.warn(self.tf("ws.replace_running", &[("action", &action)]));
        false
    }
}
