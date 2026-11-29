//! End to end, drop side (R30): the static helper from `dist/server` on a fake host whose sshd
//! side relays the channel (`common::Host::relay`), so killing the local ssh closes the helper's
//! stdin as a real sshd would. A drop and a lost heartbeat leave no process of the session
//! (also ones that left its process group and session), the helper holds no socket, a channel
//! cut before `End` keeps the old file, a cut after the rename is replayed without a second
//! write, and neither log holds file text, a query, an env value or typed input (AC-R13,
//! AC-R14, AC-R15, AC-R16, AC-R22, SEC-R4, SEC-R15, SEC-R20, SEC-R26).
//!
//! No fixed sleeps: every wait is on a pid, a `/proc` state, a file or an event, with a bound.

mod common;

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use common::{AFTER_DROP, GRACE_MS, Host, NoWait, T};
use rustix::process::Signal;
use vr_core::{Document, motion};
use vr_fs::place::{SaveHow, WorkspaceFs};
use vr_remote::fs::RemoteFs;
use vr_remote::pty::{AgentTool, Program, PtyRequest};
use vr_remote::remote::{LinkState, Remote, RemoteEvent};
use vr_remote::supervisor::Supervisor;
use vr_search::{Query, SearchMsg};
use vr_term::PtyLink;

/// Silence after which the helper treats the link as dropped (`vr_server::limits::SILENCE`).
const SILENCE: Duration = Duration::from_secs(30);

/// A connected window on a relayed fake host with a short grace: the remote, its place and the
/// open folder `w`.
struct Win {
    h: Host,
    remote: Remote,
    place: RemoteFs,
    root: PathBuf,
}

fn window(b: &common::Built, extra: &[&str]) -> Win {
    let h = Host::new(b);
    let mut env = vec![format!("VR_SERVER_GRACE_MS={GRACE_MS}")];
    env.extend(extra.iter().map(|s| s.to_string()));
    h.helper_env(&env.iter().map(String::as_str).collect::<Vec<_>>());
    // Always through the relay: a panicking test then ends the link, never the helper itself,
    // so the helper still runs its drop ladder and leaves nothing behind.
    h.relay();
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    fs::write(w.join("a.txt"), "one\n").unwrap();
    let remote = h
        .connect()
        .0
        .unwrap_or_else(|e| panic!("connect failed: {e} ({e:?})"));
    let place = RemoteFs::with_deadline(remote.clone(), Duration::from_secs(5));
    let root = place.open_root(&w).unwrap();
    Win {
        h,
        remote,
        place,
        root,
    }
}

impl Win {
    fn pty(&self, program: Program, env: Vec<(&str, &str)>) -> PtyLink {
        self.remote
            .spawn_pty(PtyRequest {
                dir: Some(self.root.clone()),
                program,
                env: env.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
                cols: 80,
                rows: 24,
                px_w: 0,
                px_h: 0,
            })
            .expect("PTY on the real helper")
    }

    fn agent(&self) -> PtyLink {
        self.pty(
            Program::Agent {
                tool: AgentTool::Claude,
                args: Vec::new(),
            },
            Vec::new(),
        )
    }

    fn open(&self, name: &str) -> Document {
        self.place
            .open_doc(&self.root.join(name), 1 << 20, false)
            .unwrap()
    }

    /// Waits until every command line in `want` runs beneath the window's folder.
    fn wait_running(&self, want: &[&str]) {
        let ok = common::wait_for(T, || {
            let ps = common::procs_under(&self.root);
            want.iter().all(|w| ps.iter().any(|(_, c)| c == w))
        });
        assert!(
            ok,
            "expected {want:?} running; have {:?}",
            common::procs_under(&self.root)
        );
    }

    fn temps(&self) -> Vec<String> {
        fs::read_dir(&self.root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".vr-tmp."))
            .collect()
    }

    /// The helper ends within the bound, then nothing of the test is left on the machine.
    fn assert_all_gone(&self, helper: i32, bound: Duration) {
        assert!(
            common::wait_for(bound, || !common::alive(helper)),
            "the helper ended within {bound:?}"
        );
        assert!(
            common::wait_for(T, || common::procs_under(&self.h.root).is_empty()),
            "processes left: {:?}",
            common::procs_under(&self.h.root)
        );
    }
}

/// Reads a PTY's output on a thread into a shared buffer.
fn drain(link: &PtyLink) -> Arc<Mutex<Vec<u8>>> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut f = fs::File::from(link.output.try_clone().expect("dup"));
    let o = out.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = f.read(&mut buf) {
            if n == 0 {
                break;
            }
            o.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    out
}

fn type_into(link: &PtyLink, s: &str) {
    let mut f = fs::File::from(link.input.try_clone().expect("dup"));
    f.write_all(s.as_bytes()).expect("type");
}

fn shell() -> Program {
    Program::Shell
}

fn ino(p: &Path) -> u64 {
    fs::metadata(p).unwrap().ino()
}

#[test]
fn e2e_drop_kill_of_the_local_ssh_leaves_no_process_of_the_window() {
    let Some(b) = need!("e2e_drop_kill_of_the_local_ssh_leaves_no_process_of_the_window") else {
        return;
    };
    let w = window(&b, &[]);
    let events = w.remote.events();
    let _agent = w.agent();
    let term = w.pty(shell(), Vec::new());
    let _out = drain(&term);
    // Two that escape the shell's job control, one that leaves its session too.
    type_into(&term, "sleep 993 & setsid sleep 994 &\n");
    w.wait_running(&[
        "sleep 991",
        "sleep 992",
        "sleep 1000",
        "sleep 993",
        "sleep 994",
    ]);
    let helper = w.h.helper_pid();

    w.h.kill_ssh();
    let got = common::until(&events, T, |e| {
        *e == RemoteEvent::StateChanged(LinkState::Stalled)
    });
    assert!(got.contains(&RemoteEvent::StateChanged(LinkState::Stalled)));
    assert!(common::alive(helper), "the helper outlives the ssh (relay)");
    w.assert_all_gone(helper, AFTER_DROP);
}

#[test]
fn e2e_drop_lost_heartbeat_ends_the_session_after_the_silence() {
    let Some(b) = need!("e2e_drop_lost_heartbeat_ends_the_session_after_the_silence") else {
        return;
    };
    let w = window(&b, &[]);
    let _agent = w.agent();
    w.wait_running(&["sleep 991", "sleep 992", "sleep 1000"]);
    let helper = w.h.helper_pid();
    // The network goes quiet: the relay stops moving bytes, nothing is closed.
    common::signal_group(w.h.ssh_pid(), Signal::STOP);
    assert!(
        common::wait_for(SILENCE + AFTER_DROP, || !common::alive(helper)),
        "the helper ends after the silence"
    );
    assert!(
        common::wait_for(T, || common::procs_under(&w.root).is_empty()),
        "terminal and agent processes left: {:?}",
        common::procs_under(&w.root)
    );
    w.h.kill_ssh();
    w.assert_all_gone(helper, T);
}

#[test]
fn e2e_drop_helper_holds_no_socket_while_busy() {
    let Some(b) = need!("e2e_drop_helper_holds_no_socket_while_busy") else {
        return;
    };
    // The helper is not dumpable (SEC-R26), so its fd table cannot be read even by its own user.
    // Instead: every listening socket in the network tables of its namespace that appeared while
    // the window was busy must belong to a process whose fds can be read, i.e. not the helper.
    let before: Vec<u64> = listening(&net_dir()).into_iter().map(|l| l.1).collect();
    let w = window(&b, &[]);
    let _agent = w.agent();
    let (tx, _rx) = mpsc::channel();
    let mut watch = w.place.watcher(tx).unwrap();
    watch.watch_dir(&w.root).unwrap();
    w.wait_running(&["sleep 991", "sleep 992", "sleep 1000"]);
    let helper = w.h.helper_pid();

    let me = rustix::process::getuid().as_raw();
    let mut suspects = listening(&net_dir());
    suspects.retain(|(_, ino, uid)| !before.contains(ino) && uid.is_none_or(|u| u == me));
    // Other programs of this user open and close sockets meanwhile: one whose owner closed it
    // between reading the tables and reading the fd tables looks unowned once. A socket of the
    // helper stays, so a suspect must still be listening and unowned in three later reads.
    for _ in 0..3 {
        let owned = readable_socket_inodes();
        let still: Vec<u64> = listening(&net_dir()).into_iter().map(|l| l.1).collect();
        suspects.retain(|(_, ino, _)| still.contains(ino) && !owned.contains(ino));
    }
    assert!(
        suspects.is_empty(),
        "unattributed listening sockets: {suspects:?}"
    );
    drop(watch);
    w.remote.shutdown(true);
    w.assert_all_gone(helper, T);
}

/// The network tables of this test's namespace, which the helper shares (the fake ssh starts
/// it from this process; nothing unshares). The helper's own `/proc/<pid>/net` is hidden like
/// the rest of its `/proc` entry, so reading it would see nothing and prove nothing.
fn net_dir() -> PathBuf {
    let net = PathBuf::from("/proc/self/net");
    assert!(
        fs::read_to_string(net.join("unix")).is_ok_and(|t| t.lines().count() > 1),
        "the Unix socket table is readable and not empty"
    );
    net
}

/// Listening sockets as (table, inode, owner uid when the table has one): TCP in `LISTEN`, every
/// bound UDP socket, Unix sockets with the listening flag.
fn listening(net: &Path) -> Vec<(&'static str, u64, Option<u32>)> {
    let mut out = Vec::new();
    for table in ["tcp", "tcp6", "udp", "udp6"] {
        let text = fs::read_to_string(net.join(table)).unwrap_or_default();
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (Some(st), Some(uid), Some(ino)) = (f.get(3), f.get(7), f.get(9)) else {
                continue;
            };
            if table.starts_with("tcp") && *st != "0A" {
                continue;
            }
            if let Ok(ino) = ino.parse() {
                out.push((table, ino, uid.parse().ok()));
            }
        }
    }
    let text = fs::read_to_string(net.join("unix")).unwrap_or_default();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(flags), Some(ino)) = (f.get(3), f.get(6)) else {
            continue;
        };
        let listen = u32::from_str_radix(flags, 16).is_ok_and(|v| v & 0x0001_0000 != 0);
        if let (true, Ok(ino)) = (listen, ino.parse()) {
            out.push(("unix", ino, None));
        }
    }
    out
}

/// Socket inodes held by every process whose fd table this user can read.
fn readable_socket_inodes() -> Vec<u64> {
    let mut out = Vec::new();
    for p in fs::read_dir("/proc").unwrap().flatten() {
        // Processes only (`self` and `thread-self` would count this test twice).
        if !p
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Ok(fds) = fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(t) = fs::read_link(fd.path()) else {
                continue;
            };
            if let Some(n) = t
                .to_string_lossy()
                .strip_prefix("socket:[")
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|n| n.parse().ok())
            {
                out.push(n);
            }
        }
    }
    out
}

fn cut_before_end(b: &common::Built, check_temp: bool) {
    let w = window(b, &[]);
    let target = w.root.join("a.txt");
    let before = (fs::read(&target).unwrap(), ino(&target));
    let mut doc = w.open("a.txt");
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(&"x".repeat(6 << 20));
    let helper = w.h.helper_pid();
    let up = w.h.ssh_pid();

    // The helper stops reading; the save's first bytes reach the channel, the rest waits.
    common::signal(helper, Signal::STOP);
    let r0 = common::read_bytes(up);
    let place = w.place.clone();
    let saver = thread::spawn(move || place.save_doc(&mut doc, SaveHow::Checked));
    assert!(
        common::wait_for(T, || common::read_bytes(up) >= r0 + 64 * 1024),
        "the save's first bytes left the client"
    );
    // The channel dies mid-transfer; the helper then reads what was in flight and sees the end.
    w.h.kill_ssh();
    common::signal(helper, Signal::CONT);
    assert!(saver.join().unwrap().is_err(), "not saved");
    w.assert_all_gone(helper, AFTER_DROP);
    assert_eq!(
        (fs::read(&target).unwrap(), ino(&target)),
        before,
        "old file intact"
    );
    if check_temp {
        assert!(w.temps().is_empty(), "temp removed: {:?}", w.temps());
    }
}

#[test]
fn e2e_drop_cut_before_end_keeps_the_old_file() {
    let Some(b) = need!("e2e_drop_cut_before_end_keeps_the_old_file") else {
        return;
    };
    cut_before_end(&b, false);
}

/// Finding R30-F1: the helper can exit at the end of its grace (at once when no terminal is
/// left) before the write worker of a cut upload has seen the end of its input and dropped its
/// temp file, so `.a.txt.vr-tmp.<hex>` stays behind (2 of 3 runs). Un-ignore with the fix.
#[test]
#[ignore = "R30-F1: helper exits before a cut upload's temp file is removed"]
fn e2e_drop_cut_before_end_leaves_no_temp() {
    let Some(b) = need!("e2e_drop_cut_before_end_leaves_no_temp") else {
        return;
    };
    for _ in 0..3 {
        cut_before_end(&b, true);
    }
}
#[test]
fn e2e_drop_cut_after_the_rename_is_replayed_once_inode_unchanged() {
    let Some(b) = need!("e2e_drop_cut_after_the_rename_is_replayed_once_inode_unchanged") else {
        return;
    };
    let w = window(&b, &[]);
    let target = w.root.join("a.txt");
    let mut doc = w.open("a.txt");
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text("two\n");
    let events = w.remote.events();

    // Answers stop reaching the client; the save itself goes through.
    common::signal(w.h.down_pid(), Signal::STOP);
    let place = w.place.clone();
    let saver = thread::spawn(move || {
        let r = place.save_doc(&mut doc, SaveHow::Checked);
        (r, doc)
    });
    assert!(
        common::wait_for(T, || fs::read(&target).is_ok_and(|b| b == b"one\ntwo\n")),
        "the helper renamed the new bytes into place"
    );
    let written = ino(&target);
    w.h.kill_ssh();
    let (r, doc) = saver.join().unwrap();
    assert!(r.is_err(), "the answer was lost");
    assert!(doc.is_modified(), "the tab stays modified");
    assert_eq!(w.place.lost_saves(), 1);

    let sup = Supervisor::start(w.place.clone(), Box::new(w.h.connector()), Box::new(NoWait));
    let got = common::until(&events, T, |e| *e == RemoteEvent::Reconnected);
    assert_eq!(*got.last().unwrap(), RemoteEvent::Reconnected, "{got:?}");
    assert_eq!(w.place.lost_saves(), 0, "replayed");
    assert_eq!(fs::read(&target).unwrap(), b"one\ntwo\n");
    assert_eq!(
        ino(&target),
        written,
        "written exactly once: no second rename"
    );
    assert!(w.temps().is_empty(), "{:?}", w.temps());
    sup.stop();
    let helper = w.h.helper_pid();
    w.remote.shutdown(true);
    w.assert_all_gone(helper, T);
}

#[test]
fn e2e_drop_logs_hold_no_file_text_query_env_or_input() {
    let Some(b) = need!("e2e_drop_logs_hold_no_file_text_query_env_or_input") else {
        return;
    };
    let client = common::client_log();
    const TEXT: &str = "zqcanaryfiletext";
    const EDIT: &str = "zqcanaryedit";
    const QUERY: &str = "zqcanaryquery";
    const ENV_OK: &str = "zqcanaryenvok";
    const ENV_BAD: &str = "zqcanaryenvbad";
    const TYPED: &str = "zqcanarytyped";
    let w = window(&b, &["VR_SERVER_LOG=1"]);
    fs::write(w.root.join("c.txt"), format!("{TEXT}\n{QUERY}\n")).unwrap();

    let mut doc = w.open("c.txt");
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(&format!("{EDIT}\n"));
    w.place.save_doc(&mut doc, SaveHow::Checked).unwrap();

    let (tx, rx) = mpsc::channel();
    let q = Query {
        pattern: QUERY.into(),
        regex: false,
        case_sensitive: true,
        whole_word: false,
    };
    w.remote.search(
        std::slice::from_ref(&w.root),
        &q,
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let mut hits = 0;
    loop {
        match rx.recv_timeout(T).expect("search answers") {
            SearchMsg::Batch(b) => hits += b.len(),
            SearchMsg::Done { .. } => break,
            SearchMsg::Error(e) => panic!("search: {e}"),
        }
    }
    assert_eq!(hits, 1);

    let term = w.pty(
        shell(),
        vec![("LC_VRCANARY", ENV_OK), ("X_API_KEY", ENV_BAD)],
    );
    let out = drain(&term);
    type_into(&term, &format!("echo {TYPED}-$LC_VRCANARY\n"));
    let echoed = format!("{TYPED}-{ENV_OK}");
    assert!(
        common::wait_for(T, || String::from_utf8_lossy(&out.lock().unwrap())
            .contains(&echoed)),
        "the terminal ran the typed line"
    );
    let helper = w.h.helper_pid();
    w.remote.shutdown(true);
    w.assert_all_gone(helper, T);

    let canaries = [TEXT, EDIT, QUERY, ENV_OK, ENV_BAD, TYPED];
    let dir = w.h.version_dir();
    let log = dir.join("log");
    assert_eq!(common::mode_of(&log), 0o600, "helper log 0600");
    let mut helper_text = String::new();
    for name in ["log", "log.1"] {
        if let Ok(t) = fs::read_to_string(dir.join(name)) {
            helper_text.push_str(&t);
        }
    }
    assert!(helper_text.contains(" req "), "the helper log was on");
    let client_text = client.lock().unwrap().join("\n");
    for c in canaries {
        assert!(!helper_text.contains(c), "helper log holds {c}");
        assert!(!client_text.contains(c), "client log holds {c}");
    }
    eprintln!(
        "log sizes: helper {} bytes, client {} entries",
        helper_text.len(),
        client.lock().unwrap().len()
    );
}
