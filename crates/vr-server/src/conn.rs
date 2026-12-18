//! The connection: start line and marker, Hello, the stream table, cancel, heartbeat, drop
//! detection, and the writer with its two queues.
//!
//! Threads: one reader (decodes client frames, bounded queue to the loop), one writer (drains the
//! interactive queue before the bulk queue), the loop on the caller's thread, and one thread per
//! request. A drop — stdin EOF, hangup, `silence` without a client frame, a protocol error, or a
//! client that stopped reading — cancels every non-PTY stream, waits (at most `write_wait`) for
//! the running saves, hands the children to `procs` (stop reading, wait `grace` while any live,
//! clean up) and returns (D32, SEC-R20). `main` exits the process when `serve` returns, which
//! kills every handler thread: a save must have removed its temp or done its rename by then.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use vr_proto::ProtoError;
use vr_proto::frame::Kind;
use vr_proto::marker::{Nonce, read_start_line, start_marker};
use vr_proto::msg::{ClientMsg, Request, Response, RpcError, ServerMsg};

use crate::dispatch::{self, Ctx, Inbound, InputRx, Lane, SendError, Stream, StreamShared};
use crate::inbox::{self, PushError};
use crate::limits::{
    BULK_QUEUE_MAX, FLUSH_WAIT, GRACE, INPUT_BUDGET, INTERACTIVE_QUEUE_MAX, MAX_FILE, MAX_GAPS,
    MAX_STREAMS, READER_QUEUE, SILENCE, WRITE_MIN_CHUNK, WRITE_WAIT,
};
use crate::log::{Log, proto_kind};
use crate::{hello, procs};

/// How the helper runs one connection. The library sets no process-global state; `main` does the
/// hardening and passes what it found here.
pub struct ServeOptions {
    /// Wait after a drop before live children are cleaned up (60 s).
    pub grace: Duration,
    /// No client frame for this long is a drop (30 s). Also bounds the wait for the start line.
    pub silence: Duration,
    /// Directory holding `install-id`. `None` gives a fresh random id per connection.
    pub install_dir: Option<PathBuf>,
    pub log: Log,
    /// A message here (SIGHUP in `main`) is a drop.
    pub hangup: Option<Receiver<()>>,
    /// Longest wait at the end of the connection for running saves (10 s).
    pub write_wait: Duration,
    /// Testkit only: absolute server paths resolve beneath this directory.
    #[cfg(feature = "testkit")]
    pub fs_prefix: Option<PathBuf>,
    /// Testkit only: the home of the login shells the helper starts, in place of its own `HOME`.
    /// An in-process helper has the test process's environment, and a login shell reads the
    /// profile files of the home it is given: with the account's own home, whatever those start
    /// (a daemon, another program) outlives the test.
    #[cfg(feature = "testkit")]
    pub shell_home: Option<PathBuf>,
    /// Testkit only: the shell a terminal starts in place of the account's login shell from
    /// passwd, whose start-up files (system and the account's) would run under `cargo test`.
    /// A plain `/bin/sh` by default; `None` gives the login shell, as a release build always does.
    #[cfg(feature = "testkit")]
    pub shell: Option<crate::pty::TestShell>,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            grace: GRACE,
            silence: SILENCE,
            install_dir: None,
            log: Log::off(),
            hangup: None,
            write_wait: WRITE_WAIT,
            #[cfg(feature = "testkit")]
            fs_prefix: None,
            #[cfg(feature = "testkit")]
            shell_home: None,
            #[cfg(feature = "testkit")]
            shell: Some(crate::pty::TestShell::plain_sh()),
        }
    }
}

impl std::fmt::Debug for ServeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeOptions")
            .field("grace", &self.grace)
            .field("silence", &self.silence)
            .field("write_wait", &self.write_wait)
            .field("install_dir", &self.install_dir.is_some())
            .field("log", &self.log)
            .finish_non_exhaustive()
    }
}

/// How a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The client asked for it; children were cleaned up at once.
    Shutdown,
    /// The link is gone; children got the grace, then the cleanup.
    Dropped(DropReason),
    /// No valid start line; nothing was written (no marker).
    BadStart(ProtoError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    Eof,
    Hangup,
    Silence,
    Protocol(ProtoError),
    /// The first request was not `Hello`, or `Hello` came twice.
    HelloOrder,
    /// Data or End for a stream that takes no input.
    UnexpectedData,
    /// More Data on a Write stream than its declared `size`.
    DataOverSize,
    /// `Hello` was answered with an error (protocol number, install id).
    Refused,
    /// Writing to stdout failed.
    WriteFailed,
    /// The client stopped reading and the interactive queue hit its cap.
    Overflow,
}

impl DropReason {
    fn name(self) -> &'static str {
        match self {
            DropReason::Eof => "eof",
            DropReason::Hangup => "hangup",
            DropReason::Silence => "silence",
            DropReason::Protocol(_) => "protocol",
            DropReason::HelloOrder => "hello_order",
            DropReason::UnexpectedData => "unexpected_data",
            DropReason::DataOverSize => "data_over_size",
            DropReason::Refused => "refused",
            DropReason::WriteFailed => "write_failed",
            DropReason::Overflow => "overflow",
        }
    }
}

// --- writer ------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub(crate) struct Caps {
    pub(crate) interactive: usize,
    pub(crate) bulk: usize,
    /// Declared Write bytes the open Write streams may reserve together.
    pub(crate) input: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            interactive: INTERACTIVE_QUEUE_MAX,
            bulk: BULK_QUEUE_MAX,
            input: INPUT_BUDGET,
        }
    }
}

#[derive(Default)]
struct OutState {
    inter: VecDeque<Vec<u8>>,
    bulk: VecDeque<Vec<u8>>,
    inter_bytes: usize,
    bulk_bytes: usize,
    /// Open streams; `true` once the stream has used the bulk lane.
    open: HashMap<u32, bool>,
    /// No more frames are accepted; queued frames are dropped unless `flushing`.
    closed: bool,
    flushing: bool,
    failed: Option<DropReason>,
    writer_done: bool,
}

struct OutInner {
    st: Mutex<OutState>,
    cv: Condvar,
    caps: Caps,
    wake: Mutex<Option<SyncSender<Input>>>,
}

/// Handle to the writer thread's queues. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Out {
    inner: Arc<OutInner>,
}

impl Out {
    fn new(caps: Caps, wake: Option<SyncSender<Input>>) -> Out {
        Out {
            inner: Arc::new(OutInner {
                st: Mutex::new(OutState::default()),
                cv: Condvar::new(),
                caps,
                wake: Mutex::new(wake),
            }),
        }
    }

    /// Starts the writer thread on `w`.
    fn spawn<W: Write + Send + 'static>(caps: Caps, w: W, wake: SyncSender<Input>) -> Out {
        let out = Out::new(caps, Some(wake));
        let o = out.clone();
        // A writer that cannot start leaves `closed` unset; the first push then fails nowhere, so
        // mark the failure and let the loop see it.
        if thread::Builder::new()
            .name("vr-server-writer".into())
            .spawn(move || o.write_loop(w))
            .is_err()
        {
            out.fail(DropReason::WriteFailed);
        }
        out
    }

    fn lock(&self) -> MutexGuard<'_, OutState> {
        self.inner.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn notify_loop(&self) {
        let wake = self.inner.wake.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = wake.as_ref() {
            // A full queue means the loop is busy and will look at `failed` on its next turn.
            let _ = tx.try_send(Input::Wake);
        }
    }

    fn fail(&self, why: DropReason) {
        {
            let mut st = self.lock();
            st.failed.get_or_insert(why);
            st.closed = true;
            st.flushing = false;
            st.inter.clear();
            st.bulk.clear();
            st.inter_bytes = 0;
            st.bulk_bytes = 0;
        }
        self.inner.cv.notify_all();
        self.notify_loop();
    }

    pub(crate) fn failed(&self) -> Option<DropReason> {
        self.lock().failed
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.lock().closed
    }

    /// Queues an encoded frame. Interactive frames never block; past the cap the client is
    /// treated as gone.
    fn enqueue(&self, st: &mut OutState, lane: Lane, frame: Vec<u8>) -> Result<(), SendError> {
        match lane {
            Lane::Interactive => {
                st.inter_bytes += frame.len();
                st.inter.push_back(frame);
                if st.inter_bytes > self.inner.caps.interactive {
                    return Err(SendError::Gone);
                }
            }
            Lane::Bulk => {
                st.bulk_bytes += frame.len();
                st.bulk.push_back(frame);
            }
        }
        Ok(())
    }

    fn overflowed(&self) {
        self.fail(DropReason::Overflow);
    }

    /// The start marker: the first bytes on stdout.
    fn raw(&self, bytes: Vec<u8>) {
        let mut st = self.lock();
        if st.closed {
            return;
        }
        st.inter_bytes += bytes.len();
        st.inter.push_back(bytes);
        drop(st);
        self.inner.cv.notify_all();
    }

    pub(crate) fn pong(&self, v: u64) {
        let mut buf = Vec::new();
        if ServerMsg::Pong(v).encode(&mut buf).is_err() {
            return;
        }
        let over = {
            let mut st = self.lock();
            if st.closed {
                return;
            }
            self.enqueue(&mut st, Lane::Interactive, buf).is_err()
        };
        self.inner.cv.notify_all();
        if over {
            self.overflowed();
        }
    }

    pub(crate) fn open(&self, id: u32) {
        self.lock().open.insert(id, false);
    }

    /// Waits until the bulk queue has room, the stream is cancelled, or the connection closes.
    pub(crate) fn wait_bulk_room(&self, cancel: &AtomicBool) -> Result<(), SendError> {
        let mut st = self.lock();
        loop {
            if st.closed || cancel.load(Ordering::Acquire) {
                return Err(SendError::Gone);
            }
            if st.bulk_bytes < self.inner.caps.bulk {
                return Ok(());
            }
            // Cancel does not signal the condvar; look again now and then.
            st = self
                .inner
                .cv
                .wait_timeout(st, Duration::from_millis(50))
                .map(|(g, _)| g)
                .unwrap_or_else(|p| p.into_inner().0);
        }
    }

    /// A frame of an open stream. Checked and queued under one lock, so nothing of a stream is ever
    /// queued after its answer.
    pub(crate) fn push(&self, id: u32, lane: Lane, msg: &ServerMsg) -> Result<(), SendError> {
        let mut buf = Vec::new();
        msg.encode(&mut buf).map_err(SendError::Encode)?;
        let res = {
            let mut st = self.lock();
            if st.closed {
                return Err(SendError::Gone);
            }
            let Some(bulk_used) = st.open.get_mut(&id) else {
                return Err(SendError::Gone);
            };
            let lane = if *bulk_used { Lane::Bulk } else { lane };
            if lane == Lane::Bulk {
                *bulk_used = true;
            }
            self.enqueue(&mut st, lane, buf)
        };
        self.inner.cv.notify_all();
        if res.is_err() {
            self.overflowed();
        }
        res
    }

    /// Queues the answer that closes stream `id`; a no-op when it is already answered. An answer
    /// that breaks a wire bound is replaced by an error, so the stream still closes.
    pub(crate) fn finish(&self, id: u32, res: Result<Response, RpcError>) -> bool {
        let mut buf = Vec::new();
        if (ServerMsg::Res { stream: id, res })
            .encode(&mut buf)
            .is_err()
        {
            buf.clear();
            let fallback = ServerMsg::Res {
                stream: id,
                res: Err(RpcError::Io {
                    kind: 0,
                    msg: "answer over a wire bound".into(),
                }),
            };
            if fallback.encode(&mut buf).is_err() {
                return false;
            }
        }
        let over = {
            let mut st = self.lock();
            if st.closed {
                return false;
            }
            let Some(bulk_used) = st.open.remove(&id) else {
                return false;
            };
            let lane = if bulk_used {
                Lane::Bulk
            } else {
                Lane::Interactive
            };
            self.enqueue(&mut st, lane, buf).is_err()
        };
        self.inner.cv.notify_all();
        if over {
            self.overflowed();
        }
        true
    }

    /// Drops everything queued and refuses new frames.
    pub(crate) fn close(&self) {
        {
            let mut st = self.lock();
            st.closed = true;
            st.flushing = false;
            st.inter.clear();
            st.bulk.clear();
            st.inter_bytes = 0;
            st.bulk_bytes = 0;
        }
        self.inner.cv.notify_all();
    }

    /// Refuses new frames, writes what is queued, and waits at most `wait` for the writer.
    pub(crate) fn flush_and_close(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        let mut st = self.lock();
        if !st.closed {
            st.closed = true;
            st.flushing = true;
        }
        self.inner.cv.notify_all();
        while !st.writer_done && st.failed.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self
                .inner
                .cv
                .wait_timeout(st, left)
                .map(|(g, _)| g)
                .unwrap_or_else(|p| p.into_inner().0);
        }
        // Whatever is left is dropped; the writer exits on its next look.
        st.flushing = false;
        st.inter.clear();
        st.bulk.clear();
        drop(st);
        self.inner.cv.notify_all();
    }

    /// Next frame for the writer: interactive first, then bulk. `None` means exit.
    fn next_frame(&self) -> Option<Vec<u8>> {
        let mut st = self.lock();
        loop {
            if st.closed && !st.flushing {
                st.writer_done = true;
                drop(st);
                self.inner.cv.notify_all();
                return None;
            }
            if let Some(f) = st.inter.pop_front() {
                st.inter_bytes -= f.len();
                return Some(f);
            }
            if let Some(f) = st.bulk.pop_front() {
                st.bulk_bytes -= f.len();
                drop(st);
                // Producers waiting for bulk room.
                self.inner.cv.notify_all();
                return Some(f);
            }
            if st.flushing {
                st.writer_done = true;
                st.flushing = false;
                drop(st);
                self.inner.cv.notify_all();
                return None;
            }
            st = self.inner.cv.wait(st).unwrap_or_else(|p| p.into_inner());
        }
    }

    fn write_loop<W: Write>(&self, mut w: W) {
        while let Some(frame) = self.next_frame() {
            if w.write_all(&frame).and_then(|()| w.flush()).is_err() {
                self.fail(DropReason::WriteFailed);
                return;
            }
        }
    }
}

// --- the loop ------------------------------------------------------------------------------

pub(crate) enum Input {
    Start(Result<Nonce, ProtoError>),
    Msg(ClientMsg),
    Eof,
    Bad(ProtoError),
    Hangup,
    /// Look at the writer state.
    Wake,
}

pub(crate) type Handler = Arc<dyn Fn(&Arc<Ctx>, Stream, Request) + Send + Sync>;

struct Entry {
    shared: Arc<StreamShared>,
    input: InputRule,
}

impl Entry {
    /// A Write whose upload ended. Past End its save answers for itself: a cut connection lets it
    /// complete, and a client Cancel stops it only before the rename (SEC-R14), so the client is
    /// never told `Cancelled` for a save that then lands.
    fn write_ended(&self) -> bool {
        matches!(self.input, InputRule::Write { ended: true, .. })
    }
}

/// What the client may send on a stream after its `Req`. A `None` sender means the handler no
/// longer reads input (it answered, the stream was cancelled, or its queue overflowed): frames the
/// client sent before it saw the answer are then dropped without closing the connection.
enum InputRule {
    /// No Data / End: one is a protocol error.
    None,
    /// PTY input: at most `INBOX_BYTES` queued, however many frames carried them; more ends the
    /// stream with `Busy`.
    Pty(Option<inbox::Sender>),
    /// Write upload: Data up to the declared size (more is a protocol error), at most
    /// `write_frame_cap(size)` frames, then End. Its bytes are reserved in the input budget, so
    /// the queue needs no frame bound of its own and a slow disk never makes it fail.
    Write {
        tx: Option<Sender<Inbound>>,
        left: u64,
        frames: usize,
        ended: bool,
    },
}

/// Frames (Data and End) a Write of `size` bytes may take.
pub(crate) fn write_frame_cap(size: u64) -> usize {
    usize::try_from(size / WRITE_MIN_CHUNK)
        .unwrap_or(usize::MAX)
        .saturating_add(2)
}

/// A share of the connection's input budget, given back on drop.
pub(crate) struct Reservation {
    pool: Arc<AtomicUsize>,
    bytes: usize,
}

impl Reservation {
    fn take(pool: &Arc<AtomicUsize>, cap: usize, bytes: usize) -> Option<Reservation> {
        let mut used = pool.load(Ordering::Acquire);
        loop {
            let total = used.checked_add(bytes).filter(|t| *t <= cap)?;
            match pool.compare_exchange_weak(used, total, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => {
                    return Some(Reservation {
                        pool: Arc::clone(pool),
                        bytes,
                    });
                }
                Err(now) => used = now,
            }
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.pool.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// Stream ids the client skipped (ids rise but need not be consecutive). A frame for one of them
/// is for a stream that never existed. Bounded: past `MAX_GAPS` ranges the oldest is forgotten.
#[derive(Default)]
pub(crate) struct Gaps {
    /// First id → last id, inclusive.
    ranges: BTreeMap<u32, u32>,
}

impl Gaps {
    pub(crate) fn skip(&mut self, first: u32, last: u32) {
        if first > last {
            return;
        }
        self.ranges.insert(first, last);
        while self.ranges.len() > MAX_GAPS {
            self.ranges.pop_first();
        }
    }

    pub(crate) fn contains(&self, id: u32) -> bool {
        self.ranges
            .range(..=id)
            .next_back()
            .is_some_and(|(_, last)| *last >= id)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.ranges.len()
    }
}

enum Exit {
    Shutdown(u32),
    Drop(DropReason),
}

/// Serves one client: reads the `VRC1` start line, writes the marker, then frames until the
/// client shuts down or the link drops. Returns once the children are handled.
pub fn serve<R, W>(reader: R, writer: W, opts: ServeOptions) -> End
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let handler: Handler = Arc::new(dispatch::route);
    serve_with(reader, writer, opts, handler, Caps::default())
}

fn spawn_reader<R: Read + Send + 'static>(mut r: R, tx: SyncSender<Input>) {
    let run = move || {
        let start = read_start_line(&mut r);
        let ok = start.is_ok();
        if tx.send(Input::Start(start)).is_err() || !ok {
            return;
        }
        loop {
            let input = match ClientMsg::read(&mut r) {
                Ok(Some(m)) => Input::Msg(m),
                Ok(None) => Input::Eof,
                Err(ProtoError::Io(_)) => Input::Eof,
                Err(e) => Input::Bad(e),
            };
            let last = !matches!(input, Input::Msg(_));
            if tx.send(input).is_err() || last {
                return;
            }
        }
    };
    if thread::Builder::new()
        .name("vr-server-reader".into())
        .spawn(run)
        .is_err()
    {
        // Without a reader the loop only sees silence; that ends the connection.
    }
}

fn forward_hangup(rx: Receiver<()>, tx: SyncSender<Input>) {
    let _ = thread::Builder::new()
        .name("vr-server-hangup".into())
        .spawn(move || {
            if rx.recv().is_ok() {
                let _ = tx.send(Input::Hangup);
            }
        });
}

pub(crate) fn serve_with<R, W>(
    reader: R,
    writer: W,
    opts: ServeOptions,
    handler: Handler,
    caps: Caps,
) -> End
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let log = opts.log.clone();
    let (tx, rx) = mpsc::sync_channel::<Input>(READER_QUEUE);
    spawn_reader(reader, tx.clone());
    if let Some(h) = opts.hangup {
        forward_hangup(h, tx.clone());
    }
    let nonce = match rx.recv_timeout(opts.silence) {
        Ok(Input::Start(Ok(n))) => n,
        Ok(Input::Start(Err(e))) => {
            log.error("bad_start", proto_kind(&e));
            return End::BadStart(e);
        }
        Ok(Input::Hangup) => return End::Dropped(DropReason::Hangup),
        Ok(_) | Err(RecvTimeoutError::Disconnected) => return End::Dropped(DropReason::Eof),
        Err(RecvTimeoutError::Timeout) => return End::Dropped(DropReason::Silence),
    };
    let out = Out::spawn(caps, writer, tx);
    out.raw(start_marker(&nonce));
    log.event("start", 0, 0);

    #[cfg(feature = "testkit")]
    let (fs_prefix, shell_home, shell) = (
        opts.fs_prefix.clone(),
        opts.shell_home.clone(),
        opts.shell.clone(),
    );
    #[cfg(not(feature = "testkit"))]
    let (fs_prefix, shell_home, shell) = (None, None, None);
    let ctx = Arc::new(
        Ctx::new(out.clone(), log.clone(), fs_prefix)
            .with_shell_home(shell_home)
            .with_test_shell(shell),
    );
    let mut conn = Conn {
        ctx: Arc::clone(&ctx),
        out: out.clone(),
        log: log.clone(),
        handler,
        streams: HashMap::new(),
        max_seen: 0,
        gaps: Gaps::default(),
        input_used: Arc::new(AtomicUsize::new(0)),
        input_cap: caps.input,
        hello_done: false,
        install_dir: opts.install_dir.clone(),
        saves: Arc::new(Saves::default()),
    };
    let exit = conn.run(&rx, opts.silence);
    match exit {
        Exit::Shutdown(id) => {
            log.event("shutdown", id, 0);
            conn.cancel_streams(true);
            procs::cleanup(&ctx);
            out.finish(id, Ok(Response::Ok));
            out.flush_and_close(FLUSH_WAIT);
            // After the answer: a save stuck on a hung disk must not hold it past the client's
            // Shutdown deadline. The cancelled saves only remove their temp files.
            conn.saves.wait_idle(opts.write_wait, &log);
            End::Shutdown
        }
        Exit::Drop(why) => {
            match why {
                DropReason::Protocol(e) => log.error("drop", proto_kind(&e)),
                other => log.error("drop", other.name()),
            }
            conn.cancel_streams(false);
            if why == DropReason::Refused {
                out.flush_and_close(FLUSH_WAIT);
            } else {
                out.close();
            }
            procs::stop_reading(&ctx);
            wait_saves_then_grace(
                &conn.saves,
                opts.write_wait,
                || procs::live(&ctx),
                opts.grace,
                &log,
            );
            procs::cleanup(&ctx);
            End::Dropped(why)
        }
    }
}

/// The end of a dropped connection: running saves get up to `write_wait`, live children up to
/// `grace`, both counted from the same instant, so the exit takes at most the longer of the two.
fn wait_saves_then_grace(
    saves: &Saves,
    write_wait: Duration,
    live: impl Fn() -> usize,
    grace: Duration,
    log: &Log,
) {
    let start = Instant::now();
    saves.wait_idle(write_wait, log);
    wait_grace(live, grace.saturating_sub(start.elapsed()));
}

/// Waits up to `grace` while `live()` reports children, checking at least once a second.
pub(crate) fn wait_grace(live: impl Fn() -> usize, grace: Duration) {
    let deadline = Instant::now() + grace;
    while live() > 0 {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        thread::sleep(left.min(Duration::from_secs(1)));
    }
}

/// Count of Write handlers still running, for the end of the connection to wait on (R30-F1).
#[derive(Default)]
struct Saves {
    running: Mutex<usize>,
    idle: Condvar,
}

impl Saves {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts one save until the returned guard drops, which happens when its handler thread is
    /// done (or never started), so after its temp file is gone or renamed.
    fn begin(self: &Arc<Self>) -> SaveRunning {
        *self.lock() += 1;
        SaveRunning(Arc::clone(self))
    }

    /// Waits at most `bound` for every running save to end; returns at once when none runs.
    fn wait_idle(&self, bound: Duration, log: &Log) {
        let n = self.lock();
        let (n, _) = self
            .idle
            .wait_timeout_while(n, bound, |n| *n > 0)
            .unwrap_or_else(|e| e.into_inner());
        if *n > 0 {
            log.event("saves_left", 0, *n as u64);
        }
    }
}

struct SaveRunning(Arc<Saves>);

impl Drop for SaveRunning {
    fn drop(&mut self) {
        let mut n = self.0.lock();
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.0.idle.notify_all();
        }
    }
}

struct Conn {
    ctx: Arc<Ctx>,
    out: Out,
    log: Log,
    handler: Handler,
    streams: HashMap<u32, Entry>,
    max_seen: u32,
    gaps: Gaps,
    /// Declared Write bytes reserved by Write streams whose input is still alive.
    input_used: Arc<AtomicUsize>,
    input_cap: usize,
    hello_done: bool,
    install_dir: Option<PathBuf>,
    /// Write handlers still running; the end of the connection waits for them.
    saves: Arc<Saves>,
}

type Step = Result<(), Exit>;

impl Conn {
    fn run(&mut self, rx: &Receiver<Input>, silence: Duration) -> Exit {
        let mut deadline = Instant::now() + silence;
        loop {
            if let Some(why) = self.out.failed() {
                return Exit::Drop(why);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let input = match rx.recv_timeout(left) {
                Ok(i) => i,
                Err(RecvTimeoutError::Timeout) => return Exit::Drop(DropReason::Silence),
                Err(RecvTimeoutError::Disconnected) => return Exit::Drop(DropReason::Eof),
            };
            let step = match input {
                Input::Msg(m) => {
                    let step = self.on_msg(m);
                    // Counted from the end of the handling: time the loop spends on a frame (Hello
                    // fsyncs the install id) is not time the client was silent.
                    deadline = Instant::now() + silence;
                    step
                }
                Input::Eof => Err(Exit::Drop(DropReason::Eof)),
                Input::Bad(e) => Err(Exit::Drop(DropReason::Protocol(e))),
                Input::Hangup => Err(Exit::Drop(DropReason::Hangup)),
                Input::Start(_) | Input::Wake => Ok(()),
            };
            if let Err(exit) = step {
                return exit;
            }
        }
    }

    /// Frees the slots of streams whose handler has returned.
    fn prune(&mut self) {
        self.streams.retain(|_, e| Arc::strong_count(&e.shared) > 1);
    }

    /// Flags the streams to stop. A drop (`including_pty` false) spares PTYs, which outlive it until
    /// the grace ends, and Writes past End, which complete; a Shutdown stops every stream.
    fn cancel_streams(&mut self, including_pty: bool) {
        for e in self.streams.values_mut() {
            if including_pty || !(e.shared.pty || e.write_ended()) {
                e.shared.cancel.store(true, Ordering::Release);
                // A save waiting for upload data sees the closed queue at once instead of at its
                // next look at the flag; frames already queued (an End among them) still arrive.
                if let InputRule::Write { tx, .. } = &mut e.input {
                    *tx = None;
                }
            }
        }
    }

    /// A frame for a stream not in the table: never opened (above the highest id, or a skipped id)
    /// is a protocol error; otherwise it is a late frame of a stream that already ended.
    fn unknown_stream(&self, kind: Kind, stream: u32) -> Step {
        if stream > self.max_seen || self.gaps.contains(stream) {
            return Err(Exit::Drop(DropReason::Protocol(ProtoError::BadStream {
                kind,
                stream,
            })));
        }
        Ok(())
    }

    fn on_msg(&mut self, m: ClientMsg) -> Step {
        match m {
            ClientMsg::Ping(v) => {
                self.out.pong(v);
                Ok(())
            }
            ClientMsg::Req { stream, req } => self.on_req(stream, req),
            ClientMsg::Cancel { stream } => match self.streams.get(&stream) {
                Some(e) => {
                    e.shared.cancel.store(true, Ordering::Release);
                    if !e.write_ended() && self.out.finish(stream, Err(RpcError::Cancelled)) {
                        self.log.event("cancel", stream, 0);
                    }
                    Ok(())
                }
                None => self.unknown_stream(Kind::Cancel, stream),
            },
            ClientMsg::Data { stream, data } => {
                let size = data.len();
                self.on_input(stream, Kind::Data, Inbound::Data(data), size)
            }
            ClientMsg::End { stream } => self.on_input(stream, Kind::End, Inbound::End, 0),
            ClientMsg::Credit { stream, bytes } => {
                self.on_input(stream, Kind::Credit, Inbound::Credit(bytes), 0)
            }
        }
    }

    fn on_input(&mut self, stream: u32, kind: Kind, item: Inbound, size: usize) -> Step {
        let Some(e) = self.streams.get_mut(&stream) else {
            return self.unknown_stream(kind, stream);
        };
        let cancelled = e.shared.cancel.load(Ordering::Acquire);
        let full = match &mut e.input {
            InputRule::None => {
                // Only PTY streams take credit; elsewhere it is harmless.
                if cancelled || kind == Kind::Credit {
                    return Ok(());
                }
                return Err(Exit::Drop(DropReason::UnexpectedData));
            }
            InputRule::Pty(tx) => {
                let Some(inbox) = tx.as_ref().filter(|_| !cancelled) else {
                    return Ok(());
                };
                match inbox.push(item) {
                    Ok(()) => false,
                    Err(PushError::Full) => {
                        *tx = None;
                        true
                    }
                    // The handler no longer reads input; its answer is on the way.
                    Err(PushError::Gone) => {
                        *tx = None;
                        false
                    }
                }
            }
            InputRule::Write {
                tx,
                left,
                frames,
                ended,
            } => {
                // Credit is PTY flow control; after End nothing more belongs to the upload.
                if matches!(item, Inbound::Credit(_)) || *ended {
                    return Ok(());
                }
                // The size rule holds even after an early answer: it is the client's contract.
                match &item {
                    Inbound::Data(d) => {
                        let n = d.len() as u64;
                        if n > *left {
                            return Err(Exit::Drop(DropReason::DataOverSize));
                        }
                        *left -= n;
                    }
                    _ => *ended = true,
                }
                let Some(inbox) = tx.as_ref().filter(|_| !cancelled) else {
                    return Ok(());
                };
                if *frames == 0 {
                    *tx = None;
                    true
                } else {
                    *frames -= 1;
                    if inbox.send(item).is_err() {
                        *tx = None;
                    }
                    false
                }
            }
        };
        if full {
            e.shared.cancel.store(true, Ordering::Release);
            self.out
                .finish(stream, Err(RpcError::Busy("input queue full".into())));
            self.log.event("input_full", stream, size as u64);
        }
        Ok(())
    }

    fn on_req(&mut self, stream: u32, req: Request) -> Step {
        if stream <= self.max_seen {
            return Err(Exit::Drop(DropReason::Protocol(ProtoError::BadStream {
                kind: Kind::Req,
                stream,
            })));
        }
        if stream > self.max_seen.saturating_add(1) {
            self.gaps.skip(self.max_seen + 1, stream - 1);
        }
        self.max_seen = stream;
        match (self.hello_done, req) {
            (false, Request::Hello { proto, .. }) => self.on_hello(stream, proto),
            (false, _) | (true, Request::Hello { .. }) => Err(Exit::Drop(DropReason::HelloOrder)),
            (true, Request::Shutdown) => {
                self.out.open(stream);
                Err(Exit::Shutdown(stream))
            }
            (true, req) => {
                self.start(stream, req);
                Ok(())
            }
        }
    }

    fn on_hello(&mut self, stream: u32, proto: u16) -> Step {
        self.out.open(stream);
        self.log.event("hello", stream, u64::from(proto));
        if proto != vr_proto::PROTO {
            self.out.finish(
                stream,
                Err(RpcError::Proto {
                    server: vr_proto::PROTO,
                }),
            );
            return Err(Exit::Drop(DropReason::Refused));
        }
        let id = match &self.install_dir {
            Some(dir) => hello::install_id(dir),
            None => hello::random_id(),
        };
        match id {
            Ok(id) => {
                let info = hello::host_info(self.ctx.fs_prefix());
                self.out.finish(stream, Ok(hello::welcome(&info, id)));
                self.hello_done = true;
                Ok(())
            }
            Err(e) => {
                self.log.error("install_id", "io");
                self.out.finish(
                    stream,
                    Err(RpcError::Io {
                        kind: e
                            .raw_os_error()
                            .and_then(|n| u8::try_from(n).ok())
                            .unwrap_or(0),
                        msg: "install id unavailable".into(),
                    }),
                );
                Err(Exit::Drop(DropReason::Refused))
            }
        }
    }

    fn start(&mut self, stream: u32, req: Request) {
        self.out.open(stream);
        if self.streams.len() >= MAX_STREAMS {
            self.prune();
        }
        if self.streams.len() >= MAX_STREAMS {
            self.out
                .finish(stream, Err(RpcError::Busy("too many open streams".into())));
            self.log.event("busy", stream, self.streams.len() as u64);
            return;
        }
        let (rule, input, reservation) = match &req {
            Request::PtyOpen { .. } => {
                let (tx, rx) = inbox::pair();
                (InputRule::Pty(Some(tx)), Some(InputRx::Pty(rx)), None)
            }
            Request::Write { size, .. } => {
                let size = *size;
                // Refused before any Data is read (plan, wire contract); its late Data is then
                // ignored as frames of an ended stream.
                let Some(bytes) = usize::try_from(size).ok().filter(|_| size <= MAX_FILE) else {
                    self.out.finish(
                        stream,
                        Err(RpcError::TooLarge {
                            size,
                            max: MAX_FILE,
                        }),
                    );
                    self.log.event("too_large", stream, size);
                    return;
                };
                let Some(r) = Reservation::take(&self.input_used, self.input_cap, bytes) else {
                    self.out
                        .finish(stream, Err(RpcError::Busy("input budget in use".into())));
                    self.log.event("input_budget", stream, size);
                    return;
                };
                let (tx, rx) = mpsc::channel();
                let rule = InputRule::Write {
                    tx: Some(tx),
                    left: size,
                    frames: write_frame_cap(size),
                    ended: false,
                };
                (rule, Some(InputRx::Channel(rx)), Some(r))
            }
            _ => (InputRule::None, None, None),
        };
        self.log.event("req", stream, 0);
        let shared = Arc::new(StreamShared {
            cancel: Arc::new(AtomicBool::new(false)),
            pty: dispatch::is_pty(&req),
        });
        let s = Stream::new(
            stream,
            Arc::clone(&shared),
            self.out.clone(),
            input,
            reservation,
        );
        self.streams.insert(
            stream,
            Entry {
                shared,
                input: rule,
            },
        );
        let ctx = Arc::clone(&self.ctx);
        let handler = Arc::clone(&self.handler);
        let save = matches!(req, Request::Write { .. }).then(|| self.saves.begin());
        // If the thread cannot start, the closure (and the Stream in it) is dropped here, which
        // answers the stream with an error.
        let _ = thread::Builder::new()
            .name("vr-server-req".into())
            .spawn(move || {
                // Dropped after the handler returned, so after its temp file is gone or renamed.
                let _save = save;
                handler(&ctx, s, req)
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{PipeReader, PipeWriter};
    use vr_proto::marker::{MARKER_LEN, start_line};
    use vr_proto::msg::Event;

    const WAIT: Duration = Duration::from_secs(10);

    fn nonce() -> Nonce {
        Nonce::from_bytes([3; 16])
    }

    struct T {
        w: Option<PipeWriter>,
        rx: Receiver<Option<ServerMsg>>,
        next: u32,
        end: Option<thread::JoinHandle<End>>,
    }

    impl T {
        fn launch(o: ServeOptions, h: Handler, caps: Caps) -> T {
            let (sr, mut cw) = std::io::pipe().expect("pipe");
            let (mut cr, sw): (PipeReader, PipeWriter) = std::io::pipe().expect("pipe");
            let end = thread::spawn(move || serve_with(sr, sw, o, h, caps));
            cw.write_all(&start_line(&nonce())).expect("start");
            let mut m = [0u8; MARKER_LEN];
            cr.read_exact(&mut m).expect("marker");
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                while let Ok(m) = ServerMsg::read(&mut cr) {
                    let stop = m.is_none();
                    if tx.send(m).is_err() || stop {
                        break;
                    }
                }
            });
            let mut t = T {
                w: Some(cw),
                rx,
                next: 1,
                end: Some(end),
            };
            let id = t.req(Request::Hello {
                proto: vr_proto::PROTO,
                client: "t".into(),
            });
            assert!(matches!(
                t.recv(),
                ServerMsg::Res { stream, res: Ok(Response::Welcome { .. }) } if stream == id
            ));
            t
        }

        fn send(&mut self, m: ClientMsg) {
            let mut b = Vec::new();
            m.encode(&mut b).expect("encode");
            if let Some(w) = self.w.as_mut() {
                let _ = w.write_all(&b);
            }
        }

        fn req(&mut self, r: Request) -> u32 {
            let id = self.next;
            self.next += 1;
            self.send(ClientMsg::Req { stream: id, req: r });
            id
        }

        fn recv(&self) -> ServerMsg {
            match self.rx.recv_timeout(WAIT) {
                Ok(Some(m)) => m,
                other => panic!("expected a frame, got {other:?}"),
            }
        }

        fn end(mut self) -> End {
            self.w = None;
            self.end.take().expect("end").join().expect("join")
        }

        /// Opens and cancels a stream, again while it is answered `Busy` (a slot is given back
        /// on the loop thread after the handler returns); a Cancel of a refused stream is
        /// ignored, so each round gets one answer. Returns the stream and its answer.
        fn open_once_room(&mut self, make: impl Fn() -> Request) -> (u32, ServerMsg) {
            let until = Instant::now() + WAIT;
            loop {
                let id = self.req(make());
                self.send(ClientMsg::Cancel { stream: id });
                let m = self.recv();
                let busy = matches!(
                    &m,
                    ServerMsg::Res { stream, res: Err(RpcError::Busy(_)) } if *stream == id
                );
                if !busy || Instant::now() >= until {
                    return (id, m);
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn stat() -> Request {
        Request::Stat {
            root: 0,
            rel: Vec::new(),
        }
    }

    fn write_req() -> Request {
        Request::Write {
            root: 0,
            rel: b"f".to_vec(),
            expect: vr_proto::msg::Expect::Absent,
            save_id: [0; 16],
            size: 1,
            sha256: [0; 32],
            new_mode: None,
        }
    }

    fn opts() -> ServeOptions {
        ServeOptions::default()
    }

    /// A handler that waits for its cancel flag, then reports it on `seen`.
    fn blocking(seen: SyncSender<u32>) -> Handler {
        let seen = Mutex::new(seen);
        Arc::new(move |_ctx, s: Stream, _req| {
            while !s.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            let _ = seen.lock().map(|tx| tx.send(s.id()));
            s.finish(Err(RpcError::Timeout));
        })
    }

    #[test]
    fn conn_cancel_answers_cancelled_once_and_stops_the_handler() {
        let (tx, seen) = mpsc::sync_channel(8);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let id = t.req(stat());
        t.send(ClientMsg::Cancel { stream: id });
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Err(RpcError::Cancelled)
            }
        );
        assert_eq!(seen.recv_timeout(WAIT), Ok(id), "handler saw the cancel");
        t.send(ClientMsg::Ping(9));
        assert_eq!(
            t.recv(),
            ServerMsg::Pong(9),
            "the handler's own answer was dropped"
        );
    }

    #[test]
    fn conn_stream_cap_answers_busy_and_frees_slots_when_handlers_end() {
        let (tx, seen) = mpsc::sync_channel(128);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let ids: Vec<u32> = (0..MAX_STREAMS).map(|_| t.req(stat())).collect();
        let over = t.req(stat());
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: over,
                res: Err(RpcError::Busy("too many open streams".into()))
            }
        );
        let first = ids.first().copied().expect("ids");
        t.send(ClientMsg::Cancel { stream: first });
        assert!(matches!(t.recv(), ServerMsg::Res { stream, .. } if stream == first));
        assert_eq!(seen.recv_timeout(WAIT), Ok(first));
        // The handler returned, so its slot is free again.
        let (again, answer) = t.open_once_room(stat);
        assert_eq!(
            answer,
            ServerMsg::Res {
                stream: again,
                res: Err(RpcError::Cancelled)
            }
        );
    }

    #[test]
    fn conn_drop_cancels_non_pty_streams() {
        let (tx, seen) = mpsc::sync_channel(8);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let id = t.req(stat());
        assert_eq!(t.end(), End::Dropped(DropReason::Eof));
        assert_eq!(seen.recv_timeout(WAIT), Ok(id), "drop cancelled the stream");
    }

    #[test]
    fn conn_pty_input_reaches_the_handler_and_overflow_ends_the_stream_busy() {
        let (got_tx, got) = mpsc::channel::<Inbound>();
        let got_tx = Mutex::new(got_tx);
        let gate = Arc::new(AtomicBool::new(false));
        let g = Arc::clone(&gate);
        let h: Handler = Arc::new(move |_ctx, mut s: Stream, _req| {
            let input = s.take_input().expect("Write takes input");
            // Read one frame, then stall until released so the queue fills.
            if let Ok(first) = input.recv_timeout(WAIT) {
                let _ = got_tx.lock().map(|tx| tx.send(first));
            }
            while !g.load(Ordering::Acquire) && !s.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            s.finish(Ok(Response::Ok));
        });
        let mut t = T::launch(opts(), h, Caps::default());
        // The byte bound is PTY input's (plan P-12); Write has its own bounds.
        let id = t.req(pty_req());
        t.send(ClientMsg::Data {
            stream: id,
            data: b"a".to_vec(),
        });
        assert_eq!(got.recv_timeout(WAIT), Ok(Inbound::Data(b"a".to_vec())));
        // Whole frames up to the bound fit; one byte past it is a flood.
        for _ in 0..(crate::limits::INBOX_BYTES / crate::limits::MAX_DATA) {
            t.send(ClientMsg::Data {
                stream: id,
                data: vec![0; crate::limits::MAX_DATA],
            });
        }
        t.send(ClientMsg::Ping(0));
        assert_eq!(t.recv(), ServerMsg::Pong(0), "the bound itself fits");
        t.send(ClientMsg::Data {
            stream: id,
            data: vec![0],
        });
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Err(RpcError::Busy("input queue full".into()))
            }
        );
        gate.store(true, Ordering::Release);
        t.send(ClientMsg::Ping(1));
        assert_eq!(t.recv(), ServerMsg::Pong(1));
    }

    #[test]
    fn conn_pty_input_in_many_tiny_frames_within_the_credit_is_never_busy() {
        // The handler reads nothing until released, like a PTY loop that stalls for a moment.
        let (got_tx, got) = mpsc::channel::<(Vec<u8>, u64)>();
        let got_tx = Mutex::new(got_tx);
        let gate = Arc::new(AtomicBool::new(false));
        let g = Arc::clone(&gate);
        let h: Handler = Arc::new(move |_ctx, mut s: Stream, _req| {
            let input = s.take_input().expect("PtyOpen takes input");
            while !g.load(Ordering::Acquire) && !s.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            let (mut bytes, mut credit) = (Vec::new(), 0u64);
            loop {
                match input.recv_timeout(WAIT) {
                    Ok(Inbound::Data(d)) => bytes.extend_from_slice(&d),
                    Ok(Inbound::Credit(n)) => credit += u64::from(n),
                    Ok(Inbound::End) | Err(_) => break,
                }
            }
            let _ = got_tx.lock().map(|tx| tx.send((bytes, credit)));
            s.finish(Ok(Response::Ok));
        });
        let mut t = T::launch(opts(), h, Caps::default());
        let id = t.req(pty_req());
        // Far more frames than any frame count would allow, far fewer bytes than the credit; a
        // client may also grant output credit as often as it likes.
        let sent: Vec<u8> = (0..4096u32).map(|i| b'a' + (i % 26) as u8).collect();
        for (i, b) in sent.iter().enumerate() {
            t.send(ClientMsg::Data {
                stream: id,
                data: vec![*b],
            });
            if i % 4 == 0 {
                t.send(ClientMsg::Credit {
                    stream: id,
                    bytes: 3,
                });
            }
        }
        t.send(ClientMsg::Data {
            stream: id,
            data: Vec::new(),
        });
        // Every frame above was handled before this answer: none of them ended the stream.
        t.send(ClientMsg::Ping(1));
        assert_eq!(t.recv(), ServerMsg::Pong(1));
        gate.store(true, Ordering::Release);
        t.send(ClientMsg::End { stream: id });
        assert_eq!(got.recv_timeout(WAIT), Ok((sent, 3 * 1024)));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Ok(Response::Ok)
            }
        );
    }

    fn pty_req() -> Request {
        Request::PtyOpen {
            root: None,
            rel: Vec::new(),
            program: vr_proto::msg::Program::Shell,
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px: (0, 0),
        }
    }

    fn write_of(size: u64) -> Request {
        match write_req() {
            Request::Write {
                root,
                rel,
                expect,
                save_id,
                sha256,
                new_mode,
                ..
            } => Request::Write {
                root,
                rel,
                expect,
                save_id,
                size,
                sha256,
                new_mode,
            },
            other => other,
        }
    }

    /// Sends `bytes` as Data frames of at most 64 KiB, then End.
    fn upload(t: &mut T, id: u32, bytes: usize) {
        let mut left = bytes;
        while left > 0 {
            let n = left.min(vr_proto::limits::MAX_DATA);
            t.send(ClientMsg::Data {
                stream: id,
                data: vec![7; n],
            });
            left -= n;
        }
        t.send(ClientMsg::End { stream: id });
    }

    #[test]
    fn conn_late_input_after_an_early_answer_is_ignored() {
        // The handler answers before reading any input (Conflict, Denied, a PTY that exited) while
        // the client is still sending: the late frames must not cost the connection.
        let h: Handler = Arc::new(|_ctx, s: Stream, _req| {
            s.finish(Err(RpcError::Denied));
        });
        let mut t = T::launch(opts(), h, Caps::default());
        for req in [write_of(3), pty_req()] {
            let id = t.req(req);
            assert_eq!(
                t.recv(),
                ServerMsg::Res {
                    stream: id,
                    res: Err(RpcError::Denied)
                }
            );
            for _ in 0..3 {
                t.send(ClientMsg::Data {
                    stream: id,
                    data: b"a".to_vec(),
                });
            }
            t.send(ClientMsg::End { stream: id });
            t.send(ClientMsg::Ping(id.into()));
            assert_eq!(t.recv(), ServerMsg::Pong(id.into()), "still connected");
        }
    }

    #[test]
    fn conn_large_write_to_a_slow_handler_completes() {
        // A save of MAX_FILE bytes to a slow disk: the handler takes a while per frame, the client
        // sends at link speed. No Busy, every byte arrives.
        let (got_tx, got) = mpsc::channel::<usize>();
        let got_tx = Mutex::new(got_tx);
        let h: Handler = Arc::new(move |_ctx, mut s: Stream, _req| {
            let input = s.take_input().expect("Write takes input");
            let mut n = 0;
            while let Ok(item) = input.recv_timeout(WAIT) {
                match item {
                    Inbound::Data(d) => {
                        n += d.len();
                        thread::sleep(Duration::from_millis(1));
                    }
                    Inbound::End => break,
                    Inbound::Credit(_) => {}
                }
            }
            let _ = got_tx.lock().map(|tx| tx.send(n));
            s.finish(Ok(Response::Ok));
        });
        let mut t = T::launch(opts(), h, Caps::default());
        let size = vr_proto::limits::MAX_FILE as usize;
        let id = t.req(write_of(size as u64));
        upload(&mut t, id, size);
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Ok(Response::Ok)
            }
        );
        assert_eq!(
            got.recv_timeout(WAIT),
            Ok(size),
            "every byte reached the handler"
        );
    }

    #[test]
    fn conn_write_over_max_file_is_refused_before_any_data() {
        let h: Handler = Arc::new(|_ctx, _s: Stream, _req| panic!("handler must not run"));
        let mut t = T::launch(opts(), h, Caps::default());
        let size = vr_proto::limits::MAX_FILE + 1;
        let id = t.req(write_of(size));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Err(RpcError::TooLarge {
                    size,
                    max: vr_proto::limits::MAX_FILE
                })
            }
        );
        t.send(ClientMsg::Data {
            stream: id,
            data: vec![0; 16],
        });
        t.send(ClientMsg::End { stream: id });
        t.send(ClientMsg::Ping(5));
        assert_eq!(t.recv(), ServerMsg::Pong(5), "late input ignored");
    }

    #[test]
    fn conn_write_data_past_its_size_is_a_protocol_error() {
        let (tx, _seen) = mpsc::sync_channel(8);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let id = t.req(write_of(4));
        t.send(ClientMsg::Data {
            stream: id,
            data: b"abc".to_vec(),
        });
        t.send(ClientMsg::Data {
            stream: id,
            data: b"de".to_vec(),
        });
        match t.rx.recv_timeout(WAIT) {
            Ok(None) => {}
            other => panic!("expected the connection to close, got {other:?}"),
        }
        assert_eq!(t.end(), End::Dropped(DropReason::DataOverSize));
    }

    #[test]
    fn conn_write_in_tiny_frames_past_the_frame_cap_ends_busy() {
        // Memory per Write is bounded by bytes and by frames: a client splitting a small file into
        // far more frames than its size allows gets Busy for that stream only.
        let (tx, _seen) = mpsc::sync_channel(8);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let size = 4096u64;
        let id = t.req(write_of(size));
        for _ in 0..write_frame_cap(size) + 1 {
            t.send(ClientMsg::Data {
                stream: id,
                data: vec![1],
            });
        }
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: id,
                res: Err(RpcError::Busy("input queue full".into()))
            }
        );
        t.send(ClientMsg::Ping(2));
        assert_eq!(t.recv(), ServerMsg::Pong(2));
    }

    #[test]
    fn conn_open_writes_share_one_input_budget_per_connection() {
        let (tx, seen) = mpsc::sync_channel(8);
        let caps = Caps {
            input: 3 * 1024,
            ..Caps::default()
        };
        let mut t = T::launch(opts(), blocking(tx), caps);
        let a = t.req(write_of(1024));
        let _b = t.req(write_of(1024));
        let over = t.req(write_of(1025 + 1024));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: over,
                res: Err(RpcError::Busy("input budget in use".into()))
            }
        );
        // A refused stream reserved nothing; one that fits still opens.
        let c = t.req(write_of(1024));
        t.send(ClientMsg::Cancel { stream: c });
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: c,
                res: Err(RpcError::Cancelled)
            }
        );
        assert_eq!(seen.recv_timeout(WAIT), Ok(c));
        // The handler of `a` returns: its reservation is given back.
        t.send(ClientMsg::Cancel { stream: a });
        assert!(matches!(t.recv(), ServerMsg::Res { stream, .. } if stream == a));
        assert_eq!(seen.recv_timeout(WAIT), Ok(a));
        let (d, answer) = t.open_once_room(|| write_of(2048));
        assert_eq!(
            answer,
            ServerMsg::Res {
                stream: d,
                res: Err(RpcError::Cancelled)
            },
            "budget freed by the finished handlers"
        );
    }

    #[test]
    fn conn_input_kept_after_the_answer_still_holds_its_budget() {
        // A handler may answer and go on reading its upload elsewhere; the loop keeps queueing
        // that upload, so its share of the budget must stay taken while the input lives.
        let parked = Arc::new(Mutex::new(Vec::new()));
        let keep = Arc::clone(&parked);
        let h: Handler = Arc::new(move |_ctx, mut s: Stream, _req| {
            if let Some(input) = s.take_input() {
                keep.lock().expect("lock").push(input);
            }
            s.finish(Ok(Response::Ok));
        });
        let caps = Caps {
            input: 2048,
            ..Caps::default()
        };
        let mut t = T::launch(opts(), h, caps);
        let a = t.req(write_of(1024));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: a,
                res: Ok(Response::Ok)
            }
        );
        let b = t.req(write_of(2048));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: b,
                res: Err(RpcError::Busy("input budget in use".into()))
            },
            "the kept input of `a` still holds 1024 bytes"
        );
        parked.lock().expect("lock").clear();
        let c = t.req(write_of(2048));
        assert_eq!(
            t.recv(),
            ServerMsg::Res {
                stream: c,
                res: Ok(Response::Ok)
            },
            "dropping the input gave the budget back"
        );
    }

    #[test]
    fn conn_frame_for_a_skipped_stream_id_is_a_protocol_error() {
        let h: Handler = Arc::new(|_ctx, s: Stream, _req| s.finish(Ok(Response::Ok)));
        let mut t = T::launch(opts(), h, Caps::default());
        // Hello was 1; open 2, skip 3 and 4, open 5.
        let two = t.req(stat());
        assert!(matches!(t.recv(), ServerMsg::Res { stream, .. } if stream == two));
        t.next = 5;
        let five = t.req(stat());
        assert!(matches!(t.recv(), ServerMsg::Res { stream, .. } if stream == five));
        // Late frames of 2 and 5 are fine.
        t.send(ClientMsg::Cancel { stream: two });
        t.send(ClientMsg::Cancel { stream: five });
        t.send(ClientMsg::Ping(1));
        assert_eq!(t.recv(), ServerMsg::Pong(1));
        t.send(ClientMsg::Cancel { stream: 4 });
        match t.rx.recv_timeout(WAIT) {
            Ok(None) => {}
            other => panic!("expected the connection to close, got {other:?}"),
        }
        assert_eq!(
            t.end(),
            End::Dropped(DropReason::Protocol(ProtoError::BadStream {
                kind: Kind::Cancel,
                stream: 4
            }))
        );
    }

    #[test]
    fn conn_skipped_id_ranges_are_bounded() {
        let mut g = Gaps::default();
        for i in 0..(MAX_GAPS as u32 + 10) {
            g.skip(i * 2 + 1, i * 2 + 1);
        }
        assert_eq!(g.len(), MAX_GAPS, "oldest gaps are forgotten");
        assert!(
            !g.contains(1),
            "forgotten gap: a late frame there is ignored"
        );
        let last = (MAX_GAPS as u32 + 9) * 2 + 1;
        assert!(g.contains(last));
        assert!(!g.contains(last + 1));
    }

    #[test]
    fn conn_data_for_a_stream_without_input_is_a_protocol_error() {
        let (tx, _seen) = mpsc::sync_channel(8);
        let mut t = T::launch(opts(), blocking(tx), Caps::default());
        let id = t.req(stat());
        t.send(ClientMsg::Data {
            stream: id,
            data: b"x".to_vec(),
        });
        match t.rx.recv_timeout(WAIT) {
            Ok(None) => {}
            other => panic!("expected the connection to close, got {other:?}"),
        }
        assert_eq!(t.end(), End::Dropped(DropReason::UnexpectedData));
    }

    #[test]
    fn conn_frames_of_one_stream_keep_their_order_across_lanes() {
        let h: Handler = Arc::new(|_ctx, s: Stream, _req| {
            let _ = s.event_bulk(Event::Files(vec![(0, b"a".to_vec())]));
            let _ = s.event(Event::PtyStarted { pid: 1 });
            s.finish(Ok(Response::FileListDone { truncated: false }));
        });
        let mut t = T::launch(opts(), h, Caps::default());
        let id = t.req(Request::FileList { roots: vec![0] });
        let kinds: Vec<&str> = (0..3)
            .map(|_| match t.recv() {
                ServerMsg::Evt {
                    evt: Event::Files(_),
                    ..
                } => "files",
                ServerMsg::Evt {
                    evt: Event::PtyStarted { .. },
                    ..
                } => "started",
                ServerMsg::Res { stream, .. } if stream == id => "res",
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(kinds, ["files", "started", "res"]);
    }

    #[test]
    fn conn_unanswered_handler_still_closes_its_stream() {
        let h: Handler = Arc::new(|_ctx, s: Stream, _req| drop(s));
        let mut t = T::launch(opts(), h, Caps::default());
        let id = t.req(stat());
        assert!(matches!(
            t.recv(),
            ServerMsg::Res { stream, res: Err(RpcError::Io { .. }) } if stream == id
        ));
    }

    #[test]
    fn conn_writer_sends_interactive_before_bulk() {
        let out = Out::new(Caps::default(), None);
        out.open(1);
        out.open(2);
        let data = |s| ServerMsg::Data {
            stream: s,
            data: vec![1],
        };
        out.push(1, Lane::Bulk, &data(1)).expect("bulk");
        out.push(1, Lane::Bulk, &data(1)).expect("bulk");
        out.push(2, Lane::Interactive, &data(2)).expect("inter");
        out.pong(4);
        let order: Vec<ServerMsg> = (0..4)
            .map(|_| {
                let f = out.next_frame().expect("frame");
                ServerMsg::read(&mut f.as_slice())
                    .expect("decode")
                    .expect("msg")
            })
            .collect();
        assert_eq!(order, vec![data(2), ServerMsg::Pong(4), data(1), data(1)]);
    }

    #[test]
    fn conn_bulk_producers_wait_for_room_and_stop_on_cancel() {
        let out = Out::new(
            Caps {
                interactive: 1 << 20,
                bulk: 100,
                ..Caps::default()
            },
            None,
        );
        out.open(1);
        let cancel = Arc::new(AtomicBool::new(false));
        out.push(
            1,
            Lane::Bulk,
            &ServerMsg::Data {
                stream: 1,
                data: vec![0; 200],
            },
        )
        .expect("first");
        let (o, c) = (out.clone(), Arc::clone(&cancel));
        let waiter = thread::spawn(move || o.wait_bulk_room(&c));
        thread::sleep(Duration::from_millis(100));
        assert!(
            !waiter.is_finished(),
            "full bulk queue makes the producer wait"
        );
        cancel.store(true, Ordering::Release);
        assert_eq!(waiter.join().expect("join"), Err(SendError::Gone));
        // Draining makes room.
        cancel.store(false, Ordering::Release);
        let _ = out.next_frame();
        assert_eq!(out.wait_bulk_room(&cancel), Ok(()));
    }

    #[test]
    fn conn_interactive_queue_over_its_cap_fails_the_connection() {
        let out = Out::new(
            Caps {
                interactive: 64,
                bulk: 64,
                ..Caps::default()
            },
            None,
        );
        for v in 0..8 {
            out.pong(v);
        }
        assert_eq!(out.failed(), Some(DropReason::Overflow));
        out.open(1);
        assert_eq!(
            out.push(1, Lane::Interactive, &ServerMsg::Pong(1)),
            Err(SendError::Gone),
            "nothing is queued after the failure"
        );
    }

    #[test]
    fn conn_client_that_stops_reading_is_dropped_with_bounded_memory() {
        // Pongs pile up while nobody reads stdout; past the cap the connection drops.
        let h: Handler = Arc::new(|_ctx, s: Stream, _req| s.finish(Ok(Response::Ok)));
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (cr, sw) = std::io::pipe().expect("pipe");
        let caps = Caps {
            interactive: 4096,
            bulk: 4096,
            ..Caps::default()
        };
        let end = thread::spawn(move || serve_with(sr, sw, opts(), h, caps));
        cw.write_all(&start_line(&nonce())).expect("start");
        let mut ping = Vec::new();
        ClientMsg::Ping(1).encode(&mut ping).expect("encode");
        let flood: Vec<u8> = ping
            .iter()
            .copied()
            .cycle()
            .take(ping.len() * 20_000)
            .collect();
        let _ = cw.write_all(&flood);
        drop(cw);
        assert_eq!(
            end.join().expect("join"),
            End::Dropped(DropReason::Overflow)
        );
        drop(cr);
    }

    #[test]
    fn conn_grace_waits_while_children_live_and_ends_early_when_they_exit() {
        // Bounds sit far below the 60 s grace, so a loaded machine cannot pass them off as a wait.
        let long = Duration::from_secs(60);
        let t = Instant::now();
        wait_grace(|| 0, long);
        assert!(t.elapsed() < long / 4, "no children, no wait");
        let t = Instant::now();
        wait_grace(|| 1, Duration::from_millis(300));
        let e = t.elapsed();
        assert!(e >= Duration::from_millis(300) && e < long / 4, "{e:?}");
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let t = Instant::now();
        wait_grace(
            || usize::from(calls.fetch_add(1, Ordering::SeqCst) < 2),
            long,
        );
        assert!(t.elapsed() < long / 2, "children gone: grace ends early");
    }

    #[test]
    fn conn_saves_wait_idle_returns_when_the_last_save_ends_or_at_the_bound() {
        let long = Duration::from_secs(60);
        let saves = Arc::new(Saves::default());
        let log = Log::default();
        let t0 = Instant::now();
        saves.wait_idle(long, &log);
        assert!(t0.elapsed() < long / 4, "no save: no wait");

        let (a, b) = (saves.begin(), saves.begin());
        let t0 = Instant::now();
        saves.wait_idle(Duration::from_millis(200), &log);
        assert!(t0.elapsed() >= Duration::from_millis(200), "bounded wait");
        drop(a);
        let ender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(b);
        });
        let t0 = Instant::now();
        saves.wait_idle(long, &log);
        assert!(t0.elapsed() < long / 2, "woken by the last save");
        assert_eq!(*saves.lock(), 0);
        ender.join().expect("ender");
    }

    /// A stuck save and a child that never exits share one deadline: the drop ends at the longer
    /// of `write_wait` and `grace`, not at their sum.
    #[test]
    fn conn_save_wait_and_grace_share_one_deadline() {
        let log = Log::default();
        let ms = Duration::from_millis;
        // Waits that add up take at least their sum, so `took < sum` holds under any load.
        for (write_wait, grace) in [(ms(2000), ms(1500)), (ms(1500), ms(2000))] {
            let saves = Arc::new(Saves::default());
            let _stuck = saves.begin();
            let t0 = Instant::now();
            wait_saves_then_grace(&saves, write_wait, || 1, grace, &log);
            let took = t0.elapsed();
            assert!(took >= ms(2000), "returned early: {took:?}");
            assert!(took < write_wait + grace, "waits added up: {took:?}");
        }
    }

    /// A frame whose handling takes longer than `silence` (Hello creates and fsyncs the install id
    /// on the loop thread; on a host flushing gigabytes of dirty pages that took 1.5 s) must not
    /// count as client silence: the client can only answer once it has the reply.
    #[test]
    fn conn_slow_frame_handling_is_not_client_silence() {
        // The window is the margin this test thread has between Pong(1) and its hang-up.
        let silence = Duration::from_millis(1500);
        let out = Out::new(Caps::default(), None);
        let log = Log::default();
        let mut conn = Conn {
            ctx: Arc::new(Ctx::new(out.clone(), log.clone(), None)),
            out: out.clone(),
            log,
            handler: Arc::new(|_, _, _| {}),
            streams: HashMap::new(),
            max_seen: 0,
            gaps: Gaps::default(),
            input_used: Arc::new(AtomicUsize::new(0)),
            input_cap: Caps::default().input,
            hello_done: false,
            install_dir: None,
            saves: Arc::new(Saves::default()),
        };
        let (tx, rx) = mpsc::sync_channel::<Input>(READER_QUEUE);
        let (done_tx, done) = mpsc::channel();
        thread::spawn(move || {
            let why = match conn.run(&rx, silence) {
                Exit::Drop(why) => Some(why),
                Exit::Shutdown(_) => None,
            };
            let _ = done_tx.send(why);
        });
        // Let the loop answer Ping(0) and go back to waiting, so it takes Ping(1) only after the
        // lock below is held.
        tx.send(Input::Msg(ClientMsg::Ping(0))).expect("ping");
        let t = Instant::now();
        while out.lock().inter.is_empty() {
            assert!(t.elapsed() < WAIT, "no Pong(0)");
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(50));
        // Holding the writer state blocks the Pong inside `on_msg`: the loop stays busy with
        // Ping(1) for two silence windows.
        let held = out.lock();
        tx.send(Input::Msg(ClientMsg::Ping(1))).expect("ping");
        thread::sleep(2 * silence);
        drop(held);
        // Hang up as soon as Pong(1) is queued: the fresh window is far from over, so only a
        // loop that already counted the slow frame as silence drops for `Silence`.
        let t = Instant::now();
        while out.lock().inter.len() < 2 {
            assert!(t.elapsed() < WAIT, "no Pong(1)");
            thread::sleep(Duration::from_millis(5));
        }
        let _ = tx.send(Input::Eof);
        assert_eq!(
            done.recv_timeout(WAIT).expect("loop ended"),
            Some(DropReason::Eof),
            "the loop waits for the client after a slow frame instead of dropping for silence"
        );
    }
}
