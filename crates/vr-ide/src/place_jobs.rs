//! Place jobs (R23): the file calls of a remote window off the UI thread.
//!
//! [`run`] is `App::run_place_job` of the plan, the general form of `run_ws_job`: in a remote
//! window the work runs on a thread of its own and the UI waits at most [`JOB_WAIT`]; an answer
//! that comes in time is applied at once, a later one by [`drain`] from `App::tick`, never while
//! a dialog, the palette or the folder picker is open (applying it then would replace what the
//! user is doing). A local window runs the work and its answer in place, as it always did.
//!
//! On top of it, the editor's file flows of a remote window (SEC-R8, AC-R7, AC-R8, AC-R13):
//! - open: `WorkspaceFs::open_doc`; a link that leads out of the workspace folder asks once per
//!   link (SEC-R12); a file over 16 MiB, a FIFO or a device is refused with a message (SEC-R13);
//! - save, save as, replace and keep mine: the bytes are taken on the UI thread and a shadow
//!   document over them is saved by the server; the real document is marked saved at the
//!   revision that was sent, so typing during a save stays unsaved. A server version other
//!   than the one the user was shown is never replaced without the question (SEC-R14);
//! - reload and the disk check, and the re-check of files that changed during a drop (AC-R14).
//!
//! Places (plan ssh-ws §1, M2): every job is about one place, fixed when it is made: the
//! document's `View.place` for a save, reload or check, the typed path's place for an open.
//! Its work goes to that place's [`PlaceFs`] with [`At`]s of that place and its keys are
//! `At`s, so a job never re-resolves its place through what is focused later, and two places'
//! files of the same path are two files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use remote_file::{FsFailure, doc_failure};
use sha2::{Digest, Sha256};
use vr_core::place::{At, PlaceId};
use vr_core::{Change, DiskState, DocError, Document, Transaction};
use vr_fs::{PlaceFs, PlaceSave, Seen};
use vr_remote::error::RemoteError;
use vr_remote::fs as remote_file;
use vr_remote::remote::LinkState;

use crate::app::App;
use crate::commands::dialog::{DialogAction, DocRef, reopen_with_error};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

/// How long the UI thread waits for a place job before it goes on and the answer is applied
/// when it comes (the 300 ms budget of the spec).
pub const JOB_WAIT: Duration = Duration::from_millis(300);

/// Whether a job's answer is applied right away (the caller still waits for it) or later from
/// [`drain`] (nobody waits: errors become notices).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Now,
    Late,
}

/// What a job that is still running holds: its answer once in, and what to do with it.
trait Pending {
    /// Takes the answer if it came; `Err(())` when the worker ended without one.
    fn poll(&mut self) -> Result<bool, ()>;
    fn apply(self: Box<Self>, app: &mut App);
}

struct Typed<T, F> {
    rx: Receiver<T>,
    held: Option<T>,
    then: F,
}

impl<T, R, F> Pending for Typed<T, F>
where
    F: FnOnce(&mut App, T, When) -> R,
{
    fn poll(&mut self) -> Result<bool, ()> {
        if self.held.is_some() {
            return Ok(true);
        }
        match self.rx.try_recv() {
            Ok(t) => {
                self.held = Some(t);
                Ok(true)
            }
            Err(TryRecvError::Empty) => Ok(false),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }

    fn apply(self: Box<Self>, app: &mut App) {
        let me = *self;
        if let Some(t) = me.held {
            (me.then)(app, t, When::Late);
        }
    }
}

/// Where a job stands.
enum Step {
    /// Its worker runs (or its answer waits to be applied).
    Running(Box<dyn Pending>),
    /// Not started: it waits for the earlier jobs on its paths ([`defer`]).
    Queued(Box<dyn FnOnce(&mut App)>),
}

/// A place job whose answer has not been applied yet.
pub struct PlaceJob {
    /// For the notices ("Open a.txt").
    what: String,
    /// The server files it reads or writes. A later job on one of them starts only after this
    /// one's answer was applied: the reads, checks and saves of one file run one at a time, in
    /// the order they were asked, so a read never moves the version a save expects under it
    /// (SEC-R14) and two saves of one file never race. Keys are `At`s: the same path on two
    /// places is two files and never orders one place's jobs behind the other's.
    keys: Vec<At>,
    step: Step,
    /// The text of the info notice that says this job waits ("waiting for the server", "waits
    /// for the earlier server call"): it goes when the job leaves the list, so it never says
    /// "waiting" next to the answer it waited for.
    notice: String,
}

impl std::fmt::Debug for PlaceJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaceJob")
            .field("what", &self.what)
            .field("keys", &self.keys)
            .finish()
    }
}

impl PlaceJob {
    /// A key is a file or a folder: a job on a folder (an explorer rename, move, copy or
    /// delete) shares every path below it, so it is ordered against the jobs on its files and on
    /// the open tabs under it.
    fn shares(&self, keys: &[At]) -> bool {
        self.keys
            .iter()
            .any(|k| keys.iter().any(|o| k.starts_with(o) || o.starts_with(k)))
    }
}

/// The jobs of a window not applied yet, oldest first.
#[derive(Debug, Default)]
pub struct PlaceJobs {
    list: Vec<PlaceJob>,
    /// While [`drain`] applies the job that stood at `.0`, with the list `.1` long once it was
    /// taken out: the jobs that answer starts take its place, so only the jobs before `.0` and
    /// those it started already come first.
    applying: Option<(usize, usize)>,
    /// Jobs the answer being applied put behind every other one; [`drain`] moves them to the
    /// end of the list.
    last: Vec<PlaceJob>,
    /// Counts the user's "Open as Picture" ([`crate::app::View::picture_ask`]).
    asked: u64,
}

/// Drops every job not applied yet (the workspace changed: their answers are about files of the
/// folder left), with their waiting notices. Workers still running end on their own; nobody
/// takes their answer.
pub fn clear(app: &mut App) {
    let jobs = std::mem::take(&mut app.place_jobs.list);
    app.place_jobs.applying = None;
    for job in jobs {
        forget_notice(app, &job.notice);
    }
}

/// Removes the waiting notice of a job that left the list (one of them when two jobs said the
/// same; nothing when it expired or was dismissed).
fn forget_notice(app: &mut App, text: &str) {
    let at = app
        .notices
        .iter()
        .position(|n| n.level == crate::app::NoticeLevel::Info && n.text == text);
    if let Some(at) = at {
        app.notices.remove(at);
        app.dirty = true;
    }
}

/// Whether a job on one of `keys` that comes before a new one has not been applied yet.
fn blocked(app: &App, keys: &[At]) -> bool {
    let jobs = &app.place_jobs;
    match jobs.applying {
        Some((at, len)) => {
            let at = at.min(jobs.list.len());
            let len = len.clamp(at, jobs.list.len());
            jobs.list[..at]
                .iter()
                .chain(&jobs.list[len..])
                .any(|j| j.shares(keys))
        }
        None => jobs.list.iter().any(|j| j.shares(keys)),
    }
}

/// Whether, while [`drain`] applies an answer, a job on one of `keys` asked after it waits.
fn later_waits(app: &App, keys: &[At]) -> bool {
    let jobs = &app.place_jobs;
    jobs.applying
        .and_then(|(at, len)| jobs.list.get(at..len))
        .is_some_and(|later| later.iter().any(|j| j.shares(keys)))
}

/// A tab's document as a key beside its file: the tab's path changes under a waiting job (a
/// rename, a Save As), its document does not. The name holds a NUL byte, so no file has it and
/// no folder is above it.
fn doc_key(place: PlaceId, doc: u64) -> At {
    At::new(place, format!("\0doc{doc}"))
}

/// Queues `start` behind the jobs on `keys`; [`drain`] calls it once their answers are applied.
fn defer(app: &mut App, what: String, keys: Vec<At>, start: impl FnOnce(&mut App) + 'static) {
    let notice = app.tf("rfile.queued", &[("what", &what)]);
    app.info(notice.clone());
    app.place_jobs.list.push(PlaceJob {
        what,
        keys,
        step: Step::Queued(Box::new(start)),
        notice,
    });
    app.dirty = true;
}

/// Runs `work` and gives its result to `then`, for the place the window's own tree shows
/// (LOCAL): both at once. (An SSH place's work runs on a thread; see [`run_on`].)
pub fn run<T, R>(
    app: &mut App,
    what: String,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut App, T, When) -> R + 'static,
) -> Option<R>
where
    T: Send + 'static,
    R: 'static,
{
    run_on(app, PlaceId::LOCAL, Vec::new(), what, work, then)
}

/// [`run`] for an explorer operation of `place` on its paths `keys` (files or folders, with
/// the paths it creates): it starts only after the earlier jobs on those paths and below them
/// were applied, and a later file job there waits for it. So a late save never recreates a
/// file the explorer deleted or renamed meanwhile, and a save asked after the operation goes
/// to the path the tab has by then. A queued operation's answer always comes with
/// [`When::Late`]. The keys are `place`'s `At`s: the same path of another place is another
/// file and never orders this job.
pub fn run_paths<T, R>(
    app: &mut App,
    place: PlaceId,
    keys: Vec<PathBuf>,
    what: String,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut App, T, When) -> R + 'static,
) -> Option<R>
where
    T: Send + 'static,
    R: 'static,
{
    let keys: Vec<At> = keys.into_iter().map(|k| At::new(place, k)).collect();
    if !blocked(app, &keys) {
        return run_on(app, place, keys, what, work, then);
    }
    // `drain` starts it only when no earlier job shares one of its paths.
    defer(app, what.clone(), keys.clone(), move |app| {
        run_on(app, place, keys, what, work, move |app, t, _| {
            then(app, t, When::Late);
        });
    });
    None
}

/// [`run`] for a job of `place` on its files `keys`. The caller checked [`blocked`] first (and
/// queued itself with [`defer`] when it was), so this job is the next one on those files. A
/// LOCAL job runs at once on the UI thread, as a local window always did; a server place's
/// on a thread.
fn run_on<T, R>(
    app: &mut App,
    place: PlaceId,
    keys: Vec<At>,
    what: String,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut App, T, When) -> R + 'static,
) -> Option<R>
where
    T: Send + 'static,
    R: 'static,
{
    if place.is_local() {
        let t = work();
        return Some(then(app, t, When::Now));
    }
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("vr-place-job".into())
        .spawn(move || {
            let _ = tx.send(work());
        });
    if let Err(e) = spawned {
        let e = e.to_string();
        app.error(app.tf("rfile.no_thread", &[("what", &what), ("error", &e)]));
        return None;
    }
    match rx.recv_timeout(JOB_WAIT) {
        Ok(t) => Some(then(app, t, When::Now)),
        Err(RecvTimeoutError::Disconnected) => {
            app.error(app.tf("rfile.stopped", &[("what", &what)]));
            None
        }
        Err(RecvTimeoutError::Timeout) => {
            let notice = app.tf("rfile.waiting", &[("what", &what)]);
            app.info(notice.clone());
            app.place_jobs.list.push(PlaceJob {
                what,
                keys,
                step: Step::Running(Box::new(Typed {
                    rx,
                    held: None,
                    then,
                })),
                notice,
            });
            app.dirty = true;
            None
        }
    }
}

/// Applies the answers of jobs that came in and starts the queued jobs whose turn it is (event
/// loop, through `App::tick`; never waits for a worker). They wait while [`held`]; a job also
/// waits for every earlier job that shares one of its files.
pub fn drain(app: &mut App) {
    let mut at = 0;
    while at < app.place_jobs.list.len() {
        let held = held(app);
        let jobs = &mut app.place_jobs.list;
        let (earlier, rest) = jobs.split_at_mut(at);
        let job = &mut rest[0];
        let ready = if earlier.iter().any(|e| e.shares(&job.keys)) {
            Ok(false)
        } else {
            match &mut job.step {
                Step::Running(p) => p.poll(),
                Step::Queued(_) => Ok(true),
            }
        };
        match ready {
            Ok(true) if !held => {
                let job = app.place_jobs.list.remove(at);
                forget_notice(app, &job.notice);
                let len = app.place_jobs.list.len();
                app.place_jobs.applying = Some((at, len));
                match job.step {
                    Step::Running(p) => p.apply(app),
                    Step::Queued(start) => start(app),
                }
                app.place_jobs.applying = None;
                app.dirty = true;
                let jobs = &mut app.place_jobs.list;
                if jobs.len() < len {
                    // Cleared by the answer (workspace switch): nothing older is left.
                    return;
                }
                // What the answer started takes its place, before the later jobs on its files.
                let added: Vec<PlaceJob> = jobs.drain(len..).collect();
                let n = added.len();
                jobs.splice(at..at, added);
                jobs.append(&mut app.place_jobs.last);
                at += n;
            }
            Ok(_) => at += 1,
            Err(()) => {
                let job = app.place_jobs.list.remove(at);
                forget_notice(app, &job.notice);
                app.error(app.tf("rfile.stopped", &[("what", &job.what)]));
            }
        }
    }
}

/// An open dialog, palette or folder picker holds the answers of place jobs back.
pub fn held(app: &App) -> bool {
    app.dialog.is_some() || app.palette.is_some() || app.folder_picker.is_some()
}

/// Place jobs whose answer has not been applied yet (queued ones included).
pub fn pending(app: &App) -> usize {
    app.place_jobs.list.len()
}

/// Running jobs whose worker answered (the answer not applied yet): lets a test act between a
/// worker's end and its answer being applied.
#[cfg(test)]
pub fn answered(app: &mut App) -> usize {
    app.place_jobs
        .list
        .iter_mut()
        .map(|j| match &mut j.step {
            Step::Running(p) => p.poll() == Ok(true),
            Step::Queued(_) => false,
        })
        .filter(|&ready| ready)
        .count()
}

// ---- helpers --------------------------------------------------------------------------------------

/// A server path as notices show it (SEC-R10).
fn shown(app: &App, p: &Path) -> String {
    sanitize(&app.display_path(p))
}

/// [`shown`] relative to `place`'s own folders (a path string only, nothing is read).
fn shown_at(app: &App, place: PlaceId, p: &Path) -> String {
    match workspace_of(app, place) {
        Some(ws) => sanitize(&ws.display_path(p)),
        None => sanitize(&p.display().to_string()),
    }
}

/// Whether `place` can take a call now: LOCAL always; an SSH place while it is live and
/// connected.
pub(crate) fn connected(app: &App, place: PlaceId) -> bool {
    if place.is_local() {
        return true;
    }
    app.places
        .ssh(place)
        .and_then(|s| s.live())
        .is_some_and(|l| matches!(l.remote.state(), LinkState::Connected))
}

/// The file system of `place` for a job's worker: LOCAL's, or the SSH place's own (it takes
/// only that place's `At`s and documents); `None` for a place that is gone or disconnected.
fn fs_of(app: &App, place: PlaceId) -> Option<PlaceFs> {
    app.places.fs(place)
}

/// What a job reports when its place has no file system any more (closed or disconnected).
fn place_gone() -> DocError {
    DocError::Io(std::io::Error::new(
        std::io::ErrorKind::NotConnected,
        "the place is not connected",
    ))
}

/// The folders of `place` as the window knows them: LOCAL's `App.workspace`, an SSH place's
/// own folders; `None` for a place not in the window.
pub(crate) fn workspace_of(app: &App, place: PlaceId) -> Option<&crate::workspace::Workspace> {
    if place.is_local() {
        return Some(&app.workspace);
    }
    app.places.ssh(place).map(|s| &s.ws)
}

/// The link was down when the call was made.
fn is_disconnected(e: &DocError) -> bool {
    matches!(e, DocError::Io(io) if io.kind() == std::io::ErrorKind::NotConnected)
}

/// `RemoteFs` encodes an absent file as this one-byte version.
fn is_absent(seen: &Seen) -> bool {
    seen.as_remote() == Some(&[0u8][..])
}

/// An error of a remote call as a notice text.
fn error_text(app: &App, e: &DocError) -> String {
    sanitize(&crate::i18n::doc_error(app.lang(), e))
}

/// `stem (conflict).ext` next to `target`, numbered from 2 while an open tab of `place` holds
/// the name. Whether the server has such a file is found out by the first save, which expects
/// none.
fn conflict_path(app: &App, place: PlaceId, target: &Path) -> PathBuf {
    (1..)
        .map(|n| {
            // OsString pieces: a name that is not UTF-8 keeps its bytes.
            let mut name = target.file_stem().unwrap_or_default().to_os_string();
            name.push(if n == 1 {
                " (conflict)".to_string()
            } else {
                format!(" (conflict {n})")
            });
            if let Some(ext) = target.extension() {
                name.push(".");
                name.push(ext);
            }
            target.with_file_name(name)
        })
        .find(|p| find(app, place, p).is_none())
        .expect("a free name")
}

/// The tab of `place`'s file `path`: a tab of another place on the same path is another file.
fn find(app: &App, place: PlaceId, path: &Path) -> Option<usize> {
    app.docs
        .iter()
        .zip(&app.views)
        .position(|(d, v)| v.place == place && d.path.as_deref() == Some(path))
}

/// The place of document `i` (see [`crate::commands::file::doc_place`]).
fn place_of(app: &App, i: usize) -> PlaceId {
    crate::commands::file::doc_place(app, i)
}

/// Unanswered texts a tab remembers ([`crate::app::View`]); one more forgets the oldest.
const MAX_UNANSWERED: usize = 16;

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// `fresh` (just read from the server) in place of document `i`'s text, as one undo step; the
/// document is then saved at that text.
fn apply_fresh(app: &mut App, i: usize, fresh: Document) {
    app.views[i].unanswered.clear();
    let doc = &mut app.docs[i];
    let text = fresh.buffer.text().to_string();
    if doc.buffer.text() != text.as_str() {
        let sel = doc.buffer.selection().clone();
        let len = doc.buffer.text().len_chars();
        doc.buffer.break_undo_group();
        doc.buffer
            .apply(Transaction::new(vec![Change::new(0, len, text)]).with_selection(sel));
        doc.buffer.break_undo_group();
    }
    doc.line_ending = fresh.line_ending;
    doc.encoding = fresh.encoding;
    doc.read_only = fresh.read_only;
    doc.highlight = fresh.highlight;
    let rev = doc.buffer.revision();
    doc.mark_saved_at(rev);
    app.syntax.reset(i);
}

/// The server has the bytes `sha` in the file of tab `i`. When the tab sent them and got no
/// answer, the text it sent then is the saved one now; the revision of that text. A "changed"
/// mark stays: it may stand for a version read since that the tab does not hold.
fn saved_late(app: &mut App, i: usize, sha: [u8; 32]) -> Option<u64> {
    let sent = &app.views[i].unanswered;
    let rev = sent.iter().rfind(|(s, _)| *s == sha)?.1;
    let doc = &mut app.docs[i];
    let marked = doc.disk_state == DiskState::ChangedOnDisk;
    doc.mark_saved_at(rev);
    if marked {
        doc.set_disk_state(DiskState::ChangedOnDisk);
    }
    app.dirty = true;
    Some(rev)
}

/// The server may have a text of tab `i` that it was sent, or the one before: until an answer
/// tells, the tab is modified at every text, also when it is undone to its last saved one. The
/// next save that works, read that is taken or [`saved_late`] ends that.
fn saved_nowhere(app: &mut App, i: usize) {
    let doc = &mut app.docs[i];
    let state = doc.disk_state;
    // No text has this revision.
    doc.mark_saved_at(u64::MAX);
    doc.set_disk_state(state);
    app.dirty = true;
}

/// [`saved_late`] for the file as `fresh` was just read from it.
fn read_own_save(app: &mut App, i: usize, fresh: &Document) -> bool {
    let bytes = fresh.to_bytes();
    bytes.is_ok_and(|b| saved_late(app, i, sha256(&b)).is_some())
}

// ---- open -----------------------------------------------------------------------------------------

/// Opens the file `path` of `place` in a new tab, fixed now: the open's job, its tab and the
/// tab's later saves stay on that place whatever is focused when the answer comes.
/// `allow_outside`: the user said yes to reading through this link out of the workspace
/// folder (recorded for the link by `RemoteFs`). `Some(Err(text))` when the answer came in
/// time and the file could not be opened (the caller shows it), `Some(Ok)` when it opened or a
/// question opened instead, `None` while it runs.
pub fn open_at(
    app: &mut App,
    place: PlaceId,
    path: PathBuf,
    allow_outside: bool,
) -> Option<Result<(), String>> {
    open_at_then(app, place, path, allow_outside, |_, _| {})
}

/// [`open_at`] that also calls `done` with whether a tab of `place` on `path` is open once
/// the open is over: at once, or when a queued or late open ends. A caller that reserved
/// something for the tab (the replace gate) releases it there; `done` is dropped uncalled
/// when a server's worker could not run at all, and when [`clear`] drops a queued
/// or running open (a workspace switch or a disconnect).
pub fn open_at_then(
    app: &mut App,
    place: PlaceId,
    path: PathBuf,
    allow_outside: bool,
    done: impl FnOnce(&mut App, bool) + 'static,
) -> Option<Result<(), String>> {
    open_form(app, place, path, allow_outside, false, done)
}

/// [`open_at_then`] that opens an SVG as text, in place of its picture when that is open;
/// `done` is told whether the text is open. The picture stays until the text is there.
pub fn open_text_at_then(
    app: &mut App,
    place: PlaceId,
    path: PathBuf,
    allow_outside: bool,
    done: impl FnOnce(&mut App, bool) + 'static,
) -> Option<Result<(), String>> {
    open_form(app, place, path, allow_outside, true, done)
}

/// The tab of `place`'s file `path` in the asked form: with `as_text`, an SVG's picture is not.
fn find_form(app: &App, place: PlaceId, path: &Path, as_text: bool) -> Option<usize> {
    find(app, place, path).filter(|&i| !(as_text && crate::media::svg_picture(app, i)))
}

fn open_form(
    app: &mut App,
    place: PlaceId,
    path: PathBuf,
    allow_outside: bool,
    as_text: bool,
    done: impl FnOnce(&mut App, bool) + 'static,
) -> Option<Result<(), String>> {
    if let Some(i) = find(app, place, &path).filter(|_| as_text) {
        keep_text(app, i);
    }
    // Already open: a second read would move the version the open tab's saves expect.
    if let Some(i) = find_form(app, place, &path, as_text) {
        if allow_outside {
            crate::media::allow_outside(app, i);
        } else {
            crate::media::opened_again(app, i);
        }
        app.set_active(i);
        done(app, true);
        return Some(Ok(()));
    }
    let what = app.tf("rfile.job_open", &[("name", &shown(app, &path))]);
    let keys = vec![At::new(place, path.clone())];
    if blocked(app, &keys) {
        defer(app, what, keys, move |app| {
            if let Some(Err(msg)) = open_form(app, place, path, allow_outside, as_text, done) {
                app.error(msg);
            }
        });
        return None;
    }
    // A picture's tab opens at once and reads its file itself, also after a reconnect.
    if !(as_text && crate::media::svg_name(&path))
        && workspace_of(app, place).is_some()
        && let Some(opened) = crate::media::open(app, place, &path, allow_outside)
    {
        let r = match opened {
            Ok(doc) => {
                add_doc_at(app, place, doc, &path);
                Ok(())
            }
            Err(e) => Err(format!("{}: {}", shown(app, &path), error_text(app, &e))),
        };
        done(app, r.is_ok());
        return Some(r);
    }
    let fs = fs_of(app, place);
    let max = app.settings.max_highlight_bytes;
    let at = At::new(place, path.clone());
    run_on(
        app,
        place,
        keys,
        what,
        move || match fs {
            Some(fs) => fs.open_doc(&at, max, allow_outside),
            None => Err(place_gone()),
        },
        move |app, r, when| {
            let r = finish_open(app, place, &path, r, when, as_text);
            // A late failure is reported by `finish_open` and returns `Ok`: the tab decides.
            let opened = find_form(app, place, &path, as_text).is_some();
            done(app, opened);
            r
        },
    )
}

/// The user chose to see the SVG of tab `i` as a picture, in the same tab. Refused while the tab
/// holds the only copy of its text: unsaved changes, or a file that is gone.
pub fn open_as_picture(app: &mut App, i: usize) {
    let Some(view) = app.views.get_mut(i) else {
        return;
    };
    app.place_jobs.asked += 1;
    let ask = app.place_jobs.asked;
    view.picture_ask = ask;
    app.set_active(i);
    to_picture(app, DocRef::of(app, i), ask);
}

/// The user chose the text of tab `i`: an "Open as Picture" still on its way changes nothing
/// any more. A queued open that [`drain`] starts is an older choice and does not count.
pub(crate) fn keep_text(app: &mut App, i: usize) {
    if app.place_jobs.applying.is_none()
        && let Some(view) = app.views.get_mut(i)
    {
        view.picture_ask = 0;
    }
}

/// Does the "Open as Picture" `ask` unless a later choice replaced it. The switch gives the tab
/// a new document, which no job begun for the old one finds: jobs that wait for the document or
/// on the file go first. A server's file is read once before the text goes.
fn to_picture(app: &mut App, doc_ref: DocRef, ask: u64) {
    let Some(i) = asked_tab(app, &doc_ref, ask) else {
        return;
    };
    if !crate::media::svg_text(app, i) {
        // A save or a rename before it gave the file another kind of name.
        if !crate::media::is(app, i) {
            app.info(app.t("media.svg_only"));
        }
        return;
    }
    let Some(path) = app.docs[i].path.clone() else {
        return;
    };
    let name = shown(app, &path);
    let place = place_of(app, i);
    let at = At::new(place, path.clone());
    let keys = vec![at.clone(), doc_key(place, doc_ref.id)];
    let what = app.tf("rfile.job_open", &[("name", &name)]);
    if later_waits(app, &keys) {
        defer(app, what, keys, move |app| to_picture(app, doc_ref, ask));
        if let Some(job) = app.place_jobs.list.pop() {
            app.place_jobs.last.push(job);
        }
        return;
    }
    if only_copy(app, i) {
        return;
    }
    if blocked(app, &keys) {
        defer(app, what, keys, move |app| to_picture(app, doc_ref, ask));
        return;
    }
    if place.is_local() {
        return show_picture(app, i, &path);
    }
    if !connected(app, place) {
        return app.warn(app.tf("rfile.not_opened_disconnected", &[("name", &name)]));
    }
    let fs = fs_of(app, place);
    run_on(
        app,
        place,
        keys.clone(),
        what,
        move || {
            let fs = fs.ok_or_else(place_gone)?;
            // `read_media` counts as "seen as a picture", but the text may stay in the tab: only
            // for a link out of the folder, which nothing else reads after the user's yes.
            match fs.read_bytes(&at, vr_media::MAX_SVG_FILE) {
                Err(e) if matches!(doc_failure(&e), Some(FsFailure::OutsideRoot { .. })) => {
                    fs.read_media(&at, vr_media::MAX_SVG_FILE, false)
                }
                r => r,
            }
            .map(|_| ())
        },
        move |app, r, _| {
            let Some(i) = asked_tab(app, &doc_ref, ask) else {
                return;
            };
            if later_waits(app, &keys) || app.docs[i].path.as_deref() != Some(path.as_path()) {
                return to_picture(app, doc_ref, ask);
            }
            match r {
                // Typed into while the read ran: the text stays.
                Ok(()) if only_copy(app, i) => {}
                Ok(()) => show_picture(app, i, &path),
                Err(e) if is_disconnected(&e) => {
                    app.warn(app.tf("rfile.not_opened_disconnected", &[("name", &name)]));
                }
                Err(DocError::Io(io)) if io.kind() == std::io::ErrorKind::NotFound => {
                    app.docs[i].set_disk_state(DiskState::DeletedOnDisk);
                    app.warn(app.t("media.gone"));
                }
                Err(DocError::Io(io)) if io.kind() == std::io::ErrorKind::FileTooLarge => {
                    app.error(format!("{name}: {}", app.t("media.too_large")));
                }
                Err(e) => app.error(format!("{name}: {}", error_text(app, &e))),
            }
        },
    );
}

/// The tab of `doc_ref` while `ask` is still the user's last choice for it.
fn asked_tab(app: &App, doc_ref: &DocRef, ask: u64) -> Option<usize> {
    doc_ref
        .find(app)
        .filter(|&i| app.views[i].picture_ask == ask)
}

/// Whether tab `i` holds the only copy of its text; says so when it does.
fn only_copy(app: &mut App, i: usize) -> bool {
    let doc = &app.docs[i];
    if doc.is_modified() {
        let name = doc.path.as_deref().map(|p| shown(app, p));
        let name = name.unwrap_or_default();
        app.warn(app.tf("media.svg_unsaved", &[("name", &name)]));
        return true;
    }
    if doc.disk_state == DiskState::DeletedOnDisk {
        app.warn(app.t("media.gone"));
        return true;
    }
    false
}

/// Puts the picture of `path` in the place of its text in tab `i`.
fn show_picture(app: &mut App, i: usize, path: &Path) {
    let place = place_of(app, i);
    // place: guarded (LOCAL's file only; a server's was read by the caller)
    let size = place.is_local().then(|| std::fs::metadata(path).ok());
    if size
        .flatten()
        .is_some_and(|m| m.len() > vr_media::MAX_SVG_FILE)
    {
        let name = shown(app, path);
        return app.error(format!("{name}: {}", app.t("media.too_large")));
    }
    match crate::media::open(app, place, path, false) {
        Some(Ok(doc)) => app.replace_doc(i, doc),
        Some(Err(e)) => {
            let name = shown(app, path);
            app.error(format!("{name}: {}", error_text(app, &e)));
        }
        None => {}
    }
}

/// Holds the files `keys` like a job still on its way, so an open on them is queued behind
/// it until the next [`drain`].
#[cfg(test)]
pub fn hold(app: &mut App, keys: Vec<At>) {
    defer(app, "hold".into(), keys, |_| {});
}

/// Shows `doc`, just read from `place`, in a new active tab of that place. LOCAL keeps
/// `App::add_doc` (its watcher and recent list); an SSH place's tab gets no local recent
/// entry and is watched by that place's own watches only (SEC-S1); a watch that cannot start
/// is named once, made safe to show.
fn add_doc_at(app: &mut App, place: PlaceId, mut doc: Document, path: &Path) {
    if place.is_local() {
        return app.add_doc(doc, path);
    }
    doc.buffer.set_options(app.buffer_options());
    let mut failed = None;
    if let Some(w) = app.watcher_of(place) {
        doc.set_own_writes(w.own_writes());
        // place: guarded (`watcher_of(place)`: the document's own place's watches)
        if let Err(e) = w.watch(path) {
            failed = Some(sanitize(&e.to_string()));
        }
    }
    if let Some(e) = failed {
        app.warn(app.tf("app.watch_failed", &[("error", &e)]));
    }
    let media = crate::media::holds(app, &doc);
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        media,
        place,
        ..Default::default()
    });
    app.set_active(app.docs.len() - 1);
    app.sync_syntax();
    app.sync_place();
}

fn finish_open(
    app: &mut App,
    place: PlaceId,
    path: &Path,
    r: Result<Document, DocError>,
    when: When,
    as_text: bool,
) -> Result<(), String> {
    // A tab on the path appeared meanwhile. This read set the version its saves expect, so a
    // tab that does not hold exactly these bytes asks before its next save.
    if let Some(i) = find_form(app, place, path, as_text) {
        let tab = &app.docs[i];
        let moved = r
            .as_ref()
            .is_ok_and(|d| tab.is_modified() || d.buffer.text() != tab.buffer.text());
        if moved && !crate::media::is(app, i) {
            app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
        }
        app.set_active(i);
        return Ok(());
    }
    let e = match r {
        Ok(doc) => {
            // Still open here: the SVG's picture, which the text takes the tab of.
            match find(app, place, path) {
                // The user chose the picture again meanwhile.
                Some(i) if app.views[i].picture_ask != 0 => {}
                Some(i) => {
                    app.set_active(i);
                    app.replace_doc(i, doc);
                }
                None => add_doc_at(app, place, doc, path),
            }
            return Ok(());
        }
        Err(e) => e,
    };
    let name = shown(app, path);
    // The link question's answer reopens the file on its own place (the dialog action holds
    // the place).
    if let Some(FsFailure::OutsideRoot { target, .. }) = doc_failure(&e) {
        ask_outside(app, place, path, target, as_text);
        return Ok(());
    }
    let msg = match &e {
        DocError::Io(io) if io.kind() == std::io::ErrorKind::FileTooLarge => {
            app.tf("rfile.too_large", &[("name", &name)])
        }
        _ if matches!(
            doc_failure(&e),
            Some(FsFailure::Remote(RemoteError::Rpc(
                vr_proto::msg::RpcError::NotRegular
            )))
        ) =>
        {
            app.tf("rfile.not_regular", &[("name", &name)])
        }
        _ if is_disconnected(&e) => app.tf("rfile.not_opened_disconnected", &[("name", &name)]),
        _ => format!("{name}: {}", error_text(app, &e)),
    };
    match when {
        When::Now => Err(msg),
        When::Late => {
            app.error(msg);
            Ok(())
        }
    }
}

/// Characters of a link target the question shows.
const TARGET_MAX: usize = 120;

/// "This link leads out of the workspace folder: open it?" (SEC-R12). `target` is the link
/// text the server reported: shown made visible and cut, never logged (SEC-R26). `as_text`: a
/// yes opens an SVG as text.
pub(crate) fn ask_outside(
    app: &mut App,
    place: PlaceId,
    path: &Path,
    target: &[u8],
    as_text: bool,
) {
    let mut target = sanitize(&String::from_utf8_lossy(target));
    if target.chars().count() > TARGET_MAX {
        target = target.chars().take(TARGET_MAX - 1).collect();
        target.push('…');
    }
    if target.is_empty() {
        target = "?".to_string();
    }
    let host = crate::remote::host(app, place);
    let message = app.tf(
        "rfile.outside_ask",
        &[
            ("name", &shown_at(app, place, path)),
            ("target", &target),
            ("host", &host),
        ],
    );
    let mut dialog = ConfirmDialog::new(
        app.t("rfile.outside_title"),
        message,
        &[app.t("rfile.outside_open"), app.t("dialog.cancel")],
    );
    dialog.selected = 1;
    let path = path.to_path_buf();
    let action = if as_text {
        DialogAction::OpenOutsideText(place, path)
    } else {
        DialogAction::OpenOutside(place, path)
    };
    app.open_dialog(DialogWidget::Confirm(dialog), action);
}

// ---- save -----------------------------------------------------------------------------------------

/// What follows a successful save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSave {
    Nothing,
    /// Close the tab (Save on the close question).
    Close,
}

/// How a save job writes.
enum How {
    Checked,
    OverwriteSeen(Seen),
    /// To another path: replacing only `Seen` there, or whatever is there (`None`: the caller
    /// confirmed it).
    As(PathBuf, Option<Seen>),
}

/// The answer of a save job: the write's result and, after a refused write, the server's
/// version now (for the question).
struct Wrote {
    result: Result<(), DocError>,
    /// The sha256 of the bytes to write.
    sha: [u8; 32],
    seen: Option<Result<Seen, DocError>>,
}

/// What [`start_save`] needs from the UI thread.
struct SaveJob {
    doc: DocRef,
    /// The document's own path (where the version it holds lives).
    own: PathBuf,
    target: PathBuf,
    how: How,
    after: AfterSave,
}

/// Saves document `i` to its own server file (ctrl+s, Save on close, recreate).
pub fn save_remote(
    app: &mut App,
    i: usize,
    after: AfterSave,
) -> crate::commands::file::SaveOutcome {
    use crate::commands::file::SaveOutcome;
    let Some(doc) = app.docs.get(i) else {
        return SaveOutcome::Failed;
    };
    let Some(path) = doc.path.clone() else {
        app.error(app.tf("file.no_name", &[("name", &app.t("file.untitled"))]));
        return SaveOutcome::Failed;
    };
    start_save(
        app,
        SaveJob {
            doc: DocRef::of(app, i),
            own: path.clone(),
            target: path,
            how: How::Checked,
            after,
        },
    )
    .unwrap_or(SaveOutcome::Pending)
}

/// Runs a save job; `None` while it runs or waits for an earlier job on its files (it then
/// starts from [`drain`], deciding again with the tab as it is by then).
fn start_save(app: &mut App, mut job: SaveJob) -> Option<crate::commands::file::SaveOutcome> {
    use crate::commands::file::SaveOutcome;
    let i = job.doc.find(app)?;
    if crate::media::refuse(app, i) {
        return Some(SaveOutcome::Failed);
    }
    // A plain save goes to the path the tab has when it starts: an explorer rename or move
    // applied while it waited moved the tab, and the old path must not be written again.
    if matches!(job.how, How::Checked)
        && job.own == job.target
        && let Some(now) = app.docs[i].path.clone()
    {
        job.own = now.clone();
        job.target = now;
    }
    // The document's own place, for the job's whole life: its own file and the Save As target
    // are both files of that place.
    let place = place_of(app, i);
    let name = shown(app, &job.target);
    let mut keys = vec![At::new(place, job.own.clone()), doc_key(place, job.doc.id)];
    if job.target != job.own {
        keys.push(At::new(place, job.target.clone()));
    }
    if blocked(app, &keys) {
        let what = app.tf("rfile.job_save", &[("name", &name)]);
        defer(app, what, keys, move |app| {
            start_save(app, job);
        });
        return None;
    }
    // A version the user has not seen is never replaced by a plain save: the question first.
    if matches!(job.how, How::Checked) && app.docs[i].disk_state == DiskState::ChangedOnDisk {
        ask_change(app, i, true, None);
        return Some(SaveOutcome::Prompted);
    }
    // AC-R13: nothing is sent while the link is down; the tab stays modified.
    if !connected(app, place) {
        app.warn(app.tf("rfile.not_saved_disconnected", &[("name", &name)]));
        return Some(SaveOutcome::Failed);
    }
    let doc = &mut app.docs[i];
    // Read-only documents (a display decoding) are refused before anything is sent.
    let bytes = match doc.to_bytes() {
        Ok(b) => b,
        Err(e) => {
            let error = error_text(app, &e);
            app.error(app.tf("file.save_failed", &[("name", &name), ("error", &error)]));
            return Some(SaveOutcome::Failed);
        }
    };
    doc.buffer.break_undo_group();
    let rev = doc.buffer.revision();
    let fs = fs_of(app, place);
    let max = app.settings.max_highlight_bytes;
    let own = job.own.clone();
    let target = job.target.clone();
    let how = job.how;
    let what = app.tf("rfile.job_save", &[("name", &name)]);
    let (doc_ref, after) = (job.doc, job.after);
    run_on(
        app,
        place,
        keys,
        what,
        move || {
            let sha = sha256(&bytes);
            let Some(fs) = fs else {
                let wrote = Wrote {
                    result: Err(place_gone()),
                    sha,
                    seen: None,
                };
                return (wrote, how, target);
            };
            let own_at = At::new(place, own.clone());
            // The shadow is the document as sent; the real one stays with the UI thread. It is
            // a server document (`Backing::External`): the place's file system refuses it on any
            // other place, so the bytes can only reach this place's file.
            let result = Document::from_bytes(&own, bytes, max).and_then(|mut shadow| {
                match &how {
                    How::Checked => fs.save_doc(&mut shadow, PlaceSave::Checked(&own_at)),
                    How::OverwriteSeen(seen) => {
                        fs.save_doc(&mut shadow, PlaceSave::OverwriteSeen(&own_at, seen))
                    }
                    How::As(p, Some(seen)) => {
                        let to = At::new(place, p.clone());
                        fs.save_doc(&mut shadow, PlaceSave::AsSeen(&to, seen))
                    }
                    How::As(p, None) => {
                        let to = At::new(place, p.clone());
                        fs.save_doc(&mut shadow, PlaceSave::As(&to))
                    }
                }
                .map(|_| ())
            });
            let seen = matches!(result, Err(DocError::ChangedOnDisk))
                .then(|| fs.seen(&At::new(place, target.clone())));
            (Wrote { result, sha, seen }, how, target)
        },
        move |app, (wrote, how, target), when| {
            finish_save(app, &doc_ref, rev, &target, how, wrote, after, when)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_save(
    app: &mut App,
    doc_ref: &DocRef,
    rev: u64,
    target: &Path,
    how: How,
    wrote: Wrote,
    after: AfterSave,
    when: When,
) -> crate::commands::file::SaveOutcome {
    use crate::commands::file::SaveOutcome;
    let name = shown(app, target);
    let Some(i) = doc_ref.find(app) else {
        // The tab closed meanwhile; the write itself is done (or reported nowhere to keep).
        return SaveOutcome::Failed;
    };
    let unanswered = &mut app.views[i].unanswered;
    match &wrote.result {
        Ok(()) => unanswered.clear(),
        Err(DocError::Io(e)) if app.docs[i].path.as_deref() == Some(target) => {
            unanswered.push((wrote.sha, rev));
            let over = unanswered.len().saturating_sub(MAX_UNANSWERED);
            unanswered.drain(..over);
            // The link may stay up, and then no reconnect tells what became of the save.
            if e.kind() == std::io::ErrorKind::TimedOut {
                saved_nowhere(app, i);
            }
        }
        Err(_) => {}
    }
    match wrote.result {
        Ok(()) => {
            let old = app.docs[i].path.clone();
            let place = place_of(app, i);
            // The watches and the tree noted below are the place's own: another place's paths
            // never go to them.
            if old.as_deref() != Some(target) {
                // Save As: the tab takes the new path. Another tab on it closes, unless it was
                // edited while the save ran: then it stays under a free "(conflict)" name, so
                // one path never has two tabs (the server version, the watch and the checks of
                // a path reach one tab only), and saving it writes a new file, never over this
                // save (no server version is known for that name, so the file must be absent).
                app.docs[i].path = Some(target.to_path_buf());
                // The tab is now a file of the place the bytes went to: a LOCAL tab without a
                // file of the old remote window (`doc_place` B5) would otherwise read as LOCAL
                // once it has a path, and its next plain save would miss the server.
                if let Some(v) = app.views.get_mut(i) {
                    v.place = place;
                }
                let mut kept = Vec::new();
                for j in crate::commands::file::other_tabs_on(app, i, target)
                    .into_iter()
                    .rev()
                {
                    if app.docs[j].is_modified() {
                        let free = conflict_path(app, place, target);
                        app.docs[j].path = Some(free.clone());
                        app.docs[j].set_disk_state(DiskState::InSync);
                        kept.push(format!("{name} → {}", shown(app, &free)));
                        app.rewatch(place, Some(target), &free);
                    } else {
                        app.close_doc(j);
                    }
                }
                if !kept.is_empty() {
                    app.warn(app.tf("rfile.kept_changed", &[("list", &kept.join(", "))]));
                }
                app.rewatch(place, old.as_deref(), target);
            }
            let Some(i) = doc_ref.find(app) else {
                return SaveOutcome::Saved;
            };
            app.docs[i].mark_saved_at(rev);
            crate::commands::explorer::note_written_at(app, place, target);
            app.dirty = true;
            if after == AfterSave::Close {
                // Text typed after the bytes went out is in no file yet: the tab stays.
                if app.docs[i].is_modified() {
                    app.warn(app.tf("rfile.changed_while_saving", &[("name", &name)]));
                } else {
                    app.close_doc(i);
                }
            }
            SaveOutcome::Saved
        }
        Err(DocError::ChangedOnDisk) => {
            let seen = wrote.seen.and_then(Result::ok);
            match how {
                How::As(..) => {
                    let msg = app.tf("file.changed_nothing_replaced", &[("name", &name)]);
                    app.warn(msg.clone());
                    open_replace(app, i, target.to_path_buf(), seen, Some(msg));
                }
                How::OverwriteSeen(_) => {
                    let msg = app.tf("file.changed_again", &[("name", &name)]);
                    app.warn(msg.clone());
                    app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
                    open_change(app, i, true, seen, Some(msg));
                }
                How::Checked => {
                    app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
                    open_change(app, i, true, seen, None);
                }
            }
            SaveOutcome::Prompted
        }
        Err(e) if is_disconnected(&e) => {
            app.warn(app.tf("rfile.not_saved_disconnected", &[("name", &name)]));
            SaveOutcome::Failed
        }
        Err(e) => {
            let error = error_text(app, &e);
            let msg = app.tf("file.save_failed", &[("name", &name), ("error", &error)]);
            match how {
                // The question comes back with the reason in it (as locally).
                How::OverwriteSeen(seen) if when == When::Now || app.dialog.is_none() => {
                    open_change(app, i, true, Some(seen), Some(msg))
                }
                _ => app.error(msg),
            }
            SaveOutcome::Failed
        }
    }
}

// ---- the questions --------------------------------------------------------------------------------

/// The external-change question of document `i` about the server version now: the version is
/// asked for first (a job), then the question opens with it (`error` shown first).
fn ask_change(app: &mut App, i: usize, on_save: bool, error: Option<String>) {
    if crate::media::is(app, i) {
        return;
    }
    let Some(path) = app.docs.get(i).and_then(|d| d.path.clone()) else {
        return;
    };
    let doc_ref = DocRef::of(app, i);
    let place = place_of(app, i);
    let what = app.tf("rfile.job_check", &[("name", &shown(app, &path))]);
    let keys = vec![At::new(place, path.clone())];
    if blocked(app, &keys) {
        defer(app, what, keys, move |app| {
            // Still about the same file and still not settled by an answer before this one.
            if let Some(i) = doc_ref.find(app)
                && app.docs[i].path.as_deref() == Some(path.as_path())
                && (on_save || app.docs[i].disk_state == DiskState::ChangedOnDisk)
            {
                ask_change(app, i, on_save, error);
            }
        });
        return;
    }
    let fs = fs_of(app, place);
    let at = At::new(place, path.clone());
    run_on(
        app,
        place,
        keys,
        what,
        move || fs.ok_or_else(place_gone)?.seen(&at),
        move |app, seen, _| {
            if let Some(i) = doc_ref.find(app) {
                let (seen, unread) = match seen {
                    Ok(s) => (Some(s), None),
                    Err(e) => (None, Some(error_text(app, &e))),
                };
                let error = match (error, unread) {
                    (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
                    (a, b) => a.or(b),
                };
                open_change(app, i, on_save, seen, error);
            }
        },
    );
}

/// Opens the external-change question of remote document `i` (same text and buttons as a
/// local file's). `seen`: the server version it is about; `None` when it could not be read
/// (Keep mine then writes nothing and reads again).
fn open_change(app: &mut App, i: usize, on_save: bool, seen: Option<Seen>, error: Option<String>) {
    if crate::media::is(app, i) {
        return;
    }
    let Some(path) = app.docs.get(i).and_then(|d| d.path.clone()) else {
        return;
    };
    let name = shown(app, &path);
    app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
    let unread = seen
        .is_none()
        .then(|| app.tf("file.read_again", &[("name", &name)]));
    let (message, buttons, default): (String, &[&str], usize) = if on_save {
        (
            app.tf("file.changed_on_save", &[("name", &name)]),
            &[
                app.t("dialog.keep_mine"),
                app.t("dialog.reload"),
                app.t("dialog.cancel"),
            ],
            2,
        )
    } else {
        (
            app.tf("file.changed_unsaved", &[("name", &name)]),
            &[app.t("dialog.reload"), app.t("dialog.keep_mine")],
            1,
        )
    };
    let message = crate::commands::file::with_errors(message, [error, unread]);
    let mut dialog = ConfirmDialog::new(app.t("file.changed_title"), message, buttons);
    dialog.selected = default;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteChange {
            doc: DocRef::of(app, i),
            seen,
            on_save,
        },
    );
}

/// Answer of [`DialogAction::RemoteChange`]: Reload, or (on save) Keep mine over only the
/// version shown.
pub fn answer_change(app: &mut App, doc: &DocRef, seen: Option<Seen>, on_save: bool, b: usize) {
    let Some(i) = doc.find(app) else {
        return;
    };
    let (reload, keep) = if on_save { (1, 0) } else { (0, 1) };
    if b == reload {
        crate::commands::file::reload_doc(app, i);
    } else if b == keep && on_save {
        let Some(seen) = seen else {
            return ask_change(app, i, true, None);
        };
        let own = app.docs[i].path.clone().unwrap_or_default();
        start_save(
            app,
            SaveJob {
                doc: doc.clone(),
                own: own.clone(),
                target: own,
                how: How::OverwriteSeen(seen),
                after: AfterSave::Nothing,
            },
        );
    }
}

/// Replace / Cancel for an existing server Save As target (Cancel first).
fn open_replace(
    app: &mut App,
    i: usize,
    target: PathBuf,
    seen: Option<Seen>,
    error: Option<String>,
) {
    let name = shown(app, &target);
    let message = match seen {
        Some(_) => app.tf("file.exists_replace", &[("name", &name)]),
        None => app.tf("file.exists_unreadable", &[("name", &name)]),
    };
    let mut confirm = ConfirmDialog::new(
        app.t("file.replace_title"),
        crate::commands::file::with_errors(message, [error]),
        &[app.t("dialog.replace"), app.t("dialog.cancel")],
    );
    confirm.selected = 1;
    app.open_dialog(
        DialogWidget::Confirm(confirm),
        DialogAction::RemoteReplace {
            doc: DocRef::of(app, i),
            target,
            seen,
        },
    );
}

/// Replace chosen: writes only over the version the question was about; no version read →
/// read again and ask again.
pub fn answer_replace(app: &mut App, doc: &DocRef, target: PathBuf, seen: Option<Seen>) {
    let Some(i) = doc.find(app) else {
        return;
    };
    let Some(seen) = seen else {
        // The target is a file of the document's own place.
        let place = place_of(app, i);
        let what = app.tf("rfile.job_check", &[("name", &shown(app, &target))]);
        let keys = target_keys(app, i, &target);
        if blocked(app, &keys) {
            let doc = doc.clone();
            defer(app, what, keys, move |app| {
                answer_replace(app, &doc, target, None)
            });
            return;
        }
        let fs = fs_of(app, place);
        let at = At::new(place, target.clone());
        let doc = doc.clone();
        run_on(
            app,
            place,
            keys,
            what,
            move || fs.ok_or_else(place_gone)?.seen(&at),
            move |app, seen, _| {
                if let Some(i) = doc.find(app) {
                    let msg = app.tf("file.read_again", &[("name", &shown(app, &target))]);
                    open_replace(app, i, target, seen.ok(), Some(msg));
                }
            },
        );
        return;
    };
    let own = app.docs[i]
        .path
        .clone()
        .unwrap_or_else(|| untitled_shadow(&target));
    start_save(
        app,
        SaveJob {
            doc: doc.clone(),
            own,
            target: target.clone(),
            how: How::As(target, Some(seen)),
            after: AfterSave::Nothing,
        },
    );
}

/// The path a shadow of an untitled document carries: never `target` itself, so the server
/// side treats the save as one to another path. Its name holds a NUL byte, so it can name no
/// file: `RemoteFs` drops what it knows of the shadow's own path after the write, and a real
/// file's knowledge must not go with it.
fn untitled_shadow(target: &Path) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    target.with_file_name(std::ffi::OsStr::from_bytes(b"\0untitled"))
}

// ---- save as ----------------------------------------------------------------------------------------

/// The keys of a check of the Save As `target` of tab `i`: the tab's own file and its document
/// too, so an "Open as Picture" asked meanwhile waits and the check's answer still finds the
/// document.
fn target_keys(app: &App, i: usize, target: &Path) -> Vec<At> {
    let place = place_of(app, i);
    std::iter::once(target)
        .chain(app.docs[i].path.as_deref())
        .map(|p| At::new(place, p))
        .chain([doc_key(place, app.docs[i].id())])
        .collect()
}

/// The Save As name typed in a remote window: a server folder is refused by name, an existing
/// server file needs Replace first (with the version seen), a new name is written expecting
/// no file there.
pub fn save_as_remote(app: &mut App, widget: DialogWidget, doc: DocRef, i: usize, target: PathBuf) {
    if crate::media::refuse(app, i) {
        return;
    }
    if app.docs[i].path.as_deref() == Some(target.as_path()) {
        save_remote(app, i, AfterSave::Nothing);
        return;
    }
    if let Err(e) = crate::commands::file::check_other_tabs(app, i, &target) {
        return reopen_with_error(app, widget, DialogAction::SaveAs(doc), e);
    }
    // The typed name is a file of the document's own place (plan ssh-ws §1, typed paths).
    let place = place_of(app, i);
    let what = app.tf("rfile.job_check", &[("name", &shown(app, &target))]);
    let keys = target_keys(app, i, &target);
    if blocked(app, &keys) {
        defer(app, what, keys, move |app| {
            if let Some(i) = doc.find(app) {
                save_as_remote(app, widget, doc, i, target);
            }
        });
        return;
    }
    let fs = fs_of(app, place);
    let at = At::new(place, target.clone());
    run_on(
        app,
        place,
        keys,
        what,
        move || {
            let fs = fs.ok_or_else(|| Some(place_gone()))?;
            if fs.is_dir(&at) {
                return Err(None);
            }
            fs.seen(&at).map_err(Some)
        },
        move |app, r, _| {
            let Some(i) = doc.find(app) else {
                return;
            };
            let name = shown(app, &target);
            match r {
                Err(None) => {
                    let e = app.tf("file.is_folder", &[("name", &name)]);
                    reopen_with_error(app, widget, DialogAction::SaveAs(doc), e);
                }
                Err(Some(e)) => {
                    let e = format!("{name}: {}", error_text(app, &e));
                    reopen_with_error(app, widget, DialogAction::SaveAs(doc), e);
                }
                Ok(seen) if !is_absent(&seen) => open_replace(app, i, target, Some(seen), None),
                Ok(seen) => {
                    let own = app.docs[i]
                        .path
                        .clone()
                        .unwrap_or_else(|| untitled_shadow(&target));
                    start_save(
                        app,
                        SaveJob {
                            doc,
                            own,
                            target: target.clone(),
                            how: How::As(target, Some(seen)),
                            after: AfterSave::Nothing,
                        },
                    );
                }
            }
        },
    );
}

/// `file.save_as` with a path: the caller confirmed replacing what is there.
pub fn save_as_confirmed(app: &mut App, i: usize, target: PathBuf) {
    if app.docs.get(i).is_none() || crate::media::refuse(app, i) {
        return;
    }
    if let Err(e) = crate::commands::file::check_other_tabs(app, i, &target) {
        return app.error(e);
    }
    let own = app.docs[i]
        .path
        .clone()
        .unwrap_or_else(|| untitled_shadow(&target));
    start_save(
        app,
        SaveJob {
            doc: DocRef::of(app, i),
            own,
            target: target.clone(),
            how: How::As(target, None),
            after: AfterSave::Nothing,
        },
    );
}

// ---- reload and the disk check ---------------------------------------------------------------------

/// The user's reload of document `i` from the server; the caller kept its unsaved edits. A save
/// that waits for its answer is given up. Text typed during the read is kept in recovery and
/// replaced too: the read made its bytes the version the tab's saves expect.
pub fn reload_remote(app: &mut App, i: usize) {
    reload(app, i, true);
}

/// [`reload_remote`]; `asked`: by the user. A reload nobody asked for lets a save that waits
/// finish first, and gives way to text typed since.
fn reload(app: &mut App, i: usize, asked: bool) {
    // Never the text route below: it would load an SVG's text and make the tab editable.
    if crate::media::is(app, i) {
        return crate::media::reload(app, i);
    }
    let Some(path) = app.docs.get(i).and_then(|d| d.path.clone()) else {
        return;
    };
    let doc_ref = DocRef::of(app, i);
    let place = place_of(app, i);
    let what = app.tf("rfile.job_reload", &[("name", &shown(app, &path))]);
    let keys = vec![At::new(place, path.clone())];
    let rev = app.docs[i].buffer.revision();
    if blocked(app, &keys) {
        defer(app, what, keys, move |app| {
            if let Some(i) = doc_ref.find(app)
                && app.docs[i].path.as_deref() == Some(path.as_path())
                && (asked || app.docs[i].buffer.revision() == rev)
            {
                reload(app, i, asked);
            }
        });
        return;
    }
    let fs = fs_of(app, place);
    let max = app.settings.max_highlight_bytes;
    let at = At::new(place, path.clone());
    let p = path.clone();
    run_on(
        app,
        place,
        keys,
        what,
        move || {
            let fs = fs.ok_or_else(place_gone)?;
            if !asked {
                return fs.open_doc(&at, max, false);
            }
            let mut fresh = Document::from_bytes(&p, Vec::new(), max)?;
            fs.reload_doc(&at, &mut fresh)?;
            // The place judges by the limit the file was opened with.
            fresh.highlight &= fresh.buffer.text().len_bytes() as u64 <= max;
            Ok(fresh)
        },
        move |app, r, _| {
            let Some(i) = doc_ref.find(app) else {
                return;
            };
            if app.docs[i].path.as_deref() != Some(path.as_path()) {
                return;
            }
            match r {
                Ok(fresh) => {
                    let typed = app.docs[i].buffer.revision() != rev;
                    if typed && !asked {
                        if !read_own_save(app, i, &fresh) {
                            app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
                        }
                        return;
                    }
                    if typed && let Err(e) = app.keep_discarded(&[i]) {
                        // Not replaced: the tab no longer holds the version the read set.
                        app.docs[i].set_disk_state(DiskState::ChangedOnDisk);
                        return app.error(e);
                    }
                    apply_fresh(app, i, fresh);
                    if asked {
                        app.cursor_moved();
                    }
                }
                Err(e) => {
                    if matches!(&e, DocError::Io(io) if io.kind() == std::io::ErrorKind::NotFound) {
                        app.docs[i].set_disk_state(DiskState::DeletedOnDisk);
                    }
                    let error = error_text(app, &e);
                    app.error(app.tf("file.reload_failed", &[("error", &error)]));
                }
            }
        },
    );
}

/// The disk check of `place`'s open server file `path` (a watcher event of that place, or a
/// re-check after its reconnect): only that place's tab is checked, against that place's file
/// system. An unmodified tab takes the new version, a modified one is marked and asks
/// (`quiet`: only marked; the caller names the files in one notice).
///
/// The mark of a modified tab is cleared only by taking the server's bytes (reload) or by a
/// save the user confirmed, never by a later check: a read the tab did not take (typed into
/// while it ran) leaves `RemoteFs` expecting a version the tab never held, and a check then
/// finds the file "in sync" with that.
pub fn recheck_at(app: &mut App, place: PlaceId, path: &Path, quiet: bool) {
    let Some(i) = find(app, place, path) else {
        return;
    };
    let what = app.tf("rfile.job_check", &[("name", &shown(app, path))]);
    let keys = vec![At::new(place, path.to_path_buf())];
    if blocked(app, &keys) {
        let p = path.to_path_buf();
        defer(app, what, keys, move |app| {
            recheck_at(app, place, &p, quiet)
        });
        return;
    }
    if crate::media::is(app, i) {
        if place.is_local() {
            return crate::media::recheck(app, i);
        }
        return recheck_media(app, place, vec![path.to_path_buf()], what, quiet);
    }
    let doc = &app.docs[i];
    let before = doc.disk_state;
    let modified = doc.is_modified();
    let rev = doc.buffer.revision();
    let fs = fs_of(app, place);
    let max = app.settings.max_highlight_bytes;
    let p = path.to_path_buf();
    let doc_ref = DocRef::of(app, i);
    run_on(
        app,
        place,
        keys,
        what,
        move || {
            let fs = fs?;
            let at = At::new(place, p.clone());
            // Only the path, the state and "is it modified" are read from it (a server document,
            // which only a server place takes).
            let mut shadow = Document::from_bytes(&p, Vec::new(), 0).ok()?;
            if modified {
                shadow.buffer.insert_text(" ");
            }
            shadow.set_disk_state(before);
            let state = fs.check_doc(&at, &mut shadow).ok()?;
            // An unmodified tab takes the new version at once. A modified one is never read
            // here: reading would make the new version the one a save expects.
            let fresh = (state == DiskState::ChangedOnDisk && !modified)
                .then(|| fs.open_doc(&at, max, false));
            Some((state, fresh, p))
        },
        move |app, r, _| {
            let Some((state, fresh, p)) = r else {
                return;
            };
            let Some(i) = doc_ref.find(app) else {
                return;
            };
            if app.docs[i].path.as_deref() != Some(p.as_path()) {
                return;
            }
            let taken_back = fresh.is_some();
            match fresh {
                Some(Ok(fresh)) if app.docs[i].buffer.revision() == rev => {
                    apply_fresh(app, i, fresh);
                    app.dirty = true;
                    return;
                }
                Some(Err(e)) => {
                    let name = shown(app, &p);
                    let error = error_text(app, &e);
                    app.error(app.tf("rfile.reload_failed", &[("name", &name), ("error", &error)]));
                    return;
                }
                // Typed into while the read ran: never applied (below, it is marked changed,
                // unless the text read is the tab's own save).
                Some(Ok(fresh)) if read_own_save(app, i, &fresh) => return,
                _ => {}
            }
            let now = app.docs[i].disk_state;
            let state =
                if state == DiskState::InSync && (taken_back || now == DiskState::ChangedOnDisk) {
                    DiskState::ChangedOnDisk
                } else {
                    state
                };
            if quiet {
                return app.docs[i].set_disk_state(state);
            }
            if state == DiskState::ChangedOnDisk && !app.docs[i].is_modified() {
                // Unmodified again: take the server's bytes (and the version they are).
                return reload(app, i, false);
            }
            if state == DiskState::ChangedOnDisk && now != state && app.dialog.is_none() {
                // The remote question, about the server version now (never the local one).
                app.docs[i].set_disk_state(state);
                return ask_change(app, i, false, None);
            }
            app.after_disk_check(i, now, state);
        },
    );
}

/// [`recheck_at`] of the media tabs on `place`'s server files `paths`, in one job: asks only
/// whether each file is still there; its tab reads it again itself when it is shown, and no text
/// is ever put in it.
fn recheck_media(app: &mut App, place: PlaceId, paths: Vec<PathBuf>, what: String, quiet: bool) {
    let keys: Vec<At> = paths.iter().map(|p| At::new(place, p.clone())).collect();
    if blocked(app, &keys) {
        let name = what.clone();
        defer(app, what, keys, move |app| {
            recheck_media(app, place, paths, name, quiet)
        });
        return;
    }
    let fs = fs_of(app, place);
    run_on(
        app,
        place,
        keys,
        what,
        move || match fs {
            Some(fs) => look_at(&fs, place, paths),
            None => Vec::new(),
        },
        move |app, looks, _| {
            for look in looks {
                if let Some(i) = media_tab(app, place, &look.path) {
                    crate::media::checked(app, i, look.gone, quiet);
                }
            }
        },
    );
}

/// The media tab of `place`'s file `path`.
fn media_tab(app: &App, place: PlaceId, path: &Path) -> Option<usize> {
    find(app, place, path).filter(|&i| crate::media::is(app, i))
}

/// What the server said about the file of a media tab.
struct Look {
    path: PathBuf,
    gone: bool,
    /// Another version than before the link was lost.
    changed: bool,
}

/// Asks the server for each of `paths` (a job's worker). A file the lost link gave no answer for
/// is left out: the next reconnect asks again ([`recheck_media_tabs`]).
fn look_at(fs: &PlaceFs, place: PlaceId, paths: Vec<PathBuf>) -> Vec<Look> {
    let mut looks = Vec::new();
    for path in paths {
        let (gone, changed) = match fs.seen(&At::new(place, path.clone())) {
            Ok(seen) => (is_absent(&seen), remote_file::take_changed_away()),
            Err(e) if is_disconnected(&e) => continue,
            // Not known to be gone: `seen` refuses a link out of the folder even after the
            // user's yes, so only the tab's own read can tell.
            Err(_) => (false, false),
        };
        looks.push(Look {
            path,
            gone,
            changed,
        });
    }
    looks
}

/// Lets media tab `i` read its file again when it is shown. A deleted file keeps its mark until
/// the server says that it is back, and a link the user declined asks only when it is opened.
fn read_when_shown(app: &mut App, i: usize) {
    if app.docs[i].disk_state != DiskState::DeletedOnDisk && !declined(app, i) {
        crate::media::checked(app, i, false, true);
    }
}

/// Whether media tab `i` waits behind the question about a link out of the folder.
fn declined(app: &App, i: usize) -> bool {
    crate::media::message(app, i) == app.t("media.outside")
}

/// SSH place `place` has its link again: each of its picture and video tabs reads its file again
/// when it is shown (at once for a video's player). One job asks for all their files, one notice
/// names the changed ones, and one more job confirms the marks that are wrong.
pub(crate) fn recheck_media_tabs(app: &mut App, place: PlaceId) {
    let mut paths = Vec::new();
    for i in 0..app.docs.len() {
        if place_of(app, i) != place || !crate::media::is(app, i) || declined(app, i) {
            continue;
        }
        let (Some(path), Some(ssh)) = (app.docs[i].path.clone(), app.places.ssh(place)) else {
            continue;
        };
        if ssh.ws.root_of(&path).is_some() {
            read_when_shown(app, i);
            paths.push(path);
        } else if ssh.missing.iter().any(|dir| path.starts_with(dir)) {
            // Known without asking: the folder itself is gone.
            crate::media::checked(app, i, true, true);
        }
    }
    let Some(fs) = fs_of(app, place).filter(|_| !paths.is_empty()) else {
        return;
    };
    let what = app.tf(
        "rfile.job_check",
        &[("name", &crate::remote::host(app, place))],
    );
    run_on(
        app,
        place,
        Vec::new(),
        what.clone(),
        move || look_at(&fs, place, paths),
        move |app, looks, _| {
            let mut changed: Vec<String> = looks
                .iter()
                .filter(|l| l.changed && find(app, place, &l.path).is_some())
                .map(|l| shown(app, &l.path))
                .collect();
            changed.sort();
            if !changed.is_empty() {
                app.info(app.tf("rfile.changed_list", &[("list", &changed.join(", "))]));
            }
            // Asked again: this job holds no file, so its answer may be older than a change the
            // watcher told meanwhile.
            let wrong: Vec<PathBuf> = looks
                .into_iter()
                .filter(|l| {
                    media_tab(app, place, &l.path).is_some_and(|i| {
                        l.gone != (app.docs[i].disk_state == DiskState::DeletedOnDisk)
                    })
                })
                .map(|l| l.path)
                .collect();
            if !wrong.is_empty() {
                recheck_media(app, place, wrong, what, true);
            }
        },
    );
}

/// Lost saves of `place` were sent again. A file with a sha256 has those bytes: they are the saved
/// text of the tab that sent them, and an unmodified tab at an older one takes them (one notice).
/// One without may have the save or not: its tab is saved nowhere, and any tab on it is checked.
pub fn saves_resent(app: &mut App, place: PlaceId, saves: Vec<(PathBuf, Option<[u8; 32]>)>) {
    let mut behind = Vec::new();
    for (path, sha) in saves {
        let Some(i) = find(app, place, &path) else {
            continue;
        };
        let keys = vec![At::new(place, path.clone())];
        // The save's own answer may still wait: the tab does not know of a lost save before it.
        if blocked(app, &keys) {
            let what = app.tf("rfile.job_check", &[("name", &shown(app, &path))]);
            defer(app, what, keys, move |app| {
                saves_resent(app, place, vec![(path, sha)])
            });
            continue;
        }
        let Some(sha) = sha else {
            if !app.views[i].unanswered.is_empty() {
                saved_nowhere(app, i);
            }
            recheck_at(app, place, &path, true);
            continue;
        };
        let gone = app.docs[i].disk_state == DiskState::DeletedOnDisk;
        let clean = !app.docs[i].is_modified();
        let rev = saved_late(app, i, sha);
        if gone {
            // Deleted since, or before a save that made the file again: only a look tells.
            app.docs[i].set_disk_state(DiskState::DeletedOnDisk);
            recheck_at(app, place, &path, true);
            continue;
        }
        if let Some(rev) = rev
            && clean
            && app.docs[i].buffer.revision() != rev
        {
            behind.push(path);
        }
    }
    if behind.is_empty() {
        return;
    }
    let list: Vec<String> = behind.iter().map(|p| shown(app, p)).collect();
    app.info(app.tf("rfile.changed_list", &[("list", &list.join(", "))]));
    for p in behind {
        if let Some(i) = find(app, place, &p) {
            reload(app, i, false);
        }
    }
}

/// Files the server of SSH place `place` changed while its link was down (AC-R14): one notice names
/// the open ones and each text tab on one is re-checked. The marks of media tabs are left to
/// [`recheck_media_tabs`], which follows each list.
pub fn files_changed(app: &mut App, place: PlaceId, paths: Vec<PathBuf>) {
    let open: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| find(app, place, p).is_some())
        .collect();
    if open.is_empty() {
        return;
    }
    let list: Vec<String> = open.iter().map(|p| shown(app, p)).collect();
    app.info(app.tf("rfile.changed_list", &[("list", &list.join(", "))]));
    for p in open {
        match media_tab(app, place, &p) {
            Some(i) => read_when_shown(app, i),
            None => recheck_at(app, place, &p, true),
        }
    }
}
