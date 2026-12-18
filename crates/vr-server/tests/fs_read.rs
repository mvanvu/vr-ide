//! Read-side file system tests: roots, beneath-root resolution (openat2 and the component walk),
//! the symlink policy, `Browse`, `List`, `Stat`, `Hash` and `Read` (SEC-R11, SEC-R12, SEC-R13,
//! SEC-R16, SEC-R29).

use std::fs;
use std::io::{PipeWriter, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::fs::{FileType, Mode, OFlags};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use vr_proto::ProtoError;
use vr_proto::limits::MAX_FILE;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{
    ClientMsg, DirEntry, EntryKind, Event, LinkTo, Request, Response, RpcError, ServerMsg,
};
use vr_server::resolve::{Method, Open, Policy, ResolveError, resolve};
use vr_server::{End, ServeOptions};

const WAIT: Duration = Duration::from_secs(20);

type Incoming = Result<Option<ServerMsg>, ProtoError>;

// --- client harness ---------------------------------------------------------------------------

struct Client {
    w: Option<PipeWriter>,
    rx: Receiver<Incoming>,
    next: u32,
    server: Option<JoinHandle<End>>,
}

/// What one stream produced before its answer.
#[derive(Debug, Default)]
struct Got {
    events: Vec<Event>,
    data: Vec<u8>,
    data_frames: usize,
    ended: bool,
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
        let id = c.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        let (_, res) = c.collect(id);
        assert!(matches!(res, Ok(Response::Welcome { .. })), "{res:?}");
        c
    }

    fn start() -> Client {
        Client::launch(ServeOptions::default())
    }

    fn send(&mut self, m: ClientMsg) {
        let mut buf = Vec::new();
        m.encode(&mut buf).expect("encode");
        if let Some(w) = self.w.as_mut() {
            let _ = w.write_all(&buf);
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

    /// Everything stream `id` sends up to and including its answer. Frames of other streams are
    /// not expected: the tests run one request at a time.
    fn collect(&self, id: u32) -> (Got, Result<Response, RpcError>) {
        let mut got = Got::default();
        loop {
            match self.recv() {
                ServerMsg::Evt { stream, evt } if stream == id => got.events.push(evt),
                ServerMsg::Data { stream, data } if stream == id => {
                    assert!(!got.ended, "Data after End");
                    got.data_frames += 1;
                    got.data.extend_from_slice(&data);
                }
                ServerMsg::End { stream } if stream == id => got.ended = true,
                ServerMsg::Res { stream, res } if stream == id => return (got, res),
                other => panic!("unexpected frame for stream {id}: {other:?}"),
            }
        }
    }

    fn call(&mut self, req: Request) -> (Got, Result<Response, RpcError>) {
        let id = self.req(req);
        self.collect(id)
    }

    fn open_root(&mut self, path: &Path) -> (u32, Vec<u8>, u64, u64) {
        match self.call(Request::OpenRoot {
            path: path.as_os_str().as_bytes().to_vec(),
        }) {
            (
                _,
                Ok(Response::Root {
                    root,
                    real,
                    dev,
                    ino,
                }),
            ) => (root, real, dev, ino),
            other => panic!("OpenRoot {}: {other:?}", path.display()),
        }
    }

    fn list(&mut self, root: u32, rel: &str, hidden: bool, ignored: bool) -> ListResult {
        let (got, res) = self.call(Request::List {
            root,
            rel: rel.as_bytes().to_vec(),
            hidden,
            ignored,
        });
        ListResult::from(got, res)
    }

    fn read(&mut self, root: u32, rel: &str, allow_outside: bool, max: u64) -> ReadResult {
        let (got, res) = self.call(Request::Read {
            root,
            rel: rel.as_bytes().to_vec(),
            allow_outside,
            max,
        });
        ReadResult { got, res }
    }

    fn shutdown(mut self) {
        let id = self.req(Request::Shutdown);
        let (_, res) = self.collect(id);
        assert_eq!(res, Ok(Response::Ok));
        let h = self.server.take().expect("server");
        assert_eq!(h.join().expect("serve did not panic"), End::Shutdown);
        drop(self.w.take());
    }
}

struct ListResult {
    batches: usize,
    entries: Vec<DirEntry>,
    res: Result<Response, RpcError>,
}

impl ListResult {
    fn from(got: Got, res: Result<Response, RpcError>) -> ListResult {
        let mut entries = Vec::new();
        let batches = got.events.len();
        for e in got.events {
            match e {
                Event::DirBatch(b) => entries.extend(b),
                other => panic!("List sent {other:?}"),
            }
        }
        assert!(got.data.is_empty(), "List sends no Data");
        ListResult {
            batches,
            entries,
            res,
        }
    }

    fn names(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|e| String::from_utf8_lossy(&e.name).into_owned())
            .collect()
    }

    fn kind(&self, name: &str) -> EntryKind {
        self.entries
            .iter()
            .find(|e| e.name == name.as_bytes())
            .unwrap_or_else(|| panic!("{name} not listed in {:?}", self.names()))
            .kind
    }
}

struct ReadResult {
    got: Got,
    res: Result<Response, RpcError>,
}

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

fn touch(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::write(p, bytes).expect("write");
}

fn mkfifo(p: &Path) {
    rustix::fs::mknodat(
        rustix::fs::CWD,
        p,
        FileType::Fifo,
        Mode::from_raw_mode(0o600),
        0,
    )
    .expect("mkfifo");
}

/// A workspace beside a directory outside it, both in one temp dir.
struct Fixture {
    _tmp: tempfile::TempDir,
    ws: std::path::PathBuf,
    outside: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ws = tmp.path().join("ws");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&ws).expect("ws");
    fs::create_dir_all(&outside).expect("outside");
    touch(&outside.join("secret"), b"SECRET-OUTSIDE");
    Fixture {
        _tmp: tmp,
        ws,
        outside,
    }
}

// --- roots ------------------------------------------------------------------------------------

#[test]
fn fs_read_open_root_returns_the_real_path_and_dev_ino() {
    let f = fixture();
    let link = f.ws.parent().expect("parent").join("ws-link");
    symlink(&f.ws, &link).expect("symlink");
    let mut c = Client::start();
    let (a, real, dev, ino) = c.open_root(&link);
    let canon = fs::canonicalize(&f.ws).expect("canonicalize");
    assert_eq!(
        real,
        canon.as_os_str().as_bytes(),
        "real path resolves links"
    );
    let meta = fs::metadata(&f.ws).expect("meta");
    assert_eq!(
        (dev, ino),
        (meta.dev(), meta.ino()),
        "SEC-R16 root fence ids"
    );
    // A second open gets a new id; a closed id is never handed out again.
    let (b, ..) = c.open_root(&f.ws);
    assert_ne!(a, b);
    assert_eq!(c.call(Request::CloseRoot { root: a }).1, Ok(Response::Ok));
    let (got, res) = c.call(Request::Stat {
        root: a,
        rel: Vec::new(),
    });
    assert!(got.events.is_empty());
    assert!(matches!(res, Err(RpcError::BadRequest(_))), "{res:?}");
    let (d, ..) = c.open_root(&f.ws);
    assert!(d != a && d != b, "ids are not reused");
    c.shutdown();
}

#[test]
fn fs_read_root_replaced_by_a_new_dir_has_other_ids() {
    let f = fixture();
    let mut c = Client::start();
    let (_, _, dev1, ino1) = c.open_root(&f.ws);
    // Keep the old directory alive under another name so its inode cannot be reused at once.
    fs::rename(&f.ws, f.ws.with_file_name("ws-old")).expect("rename");
    fs::create_dir(&f.ws).expect("new ws");
    let (_, _, dev2, ino2) = c.open_root(&f.ws);
    assert_ne!((dev1, ino1), (dev2, ino2), "same path, other folder");
    c.shutdown();
}

#[test]
fn fs_read_open_root_refuses_missing_paths_and_files() {
    let f = fixture();
    touch(&f.ws.join("file"), b"x");
    let mut c = Client::start();
    let res = c
        .call(Request::OpenRoot {
            path: f.ws.join("missing").as_os_str().as_bytes().to_vec(),
        })
        .1;
    assert_eq!(res, Err(RpcError::NotFound));
    let res = c
        .call(Request::OpenRoot {
            path: f.ws.join("file").as_os_str().as_bytes().to_vec(),
        })
        .1;
    assert_eq!(res, Err(RpcError::NotDir));
    c.shutdown();
}

#[test]
fn fs_read_open_roots_are_capped() {
    let f = fixture();
    let mut c = Client::start();
    for _ in 0..vr_proto::limits::ROOTS_MAX {
        c.open_root(&f.ws);
    }
    let res = c
        .call(Request::OpenRoot {
            path: f.ws.as_os_str().as_bytes().to_vec(),
        })
        .1;
    assert!(matches!(res, Err(RpcError::Busy(_))), "{res:?}");
    c.shutdown();
}

#[test]
fn fs_read_unknown_root_is_a_bad_request() {
    let mut c = Client::start();
    for req in [
        Request::List {
            root: 7,
            rel: Vec::new(),
            hidden: true,
            ignored: true,
        },
        Request::Read {
            root: 7,
            rel: b"a".to_vec(),
            allow_outside: false,
            max: 10,
        },
        Request::Hash {
            root: 7,
            rel: b"a".to_vec(),
        },
        Request::CloseRoot { root: 7 },
    ] {
        let res = c.call(req).1;
        assert!(matches!(res, Err(RpcError::BadRequest(_))), "{res:?}");
    }
    c.shutdown();
}

// --- List / Browse ----------------------------------------------------------------------------

#[test]
fn fs_read_list_streams_batches_with_kinds_hidden_and_ignored() {
    let f = fixture();
    let ws = &f.ws;
    touch(&ws.join("b.txt"), b"b");
    touch(&ws.join("A.txt"), b"a");
    touch(&ws.join(".hidden"), b"h");
    touch(&ws.join(".git/HEAD"), b"ref");
    touch(&ws.join(".gitignore"), b"*.log\nbuild/\n");
    touch(&ws.join("x.log"), b"log");
    fs::create_dir(ws.join("build")).expect("build");
    fs::create_dir(ws.join("zeta")).expect("zeta");
    fs::create_dir(ws.join("Alpha")).expect("Alpha");
    touch(&ws.join("sub/f"), b"f");
    touch(&ws.join("sub/.gitignore"), b"deep.txt\n");
    touch(&ws.join("sub/deep.txt"), b"d");
    symlink("A.txt", ws.join("lfile")).expect("lfile");
    symlink("sub", ws.join("ldir")).expect("ldir");
    symlink(".", ws.join("lself")).expect("lself");
    symlink("nowhere", ws.join("lbroken")).expect("lbroken");
    symlink(&f.outside, ws.join("lout")).expect("lout");
    symlink(f.outside.join("secret"), ws.join("lsecret")).expect("lsecret");
    mkfifo(&ws.join("pipe"));

    let mut c = Client::start();
    let (root, ..) = c.open_root(ws);

    let all = c.list(root, "", true, true);
    assert_eq!(all.res, Ok(Response::Dir { truncated: false }));
    assert!(all.batches >= 1);
    assert_eq!(
        all.names(),
        [
            "Alpha",
            "build",
            "ldir",
            "lout",
            "lself",
            "sub",
            "zeta",
            ".gitignore",
            ".hidden",
            "A.txt",
            "b.txt",
            "lbroken",
            "lfile",
            "lsecret",
            "pipe",
            "x.log"
        ],
        "dirs first, then case-insensitive; .git never listed"
    );
    assert_eq!(all.kind("Alpha"), EntryKind::Dir);
    assert_eq!(all.kind("A.txt"), EntryKind::File);
    assert_eq!(all.kind("pipe"), EntryKind::Other);
    assert_eq!(all.kind("lfile"), EntryKind::Link(LinkTo::File));
    assert_eq!(all.kind("ldir"), EntryKind::Link(LinkTo::Dir));
    assert_eq!(all.kind("lself"), EntryKind::Link(LinkTo::Loop));
    assert_eq!(all.kind("lbroken"), EntryKind::Link(LinkTo::Broken));
    // A directory link that leaves the root is never expandable (SEC-R12).
    assert_eq!(all.kind("lout"), EntryKind::Link(LinkTo::Loop));
    assert_eq!(all.kind("lsecret"), EntryKind::Link(LinkTo::File));
    let ignored: Vec<_> = all
        .entries
        .iter()
        .filter(|e| e.ignored)
        .map(|e| String::from_utf8_lossy(&e.name).into_owned())
        .collect();
    assert_eq!(ignored, ["build", "x.log"]);

    let plain = c.list(root, "", false, false);
    assert_eq!(
        plain.names(),
        [
            "Alpha", "ldir", "lout", "lself", "sub", "zeta", "A.txt", "b.txt", "lbroken", "lfile",
            "lsecret", "pipe"
        ]
    );
    let sub = c.list(root, "sub", true, false);
    assert_eq!(
        sub.names(),
        [".gitignore", "f"],
        "nested .gitignore applies"
    );
    // An in-root directory link lists its target.
    let via = c.list(root, "ldir", false, true);
    assert_eq!(via.names(), ["deep.txt", "f"]);
    c.shutdown();
}

#[test]
fn fs_read_list_of_20000_entries_is_split_into_frames() {
    let f = fixture();
    let dir = f.ws.join("many");
    fs::create_dir(&dir).expect("many");
    for i in 0..20_000 {
        // Long names make the listing far larger than one frame.
        fs::write(dir.join(format!("{i:05}-{}", "n".repeat(200))), b"").expect("write");
    }
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    let l = c.list(root, "many", false, false);
    assert_eq!(l.res, Ok(Response::Dir { truncated: false }));
    assert_eq!(l.entries.len(), 20_000);
    assert!(l.batches > 10, "{} batches", l.batches);
    assert!(l.names().windows(2).all(|w| w[0] < w[1]), "sorted");
    c.shutdown();
}

#[test]
fn fs_read_list_refuses_files_and_links_out_of_the_root() {
    let f = fixture();
    touch(&f.ws.join("file"), b"x");
    symlink(&f.outside, f.ws.join("lout")).expect("lout");
    symlink("../outside", f.ws.join("lrel")).expect("lrel");
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    assert_eq!(c.list(root, "file", true, true).res, Err(RpcError::NotDir));
    assert_eq!(
        c.list(root, "missing", true, true).res,
        Err(RpcError::NotFound)
    );
    for rel in ["lout", "lrel"] {
        let l = c.list(root, rel, true, true);
        assert!(l.entries.is_empty(), "nothing outside is listed");
        assert!(
            matches!(l.res, Err(RpcError::OutsideRoot { .. })),
            "{rel}: {:?}",
            l.res
        );
    }
    c.shutdown();
}

#[test]
fn fs_read_browse_lists_names_and_kinds_of_an_absolute_dir() {
    let f = fixture();
    touch(&f.ws.join("a"), b"a");
    touch(&f.ws.join(".h"), b"h");
    fs::create_dir(f.ws.join("d")).expect("d");
    symlink("d", f.ws.join("ld")).expect("ld");
    let mut c = Client::start();
    let (got, res) = c.call(Request::Browse {
        dir: f.ws.as_os_str().as_bytes().to_vec(),
        hidden: false,
    });
    assert_eq!(res, Ok(Response::Dir { truncated: false }));
    let l = ListResult::from(got, res.clone());
    assert_eq!(l.names(), ["d", "ld", "a"]);
    assert_eq!(l.kind("ld"), EntryKind::Link(LinkTo::Dir));
    assert!(l.entries.iter().all(|e| !e.ignored));
    let (_, res) = c.call(Request::Browse {
        dir: f.ws.join("a").as_os_str().as_bytes().to_vec(),
        hidden: true,
    });
    assert_eq!(res, Err(RpcError::NotDir));
    c.shutdown();
}

// --- Stat / Hash / Read -----------------------------------------------------------------------

#[test]
fn fs_read_stat_reports_kind_and_stamp_of_the_entry_itself() {
    let f = fixture();
    touch(&f.ws.join("f"), b"12345");
    symlink("f", f.ws.join("lf")).expect("lf");
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    let stat = |c: &mut Client, rel: &str| match c
        .call(Request::Stat {
            root,
            rel: rel.as_bytes().to_vec(),
        })
        .1
    {
        Ok(Response::Stat(s)) => s,
        other => panic!("Stat {rel}: {other:?}"),
    };
    let s = stat(&mut c, "f");
    let m = fs::symlink_metadata(f.ws.join("f")).expect("meta");
    assert_eq!(s.kind, EntryKind::File);
    assert_eq!(
        (s.stamp.dev, s.stamp.ino, s.stamp.size, s.stamp.mode),
        (m.dev(), m.ino(), 5, m.mode())
    );
    assert_eq!(
        s.stamp.mtime_ns,
        i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())
    );
    let l = stat(&mut c, "lf");
    let lm = fs::symlink_metadata(f.ws.join("lf")).expect("meta");
    assert_eq!(l.kind, EntryKind::Link(LinkTo::File));
    assert_eq!(l.stamp.ino, lm.ino(), "the link's own stamp");
    assert_eq!(stat(&mut c, "").kind, EntryKind::Dir);
    let res = c
        .call(Request::Stat {
            root,
            rel: b"nope".to_vec(),
        })
        .1;
    assert_eq!(res, Err(RpcError::NotFound));
    c.shutdown();
}

#[test]
fn fs_read_read_round_trips_bytes_and_returns_a_token() {
    let f = fixture();
    let mut bytes = b"\xEF\xBB\xBFline\r\nnul\0here\r\n\xFF\xFEbad utf8\n".to_vec();
    // Several Data frames.
    bytes.extend((0..200_000u32).map(|i| (i % 251) as u8));
    touch(&f.ws.join("dir/f.bin"), &bytes);
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    let r = c.read(root, "dir/f.bin", false, MAX_FILE);
    let Ok(Response::ReadDone { token, outside }) = r.res else {
        panic!("{:?}", r.res)
    };
    assert_eq!(r.got.data, bytes, "byte-exact");
    assert!(r.got.data_frames >= 4, "{} frames", r.got.data_frames);
    assert!(r.got.ended, "End before ReadDone");
    assert!(!outside);
    assert_eq!(token.sha256, sha(&bytes));
    let m = fs::metadata(f.ws.join("dir/f.bin")).expect("meta");
    assert_eq!(
        (token.stamp.ino, token.stamp.size),
        (m.ino(), bytes.len() as u64)
    );
    // Hash gives the same token without the bytes.
    let (got, res) = c.call(Request::Hash {
        root,
        rel: b"dir/f.bin".to_vec(),
    });
    assert!(got.data.is_empty());
    assert_eq!(res, Ok(Response::Token(token)));
    // An empty file.
    touch(&f.ws.join("empty"), b"");
    let r = c.read(root, "empty", false, MAX_FILE);
    assert!(
        matches!(r.res, Ok(Response::ReadDone { .. })),
        "{:?}",
        r.res
    );
    assert!(r.got.data.is_empty() && r.got.ended);
    c.shutdown();
}

#[test]
fn fs_read_read_refuses_fifos_devices_dirs_and_large_files_fast() {
    let f = fixture();
    mkfifo(&f.ws.join("pipe"));
    symlink("/dev/zero", f.ws.join("zero")).expect("zero");
    let sparse = fs::File::create(f.ws.join("sparse")).expect("sparse");
    sparse
        .set_len(3 * 1024 * 1024 * 1024)
        .expect("3 GiB sparse");
    touch(&f.ws.join("small"), b"0123456789");
    fs::create_dir(f.ws.join("d")).expect("d");
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    let t = Instant::now();
    assert_eq!(
        c.read(root, "pipe", false, MAX_FILE).res,
        Err(RpcError::NotRegular)
    );
    assert!(matches!(
        c.read(root, "zero", false, MAX_FILE).res,
        Err(RpcError::OutsideRoot { .. })
    ));
    assert_eq!(
        c.read(root, "zero", true, MAX_FILE).res,
        Err(RpcError::NotRegular),
        "allow_outside still refuses devices"
    );
    let r = c.read(root, "sparse", false, u64::MAX);
    assert_eq!(
        r.res,
        Err(RpcError::TooLarge {
            size: 3 * 1024 * 1024 * 1024,
            max: MAX_FILE
        }),
        "the client's max is capped at 16 MiB"
    );
    assert!(r.got.data.is_empty(), "nothing sent before the size check");
    let r = c.read(root, "small", false, 4);
    assert_eq!(r.res, Err(RpcError::TooLarge { size: 10, max: 4 }));
    assert!(r.got.data.is_empty(), "nothing sent before the size check");
    assert_eq!(c.read(root, "d", false, MAX_FILE).res, Err(RpcError::IsDir));
    let res = c
        .call(Request::Hash {
            root,
            rel: b"pipe".to_vec(),
        })
        .1;
    assert_eq!(res, Err(RpcError::NotRegular));
    // A read that blocked on the FIFO or the device would never answer; the bound leaves room
    // for a loaded machine.
    assert!(t.elapsed() < WAIT / 2, "{:?}", t.elapsed());
    c.shutdown();
}

#[test]
fn fs_read_link_out_of_the_root_reads_only_with_allow_outside() {
    let f = fixture();
    symlink(f.outside.join("secret"), f.ws.join("k")).expect("k");
    symlink("../outside/secret", f.ws.join("krel")).expect("krel");
    symlink("/proc/self/root/etc/hostname", f.ws.join("p")).expect("p");
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    for rel in ["k", "krel", "p"] {
        let r = c.read(root, rel, false, MAX_FILE);
        assert!(r.got.data.is_empty(), "{rel}: no byte before the refusal");
        match r.res {
            Err(RpcError::OutsideRoot { target }) => assert!(!target.is_empty()),
            other => panic!("{rel}: {other:?}"),
        }
        let res = c
            .call(Request::Hash {
                root,
                rel: rel.as_bytes().to_vec(),
            })
            .1;
        assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    }
    let r = c.read(root, "k", false, MAX_FILE);
    assert_eq!(
        r.res,
        Err(RpcError::OutsideRoot {
            target: f.outside.join("secret").as_os_str().as_bytes().to_vec()
        }),
        "the link's target is named for the prompt"
    );
    for rel in ["k", "krel"] {
        let r = c.read(root, rel, true, MAX_FILE);
        assert_eq!(r.got.data, b"SECRET-OUTSIDE");
        assert!(
            matches!(r.res, Ok(Response::ReadDone { outside: true, .. })),
            "{rel}: {:?}",
            r.res
        );
    }
    c.shutdown();
}

#[test]
fn fs_read_parent_swapped_for_a_link_between_calls_is_refused() {
    let f = fixture();
    touch(&f.ws.join("a/f"), b"inside");
    touch(&f.outside.join("f"), b"outside");
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    assert_eq!(c.read(root, "a/f", false, MAX_FILE).got.data, b"inside");
    fs::rename(f.ws.join("a"), f.ws.join("a-old")).expect("rename");
    symlink(&f.outside, f.ws.join("a")).expect("swap");
    let r = c.read(root, "a/f", false, MAX_FILE);
    assert!(r.got.data.is_empty());
    assert!(
        matches!(r.res, Err(RpcError::OutsideRoot { .. })),
        "{:?}",
        r.res
    );
    assert!(matches!(
        c.list(root, "a", true, true).res,
        Err(RpcError::OutsideRoot { .. })
    ));
    c.shutdown();
}

#[test]
fn fs_read_cancel_ends_a_read_with_cancelled() {
    let f = fixture();
    touch(&f.ws.join("big"), &vec![7u8; MAX_FILE as usize]);
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    let id = c.req(Request::Read {
        root,
        rel: b"big".to_vec(),
        allow_outside: false,
        max: MAX_FILE,
    });
    c.send(ClientMsg::Cancel { stream: id });
    let (got, res) = c.collect(id);
    assert_eq!(res, Err(RpcError::Cancelled));
    assert!(got.data.len() < MAX_FILE as usize, "stopped early");
    // Nothing of the cancelled stream follows its answer; the connection still works.
    let res = c
        .call(Request::Stat {
            root,
            rel: b"big".to_vec(),
        })
        .1;
    assert!(matches!(res, Ok(Response::Stat(_))), "{res:?}");
    c.shutdown();
}

// --- testkit fs_prefix ------------------------------------------------------------------------

#[cfg(feature = "testkit")]
#[test]
fn fs_read_fs_prefix_puts_absolute_paths_beneath_the_prefix() {
    let f = fixture();
    let prefix = f.ws.parent().expect("parent").join("remote");
    touch(&prefix.join("home/u/proj/a.txt"), b"remote bytes");
    symlink("/etc", prefix.join("home/u/abs")).expect("abs");
    let mut c = Client::launch(ServeOptions {
        fs_prefix: Some(prefix.clone()),
        ..ServeOptions::default()
    });
    let (root, real, _, ino) = c.open_root(Path::new("/home/u/proj"));
    assert_eq!(
        real, b"/home/u/proj",
        "the client sees the path without the prefix"
    );
    assert_eq!(
        ino,
        fs::metadata(prefix.join("home/u/proj"))
            .expect("meta")
            .ino()
    );
    assert_eq!(
        c.read(root, "a.txt", false, MAX_FILE).got.data,
        b"remote bytes"
    );
    // A path that exists on this machine but not beneath the prefix.
    let res = c
        .call(Request::OpenRoot {
            path: f.ws.as_os_str().as_bytes().to_vec(),
        })
        .1;
    assert_eq!(res, Err(RpcError::NotFound));
    let res = c
        .call(Request::OpenRoot {
            path: b"/home/u/abs".to_vec(),
        })
        .1;
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    let res = c
        .call(Request::OpenRoot {
            path: b"/home/../../..".to_vec(),
        })
        .1;
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    let (got, res) = c.call(Request::Browse {
        dir: b"/home/u".to_vec(),
        hidden: true,
    });
    let l = ListResult::from(got, res);
    assert_eq!(l.names(), ["proj", "abs"]);
    assert_eq!(
        l.kind("abs"),
        EntryKind::Link(LinkTo::Broken),
        "not followed out of the prefix"
    );
    c.shutdown();
}

// --- resolution, both methods (SEC-R11) -------------------------------------------------------

fn dir_fd(p: &Path) -> rustix::fd::OwnedFd {
    rustix::fs::open(
        p,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("open dir")
}

fn ino_of(fd: impl AsFd) -> u64 {
    rustix::fs::fstat(fd).expect("fstat").st_ino
}

const METHODS: [Method; 2] = [Method::Openat2, Method::Walk];

#[test]
fn resolve_refuses_bad_relative_paths() {
    let f = fixture();
    touch(&f.ws.join("a/b"), b"x");
    let base = dir_fd(&f.ws);
    for m in METHODS {
        for rel in [
            &b"../x"[..],
            b"/etc/passwd",
            b"a/../../x",
            b"a\0b",
            b"a//b",
            b"./a",
            b"a/.",
            b"a/",
        ] {
            let r = resolve(base.as_fd(), rel, Open::Path, Policy::Beneath, m);
            assert!(
                matches!(r, Err(ResolveError::BadPath)),
                "{m:?} {:?}: {:?}",
                String::from_utf8_lossy(rel),
                r.map(|_| ())
            );
        }
    }
}

#[test]
fn resolve_stays_beneath_the_root_with_both_methods() {
    let f = fixture();
    let ws = &f.ws;
    touch(&ws.join("sub/f"), b"f");
    symlink("sub", ws.join("in")).expect("in");
    symlink("sub/../sub/f", ws.join("chain")).expect("chain");
    symlink("sub/../../outside", ws.join("esc")).expect("esc");
    symlink("../..", ws.join("sub/up")).expect("up");
    symlink("/proc/self/root/etc", ws.join("proc")).expect("proc");
    symlink(&f.outside, ws.join("abs")).expect("abs");
    symlink("loop2", ws.join("loop1")).expect("loop1");
    symlink("loop1", ws.join("loop2")).expect("loop2");
    let base = dir_fd(ws);
    let sub_ino = fs::metadata(ws.join("sub")).expect("m").ino();
    let f_ino = fs::metadata(ws.join("sub/f")).expect("m").ino();
    for m in METHODS {
        let ok = |rel: &str, open: Open| {
            resolve(base.as_fd(), rel.as_bytes(), open, Policy::Beneath, m)
                .unwrap_or_else(|e| panic!("{m:?} {rel}: {e:?}"))
        };
        assert_eq!(ino_of(ok("", Open::Dir).fd), ino_of(&base));
        assert_eq!(ino_of(ok("in", Open::Dir).fd), sub_ino);
        assert_eq!(ino_of(ok("in/f", Open::Read).fd), f_ino);
        assert_eq!(ino_of(ok("chain", Open::Read).fd), f_ino);
        let r = ok("chain", Open::PathNoFollow);
        assert_eq!(
            FileType::from_raw_mode(rustix::fs::fstat(&r.fd).expect("fstat").st_mode),
            FileType::Symlink,
            "{m:?}: the final link is not followed"
        );
        assert!(!r.outside);
        for rel in [
            "esc",
            "esc/secret",
            "sub/up/x",
            "proc",
            "proc/passwd",
            "abs/secret",
        ] {
            let r = resolve(base.as_fd(), rel.as_bytes(), Open::Read, Policy::Beneath, m);
            match r {
                Err(ResolveError::Outside { target }) => assert!(!target.is_empty()),
                other => panic!("{m:?} {rel}: {:?}", other.map(|r| r.outside)),
            }
        }
        match resolve(base.as_fd(), b"proc", Open::Path, Policy::Beneath, m) {
            Err(ResolveError::Outside { target }) => assert_eq!(target, b"/proc/self/root/etc"),
            other => panic!("{m:?}: {:?}", other.map(|r| r.outside)),
        }
        match resolve(base.as_fd(), b"loop1", Open::Read, Policy::Beneath, m) {
            Err(ResolveError::Io(e)) => {
                assert_eq!(e.raw_os_error(), Some(Errno::LOOP.raw_os_error()), "{m:?}")
            }
            other => panic!("{m:?}: {:?}", other.map(|r| r.outside)),
        }
        match resolve(base.as_fd(), b"sub/f/x", Open::Read, Policy::Beneath, m) {
            Err(ResolveError::Io(e)) => {
                assert_eq!(
                    e.raw_os_error(),
                    Some(Errno::NOTDIR.raw_os_error()),
                    "{m:?}"
                )
            }
            other => panic!("{m:?}: {:?}", other.map(|r| r.outside)),
        }
    }
}

#[test]
fn resolve_follows_out_only_when_allowed_and_marks_it() {
    let f = fixture();
    symlink(f.outside.join("secret"), f.ws.join("k")).expect("k");
    symlink("../outside/secret", f.ws.join("krel")).expect("krel");
    touch(&f.ws.join("in"), b"in");
    let base = dir_fd(&f.ws);
    let ws_abs = fs::canonicalize(&f.ws).expect("canon");
    let secret_ino = fs::metadata(f.outside.join("secret")).expect("m").ino();
    for m in [Method::Openat2, Method::Walk, Method::Auto] {
        let policy = Policy::AllowOutside {
            base_abs: ws_abs.as_os_str().as_bytes(),
            top: None,
        };
        for rel in ["k", "krel"] {
            let r = resolve(base.as_fd(), rel.as_bytes(), Open::Read, policy, m)
                .unwrap_or_else(|e| panic!("{m:?} {rel}: {e:?}"));
            assert!(r.outside, "{m:?} {rel}");
            assert_eq!(ino_of(&r.fd), secret_ino);
        }
        let r = resolve(base.as_fd(), b"in", Open::Read, policy, m).expect("in");
        assert!(!r.outside);
    }
}

#[test]
fn resolve_outside_target_names_the_link_whose_dotdot_left_the_root() {
    // R10 review: `a -> b/../..`, `b -> c`; the `..` that leaves comes from `a`'s text, so the
    // consent prompt must show `a`'s target, not the harmless inside link `b -> c` met later.
    let f = fixture();
    fs::create_dir_all(f.ws.join("c")).expect("c");
    symlink("b/../..", f.ws.join("a")).expect("a");
    symlink("c", f.ws.join("b")).expect("b");
    let base = dir_fd(&f.ws);
    for m in METHODS {
        match resolve(base.as_fd(), b"a", Open::Path, Policy::Beneath, m) {
            Err(ResolveError::Outside { target }) => {
                assert_eq!(target, b"b/../..", "{m:?}");
            }
            other => panic!("{m:?}: {other:?}"),
        }
    }
    let mut c = Client::start();
    let (root, ..) = c.open_root(&f.ws);
    assert_eq!(
        c.read(root, "a", false, MAX_FILE).res,
        Err(RpcError::OutsideRoot {
            target: b"b/../..".to_vec()
        })
    );
    c.shutdown();
}

#[cfg(feature = "testkit")]
#[test]
fn fs_read_fs_prefix_keeps_consented_outside_reads_beneath_the_prefix() {
    // R10 review: a read with `allow_outside` follows the link out of the root, but in the
    // testkit it must stay beneath `fs_prefix` (the local decoy path outside it is never read).
    let f = fixture();
    let prefix = f.ws.parent().expect("parent").join("remote");
    touch(&prefix.join("home/u/proj/a.txt"), b"remote bytes");
    // The same absolute path exists on this machine and beneath the prefix.
    let target = f.outside.join("secret");
    let rel_target = target.strip_prefix("/").expect("absolute");
    touch(&prefix.join(rel_target), b"PREFIXED");
    symlink(&target, prefix.join("home/u/proj/k")).expect("k");
    symlink("../../../..", prefix.join("home/u/proj/up")).expect("up");
    let mut c = Client::launch(ServeOptions {
        fs_prefix: Some(prefix.clone()),
        ..ServeOptions::default()
    });
    let (root, ..) = c.open_root(Path::new("/home/u/proj"));
    let r = c.read(root, "k", true, MAX_FILE);
    assert_eq!(r.got.data, b"PREFIXED", "{:?}", r.res);
    assert!(matches!(
        r.res,
        Ok(Response::ReadDone { outside: true, .. })
    ));
    // `..` above the prefix stays at its top, as `/..` does at `/`.
    let up = format!("up/{}", rel_target.display());
    let r = c.read(root, &up, true, MAX_FILE);
    assert_eq!(r.got.data, b"PREFIXED", "{:?}", r.res);
    c.shutdown();
}
