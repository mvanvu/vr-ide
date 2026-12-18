use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::*;
use crate::ssh_conn::askpass_child;
use crate::ssh_conn::model::ConnId;

/// A saved password connection `u@h:22`.
fn entry() -> SavedConnection {
    entry_with(AuthKind::Password, 22)
}

fn entry_with(auth: AuthKind, port: u16) -> SavedConnection {
    SavedConnection {
        id: ConnId([1; 16]),
        name: String::from("n"),
        host: String::from("h"),
        port,
        user: Some(String::from("u")),
        auth,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    }
}

/// `ssh -G -N` names of [`entry`]: user `u`, hostname `h`, no alias, port 22.
fn g_host() -> GHost {
    g_host_with(None, 22)
}

fn g_host_with(alias: Option<&str>, port: u16) -> GHost {
    GHost {
        user: String::from("u"),
        hostname: String::from("h"),
        host_key_alias: alias.map(String::from),
        port,
    }
}

fn private_dir() -> tempfile::TempDir {
    crate::tmp_tests::short_dir(".tmp")
}

/// The test process's own parent: an in-process client passes the ppid check for it.
fn our_parent() -> i32 {
    rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get())
}

fn request_bytes(version: &str, token: &str, prompt: &[u8]) -> Vec<u8> {
    let mut out = format!("{version}\n{token}\n").into_bytes();
    out.extend_from_slice(prompt);
    out
}

/// Connects, sends `bytes` and shuts the write side, as the askpass child does.
fn send(server: &AskpassServer, bytes: &[u8]) -> UnixStream {
    let mut s = UnixStream::connect(server.socket_path()).unwrap();
    s.write_all(bytes).unwrap();
    s.shutdown(Shutdown::Write).unwrap();
    s
}

fn reply_of(mut s: UnixStream) -> Vec<u8> {
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    out
}

fn started() -> (tempfile::TempDir, AskpassServer, Token) {
    let dir = private_dir();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    let token = Token::random().unwrap();
    server.register(&token, our_parent(), 7, &entry(), &g_host());
    (dir, server, token)
}

const PROMPT: &[u8] = b"u@h's password: ";

#[test]
fn the_socket_is_0600_inside_the_0700_folder_and_removed_on_drop() {
    let (dir, server, _) = started();
    let path = server.socket_path().to_owned();
    assert_eq!(path, dir.path().join("askpass"));
    let m = fs::symlink_metadata(&path).unwrap();
    assert!(std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()));
    assert_eq!(m.mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(dir.path()).unwrap().mode() & 0o777, 0o700);
    drop(server);
    assert!(!path.exists());
}

#[test]
fn start_refuses_a_folder_others_can_enter() {
    let dir = private_dir();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let err = AskpassServer::start(dir.path()).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(!dir.path().join("askpass").exists());
}

#[test]
fn drop_leaves_a_socket_that_is_not_its_own() {
    let (dir, server, _) = started();
    let path = server.socket_path().to_owned();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"other").unwrap();
    drop(server);
    assert_eq!(fs::read(dir.path().join("askpass")).unwrap(), b"other");
}

#[test]
fn the_registered_masters_child_gets_its_prompt_and_the_secret() {
    let (_dir, mut server, token) = started();
    let client = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let mut prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    let p = prompts.pop().unwrap();
    assert_eq!(p.attempt, 7);
    assert_eq!(p.class, PromptClass::Password);
    p.reply
        .secret(Secret::new(b"hunter2-canary".to_vec()))
        .unwrap();
    assert_eq!(reply_of(client), b"Yhunter2-canary");
}

#[test]
fn confirm_sends_yes_and_refuse_sends_n_and_drop_sends_nothing() {
    let (_dir, mut server, token) = started();
    let req = request_bytes(WIRE_VERSION, &token.hex(), PROMPT);
    let (a, b, c) = (
        send(&server, &req),
        send(&server, &req),
        send(&server, &req),
    );
    let prompts = server.poll();
    assert_eq!(prompts.len(), 3);
    let mut it = prompts.into_iter();
    let (p1, p2, p3) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    p1.reply.confirm().unwrap();
    p2.reply.refuse().unwrap();
    drop(p3);
    let mut got = vec![reply_of(a), reply_of(b), reply_of(c)];
    got.sort();
    assert_eq!(got, vec![b"".to_vec(), b"N".to_vec(), b"Yyes".to_vec()]);
}

#[test]
fn a_wrong_or_malformed_token_is_closed_without_a_reply() {
    let (_dir, mut server, token) = started();
    let mut other = Token::random().unwrap().hex();
    while other == token.hex() {
        other = Token::random().unwrap().hex();
    }
    let mut last_byte_off = token.hex();
    let flip = if last_byte_off.ends_with('0') {
        "1"
    } else {
        "0"
    };
    last_byte_off.replace_range(31..32, flip);
    let cases = [
        other.to_string(),
        last_byte_off.to_string(),
        token.hex().to_uppercase(),
        token.hex()[..31].to_owned(),
        format!("{}0", token.hex().as_str()),
        String::new(),
    ];
    let clients: Vec<_> = cases
        .iter()
        .map(|t| send(&server, &request_bytes(WIRE_VERSION, t, PROMPT)))
        .collect();
    assert!(server.poll().is_empty());
    for c in clients {
        assert_eq!(reply_of(c), b"");
    }
}

#[test]
fn an_unregistered_token_is_closed_without_a_reply() {
    let (_dir, mut server, token) = started();
    server.unregister(&token);
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
}

#[test]
fn a_peer_whose_parent_is_not_the_master_gets_no_reply() {
    // The registered pid is the peer itself: the peer's parent is neither the master nor a
    // process below it.
    let dir = private_dir();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    let token = Token::random().unwrap();
    let own = rustix::process::getpid().as_raw_nonzero().get();
    server.register(&token, own, 1, &entry(), &g_host());
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
}

#[test]
fn a_request_over_8_kib_is_closed_without_a_reply() {
    let (_dir, mut server, token) = started();
    let mut big = request_bytes(WIRE_VERSION, &token.hex(), b"");
    big.resize(1024 * 1024, b'a');
    let path = server.socket_path().to_owned();
    // The 1 MiB write can only end early when the server closes the connection.
    let writer = std::thread::spawn(move || {
        let mut s = UnixStream::connect(path).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
        let _ = s.write_all(&big);
        let _ = s.shutdown(Shutdown::Write);
        reply_of(s)
    });
    let end = Instant::now() + Duration::from_secs(10);
    while !writer.is_finished() {
        assert!(
            Instant::now() < end,
            "the oversized client was never closed"
        );
        assert!(server.poll().is_empty());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(server.poll().is_empty());
    assert_eq!(server.open_clients(), 0);
    assert_eq!(writer.join().unwrap(), b"");

    let exact = MAX_REQUEST - request_bytes(WIRE_VERSION, &token.hex(), b"").len();
    let fits = send(
        &server,
        &request_bytes(WIRE_VERSION, &token.hex(), &vec![b'p'; exact]),
    );
    let prompts = server.poll();
    assert_eq!(
        prompts.len(),
        1,
        "a request of exactly MAX_REQUEST bytes passes"
    );
    drop(prompts);
    assert_eq!(reply_of(fits), b"");
}

#[test]
fn a_silent_client_is_closed_after_the_read_limit() {
    let (_dir, mut server, token) = started();
    let now = Instant::now();
    let mut silent = UnixStream::connect(server.socket_path()).unwrap();
    let mut half = UnixStream::connect(server.socket_path()).unwrap();
    half.write_all(&request_bytes(WIRE_VERSION, &token.hex(), PROMPT))
        .unwrap();
    assert!(server.poll_at(now).is_empty());
    assert_eq!(server.open_clients(), 2);
    assert!(server.poll_at(now + Duration::from_secs(4)).is_empty());
    assert_eq!(server.open_clients(), 2);
    assert!(server.poll_at(now + Duration::from_secs(6)).is_empty());
    assert_eq!(server.open_clients(), 0);
    silent
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut buf = Vec::new();
    assert_eq!(silent.read_to_end(&mut buf).unwrap(), 0);
    // Shutting the write side after the limit is too late.
    let _ = half.shutdown(Shutdown::Write);
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(half), b"");
}

#[test]
fn a_slow_client_does_not_hold_up_a_complete_one() {
    let (_dir, mut server, token) = started();
    let mut slow = UnixStream::connect(server.socket_path()).unwrap();
    slow.write_all(WIRE_VERSION.as_bytes()).unwrap();
    let fast = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let t = Instant::now();
    let prompts = server.poll();
    // Never the slow client's read limit.
    assert!(t.elapsed() < READ_LIMIT, "{:?}", t.elapsed());
    assert_eq!(prompts.len(), 1);
    assert_eq!(server.open_clients(), 1);
    prompts.into_iter().next().unwrap().reply.refuse().unwrap();
    assert_eq!(reply_of(fast), b"N");
}

#[test]
fn at_most_8_clients_are_open_and_the_ninth_is_closed() {
    let (_dir, mut server, _token) = started();
    let first: Vec<_> = (0..MAX_CLIENTS)
        .map(|_| UnixStream::connect(server.socket_path()).unwrap())
        .collect();
    assert!(server.poll().is_empty());
    assert_eq!(server.open_clients(), MAX_CLIENTS);
    let ninth = UnixStream::connect(server.socket_path()).unwrap();
    assert!(server.poll().is_empty());
    assert_eq!(server.open_clients(), MAX_CLIENTS);
    assert_eq!(reply_of(ninth), b"");
    drop(first);
}

#[test]
fn a_prompt_that_is_not_utf8_is_closed_without_a_reply() {
    let (_dir, mut server, token) = started();
    let c = send(
        &server,
        &request_bytes(WIRE_VERSION, &token.hex(), b"\xff\xfe: "),
    );
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
}

#[test]
fn another_build_is_reported_without_its_prompt() {
    let (_dir, mut server, token) = started();
    let c = send(
        &server,
        &request_bytes("vr-ide-askpass/2/9.9.9", &token.hex(), PROMPT),
    );
    let prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].class, PromptClass::OtherBuild);
    drop(prompts);
    assert_eq!(reply_of(c), b"");
}

#[test]
fn a_request_without_its_two_lines_is_closed() {
    let (_dir, mut server, token) = started();
    let only_version = send(&server, WIRE_VERSION.as_bytes());
    let no_prompt_line = send(
        &server,
        format!("{}\n{}", WIRE_VERSION, token.hex().as_str()).as_bytes(),
    );
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(only_version), b"");
    assert_eq!(reply_of(no_prompt_line), b"");
}

#[test]
fn register_replaces_and_unregister_ends_only_its_token() {
    let (_dir, mut server, token) = started();
    let other = Token::random().unwrap();
    server.register(&other, our_parent(), 9, &entry(), &g_host());
    server.register(&token, our_parent(), 8, &entry(), &g_host());
    server.unregister(&other);
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].attempt, 8);
    drop(prompts);
    drop(c);
}

#[test]
fn tokens_are_random_hex_and_compare_by_value() {
    let a = Token::random().unwrap();
    let b = Token::random().unwrap();
    let hex = a.hex();
    assert_eq!(hex.len(), 32);
    assert!(
        hex.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_ne!(hex, b.hex());
    assert!(same_token(&a, &Token::from_hex(hex.as_bytes()).unwrap()));
    assert!(!same_token(&a, &b));
    assert_eq!(format!("{a:?}"), "Token(***)");
    assert!(Token::from_hex(b"zz000000000000000000000000000000").is_none());
    let known = Token::from_hex(b"00ff10a9000000000000000000000000").unwrap();
    assert_eq!(known.hex().as_str(), "00ff10a9000000000000000000000000");
}

#[test]
fn tokens_and_their_text_are_zeroized() {
    fn zeroized_on_drop<T: zeroize::ZeroizeOnDrop>() {}
    zeroized_on_drop::<Token>();
    let token = Token::random().unwrap();
    let _: Zeroizing<String> = token.hex();
    let req: Zeroizing<Vec<u8>> = askpass_child::request(token.hex().as_bytes(), PROMPT).unwrap();
    drop(req);
    let mut slot = std::mem::MaybeUninit::new(Token::from_hex(&[b'f'; 32]).unwrap());
    // SAFETY: the token is dropped in place once; its bytes are then read as plain bytes from
    // the still-valid slot, never used as a Token again.
    let left: [u8; TOKEN_LEN] = unsafe {
        std::ptr::drop_in_place(slot.as_mut_ptr());
        std::ptr::read(std::ptr::addr_of!((*slot.as_ptr()).0))
    };
    assert_eq!(left, [0u8; TOKEN_LEN], "a dropped token left its bytes");
}

#[test]
fn the_peer_check_admits_only_our_uid_and_a_visible_pid() {
    assert_eq!(peer_pid(42, 1000, 1000), Some(42));
    assert_eq!(peer_pid(42, 1001, 1000), None);
    assert_eq!(peer_pid(42, 0, 1000), None);
    // The kernel reports pid 0 for a peer in a pid namespace we cannot see.
    assert_eq!(peer_pid(0, 1000, 1000), None);
    assert_eq!(peer_pid(-1, 1000, 1000), None);
}

#[test]
fn the_parent_pid_is_read_after_the_last_parenthesis() {
    assert_eq!(parse_stat_ppid(b"123 (ssh) S 456 123 123 0 -1"), Some(456));
    assert_eq!(parse_stat_ppid(b"123 (a) S 9 (b)) R 77 1 1"), Some(77));
    assert_eq!(parse_stat_ppid(b"123 (x"), None);
    assert_eq!(parse_stat_ppid(b"123 (x) S"), None);
    let own = rustix::process::getpid().as_raw_nonzero().get();
    assert_eq!(
        parent_of(&SystemProc, own, std::iter::empty()),
        Some(our_parent())
    );
}

#[test]
fn the_children_lists_of_every_task_are_read() {
    assert_eq!(parse_children(b"12 345 \n"), Some(vec![12, 345]));
    assert_eq!(parse_children(b""), Some(vec![]));
    assert_eq!(parse_children(b"12 x"), None);
    assert_eq!(parse_children(b"0"), None);
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let own = rustix::process::getpid().as_raw_nonzero().get();
    let pid = i32::try_from(child.id()).unwrap();
    let listed = SystemProc.children(own);
    let _ = child.kill();
    let _ = child.wait();
    assert!(listed.unwrap().contains(&pid));
}

const MASTER: i32 = 4242;

/// The ProxyJump ssh the fake master started.
const JUMP: i32 = 4300;

/// A `/proc` of processes with fixed parents (`parents`) and children lists (`children`); the
/// peer (the test process) has the parents of `peer` in turn (the last one repeats; `None` =
/// hidden by `hidepid`, as the non-dumpable askpass child is).
struct TreeProc {
    peer: i32,
    peer_stats: std::sync::Mutex<Vec<Option<i32>>>,
    parents: Vec<(i32, i32)>,
    children: Vec<(i32, Vec<i32>)>,
}

impl TreeProc {
    fn boxed(
        peer: &[Option<i32>],
        parents: &[(i32, i32)],
        children: &[(i32, Vec<i32>)],
    ) -> Box<dyn ProcView> {
        Box::new(TreeProc {
            peer: rustix::process::getpid().as_raw_nonzero().get(),
            peer_stats: std::sync::Mutex::new(peer.iter().rev().copied().collect()),
            parents: parents.to_vec(),
            children: children.to_vec(),
        })
    }
}

impl ProcView for TreeProc {
    fn stat(&self, pid: i32) -> Option<Vec<u8>> {
        let ppid = if pid == self.peer {
            let mut stats = self.peer_stats.lock().unwrap();
            if stats.len() > 1 {
                stats.pop().unwrap()
            } else {
                stats[0]
            }
        } else {
            self.parents
                .iter()
                .find(|(p, _)| *p == pid)
                .map(|(_, q)| *q)
        };
        ppid.map(|p| format!("{pid} (ssh) S {p} 1 1 0 -1").into_bytes())
    }

    fn children(&self, pid: i32) -> Option<Vec<i32>> {
        self.children
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, c)| c.clone())
    }
}

fn faked(proc: Box<dyn ProcView>) -> (tempfile::TempDir, AskpassServer, Token) {
    let dir = private_dir();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    server.set_proc(proc);
    let token = Token::random().unwrap();
    server.register(&token, MASTER, 5, &entry(), &g_host());
    (dir, server, token)
}

#[test]
fn under_hidepid_a_child_listed_by_the_master_is_admitted() {
    let own = rustix::process::getpid().as_raw_nonzero().get();
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[None], &[], &[(MASTER, vec![7, own])]));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].attempt, 5);
    drop(prompts);
    drop(c);
}

#[test]
fn under_hidepid_a_peer_the_master_does_not_list_is_closed() {
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[None], &[], &[(MASTER, vec![7])]));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
    // No children list at all (kernel without it): closed too.
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[None], &[], &[]));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
}

#[test]
fn a_peer_whose_parent_changes_after_accept_is_closed() {
    // pid reuse: at accept the pid's parent is another process; when the request is complete
    // the same pid is a child of the master.
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[Some(999), Some(MASTER)], &[], &[]));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(c), b"");
    // The master's child at accept and at admit is admitted.
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[Some(MASTER)], &[], &[]));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    assert_eq!(server.poll().len(), 1);
    drop(c);
}

/// The parent of the test process's parent: registered as the master, it makes an in-process
/// client the master's grandchild, the shape of a ProxyJump ssh's askpass child.
fn our_grandparent() -> i32 {
    let stat = fs::read(format!("/proc/{}/stat", our_parent())).unwrap();
    let pid = parse_stat_ppid(&stat).unwrap();
    assert!(pid > 0, "the test process needs a grandparent");
    pid
}

/// Whether `s` is still open: no byte and no end of stream within a short wait.
fn still_open(s: &UnixStream) -> bool {
    s.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut byte = [0u8; 1];
    let open = matches!(
        (&*s).read(&mut byte),
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
    );
    s.set_read_timeout(None).unwrap();
    open
}

#[test]
fn a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written() {
    let dir = private_dir();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    let token = Token::random().unwrap();
    server.register(&token, our_grandparent(), 7, &entry(), &g_host());
    // The entry's own password prompt text (twice), and a client of another build: all from
    // below the master's child, so all are a jump host's.
    let a = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let b = send(
        &server,
        &request_bytes("vr-ide-askpass/0", &token.hex(), PROMPT),
    );
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let prompts = server.poll();
    assert_eq!(prompts.len(), 3);
    assert!(
        prompts
            .iter()
            .all(|p| p.attempt == 7 && p.class == PromptClass::JumpHost),
        "{prompts:?}"
    );
    // Open until answered, so an attempt records its verdict before the client sees the close.
    assert!(still_open(&a) && still_open(&b) && still_open(&c));
    let mut it = prompts.into_iter();
    let (p1, p2, p3) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    // A refusal closes it without a byte; a secret or a confirmation is never written.
    p3.reply.refuse().unwrap();
    assert_eq!(reply_of(c), b"");
    assert_eq!(
        p1.reply
            .secret(Secret::new(b"hunter2-canary".to_vec()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotConnected
    );
    assert_eq!(
        p2.reply.confirm().unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    assert_eq!(reply_of(a), b"");
    assert_eq!(reply_of(b), b"");
    assert_eq!(server.open_clients(), 0);
}

#[test]
fn the_masters_own_child_is_never_a_jump_prompt() {
    let (_dir, mut server, token) = started();
    let a = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let b = send(
        &server,
        &request_bytes(WIRE_VERSION, &token.hex(), b"Verification code: "),
    );
    let c = send(
        &server,
        &request_bytes("vr-ide-askpass/0", &token.hex(), PROMPT),
    );
    let mut got: Vec<String> = server
        .poll()
        .into_iter()
        .map(|p| format!("{:?}", p.class))
        .collect();
    got.sort();
    assert_eq!(got, ["Other", "OtherBuild", "Password"]);
    drop((a, b, c));
    // Under hidepid, listed by the master itself.
    let own = rustix::process::getpid().as_raw_nonzero().get();
    let (_dir, mut server, token) = faked(TreeProc::boxed(
        &[None],
        &[(JUMP, MASTER)],
        &[(MASTER, vec![JUMP, own])],
    ));
    let c = send(&server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].class, PromptClass::Password);
    drop(c);
}

/// The class `server` reports for one request from the test process, or `None` when it closed
/// the request without reporting it.
fn class_of(server: &mut AskpassServer, token: &Token) -> Option<PromptClass> {
    let c = send(server, &request_bytes(WIRE_VERSION, &token.hex(), PROMPT));
    let mut prompts = server.poll();
    assert!(prompts.len() <= 1);
    let class = prompts.pop().map(|p| p.class);
    assert_eq!(reply_of(c), b"", "nothing is answered here");
    class
}

#[test]
fn a_peer_far_below_the_master_or_outside_it_is_closed() {
    // A chain of `n` ssh processes below the master; the peer is the last one's child.
    let chain = |n: i32| -> (i32, Vec<(i32, i32)>) {
        let parents = (0..n)
            .map(|k| (JUMP + k, if k == 0 { MASTER } else { JUMP + k - 1 }))
            .collect();
        (JUMP + n - 1, parents)
    };
    for (n, want) in [
        (1, Some(PromptClass::JumpHost)),
        (3, Some(PromptClass::JumpHost)),
        (8, Some(PromptClass::JumpHost)),
        (9, None),
    ] {
        let (parent, parents) = chain(n);
        let (_dir, mut server, token) = faked(TreeProc::boxed(&[Some(parent)], &parents, &[]));
        assert_eq!(class_of(&mut server, &token), want, "{n} hops");
    }
    // A parent outside the master's tree, up to init.
    let (_dir, mut server, token) =
        faked(TreeProc::boxed(&[Some(999)], &[(999, 998), (998, 1)], &[]));
    assert_eq!(class_of(&mut server, &token), None);
    // A parent whose own parent cannot be read and that the master does not list.
    let (_dir, mut server, token) =
        faked(TreeProc::boxed(&[Some(999)], &[], &[(MASTER, vec![JUMP])]));
    assert_eq!(class_of(&mut server, &token), None);
}

#[test]
fn a_jump_peer_whose_parent_changes_after_accept_is_closed() {
    // pid reuse: at accept the pid's parent is outside the master's tree; when the request is
    // complete the same pid is a child of the master's ProxyJump ssh.
    let (_dir, mut server, token) = faked(TreeProc::boxed(
        &[Some(999), Some(JUMP)],
        &[(JUMP, MASTER), (999, 1)],
        &[],
    ));
    assert_eq!(class_of(&mut server, &token), None);
    let (_dir, mut server, token) = faked(TreeProc::boxed(&[Some(JUMP)], &[(JUMP, MASTER)], &[]));
    assert_eq!(class_of(&mut server, &token), Some(PromptClass::JumpHost));
}

#[test]
fn under_hidepid_a_jump_hosts_child_is_found_below_the_master() {
    let own = rustix::process::getpid().as_raw_nonzero().get();
    // The jump ssh's stat readable, or hidden too: found through the children lists.
    for parents in [vec![(JUMP, MASTER)], vec![]] {
        let (_dir, mut server, token) = faked(TreeProc::boxed(
            &[None],
            &parents,
            &[(MASTER, vec![JUMP]), (JUMP, vec![own])],
        ));
        assert_eq!(
            class_of(&mut server, &token),
            Some(PromptClass::JumpHost),
            "{parents:?}"
        );
    }
    // Listed by no process below the master: closed.
    let (_dir, mut server, token) = faked(TreeProc::boxed(
        &[None],
        &[(JUMP, MASTER)],
        &[(MASTER, vec![JUMP]), (JUMP, vec![])],
    ));
    assert_eq!(class_of(&mut server, &token), None);
}

#[test]
fn a_private_group_is_the_users_own_memberless_group() {
    let passwd =
        "root:x:0:0::/root:/bin/sh\nu:x:1000:1000::/home/u:/bin/sh\nw:x:1001:1001::/w:/bin/sh\n";
    let group = "root:x:0:\nu:x:1000:\nw:x:1001:\nusers:x:100:u,w\n";
    assert_eq!(private_group(1000, 1000, passwd, group), Some(1000));
    // A shared group, a group with members, another name, a missing entry, a second account
    // with the gid as primary group, extra sources.
    assert_eq!(private_group(1000, 100, passwd, group), None);
    assert_eq!(private_group(1000, 1000, passwd, "u:x:1000:w\n"), None);
    assert_eq!(private_group(1000, 1000, passwd, "staff:x:1000:\n"), None);
    assert_eq!(private_group(1000, 1000, passwd, "w:x:1001:\n"), None);
    let shared = format!("{passwd}x:x:1002:1000::/x:/bin/sh\n");
    assert_eq!(private_group(1000, 1000, &shared, group), None);
    assert_eq!(
        private_group(1000, 1000, passwd, &format!("{group}+\n")),
        None
    );
    assert_eq!(
        private_group(1000, 1000, &format!("{passwd}+::::::\n"), group),
        None
    );
    assert_eq!(private_group(2000, 1000, passwd, group), None);
    assert_eq!(
        private_group(1000, 1000, passwd, "u:x:1000:\nu2:x:1000:\n"),
        None
    );
}

#[test]
fn a_folder_and_binary_writable_only_by_the_private_group_are_accepted() {
    let uid = rustix::process::getuid().as_raw();
    let dir = private_dir();
    let base = fs::canonicalize(dir.path()).unwrap();
    let bin = base.join("bin");
    let exe = bin.join("vr-ide");
    fs::create_dir(&bin).unwrap();
    fs::write(&exe, b"#!").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o775)).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o775)).unwrap();
    let gid = fs::metadata(&bin).unwrap().gid();
    assert_eq!(fs::metadata(&exe).unwrap().gid(), gid);
    check_exe(&exe, uid, Some(gid)).unwrap();

    let refusal = |private: Option<u32>| -> ExeRefused {
        let err = check_exe(&exe, uid, private).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        err.into_inner()
            .unwrap()
            .downcast_ref::<ExeRefused>()
            .unwrap()
            .clone()
    };
    // The same modes with a shared group (not the private one) or no private group: the
    // binary is named first, then the folder once the binary is fixed.
    for private in [None, Some(gid.wrapping_add(1))] {
        let r = refusal(private);
        assert_eq!(
            (r.path.as_path(), r.problem),
            (exe.as_path(), ExeProblem::GroupWritable)
        );
        assert_eq!(
            r.to_string(),
            format!(
                "{} is writable by its group; run `chmod g-w {}`",
                exe.display(),
                quote_argv(&[exe.clone().into_os_string()])
            )
        );
    }
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let r = refusal(None);
    assert_eq!(
        (r.path.as_path(), r.problem),
        (bin.as_path(), ExeProblem::GroupWritable)
    );
    assert!(r.to_string().ends_with(&format!(
        "run `chmod g-w {}`",
        quote_argv(&[bin.clone().into_os_string()])
    )));
    // Write for every account is refused even for the private group.
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o777)).unwrap();
    let r = refusal(Some(gid));
    assert_eq!(
        (r.path.as_path(), r.problem),
        (bin.as_path(), ExeProblem::OtherWritable)
    );
    assert!(r.to_string().ends_with(&format!(
        "run `chmod go-w {}`",
        quote_argv(&[bin.clone().into_os_string()])
    )));
}

#[test]
fn the_master_env_has_exactly_the_four_askpass_variables() {
    let (_dir, server, token) = started();
    let env = server.master_env(Path::new("/opt/vr-ide/bin/vr-ide"), &token);
    let names: Vec<_> = env.iter().map(|(k, _)| k.to_str().unwrap()).collect();
    assert_eq!(names, ASKPASS_ENV);
    assert_eq!(
        names,
        ["SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", ENV_SOCK, ENV_TOKEN]
    );
    assert_eq!(env[0].1, "/opt/vr-ide/bin/vr-ide");
    assert_eq!(env[1].1, "force");
    assert_eq!(env[2].1, server.socket_path().as_os_str());
    assert_eq!(env[3].1, OsString::from(token.hex().as_str()));
}

#[test]
fn replies_and_prompts_live_in_zeroized_buffers() {
    let _: fn(Replier, Secret) -> io::Result<()> = Replier::secret;
    // The request (with the prompt) is read into a zeroized buffer and classified there.
    let _: fn(&Client) -> &Zeroizing<Vec<u8>> = |c| &c.buf;
    let out = askpass_child::output(b"Ysecret").unwrap();
    let _: &Zeroizing<Vec<u8>> = &out;
}

#[test]
fn the_child_prints_only_a_y_reply() {
    assert_eq!(askpass_child::output(b"Yabc").unwrap().as_slice(), b"abc\n");
    assert_eq!(askpass_child::output(b"Yyes").unwrap().as_slice(), b"yes\n");
    assert!(askpass_child::output(b"N").is_none());
    assert!(askpass_child::output(b"").is_none());
    assert!(askpass_child::output(b"yabc").is_none());
}

#[test]
fn the_child_request_is_bounded_by_8_kib() {
    let token = Token::random().unwrap().hex();
    let req = askpass_child::request(token.as_bytes(), PROMPT).unwrap();
    assert_eq!(*req, request_bytes(WIRE_VERSION, &token, PROMPT));
    let room = MAX_REQUEST - request_bytes(WIRE_VERSION, &token, b"").len();
    assert!(askpass_child::request(token.as_bytes(), &vec![b'p'; room]).is_some());
    assert!(askpass_child::request(token.as_bytes(), &vec![b'p'; room + 1]).is_none());
    assert!(askpass_child::request(b"ab\ncd", PROMPT).is_none());
}

#[test]
fn the_askpass_exe_refuses_files_and_folders_others_can_write() {
    let uid = rustix::process::getuid().as_raw();
    let dir = private_dir();
    let base = fs::canonicalize(dir.path()).unwrap();
    let exe = base.join("bin/vr-ide");
    fs::create_dir(base.join("bin")).unwrap();
    fs::write(&exe, b"#!").unwrap();
    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    check_exe(&exe, uid, None).unwrap();

    fs::set_permissions(&exe, fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        check_exe(&exe, uid, None).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();

    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(
        check_exe(&exe, uid, None).is_err(),
        "a parent writable by others"
    );
    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(
        check_exe(&exe, uid, None).is_err(),
        "a sticky folder counts only when root owns it"
    );
    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        check_exe(&exe, uid + 1, None).is_err(),
        "owned by another account"
    );
    assert!(
        check_exe(&base.join("bin"), uid, None).is_err(),
        "not a regular file"
    );
    let link = base.join("link");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    assert!(
        check_exe(&link, uid, None).is_err(),
        "a link, not the resolved file"
    );
    // The running test binary: askpass_exe gives its resolved path exactly when check_exe with
    // the same account data accepts it.
    let running = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
    let private = private_group(
        uid,
        rustix::process::getgid().as_raw(),
        &fs::read_to_string("/etc/passwd").unwrap_or_default(),
        &fs::read_to_string("/etc/group").unwrap_or_default(),
    );
    match check_exe(&running, uid, private) {
        Ok(()) => assert_eq!(askpass_exe().unwrap(), running),
        Err(e) => assert_eq!(askpass_exe().unwrap_err().kind(), e.kind()),
    }
}

const FP: &str = "SHA256:YcNnzUl2F6WWQ+melgy8XGiXMZxUtUAAw6oUJVtzdT0";
const ASK: &str = "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";

/// ssh's unknown-host-key question (OpenSSH 9.6p1 shape, spike S2-1 (1)) for `host`, with
/// `middle` lines between the fingerprint line and the closing question.
fn host_key_prompt(host: &str, fp_line: &str, middle: &[&str]) -> String {
    let mut lines = vec![
        format!("The authenticity of host '{host} (192.0.2.10)' can't be established."),
        fp_line.to_owned(),
    ];
    lines.extend(middle.iter().map(|l| (*l).to_owned()));
    lines.push(ASK.to_owned());
    lines.join("\n")
}

fn fp_line() -> String {
    format!("ED25519 key fingerprint is {FP}.")
}

fn host_key_class() -> PromptClass {
    PromptClass::HostKey {
        key_type: String::from("ED25519"),
        fingerprint: String::from(FP),
    }
}

const NOT_KNOWN: &str = "This key is not known by any other names.";

#[test]
fn classify_matches_only_the_exact_spike_forms() {
    let key = AuthKind::Key {
        identity: PathBuf::from("/home/u/.ssh/id_example"),
    };
    let pw = entry();
    let k = entry_with(key, 22);
    let g = g_host();
    let c = |prompt: &str, e: &SavedConnection| classify(prompt, e, &g);
    assert_eq!(c("u@h's password: ", &pw), PromptClass::Password);
    assert_eq!(c("(u@h) Password: ", &pw), PromptClass::Password);
    assert_eq!(
        c("Enter passphrase for key '/home/u/.ssh/id_example': ", &k),
        PromptClass::Passphrase
    );
    // Not exactly the form: no trimming, no extra lines, no other names.
    for other in [
        "u@h's password:",
        "u@h's password:  ",
        " u@h's password: ",
        "u@h's password: \n",
        "U@h's password: ",
        "x@h's password: ",
        "u@other's password: ",
        "u@[h]:22's password: ",
        "(u@h) Password:",
        "(u@h) Verification code: ",
        "(u@h) u@h's password: ",
        "(u@h) Enter passphrase for key '/home/u/.ssh/id_example': ",
        "Password: ",
        "",
    ] {
        assert_eq!(c(other, &pw), PromptClass::Other, "{other:?}");
    }
    for other in [
        "Enter passphrase for key 'id_example': ",
        "Enter passphrase for key '/home/u/.ssh/id_other': ",
        "Enter passphrase for key '/home/u/.ssh/id_example':",
        "Enter passphrase for key '/home/u/.ssh/id_example': \nx",
        "Enter PIN for ED25519-SK key /home/u/.ssh/id_example: ",
    ] {
        assert_eq!(c(other, &k), PromptClass::Other, "{other:?}");
    }
    // A passphrase prompt on a connection without an identity file is not a passphrase.
    assert_eq!(
        c("Enter passphrase for key '/home/u/.ssh/id_example': ", &pw),
        PromptClass::Other
    );
    let relative = entry_with(
        AuthKind::Key {
            identity: PathBuf::from("id_example"),
        },
        22,
    );
    assert_eq!(
        c("Enter passphrase for key 'id_example': ", &relative),
        PromptClass::Other
    );
    // ssh -G names: the alias replaces the hostname; the entry's user must be ssh's user.
    let alias = g_host_with(Some("aliasx"), 22);
    assert_eq!(
        classify("u@aliasx's password: ", &pw, &alias),
        PromptClass::Password
    );
    assert_eq!(
        classify("u@h's password: ", &pw, &alias),
        PromptClass::Other
    );
    let mut other_user = g_host();
    other_user.user = String::from("x");
    assert_eq!(
        classify("x@h's password: ", &pw, &other_user),
        PromptClass::Other
    );
    let mut no_user = entry();
    no_user.user = None;
    assert_eq!(
        classify("x@h's password: ", &no_user, &other_user),
        PromptClass::Password
    );
    let mut empty = g_host();
    empty.user = String::new();
    assert_eq!(
        classify("@h's password: ", &no_user, &empty),
        PromptClass::Other
    );
}

#[test]
fn the_host_key_prompt_is_parsed_into_type_and_fingerprint() {
    let e = entry_with(AuthKind::Password, 2222);
    let g = g_host_with(None, 2222);
    let fp = fp_line();
    assert_eq!(
        classify(&host_key_prompt("[h]:2222", &fp, &[NOT_KNOWN]), &e, &g),
        host_key_class()
    );
    // Other names: heading plus four-space-indented lines; or no names line at all.
    let names = [
        "This host key is known by the following other names/addresses:",
        "    ~/.ssh/known_hosts:1: myalias",
        "    ~/.ssh/known_hosts:4: 192.0.2.11",
    ];
    assert_eq!(
        classify(&host_key_prompt("[h]:2222", &fp, &names), &e, &g),
        host_key_class()
    );
    assert_eq!(
        classify(&host_key_prompt("[h]:2222", &fp, &[]), &e, &g),
        host_key_class()
    );
    let sk = format!("ECDSA-SK key fingerprint is {FP}.");
    assert_eq!(
        classify(&host_key_prompt("[h]:2222", &sk, &[NOT_KNOWN]), &e, &g),
        PromptClass::HostKey {
            key_type: String::from("ECDSA-SK"),
            fingerprint: String::from(FP),
        }
    );
    // Malformed around the known parts.
    for middle in [
        &["This host key is known by the following other names/addresses:"][..],
        &[
            "This host key is known by the following other names/addresses:",
            "   three spaces",
        ],
        &[NOT_KNOWN, NOT_KNOWN],
        &[NOT_KNOWN, "extra"],
        &[""],
        &["+---[ED25519 256]--+"],
    ] {
        assert_eq!(
            classify(&host_key_prompt("[h]:2222", &fp, middle), &e, &g),
            PromptClass::Other,
            "{middle:?}"
        );
    }
    let no_question = host_key_prompt("[h]:2222", &fp, &[NOT_KNOWN]);
    let no_question = no_question.strip_suffix(ASK).unwrap();
    assert_eq!(classify(no_question, &e, &g), PromptClass::Other);
    let trailing = format!("{}\n", host_key_prompt("[h]:2222", &fp, &[NOT_KNOWN]));
    assert_eq!(classify(&trailing, &e, &g), PromptClass::Other);
    let crlf = host_key_prompt("[h]:2222", &fp, &[NOT_KNOWN]).replace('\n', "\r\n");
    assert_eq!(classify(&crlf, &e, &g), PromptClass::Other);
}

#[test]
fn the_fingerprint_is_sha256_with_exactly_43_characters() {
    let e = entry();
    let g = g_host();
    let body = FP.strip_prefix("SHA256:").unwrap();
    for line in [
        format!("ED25519 key fingerprint is {FP}. "),
        format!("ED25519 key fingerprint is {FP}.x"),
        format!("ED25519 key fingerprint is {FP}"),
        format!("ED25519 key fingerprint is {FP}A."),
        format!("ED25519 key fingerprint is SHA256:{}.", &body[1..]),
        format!("ED25519 key fingerprint is SHA256:{}=.", &body[1..]),
        format!("ED25519 key fingerprint is SHA256:{}-.", &body[1..]),
        format!("ED25519 key fingerprint is sha256:{body}."),
        String::from(
            "ED25519 key fingerprint is MD5:8e:63:9f:2a:00:11:22:33:44:55:66:77:88:99:aa:bb.",
        ),
        format!("ed25519 key fingerprint is {FP}."),
        format!(" ED25519 key fingerprint is {FP}."),
        format!("ED 25519 key fingerprint is {FP}."),
        format!("{} key fingerprint is {FP}.", "A".repeat(33)),
        format!("key fingerprint is {FP}."),
        format!("ED25519 key fingerprint is {FP}. ({FP})."),
    ] {
        assert_eq!(
            classify(&host_key_prompt("h", &line, &[NOT_KNOWN]), &e, &g),
            PromptClass::Other,
            "{line:?}"
        );
    }
    assert_eq!(
        classify(&host_key_prompt("h", &fp_line(), &[NOT_KNOWN]), &e, &g),
        host_key_class()
    );
}

/// ssh's fingerprint line as OpenSSH 10.x prints it: `"%s key fingerprint is: %s"`, a colon
/// after `is` and no final period (9.x: `"%s key fingerprint is %s."`).
fn fp_line_10() -> String {
    format!("ED25519 key fingerprint is: {FP}")
}

#[test]
fn the_openssh_10_host_key_question_is_recognized() {
    let e = entry_with(AuthKind::Password, 2222);
    let g = g_host_with(None, 2222);
    // The OpenSSH 10.2p1 question byte for byte as ssh hands it to askpass (argv[1],
    // SSH_ASKPASS_PROMPT unset), host and address replaced by placeholders.
    let captured = format!(
        "The authenticity of host '[h]:2222 ([192.0.2.10]:2222)' can't be established.\n\
         ED25519 key fingerprint is: {FP}\n\
         This key is not known by any other names.\n\
         Are you sure you want to continue connecting (yes/no/[fingerprint])? "
    );
    assert_eq!(classify(&captured, &e, &g), host_key_class());
    // The OpenSSH 9.6p1 question for the same host still matches.
    assert_eq!(
        classify(
            &host_key_prompt("[h]:2222", &fp_line(), &[NOT_KNOWN]),
            &e,
            &g
        ),
        host_key_class()
    );
    // The other optional lines keep their 9.x rules around the 10.x fingerprint line.
    let names = [
        "This host key is known by the following other names/addresses:",
        "    ~/.ssh/known_hosts:1: myalias",
    ];
    let dns = ["Matching host key fingerprint found in DNS.", NOT_KNOWN];
    for middle in [&[NOT_KNOWN][..], &names[..], &dns[..], &[][..]] {
        assert_eq!(
            classify(&host_key_prompt("[h]:2222", &fp_line_10(), middle), &e, &g),
            host_key_class(),
            "{middle:?}"
        );
    }
    let sk = format!("ECDSA-SK key fingerprint is: {FP}");
    assert_eq!(
        classify(&host_key_prompt("[h]:2222", &sk, &[NOT_KNOWN]), &e, &g),
        PromptClass::HostKey {
            key_type: String::from("ECDSA-SK"),
            fingerprint: String::from(FP),
        }
    );
    // A server's keyboard-interactive prompt reaches askpass behind ssh's `(<user>@<host>) `
    // prefix, so the same text from a server is never the host key question.
    assert_eq!(
        classify(&format!("(u@h) {captured}"), &e, &g),
        PromptClass::Other
    );
    // Another host's 10.x question is not this entry's.
    let other = captured.replace("'[h]:2222 ", "'[h2]:2222 ");
    assert_eq!(classify(&other, &e, &g), PromptClass::Other);
}

#[test]
fn the_openssh_10_question_with_verify_host_key_dns_is_recognized() {
    let e = entry_with(AuthKind::Password, 2222);
    let g = g_host_with(None, 2222);
    // OpenSSH 10.2p1 with VerifyHostKeyDNS yes (and ask, the same bytes) and no SSHFP record,
    // byte for byte as ssh hands it to askpass, host and address replaced by placeholders.
    let captured = format!(
        "The authenticity of host '[h]:2222 ([192.0.2.10]:2222)' can't be established.\n\
         ED25519 key fingerprint is: {FP}\n\
         No matching host key fingerprint found in DNS.\n\
         This key is not known by any other names.\n\
         Are you sure you want to continue connecting (yes/no/[fingerprint])? "
    );
    assert_eq!(classify(&captured, &e, &g), host_key_class());
    // The same text from a server, behind ssh's keyboard-interactive `(<user>@<host>) ` prefix.
    assert_eq!(
        classify(&format!("(u@h) {captured}"), &e, &g),
        PromptClass::Other
    );
    let other = captured.replace("'[h]:2222 ", "'[h2]:2222 ");
    assert_eq!(classify(&other, &e, &g), PromptClass::Other);
    // A key type already known for the host turns the question into ssh's different-type
    // form, which stays refused.
    let new_type = captured.replace(
        "can't be established.\n",
        "can't be established\nbut keys of different type are already known for this host.\n",
    );
    assert_eq!(classify(&new_type, &e, &g), PromptClass::Other);
}

#[test]
fn the_openssh_10_fingerprint_line_is_exact() {
    let e = entry();
    let g = g_host();
    let body = FP.strip_prefix("SHA256:").unwrap();
    for line in [
        // The two forms mixed: colon and period, or neither.
        format!("ED25519 key fingerprint is: {FP}."),
        format!("ED25519 key fingerprint is {FP}"),
        format!("ED25519 key fingerprint is:{FP}"),
        format!("ED25519 key fingerprint is:  {FP}"),
        format!("ED25519 key fingerprint is : {FP}"),
        format!("ED25519 key fingerprint is:: {FP}"),
        format!("ED25519 key fingerprint is: {FP} "),
        format!("ED25519 key fingerprint is: {FP}A"),
        format!("ED25519 key fingerprint is: SHA256:{}", &body[1..]),
        format!("ED25519 key fingerprint is: SHA256:{}=", &body[1..]),
        format!("ED25519 key fingerprint is: sha256:{body}"),
        String::from(
            "ED25519 key fingerprint is: MD5:8e:63:9f:2a:00:11:22:33:44:55:66:77:88:99:aa:bb",
        ),
        format!("ed25519 key fingerprint is: {FP}"),
        format!(" ED25519 key fingerprint is: {FP}"),
        format!("{} key fingerprint is: {FP}", "A".repeat(33)),
        format!("key fingerprint is: {FP}"),
        format!("ED25519 key fingerprint is: {FP} ({FP})"),
    ] {
        assert_eq!(
            classify(&host_key_prompt("h", &line, &[NOT_KNOWN]), &e, &g),
            PromptClass::Other,
            "{line:?}"
        );
    }
    assert_eq!(
        classify(&host_key_prompt("h", &fp_line_10(), &[NOT_KNOWN]), &e, &g),
        host_key_class()
    );
}

#[test]
fn the_host_key_prompt_must_name_the_entrys_host() {
    let fp = fp_line();
    let q = |host: &str, e: &SavedConnection, g: &GHost| {
        classify(&host_key_prompt(host, &fp, &[NOT_KNOWN]), e, g)
    };
    // Port 22: the bare hostname; another port: [hostname]:port; an alias: the alias as is.
    assert_eq!(q("h", &entry(), &g_host()), host_key_class());
    assert_eq!(q("[h]:22", &entry(), &g_host()), PromptClass::Other);
    let e2222 = entry_with(AuthKind::Password, 2222);
    assert_eq!(q("h", &e2222, &g_host_with(None, 2222)), PromptClass::Other);
    assert_eq!(
        q("[h]:2222", &e2222, &g_host_with(None, 2222)),
        host_key_class()
    );
    assert_eq!(
        q("aliasx", &e2222, &g_host_with(Some("aliasx"), 2222)),
        host_key_class()
    );
    assert_eq!(
        q("[h]:2222", &e2222, &g_host_with(Some("aliasx"), 2222)),
        PromptClass::Other
    );
    // Another host, a host with ESC or a BIDI override, a quote in the address part.
    for host in ["evil", "h\u{1b}[2J", "h\u{202e}", "hh", "h (x) (y"] {
        assert_eq!(q(host, &entry(), &g_host()), PromptClass::Other, "{host:?}");
    }
    let quote = format!(
        "The authenticity of host 'h (192.0.2.10') can't be established.\n{fp}\n{NOT_KNOWN}\n{ASK}"
    );
    assert_eq!(classify(&quote, &entry(), &g_host()), PromptClass::Other);
    let empty_addr =
        format!("The authenticity of host 'h ()' can't be established.\n{fp}\n{NOT_KNOWN}\n{ASK}");
    assert_eq!(
        classify(&empty_addr, &entry(), &g_host()),
        PromptClass::Other
    );
    // The address part: an IPv6 address with a scope, ssh's text for a proxied connection;
    // anything with spaces or parentheses is refused.
    for (address, ok) in [
        ("[fe80::1%eth0]:2222", true),
        ("<no hostip for proxy command>", true),
        ("x) (y", false),
        ("192.0.2.10 ", false),
        ("<no hostip>", false),
    ] {
        let prompt = format!(
            "The authenticity of host 'h ({address})' can't be established.\n{fp}\n{NOT_KNOWN}\n{ASK}"
        );
        let want = if ok {
            host_key_class()
        } else {
            PromptClass::Other
        };
        assert_eq!(classify(&prompt, &entry(), &g_host()), want, "{address:?}");
    }
    // ssh -G's port is not the entry's port: the dialog would show a port ssh does not use.
    assert_eq!(
        q("[h]:2222", &entry(), &g_host_with(None, 2222)),
        PromptClass::Other
    );
}

#[test]
fn the_host_key_prompt_allows_one_dns_line_only() {
    // VerifyHostKeyDNS lines (D-SSH2-10, D-SSH2-77): ssh's `"%s host key fingerprint found in
    // DNS."` with `Matching` or `No matching`. The `No matching` form is captured from OpenSSH
    // 10.2p1; the `Matching` form needs an SSHFP zone and is the sshconnect.c text.
    let fp = fp_line();
    let dns = "Matching host key fingerprint found in DNS.";
    let no_dns = "No matching host key fingerprint found in DNS.";
    let q = |middle: &[&str]| classify(&host_key_prompt("h", &fp, middle), &entry(), &g_host());
    assert_eq!(q(&[dns, NOT_KNOWN]), host_key_class());
    assert_eq!(q(&[dns]), host_key_class());
    assert_eq!(q(&[no_dns, NOT_KNOWN]), host_key_class());
    assert_eq!(q(&[no_dns]), host_key_class());
    for middle in [
        &[dns, dns, NOT_KNOWN][..],
        &[no_dns, no_dns, NOT_KNOWN],
        &[dns, no_dns, NOT_KNOWN],
        &[no_dns, dns, NOT_KNOWN],
        &[NOT_KNOWN, dns],
        &[NOT_KNOWN, no_dns],
        &["No Matching host key fingerprint found in DNS.", NOT_KNOWN],
        &["no matching host key fingerprint found in DNS.", NOT_KNOWN],
        &["No matching host key fingerprint found in DNS", NOT_KNOWN],
        &["No matching host key fingerprint found in DNS. ", NOT_KNOWN],
        &[" No matching host key fingerprint found in DNS.", NOT_KNOWN],
        &["No  matching host key fingerprint found in DNS.", NOT_KNOWN],
        &["Not matching host key fingerprint found in DNS.", NOT_KNOWN],
        &[
            "No matching host key fingerprint found in DNS.\r",
            NOT_KNOWN,
        ],
        &[
            "No matching host key fingerprint found in DNS. Matching",
            NOT_KNOWN,
        ],
    ] {
        assert_eq!(q(middle), PromptClass::Other, "{middle:?}");
    }
    // Keys of another type are already known for this host → Other. ssh's real shape (OpenSSH
    // 9.6p1 strings): line 1 ends without a period and the notice is its own line 2.
    let other_type_line = "but keys of different type are already known for this host.";
    for middle in [&[NOT_KNOWN][..], &[dns, NOT_KNOWN], &[]] {
        let mut lines = vec![
            String::from("The authenticity of host 'h (192.0.2.10)' can't be established"),
            other_type_line.to_owned(),
            fp.clone(),
        ];
        lines.extend(middle.iter().map(|l| (*l).to_owned()));
        lines.push(ASK.to_owned());
        let real = lines.join("\n");
        assert_eq!(
            classify(&real, &entry(), &g_host()),
            PromptClass::Other,
            "{real:?}"
        );
    }
    // The same notice on line 1 or after the fingerprint line → Other.
    let one_line = format!(
        "The authenticity of host 'h (192.0.2.10)' can't be established {other_type_line}\n\
         {fp}\n{NOT_KNOWN}\n{ASK}"
    );
    assert_eq!(classify(&one_line, &entry(), &g_host()), PromptClass::Other);
    assert_eq!(q(&[other_type_line, NOT_KNOWN]), PromptClass::Other);
}

#[test]
fn the_passphrase_prompt_matches_sshs_100_byte_cut_of_the_path() {
    // ssh prints `Enter passphrase for key '%.100s': `: C's precision cuts the path to its
    // first 100 bytes, also inside a multibyte character.
    let g = g_host();
    let key_at = |path: &str| {
        entry_with(
            AuthKind::Key {
                identity: PathBuf::from(path),
            },
            22,
        )
    };
    let ask = |path: &str| format!("Enter passphrase for key '{path}': ");
    // "/home/u/" (8) + dirs + "/id_example" (11).
    let at_100 = format!("/home/u/{}/id_example", "d".repeat(81));
    let at_101 = format!("/home/u/{}/id_example", "d".repeat(82));
    assert_eq!((at_100.len(), at_101.len()), (100, 101));
    let e100 = key_at(&at_100);
    assert_eq!(classify(&ask(&at_100), &e100, &g), PromptClass::Passphrase);
    assert_eq!(classify(&ask(&at_100[..99]), &e100, &g), PromptClass::Other);
    let e101 = key_at(&at_101);
    assert_eq!(
        classify(&ask(&at_101[..100]), &e101, &g),
        PromptClass::Passphrase
    );
    for other in [
        ask(&at_101),
        ask(&at_101[..99]),
        format!("Enter passphrase for key '{}…': ", &at_101[..100]),
        format!("Enter passphrase for key '{}': \n", &at_101[..100]),
    ] {
        assert_eq!(classify(&other, &e101, &g), PromptClass::Other, "{other:?}");
    }
    // A long path whose cut ends on a character boundary: the cut form matches.
    let boundary = format!("/home/u/{}/id_example", "é".repeat(46));
    assert!(boundary.is_char_boundary(100));
    assert_eq!(
        classify(&ask(&boundary[..100]), &key_at(&boundary), &g),
        PromptClass::Passphrase
    );
    // A cut inside a character: ssh's prompt is not UTF-8, so the server closes it before
    // classify; no UTF-8 text stands in for it.
    let split = format!("/home/u/x{}/id_example", "é".repeat(46));
    assert!(!split.is_char_boundary(100));
    assert!(std::str::from_utf8(&split.as_bytes()[..100]).is_err());
    let e_split = key_at(&split);
    for other in [
        ask(&split),
        ask(&split[..99]),
        ask(&split[..101]),
        ask(&String::from_utf8_lossy(&split.as_bytes()[..100])),
    ] {
        assert_eq!(
            classify(&other, &e_split, &g),
            PromptClass::Other,
            "{other:?}"
        );
    }
}

#[test]
fn a_polled_prompt_carries_only_its_class() {
    let (_dir, mut server, token) = started();
    let secret_like = b"(u@h) Verification code: canary-4711";
    let c = send(
        &server,
        &request_bytes(WIRE_VERSION, &token.hex(), secret_like),
    );
    let prompts = server.poll();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].class, PromptClass::Other);
    let shown = format!("{prompts:?}");
    assert!(!shown.contains("canary"), "{shown}");
    assert!(!shown.contains("Verification"), "{shown}");
    drop(prompts);
    drop(c);
    // The host-key question is classified against the registered entry's names.
    let fp = fp_line();
    let c = send(
        &server,
        &request_bytes(
            WIRE_VERSION,
            &token.hex(),
            host_key_prompt("h", &fp, &[NOT_KNOWN]).as_bytes(),
        ),
    );
    let prompts = server.poll();
    assert_eq!(prompts[0].class, host_key_class());
    drop(prompts);
    drop(c);
}

#[test]
fn grants_give_at_most_one_secret_per_attempt() {
    let mut g = Grants::new(&AuthKind::Password, true);
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Secret(SecretKind::Password)
    );
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Refuse(Refusal::SecondSecret)
    );
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Refuse(Refusal::SecondSecret)
    );
    // A refused secret prompt also uses up the attempt's one secret prompt.
    let key = AuthKind::Key {
        identity: PathBuf::from("/k"),
    };
    let mut g = Grants::new(&key, true);
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Refuse(Refusal::WrongSecret)
    );
    assert_eq!(
        g.decide(&PromptClass::Passphrase),
        Decision::Refuse(Refusal::SecondSecret)
    );
    // A new attempt starts again.
    let mut g = Grants::new(&key, false);
    assert_eq!(
        g.decide(&PromptClass::Passphrase),
        Decision::Secret(SecretKind::Passphrase)
    );
}

#[test]
fn grants_match_the_secret_to_the_auth_kind() {
    let key = AuthKind::Key {
        identity: PathBuf::from("/k"),
    };
    let decide = |auth: &AuthKind, class: PromptClass| Grants::new(auth, true).decide(&class);
    assert_eq!(
        decide(&AuthKind::Password, PromptClass::Passphrase),
        Decision::Refuse(Refusal::WrongSecret)
    );
    assert_eq!(
        decide(&key, PromptClass::Password),
        Decision::Refuse(Refusal::WrongSecret)
    );
    assert_eq!(
        decide(&key, PromptClass::Passphrase),
        Decision::Secret(SecretKind::Passphrase)
    );
    for class in [PromptClass::Password, PromptClass::Passphrase] {
        assert_eq!(
            decide(&AuthKind::Default, class),
            Decision::Refuse(Refusal::DefaultAuth)
        );
    }
    for auth in [AuthKind::Default, AuthKind::Password, key] {
        assert_eq!(
            decide(&auth, PromptClass::Other),
            Decision::Refuse(Refusal::NotAsked)
        );
        assert_eq!(
            decide(&auth, PromptClass::OtherBuild),
            Decision::Refuse(Refusal::OtherBuild)
        );
    }
}

#[test]
fn grants_ask_the_host_key_only_for_a_user_started_attempt_before_any_secret() {
    let ask = Decision::AskHostKey {
        key_type: String::from("ED25519"),
        fingerprint: String::from(FP),
    };
    // User-started: asked once, then the password.
    let mut g = Grants::new(&AuthKind::Password, true);
    assert_eq!(g.decide(&host_key_class()), ask);
    assert_eq!(
        g.decide(&host_key_class()),
        Decision::Refuse(Refusal::SecondHostKey)
    );
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Secret(SecretKind::Password)
    );
    // After a secret prompt: refused.
    let mut g = Grants::new(&AuthKind::Password, true);
    g.decide(&PromptClass::Password);
    assert_eq!(
        g.decide(&host_key_class()),
        Decision::Refuse(Refusal::HostKeyAfterSecret)
    );
    // Automatic reconnect: never a dialog; Default auth may ask the host key.
    let mut g = Grants::new(&AuthKind::Password, false);
    assert_eq!(
        g.decide(&host_key_class()),
        Decision::Refuse(Refusal::HostKeyNotUserStarted)
    );
    assert_eq!(
        Grants::new(&AuthKind::Default, true).decide(&host_key_class()),
        ask
    );
}

#[test]
fn grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own() {
    let key = AuthKind::Key {
        identity: PathBuf::from("/k"),
    };
    for auth in [AuthKind::Default, AuthKind::Password, key] {
        for user_started in [true, false] {
            let mut g = Grants::new(&auth, user_started);
            for _ in 0..2 {
                assert_eq!(
                    g.decide(&PromptClass::JumpHost),
                    Decision::Refuse(Refusal::JumpHost),
                    "{auth:?} {user_started}"
                );
            }
        }
    }
    // A jump host's prompt neither uses up the attempt's one secret nor its host-key question.
    let mut g = Grants::new(&AuthKind::Password, true);
    g.decide(&PromptClass::JumpHost);
    assert!(matches!(
        g.decide(&host_key_class()),
        Decision::AskHostKey { .. }
    ));
    assert_eq!(
        g.decide(&PromptClass::Password),
        Decision::Secret(SecretKind::Password)
    );
    assert_eq!(
        g.decide(&PromptClass::JumpHost),
        Decision::Refuse(Refusal::JumpHost)
    );
}

#[test]
fn the_chmod_hint_quotes_and_sanitizes_the_path() {
    let hint = |path: &str, problem| {
        ExeRefused {
            path: PathBuf::from(path),
            problem,
        }
        .to_string()
    };
    assert_eq!(
        hint("/opt/my bin", ExeProblem::GroupWritable),
        "/opt/my bin is writable by its group; run `chmod g-w '/opt/my bin'`"
    );
    assert_eq!(
        hint("/opt/it's", ExeProblem::OtherWritable),
        "/opt/it's is writable by every account; run `chmod go-w '/opt/it'\\''s'`"
    );
    assert_eq!(
        hint("/opt/bin", ExeProblem::GroupWritable),
        "/opt/bin is writable by its group; run `chmod g-w /opt/bin`"
    );
    let shown = hint(
        "/opt/a\u{1b}[2J\u{202e}b;rm -rf ~",
        ExeProblem::GroupWritable,
    );
    assert_eq!(
        shown,
        "/opt/a^[[2J<U+202E>b;rm -rf ~ is writable by its group; \
         run `chmod g-w '/opt/a^[[2J<U+202E>b;rm -rf ~'`"
    );
    for problem in [
        ExeProblem::NotAFile,
        ExeProblem::NotAFolder,
        ExeProblem::OtherOwner,
        ExeProblem::GroupWritable,
        ExeProblem::OtherWritable,
    ] {
        let s = hint("/x\u{1b}]52;c;AA\u{7}\u{2066}\ny", problem);
        assert!(
            !s.chars().any(crate::ui::safe_text::is_unsafe_char),
            "{s:?}"
        );
    }
    let bytes = std::ffi::OsStr::from_bytes(b"/x\xff\x1b");
    let s = ExeRefused {
        path: PathBuf::from(bytes),
        problem: ExeProblem::GroupWritable,
    }
    .to_string();
    assert!(
        !s.chars().any(crate::ui::safe_text::is_unsafe_char),
        "{s:?}"
    );
}
