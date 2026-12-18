//! Server search and file list: links never followed out of the root, caps, cancel, batches
//! that fit a frame, and the wire answers (SEC-R12, SEC-R23, SEC-R29, AC-R11).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use vr_proto::ProtoError;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line};
use vr_proto::msg::{
    ClientMsg, Event, MatchWire, QueryWire, Request, Response, RootRel, RpcError, ServerMsg,
};
use vr_server::ServeOptions;
use vr_server::dispatch::SendError;
use vr_server::search::{self, Caps, Root};

fn root(id: u32, dir: &Path) -> Root {
    Root {
        id,
        dir: search::canonical_root(dir).expect("root"),
    }
}

struct Out {
    matches: Vec<MatchWire>,
    files: Vec<RootRel>,
    events: usize,
}

fn collect() -> Out {
    Out {
        matches: Vec::new(),
        files: Vec::new(),
        events: 0,
    }
}

impl Out {
    fn take(&mut self, e: Event) -> Result<(), SendError> {
        // Every event the helper sends must fit one frame.
        let mut buf = Vec::new();
        ServerMsg::Evt {
            stream: 1,
            evt: e.clone(),
        }
        .encode(&mut buf)
        .expect("event fits one frame");
        self.events += 1;
        match e {
            Event::SearchBatch(m) => self.matches.extend(m),
            Event::Files(f) => self.files.extend(f),
            other => panic!("unexpected event {other:?}"),
        }
        Ok(())
    }

    fn rels(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .matches
            .iter()
            .map(|m| String::from_utf8_lossy(&m.rel).into_owned())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

fn run(roots: &[Root], q: &str, caps: &Caps) -> (Result<Response, RpcError>, Out) {
    let mut out = collect();
    let cancel = AtomicBool::new(false);
    let res = search::search(
        roots,
        None,
        &QueryWire::literal(q),
        caps,
        &cancel,
        &mut |e| out.take(e),
    );
    (res, out)
}

fn done(res: Result<Response, RpcError>) -> (u64, bool, Vec<String>) {
    match res {
        Ok(Response::SearchDone {
            matches,
            truncated,
            errors,
            ..
        }) => (matches, truncated, errors),
        other => panic!("expected SearchDone, got {other:?}"),
    }
}

#[test]
fn search_streams_matches_with_root_relative_paths_and_byte_ranges() {
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir(t.path().join("src")).expect("mkdir");
    fs::write(t.path().join("src/a.rs"), "fn main() {}\nlet é = needle;\n").expect("write");
    fs::write(t.path().join("b.txt"), "no hit\n").expect("write");
    let (res, out) = run(&[root(7, t.path())], "needle", &Caps::DEFAULT);
    let (n, truncated, errors) = done(res);
    assert_eq!((n, truncated), (1, false), "{errors:?}");
    let m = &out.matches[0];
    assert_eq!(
        (m.root, m.rel.as_slice(), m.line),
        (7, b"src/a.rs".as_slice(), 2)
    );
    let (s, e) = (m.range.0 as usize, m.range.1 as usize);
    assert_eq!(&m.line_text[s..e], "needle");
}

#[test]
fn search_never_reads_through_links_that_leave_the_root() {
    let outside = tempfile::tempdir().expect("tmp");
    fs::write(outside.path().join("id_x"), "SECRET needle\n").expect("write");
    fs::create_dir(outside.path().join("deep")).expect("mkdir");
    fs::write(outside.path().join("deep/f"), "needle under home\n").expect("write");
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("own.txt"), "needle\n").expect("write");
    symlink(outside.path().join("id_x"), t.path().join("k")).expect("link");
    symlink(outside.path(), t.path().join("d")).expect("link");
    let (res, out) = run(&[root(0, t.path())], "needle", &Caps::DEFAULT);
    done(res);
    assert_eq!(out.rels(), vec!["own.txt".to_string()]);
    assert!(out.matches.iter().all(|m| !m.line_text.contains("SECRET")));
}

#[test]
fn search_stops_at_the_hit_cap() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("a"), "x\n".repeat(50)).expect("write");
    let caps = Caps {
        max_hits: 5,
        ..Caps::DEFAULT
    };
    let (res, out) = run(&[root(0, t.path())], "x", &caps);
    let (n, truncated, errors) = done(res);
    assert_eq!((n, truncated, out.matches.len()), (5, true, 5));
    assert!(
        errors.iter().any(|e| e.contains("more than 5 matches")),
        "{errors:?}"
    );
}

#[test]
fn search_is_truncated_when_the_engine_cap_hits_on_dropped_matches() {
    // More than the engine's 100,000 matches, all in a file reached through a link out of
    // the root: every one is dropped, yet the search did stop early.
    let outside = tempfile::tempdir().expect("tmp");
    fs::write(outside.path().join("big"), "x\n".repeat(100_010)).expect("write");
    let t = tempfile::tempdir().expect("tmp");
    symlink(outside.path().join("big"), t.path().join("k")).expect("link");
    let (res, out) = run(&[root(0, t.path())], "x", &Caps::DEFAULT);
    let (n, truncated, errors) = done(res);
    assert_eq!((n, out.matches.len()), (0, 0));
    assert!(truncated, "{errors:?}");
}

#[test]
fn search_stops_at_the_result_byte_cap() {
    let t = tempfile::tempdir().expect("tmp");
    let line = format!("{}needle\n", "y".repeat(900));
    fs::write(t.path().join("a"), line.repeat(40)).expect("write");
    let caps = Caps {
        max_bytes: 10_000,
        ..Caps::DEFAULT
    };
    let (res, out) = run(&[root(0, t.path())], "needle", &caps);
    let (_, truncated, errors) = done(res);
    assert!(truncated, "{errors:?}");
    let bytes: usize = out
        .matches
        .iter()
        .map(|m| m.line_text.len() + m.rel.len())
        .sum();
    assert!(bytes <= 10_000 && !out.matches.is_empty(), "{bytes}");
}

#[test]
fn search_stops_at_the_deadline() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("a"), "needle\n").expect("write");
    let caps = Caps {
        deadline: Duration::ZERO,
        ..Caps::DEFAULT
    };
    let (res, _) = run(&[root(0, t.path())], "needle", &caps);
    let (_, truncated, errors) = done(res);
    assert!(truncated);
    assert!(
        errors.iter().any(|e| e.contains("longer than")),
        "{errors:?}"
    );
}

#[test]
fn search_cancel_stops_the_batches_and_answers_cancelled() {
    let t = tempfile::tempdir().expect("tmp");
    let body = "needle\n".repeat(200);
    for d in 0..40 {
        let dir = t.path().join(format!("d{d}"));
        fs::create_dir(&dir).expect("mkdir");
        for f in 0..50 {
            fs::write(dir.join(format!("f{f}")), &body).expect("write");
        }
    }
    let cancel = AtomicBool::new(false);
    let mut first: Option<Instant> = None;
    let mut sent = 0usize;
    let caps = Caps {
        max_hits: usize::MAX,
        max_bytes: usize::MAX,
        ..Caps::DEFAULT
    };
    let res = search::search(
        &[root(0, t.path())],
        None,
        &QueryWire::literal("needle"),
        &caps,
        &cancel,
        &mut |e| {
            if let Event::SearchBatch(m) = e {
                sent += m.len();
            }
            first.get_or_insert_with(Instant::now);
            cancel.store(true, Ordering::Release);
            Ok(())
        },
    );
    assert_eq!(res, Err(RpcError::Cancelled));
    // The first event cancels: only the engine batch in hand goes out (at most 200 matches);
    // a walk that ignored the cancel would send its 100 000 match cap.
    assert!(sent < 1_000, "{sent} matches sent after the cancel");
    let took = first.expect("a batch came").elapsed();
    // The answer may wait up to the 1 s wind-down of the walk threads; the rest is room for a
    // loaded machine.
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn search_scope_limits_the_walk_and_refuses_links() {
    let outside = tempfile::tempdir().expect("tmp");
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir(t.path().join("sub")).expect("mkdir");
    fs::write(t.path().join("sub/in"), "needle\n").expect("write");
    fs::write(t.path().join("top"), "needle\n").expect("write");
    symlink(outside.path(), t.path().join("d")).expect("link");
    let r = root(3, t.path());
    assert!(matches!(
        search::scope_dir(&r.dir, b"d"),
        Err(RpcError::OutsideRoot { .. })
    ));
    assert_eq!(search::scope_dir(&r.dir, b"top"), Err(RpcError::NotDir));
    assert_eq!(search::scope_dir(&r.dir, b"../x"), Err(RpcError::BadPath));
    let scope = (r.clone(), search::scope_dir(&r.dir, b"sub").expect("scope"));
    let mut out = collect();
    let cancel = AtomicBool::new(false);
    let res = search::search(
        std::slice::from_ref(&r),
        Some(&scope),
        &QueryWire::literal("needle"),
        &Caps::DEFAULT,
        &cancel,
        &mut |e| out.take(e),
    );
    done(res);
    assert_eq!(out.rels(), vec!["sub/in".to_string()]);
}

#[test]
fn search_honours_gitignore_and_skips_dot_git() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join(".gitignore"), "ignored.txt\n").expect("write");
    fs::write(t.path().join("ignored.txt"), "needle\n").expect("write");
    fs::create_dir(t.path().join(".git")).expect("mkdir");
    fs::write(t.path().join(".git/config"), "needle\n").expect("write");
    fs::write(t.path().join("kept.txt"), "needle\n").expect("write");
    let (res, out) = run(&[root(0, t.path())], "needle", &Caps::DEFAULT);
    done(res);
    assert_eq!(out.rels(), vec!["kept.txt".to_string()]);
}

#[test]
fn search_regex_over_the_size_limit_is_an_error_not_a_hang() {
    let t = tempfile::tempdir().expect("tmp");
    fs::write(t.path().join("a"), "aaaa\n").expect("write");
    let q = QueryWire {
        pattern: r"(?:\w{100}){100}".into(),
        regex: true,
        case_sensitive: true,
        whole_word: false,
    };
    let mut out = collect();
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let res = search::search(
        &[root(0, t.path())],
        None,
        &q,
        &Caps::DEFAULT,
        &cancel,
        &mut |e| out.take(e),
    );
    let (n, _, errors) = done(res);
    assert_eq!(n, 0);
    assert!(
        errors.iter().any(|e| e.contains("invalid regex")),
        "{errors:?}"
    );
    assert!(errors.iter().all(|e| e.len() <= 256));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn search_splits_large_results_into_frame_sized_batches() {
    let t = tempfile::tempdir().expect("tmp");
    let line = format!("{}needle\n", "z".repeat(1000));
    for f in 0..20 {
        fs::write(t.path().join(format!("f{f}")), line.repeat(100)).expect("write");
    }
    let (res, out) = run(&[root(0, t.path())], "needle", &Caps::DEFAULT);
    let (n, truncated, _) = done(res);
    assert_eq!((n, truncated), (2000, false));
    assert_eq!(out.matches.len(), 2000);
    // 2000 × ~1 KiB does not fit one 256 KiB frame; `take` checked each event encodes.
    assert!(out.events > 1);
}

#[test]
fn search_file_list_lists_files_without_following_folder_links() {
    let outside = tempfile::tempdir().expect("tmp");
    fs::write(outside.path().join("secret"), "x").expect("write");
    let t = tempfile::tempdir().expect("tmp");
    fs::create_dir(t.path().join("src")).expect("mkdir");
    fs::write(t.path().join("src/a.rs"), "").expect("write");
    fs::write(t.path().join("b"), "").expect("write");
    symlink(outside.path(), t.path().join("d")).expect("link");
    let t2 = tempfile::tempdir().expect("tmp");
    fs::write(t2.path().join("c"), "").expect("write");
    let mut out = collect();
    let cancel = AtomicBool::new(false);
    let res = search::file_list(
        &[root(1, t.path()), root(2, t2.path())],
        search::MAX_FILES,
        search::DEADLINE,
        &cancel,
        &mut |e| out.take(e),
    );
    assert_eq!(res, Ok(Response::FileListDone { truncated: false }));
    let mut got: Vec<(u32, String)> = out
        .files
        .iter()
        .map(|(r, p)| (*r, String::from_utf8_lossy(p).into_owned()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![(1, "b".into()), (1, "src/a.rs".into()), (2, "c".into())]
    );
}

#[test]
fn search_file_list_stops_at_its_cap() {
    let t = tempfile::tempdir().expect("tmp");
    for f in 0..10 {
        fs::write(t.path().join(format!("f{f}")), "").expect("write");
    }
    let mut out = collect();
    let cancel = AtomicBool::new(false);
    let res = search::file_list(
        &[root(0, t.path())],
        3,
        search::DEADLINE,
        &cancel,
        &mut |e| out.take(e),
    );
    assert_eq!(res, Ok(Response::FileListDone { truncated: true }));
    assert_eq!(out.files.len(), 3);
}

#[test]
fn search_caps_are_the_threat_model_limits() {
    assert_eq!(search::MAX_HITS, 10_000);
    assert_eq!(search::MAX_RESULT_BYTES, 8 * 1024 * 1024);
    assert_eq!(search::DEADLINE, Duration::from_secs(30));
    assert_eq!(search::MAX_FILES, 200_000);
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

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        let mut buf = Vec::new();
        ClientMsg::Req { stream: id, req }
            .encode(&mut buf)
            .expect("encode");
        self.w.write_all(&buf).expect("send");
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
fn search_wire_unknown_roots_are_bad_requests() {
    let mut c = Client::launch();
    let unknown = Err(RpcError::BadRequest("unknown root".into()));
    let id = c.req(Request::Search {
        roots: vec![9],
        scope: None,
        query: QueryWire::literal("x"),
    });
    assert_eq!(c.res(id), unknown);
    let id = c.req(Request::FileList { roots: vec![9] });
    assert_eq!(c.res(id), unknown);
    let id = c.req(Request::Search {
        roots: Vec::new(),
        scope: None,
        query: QueryWire::literal("x"),
    });
    assert!(matches!(
        c.res(id),
        Ok(Response::SearchDone {
            matches: 0,
            truncated: false,
            ..
        })
    ));
}
