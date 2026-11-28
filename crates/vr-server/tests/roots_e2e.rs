//! Root table end to end (AC-R6, AC-R11, AC-R12, SEC-R12, SEC-R22): a root opened with
//! `OpenRoot` is the one `Search`, `FileList`, `WatchSet` and `GitRun` work in, over the wire;
//! after `CloseRoot` (or when the folder is replaced by another one) they refuse it. `PtyOpen`
//! with a root is in `tests/pty.rs` (it needs the helper binary).

use std::fs;
use std::io::{PipeWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use vr_proto::ProtoError;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{
    ClientMsg, Event, FsWire, QueryWire, Request, Response, RpcError, ServerMsg, WatchItem,
    WatchMode,
};
use vr_server::{End, ServeOptions};

const WAIT: Duration = Duration::from_secs(20);

type Incoming = Result<Option<ServerMsg>, ProtoError>;

struct Client {
    w: Option<PipeWriter>,
    rx: Receiver<Incoming>,
    next: u32,
    server: Option<JoinHandle<End>>,
}

/// What one stream sent before its answer.
#[derive(Debug, Default)]
struct Got {
    events: Vec<Event>,
    data: Vec<u8>,
}

impl Client {
    fn launch(o: ServeOptions) -> Client {
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (mut cr, sw) = std::io::pipe().expect("pipe");
        let server = thread::spawn(move || vr_server::serve(sr, sw, o));
        let nonce = Nonce::from_bytes(*b"0123456789abcdef");
        cw.write_all(&start_line(&nonce)).expect("start line");
        let mut m = [0u8; MARKER_LEN];
        cr.read_exact(&mut m).expect("marker");
        assert_eq!(m.as_slice(), start_marker(&nonce).as_slice());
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
        let mut c = Client {
            w: Some(cw),
            rx,
            next: 1,
            server: Some(server),
        };
        let (_, res) = c.call(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        assert!(matches!(res, Ok(Response::Welcome { .. })), "{res:?}");
        c
    }

    fn send(&mut self, m: ClientMsg) {
        let mut buf = Vec::new();
        m.encode(&mut buf).expect("encode");
        if let Some(w) = self.w.as_mut() {
            w.write_all(&buf).expect("send");
        }
    }

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        self.send(ClientMsg::Req { stream: id, req });
        id
    }

    fn recv(&self) -> ServerMsg {
        match self.rx.recv_timeout(WAIT) {
            Ok(Ok(Some(m))) => m,
            other => panic!("expected a server message, got {other:?}"),
        }
    }

    /// Everything stream `id` sends up to its answer; frames of other streams are skipped.
    fn collect(&self, id: u32) -> (Got, Result<Response, RpcError>) {
        let mut got = Got::default();
        loop {
            match self.recv() {
                ServerMsg::Evt { stream, evt } if stream == id => got.events.push(evt),
                ServerMsg::Data { stream, data } if stream == id => got.data.extend(data),
                ServerMsg::Res { stream, res } if stream == id => return (got, res),
                _ => {}
            }
        }
    }

    fn call(&mut self, req: Request) -> (Got, Result<Response, RpcError>) {
        let id = self.req(req);
        self.collect(id)
    }

    fn open_root(&mut self, path: &Path) -> u32 {
        match self.call(Request::OpenRoot { path: bytes(path) }) {
            (_, Ok(Response::Root { root, .. })) => root,
            other => panic!("OpenRoot {}: {other:?}", path.display()),
        }
    }

    fn search(&mut self, roots: Vec<u32>, pattern: &str) -> (Got, Result<Response, RpcError>) {
        self.call(Request::Search {
            roots,
            scope: None,
            query: QueryWire::literal(pattern),
        })
    }

    fn git(&mut self, cwd: &[u8], args: &[&str]) -> (Got, Result<Response, RpcError>) {
        self.call(Request::GitRun {
            cwd: cwd.to_vec(),
            args: args.iter().map(|a| a.as_bytes().to_vec()).collect(),
            stdin: None,
            timeout_ms: 10_000,
            max_output: 1 << 20,
        })
    }

    fn shutdown(mut self) {
        let (_, res) = self.call(Request::Shutdown);
        assert_eq!(res, Ok(Response::Ok));
        let h = self.server.take().expect("server");
        assert_eq!(h.join().expect("serve did not panic"), End::Shutdown);
        drop(self.w.take());
    }
}

fn bytes(p: &Path) -> Vec<u8> {
    p.as_os_str().as_bytes().to_vec()
}

fn git_init(dir: &Path) {
    let ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git")
        .success();
    assert!(ok);
}

/// A project with one match for `needle` and a nested git repository layout:
/// `outer/` (repository) / `proj/` (root, its own repository) with `src/a.rs` and `b.txt`.
struct Project {
    _tmp: tempfile::TempDir,
    outer: PathBuf,
    root: PathBuf,
}

fn project() -> Project {
    let tmp = tempfile::tempdir().expect("tempdir");
    let outer = fs::canonicalize(tmp.path()).expect("canon").join("outer");
    let root = outer.join("proj");
    fs::create_dir_all(root.join("src")).expect("mkdir");
    fs::write(root.join("src/a.rs"), "fn needle() {}\n").expect("write");
    fs::write(root.join("b.txt"), "no match\n").expect("write");
    git_init(&outer);
    git_init(&root);
    Project {
        _tmp: tmp,
        outer,
        root,
    }
}

fn hits(got: &Got) -> Vec<(u32, Vec<u8>, String)> {
    got.events
        .iter()
        .filter_map(|e| match e {
            Event::SearchBatch(v) => Some(v),
            _ => None,
        })
        .flatten()
        .map(|m| (m.root, m.rel.clone(), m.line_text.clone()))
        .collect()
}

fn files(got: &Got) -> Vec<(u32, Vec<u8>)> {
    let mut v: Vec<_> = got
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Files(v) => Some(v.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    v.sort();
    v
}

fn unknown_root() -> Result<Response, RpcError> {
    Err(RpcError::BadRequest("unknown root".into()))
}

#[test]
fn roots_open_root_then_search_and_file_list_run_in_it_until_close() {
    let p = project();
    let mut c = Client::launch(ServeOptions::default());
    let root = c.open_root(&p.root);
    let (got, res) = c.search(vec![root], "needle");
    assert!(
        matches!(
            res,
            Ok(Response::SearchDone {
                matches: 1,
                truncated: false,
                ..
            })
        ),
        "{res:?}"
    );
    assert_eq!(
        hits(&got),
        [(root, b"src/a.rs".to_vec(), "fn needle() {}".to_string())]
    );
    let (got, res) = c.call(Request::FileList { roots: vec![root] });
    assert_eq!(res, Ok(Response::FileListDone { truncated: false }));
    assert_eq!(
        files(&got),
        [(root, b"b.txt".to_vec()), (root, b"src/a.rs".to_vec())]
    );
    let (_, res) = c.call(Request::CloseRoot { root });
    assert_eq!(res, Ok(Response::Ok));
    assert_eq!(c.search(vec![root], "needle").1, unknown_root());
    assert_eq!(
        c.call(Request::FileList { roots: vec![root] }).1,
        unknown_root()
    );
    c.shutdown();
}

#[test]
fn roots_watch_set_on_an_open_root_streams_its_changes() {
    let p = project();
    let mut c = Client::launch(ServeOptions::default());
    let root = c.open_root(&p.root);
    let w = c.req(Request::Watch);
    let item = WatchItem {
        root,
        rel: Vec::new(),
        mode: WatchMode::Dir,
    };
    let (_, res) = c.call(Request::WatchSet {
        add: vec![item],
        remove: Vec::new(),
    });
    assert_eq!(res, Ok(Response::Ok));
    fs::write(p.root.join("new.txt"), "x").expect("write");
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        match c.recv() {
            ServerMsg::Evt {
                stream,
                evt: Event::Fs(e),
            } if stream == w => {
                let hit = matches!(
                    &e,
                    FsWire::Created((r, rel)) | FsWire::Modified((r, rel))
                        if *r == root && rel == b"new.txt"
                );
                seen.push(e);
                if hit {
                    break;
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        seen.iter()
            .any(|e| matches!(e, FsWire::Created((r, rel)) if *r == root && rel == b"new.txt")),
        "{seen:?}"
    );
    c.send(ClientMsg::Cancel { stream: w });
    assert_eq!(c.collect(w).1, Err(RpcError::Cancelled));
    let (_, res) = c.call(Request::CloseRoot { root });
    assert_eq!(res, Ok(Response::Ok));
    let (_, res) = c.call(Request::WatchSet {
        add: vec![WatchItem {
            root,
            rel: Vec::new(),
            mode: WatchMode::Dir,
        }],
        remove: Vec::new(),
    });
    assert_eq!(res, unknown_root());
    c.shutdown();
}

#[test]
fn roots_git_runs_in_an_open_root_and_its_parent_repository_only() {
    let p = project();
    let mut c = Client::launch(ServeOptions::default());
    // No root open yet: every cwd is outside.
    let (got, res) = c.git(&bytes(&p.root), &["rev-parse", "--show-toplevel"]);
    assert!(got.data.is_empty());
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");

    let src = c.open_root(&p.root.join("src"));
    // `src` is a folder of the `proj` repository: the root, and `proj` as its parent repository.
    let (got, res) = c.git(
        &bytes(&p.root.join("src")),
        &["rev-parse", "--show-toplevel"],
    );
    assert!(
        matches!(res, Ok(Response::GitDone { code: 0, .. })),
        "{res:?}"
    );
    assert_eq!(got.data, [bytes(&p.root), b"\n".to_vec()].concat());
    let (_, res) = c.git(&bytes(&p.root), &["rev-parse", "--show-toplevel"]);
    assert!(
        matches!(res, Ok(Response::GitDone { code: 0, .. })),
        "{res:?}"
    );
    // The outer repository around it is not the root's repository.
    let (got, res) = c.git(&bytes(&p.outer), &["rev-parse", "--show-toplevel"]);
    assert!(got.data.is_empty());
    assert_eq!(
        res,
        Err(RpcError::OutsideRoot {
            target: bytes(&p.outer)
        })
    );
    let (_, res) = c.call(Request::CloseRoot { root: src });
    assert_eq!(res, Ok(Response::Ok));
    let (_, res) = c.git(&bytes(&p.root), &["rev-parse", "--show-toplevel"]);
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    c.shutdown();
}

#[test]
fn roots_a_root_folder_replaced_by_another_is_not_searched() {
    // SEC-R16: search and the watcher work on the root's path; a different folder put in its
    // place after OpenRoot is not the root the user opened.
    let p = project();
    let mut c = Client::launch(ServeOptions::default());
    let root = c.open_root(&p.root);
    fs::rename(&p.root, p.outer.join("moved")).expect("rename");
    fs::create_dir_all(p.root.join("src")).expect("mkdir");
    fs::write(p.root.join("src/a.rs"), "fn needle() {}\n").expect("write");
    assert_eq!(c.search(vec![root], "needle").1, Err(RpcError::NotFound));
    assert_eq!(
        c.call(Request::FileList { roots: vec![root] }).1,
        Err(RpcError::NotFound)
    );
    c.shutdown();
}

#[test]
fn roots_a_root_folder_replaced_by_another_is_not_a_git_cwd() {
    // SEC-R16: GitRun must not run in a newcomer folder at the path of a replaced root.
    let p = project();
    let mut c = Client::launch(ServeOptions::default());
    let _root = c.open_root(&p.root);
    fs::rename(&p.root, p.outer.join("moved")).expect("rename");
    fs::create_dir_all(&p.root).expect("mkdir");
    git_init(&p.root);
    let (got, res) = c.git(&bytes(&p.root), &["rev-parse", "--show-toplevel"]);
    assert!(got.data.is_empty());
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    c.shutdown();
}

#[cfg(feature = "testkit")]
#[test]
fn roots_testkit_prefix_search_and_git_use_the_server_paths() {
    let p = project();
    let prefix = p.outer.parent().expect("parent").to_path_buf();
    let mut c = Client::launch(ServeOptions {
        fs_prefix: Some(prefix),
        ..ServeOptions::default()
    });
    let root = c.open_root(Path::new("/outer/proj"));
    let (got, res) = c.search(vec![root], "needle");
    assert!(
        matches!(res, Ok(Response::SearchDone { matches: 1, .. })),
        "{res:?}"
    );
    assert_eq!(hits(&got).len(), 1);
    let (got, res) = c.git(b"/outer/proj", &["rev-parse", "--show-toplevel"]);
    assert!(
        matches!(res, Ok(Response::GitDone { code: 0, .. })),
        "{res:?}"
    );
    assert_eq!(got.data, [bytes(&p.root), b"\n".to_vec()].concat());
    let (_, res) = c.git(b"/outer", &["rev-parse", "--show-toplevel"]);
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    c.shutdown();
}
