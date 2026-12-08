//! Shared parts of the end-to-end tests (R30): the static helper that `scripts/build-server.sh`
//! put in `dist/server/`, a fake host on `tests/bin/fake-ssh` that installs and starts that real
//! binary, the host's "sshd side" (an `env` shim on the fake ssh's `PATH`: extra variables for
//! the helper, bytes printed before it starts, and an optional relay that keeps the helper alive
//! when the local ssh dies, as sshd does), `/proc` scans and a log capture.
//!
//! The helper is located by a small lookup here, never rebuilt: the leader runs the musl build
//! once before these tests. A case that cannot exercise the real helper (no `dist/server`, no
//! `sshd`, a compiled table not taken from `dist/`) fails, so a run without the build is never
//! green by accident. `VR_REMOTE_E2E_SKIP=1` turns that into a `SKIP` line and a pass, for a
//! contributor without the musl build; sign-off runs never set it.

#![allow(dead_code)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use vr_remote::builds::{CompiledBuild, HelperFile, HelperOptions, TRIPLES, version_id};
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::{Remote, RemoteEvent};
use vr_remote::ssh::install::connect_with;
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::ssh::{ConnectOptions, ControlMaster, SshEndpoint};
use vr_remote::supervisor::{Clock, SshConnector, Stop};

/// Upper bound for anything a test waits for; a pass is much faster.
pub const T: Duration = Duration::from_secs(20);
pub const FAKE_SSH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-ssh");
pub const TARGET: &str = "testhost";
/// The helper's drop grace in these tests (`VR_SERVER_GRACE_MS`, may only shorten it).
pub const GRACE_MS: u64 = 300;
/// Grace plus the kill ladder plus slack for a loaded machine (AC-R15 allows 70 s; the
/// ladder after the grace is what is measured here).
pub const AFTER_DROP: Duration = Duration::from_secs(25);

// --------------------------------------------------------------------------- the built helper

/// The helper binary for this machine's triple, as `scripts/build-server.sh` left it.
#[derive(Clone)]
pub struct Built {
    pub triple: &'static str,
    pub path: PathBuf,
    pub sha256: [u8; 32],
    pub size: u64,
}

pub fn dist_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/server")
}

pub fn local_triple() -> &'static str {
    if std::env::consts::ARCH == "aarch64" {
        TRIPLES[1]
    } else {
        TRIPLES[0]
    }
}

pub fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

/// The variable that lets a case without the build (or without `sshd`) pass as a skip.
pub const SKIP_VAR: &str = "VR_REMOTE_E2E_SKIP";

/// A case cannot exercise what it is meant to prove. It fails, naming the cause, unless
/// `VR_REMOTE_E2E_SKIP=1` is set; then it prints a `SKIP` line (shown only with
/// `--nocapture`, which is why skipping is opt-in) and the caller returns early.
pub fn cannot_run(test: &str, why: &str) {
    if std::env::var_os(SKIP_VAR).is_some_and(|v| v == "1") {
        eprintln!("SKIP {test}: {why} ({SKIP_VAR}=1)");
        return;
    }
    panic!("{test}: {why}; set {SKIP_VAR}=1 to skip the end-to-end cases on purpose");
}

/// The built helper; `None` only when [`cannot_run`] allowed a skip.
pub fn built(test: &str) -> Option<Built> {
    let triple = local_triple();
    let path = dist_dir().join(triple).join("vr-server");
    match fs::read(&path) {
        Ok(bytes) => Some(Built {
            triple,
            sha256: sha(&bytes),
            size: bytes.len() as u64,
            path,
        }),
        Err(e) => {
            cannot_run(
                test,
                &format!(
                    "no built helper at {} ({e}); run scripts/build-server.sh first",
                    path.display()
                ),
            );
            None
        }
    }
}

/// `let Some(b) = need!("name") else { return };`
#[macro_export]
macro_rules! need {
    ($name:expr) => {
        common::built($name)
    };
}

pub fn set_mode(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).expect("chmod");
}

pub fn mode_of(p: &Path) -> u32 {
    fs::symlink_metadata(p).expect("meta").mode() & 0o7777
}

// --------------------------------------------------------------------------- the fake host

/// The "sshd side" of the fake host: the fake ssh runs `env -i HOME=… PATH=… /bin/sh -c <cmd>`,
/// and this `env` is first on its `PATH`. For a helper launch (`--stdio` in the command) it adds
/// the words of `extra` to the helper's environment, prints the bytes of `noise` first, and with
/// `relay` present starts the helper in its own session behind two FIFOs and relays them with
/// `cat`, so a killed local ssh closes the helper's stdin instead of killing it. Every other
/// call is the system `env`.
const SHIM: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in *--stdio*) ;; *) exec /usr/bin/env "$@" ;; esac
[ "$1" = -i ] && shift
set -- -i $(cat "$here/extra" 2>/dev/null) "$@"
[ -f "$here/noise" ] && cat "$here/noise"
[ -e "$here/relay" ] || exec /usr/bin/env "$@"
d=$(mktemp -d "$here/ch.XXXXXX") || exit 255
mkfifo "$d/i" "$d/o" || exit 255
setsid /usr/bin/env "$@" <"$d/i" >"$d/o" 2>"$d/err" &
echo $! >"$here/helper.pid"
cat <"$d/o" &
echo $! >"$here/down.pid"
exec cat >"$d/i"
"#;

/// The fake agent on the host's PATH: leaves processes that escape the PTY's process group and
/// session, then waits (SEC-R20). Each escapee gets a watcher inside the session (ended with it
/// by the helper) that SIGKILLs it once this test process is gone: a killed test leaves no
/// escapee for the rest of their sleep, and the escapees keep the names the tests look for.
const FAKE_AGENT: &str = "#!/bin/sh\n\
    setsid sleep 991 &\n\
    p=$!; (@TEST_WAIT@; grep -qs sleep /proc/$p/cmdline && kill -9 $p) &\n\
    (setsid sleep 992 & p=$!; (@TEST_WAIT@; grep -qs sleep /proc/$p/cmdline && kill -9 $p) &)\n\
    printf 'READY\\n'\nexec sleep 1000\n";

/// A fake host: `bin/ssh` is the fake ssh, `home` its `$HOME`, `state` the window's state dir,
/// `shim` the sshd side, `rbin` an extra folder on the host's `PATH` (the fake agent).
pub struct Host {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub bin: PathBuf,
    pub home: PathBuf,
    pub state: PathBuf,
    pub shim: PathBuf,
    pub rbin: PathBuf,
    pub built: Built,
}

impl Host {
    pub fn new(built: &Built) -> Host {
        let tmp = tempfile::Builder::new()
            .prefix("r30-")
            .tempdir()
            .expect("temp dir");
        let root = tmp.path().to_path_buf();
        let [bin, home, state, shim, rbin] =
            ["bin", "home", "state", "shim", "rbin"].map(|n| root.join(n));
        for d in [&bin, &home, &state, &shim, &rbin] {
            fs::create_dir(d).expect("mkdir");
            set_mode(d, 0o700);
        }
        set_mode(&root, 0o700);
        // Links, not copies: a write handle leaked into a child forked by a sibling test would
        // make the exec fail with ETXTBSY.
        symlink(FAKE_SSH, bin.join("ssh")).expect("link fake ssh");
        fs::write(bin.join("home"), home.as_os_str().as_encoded_bytes()).expect("home");
        fs::write(
            bin.join("path"),
            format!("{}:/usr/local/bin:/usr/bin:/bin", rbin.display()),
        )
        .expect("path");
        // The master answers `-O check`, as after the user's login.
        fs::write(bin.join("master"), "").expect("master");
        let scripts = root.join("scripts");
        fs::create_dir(&scripts).expect("scripts");
        let agent = vr_core::testutil::tie_to_test(FAKE_AGENT);
        for (name, body) in [("env", SHIM), ("claude", agent.as_str())] {
            let p = scripts.join(name);
            fs::write(&p, body).expect("script");
            set_mode(&p, 0o755);
        }
        symlink(scripts.join("env"), shim.join("env")).expect("link shim");
        symlink(scripts.join("claude"), rbin.join("claude")).expect("link agent");
        Host {
            _tmp: tmp,
            root,
            bin,
            home,
            state,
            shim,
            rbin,
            built: built.clone(),
        }
    }

    /// Extra variables for the helper (`NAME=value`, no spaces).
    pub fn helper_env(&self, vars: &[&str]) {
        fs::write(self.shim.join("extra"), vars.join("\n")).expect("extra");
    }

    /// Bytes the host prints before the helper starts (a banner, a fake marker…).
    pub fn noise(&self, bytes: &[u8]) {
        fs::write(self.shim.join("noise"), bytes).expect("noise");
    }

    /// Helper launches go through the relay from now on.
    pub fn relay(&self) {
        fs::write(self.shim.join("relay"), "").expect("relay");
    }

    pub fn mode(&self, m: &str) {
        fs::write(self.bin.join("mode"), m).expect("mode");
    }

    pub fn table(&self) -> Vec<CompiledBuild> {
        vec![CompiledBuild {
            triple: self.built.triple,
            sha256: self.built.sha256,
            size: self.built.size,
        }]
    }

    pub fn ep(&self) -> SshEndpoint {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut p = OsString::from(self.shim.as_os_str());
        p.push(":");
        p.push(path);
        SshEndpoint {
            ssh: self.bin.join("ssh"),
            target: vec![TARGET.into()],
            path_env: p,
            env_remove: Vec::new(),
            cwd: self.state.clone(),
        }
    }

    pub fn cm(&self) -> ControlMaster {
        ControlMaster::plan(&self.state, None, false).expect("control master")
    }

    pub fn options(&self, dir: InstallDir) -> ConnectOptions {
        let mut o = ConnectOptions::new(
            dir,
            HelperOptions {
                exe_dir: self.root.join("nowhere"),
                cache_dir: self.root.join("nowhere"),
                download: false,
            },
        );
        o.session.ping_every = Duration::from_secs(3600);
        o.session.stall_after = Duration::from_secs(7200);
        o
    }

    pub fn locate(
        &self,
    ) -> impl Fn(&str, &dyn Fn(u64, u64), &AtomicBool) -> Result<HelperFile, ConnectError>
    + Send
    + Sync
    + 'static {
        let b = self.built.clone();
        move |t: &str, _p: &dyn Fn(u64, u64), _c: &AtomicBool| {
            assert_eq!(t, b.triple, "the probe reports this machine");
            Ok(HelperFile {
                path: b.path.clone(),
                sha256: b.sha256,
                size: b.size,
            })
        }
    }

    /// Connects with the default install dir; the progress steps come back too.
    pub fn connect(&self) -> (Result<Remote, ConnectError>, Vec<Step>) {
        self.connect_with(&self.options(InstallDir::default()))
    }

    pub fn connect_with(&self, opts: &ConnectOptions) -> (Result<Remote, ConnectError>, Vec<Step>) {
        let (tx, rx) = mpsc::channel();
        let locate = self.locate();
        let res = connect_with(
            &self.ep(),
            &self.cm(),
            opts,
            &self.table(),
            &locate,
            &tx,
            &Arc::new(AtomicBool::new(false)),
        );
        drop(tx);
        (res, rx.iter().collect())
    }

    pub fn connector(&self) -> SshConnector {
        SshConnector::with_builds(
            self.ep(),
            self.cm(),
            self.options(InstallDir::default()),
            self.table(),
            Box::new(self.locate()),
        )
    }

    pub fn install_dir(&self) -> PathBuf {
        self.home.join(".vr-ide-server")
    }

    pub fn version_dir(&self) -> PathBuf {
        self.install_dir().join(version_id(&self.built.sha256))
    }

    pub fn installed(&self) -> PathBuf {
        self.version_dir().join("vr-server")
    }

    /// Every ssh call as its argv words.
    pub fn calls(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.bin.join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| {
                l.split('\u{1f}')
                    .filter(|w| !w.is_empty())
                    .map(String::from)
                    .collect()
            })
            .collect()
    }

    fn calls_with(&self, needle: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.iter().any(|w| w.contains(needle)))
            .count()
    }

    pub fn uploads(&self) -> usize {
        self.calls_with("vr-server.tmp")
    }

    pub fn launches(&self) -> usize {
        self.calls_with("--stdio")
    }

    /// Temp files of an upload left anywhere under the install dir.
    pub fn temps(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        walk(&self.install_dir(), &mut |p| {
            if p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".vr-server.tmp."))
            {
                out.push(p.to_path_buf());
            }
        });
        out
    }

    fn pid_file(&self, p: &Path) -> i32 {
        fs::read_to_string(p)
            .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
            .trim()
            .parse()
            .expect("pid")
    }

    /// The local ssh of the last launch: its pid is its process group (own group per spawn).
    pub fn ssh_pid(&self) -> i32 {
        self.pid_file(&self.bin.join("launch.pid"))
    }

    /// The helper of the last launch (behind the relay, or the ssh process itself).
    pub fn helper_pid(&self) -> i32 {
        if self.shim.join("relay").exists() {
            self.pid_file(&self.shim.join("helper.pid"))
        } else {
            self.ssh_pid()
        }
    }

    /// The relay process that copies the helper's output to the local ssh's stdout.
    pub fn down_pid(&self) -> i32 {
        self.pid_file(&self.shim.join("down.pid"))
    }

    /// Ends every process of the local ssh at once, as `kill -9` of a real ssh does.
    pub fn kill_ssh(&self) {
        signal_group(self.ssh_pid(), rustix::process::Signal::KILL);
    }

    /// A new file under the host's home with `body`; returns its path.
    pub fn file(&self, rel: &str, body: &[u8]) -> PathBuf {
        let p = self.home.join(rel);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).expect("mkdir");
        }
        fs::write(&p, body).expect("write");
        p
    }

    /// A pid file of this host, `None` when it was never written.
    fn recorded(&self, p: &Path) -> Option<i32> {
        fs::read_to_string(p).ok()?.trim().parse().ok()
    }
}

/// On success and on panic alike: no process of the host outlives its test. The helper runs in
/// its own session behind the relay, so killing the local ssh does not reach it, and a test
/// that fails while the helper is stopped would otherwise leave it stopped forever.
impl Drop for Host {
    fn drop(&mut self) {
        let helper = self.recorded(&self.shim.join("helper.pid"));
        let ssh = self.recorded(&self.bin.join("launch.pid"));
        reap(&self.root, helper, ssh);
    }
}

pub fn walk(dir: &Path, f: &mut dyn FnMut(&Path)) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        f(&p);
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk(&p, f);
        }
    }
}

/// A clock that never waits (reconnect tries follow each other at once).
#[derive(Clone, Default)]
pub struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _d: Duration, _stop: &Stop) {}
}

// --------------------------------------------------------------------------- processes

fn pid(n: i32) -> rustix::process::Pid {
    rustix::process::Pid::from_raw(n).expect("pid")
}

pub fn signal(n: i32, s: rustix::process::Signal) {
    let _ = rustix::process::kill_process(pid(n), s);
}

pub fn signal_group(n: i32, s: rustix::process::Signal) {
    let _ = rustix::process::kill_process_group(pid(n), s);
}

/// Alive and not a zombie.
pub fn alive(n: i32) -> bool {
    match fs::read_to_string(format!("/proc/{n}/stat")) {
        // The state follows the last `)`: the name may hold spaces or parentheses.
        Ok(s) => s
            .rsplit_once(')')
            .is_some_and(|(_, rest)| !rest.trim_start().starts_with(['Z', 'X'])),
        Err(_) => false,
    }
}

/// Waits until `f` holds, checking every 10 ms up to `limit`; `false` when it never did.
pub fn wait_for(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Live processes whose working folder is `dir` or below it, as (pid, command line). Every
/// process of a test starts beneath its temp folder (ssh in the state dir, the helper beside
/// it, terminals and agents in the workspace folder) and children keep that folder, so this
/// finds processes that left the session and process group too. The helper (not dumpable,
/// cwd hidden) is found by its command line, the installed path beneath `dir`.
pub fn procs_under(dir: &Path) -> Vec<(i32, String)> {
    scan_under(dir)
        .into_iter()
        .map(|(p, cmd)| (p.pid, cmd))
        .collect()
}

/// The scan behind [`procs_under`]: each start time is read before and after the folder check,
/// so a pid that changed hands during the check is left out.
fn scan_under(dir: &Path) -> Vec<(Proc, String)> {
    let me = std::process::id() as i32;
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(n) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        if n == me || !alive(n) {
            continue;
        }
        let Some(before) = proc_of(n) else {
            continue;
        };
        let cmd = cmdline(n);
        // A helper is not dumpable: its cwd link is hidden, its program (argv[0], the installed
        // path beneath the test folder) is not. Only argv[0] counts: a `tail -f` or `ls` that
        // merely names the folder in its arguments is someone else's (and `reap` kills these).
        let here = fs::read_link(format!("/proc/{n}/cwd")).is_ok_and(|c| c.starts_with(dir))
            || cmd.starts_with(&format!("{}/", dir.display()));
        if here && proc_of(n) == Some(before) {
            out.push((before, cmd));
        }
    }
    out
}

/// A process for good: its pid and its start time (a pid alone can be given to another program
/// once the process ends).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub start: u64,
}

/// Parent pid and start time (`/proc/<pid>/stat` fields 4 and 22); `None` when gone.
fn stat_ppid_start(n: i32) -> Option<(i32, u64)> {
    let s = fs::read_to_string(format!("/proc/{n}/stat")).ok()?;
    // The fields follow the last `)`: the name may hold spaces or parentheses.
    let (_, rest) = s.rsplit_once(')')?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// The process `n` as it is now (`None` when gone).
pub fn proc_of(n: i32) -> Option<Proc> {
    stat_ppid_start(n).map(|(_, start)| Proc { pid: n, start })
}

/// Sends `s` to `p` only if it is still that process: the pidfd pins whatever process holds the
/// pid now, the start time read after opening it says whether that is `p`, and the signal goes
/// through the pidfd, so a pid reused at any point is never signalled. `false` when not sent.
pub fn signal_same(p: Proc, s: rustix::process::Signal) -> bool {
    let Some(raw) = rustix::process::Pid::from_raw(p.pid) else {
        return false;
    };
    let Ok(fd) = rustix::process::pidfd_open(raw, rustix::process::PidfdFlags::empty()) else {
        return false;
    };
    proc_of(p.pid) == Some(p) && rustix::process::pidfd_send_signal(&fd, s).is_ok()
}

/// The processes of [`procs_under`] with their identity (see [`scan_under`]).
pub fn procs_under_ids(dir: &Path) -> Vec<Proc> {
    scan_under(dir).into_iter().map(|(p, _)| p).collect()
}

/// Ends every process of a test folder: the stopped-or-running helper first (CONT, then KILL),
/// then the local ssh, then whatever still runs beneath `root` (the ssh's group members among
/// them). A recorded pid is signalled only while it is still one of the folder's processes, and
/// every signal goes through [`signal_same`], so a pid the system gave to another program is
/// never touched. Never panics: it also runs while unwinding.
pub fn reap(root: &Path, helper: Option<i32>, ssh: Option<i32>) {
    use rustix::process::Signal;
    let mine = |n: i32| procs_under_ids(root).into_iter().find(|p| p.pid == n);
    if let Some(h) = helper.and_then(mine) {
        signal_same(h, Signal::CONT);
        signal_same(h, Signal::KILL);
    }
    if let Some(s) = ssh.and_then(mine) {
        signal_same(s, Signal::KILL);
    }
    // Children may still be forking when the first pass runs; a few passes settle it.
    wait_for(Duration::from_secs(5), || {
        let left = procs_under_ids(root);
        for p in &left {
            signal_same(*p, Signal::CONT);
            signal_same(*p, Signal::KILL);
        }
        left.is_empty()
    });
}

/// Live descendants of `root` (children, their children…), by walking parent pids, each with
/// its start time so a later signal can check it is still the same process.
pub fn descendants(root: i32) -> Vec<Proc> {
    let mut all: Vec<(Proc, i32)> = Vec::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok())
                && let Some((parent, start)) = stat_ppid_start(n)
                && alive(n)
            {
                all.push((Proc { pid: n, start }, parent));
            }
        }
    }
    let mut out: Vec<Proc> = Vec::new();
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        for (p, _) in all.iter().filter(|(_, pp)| *pp == parent) {
            out.push(*p);
            parents.push(p.pid);
        }
    }
    out
}

/// The command line of a process, words joined by spaces ("" when gone).
pub fn cmdline(n: i32) -> String {
    fs::read(format!("/proc/{n}/cmdline"))
        .map(|b| {
            String::from_utf8_lossy(&b)
                .replace('\0', " ")
                .trim()
                .to_string()
        })
        .unwrap_or_default()
}

/// Bytes waiting unread in the pipe or FIFO on the stdout of process `n` (0 when it cannot be
/// opened). Opened without blocking and only to ask, so it adds no reader for longer than that.
pub fn queued_out(n: i32) -> u64 {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(format!("/proc/{n}/fd/1"))
        .and_then(|f| rustix::io::ioctl_fionread(&f).map_err(std::io::Error::from))
        .unwrap_or(0)
}

/// Collects events until `done` matches one; panics with what came when it does not in time.
pub fn until(
    rx: &mpsc::Receiver<RemoteEvent>,
    limit: Duration,
    done: impl Fn(&RemoteEvent) -> bool,
) -> Vec<RemoteEvent> {
    let end = Instant::now() + limit;
    let mut got = Vec::new();
    loop {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(e) => {
                let stop = done(&e);
                got.push(e);
                if stop {
                    return got;
                }
            }
            Err(_) => panic!("no matching event in time; got {got:?}"),
        }
    }
}

// --------------------------------------------------------------------------- client log capture

/// Every `tracing` event of this test process at every level, fields included, as text, and
/// whether this capture became the process's subscriber. When it did not (another one came
/// first), the log stays empty and any "absent from the client log" check would prove nothing,
/// so callers assert the flag.
pub fn client_log() -> (&'static Mutex<Vec<String>>, bool) {
    static LOG: OnceLock<(&'static Mutex<Vec<String>>, bool)> = OnceLock::new();
    *LOG.get_or_init(|| {
        let log: &'static Mutex<Vec<String>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        // A test binary sets it once; every thread of the client writes into it.
        let installed = tracing::subscriber::set_global_default(Capture(log)).is_ok();
        (log, installed)
    })
}

struct Capture(&'static Mutex<Vec<String>>);

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={value:?}", field.name()));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push_str(&format!(" {}={value}", field.name()));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::TRACE)
    }
    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut f = Fields(format!("span {}", attrs.metadata().name()));
        attrs.record(&mut f);
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(f.0);
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut f = Fields("record".into());
        values.record(&mut f);
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(f.0);
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let m = event.metadata();
        let mut f = Fields(format!("{} {}", m.level(), m.target()));
        event.record(&mut f);
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(f.0);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}
