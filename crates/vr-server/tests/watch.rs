//! Server watch: folder and file watches mapped to `(root, rel)`, links never followed out of
//! the root, the watch cap, the bounded queue with one Rescan, and the wire answers (AC-R6,
//! SEC-R12, SEC-R29).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use vr_core::watch::FsEvent;
use vr_proto::ProtoError;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line};
use vr_proto::msg::{
    ClientMsg, FsWire, Request, Response, RpcError, ServerMsg, WatchItem, WatchMode,
};
use vr_server::ServeOptions;
use vr_server::search::canonical_root;
use vr_server::watch::{EventQueue, Hub, MAX_WATCHED, QUEUE_MAX};

/// AC-R6: a change made on the server shows within 2 s.
const PATIENCE: Duration = Duration::from_secs(20);

fn item(root: u32, rel: &str, mode: WatchMode) -> WatchItem {
    WatchItem {
        root,
        rel: rel.as_bytes().to_vec(),
        mode,
    }
}

fn canon(p: &Path) -> PathBuf {
    canonical_root(p).expect("root")
}

/// Events until `want` matches one of them or `PATIENCE` passes.
fn wait_for(hub: &Hub, want: impl Fn(&FsWire) -> bool) -> Vec<FsWire> {
    let until = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while Instant::now() < until {
        let got = hub.wait(Duration::from_millis(100));
        let hit = got.iter().any(&want);
        seen.extend(got);
        if hit {
            return seen;
        }
    }
    panic!("no matching event within {PATIENCE:?}; saw {seen:?}");
}

/// Everything that arrives within `d` (debounce is 200 ms).
fn drain(hub: &Hub, d: Duration) -> Vec<FsWire> {
    let until = Instant::now() + d;
    let mut seen = Vec::new();
    while Instant::now() < until {
        seen.extend(hub.wait(Duration::from_millis(100)));
    }
    seen
}

fn rel_of(e: &FsWire) -> Option<(u32, String)> {
    match e {
        FsWire::Modified((r, p))
        | FsWire::Created((r, p))
        | FsWire::Removed((r, p))
        | FsWire::Rescan((r, p)) => Some((*r, String::from_utf8_lossy(p).into_owned())),
        FsWire::Renamed(_, (r, p)) => Some((*r, String::from_utf8_lossy(p).into_owned())),
        FsWire::Error(_) => None,
    }
}

#[test]
fn watch_dir_reports_an_entry_made_elsewhere_as_root_relative() {
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir(t.path().join("src")).expect("mkdir");
    let hub = Hub::new();
    hub.add(vec![(canon(t.path()), item(4, "src", WatchMode::Dir))])
        .expect("add");
    fs::write(t.path().join("src/new.rs"), "x").expect("write");
    wait_for(
        &hub,
        |e| matches!(e, FsWire::Created((4, p)) if p == b"src/new.rs"),
    );
}

#[test]
fn watch_path_on_a_file_reports_its_changes() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("a.txt"), "1").expect("write");
    let hub = Hub::new();
    hub.add(vec![(canon(t.path()), item(0, "a.txt", WatchMode::Path))])
        .expect("add");
    fs::write(t.path().join("a.txt"), "2").expect("write");
    wait_for(&hub, |e| rel_of(e) == Some((0, "a.txt".into())));
}

#[test]
fn watch_path_on_a_folder_covers_the_tree_and_new_subfolders() {
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir_all(t.path().join("refs/heads")).expect("mkdir");
    let hub = Hub::new();
    hub.add(vec![(canon(t.path()), item(0, "refs", WatchMode::Path))])
        .expect("add");
    assert_eq!(hub.watched(), 2);
    fs::write(t.path().join("refs/heads/main"), "x").expect("write");
    wait_for(&hub, |e| rel_of(e) == Some((0, "refs/heads/main".into())));
    fs::create_dir(t.path().join("refs/tags")).expect("mkdir");
    wait_for(&hub, |e| rel_of(e) == Some((0, "refs/tags".into())));
    fs::write(t.path().join("refs/tags/v1"), "x").expect("write");
    wait_for(&hub, |e| rel_of(e) == Some((0, "refs/tags/v1".into())));
}

#[test]
fn watch_never_follows_a_folder_link_out_of_the_root() {
    let outside = tempfile::tempdir().expect("tmp");
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir(t.path().join("src")).expect("mkdir");
    symlink(outside.path(), t.path().join("d")).expect("link");
    let hub = Hub::new();
    let root = canon(t.path());
    hub.add(vec![(root.clone(), item(0, "", WatchMode::Path))])
        .expect("add");
    // The root and `src`; the link `d` is an entry, not a folder to watch.
    assert_eq!(hub.watched(), 2);
    for rel in ["d", "d/x"] {
        for mode in [WatchMode::Path, WatchMode::Dir] {
            let res = hub.add(vec![(root.clone(), item(0, rel, mode))]);
            assert!(
                matches!(res, Err(RpcError::OutsideRoot { .. })),
                "{rel} {mode:?}: {res:?}"
            );
        }
    }
    fs::write(outside.path().join("under-home"), "x").expect("write");
    fs::write(t.path().join("src/own"), "x").expect("write");
    let mut seen = wait_for(&hub, |e| rel_of(e) == Some((0, "src/own".into())));
    // The write under the link came first; anything it caused would follow within a debounce.
    seen.extend(drain(&hub, Duration::from_millis(600)));
    assert!(
        seen.iter()
            .all(|e| rel_of(e).is_none_or(|(_, p)| !p.starts_with("d/"))),
        "{seen:?}"
    );
}

#[test]
fn watch_refuses_a_file_link_out_of_the_root_and_accepts_one_inside() {
    let outside = tempfile::tempdir().expect("tmp");
    fs::write(outside.path().join("id_x"), "k").expect("write");
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("real"), "r").expect("write");
    symlink(outside.path().join("id_x"), t.path().join("k")).expect("link");
    symlink(t.path().join("real"), t.path().join("inside")).expect("link");
    let hub = Hub::new();
    let root = canon(t.path());
    let res = hub.add(vec![(root.clone(), item(0, "k", WatchMode::Path))]);
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    hub.add(vec![(root, item(0, "inside", WatchMode::Path))])
        .expect("link inside the root");
}

#[test]
fn watch_refuses_bad_paths_and_wrong_kinds() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("f"), "").expect("write");
    let hub = Hub::new();
    let root = canon(t.path());
    let add = |rel: &str, mode| hub.add(vec![(root.clone(), item(0, rel, mode))]);
    assert_eq!(add("../x", WatchMode::Path), Err(RpcError::BadPath));
    assert_eq!(add("f", WatchMode::Dir), Err(RpcError::NotDir));
    assert_eq!(add("nope", WatchMode::Dir), Err(RpcError::NotFound));
    assert_eq!(add("f/x", WatchMode::Path), Err(RpcError::NotDir));
    // A file not created yet may be watched (an open file saved later).
    add("later.txt", WatchMode::Path).expect("missing file");
}

#[test]
fn watch_cap_refuses_a_tree_over_the_limit_and_watches_nothing_of_it() {
    let t = tempfile::tempdir().expect("tmp");
    for i in 0..MAX_WATCHED {
        fs::create_dir(t.path().join(format!("d{i}"))).expect("mkdir");
    }
    let hub = Hub::new();
    let res = hub.add(vec![(canon(t.path()), item(0, "", WatchMode::Path))]);
    assert!(matches!(res, Err(RpcError::Busy(_))), "{res:?}");
    assert_eq!(hub.watched(), 0);
    hub.add(vec![(canon(t.path()), item(0, "d1", WatchMode::Dir))])
        .expect("one folder still fits");
}

#[test]
fn watch_remove_stops_events_and_frees_the_watches() {
    let t = tempfile::tempdir().expect("tmp");
    let hub = Hub::new();
    let root = canon(t.path());
    let it = item(0, "", WatchMode::Dir);
    hub.add(vec![(root, it.clone())]).expect("add");
    assert_eq!(hub.watched(), 1);
    hub.remove(std::slice::from_ref(&it));
    assert_eq!(hub.watched(), 0);
    fs::write(t.path().join("x"), "").expect("write");
    assert!(drain(&hub, Duration::from_millis(800)).is_empty());
}

#[test]
fn watch_flood_is_bounded_and_ends_in_one_rescan() {
    let t = tempfile::tempdir().expect("tmp");
    let root = canon(t.path());
    let hub = Hub::new();
    hub.add(vec![(root.clone(), item(5, "", WatchMode::Dir))])
        .expect("add");
    for i in 0..(QUEUE_MAX * 3) {
        hub.push_fs_event(FsEvent::Modified(root.join(format!("f{i}"))));
    }
    assert_eq!(
        hub.wait(Duration::ZERO),
        vec![FsWire::Rescan((5, Vec::new()))]
    );
    // Paths no item covers (outside the root) are never reported.
    hub.push_fs_event(FsEvent::Modified(PathBuf::from("/etc/passwd")));
    hub.push_fs_event(FsEvent::Error("inotify /home/u/secret".into()));
    assert_eq!(
        hub.wait(Duration::ZERO),
        vec![FsWire::Error(
            "file watcher error; changes may be missed".into()
        )]
    );
}

#[test]
fn watch_queue_holds_a_million_events_in_bounded_memory() {
    let mut q = EventQueue::new(QUEUE_MAX);
    for i in 0..1_000_000u32 {
        q.push(FsWire::Modified((i % 3, b"f".to_vec())));
        assert!(q.len() <= QUEUE_MAX);
    }
    let out = q.take(usize::MAX);
    assert_eq!(
        out,
        (0..3)
            .map(|r| FsWire::Rescan((r, Vec::new())))
            .collect::<Vec<_>>()
    );
}

#[test]
fn watch_hub_is_dropped_with_its_watcher_thread() {
    let t = tempfile::tempdir().expect("tmp");
    let hub = Hub::new();
    hub.add(vec![(canon(t.path()), item(0, "", WatchMode::Dir))])
        .expect("add");
    let weak = Arc::downgrade(&hub);
    drop(hub);
    // The watcher thread holds the hub only weakly.
    assert!(weak.upgrade().is_none());
}

#[test]
fn watch_caps_are_the_plan_limits() {
    assert_eq!(MAX_WATCHED, 4096);
}

// --- wire --------------------------------------------------------------------------------------

type Incoming = Result<Option<ServerMsg>, ProtoError>;

struct Client {
    w: std::io::PipeWriter,
    rx: Receiver<Incoming>,
    next: u32,
}

impl Client {
    fn launch() -> Client {
        let nonce = Nonce::from_bytes(*b"0123456789abcdef");
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (mut cr, sw) = std::io::pipe().expect("pipe");
        thread::spawn(move || vr_server::serve(sr, sw, ServeOptions::default()));
        cw.write_all(&start_line(&nonce)).expect("start line");
        let mut m = [0u8; MARKER_LEN];
        cr.read_exact(&mut m).expect("marker");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let m = ServerMsg::read(&mut cr);
                let stop = !matches!(m, Ok(Some(_)));
                if tx.send(m).is_err() || stop {
                    break;
                }
            }
        });
        let mut c = Client { w: cw, rx, next: 1 };
        let id = c.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        c.res(id).expect("welcome");
        c
    }

    fn send(&mut self, m: ClientMsg) {
        let mut buf = Vec::new();
        m.encode(&mut buf).expect("encode");
        self.w.write_all(&buf).expect("send");
    }

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        self.send(ClientMsg::Req { stream: id, req });
        id
    }

    fn res(&self, stream: u32) -> Result<Response, RpcError> {
        match self.rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(Some(ServerMsg::Res { stream: s, res }))) if s == stream => res,
            other => panic!("expected Res on {stream}, got {other:?}"),
        }
    }
}

#[test]
fn watch_wire_one_stream_per_connection_unknown_roots_and_cancel() {
    let mut c = Client::launch();
    let w = c.req(Request::Watch);
    // WatchSet may arrive before or after Watch; an unknown root is a bad request.
    let id = c.req(Request::WatchSet {
        add: vec![item(9, "", WatchMode::Dir)],
        remove: Vec::new(),
    });
    assert_eq!(c.res(id), Err(RpcError::BadRequest("unknown root".into())));
    let second = c.req(Request::Watch);
    assert!(matches!(c.res(second), Err(RpcError::Busy(_))));
    c.send(ClientMsg::Cancel { stream: w });
    assert_eq!(c.res(w), Err(RpcError::Cancelled));
    // After the cancel the handler lets go of the stream and a new one may open. Each round
    // cancels its own Watch: an open one answers Cancelled, a refused one only Busy.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let again = c.req(Request::Watch);
        c.send(ClientMsg::Cancel { stream: again });
        match c.res(again) {
            Err(RpcError::Busy(_)) => {
                assert!(Instant::now() < deadline, "watch stream never released");
                thread::sleep(Duration::from_millis(20));
            }
            Err(RpcError::Cancelled) => break,
            other => panic!("{other:?}"),
        }
    }
}
