use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::*;
use crate::ssh_conn::askpass_child;

fn private_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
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
    server.register(&token, our_parent(), 7);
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
    match &p.asked {
        Asked::Text(t) => assert_eq!(t.as_bytes(), PROMPT),
        other => panic!("{other:?}"),
    }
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
        other,
        last_byte_off,
        token.hex().to_uppercase(),
        token.hex()[..31].to_owned(),
        format!("{}0", token.hex()),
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
    // Jump-host shape: the prompt comes from a grandchild of the master, so the peer's parent is
    // not the registered pid.
    let dir = private_dir();
    let mut server = AskpassServer::start(dir.path()).unwrap();
    let token = Token::random().unwrap();
    let own = rustix::process::getpid().as_raw_nonzero().get();
    server.register(&token, own, 1);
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
    assert!(t.elapsed() < Duration::from_secs(1));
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
    assert!(matches!(prompts[0].asked, Asked::OtherBuild));
    drop(prompts);
    assert_eq!(reply_of(c), b"");
}

#[test]
fn a_request_without_its_two_lines_is_closed() {
    let (_dir, mut server, token) = started();
    let only_version = send(&server, WIRE_VERSION.as_bytes());
    let no_prompt_line = send(
        &server,
        format!("{}\n{}", WIRE_VERSION, token.hex()).as_bytes(),
    );
    assert!(server.poll().is_empty());
    assert_eq!(reply_of(only_version), b"");
    assert_eq!(reply_of(no_prompt_line), b"");
}

#[test]
fn register_replaces_and_unregister_ends_only_its_token() {
    let (_dir, mut server, token) = started();
    let other = Token::random().unwrap();
    server.register(&other, our_parent(), 9);
    server.register(&token, our_parent(), 8);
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
}

#[test]
fn the_uid_check_admits_only_our_uid() {
    assert!(same_user(1000, 1000));
    assert!(!same_user(1001, 1000));
    assert!(!same_user(0, 1000));
}

#[test]
fn the_parent_pid_is_read_after_the_last_parenthesis() {
    assert_eq!(parse_stat_ppid(b"123 (ssh) S 456 123 123 0 -1"), Some(456));
    assert_eq!(parse_stat_ppid(b"123 (a) S 9 (b)) R 77 1 1"), Some(77));
    assert_eq!(parse_stat_ppid(b"123 (x"), None);
    assert_eq!(parse_stat_ppid(b"123 (x) S"), None);
    let own = rustix::process::getpid().as_raw_nonzero().get();
    assert_eq!(parent_pid(own), Some(our_parent()));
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
    assert_eq!(env[3].1, OsString::from(token.hex()));
}

#[test]
fn replies_and_prompts_live_in_zeroized_buffers() {
    fn holds_zeroizing(_: &Zeroizing<String>) {}
    let _: fn(Replier, Secret) -> io::Result<()> = Replier::secret;
    let asked = Asked::Text(Zeroizing::new(String::from("x")));
    if let Asked::Text(t) = &asked {
        holds_zeroizing(t);
    }
    assert_eq!(format!("{asked:?}"), "Text(1 bytes)");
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
    assert_eq!(req, request_bytes(WIRE_VERSION, &token, PROMPT));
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
    check_exe(&exe, uid).unwrap();

    fs::set_permissions(&exe, fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        check_exe(&exe, uid).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();

    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(check_exe(&exe, uid).is_err(), "a parent writable by others");
    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(
        check_exe(&exe, uid).is_err(),
        "a sticky folder counts only when root owns it"
    );
    fs::set_permissions(base.join("bin"), fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        check_exe(&exe, uid + 1).is_err(),
        "owned by another account"
    );
    assert!(
        check_exe(&base.join("bin"), uid).is_err(),
        "not a regular file"
    );
    let link = base.join("link");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    assert!(
        check_exe(&link, uid).is_err(),
        "a link, not the resolved file"
    );
    // The running test binary: askpass_exe gives its resolved path exactly when check_exe
    // accepts it (a build under a group-writable folder is refused).
    let running = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
    match check_exe(&running, uid) {
        Ok(()) => assert_eq!(askpass_exe().unwrap(), running),
        Err(e) => assert_eq!(askpass_exe().unwrap_err().kind(), e.kind()),
    }
}
