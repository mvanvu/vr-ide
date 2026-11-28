//! The in-process helper (testkit): connect, cut / heal / kill, path prefix.
//!
//! The helper's file operations are still stubs at this point of the build, so a round trip is
//! proven by the helper answering `Unsupported` (an `Rpc` error), which only the real server
//! thread can produce; the tests move to real operations as the server grows.
#![cfg(feature = "testkit")]

mod testkit {
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, Instant};

    use vr_proto::msg::Request;
    use vr_remote::error::RemoteError;
    use vr_remote::remote::{LinkState, Remote};
    use vr_remote::testkit::{self, ServerHandle};
    use vr_server::End;

    const T: Duration = Duration::from_secs(5);

    /// One request answered by the server (whatever the answer), or the error that stopped it.
    fn ask(r: &Remote, deadline: Duration) -> Result<(), RemoteError> {
        match r.call(
            Request::Stat {
                root: 1,
                rel: b"a.txt".to_vec(),
            },
            deadline,
        ) {
            Ok(_) | Err(RemoteError::Rpc(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn fixture() -> (tempfile::TempDir, Remote, ServerHandle) {
        let dir = tempfile::tempdir().unwrap();
        let (r, h) = testkit::remote(dir.path());
        (dir, r, h)
    }

    fn wait_until(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + T;
        while Instant::now() < end {
            if f() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn remote_connects_and_answers_calls() {
        let (_dir, r, h) = fixture();
        assert_eq!(r.state(), LinkState::Connected);
        assert_eq!(r.info().server, env!("CARGO_PKG_VERSION"));
        ask(&r, T).unwrap();
        r.shutdown(true);
        assert!(matches!(h.end(), End::Shutdown));
    }

    #[test]
    fn cut_holds_the_bytes_and_heal_delivers_them() {
        let (_dir, r, h) = fixture();
        h.cut();
        let r2 = r.clone();
        let call = thread::spawn(move || ask(&r2, T));
        // Nothing comes back while the link is cut, and nobody sees an error.
        thread::sleep(Duration::from_millis(300));
        assert!(!call.is_finished());
        assert_eq!(r.state(), LinkState::Connected);
        h.heal();
        call.join().unwrap().unwrap();
    }

    #[test]
    fn a_cut_call_times_out_with_its_deadline() {
        let (_dir, r, h) = fixture();
        h.cut();
        let res = ask(&r, Duration::from_millis(200));
        assert!(matches!(res, Err(RemoteError::Timeout)), "{res:?}");
        h.heal();
    }

    #[test]
    fn kill_ends_the_link_and_the_server_sees_a_drop() {
        let (_dir, r, h) = fixture();
        ask(&r, T).unwrap();
        h.kill();
        wait_until("the link to drop", || r.state() != LinkState::Connected);
        assert!(matches!(ask(&r, T), Err(RemoteError::Disconnected)));
        assert!(matches!(h.end(), End::Dropped(_)));
    }

    #[test]
    fn a_silent_link_stalls_the_client() {
        let dir = tempfile::tempdir().unwrap();
        let mut o = testkit::session_options();
        o.ping_every = Duration::from_millis(50);
        o.stall_after = Duration::from_millis(300);
        let (r, h) = testkit::remote_with(dir.path(), None, o);
        h.cut();
        wait_until("the stall", || r.state() == LinkState::Stalled);
    }

    #[test]
    fn remote_at_shows_server_paths_beneath_the_prefix() {
        let server = tempfile::tempdir().unwrap();
        let tree = server.path().join("tree");
        let install = server.path().join("install");
        std::fs::create_dir(&tree).unwrap();
        std::fs::create_dir(&install).unwrap();
        let (r, _h) = testkit::remote_at(&install, &tree);
        // The helper's own HOME is outside the prefix, so the client sees the fallback root.
        assert_eq!(r.info().home, Path::new("/"));
        let (plain, _h2) = testkit::remote(&install);
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
            && home.is_absolute()
        {
            assert_eq!(plain.info().home, home);
        }
    }
}
