//! Git context in the editor (M7-4a; D297 "In the editor", "Multi-root"): gutter marks of the
//! active file against the index (unsaved text included), the branch and ahead/behind in the
//! status bar (with a "parent repo" label, D298) and the inline blame of the cursor line.
//!
//! Each workspace root gets its repo found off the UI thread ([`vr_git::Repo::discover`] runs
//! git); a root without git shows nothing. Every query goes to the repo's
//! [`vr_git::GitWorker`] and comes back through [`tick`], so the UI thread never waits for git
//! (AC-1, AC-16e). Results are bound to the repo they were asked of (a serial per repo) and to
//! the buffer version they describe (SEC-17): a reply from another repo or for older text is
//! never drawn as current.
//!
//! What changes git's answers: the buffer (debounced, [`DEBOUNCE`]), the file on disk (the
//! app's file watcher, [`on_fs_event`]) and `.git` itself — HEAD, the index, refs incl.
//! `refs/remotes` for ahead/behind — watched here by a watcher of its own so the explorer's
//! folder watches stay untouched. vr-git's reads never write under `.git` (SEC-8), so these
//! watches cannot loop.
//!
//! A git call that timed out or failed on i/o (a loaded host, a spawn refused, a dropped link)
//! is not taken as the answer: the discovery and the HEAD, ahead/behind, marks and inline blame
//! reads are tried again, [`RETRY_TRIES`] times at most, after [`RETRY_FIRST`] and twice as
//! long each time; a change of the input (a root, the text, `.git`) starts with fresh tries.
//!
//! The blame column (FR-27, D321) is toggled for the session and every tab. Its blame is read
//! when a file is first shown with the column on and again after each save (or a change of the
//! file or the repo); edits in between move each annotation with its line ([`remap`]), so
//! typing never runs git.
//!
//! One git per place (plan ssh-ws §1, row S6): `App.git` is LOCAL's and each SSH place has its
//! own [`GitState`] in [`crate::places::SshWorkspace::git`], bound to that place's link when
//! the place is live ([`sync_places`]) and dropped with the place. A state serves one place
//! ([`GitState::place`]): its roots, repos, marks and blame are that place's, so a path is
//! only ever looked up under its own place ([`shown_marks_at`], [`branch_at`]), and a git of an
//! SSH place without its server binding runs nothing (SEC-S1). The views (status bar, gutter,
//! inline blame, blame column) show the active document's place, else the active place.
//! `App.git` serves LOCAL only.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use vr_core::place::{At, PlaceId};
use vr_core::ropey::Rope;
use vr_core::{DiskStamp, Encoding, FsEvent, OwnWrites, WatchError, Watcher};
use vr_fs::{PlaceFs, PlaceWatch, WatchSet};
use vr_git::{
    AheadBehind, Blame, FileStatus, GitError, GitExec, GitWorker, Head, LineChange, Reply, Repo,
    Request, Status,
};

use crate::app::App;
use crate::ui::safe_text::sanitize;

/// Quiet time after an edit before the gutter (and the blame) are asked for again.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

/// How long the cursor rests on a line before its blame is shown (spec: ~300 ms).
pub const REST: Duration = Duration::from_millis(300);

/// Quiet time after file events before the explorer's git status is asked for again.
pub const STATUS_DEBOUNCE: Duration = Duration::from_millis(300);

/// Longest a tree that keeps changing (a build writing files) holds the status back.
const STATUS_MAX_WAIT: Duration = Duration::from_secs(2);

/// A git call that timed out or failed on i/o is tried again this many times at most.
pub(crate) const RETRY_TRIES: u32 = 3;

/// Wait before the first try again; each next one waits twice as long.
pub const RETRY_FIRST: Duration = Duration::from_secs(1);

/// Branch names longer than this are cut in the status bar (full / short form).
const BRANCH_FULL: usize = 32;
const BRANCH_SHORT: usize = 16;

/// A server host name longer than this is cut in the "no git" notice (SEC-R10).
const HOST_MAX: usize = 64;

/// Makes the exec of one repo (vr-git shuts an exec down with its repo, so each discovery gets
/// its own).
pub(crate) type ExecFactory = Arc<dyn Fn() -> Arc<dyn GitExec> + Send + Sync>;

/// Where git runs in an SSH workspace (AC-R12): every git command goes to the helper through
/// the exec, `.git` is watched through the place's own file system, and paths are the
/// server's.
struct ServerGit {
    /// Sanitized and cut (server text, SEC-R10).
    host: String,
    /// The server's home, for the "parent repo" label.
    home: PathBuf,
    exec: ExecFactory,
    /// The link this binding was made on: a place whose live link is another one is bound
    /// again ([`sync_places`]).
    remote: vr_remote::remote::Remote,
    /// The place's file system: its watches take only this place's paths (SEC-S1).
    fs: PlaceFs,
    /// The helper said in its hello that the host has no git: nothing is asked.
    no_git: bool,
}

/// The `.git` watches of an SSH place's git: the place's own watch set, which refuses a path
/// of any other place (SEC-S1). Git's paths are the place's by construction (its roots and
/// the repos found under them on the server), so each is named as an `At` of that place;
/// [`git_watcher`] makes one only from the file system of the git's own place. A place's
/// folder and document watches use the same adapter ([`crate::places::SshWorkspace::watch`]).
pub(crate) struct PlaceGitWatch(pub(crate) PlaceWatch);

impl PlaceGitWatch {
    fn at(&self, p: &Path) -> At {
        At::new(self.0.place(), p)
    }
}

impl WatchSet for PlaceGitWatch {
    fn watch(&mut self, p: &Path) -> Result<(), WatchError> {
        let at = self.at(p);
        self.0.watch(&at) // place: guarded (the place's PlaceWatch, its own paths only)
    }

    fn unwatch(&mut self, p: &Path) {
        let at = self.at(p);
        self.0.unwatch(&at);
    }

    fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError> {
        let at = self.at(dir);
        self.0.watch_dir(&at) // place: guarded (the place's PlaceWatch, its own paths only)
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        let at = self.at(dir);
        self.0.unwatch_dir(&at);
    }

    fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
        let mut failed = Vec::new();
        for d in dirs {
            let at = self.at(d);
            // place: guarded (the place's PlaceWatch, its own paths only)
            if let Err(e) = self.0.watch_dir(&at) {
                failed.push((d.clone(), e));
            }
        }
        failed
    }

    fn unwatch_dirs(&mut self, dirs: &[PathBuf]) {
        for d in dirs {
            self.unwatch_dir(d);
        }
    }

    fn own_writes(&self) -> OwnWrites {
        self.0.own_writes()
    }
}

/// A discovery result from its thread.
struct Discovered {
    root: PathBuf,
    generation: u64,
    repo: Option<Repo>,
    /// `~`-relative work tree when the repo was found above the root (D298).
    parent: Option<String>,
    /// git itself is missing on the machine that ran it.
    no_git: bool,
    /// git failed in a way a later try may not ([`retryable`]): look again.
    retry: bool,
    /// Whether `<root>/.git` is a folder, as the server sees it (remote only; a local window
    /// looks when the answer is taken).
    dot_git_dir: Option<bool>,
}

/// A running discovery thread. Its git runner lives on that thread, out of reach of
/// [`GitState::shutdown`], so shutdown finds the thread's children by its id and kills them.
struct Discovery {
    /// Linux thread id, set first thing on the thread (0 until then or when unknown).
    tid: Arc<AtomicI32>,
    handle: JoinHandle<()>,
    /// The exec of a remote discovery: shutdown ends its call on the server (no local child).
    exec: Option<Arc<dyn GitExec>>,
}

/// How long shutdown keeps killing the gits of discoveries that are still running.
const DISCOVERY_KILL_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
enum RootState {
    Discovering(u64),
    NoRepo,
    Repo { serial: u64, parent: Option<String> },
}

struct RootGit {
    path: PathBuf,
    state: RootState,
    /// Its unborn `.git` changed while a discovery ran: look again when it answers "none".
    look_again: bool,
    /// Discoveries tried again since the last answer that was not a [`retryable`] failure.
    tries: u32,
    /// When the next try is due.
    retry_at: Option<Instant>,
}

enum Pending {
    Head,
    AheadBehind,
    Marks(PathBuf, u64),
    Blame(PathBuf, u64),
    /// The blame column's read: the text it was asked for, its version and disk stamp.
    FileBlame(PathBuf, u64, Rope, Option<DiskStamp>),
    /// The explorer's per-file status of the repo's roots.
    Status,
}

/// A read that is tried again after a [`retryable`] failure: the repo serial, and for marks
/// and inline blame the path and buffer version asked about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ReadKey {
    Head(u64),
    AheadBehind(u64),
    Marks(u64, PathBuf, u64),
    Blame(u64, PathBuf, u64),
    Status(u64),
}

impl ReadKey {
    /// The key of an automatic read; the blame column reports its own failures.
    fn of(serial: u64, pending: &Pending) -> Option<ReadKey> {
        match pending {
            Pending::Head => Some(ReadKey::Head(serial)),
            Pending::AheadBehind => Some(ReadKey::AheadBehind(serial)),
            Pending::Marks(p, v) => Some(ReadKey::Marks(serial, p.clone(), *v)),
            Pending::Blame(p, v) => Some(ReadKey::Blame(serial, p.clone(), *v)),
            Pending::Status => Some(ReadKey::Status(serial)),
            Pending::FileBlame(..) => None,
        }
    }
}

/// Tries made of one read and when the next is due (`None`: asked, or no tries left).
struct Retry {
    tries: u32,
    due: Option<Instant>,
}

struct RepoEntry {
    /// Identity of this repo for the app's lifetime; results carry it.
    serial: u64,
    worker: GitWorker,
    /// Shares the worker's runner: `shutdown` on it is the worker's (tests check it).
    repo: Repo,
    git_dirs: Vec<PathBuf>,
    /// What this repo added to the git watcher, to take off again.
    flat_watches: Vec<PathBuf>,
    tree_watches: Vec<PathBuf>,
    head: Option<Head>,
    ahead: Option<AheadBehind>,
    pending: HashMap<u64, Pending>,
    status: StatusTrack,
}

/// The explorer's per-file status of one repo: asked when its roots are known, again after
/// file and `.git` events once the tree is quiet ([`STATUS_DEBOUNCE`]).
#[derive(Default)]
struct StatusTrack {
    /// The answer drawn; `None` until one arrives.
    shown: Option<Status>,
    /// The request whose answer is drawn: an older answer never replaces it.
    shown_id: u64,
    /// The folders of the last request (the repo's roots); other roots ask at once.
    asked: Option<Vec<PathBuf>>,
    /// Changes seen since the last request (file events, `.git` events, a due retry).
    events: u64,
    /// `events` as the last tick saw it, and since when no new change came.
    seen: u64,
    quiet_since: Option<Instant>,
    /// The first change not asked about yet.
    dirty_since: Option<Instant>,
}

impl StatusTrack {
    fn changed(&mut self) {
        self.events += 1;
    }

    /// Draws the answer of request `id` (`None`: nothing to draw); an answer older than the
    /// one drawn is dropped. A truncated answer is incomplete, so it is never drawn as "no
    /// changes": the last answer stays. Returns whether it was taken.
    fn take(&mut self, id: u64, status: Option<Status>) -> bool {
        if id < self.shown_id || status.as_ref().is_some_and(Status::truncated) {
            return false;
        }
        self.shown = status;
        self.shown_id = id;
        true
    }
}

/// Gutter marks of one file.
struct MarkSet {
    serial: u64,
    version: u64,
    /// False once the file or the repo changed after they were computed: still drawn (they
    /// are replaced shortly), not current.
    fresh: bool,
    changes: Vec<LineChange>,
}

struct BlameSet {
    serial: u64,
    path: PathBuf,
    version: u64,
    blame: Option<Blame>,
}

/// What the blame column shows on one line of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ann {
    /// Index into [`FileBlame::labels`].
    Commit(u32),
    /// Added or changed since HEAD (in git's answer or by an edit since).
    Uncommitted,
    /// The empty line after a final line break: nothing to annotate.
    Blank,
}

/// Author and date of a commit, sanitized (SEC-15) when the answer arrived.
struct Label {
    author: String,
    date: String,
}

/// The blame column of one document: one [`Ann`] per line of `rope`, the text at `version`.
struct FileBlame {
    serial: u64,
    rope: Rope,
    version: u64,
    lines: Vec<Ann>,
    labels: Vec<Label>,
    /// The document's disk stamp when the blame was asked for; a save changes it.
    stamp: Option<DiskStamp>,
    /// The file or the repo changed since: still drawn, asked again.
    stale: bool,
}

/// Column widths: author and date, or a short author and the date.
const BLAME_FULL: u16 = 24;
const BLAME_COMPACT: u16 = 18;
/// Text cells the editor keeps beside each column width; below them the column shrinks, then
/// hides (AC-B4).
const BLAME_FULL_MIN_TEXT: u16 = 48;
const BLAME_COMPACT_MIN_TEXT: u16 = 32;
/// The other lines of a run from the same commit.
pub const BLAME_CONTINUATION: &str = "┊";
/// Changed lines around an edit are matched one by one up to this many lines; a larger edit
/// marks its lines not committed.
const REMAP_MAX_LINES: usize = 20_000;

/// The shown inline blame and what it belongs to.
struct Inline {
    path: PathBuf,
    version: u64,
    line: usize,
    text: String,
}

/// What [`schedule`] saw last of the active document.
#[derive(Default)]
struct Track {
    /// Path and buffer version, and since when (`None`: ask at once, a newly shown file).
    key: Option<(PathBuf, u64)>,
    since: Option<Instant>,
    /// Path, version and cursor line, and since when it rests.
    cursor: Option<(PathBuf, u64, usize)>,
    cursor_since: Option<Instant>,
}

/// The status bar's git text in two lengths; [`crate::ui::status_bar`] picks what fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLabel {
    pub full: String,
    pub short: String,
}

pub struct GitState {
    /// The place this git serves: its roots, repos, marks and blame are that place's. LOCAL
    /// for `App.git` (the old remote window's place while it runs, B5) and for an SSH place's
    /// git that is not bound yet; an SSH place's id once [`sync_places`] bound it to its link.
    place: PlaceId,
    started: bool,
    /// Limits and environment of the git runner (tests point it at a hermetic home).
    pub options: vr_git::Options,
    /// [`DEBOUNCE`] and [`REST`]; tests set their own.
    pub debounce: Duration,
    pub rest: Duration,
    /// [`STATUS_DEBOUNCE`]; tests set their own.
    pub status_debounce: Duration,
    /// [`RETRY_FIRST`]; tests set their own.
    pub retry: Duration,
    /// Wall clock for "3 days ago" (Unix seconds); `None` = now. Tests fix it.
    pub now_secs: Option<i64>,
    roots: Vec<RootGit>,
    repos: Vec<RepoEntry>,
    next_serial: u64,
    next_generation: u64,
    tx: Sender<Discovered>,
    rx: Receiver<Discovered>,
    discoveries: Vec<Discovery>,
    /// Roots whose own `.git` folder git does not take (yet): `git init` / `git clone` still
    /// filling it. Root and its `.git`, watched flat; a change there looks again.
    unborn_git: Vec<(PathBuf, PathBuf)>,
    /// Set by shutdown: a discovery thread that has not run git yet does not start it.
    closed: Arc<AtomicBool>,
    watcher: Option<Box<dyn WatchSet>>,
    fs_rx: Option<Receiver<FsEvent>>,
    marks: HashMap<PathBuf, MarkSet>,
    asked_marks: HashMap<PathBuf, (u64, u64)>,
    asked_blame: Option<(u64, PathBuf, u64)>,
    /// Reads that failed in a [`retryable`] way and are tried again.
    retries: HashMap<ReadKey, Retry>,
    blame: Option<BlameSet>,
    inline: Option<Inline>,
    track: Track,
    sent: u64,
    /// Status requests sent so far (tests check the debounce).
    status_sent: u64,
    /// The blame column is on (FR-27): for the session, every editor tab.
    annotations: bool,
    file_blames: HashMap<PathBuf, FileBlame>,
    /// What the column last asked for per file: repo serial, disk stamp and request id (0:
    /// nothing sent, the reason was said instead). Only the answer to that request is kept.
    asked_file_blame: HashMap<PathBuf, (u64, Option<DiskStamp>, u64)>,
    /// Notices already given since the column was turned on (path, reason): once each.
    blame_noticed: HashSet<(PathBuf, &'static str)>,
    /// Language of the notices this state words itself; set by [`tick`] and the toggle.
    lang: crate::i18n::Lang,
    file_blame_sent: u64,
    /// Info notices for the notice line, taken by tick.
    infos: Vec<String>,
    /// Messages for the notice line (a `.git` folder that cannot be watched), taken by tick.
    warnings: Vec<String>,
    /// Set once this git is bound to an SSH place of its own; unset only with the whole state
    /// (the place going or dropping its link).
    server: Option<ServerGit>,
    /// The "git not found on the host" notice was given (once per place).
    no_git_noticed: bool,
    /// Repos (by workdir) whose `.git` outside the place's folders was already named
    /// (`git.parent_not_watched`): once per place and repo, carried to the place's git made
    /// again on a reconnect ([`sync_places`]).
    parent_noticed: HashSet<PathBuf>,
    /// Counts what may have changed a work tree's status: file events under a repo, `.git`
    /// changes and discoveries. The changes list refreshes when it moves.
    changes: u64,
    /// Tests: the exec a remote window uses instead of `Remote::git_exec`.
    #[cfg(test)]
    pub(crate) test_exec: Option<ExecFactory>,
}

impl Default for GitState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        GitState {
            place: PlaceId::LOCAL,
            started: false,
            options: vr_git::Options::default(),
            debounce: DEBOUNCE,
            rest: REST,
            status_debounce: STATUS_DEBOUNCE,
            retry: RETRY_FIRST,
            now_secs: None,
            roots: Vec::new(),
            repos: Vec::new(),
            next_serial: 0,
            next_generation: 0,
            tx,
            rx,
            discoveries: Vec::new(),
            unborn_git: Vec::new(),
            closed: Arc::new(AtomicBool::new(false)),
            watcher: None,
            fs_rx: None,
            marks: HashMap::new(),
            asked_marks: HashMap::new(),
            asked_blame: None,
            retries: HashMap::new(),
            blame: None,
            inline: None,
            track: Track::default(),
            sent: 0,
            status_sent: 0,
            annotations: false,
            file_blames: HashMap::new(),
            asked_file_blame: HashMap::new(),
            blame_noticed: HashSet::new(),
            lang: crate::i18n::Lang::default(),
            file_blame_sent: 0,
            infos: Vec::new(),
            warnings: Vec::new(),
            server: None,
            no_git_noticed: false,
            parent_noticed: HashSet::new(),
            changes: 0,
            #[cfg(test)]
            test_exec: None,
        }
    }
}

impl GitState {
    /// See the `changes` field: a number that moves whenever a status may have changed.
    pub fn change_count(&self) -> u64 {
        self.changes
    }

    /// The place this git serves.
    pub fn place(&self) -> PlaceId {
        self.place
    }

    /// The repo of the root holding `path` (roots never nest, so the first match is it).
    fn serial_for(&self, path: &Path) -> Option<u64> {
        let root = self.roots.iter().find(|r| path.starts_with(&r.path))?;
        match root.state {
            RootState::Repo { serial, .. } => Some(serial),
            _ => None,
        }
    }

    fn root_state(&self, path: &Path) -> Option<&RootState> {
        self.roots
            .iter()
            .find(|r| path.starts_with(&r.path))
            .map(|r| &r.state)
    }

    fn entry(&self, serial: u64) -> Option<&RepoEntry> {
        self.repos.iter().find(|e| e.serial == serial)
    }

    fn entry_mut(&mut self, serial: u64) -> Option<&mut RepoEntry> {
        self.repos.iter_mut().find(|e| e.serial == serial)
    }

    /// Sends `req` to repo `serial`'s worker; the request id, `None` without that repo.
    fn request(&mut self, serial: u64, req: Request, pending: Pending) -> Option<u64> {
        let e = self.entry_mut(serial)?;
        let id = e.worker.request(req);
        e.pending.insert(id, pending);
        self.sent += 1;
        Some(id)
    }

    /// Current gutter marks of `path`: the version of the text they describe and the marks.
    /// `None` until they arrive, after a change made them stale, or without a repo.
    pub fn marks_for(&self, path: &Path) -> Option<(u64, &[LineChange])> {
        let m = self.marks.get(path)?;
        (m.fresh && Some(m.serial) == self.serial_for(path)).then_some((m.version, &m.changes))
    }

    /// Marks to draw for `path`: the latest of its repo, also while a newer answer is on its
    /// way (no flicker while typing).
    pub fn shown_marks(&self, path: &Path) -> Option<&[LineChange]> {
        let m = self.marks.get(path)?;
        (Some(m.serial) == self.serial_for(path)).then_some(m.changes.as_slice())
    }

    /// A root's discovery is still running.
    pub fn discovering(&self) -> bool {
        self.roots
            .iter()
            .any(|r| matches!(r.state, RootState::Discovering(_)))
    }

    /// Repos with a running worker.
    pub fn repo_count(&self) -> usize {
        self.repos.len()
    }

    /// Requests sent to the workers so far (tests check the debounce).
    pub fn requests_sent(&self) -> u64 {
        self.sent
    }

    /// Blame column reads sent so far (tests check that edits do not ask again).
    pub fn file_blame_requests(&self) -> u64 {
        self.file_blame_sent
    }

    /// The `.git` folders watched for roots without a repo yet (tests).
    #[cfg(test)]
    pub(crate) fn unborn_watched(&self) -> Vec<PathBuf> {
        self.unborn_git.iter().map(|(_, d)| d.clone()).collect()
    }

    /// The `.git` paths the repos' watches hold (tests).
    #[cfg(test)]
    pub(crate) fn watched_git_paths(&self) -> Vec<PathBuf> {
        self.repos
            .iter()
            .flat_map(|e| e.flat_watches.iter().chain(&e.tree_watches).cloned())
            .collect()
    }

    /// The column holds an answer for `path` (tests).
    #[cfg(test)]
    pub(crate) fn has_file_blame(&self, path: &Path) -> bool {
        self.file_blames.contains_key(path)
    }

    /// Blame column reads not answered yet (tests).
    #[cfg(test)]
    pub(crate) fn file_blames_pending(&self) -> usize {
        self.repos
            .iter()
            .flat_map(|e| e.pending.values())
            .filter(|p| matches!(p, Pending::FileBlame(..)))
            .count()
    }

    /// The repo of root `root`, for reads only: it shares the worker's runner, so removing the
    /// root, replacing the workspace or exiting kills whatever it runs.
    pub fn repo_of_root(&self, root: &Path) -> Option<Repo> {
        let r = self.roots.iter().find(|r| r.path == root)?;
        match r.state {
            RootState::Repo { serial, .. } => self.entry(serial).map(|e| e.repo.clone()),
            _ => None,
        }
    }

    /// The checked-out branch of root `root`'s repo (a short hash when HEAD is detached),
    /// sanitized, once vr-git read it; the welcome screen shows it. The repo is the one
    /// vr-git discovered (SEC-6 boundaries and owner checks), so the welcome and the status
    /// bar never disagree.
    pub fn branch_of_root(&self, root: &Path) -> Option<String> {
        let r = self.roots.iter().find(|r| r.path == root)?;
        let RootState::Repo { serial, .. } = &r.state else {
            return None;
        };
        Some(match self.entry(*serial)?.head.as_ref()? {
            Head::Branch { name, .. } => sanitize(name),
            Head::Detached { short, .. } => sanitize(short),
        })
    }

    /// The blame of the active document's current text has arrived (as of the last tick).
    pub fn blame_ready(&self) -> bool {
        let (Some((path, version)), Some(b)) = (&self.track.key, &self.blame) else {
            return false;
        };
        b.path == *path && b.version == *version && Some(b.serial) == self.serial_for(path)
    }

    /// Kills every running git and stops every worker and watch (exit, workspace closed).
    pub fn shutdown(&mut self) {
        for e in &self.repos {
            e.worker.shutdown();
        }
        self.closed.store(true, Ordering::SeqCst);
        // Threads already running keep the old flag; a later start gets a fresh one.
        self.closed = Arc::new(AtomicBool::new(false));
        kill_discoveries(std::mem::take(&mut self.discoveries));
        self.repos.clear();
        self.roots.clear();
        self.watcher = None;
        self.unborn_git.clear();
        self.fs_rx = None;
        self.marks.clear();
        self.asked_marks.clear();
        self.asked_blame = None;
        self.retries.clear();
        self.blame = None;
        self.inline = None;
        self.file_blames.clear();
        self.asked_file_blame.clear();
        self.started = false;
    }

    /// Forgets what was asked of repo `serial` (it changed): the next tick asks again.
    fn forget_repo(&mut self, serial: u64) {
        self.asked_marks.retain(|_, (s, _)| *s != serial);
        if self
            .asked_blame
            .as_ref()
            .is_some_and(|(s, ..)| *s == serial)
        {
            self.asked_blame = None;
        }
        for m in self.marks.values_mut().filter(|m| m.serial == serial) {
            m.fresh = false;
        }
        self.asked_file_blame.retain(|_, (s, ..)| *s != serial);
        for b in self.file_blames.values_mut().filter(|b| b.serial == serial) {
            b.stale = true;
        }
        self.drop_text_retries(|s, _| s == serial);
    }

    /// Drops the marks and inline-blame tries `hit(serial, path)` picks: what they read
    /// changed, so the next read of it starts with all its tries.
    fn drop_text_retries(&mut self, hit: impl Fn(u64, &Path) -> bool) {
        self.retries.retain(|k, _| match k {
            ReadKey::Marks(s, p, _) | ReadKey::Blame(s, p, _) => !hit(*s, p),
            ReadKey::Head(_) | ReadKey::AheadBehind(_) | ReadKey::Status(_) => true,
        });
    }

    /// A document on `path` was opened or closed: a new document starts at version 0 again,
    /// so nothing asked or answered for an earlier one may stand for it (the file may have
    /// changed while no tab and no watch had it).
    pub fn forget_doc(&mut self, path: &Path) {
        self.asked_marks.remove(path);
        self.marks.remove(path);
        if self.asked_blame.as_ref().is_some_and(|(_, p, _)| p == path) {
            self.asked_blame = None;
        }
        if self.blame.as_ref().is_some_and(|b| b.path == path) {
            self.blame = None;
        }
        if self.inline.as_ref().is_some_and(|i| i.path == path) {
            self.inline = None;
        }
        self.file_blames.remove(path);
        self.asked_file_blame.remove(path);
        self.drop_text_retries(|_, p| p == path);
        // Answers still on their way describe the earlier document: never kept.
        for e in &mut self.repos {
            e.pending.retain(|id, p| {
                let theirs = matches!(p, Pending::FileBlame(q, ..) if q == path);
                if theirs {
                    e.worker.cancel_file_blame(*id);
                }
                !theirs
            });
        }
    }

    /// Forgets what was asked about `path` (the file changed on disk).
    fn forget_path(&mut self, path: &Path) {
        self.asked_marks.remove(path);
        self.asked_file_blame.remove(path);
        if let Some(b) = self.file_blames.get_mut(path) {
            b.stale = true;
        }
        if self.asked_blame.as_ref().is_some_and(|(_, p, _)| p == path) {
            self.asked_blame = None;
        }
        if let Some(m) = self.marks.get_mut(path) {
            m.fresh = false;
        }
        self.drop_text_retries(|_, p| p == path);
    }
}

impl Drop for GitState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---- roots and discovery ------------------------------------------------------------------

/// Starts git for the workspace roots (main calls it after the first frame, AC-1).
pub fn start(app: &mut App) {
    app.git.started = true;
    roots_changed(app);
}

/// The server binding of SSH place `id`'s git: its helper's exec (`test` in tests), its
/// place's file system and what its hello said.
fn server_git(
    remote: &vr_remote::remote::Remote,
    fs: PlaceFs,
    test: Option<ExecFactory>,
) -> ServerGit {
    let info = remote.info();
    let from = remote.clone();
    let exec: ExecFactory = match test {
        Some(f) => f,
        None => Arc::new(move || from.git_exec()),
    };
    ServerGit {
        host: cut(&sanitize(&info.host), HOST_MAX),
        home: info.home.clone(),
        exec,
        remote: remote.clone(),
        fs,
        no_git: info.git.is_none(),
    }
}

/// Whether `a` and `b` are the same link (clones of one connection). A `Remote` is one shared
/// state per connection and its host facts live in it, so the two share them exactly when
/// they are the same connection; the binding holds its clone, so the address is never reused
/// while it is compared.
fn same_link(a: &vr_remote::remote::Remote, b: &vr_remote::remote::Remote) -> bool {
    std::ptr::eq(a.info(), b.info())
}

/// The exec tests put in place of the helper's.
fn test_exec_of(git: &GitState) -> Option<ExecFactory> {
    #[cfg(test)]
    {
        git.test_exec.clone()
    }
    #[cfg(not(test))]
    {
        let _ = git;
        None
    }
}

/// Keeps each SSH place's own git in step with the place (`App.git` is LOCAL's): bound to the place's link once it is live, started on
/// the place's folders and following them; a place that lost its link has its git dropped
/// (every worker, discovery and watch ends) and bound again when it is live again. A place
/// that goes takes its git with it ([`GitState`]'s drop shuts it down). A place whose live
/// link was replaced between two ticks (a reconnect never seen disconnected) is bound again
/// to the new link: the old binding's workers, discoveries and watches end with it.
fn sync_places(app: &mut App) {
    let ids: Vec<PlaceId> = app.places.all().iter().map(|s| s.id()).collect();
    for id in ids {
        let Some(s) = app.places.ssh_mut(id) else {
            continue;
        };
        let live = s.live().map(|l| (l.remote.clone(), l.fs.clone()));
        let on_live_link = match (&s.git.server, &live) {
            (Some(g), Some((remote, _))) => same_link(&g.remote, remote),
            _ => true,
        };
        // A binding on a link the place no longer has counts as none: it is made again below.
        let bound = s.git.place == id && on_live_link;
        match (bound, live) {
            (false, Some((remote, fs))) => {
                let server = server_git(&remote, fs, test_exec_of(&s.git));
                let mut git = settings_of(&app.git);
                git.place = id;
                git.started = true;
                git.server = Some(server);
                if git.server.as_ref().is_some_and(|s| s.no_git) {
                    notice_no_git(&mut git);
                }
                if let Some(s) = app.places.ssh_mut(id) {
                    carry_test_exec(&s.git, &mut git);
                    git.parent_noticed = std::mem::take(&mut s.git.parent_noticed);
                    s.git = git;
                }
                app.dirty = true;
            }
            (true, None) => {
                let mut git = GitState::default();
                carry_test_exec(&s.git, &mut git);
                git.parent_noticed = std::mem::take(&mut s.git.parent_noticed);
                s.git = git;
                app.dirty = true;
                continue;
            }
            _ => {}
        }
        let Some(s) = app.places.ssh(id) else {
            continue;
        };
        if s.git.place != id {
            continue;
        }
        // place: own-place (the folders of the place's own git)
        let paths = s.ws.on(id);
        if s.git.roots.iter().map(|r| &r.path).ne(paths.iter()) {
            with_git(app, id, |app, git| set_roots(app, git, paths));
        }
    }
}

/// Tests: the exec `from` was given goes on to `to` (a place's git made again).
fn carry_test_exec(from: &GitState, to: &mut GitState) {
    #[cfg(test)]
    {
        to.test_exec = from.test_exec.clone();
    }
    #[cfg(not(test))]
    {
        let _ = (from, to);
    }
}

/// A fresh state with `from`'s settings: limits and environment, timings, the blame column
/// and the language (an SSH place's git shows what LOCAL's does).
fn settings_of(from: &GitState) -> GitState {
    let mut git = GitState::default();
    git.options = from.options.clone();
    git.debounce = from.debounce;
    git.rest = from.rest;
    git.status_debounce = from.status_debounce;
    git.retry = from.retry;
    git.now_secs = from.now_secs;
    git.annotations = from.annotations;
    git.lang = from.lang;
    git
}

/// The git of `place`: LOCAL's is `App.git`, an SSH place's is its own once bound to its link
/// (`None` before, or for a place not in the window). While the old remote window runs, its
/// place's git is `App.git` and LOCAL has none (B5).
pub fn git_of(app: &App, place: PlaceId) -> Option<&GitState> {
    if app.git.place == place {
        return Some(&app.git);
    }
    if place.is_local() {
        return None;
    }
    let git = &app.places.ssh(place)?.git;
    (git.place == place).then_some(git)
}

fn git_of_mut(app: &mut App, place: PlaceId) -> Option<&mut GitState> {
    if app.git.place == place {
        return Some(&mut app.git);
    }
    if place.is_local() {
        return None;
    }
    let git = &mut app.places.ssh_mut(place)?.git;
    (git.place == place).then_some(git)
}

/// Runs `f` on the git of `place` with the rest of the app at hand (the state is taken out
/// for the call and put back; when the place went meanwhile, it is dropped and so shut down).
fn with_git<R>(
    app: &mut App,
    place: PlaceId,
    f: impl FnOnce(&mut App, &mut GitState) -> R,
) -> Option<R> {
    if app.git.place == place {
        let mut git = std::mem::take(&mut app.git);
        let r = f(app, &mut git);
        app.git = git;
        return Some(r);
    }
    if place.is_local() {
        return None;
    }
    let slot = app.places.ssh_mut(place)?;
    if slot.git.place != place {
        return None;
    }
    let mut git = std::mem::take(&mut slot.git);
    let r = f(app, &mut git);
    if let Some(s) = app.places.ssh_mut(place) {
        s.git = git;
    }
    Some(r)
}

/// The places with a git: `App.git`'s first, then each bound SSH place's.
pub(crate) fn git_places(app: &App) -> Vec<PlaceId> {
    std::iter::once(app.git.place)
        .chain(
            app.places
                .all()
                .iter()
                .filter(|s| s.git.place == s.id() && s.id() != app.git.place)
                .map(|s| s.id()),
        )
        .collect()
}

/// Whether SSH place `id` has a git bound to its link (tests).
#[cfg(test)]
pub(crate) fn place_bound(app: &App, id: PlaceId) -> bool {
    app.places
        .ssh(id)
        .is_some_and(|s| s.git.place == id && s.git.server.is_some())
}

/// Whether a git serving `place` without a server binding starts a discovery of `root`
/// (tests of the guard in [`discover`]).
#[cfg(test)]
pub(crate) fn discovery_starts(place: PlaceId, root: &Path) -> bool {
    let mut git = GitState::default();
    git.place = place;
    git.started = true;
    let started = matches!(discover(&mut git, root), RootState::Discovering(_));
    git.shutdown();
    started
}

/// Whether a git serving `place`, bound to `remote` with the file system `fs`, gets its `.git`
/// watcher (tests of the place check in [`git_watcher`]).
#[cfg(test)]
pub(crate) fn watcher_made(
    place: PlaceId,
    remote: &vr_remote::remote::Remote,
    fs: PlaceFs,
) -> bool {
    let mut git = GitState::default();
    git.place = place;
    git.server = Some(server_git(remote, fs, None));
    let made = git_watcher(&mut git).is_some();
    git.shutdown();
    made
}

/// The place git's views show: the active place.
fn shown_place(app: &App) -> PlaceId {
    app.active_place()
}

/// The place of the active tab's document; `None` without a document.
fn active_doc_place(app: &App) -> Option<PlaceId> {
    app.active_doc()?;
    app.views.get(app.active).map(|v| v.place)
}

/// The active document when it is a text file of `place` (git of another place never reads it).
fn active_doc_in(app: &App, place: PlaceId) -> Option<&vr_core::Document> {
    let doc = app.docs.get(app.active)?;
    let ours = active_doc_place(app)? == place && !crate::media::is(app, app.active);
    ours.then_some(doc)
}

/// Whether a document of `place` is open on `path`.
fn open_in(app: &App, place: PlaceId, path: &Path) -> bool {
    app.docs
        .iter()
        .zip(&app.views)
        .any(|(d, v)| v.place == place && d.path.as_deref() == Some(path))
}

/// The "git not found on the host" notice of a remote place, once per place.
fn notice_no_git(git: &mut GitState) {
    let Some(s) = &git.server else {
        return;
    };
    if !git.no_git_noticed {
        git.no_git_noticed = true;
        git.warnings.push(no_git_notice(git.lang, &s.host));
    }
}

/// "git was not found on <host>"; the host is server text, sanitized and cut here.
pub fn no_git_notice(lang: crate::i18n::Lang, host: &str) -> String {
    let host = cut(&sanitize(host), HOST_MAX);
    crate::i18n::tf(lang, "git.no_git_host", &[("host", &host)])
}

/// Brings the per-root repos in step with the workspace: new roots are discovered off the UI
/// thread, removed ones end their worker (when no other root uses the repo).
pub fn roots_changed(app: &mut App) {
    if !app.git.started {
        return;
    }
    // `App.workspace` holds the roots of `App.git`'s place (LOCAL's); an SSH place's git
    // follows the place's own folders ([`sync_places`]).
    let paths = app.workspace.local_paths();
    let place = app.git.place;
    with_git(app, place, |app, git| set_roots(app, git, paths));
}

/// Brings `git`'s roots in step with `paths`, the folders of its place.
fn set_roots(app: &mut App, git: &mut GitState, paths: Vec<PathBuf>) {
    if !git.started {
        return;
    }
    let before: Vec<PathBuf> = git.roots.iter().map(|r| r.path.clone()).collect();
    let mut old = std::mem::take(&mut git.roots);
    for p in paths {
        if let Some(i) = old.iter().position(|r| r.path == p) {
            git.roots.push(old.remove(i));
            continue;
        }
        let state = discover(git, &p);
        git.roots.push(RootGit {
            path: p,
            state,
            look_again: false,
            tries: 0,
            retry_at: None,
        });
    }
    for r in &old {
        unwatch_unborn(git, &r.path);
    }
    drop_unused_repos(git);
    // A server place's watches can name only paths below its folders: a kept repo whose
    // `.git` a new folder now holds is watched, one whose folder went is unwatched.
    if git.server.is_some() && git.roots.iter().map(|r| &r.path).ne(before.iter()) {
        let mut repos = std::mem::take(&mut git.repos);
        for e in &mut repos {
            watch_repo(git, e, Some(before.as_slice()));
        }
        git.repos = repos;
    }
    app.dirty = true;
}

/// Starts finding the repo of `root` (a new generation: an older answer is ignored).
fn discover(git: &mut GitState, root: &Path) -> RootState {
    git.next_generation += 1;
    let generation = git.next_generation;
    if git.server.as_ref().is_some_and(|s| s.no_git) {
        return RootState::NoRepo;
    }
    // Only LOCAL's git runs git on this machine: a git of an SSH place runs nothing until it
    // is bound to its server (SEC-S1), whatever its paths name on this disk.
    if git.server.is_none() && !git.place.is_local() {
        return RootState::NoRepo;
    }
    if spawn_discovery(git, root, generation) {
        RootState::Discovering(generation)
    } else {
        RootState::NoRepo
    }
}

fn spawn_discovery(git: &mut GitState, root: &Path, generation: u64) -> bool {
    git.discoveries.retain(|d| !d.handle.is_finished());
    let (tx, mut opts, root) = (git.tx.clone(), git.options.clone(), root.to_path_buf());
    // A remote window runs every git and probe of this repo on the server.
    let exec = git.server.as_ref().map(|s| (s.exec)());
    let home = git.server.as_ref().map(|s| s.home.clone());
    if exec.is_some() {
        opts.exec = exec.clone();
    }
    let tid = Arc::new(AtomicI32::new(0));
    let (my_tid, closed) = (tid.clone(), git.closed.clone());
    let spawned = std::thread::Builder::new()
        .name("vr-git-discover".into())
        .spawn(move || {
            my_tid.store(current_tid(), Ordering::SeqCst);
            if closed.load(Ordering::SeqCst) {
                return;
            }
            let remote = opts.exec.clone().filter(|_| home.is_some());
            // A timeout or an i/o failure (of git or of a lookup of the root on the server) is
            // looked at again ([`retryable`]); other errors (a refused repo, git failing on it)
            // mean "no repo": nothing is shown.
            // place: guarded (an SSH place's git runs on its server via opts.exec; `discover`
            // starts none for an SSH place's git without its server binding)
            let (repo, no_git, retry) = match Repo::discover_with(&root, opts) {
                Ok(repo) => (repo, false, false),
                Err(GitError::GitNotFound) => (None, true, false),
                Err(e) => (None, false, retryable(&e)),
            };
            let parent = repo
                .as_ref()
                .filter(|r| r.is_parent_repo())
                .map(|r| match &home {
                    Some(h) => home_relative_to(r.workdir(), Some(h)),
                    None => home_relative(r.workdir()),
                });
            // Asked here, off the UI thread: on the server it is a round trip.
            let (dot_git_dir, retry) = match (&remote, &repo) {
                (Some(exec), None) if !no_git => match exec.probe(&[&root.join(".git")]) {
                    Ok(found) => (
                        Some(
                            found
                                .first()
                                .is_some_and(|p| p.as_ref().is_some_and(|p| p.is_dir)),
                        ),
                        retry,
                    ),
                    // A probe that could not be made says nothing about `.git`: look again.
                    Err(e) => (Some(false), retry || retryable(&e)),
                },
                (Some(_), _) => (Some(false), retry),
                (None, _) => (None, retry),
            };
            let _ = tx.send(Discovered {
                root,
                generation,
                repo,
                parent,
                no_git,
                retry,
                dot_git_dir,
            });
        });
    match spawned {
        Ok(handle) => {
            git.discoveries.push(Discovery { tid, handle, exec });
            true
        }
        Err(_) => false,
    }
}

/// The calling thread's kernel id (Linux); 0 elsewhere.
fn current_tid() -> i32 {
    // place: local-state (this process's /proc)
    std::fs::read_link("/proc/thread-self")
        .ok()
        .and_then(|l| l.file_name()?.to_str()?.parse().ok())
        .unwrap_or(0)
}

/// Kills the gits that the still running discovery threads started, with their process
/// groups (the runner makes each git a session leader), until the threads end or
/// [`DISCOVERY_KILL_WAIT`] passes. A thread's children are listed by the kernel per thread
/// (`/proc/self/task/<tid>/children`), so only gits of these threads are hit.
fn kill_discoveries(mut running: Vec<Discovery>) {
    let end = Instant::now() + DISCOVERY_KILL_WAIT;
    // A remote discovery's git runs on the server: its exec cancels the call.
    for d in running.iter().filter(|d| !d.handle.is_finished()) {
        if let Some(exec) = &d.exec {
            exec.shutdown();
        }
    }
    loop {
        running.retain(|d| !d.handle.is_finished());
        if running.is_empty() || Instant::now() >= end {
            return;
        }
        for d in &running {
            let tid = d.tid.load(Ordering::SeqCst);
            if tid > 0 {
                kill_children_of_thread(tid);
            }
        }
        // A killed git ends its runner call at once; the thread then returns.
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn kill_children_of_thread(tid: i32) {
    use rustix::process::{Pid, Signal, getpgid, kill_process, kill_process_group};
    // place: local-state (this process's /proc)
    let Ok(list) = std::fs::read_to_string(format!("/proc/self/task/{tid}/children")) else {
        return;
    };
    for pid in list
        .split_whitespace()
        .filter_map(|s| s.parse::<i32>().ok())
        .filter_map(Pid::from_raw)
    {
        if getpgid(Some(pid)).is_ok_and(|g| g == pid) {
            let _ = kill_process_group(pid, Signal::KILL);
        } else {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

/// `path` with the home folder written `~`, sanitized for display.
pub(crate) fn home_relative(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home_relative_to(path, home.as_deref())
}

/// `path` with `home` written `~`, sanitized for display (a remote window passes the
/// server's home).
pub(crate) fn home_relative_to(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    sanitize(&shown)
}

fn drop_unused_repos(git: &mut GitState) {
    let used: Vec<u64> = git
        .roots
        .iter()
        .filter_map(|r| match r.state {
            RootState::Repo { serial, .. } => Some(serial),
            _ => None,
        })
        .collect();
    let (keep, gone): (Vec<RepoEntry>, Vec<RepoEntry>) = std::mem::take(&mut git.repos)
        .into_iter()
        .partition(|e| used.contains(&e.serial));
    git.repos = keep;
    for e in gone {
        e.worker.shutdown();
        if let Some(w) = &mut git.watcher {
            for d in &e.flat_watches {
                w.unwatch_dir(d);
            }
            for d in &e.tree_watches {
                w.unwatch(d);
            }
        }
        git.marks.retain(|_, m| m.serial != e.serial);
        git.forget_repo(e.serial);
    }
}

fn drain_discovered(app: &mut App, git: &mut GitState, now: Instant) {
    let found: Vec<Discovered> = git.rx.try_iter().collect();
    if !found.is_empty() {
        git.changes += 1;
    }
    for d in found {
        let Some(i) = git
            .roots
            .iter()
            .position(|r| r.path == d.root && r.state == RootState::Discovering(d.generation))
        else {
            // The root was removed (or re-added) meanwhile: nothing runs on this repo yet.
            continue;
        };
        let look_again = std::mem::take(&mut git.roots[i].look_again);
        if d.no_git && git.server.is_some() {
            git.roots[i].state = RootState::NoRepo;
            notice_no_git(git);
            continue;
        }
        let Some(repo) = d.repo else {
            let next = git.roots[i].tries + 1;
            let delay = retry_delay(git.retry, next);
            let r = &mut git.roots[i];
            if d.retry && !look_again && next <= RETRY_TRIES {
                r.tries = next;
                r.retry_at = Some(now + delay);
            } else if !d.retry {
                r.tries = 0;
            }
            git.roots[i].state = if look_again {
                discover(git, &d.root)
            } else {
                RootState::NoRepo
            };
            watch_unborn(git, &d.root, d.dot_git_dir);
            continue;
        };
        git.roots[i].tries = 0;
        git.roots[i].retry_at = None;
        unwatch_unborn(git, &d.root);
        // Two roots inside one repo share its worker.
        let serial = match git
            .repos
            .iter()
            .find(|e| e.repo.workdir() == repo.workdir())
        {
            Some(e) => e.serial,
            None => add_repo(git, repo),
        };
        git.roots[i].state = RootState::Repo {
            serial,
            parent: d.parent,
        };
        app.dirty = true;
    }
}

fn add_repo(git: &mut GitState, repo: Repo) -> u64 {
    git.next_serial += 1;
    let serial = git.next_serial;
    let mut git_dirs = vec![repo.git_dir().to_path_buf()];
    if repo.common_dir() != repo.git_dir() {
        git_dirs.push(repo.common_dir().to_path_buf());
    }
    let worker = GitWorker::start(repo.clone(), || {});
    let mut entry = RepoEntry {
        serial,
        worker,
        repo,
        git_dirs,
        flat_watches: Vec::new(),
        tree_watches: Vec::new(),
        head: None,
        ahead: None,
        pending: HashMap::new(),
        status: StatusTrack::default(),
    };
    watch_repo(git, &mut entry, None);
    git.repos.push(entry);
    git.request(serial, Request::Head, Pending::Head);
    git.request(serial, Request::AheadBehind, Pending::AheadBehind);
    serial
}

/// HEAD, the index, packed-refs and FETCH_HEAD are entries of the git dir (one flat watch);
/// branch and remote refs live under `refs/` (one recursive watch, a small tree).
/// The `.git` watcher, made on first use (a failure is a notice, once per try).
fn git_watcher(git: &mut GitState) -> Option<&mut Box<dyn WatchSet>> {
    if git.watcher.is_none() {
        let (tx, rx) = mpsc::channel();
        // An SSH place's git watches through its place's file system (the helper's watches).
        let made: Result<Box<dyn WatchSet>, String> = match &git.server {
            // A file system of another place never serves this git's watches (SEC-S1).
            Some(s) if s.fs.place() != git.place => Err("place mismatch".to_string()),
            Some(s) => {
                s.fs.watcher(tx)
                    .map(|w| Box::new(PlaceGitWatch(w)) as Box<dyn WatchSet>)
                    .map_err(|e| sanitize(&e.to_string()))
            }
            // An SSH place's git without its server binding watches nothing (SEC-S1).
            None if !git.place.is_local() => Err("no server binding".to_string()),
            // LOCAL's git only: the arms above took every other.
            None => Watcher::new(tx) // place: guarded
                .map(|w| Box::new(w) as Box<dyn WatchSet>)
                .map_err(|e| e.to_string()),
        };
        match made {
            Ok(w) => {
                git.watcher = Some(w);
                git.fs_rx = Some(rx);
            }
            Err(err) => {
                git.warnings.push(crate::i18n::tf(
                    git.lang,
                    "git.cannot_watch",
                    &[("error", &err)],
                ));
                return None;
            }
        }
    }
    git.watcher.as_mut()
}

/// `<root>/.git` is a folder but no repo was found: git is still making it (the root's
/// own watch saw it appear before HEAD was written). Watching it finds the repo once done.
fn watch_unborn(git: &mut GitState, root: &Path, server_says: Option<bool>) {
    let dot_git = root.join(".git");
    // A remote root is never looked at on the local disk: the discovery asked the server.
    let is_dir = match server_says {
        Some(d) => d,
        None if git.server.is_some() || !git.place.is_local() => false,
        None => std::fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_dir()), // place: guarded
    };
    if !is_dir || git.unborn_git.iter().any(|(r, _)| r == root) {
        return;
    }
    let Some(w) = git_watcher(git) else {
        return;
    };
    // Unwatchable: the root's own watch still sees `.git` go and come back.
    // place: guarded (`git_watcher` is this git's place's: a server place's PlaceWatch)
    if w.watch_dir(&dot_git).is_ok() {
        git.unborn_git.push((root.to_path_buf(), dot_git));
    }
}

fn unwatch_unborn(git: &mut GitState, root: &Path) {
    if let Some(i) = git.unborn_git.iter().position(|(r, _)| r == root) {
        let (_, dot_git) = git.unborn_git.remove(i);
        if let Some(w) = &mut git.watcher {
            w.unwatch_dir(&dot_git);
        }
    }
}

/// Whether `git`'s watch set can name `p`. An SSH place's watches name a path by the open
/// folder it lies in (root id and relative path on the wire), so the `.git` of a repo above
/// every folder of the place (a parent repo) cannot be watched there; LOCAL's watcher takes
/// any path.
fn watchable(git: &GitState, p: &Path) -> bool {
    git.server.is_none() || git.roots.iter().any(|r| p.starts_with(&r.path))
}

/// Watches `e`'s git dirs (flat) and `refs` (tree) that `git`'s watch set can name. `before`:
/// the place's folders before they changed (a kept repo looked at again): watches that left
/// them are taken off and only paths a new folder brought in are asked; a path reachable
/// before through a folder that is still open keeps its watch (or its failure, already
/// named), one held through a folder that went is watched again through its new folder.
fn watch_repo(git: &mut GitState, e: &mut RepoEntry, before: Option<&[PathBuf]>) {
    // Reachable before only through a folder that is still open: a watch held through a
    // folder that went is named by that folder on the helper, so it is taken off and asked
    // again through the folder that holds it now.
    let kept: Vec<PathBuf> = (before.unwrap_or_default().iter())
        .filter(|b| git.roots.iter().any(|r| &r.path == *b))
        .cloned()
        .collect();
    let was = |p: &Path| kept.iter().any(|r| p.starts_with(r));
    let stale = |git: &GitState, p: &Path| !watchable(git, p) || (before.is_some() && !was(p));
    let gone_flat: Vec<PathBuf> = (e.flat_watches.iter())
        .filter(|d| stale(git, d))
        .cloned()
        .collect();
    let gone_tree: Vec<PathBuf> = (e.tree_watches.iter())
        .filter(|t| stale(git, t))
        .cloned()
        .collect();
    if let Some(w) = &mut git.watcher {
        for d in &gone_flat {
            w.unwatch_dir(d);
        }
        for t in &gone_tree {
            w.unwatch(t);
        }
    }
    e.flat_watches.retain(|d| !gone_flat.contains(d));
    e.tree_watches.retain(|t| !gone_tree.contains(t));
    let dirs: Vec<PathBuf> = e
        .git_dirs
        .iter()
        .filter(|d| watchable(git, d))
        .cloned()
        .collect();
    let refs = Some(e.repo.common_dir().join("refs")).filter(|r| watchable(git, r));
    // Once per place and repo: a reconnect or a folder change never repeats it.
    if (dirs.len() < e.git_dirs.len() || refs.is_none())
        && git.parent_noticed.insert(e.repo.workdir().to_path_buf())
    {
        // Known before asking: not a failure, so an info rather than a warning that stays.
        let text = crate::i18n::t(git.lang, "git.parent_not_watched").to_string();
        git.infos.push(text);
    }
    let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !was(d)).collect();
    let refs = refs.filter(|r| !was(r));
    if dirs.is_empty() && refs.is_none() {
        return;
    }
    let Some(w) = git_watcher(git) else {
        return;
    };
    let mut failed = Vec::new();
    for d in &dirs {
        // place: guarded (`git_watcher` is this git's place's: a server place's PlaceWatch)
        match w.watch_dir(d) {
            Ok(()) => e.flat_watches.push(d.clone()),
            Err(err) => failed.push(err.to_string()),
        }
    }
    if let Some(refs) = refs {
        // place: guarded (`git_watcher` is this git's place's: a server place's PlaceWatch)
        match w.watch(&refs) {
            Ok(()) => e.tree_watches.push(refs),
            Err(err) => failed.push(err.to_string()),
        }
    }
    for f in failed {
        git.warnings.push(crate::i18n::tf(
            git.lang,
            "git.watch_failed",
            &[("error", &sanitize(&f))],
        ));
    }
}

// ---- events -------------------------------------------------------------------------------

/// A file-system event of the app's watcher (open files, shown folders): the file's cached
/// answers are dropped and asked again. The app's watcher serves the old window's place, the
/// one `App.git` serves (until S10a gives each place a receiver of its own, which calls
/// [`on_fs_event_at`]).
pub fn on_fs_event(app: &mut App, ev: &FsEvent) {
    let place = app.git.place;
    on_fs_event_at(app, place, ev);
}

/// [`on_fs_event`] for an event of `place`'s watches: only that place's git hears it, so a
/// server path never touches LOCAL's answers for the same path, nor the reverse (SEC-S2).
pub fn on_fs_event_at(app: &mut App, place: PlaceId, ev: &FsEvent) {
    with_git(app, place, |app, git| {
        if root_git_changed(git, ev) {
            app.dirty = true;
        }
        fs_event(git, ev);
    });
}

fn fs_event(git: &mut GitState, ev: &FsEvent) {
    if git.repos.is_empty() {
        return;
    }
    let paths: Vec<PathBuf> = match ev {
        FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) => vec![p.clone()],
        FsEvent::Renamed(a, b) => vec![a.clone(), b.clone()],
        // Events were lost: every file may have changed.
        FsEvent::Rescan(_) => {
            git.changes += 1;
            for serial in git.repos.iter().map(|e| e.serial).collect::<Vec<_>>() {
                if let Some(e) = git.entry_mut(serial) {
                    e.worker.invalidate();
                    e.status.changed();
                }
                git.forget_repo(serial);
            }
            return;
        }
        FsEvent::Error(_) => return,
    };
    for p in &paths {
        if let Some(serial) = git.serial_for(p) {
            git.changes += 1;
            if let Some(e) = git.entry_mut(serial) {
                e.worker.invalidate_path(p);
                // Ignored output (a build writing under `target/`) never changes the status.
                let ignored = e.status.shown.as_ref().is_some_and(|s| {
                    p.strip_prefix(e.repo.workdir())
                        .is_ok_and(|rel| s.is_ignored(rel))
                });
                if !ignored {
                    e.status.changed();
                }
            }
            git.forget_path(p);
        }
    }
}

/// `<root>/.git` appeared, went away or was renamed (`git init`, `git clone .`, `rm -rf
/// .git`), seen by the explorer's watch of each root: that root's repo is found again.
/// Returns whether a discovery started.
fn root_git_changed(git: &mut GitState, ev: &FsEvent) -> bool {
    if !git.started {
        return false;
    }
    let paths: Vec<&Path> = match ev {
        FsEvent::Created(p) | FsEvent::Removed(p) => vec![p],
        FsEvent::Renamed(a, b) => vec![a, b],
        FsEvent::Modified(_) | FsEvent::Rescan(_) | FsEvent::Error(_) => return false,
    };
    let hit: Vec<PathBuf> = git
        .roots
        .iter()
        .filter(|r| paths.iter().any(|p| *p == r.path.join(".git")))
        .map(|r| r.path.clone())
        .collect();
    for root in &hit {
        unwatch_unborn(git, root);
        let state = discover(git, root);
        if let Some(r) = git.roots.iter_mut().find(|r| r.path == *root) {
            r.state = state;
            r.tries = 0;
            r.retry_at = None;
        }
    }
    if !hit.is_empty() {
        drop_unused_repos(git);
    }
    !hit.is_empty()
}

/// Events of the `.git` watcher: the repo's answers are all dropped, HEAD and upstream asked
/// again, and the open file's marks and blame on the next tick.
fn drain_git_events(git: &mut GitState) {
    let Some(rx) = &git.fs_rx else {
        return;
    };
    let events: Vec<FsEvent> = rx.try_iter().collect();
    if events.is_empty() {
        return;
    }
    // A `.git` being made changed: look for the repo again (one discovery per root per tick).
    let unborn: Vec<PathBuf> = git
        .unborn_git
        .iter()
        .filter(|(_, d)| events.iter().any(|ev| event_under(ev, d)))
        .map(|(r, _)| r.clone())
        .collect();
    for root in unborn {
        let Some(i) = git.roots.iter().position(|r| r.path == root) else {
            continue;
        };
        // `git clone` writes for a long time: one discovery at a time per root.
        if matches!(git.roots[i].state, RootState::Discovering(_)) {
            git.roots[i].look_again = true;
        } else {
            git.roots[i].state = discover(git, &root);
            git.roots[i].tries = 0;
            git.roots[i].retry_at = None;
        }
    }
    let mut changed: Vec<u64> = Vec::new();
    for ev in &events {
        let paths: Vec<&Path> = match ev {
            FsEvent::Modified(p)
            | FsEvent::Created(p)
            | FsEvent::Removed(p)
            | FsEvent::Rescan(p) => {
                vec![p]
            }
            FsEvent::Renamed(a, b) => vec![a, b],
            FsEvent::Error(_) => {
                changed = git.repos.iter().map(|e| e.serial).collect();
                break;
            }
        };
        for e in &git.repos {
            if paths
                .iter()
                .any(|p| e.git_dirs.iter().any(|d| p.starts_with(d)))
                && !changed.contains(&e.serial)
            {
                changed.push(e.serial);
            }
        }
    }
    if !changed.is_empty() {
        git.changes += 1;
    }
    for serial in changed {
        if let Some(e) = git.entry(serial) {
            e.worker.invalidate();
        }
        git.forget_repo(serial);
        // A new state of the repo: its reads start with fresh tries.
        git.retries.retain(|k, _| {
            !matches!(k, ReadKey::Head(s) | ReadKey::AheadBehind(s) | ReadKey::Status(s)
                    if *s == serial)
        });
        // The index or HEAD moved: every file's status may have changed.
        if let Some(e) = git.entry_mut(serial) {
            e.status.changed();
        }
        git.request(serial, Request::Head, Pending::Head);
        git.request(serial, Request::AheadBehind, Pending::AheadBehind);
    }
}

fn event_under(ev: &FsEvent, dir: &Path) -> bool {
    match ev {
        FsEvent::Modified(p) | FsEvent::Created(p) | FsEvent::Removed(p) | FsEvent::Rescan(p) => {
            p.starts_with(dir)
        }
        FsEvent::Renamed(a, b) => a.starts_with(dir) || b.starts_with(dir),
        FsEvent::Error(_) => false,
    }
}

fn drain_responses(app: &mut App, git: &mut GitState, now: Instant) {
    let mut got = Vec::new();
    for e in &mut git.repos {
        while let Some(r) = e.worker.try_recv() {
            if let Some(p) = e.pending.remove(&r.id) {
                got.push((e.serial, r.id, p, r.result));
            }
        }
    }
    if got.is_empty() {
        return;
    }
    app.dirty = true;
    for (serial, id, pending, result) in got {
        if let Pending::FileBlame(path, version, rope, stamp) = pending {
            // Open as a file of this git's place: a tab of another place on the same path
            // is another file (SEC-S2).
            let open = open_in(app, git.place, &path);
            let latest = git.asked_file_blame.get(&path).map(|a| a.2) == Some(id);
            if matches!(result, Err(GitError::Superseded | GitError::ShutDown)) {
                if latest {
                    // Dropped while another tab was shown: asked again when this one is.
                    git.asked_file_blame.remove(&path);
                }
                continue;
            }
            // A closed tab's requests were forgotten with it (`forget_doc`), so an answer here
            // is for an open file. One older than the last request still describes the text it
            // was asked for and is remapped from it: shown until the newer one arrives, so a
            // file asked again faster than its blame takes still gets a column. Only the last
            // request's failure is reported.
            if !open || git.serial_for(&path) != Some(serial) || (!latest && result.is_err()) {
                continue;
            }
            file_blame_arrived(git, serial, path.clone(), (version, rope, stamp), result);
            if !latest && let Some(b) = git.file_blames.get_mut(&path) {
                b.stale = true;
            }
            continue;
        }
        // A newer request of the same kind is on its way; shutdown is the end.
        if matches!(result, Err(GitError::Superseded | GitError::ShutDown)) {
            continue;
        }
        if let Err(e) = &result {
            tracing::debug!(error = %e, "git read failed");
        }
        if let Some(key) = ReadKey::of(serial, &pending) {
            match &result {
                Ok(_) => {
                    git.retries.remove(&key);
                }
                Err(e) if retryable(e) => retry_later(git, key, now),
                Err(_) => {}
            }
        }
        let reply = result.ok();
        match pending {
            Pending::Head => {
                let head = match reply.as_deref() {
                    Some(Reply::Head(h)) => Some(h.clone()),
                    _ => None,
                };
                if let Some(e) = git.entry_mut(serial) {
                    e.head = head;
                }
            }
            Pending::AheadBehind => {
                let ab = match reply.as_deref() {
                    Some(Reply::AheadBehind(a)) => a.clone(),
                    _ => None,
                };
                if let Some(e) = git.entry_mut(serial) {
                    e.ahead = ab;
                }
            }
            Pending::Marks(path, version) => match reply.as_deref() {
                Some(Reply::LineChanges(c)) => {
                    git.marks.insert(
                        path,
                        MarkSet {
                            serial,
                            version,
                            fresh: true,
                            changes: c.clone().unwrap_or_default(),
                        },
                    );
                }
                // A failed read (too large, timed out) shows no marks rather than stale ones.
                _ => {
                    git.marks.remove(&path);
                }
            },
            Pending::Blame(path, version) => {
                let blame = match reply.as_deref() {
                    Some(Reply::Blame(b)) => b.clone(),
                    _ => None,
                };
                git.blame = Some(BlameSet {
                    serial,
                    path,
                    version,
                    blame,
                });
            }
            Pending::Status => {
                let failed_for_now = reply.is_none()
                    && git
                        .retries
                        .get(&ReadKey::Status(serial))
                        .is_some_and(|r| r.due.is_some());
                let Some(e) = git.entry_mut(serial) else {
                    continue;
                };
                // Requests run one after another, so answers come in order; an older one is
                // still never drawn over a newer one (`take`).
                match reply.as_deref() {
                    Some(Reply::Status(s)) => {
                        e.status.take(id, Some(s.clone()));
                    }
                    // A try again is on its way: the last answer stays meanwhile.
                    _ if failed_for_now => {}
                    // Refused or failing on this repo: nothing rather than a stale tint.
                    _ => {
                        e.status.take(id, None);
                    }
                }
            }
            // Handled above.
            Pending::FileBlame(..) => {}
        }
    }
}

/// Asks each repo for the per-file status of its roots: at once when its roots changed (the
/// tree loaded), else after file or `.git` events once no new one came for
/// [`GitState::status_debounce`] (or [`STATUS_MAX_WAIT`] after the first). A newer request for
/// the same folders waits in the worker for the running one (D-UX4-7).
fn schedule_status(git: &mut GitState, now: Instant) {
    let debounce = git.status_debounce;
    let mut ask: Vec<(u64, Vec<PathBuf>)> = Vec::new();
    for e in &mut git.repos {
        let mut folders: Vec<PathBuf> = git
            .roots
            .iter()
            .filter(|r| matches!(r.state, RootState::Repo { serial, .. } if serial == e.serial))
            .map(|r| r.path.clone())
            .collect();
        folders.sort();
        if folders.is_empty() {
            continue;
        }
        let t = &mut e.status;
        if t.asked.as_ref() != Some(&folders) {
            ask.push((e.serial, folders));
            continue;
        }
        if t.events == t.seen && t.dirty_since.is_none() {
            continue;
        }
        if t.events != t.seen {
            t.seen = t.events;
            t.quiet_since = Some(now);
            t.dirty_since.get_or_insert(now);
        }
        let quiet = t
            .quiet_since
            .is_some_and(|q| now.saturating_duration_since(q) >= debounce);
        let overdue = t
            .dirty_since
            .is_some_and(|d| now.saturating_duration_since(d) >= STATUS_MAX_WAIT);
        if quiet || overdue {
            ask.push((e.serial, folders));
        }
    }
    for (serial, folders) in ask {
        if let Some(e) = git.entry_mut(serial) {
            let t = &mut e.status;
            t.asked = Some(folders.clone());
            t.seen = t.events;
            t.quiet_since = None;
            t.dirty_since = None;
        }
        if git
            .request(serial, Request::Status { folders }, Pending::Status)
            .is_some()
        {
            git.status_sent += 1;
        }
    }
}

/// What the explorer draws for a row from git: a file's status, or a dot on a folder holding
/// changes (folders keep their own colour, D-UX3-8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowGit {
    Modified,
    Added,
    Untracked,
    Deleted,
    Renamed,
    Conflict,
    Ignored,
    /// A folder with a change somewhere below it.
    FolderChanged,
}

impl RowGit {
    /// The decoration of a file with git status `s`.
    pub fn of(s: &FileStatus) -> Self {
        match s {
            FileStatus::Modified | FileStatus::SubmoduleChanged => RowGit::Modified,
            FileStatus::Added => RowGit::Added,
            FileStatus::Untracked => RowGit::Untracked,
            FileStatus::Deleted => RowGit::Deleted,
            FileStatus::Renamed { .. } => RowGit::Renamed,
            FileStatus::Conflict => RowGit::Conflict,
            FileStatus::Ignored => RowGit::Ignored,
        }
    }

    /// The badge letter at the right edge of a file row; `None` for ignored files and folders.
    pub fn letter(self) -> Option<char> {
        match self {
            RowGit::Modified => Some('M'),
            RowGit::Added => Some('A'),
            RowGit::Untracked => Some('U'),
            RowGit::Deleted => Some('D'),
            RowGit::Renamed => Some('R'),
            RowGit::Conflict => Some('C'),
            RowGit::Ignored | RowGit::FolderChanged => None,
        }
    }
}

impl GitState {
    /// The git decoration of `path` (a folder when `is_dir`) from its repo's last status.
    pub fn row_git(&self, path: &Path, is_dir: bool) -> Option<RowGit> {
        let e = self.entry(self.serial_for(path)?)?;
        let status = e.status.shown.as_ref()?;
        let rel = path.strip_prefix(e.repo.workdir()).ok()?;
        if is_dir {
            return status.folder_changed(rel).then_some(RowGit::FolderChanged);
        }
        status.get(rel).map(RowGit::of)
    }

    /// Status requests sent so far (tests).
    pub fn status_requests(&self) -> u64 {
        self.status_sent
    }

    /// A status answer arrived for the repo of `path` (tests).
    #[cfg(test)]
    pub(crate) fn has_status(&self, path: &Path) -> bool {
        self.serial_for(path)
            .and_then(|s| self.entry(s))
            .is_some_and(|e| e.status.shown.is_some())
    }

    /// Draws `status` as the answer of request `id` for the repo of `path`, as if it had
    /// arrived (tests of answers out of order).
    #[cfg(test)]
    pub(crate) fn take_status_answer(&mut self, path: &Path, id: u64, status: Status) -> bool {
        let Some(e) = self.serial_for(path).and_then(|s| self.entry_mut(s)) else {
            return false;
        };
        e.status.take(id, Some(status))
    }
}

/// [`GitState::row_git`] of `at` under its own place's git.
pub fn row_git_at(app: &App, at: &At, is_dir: bool) -> Option<RowGit> {
    let place = at.place();
    // place: own-place (a lookup in the place's own git)
    git_of(app, place)?.row_git(at.on(place)?, is_dir)
}

/// A failure a later try may not meet: a call that timed out (a loaded host) or failed on i/o
/// (a spawn refused, a dropped link). Other errors are answers (refused, too large, git
/// failing on this repo) and stay.
fn retryable(e: &GitError) -> bool {
    matches!(e, GitError::Timeout(_) | GitError::Io(_))
}

/// Wait before try `n` (from 1): `first`, then twice as long each time.
fn retry_delay(first: Duration, n: u32) -> Duration {
    first.saturating_mul(1 << n.saturating_sub(1).min(16))
}

/// Read `key` failed in a [`retryable`] way: it is asked again later while tries are left.
fn retry_later(git: &mut GitState, key: ReadKey, now: Instant) {
    let first = git.retry;
    let r = git.retries.entry(key).or_insert(Retry {
        tries: 0,
        due: None,
    });
    if r.tries < RETRY_TRIES {
        r.tries += 1;
        r.due = Some(now + retry_delay(first, r.tries));
    }
}

/// Asks again what failed and is due: a root's discovery, a repo's HEAD and ahead/behind, and
/// the marks and inline blame of a text still asked about (dropping their asked mark makes
/// [`schedule`] ask for them when the file is shown). A released marks or blame try keeps its
/// count while nothing is asked for its path, so the bound holds whichever of the two runs
/// first and however long the file stays hidden. A try for something that went (a root, a
/// repo, a newer text) is dropped.
fn retry_due(git: &mut GitState, now: Instant) {
    let roots: Vec<PathBuf> = git
        .roots
        .iter_mut()
        .filter(|r| r.retry_at.is_some_and(|t| t <= now))
        .map(|r| {
            r.retry_at = None;
            r.path.clone()
        })
        .collect();
    for root in roots {
        let idle = git
            .roots
            .iter()
            .any(|r| r.path == root && r.state == RootState::NoRepo);
        if idle {
            let state = discover(git, &root);
            if let Some(r) = git.roots.iter_mut().find(|r| r.path == root) {
                r.state = state;
            }
        }
    }
    let (repos, asked_marks, asked_blame) = (&git.repos, &git.asked_marks, &git.asked_blame);
    let live = |s: u64| repos.iter().any(|e| e.serial == s);
    git.retries.retain(|k, _| match k {
        ReadKey::Head(s) | ReadKey::AheadBehind(s) | ReadKey::Status(s) => live(*s),
        // No asked mark: released below and not asked again yet. The `forget_*` calls drop
        // the tries of a text that changed.
        ReadKey::Marks(s, p, v) => match asked_marks.get(p) {
            Some(a) => *a == (*s, *v),
            None => live(*s),
        },
        ReadKey::Blame(s, p, v) => match asked_blame {
            Some((bs, bp, bv)) => bs == s && bp == p && bv == v,
            None => live(*s),
        },
    });
    let due: Vec<ReadKey> = git
        .retries
        .iter_mut()
        .filter(|(_, r)| r.due.is_some_and(|t| t <= now))
        .map(|(k, r)| {
            r.due = None;
            k.clone()
        })
        .collect();
    for key in due {
        match key {
            ReadKey::Head(s) => {
                git.request(s, Request::Head, Pending::Head);
            }
            ReadKey::AheadBehind(s) => {
                git.request(s, Request::AheadBehind, Pending::AheadBehind);
            }
            ReadKey::Marks(_, path, _) => {
                git.asked_marks.remove(&path);
            }
            ReadKey::Blame(..) => git.asked_blame = None,
            ReadKey::Status(s) => {
                if let Some(e) = git.entry_mut(s) {
                    e.status.asked = None;
                }
            }
        }
    }
}

// ---- per frame ----------------------------------------------------------------------------

/// Called from [`App::tick`]: takes discoveries, `.git` events and answers, then asks for what
/// the active document needs and updates the inline blame.
/// Each place's git does this with its own answers; only the git of the active document's
/// place asks anything for it.
pub fn tick(app: &mut App, now: Instant) {
    app.git.lang = app.lang();
    if !app.git.started {
        return;
    }
    sync_places(app);
    for place in git_places(app) {
        with_git(app, place, |app, git| tick_git(app, git, now));
    }
}

fn tick_git(app: &mut App, git: &mut GitState, now: Instant) {
    git.lang = app.lang();
    drain_discovered(app, git, now);
    drain_git_events(git);
    drain_responses(app, git, now);
    retry_due(git, now);
    schedule_status(git, now);
    schedule(app, git, now);
    schedule_annotations(app, git);
    sync_annotations_of(app, git);
    for w in std::mem::take(&mut git.warnings) {
        app.warn(w);
    }
    blame_infos(app, git);
}

/// Shows the blame column's notices; one saying why a file shows no column replaces the
/// plain "on" notice, so the reason is what the notice line shows.
fn blame_infos(app: &mut App, git: &mut GitState) {
    let infos = std::mem::take(&mut git.infos);
    if infos.is_empty() {
        return;
    }
    let blame_on = app.t("git.blame_on");
    app.notices.retain(|n| n.text != blame_on);
    for i in infos {
        app.info(i);
    }
}

/// The text git compares: the buffer as it would be saved (a UTF-8 BOM included).
fn buffer_text(doc: &vr_core::Document) -> Arc<str> {
    let rope = doc.buffer.text();
    let mut s = String::with_capacity(rope.len_bytes() + 3);
    if doc.encoding == Encoding::Utf8Bom {
        s.push('\u{feff}');
    }
    for chunk in rope.chunks() {
        s.push_str(chunk);
    }
    Arc::from(s)
}

fn set_inline(app: &mut App, git: &mut GitState, inline: Option<Inline>) {
    let same = match (&git.inline, &inline) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.text == b.text && a.line == b.line && a.version == b.version && a.path == b.path
        }
        _ => false,
    };
    if !same {
        git.inline = inline;
        app.dirty = true;
    }
}

fn schedule(app: &mut App, git: &mut GitState, now: Instant) {
    // Only a document of this git's place, and only files git can compare: UTF-8 text with a
    // path inside a root that has a repo.
    let doc = active_doc_in(app, git.place);
    let target =
        doc.filter(|d| !d.read_only && matches!(d.encoding, Encoding::Utf8 | Encoding::Utf8Bom));
    let Some((doc, path)) = target.and_then(|d| d.path.clone().map(|p| (d, p))) else {
        git.track = Track::default();
        set_inline(app, git, None);
        return;
    };
    let Some(serial) = git.serial_for(&path) else {
        git.track = Track::default();
        set_inline(app, git, None);
        return;
    };
    let version = doc.buffer.version();
    let rope = doc.buffer.text();
    let head = doc.buffer.selection().primary().head;
    let line = rope.char_to_line(head.min(rope.len_chars()));
    let too_large = rope.len_bytes() > git.options.max_file;
    let blame_on = app.settings.git_inline_blame;

    let key = (path.clone(), version);
    if git.track.key.as_ref() != Some(&key) {
        let same_file = git.track.key.as_ref().is_some_and(|(p, _)| *p == path);
        git.track.since = same_file.then_some(now);
        git.track.key = Some(key);
    }
    let stable = git
        .track
        .since
        .is_none_or(|s| now.saturating_duration_since(s) >= git.debounce);
    if stable {
        let want_marks = git.asked_marks.get(&path) != Some(&(serial, version));
        let want_blame = blame_on && git.asked_blame != Some((serial, path.clone(), version));
        if (want_marks || want_blame) && too_large {
            // vr-git would refuse it (TooLarge); copying the text is not worth it.
            git.marks.remove(&path);
            git.asked_marks.insert(path.clone(), (serial, version));
            git.asked_blame = Some((serial, path.clone(), version));
        } else if want_marks || want_blame {
            let text = buffer_text(&app.docs[app.active]);
            if want_marks {
                git.request(
                    serial,
                    Request::LineChanges {
                        path: path.clone(),
                        text: text.clone(),
                    },
                    Pending::Marks(path.clone(), version),
                );
                git.asked_marks.insert(path.clone(), (serial, version));
            }
            if want_blame {
                git.request(
                    serial,
                    Request::InlineBlame {
                        path: path.clone(),
                        text,
                    },
                    Pending::Blame(path.clone(), version),
                );
                git.asked_blame = Some((serial, path.clone(), version));
            }
        }
    }

    let ckey = (path.clone(), version, line);
    if git.track.cursor.as_ref() != Some(&ckey) {
        git.track.cursor = Some(ckey);
        git.track.cursor_since = Some(now);
    }
    let rested = git
        .track
        .cursor_since
        .is_some_and(|s| now.saturating_duration_since(s) >= git.rest);
    let blame = git
        .blame
        .as_ref()
        .filter(|b| b.serial == serial && b.path == path && b.version == version);
    let text = match blame {
        Some(b) if blame_on && rested => b
            .blame
            .as_ref()
            .and_then(|bl| annotation(git.lang, bl, line, git.now_secs)),
        _ => None,
    };
    let inline = text.map(|text| Inline {
        path,
        version,
        line,
        text,
    });
    set_inline(app, git, inline);
}

/// "Author, 3 days ago • subject" for 0-based `line`, or "You, uncommitted".
fn annotation(
    lang: crate::i18n::Lang,
    blame: &Blame,
    line: usize,
    now_secs: Option<i64>,
) -> Option<String> {
    let c = blame.commit_of(line)?;
    if c.uncommitted {
        return Some(crate::i18n::t(lang, "git.you_uncommitted").to_string());
    }
    let now = now_secs.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    });
    Some(format!(
        "{}, {} • {}",
        sanitize(&c.author.name),
        relative_age(lang, now - c.author.time),
        sanitize(&c.summary)
    ))
}

/// GitLens-style age: "just now", "5 minutes ago", "3 days ago", "2 years ago".
pub fn relative_age(lang: crate::i18n::Lang, secs: i64) -> String {
    const MIN: i64 = 60;
    const HOUR: i64 = 60 * MIN;
    const DAY: i64 = 24 * HOUR;
    use crate::i18n::{pick, t, tf};
    let ago =
        |n: i64, one: String, other: String| pick(usize::try_from(n).unwrap_or(0), one, other);
    match secs {
        s if s < MIN => t(lang, "git.age_now").to_string(),
        s if s < HOUR => {
            let n = s / MIN;
            ago(
                n,
                tf(lang, "git.age_minute", &[("n", &n)]),
                tf(lang, "git.age_minutes", &[("n", &n)]),
            )
        }
        s if s < DAY => {
            let n = s / HOUR;
            ago(
                n,
                tf(lang, "git.age_hour", &[("n", &n)]),
                tf(lang, "git.age_hours", &[("n", &n)]),
            )
        }
        s if s < 30 * DAY => {
            let n = s / DAY;
            ago(
                n,
                tf(lang, "git.age_day", &[("n", &n)]),
                tf(lang, "git.age_days", &[("n", &n)]),
            )
        }
        s if s < 365 * DAY => {
            let n = s / (30 * DAY);
            ago(
                n,
                tf(lang, "git.age_month", &[("n", &n)]),
                tf(lang, "git.age_months", &[("n", &n)]),
            )
        }
        s => {
            let n = s / (365 * DAY);
            ago(
                n,
                tf(lang, "git.age_year", &[("n", &n)]),
                tf(lang, "git.age_years", &[("n", &n)]),
            )
        }
    }
}

// ---- what the UI draws ----------------------------------------------------------------------

/// The inline blame of the active document's cursor line, when it is shown now (from the git
/// of the document's place).
pub fn inline_text(app: &App) -> Option<String> {
    let i = git_of(app, active_doc_place(app)?)?.inline.as_ref()?;
    let doc = app.active_doc()?;
    let rope = doc.buffer.text();
    let head = doc.buffer.selection().primary().head;
    let line = rope.char_to_line(head.min(rope.len_chars()));
    (doc.path.as_deref() == Some(&i.path) && doc.buffer.version() == i.version && line == i.line)
        .then(|| i.text.clone())
}

/// The git part of the status bar for the active place: the active file's root when the file
/// is of that place, else the place's active root; once HEAD is known; `None` without a repo
/// (or a git) there.
pub fn status_label(app: &App) -> Option<StatusLabel> {
    let place = shown_place(app);
    let git = git_of(app, place)?;
    let path = match app.active_doc() {
        Some(d) if active_doc_place(app) == Some(place) => d.path.clone()?,
        _ => root_of(app, place)?,
    };
    let RootState::Repo { serial, parent } = git.root_state(&path)? else {
        return None;
    };
    let e = git.entry(*serial)?;
    let (full, short) = match e.head.as_ref()? {
        Head::Branch { name, .. } => {
            let name = sanitize(name);
            (cut(&name, BRANCH_FULL), cut(&name, BRANCH_SHORT))
        }
        Head::Detached { short, .. } => {
            let short = sanitize(short);
            (app.tf("git.detached", &[("short", &short)]), short)
        }
    };
    let sync = e.ahead.as_ref().map_or_else(String::new, |a| {
        let mut parts = Vec::new();
        if a.ahead > 0 {
            parts.push(format!("↑{}", a.ahead));
        }
        if a.behind > 0 {
            parts.push(format!("↓{}", a.behind));
        }
        parts.join(" ")
    });
    let with_sync = |s: String| {
        if sync.is_empty() {
            s
        } else {
            format!("{s} {sync}")
        }
    };
    let (mut full, mut short) = (with_sync(full), with_sync(short));
    if let Some(p) = parent {
        full.push_str(&format!(" · parent repo: {p}"));
        short.push_str(" · parent repo");
    }
    Some(StatusLabel { full, short })
}

/// `s` cut to `max` chars with an ellipsis.
fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The folder git shows for `place` without a document of it: LOCAL's (or the old remote
/// window's) active root, an SSH place's first folder.
fn root_of(app: &App, place: PlaceId) -> Option<PathBuf> {
    if place == app.git.place {
        return Some(app.active_root()?.local_path()?.to_path_buf());
    }
    let first = app.places.ssh(place)?.ws.primary()?;
    // place: own-place (the folder of that place's own git)
    Some(first.on(place)?.to_path_buf())
}

/// Gutter marks to draw for the file `at`, from its own place's git only (SEC-S2): the
/// same path on another place has marks of its own, or none.
pub fn shown_marks_at<'a>(app: &'a App, at: &At) -> Option<&'a [LineChange]> {
    let place = at.place();
    // place: own-place (a lookup in the place's own git)
    git_of(app, place)?.shown_marks(at.on(place)?)
}

/// [`GitState::marks_for`] of the file `at`, from its own place's git only.
pub fn marks_for_at<'a>(app: &'a App, at: &At) -> Option<(u64, &'a [LineChange])> {
    let place = at.place();
    // place: own-place (a lookup in the place's own git)
    git_of(app, place)?.marks_for(at.on(place)?)
}

/// [`GitState::branch_of_root`] of the folder `root`, from its own place's git only.
pub fn branch_at(app: &App, root: &At) -> Option<String> {
    let place = root.place();
    // place: own-place (a lookup in the place's own git)
    git_of(app, place)?.branch_of_root(root.on(place)?)
}

/// [`GitState::forget_doc`] for a document opened or closed on `at`: told to its own
/// place's git only, so a tab of another place on the same path keeps its answers.
pub fn forget_doc_at(app: &mut App, at: &At) {
    let place = at.place();
    // place: own-place (told to the place's own git)
    if let (Some(git), Some(path)) = (git_of_mut(app, place), at.on(place)) {
        git.forget_doc(path);
    }
}

/// Exit and workspace close: every git process of every place is killed and no new one
/// starts.
pub fn shutdown(app: &mut App) {
    app.git.shutdown();
    for id in app.places.ids() {
        if let Some(s) = app.places.ssh_mut(id) {
            s.git.shutdown();
        }
    }
}

// ---- blame column (FR-27, D321) ---------------------------------------------------------------

/// `editor.toggle_blame`: the column on or off for the session and every tab of every place
/// (AC-B1, AC-B5).
pub fn toggle_annotations(app: &mut App) {
    let on = !app.git.annotations;
    let lang = app.lang();
    let set = |git: &mut GitState| {
        git.annotations = on;
        git.blame_noticed.clear();
        git.lang = lang;
    };
    set(&mut app.git);
    for id in app.places.ids() {
        if let Some(s) = app.places.ssh_mut(id) {
            set(&mut s.git);
        }
    }
    app.info(if on {
        app.t("git.blame_on")
    } else {
        app.t("git.blame_off")
    });
    if on && let Some(place) = active_doc_place(app) {
        with_git(app, place, |app, git| {
            schedule_annotations(app, git);
            blame_infos(app, git);
        });
    }
    app.dirty = true;
}

pub fn annotations_on(app: &App) -> bool {
    app.git.annotations
}

/// The active document's column is in step with its text and its repo.
pub fn annotations_ready(app: &App) -> bool {
    current_file_blame(app).is_some()
}

/// The active document's column when it is on and current (same repo, same text version),
/// from the git of the document's place.
fn current_file_blame(app: &App) -> Option<&FileBlame> {
    let git = git_of(app, active_doc_place(app)?)?;
    if !git.annotations {
        return None;
    }
    let doc = app.active_doc()?;
    let path = doc.path.as_deref()?;
    let b = git.file_blames.get(path)?;
    (Some(b.serial) == git.serial_for(path) && b.version == doc.buffer.version()).then_some(b)
}

/// A notice for `path` once per reason while the column is on.
fn notice_once(git: &mut GitState, path: &Path, reason: &'static str, text: String) {
    if git.blame_noticed.insert((path.to_path_buf(), reason)) {
        git.infos.push(text);
    }
}

/// Asks for the active document's blame when the column is on and it has none for the file as
/// saved (first shown, saved since, file or repo changed). Edits never ask (AC-B4).
fn schedule_annotations(app: &mut App, git: &mut GitState) {
    if !git.started {
        return;
    }
    cancel_unneeded_file_blames(app, git);
    if !git.annotations {
        return;
    }
    // Only a document of this git's place.
    let Some(doc) = active_doc_in(app, git.place) else {
        return;
    };
    let Some(path) = doc.path.clone() else {
        return;
    };
    let name = app.display_path(&path);
    let doc = &app.docs[app.active];
    if doc.read_only || !matches!(doc.encoding, Encoding::Utf8 | Encoding::Utf8Bom) {
        let text = app.tf("git.blame_not_utf8", &[("name", &name)]);
        notice_once(git, &path, "encoding", text);
        return;
    }
    let serial = match git.root_state(&path) {
        Some(RootState::Repo { serial, .. }) => *serial,
        Some(RootState::Discovering(_)) => return,
        Some(RootState::NoRepo) | None => {
            let text = app.tf("git.blame_no_repo", &[("name", &name)]);
            notice_once(git, &path, "no-repo", text);
            return;
        }
    };
    let stamp = doc.disk_stamp();
    let have = git
        .file_blames
        .get(&path)
        .is_some_and(|b| b.serial == serial && b.stamp == stamp && !b.stale);
    let asked = git
        .asked_file_blame
        .get(&path)
        .is_some_and(|a| a.0 == serial && a.1 == stamp);
    if have || asked {
        return;
    }
    let version = doc.buffer.version();
    let rope = doc.buffer.text().clone();
    if rope.len_bytes() > git.options.max_file {
        // vr-git would refuse it (TooLarge): said once, nothing asked.
        let text = app.tf("git.blame_too_large", &[("name", &name)]);
        git.asked_file_blame
            .insert(path.clone(), (serial, stamp, 0));
        git.file_blames.remove(&path);
        notice_once(git, &path, "too-large", text);
        return;
    }
    let text = buffer_text(doc);
    let Some(id) = git.request(
        serial,
        Request::FileBlame {
            path: path.clone(),
            text,
        },
        Pending::FileBlame(path.clone(), version, rope, stamp),
    ) else {
        return;
    };
    git.asked_file_blame.insert(path, (serial, stamp, id));
    git.file_blame_sent += 1;
}

/// Cancels the column's reads nothing waits for any more: all of them when the column is off,
/// else those of files other than the active one. A whole-file blame can take many seconds
/// (SEC-7); the worker's lane runs one at a time.
fn cancel_unneeded_file_blames(app: &App, git: &GitState) {
    let want = active_doc_in(app, git.place)
        .and_then(|d| d.path.as_deref())
        .filter(|_| git.annotations);
    for e in &git.repos {
        for (id, p) in &e.pending {
            if let Pending::FileBlame(path, ..) = p
                && Some(path.as_path()) != want
            {
                e.worker.cancel_file_blame(*id);
            }
        }
    }
}

/// The column's blame came back: kept per file, or the reason it shows nothing (once).
fn file_blame_arrived(
    git: &mut GitState,
    serial: u64,
    path: PathBuf,
    (version, rope, stamp): (u64, Rope, Option<DiskStamp>),
    result: vr_git::Result<Arc<Reply>>,
) {
    let name = path
        .file_name()
        .map(|n| sanitize(&n.to_string_lossy()))
        .unwrap_or_default();
    let blame = match result.as_deref() {
        Ok(Reply::Blame(Some(b))) => b,
        Ok(Reply::Blame(None)) => {
            git.file_blames.remove(&path);
            let text = crate::i18n::tf(git.lang, "git.blame_untracked", &[("name", &name)]);
            notice_once(git, &path, "untracked", text);
            return;
        }
        Err(GitError::TooLarge { .. }) => {
            git.file_blames.remove(&path);
            let text = crate::i18n::tf(git.lang, "git.blame_too_large", &[("name", &name)]);
            notice_once(git, &path, "too-large", text);
            return;
        }
        Err(e) => {
            git.file_blames.remove(&path);
            if git.blame_noticed.insert((path.clone(), "failed")) {
                // git's own words come from the repo (SEC-15).
                git.warnings.push(crate::i18n::tf(
                    git.lang,
                    "git.blame_failed",
                    &[("error", &sanitize(&e.to_string()))],
                ));
            }
            return;
        }
        Ok(_) => return,
    };
    git.file_blames
        .insert(path, build_file_blame(serial, rope, version, stamp, blame));
}

fn build_file_blame(
    serial: u64,
    rope: Rope,
    version: u64,
    stamp: Option<DiskStamp>,
    blame: &Blame,
) -> FileBlame {
    let labels = blame
        .commits
        .iter()
        .map(|c| Label {
            author: sanitize(&c.author.name),
            date: utc_date(c.author.time),
        })
        .collect();
    // git ends a line only at '\n', the editor also at a lone '\r' (D326): the editor lines of
    // one git line all get its annotation.
    let mut git_line = 0;
    let mut lines: Vec<Ann> = rope
        .lines()
        .map(|line| {
            let ann = match blame.lines.get(git_line) {
                Some(l) if blame.commits[l.commit].uncommitted => Ann::Uncommitted,
                Some(l) => Ann::Commit(l.commit as u32),
                None => Ann::Blank,
            };
            let n = line.len_chars();
            if n > 0 && line.char(n - 1) == '\n' {
                git_line += 1;
            }
            ann
        })
        .collect();
    fix_last(&rope, &mut lines);
    FileBlame {
        serial,
        rope,
        version,
        lines,
        labels,
        stamp,
        stale: false,
    }
}

/// `lines` sized to `rope`'s lines, the empty line after a final line break blank and no other.
fn fix_last(rope: &Rope, lines: &mut Vec<Ann>) {
    let n = rope.len_lines();
    lines.resize(n, Ann::Uncommitted);
    for a in lines.iter_mut().filter(|a| **a == Ann::Blank) {
        *a = Ann::Uncommitted;
    }
    let ends_open = rope.len_chars() == 0 || matches!(rope.char(rope.len_chars() - 1), '\n' | '\r');
    if ends_open && let Some(last) = lines.last_mut() {
        *last = Ann::Blank;
    }
}

/// Brings the active document's column in step with its text (called each tick and before
/// drawing): the annotations move with their lines through the edits since.
pub fn sync_annotations(app: &mut App) {
    let Some(place) = app.views.get(app.active).map(|v| v.place) else {
        return;
    };
    // The git of the document's place (fields apart, so the document is read beside it).
    let git = if app.git.place == place {
        &mut app.git
    } else {
        match app.places.ssh_mut(place) {
            Some(s) if s.git.place == place => &mut s.git,
            _ => return,
        }
    };
    sync_file_blame(git, app.docs.get(app.active));
}

/// [`sync_annotations`] inside a tick of `git`, for a document of its place only.
fn sync_annotations_of(app: &App, git: &mut GitState) {
    sync_file_blame(git, active_doc_in(app, git.place));
}

fn sync_file_blame(git: &mut GitState, doc: Option<&vr_core::Document>) {
    if !git.annotations {
        return;
    }
    let Some(doc) = doc else {
        return;
    };
    let Some(path) = doc.path.as_deref() else {
        return;
    };
    let Some(b) = git.file_blames.get_mut(path) else {
        return;
    };
    let version = doc.buffer.version();
    if b.version == version {
        return;
    }
    let rope = doc.buffer.text();
    b.lines = remap(&b.rope, &b.lines, rope);
    b.rope = rope.clone();
    b.version = version;
}

/// The annotations of `old`'s lines carried over to `new`: lines outside the changed span keep
/// theirs, lines inside it are matched by a line diff (unchanged copies keep their commit,
/// the rest are not committed). The span is found from the common start and end of the two
/// texts, so the cost follows the edit, not the file (copies of a rope share their chunks).
pub fn remap(old: &Rope, anns: &[Ann], new: &Rope) -> Vec<Ann> {
    use vr_syntax::{Edit, LineBreaks};
    let mut out: Vec<Ann>;
    match Edit::diff_in(old, new, LineBreaks::NoLoneCr) {
        None => out = anns.to_vec(),
        Some(e) => {
            let at_line_start = |r: &Rope, b: usize| r.line_to_byte(r.byte_to_line(b)) == b;
            let s = old.byte_to_line(e.start_byte);
            let (oe, ne) = (
                old.byte_to_line(e.old_end_byte),
                new.byte_to_line(e.new_end_byte),
            );
            // Whole lines inserted or removed leave the line at the span's end untouched.
            let whole = at_line_start(old, e.start_byte)
                && at_line_start(old, e.old_end_byte)
                && at_line_start(new, e.new_end_byte);
            let (old_end, new_end) = if whole { (oe, ne) } else { (oe + 1, ne + 1) };
            let old_end = old_end.min(old.len_lines()).max(s);
            let new_end = new_end.min(new.len_lines()).max(s);
            let (old_n, new_n) = (old_end - s, new_end - s);
            let text = |r: &Rope, a: usize, b: usize| {
                r.slice(r.line_to_char(a)..r.line_to_char(b)).to_string()
            };
            let mid: Vec<Ann> = if old_n + new_n <= REMAP_MAX_LINES {
                let eq = vr_git::equal_lines(&text(old, s, old_end), &text(new, s, new_end));
                (0..new_n)
                    .map(|k| {
                        eq.get(k)
                            .copied()
                            .flatten()
                            .and_then(|j| anns.get(s + j).copied())
                            .unwrap_or(Ann::Uncommitted)
                    })
                    .collect()
            } else {
                vec![Ann::Uncommitted; new_n]
            };
            out = Vec::with_capacity(new.len_lines());
            out.extend_from_slice(&anns[..s.min(anns.len())]);
            out.extend(mid);
            out.extend_from_slice(anns.get(old_end..).unwrap_or(&[]));
        }
    }
    fix_last(new, &mut out);
    out
}

/// `YYYY-MM-DD` of Unix time `secs` in UTC (D308: dates are UTC).
pub fn utc_date(secs: i64) -> String {
    let (y, m, d) = crate::recovery::civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Cells the blame column takes in an editor `editor_w` wide whose line numbers take `gutter`:
/// full, compact, or 0 when it is off, has nothing current to show or the editor is too
/// narrow for it (AC-B4).
pub fn blame_width(app: &App, editor_w: u16, gutter: u16) -> u16 {
    if current_file_blame(app).is_none() {
        return 0;
    }
    let text = editor_w.saturating_sub(gutter);
    if text >= BLAME_FULL + BLAME_FULL_MIN_TEXT {
        BLAME_FULL
    } else if text >= BLAME_COMPACT + BLAME_COMPACT_MIN_TEXT {
        BLAME_COMPACT
    } else {
        0
    }
}

/// The column's text for `rows` lines from `top`, each `width` cells: author and date on the
/// first line of each run of one commit (and on the top row), a continuation mark on the rest.
pub fn blame_labels(app: &App, top: usize, rows: usize, width: u16) -> Vec<String> {
    let Some(b) = current_file_blame(app) else {
        return Vec::new();
    };
    let w = usize::from(width);
    let inner = w.saturating_sub(1);
    let compact = width < BLAME_FULL;
    let pad = |s: String| {
        let used = ratatui::text::Span::raw(s.as_str()).width();
        format!("{s}{}", " ".repeat(w.saturating_sub(used)))
    };
    (top..top + rows)
        .map(|ln| {
            let Some(&ann) = b.lines.get(ln) else {
                return String::new();
            };
            let starts = ln == top || b.lines.get(ln.wrapping_sub(1)) != Some(&ann);
            match ann {
                Ann::Blank => pad(String::new()),
                _ if !starts => pad(BLAME_CONTINUATION.to_string()),
                Ann::Uncommitted => pad(if compact {
                    app.t("git.uncommitted_short")
                } else {
                    app.t("git.uncommitted")
                }
                .to_string()),
                Ann::Commit(i) => {
                    let Some(l) = b.labels.get(i as usize) else {
                        return pad(String::new());
                    };
                    let room = inner.saturating_sub(l.date.len() + 1);
                    let author = crate::ui::explorer::fit(&l.author, room);
                    let used = ratatui::text::Span::raw(author.as_str()).width();
                    pad(format!(
                        "{author}{} {}",
                        " ".repeat(room.saturating_sub(used)),
                        l.date
                    ))
                }
            }
        })
        .collect()
}
