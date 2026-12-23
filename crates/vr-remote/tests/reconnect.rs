//! Supervisor (R21): reconnect after a drop with a fresh helper, the host and root fence before
//! anything is sent (SEC-R16), bounded backoff with one reinstall per cycle (SEC-R17), what is
//! restored after the fence (roots, watches, tokens, lost saves, SEC-R15) and the events.
//!
//! The first connection is the testkit's in-process helper; each reconnect starts another
//! in-process helper over a pipe pair whose input is counted, so "nothing sent" is a byte count.
//! The end-to-end cases run [`SshConnector`] against `tests/bin/fake-ssh` (no network, no real
//! ssh), whose "helper" is this test binary serving the real protocol (`fake_helper_entry`).

mod common;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use vr_core::{DiskState, DocError, Document, FsEvent, motion};
use vr_fs::IndexMsg;
use vr_fs::place::{SaveHow, WorkspaceFs};
use vr_remote::builds::{CompiledBuild, HelperFile, HelperOptions, TRIPLES};
use vr_remote::error::ConnectError;
use vr_remote::fs::RemoteFs;
use vr_remote::pty::{Program, PtyRequest};
use vr_remote::remote::{FailReason, HostInfo, LinkState, LoginStop, Remote, RemoteEvent};
use vr_remote::search::{self, LeaseStep};
use vr_remote::session::Session;
use vr_remote::ssh::argv::forbidden_word;
use vr_remote::ssh::install::connect_with;
use vr_remote::ssh::master::{Master, MasterEnd};
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::ssh::{ConnectOptions, ControlMaster, MasterAuth, MasterSpec, SshEndpoint};
use vr_remote::supervisor::{
    Attempt, BACKOFF, Clock, Connector, MAX_TRIES, RestartFn, SshConnector, Stop, Supervisor,
    SystemClock, start_master,
};
use vr_remote::{testkit, transport};
use vr_search::{Query, SearchMsg};
use vr_server::{End, ServeOptions};
use vr_term::TermStatus;

/// Upper bound for anything a test waits for; a pass is much faster.
const T: Duration = Duration::from_secs(20);

// ------------------------------------------------------------------------------ test parts

/// Real waits made 60 times longer, so a wait cut short by `stop` is told apart from one that ran
/// out, however slow the machine.
struct StretchedClock;

impl Clock for StretchedClock {
    fn wait(&mut self, d: Duration, stop: &Stop) {
        stop.wait(d * 60);
    }
}

/// A clock that never waits and records every wait asked of it.
#[derive(Clone, Default)]
struct FakeClock {
    waits: Arc<Mutex<Vec<Duration>>>,
}

impl Clock for FakeClock {
    fn wait(&mut self, d: Duration, _stop: &Stop) {
        self.waits.lock().unwrap().push(d);
    }
}

/// Counts the bytes the helper read from the client.
struct Counting {
    inner: UnixStream,
    n: Arc<AtomicU64>,
    hold: Option<Arc<Hold>>,
}

impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let got = self.inner.read(buf)?;
        self.n.fetch_add(got as u64, Ordering::SeqCst);
        if let Some(h) = &self.hold
            && got > 0
            && h.armed.swap(false, Ordering::SeqCst)
        {
            h.wait(got as u64);
        }
        Ok(got)
    }
}

/// A gate the test opens: each [`wait`](Hold::wait) is recorded and blocks until then.
#[derive(Default)]
struct Hold {
    /// Set when the next read of a helper is to be held (see [`Counting`]).
    armed: AtomicBool,
    st: Mutex<(bool, Vec<u64>)>,
    cv: Condvar,
}

impl Hold {
    fn wait(&self, n: u64) {
        let mut st = self.st.lock().unwrap();
        st.1.push(n);
        self.cv.notify_all();
        while !st.0 {
            st = self.cv.wait(st).unwrap();
        }
    }

    fn open(&self) {
        self.st.lock().unwrap().0 = true;
        self.cv.notify_all();
    }

    /// Waits until `count` callers are held; what each reported.
    fn until_held(&self, count: usize) -> Vec<u64> {
        let end = Instant::now() + T;
        let mut st = self.st.lock().unwrap();
        while st.1.len() < count {
            let left = end.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "only {} of {count} held in time",
                st.1.len()
            );
            st = self.cv.wait_timeout(st, left).unwrap().0;
        }
        st.1.clone()
    }
}

/// Opens the hold when the test ends, also by a panic, so no held thread is left behind.
struct Opener(Arc<Hold>);

impl Drop for Opener {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// One helper a reconnect started.
struct Served {
    /// Bytes read by the helper in all.
    read: Arc<AtomicU64>,
    /// Bytes read when the handshake was done (VRC1 line and Hello).
    at_hello: u64,
    server: Option<JoinHandle<End>>,
    streams: Vec<UnixStream>,
    // Kept for the helper's login shells.
    _home: tempfile::TempDir,
}

impl Served {
    /// Bytes the client sent after the handshake, once this helper has ended.
    fn sent_after_hello(&mut self) -> u64 {
        if let Some(s) = self.server.take() {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(s.join());
            });
            let _ = rx.recv_timeout(T).expect("the refused helper ends");
        }
        self.read.load(Ordering::SeqCst) - self.at_hello
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        for s in &self.streams {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// What the test connector saw and started.
#[derive(Default)]
struct Log {
    master_checks: usize,
    restarts: usize,
    may_install: Vec<bool>,
    served: Vec<Served>,
}

/// A connector that starts in-process helpers whose install dir is `dir`.
struct TestConnector {
    dir: PathBuf,
    /// Answers of the master check, one per try; `true` once empty.
    masters: VecDeque<bool>,
    /// Answers of the master restarts, one per restart; `Ok` once empty.
    restarts: VecDeque<Result<(), FailReason>>,
    /// `false`: the connector cannot start a master (the trait default, `MasterGone`, retried).
    can_restart: bool,
    /// Errors of the next launches, one per try; a helper is served once empty.
    fails: VecDeque<ConnectError>,
    /// Every launch fails with this.
    always: Option<ConnectError>,
    /// Holds the first read of the next helper after its handshake (the fence request).
    hold: Option<Arc<Hold>>,
    /// The `uid` the next helper reports is moved by this (a uid change on the host).
    uid_shift: u32,
    log: Arc<Mutex<Log>>,
}

impl TestConnector {
    fn new(dir: &Path) -> (TestConnector, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        (
            TestConnector {
                dir: dir.to_path_buf(),
                masters: VecDeque::new(),
                restarts: VecDeque::new(),
                can_restart: false,
                fails: VecDeque::new(),
                always: None,
                uid_shift: 0,
                hold: None,
                log: log.clone(),
            },
            log,
        )
    }
}

impl Connector for TestConnector {
    fn master_alive(&mut self) -> bool {
        self.log.lock().unwrap().master_checks += 1;
        self.masters.pop_front().unwrap_or(true)
    }

    fn restart_master(&mut self, _stop: &Stop) -> Result<(), FailReason> {
        if !self.can_restart {
            return Err(FailReason::Connect(ConnectError::MasterGone));
        }
        self.log.lock().unwrap().restarts += 1;
        self.restarts.pop_front().unwrap_or(Ok(()))
    }

    fn launch(&mut self, may_install: bool, _stop: &Stop) -> Attempt {
        self.log.lock().unwrap().may_install.push(may_install);
        // Installs whenever it may, like a host whose helper keeps going missing.
        let installed = may_install;
        if let Some(e) = self.always.clone().or_else(|| self.fails.pop_front()) {
            return Attempt {
                result: Err(e),
                installed,
            };
        }
        let (session, mut info, served) = serve(&self.dir, self.hold.clone());
        info.uid = info.uid.wrapping_add(self.uid_shift);
        self.log.lock().unwrap().served.push(served);
        Attempt {
            result: Ok((session, info)),
            installed,
        }
    }
}

/// Starts an in-process helper over a pipe pair whose input is counted.
fn serve(dir: &Path, hold: Option<Arc<Hold>>) -> (Session, HostInfo, Served) {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    let (transport, peer) = transport::pipe().unwrap();
    let read = Arc::new(AtomicU64::new(0));
    let streams = vec![
        peer.reader.try_clone().unwrap(),
        peer.writer.try_clone().unwrap(),
    ];
    let reader = Counting {
        inner: peer.reader,
        n: read.clone(),
        hold: hold.clone(),
    };
    let home = tempfile::tempdir().expect("shell home");
    let opts = ServeOptions {
        install_dir: Some(dir.to_path_buf()),
        shell_home: Some(home.path().to_path_buf()),
        grace: Duration::from_millis(100),
        ..ServeOptions::default()
    };
    let writer = peer.writer;
    let server = thread::spawn(move || vr_server::serve(reader, writer, opts));
    let (session, info) =
        Session::start(transport, testkit::session_options()).expect("helper handshake");
    let at_hello = read.load(Ordering::SeqCst);
    if let Some(h) = &hold {
        h.armed.store(true, Ordering::SeqCst);
    }
    (
        session,
        info,
        Served {
            read,
            at_hello,
            server: Some(server),
            streams,
            _home: home,
        },
    )
}

/// Collects events until `done` matches one; panics with what came when it does not in time.
fn until(rx: &Receiver<RemoteEvent>, done: impl Fn(&RemoteEvent) -> bool) -> Vec<RemoteEvent> {
    let end = Instant::now() + T;
    let mut got = Vec::new();
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(e) => {
                let stop = done(&e);
                got.push(e);
                if stop {
                    return got;
                }
            }
            Err(_) => panic!("no matching event in time; got {got:?}"),
        }
    }
}

/// Waits for the drop, then agrees to the reconnect as the user does; the events up to the drop.
fn agree(rx: &Receiver<RemoteEvent>, sup: &Supervisor) -> Vec<RemoteEvent> {
    let got = until(rx, |e| *e == RemoteEvent::StateChanged(LinkState::Stalled));
    sup.retry();
    got
}

fn type_at_end(doc: &mut Document, s: &str) {
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

/// A connected window: the testkit helper, its place with one open folder `w`, and the files
/// `a.txt`, `b.txt`, `c.txt` in it.
struct Window {
    tmp: tempfile::TempDir,
    remote: Remote,
    place: RemoteFs,
    handle: testkit::ServerHandle,
    root: PathBuf,
}

impl Window {
    /// Calls have a deadline short enough for a cut save to time out soon, long enough for a
    /// loaded machine.
    fn new() -> Window {
        Window::with_deadline(Duration::from_secs(2))
    }

    /// A window for [`lose`](Self::lose). A save that is to land gets all the time it needs: the
    /// kill ends the wait for its answer, not the deadline.
    fn to_lose(landed: bool) -> Window {
        if landed {
            Window::with_deadline(T)
        } else {
            Window::new()
        }
    }

    fn with_deadline(base: Duration) -> Window {
        let tmp = tempfile::tempdir().unwrap();
        let server = tmp.path().join("server");
        let w = tmp.path().join("w");
        fs::create_dir_all(&server).unwrap();
        fs::create_dir_all(&w).unwrap();
        for (n, b) in [("a.txt", "one\n"), ("b.txt", "bee\n"), ("c.txt", "sea\n")] {
            fs::write(w.join(n), b).unwrap();
        }
        let (remote, handle) = testkit::remote(&server);
        let place = RemoteFs::with_deadline(remote.clone(), base);
        let root = place.open_root(&w).unwrap();
        Window {
            tmp,
            remote,
            place,
            handle,
            root,
        }
    }

    fn server_dir(&self) -> PathBuf {
        self.tmp.path().join("server")
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn open(&self, name: &str) -> Document {
        self.place.open_doc(&self.at(name), 1 << 20, false).unwrap()
    }

    /// Saves `a.txt` with a line added while the link is held: the bytes go out, the answer
    /// never comes. The link stays cut.
    fn lose_a_save(&self) {
        let mut doc = self.open("a.txt");
        type_at_end(&mut doc, "two\n");
        self.handle.cut();
        let r = self.place.save_doc(&mut doc, SaveHow::Checked);
        assert!(
            matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{r:?}"
        );
        assert_eq!(self.place.lost_saves(), 1);
    }
}

fn is_failed(e: &RemoteEvent) -> bool {
    matches!(e, RemoteEvent::StateChanged(LinkState::Failed(_)))
}

// ------------------------------------------------------------------------- reconnect cases

#[test]
fn reconnect_reopens_roots_rearms_watches_rechecks_tokens_and_resends_the_lost_save() {
    let w = Window::new();
    let (conn, log) = TestConnector::new(&w.server_dir());
    let clock = FakeClock::default();
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));

    let _b = w.open("b.txt");
    let _c = w.open("c.txt");
    let (tx, fs_rx) = mpsc::channel();
    let mut watch = w.place.watcher(tx).unwrap();
    watch.watch_dir(&w.root).unwrap();
    w.lose_a_save();
    // Changed elsewhere while the link is down.
    fs::write(w.at("b.txt"), "changed elsewhere\n").unwrap();
    w.handle.kill();
    let mut got = agree(&events, &sup);
    got.extend(until(&events, |e| *e == RemoteEvent::Reconnected));
    let pos = |want: &RemoteEvent| got.iter().position(|e| e == want);
    let stalled = pos(&RemoteEvent::StateChanged(LinkState::Stalled)).expect("stalled");
    let trying =
        pos(&RemoteEvent::StateChanged(LinkState::Reconnecting { n: 1 })).expect("reconnecting");
    let connected = pos(&RemoteEvent::StateChanged(LinkState::Connected)).expect("connected");
    let changed = pos(&RemoteEvent::FilesChanged(vec![w.at("b.txt")])).expect("b.txt changed");
    assert!(
        stalled < trying && trying < connected && connected < changed,
        "{got:?}"
    );
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected);
    assert_eq!(w.remote.state(), LinkState::Connected);
    assert_eq!(*clock.waits.lock().unwrap(), [BACKOFF[0]]);
    {
        let log = log.lock().unwrap();
        assert_eq!(log.served.len(), 1, "one fresh helper");
        assert_eq!(log.may_install, [true]);
    }

    // The root is the same folder under the new helper's id; calls work again.
    let roots = w.place.roots();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].path, w.root);
    assert!(w.place.is_dir(&w.root));

    // The lost save was sent again once, with its bytes; nothing is held any more.
    assert_eq!(w.place.lost_saves(), 0);
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\ntwo\n");

    // The watch works on the new helper.
    fs::write(w.at("new.txt"), "x").unwrap();
    let end = Instant::now() + T;
    loop {
        let ev = fs_rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .expect("the watch event after the reconnect");
        if ev == FsEvent::Created(w.at("new.txt")) {
            break;
        }
    }
    drop(watch);
    sup.stop();
}

/// Long enough for a supervisor that starts by itself to have started, short enough to wait out.
const UNASKED: Duration = Duration::from_millis(300);

fn stalled(e: &RemoteEvent) -> bool {
    *e == RemoteEvent::StateChanged(LinkState::Stalled)
}

/// Since the drop, nothing looked for a master, started one or launched a helper.
fn assert_nothing_started(remote: &Remote, log: &Mutex<Log>, tries: usize) {
    thread::sleep(UNASKED);
    let log = log.lock().unwrap();
    assert_eq!(
        (log.master_checks, log.restarts, log.may_install.len()),
        (tries, 0, tries),
        "nothing runs before the user agrees"
    );
    assert_eq!(remote.state(), LinkState::Stalled);
}

/// The link to the newest helper drops.
fn drop_newest(log: &Mutex<Log>) {
    let served = &log.lock().unwrap().served;
    for s in &served.last().unwrap().streams {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

#[test]
fn reconnect_starts_nothing_after_a_drop_until_the_user_agrees_each_time() {
    let w = Window::new();
    let (conn, log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let clock = FakeClock::default();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
    w.lose_a_save();
    w.handle.kill();
    until(&events, stalled);
    assert_nothing_started(&w.remote, &log, 0);
    assert_eq!(w.place.lost_saves(), 1, "the lost save is kept");
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\n");

    sup.retry();
    until(&events, |e| *e == RemoteEvent::Reconnected);
    assert_eq!(w.place.lost_saves(), 0);
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\ntwo\n");

    // The next drop waits for its own answer.
    drop_newest(&log);
    until(&events, stalled);
    assert_nothing_started(&w.remote, &log, 1);
    sup.retry();
    until(&events, |e| *e == RemoteEvent::Reconnected);
    assert_eq!(clock.waits.lock().unwrap().len(), 2);
    sup.stop();
}

// ------------------------------------------------- a save lost in the drop, saved again since

/// The thread the look at the known files and the resend of lost saves run on.
const SUPERVISOR: &str = "vr-remote-supervisor";

impl Window {
    /// Saves `doc` so that its answer is lost with the link, which is gone after. `landed`: the
    /// helper wrote the file before.
    fn lose(&self, doc: &mut Document, landed: bool) {
        let file = doc.path.clone().unwrap();
        self.lose_how(doc, &file, SaveHow::Checked, landed);
    }

    /// [`lose`](Self::lose) of a save written to `file` as `how` says.
    fn lose_how(&self, doc: &mut Document, file: &Path, how: SaveHow<'_>, landed: bool) {
        if landed {
            let want = doc.buffer.text().to_string();
            self.handle.cut_answers();
            thread::scope(|s| {
                let saver = s.spawn(|| self.place.save_doc(doc, how));
                let end = Instant::now() + T;
                while fs::read_to_string(file).unwrap() != want {
                    assert!(Instant::now() < end, "the save did not land in time");
                    thread::sleep(Duration::from_millis(5));
                }
                self.handle.kill();
                let r = saver.join().unwrap();
                assert!(matches!(&r, Err(DocError::Io(_))), "{r:?}");
            });
        } else {
            self.handle.cut();
            let r = self.place.save_doc(doc, how);
            assert!(
                matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
                "{r:?}"
            );
            self.handle.kill();
        }
    }

    /// Holds the supervisor before its next request about `name` is sent.
    fn hold_supervisor_at(&self, name: &str) -> (Arc<Hold>, Opener) {
        let hold = Arc::new(Hold::default());
        let (h, target) = (hold.clone(), self.at(name));
        self.place.set_locate_hook(move |p| {
            if p == target && thread::current().name() == Some(SUPERVISOR) {
                h.wait(0);
            }
        });
        (hold.clone(), Opener(hold))
    }

    fn supervise(&self) -> (Receiver<RemoteEvent>, Arc<Mutex<Log>>, Supervisor) {
        let (conn, log) = TestConnector::new(&self.server_dir());
        let events = self.remote.events();
        let clock = Box::new(FakeClock::default());
        let sup = Supervisor::start(self.place.clone(), Box::new(conn), clock);
        (events, log, sup)
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap()
    }
}

/// The files the events call changed on the server.
fn told_changed(got: &[RemoteEvent]) -> Vec<PathBuf> {
    got.iter()
        .filter_map(|e| match e {
            RemoteEvent::FilesChanged(p) => Some(p.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The files told to have the user's own lost save, each with the sha256 told; without one when
/// the file may have it or not.
fn told_resent(got: &[RemoteEvent]) -> Vec<(PathBuf, Option<[u8; 32]>)> {
    got.iter()
        .filter_map(|e| match e {
            RemoteEvent::SavesResent(s) => Some(s.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Loses a save of `a.txt` ("one\ntwo\n") in a drop, does `meanwhile` to the server's files,
/// reconnects, and runs `then` while the look at `b.txt` still holds back the resend. The
/// events up to the end of the reconnect.
fn in_the_window(
    landed: bool,
    meanwhile: impl FnOnce(&Window),
    then: impl FnOnce(&Window, &mut Document),
) -> (Window, Vec<RemoteEvent>) {
    let w = Window::to_lose(landed);
    let (events, _log, sup) = w.supervise();
    let mut doc = w.open("a.txt");
    let _b = w.open("b.txt");
    type_at_end(&mut doc, "two\n");
    w.lose(&mut doc, landed);
    assert_eq!(w.place.lost_saves(), 1);
    meanwhile(&w);
    let (hold, _open) = w.hold_supervisor_at("b.txt");
    agree(&events, &sup);
    hold.until_held(1);
    assert_eq!(w.remote.state(), LinkState::Connected);
    then(&w, &mut doc);
    hold.open();
    let got = until(&events, |e| *e == RemoteEvent::Reconnected);
    sup.stop();
    (w, got)
}

#[test]
fn reconnect_a_save_before_the_resend_replaces_the_lost_one_unasked() {
    for landed in [true, false] {
        let (w, got) = in_the_window(
            landed,
            |_| {},
            |w, doc| {
                for line in ["three\n", "four\n", "five\n"] {
                    type_at_end(doc, line);
                    let r = w.place.save_doc(doc, SaveHow::Checked);
                    assert!(r.is_ok(), "landed {landed}, {line:?}: {r:?}");
                    assert_eq!(doc.disk_state, DiskState::InSync);
                }
            },
        );
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(w.text("a.txt"), "one\ntwo\nthree\nfour\nfive\n");
        assert_eq!(w.place.lost_saves(), 0);
    }
}

#[test]
fn reconnect_a_save_before_the_resend_still_finds_a_foreign_change() {
    for landed in [true, false] {
        // As long as what the server had: only the bytes tell.
        let theirs = if landed { "ONE\nTWO\n" } else { "ONE\n" };
        let (w, got) = in_the_window(
            landed,
            |w| fs::write(w.at("a.txt"), theirs).unwrap(),
            |w, doc| {
                assert_eq!(w.place.check_doc(doc), DiskState::ChangedOnDisk);
                doc.set_disk_state(DiskState::InSync);
                type_at_end(doc, "three\n");
                let r = w.place.save_doc(doc, SaveHow::Checked);
                assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{landed} {r:?}");
                assert_eq!(doc.disk_state, DiskState::ChangedOnDisk);
                assert!(doc.is_modified());
            },
        );
        assert_eq!(told_changed(&got), [w.at("a.txt")], "landed {landed}");
        assert_eq!(w.text("a.txt"), theirs, "landed {landed}");
        assert_eq!(w.place.lost_saves(), 0);
    }
}

/// The bytes the user last saw are that version, whoever wrote them (as for a touched file).
#[test]
fn reconnect_a_save_replaces_old_bytes_put_back_over_the_landed_one() {
    let (w, got) = in_the_window(
        true,
        |w| {
            fs::write(w.at("tmp"), "one\n").unwrap();
            fs::rename(w.at("tmp"), w.at("a.txt")).unwrap();
        },
        |w, doc| {
            type_at_end(doc, "three\n");
            w.place.save_doc(doc, SaveHow::Checked).unwrap();
        },
    );
    assert_eq!(told_changed(&got), Vec::<PathBuf>::new());
    assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n");
}

#[test]
fn reconnect_a_save_recreates_a_file_deleted_during_the_drop() {
    for landed in [true, false] {
        let (w, got) = in_the_window(
            landed,
            |w| fs::remove_file(w.at("a.txt")).unwrap(),
            |w, doc| {
                type_at_end(doc, "three\n");
                w.place.save_doc(doc, SaveHow::Checked).unwrap();
            },
        );
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n", "landed {landed}");
    }
}

/// A lost save of a file that is gone is not written: the deletion is told.
#[test]
fn reconnect_a_lost_save_does_not_recreate_a_file_deleted_during_the_drop() {
    let (w, got) = in_the_window(
        false,
        |w| fs::remove_file(w.at("a.txt")).unwrap(),
        |_, _| {},
    );
    assert_eq!(told_changed(&got), [w.at("a.txt")]);
    assert!(!w.at("a.txt").exists());
    assert_eq!(w.place.lost_saves(), 0);
}

#[test]
fn reconnect_a_check_or_save_as_before_the_resend_knows_the_landed_save() {
    let (w, got) = in_the_window(
        true,
        |_| {},
        |w, doc| {
            assert_eq!(w.place.check_doc(doc), DiskState::InSync);
            type_at_end(doc, "three\n");
            let own = w.at("a.txt");
            let seen = w.place.seen(&own).unwrap();
            let r = w.place.save_doc(doc, SaveHow::AsSeen(&own, &seen));
            assert!(r.is_ok(), "{r:?}");
        },
    );
    assert_eq!(told_changed(&got), Vec::<PathBuf>::new());
    assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n");
}

#[test]
fn reconnect_two_lost_saves_one_saved_again_and_one_sent_again() {
    let w = Window::new();
    let (events, _log, sup) = w.supervise();
    let (mut a, mut c, _b) = (w.open("a.txt"), w.open("c.txt"), w.open("b.txt"));
    type_at_end(&mut a, "two\n");
    type_at_end(&mut c, "shell\n");
    w.handle.cut();
    thread::scope(|s| {
        for doc in [&mut a, &mut c] {
            s.spawn(|| assert!(w.place.save_doc(doc, SaveHow::Checked).is_err()));
        }
    });
    w.handle.kill();
    assert_eq!(w.place.lost_saves(), 2);
    let (hold, _open) = w.hold_supervisor_at("b.txt");
    agree(&events, &sup);
    hold.until_held(1);
    type_at_end(&mut a, "three\n");
    w.place.save_doc(&mut a, SaveHow::Checked).unwrap();
    assert_eq!(w.place.lost_saves(), 1, "only the save of c.txt waits");
    hold.open();
    let got = until(&events, |e| *e == RemoteEvent::Reconnected);
    assert_eq!(told_changed(&got), Vec::<PathBuf>::new());
    assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n");
    assert_eq!(w.text("c.txt"), "sea\nshell\n");
    assert_eq!(w.place.lost_saves(), 0);
    sup.stop();
}

/// The resend is under way when the user saves again. A text taken back to what the server has
/// is the hard case: that file still is the version the lost save expects.
#[test]
fn reconnect_a_lost_save_never_lands_over_a_newer_one() {
    for (taken_back, want) in [(true, "one\n"), (false, "one\ntwo\nthree\n")] {
        let w = Window::new();
        let (events, _log, sup) = w.supervise();
        let mut doc = w.open("a.txt");
        type_at_end(&mut doc, "two\n");
        w.lose(&mut doc, false);
        let (hold, _open) = w.hold_supervisor_at("a.txt");
        agree(&events, &sup);
        hold.until_held(1);
        assert_eq!(w.place.lost_saves(), 1, "kept until its answer");
        if taken_back {
            doc.buffer.undo();
        } else {
            type_at_end(&mut doc, "three\n");
        }
        assert_eq!(doc.buffer.text().to_string(), want);
        let (tx, rx) = mpsc::channel();
        let place = w.place.clone();
        let saver = thread::spawn(move || {
            let r = place.save_doc(&mut doc, SaveHow::Checked).map(|_| ());
            let _ = tx.send(());
            r
        });
        // Time to land first, were it not to wait for the resend.
        let _ = rx.recv_timeout(UNASKED);
        hold.open();
        let r = saver.join().unwrap();
        assert!(r.is_ok(), "{want:?}: {r:?}");
        let got = until(&events, |e| *e == RemoteEvent::Reconnected);
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "{want:?}");
        assert_eq!(w.text("a.txt"), want);
        assert_eq!(w.place.lost_saves(), 0);
        sup.stop();
    }
}

#[test]
fn reconnect_a_second_drop_during_the_resend_loses_nothing() {
    for landed in [true, false] {
        let w = Window::to_lose(landed);
        let (events, log, sup) = w.supervise();
        let mut doc = w.open("a.txt");
        type_at_end(&mut doc, "two\n");
        w.lose(&mut doc, landed);
        let (hold, _open) = w.hold_supervisor_at("a.txt");
        agree(&events, &sup);
        hold.until_held(1);
        drop_newest(&log);
        until(&events, stalled);
        hold.open();
        type_at_end(&mut doc, "three\n");
        let r = w.place.save_doc(&mut doc, SaveHow::Checked);
        assert!(matches!(&r, Err(DocError::Io(_))), "{landed}: {r:?}");
        assert!(doc.is_modified());
        assert_eq!(doc.disk_state, DiskState::InSync);
        assert_eq!(w.place.lost_saves(), 1, "landed {landed}");
        let got = until(&events, |e| *e == RemoteEvent::Reconnected);
        assert_eq!(told_resent(&got), [], "the next reconnect tells");

        sup.retry();
        let got = until(&events, |e| *e == RemoteEvent::Reconnected);
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(w.text("a.txt"), "one\ntwo\n", "landed {landed}");
        w.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n");
        assert_eq!(w.place.lost_saves(), 0);
        sup.stop();
    }
}

#[test]
fn reconnect_a_save_during_the_look_at_the_known_files_is_no_foreign_change() {
    let w = Window::new();
    let (events, _log, sup) = w.supervise();
    let mut doc = w.open("c.txt");
    w.handle.kill();
    let (hold, _open) = w.hold_supervisor_at("c.txt");
    agree(&events, &sup);
    hold.until_held(1);
    type_at_end(&mut doc, "shell\n");
    w.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
    hold.open();
    let got = until(&events, |e| *e == RemoteEvent::Reconnected);
    assert_eq!(told_changed(&got), Vec::<PathBuf>::new());
    assert_eq!(w.text("c.txt"), "sea\nshell\n");
    sup.stop();
}

#[test]
fn reconnect_a_lost_save_sent_again_is_told_with_its_text() {
    for landed in [true, false] {
        let (w, got) = in_the_window(landed, |_| {}, |_, _| {});
        let sha256: [u8; 32] = Sha256::digest(b"one\ntwo\n").into();
        let told = [(w.at("a.txt"), Some(sha256))];
        assert_eq!(told_resent(&got), told, "{landed}");
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
    }
}

/// A folder the helper cannot write to until this is dropped. Root can write all the same.
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn new(dir: &Path) -> ReadOnly {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(dir.to_path_buf())
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// The folder cannot be written any more, so sending the save again says nothing about the file.
#[test]
fn reconnect_a_lost_save_that_cannot_be_sent_again_is_told_by_what_the_file_has() {
    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    for landed in [true, false] {
        let w = Window::to_lose(landed);
        let (events, _log, sup) = w.supervise();
        let mut doc = w.open("a.txt");
        type_at_end(&mut doc, "two\n");
        w.lose(&mut doc, landed);
        let locked = ReadOnly::new(&w.root);
        agree(&events, &sup);
        let got = until(&events, |e| *e == RemoteEvent::Reconnected);
        drop(locked);
        let sha256: [u8; 32] = Sha256::digest(b"one\ntwo\n").into();
        let told = [(w.at("a.txt"), landed.then_some(sha256))];
        assert_eq!(told_resent(&got), told, "landed {landed}");
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(w.place.lost_saves(), usize::from(!landed));
        type_at_end(&mut doc, "three\n");
        w.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
        assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n", "landed {landed}");
        assert_eq!(w.place.lost_saves(), 0);
        sup.stop();
    }
}

/// The text was undone: it is the last saved one, but the server has the lost save's.
#[test]
fn reconnect_a_check_of_an_undone_text_before_the_resend_tells_the_landed_save() {
    let (w, got) = in_the_window(
        true,
        |_| {},
        |w, doc| {
            doc.buffer.undo();
            assert!(!doc.is_modified());
            assert_eq!(w.place.check_doc(doc), DiskState::ChangedOnDisk);
        },
    );
    assert_eq!(told_changed(&got), Vec::<PathBuf>::new());
    assert_eq!(w.text("a.txt"), "one\ntwo\n");
}

#[test]
fn reconnect_opening_the_file_before_the_resend_lets_the_lost_save_finish() {
    for landed in [true, false] {
        let (w, got) = in_the_window(
            landed,
            |_| {},
            |w, _| {
                let mut again = w.open("a.txt");
                assert_eq!(again.buffer.text().to_string(), "one\ntwo\n", "{landed}");
                assert_eq!(w.place.lost_saves(), 0);
                assert_eq!(w.place.check_doc(&mut again), DiskState::InSync);
                type_at_end(&mut again, "three\n");
                w.place.save_doc(&mut again, SaveHow::Checked).unwrap();
            },
        );
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(w.text("a.txt"), "one\ntwo\nthree\n", "landed {landed}");
    }
}

/// The user asked for the server's version.
#[test]
fn reconnect_a_reload_before_the_resend_drops_the_lost_save() {
    for (landed, theirs) in [(true, "one\ntwo\n"), (false, "one\n")] {
        let (w, got) = in_the_window(
            landed,
            |_| {},
            |w, doc| {
                w.place.reload_doc(doc).unwrap();
                assert_eq!(doc.buffer.text().to_string(), theirs);
                assert_eq!(w.place.lost_saves(), 0, "landed {landed}");
            },
        );
        assert_eq!(told_changed(&got), Vec::<PathBuf>::new(), "landed {landed}");
        assert_eq!(told_resent(&got), [], "landed {landed}");
        assert_eq!(w.text("a.txt"), theirs);
    }
}

/// A Save As from `b.txt` onto `a.txt`, which is open too, is lost: to the document of `a.txt`
/// it is a change like any other, before and after the resend.
#[test]
fn reconnect_a_lost_save_as_is_not_the_own_save_of_the_file_it_went_to() {
    for landed in [true, false] {
        let w = Window::to_lose(landed);
        let (events, _log, sup) = w.supervise();
        let (mut a, mut b) = (w.open("a.txt"), w.open("b.txt"));
        type_at_end(&mut b, "my\n");
        let to = w.at("a.txt");
        let seen = w.place.seen(&to).unwrap();
        w.lose_how(&mut b, &to, SaveHow::AsSeen(&to, &seen), landed);
        assert_eq!(w.place.lost_saves(), 1);
        type_at_end(&mut a, "two\n");
        let refused = |a: &mut Document| {
            let r = w.place.save_doc(a, SaveHow::Checked);
            assert!(matches!(r, Err(DocError::ChangedOnDisk)), "{landed}: {r:?}");
            assert_eq!(w.text("a.txt"), "bee\nmy\n");
        };
        let (hold, _open) = w.hold_supervisor_at("b.txt");
        agree(&events, &sup);
        hold.until_held(1);
        if landed {
            assert_eq!(w.place.check_doc(&mut a), DiskState::ChangedOnDisk);
            refused(&mut a);
        }
        hold.open();
        let got = until(&events, |e| *e == RemoteEvent::Reconnected);
        assert_eq!(told_changed(&got), [to], "landed {landed}");
        assert_eq!(told_resent(&got), [], "landed {landed}");
        refused(&mut a);
        sup.stop();
    }
}

#[test]
fn reconnect_starts_nothing_when_the_window_closes_before_the_answer() {
    let w = Window::new();
    let (conn, log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.handle.kill();
    until(&events, stalled);
    w.remote.shutdown(false);
    sup.retry();
    sup.stop();
    assert_eq!(log.lock().unwrap().master_checks, 0);
    assert_eq!(w.remote.state(), LinkState::Closed);
}

#[test]
fn reconnect_into_another_install_refuses_and_sends_nothing() {
    let w = Window::new();
    let other = w.tmp.path().join("other-install");
    fs::create_dir_all(&other).unwrap();
    let (conn, log) = TestConnector::new(&other);
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.lose_a_save();
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
        "{got:?}"
    );
    assert!(!got.contains(&RemoteEvent::Reconnected));
    assert!(matches!(
        w.remote.session(),
        Err(vr_remote::error::RemoteError::Disconnected)
    ));
    // Nothing after the handshake: no root, watch, save or PTY reached the other helper.
    let mut log = log.lock().unwrap();
    assert_eq!(log.served.len(), 1, "no second try after a refusal");
    assert_eq!(log.served[0].sent_after_hello(), 0);
    drop(log);
    // The save is still held, and the file was not written.
    assert_eq!(w.place.lost_saves(), 1);
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\n");
    sup.stop();
}

#[test]
fn reconnect_as_another_uid_refuses_and_sends_nothing() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.uid_shift = 1;
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.lose_a_save();
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
        "{got:?}"
    );
    let mut log = log.lock().unwrap();
    assert_eq!(log.served.len(), 1);
    assert_eq!(log.served[0].sent_after_hello(), 0);
    drop(log);
    assert_eq!(w.place.lost_saves(), 1);
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\n");
    sup.stop();
}

#[test]
fn reconnect_to_a_replaced_root_folder_refuses_before_any_save_or_watch() {
    let w = Window::new();
    let (conn, log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    let (tx, _fs_rx) = mpsc::channel();
    let mut watch = w.place.watcher(tx).unwrap();
    watch.watch_dir(&w.root).unwrap();
    w.lose_a_save();
    // A new folder with the same path: same name, other inode.
    let old = w.tmp.path().join("w-old");
    fs::rename(&w.root, &old).unwrap();
    fs::create_dir(&w.root).unwrap();
    assert_ne!(
        fs::metadata(&old).unwrap().ino(),
        fs::metadata(&w.root).unwrap().ino()
    );
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentFolder)),
        "{got:?}"
    );
    assert!(!got.contains(&RemoteEvent::Reconnected));
    // The held save went nowhere: not into the new folder, not into the old one.
    assert!(!w.at("a.txt").exists());
    assert_eq!(fs::read(old.join("a.txt")).unwrap(), b"one\n");
    assert_eq!(w.place.lost_saves(), 1);
    let mut log = log.lock().unwrap();
    assert_eq!(log.served.len(), 1, "no second try after a refusal");
    // Only the `OpenRoot` that the fence needs went out: one short frame.
    let sent = log.served[0].sent_after_hello();
    assert!(sent > 0 && sent < 256, "{sent} bytes");
    drop(log);
    drop(watch);
    sup.stop();
}

#[test]
fn reconnect_never_sends_a_root_id_of_the_old_helper_to_the_new_one() {
    let w = Window::new();
    let dirs: Vec<PathBuf> = ["x", "a", "b"]
        .into_iter()
        .map(|n| {
            let d = w.tmp.path().join(n);
            fs::create_dir(&d).unwrap();
            fs::write(d.join("f.txt"), "same\n").unwrap();
            d
        })
        .collect();
    let x = w.place.open_root(&dirs[0]).unwrap();
    let a = w.place.open_root(&dirs[1]).unwrap();
    let b = w.place.open_root(&dirs[2]).unwrap();
    // The next helper numbers w, a, b without the gap x leaves: the id `a` has on this helper
    // is the one `b` gets on the next.
    w.place.close_root(&x);
    let to = a.join("new.txt");
    let seen = w.place.seen(&to).unwrap();
    let mut doc = w.open("a.txt");
    let (conn, _log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );

    // A delete and a save to a new file of `a` have placed their path and are held before
    // sending, like a save hashing a large buffer while the link drops and comes back.
    let hold = Arc::new(Hold::default());
    let _open = Opener(hold.clone());
    {
        let (hold, targets) = (hold.clone(), [a.join("f.txt"), to.clone()]);
        w.place.set_locate_hook(move |p| {
            if targets.iter().any(|t| t == p) {
                hold.wait(0);
            }
        });
    }
    let place = w.place.clone();
    let gone = a.join("f.txt");
    let delete = thread::spawn(move || place.delete(&[gone]));
    let place = w.place.clone();
    let save = thread::spawn(move || {
        place
            .save_doc(&mut doc, SaveHow::AsSeen(&to, &seen))
            .map(|_| ())
    });
    hold.until_held(2);
    w.handle.kill();
    agree(&events, &sup);
    until(&events, |e| *e == RemoteEvent::Reconnected);
    hold.open();
    let deleted = delete.join().unwrap();
    let saved = save.join().unwrap();

    assert_eq!(
        fs::read(b.join("f.txt")).unwrap(),
        b"same\n",
        "the delete of a/f.txt reached b"
    );
    assert!(
        !b.join("new.txt").exists(),
        "the save to a/new.txt landed in b"
    );
    // Taken under the old helper, both are refused instead of being sent to the new one.
    assert!(deleted[0].1.is_err(), "{deleted:?}");
    assert!(
        matches!(&saved, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::NotConnected),
        "{saved:?}"
    );
    assert!(a.join("f.txt").exists());
    assert!(!a.join("new.txt").exists());
    // Placed after the reconnect, the same request reaches `a`.
    let again = w.place.delete(&[a.join("f.txt")]);
    assert!(again[0].1.is_ok(), "{again:?}");
    assert!(!a.join("f.txt").exists());
    assert!(b.join("f.txt").exists());
    sup.stop();
}

#[test]
fn reconnect_drops_a_folder_whose_open_the_old_helper_answered() {
    let w = Window::new();
    let late = w.tmp.path().join("late");
    fs::create_dir(&late).unwrap();
    let (conn, _log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    // The old helper answered with its id for `late`; the reconnect runs before it is kept.
    let hold = Arc::new(Hold::default());
    let _open = Opener(hold.clone());
    {
        let (hold, target) = (hold.clone(), late.clone());
        w.place.set_locate_hook(move |p| {
            if p == target {
                hold.wait(0);
            }
        });
    }
    let place = w.place.clone();
    let dir = late.clone();
    let opened = thread::spawn(move || place.open_root(&dir));
    hold.until_held(1);
    w.handle.kill();
    agree(&events, &sup);
    until(&events, |e| *e == RemoteEvent::Reconnected);
    hold.open();
    let r = opened.join().unwrap();

    assert!(
        matches!(r, Err(vr_remote::error::RemoteError::Disconnected)),
        "{r:?}"
    );
    let real = fs::canonicalize(&late).unwrap();
    assert!(
        !w.place.roots().iter().any(|r| r.path == real),
        "a folder with an id of the old helper was kept"
    );
    // Opened again on the new helper, it is a folder of the window.
    let real = w.place.open_root(&late).unwrap();
    fs::write(real.join("f.txt"), "x\n").unwrap();
    let gone = w.place.delete(&[real.join("f.txt")]);
    assert!(gone[0].1.is_ok(), "{gone:?}");
    assert!(!real.join("f.txt").exists());
    sup.stop();
}

/// A search or file list of folder `s`, held at `step` across a reconnect, while the window opens
/// folder `w2` on the old helper: `s` has id 2 there, `w2` id 3, and the next helper numbers
/// the window's folders `w` 1, `w2` 2, so the run's old id names `w2` on the new helper.
/// Returns `w2` as the window opened it and what the run sent, once its thread has ended, with
/// the supervisor (its helper ends with it).
fn hold_a_lease_across_a_reconnect<M: Send + 'static>(
    w: &Window,
    step: LeaseStep,
    start: impl FnOnce(&Remote, &Path, mpsc::Sender<M>),
) -> (PathBuf, Vec<M>, Supervisor) {
    let s = w.tmp.path().join("s");
    let w2 = w.tmp.path().join("w2");
    for d in [&s, &w2] {
        fs::create_dir(d).unwrap();
    }
    fs::write(s.join("hay.txt"), "hay\n").unwrap();
    fs::write(w2.join("f.txt"), "needle\n").unwrap();
    let (conn, _log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    let hold = Arc::new(Hold::default());
    let _open = Opener(hold.clone());
    {
        let (hold, target) = (hold.clone(), vec![s.clone()]);
        search::add_lease_hook(move |at, folders| {
            if at == step && folders == target.as_slice() {
                hold.wait(0);
            }
        });
    }
    let (tx, rx) = mpsc::channel();
    start(&w.remote, &s, tx);
    hold.until_held(1);
    let w2 = w.place.open_root(&w2).unwrap();
    w.handle.kill();
    agree(&events, &sup);
    until(&events, |e| *e == RemoteEvent::Reconnected);
    hold.open();
    // The run's thread holds the only sender: the channel closes when it has ended.
    let end = Instant::now() + T;
    let mut got = Vec::new();
    loop {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(m) => got.push(m),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the held run did not end"),
        }
    }
    (w2, got, sup)
}

/// `w2` is still a folder of the new helper: a delete in it goes through.
fn assert_still_open(w: &Window, w2: &Path) {
    let gone = w.place.delete(&[w2.join("f.txt")]);
    assert!(
        gone[0].1.is_ok(),
        "the old run closed w2 on the new helper: {gone:?}"
    );
    assert!(!w2.join("f.txt").exists());
}

#[test]
fn reconnect_never_sends_a_search_of_the_old_helper_to_the_new_one() {
    let w = Window::new();
    let q = Query {
        pattern: "needle".into(),
        regex: false,
        case_sensitive: true,
        whole_word: false,
    };
    let (w2, got, sup) = hold_a_lease_across_a_reconnect(&w, LeaseStep::Run, |remote, s, tx| {
        remote.search(&[s.to_path_buf()], &q, Arc::new(AtomicBool::new(false)), tx);
    });
    let hits: Vec<_> = got
        .iter()
        .filter_map(|m| match m {
            SearchMsg::Batch(b) if !b.is_empty() => Some(b.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(hits.is_empty(), "w2's hits listed under s: {hits:?}");
    assert!(
        got.iter().any(|m| matches!(m, SearchMsg::Error(_))),
        "the search of a dropped session fails: {got:?}"
    );
    assert!(
        matches!(got.last(), Some(SearchMsg::Done { matches: 0, .. })),
        "{got:?}"
    );
    assert_still_open(&w, &w2);
    sup.stop();
}

#[test]
fn reconnect_never_closes_a_folder_of_the_new_helper_for_an_old_file_list() {
    let w = Window::new();
    let (w2, got, sup) = hold_a_lease_across_a_reconnect(&w, LeaseStep::Close, |remote, s, tx| {
        remote.file_list(vec![(s.to_path_buf(), "s".into())], tx);
    });
    // Listed on the old helper before the hold: the list itself is fine.
    assert!(
        got.iter().any(|m| matches!(m, IndexMsg::Ready(_))),
        "{} messages, no Ready",
        got.len()
    );
    assert_still_open(&w, &w2);
    sup.stop();
}

#[test]
fn reconnect_refuses_ui_calls_during_the_fence_and_sends_none_of_them_later() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    let hold = Arc::new(Hold::default());
    let _open = Opener(hold.clone());
    conn.hold = Some(hold.clone());
    let events = w.remote.events();
    let mut doc = w.open("a.txt");
    type_at_end(&mut doc, "two\n");
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.handle.kill();
    agree(&events, &sup);

    // The new helper holds the fence's first request unread: the fence is running.
    let fence = hold.until_held(1)[0];
    assert!(
        matches!(w.remote.state(), LinkState::Reconnecting { .. }),
        "{:?}",
        w.remote.state()
    );
    let saved = w.place.save_doc(&mut doc, SaveHow::Checked);
    assert!(
        matches!(&saved, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::NotConnected),
        "{saved:?}"
    );
    let pty = w.remote.spawn_pty(PtyRequest {
        dir: None,
        program: Program::Shell,
        env: Vec::new(),
        cols: 80,
        rows: 24,
        px_w: 0,
        px_h: 0,
    });
    assert!(
        matches!(pty, Err(vr_remote::error::RemoteError::Disconnected)),
        "{:?}",
        pty.err()
    );
    let deleted = w.place.delete(&[w.at("c.txt")]);
    assert!(deleted[0].1.is_err(), "{deleted:?}");
    assert!(w.place.create_file(&w.at("new.txt")).is_err());
    assert!(w.place.rename(&w.at("b.txt"), &w.at("bb.txt")).is_err());
    assert!(w.place.children(&w.root, &w.root, false, false).is_err());
    hold.open();

    until(&events, |e| *e == RemoteEvent::Reconnected);
    assert!(
        fence > 0 && fence < 256,
        "the held read was the fence: {fence} bytes"
    );
    // None of the refused calls was queued and sent once the link was back.
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\n");
    assert!(w.at("c.txt").exists());
    assert!(w.at("b.txt").exists());
    assert!(!w.at("new.txt").exists());
    assert!(!w.at("bb.txt").exists());
    assert_eq!(w.place.lost_saves(), 0, "a refused save is not a lost one");
    assert_eq!(log.lock().unwrap().served.len(), 1);
    // The window works again: the same save now lands.
    w.place.save_doc(&mut doc, SaveHow::Checked).unwrap();
    assert_eq!(fs::read(w.at("a.txt")).unwrap(), b"one\ntwo\n");
    sup.stop();
}

#[test]
fn reconnect_backoff_runs_three_tries_on_the_table_with_one_reinstall_then_gives_up() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.always = Some(ConnectError::Ssh {
        code: Some(1),
        tail: String::new(),
    });
    let clock = FakeClock::default();
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::GaveUp))
    );
    let tries: Vec<u32> = got
        .iter()
        .filter_map(|e| match e {
            RemoteEvent::StateChanged(LinkState::Reconnecting { n }) => Some(*n),
            _ => None,
        })
        .collect();
    assert_eq!(tries, (1..=3).collect::<Vec<u32>>());
    assert_eq!(MAX_TRIES, 3);
    let waits = clock.waits.lock().unwrap().clone();
    assert_eq!(waits, BACKOFF);
    let secs: Vec<u64> = waits.iter().map(Duration::as_secs).collect();
    assert_eq!(secs, [1, 4, 16]);
    assert_eq!(waits.iter().sum::<Duration>(), Duration::from_secs(21));
    {
        let log = log.lock().unwrap();
        assert_eq!(log.may_install.len(), 3, "exactly three tries");
        assert_eq!(
            log.may_install.iter().filter(|m| **m).count(),
            1,
            "one reinstall per cycle: {:?}",
            log.may_install
        );
        assert!(log.may_install[0]);
    }

    // Retry is the user's: a new cycle, with its own reinstall.
    sup.retry();
    let got = until(&events, is_failed);
    assert!(got.contains(&RemoteEvent::StateChanged(LinkState::Reconnecting { n: 1 })));
    let log = log.lock().unwrap();
    assert_eq!(log.may_install.len(), 6);
    assert!(log.may_install[3]);
    assert_eq!(log.may_install.iter().filter(|m| **m).count(), 2);
    drop(log);
    sup.stop();
}

#[test]
fn reconnect_retries_while_the_master_is_gone_and_launches_once_it_answers() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.masters = VecDeque::from([false, false]);
    let clock = FakeClock::default();
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    assert!(
        got.contains(&RemoteEvent::StateChanged(LinkState::Reconnecting { n: 3 })),
        "{got:?}"
    );
    let log = log.lock().unwrap();
    assert_eq!(log.master_checks, 3);
    assert_eq!(log.restarts, 0, "this connector cannot start a master");
    assert_eq!(log.may_install.len(), 1, "no launch without the master");
    drop(log);
    assert_eq!(*clock.waits.lock().unwrap(), BACKOFF);
    sup.stop();
}

#[test]
fn reconnect_gives_up_after_three_tries_when_the_master_stays_gone() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.masters = VecDeque::from([false; 4]);
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::GaveUp)),
        "{got:?}"
    );
    let log = log.lock().unwrap();
    assert_eq!(log.master_checks, MAX_TRIES);
    assert!(log.may_install.is_empty(), "no launch without a master");
    drop(log);
    sup.stop();
}

#[test]
fn reconnect_starts_a_gone_master_again_without_asking_for_a_login() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.masters = VecDeque::from([false]);
    conn.can_restart = true;
    let clock = FakeClock::default();
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    let log = log.lock().unwrap();
    assert_eq!(
        (log.master_checks, log.restarts, log.may_install.len()),
        (1, 1, 1)
    );
    drop(log);
    assert_eq!(*clock.waits.lock().unwrap(), [BACKOFF[0]]);
    sup.stop();
}

#[test]
fn reconnect_stops_the_cycle_at_once_when_the_master_restart_needs_the_user() {
    for stop in [
        LoginStop::AuthFailed,
        LoginStop::HostKeyUnknown,
        LoginStop::HostKeyChanged,
        LoginStop::KeyringLocked,
        LoginStop::NeedsInput { jump: false },
        LoginStop::NeedsInput { jump: true },
        LoginStop::Other,
    ] {
        let w = Window::new();
        let (mut conn, log) = TestConnector::new(&w.server_dir());
        conn.masters = VecDeque::from([false, false]);
        conn.can_restart = true;
        conn.restarts = VecDeque::from([Err(FailReason::Login(stop))]);
        let clock = FakeClock::default();
        let events = w.remote.events();
        let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
        w.handle.kill();
        agree(&events, &sup);

        let got = until(&events, is_failed);
        assert_eq!(
            *got.last().unwrap(),
            RemoteEvent::StateChanged(LinkState::Failed(FailReason::Login(stop))),
            "{got:?}"
        );
        {
            let log = log.lock().unwrap();
            assert_eq!(log.restarts, 1, "{stop:?}: no second restart in the cycle");
            assert!(log.may_install.is_empty(), "{stop:?}: no launch");
        }
        assert_eq!(*clock.waits.lock().unwrap(), [BACKOFF[0]], "{stop:?}");

        // Only the user's Retry starts a new cycle, from the first wait.
        sup.retry();
        let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
        assert_eq!(
            *got.last().unwrap(),
            RemoteEvent::Reconnected,
            "{stop:?}: {got:?}"
        );
        assert_eq!(log.lock().unwrap().restarts, 2, "{stop:?}");
        assert_eq!(
            *clock.waits.lock().unwrap(),
            [BACKOFF[0], BACKOFF[0]],
            "{stop:?}"
        );
        sup.stop();
    }
}

#[test]
fn reconnect_master_restart_that_keeps_failing_to_connect_gives_up_after_three_tries() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.masters = VecDeque::from([false; 4]);
    conn.can_restart = true;
    let refused = || {
        Err(FailReason::Connect(ConnectError::Ssh {
            code: Some(255),
            tail: String::new(),
        }))
    };
    conn.restarts = VecDeque::from([refused(), refused(), refused(), refused()]);
    let clock = FakeClock::default();
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(clock.clone()));
    w.handle.kill();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::GaveUp)),
        "{got:?}"
    );
    let log = log.lock().unwrap();
    assert_eq!(log.restarts, MAX_TRIES);
    assert!(log.may_install.is_empty(), "no launch without a master");
    drop(log);
    assert_eq!(*clock.waits.lock().unwrap(), BACKOFF);
    sup.stop();
}

#[test]
fn reconnect_retries_a_launch_that_found_no_master() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.fails = VecDeque::from([ConnectError::AuthNeeded, ConnectError::MasterGone]);
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.handle.kill();
    agree(&events, &sup);
    let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    assert_eq!(log.lock().unwrap().may_install.len(), 3);
    sup.stop();
}

#[test]
fn reconnect_stops_at_once_on_a_helper_of_another_version() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.always = Some(ConnectError::Proto { server: 99 });
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    w.handle.kill();
    agree(&events, &sup);
    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::Version { server: 99 }))
    );
    assert_eq!(log.lock().unwrap().may_install.len(), 1);
    sup.stop();
}

#[test]
fn reconnect_reports_lost_ptys_before_reconnected() {
    let w = Window::new();
    let (conn, _log) = TestConnector::new(&w.server_dir());
    let events = w.remote.events();
    let sup = Supervisor::start(
        w.place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    let link = w
        .remote
        .spawn_pty(PtyRequest {
            dir: None,
            program: Program::Shell,
            env: Vec::new(),
            cols: 80,
            rows: 24,
            px_w: 0,
            px_h: 0,
        })
        .unwrap();
    w.handle.kill();
    let mut got = agree(&events, &sup);
    got.extend(until(&events, |e| *e == RemoteEvent::Reconnected));
    let lost = got
        .iter()
        .position(|e| *e == RemoteEvent::PtysLost(1))
        .unwrap_or_else(|| panic!("PtysLost(1) in {got:?}"));
    let stalled = got
        .iter()
        .position(|e| *e == RemoteEvent::StateChanged(LinkState::Stalled))
        .unwrap();
    assert!(stalled < lost && lost < got.len() - 1, "{got:?}");
    assert_eq!(
        link.control.wait(T),
        Some(TermStatus::ConnectionLost),
        "the link ends, no reattach (D32)"
    );
    drop(link);
    sup.stop();
}

#[test]
fn reconnect_does_not_start_while_connected_and_stops_with_the_window() {
    let w = Window::new();
    let (mut conn, log) = TestConnector::new(&w.server_dir());
    conn.always = Some(ConnectError::Timeout(vr_remote::error::Step::Starting));
    let events = w.remote.events();
    let sup = Supervisor::start(w.place.clone(), Box::new(conn), Box::new(StretchedClock));
    thread::sleep(Duration::from_millis(50));
    assert!(
        log.lock().unwrap().may_install.is_empty(),
        "no auto-connect"
    );
    w.handle.kill();
    agree(&events, &sup);
    until(&events, |e| {
        *e == RemoteEvent::StateChanged(LinkState::Reconnecting { n: 1 })
    });
    // The window closes during the first backoff wait (1 s, stretched to 60 s): the supervisor
    // ends without waiting it out.
    let started = Instant::now();
    w.remote.shutdown(false);
    sup.stop();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert!(
        log.lock().unwrap().may_install.is_empty(),
        "no launch after the close"
    );
    assert_eq!(w.remote.state(), LinkState::Closed);
}

#[test]
fn supervisor_system_clock_waits_and_ends_early_on_stop() {
    let stop = Arc::new(Stop::default());
    let started = Instant::now();
    SystemClock.wait(Duration::from_millis(60), &stop);
    assert!(started.elapsed() >= Duration::from_millis(60));

    let s2 = stop.clone();
    let t = thread::spawn(move || {
        let started = Instant::now();
        SystemClock.wait(Duration::from_secs(60), &s2);
        started.elapsed()
    });
    thread::sleep(Duration::from_millis(50));
    stop.set();
    assert!(stop.is_set());
    assert!(
        stop.flag().load(Ordering::SeqCst),
        "the launch cancel flag follows"
    );
    assert!(t.join().unwrap() < Duration::from_secs(5));
}

// ----------------------------------------------------------- end to end through fake ssh

const FAKE_SSH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-ssh");
const TARGET: &str = "testhost";

/// Runs only when started by the fake helper script: serves the real protocol on stdio.
#[test]
fn fake_helper_entry() {
    let Some(dir) = std::env::var_os("VR_REMOTE_FAKE_INSTALL") else {
        return;
    };
    let stdin = fs::File::from(io::stdin().as_fd().try_clone_to_owned().expect("stdin"));
    let stdout = fs::File::from(io::stdout().as_fd().try_clone_to_owned().expect("stdout"));
    let opts = ServeOptions {
        install_dir: Some(PathBuf::from(dir)),
        grace: Duration::from_millis(200),
        silence: Duration::from_secs(5),
        ..Default::default()
    };
    let _ = vr_server::serve(stdin, stdout, opts);
    std::process::exit(0);
}

/// What a test's restart callback saw: the askpass token of each restart's spec, the pid of each
/// master as `start_master` reported it (before its login), and the masters that came up.
#[derive(Default)]
struct Restarts {
    tokens: Vec<String>,
    spawned: Vec<i32>,
    masters: Vec<Master>,
}

/// A fake host: `bin/ssh` is the fake ssh, `home` its `$HOME`, `state` the window's state dir.
struct Host {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    state: PathBuf,
    helper: PathBuf,
    bytes: Vec<u8>,
}

impl Host {
    fn new() -> Host {
        let tmp = tempfile::Builder::new().prefix("r21-").tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let (bin, home, state) = (root.join("bin"), root.join("home"), root.join("state"));
        for d in [&bin, &home, &state] {
            fs::create_dir(d).unwrap();
            fs::set_permissions(d, fs::Permissions::from_mode(0o700)).unwrap();
        }
        common::write_executable(&bin.join("ssh"), &fs::read_to_string(FAKE_SSH).unwrap());
        fs::write(bin.join("home"), home.as_os_str().as_encoded_bytes()).unwrap();
        fs::write(bin.join("master"), "").unwrap();
        let exe = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\necho \"run $*\" >> {logs}/exec.log\n\
             VR_REMOTE_FAKE_INSTALL=$(dirname \"$(dirname \"$0\")\") exec {exe} fake_helper_entry --exact --nocapture --test-threads=1 -q\n",
            logs = root.display(),
            exe = exe.display(),
        );
        let helper = root.join("local-vr-server");
        fs::write(&helper, script.as_bytes()).unwrap();
        Host {
            _tmp: tmp,
            root,
            bin,
            home,
            state,
            helper,
            bytes: script.into_bytes(),
        }
    }

    fn table(&self) -> Vec<CompiledBuild> {
        let (sha256, size) = (Sha256::digest(&self.bytes).into(), self.bytes.len() as u64);
        let local = if std::env::consts::ARCH == "aarch64" {
            [TRIPLES[1], TRIPLES[0]]
        } else {
            [TRIPLES[0], TRIPLES[1]]
        };
        local
            .iter()
            .map(|t| CompiledBuild {
                triple: t,
                sha256,
                size,
            })
            .collect()
    }

    fn ep(&self) -> SshEndpoint {
        SshEndpoint::new(
            self.bin.join("ssh"),
            vec![TARGET.into()],
            std::env::var_os("PATH").unwrap_or_default(),
            vec!["VR_REMOTE_FAKE_INSTALL".into()],
            self.state.clone(),
        )
    }

    fn cm(&self) -> ControlMaster {
        ControlMaster::plan(&self.state, None, false).unwrap()
    }

    fn options(&self) -> ConnectOptions {
        let mut o = ConnectOptions::new(
            InstallDir::default(),
            HelperOptions {
                exe_dir: self.root.join("nowhere"),
                cache_dir: self.root.join("nowhere"),
                download: false,
            },
        );
        o.session.ping_every = Duration::from_secs(3600);
        o.session.stall_after = Duration::from_secs(7200);
        o
    }

    fn locate(
        &self,
    ) -> impl Fn(&str, &dyn Fn(u64, u64), &AtomicBool) -> Result<HelperFile, ConnectError> + Send + 'static
    {
        let (path, first) = (self.helper.clone(), self.table()[0]);
        move |_t: &str, _p: &dyn Fn(u64, u64), _c: &AtomicBool| {
            Ok(HelperFile {
                path: path.clone(),
                sha256: first.sha256,
                size: first.size,
            })
        }
    }

    fn connect(&self) -> Remote {
        let (tx, _rx) = mpsc::channel();
        let locate = self.locate();
        connect_with(
            &self.ep(),
            &self.cm(),
            &self.options(),
            &self.table(),
            &locate,
            &tx,
            &Arc::new(AtomicBool::new(false)),
        )
        .expect("first connect")
    }

    fn connector(&self) -> SshConnector {
        SshConnector::with_builds(
            self.ep(),
            self.cm(),
            self.options(),
            self.table(),
            Box::new(self.locate()),
        )
    }

    /// Every ssh call as its argv words.
    fn calls(&self) -> Vec<Vec<OsString>> {
        fs::read_to_string(self.bin.join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| {
                l.split('\u{1f}')
                    .filter(|w| !w.is_empty())
                    .map(OsString::from)
                    .collect()
            })
            .collect()
    }

    fn helper_runs(&self) -> usize {
        fs::read_to_string(self.root.join("exec.log"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn uploads(&self) -> usize {
        self.calls()
            .iter()
            .filter(|c| {
                c.iter()
                    .any(|w| w.to_string_lossy().contains("vr-server.tmp"))
            })
            .count()
    }

    /// Ends the running helper as a dead ssh channel would.
    fn kill_helper(&self) {
        let pid: i32 = fs::read_to_string(self.bin.join("launch.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
    }

    /// No call widens ssh; every call but a headless master's is a hidden BatchMode call
    /// (SEC-R25), and a master carries `BatchMode=no` with only the login words allowed.
    fn assert_argv_rules(&self) {
        let calls = self.calls();
        assert!(!calls.is_empty());
        for call in calls {
            // `ssh -V` and `ssh -G -N` run locally and connect nowhere.
            if call.first().is_some_and(|w| w == "-V" || w == "-G") {
                continue;
            }
            let t = call.iter().position(|w| w == TARGET).expect("target");
            let own = &call[..t];
            let has = |o: &str| own.windows(2).any(|w| w[0] == "-o" && w[1] == o);
            let master = has("ControlMaster=yes");
            assert_eq!(forbidden_word(own, master), None, "{call:?}");
            let batch = if master {
                "BatchMode=no"
            } else {
                "BatchMode=yes"
            };
            assert!(has(batch), "{call:?}");
        }
    }

    /// A per-restart callback as a connection's owner gives one: each call builds a fresh spec
    /// (its own askpass token; the askpass program is the fake's `askpass` personality), records
    /// the new master's pid when `start_master` reports it and keeps the master that came up.
    fn restarter(&self, auth: MasterAuth, log: Arc<Mutex<Restarts>>) -> Box<RestartFn> {
        let askpass = self.bin.join("askpass");
        std::os::unix::fs::symlink(self.bin.join("ssh"), &askpass).unwrap();
        let (ep, cm) = (self.ep(), self.cm());
        let mut n = 0;
        Box::new(move |stop: &Stop| {
            n += 1;
            let token = format!("token-{n}");
            let spec = MasterSpec {
                auth: auth.clone(),
                connect_timeout: Duration::from_secs(5),
                env: vec![
                    ("SSH_ASKPASS".into(), askpass.clone().into()),
                    ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
                    ("VR_IDE_ASKPASS_TOKEN".into(), token.clone().into()),
                ],
            };
            log.lock().unwrap().tokens.push(token);
            let mut seen = |m: &Master| log.lock().unwrap().spawned.push(m.pid());
            let master = start_master(&ep, &cm, &spec, stop, &mut seen)?;
            log.lock().unwrap().masters.push(master);
            Ok(())
        })
    }

    /// The askpass tokens of the masters the fake started, in order (`master-env.log`).
    fn master_tokens(&self) -> Vec<String> {
        fs::read_to_string(self.bin.join("master-env.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("VR_IDE_ASKPASS_TOKEN="))
            .map(str::to_owned)
            .collect()
    }

    /// The pids of the masters the fake started, in order (`spawned.log`).
    fn master_pids(&self) -> Vec<i32> {
        fs::read_to_string(self.bin.join("spawned.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }

    /// Headless masters the fake started.
    fn masters_spawned(&self) -> usize {
        fs::read_to_string(self.bin.join("spawned.log"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// Prompts the fake askpass was asked.
    fn prompts(&self) -> Vec<String> {
        fs::read_to_string(self.bin.join("askpass.log"))
            .unwrap_or_default()
            .split("\n--\n")
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[test]
fn reconnect_through_ssh_starts_a_fresh_helper_with_the_same_argv_rules() {
    let h = Host::new();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    let remote = h.connect();
    let place = RemoteFs::new(remote.clone());
    let root = place.open_root(&w).unwrap();
    assert_eq!(h.helper_runs(), 1);
    let events = remote.events();
    let sup = Supervisor::start(
        place.clone(),
        Box::new(h.connector()),
        Box::new(FakeClock::default()),
    );
    h.kill_helper();
    agree(&events, &sup);

    let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    assert_eq!(h.helper_runs(), 2, "a fresh helper (D32)");
    assert_eq!(
        h.uploads(),
        1,
        "installed helper reused: only the first connect uploaded"
    );
    assert!(place.is_dir(&root));
    h.assert_argv_rules();
    sup.stop();
    remote.shutdown(false);
}

#[test]
fn reconnect_through_ssh_into_another_home_reinstalls_once_and_refuses() {
    let h = Host::new();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    let remote = h.connect();
    let place = RemoteFs::new(remote.clone());
    place.open_root(&w).unwrap();
    let events = remote.events();
    let sup = Supervisor::start(
        place.clone(),
        Box::new(h.connector()),
        Box::new(FakeClock::default()),
    );
    // The same target now reaches another account home: another install, another install id.
    let home2 = h.root.join("home2");
    fs::create_dir(&home2).unwrap();
    fs::set_permissions(&home2, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(home2.join("w")).unwrap();
    fs::write(h.bin.join("home"), home2.as_os_str().as_encoded_bytes()).unwrap();
    h.kill_helper();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
        "{got:?}"
    );
    assert_eq!(h.uploads(), 2, "one reinstall in the cycle");
    let left: Vec<_> = fs::read_dir(home2.join("w")).unwrap().collect();
    assert!(left.is_empty(), "zero writes in the other home's folder");
    h.assert_argv_rules();
    sup.stop();
    remote.shutdown(false);
}

#[test]
fn reconnect_through_ssh_starts_the_gone_master_again_with_no_question() {
    let h = Host::new();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    let remote = h.connect();
    let place = RemoteFs::new(remote.clone());
    let root = place.open_root(&w).unwrap();
    let events = remote.events();
    let log = Arc::new(Mutex::new(Restarts::default()));
    let conn = h
        .connector()
        .with_master(h.restarter(MasterAuth::Default, log.clone()));
    let sup = Supervisor::start(
        place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    // The master is gone, then the helper's channel drops.
    fs::remove_file(h.bin.join("master")).unwrap();
    h.kill_helper();
    agree(&events, &sup);

    let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    assert_eq!(h.masters_spawned(), 1, "one restarted master");
    assert!(h.prompts().is_empty(), "a key login asks nothing");
    assert_eq!(h.helper_runs(), 2);
    assert!(place.is_dir(&root));
    h.assert_argv_rules();
    sup.stop();
    let master = log
        .lock()
        .unwrap()
        .masters
        .pop()
        .expect("the restarted master is kept");
    let pid = master.pid();
    // `-O exit` first; a reply that misses its 2 s step on a busy machine is followed by
    // SIGTERM, which the fake obeys, so the master is never killed.
    assert_ne!(master.end(&h.ep(), &h.cm()), MasterEnd::Killed);
    let ops = fs::read_to_string(h.bin.join("ops.log")).unwrap_or_default();
    assert!(ops.starts_with("exit\n"), "-O exit first: {ops:?}");
    assert!(!common::alive(pid), "the master is gone after end");
    remote.shutdown(false);
}

#[test]
fn reconnect_through_ssh_stops_at_a_refused_password_after_one_prompt() {
    let h = Host::new();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    let remote = h.connect();
    let place = RemoteFs::new(remote.clone());
    place.open_root(&w).unwrap();
    let events = remote.events();
    let log = Arc::new(Mutex::new(Restarts::default()));
    let conn = h
        .connector()
        .with_master(h.restarter(MasterAuth::Password, log.clone()));
    let clock = FakeClock::default();
    let sup = Supervisor::start(place.clone(), Box::new(conn), Box::new(clock.clone()));
    fs::write(h.bin.join("mode"), "askpass-password").unwrap();
    fs::write(h.bin.join("secret"), "right").unwrap();
    fs::write(h.bin.join("reply"), "wrong").unwrap();
    fs::remove_file(h.bin.join("master")).unwrap();
    h.kill_helper();
    agree(&events, &sup);

    let got = until(&events, is_failed);
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::Login(LoginStop::AuthFailed))),
        "{got:?}"
    );
    assert_eq!(h.masters_spawned(), 1, "no second master in the cycle");
    let prompts = h.prompts();
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    assert!(prompts[0].ends_with("password: "), "{prompts:?}");
    assert_eq!(*clock.waits.lock().unwrap(), [BACKOFF[0]]);
    assert_eq!(h.helper_runs(), 1, "no launch without a master");
    {
        let log = log.lock().unwrap();
        assert_eq!(log.tokens.len(), 1, "one restart");
        assert_eq!(
            log.spawned,
            h.master_pids(),
            "its pid seen before the login"
        );
        assert!(log.masters.is_empty(), "a refused master is not kept");
    }
    h.assert_argv_rules();
    sup.stop();
    remote.shutdown(false);
}

/// SEC-S2-15: every restart runs with a spec of its own (a fresh askpass token) and reports its
/// own new master's pid before that master's login is awaited, so the askpass check admits the
/// new master and never the old one.
#[test]
fn reconnect_through_ssh_gives_each_master_restart_a_fresh_token_and_its_own_pid() {
    let h = Host::new();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    let remote = h.connect();
    let place = RemoteFs::new(remote.clone());
    let root = place.open_root(&w).unwrap();
    let events = remote.events();
    let log = Arc::new(Mutex::new(Restarts::default()));
    let conn = h
        .connector()
        .with_master(h.restarter(MasterAuth::Default, log.clone()));
    let sup = Supervisor::start(
        place.clone(),
        Box::new(conn),
        Box::new(FakeClock::default()),
    );
    for round in 1..=2 {
        // The master is gone, then the helper's channel drops.
        fs::remove_file(h.bin.join("master")).unwrap();
        h.kill_helper();
        agree(&events, &sup);
        let got = until(&events, |e| *e == RemoteEvent::Reconnected || is_failed(e));
        assert_eq!(
            *got.last().unwrap(),
            RemoteEvent::Reconnected,
            "round {round}: {got:?}"
        );
        assert_eq!(h.masters_spawned(), round, "one new master per drop");
    }
    assert!(place.is_dir(&root));
    sup.stop();

    let mut log = log.lock().unwrap();
    assert_eq!(
        log.tokens,
        ["token-1", "token-2"],
        "a fresh token per restart"
    );
    assert_eq!(
        log.tokens,
        h.master_tokens(),
        "each master ran with its own token"
    );
    let pids = h.master_pids();
    assert_eq!(log.spawned, pids, "each new pid reported, in order");
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[0], pids[1], "the second restart is a new master");
    let kept: Vec<i32> = log.masters.iter().map(Master::pid).collect();
    assert_eq!(kept, pids, "both masters are kept by their owner");
    // The newest first: `-O exit` names the master holding the socket.
    while let Some(master) = log.masters.pop() {
        let pid = master.pid();
        assert_ne!(master.end(&h.ep(), &h.cm()), MasterEnd::Killed);
        assert!(!common::alive(pid), "master {pid} is gone after end");
    }
    drop(log);
    h.assert_argv_rules();
    remote.shutdown(false);
}
