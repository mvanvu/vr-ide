//! Folder listings of [`RemoteFs`](crate::fs::RemoteFs) with a time budget.
//!
//! The explorer asks for a folder's children on the UI thread. Each ask fetches the listing
//! afresh and waits at most [`LIST_WAIT`] for it. One `List` stream per folder and flag set runs
//! at a time: an ask that comes while one runs never takes that stream's answer (the helper may
//! have read the folder before a write of ours or a change the watcher reported, which is why
//! the folder is asked again); it shares the next fetch, which starts when the running one ends.
//! A late answer is kept and announced with the caller's notice (a synthetic `Modified(dir)`),
//! only once the fetch the latest late ask waits for is in; meanwhile the ask is answered with
//! the last listing of that folder or, without one, "pending" (`WouldBlock`).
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
    /// The last listing of the folder; a fresher one is on its way and announced. `early`: an
    /// earlier ask's announcement was still to come when this ask stopped waiting (the two now
    /// share one), so this ask was not made on that announcement.
    Stale { listing: Arc<Listing>, early: bool },
    /// Nothing yet; the notice runs when the answer is in.
    Pending,
}

type Notice = Box<dyn FnOnce() + Send>;
/// One fetch's work: runs its stream to the end on the fetch thread.
type Run = Box<dyn FnOnce() -> Result<Listing, RemoteError> + Send>;

/// Where listings come from: the helper through a session, or a stand-in in tests.
pub(crate) trait Source: Clone + Send + 'static {
    /// Runs one `List` stream to its end.
    fn list(&self, req: Request) -> Result<Listing, RemoteError>;
}

impl Source for Session {
    fn list(&self, req: Request) -> Result<Listing, RemoteError> {
        fetch(self, req)
    }
}

/// One fetch of a folder: its order among all fetches, and its result once in.
struct Fetch {
    seq: u64,
    result: Mutex<Option<Result<Arc<Listing>, RemoteError>>>,
    cv: Condvar,
}

impl Fetch {
    fn new(seq: u64) -> Arc<Fetch> {
        Arc::new(Fetch {
            seq,
            result: Mutex::new(None),
            cv: Condvar::new(),
        })
    }
}

/// The fetches of one folder and flag set while one runs.
#[derive(Default)]
struct Slot {
    /// The fetch asks share while one runs; it starts when the running one ends.
    next: Option<(Arc<Fetch>, Run)>,
    /// The notice of the latest ask that stopped waiting, with the order of the fetch it waits
    /// for: an earlier fetch that ends does not run it, as its answer may predate that ask.
    notice: Option<(u64, Notice)>,
}

#[derive(Default)]
struct State {
    /// The last listing per folder and flags, with the tick it was last used at.
    last: HashMap<Key, (u64, Arc<Listing>)>,
    tick: u64,
    /// Order of the fetches made so far.
    seq: u64,
    /// The folders with a fetch running.
    slots: HashMap<Key, Slot>,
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
    pub(crate) fn list<S: Source>(
        &self,
        source: &S,
        key: Key,
        wait: Duration,
        notice: Notice,
    ) -> Result<Answer, RemoteError> {
        let run: Run = {
            let source = source.clone();
            let req = Request::List {
                root: key.root,
                rel: key.rel.clone(),
                hidden: key.hidden,
                ignored: key.ignored,
            };
            Box::new(move || source.list(req))
        };
        let (fetch, start) = {
            let mut st = lock(&self.st);
            st.seq += 1;
            let seq = st.seq;
            match st.slots.get_mut(&key) {
                // A stream runs: its answer may predate this ask, which shares the next one.
                Some(slot) => match &slot.next {
                    Some((f, _)) => (f.clone(), None),
                    None => {
                        let f = Fetch::new(seq);
                        slot.next = Some((f.clone(), run));
                        (f, None)
                    }
                },
                None => {
                    st.slots.insert(key.clone(), Slot::default());
                    let f = Fetch::new(seq);
                    (f.clone(), Some((f, run)))
                }
            }
        };
        if let Some((f, run)) = start {
            self.spawn(key.clone(), f, run)?;
        }
        let until = Instant::now() + wait;
        {
            let mut r = lock(&fetch.result);
            while r.is_none() {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                r = fetch
                    .cv
                    .wait_timeout(r, left)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
            if let Some(r) = &*r {
                return r.clone().map(Answer::Fresh);
            }
        }
        let mut st = lock(&self.st);
        // Under the state lock, where the fetch thread stores its result and takes the notice:
        // either the result is in now or that thread finds this notice.
        if let Some(r) = &*lock(&fetch.result) {
            return r.clone().map(Answer::Fresh);
        }
        let mut early = false;
        if let Some(slot) = st.slots.get_mut(&key) {
            early = slot.notice.is_some();
            let need = slot
                .notice
                .as_ref()
                .map_or(fetch.seq, |(n, _)| (*n).max(fetch.seq));
            slot.notice = Some((need, notice));
        }
        Ok(match st.recall(&key) {
            Some(listing) => Answer::Stale { listing, early },
            None => Answer::Pending,
        })
    }

    /// Drops the last listings of the workspace folder `root` (it was closed; its id may be
    /// handed out again).
    pub(crate) fn forget_root(&self, root: u32) {
        lock(&self.st).last.retain(|k, _| k.root != root);
    }

    /// Runs `first` on a thread of its own, then each fetch queued behind it, one stream at a
    /// time, until no ask waits for a newer one.
    fn spawn(&self, key: Key, first: Arc<Fetch>, run: Run) -> Result<(), RemoteError> {
        let state = self.st.clone();
        let k = key.clone();
        let job = first.clone();
        let started = thread::Builder::new()
            .name("vr-remote-list".into())
            .spawn(move || {
                let (mut fetch, mut run) = (job, run);
                loop {
                    let r = run().map(Arc::new);
                    let (notice, next) = {
                        let mut st = lock(&state);
                        match &r {
                            Ok(l) => st.remember(k.clone(), l.clone()),
                            // A folder that is gone or not a folder has no last listing.
                            Err(RemoteError::Rpc(_)) => {
                                st.last.remove(&k);
                            }
                            Err(_) => {}
                        }
                        *lock(&fetch.result) = Some(r);
                        let mut slot = st.slots.remove(&k).unwrap_or_default();
                        let next = slot.next.take();
                        // A notice waiting for a newer fetch stays for it; with none queued
                        // (never the case for a newer one) it runs rather than being lost.
                        let notice = match slot.notice.take() {
                            Some((need, n)) if need <= fetch.seq || next.is_none() => Some(n),
                            other => {
                                slot.notice = other;
                                None
                            }
                        };
                        if next.is_some() {
                            st.slots.insert(k.clone(), slot);
                        }
                        (notice, next)
                    };
                    fetch.cv.notify_all();
                    if let Some(n) = notice {
                        n();
                    }
                    match next {
                        Some((f, r)) => (fetch, run) = (f, r),
                        None => break,
                    }
                }
            });
        if started.is_err() {
            // No thread: every ask waiting on this folder gets the error at once, and one that
            // stopped waiting is told, so its folder is asked again. The results are stored in
            // the same state-lock section that drops the slot, as the fetch thread does: an ask
            // that finds no slot finds its result.
            let (fetches, notice) = {
                let mut st = lock(&self.st);
                let slot = st.slots.remove(&key).unwrap_or_default();
                let fetches: Vec<Arc<Fetch>> = std::iter::once(first)
                    .chain(slot.next.map(|(f, _)| f))
                    .collect();
                for f in &fetches {
                    *lock(&f.result) = Some(Err(RemoteError::Busy));
                }
                (fetches, slot.notice)
            };
            for f in &fetches {
                f.cv.notify_all();
            }
            if let Some((_, n)) = notice {
                n();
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

    /// How long a test waits for something that comes at once on an idle machine.
    const SETTLE: Duration = Duration::from_secs(10);

    #[derive(Default)]
    struct FolderState {
        names: Vec<&'static str>,
        /// Streams sent so far.
        sent: usize,
        /// Streams that may answer: the first `let_go` sent.
        let_go: usize,
        running: usize,
        most_running: usize,
    }

    /// A server folder a test changes, listed by streams it holds: each stream reads the folder
    /// when it is sent and answers only once the test lets it go.
    #[derive(Clone, Default)]
    struct Folder(Arc<(Mutex<FolderState>, Condvar)>);

    impl Folder {
        fn with(names: &[&'static str]) -> Folder {
            let f = Folder::default();
            lock(&f.0.0).names = names.to_vec();
            f
        }

        fn write(&self, name: &'static str) {
            lock(&self.0.0).names.push(name);
        }

        fn let_go_all(&self) {
            lock(&self.0.0).let_go = usize::MAX;
            self.0.1.notify_all();
        }

        /// Waits until `n` streams were sent.
        fn wait_sent(&self, n: usize) -> bool {
            self.wait(|s| s.sent >= n)
        }

        fn wait(&self, done: impl Fn(&FolderState) -> bool) -> bool {
            let until = Instant::now() + SETTLE;
            let mut s = lock(&self.0.0);
            while !done(&s) {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                s = self.0.1.wait_timeout(s, left).unwrap().0;
            }
            true
        }

        fn sent(&self) -> usize {
            lock(&self.0.0).sent
        }

        fn most_running(&self) -> usize {
            lock(&self.0.0).most_running
        }
    }

    impl Source for Folder {
        fn list(&self, _req: Request) -> Result<Listing, RemoteError> {
            let (st, cv) = &*self.0;
            let mut s = lock(st);
            let n = s.sent;
            s.sent += 1;
            s.running += 1;
            s.most_running = s.most_running.max(s.running);
            let names = s.names.clone();
            cv.notify_all();
            while s.let_go <= n {
                s = cv.wait(s).unwrap();
            }
            s.running -= 1;
            cv.notify_all();
            Ok(Listing {
                entries: names
                    .iter()
                    .map(|n| DirEntry {
                        name: n.as_bytes().to_vec(),
                        kind: vr_proto::msg::EntryKind::File,
                        ignored: false,
                    })
                    .collect(),
                truncated: false,
            })
        }
    }

    fn names(l: &Listing) -> Vec<String> {
        l.entries
            .iter()
            .map(|e| String::from_utf8_lossy(&e.name).into_owned())
            .collect()
    }

    fn no_notice() -> Notice {
        Box::new(|| {})
    }

    /// Waits until no fetch of the cache runs.
    fn idle(cache: &Cache) -> bool {
        let until = Instant::now() + SETTLE;
        while !lock(&cache.st).slots.is_empty() {
            if Instant::now() > until {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// LOST-UPDATE: a re-read asked after a write whose answer comes in time is read by a
    /// stream sent after the write, never by the one that read the folder before it.
    #[test]
    fn fs_cache_a_re_read_after_a_write_never_takes_a_stream_sent_before_it() {
        let cache = Cache::default();
        let folder = Folder::with(&["a.txt"]);
        let k = key(0, "");
        // An earlier ask leaves its stream on its way; that stream read the folder already.
        assert!(matches!(
            cache.list(&folder, k.clone(), Duration::ZERO, no_notice()),
            Ok(Answer::Pending)
        ));
        assert!(folder.wait_sent(1));
        folder.write("saved.txt");
        // The earlier stream answers while the re-read waits: once the re-read is queued, or
        // after SETTLE for a cache that queues nothing.
        let answerer = {
            let (folder, st, k) = (folder.clone(), cache.st.clone(), k.clone());
            thread::spawn(move || {
                let until = Instant::now() + SETTLE;
                while !lock(&st).slots.get(&k).is_some_and(|s| s.next.is_some())
                    && Instant::now() < until
                {
                    thread::sleep(Duration::from_millis(5));
                }
                folder.let_go_all();
            })
        };
        let answer = cache.list(&folder, k.clone(), 2 * SETTLE, no_notice());
        answerer.join().unwrap();
        match answer {
            Ok(Answer::Fresh(l)) => assert_eq!(names(&l), ["a.txt", "saved.txt"]),
            Ok(Answer::Stale { .. } | Answer::Pending) => panic!("not answered in time"),
            Err(e) => panic!("{e}"),
        }
        assert!(idle(&cache));
        assert_eq!(folder.most_running(), 1, "one stream per folder at a time");
    }

    /// LOST-UPDATE on the late path: asks that stopped waiting are announced once, and only
    /// when a listing read after the latest of them is in, so the re-read the announcement
    /// starts gets it (even when that re-read is late again and takes the last listing).
    #[test]
    fn fs_cache_a_late_answer_is_announced_with_a_listing_read_after_the_latest_late_ask() {
        let cache = Cache::default();
        let folder = Folder::with(&["a.txt"]);
        let k = key(0, "");
        let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let notice = || -> Notice {
            let (st, seen, k) = (cache.st.clone(), seen.clone(), k.clone());
            Box::new(move || {
                let last = lock(&st).recall(&k).map(|l| names(&l)).unwrap_or_default();
                lock(&seen).push(last);
            })
        };
        assert!(matches!(
            cache.list(&folder, k.clone(), Duration::ZERO, notice()),
            Ok(Answer::Pending)
        ));
        assert!(folder.wait_sent(1));
        folder.write("saved.txt");
        // Two asks after the write while the first stream runs: both stop waiting.
        for _ in 0..2 {
            assert!(matches!(
                cache.list(&folder, k.clone(), Duration::ZERO, notice()),
                Ok(Answer::Pending)
            ));
        }
        folder.let_go_all();
        assert!(idle(&cache));
        assert_eq!(*lock(&seen), [vec!["a.txt", "saved.txt"]]);
        assert_eq!(
            folder.sent(),
            2,
            "the asks behind a stream share the next one"
        );
        assert_eq!(folder.most_running(), 1, "one stream per folder at a time");
        // The announced re-read, late again, takes the listing read after the write, and is
        // made on that announcement.
        match cache.list(&folder, k, Duration::ZERO, no_notice()) {
            Ok(Answer::Stale { listing, early }) => {
                assert_eq!(names(&listing), ["a.txt", "saved.txt"]);
                assert!(!early, "made after the announcement ran");
            }
            Ok(Answer::Fresh(l)) => assert_eq!(names(&l), ["a.txt", "saved.txt"]),
            Ok(Answer::Pending) => panic!("pending with a last listing"),
            Err(e) => panic!("{e}"),
        }
        assert!(idle(&cache));
    }

    /// A late ask made while an earlier late ask's announcement is still to come is told so
    /// (`early`): whatever made it, it was not that announcement. Both share one announcement;
    /// a late ask made after it ran is not early.
    #[test]
    fn fs_cache_a_late_ask_before_an_earlier_ones_announcement_is_early() {
        let cache = Cache::default();
        let folder = Folder::with(&["a.txt"]);
        let k = key(0, "");
        let ran: Arc<Mutex<usize>> = Arc::default();
        let notice = || -> Notice {
            let ran = ran.clone();
            Box::new(move || *lock(&ran) += 1)
        };
        // A last listing to answer from: only the first stream answers.
        lock(&folder.0.0).let_go = 1;
        assert!(matches!(
            cache.list(&folder, k.clone(), SETTLE, no_notice()),
            Ok(Answer::Fresh(_))
        ));
        assert!(idle(&cache));
        assert!(matches!(
            cache.list(&folder, k.clone(), Duration::ZERO, notice()),
            Ok(Answer::Stale { early: false, .. })
        ));
        assert!(matches!(
            cache.list(&folder, k.clone(), Duration::ZERO, notice()),
            Ok(Answer::Stale { early: true, .. })
        ));
        folder.let_go_all();
        assert!(idle(&cache));
        assert_eq!(*lock(&ran), 1, "one announcement for both");
        assert!(matches!(
            cache.list(&folder, k, Duration::ZERO, no_notice()),
            Ok(Answer::Fresh(_) | Answer::Stale { early: false, .. })
        ));
        assert!(idle(&cache));
    }
}
