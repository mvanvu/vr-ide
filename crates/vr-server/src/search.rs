//! Project search and the go-to-file list (SEC-R23, SEC-R12, SEC-R29).
//!
//! `Search` runs `vr_search::search_roots` in-process on the resolved roots (the `ignore` walk
//! with `follow_links(false)`, `.gitignore` honoured, `.git` skipped) and streams the matches as
//! `Event::SearchBatch` on the bulk lane, then answers `SearchDone`. The helper adds its own caps
//! on top of the engine's: at most [`MAX_HITS`] matches, [`MAX_RESULT_BYTES`] of results and a
//! [`DEADLINE`]; reaching one stops the walk and answers `truncated: true`. The query is never
//! placed on a command line, and the engine's regex is linear-time with the `regex` crate's
//! compiled-size limit, on a pattern of at most 256 bytes (wire bound).
//!
//! vr-search reads a file link whose target is outside the project (local search shows such
//! files). The helper must not: every match is kept only when its file's canonical path is
//! beneath the canonical root, which also covers a folder swapped for a link during the walk.
//!
//! `FileList` walks each root with the vr-fs file-index walker (same ignore policy, links not
//! followed) and streams root-relative paths as `Event::Files`, at most [`MAX_FILES`] in all.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use vr_fs::file_index::{FileIndex, IndexMsg};
use vr_proto::limits::{
    BATCH_MAX, Bounded, PATH_MAX, SEARCH_BATCH_MAX, SEARCH_ERRORS_MAX, TEXT_MAX,
};
use vr_proto::msg::{Event, MatchWire, QueryWire, Request, Response, RootRel, RpcError};
use vr_search::{ProjectMatch, Query, SearchMsg};

use crate::dispatch::{Ctx, SendError, Stream, rpc_io};

/// Matches one search may return (SEC-R23, D41).
pub const MAX_HITS: usize = 10_000;
/// Result bytes one search may return (paths and line texts, SEC-R23, D41).
pub const MAX_RESULT_BYTES: usize = 8 * 1024 * 1024;
/// Wall time one search may take (SEC-R23, D41). The file list uses it too.
pub const DEADLINE: Duration = Duration::from_secs(30);
/// Paths one file list may return, all roots together (the vr-fs index cap).
pub const MAX_FILES: usize = vr_fs::file_index::MAX_FILES;

/// vr-search's own match cap (`project.rs` `MAX_MATCHES`, crate-private there; its unit test
/// `engine_match_cap_is_the_one_vr_server_mirrors` pins the value).
const ENGINE_MAX_MATCHES: usize = 100_000;
/// How often a waiting handler looks at the cancel flag and the deadline.
const TICK: Duration = Duration::from_millis(50);
/// After a stop, how long the handler waits for the engine's threads to wind down.
const WIND_DOWN: Duration = Duration::from_secs(1);
/// Bytes of one batch event, well under the 256 KiB frame.
const BATCH_BYTES: usize = 192 * 1024;
/// Upper bound of the postcard overhead of one `MatchWire` / one `Files` entry besides its bytes.
const MATCH_OVERHEAD: usize = 48;
const FILE_OVERHEAD: usize = 16;

/// Per-connection state of this module (none: each request stands alone).
#[derive(Debug, Default)]
pub struct State {}

/// The caps one search runs under; [`Caps::DEFAULT`] in the helper, smaller in tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub max_hits: usize,
    pub max_bytes: usize,
    pub deadline: Duration,
}

impl Caps {
    pub const DEFAULT: Caps = Caps {
        max_hits: MAX_HITS,
        max_bytes: MAX_RESULT_BYTES,
        deadline: DEADLINE,
    };
}

impl Default for Caps {
    fn default() -> Self {
        Caps::DEFAULT
    }
}

/// A resolved root: its wire id and its canonical directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub id: u32,
    pub dir: PathBuf,
}

/// What a sender of events looks like to the search and list loops (the stream in the helper,
/// a collector in tests).
pub type Emit<'a> = dyn FnMut(Event) -> Result<(), SendError> + 'a;

/// A search scope: its root and the folder beneath it.
pub type Scope = (Root, PathBuf);

/// Answers the requests `dispatch` routes here.
pub fn handle(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    let cancel = stream.cancel_flag();
    let res = match req {
        Request::Search {
            roots,
            scope,
            query,
        } => resolve_search(ctx, &roots, scope).and_then(|(roots, scope)| {
            search(
                &roots,
                scope.as_ref(),
                &query,
                &Caps::DEFAULT,
                &cancel,
                &mut |e| stream.event_bulk(e),
            )
        }),
        Request::FileList { roots } => resolve_roots(ctx, &roots).and_then(|roots| {
            file_list(&roots, MAX_FILES, DEADLINE, &cancel, &mut |e| {
                stream.event_bulk(e)
            })
        }),
        _ => Err(RpcError::BadRequest("not a search request".into())),
    };
    stream.finish(res);
}

/// The directory of open root `root` of this connection, from fs_read's root table: its
/// canonical server path (beneath the testkit prefix). vr-search and the watcher work on paths,
/// so the path must still name the directory `OpenRoot` opened (SEC-R16): a root folder
/// replaced since by another one answers `NotFound` instead of searching the newcomer. An
/// unknown or closed id is a bad request, as for every root-relative request.
pub(crate) fn root_dir(ctx: &Ctx, root: u32) -> Result<PathBuf, RpcError> {
    use std::os::unix::fs::MetadataExt;
    let r = ctx.fs_read.root(root)?;
    let meta = fs::metadata(r.server_path()).map_err(|e| rpc_io(&e))?;
    if (meta.dev(), meta.ino()) != r.dev_ino() {
        return Err(RpcError::NotFound);
    }
    Ok(r.server_path().to_path_buf())
}

fn resolve_roots(ctx: &Ctx, ids: &[u32]) -> Result<Vec<Root>, RpcError> {
    let mut out: Vec<Root> = Vec::with_capacity(ids.len());
    for &id in ids {
        if out.iter().any(|r| r.id == id) {
            continue;
        }
        let dir = root_dir(ctx, id)?;
        out.push(Root {
            id,
            dir: canonical_root(&dir)?,
        });
    }
    Ok(out)
}

fn resolve_search(
    ctx: &Ctx,
    ids: &[u32],
    scope: Option<RootRel>,
) -> Result<(Vec<Root>, Option<Scope>), RpcError> {
    let roots = resolve_roots(ctx, ids)?;
    let scope = match scope {
        None => None,
        Some((id, rel)) => {
            let root = match roots.iter().find(|r| r.id == id) {
                Some(r) => r.clone(),
                None => {
                    return Err(RpcError::BadRequest(
                        "search scope is not one of the roots".into(),
                    ));
                }
            };
            let dir = scope_dir(&root.dir, &rel)?;
            Some((root, dir))
        }
    };
    Ok((roots, scope))
}

/// The canonical form of a root directory; the result paths are taken relative to it.
pub fn canonical_root(dir: &Path) -> Result<PathBuf, RpcError> {
    let c = fs::canonicalize(dir).map_err(|e| rpc_io(&e))?;
    if !c.is_dir() {
        return Err(RpcError::NotDir);
    }
    Ok(c)
}

/// The search scope `rel` beneath `root`: a directory reached without following any link.
pub fn scope_dir(root: &Path, rel: &[u8]) -> Result<PathBuf, RpcError> {
    match beneath(root, rel)? {
        Found::Dir(p) => Ok(p),
        Found::Link(_, target) => Err(link_error(root, target)),
        Found::Missing(_) => Err(RpcError::NotFound),
        Found::File(_) => Err(RpcError::NotDir),
    }
}

/// What a workspace path names, found component by component with `lstat` (no link followed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Dir(PathBuf),
    /// A regular file or another non-directory, non-link entry.
    File(PathBuf),
    /// The last component does not exist (its folder does).
    Missing(PathBuf),
    /// The last component is a symlink: its path and canonical target (`None` when broken).
    Link(PathBuf, Option<PathBuf>),
}

/// Walks `rel` beneath `root` without following links. A link before the last component is
/// refused (`OutsideRoot` when it leads out, `BadPath` otherwise): directory links are never
/// followed (SEC-R12). Not `resolve.rs`: search scopes and watch items need a path, and a link
/// even inside the root is refused here, where the fd resolver follows inside links.
pub(crate) fn beneath(root: &Path, rel: &[u8]) -> Result<Found, RpcError> {
    if rel.is_empty() {
        return Ok(Found::Dir(root.to_path_buf()));
    }
    let comps: Vec<&[u8]> = rel.split(|&c| c == b'/').collect();
    let bad = |c: &[u8]| matches!(c, b"" | b"." | b"..") || c.contains(&0);
    if rel.len() > PATH_MAX || comps.iter().any(|c| bad(c)) {
        return Err(RpcError::BadPath);
    }
    let mut path = root.to_path_buf();
    let last = comps.len() - 1;
    for (i, comp) in comps.iter().enumerate() {
        path.push(OsStr::from_bytes(comp));
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if i == last && e.kind() == io::ErrorKind::NotFound => {
                return Ok(Found::Missing(path));
            }
            Err(e) => return Err(rpc_io(&e)),
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            let target = fs::canonicalize(&path).ok();
            if i == last {
                return Ok(Found::Link(path, target));
            }
            return Err(link_error(root, target));
        }
        if i == last {
            return Ok(if ft.is_dir() {
                Found::Dir(path)
            } else {
                Found::File(path)
            });
        }
        if !ft.is_dir() {
            return Err(RpcError::NotDir);
        }
    }
    Ok(Found::Dir(path))
}

/// The refusal for a link the helper does not follow.
pub(crate) fn link_error(root: &Path, target: Option<PathBuf>) -> RpcError {
    match target {
        Some(t) if !t.starts_with(root) => {
            let b = t.as_os_str().as_bytes();
            RpcError::OutsideRoot {
                target: if b.len() <= PATH_MAX {
                    b.to_vec()
                } else {
                    Vec::new()
                },
            }
        }
        _ => RpcError::BadPath,
    }
}

/// Searches `roots` (or only `scope`, a directory beneath one of them) and sends the matches
/// through `emit` as `SearchBatch` events. `cancel` is the client's cancel; a failed send counts
/// as one too. Root directories must be canonical ([`canonical_root`]).
pub fn search(
    roots: &[Root],
    scope: Option<&Scope>,
    q: &QueryWire,
    caps: &Caps,
    cancel: &AtomicBool,
    emit: &mut Emit<'_>,
) -> Result<Response, RpcError> {
    let started = Instant::now();
    let (dirs, owners): (Vec<PathBuf>, Vec<Root>) = match scope {
        Some((root, dir)) => (vec![dir.clone()], vec![root.clone()]),
        None => (
            roots.iter().map(|r| r.dir.clone()).collect(),
            roots.to_vec(),
        ),
    };
    let query = Query {
        pattern: q.pattern.clone(),
        regex: q.regex,
        case_sensitive: q.case_sensitive,
        whole_word: q.whole_word,
    };
    let mut run = SearchRun {
        owners,
        caps: *caps,
        inside: HashMap::new(),
        hits: 0,
        bytes: 0,
        errors: Vec::new(),
        truncated: false,
    };
    if dirs.is_empty() {
        return Ok(run.done(0, started));
    }
    // The engine gets its own flag: a cap or the deadline stops it without the stream being
    // cancelled, and the client's cancel is copied over on each tick.
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let engine = vr_search::search_roots(&dirs, &query, Arc::clone(&stop), tx);
    let mut files = 0u64;
    let mut cancelled = false;
    loop {
        let deadline_left = caps.deadline.saturating_sub(started.elapsed());
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            break;
        }
        if deadline_left.is_zero() {
            run.stop(format!(
                "search took longer than {} s; stopped",
                caps.deadline.as_secs()
            ));
            break;
        }
        match rx.recv_timeout(TICK.min(deadline_left)) {
            Ok(SearchMsg::Batch(found)) => {
                let wire = run.admit(found);
                if !wire.is_empty() && send_matches(wire, emit).is_err() {
                    cancelled = true;
                    break;
                }
                if run.truncated {
                    break;
                }
            }
            Ok(SearchMsg::Error(e)) => run.error(e),
            Ok(SearchMsg::Done {
                files: f, matches, ..
            }) => {
                files = f as u64;
                if matches >= ENGINE_MAX_MATCHES {
                    // The engine stopped early even when the helper dropped those matches.
                    run.stop(format!(
                        "more than {ENGINE_MAX_MATCHES} matches found; search stopped"
                    ));
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    stop.store(true, Ordering::Release);
    // The walk checks the flag per entry and per line; give it a moment to end so its threads
    // do not outlive the answer by much, without letting a stuck read hold the answer.
    let until = Instant::now() + WIND_DOWN;
    loop {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(SearchMsg::Done { files: f, .. }) => {
                files = files.max(f as u64);
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    if engine.is_finished() {
        let _ = engine.join();
    }
    if cancelled {
        return Err(RpcError::Cancelled);
    }
    Ok(run.done(files, started))
}

struct SearchRun {
    owners: Vec<Root>,
    caps: Caps,
    /// Per file: whether its canonical path is beneath its root (asked once per file).
    inside: HashMap<PathBuf, bool>,
    hits: usize,
    bytes: usize,
    errors: Vec<String>,
    truncated: bool,
}

impl SearchRun {
    /// The matches of one engine batch that may go out, as wire matches, within the caps.
    fn admit(&mut self, found: Vec<ProjectMatch>) -> Vec<MatchWire> {
        let mut out = Vec::with_capacity(found.len());
        for m in found {
            if self.truncated {
                break;
            }
            let Some((root, rel)) = self.place(&m.path) else {
                continue;
            };
            let Some(w) = to_wire(root, rel, &m) else {
                continue;
            };
            let size = w.rel.len() + w.line_text.len() + MATCH_OVERHEAD;
            if self.hits + 1 > self.caps.max_hits {
                self.stop(format!(
                    "more than {} matches; search stopped",
                    self.caps.max_hits
                ));
                break;
            }
            if self.bytes + size > self.caps.max_bytes {
                self.stop(format!(
                    "results over {} MiB; search stopped",
                    self.caps.max_bytes / (1024 * 1024)
                ));
                break;
            }
            self.hits += 1;
            self.bytes += size;
            out.push(w);
        }
        out
    }

    /// Root id and relative path of a result file, or `None` when the file is not beneath its
    /// root once resolved (a link out, or a folder swapped for one during the walk).
    fn place(&mut self, path: &Path) -> Option<(u32, Vec<u8>)> {
        let root = self.owners.iter().find(|r| path.starts_with(&r.dir))?;
        let ok = *self
            .inside
            .entry(path.to_path_buf())
            .or_insert_with(|| fs::canonicalize(path).is_ok_and(|c| c.starts_with(&root.dir)));
        if !ok {
            return None;
        }
        let rel = path.strip_prefix(&root.dir).ok()?;
        Some((root.id, rel.as_os_str().as_bytes().to_vec()))
    }

    fn stop(&mut self, why: String) {
        if !self.truncated {
            self.truncated = true;
            self.error(why);
        }
    }

    fn error(&mut self, e: String) {
        if self.errors.len() < SEARCH_ERRORS_MAX {
            self.errors.push(clip(&e, TEXT_MAX));
        }
    }

    fn done(self, files: u64, started: Instant) -> Response {
        Response::SearchDone {
            files,
            matches: self.hits as u64,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            truncated: self.truncated,
            errors: self.errors,
        }
    }
}

/// `ProjectMatch` → `MatchWire`: the char range becomes a byte range into `line_text`. `None`
/// when the result breaks a wire bound (it is dropped rather than failing the whole batch).
fn to_wire(root: u32, rel: Vec<u8>, m: &ProjectMatch) -> Option<MatchWire> {
    let byte_at = |chars: usize| {
        m.line_text
            .char_indices()
            .nth(chars)
            .map_or(m.line_text.len(), |(i, _)| i)
    };
    let (s, e) = (byte_at(m.match_range.0), byte_at(m.match_range.1));
    let w = MatchWire {
        root,
        rel,
        line: m.line as u64,
        col: u32::try_from(m.col).unwrap_or(u32::MAX),
        line_text: m.line_text.clone(),
        range: (u32::try_from(s).ok()?, u32::try_from(e).ok()?),
    };
    (!w.rel.is_empty() && w.check().is_ok()).then_some(w)
}

/// Sends matches in events that each fit one frame.
fn send_matches(mut wire: Vec<MatchWire>, emit: &mut Emit<'_>) -> Result<(), SendError> {
    while !wire.is_empty() {
        let mut bytes = 0;
        let mut n = 0;
        for w in &wire {
            let size = w.rel.len() + w.line_text.len() + MATCH_OVERHEAD;
            if n > 0 && (n == SEARCH_BATCH_MAX || bytes + size > BATCH_BYTES) {
                break;
            }
            bytes += size;
            n += 1;
        }
        let rest = wire.split_off(n);
        emit(Event::SearchBatch(wire))?;
        wire = rest;
    }
    Ok(())
}

/// Lists the files of `roots` (canonical directories) through `emit` as `Files` events, at most
/// `max` paths in all and within `deadline`.
pub fn file_list(
    roots: &[Root],
    max: usize,
    deadline: Duration,
    cancel: &AtomicBool,
    emit: &mut Emit<'_>,
) -> Result<Response, RpcError> {
    let started = Instant::now();
    let mut sent = 0usize;
    let mut truncated = false;
    for root in roots {
        if sent >= max {
            truncated = true;
            break;
        }
        let (tx, rx) = mpsc::channel();
        let walker = FileIndex::build(root.dir.clone(), tx);
        let index = loop {
            if cancel.load(Ordering::Acquire) {
                // Dropping the receiver stops the walk at its next progress message.
                return Err(RpcError::Cancelled);
            }
            let left = deadline.saturating_sub(started.elapsed());
            if left.is_zero() {
                break None;
            }
            match rx.recv_timeout(TICK.min(left)) {
                Ok(IndexMsg::Ready(index)) => break Some(Some(index)),
                // An unreadable root is skipped, as locally.
                Ok(IndexMsg::Error(_)) | Err(RecvTimeoutError::Disconnected) => break Some(None),
                Ok(IndexMsg::Progress(_)) | Err(RecvTimeoutError::Timeout) => {}
            }
        };
        drop(rx);
        if walker.is_finished() {
            let _ = walker.join();
        }
        let index = match index {
            None => {
                truncated = true;
                break;
            }
            Some(None) => continue,
            Some(Some(index)) => index,
        };
        truncated |= index.truncated();
        let take = index.len().min(max - sent);
        truncated |= take < index.len();
        let paths = index.files()[..take]
            .iter()
            .map(|p| p.as_os_str().as_bytes())
            .filter(|rel| !rel.is_empty() && rel.len() <= PATH_MAX && !rel.contains(&0));
        sent += send_files(root.id, paths, emit).map_err(|_| RpcError::Cancelled)?;
    }
    Ok(Response::FileListDone { truncated })
}

fn send_files<'a>(
    root: u32,
    paths: impl Iterator<Item = &'a [u8]>,
    emit: &mut Emit<'_>,
) -> Result<usize, SendError> {
    let mut batch: Vec<RootRel> = Vec::new();
    let mut bytes = 0;
    let mut sent = 0;
    for rel in paths {
        let size = rel.len() + FILE_OVERHEAD;
        if !batch.is_empty() && (batch.len() == BATCH_MAX || bytes + size > BATCH_BYTES) {
            sent += batch.len();
            emit(Event::Files(std::mem::take(&mut batch)))?;
            bytes = 0;
        }
        bytes += size;
        batch.push((root, rel.to_vec()));
    }
    if !batch.is_empty() {
        sent += batch.len();
        emit(Event::Files(batch))?;
    }
    Ok(sent)
}

/// `s` cut to at most `max` bytes on a char boundary.
fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_clip_keeps_char_boundaries() {
        assert_eq!(clip("abc", 5), "abc");
        assert_eq!(clip("aé", 2), "a");
        assert_eq!(clip(&"x".repeat(300), TEXT_MAX).len(), TEXT_MAX);
    }

    #[test]
    fn search_wire_range_is_bytes_into_the_line() {
        let m = ProjectMatch {
            path: PathBuf::from("/r/a"),
            line: 3,
            col: 3,
            line_text: "éé needle".into(),
            match_range: (3, 9),
        };
        let w = to_wire(0, b"a".to_vec(), &m).expect("fits");
        assert_eq!(
            &w.line_text[w.range.0 as usize..w.range.1 as usize],
            "needle"
        );
    }
}
