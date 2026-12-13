//! SEC-S1 and the recent remote list at the unit level: the target validator and the locked,
//! atomic list file. Nothing here connects anywhere.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::session_tests::eventually;

fn t(s: &str) -> Target {
    Target::parse(s).unwrap_or_else(|| panic!("{s:?} should be a target"))
}

// ---- SEC-S1 ---------------------------------------------------------------------------------

#[test]
fn sec_s1_refused_targets() {
    let long_host = "a".repeat(254);
    let long_user = format!("{}@h", "u".repeat(65));
    let refused = [
        "",
        " ",
        "-oProxyCommand=x",
        "-F/tmp/c",
        "a -p 1",
        "a\tb",
        "a\x1b[2Jb",
        "a\nb",
        "a\u{7f}",
        "a\u{85}b",
        "%h",
        "a%d",
        "a$HOME",
        "${HOME}",
        "u@-x",
        "-u@h",
        "u@h@h",
        "@h",
        "u@",
        "h:0",
        "h:65536",
        "h:+22",
        "h:-1",
        "h:",
        "h:22x",
        "h:000022",
        "\u{202e}h",
        "hé",
        "h/x",
        "h\\x",
        "h'x",
        "h\"x",
        "h`x`",
        "h;x",
        "h x",
        ".h",
        "_h",
        "::1",
        "[::1",
        "[]",
        "[h]",
        "[::1]x",
        "[::1%eth0]:22",
        "[::1]:0",
        "u@[::1]:99999",
        "h:22:22",
        long_host.as_str(),
        long_user.as_str(),
    ];
    for s in refused {
        assert!(Target::parse(s).is_none(), "{s:?} must be refused");
    }
}

#[test]
fn sec_s1_accepted_targets_and_their_text() {
    for s in [
        "h",
        "bob@h:2222",
        "[::1]:22",
        "u@[fe80::1]:2200",
        "[::1]",
        "web-1.example.com",
        "my_host",
        "10.0.0.5:22",
        "_svc.x@h",
        "h:65535",
        "h:1",
    ] {
        assert_eq!(t(s).as_str(), s);
    }
    assert!(t("web1").is_alias());
    assert!(!t("bob@web1").is_alias() && !t("web1:22").is_alias() && !t("[::1]").is_alias());
}

#[test]
fn the_words_ssh_gets_for_a_target() {
    let words = |s: &str| t(s).words();
    assert_eq!(words("web1"), ["web1"]);
    assert_eq!(words("bob@h"), ["bob@h"]);
    assert_eq!(words("bob@h:2222"), ["-p", "2222", "bob@h"]);
    assert_eq!(words("u@[fe80::1]:2200"), ["-p", "2200", "u@fe80::1"]);
    assert_eq!(words("ssh://bob@h:2222"), ["-p", "2222", "bob@h"]);
    assert_eq!(words("[::1]"), ["::1"]);
    assert_eq!(words("u@[::1]"), ["u@::1"]);
}

// ---- FU-RLOCK: one change of a recent list at a time, across windows ------------------------
// `flock` locks belong to an open file, so two threads that each open the lock file contend as
// two windows do.

/// The lock of the list at `file`, taken as another window would and held until dropped.
fn hold_list_lock(file: &Path) -> std::fs::File {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(remote_recent::lock_path(file).unwrap())
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    lock
}

/// Whether nobody holds the lock of the list at `file`, waiting out a child another test forked
/// while a change held it ([`eventually`]); a lock this process leaks, or one a child's
/// program keeps, stays held past the wait.
fn list_lock_free(file: &Path) -> bool {
    let lock = std::fs::File::open(remote_recent::lock_path(file).unwrap()).unwrap();
    eventually(|| {
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok()
    })
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Runs the change `f` until it is not refused as busy. The racing writers below loop with no
/// pause, which a window never does: one of them can be kept from the lock for longer than
/// [`remote_recent::LOCK_WAIT`] on a slow disk, and its change is then refused (the tested behaviour
/// of a stuck holder), not lost. Any other error fails the test.
fn until_not_busy<T>(f: impl Fn() -> std::io::Result<T>) -> T {
    for _ in 0..20 {
        match f() {
            Ok(v) => return v,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
    }
    panic!("the list stayed busy");
}

#[test]
fn rlock_two_windows_recording_at_once_both_keep_their_remote_workspaces() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for who in ["a", "b"] {
            let (file, start) = (&file, &start);
            s.spawn(move || {
                start.wait();
                for i in 0..remote_recent::MAX / 2 {
                    let e = remote_recent::Entry::new(
                        &format!("{who}{i}.example.com"),
                        vec![PathBuf::from("/srv/project-a")],
                    );
                    let e = e.unwrap();
                    until_not_busy(|| remote_recent::record(file, &e));
                }
            });
        }
    });
    let mut got: Vec<String> = remote_recent::load(&file)
        .into_iter()
        .map(|e| e.host)
        .collect();
    got.sort();
    let mut want: Vec<String> = (0..remote_recent::MAX / 2)
        .flat_map(|i| [format!("a{i}.example.com"), format!("b{i}.example.com")])
        .collect();
    want.sort();
    assert_eq!(got, want, "no write of one window is lost to the other's");
    assert_eq!(names_in(d.path()), ["remote-recent", "remote-recent.lock"]);
    assert!(list_lock_free(&file));
}

#[test]
fn rlock_forget_under_contention_removes_only_its_target() {
    let d = tempfile::tempdir().unwrap();
    let gone = t("bob@gone.example.com");
    let remote = d.path().join(remote_recent::FILE);
    let ws = |h: &str| remote_recent::Entry::new(h, vec![PathBuf::from("/srv/p")]).unwrap();
    for h in [
        "bob@gone.example.com",
        "keep.example.com",
        "ssh://bob@gone.example.com",
    ] {
        remote_recent::record(&remote, &ws(h)).unwrap();
    }
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        s.spawn(|| {
            start.wait();
            for i in 0..8 {
                until_not_busy(|| {
                    remote_recent::record(&remote, &ws(&format!("other{i}.example.com")))
                });
            }
        });
        s.spawn(|| {
            start.wait();
            until_not_busy(|| remote_recent::remove_target(&remote, &gone));
        });
    });
    let mut hosts: Vec<String> = remote_recent::load(&remote)
        .into_iter()
        .map(|e| e.host)
        .collect();
    hosts.sort();
    let mut want: Vec<String> = (0..8).map(|i| format!("other{i}.example.com")).collect();
    want.push("keep.example.com".to_string());
    want.sort();
    assert_eq!(hosts, want, "only the target's workspaces went");
}

#[test]
fn rlock_a_change_reads_the_list_only_once_it_holds_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let remote = d.path().join(remote_recent::FILE);
    // A stale temp of a window that died before its rename.
    std::fs::write(d.path().join(".remote-recent.tmp"), "half").unwrap();
    let held = hold_list_lock(&remote);
    let e = remote_recent::Entry::new("mine.example.com", vec![PathBuf::from("/srv/p")]).unwrap();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| remote_recent::record(&remote, &e));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished(), "the change waits for the holder");
        // The other window writes its change while it holds the lock, then lets go.
        remote_recent::write_records(&remote, &["theirs.example.com\t/srv/q".to_string()]).unwrap();
        drop(held);
        let got: Vec<String> = waiting
            .join()
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|e| e.host)
            .collect();
        assert_eq!(got, ["mine.example.com", "theirs.example.com"]);
    });
    assert_eq!(names_in(d.path()), ["remote-recent", "remote-recent.lock"]);
}

#[test]
fn rlock_a_stuck_holder_fails_the_change_in_time_and_nothing_is_written() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    remote_recent::write_records(&file, &["web1\t/srv/p".to_string()]).unwrap();
    let held = hold_list_lock(&file);
    let started = Instant::now();
    let mut ran = false;
    let err = remote_recent::with_lock(&file, Duration::from_millis(50), || {
        ran = true;
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert!(!ran, "nothing runs without the lock");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        remote_recent::LOCK_WAIT <= Duration::from_secs(2),
        "a window never waits long"
    );
    // The public change gives up the same way, within its wait, and leaves the file alone.
    let started = Instant::now();
    let e = remote_recent::Entry::new("web2", vec![PathBuf::from("/srv/p")]).unwrap();
    assert!(remote_recent::record(&file, &e).is_err());
    assert!(started.elapsed() < remote_recent::LOCK_WAIT + Duration::from_secs(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "web1\t/srv/p\n");
    drop(held);
    remote_recent::record(&file, &e).unwrap();
    assert_eq!(remote_recent::load(&file).len(), 2);
}

#[test]
fn rlock_the_lock_is_let_go_on_return_on_error_and_on_panic() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    remote_recent::with_lock(&file, Duration::from_millis(50), || Ok(())).unwrap();
    assert!(list_lock_free(&file));
    let err = remote_recent::with_lock(&file, Duration::from_millis(50), || {
        Err::<(), _>(std::io::Error::other("failed halfway"))
    });
    assert!(err.is_err());
    assert!(list_lock_free(&file));
    let panicked = std::panic::catch_unwind(|| {
        let _ = remote_recent::with_lock(
            &file,
            Duration::from_millis(50),
            || -> std::io::Result<()> { panic!("a bug while holding the lock") },
        );
    });
    assert!(panicked.is_err());
    assert!(list_lock_free(&file), "a panic does not keep the lock");
}

/// A child another thread forks while a change holds the lock (a terminal, a tool) keeps a
/// copy of the lock's descriptor until it execs: the lock is free once it has, while the
/// program it runs goes on (the descriptor is close-on-exec, so the program never holds it).
/// The program outlives the wait of [`list_lock_free`] by seconds, so a descriptor that is not
/// close-on-exec fails here even when the test thread is slow to check.
#[test]
fn rlock_a_child_forked_during_a_change_lets_the_lock_go_at_its_exec() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    let mut child = None;
    remote_recent::with_lock(&file, Duration::from_millis(50), || {
        child = Some(crate::session_tests::child_paused_before_exec_of(
            Duration::from_millis(300),
            &["/bin/sleep", "6"],
        ));
        Ok(())
    })
    .unwrap();
    assert!(
        list_lock_free(&file),
        "free once the child runs its program"
    );
    child.unwrap().join().unwrap();
}

#[test]
fn rlock_a_read_only_folder_fails_the_change_at_once() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        return; // root writes into a read-only folder all the same
    }
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join(remote_recent::FILE);
    remote_recent::write_records(&file, &["web1\t/srv/p".to_string()]).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let started = Instant::now();
    let ws = remote_recent::Entry::new("web2", vec![PathBuf::from("/srv/p")]).unwrap();
    let remote = remote_recent::record(&file, &ws);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(remote.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "no wait for a lock it cannot make"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "web1\t/srv/p\n");
    assert_eq!(names_in(&dir), ["remote-recent"]);
}

#[test]
fn rlock_a_lock_file_that_is_a_link_or_not_a_file_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    let victim = d.path().join("victim");
    std::fs::write(&victim, "keep me\n").unwrap();
    symlink(&victim, remote_recent::lock_path(&file).unwrap()).unwrap();
    let e = remote_recent::Entry::new("web1", vec![PathBuf::from("/srv/p")]).unwrap();
    assert!(remote_recent::record(&file, &e).is_err());
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me\n");
    assert!(!file.exists());
    let other = d.path().join("other-recent");
    std::fs::create_dir(remote_recent::lock_path(&other).unwrap()).unwrap();
    assert!(remote_recent::record(&other, &e).is_err());
    assert!(!other.exists());
}
