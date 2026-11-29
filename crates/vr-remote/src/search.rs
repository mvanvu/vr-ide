//! Remote project search and go-to-file list.
//!
//! `Search` and `FileList` streams become the messages the local engines send (vr-search
//! [`SearchMsg`], vr-fs [`IndexMsg`]), so the search panel and go-to-file take either. The helper
//! caps a search (SEC-R23); the client keeps the same caps itself, so a helper that ignores them
//! still cannot make vr-ide hold more than that. The query only travels as a `Search` field.
//!
//! Both requests name roots by id. The caller passes folders, so each run opens its own roots
//! (`OpenRoot`), maps results back to the caller's folders and closes them when it ends.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use vr_fs::{FileIndex, IndexMsg};
use vr_proto::limits::TEXT_MAX;
use vr_proto::msg::{Event, MatchWire, QueryWire, Request, Response};
use vr_search::{ProjectMatch, Query, SearchMsg};

use crate::error::{RemoteError, server_text};
use crate::remote::Remote;
use crate::session::{Item, Session};

/// Matches one search may return (SEC-R23, D41); the helper's cap mirrored on the client.
pub const MAX_HITS: usize = 10_000;
/// Result bytes one search may return (paths and line texts, SEC-R23, D41).
pub const MAX_RESULT_BYTES: usize = 8 * 1024 * 1024;
/// The helper stops a search or a file list at 30 s and answers; the client waits a little
/// longer for that answer before it cancels on its own.
pub const SEARCH_DEADLINE: Duration = Duration::from_secs(35);
/// Paths one file list may return, all roots together: the local index cap.
pub const MAX_FILES: usize = vr_fs::file_index::MAX_FILES;
/// Path bytes one file list may return; with `MAX_FILES` of them, about 160 bytes each.
pub const MAX_FILE_LIST_BYTES: usize = 32 * 1024 * 1024;
/// Per-hit cost beyond its path and line text, as the helper counts it.
const HIT_OVERHEAD: usize = 48;
/// Deadline of the small calls around a run (`OpenRoot`, `CloseRoot`).
pub(crate) const CALL_DEADLINE: Duration = Duration::from_secs(10);
/// How often a cancel flag is looked at while a stream waits for the server.
const FLAG_POLL: Duration = Duration::from_millis(20);
/// How often a run that sends nothing checks that its receiver is still there.
const RECEIVER_POLL: Duration = Duration::from_millis(250);
/// After the client sent `Cancel`, how long it waits for the server to close the stream before
/// it ends the call on its own.
pub(crate) const CANCEL_GRACE: Duration = Duration::from_millis(500);

/// The client-side caps of one search; [`Remote::search`] uses the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchCaps {
    pub max_hits: usize,
    pub max_bytes: usize,
    pub deadline: Duration,
}

impl Default for SearchCaps {
    fn default() -> Self {
        SearchCaps {
            max_hits: MAX_HITS,
            max_bytes: MAX_RESULT_BYTES,
            deadline: SEARCH_DEADLINE,
        }
    }
}

impl Remote {
    /// Searches `roots` on the server in the background and sends what vr-search's
    /// `search_roots` sends: `Batch`es, `Error`s, then always one `Done`. Setting `cancel`
    /// cancels the server's search; dropping the receiver does too.
    pub fn search(
        &self,
        roots: &[PathBuf],
        q: &Query,
        cancel: Arc<AtomicBool>,
        tx: Sender<SearchMsg>,
    ) {
        self.search_with(roots, q, cancel, tx, SearchCaps::default());
    }

    /// [`Remote::search`] with explicit client caps.
    pub fn search_with(
        &self,
        roots: &[PathBuf],
        q: &Query,
        cancel: Arc<AtomicBool>,
        tx: Sender<SearchMsg>,
        caps: SearchCaps,
    ) {
        let remote = self.clone();
        let roots = roots.to_vec();
        let q = q.clone();
        let started = Instant::now();
        let fail = tx.clone();
        let spawned = thread::Builder::new()
            .name("vr-remote-search".into())
            .spawn(move || run_search(&remote, &roots, &q, &cancel, &tx, caps, started));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not start a remote search thread");
            let _ = fail.send(SearchMsg::Error("could not start the search".into()));
            let _ = fail.send(SearchMsg::Done {
                files: 0,
                matches: 0,
                elapsed: started.elapsed(),
            });
        }
    }

    /// Lists the files of `roots` (`(folder, name)`, as `FileIndex::build_roots` takes them)
    /// on the server in the background: `Progress`, then `Ready` with an index shaped like the
    /// local one, or `Error` when no root can be listed. Dropping the receiver cancels it.
    pub fn file_list(&self, roots: Vec<(PathBuf, String)>, tx: Sender<IndexMsg>) {
        let remote = self.clone();
        let fail = tx.clone();
        let spawned = thread::Builder::new()
            .name("vr-remote-files".into())
            .spawn(move || run_file_list(&remote, roots, &tx));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not start a remote file list thread");
            let _ = fail.send(IndexMsg::Error("could not start the file list".into()));
        }
    }
}

// --- search ----------------------------------------------------------------------------------

fn run_search(
    remote: &Remote,
    roots: &[PathBuf],
    q: &Query,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<SearchMsg>,
    caps: SearchCaps,
    started: Instant,
) {
    let done = |files: usize, matches: usize| {
        let _ = tx.send(SearchMsg::Done {
            files,
            matches,
            elapsed: started.elapsed(),
        });
    };
    // As locally: an empty pattern finds nothing and runs nothing.
    if q.pattern.is_empty() {
        return done(0, 0);
    }
    if q.pattern.len() > TEXT_MAX {
        let _ = tx.send(SearchMsg::Error(format!(
            "search text is too long for a remote search (at most {TEXT_MAX} bytes)"
        )));
        return done(0, 0);
    }
    let (lease, failed) = RootLease::open(remote, roots);
    for (path, e) in &failed {
        let _ = tx.send(SearchMsg::Error(format!("{}: {e}", path.display())));
    }
    if lease.is_empty() {
        return done(0, 0);
    }
    let req = Request::Search {
        roots: lease.ids(),
        scope: None,
        query: QueryWire {
            pattern: q.pattern.clone(),
            regex: q.regex,
            case_sensitive: q.case_sensitive,
            whole_word: q.whole_word,
        },
    };
    lease.seam(LeaseStep::Run);
    let out = match lease.open_stream(req) {
        Ok(stream) => pump_search(stream, &lease, cancel, tx, caps, started),
        Err(e) => {
            let _ = tx.send(SearchMsg::Error(e.to_string()));
            Pumped::default()
        }
    };
    done(out.files, out.hits);
    // After `Done`, so the panel never waits on the clean-up round trips.
    drop(lease);
}

#[derive(Default)]
struct Pumped {
    files: usize,
    hits: usize,
}

fn pump_search(
    mut stream: crate::session::Stream,
    lease: &RootLease,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<SearchMsg>,
    caps: SearchCaps,
    started: Instant,
) -> Pumped {
    stream.set_deadline(started + caps.deadline);
    let mut watch = CancelWatch::new();
    let mut out = Pumped::default();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut bytes = 0usize;
    let mut stopped: Option<String> = None;
    let mut gone = false;
    loop {
        let item = watch.recv(
            &mut stream,
            || cancel.load(Ordering::Acquire),
            || tx.send(SearchMsg::Batch(Vec::new())).is_ok(),
        );
        match item {
            Ok(Item::Event(Event::SearchBatch(batch))) => {
                if stopped.is_some() || gone || cancel.load(Ordering::Acquire) {
                    continue;
                }
                let mut found = Vec::with_capacity(batch.len());
                for w in batch {
                    let size = w.rel.len() + w.line_text.len() + HIT_OVERHEAD;
                    let Some(m) = place_hit(lease, w) else {
                        continue;
                    };
                    if out.hits + 1 > caps.max_hits {
                        stopped = Some(format!(
                            "more than {} matches; search stopped",
                            caps.max_hits
                        ));
                        break;
                    }
                    if bytes + size > caps.max_bytes {
                        stopped = Some(format!(
                            "results over {} MiB; search stopped",
                            caps.max_bytes / (1024 * 1024)
                        ));
                        break;
                    }
                    out.hits += 1;
                    bytes += size;
                    seen.insert(m.path.clone());
                    found.push(m);
                }
                if !found.is_empty() && tx.send(SearchMsg::Batch(found)).is_err() {
                    gone = true;
                }
                if stopped.is_some() || gone {
                    watch.cancel(&stream);
                }
                if gone {
                    break;
                }
            }
            Ok(Item::Done(Response::SearchDone { files, errors, .. })) => {
                for e in errors {
                    let _ = tx.send(SearchMsg::Error(server_text(&e)));
                }
                out.files = usize::try_from(files).unwrap_or(usize::MAX);
                break;
            }
            // The session lets nothing else reach a search stream; ended defensively.
            Ok(Item::Done(_)) => {
                let _ = tx.send(SearchMsg::Error("unexpected answer from the host".into()));
                break;
            }
            Ok(Item::Event(_) | Item::Data(_) | Item::End) => {}
            // Our own cancel: by the flag, a cap or a gone receiver; the cap says why below.
            Err(RemoteError::Cancelled) => break,
            Err(RemoteError::Timeout) => {
                let _ = tx.send(SearchMsg::Error(format!(
                    "search timed out after {} s on the host; stopped",
                    caps.deadline.as_secs()
                )));
                break;
            }
            Err(e) => {
                let _ = tx.send(SearchMsg::Error(e.to_string()));
                break;
            }
        }
    }
    if let Some(why) = stopped {
        let _ = tx.send(SearchMsg::Error(why));
    }
    // A stop before the server's answer: the files the delivered hits sit in.
    out.files = out.files.max(seen.len());
    out
}

/// A wire hit as a local match: the folder the caller gave joined with the relative path, the
/// byte range turned back into the char range vr-search reports. `None` for a hit that names
/// a root of another run, an unusable path or a range that does not fit its line.
fn place_hit(lease: &RootLease, w: MatchWire) -> Option<ProjectMatch> {
    let root = lease.path_of(w.root)?;
    let rel = clean_rel(&w.rel)?;
    let (s, e) = (
        usize::try_from(w.range.0).ok()?,
        usize::try_from(w.range.1).ok()?,
    );
    let text = &w.line_text;
    if s > e || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
        return None;
    }
    let cs = text.get(..s)?.chars().count();
    let ce = cs + text.get(s..e)?.chars().count();
    Some(ProjectMatch {
        path: root.join(rel),
        line: usize::try_from(w.line).ok()?,
        col: usize::try_from(w.col).ok()?,
        line_text: w.line_text,
        match_range: (cs, ce),
    })
}

/// A non-empty relative path of plain names (the wire bounds already refuse `..`, `.`, empty
/// names and a leading `/`; checked again where the path is joined to a local folder value).
fn clean_rel(rel: &[u8]) -> Option<&Path> {
    let p = Path::new(OsStr::from_bytes(rel));
    (!rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))).then_some(p)
}

// --- file list -------------------------------------------------------------------------------

fn run_file_list(remote: &Remote, roots: Vec<(PathBuf, String)>, tx: &Sender<IndexMsg>) {
    let folders: Vec<PathBuf> = roots.iter().map(|r| r.0.clone()).collect();
    let (lease, failed) = RootLease::open(remote, &folders);
    if lease.is_empty() {
        let why: Vec<String> = failed
            .iter()
            .map(|(p, e)| format!("{}: {e}", p.display()))
            .collect();
        let _ = tx.send(IndexMsg::Error(why.join("; ")));
        return;
    }
    lease.seam(LeaseStep::Run);
    let listed = match lease.open_stream(Request::FileList { roots: lease.ids() }) {
        Ok(stream) => pump_files(stream, &lease, roots.len(), tx),
        Err(e) => Err(Some(e.to_string())),
    };
    match listed {
        Ok((buckets, truncated)) => {
            let several = roots.len() > 1;
            let mut files = Vec::with_capacity(buckets.iter().map(Vec::len).sum());
            for ((_, name), mut bucket) in roots.iter().zip(buckets) {
                // As the local walker: each root's files sorted before the roots join.
                bucket.sort();
                if several {
                    files.extend(bucket.into_iter().map(|rel| Path::new(name).join(rel)));
                } else {
                    files.extend(bucket);
                }
            }
            let index = FileIndex::from_listing(roots, files, truncated);
            let _ = tx.send(IndexMsg::Ready(index));
        }
        Err(Some(why)) => {
            let _ = tx.send(IndexMsg::Error(why));
        }
        // The receiver is gone; nobody to tell.
        Err(None) => {}
    }
    drop(lease);
}

/// The relative paths per requested root (in request order) and whether the list is cut.
type Listed = Result<(Vec<Vec<PathBuf>>, bool), Option<String>>;

fn pump_files(
    mut stream: crate::session::Stream,
    lease: &RootLease,
    n_roots: usize,
    tx: &Sender<IndexMsg>,
) -> Listed {
    stream.set_deadline(Instant::now() + SEARCH_DEADLINE);
    let mut watch = CancelWatch::new();
    let mut buckets: Vec<Vec<PathBuf>> = vec![Vec::new(); n_roots];
    let (mut total, mut bytes, mut truncated) = (0usize, 0usize, false);
    loop {
        let total_now = total;
        let item = watch.recv(
            &mut stream,
            || false,
            || tx.send(IndexMsg::Progress(total_now)).is_ok(),
        );
        match item {
            Ok(Item::Event(Event::Files(list))) => {
                if truncated {
                    continue;
                }
                for (id, rel) in list {
                    let Some(slot) = lease.slot_of(id) else {
                        continue;
                    };
                    let Some(rel) = clean_rel(&rel) else {
                        continue;
                    };
                    let len = rel.as_os_str().len();
                    if total >= MAX_FILES || bytes + len > MAX_FILE_LIST_BYTES {
                        truncated = true;
                        watch.cancel(&stream);
                        break;
                    }
                    if let Some(b) = buckets.get_mut(slot) {
                        b.push(rel.to_path_buf());
                        total += 1;
                        bytes += len;
                    }
                }
                if tx.send(IndexMsg::Progress(total)).is_err() {
                    watch.cancel(&stream);
                    return Err(None);
                }
            }
            Ok(Item::Done(Response::FileListDone { truncated: t })) => {
                return Ok((buckets, truncated || t));
            }
            Ok(Item::Done(_)) => return Err(Some("unexpected answer from the host".into())),
            Ok(Item::Event(_) | Item::Data(_) | Item::End) => {}
            Err(RemoteError::Cancelled) if truncated => return Ok((buckets, true)),
            Err(RemoteError::Timeout) => return Ok((buckets, true)),
            Err(e) => return Err(Some(e.to_string())),
        }
    }
}

// --- shared helpers --------------------------------------------------------------------------

/// Roots one run opened on the server: `(id, the caller's folder, index in the caller's list)`.
/// Dropping it closes them.
///
/// Root ids are numbers of one helper process (SEC-R16), so the lease keeps the session that
/// was live when it opened its first root and sends every `OpenRoot`, the run's request and
/// the `CloseRoot`s on that session only. Across a reconnect the old session refuses them
/// (`Disconnected`) instead of the ids reaching a helper where they name other folders.
pub(crate) struct RootLease {
    session: Result<Session, RemoteError>,
    roots: Vec<(u32, PathBuf, usize)>,
}

impl RootLease {
    /// Opens each folder; the ones the server refuses come back with their error.
    pub(crate) fn open(
        remote: &Remote,
        folders: &[PathBuf],
    ) -> (RootLease, Vec<(PathBuf, RemoteError)>) {
        let mut lease = RootLease {
            session: remote.session(),
            roots: Vec::new(),
        };
        let mut failed = Vec::new();
        for (slot, folder) in folders.iter().enumerate() {
            let opened = match &lease.session {
                Ok(session) => open_root(session, folder),
                Err(e) => Err(e.clone()),
            };
            match opened {
                Ok((id, _real)) => lease.roots.push((id, folder.clone(), slot)),
                Err(e) => failed.push((folder.clone(), e)),
            }
        }
        (lease, failed)
    }

    /// Opens the run's stream on the lease's session.
    fn open_stream(&self, req: Request) -> Result<crate::session::Stream, RemoteError> {
        match &self.session {
            Ok(session) => session.open(req),
            Err(e) => Err(e.clone()),
        }
    }

    fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    fn ids(&self) -> Vec<u32> {
        self.roots.iter().map(|r| r.0).collect()
    }

    fn path_of(&self, id: u32) -> Option<&Path> {
        self.roots.iter().find(|r| r.0 == id).map(|r| r.1.as_path())
    }

    fn slot_of(&self, id: u32) -> Option<usize> {
        self.roots.iter().find(|r| r.0 == id).map(|r| r.2)
    }

    #[cfg(feature = "testkit")]
    fn seam(&self, step: LeaseStep) {
        let hooks = crate::fs::lock(&LEASE_HOOKS).clone();
        let folders: Vec<PathBuf> = self.roots.iter().map(|r| r.1.clone()).collect();
        for hook in hooks {
            hook(step, &folders);
        }
    }

    #[cfg(not(feature = "testkit"))]
    fn seam(&self, _step: LeaseStep) {}
}

/// Where a run stands when the test seam ([`add_lease_hook`]) is called.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseStep {
    /// The roots are open; the `Search` / `FileList` is about to go out.
    Run,
    /// The run ended; the `CloseRoot`s are about to go out.
    Close,
}

#[cfg(feature = "testkit")]
type LeaseHook = Arc<dyn Fn(LeaseStep, &[PathBuf]) + Send + Sync>;

#[cfg(feature = "testkit")]
static LEASE_HOOKS: std::sync::Mutex<Vec<LeaseHook>> = std::sync::Mutex::new(Vec::new());

/// Test seam: `f` is called with the lease's folders at each [`LeaseStep`] of every search and
/// file list of this process (tests hold a run there across a reconnect). Hooks stay for the
/// process, so each one filters on folders of its own test.
#[cfg(feature = "testkit")]
#[doc(hidden)]
pub fn add_lease_hook(f: impl Fn(LeaseStep, &[PathBuf]) + Send + Sync + 'static) {
    crate::fs::lock(&LEASE_HOOKS).push(Arc::new(f));
}

impl Drop for RootLease {
    fn drop(&mut self) {
        self.seam(LeaseStep::Close);
        for (id, _, _) in &self.roots {
            if let Ok(session) = &self.session {
                close_root(session, *id);
            }
        }
    }
}

/// `OpenRoot` of `folder`: the root id and the server's resolved path of it.
pub(crate) fn open_root(session: &Session, folder: &Path) -> Result<(u32, PathBuf), RemoteError> {
    let req = Request::OpenRoot {
        path: folder.as_os_str().as_bytes().to_vec(),
    };
    match session.call(req, CALL_DEADLINE)? {
        Response::Root { root, real, .. } => {
            Ok((root, PathBuf::from(std::ffi::OsString::from_vec(real))))
        }
        // The session only lets a `Root` answer an `OpenRoot`.
        _ => Err(RemoteError::Disconnected),
    }
}

/// `CloseRoot`; a failure leaves a root open on the server until the connection ends, which
/// costs one of its root slots and nothing else.
pub(crate) fn close_root(session: &Session, id: u32) {
    if let Err(e) = session.call(Request::CloseRoot { root: id }, CALL_DEADLINE) {
        tracing::debug!(root = id, error = %e, "close root failed");
    }
}

/// Waits on a stream in short ticks so a call can end on its own terms: it sends `Cancel` once
/// asked to (a flag, a shutdown, a receiver that is gone) and, when the server then does not
/// close the stream within [`CANCEL_GRACE`], ends the call locally with `Cancelled`.
pub(crate) struct CancelWatch {
    cancelled: Option<Instant>,
    probed: Instant,
}

impl CancelWatch {
    pub(crate) fn new() -> CancelWatch {
        CancelWatch {
            cancelled: None,
            probed: Instant::now(),
        }
    }

    /// Sends `Cancel` for `stream` (once) and starts the grace.
    pub(crate) fn cancel(&mut self, stream: &crate::session::Stream) {
        if self.cancelled.is_none() {
            stream.cancel();
            self.cancelled = Some(Instant::now());
        }
    }

    /// `stream.recv()`, with `wants_cancel` looked at every tick and `receiver_alive` (which
    /// may send a no-op message to find out) every [`RECEIVER_POLL`].
    pub(crate) fn recv(
        &mut self,
        stream: &mut crate::session::Stream,
        wants_cancel: impl Fn() -> bool,
        mut receiver_alive: impl FnMut() -> bool,
    ) -> Result<Item, RemoteError> {
        loop {
            if self.cancelled.is_none() {
                let gone = self.probed.elapsed() >= RECEIVER_POLL && {
                    self.probed = Instant::now();
                    !receiver_alive()
                };
                if gone || wants_cancel() {
                    self.cancel(stream);
                }
            }
            if self
                .cancelled
                .is_some_and(|at| at.elapsed() >= CANCEL_GRACE)
            {
                return Err(RemoteError::Cancelled);
            }
            if let Some(item) = stream.recv_within(FLAG_POLL)? {
                return Ok(item);
            }
        }
    }
}
