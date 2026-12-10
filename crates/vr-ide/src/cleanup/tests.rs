//! DC1 tests: the cleanup engine core (02_plan-cleanup.md §1, §5 AC-C4 proof plan: priority,
//! time box, pause). Tempdir fixtures only; fake clock and fake probes where time or machine
//! readings matter.

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::fsx::{self, Drained, Expect, Pending, TrashEntry, WalkOpts};
use super::probe::{self, Battery, Clock, Probes, Psi};
use super::throttle::{self, BATCH, Flow, Gate, Pace, Throttle, Unpaced};
use super::*;
use crate::supervise::watchdog::Watchdog;

// ---- fakes ----------------------------------------------------------------------------------

/// Time that moves only when someone sleeps (or a test advances it).
pub(crate) struct FakeClock {
    base: Instant,
    off: Mutex<Duration>,
}

impl FakeClock {
    pub(crate) fn new() -> Arc<FakeClock> {
        Arc::new(FakeClock {
            base: Instant::now(),
            off: Mutex::new(Duration::ZERO),
        })
    }
    pub(crate) fn advance(&self, d: Duration) {
        *self.off.lock().unwrap() += d;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.base + *self.off.lock().unwrap()
    }
    fn sleep(&self, d: Duration) {
        self.advance(d);
    }
}

/// Settable readings; every call is recorded with its thread.
pub(crate) struct FakeProbes {
    pub psi: Mutex<Psi>,
    /// Returned in turn before `psi` (baseline tests).
    pub psi_seq: Mutex<Vec<Psi>>,
    pub load: Mutex<Option<f32>>,
    pub cores: usize,
    pub battery: Mutex<Option<Battery>>,
    pub free: Mutex<Option<u64>>,
    pub heavy: Mutex<Option<bool>>,
    pub calls: Mutex<Vec<ThreadId>>,
    /// Folders [`Probes::commit_frees`] was asked about, in order.
    pub commits: Mutex<Vec<PathBuf>>,
}

impl Default for FakeProbes {
    fn default() -> Self {
        FakeProbes {
            psi: Mutex::new(Psi {
                io: Some(1.0),
                cpu: Some(5.0),
            }),
            psi_seq: Mutex::new(Vec::new()),
            load: Mutex::new(Some(0.5)),
            cores: 8,
            battery: Mutex::new(None),
            free: Mutex::new(Some(100 << 30)),
            heavy: Mutex::new(Some(false)),
            calls: Mutex::new(Vec::new()),
            commits: Mutex::new(Vec::new()),
        }
    }
}

impl FakeProbes {
    fn call(&self) {
        self.calls.lock().unwrap().push(std::thread::current().id());
    }
    fn set_psi(&self, io: f32, cpu: f32) {
        *self.psi.lock().unwrap() = Psi {
            io: Some(io),
            cpu: Some(cpu),
        };
    }
}

impl Probes for FakeProbes {
    fn free_bytes(&self, _: &Path) -> Option<u64> {
        self.call();
        *self.free.lock().unwrap()
    }
    fn commit_frees(&self, path: &Path, _stop: &AtomicBool) {
        self.commits.lock().unwrap().push(path.to_path_buf());
    }
    fn load1(&self) -> Option<f32> {
        self.call();
        *self.load.lock().unwrap()
    }
    fn cores(&self) -> usize {
        self.call();
        self.cores
    }
    fn psi(&self) -> Psi {
        self.call();
        let mut seq = self.psi_seq.lock().unwrap();
        if !seq.is_empty() {
            return seq.remove(0);
        }
        *self.psi.lock().unwrap()
    }
    fn battery(&self) -> Option<Battery> {
        self.call();
        *self.battery.lock().unwrap()
    }
    fn heavy_busy(&self) -> Option<bool> {
        self.call();
        *self.heavy.lock().unwrap()
    }
}

fn psi(io: f32, cpu: f32) -> Psi {
    Psi {
        io: Some(io),
        cpu: Some(cpu),
    }
}

struct Parts {
    clock: Arc<dyn Clock>,
    probes: Arc<FakeProbes>,
    input: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

fn parts(clock: Arc<dyn Clock>) -> Parts {
    Parts {
        clock,
        probes: Arc::new(FakeProbes::default()),
        input: Arc::new(AtomicU64::new(0)),
        stop: Arc::new(AtomicBool::new(false)),
    }
}

fn throttle(p: &Parts, deadline: Instant, baseline: Psi) -> Throttle {
    Throttle::with_baseline(
        Arc::clone(&p.clock),
        p.probes.clone(),
        Arc::clone(&p.input),
        Arc::clone(&p.stop),
        deadline,
        baseline,
    )
}

/// `n` empty files spread over folders of 1000 below `root`.
fn tree(root: &Path, n: usize) {
    for i in 0..n {
        let d = root.join(format!("d{}", i / 1000));
        if i % 1000 == 0 {
            std::fs::create_dir_all(&d).unwrap();
        }
        std::fs::File::create(d.join(format!("f{i}"))).unwrap();
    }
}

/// Field `n` (1-based, as proc(5) counts) of a /proc stat line.
fn stat_field(text: &str, n: usize) -> Option<String> {
    let rest = &text[text.rfind(')')? + 2..];
    rest.split_whitespace().nth(n - 3).map(str::to_string)
}

fn proc_stat(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn os(v: &[&str]) -> Vec<OsString> {
    v.iter().map(OsString::from).collect()
}

// ---- probe ----------------------------------------------------------------------------------

/// Review DC M2: the commit before a free-space reading (btrfs and ZFS give space back only at
/// a commit) finishes on a real folder, does nothing for a missing path, a file or a FIFO in
/// the folder's place (never blocking on it), and is bounded by its wait.
#[test]
fn commit_fs_commits_a_folder_and_never_blocks_on_a_fifo() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let wait = Duration::from_secs(30);
    let go = AtomicBool::new(false);
    assert!(committed(tmp.path(), wait, &go), "a folder is committed");
    assert!(!probe::commit_fs(&tmp.path().join("missing"), wait, &go));
    let file = tmp.path().join("file");
    std::fs::write(&file, b"x").unwrap();
    assert!(!probe::commit_fs(&file, wait, &go));
    let fifo = tmp.path().join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: mkfifo only reads the NUL-terminated path it is given.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let t = Instant::now();
    assert!(!probe::commit_fs(&fifo, wait, &go));
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

/// `commit_fs` on `dir`, tried again while another test's commit is in flight for a moment
/// (one at a time).
fn committed(dir: &Path, wait: Duration, stop: &AtomicBool) -> bool {
    (0..200).any(|_| {
        probe::commit_fs(dir, wait, stop) || {
            std::thread::sleep(Duration::from_millis(10));
            false
        }
    })
}

/// Review DC re-check: Stop and quit never wait for a commit. With Stop already set it returns
/// at once (a later commit without Stop still runs); Stop during a wait that would otherwise
/// last a minute ends it within a slice; a value, the wait's end or a sender that is gone end
/// it as before.
#[test]
fn commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let wait = Duration::from_secs(30);
    let stopped = AtomicBool::new(true);
    let t = Instant::now();
    assert!(!probe::commit_fs(tmp.path(), wait, &stopped));
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    let go = AtomicBool::new(false);
    assert!(
        committed(tmp.path(), wait, &go),
        "a commit without Stop still runs"
    );

    // A commit that never answers (the sender lives on, as a thread stuck in the kernel).
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let stop = Arc::new(AtomicBool::new(false));
    let setter = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            stop.store(true, Ordering::Relaxed);
        })
    };
    let t = Instant::now();
    assert_eq!(
        probe::recv_unless_stopped(&rx, Duration::from_secs(60), &stop),
        None
    );
    let took = t.elapsed();
    setter.join().unwrap();
    assert!(
        took >= Duration::from_millis(100) && took < Duration::from_secs(1),
        "{took:?}"
    );
    assert!(probe::STOP_SLICE <= Duration::from_millis(100));

    let go = AtomicBool::new(false);
    tx.send(true).unwrap();
    assert_eq!(
        probe::recv_unless_stopped(&rx, Duration::from_secs(60), &go),
        Some(true)
    );
    let t = Instant::now();
    assert_eq!(
        probe::recv_unless_stopped(&rx, Duration::from_millis(120), &go),
        None
    );
    assert!(
        t.elapsed() >= Duration::from_millis(120),
        "{:?}",
        t.elapsed()
    );
    drop(tx);
    assert_eq!(
        probe::recv_unless_stopped(&rx, Duration::from_secs(60), &go),
        None,
        "a sender that is gone ends the wait"
    );
}

#[test]
fn psi_some_avg10_is_read_from_the_some_line() {
    let text = "some avg10=12.50 avg60=3.00 avg300=1.00 total=99\n\
                full avg10=40.00 avg60=0.00 avg300=0.00 total=5\n";
    assert_eq!(probe::parse_psi_some(text), Some(12.5));
    assert_eq!(probe::parse_psi_some("full avg10=4.00\n"), None);
    assert_eq!(probe::parse_psi_some("some avg10=x\n"), None);
}

#[test]
fn proc_locks_device_is_hex_and_waiters_are_ignored() {
    // m10: device 0x103:0x02 = 259:2.
    let held = "1: FLOCK  ADVISORY  WRITE 4242 103:02:5555 0 EOF\n";
    assert!(probe::lock_line_matches(held, 259, 2, 5555));
    assert!(!probe::lock_line_matches(held, 103, 2, 5555), "not decimal");
    assert!(!probe::lock_line_matches(held, 259, 2, 5556));
    let waiter = "2: -> FLOCK  ADVISORY  WRITE 99 103:02:5555 0 EOF\n";
    assert!(!probe::lock_line_matches(waiter, 259, 2, 5555));
    let posix = "3: POSIX  ADVISORY  WRITE 99 103:02:5555 0 EOF\n";
    assert!(!probe::lock_line_matches(posix, 259, 2, 5555));
}

#[test]
fn a_held_flock_shows_in_proc_locks_and_a_missing_lock_file_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ai-dev-team-heavy.lock");
    let missing = dir.path().join("ai-dev-team-heavy.lock.2");
    let f = std::fs::File::create(&path).unwrap();
    let locks = || std::fs::read_to_string("/proc/locks").unwrap();
    assert!(!probe::file_locked(&locks(), &path), "not locked yet");
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    assert!(probe::file_locked(&locks(), &path));
    assert!(!probe::file_locked(&locks(), &missing));
    let probes = probe::SysProbes {
        heavy_locks: vec![path.clone(), missing],
        ..probe::SysProbes::new()
    };
    assert_eq!(probes.heavy_busy(), Some(true));
    drop(f);
    assert!(eventually(|| probes.heavy_busy() == Some(false)));
}

/// `cond` holds within 2 s. A child another test forks in the meantime holds a copy of every
/// open fd (a flock included) until its exec closes the CLOEXEC ones, so a lock dropped here
/// can stay held for a moment in the full parallel run.
fn eventually(cond: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The plugin's run-heavy.sh lock slots: `AI_DEV_TEAM_LOCK` (else `$TMPDIR` or `/tmp` with
/// run-heavy.sh's file name), then `.2`, `.3`, … for the other slots.
#[test]
fn heavy_lock_paths_match_the_heavy_runner() {
    let env = |k: &str| match k {
        "AI_DEV_TEAM_LOCK" => Some("/x/lk".to_string()),
        "AI_DEV_TEAM_SLOTS" => Some("3".to_string()),
        _ => None,
    };
    let ours = probe::heavy_lock_paths(env);
    assert_eq!(ours.len(), probe::MAX_HEAVY_SLOTS);
    assert_eq!(ours[0], Path::new("/x/lk"));
    assert_eq!(ours[1], Path::new("/x/lk.2"));
    assert_eq!(ours[2], Path::new("/x/lk.3"));
    let tmp = |k: &str| match k {
        "TMPDIR" => Some("/t".to_string()),
        "AI_DEV_TEAM_SLOTS" => Some("1".to_string()),
        _ => None,
    };
    assert_eq!(
        probe::heavy_lock_paths(tmp)[0],
        Path::new("/t").join("ai-dev-team-heavy.lock"),
        "same file name as run-heavy.sh"
    );
    assert_eq!(probe::HEAVY_LOCK_NAME, "ai-dev-team-heavy.lock");
    assert_eq!(
        probe::heavy_lock_paths(|_| None)[0],
        Path::new("/tmp").join(probe::HEAVY_LOCK_NAME)
    );
}

#[test]
fn battery_is_the_lowest_and_discharging_when_any_is() {
    let dir = tempfile::tempdir().unwrap();
    let put = |name: &str, kind: &str, cap: Option<&str>, status: &str| {
        let d = dir.path().join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("type"), format!("{kind}\n")).unwrap();
        std::fs::write(d.join("status"), format!("{status}\n")).unwrap();
        if let Some(c) = cap {
            std::fs::write(d.join("capacity"), format!("{c}\n")).unwrap();
        }
    };
    put("AC", "Mains", None, "");
    assert_eq!(probe::read_battery(dir.path()), None, "mains only");
    put("BAT0", "Battery", Some("80"), "Full");
    put("BAT1", "Battery", Some("25"), "Discharging");
    assert_eq!(
        probe::read_battery(dir.path()),
        Some(Battery {
            discharging: true,
            percent: 25
        })
    );
}

// ---- procscan -------------------------------------------------------------------------------

/// Tests that scan or start real processes run one at a time.
static REAL_PROC: Mutex<()> = Mutex::new(());

#[test]
fn procscan_sees_a_process_whose_cwd_is_under_a_folder() {
    // The non-dumpable child of the D149 test would make this whole-machine scan incomplete.
    let _one = REAL_PROC.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let busy = dir.path().join("wt");
    let idle = dir.path().join("other");
    std::fs::create_dir_all(busy.join("sub")).unwrap();
    std::fs::create_dir_all(&idle).unwrap();
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(busy.join("sub"))
        .spawn()
        .unwrap();
    let pid = child.id();
    // A process that is exiting right then (no command line any more, entries hidden: seen
    // here from other tests' and other runs' children) makes one scan incomplete, as it
    // should; the janitor's next pass looks again, and so does this test, a few times.
    // The product deadline (2 s) is not the subject here: on a machine busy with other builds a
    // whole-/proc read can outlast it, so this test gives the scan a long one.
    let deadline = Duration::from_secs(30);
    let mut seen = procscan::scan(Path::new("/proc"), fsx::euid(), deadline);
    for _ in 0..4 {
        if seen.complete {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
        seen = procscan::scan(Path::new("/proc"), fsx::euid(), deadline);
    }
    let _ = child.kill();
    let _ = child.wait();
    // A foreign process of the host the kernel hides (non-dumpable, not ours to read) keeps the
    // whole scan incomplete and fail-closed; this test is about the process it started.
    let mine = format!("/proc/{pid}/");
    assert!(
        !seen.unread.iter().any(|u| u.contains(&mine)),
        "our own child was not read: {:?}",
        seen.unread
    );
    let busy = busy.canonicalize().unwrap();
    let idle = idle.canonicalize().unwrap();
    assert!(seen.paths.iter().any(|p| p.starts_with(&busy)));
    assert!(!seen.paths.iter().any(|p| p.starts_with(&idle)));
    assert!(seen.comms.iter().any(|c| c == "sleep"));
    assert!(!seen.comms.iter().any(|c| c == "no-such-comm-x"));
    if seen.complete {
        assert!(seen.uses(&busy));
        assert!(!seen.uses(&idle));
        assert!(seen.runs("sleep"));
        assert!(!seen.runs("no-such-comm-x"));
    } else {
        // Fail closed: an incomplete scan claims everything is used.
        assert!(seen.uses(&idle));
    }
}

#[test]
fn procscan_matches_paths_named_in_arguments_at_a_path_boundary() {
    let seen = procscan::InUse {
        complete: true,
        cmdlines: vec![os(&["cargo", "--manifest-path=/a/wt/Cargo.toml"])],
        paths: vec![PathBuf::from("/b/x/file")],
        arg_paths: Vec::new(),
        comms: vec!["cargo".into()],
        unread: Vec::new(),
        protected: Vec::new(),
        workdirs: Vec::new(),
    };
    assert!(seen.uses(Path::new("/a/wt")));
    assert!(!seen.uses(Path::new("/a/w")), "not inside a longer name");
    assert!(seen.uses(Path::new("/b/x")));
    assert!(!seen.uses(Path::new("/b/xy")));
    let incomplete = procscan::InUse::default();
    assert!(
        incomplete.uses(Path::new("/nothing")),
        "incomplete blocks every path"
    );
    assert!(incomplete.runs("cargo"));
}

const PLAIN_STATUS: &str = "Name:\tx\nUid:\t1000\t1000\t1000\t1000\n\
                            Gid:\t1000\t1000\t1000\t1000\nCapPrm:\t0000000000000000\n\
                            CapEff:\t0000000000000000\n";

/// A fake `/proc/<pid>` of ours: cwd link, cmdline, comm, `status`, and `fd` / `maps` the
/// kernel refuses (mode 000 gives EACCES, as /proc does). Returns the refused entries, which
/// the caller makes readable again before the tempdir goes.
fn fake_refusing_process(proc_root: &Path, pid: &str, status: &str, args: &[&str]) -> Vec<PathBuf> {
    let p = proc_root.join(pid);
    std::fs::create_dir_all(p.join("fd")).unwrap();
    symlink("/visible/cwd", p.join("cwd")).unwrap();
    std::fs::write(p.join("cmdline"), args.join("\0")).unwrap();
    std::fs::write(p.join("comm"), "agent\n").unwrap();
    std::fs::write(p.join("status"), status).unwrap();
    std::fs::write(p.join("maps"), "").unwrap();
    let refused = vec![p.join("fd"), p.join("maps")];
    for r in &refused {
        std::fs::set_permissions(r, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    refused
}

fn readable_again(paths: &[PathBuf]) {
    for p in paths {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn procscan_counts_a_set_id_process_the_kernel_hides_by_what_stays_readable() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    // ssh-agent on this machine: setgid, so Gid shows a saved/effective id unlike the real one.
    let sgid = PLAIN_STATUS.replace("Gid:\t1000\t1000\t1000", "Gid:\t1000\t1000\t115");
    let refused = fake_refusing_process(&proc_root, "123", &sgid, &["/usr/bin/agent", "/wt/a"]);
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    readable_again(&refused);
    assert!(seen.complete, "{:?}", seen.unread);
    assert_eq!(seen.protected, ["123 agent (set-id)"]);
    assert!(
        seen.uses(Path::new("/visible/cwd")),
        "the readable cwd still counts"
    );
    assert!(seen.uses(Path::new("/wt")), "its command line still counts");
    assert!(!seen.uses(Path::new("/wt2")));
}

#[test]
fn procscan_counts_a_process_with_capabilities_the_kernel_hides() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    // systemd --user: CapPrm/CapEff hold cap_wake_alarm.
    let caps = PLAIN_STATUS.replace("CapEff:\t0000000000000000", "CapEff:\t0000000800000000");
    let refused = fake_refusing_process(&proc_root, "124", &caps, &["/lib/systemd/systemd"]);
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    readable_again(&refused);
    assert!(seen.complete, "{:?}", seen.unread);
    assert_eq!(seen.protected, ["124 agent (capabilities)"]);
}

#[test]
fn procscan_refusal_without_a_kernel_mark_keeps_the_scan_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    // Same uid, no set-id, no capability, entries owned by us: nothing explains the refusal,
    // so it may be a build holding a target.
    let refused = fake_refusing_process(&proc_root, "125", PLAIN_STATUS, &["/usr/bin/cargo"]);
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    readable_again(&refused);
    assert!(!seen.complete);
    assert!(seen.protected.is_empty());
    assert!(
        seen.unread
            .iter()
            .any(|u| u.starts_with("125: fd,maps refused")),
        "{:?}",
        seen.unread
    );
    assert!(
        seen.uses(Path::new("/any/target")),
        "incomplete blocks every path item"
    );
}

#[test]
fn procscan_set_id_process_with_an_unreadable_command_line_keeps_the_scan_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    let sgid = PLAIN_STATUS.replace("Gid:\t1000\t1000\t1000", "Gid:\t1000\t1000\t115");
    let mut refused = fake_refusing_process(&proc_root, "126", &sgid, &["/usr/bin/agent"]);
    let cmdline = proc_root.join("126/cmdline");
    std::fs::set_permissions(&cmdline, std::fs::Permissions::from_mode(0o000)).unwrap();
    refused.push(cmdline);
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    readable_again(&refused);
    assert!(!seen.complete);
    assert!(
        seen.unread.iter().any(|u| u.contains("cmdline")),
        "{:?}",
        seen.unread
    );
}

#[test]
fn procscan_does_not_read_processes_of_another_uid() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    // Unexplained refusal, but the process belongs to another uid: not read, not counted.
    let refused = fake_refusing_process(&proc_root, "127", PLAIN_STATUS, &["/wt/x"]);
    let seen = procscan::scan_in(
        &proc_root,
        fsx::euid().wrapping_add(1),
        procscan::FD_CAP,
        &no_origin(),
    );
    readable_again(&refused);
    assert!(seen.complete, "{:?}", seen.unread);
    assert!(!seen.uses(Path::new("/wt")));
}

#[test]
fn refusal_mark_reads_set_id_capabilities_and_foreign_entry_owners() {
    let uid = 1000;
    assert_eq!(
        procscan::refusal_mark(PLAIN_STATUS, uid, [1000, 1000]),
        None
    );
    let suid = PLAIN_STATUS.replace("Uid:\t1000\t1000", "Uid:\t1000\t0");
    assert_eq!(procscan::refusal_mark(&suid, uid, []), Some("set-id"));
    let prm = PLAIN_STATUS.replace("CapPrm:\t0000000000000000", "CapPrm:\t0000000000000400");
    assert_eq!(procscan::refusal_mark(&prm, uid, []), Some("capabilities"));
    // gpg-agent made itself non-dumpable: /proc shows its fd and maps as root's.
    assert_eq!(
        procscan::refusal_mark(PLAIN_STATUS, uid, [0, 0]),
        Some("non-dumpable")
    );
    // A vanished process has no status: nothing explains it.
    assert_eq!(procscan::refusal_mark("", uid, [1000]), None);
}

#[test]
fn procscan_odd_read_error_makes_the_scan_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    let odd = proc_root.join("456");
    std::fs::create_dir_all(&odd).unwrap();
    std::fs::write(odd.join("fd"), b"not a folder").unwrap();
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    assert!(!seen.complete);
    assert!(
        seen.unread.iter().any(|u| u.contains("456/fd")),
        "{:?}",
        seen.unread
    );
}

#[test]
fn procscan_past_the_fd_cap_is_incomplete() {
    let seen = procscan::scan_in(Path::new("/proc"), fsx::euid(), 0, &no_origin());
    assert!(!seen.complete);
}

fn no_origin() -> procscan::Origin {
    procscan::Origin::default()
}

#[test]
fn a_non_dumpable_server_started_with_a_relative_argument_in_a_target_keeps_the_scan_incomplete() {
    let _one = REAL_PROC.lock().unwrap_or_else(|e| e.into_inner());
    // D149, review finding 1: like `node server.js` (or this repo's NotDumpable vr-server run
    // from a worktree), the kernel hides its cwd, exe and fds, and its command line names the
    // target only relative to that hidden cwd.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("wt/target-qc/debug");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(
        target.join("server.py"),
        "import ctypes, time\n\
         ctypes.CDLL(None).prctl(4, 0, 0, 0, 0)\n\
         print('ready', flush=True)\n\
         time.sleep(30)\n",
    )
    .unwrap();
    let mut child = std::process::Command::new("/usr/bin/python3")
        .arg("server.py")
        .current_dir(&target)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "ready");
    // Only this process: a /proc of one entry that links to the real one.
    let proc_root = dir.path().join("proc");
    std::fs::create_dir(&proc_root).unwrap();
    let pid = child.id().to_string();
    symlink(Path::new("/proc").join(&pid), proc_root.join(&pid)).unwrap();
    let seen = procscan::scan_in(
        &proc_root,
        fsx::euid(),
        procscan::FD_CAP,
        &procscan::Origin::from_env(),
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(!seen.complete, "{seen:?}");
    assert!(
        seen.unread.iter().any(|u| u.starts_with(&format!("{pid} "))
            && u.ends_with("(non-dumpable): a relative path argument")),
        "{:?}",
        seen.unread
    );
    assert!(seen.uses(&target.canonicalize().unwrap()));
}

#[test]
fn plain_start_needs_an_absolute_or_system_program_and_no_relative_argument() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("sh"), "").unwrap();
    let sys = procscan::Origin {
        path_dirs: vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")],
        home: Some(home.clone()),
    };
    let start = |a: &[&str]| procscan::plain_start(&os(a), &sys);
    // ssh-agent, systemd --user, gpg-agent as they run on this machine.
    let agent = [
        "/usr/bin/ssh-agent",
        "-D",
        "-a",
        "/run/user/1000/openssh_agent",
    ];
    assert!(start(&agent).is_ok());
    assert!(start(&["/lib/systemd/systemd", "--user"]).is_ok());
    let gpg = ["sh", "--homedir", "/home/u/.gnupg", "--daemon"];
    assert_eq!(
        start(&gpg),
        Ok(Path::new("/usr/bin/sh").canonicalize().unwrap()),
        "a bare name resolves under /usr and its program counts as used"
    );
    assert_eq!(start(&["./x"]), Err("started by a relative path"));
    assert_eq!(
        start(&["target-qc/debug/vr-server"]),
        Err("started by a relative path")
    );
    assert_eq!(
        start(&["/usr/bin/node", "server.js"]),
        Err("a relative path argument")
    );
    // Round 2 m1: a relative path inside an option value names something below the cwd too.
    assert_eq!(
        start(&["/usr/bin/node", "--import=./target/x.js"]),
        Err("a relative path argument")
    );
    assert_eq!(
        start(&["/usr/bin/node", "--require=target/x.js"]),
        Err("a relative path argument")
    );
    assert!(start(&["/usr/bin/x", "--level=3", "--sock=/run/x", "-v"]).is_ok());
    let tool = bin.join("tool");
    assert_eq!(
        start(&[tool.to_str().unwrap()]),
        Err("a program under $HOME")
    );
    assert_eq!(
        start(&["no-such-program-x"]),
        Err("a bare program name not found in PATH")
    );
    let home_first = procscan::Origin {
        path_dirs: vec![bin.clone(), PathBuf::from("/usr/bin")],
        home: Some(home.clone()),
    };
    assert_eq!(
        procscan::plain_start(&os(&["sh"]), &home_first),
        Err("a bare program name outside /usr, /bin, /sbin and /lib*")
    );
    assert_eq!(procscan::plain_start(&[], &sys), Err("no command line"));
}

#[test]
fn a_systemd_helper_counts_only_under_a_plain_parent() {
    // D-DC1-9: `(sd-pam)` (non-dumpable, child of `systemd --user`) on this machine.
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    let parent = proc_root.join("200");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::write(parent.join("status"), PLAIN_STATUS).unwrap();
    let sgid = PLAIN_STATUS.replace("Gid:\t1000\t1000\t1000", "Gid:\t1000\t1000\t115");
    let status = format!("{sgid}PPid:\t200\n");
    let refused = fake_refusing_process(&proc_root, "201", &status, &["(sd-pam)"]);
    let scan = || procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    std::fs::write(parent.join("cmdline"), "/usr/lib/systemd/systemd\0--user\0").unwrap();
    let plain = scan();
    std::fs::write(parent.join("cmdline"), "/lib/systemd/systemd\0--user\0").unwrap();
    let lib = scan();
    std::fs::write(parent.join("cmdline"), "/usr/bin/systemd\0--user\0").unwrap();
    let usr_bin = scan();
    std::fs::write(parent.join("cmdline"), "./x\0").unwrap();
    let relative_parent = scan();
    // Round 2 m2: a parent that passes `plain_start` but is not `systemd --user`.
    std::fs::write(parent.join("cmdline"), "/usr/bin/bash\0").unwrap();
    let shell_parent = scan();
    std::fs::write(
        parent.join("cmdline"),
        "/usr/lib/systemd/systemd\0--system\0",
    )
    .unwrap();
    let system_parent = scan();
    std::fs::write(parent.join("cmdline"), "/opt/x/systemd\0--user\0").unwrap();
    let elsewhere_parent = scan();
    std::fs::write(parent.join("cmdline"), "/usr/lib/systemd/systemd\0--user\0").unwrap();
    std::fs::write(proc_root.join("201/cmdline"), "(sd pam)").unwrap();
    let odd_title = scan();
    readable_again(&refused);
    assert!(plain.complete, "{:?}", plain.unread);
    assert_eq!(plain.protected, ["201 agent (set-id, helper)"]);
    assert!(lib.complete, "{:?}", lib.unread);
    assert!(usr_bin.complete, "{:?}", usr_bin.unread);
    assert!(!relative_parent.complete);
    assert!(!shell_parent.complete, "a shell parent is not systemd");
    assert!(!system_parent.complete, "not the user manager");
    assert!(
        !elsewhere_parent.complete,
        "systemd outside the system folders"
    );
    assert!(!odd_title.complete);
}

#[test]
fn procscan_an_fd_link_that_cannot_be_read_makes_the_scan_incomplete() {
    // D147, review finding 7: the error is not dropped.
    let dir = tempfile::tempdir().unwrap();
    let proc_root = dir.path().join("proc");
    let p = proc_root.join("457");
    std::fs::create_dir_all(p.join("fd")).unwrap();
    std::fs::write(p.join("fd/3"), b"not a link").unwrap();
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    assert!(!seen.complete);
    assert!(
        seen.unread.iter().any(|u| u.contains("457/fd")),
        "{:?}",
        seen.unread
    );
}

#[test]
fn uses_matches_a_folder_named_through_a_link_on_either_side() {
    // Review finding 8.
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let real = base.join("real/wt");
    std::fs::create_dir_all(real.join("target")).unwrap();
    let link = base.join("link");
    symlink(base.join("real"), &link).unwrap();
    let seen = procscan::InUse {
        complete: true,
        paths: vec![real.join("target/x")],
        ..procscan::InUse::default()
    };
    assert!(
        seen.uses(&link.join("wt/target")),
        "a folder given through a link"
    );
    let proc_root = base.join("proc");
    let p = proc_root.join("458");
    std::fs::create_dir_all(&p).unwrap();
    let arg = format!("--manifest-path={}/wt/Cargo.toml", link.display());
    std::fs::write(p.join("cmdline"), format!("cargo\0{arg}\0")).unwrap();
    let seen = procscan::scan_in(&proc_root, fsx::euid(), procscan::FD_CAP, &no_origin());
    assert!(seen.complete, "{:?}", seen.unread);
    assert!(seen.uses(&real), "an argument naming it through a link");
    assert!(!seen.uses(&base.join("real/other")));
}

#[test]
fn maps_paths_keep_spaces_and_skip_anonymous_mappings() {
    let maps = "55d0-55d1 r--p 00000000 103:02 1234                      /usr/bin/a b\n\
                7f00-7f01 rw-p 00000000 00:00 0 \n\
                7f02-7f03 r-xp 00000000 103:02 77   /lib/x.so (deleted)\n\
                7ffd-7ffe rw-p 00000000 00:00 0                          [stack]\n";
    assert_eq!(
        procscan::map_paths(maps),
        [PathBuf::from("/usr/bin/a b"), PathBuf::from("/lib/x.so")]
    );
}

// ---- prio (AC-C4 priority) ------------------------------------------------------------------

#[test]
fn every_child_and_grandchild_runs_at_nice_19() {
    let dog = Watchdog::new();
    let mut cmd = prio::command(
        &os(&["sh", "-c", "sleep 30 & echo $$ $!; wait"]),
        Duration::from_secs(30),
    );
    cmd.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut sup = dog.spawn_shimmed(&mut cmd, prio::spawn_opts()).unwrap();
    let out = sup.child_mut().stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(out).read_line(&mut line).unwrap();
    let pids: Vec<u32> = line
        .split_whitespace()
        .map(|p| p.parse().unwrap())
        .collect();
    assert_eq!(pids.len(), 2, "{line:?}");
    for (who, pid) in [
        ("child", pids[0]),
        ("grandchild", pids[1]),
        ("shim", sup.pid()),
    ] {
        let stat = proc_stat(&format!("/proc/{pid}/stat")).unwrap();
        assert_eq!(
            stat_field(&stat, 19).as_deref(),
            Some("19"),
            "{who}: {stat}"
        );
    }
    assert!(sup.tracker().terminate());
    sup.wait().unwrap();
    let me = proc_stat("/proc/self/stat").unwrap();
    assert_ne!(
        stat_field(&me, 19).as_deref(),
        Some("19"),
        "vr-ide itself untouched"
    );
}

#[test]
fn the_worker_thread_lowers_only_itself() {
    let tid_nice = std::thread::spawn(|| {
        prio::lower_current_thread();
        let tid = rustix::thread::gettid().as_raw_nonzero().get();
        let stat = proc_stat(&format!("/proc/self/task/{tid}/stat")).unwrap();
        stat_field(&stat, 19)
    })
    .join()
    .unwrap();
    assert_eq!(tid_nice.as_deref(), Some("19"));
    let tid = rustix::thread::gettid().as_raw_nonzero().get();
    let mine = proc_stat(&format!("/proc/self/task/{tid}/stat")).unwrap();
    assert_ne!(
        stat_field(&mine, 19).as_deref(),
        Some("19"),
        "the caller keeps its nice"
    );
}

#[test]
fn a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s() {
    let dog = Watchdog::new();
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    // Ignores SIGTERM; its waits end with this test process, or after `FAKE_MAX_SECS` at most.
    let script = vr_core::testutil::tie_to_test(&format!(
        "trap '' TERM; echo $$ > '{}'; @TEST_WAIT_MAX@ & wait; @TEST_WAIT_MAX@",
        pidfile.display()
    ));
    let mut cmd = prio::command(&os(&["sh", "-c", &script]), Duration::from_secs(60));
    cmd.stdin(Stdio::null());
    let begun = Instant::now();
    let deadline = begun + Duration::from_millis(300);
    let end = prio::run(&dog, &mut cmd, deadline, &|| false).unwrap();
    let took = begun.elapsed();
    assert!(
        matches!(end, prio::ChildEnd::Ended { by_stop: false, .. }),
        "{end:?}"
    );
    // The child ignores TERM, so only the KILL after the grace can end it (lower bound); the
    // upper bound is a hang detector far below the child's own end (the test's end, or
    // `FAKE_MAX_SECS`).
    assert!(
        took >= prio::TERM_GRACE,
        "ended {took:?} after start, before the KILL"
    );
    assert!(
        took <= Duration::from_millis(300) + prio::TERM_GRACE + Duration::from_secs(10),
        "reaped {took:?} after start"
    );
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // The leader's exit queues a SIGKILL for the rest of its group; the signal is delivered, not
    // yet acted on, when `run` returns, so a loaded machine can still show the shell running
    // for a moment. It must be gone (or a zombie) soon, within a hang-detector deadline.
    let end = Instant::now() + Duration::from_secs(10);
    let gone = |st: &Option<String>| {
        st.as_ref()
            .is_none_or(|s| stat_field(s, 3).as_deref() == Some("Z"))
    };
    let mut st = proc_stat(&format!("/proc/{pid}/stat"));
    while !gone(&st) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        st = proc_stat(&format!("/proc/{pid}/stat"));
    }
    assert!(gone(&st), "the child is gone: {st:?}");
    assert!(dog.tracked().is_empty());
}

#[test]
fn a_pause_never_stops_a_running_child() {
    // B1: input pauses the pass, not the child; it stays runnable (not state T) and only Stop
    // ends it.
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    let script = format!("echo $$ > '{}'; exec sleep 30", pidfile.display());
    let p = parts(Arc::new(probe::RealClock));
    let mut th = throttle(&p, Instant::now() + Duration::from_secs(60), psi(1.0, 5.0));
    assert_eq!(th.before_item(), Gate::Go);
    let stop = Arc::clone(&p.stop);
    let runner = std::thread::spawn(move || {
        let dog = Watchdog::new();
        let mut cmd = prio::command(&os(&["sh", "-c", &script]), Duration::from_secs(60));
        cmd.stdin(Stdio::null());
        prio::run(
            &dog,
            &mut cmd,
            Instant::now() + Duration::from_secs(60),
            &|| stop.load(Ordering::Relaxed),
        )
    });
    let until = Instant::now() + Duration::from_secs(10);
    let pid: u32 = loop {
        if let Some(p) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break p;
        }
        assert!(Instant::now() < until, "the child started");
        std::thread::sleep(Duration::from_millis(10));
    };
    p.input.store(1, Ordering::Relaxed);
    // The pass sees the input on its next look and pauses.
    let before = Instant::now();
    let probe_pass = {
        let mut th2 = throttle(
            &p,
            Instant::now() + Duration::from_millis(400),
            psi(1.0, 5.0),
        );
        p.input.store(2, Ordering::Relaxed);
        th2.before_item()
    };
    assert_eq!(probe_pass, Gate::Stop, "paused until its own deadline");
    assert!(before.elapsed() >= Duration::from_millis(350));
    for _ in 0..10 {
        let st = proc_stat(&format!("/proc/{pid}/stat")).unwrap();
        let state = stat_field(&st, 3).unwrap();
        assert!(state == "S" || state == "R", "child state {state}");
        std::thread::sleep(Duration::from_millis(50));
    }
    p.stop.store(true, Ordering::Relaxed);
    let end = runner.join().unwrap().unwrap();
    assert!(
        matches!(end, prio::ChildEnd::Ended { by_stop: true, .. }),
        "{end:?}"
    );
}

// ---- throttle (AC-C4 pause) -----------------------------------------------------------------

/// Counts batches and adds real work time per batch.
struct Slow<'a> {
    inner: &'a mut Throttle,
    batches: &'a AtomicUsize,
    work: Duration,
}

impl Pace for Slow<'_> {
    fn batch(&mut self) -> Gate {
        let g = self.inner.batch();
        if g == Gate::Go {
            self.batches.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(self.work);
        }
        g
    }
    fn unlinked(&mut self, n: usize) -> Gate {
        self.inner.unlinked(n)
    }
}

#[test]
fn input_stops_walk_progress_within_1_s_and_it_resumes_after_2_s_idle() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path(), 20_000);
    let p = parts(Arc::new(probe::RealClock));
    let batches = Arc::new(AtomicUsize::new(0));
    let (b2, root) = (Arc::clone(&batches), dir.path().to_path_buf());
    let mut th = throttle(&p, Instant::now() + Duration::from_secs(60), psi(1.0, 5.0));
    let walker = std::thread::spawn(move || {
        let mut slow = Slow {
            inner: &mut th,
            batches: &b2,
            work: Duration::from_millis(40),
        };
        fsx::walk(&root, &WalkOpts::default(), &mut slow).unwrap()
    });
    std::thread::sleep(Duration::from_millis(300));
    p.input.store(1, Ordering::Relaxed);
    let typed = Instant::now();
    std::thread::sleep(Duration::from_secs(1));
    let at_1s = batches.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(800));
    let at_1_8s = batches.load(Ordering::Relaxed);
    assert_eq!(at_1s, at_1_8s, "no progress from 1 s after the input");
    while typed.elapsed() < Duration::from_millis(2800) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        batches.load(Ordering::Relaxed) > at_1_8s,
        "the walk resumed 2 s after the input"
    );
    p.stop.store(true, Ordering::Relaxed);
    let sum = walker.join().unwrap();
    assert!(sum.partial, "stopped early");
}

#[test]
fn no_new_item_starts_until_2_s_after_the_last_input() {
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let mut th = throttle(&p, clock.now() + Duration::from_secs(60), psi(1.0, 5.0));
    let t0 = clock.now();
    p.input.store(7, Ordering::Relaxed);
    assert_eq!(th.before_item(), Gate::Go);
    let waited = clock.now() - t0;
    assert!(
        waited >= throttle::INPUT_QUIET
            && waited < throttle::INPUT_QUIET + Duration::from_millis(100),
        "{waited:?}"
    );
    assert_eq!(th.flow(), Flow::Running);
    // Input seen by the UI thread before the pass started counts too.
    let t1 = clock.now();
    let mut th = throttle(&p, clock.now() + Duration::from_secs(60), psi(1.0, 5.0))
        .last_input_at(Some(t1 - Duration::from_millis(500)));
    assert_eq!(th.before_item(), Gate::Go);
    let waited = clock.now() - t1;
    assert!(
        waited >= Duration::from_millis(1500) && waited < Duration::from_millis(1600),
        "{waited:?}"
    );
}

#[test]
fn io_pressure_35_over_a_baseline_of_5_pauses_but_keeps_one_batch_per_second() {
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let mut th = throttle(&p, clock.now() + Duration::from_secs(600), psi(5.0, 5.0));
    // At the baseline: no wait at all.
    let t0 = clock.now();
    for _ in 0..100 {
        assert_eq!(th.batch(), Gate::Go);
    }
    assert_eq!(clock.now(), t0);
    p.probes.set_psi(35.0, 5.0);
    clock.advance(probe::PSI_EVERY);
    let t1 = clock.now();
    let mut paused_seen = false;
    for _ in 0..10 {
        assert_eq!(th.batch(), Gate::Go);
        paused_seen |= th.flow() == Flow::PausedBusy || clock.now() > t1;
    }
    let took = clock.now() - t1;
    assert!(paused_seen);
    assert!(
        took >= Duration::from_secs(9) && took <= Duration::from_millis(10_500),
        "10 batches under pressure took {took:?}: paused, but at least one per second"
    );
}

#[test]
fn pressure_10_points_up_slows_each_batch_by_100_ms() {
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let mut th = throttle(&p, clock.now() + Duration::from_secs(600), psi(5.0, 20.0));
    p.probes.set_psi(5.0, 35.0);
    let t0 = clock.now();
    for _ in 0..5 {
        assert_eq!(th.batch(), Gate::Go);
        assert_eq!(th.flow(), Flow::Slowed);
    }
    assert_eq!(clock.now() - t0, throttle::SLOW_SLEEP * 5);
}

#[test]
fn a_200k_scan_at_high_but_steady_pressure_finishes_within_its_box() {
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    p.probes.set_psi(80.0, 90.0);
    let mut th = throttle(&p, clock.now() + SCAN_BOX, psi(80.0, 90.0));
    let t0 = clock.now();
    let batches = 200_000usize.div_ceil(BATCH);
    for _ in 0..batches {
        assert_eq!(th.batch(), Gate::Go, "never stopped by its box");
        // Simulated work per batch.
        clock.advance(Duration::from_millis(10));
    }
    assert!(clock.now() - t0 < SCAN_BOX);
    assert_eq!(th.flow(), Flow::Running);
}

#[test]
fn the_baseline_is_the_median_of_three_reads_over_2_s() {
    let clock = FakeClock::new();
    let probes = FakeProbes::default();
    *probes.psi_seq.lock().unwrap() = vec![psi(10.0, 70.0), psi(50.0, 10.0), psi(20.0, 30.0)];
    let t0 = clock.now();
    let b = throttle::baseline(&*clock, &probes, &AtomicBool::new(false));
    assert_eq!(b, psi(20.0, 30.0));
    assert_eq!(clock.now() - t0, throttle::BASELINE_SPAN);
}

#[test]
fn unlinks_are_capped_at_512_per_100_ms() {
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let mut th = throttle(&p, clock.now() + Duration::from_secs(600), psi(1.0, 5.0));
    let t0 = clock.now();
    for _ in 0..(throttle::UNLINK_CAP * 4) {
        assert_eq!(th.unlinked(1), Gate::Go);
    }
    assert!(
        clock.now() - t0 >= throttle::UNLINK_WINDOW * 4,
        "{:?}",
        clock.now() - t0
    );
}

#[test]
fn stop_ends_a_paused_pass_at_once() {
    let p = parts(Arc::new(probe::RealClock));
    let mut th = throttle(&p, Instant::now() + Duration::from_secs(60), psi(1.0, 5.0));
    p.input.store(1, Ordering::Relaxed);
    let stop = Arc::clone(&p.stop);
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        stop.store(true, Ordering::Relaxed);
    });
    let begun = Instant::now();
    assert_eq!(th.before_item(), Gate::Stop);
    assert!(begun.elapsed() < Duration::from_millis(400));
    t.join().unwrap();
}

// ---- time boxes (AC-C4 box) -----------------------------------------------------------------

#[test]
fn run_deadline_is_the_sum_of_item_limits_capped_at_30_min() {
    let t = Instant::now();
    assert_eq!(
        run_deadline(t, &[ITEM_PROBE, ITEM_DRAIN]),
        t + ITEM_PROBE + ITEM_DRAIN
    );
    assert_eq!(
        run_deadline(t, &[ITEM_CACHE, ITEM_TOOL, ITEM_TOOL]),
        t + RUN_MAX
    );
    assert_eq!(
        child_wall(t, t + JANITOR_BOX),
        Some(JANITOR_BOX - prio::TERM_GRACE)
    );
    assert_eq!(child_wall(t, t + prio::TERM_GRACE), None);
}

#[test]
fn a_scan_walk_ends_at_its_60_s_box_on_fake_time() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path(), BATCH * 12);
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let t0 = clock.now();
    let mut th = throttle(&p, t0 + SCAN_BOX, psi(1.0, 5.0));
    struct Costly<'a>(&'a mut Throttle, Arc<FakeClock>);
    impl Pace for Costly<'_> {
        fn batch(&mut self) -> Gate {
            let g = self.0.batch();
            self.1.advance(Duration::from_secs(6));
            g
        }
        fn unlinked(&mut self, n: usize) -> Gate {
            self.0.unlinked(n)
        }
    }
    let sum = fsx::walk(
        dir.path(),
        &WalkOpts::default(),
        &mut Costly(&mut th, clock.clone()),
    )
    .unwrap();
    assert!(sum.partial, "the box ended it");
    assert!(clock.now() - t0 <= SCAN_BOX + Duration::from_secs(6));
    assert!(sum.entries < BATCH * 12 + 13);
}

#[test]
fn a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path(), 200_000);
    let p = parts(Arc::new(probe::RealClock));
    // Busy but not paused: slow mode makes the walk far longer than its box.
    p.probes.set_psi(16.0, 5.0);
    let begun = Instant::now();
    let mut th = throttle(&p, begun + Duration::from_secs(2), psi(5.0, 5.0));
    let sum = fsx::walk(dir.path(), &WalkOpts::default(), &mut th).unwrap();
    let took = begun.elapsed();
    assert!(sum.partial);
    assert!(took <= Duration::from_millis(2300), "{took:?}");
}

#[test]
fn a_janitor_pass_ends_at_its_60_s_box_on_fake_time() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let ctx = ctx_in(dir.path(), &p);
    fn endless(ctx: &Ctx, th: &mut Throttle, _: &mut log::Log) -> janitor::Done {
        while th.batch() == Gate::Go {
            ctx.clock.sleep(Duration::from_millis(250));
        }
        janitor::Done::default()
    }
    let t0 = clock.now();
    let r = janitor_pass(&ctx, endless);
    assert!(r.ran, "{r:?}");
    let took = clock.now() - t0;
    // The 2 s baseline, then the 60 s box.
    assert!(
        took >= JANITOR_BOX
            && took <= throttle::BASELINE_SPAN + JANITOR_BOX + Duration::from_millis(300),
        "{took:?}"
    );
}

fn ctx_in(base: &Path, p: &Parts) -> Ctx {
    Ctx {
        dir: base.join(DIR),
        clock: Arc::clone(&p.clock),
        probes: p.probes.clone(),
        input: Arc::clone(&p.input),
        stop: Arc::clone(&p.stop),
        last_input: None,
        settings: vr_config::CleanupSettings::default(),
        floor: 20 << 30,
        roots: Vec::new(),
        dog: Watchdog::new(),
        recheck: false,
    }
}

// ---- fsx ------------------------------------------------------------------------------------

#[test]
fn walk_counts_without_following_links_and_honours_budget_and_skip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::create_dir_all(root.join("target/debug")).unwrap();
    std::fs::write(root.join("a/b/f"), vec![7u8; 10_000]).unwrap();
    std::fs::write(root.join("target/debug/big"), vec![7u8; 50_000]).unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("o1"), b"x").unwrap();
    std::fs::write(outside.join("o2"), b"x").unwrap();
    symlink(&outside, root.join("link")).unwrap();
    let all = fsx::walk(&root, &WalkOpts::default(), &mut Unpaced).unwrap();
    // a, a/b, a/b/f, target, target/debug, target/debug/big, link.
    assert_eq!(all.entries, 7);
    assert!(!all.partial && !all.foreign);
    assert!(all.bytes >= 60_000);
    assert!(all.newest.is_some());
    let skip = |rel: &[u8], is_dir: bool| is_dir && rel == b"target";
    let some = fsx::walk(
        &root,
        &WalkOpts {
            max_entries: usize::MAX,
            skip: Some(&skip),
        },
        &mut Unpaced,
    )
    .unwrap();
    assert_eq!(some.entries, 4);
    assert!(some.bytes < 50_000);
    let few = fsx::walk(
        &root,
        &WalkOpts {
            max_entries: 2,
            skip: None,
        },
        &mut Unpaced,
    )
    .unwrap();
    assert!(few.partial && few.entries == 2);
    // The root itself is never followed when it is a link.
    assert!(fsx::walk(&root.join("link"), &WalkOpts::default(), &mut Unpaced).is_err());
}

#[test]
fn the_state_folder_must_be_private_and_real() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("state/cleanup");
    fsx::ensure_state_dir(&s).unwrap();
    assert!(fsx::state_dir_ok(&s));
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!fsx::state_dir_ok(&s));
    assert!(fsx::ensure_state_dir(&s).is_err());
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(!fsx::state_dir_ok(&s), "group bits alone are refused too");
    let link = dir.path().join("lnk");
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&s, &link).unwrap();
    assert!(!fsx::state_dir_ok(&link));
}

fn state_in(dir: &Path) -> PathBuf {
    let s = dir.join("state");
    fsx::ensure_state_dir(&s).unwrap();
    s
}

/// A folder with nested content, a read-only subfolder and a link to `outside`.
fn victim(parent: &Path, outside: &Path) -> PathBuf {
    let v = parent.join("node_modules");
    std::fs::create_dir_all(v.join("pkg/lib")).unwrap();
    std::fs::write(v.join("pkg/lib/a.js"), b"a").unwrap();
    std::fs::write(v.join("pkg/index.js"), b"i").unwrap();
    std::fs::create_dir_all(v.join("ro")).unwrap();
    std::fs::write(v.join("ro/f"), b"f").unwrap();
    std::fs::set_permissions(v.join("ro"), std::fs::Permissions::from_mode(0o500)).unwrap();
    symlink(outside, v.join("escape")).unwrap();
    v
}

#[test]
fn aside_then_drain_removes_the_folder_and_never_follows_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let outside = dir.path().join("keep");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious"), b"p").unwrap();
    let proj = dir.path().join("proj");
    let v = victim(&proj, &outside);
    let expect = Expect::of(&v).unwrap();
    let aside = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap();
    assert!(!v.exists());
    let name = aside.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with(fsx::ASIDE_PREFIX), "{name}");
    assert_eq!(
        aside.parent(),
        Some(proj.as_path()),
        "same folder, same file system"
    );
    let listed = fsx::trash_read(&state).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].dev, listed[0].ino), (expect.dev, expect.ino));
    assert_eq!(listed[0].path, aside);
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(
        matches!(&done[..], [Pending::Finished(_, Drained::Done { .. })]),
        "{done:?}"
    );
    assert!(!aside.exists());
    assert!(
        outside.join("precious").exists(),
        "the link was not followed"
    );
    assert!(fsx::trash_read(&state).unwrap().is_empty());
    let mode = std::fs::metadata(state.join(fsx::TRASH_LIST))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_folder_swapped_for_a_link_after_the_scan_is_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let outside = dir.path().join("keep");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious"), b"p").unwrap();
    let proj = dir.path().join("proj");
    let v = victim(&proj, &outside);
    let expect = Expect::of(&v).unwrap();
    std::fs::rename(&v, proj.join("moved")).unwrap();
    symlink(&outside, &v).unwrap();
    let e = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap_err();
    assert!(e.to_string().contains("changed since the scan"), "{e}");
    assert!(outside.join("precious").exists());
    assert!(
        std::fs::symlink_metadata(&v)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fsx::trash_read(&state).unwrap().is_empty(),
        "nothing listed"
    );
}

#[test]
fn a_folder_swapped_for_another_folder_after_the_scan_is_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let expect = Expect::of(&v).unwrap();
    // Same owner, same kind, another inode: not the folder the scan measured.
    std::fs::rename(&v, proj.join("moved")).unwrap();
    std::fs::create_dir(&v).unwrap();
    std::fs::write(v.join("new"), b"n").unwrap();
    let e = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap_err();
    assert!(e.to_string().contains("changed since the scan"), "{e}");
    assert!(v.join("new").exists());
    assert!(
        fsx::trash_read(&state).unwrap().is_empty(),
        "nothing listed"
    );
}

#[test]
fn a_crash_after_the_rename_is_finished_by_the_next_run() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let aside = fsx::aside(
        &state,
        &proj,
        v.file_name().unwrap(),
        Expect::of(&v).unwrap(),
    )
    .unwrap();
    // No drain: the process died here. The next pass (any window) finishes it.
    assert!(aside.exists());
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&done[..], [Pending::Finished(..)]), "{done:?}");
    assert!(!aside.exists());
}

#[test]
fn an_entry_whose_dev_ino_no_longer_match_is_dropped_without_deleting() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let other = dir.path().join(format!("{}x", fsx::ASIDE_PREFIX));
    std::fs::create_dir_all(other.join("inner")).unwrap();
    let real = Expect::of(&other).unwrap();
    fsx::trash_append(
        &state,
        &TrashEntry {
            path: other.clone(),
            dev: real.dev,
            ino: real.ino + 1,
            time: 1,
            restore: None,
        },
    )
    .unwrap();
    // A listed path that is not an aside name is never drained either.
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let pe = Expect::of(&plain).unwrap();
    fsx::trash_append(
        &state,
        &TrashEntry {
            path: plain.clone(),
            dev: pe.dev,
            ino: pe.ino,
            time: 1,
            restore: None,
        },
    )
    .unwrap();
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(
        matches!(&done[..], [Pending::Mismatch(_), Pending::Mismatch(_)]),
        "{done:?}"
    );
    assert!(other.join("inner").exists());
    assert!(plain.exists());
    assert!(fsx::trash_read(&state).unwrap().is_empty());
}

#[test]
fn a_stopped_drain_stays_listed_and_the_next_run_finishes_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = proj.join("target");
    tree(&v, 2000);
    let aside = fsx::aside(
        &state,
        &proj,
        v.file_name().unwrap(),
        Expect::of(&v).unwrap(),
    )
    .unwrap();
    struct StopAfter(usize);
    impl Pace for StopAfter {
        fn batch(&mut self) -> Gate {
            Gate::Go
        }
        fn unlinked(&mut self, _: usize) -> Gate {
            self.0 = self.0.saturating_sub(1);
            if self.0 == 0 { Gate::Stop } else { Gate::Go }
        }
    }
    let done = fsx::finish_pending(&state, &mut StopAfter(100)).unwrap();
    assert!(
        matches!(
            &done[..],
            [Pending::Left(_, Drained::Stopped { unlinked: 100 })]
        ),
        "{done:?}"
    );
    assert!(aside.exists());
    assert_eq!(fsx::trash_read(&state).unwrap().len(), 1);
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&done[..], [Pending::Finished(..)]), "{done:?}");
    assert!(!aside.exists());
    assert!(fsx::trash_read(&state).unwrap().is_empty());
}

fn ino(p: &Path) -> u64 {
    Expect::of(p).unwrap().ino
}

/// A fake mount id no real mount has.
const OTHER_MOUNT: u64 = u64::MAX - 7;

#[test]
fn walk_does_not_enter_a_bind_mount_of_the_same_file_system() {
    // Review finding 3. A real bind mount needs root or a user namespace (refused here:
    // `unshare -rm` → uid_map EPERM), so the seam gives `a` another mount id.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::write(root.join("a/b/f"), b"x").unwrap();
    std::fs::write(root.join("top"), b"x").unwrap();
    fsx::seam::fake_mount(ino(&root.join("a")), OTHER_MOUNT);
    let sum = fsx::walk(&root, &WalkOpts::default(), &mut Unpaced).unwrap();
    fsx::seam::clear();
    // `top` and the mountpoint `a` itself; nothing below it.
    assert_eq!(sum.entries, 2, "{sum:?}");
    assert!(sum.partial);
}

#[test]
fn drain_stops_at_a_bind_mount_and_removes_nothing_beyond_it() {
    // Review finding 3 (USER-8): the bind source's files must survive.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let aside = fsx::aside(
        &state,
        &proj,
        v.file_name().unwrap(),
        Expect::of(&v).unwrap(),
    )
    .unwrap();
    fsx::seam::fake_mount(ino(&aside.join("pkg")), OTHER_MOUNT);
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    fsx::seam::clear();
    assert!(
        matches!(&done[..], [Pending::Left(_, Drained::Failed { why, .. })] if why == "another mount inside"),
        "{done:?}"
    );
    assert!(aside.join("pkg/lib/a.js").exists());
    assert!(aside.join("pkg/index.js").exists());
}

#[test]
fn drain_refuses_an_unreadable_folder_on_another_mount_with_its_mode_untouched() {
    // Round 2 m3: the mount is checked on the O_PATH fd before any chmod.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let aside = fsx::aside(
        &state,
        &proj,
        v.file_name().unwrap(),
        Expect::of(&v).unwrap(),
    )
    .unwrap();
    let pkg = aside.join("pkg");
    fsx::seam::fake_mount(ino(&pkg), OTHER_MOUNT);
    std::fs::set_permissions(&pkg, std::fs::Permissions::from_mode(0o000)).unwrap();
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    fsx::seam::clear();
    let mode = std::fs::symlink_metadata(&pkg)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    std::fs::set_permissions(&pkg, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(&done[..], [Pending::Left(_, Drained::Failed { why, .. })] if why == "another mount inside"),
        "{done:?}"
    );
    assert_eq!(mode, 0o000, "the mode of the other mount's folder is kept");
    assert!(pkg.join("lib/a.js").exists());
}

#[test]
fn a_folder_swapped_between_the_check_and_the_rename_is_moved_back() {
    // Review finding 4.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let expect = Expect::of(&v).unwrap();
    let (v2, moved) = (v.clone(), proj.join("moved"));
    fsx::seam::set_hook(move |step| {
        if step == fsx::seam::Step::AsideChecked {
            std::fs::rename(&v2, &moved).unwrap();
            std::fs::create_dir(&v2).unwrap();
            std::fs::write(v2.join("fresh"), b"n").unwrap();
        }
    });
    let e = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap_err();
    fsx::seam::clear();
    assert!(e.to_string().contains("moved back"), "{e}");
    assert!(
        v.join("fresh").exists(),
        "the fresh folder is back at its name"
    );
    assert!(proj.join("moved/pkg/index.js").exists());
    let names: Vec<String> = std::fs::read_dir(&proj)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.starts_with(fsx::ASIDE_PREFIX)),
        "{names:?}"
    );
    assert!(
        fsx::trash_read(&state).unwrap().is_empty(),
        "nothing listed"
    );
}

#[test]
fn a_swapped_folder_that_cannot_go_back_at_once_is_moved_back_by_the_next_pass() {
    // Review finding 4: the rename back fails (the name is taken again); a marked entry
    // makes the next pass move it back, never drain it.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let expect = Expect::of(&v).unwrap();
    let (v2, moved) = (v.clone(), proj.join("moved"));
    fsx::seam::set_hook(move |step| match step {
        fsx::seam::Step::AsideChecked => {
            std::fs::rename(&v2, &moved).unwrap();
            std::fs::create_dir(&v2).unwrap();
            std::fs::write(v2.join("fresh"), b"n").unwrap();
        }
        fsx::seam::Step::AsideRenamed => std::fs::create_dir(&v2).unwrap(),
        fsx::seam::Step::DrainRootChecked => {}
    });
    let e = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap_err();
    fsx::seam::clear();
    assert!(e.to_string().contains("listed to move back"), "{e}");
    let listed = fsx::trash_read(&state).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].restore.as_deref(), Some(v.file_name().unwrap()));
    assert!(listed[0].path.join("fresh").exists());
    // Still taken: left for later, nothing removed.
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&done[..], [Pending::Left(..)]), "{done:?}");
    assert!(listed[0].path.join("fresh").exists());
    std::fs::remove_dir(&v).unwrap();
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&done[..], [Pending::Restored(_)]), "{done:?}");
    assert!(v.join("fresh").exists(), "moved back to its name");
    assert!(fsx::trash_read(&state).unwrap().is_empty());
}

#[test]
fn drain_checks_the_inode_of_the_folder_it_opens() {
    // Review finding 6: the aside folder is swapped between its check and its open.
    fsx::seam::clear();
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = victim(&proj, dir.path());
    let expect = Expect::of(&v).unwrap();
    let aside = fsx::aside(&state, &proj, v.file_name().unwrap(), expect).unwrap();
    let (a2, away) = (aside.clone(), proj.join("away"));
    fsx::seam::set_hook(move |step| {
        if step == fsx::seam::Step::DrainRootChecked {
            std::fs::rename(&a2, &away).unwrap();
            std::fs::create_dir(&a2).unwrap();
            std::fs::write(a2.join("fresh"), b"n").unwrap();
        }
    });
    let d = fsx::drain(&aside, expect.dev, expect.ino, &mut Unpaced);
    fsx::seam::clear();
    assert!(matches!(d, Drained::Failed { unlinked: 0, .. }), "{d:?}");
    assert!(
        aside.join("fresh").exists(),
        "the swapped-in folder is untouched"
    );
}

#[test]
fn drain_opens_own_folders_without_read_permission() {
    // Review finding 9: 0o000 and 0o300 folders are drained, not retried on every pass.
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    let v = proj.join("target");
    for (sub, mode) in [("none", 0o000), ("wx", 0o300)] {
        std::fs::create_dir_all(v.join(sub).join("inner")).unwrap();
        std::fs::write(v.join(sub).join("inner/f"), b"f").unwrap();
        std::fs::set_permissions(v.join(sub), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let aside = fsx::aside(
        &state,
        &proj,
        v.file_name().unwrap(),
        Expect::of(&v).unwrap(),
    )
    .unwrap();
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(
        matches!(&done[..], [Pending::Finished(_, Drained::Done { .. })]),
        "{done:?}"
    );
    assert!(!aside.exists());
}

// ---- lock, log, registry ----------------------------------------------------------------------

#[test]
fn one_pass_holds_the_run_lock_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let s = state_in(dir.path());
    let first = lock::RunLock::try_take(&s).unwrap().expect("free");
    assert!(lock::RunLock::try_take(&s).unwrap().is_none(), "held");
    let owner = std::fs::read_to_string(s.join(lock::RUN_OWNER)).unwrap();
    assert!(
        owner.starts_with(&format!("pid {} ", std::process::id())),
        "{owner}"
    );
    drop(first);
    assert!(eventually(|| lock::RunLock::try_take(&s)
        .unwrap()
        .is_some()));
    let mode = std::fs::metadata(s.join(lock::RUN_LOCK))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn the_log_is_private_escaped_and_keeps_14_days() {
    let dir = tempfile::tempdir().unwrap();
    let s = state_in(dir.path());
    assert_eq!(log::file_name(0), "log-19700101.txt");
    assert_eq!(log::file_name(86_400 * 365), "log-19710101.txt");
    let mut l = log::Log::open(&s, 3600 + 61, 0).unwrap();
    l.line(3600 + 61, "rm\nfake line\t\u{1b}[2J");
    // A folder name with a line or paragraph separator (U+2028, U+2029) cannot start a forged
    // result line in a viewer that breaks lines there.
    l.line(
        3600 + 62,
        "rm /p/a\u{2028}01:01:02 view: result \u{2029}Done",
    );
    let text = std::fs::read_to_string(l.path()).unwrap();
    assert_eq!(
        text,
        "01:01:01 rm\\nfake line\\t\\u{1b}[2J\n\
         01:01:02 rm /p/a\\u{2028}01:01:02 view: result \\u{2029}Done\n"
    );
    assert!(!text.contains(['\u{2028}', '\u{2029}']), "{text:?}");
    let mode = std::fs::metadata(l.path()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    for d in 1..=20 {
        std::fs::write(s.join(format!("log-202601{d:02}.txt")), "").unwrap();
    }
    std::fs::write(s.join("log-keep-me.txt"), "").unwrap();
    let gone = log::prune(&s, log::KEEP_DAYS);
    // 21 log files (the 1970 one included): the 7 oldest go.
    assert_eq!(gone.len(), 7, "{gone:?}");
    assert!(gone.contains(&"log-19700101.txt".to_string()));
    assert!(s.join("log-20260120.txt").exists());
    assert!(!s.join("log-20260106.txt").exists());
    assert!(s.join("log-20260107.txt").exists());
    assert!(s.join("log-keep-me.txt").exists(), "other names untouched");
    assert_eq!(
        log::quote_argv(&os(&[
            "docker",
            "image",
            "prune",
            "--filter",
            "until=168h",
            "a b"
        ])),
        "docker image prune --filter until=168h 'a b'"
    );
}

#[test]
fn the_registry_lists_live_windows_roots_and_drops_dead_ones() {
    let dir = tempfile::tempdir().unwrap();
    let s = state_in(dir.path());
    let odd = PathBuf::from("/home/u/odd\nname");
    registry::write_entry(&s, 111, &[PathBuf::from("/home/u/a"), odd.clone()]).unwrap();
    registry::write_entry(&s, 222, &[PathBuf::from("/home/u/b")]).unwrap();
    let alive = |pid: u32| pid == 111;
    let open = registry::open_roots(&s, &alive);
    assert!(open.complete);
    assert_eq!(open.roots, [PathBuf::from("/home/u/a"), odd]);
    assert!(
        !s.join(registry::OPEN_DIR).join("222").exists(),
        "dead entry removed"
    );
    let mode = std::fs::metadata(s.join(registry::OPEN_DIR).join("111"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(registry::pid_alive(std::process::id()));
    assert!(!registry::pid_alive(0));
}

#[test]
fn a_registry_that_cannot_be_read_in_full_holds_every_project_item() {
    // Review finding 5 (SEC-C5): fail closed.
    let dir = tempfile::tempdir().unwrap();
    let s = state_in(dir.path());
    let live = |_: u32| true;
    let none = registry::open_roots(&s, &live);
    assert!(none.complete, "no registry yet: nothing open, complete");
    assert!(!none.holds(Path::new("/home/u/x/target")));
    registry::write_entry(&s, 111, &[PathBuf::from("/home/u/a")]).unwrap();
    let ok = registry::open_roots(&s, &live);
    assert!(ok.holds(Path::new("/home/u/a/target")), "inside a root");
    assert!(ok.holds(Path::new("/home/u")), "around a root");
    assert!(!ok.holds(Path::new("/home/u/b/target")));
    // An entry that cannot be read (another window's, mode 000 here).
    let entry = s.join(registry::OPEN_DIR).join("222");
    std::fs::write(&entry, b"").unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o000)).unwrap();
    let bad = registry::open_roots(&s, &live);
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!bad.complete);
    assert!(bad.holds(Path::new("/home/u/b/target")), "every item held");
    // Round 2 m4: a root or an item named through a link still holds.
    let base = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(base.join("real/wt/target")).unwrap();
    symlink(base.join("real"), base.join("link")).unwrap();
    let via_link = registry::OpenRoots {
        roots: vec![base.join("link/wt")],
        complete: true,
    };
    assert!(
        via_link.holds(&base.join("real/wt/target")),
        "root via a link"
    );
    let real_root = registry::OpenRoots {
        roots: vec![base.join("real/wt")],
        complete: true,
    };
    assert!(
        real_root.holds(&base.join("link/wt/target")),
        "item via a link"
    );
    assert!(!real_root.holds(&base.join("real/other")));
    // A damaged entry, and one that left roots out.
    std::fs::write(&entry, b"zz\n").unwrap();
    assert!(!registry::open_roots(&s, &live).complete, "damaged");
    let many: Vec<PathBuf> = (0..=registry::MAX_ROOTS)
        .map(|i| PathBuf::from(format!("/r/{i}")))
        .collect();
    registry::write_entry(&s, 222, &many).unwrap();
    assert!(!registry::open_roots(&s, &live).complete, "roots left out");
    // The registry folder itself cannot be listed.
    let open = s.join(registry::OPEN_DIR);
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o000)).unwrap();
    let unlisted = registry::open_roots(&s, &live);
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!unlisted.complete);
}

#[test]
fn a_registry_entry_that_failed_to_write_is_written_again() {
    // Review finding 5: a full disk (here: a file where the registry folder goes) must not
    // leave the window unlisted for good.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let blocker = state.join(DIR).join(registry::OPEN_DIR);
    std::fs::create_dir_all(state.join(DIR)).unwrap();
    std::fs::write(&blocker, b"in the way").unwrap();
    let (mut app, _, _) = tick_app(&root, &state);
    app.settings.cleanup.team = vr_config::CleanupMode::Off;
    let t0 = Instant::now();
    tick(&mut app, t0);
    settle(&mut app, t0);
    assert!(app.cleanup.registry_roots.is_none(), "not written");
    std::fs::remove_file(&blocker).unwrap();
    tick(&mut app, t0 + Duration::from_secs(1));
    assert!(
        app.cleanup.registry_job.is_none(),
        "the retry waits {REGISTRY_RETRY:?}"
    );
    let later = t0 + REGISTRY_RETRY;
    tick(&mut app, later);
    settle(&mut app, later);
    let entry = blocker.join(std::process::id().to_string());
    assert!(entry.exists(), "written on the retry");
    assert!(app.cleanup.registry_roots.is_some());
}

// ---- gate and tick ----------------------------------------------------------------------------

#[test]
fn the_janitor_gate_needs_low_load_and_battery_unless_below_the_floor() {
    let probes = FakeProbes::default();
    let paths = [PathBuf::from("/x")];
    let floor = 20u64 << 30;
    assert_eq!(janitor_gate(&probes, &paths, floor), Ok(()));
    *probes.load.lock().unwrap() = Some(4.0);
    assert_eq!(
        janitor_gate(&probes, &paths, floor),
        Err(Hold::Load),
        "8 cores: 4.0 is half"
    );
    *probes.load.lock().unwrap() = Some(0.5);
    *probes.battery.lock().unwrap() = Some(Battery {
        discharging: true,
        percent: 29,
    });
    assert_eq!(janitor_gate(&probes, &paths, floor), Err(Hold::Battery));
    *probes.free.lock().unwrap() = Some(floor - 1);
    *probes.load.lock().unwrap() = Some(40.0);
    assert_eq!(
        janitor_gate(&probes, &paths, floor),
        Ok(()),
        "below the floor nothing holds it"
    );
}

fn tick_app(root: &Path, state: &Path) -> (App, Arc<FakeProbes>, Arc<FakeClock>) {
    let (mut app, _) = crate::app_tests::test_app(root);
    app.ai.state_dir = Some(state.to_path_buf());
    let probes = Arc::new(FakeProbes::default());
    let clock = FakeClock::new();
    app.cleanup.probes = probes.clone();
    app.cleanup.clock = clock.clone();
    (app, probes, clock)
}

/// Ticks until the running pass reported (real time, at most 10 s).
fn settle(app: &mut App, now: Instant) {
    let until = Instant::now() + Duration::from_secs(10);
    while app.cleanup.busy()
        || app.cleanup.registry_job.is_some()
        || app.cleanup.stamp_job.is_some()
    {
        tick(app, now);
        assert!(Instant::now() < until, "the pass ended");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn tick_does_no_probe_or_file_work_on_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, probes, _) = tick_app(&root, &state);
    let t0 = Instant::now();
    assert!(!tick(&mut app, t0));
    assert!(!app.cleanup.busy(), "nothing before 30 s idle");
    settle(&mut app, t0);
    let entry = state
        .join(DIR)
        .join(registry::OPEN_DIR)
        .join(std::process::id().to_string());
    assert!(
        entry.exists(),
        "the registry entry was written off the thread"
    );
    let now = t0 + JANITOR_IDLE;
    tick(&mut app, now);
    assert!(app.cleanup.busy(), "the janitor started after 30 s idle");
    settle(&mut app, now);
    let r = app.cleanup.last_report.clone().unwrap();
    assert!(r.ran, "{r:?}");
    assert_eq!(app.cleanup.janitor_next(), Some(now + JANITOR_EVERY));
    let me = std::thread::current().id();
    let calls = probes.calls.lock().unwrap();
    assert!(!calls.is_empty(), "the pass read its probes");
    assert!(
        calls.iter().all(|t| *t != me),
        "no probe was read on the UI thread"
    );
    assert!(state.join(DIR).join(lock::RUN_LOCK).exists());
}

#[test]
fn input_within_30_s_defers_the_janitor_and_off_turns_it_off() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, _, _) = tick_app(&root, &state);
    let t0 = Instant::now();
    tick(&mut app, t0);
    app.input_count += 1;
    tick(&mut app, t0 + Duration::from_secs(20));
    tick(&mut app, t0 + Duration::from_secs(31));
    assert!(!app.cleanup.busy());
    assert_eq!(
        app.cleanup.janitor_next(),
        Some(t0 + Duration::from_secs(50))
    );
    app.settings.cleanup.team = vr_config::CleanupMode::Off;
    tick(&mut app, t0 + Duration::from_secs(120));
    assert!(!app.cleanup.busy(), "team = off: no janitor");
    settle(&mut app, t0);
}

#[test]
fn a_busy_heavy_slot_brings_the_next_look_to_30_s() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, probes, _) = tick_app(&root, &state);
    *probes.heavy.lock().unwrap() = Some(true);
    *probes.load.lock().unwrap() = Some(7.0);
    let t0 = Instant::now();
    tick(&mut app, t0);
    let now = t0 + JANITOR_IDLE;
    tick(&mut app, now);
    settle(&mut app, now);
    let r = app.cleanup.last_report.clone().unwrap();
    assert_eq!(r.held, Some(Hold::Load));
    assert_eq!(app.cleanup.janitor_next(), Some(now + HEAVY_RECHECK));
    assert!(
        !state.join(DIR).join(lock::RUN_LOCK).exists(),
        "held before any write"
    );
}

static BODY_RUNS: AtomicUsize = AtomicUsize::new(0);

fn counting_body(_: &Ctx, _: &mut Throttle, _: &mut log::Log) -> janitor::Done {
    BODY_RUNS.fetch_add(1, Ordering::SeqCst);
    janitor::Done::default()
}

#[test]
fn a_recheck_that_finds_the_heavy_slot_busy_runs_no_full_pass() {
    // Review finding 2: while a slot stays busy the 30 s rechecks only probe; the full pass
    // runs at the first look that finds it free.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, probes, _) = tick_app(&root, &state);
    app.cleanup.janitor_body = counting_body;
    *probes.heavy.lock().unwrap() = Some(true);
    let t0 = Instant::now();
    tick(&mut app, t0);
    let first = t0 + JANITOR_IDLE;
    tick(&mut app, first);
    settle(&mut app, first);
    let r = app.cleanup.last_report.clone().unwrap();
    assert!(r.ran, "the first look runs in full: {r:?}");
    assert_eq!(BODY_RUNS.load(Ordering::SeqCst), 1);
    assert_eq!(app.cleanup.janitor_next(), Some(first + HEAVY_RECHECK));
    let log_of = || {
        std::fs::read_dir(state.join(DIR))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("log-"))
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .collect::<String>()
    };
    let lines = log_of().lines().count();
    let mut now = first;
    for _ in 0..3 {
        now += HEAVY_RECHECK;
        tick(&mut app, now);
        settle(&mut app, now);
        let r = app.cleanup.last_report.clone().unwrap();
        assert_eq!(r.held, Some(Hold::HeavyBusy), "{r:?}");
        assert!(!r.ran);
        assert_eq!(app.cleanup.janitor_next(), Some(now + HEAVY_RECHECK));
    }
    assert_eq!(
        BODY_RUNS.load(Ordering::SeqCst),
        1,
        "no full pass while busy"
    );
    assert_eq!(log_of().lines().count(), lines, "not even a log line");
    *probes.heavy.lock().unwrap() = Some(false);
    now += HEAVY_RECHECK;
    tick(&mut app, now);
    settle(&mut app, now);
    let r = app.cleanup.last_report.clone().unwrap();
    assert!(r.ran, "busy → free starts the full pass: {r:?}");
    assert_eq!(BODY_RUNS.load(Ordering::SeqCst), 2);
    assert_eq!(app.cleanup.janitor_next(), Some(now + JANITOR_EVERY));
}

#[test]
fn input_writes_the_shared_stamp_off_the_ui_thread_at_most_once_a_second() {
    // Review finding 11.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, _, _) = tick_app(&root, &state);
    // Ask: no unattended pass in this test, yet a pass the user starts can run.
    app.settings.cleanup.team = vr_config::CleanupMode::Ask;
    let stamp = state.join(DIR).join(throttle::INPUT_STAMP);
    let t0 = Instant::now();
    tick(&mut app, t0);
    settle(&mut app, t0);
    assert!(!stamp.exists(), "no input, no stamp");
    app.input_count += 1;
    tick(&mut app, t0);
    settle(&mut app, t0);
    let first = std::fs::metadata(&stamp).unwrap();
    app.input_count += 1;
    let soon = t0 + Duration::from_millis(500);
    tick(&mut app, soon);
    settle(&mut app, soon);
    assert_eq!(
        std::fs::metadata(&stamp).unwrap().modified().unwrap(),
        first.modified().unwrap(),
        "once a second"
    );
    let later = t0 + throttle::STAMP_EVERY;
    tick(&mut app, later);
    settle(&mut app, later);
    let second = std::fs::metadata(&stamp).unwrap();
    assert!(
        second.modified().unwrap() > first.modified().unwrap(),
        "the input of 500 ms is written after the second"
    );
    // Round 2 m5: only the time changes; the file is created once and never rewritten.
    assert_eq!((second.ino(), second.len()), (first.ino(), 0));
    assert_eq!(second.permissions().mode() & 0o777, 0o600);
}

#[test]
fn no_input_stamp_is_written_while_no_pass_can_run() {
    // Round 2 m5: cleanup.team off runs no pass, so typing touches no file.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let state = state_in(dir.path());
    let (mut app, _, _) = tick_app(&root, &state);
    app.settings.cleanup.team = vr_config::CleanupMode::Off;
    let stamp = state.join(DIR).join(throttle::INPUT_STAMP);
    let t0 = Instant::now();
    for s in 0..3 {
        app.input_count += 1;
        let at = t0 + throttle::STAMP_EVERY * s;
        tick(&mut app, at);
        settle(&mut app, at);
    }
    assert!(!stamp.exists());
    assert!(app.cleanup.stamp_job.is_none());
}

#[test]
fn typing_in_another_window_pauses_the_pass() {
    // Review finding 11: another window rewrites the stamp; this pass pauses 2 s.
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path()).join(DIR);
    let clock = FakeClock::new();
    let p = parts(clock.clone());
    let mut th = throttle(&p, clock.now() + Duration::from_secs(60), psi(1.0, 5.0))
        .shared_input(state.join(throttle::INPUT_STAMP));
    let t = clock.now();
    assert_eq!(th.batch(), Gate::Go);
    assert_eq!(clock.now(), t, "no stamp: no pause");
    throttle::touch_input_stamp(&state).unwrap();
    clock.advance(throttle::PAUSE_STEP);
    let t = clock.now();
    assert_eq!(th.batch(), Gate::Go);
    assert!(
        clock.now() - t >= throttle::INPUT_QUIET,
        "paused {:?}",
        clock.now() - t
    );
    // A pass that starts right after another window's key press waits too.
    let mut fresh = throttle(&p, clock.now() + Duration::from_secs(60), psi(1.0, 5.0))
        .shared_input(state.join(throttle::INPUT_STAMP));
    let t = clock.now();
    assert_eq!(fresh.batch(), Gate::Go);
    assert!(clock.now() - t >= throttle::INPUT_QUIET);
}

#[test]
fn a_window_without_a_state_folder_or_roots_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(dir.path());
    assert!(app.ai.state_dir.is_none());
    let t0 = Instant::now();
    tick(&mut app, t0 + Duration::from_secs(3600));
    assert!(!app.cleanup.busy() && app.cleanup.registry_job.is_none());
    // A window with a state folder but no folder open has no entry to write.
    let state = state_in(dir.path());
    let mut app = App::with_workspace(
        crate::workspace::Workspace::empty(),
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.ai.state_dir = Some(state.clone());
    app.settings.cleanup.team = vr_config::CleanupMode::Off;
    tick(&mut app, t0);
    assert!(app.cleanup.registry_job.is_none());
    assert!(!state.join(DIR).exists());
}

// ---- QC DC1 (adopted) ------------------------------------------------------------------------

fn listed_entry(path: &Path, dev: u64, ino: u64, restore: Option<&str>) -> TrashEntry {
    TrashEntry {
        path: path.to_path_buf(),
        dev,
        ino,
        time: 0,
        restore: restore.map(OsString::from),
    }
}

#[test]
fn a_trash_list_entry_that_names_a_user_folder_or_a_link_out_is_never_drained() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    // A user folder with a plain name and the right dev/ino (a tampered list).
    let user = dir.path().join("src");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("main.rs"), b"m").unwrap();
    let e = Expect::of(&user).unwrap();
    fsx::trash_append(&state, &listed_entry(&user, e.dev, e.ino, None)).unwrap();
    // A trash-named link to a user folder, listed with the user folder's own dev/ino and with
    // the link's own.
    let outside = dir.path().join("keep");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious"), b"p").unwrap();
    let lnk = dir.path().join(format!("{}link", fsx::ASIDE_PREFIX));
    symlink(&outside, &lnk).unwrap();
    let o = Expect::of(&outside).unwrap();
    fsx::trash_append(&state, &listed_entry(&lnk, o.dev, o.ino, None)).unwrap();
    let l = Expect::of(&lnk).unwrap();
    fsx::trash_append(&state, &listed_entry(&lnk, l.dev, l.ino, None)).unwrap();
    let done = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert_eq!(done.len(), 3, "{done:?}");
    assert!(user.join("main.rs").exists(), "user folder untouched");
    assert!(outside.join("precious").exists(), "link target untouched");
    assert!(std::fs::symlink_metadata(&lnk).is_ok());
    assert!(
        done.iter().all(
            |p| !matches!(p, Pending::Finished(_, Drained::Done { unlinked }) if *unlinked > 0)
        ),
        "{done:?}"
    );
}

#[test]
fn an_interrupted_rename_aside_is_restored_and_never_drained() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    // The user's folder was moved aside by a swap and could not go back: restore entry.
    let aside = proj.join(format!("{}9-00000000000000aa", fsx::ASIDE_PREFIX));
    std::fs::create_dir_all(aside.join("sub")).unwrap();
    std::fs::write(aside.join("sub/work.txt"), b"w").unwrap();
    let e = Expect::of(&aside).unwrap();
    fsx::trash_append(&state, &listed_entry(&aside, e.dev, e.ino, Some("target"))).unwrap();
    // Name taken: stays listed, nothing deleted.
    std::fs::create_dir_all(proj.join("target")).unwrap();
    let first = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&first[..], [Pending::Left(..)]), "{first:?}");
    assert!(aside.join("sub/work.txt").exists());
    assert_eq!(fsx::trash_read(&state).unwrap().len(), 1);
    // Name free: moved back with all content.
    std::fs::remove_dir(proj.join("target")).unwrap();
    let second = fsx::finish_pending(&state, &mut Unpaced).unwrap();
    assert!(matches!(&second[..], [Pending::Restored(_)]), "{second:?}");
    assert!(proj.join("target/sub/work.txt").exists());
    assert!(!aside.exists());
    assert!(fsx::trash_read(&state).unwrap().is_empty());
}

#[test]
fn the_open_roots_hold_the_root_its_parents_and_its_children() {
    let r = registry::OpenRoots {
        roots: vec![PathBuf::from("/qc/ws/proj")],
        complete: true,
    };
    assert!(r.holds(Path::new("/qc/ws/proj")));
    assert!(r.holds(Path::new("/qc/ws/proj/target")));
    assert!(r.holds(Path::new("/qc/ws")));
    assert!(!r.holds(Path::new("/qc/ws/other/target")));
    assert!(
        !r.holds(Path::new("/qc/ws/project2")),
        "name prefix is not a path prefix"
    );
}

#[test]
fn aside_refuses_an_item_owned_by_another_uid_before_any_rename() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_in(dir.path());
    let item = dir.path().join("target");
    std::fs::create_dir_all(&item).unwrap();
    let real = Expect::of(&item).unwrap();
    let foreign = fsx::euid() + 1;
    // The scan and the item agree on a foreign owner; only our own uid may be moved.
    fsx::seam::fake_owner(real.ino, foreign);
    let expect = Expect {
        uid: foreign,
        ..real
    };
    let err = fsx::aside(&state, dir.path(), std::ffi::OsStr::new("target"), expect).unwrap_err();
    fsx::seam::clear();
    assert!(err.to_string().contains("not owned by this user"), "{err}");
    assert!(item.is_dir(), "not renamed");
    assert!(
        fsx::trash_read(&state).unwrap().is_empty(),
        "nothing listed"
    );
}
