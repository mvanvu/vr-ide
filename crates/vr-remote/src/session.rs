//! Protocol session over a transport: handshake, demux, requests, streams, deadlines, cancel,
//! credit, heartbeat and states.
//!
//! The server is untrusted (SEC-R6, SEC-R7, SEC-R29). It can only answer requests this client
//! opened and push events or data on their streams, and each of those must fit the request that
//! opened the stream: the right answer variant, only that request's event kinds, data only where
//! the request reads data, never more than the request's byte limit or the granted PTY credit.
//! Anything else is a [`Violation`]: the connection is closed and every call fails. Nothing the
//! server sends makes this module touch a local file, start a process or act on its own; it only
//! hands typed items to the code that opened the stream. Client-side buffers are capped per
//! stream and per session, so a server that floods a stream nobody reads cannot grow memory.
//!
//! Threads: one reader (marker scan, then frame demux), one writer (control frames before bulk
//! data) and one heartbeat timer. Logs carry event names, stream ids, sizes and error kinds only
//! (SEC-R26).

use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

use vr_proto::PROTO;
use vr_proto::frame::{FrameDecoder, Side};
use vr_proto::limits::{
    INITIAL_PTY_CREDIT, INITIAL_PTY_INPUT_CREDIT, MAX_DATA, MAX_FILE, MAX_PTYS, MAX_STREAMS,
    PRE_MARKER_TAIL,
};
use vr_proto::marker::{self, MarkerScanner, Nonce, Scan};
use vr_proto::msg::{ClientMsg, Event, Request, Response, RpcError, ServerMsg};

use crate::error::{self, ConnectError, RemoteError, Step, Violation};
use crate::remote::HostInfo;
use crate::transport::{Killer, Transport};

/// Both caps count wire body bytes. A decoded batch (`DirBatch` of short names) costs up to about
/// 4x its wire size, so real memory is bounded by about 4x these caps (16 MiB per stream, 128 MiB
/// per session); it stays bounded, which is what SEC-R29 needs.
/// Bytes a stream may hold that its consumer has not taken yet; past it the stream is cancelled
/// with [`RemoteError::Overflow`] (SEC-R29 client mirror).
pub const STREAM_QUEUE_MAX: usize = 4 * 1024 * 1024;
/// The same cap over all streams of one session.
pub const SESSION_QUEUE_MAX: usize = 32 * 1024 * 1024;
/// How long `Shutdown` may wait: the helper grants its processes about 8 s before it answers.
pub const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(10);
/// Data frames waiting for the writer; a sender blocks above it, up to its deadline.
const BULK_QUEUE_MAX: usize = 1024 * 1024;
/// How long the reader may go on after a write failed before the link is declared lost, so an
/// answer the helper sent before it closed still reaches its stream.
const WRITE_FAIL_GRACE: Duration = Duration::from_secs(1);
const READ_CHUNK: usize = 16 * 1024;

/// `Hello.client` of this build.
pub const CLIENT: &str = concat!("vr-ide ", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// Sent in `Hello`.
    pub client: String,
    /// `Welcome.server` must equal this exactly (SEC-R7).
    pub expect_server: String,
    /// Marker and `Welcome` must arrive within this (SEC-R5: 15 s).
    pub start_timeout: Duration,
    pub ping_every: Duration,
    /// No frame for this long → `Stalled` and the transport is killed.
    pub stall_after: Duration,
    /// How long a data send may wait for room in the send queue when its stream has no
    /// deadline of its own (SEC-R29).
    pub send_timeout: Duration,
    /// How long the reader may go on after a write failed before the link is declared lost.
    pub write_fail_grace: Duration,
}

impl SessionOptions {
    pub fn new(expect_server: impl Into<String>) -> Self {
        SessionOptions {
            client: CLIENT.into(),
            expect_server: expect_server.into(),
            start_timeout: Duration::from_secs(15),
            ping_every: Duration::from_secs(5),
            stall_after: Duration::from_secs(15),
            send_timeout: Duration::from_secs(30),
            write_fail_grace: WRITE_FAIL_GRACE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Connected,
    /// No frame within `stall_after`; the transport was killed.
    Stalled,
    /// The transport ended or failed.
    Dropped,
    /// The server broke the protocol; the transport was killed.
    Violated(Violation),
    /// Closed by this client.
    Closed,
}

/// One thing a stream delivers, in arrival order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Event(Event),
    Data(Vec<u8>),
    /// End of the server's data on this stream.
    End,
    /// The answer; the stream is closed.
    Done(Response),
}

enum Delivery {
    Item(Item, usize),
    Fail(RemoteError),
}

/// The request kind a stream was opened for; decides which frames may arrive on it. List
/// lengths of answers that must match the request are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Hello,
    OpenRoot,
    CloseRoot,
    Browse,
    List,
    Stat,
    Hash,
    Read,
    Write,
    Create,
    Rename,
    Copy,
    Delete(usize),
    Watch,
    WatchSet,
    Search,
    FileList,
    GitRun,
    GitProbe(usize),
    PtyOpen,
    PtyResize,
    PtySignal,
    Shutdown,
}

/// Data the server may send on a stream.
#[derive(Debug, Clone, Copy)]
enum DataRule {
    None,
    /// At most this many bytes over the stream's life.
    Limit(u64),
    /// PTY output, bounded by the credit the client granted.
    Credit,
}

fn op_of(req: &Request) -> (Op, DataRule) {
    let none = DataRule::None;
    match req {
        Request::Hello { .. } => (Op::Hello, none),
        Request::OpenRoot { .. } => (Op::OpenRoot, none),
        Request::CloseRoot { .. } => (Op::CloseRoot, none),
        Request::Browse { .. } => (Op::Browse, none),
        Request::List { .. } => (Op::List, none),
        Request::Stat { .. } => (Op::Stat, none),
        Request::Hash { .. } => (Op::Hash, none),
        Request::Read { max, .. } => (Op::Read, DataRule::Limit((*max).min(MAX_FILE))),
        Request::Write { .. } => (Op::Write, none),
        Request::Create { .. } => (Op::Create, none),
        Request::Rename { .. } => (Op::Rename, none),
        Request::Copy { .. } => (Op::Copy, none),
        Request::Delete { rels, .. } => (Op::Delete(rels.len()), none),
        Request::Watch => (Op::Watch, none),
        Request::WatchSet { .. } => (Op::WatchSet, none),
        Request::Search { .. } => (Op::Search, none),
        Request::FileList { .. } => (Op::FileList, none),
        Request::GitRun { max_output, .. } => (Op::GitRun, DataRule::Limit(*max_output)),
        Request::GitProbe { paths } => (Op::GitProbe(paths.len()), none),
        Request::PtyOpen { .. } => (Op::PtyOpen, DataRule::Credit),
        Request::PtyResize { .. } => (Op::PtyResize, none),
        Request::PtySignal { .. } => (Op::PtySignal, none),
        Request::Shutdown => (Op::Shutdown, none),
    }
}

/// Whether `res` is a possible answer to `op`.
fn answer_fits(op: Op, res: &Response) -> bool {
    match res {
        Response::Welcome { .. } => op == Op::Hello,
        Response::Root { .. } => op == Op::OpenRoot,
        Response::Ok => matches!(
            op,
            Op::CloseRoot
                | Op::Create
                | Op::Rename
                | Op::Copy
                | Op::Watch
                | Op::WatchSet
                | Op::PtyResize
                | Op::PtySignal
                | Op::Shutdown
        ),
        Response::Dir { .. } => matches!(op, Op::List | Op::Browse),
        Response::Stat(..) => op == Op::Stat,
        Response::Token(..) => op == Op::Hash,
        Response::ReadDone { .. } => op == Op::Read,
        Response::Written { .. } => op == Op::Write,
        Response::Deleted(v) => op == Op::Delete(v.len()),
        Response::SearchDone { .. } => op == Op::Search,
        Response::FileListDone { .. } => op == Op::FileList,
        Response::GitDone { .. } => op == Op::GitRun,
        Response::Probes(v) => op == Op::GitProbe(v.len()),
        Response::PtyExit { .. } => op == Op::PtyOpen,
    }
}

/// Whether `evt` may arrive on a stream opened for `op`.
fn event_fits(op: Op, evt: &Event) -> bool {
    match evt {
        Event::DirBatch(..) => matches!(op, Op::List | Op::Browse),
        Event::Fs(..) => op == Op::Watch,
        Event::SearchBatch(..) => op == Op::Search,
        Event::Files(..) => op == Op::FileList,
        Event::PtyStarted { .. } | Event::PtyFg { .. } => op == Op::PtyOpen,
    }
}

struct Slot {
    op: Op,
    tx: Sender<Delivery>,
    queued: Arc<AtomicUsize>,
    overflowed: Arc<AtomicBool>,
    /// Set when the stream's answer was queued, so a state watcher can tell an answer that
    /// arrived before a drop from one that never came.
    answered: Arc<AtomicBool>,
    rule: DataRule,
    data_seen: u64,
    credit: u64,
    /// PTY input bytes this client may still send (starting credit plus `InputCredit` grants,
    /// minus what it queued).
    input_credit: u64,
    ended: bool,
    /// Cancelled by this client: its late frames are dropped, its answer closes it.
    cancelled: bool,
}

type Watcher = Arc<dyn Fn(&SessionState) + Send + Sync>;

struct State {
    state: SessionState,
    next_id: u32,
    slots: HashMap<u32, Slot>,
    watchers: Vec<Watcher>,
    last_ping: u64,
    last_pong: u64,
}

struct OutQ {
    control: VecDeque<Vec<u8>>,
    /// Data and `End` frames with their stream id.
    bulk: VecDeque<(u32, Vec<u8>)>,
    bulk_bytes: usize,
    closed: bool,
}

/// Frames waiting for the writer thread. Control frames (requests, cancel, credit, ping) never
/// block their sender and go first; data and `End` keep their order behind them and block the
/// sender while more than [`BULK_QUEUE_MAX`] is queued, never past the sender's deadline.
struct Outbox {
    q: Mutex<OutQ>,
    cv: Condvar,
}

enum Push {
    Queued,
    Closed,
    /// No room before the deadline; nothing was queued.
    TimedOut,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Outbox {
    fn push_control(&self, b: Vec<u8>) -> bool {
        let mut q = lock(&self.q);
        if q.closed {
            return false;
        }
        q.control.push_back(b);
        self.cv.notify_all();
        true
    }

    /// Queues stream `id`'s frame, waiting for room until `deadline` (a helper that stops
    /// reading must not hang the sender, SEC-R29).
    fn push_bulk(&self, id: u32, b: Vec<u8>, deadline: Instant) -> Push {
        let mut q = lock(&self.q);
        while !q.closed && q.bulk_bytes >= BULK_QUEUE_MAX {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Push::TimedOut;
            }
            q = self
                .cv
                .wait_timeout(q, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        if q.closed {
            return Push::Closed;
        }
        q.bulk_bytes += b.len();
        q.bulk.push_back((id, b));
        self.cv.notify_all();
        Push::Queued
    }

    /// Drops stream `id`'s frames still queued; its stream was cancelled, so the helper would
    /// drop them anyway, and they would only hold back other streams' data. `cancel` is queued
    /// in the same step, so no frame of `id` can reach the wire after it.
    fn purge(&self, id: u32, cancel: Option<Vec<u8>>) {
        let mut q = lock(&self.q);
        q.bulk.retain(|(s, _)| *s != id);
        q.bulk_bytes = q.bulk.iter().map(|(_, b)| b.len()).sum();
        if let Some(b) = cancel
            && !q.closed
        {
            q.control.push_back(b);
        }
        self.cv.notify_all();
    }

    /// Next frame to write; `None` once closed.
    fn pop(&self) -> Option<Vec<u8>> {
        let mut q = lock(&self.q);
        loop {
            if q.closed {
                return None;
            }
            if let Some(b) = q.control.pop_front() {
                return Some(b);
            }
            if let Some((_, b)) = q.bulk.pop_front() {
                q.bulk_bytes -= b.len();
                self.cv.notify_all();
                return Some(b);
            }
            q = self.cv.wait(q).unwrap_or_else(|p| p.into_inner());
        }
    }

    fn close(&self) {
        let mut q = lock(&self.q);
        q.closed = true;
        q.control.clear();
        q.bulk.clear();
        q.bulk_bytes = 0;
        self.cv.notify_all();
    }
}

struct Shared {
    st: Mutex<State>,
    /// Signalled when the session leaves `Connected`.
    ended: Condvar,
    /// With `st`: signalled on an input grant, a cancel, an answer and the end of the session,
    /// which is what a PTY sender waiting for input credit looks at.
    input_cv: Condvar,
    out: Outbox,
    killer: Killer,
    queued_total: AtomicUsize,
    epoch: Instant,
    last_rx_ms: AtomicU64,
    stop_heartbeat: Mutex<Option<Sender<()>>>,
    send_timeout: Duration,
    write_fail_grace: Duration,
}

impl Shared {
    fn touch(&self) {
        let ms = u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last_rx_ms.store(ms, Ordering::Relaxed);
    }

    fn last_rx(&self) -> Instant {
        self.epoch + Duration::from_millis(self.last_rx_ms.load(Ordering::Relaxed))
    }

    fn state(&self) -> SessionState {
        lock(&self.st).state.clone()
    }

    fn connected(&self) -> bool {
        lock(&self.st).state == SessionState::Connected
    }

    /// Moves a connected session to its final state `s`: closes the outbox, kills the transport,
    /// fails every open stream and tells the watchers. Later calls do nothing.
    fn end(&self, s: SessionState) {
        let (watchers, slots) = {
            let mut st = lock(&self.st);
            if st.state != SessionState::Connected {
                return;
            }
            st.state = s.clone();
            self.ended.notify_all();
            self.input_cv.notify_all();
            (st.watchers.clone(), std::mem::take(&mut st.slots))
        };
        match &s {
            SessionState::Violated(v) => tracing::warn!(violation = ?v, "remote session ended"),
            SessionState::Connected
            | SessionState::Stalled
            | SessionState::Dropped
            | SessionState::Closed => tracing::debug!(state = ?s, "remote session ended"),
        }
        self.out.close();
        self.killer.kill();
        lock(&self.stop_heartbeat).take();
        for slot in slots.into_values() {
            let _ = slot.tx.send(Delivery::Fail(RemoteError::Disconnected));
        }
        for w in watchers {
            w(&s);
        }
    }

    /// Waits at most `d` for the session to leave `Connected`.
    fn wait_end(&self, d: Duration) {
        let st = lock(&self.st);
        let _ = self
            .ended
            .wait_timeout_while(st, d, |s| s.state == SessionState::Connected)
            .unwrap_or_else(|p| p.into_inner());
    }

    fn send_control(&self, m: &ClientMsg) -> Result<(), RemoteError> {
        let mut b = Vec::new();
        m.encode(&mut b).map_err(RemoteError::Invalid)?;
        if self.out.push_control(b) {
            Ok(())
        } else {
            Err(RemoteError::Disconnected)
        }
    }

    fn cancel_stream(&self, id: u32) {
        let mut st = lock(&self.st);
        if let Some(slot) = st.slots.get_mut(&id)
            && !slot.cancelled
        {
            slot.cancelled = true;
            tracing::debug!(stream = id, "cancel");
            let _ = self.send_control(&ClientMsg::Cancel { stream: id });
            self.input_cv.notify_all();
        }
    }

    /// Cancels stream `id` and drops its queued frames in one outbox step (a send that missed its
    /// deadline): the writer never sends a frame of `id` after the Cancel.
    fn cancel_and_purge(&self, id: u32) {
        let mut st = lock(&self.st);
        let mut cancel = None;
        if let Some(slot) = st.slots.get_mut(&id)
            && !slot.cancelled
        {
            slot.cancelled = true;
            tracing::debug!(stream = id, "cancel");
            let mut b = Vec::new();
            let msg = ClientMsg::Cancel { stream: id };
            if msg.encode(&mut b).is_ok() {
                cancel = Some(b);
            }
            self.input_cv.notify_all();
        }
        self.out.purge(id, cancel);
    }

    fn ping(&self) {
        let v = {
            let mut st = lock(&self.st);
            st.last_ping += 1;
            st.last_ping
        };
        let _ = self.send_control(&ClientMsg::Ping(v));
    }

    /// Queues `item` for the slot's consumer, or cancels the stream when the caps are hit.
    fn deliver(&self, id: u32, slot: &mut Slot, item: Item, n: usize) {
        if slot.overflowed.load(Ordering::Relaxed) {
            return;
        }
        let stream_q = slot.queued.load(Ordering::Relaxed);
        let total = self.queued_total.load(Ordering::Relaxed);
        if stream_q + n > STREAM_QUEUE_MAX || total + n > SESSION_QUEUE_MAX {
            tracing::debug!(
                stream = id,
                queued = stream_q,
                "stream buffer full, cancelling"
            );
            slot.overflowed.store(true, Ordering::Relaxed);
            slot.cancelled = true;
            let _ = self.send_control(&ClientMsg::Cancel { stream: id });
            // A PTY sender waiting for input credit sees the cancel at once.
            self.input_cv.notify_all();
            return;
        }
        slot.queued.fetch_add(n, Ordering::Relaxed);
        self.queued_total.fetch_add(n, Ordering::Relaxed);
        if slot.tx.send(Delivery::Item(item, n)).is_err() {
            slot.queued.fetch_sub(n, Ordering::Relaxed);
            self.queued_total.fetch_sub(n, Ordering::Relaxed);
        }
    }

    /// Applies one server frame; `n` is its body size. An error closes the connection.
    fn dispatch(&self, m: ServerMsg, n: usize) -> Result<(), Violation> {
        let mut st = lock(&self.st);
        match m {
            ServerMsg::Pong(v) => {
                if v <= st.last_pong || v > st.last_ping {
                    return Err(Violation::UnsolicitedPong);
                }
                st.last_pong = v;
                Ok(())
            }
            ServerMsg::Res { stream, res } => {
                // A violation is judged while the slot is still registered: removing it first would
                // drop its sender and let the waiting stream see a dead link before the session
                // records the violation.
                let known = st
                    .slots
                    .get(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                if !known.cancelled && res.as_ref().is_ok_and(|r| !answer_fits(known.op, r)) {
                    return Err(Violation::WrongResponse { stream });
                }
                let slot = st
                    .slots
                    .remove(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                self.input_cv.notify_all();
                tracing::debug!(stream, ok = res.is_ok(), "res");
                if slot.cancelled {
                    // Overflow and a deadline are reported by the stream itself; a plain cancel
                    // must not look like a dropped link.
                    let _ =
                        slot.tx
                            .send(Delivery::Fail(if slot.overflowed.load(Ordering::Relaxed) {
                                RemoteError::Overflow
                            } else {
                                RemoteError::Cancelled
                            }));
                    return Ok(());
                }
                let d = match res {
                    Ok(r) => Delivery::Item(Item::Done(r), 0),
                    Err(RpcError::Cancelled) => Delivery::Fail(RemoteError::Cancelled),
                    Err(e) => Delivery::Fail(RemoteError::Rpc(e)),
                };
                if matches!(d, Delivery::Item(Item::Done(..), _)) {
                    slot.answered.store(true, Ordering::Release);
                }
                let _ = slot.tx.send(d);
                Ok(())
            }
            ServerMsg::Evt { stream, evt } => {
                let slot = st
                    .slots
                    .get_mut(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                if slot.cancelled {
                    return Ok(());
                }
                if !event_fits(slot.op, &evt) {
                    return Err(Violation::UnexpectedEvent { stream });
                }
                tracing::trace!(stream, len = n, "evt");
                self.deliver(stream, slot, Item::Event(evt), n);
                Ok(())
            }
            ServerMsg::Data { stream, data } => {
                let slot = st
                    .slots
                    .get_mut(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                if slot.cancelled {
                    return Ok(());
                }
                if slot.ended {
                    return Err(Violation::DataAfterEnd { stream });
                }
                let len = data.len() as u64;
                match slot.rule {
                    DataRule::None => return Err(Violation::UnexpectedData { stream }),
                    DataRule::Limit(max) => {
                        slot.data_seen = slot.data_seen.saturating_add(len);
                        if slot.data_seen > max {
                            return Err(Violation::OverDataLimit { stream });
                        }
                    }
                    DataRule::Credit => {
                        if len > slot.credit {
                            return Err(Violation::OverCredit { stream });
                        }
                        slot.credit -= len;
                    }
                }
                tracing::trace!(stream, len = n, "data");
                self.deliver(stream, slot, Item::Data(data), n);
                Ok(())
            }
            ServerMsg::InputCredit { stream, bytes } => {
                let slot = st
                    .slots
                    .get_mut(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                if slot.op != Op::PtyOpen {
                    return Err(Violation::UnexpectedInputCredit { stream });
                }
                // The helper grants only bytes it took, so the credit can never pass its start.
                let credit = slot.input_credit.saturating_add(u64::from(bytes));
                if credit > u64::from(INITIAL_PTY_INPUT_CREDIT) {
                    return Err(Violation::OverInputCredit { stream });
                }
                slot.input_credit = credit;
                tracing::trace!(stream, bytes, "input credit");
                self.input_cv.notify_all();
                Ok(())
            }
            ServerMsg::End { stream } => {
                let slot = st
                    .slots
                    .get_mut(&stream)
                    .ok_or(Violation::UnknownStream { stream })?;
                if slot.cancelled {
                    return Ok(());
                }
                match slot.rule {
                    DataRule::None => return Err(Violation::UnexpectedData { stream }),
                    DataRule::Limit(..) | DataRule::Credit => {}
                }
                if slot.ended {
                    return Err(Violation::DataAfterEnd { stream });
                }
                slot.ended = true;
                self.deliver(stream, slot, Item::End, 0);
                Ok(())
            }
        }
    }
}

/// Closes the session when the last [`Session`] / [`Stream`] handle is gone; the worker threads
/// hold only the shared state, so they never keep a forgotten connection alive.
struct Guard(Arc<Shared>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.end(SessionState::Closed);
    }
}

/// A running protocol session; cheap to clone.
#[derive(Clone)]
pub struct Session {
    sh: Arc<Shared>,
    _guard: Arc<Guard>,
}

enum StartFail {
    Garbage(Vec<u8>),
    Ended(Vec<u8>),
}

/// A fresh 128-bit launch nonce from the OS random source.
pub fn fresh_nonce() -> std::io::Result<Nonce> {
    let mut b = [0u8; 16];
    let mut got = 0;
    while let Some(rest) = b.get_mut(got..) {
        if rest.is_empty() {
            break;
        }
        got += rustix::rand::getrandom(rest, rustix::rand::GetRandomFlags::empty())?;
    }
    Ok(Nonce::from_bytes(b))
}

impl Session {
    /// Runs the launch handshake on `transport`: writes `VRC1 <nonce>` first, drops everything
    /// before the start marker (64 KiB cap, sanitized tail for "Details"), sends `Hello` on
    /// stream 1 and checks that `Welcome` names exactly this protocol and `expect_server`, all
    /// within `start_timeout`. On any failure the transport is killed.
    pub fn start(
        transport: Transport,
        opts: SessionOptions,
    ) -> Result<(Session, HostInfo), ConnectError> {
        let deadline = Instant::now() + opts.start_timeout;
        let (reader, writer, killer) = transport.into_parts();
        let nonce = match fresh_nonce() {
            Ok(n) => n,
            Err(_) => {
                killer.kill();
                return Err(ConnectError::Ssh {
                    code: None,
                    tail: String::new(),
                });
            }
        };
        let sh = Arc::new(Shared {
            st: Mutex::new(State {
                state: SessionState::Connected,
                // Stream 0 is Ping/Pong; Hello takes 1 (D50).
                next_id: 1,
                slots: HashMap::new(),
                watchers: Vec::new(),
                last_ping: 0,
                last_pong: 0,
            }),
            ended: Condvar::new(),
            input_cv: Condvar::new(),
            out: Outbox {
                q: Mutex::new(OutQ {
                    control: VecDeque::new(),
                    bulk: VecDeque::new(),
                    bulk_bytes: 0,
                    closed: false,
                }),
                cv: Condvar::new(),
            },
            killer,
            queued_total: AtomicUsize::new(0),
            epoch: Instant::now(),
            last_rx_ms: AtomicU64::new(0),
            stop_heartbeat: Mutex::new(None),
            send_timeout: opts.send_timeout,
            write_fail_grace: opts.write_fail_grace,
        });
        let session = Session {
            sh: sh.clone(),
            _guard: Arc::new(Guard(sh.clone())),
        };
        // The start line is the first and, until the marker, the only thing written.
        sh.out.push_control(marker::start_line(&nonce));
        let (started_tx, started_rx) = mpsc::channel();
        spawn("vr-remote-writer", {
            let sh = sh.clone();
            move || writer_main(&sh, writer)
        });
        spawn("vr-remote-reader", {
            let sh = sh.clone();
            move || reader_main(&sh, reader, &nonce, &started_tx)
        });

        let pre_tail = match started_rx.recv_timeout(opts.start_timeout) {
            Ok(Ok(t)) => t,
            Ok(Err(StartFail::Garbage(tail))) => {
                sh.end(SessionState::Closed);
                return Err(ConnectError::StartGarbage {
                    details: error::details(&tail),
                });
            }
            Ok(Err(StartFail::Ended(tail))) => {
                sh.end(SessionState::Closed);
                return Err(ConnectError::Ssh {
                    code: None,
                    tail: error::details(&tail),
                });
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                sh.end(SessionState::Closed);
                return Err(ConnectError::Timeout(Step::Starting));
            }
        };

        let hello = Request::Hello {
            proto: PROTO,
            client: opts.client.clone(),
        };
        let mut st = match session.open(hello) {
            Ok(st) => st,
            Err(e) => {
                sh.end(SessionState::Closed);
                return Err(match e {
                    RemoteError::Invalid(p) => ConnectError::Protocol(Violation::Frame(p)),
                    RemoteError::Disconnected => ended_error(&sh, &pre_tail),
                    RemoteError::Rpc(..)
                    | RemoteError::Busy
                    | RemoteError::Timeout
                    | RemoteError::Cancelled
                    | RemoteError::Overflow => ConnectError::Timeout(Step::Starting),
                });
            }
        };
        st.deadline = Some(deadline);
        let answer = st.recv();
        drop(st);
        let fail = |e: ConnectError| {
            sh.end(SessionState::Closed);
            Err(e)
        };
        let res = match answer {
            Ok(Item::Done(res)) => res,
            Ok(Item::Event(..) | Item::Data(..) | Item::End) => {
                return fail(ConnectError::Protocol(Violation::UnexpectedEvent {
                    stream: 1,
                }));
            }
            Err(RemoteError::Rpc(RpcError::Proto { server })) => {
                return fail(ConnectError::Proto { server });
            }
            Err(RemoteError::Timeout) => return fail(ConnectError::Timeout(Step::Starting)),
            Err(RemoteError::Disconnected) => return fail(ended_error(&sh, &pre_tail)),
            // The helper answers Hello with an I/O error only when its install id is unusable
            // (vr-server `conn.rs`, "install id unavailable").
            Err(RemoteError::Rpc(RpcError::Io { .. })) => {
                return fail(ConnectError::Protocol(Violation::InstallIdRefused));
            }
            Err(
                RemoteError::Rpc(..)
                | RemoteError::Busy
                | RemoteError::Cancelled
                | RemoteError::Overflow
                | RemoteError::Invalid(..),
            ) => return fail(ConnectError::Protocol(Violation::HelloRefused)),
        };
        if let Response::Welcome { proto, server, .. } = &res
            && (*proto != PROTO || *server != opts.expect_server)
        {
            tracing::warn!(proto = *proto, "remote helper version mismatch");
            return fail(ConnectError::Proto { server: *proto });
        }
        let Some(info) = HostInfo::from_welcome(res) else {
            return fail(ConnectError::Protocol(Violation::WrongResponse {
                stream: 1,
            }));
        };

        sh.touch();
        let (stop_tx, stop_rx) = mpsc::channel();
        *lock(&sh.stop_heartbeat) = Some(stop_tx);
        spawn("vr-remote-heartbeat", {
            let weak = Arc::downgrade(&sh);
            let (every, stall) = (opts.ping_every, opts.stall_after);
            move || heartbeat_main(&weak, &stop_rx, every, stall)
        });
        tracing::debug!("remote session connected");
        Ok((session, info))
    }

    pub fn state(&self) -> SessionState {
        self.sh.state()
    }

    /// Calls `f` on every later state change; at once when the session already ended.
    pub fn on_state(&self, f: impl Fn(&SessionState) + Send + Sync + 'static) {
        let now = {
            let mut st = lock(&self.sh.st);
            if st.state == SessionState::Connected {
                st.watchers.push(Arc::new(f));
                return;
            }
            st.state.clone()
        };
        f(&now);
    }

    /// Opens a stream for `req`. Fails at once when not connected, when 64 streams (or 16
    /// PTYs) are open, or when `req` breaks a field bound (nothing is sent then).
    pub fn open(&self, req: Request) -> Result<Stream, RemoteError> {
        let (op, rule) = op_of(&req);
        let mut st = lock(&self.sh.st);
        if st.state != SessionState::Connected {
            return Err(RemoteError::Disconnected);
        }
        if st.slots.len() >= MAX_STREAMS {
            return Err(RemoteError::Busy);
        }
        if op == Op::PtyOpen
            && st.slots.values().filter(|s| s.op == Op::PtyOpen).count() >= MAX_PTYS
        {
            return Err(RemoteError::Busy);
        }
        let id = st.next_id;
        let next = id.checked_add(1).ok_or(RemoteError::Busy)?;
        let mut frame = Vec::new();
        ClientMsg::Req { stream: id, req }
            .encode(&mut frame)
            .map_err(RemoteError::Invalid)?;
        let (tx, rx) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let overflowed = Arc::new(AtomicBool::new(false));
        let answered = Arc::new(AtomicBool::new(false));
        st.slots.insert(
            id,
            Slot {
                op,
                tx,
                queued: queued.clone(),
                overflowed: overflowed.clone(),
                answered: answered.clone(),
                rule,
                data_seen: 0,
                credit: u64::from(INITIAL_PTY_CREDIT),
                input_credit: u64::from(INITIAL_PTY_INPUT_CREDIT),
                ended: false,
                cancelled: false,
            },
        );
        st.next_id = next;
        // Pushed under the lock so request ids reach the wire in rising order.
        if !self.sh.out.push_control(frame) {
            st.slots.remove(&id);
            return Err(RemoteError::Disconnected);
        }
        tracing::debug!(stream = id, op = ?op, "req");
        Ok(Stream {
            id,
            op,
            rx,
            queued,
            overflowed,
            answered,
            session: self.clone(),
            deadline: None,
            done: false,
        })
    }

    /// One request and its answer within `deadline`; events and data are skipped.
    pub fn call(&self, req: Request, deadline: Duration) -> Result<Response, RemoteError> {
        let mut st = self.open(req)?;
        st.deadline = Some(Instant::now() + deadline);
        loop {
            match st.recv()? {
                Item::Done(r) => return Ok(r),
                Item::Event(..) | Item::Data(..) | Item::End => {}
            }
        }
    }

    /// Kills the transport; every open and later call fails with `Disconnected`.
    pub fn close(&self) {
        self.sh.end(SessionState::Closed);
    }

    /// With `kill_processes`, first asks the helper to end its processes now (`Shutdown`, [`SHUTDOWN_DEADLINE`]);
    /// then closes.
    pub fn shutdown(&self, kill_processes: bool) {
        if kill_processes && self.sh.connected() {
            let _ = self.call(Request::Shutdown, SHUTDOWN_DEADLINE);
        }
        self.close();
    }

    /// Streams open now (answered or not yet; cancelled ones until their answer arrives).
    pub fn open_streams(&self) -> usize {
        lock(&self.sh.st).slots.len()
    }

    /// Bytes received and not yet taken by any stream's consumer.
    pub fn queued_bytes(&self) -> usize {
        self.sh.queued_total.load(Ordering::Relaxed)
    }
}

/// One open request. Dropping it before its answer cancels it.
pub struct Stream {
    id: u32,
    op: Op,
    rx: Receiver<Delivery>,
    queued: Arc<AtomicUsize>,
    overflowed: Arc<AtomicBool>,
    answered: Arc<AtomicBool>,
    session: Session,
    deadline: Option<Instant>,
    done: bool,
}

impl Stream {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// The whole stream must finish by `at`; past it the stream is cancelled and `recv`
    /// returns `Timeout`.
    pub fn set_deadline(&mut self, at: Instant) {
        self.deadline = Some(at);
    }

    fn took(&self, n: usize) {
        self.queued.fetch_sub(n, Ordering::Relaxed);
        self.session.sh.queued_total.fetch_sub(n, Ordering::Relaxed);
    }

    /// Releases everything still queued.
    fn drain(&mut self) {
        while let Ok(d) = self.rx.try_recv() {
            if let Delivery::Item(_, n) = d {
                self.took(n);
            }
        }
    }

    fn finish(&mut self, r: Result<Item, RemoteError>) -> Result<Option<Item>, RemoteError> {
        self.done = true;
        self.drain();
        r.map(Some)
    }

    /// The next item. After `Done` or an error the stream is over and later calls return
    /// `Disconnected`. Once the session is down only an answer that already arrived is given;
    /// anything else fails at once.
    pub fn recv(&mut self) -> Result<Item, RemoteError> {
        match self.recv_inner(None)? {
            Some(item) => Ok(item),
            None => Err(RemoteError::Disconnected),
        }
    }

    /// [`Stream::recv`] that gives up waiting after `tick` with `Ok(None)` and leaves the
    /// stream open, so a caller can look at its own flags between waits.
    pub fn recv_within(&mut self, tick: Duration) -> Result<Option<Item>, RemoteError> {
        self.recv_inner(Some(tick))
    }

    fn recv_inner(&mut self, tick: Option<Duration>) -> Result<Option<Item>, RemoteError> {
        if self.done {
            return Err(RemoteError::Disconnected);
        }
        if self.overflowed.load(Ordering::Relaxed) {
            return self.finish(Err(RemoteError::Overflow));
        }
        if !self.session.sh.connected() {
            loop {
                match self.rx.try_recv() {
                    Ok(Delivery::Item(Item::Done(r), _)) => return self.finish(Ok(Item::Done(r))),
                    Ok(Delivery::Item(_, n)) => self.took(n),
                    Ok(Delivery::Fail(RemoteError::Disconnected))
                    | Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                        return self.finish(Err(RemoteError::Disconnected));
                    }
                    Ok(Delivery::Fail(e)) => return self.finish(Err(e)),
                }
            }
        }
        let left = self
            .deadline
            .map(|at| at.saturating_duration_since(Instant::now()));
        // A tick shorter than the time left to the deadline ends the wait, not the stream.
        let (wait, ticking) = match (left, tick) {
            (Some(l), Some(t)) if t < l => (Some(t), true),
            (None, Some(t)) => (Some(t), true),
            (l, _) => (l, false),
        };
        let got = match wait {
            Some(w) => self.rx.recv_timeout(w),
            None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(Delivery::Item(item, n)) => {
                self.took(n);
                if matches!(item, Item::Done(..)) {
                    return self.finish(Ok(item));
                }
                if self.overflowed.load(Ordering::Relaxed) {
                    return self.finish(Err(RemoteError::Overflow));
                }
                Ok(Some(item))
            }
            Ok(Delivery::Fail(e)) => self.finish(Err(e)),
            Err(RecvTimeoutError::Timeout) if ticking => Ok(None),
            Err(RecvTimeoutError::Timeout) => {
                tracing::debug!(stream = self.id, "deadline passed");
                self.session.sh.cancel_stream(self.id);
                self.finish(Err(RemoteError::Timeout))
            }
            Err(RecvTimeoutError::Disconnected) => self.finish(Err(RemoteError::Disconnected)),
        }
    }

    fn check_send(&self, credit: bool) -> Result<(), RemoteError> {
        let ok = if credit {
            self.op == Op::PtyOpen
        } else {
            matches!(self.op, Op::Write | Op::PtyOpen)
        };
        if !ok {
            return Err(RemoteError::Invalid(vr_proto::ProtoError::Encode));
        }
        let st = lock(&self.session.sh.st);
        // A cancelled stream (its deadline passed, or the caller cancelled it) takes no more data.
        if st.state != SessionState::Connected
            || st.slots.get(&self.id).is_some_and(|s| s.cancelled)
        {
            return Err(RemoteError::Disconnected);
        }
        Ok(())
    }

    /// Until when a send may wait for room: the stream's deadline, else the session's
    /// `send_timeout` from now.
    fn send_deadline(&self) -> Instant {
        self.deadline
            .unwrap_or_else(|| Instant::now() + self.session.sh.send_timeout)
    }

    /// Sends bytes on a `Write` or PTY stream, split into frames of at most 64 KiB. Blocks
    /// while the writer is behind, up to the send deadline; past it the stream is cancelled and
    /// this returns `Timeout`. On a PTY stream it also waits for input credit, without a
    /// deadline, until the program takes input, the stream ends or the session drops.
    pub fn send_data(&self, bytes: &[u8]) -> Result<(), RemoteError> {
        self.check_send(false)?;
        let pty = self.op == Op::PtyOpen;
        push_data(&self.session.sh, self.id, pty, bytes, || {
            self.send_deadline()
        })
    }

    /// Ends this client's data on the stream; waits like [`Stream::send_data`].
    pub fn send_end(&self) -> Result<(), RemoteError> {
        self.check_send(false)?;
        push_end(&self.session.sh, self.id, self.send_deadline())
    }

    /// A handle that sends this `Write` or PTY stream's data from another thread while this one
    /// waits in [`Stream::recv`] (a PTY's input pump). `Invalid` for any other stream.
    pub fn sender(&self) -> Result<StreamSender, RemoteError> {
        if !matches!(self.op, Op::Write | Op::PtyOpen) {
            return Err(RemoteError::Invalid(vr_proto::ProtoError::Encode));
        }
        Ok(StreamSender {
            sh: Arc::downgrade(&self.session.sh),
            id: self.id,
            pty: self.op == Op::PtyOpen,
        })
    }

    /// Grants the server `bytes` more PTY output on this stream.
    pub fn credit(&self, bytes: u32) -> Result<(), RemoteError> {
        self.check_send(true)?;
        let sh = &self.session.sh;
        let mut st = lock(&sh.st);
        if let Some(slot) = st.slots.get_mut(&self.id) {
            // Counted before the frame leaves, so output answering it is never over credit.
            slot.credit = slot.credit.saturating_add(u64::from(bytes));
            sh.send_control(&ClientMsg::Credit {
                stream: self.id,
                bytes,
            })?;
        }
        Ok(())
    }

    /// Cancels the request; its late frames are dropped and its answer closes it.
    pub fn cancel(&self) {
        self.session.sh.cancel_stream(self.id);
    }

    /// True once this stream's answer was queued; set under the session lock before a drop
    /// can be announced, so a state watcher sees an answer that arrived before the drop.
    pub fn answered(&self) -> Arc<AtomicBool> {
        self.answered.clone()
    }

    /// A handle that cancels this stream from another thread, also while this one waits in
    /// [`Stream::recv`] (a search's cancel flag, a git shutdown).
    pub fn canceller(&self) -> Canceller {
        Canceller {
            sh: Arc::downgrade(&self.session.sh),
            id: self.id,
        }
    }
}

/// Cancels one stream from any thread. Holds no session alive; once the stream has its answer
/// (stream ids are never reused) or the session is gone, `cancel` does nothing.
#[derive(Clone)]
pub struct Canceller {
    sh: Weak<Shared>,
    id: u32,
}

impl Canceller {
    pub fn cancel(&self) {
        if let Some(sh) = self.sh.upgrade() {
            sh.cancel_stream(self.id);
        }
    }
}

/// Queues one bulk frame of stream `id`. When there is no room before `deadline` the stream is
/// cancelled, its queued frames are dropped and the send fails with `Timeout`; the session and
/// its other streams go on.
fn push_frame(sh: &Shared, id: u32, b: Vec<u8>, deadline: Instant) -> Result<(), RemoteError> {
    match sh.out.push_bulk(id, b, deadline) {
        Push::Queued => Ok(()),
        Push::Closed => Err(RemoteError::Disconnected),
        Push::TimedOut => {
            tracing::debug!(stream = id, "send deadline passed");
            sh.cancel_and_purge(id);
            Err(RemoteError::Timeout)
        }
    }
}

/// How often a sender waiting for input credit looks at the stream again when no signal came.
const INPUT_WAIT_TICK: Duration = Duration::from_millis(250);

/// Takes up to `want` bytes of PTY input credit on stream `id`, waiting while there is none.
/// The wait has no deadline: a program that reads nothing holds its input back as a local one
/// does, and the sender goes on as soon as it reads. It ends with `Disconnected` when the
/// stream is cancelled (tab closed) or answered, or the session leaves `Connected`.
fn take_input_credit(sh: &Shared, id: u32, want: usize) -> Result<usize, RemoteError> {
    let mut st = lock(&sh.st);
    loop {
        if st.state != SessionState::Connected {
            return Err(RemoteError::Disconnected);
        }
        let slot = st
            .slots
            .get_mut(&id)
            .filter(|s| !s.cancelled)
            .ok_or(RemoteError::Disconnected)?;
        if slot.input_credit > 0 {
            let n = want.min(usize::try_from(slot.input_credit).unwrap_or(usize::MAX));
            slot.input_credit -= n as u64;
            return Ok(n);
        }
        st = sh
            .input_cv
            .wait_timeout(st, INPUT_WAIT_TICK)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

/// Queues `bytes` as Data frames of at most 64 KiB. On a PTY stream (`pty`) each frame first
/// waits for input credit (PROTO 2), so the helper never holds more than the credit for a
/// program that is not reading. `deadline` bounds the wait for outbox room (a link that stopped
/// moving): taken once for the whole send, and again after each credit wait on a PTY stream,
/// since time spent waiting for a slow program is not the link's.
fn push_data(
    sh: &Shared,
    id: u32,
    pty: bool,
    bytes: &[u8],
    deadline: impl Fn() -> Instant,
) -> Result<(), RemoteError> {
    let mut rest = bytes;
    let mut until = deadline();
    while !rest.is_empty() {
        let mut n = rest.len().min(MAX_DATA);
        if pty {
            n = take_input_credit(sh, id, n)?;
            until = deadline();
        }
        let (chunk, tail) = rest.split_at(n);
        let mut b = Vec::new();
        ClientMsg::Data {
            stream: id,
            data: chunk.to_vec(),
        }
        .encode(&mut b)
        .map_err(RemoteError::Invalid)?;
        push_frame(sh, id, b, until)?;
        rest = tail;
    }
    Ok(())
}

fn push_end(sh: &Shared, id: u32, deadline: Instant) -> Result<(), RemoteError> {
    let mut b = Vec::new();
    ClientMsg::End { stream: id }
        .encode(&mut b)
        .map_err(RemoteError::Invalid)?;
    push_frame(sh, id, b, deadline)
}

/// Sends one stream's data from any thread (see [`Stream::sender`]). Holds no session alive.
/// Once the stream has its answer or was cancelled, or the session is gone, sends fail with
/// `Disconnected` and nothing is queued.
#[derive(Clone)]
pub struct StreamSender {
    sh: Weak<Shared>,
    id: u32,
    pty: bool,
}

impl StreamSender {
    // Best effort: the state can change between this check and the push, so a Data frame may
    // still be queued after the answer. That is safe: the helper drops late frames of a closed
    // or cancelled stream.
    fn live(&self) -> Result<Arc<Shared>, RemoteError> {
        let sh = self.sh.upgrade().ok_or(RemoteError::Disconnected)?;
        let open = {
            let st = lock(&sh.st);
            st.state == SessionState::Connected
                && st.slots.get(&self.id).is_some_and(|s| !s.cancelled)
        };
        if open {
            Ok(sh)
        } else {
            Err(RemoteError::Disconnected)
        }
    }

    /// [`Stream::send_data`] from another thread: waits at most the session's `send_timeout` for
    /// outbox room and, on a PTY stream, for input credit as long as the stream lives.
    pub fn send_data(&self, bytes: &[u8]) -> Result<(), RemoteError> {
        let sh = self.live()?;
        let timeout = sh.send_timeout;
        push_data(&sh, self.id, self.pty, bytes, || Instant::now() + timeout)
    }

    /// [`Stream::send_end`] from another thread; waits at most the session's `send_timeout`.
    pub fn send_end(&self) -> Result<(), RemoteError> {
        let sh = self.live()?;
        let deadline = Instant::now() + sh.send_timeout;
        push_end(&sh, self.id, deadline)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if !self.done {
            self.session.sh.cancel_stream(self.id);
        }
        self.drain();
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = thread::Builder::new().name(name.into()).spawn(f) {
        tracing::warn!(error = %e, "could not start a remote session thread");
    }
}

fn writer_main(sh: &Arc<Shared>, mut w: Box<dyn Write + Send>) {
    while let Some(b) = sh.out.pop() {
        if let Err(e) = w.write_all(&b).and_then(|()| w.flush()) {
            tracing::debug!(kind = ?e.kind(), "remote write failed");
            // The helper may have answered and then closed both ways (an exit). Nothing more is
            // sent, but the reader first hands out what already arrived; it ends the session
            // itself at end of stream, and a helper that keeps the link open silently is
            // declared lost after a bounded grace.
            sh.out.close();
            sh.wait_end(sh.write_fail_grace);
            sh.end(SessionState::Dropped);
            return;
        }
    }
}

/// The error for a link that ended during the handshake: what the session ended with, with the
/// sanitized pre-marker tail for "Details" when the remote side just stopped.
fn ended_error(sh: &Shared, pre_tail: &[u8]) -> ConnectError {
    match sh.state() {
        SessionState::Violated(v) => ConnectError::Protocol(v),
        SessionState::Connected
        | SessionState::Stalled
        | SessionState::Dropped
        | SessionState::Closed => ConnectError::Ssh {
            code: None,
            tail: error::details(pre_tail),
        },
    }
}

/// Reads one chunk; `Ok(0)` at end of stream.
fn read_chunk(r: &mut dyn Read, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match r.read(buf) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

fn reader_main(
    sh: &Arc<Shared>,
    mut r: Box<dyn Read + Send>,
    nonce: &Nonce,
    started: &Sender<Result<Vec<u8>, StartFail>>,
) {
    let mut buf = vec![0u8; READ_CHUNK];
    let mut scanner = MarkerScanner::new(nonce);
    let mut dec = FrameDecoder::new(Side::Server);
    // The scanner's own tail misses the bytes it holds back as a possible partial marker, so a
    // short message before an EOF (e.g. "vr-server: not found") is kept here instead.
    let mut tail: VecDeque<u8> = VecDeque::with_capacity(PRE_MARKER_TAIL);
    // Phase 1: everything before this launch's marker is noise.
    loop {
        let n = match read_chunk(&mut *r, &mut buf) {
            Ok(0) | Err(_) => {
                let _ = started.send(Err(StartFail::Ended(tail.into())));
                return;
            }
            Ok(n) => n,
        };
        let chunk = buf.get(..n).unwrap_or_default();
        let keep = chunk
            .get(n.saturating_sub(PRE_MARKER_TAIL)..)
            .unwrap_or_default();
        tail.extend(keep);
        while tail.len() > PRE_MARKER_TAIL {
            tail.pop_front();
        }
        match scanner.feed(chunk) {
            Ok(Scan::More) => {}
            Ok(Scan::Found(rest)) => {
                tracing::debug!(dropped = scanner.dropped(), "start marker seen");
                let rest = rest.to_vec();
                // The tail was filled from the whole chunk: cut the marker and what followed it.
                let cut = (rest.len() + marker::start_marker(nonce).len()).min(tail.len());
                tail.truncate(tail.len() - cut);
                let _ = started.send(Ok(tail.iter().copied().collect()));
                if !demux(sh, &mut dec, &rest) {
                    return;
                }
                break;
            }
            Err(_) => {
                let _ = started.send(Err(StartFail::Garbage(tail.into())));
                return;
            }
        }
    }
    // Phase 2: frames.
    loop {
        match read_chunk(&mut *r, &mut buf) {
            Ok(0) => {
                let v = if dec.is_idle() {
                    SessionState::Dropped
                } else {
                    SessionState::Violated(Violation::Frame(vr_proto::ProtoError::Truncated))
                };
                sh.end(v);
                return;
            }
            Err(e) => {
                tracing::debug!(kind = ?e.kind(), "remote read failed");
                sh.end(SessionState::Dropped);
                return;
            }
            Ok(n) => {
                if !demux(sh, &mut dec, buf.get(..n).unwrap_or_default()) {
                    return;
                }
            }
        }
    }
}

/// Decodes and applies every frame in `input`; false once the session ended.
fn demux(sh: &Shared, dec: &mut FrameDecoder, mut input: &[u8]) -> bool {
    loop {
        let frame = match dec.feed(&mut input) {
            Ok(Some(f)) => f,
            Ok(None) => return sh.connected(),
            Err(e) => {
                sh.end(SessionState::Violated(Violation::Frame(e)));
                return false;
            }
        };
        sh.touch();
        let n = frame.body.len();
        let applied = ServerMsg::from_frame(frame)
            .map_err(Violation::Frame)
            .and_then(|m| sh.dispatch(m, n));
        if let Err(v) = applied {
            sh.end(SessionState::Violated(v));
            return false;
        }
    }
}

fn heartbeat_main(sh: &Weak<Shared>, stop: &Receiver<()>, every: Duration, stall: Duration) {
    let mut next_ping = Instant::now() + every;
    loop {
        let wake = {
            let Some(sh) = sh.upgrade() else { return };
            let now = Instant::now();
            let stall_at = sh.last_rx() + stall;
            if now >= stall_at {
                tracing::debug!("no frame from the helper, link stalled");
                sh.end(SessionState::Stalled);
                return;
            }
            if now >= next_ping {
                sh.ping();
                next_ping = now + every;
            }
            next_ping.min(stall_at)
        };
        match stop.recv_timeout(wake.saturating_duration_since(Instant::now())) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
