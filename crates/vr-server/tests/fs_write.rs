//! Write-side file system tests: the save compare-and-swap (conflict, identical bytes, torn
//! transfer, mode, cut before and after End, directory lock, duplicate save id), `Create`,
//! `Rename`, `Copy`, `Delete`, and the link policy for all of them (SEC-R12, SEC-R14, SEC-R15).

use std::fs;
use std::io::{PipeWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::fs::{FileType, FlockOperation, Mode, OFlags};
use sha2::{Digest, Sha256};
use vr_proto::ProtoError;
use vr_proto::limits::{MAX_DATA, MAX_FILE};
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{ClientMsg, Expect, Request, Response, RpcError, ServerMsg, Token};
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

impl Client {
    fn start() -> Client {
        Client::start_with(ServeOptions::default())
    }

    fn start_with(opts: ServeOptions) -> Client {
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (mut cr, sw) = std::io::pipe().expect("pipe");
        let server = thread::spawn(move || vr_server::serve(sr, sw, opts));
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
        let res = c.call(Request::Hello {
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
            let _ = w.write_all(&buf);
        }
    }

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        self.send(ClientMsg::Req { stream: id, req });
        id
    }

    /// The answer of stream `id`; these requests send no events or data.
    fn answer(&self, id: u32) -> Result<Response, RpcError> {
        match self.rx.recv_timeout(WAIT) {
            Ok(Ok(Some(ServerMsg::Res { stream, res }))) if stream == id => res,
            other => panic!("expected the answer of {id}, got {other:?}"),
        }
    }

    fn call(&mut self, req: Request) -> Result<Response, RpcError> {
        let id = self.req(req);
        self.answer(id)
    }

    fn open_root(&mut self, path: &Path) -> u32 {
        match self.call(Request::OpenRoot {
            path: path.as_os_str().as_bytes().to_vec(),
        }) {
            Ok(Response::Root { root, .. }) => root,
            other => panic!("OpenRoot {}: {other:?}", path.display()),
        }
    }

    fn token(&mut self, root: u32, rel: &str) -> Token {
        match self.call(Request::Hash {
            root,
            rel: rel.as_bytes().to_vec(),
        }) {
            Ok(Response::Token(t)) => t,
            other => panic!("Hash {rel}: {other:?}"),
        }
    }

    /// Opens a Write and sends `data` (in frames of at most 64 KiB) without End.
    fn begin_write(&mut self, w: &Save<'_>, data: &[u8]) -> u32 {
        let id = self.req(Request::Write {
            root: w.root,
            rel: w.rel.as_bytes().to_vec(),
            expect: w.expect.clone(),
            save_id: w.save_id,
            size: w.size.unwrap_or(w.bytes.len() as u64),
            sha256: w.sha.unwrap_or_else(|| sha(w.bytes)),
            new_mode: w.new_mode,
        });
        for chunk in data.chunks(MAX_DATA) {
            self.send(ClientMsg::Data {
                stream: id,
                data: chunk.to_vec(),
            });
        }
        id
    }

    fn write(&mut self, w: &Save<'_>) -> Result<Response, RpcError> {
        let id = self.begin_write(w, w.bytes);
        self.send(ClientMsg::End { stream: id });
        self.answer(id)
    }

    fn delete(&mut self, root: u32, rels: &[&str]) -> Vec<Result<(), RpcError>> {
        match self.call(Request::Delete {
            root,
            rels: rels.iter().map(|r| r.as_bytes().to_vec()).collect(),
        }) {
            Ok(Response::Deleted(r)) => r,
            other => panic!("Delete: {other:?}"),
        }
    }

    /// Closes the client side of the link without a Shutdown, as a dropped ssh channel does.
    fn cut(mut self) {
        drop(self.w.take());
        let h = self.server.take().expect("server");
        assert_eq!(
            h.join().expect("serve"),
            End::Dropped(vr_server::DropReason::Eof)
        );
    }
}

struct Save<'a> {
    root: u32,
    rel: &'a str,
    expect: Expect,
    save_id: [u8; 16],
    bytes: &'a [u8],
    /// Declared size / hash when they must differ from the bytes sent.
    size: Option<u64>,
    sha: Option<[u8; 32]>,
    new_mode: Option<u32>,
}

fn save<'a>(root: u32, rel: &'a str, expect: Expect, bytes: &'a [u8]) -> Save<'a> {
    Save {
        root,
        rel,
        expect,
        save_id: rand_id(),
        bytes,
        size: None,
        sha: None,
        new_mode: None,
    }
}

fn rand_id() -> [u8; 16] {
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .expect("urandom");
    b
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

fn mode_of(p: &Path) -> u32 {
    fs::symlink_metadata(p).expect("meta").mode() & 0o7777
}

fn ino_of(p: &Path) -> u64 {
    fs::symlink_metadata(p).expect("meta").ino()
}

/// Temp files of saves left in `dir` (recursive).
fn temps(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).expect("ls") {
        let p = e.expect("entry").path();
        if p.file_name()
            .is_some_and(|n| n.as_bytes().windows(8).any(|w| w == b".vr-tmp."))
        {
            out.push(p.clone());
        }
        if fs::symlink_metadata(&p).expect("meta").is_dir() {
            out.extend(temps(&p));
        }
    }
    out
}

/// Waits up to `WAIT` for `cond`, checking every 10 ms.
fn wait_for(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A workspace beside a directory outside it, both in one temp dir.
struct Fixture {
    _tmp: tempfile::TempDir,
    ws: PathBuf,
    outside: PathBuf,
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

// --- Write: compare-and-swap ------------------------------------------------------------------

#[test]
fn fs_write_save_replaces_the_file_through_a_rename_and_returns_its_token() {
    let fx = fixture();
    touch(&fx.ws.join("src/a.txt"), b"old");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t0 = c.token(root, "src/a.txt");
    let old_ino = ino_of(&fx.ws.join("src/a.txt"));
    // Byte-exact: NUL, CRLF, BOM and invalid UTF-8, across several Data frames.
    let mut bytes = b"\xef\xbb\xbfline\r\n\0\xff\xfe".to_vec();
    bytes.extend((0..200_000u32).map(|i| (i % 251) as u8));
    let res = c.write(&save(root, "src/a.txt", Expect::Token(t0), &bytes));
    let Ok(Response::Written { token }) = res else {
        panic!("{res:?}")
    };
    let p = fx.ws.join("src/a.txt");
    assert_eq!(fs::read(&p).expect("read"), bytes);
    assert_ne!(
        ino_of(&p),
        old_ino,
        "a new inode: written through a temp and a rename"
    );
    assert_eq!(token.sha256, sha(&bytes));
    assert_eq!(
        token,
        c.token(root, "src/a.txt"),
        "the token names the file now there"
    );
    assert!(temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_file_changed_since_the_read_is_a_conflict_and_stays_untouched() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"seen by the user");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t0 = c.token(root, "a.txt");
    touch(&p, b"changed by another program");
    let res = c.write(&save(root, "a.txt", Expect::Token(t0), b"user edit"));
    match res {
        Err(RpcError::Conflict { current: Some(st) }) => {
            assert_eq!(st.size, b"changed by another program".len() as u64);
            assert_eq!(st.ino, ino_of(&p));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&p).expect("read"), b"changed by another program");
    assert!(temps(&fx.ws).is_empty());
    // Deleted meanwhile: a conflict without a current stamp.
    fs::remove_file(&p).expect("rm");
    let res = c.write(&save(root, "a.txt", Expect::Token(t0), b"user edit"));
    assert_eq!(res, Err(RpcError::Conflict { current: None }));
    assert!(!p.exists());
}

#[test]
fn fs_write_new_stamp_with_the_same_bytes_still_saves() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"same");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t0 = c.token(root, "a.txt");
    // Rewritten with the same content: new mtime / ctime, same bytes.
    thread::sleep(Duration::from_millis(20));
    touch(&p, b"same");
    assert_ne!(c.token(root, "a.txt").stamp, t0.stamp);
    let res = c.write(&save(root, "a.txt", Expect::Token(t0), b"edited"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert_eq!(fs::read(&p).expect("read"), b"edited");
}

#[test]
fn fs_write_resent_save_after_a_lost_answer_succeeds_without_a_rewrite() {
    // SEC-R15: the first save landed but its answer was lost; the client sends it again with the
    // same (now stale) expectation, on this connection and on a new helper process.
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"v1");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t0 = c.token(root, "a.txt");
    let mut s = save(root, "a.txt", Expect::Token(t0), b"v2 from the editor");
    let first = c.write(&s);
    let Ok(Response::Written { token: t1 }) = first else {
        panic!("{first:?}")
    };
    let ino = ino_of(&p);
    let again = c.write(&s);
    assert_eq!(again, Ok(Response::Written { token: t1 }));
    assert_eq!(ino_of(&p), ino, "not written twice");
    c.cut();
    let mut c2 = Client::start();
    s.root = c2.open_root(&fx.ws);
    let replay = c2.write(&s);
    assert_eq!(replay, Ok(Response::Written { token: t1 }));
    assert_eq!(ino_of(&p), ino, "a new helper does not rewrite it either");
    assert_eq!(fs::read(&p).expect("read"), b"v2 from the editor");
}

#[test]
fn fs_write_absent_creates_the_file_with_new_mode_and_refuses_an_existing_one() {
    let fx = fixture();
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let mut s = save(root, "new.sh", Expect::Absent, b"#!/bin/sh\n");
    s.new_mode = Some(0o4755);
    assert!(matches!(c.write(&s), Ok(Response::Written { .. })));
    let p = fx.ws.join("new.sh");
    assert_eq!(fs::read(&p).expect("read"), b"#!/bin/sh\n");
    assert_eq!(mode_of(&p), 0o755, "new_mode & 0o777");
    // The same save again (lost answer): identical bytes, no conflict.
    assert!(matches!(c.write(&s), Ok(Response::Written { .. })));
    // Other bytes under a name that exists now: conflict, untouched.
    let res = c.write(&save(root, "new.sh", Expect::Absent, b"other"));
    assert!(
        matches!(res, Err(RpcError::Conflict { current: Some(_) })),
        "{res:?}"
    );
    assert_eq!(fs::read(&p).expect("read"), b"#!/bin/sh\n");
    // A dangling link with an absolute target is refused like any absolute link; nothing is made.
    symlink(fx.ws.join("nowhere"), fx.ws.join("dangling")).expect("link");
    let res = c.write(&save(root, "dangling", Expect::Absent, b"x"));
    assert!(res.is_err(), "{res:?}");
    assert!(!fx.ws.join("nowhere").exists());
    assert!(temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_keeps_the_mode_and_drops_setuid_and_setgid() {
    let fx = fixture();
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    for (before, after) in [
        (0o4755, 0o755),
        (0o2750, 0o750),
        (0o6711, 0o711),
        (0o640, 0o640),
    ] {
        let p = fx.ws.join("tool");
        touch(&p, b"old");
        fs::set_permissions(&p, fs::Permissions::from_mode(before)).expect("chmod");
        assert_eq!(mode_of(&p), before, "fixture mode");
        let t = c.token(root, "tool");
        let res = c.write(&save(root, "tool", Expect::Token(t), b"new"));
        assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
        assert_eq!(mode_of(&p), after, "{before:o}");
        fs::remove_file(&p).expect("rm");
    }
}

#[test]
fn fs_write_torn_transfer_is_thrown_away() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    // End after half the declared bytes.
    let mut short = save(root, "a.txt", Expect::Token(t), b"half");
    short.size = Some(8);
    short.sha = Some(sha(b"halfhalf"));
    assert!(matches!(c.write(&short), Err(RpcError::BadRequest(_))));
    // Every byte, but not the content the hash names.
    let mut wrong = save(root, "a.txt", Expect::Token(t), b"tampered");
    wrong.sha = Some(sha(b"intended"));
    assert!(matches!(c.write(&wrong), Err(RpcError::BadRequest(_))));
    assert_eq!(fs::read(&p).expect("read"), b"original");
    assert!(temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_over_the_file_cap_is_refused_before_any_data() {
    let fx = fixture();
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let mut s = save(root, "big", Expect::Absent, b"");
    s.size = Some(MAX_FILE + 1);
    let id = c.begin_write(&s, b"");
    assert_eq!(
        c.answer(id),
        Err(RpcError::TooLarge {
            size: MAX_FILE + 1,
            max: MAX_FILE
        })
    );
    assert!(!fx.ws.join("big").exists());
}

#[test]
fn fs_write_cut_before_end_discards_the_save_and_its_temp() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let bytes = vec![b'n'; 300_000];
    let s = save(root, "a.txt", Expect::Token(t), &bytes);
    c.begin_write(&s, &bytes[..150_000]);
    wait_for("the temp file", || temps(&fx.ws).len() == 1);
    c.cut();
    wait_for("the temp file to go", || temps(&fx.ws).is_empty());
    assert_eq!(fs::read(&p).expect("read"), b"original");
}

#[test]
fn fs_write_cut_after_end_completes_the_save() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let bytes = vec![b'n'; 300_000];
    let s = save(root, "a.txt", Expect::Token(t), &bytes);
    let id = c.begin_write(&s, &bytes);
    c.send(ClientMsg::End { stream: id });
    c.cut();
    wait_for("the save to land", || {
        fs::read(&p).is_ok_and(|b| b == bytes)
    });
    wait_for("no temp left", || temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_waits_for_the_directory_lock_of_another_save() {
    // An older helper still finishing a save after a reconnect holds the folder's flock.
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let held = rustix::fs::open(
        &fx.ws,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("dir");
    rustix::fs::flock(&held, FlockOperation::LockExclusive).expect("flock");
    let s = save(root, "a.txt", Expect::Token(t), b"new");
    let id = c.begin_write(&s, b"new");
    c.send(ClientMsg::End { stream: id });
    assert!(
        c.rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "no answer while the lock is held"
    );
    assert_eq!(fs::read(&p).expect("read"), b"original");
    rustix::fs::flock(&held, FlockOperation::Unlock).expect("unlock");
    assert!(matches!(c.answer(id), Ok(Response::Written { .. })));
    assert_eq!(fs::read(&p).expect("read"), b"new");
}

#[test]
fn fs_write_two_saves_from_one_version_one_lands_one_conflicts() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"v0");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let a = save(root, "a.txt", Expect::Token(t), b"from window A");
    let b = save(root, "a.txt", Expect::Token(t), b"from window B");
    let ia = c.begin_write(&a, a.bytes);
    let ib = c.begin_write(&b, b.bytes);
    c.send(ClientMsg::End { stream: ia });
    c.send(ClientMsg::End { stream: ib });
    let mut answers = Vec::new();
    for _ in 0..2 {
        match c.rx.recv_timeout(WAIT) {
            Ok(Ok(Some(ServerMsg::Res { stream, res }))) => answers.push((stream, res)),
            other => panic!("{other:?}"),
        }
    }
    let won: Vec<_> = answers
        .iter()
        .filter(|(_, r)| matches!(r, Ok(Response::Written { .. })))
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(won.len(), 1, "{answers:?}");
    assert!(
        answers
            .iter()
            .any(|(_, r)| matches!(r, Err(RpcError::Conflict { current: Some(_) }))),
        "{answers:?}"
    );
    let want: &[u8] = if won == [ia] { a.bytes } else { b.bytes };
    assert_eq!(fs::read(&p).expect("read"), want);
    assert!(temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_duplicate_save_id_while_the_first_runs_is_busy() {
    let fx = fixture();
    touch(&fx.ws.join("a.txt"), b"v0");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let bytes = vec![b'x'; 100_000];
    let s = save(root, "a.txt", Expect::Token(t), &bytes);
    let first = c.begin_write(&s, &bytes[..50_000]);
    wait_for("the first save to start", || temps(&fx.ws).len() == 1);
    let second = c.begin_write(&s, b"");
    assert_eq!(
        c.answer(second),
        Err(RpcError::Busy("this save is already running".into()))
    );
    for chunk in bytes[50_000..].chunks(MAX_DATA) {
        c.send(ClientMsg::Data {
            stream: first,
            data: chunk.to_vec(),
        });
    }
    c.send(ClientMsg::End { stream: first });
    assert!(matches!(c.answer(first), Ok(Response::Written { .. })));
}

#[test]
fn fs_write_refuses_dirs_fifos_missing_parents_and_the_root() {
    let fx = fixture();
    fs::create_dir_all(fx.ws.join("dir")).expect("dir");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        fx.ws.join("fifo"),
        FileType::Fifo,
        Mode::from_raw_mode(0o600),
        0,
    )
    .expect("mkfifo");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let started = Instant::now();
    for (rel, want) in [
        ("dir", RpcError::IsDir),
        ("fifo", RpcError::NotRegular),
        ("missing/a.txt", RpcError::NotFound),
    ] {
        assert_eq!(
            c.write(&save(root, rel, Expect::Absent, b"x")),
            Err(want),
            "{rel}"
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a FIFO never blocks"
    );
    let res = c.call(Request::Write {
        root,
        rel: Vec::new(),
        expect: Expect::Absent,
        save_id: rand_id(),
        size: 0,
        sha256: sha(b""),
        new_mode: None,
    });
    assert!(res.is_err(), "the root itself is never written: {res:?}");
    assert!(temps(&fx.ws).is_empty());
}

// --- links (SEC-R12) --------------------------------------------------------------------------

#[test]
fn fs_write_links_out_of_the_root_are_never_written_through() {
    let fx = fixture();
    symlink(fx.outside.join("secret"), fx.ws.join("k")).expect("k");
    symlink(&fx.outside, fx.ws.join("d")).expect("d");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let outside_root = |r: Result<Response, RpcError>| {
        assert!(matches!(r, Err(RpcError::OutsideRoot { .. })), "{r:?}");
    };
    outside_root(c.write(&save(root, "k", Expect::Absent, b"pwned")));
    outside_root(c.write(&save(root, "d/secret", Expect::Absent, b"pwned")));
    outside_root(c.write(&save(root, "d/new", Expect::Absent, b"pwned")));
    outside_root(c.call(Request::Create {
        root,
        rel: b"d/made".to_vec(),
        dir: false,
    }));
    outside_root(c.call(Request::Create {
        root,
        rel: b"d/sub/made".to_vec(),
        dir: true,
    }));
    touch(&fx.ws.join("mine"), b"mine");
    outside_root(c.call(Request::Rename {
        root,
        from: b"mine".to_vec(),
        to_root: root,
        to: b"d/mine".to_vec(),
    }));
    outside_root(c.call(Request::Rename {
        root,
        from: b"d/secret".to_vec(),
        to_root: root,
        to: b"stolen".to_vec(),
    }));
    outside_root(c.call(Request::Copy {
        root,
        from: b"mine".to_vec(),
        to_root: root,
        to: b"d/mine".to_vec(),
    }));
    let del = c.delete(root, &["d/secret"]);
    assert!(
        matches!(del[0], Err(RpcError::OutsideRoot { .. })),
        "{del:?}"
    );
    assert_eq!(
        fs::read(fx.outside.join("secret")).expect("read"),
        b"SECRET-OUTSIDE"
    );
    let names: Vec<_> = fs::read_dir(&fx.outside)
        .expect("ls")
        .map(|e| e.expect("e").file_name())
        .collect();
    assert_eq!(names, ["secret"], "nothing made outside");
    // The links themselves can go; their targets stay.
    assert_eq!(c.delete(root, &["k", "d"]), vec![Ok(()), Ok(())]);
    assert!(fs::symlink_metadata(fx.ws.join("k")).is_err());
    assert_eq!(
        fs::read(fx.outside.join("secret")).expect("read"),
        b"SECRET-OUTSIDE"
    );
    assert!(temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_save_through_a_link_inside_the_root_writes_the_file_it_names() {
    let fx = fixture();
    touch(&fx.ws.join("real/a.txt"), b"old");
    symlink("real/a.txt", fx.ws.join("l")).expect("l");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "l");
    let res = c.write(&save(root, "l", Expect::Token(t), b"new"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert_eq!(fs::read(fx.ws.join("real/a.txt")).expect("read"), b"new");
    assert!(
        fs::symlink_metadata(fx.ws.join("l"))
            .expect("l")
            .file_type()
            .is_symlink(),
        "the link stays a link"
    );
    assert!(temps(&fx.ws).is_empty());
}

// --- Create, Rename, Copy, Delete -------------------------------------------------------------

#[test]
fn fs_write_create_makes_parents_and_never_replaces() {
    let fx = fixture();
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let create = |c: &mut Client, rel: &str, dir: bool| {
        c.call(Request::Create {
            root,
            rel: rel.as_bytes().to_vec(),
            dir,
        })
    };
    assert_eq!(create(&mut c, "a/b/new.rs", false), Ok(Response::Ok));
    assert_eq!(fs::read(fx.ws.join("a/b/new.rs")).expect("read"), b"");
    assert_eq!(create(&mut c, "x/y/z", true), Ok(Response::Ok));
    assert!(fx.ws.join("x/y/z").is_dir());
    touch(&fx.ws.join("a/b/new.rs"), b"content");
    assert_eq!(create(&mut c, "a/b/new.rs", false), Err(RpcError::Exists));
    assert_eq!(create(&mut c, "a/b/new.rs", true), Err(RpcError::Exists));
    assert_eq!(
        fs::read(fx.ws.join("a/b/new.rs")).expect("read"),
        b"content"
    );
    symlink(fx.outside.join("made"), fx.ws.join("dangling")).expect("link");
    assert_eq!(create(&mut c, "dangling", false), Err(RpcError::Exists));
    assert!(!fx.outside.join("made").exists());
    assert_eq!(create(&mut c, "a/b/new.rs/c", false), Err(RpcError::NotDir));
    assert_eq!(create(&mut c, "", true), Err(RpcError::BadPath));
}

#[test]
fn fs_write_rename_moves_entries_and_never_replaces() {
    let fx = fixture();
    touch(&fx.ws.join("a.txt"), b"a");
    touch(&fx.ws.join("b.txt"), b"b");
    touch(&fx.ws.join("dir/inner"), b"i");
    symlink("a.txt", fx.ws.join("l")).expect("l");
    let other = fx.ws.join("other");
    fs::create_dir_all(&other).expect("other");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let root2 = c.open_root(&other);
    let rename = |c: &mut Client, from: &str, to_root: u32, to: &str| {
        c.call(Request::Rename {
            root,
            from: from.as_bytes().to_vec(),
            to_root,
            to: to.as_bytes().to_vec(),
        })
    };
    assert_eq!(
        rename(&mut c, "a.txt", root, "b.txt"),
        Err(RpcError::Exists)
    );
    assert_eq!(fs::read(fx.ws.join("b.txt")).expect("read"), b"b");
    assert_eq!(rename(&mut c, "a.txt", root, "a.txt"), Ok(Response::Ok));
    assert_eq!(rename(&mut c, "a.txt", root, "dir/a.txt"), Ok(Response::Ok));
    assert_eq!(fs::read(fx.ws.join("dir/a.txt")).expect("read"), b"a");
    assert_eq!(rename(&mut c, "l", root, "l2"), Ok(Response::Ok));
    assert_eq!(
        fs::read_link(fx.ws.join("l2")).expect("link"),
        Path::new("a.txt"),
        "a link is moved as the link"
    );
    assert_eq!(rename(&mut c, "dir", root, "moved"), Ok(Response::Ok));
    assert_eq!(fs::read(fx.ws.join("moved/inner")).expect("read"), b"i");
    assert_eq!(rename(&mut c, "b.txt", root2, "b.txt"), Ok(Response::Ok));
    assert_eq!(fs::read(other.join("b.txt")).expect("read"), b"b");
    assert!(matches!(
        rename(&mut c, "moved", root, "moved/sub/x"),
        Err(RpcError::BadRequest(_)) | Err(RpcError::NotFound)
    ));
    fs::create_dir_all(fx.ws.join("moved/sub")).expect("sub");
    assert!(matches!(
        rename(&mut c, "moved", root, "moved/sub/x"),
        Err(RpcError::BadRequest(_))
    ));
    assert_eq!(
        rename(&mut c, "missing", root, "x"),
        Err(RpcError::NotFound)
    );
    assert_eq!(rename(&mut c, "", root, "x"), Err(RpcError::BadPath));
}

#[test]
fn fs_write_copy_is_recursive_keeps_links_and_never_overwrites() {
    let fx = fixture();
    touch(&fx.ws.join("tree/a.txt"), b"a");
    touch(&fx.ws.join("tree/sub/b.bin"), &[0u8, 1, 2, 255]);
    fs::set_permissions(
        fx.ws.join("tree/sub/b.bin"),
        fs::Permissions::from_mode(0o4750),
    )
    .expect("chmod");
    symlink(&fx.outside, fx.ws.join("tree/out")).expect("out");
    symlink("a.txt", fx.ws.join("tree/rel")).expect("rel");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let copy = |c: &mut Client, from: &str, to: &str| {
        c.call(Request::Copy {
            root,
            from: from.as_bytes().to_vec(),
            to_root: root,
            to: to.as_bytes().to_vec(),
        })
    };
    assert_eq!(copy(&mut c, "tree", "copy"), Ok(Response::Ok));
    assert_eq!(fs::read(fx.ws.join("copy/a.txt")).expect("read"), b"a");
    assert_eq!(
        fs::read(fx.ws.join("copy/sub/b.bin")).expect("read"),
        [0u8, 1, 2, 255]
    );
    assert_eq!(
        mode_of(&fx.ws.join("copy/sub/b.bin")),
        0o750,
        "setuid dropped"
    );
    assert_eq!(
        fs::read_link(fx.ws.join("copy/out")).expect("link"),
        fx.outside
    );
    assert_eq!(
        fs::read_link(fx.ws.join("copy/rel")).expect("link"),
        Path::new("a.txt")
    );
    let names: Vec<_> = fs::read_dir(&fx.outside).expect("ls").collect();
    assert_eq!(names.len(), 1, "the link was not followed");
    // Never overwrites a file or merges into a folder.
    touch(&fx.ws.join("dest.txt"), b"keep");
    assert_eq!(
        copy(&mut c, "tree/a.txt", "dest.txt"),
        Err(RpcError::Exists)
    );
    assert_eq!(fs::read(fx.ws.join("dest.txt")).expect("read"), b"keep");
    assert_eq!(copy(&mut c, "tree", "copy"), Err(RpcError::Exists));
    assert!(matches!(
        copy(&mut c, "tree", "tree/sub/again"),
        Err(RpcError::BadRequest(_))
    ));
    assert!(!fx.ws.join("tree/sub/again").exists());
    rustix::fs::mknodat(
        rustix::fs::CWD,
        fx.ws.join("fifo"),
        FileType::Fifo,
        Mode::from_raw_mode(0o600),
        0,
    )
    .expect("mkfifo");
    assert_eq!(copy(&mut c, "fifo", "fifo2"), Err(RpcError::NotRegular));
    assert_eq!(copy(&mut c, "missing", "x"), Err(RpcError::NotFound));
}

#[test]
fn fs_write_delete_is_permanent_recursive_and_per_item() {
    let fx = fixture();
    touch(&fx.ws.join("tree/a.txt"), b"a");
    touch(&fx.ws.join("tree/sub/deep/b.txt"), b"b");
    // A link to a folder outside, deep inside the deleted tree: only the link goes.
    symlink(&fx.outside, fx.ws.join("tree/sub/out")).expect("out");
    touch(&fx.ws.join("file.txt"), b"f");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let res = c.delete(root, &["tree", "missing", "file.txt", ""]);
    assert_eq!(res[0], Ok(()));
    assert_eq!(res[1], Err(RpcError::NotFound));
    assert_eq!(res[2], Ok(()));
    assert_eq!(
        res[3],
        Err(RpcError::BadPath),
        "the root itself is never deleted"
    );
    assert!(!fx.ws.join("tree").exists());
    assert!(!fx.ws.join("file.txt").exists());
    assert!(fx.ws.is_dir());
    assert_eq!(
        fs::read(fx.outside.join("secret")).expect("read"),
        b"SECRET-OUTSIDE"
    );
}

// --- Fix round 1: client cancel, user modes, stale temps, mounts, dangling links ---------------

/// An exclusive `flock` on `dir`, as another helper finishing a save holds it.
fn hold_dir_lock(dir: &Path) -> rustix::fd::OwnedFd {
    let held = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("dir");
    rustix::fs::flock(&held, FlockOperation::LockExclusive).expect("flock");
    held
}

// --- the helper's exit waits for running saves (R30-F1) ----------------------------------------
//
// `main` exits the process as soon as `serve` returns, which kills every handler thread on the
// spot. These tests look at the disk right after `serve` returned, without waiting.

#[test]
fn fs_write_cut_before_end_leaves_no_temp_once_serve_returns() {
    for _ in 0..5 {
        let fx = fixture();
        let p = fx.ws.join("a.txt");
        touch(&p, b"original");
        let mut c = Client::start();
        let root = c.open_root(&fx.ws);
        let t = c.token(root, "a.txt");
        let bytes = vec![b'n'; 300_000];
        let s = save(root, "a.txt", Expect::Token(t), &bytes);
        c.begin_write(&s, &bytes[..150_000]);
        wait_for("the temp file", || temps(&fx.ws).len() == 1);
        c.cut();
        assert_eq!(temps(&fx.ws), Vec::<PathBuf>::new(), "temp left at exit");
        assert_eq!(fs::read(&p).expect("read"), b"original");
    }
}

#[test]
fn fs_write_shutdown_before_end_leaves_no_temp_once_serve_returns() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let bytes = vec![b'n'; 300_000];
    let s = save(root, "a.txt", Expect::Token(t), &bytes);
    let id = c.begin_write(&s, &bytes[..150_000]);
    wait_for("the temp file", || temps(&fx.ws).len() == 1);
    // The cancelled save answers first; the Shutdown answer follows.
    c.send(ClientMsg::Req {
        stream: id + 1,
        req: Request::Shutdown,
    });
    let h = c.server.take().expect("server");
    assert_eq!(h.join().expect("serve"), End::Shutdown);
    assert_eq!(temps(&fx.ws), Vec::<PathBuf>::new(), "temp left at exit");
    assert_eq!(fs::read(&p).expect("read"), b"original");
}

#[test]
fn fs_write_cut_after_end_completes_the_save_waiting_for_the_lock() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    // The lock keeps the save in its handler past the cut, as a slow disk would.
    let held = hold_dir_lock(&fx.ws);
    let s = save(root, "a.txt", Expect::Token(t), b"saved after the cut");
    let id = c.begin_write(&s, b"saved after the cut");
    c.send(ClientMsg::End { stream: id });
    assert_eq!(
        fs::read(&p).expect("read"),
        b"original",
        "the save is still pending at the cut"
    );
    // Released 300 ms from here, while `serve` is already waiting for the save after the cut.
    let unlock = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        rustix::fs::flock(&held, FlockOperation::Unlock).expect("unlock");
    });
    c.cut();
    assert_eq!(
        fs::read(&p).expect("read"),
        b"saved after the cut",
        "the save completed before exit"
    );
    assert_eq!(temps(&fx.ws), Vec::<PathBuf>::new(), "temp left at exit");
    unlock.join().expect("unlock");
}

#[test]
fn fs_write_exit_waits_for_a_stuck_save_only_up_to_the_bound() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let bound = Duration::from_millis(400);
    let mut c = Client::start_with(ServeOptions {
        write_wait: bound,
        ..ServeOptions::default()
    });
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let held = hold_dir_lock(&fx.ws);
    let s = save(root, "a.txt", Expect::Token(t), b"late");
    let id = c.begin_write(&s, b"late");
    // Past End the cut leaves the save running; it waits for the folder lock to make its temp.
    c.send(ClientMsg::End { stream: id });
    let start = Instant::now();
    c.cut();
    let took = start.elapsed();
    assert!(took >= bound, "returned before the bound: {took:?}");
    // Below the save's own 10 s lock wait, the other way this cut could end.
    assert!(
        took < bound + Duration::from_secs(6),
        "waited past the bound: {took:?}"
    );
    assert_eq!(fs::read(&p).expect("read"), b"original", "still waiting");
    // The save is still running in this process; it lands once the lock goes.
    drop(held);
    wait_for("the save to land", || {
        fs::read(&p).is_ok_and(|b| b == b"late")
    });
    wait_for("no temp left", || temps(&fx.ws).is_empty());
}

#[test]
fn fs_write_exit_without_a_save_does_not_wait() {
    let fx = fixture();
    let mut c = Client::start_with(ServeOptions {
        grace: Duration::ZERO,
        ..ServeOptions::default()
    });
    c.open_root(&fx.ws);
    let start = Instant::now();
    c.cut();
    // Half the 10 s default save wait.
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn fs_write_client_cancel_before_end_discards_the_save_and_its_temp() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let bytes = vec![b'n'; 300_000];
    let s = save(root, "a.txt", Expect::Token(t), &bytes);
    let id = c.begin_write(&s, &bytes[..150_000]);
    wait_for("the temp file", || temps(&fx.ws).len() == 1);
    c.send(ClientMsg::Cancel { stream: id });
    assert_eq!(c.answer(id), Err(RpcError::Cancelled));
    wait_for("the temp file to go", || temps(&fx.ws).is_empty());
    // End and the rest of the upload after the Cancel change nothing.
    for chunk in bytes[150_000..].chunks(MAX_DATA) {
        c.send(ClientMsg::Data {
            stream: id,
            data: chunk.to_vec(),
        });
    }
    c.send(ClientMsg::End { stream: id });
    assert_eq!(c.token(root, "a.txt"), t, "untouched");
    assert_eq!(fs::read(&p).expect("read"), b"original");
}

#[test]
fn fs_write_client_cancel_after_end_answers_what_is_on_disk() {
    // The save waits for the folder lock past End; the user cancels it. The answer comes from
    // the save itself and states what happened: here it is stopped before the rename.
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"original");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let held = hold_dir_lock(&fx.ws);
    let s = save(root, "a.txt", Expect::Token(t), b"new");
    let id = c.begin_write(&s, b"new");
    c.send(ClientMsg::End { stream: id });
    c.send(ClientMsg::Cancel { stream: id });
    assert!(
        c.rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "no answer before the save itself knows the outcome"
    );
    rustix::fs::flock(&held, FlockOperation::Unlock).expect("unlock");
    let res = c.answer(id);
    match &res {
        Err(RpcError::Cancelled) => assert_eq!(fs::read(&p).expect("read"), b"original"),
        Ok(Response::Written { .. }) => assert_eq!(fs::read(&p).expect("read"), b"new"),
        other => panic!("{other:?}"),
    }
    assert_eq!(res, Err(RpcError::Cancelled), "cancelled before the rename");
    wait_for("no temp left", || temps(&fx.ws).is_empty());
    // A Cancel after the answer is a late frame: ignored, the connection goes on.
    c.send(ClientMsg::Cancel { stream: id });
    assert_eq!(c.token(root, "a.txt"), t);
}

#[test]
fn fs_write_new_entries_get_the_users_umask_modes() {
    // The helper itself runs with umask 077; what it makes for the user follows the umask the
    // user's own login has (0o027 here, unlike this process's).
    vr_server::pty::set_child_umask(0o027);
    let fx = fixture();
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let create = |c: &mut Client, rel: &str, dir: bool| {
        c.call(Request::Create {
            root,
            rel: rel.as_bytes().to_vec(),
            dir,
        })
    };
    assert_eq!(create(&mut c, "made/sub/new.txt", false), Ok(Response::Ok));
    assert_eq!(mode_of(&fx.ws.join("made/sub/new.txt")), 0o640);
    assert_eq!(
        mode_of(&fx.ws.join("made/sub")),
        0o750,
        "a parent made on the way"
    );
    assert_eq!(mode_of(&fx.ws.join("made")), 0o750);
    assert_eq!(create(&mut c, "dir", true), Ok(Response::Ok));
    assert_eq!(mode_of(&fx.ws.join("dir")), 0o750);
    let res = c.write(&save(root, "saved.txt", Expect::Absent, b"x"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert_eq!(mode_of(&fx.ws.join("saved.txt")), 0o640, "new_mode: None");
    // An explicit mode wins, without setuid / setgid.
    let mut s = save(root, "run.sh", Expect::Absent, b"#!/bin/sh\n");
    s.new_mode = Some(0o6777);
    assert!(matches!(c.write(&s), Ok(Response::Written { .. })));
    assert_eq!(mode_of(&fx.ws.join("run.sh")), 0o777);
}

#[test]
fn fs_write_sweeps_stale_temps_of_the_name_but_never_a_live_one() {
    let fx = fixture();
    let p = fx.ws.join("a.txt");
    touch(&p, b"v1");
    // Left by a helper killed mid-save: nobody holds them.
    let stale = fx.ws.join(".a.txt.vr-tmp.0123456789abcdef");
    touch(&stale, b"unsaved content of a dead helper");
    // A save still running in another helper holds a lock on its temp.
    let live = fx.ws.join(".a.txt.vr-tmp.fedcba9876543210");
    touch(&live, b"being written");
    let live_fd =
        rustix::fs::open(&live, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty()).expect("live");
    rustix::fs::flock(&live_fd, FlockOperation::LockExclusive).expect("flock");
    // Not temps of this name, or not temps at all: left alone.
    let other = fx.ws.join(".b.txt.vr-tmp.1111111111111111");
    touch(&other, b"b");
    let lookalike = fx.ws.join(".a.txt.vr-tmp.not-hex-at-all!!");
    touch(&lookalike, b"user file");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let t = c.token(root, "a.txt");
    let res = c.write(&save(root, "a.txt", Expect::Token(t), b"v2"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert!(!stale.exists(), "the stale temp is removed");
    assert_eq!(fs::read(&live).expect("live"), b"being written");
    assert!(other.exists() && lookalike.exists());
    assert_eq!(fs::read(&p).expect("read"), b"v2");
}

#[test]
fn fs_write_copy_does_not_cross_into_another_mounted_file_system() {
    // `/proc` is another file system than `/` on every Linux host.
    let fx = fixture();
    let mut c = Client::start();
    let slash = c.open_root(Path::new("/"));
    let root = c.open_root(&fx.ws);
    let res = c.call(Request::Copy {
        root: slash,
        from: b"proc".to_vec(),
        to_root: root,
        to: b"p".to_vec(),
    });
    match res {
        Err(RpcError::Io { kind, .. }) => {
            assert_eq!(i32::from(kind), rustix::io::Errno::XDEV.raw_os_error())
        }
        other => panic!("{other:?}"),
    }
    assert!(!fx.ws.join("p").exists(), "nothing copied");
}

#[test]
fn fs_write_save_through_a_dangling_link_inside_the_root_creates_its_target() {
    let fx = fixture();
    fs::create_dir_all(fx.ws.join("new")).expect("new");
    symlink("new/a.txt", fx.ws.join("l")).expect("l");
    fs::create_dir_all(fx.ws.join("sub")).expect("sub");
    symlink("../new/b.txt", fx.ws.join("sub/up")).expect("up");
    symlink("missing/a.txt", fx.ws.join("m")).expect("m");
    symlink("../outside/x", fx.ws.join("out")).expect("out");
    let mut c = Client::start();
    let root = c.open_root(&fx.ws);
    let res = c.write(&save(root, "l", Expect::Absent, b"made"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert_eq!(fs::read(fx.ws.join("new/a.txt")).expect("read"), b"made");
    assert!(
        fs::symlink_metadata(fx.ws.join("l"))
            .expect("l")
            .file_type()
            .is_symlink(),
        "the link stays a link"
    );
    let res = c.write(&save(root, "sub/up", Expect::Absent, b"up"));
    assert!(matches!(res, Ok(Response::Written { .. })), "{res:?}");
    assert_eq!(fs::read(fx.ws.join("new/b.txt")).expect("read"), b"up");
    // Its folder is missing too: not made, as a local editor does not make it.
    let res = c.write(&save(root, "m", Expect::Absent, b"x"));
    assert_eq!(res, Err(RpcError::NotFound));
    assert!(!fx.ws.join("missing").exists());
    // Out of the root: refused, nothing made outside.
    let res = c.write(&save(root, "out", Expect::Absent, b"x"));
    assert!(matches!(res, Err(RpcError::OutsideRoot { .. })), "{res:?}");
    assert!(!fx.outside.join("x").exists());
    assert!(temps(&fx.ws).is_empty());
}
