//! Folder listings of [`RemoteFs`](crate::fs::RemoteFs) with a time budget.
//!
//! The explorer asks for a folder's children on the UI thread. Each ask fetches the listing
//! afresh (one `List` stream per folder and flag set at a time; a second ask joins the one in
//! flight) and waits at most [`LIST_WAIT`] for it. A late answer is kept and announced with the
//! caller's notice (a synthetic `Modified(dir)`); meanwhile the ask is answered with the last
//! listing of that folder or, without one, "pending" (`WouldBlock`).
//!
//! Client caps mirror the helper's (SEC-R29): a page holds at most [`BATCH_MAX`] entries and a
//! listing at most [`ENTRIES_MAX`]; more ends the stream and marks the listing truncated, so a
//! hostile helper cannot grow client memory without bound. Names that are not one plain path
//! component are dropped.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use vr_proto::msg::{DirEntry, Event, Request, Response};

use crate::error::RemoteError;
use crate::fs::lock;
use crate::session::{Item, Session};

/// How long `children` waits for a listing before it answers from the cache or "pending".
pub const LIST_WAIT: Duration = Duration::from_millis(300);
/// Entries of one `DirBatch` page (the helper's page cap).
pub const BATCH_MAX: usize = 10_000;
/// Entries of one listing (the helper's listing cap).
pub const ENTRIES_MAX: usize = 100_000;
/// Folders whose last listing is kept.
pub const LAST_MAX: usize = 256;
/// Deadline of one listing stream.
pub const LIST_DEADLINE: Duration = Duration::from_secs(30);

/// One listing request: folder and flags.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    /// The session generation whose helper gave out `root`: root ids are per helper process,
    /// so a listing is never shared across a reconnect (SEC-R16).
    pub generation: u64,
    pub root: u32,
    pub rel: Vec<u8>,
    pub hidden: bool,
    pub ignored: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub entries: Vec<DirEntry>,
    pub truncated: bool,
}

pub(crate) enum Answer {
    /// The listing fetched for this ask.
    Fresh(Arc<Listing>),
    /// The last listing of the folder; a fresher one is on its way.
    Stale(Arc<Listing>),
    /// Nothing yet; the notice runs when the answer is in.
    Pending,
}

type Notice = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct FetchState {
    result: Option<Result<Arc<Listing>, RemoteError>>,
    /// Set by an ask that stopped waiting; run once the result is in.
    notice: Option<Notice>,
}

#[derive(Default)]
struct Fetch {
    st: Mutex<FetchState>,
    cv: Condvar,
}

#[derive(Default)]
struct State {
    /// The last listing per folder and flags, with the tick it was last used at.
    last: HashMap<Key, (u64, Arc<Listing>)>,
    tick: u64,
    inflight: HashMap<Key, Arc<Fetch>>,
}

impl State {
    /// Keeps `l` as the last listing of `k`; past [`LAST_MAX`] folders the least recently
    /// used one is dropped, so the cache does not grow with every folder ever opened.
    fn remember(&mut self, k: Key, l: Arc<Listing>) {
        self.tick += 1;
        self.last.insert(k, (self.tick, l));
        if self.last.len() > LAST_MAX
            && let Some(old) = self
                .last
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
        {
            self.last.remove(&old);
        }
    }

    fn recall(&mut self, k: &Key) -> Option<Arc<Listing>> {
        self.tick += 1;
        let tick = self.tick;
        self.last.get_mut(k).map(|(t, l)| {
            *t = tick;
            l.clone()
        })
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    st: Arc<Mutex<State>>,
}

impl Cache {
    /// The listing of `key`, waiting at most `wait` (see the module text). `notice` runs on the
    /// fetch thread when an answer this ask did not wait for arrives.
    pub(crate) fn list(
        &self,
        session: &Session,
        key: Key,
        wait: Duration,
        notice: Notice,
    ) -> Result<Answer, RemoteError> {
        let fetch = {
            let mut st = lock(&self.st);
            match st.inflight.get(&key) {
                Some(f) => f.clone(),
                None => {
                    let f = Arc::new(Fetch::default());
                    st.inflight.insert(key.clone(), f.clone());
                    drop(st);
                    self.spawn(session.clone(), key.clone(), f.clone())?;
                    f
                }
            }
        };
        let until = Instant::now() + wait;
        let mut fs = lock(&fetch.st);
        while fs.result.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            fs = fetch
                .cv
                .wait_timeout(fs, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        if let Some(r) = &fs.result {
            return r.clone().map(Answer::Fresh);
        }
        // Under the fetch lock, so the fetch thread either sees this notice or has not yet
        // stored its result.
        if fs.notice.is_none() {
            fs.notice = Some(notice);
        }
        drop(fs);
        Ok(match lock(&self.st).recall(&key) {
            Some(l) => Answer::Stale(l),
            None => Answer::Pending,
        })
    }

    /// Drops the last listings of the workspace folder `root` (it was closed; its id may be
    /// handed out again).
    pub(crate) fn forget_root(&self, root: u32) {
        lock(&self.st).last.retain(|k, _| k.root != root);
    }

    fn spawn(&self, session: Session, key: Key, job: Arc<Fetch>) -> Result<(), RemoteError> {
        let state = self.st.clone();
        let k = key.clone();
        let f = job.clone();
        let started = thread::Builder::new()
            .name("vr-remote-list".into())
            .spawn(move || {
                let req = Request::List {
                    root: k.root,
                    rel: k.rel.clone(),
                    hidden: k.hidden,
                    ignored: k.ignored,
                };
                let r = fetch(&session, req).map(Arc::new);
                {
                    let mut st = lock(&state);
                    match &r {
                        Ok(l) => {
                            st.remember(k.clone(), l.clone());
                        }
                        // A folder that is gone or no longer a folder has no last listing.
                        Err(RemoteError::Rpc(_)) => {
                            st.last.remove(&k);
                        }
                        Err(_) => {}
                    }
                    if st.inflight.get(&k).is_some_and(|x| Arc::ptr_eq(x, &f)) {
                        st.inflight.remove(&k);
                    }
                }
                let notice = {
                    let mut fs = lock(&f.st);
                    fs.result = Some(r);
                    fs.notice.take()
                };
                f.cv.notify_all();
                if let Some(n) = notice {
                    n();
                }
            });
        if started.is_err() {
            let mut st = lock(&self.st);
            if st.inflight.get(&key).is_some_and(|x| Arc::ptr_eq(x, &job)) {
                st.inflight.remove(&key);
            }
            return Err(RemoteError::Busy);
        }
        Ok(())
    }
}

fn plain_name(name: &[u8]) -> bool {
    !name.is_empty() && name != b"." && name != b".." && !name.contains(&b'/') && !name.contains(&0)
}

/// Runs one `List` or `Browse` stream to its end under the client caps.
pub(crate) fn fetch(session: &Session, req: Request) -> Result<Listing, RemoteError> {
    let list = matches!(req, Request::List { .. });
    let mut st = session.open(req)?;
    st.set_deadline(Instant::now() + LIST_DEADLINE);
    let mut out = Listing::default();
    loop {
        match st.recv()? {
            Item::Event(Event::DirBatch(batch)) => {
                let over = batch.len() > BATCH_MAX;
                for e in batch.into_iter().take(BATCH_MAX) {
                    if out.entries.len() >= ENTRIES_MAX {
                        break;
                    }
                    // `.git` is never listed in a workspace folder, as locally.
                    if plain_name(&e.name) && !(list && e.name == b".git") {
                        out.entries.push(e);
                    }
                }
                if over || out.entries.len() >= ENTRIES_MAX {
                    // Dropping the stream cancels it; what was kept is shown as cut.
                    tracing::debug!(stream = st.id(), "listing over the client cap");
                    out.truncated = true;
                    return Ok(out);
                }
            }
            Item::Done(Response::Dir { truncated }) => {
                out.truncated |= truncated;
                return Ok(out);
            }
            Item::Done(_) => return Err(RemoteError::Disconnected),
            Item::Event(_) | Item::Data(_) | Item::End => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_cache_plain_name_refuses_paths_and_dots() {
        assert!(plain_name(b"a.txt"));
        assert!(plain_name(b".hidden"));
        for bad in [&b""[..], b".", b"..", b"a/b", b"a\0"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }

    fn key(root: u32, rel: &str) -> Key {
        Key {
            generation: 0,
            root,
            rel: rel.as_bytes().to_vec(),
            hidden: false,
            ignored: false,
        }
    }

    #[test]
    fn fs_cache_last_listings_are_capped_dropping_the_least_recently_used() {
        let mut st = State::default();
        for i in 0..LAST_MAX {
            st.remember(key(0, &format!("d{i}")), Arc::new(Listing::default()));
        }
        // Asked again: now the most recently used.
        assert!(st.recall(&key(0, "d0")).is_some());
        st.remember(key(0, "new"), Arc::new(Listing::default()));
        assert_eq!(st.last.len(), LAST_MAX);
        assert!(st.recall(&key(0, "d0")).is_some(), "recently used is kept");
        assert!(
            st.recall(&key(0, "d1")).is_none(),
            "least recently used is dropped"
        );
        assert!(st.recall(&key(0, "new")).is_some());
    }

    #[test]
    fn fs_cache_forget_root_drops_only_that_roots_listings() {
        let cache = Cache::default();
        {
            let mut st = lock(&cache.st);
            st.remember(key(0, "a"), Arc::new(Listing::default()));
            st.remember(key(1, "a"), Arc::new(Listing::default()));
        }
        cache.forget_root(0);
        let mut st = lock(&cache.st);
        assert!(st.recall(&key(0, "a")).is_none());
        assert!(st.recall(&key(1, "a")).is_some());
    }
}
