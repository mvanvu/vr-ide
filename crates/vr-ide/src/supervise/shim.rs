//! Supervision shim for the commands vr-ide runs below the watchdog (SEC-O8): Disk Cleanup's
//! git and tool runs.
//!
//! `PR_SET_PDEATHSIG` reaches only the process it is set on, so when vr-ide is SIGKILLed (or
//! OOM-killed) the grandchildren of a supervised command (rustc under cargo, a test binary, a
//! `sleep &`) would be reparented to init and keep running with no wall limit. Every supervised
//! command therefore runs below `vr-ide orch-shim`: vr-ide re-executes itself, the shim leads the
//! process group (the watchdog made it the leader), and the command runs inside that group.
//!
//! The shim clears the parent-death signal the watchdog gave it and watches vr-ide through a
//! pidfd instead. When vr-ide dies, the shim sends SIGKILL to its whole group (itself included),
//! so nothing of the run outlives vr-ide. It also keeps the wall limit on its own (SIGTERM to the
//! group, SIGKILL after the grace), like `timeout -k`, and forwards the command's exit code
//! (128 + signal when a signal ended it; 124 when its wall limit fired).
//!
//! A SIGTERM vr-ide sends to the group reaches the command directly; the shim catches it (the
//! handler is reset by exec, so the command keeps the default) and from then on enforces the
//! grace with a group SIGKILL even if vr-ide dies meanwhile.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::process::{Pid, PidfdFlags, Signal};

use super::watchdog::exit_code;

/// The hidden subcommand (`vr-ide orch-shim --parent <pid> ...`).
pub const SHIM_CMD: &str = "orch-shim";
const PARENT_FLAG: &str = "--parent";
const WALL_FLAG: &str = "--wall-ms";
const GRACE_FLAG: &str = "--grace-ms";
const END_FLAG: &str = "--";

/// The command ran past the shim's wall limit (run-heavy.sh, `timeout`).
pub const EXIT_TIMEOUT: i32 = 124;
/// The shim's arguments were malformed.
pub const EXIT_USAGE: i32 = 2;
/// vr-ide was already gone when the shim started: nothing was run.
pub const EXIT_PARENT_GONE: i32 = 125;

/// Longest single wait: a SIGTERM may land on another thread and not interrupt `poll`, so the
/// flag is looked at least this often.
const STEP: Duration = Duration::from_millis(100);

/// Program the shim is started with: vr-ide itself, also after an upgrade replaced the file.
const SELF_EXE: &str = "/proc/self/exe";

/// Environment of the test re-exec (the test binary has no `orch-shim` dispatch): this variable
/// holds the argument count and `<name>_<i>` each argument as it is; every variable with this
/// prefix is removed from the command's environment.
const TEST_ARGV_ENV: &str = "VR_IDE_ORCH_SHIM_TEST_ARGV";

/// What one shim run does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShimArgs {
    /// The vr-ide process whose death ends the run.
    pub parent: u32,
    /// None: no wall limit.
    pub wall: Option<Duration>,
    /// SIGTERM → SIGKILL.
    pub grace: Duration,
    /// The command, never a shell line.
    pub argv: Vec<OsString>,
}

impl ShimArgs {
    /// `--parent <pid> --wall-ms <ms, 0 = none> --grace-ms <ms> -- <program> [args...]`, exactly
    /// in this order.
    pub fn parse(args: &[OsString]) -> Result<ShimArgs, String> {
        fn num(
            flag: &str,
            got: Option<&OsString>,
            value: Option<&OsString>,
        ) -> Result<u64, String> {
            if got.map(OsString::as_os_str) != Some(OsStr::new(flag)) {
                return Err(format!("expected {flag}"));
            }
            value
                .and_then(|v| v.to_str())
                .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| format!("{flag} takes a number"))
        }
        let parent = num(PARENT_FLAG, args.first(), args.get(1))?;
        let parent = u32::try_from(parent)
            .ok()
            .filter(|p| *p > 1)
            .ok_or("--parent takes a pid above 1")?;
        let wall = num(WALL_FLAG, args.get(2), args.get(3))?;
        let grace = num(GRACE_FLAG, args.get(4), args.get(5))?;
        if args.get(6).map(OsString::as_os_str) != Some(OsStr::new(END_FLAG)) {
            return Err("expected -- before the command".into());
        }
        let argv = args[7..].to_vec();
        if argv.first().is_none_or(|p| p.is_empty()) {
            return Err("no command".into());
        }
        Ok(ShimArgs {
            parent,
            wall: (wall > 0).then(|| Duration::from_millis(wall)),
            grace: Duration::from_millis(grace),
            argv,
        })
    }

    /// The arguments after [`SHIM_CMD`], the inverse of [`ShimArgs::parse`].
    pub fn to_args(&self) -> Vec<OsString> {
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let mut v: Vec<OsString> = vec![
            PARENT_FLAG.into(),
            self.parent.to_string().into(),
            WALL_FLAG.into(),
            // A sub-millisecond limit must not turn into "none".
            self.wall.map_or(0, |w| ms(w).max(1)).to_string().into(),
            GRACE_FLAG.into(),
            ms(self.grace).to_string().into(),
            END_FLAG.into(),
        ];
        v.extend(self.argv.iter().cloned());
        v
    }
}

/// How vr-ide starts a command below the shim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shim {
    /// Test builds re-execute the test binary into [`tests::shim_entry`].
    test_entry: bool,
}

impl Shim {
    /// The shim of this executable.
    pub fn current() -> Shim {
        Shim {
            test_entry: cfg!(test),
        }
    }

    /// A command that runs `argv` below the shim, with this process as the parent it watches.
    /// The caller sets cwd and stdio (inherited by the command) and spawns it through the
    /// watchdog, which makes the shim the group leader.
    pub fn command(&self, argv: &[OsString], wall: Option<Duration>, grace: Duration) -> Command {
        let args = ShimArgs {
            parent: std::process::id(),
            wall,
            grace,
            argv: argv.to_vec(),
        };
        let mut cmd = Command::new(SELF_EXE);
        if self.test_entry {
            #[cfg(test)]
            tests::wrap_test_entry(&mut cmd, &args);
        } else {
            cmd.arg(SHIM_CMD).args(args.to_args());
        }
        cmd
    }
}

/// `vr-ide orch-shim ...`: runs the shim and returns its exit code.
pub fn main(args: &[OsString]) -> i32 {
    match ShimArgs::parse(args) {
        Ok(a) => run(&a),
        Err(e) => {
            eprintln!("vr-ide {SHIM_CMD}: {e}");
            EXIT_USAGE
        }
    }
}

fn own_group(sig: Signal) {
    // The shim leads its group (the watchdog spawned it with `process_group(0)`).
    let _ = rustix::process::kill_process_group(rustix::process::getpid(), sig);
}

/// The shim proper; returns the exit code to forward.
pub fn run(a: &ShimArgs) -> i32 {
    // The watchdog gives the shim no parent-death signal; one inherited from elsewhere would kill
    // it alone. The pidfd watch below lets it take the whole group down instead.
    let _ = rustix::process::set_parent_process_death_signal(None);
    let term = Arc::new(AtomicBool::new(false));
    // Without the handler a group SIGTERM ends the shim early; vr-ide's own group SIGKILL then
    // still follows, so a failure here only loses the grace handling.
    let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&term));
    let Some(parent) = i32::try_from(a.parent).ok().and_then(Pid::from_raw) else {
        return EXIT_USAGE;
    };
    let Ok(parent_fd) = rustix::process::pidfd_open(parent, PidfdFlags::empty()) else {
        return EXIT_PARENT_GONE;
    };
    // Opened after the check could name a reused pid: still being its child proves it is ours.
    if rustix::process::getppid() != Some(parent) {
        return EXIT_PARENT_GONE;
    }
    let me = rustix::process::getpid();
    let mut cmd = Command::new(&a.argv[0]);
    cmd.args(&a.argv[1..]);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|k| k.starts_with(TEST_ARGV_ENV)) {
            cmd.env_remove(key);
        }
    }
    // SAFETY: prctl and getppid are plain syscalls (async-signal-safe); nothing allocates.
    unsafe {
        cmd.pre_exec(move || {
            // Belt and braces for a shim killed on its own: the direct child goes with it.
            rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
            if rustix::process::getppid() != Some(me) {
                return Err(rustix::io::Errno::SRCH.into());
            }
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            // Straight to fd 2 (the run's log): `eprintln!` is captured inside a test re-exec.
            let _ = io::Write::write_all(
                &mut io::stderr(),
                format!(
                    "vr-ide {SHIM_CMD}: cannot start {}: {e}\n",
                    a.argv[0].to_string_lossy()
                )
                .as_bytes(),
            );
            return if e.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
        }
    };
    let child_fd = rustix::process::pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).ok();
    let begun = Instant::now();
    let mut timed_out = false;
    let mut kill_at: Option<Instant> = None;
    loop {
        let now = Instant::now();
        let mut next = now + STEP;
        if let Some(w) = a.wall.filter(|_| !timed_out) {
            next = next.min(begun + w);
        }
        if let Some(k) = kill_at {
            next = next.min(k);
        }
        let left = next.saturating_duration_since(now);
        let ts = Timespec {
            tv_sec: left.as_secs() as _,
            tv_nsec: left.subsec_nanos() as _,
        };
        let mut fds = vec![PollFd::new(&parent_fd, PollFlags::IN)];
        if let Some(fd) = &child_fd {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        // EINTR (the SIGTERM handler) just ends this wait early.
        let _ = rustix::event::poll(&mut fds, Some(&ts));
        let parent_dead = !fds[0].revents().is_empty();
        drop(fds);
        if parent_dead || rustix::process::getppid() != Some(parent) {
            // vr-ide is gone: nothing of this run may outlive it.
            own_group(Signal::KILL);
            return 128 + 9;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return if timed_out {
                    EXIT_TIMEOUT
                } else {
                    exit_code(status)
                };
            }
            Ok(None) => {}
            Err(_) => return 1,
        }
        let now = Instant::now();
        if term.load(Ordering::Relaxed) && kill_at.is_none() {
            // vr-ide (or the group's owner) asked the group to stop: the command got the same
            // SIGTERM; the shim makes sure the SIGKILL follows.
            kill_at = Some(now + a.grace);
        }
        if !timed_out && a.wall.is_some_and(|w| now.duration_since(begun) >= w) {
            timed_out = true;
            own_group(Signal::TERM);
            kill_at.get_or_insert(now + a.grace);
        }
        if kill_at.is_some_and(|k| now >= k) {
            own_group(Signal::KILL);
            return 128 + 9;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::supervise::watchdog::tests::{gone_within, proc_stat};
    use crate::supervise::watchdog::{SpawnOpts, Watchdog};
    use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd};
    use std::process::Stdio;
    use vr_core::testutil::tie_to_test;

    /// Test builds: run the test binary with only [`shim_entry`] selected. libtest prints its
    /// header on stdout before the entry runs, so the command's real stdout and stderr travel
    /// on fds 3 and 4 and the entry puts them back; the header goes to /dev/null.
    ///
    /// Each argument travels in its own variable, unencoded: one variable for all of them would
    /// pass the kernel's 128 KiB limit per string (MAX_ARG_STRLEN) long before a real argv
    /// reaches ARG_MAX, and the spawn would fail with E2BIG where production runs.
    pub(crate) fn wrap_test_entry(cmd: &mut Command, args: &ShimArgs) {
        let argv = args.to_args();
        cmd.args([
            "--exact",
            "supervise::shim::tests::shim_entry",
            "--ignored",
            "--quiet",
            "--test-threads=1",
        ])
        .env(TEST_ARGV_ENV, argv.len().to_string());
        for (i, a) in argv.iter().enumerate() {
            cmd.env(format!("{TEST_ARGV_ENV}_{i}"), a);
        }
        // SAFETY: dup2 and open are plain syscalls; the fds are borrowed or forgotten, nothing
        // allocates (the path is a static C string).
        unsafe {
            cmd.pre_exec(move || {
                for (from, to) in [(1, 3), (2, 4)] {
                    let mut target = std::mem::ManuallyDrop::new(OwnedFd::from_raw_fd(to));
                    rustix::io::dup2(BorrowedFd::borrow_raw(from), &mut target)?;
                }
                // Opened only now: a /dev/null fd made earlier could itself be fd 3 or 4.
                let null = rustix::fs::open(
                    c"/dev/null",
                    rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::CLOEXEC,
                    rustix::fs::Mode::empty(),
                )?;
                rustix::stdio::dup2_stdout(&null)?;
                rustix::stdio::dup2_stderr(&null)?;
                Ok(())
            });
        }
    }

    /// The shim half of the test re-exec (see [`wrap_test_entry`]).
    #[test]
    #[ignore = "re-executed shim of the supervise tests"]
    fn shim_entry() {
        let Some(count) = std::env::var_os(TEST_ARGV_ENV) else {
            return;
        };
        let count: usize = count.to_str().unwrap().parse().unwrap();
        let argv: Vec<OsString> = (0..count)
            .map(|i| std::env::var_os(format!("{TEST_ARGV_ENV}_{i}")).unwrap())
            .collect();
        // SAFETY: fds 3 and 4 were set up by `wrap_test_entry` and nothing else owns them.
        let (out, err) = unsafe { (OwnedFd::from_raw_fd(3), OwnedFd::from_raw_fd(4)) };
        rustix::stdio::dup2_stdout(&out).unwrap();
        rustix::stdio::dup2_stderr(&err).unwrap();
        drop((out, err));
        std::process::exit(main(&argv));
    }

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    fn spawn(
        argv: &[&str],
        wall: Option<u64>,
        grace: u64,
    ) -> (Arc<Watchdog>, crate::supervise::watchdog::Supervised) {
        let dog = Watchdog::new();
        let mut cmd = Watchdog::command(
            &os(argv),
            wall.map(Duration::from_millis),
            Duration::from_millis(grace),
        );
        cmd.stdin(Stdio::null()).stdout(Stdio::piped());
        let sup = dog.spawn_shimmed(&mut cmd, SpawnOpts::default()).unwrap();
        (dog, sup)
    }

    fn first_line(sup: &mut crate::supervise::watchdog::Supervised) -> String {
        use std::io::BufRead;
        let out = sup.child_mut().stdout.take().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(out).read_line(&mut line).unwrap();
        line.trim().to_string()
    }

    #[test]
    fn large_arguments_pass_the_test_re_exec_and_its_variables_stay_out_of_the_command() {
        // 63 arguments of 4000 control characters: one encoded variable would exceed the
        // kernel's per-string limit.
        let big = "\u{1}".repeat(4000);
        let script = "n=0; for a in \"$@\"; do n=$((n+${#a})); done; \
                      env | grep -c VR_IDE_ORCH_SHIM_TEST_ARGV; echo $# $n";
        let mut argv = vec!["sh", "-c", script, "sh"];
        argv.extend(std::iter::repeat_n(big.as_str(), 63));
        let (_dog, mut sup) = spawn(&argv, None, 100);
        let out = sup.child_mut().stdout.take().unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::BufReader::new(out), &mut text).unwrap();
        assert_eq!(text, "0\n63 252000\n");
        assert_eq!(sup.wait().unwrap().code(), 0);
    }

    #[test]
    fn arguments_round_trip_and_malformed_forms_are_refused() {
        let a = ShimArgs {
            parent: 4242,
            wall: Some(Duration::from_millis(1500)),
            grace: Duration::from_secs(30),
            argv: os(&["cargo", "test", "--", "x y"]),
        };
        assert_eq!(ShimArgs::parse(&a.to_args()), Ok(a.clone()));
        let none = ShimArgs {
            wall: None,
            ..a.clone()
        };
        assert_eq!(ShimArgs::parse(&none.to_args()).unwrap().wall, None);
        let tiny = ShimArgs {
            wall: Some(Duration::from_micros(10)),
            ..a
        };
        assert_eq!(
            ShimArgs::parse(&tiny.to_args()).unwrap().wall,
            Some(Duration::from_millis(1))
        );
        for bad in [
            &[][..],
            &[
                "--parent",
                "1",
                "--wall-ms",
                "0",
                "--grace-ms",
                "0",
                "--",
                "x",
            ][..],
            &[
                "--parent",
                "x",
                "--wall-ms",
                "0",
                "--grace-ms",
                "0",
                "--",
                "x",
            ][..],
            &[
                "--parent",
                "77",
                "--wall-ms",
                "-1",
                "--grace-ms",
                "0",
                "--",
                "x",
            ][..],
            &[
                "--parent",
                "77",
                "--grace-ms",
                "0",
                "--wall-ms",
                "0",
                "--",
                "x",
            ][..],
            &["--parent", "77", "--wall-ms", "0", "--grace-ms", "0", "x"][..],
            &["--parent", "77", "--wall-ms", "0", "--grace-ms", "0", "--"][..],
            &[
                "--parent",
                "77",
                "--wall-ms",
                "0",
                "--grace-ms",
                "0",
                "--",
                "",
            ][..],
        ] {
            assert!(ShimArgs::parse(&os(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(main(&os(&["--parent"])), EXIT_USAGE);
    }

    #[test]
    fn the_production_command_re_executes_vr_ide_in_shim_mode() {
        let cmd = Shim { test_entry: false }.command(
            &os(&["sh", "-c", "true"]),
            None,
            Duration::from_secs(30),
        );
        assert_eq!(cmd.get_program(), SELF_EXE);
        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(args[0], SHIM_CMD);
        let parsed = ShimArgs::parse(
            &args[1..]
                .iter()
                .map(|a| a.to_os_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(parsed.parent, std::process::id());
        assert_eq!(parsed.argv, os(&["sh", "-c", "true"]));
    }

    #[test]
    fn the_command_runs_in_the_shims_group_and_its_exit_code_is_forwarded() {
        let (_dog, mut sup) = spawn(
            &["sh", "-c", "cut -d' ' -f5 /proc/$$/stat; exit 7"],
            None,
            200,
        );
        let pgid: u32 = first_line(&mut sup).parse().unwrap();
        assert_eq!(
            pgid,
            sup.pid(),
            "the shim leads the group the command runs in"
        );
        assert_eq!(sup.wait().unwrap().code(), 7);
        let (_dog, sup) = spawn(&["sh", "-c", "kill -KILL $$"], None, 200);
        assert_eq!(sup.wait().unwrap().code(), 128 + 9);
        let (_dog, sup) = spawn(&["/nonexistent/vr-ide-shim-test"], None, 200);
        assert_eq!(sup.wait().unwrap().code(), 127);
    }

    #[test]
    fn a_run_that_exits_normally_leaves_no_background_process() {
        // Review P2-0 F1: a `cmd &` left behind used to keep running unsupervised.
        let script = tie_to_test("@TEST_WAIT_MAX@ & echo $!; exit 0");
        let (_dog, mut sup) = spawn(&["sh", "-c", &script], None, 200);
        let sleeper: u32 = first_line(&mut sup).parse().unwrap();
        let (_, start) = proc_stat(sleeper).unwrap();
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), 0);
        assert!(!exit.killed, "a normal end is not reported as a kill");
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
    }

    #[test]
    fn the_shims_wall_limit_is_124() {
        let begun = Instant::now();
        let (_dog, sup) = spawn(&["sleep", "30"], Some(200), 200);
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), EXIT_TIMEOUT);
        assert!(!exit.killed, "the shim, not vr-ide, stopped it");
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_wall_limit_kills_grandchildren_that_ignore_sigterm() {
        let script = tie_to_test("trap '' TERM; @TEST_WAIT_MAX@ & echo $!; wait");
        let (_dog, mut sup) = spawn(&["sh", "-c", &script], Some(200), 200);
        let sleeper: u32 = first_line(&mut sup).parse().unwrap();
        let (_, start) = proc_stat(sleeper).unwrap();
        let exit = sup.wait().unwrap();
        assert_eq!(exit.code(), 128 + 9, "the group SIGKILL took the shim too");
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
    }

    #[test]
    fn a_group_sigterm_from_vr_ide_reaches_the_command_and_the_shim_forwards_it() {
        let (_dog, mut sup) = spawn(&["sh", "-c", "echo up; exec sleep 30"], None, 5000);
        assert_eq!(first_line(&mut sup), "up");
        let tracker = sup.tracker();
        assert!(tracker.terminate());
        assert_eq!(sup.wait().unwrap().code(), 128 + 15);
    }

    const HELPER_ENV: &str = "VR_IDE_P2_0_SHIM_HELPER_PARENT";
    const HELPER_TEST_PID_ENV: &str = "VR_IDE_P2_0_SHIM_HELPER_TEST_PID";

    /// Run only as the helper parent of `a_sigkilled_parent_leaves_no_grandchild`: starts a
    /// command below the shim whose forked sleeper writes its pid, then waits to be SIGKILLed
    /// (gives up after 30 s).
    #[test]
    #[ignore = "helper process for a_sigkilled_parent_leaves_no_grandchild"]
    fn shim_helper_parent() {
        let Some(dir) = std::env::var_os(HELPER_ENV) else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let dog = Watchdog::new();
        // The sleeper waits for the outer test, not for this process: only the shim's kill can
        // end it while the outer test watches, and it never outlives the outer test.
        let outer: u32 = std::env::var(HELPER_TEST_PID_ENV)
            .ok()
            .and_then(|p| p.parse().ok())
            .expect("the outer test's pid");
        let script = vr_core::testutil::tie_to_pid(
            &format!(
                "@TEST_WAIT_MAX@ & echo $! > '{}/gc.tmp'; mv '{0}/gc.tmp' '{0}/gc'; wait",
                dir.display()
            ),
            outer,
        );
        let mut cmd = Watchdog::command(&os(&["sh", "-c", &script]), None, Duration::from_secs(30));
        cmd.stdin(Stdio::null());
        let sup = dog.spawn_shimmed(&mut cmd, SpawnOpts::default()).unwrap();
        std::fs::write(dir.join("shim"), sup.pid().to_string()).unwrap();
        std::thread::sleep(Duration::from_secs(30));
        drop(sup);
    }

    #[test]
    fn a_sigkilled_parent_leaves_no_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let mut helper = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "supervise::shim::tests::shim_helper_parent",
                "--test-threads=1",
            ])
            .env(HELPER_ENV, dir.path())
            .env(HELPER_TEST_PID_ENV, std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let read = |name: &str| -> Option<u32> {
            std::fs::read_to_string(dir.path().join(name))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        let (gc, shim) = loop {
            if let (Some(g), Some(s)) = (read("gc"), read("shim")) {
                break (g, s);
            }
            if Instant::now() > deadline {
                let _ = helper.kill();
                let _ = helper.wait();
                panic!("helper never started its command");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let (state, gc_start) = proc_stat(gc).expect("grandchild alive before the parent dies");
        assert_ne!(state, 'Z');
        let (_, shim_start) = proc_stat(shim).unwrap();
        helper.kill().unwrap(); // SIGKILL to the helper (own child).
        helper.wait().unwrap();
        assert!(
            gone_within(gc, gc_start, Duration::from_secs(5)),
            "the shim took the forked grandchild down with vr-ide"
        );
        assert!(gone_within(shim, shim_start, Duration::from_secs(5)));
    }
}
