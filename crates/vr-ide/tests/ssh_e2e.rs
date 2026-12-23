//! Saved SSH connections end to end, on a real user-level OpenSSH server (S2-25):
//! - the canary sweep (SEC-S2-28): Add with Test connection → restart → Connect → drop →
//!   reconnect → a passphrase-key connection → Disconnect → Remove, with the password canary
//!   and the passphrase canary, every `tracing` event of this process captured at every level
//!   (what `RUST_LOG=trace` turns on), `session.toml` written while the form holds the password
//!   and while connected, and every command line and environment of every ssh, askpass, helper
//!   and server process sampled from `/proc` while it runs; then no canary anywhere; the
//!   askpass variables only in a master's environment and its askpass child's (SEC-S2-12); the
//!   SSH tabs close before the helper ends, the helper before the master (AC-9);
//! - a forced panic on the main thread with the password in the add form (product panic hook);
//! - no insta snapshot holds a canary (SEC-S2-27);
//! - unknown host key asks with the fingerprint (Cancel changes nothing, Accept writes
//!   known_hosts through ssh), a changed host key blocks (AC-4, AC-5): with no removal command
//!   when the key is in a custom known_hosts file, with a working `ssh-keygen -R` when it is
//!   in `~/.ssh/known_hosts` (a child process of the test with a private `HOME`);
//! - `kill -9` of `vr-ide --tui` leaves no ssh or askpass process within 2 s (SEC-S2-22), both
//!   while its master waits on a host key question and once it is connected (no askpass child:
//!   only the master's parent-death signal ends it).
//!
//! The window runs in this process on vr-ide's real attempt code with three test-only changes
//! in its backend: ssh is the server's client wrapper (`ssh -F <temp config>`: the user's own
//! ssh config, keys, agent and known hosts are never read), the askpass program is the built
//! `vr-ide` binary (same wire version as this build), and the helper comes from a temp copy of
//! `dist/server` (needs `scripts/build-server.sh`). The keyring is the in-memory store; the
//! session keeper of `vr-ide --session` writes `session.toml` in the window's state folder.
//!
//! A case that needs sshd, ssh-keygen, gcc or openssl (password login through the S2-1 getspnam
//! shim) and does not find them fails naming the cause, unless `VR_REMOTE_E2E_SKIP=1` is set:
//! then it prints a `SKIP` line (see `common::cannot_run`). It never passes silently.

#[path = "../../vr-remote/tests/common/mod.rs"]
mod common;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Keymap, Settings};
use vr_core::place::PlaceId;
use vr_core::testutil::procfs::{left_this_image, read_once, settled_listing};
use vr_ide::app::App;
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::commands::dialog::DialogAction;
use vr_ide::commands::explorer_ssh::SshRequest;
use vr_ide::commands::ssh_dialogs::SshAsk;
use vr_ide::commands::ssh_form::{self, AUTH, BTN_TEST, HOST, NAME, PASSWORD, PORT, USER};
use vr_ide::remote::connect::{Link, PlanRequest};
use vr_ide::ssh_conn::askpass::GHost;
use vr_ide::ssh_conn::attempt::{Backend, MasterBackend, MasterHandle, Question, Questions};
use vr_ide::ssh_conn::connector::{Connectors, SshConnectors};
use vr_ide::ssh_conn::model::{
    Busy, ConnId, ConnState, Fail, SavedConnection, Secret, SecretKind, SecretStore, SshAction,
    StoreError, StoreKind, StoredSecret,
};
use vr_ide::ssh_conn::secret_store::binding;
use vr_ide::ssh_conn::store::{AuthChoice, Draft, Store};
use vr_ide::ui::dialog::{DialogWidget, FormFocus, Outcome};
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, Remote};
use vr_remote::ssh::argv::{SshEndpoint, clean_path};
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterSpec};
use vr_remote::supervisor::{Connector, RestartFn, Stop};

use common::{RealSshd, SshdSetup};

/// The password canary of the threat model.
const CANARY_PW: &str = "CANARY-PW-7f3a";
/// The passphrase canary of the threat model.
const CANARY_PP: &str = "CANARY-PP-91c2";
/// Upper bound for one step against the real server; a pass is much faster.
const WAIT: Duration = Duration::from_secs(60);
/// The gap between two background passes of the window (an askpass child waits about this
/// long for its answer, so the sampler sees it).
const PASS_GAP: Duration = Duration::from_millis(20);
/// Set in the child that forces the panic: its private folder.
const PANIC_VAR: &str = "VR_SSH_E2E_PANIC_DIR";
const ASKPASS: &str = env!("CARGO_BIN_EXE_vr-ide");

/// The real-server cases run one at a time: each samples every ssh process of this test
/// binary, and the machine runs one user-level sshd per case.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// The built helper when this machine can run a real-sshd case; `None` when
/// `common::cannot_run` allowed a skip.
fn can_run(test: &str, password: bool, helper: bool) -> Option<Option<common::Built>> {
    if let Some(why) = common::sshd_missing(password) {
        common::cannot_run(test, &why);
        return None;
    }
    if !helper {
        return Some(None);
    }
    common::built(test).map(Some)
}

/// Which canary `bytes` holds.
fn canary_in(bytes: &[u8]) -> Option<&'static str> {
    [CANARY_PW, CANARY_PP]
        .into_iter()
        .find(|c| bytes.windows(c.len()).any(|w| w == c.as_bytes()))
}

/// Every file beneath `dir` that holds a canary.
fn files_with_canary(dir: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    common::walk(dir, &mut |p| {
        if fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
            && let Ok(b) = fs::read(p)
            && let Some(c) = canary_in(&b)
        {
            out.push((p.to_path_buf(), c));
        }
    });
    out
}

fn private_dir(p: &Path) {
    fs::create_dir_all(p).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

/// The in-memory keyring of these tests (the threat model's test store). Its `Debug` prints every
/// kept value through the product's own `StoredSecret` / `Secret` `Debug`.
#[derive(Debug, Default)]
struct Keyring {
    values: Mutex<Vec<((ConnId, SecretKind), StoredSecret)>>,
}

impl Keyring {
    fn lock(&self) -> MutexGuard<'_, Vec<((ConnId, SecretKind), StoredSecret)>> {
        self.values.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn holds(&self, id: &ConnId, kind: SecretKind) -> bool {
        self.lock().iter().any(|(k, _)| *k == (*id, kind))
    }
}

impl SecretStore for Keyring {
    fn kind(&self) -> StoreKind {
        StoreKind::SecretService
    }

    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        Ok(
            (self.lock().iter().find(|(k, _)| *k == (*id, kind))).map(|(_, s)| StoredSecret {
                binding: s.binding,
                secret: Secret::new(s.secret.expose().to_vec()),
            }),
        )
    }

    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        self.delete(id, kind)?;
        self.lock().push((
            (*id, kind),
            StoredSecret {
                binding: secret.binding,
                secret: Secret::new(secret.secret.expose().to_vec()),
            },
        ));
        Ok(())
    }

    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        self.lock().retain(|(k, _)| *k != (*id, kind));
        Ok(())
    }
}

// --------------------------------------------------------------------------- backend

/// Where the helper is found: `<dir>/server/<triple>/vr-server`, a copy of `dist/server`.
fn helper_dir(root: &Path, built: Option<&common::Built>) -> PathBuf {
    let dir = root.join("helpers");
    if let Some(b) = built {
        let to = dir.join("server").join(b.triple);
        fs::create_dir_all(&to).unwrap();
        fs::copy(&b.path, to.join("vr-server")).unwrap();
    }
    dir
}

/// The helper options of a connect in these tests: the temp helper copy, never a download.
fn helper_options(opts: &mut ConnectOptions, helpers: &Path) {
    opts.helper.exe_dir = helpers.to_path_buf();
    opts.helper.cache_dir = helpers.join("cache");
    opts.helper.download = false;
}

/// vr-ide's real backend with the server's ssh wrapper, the built binary as askpass program
/// and the temp helper copy.
struct E2eBackend {
    ssh: PathBuf,
    askpass: PathBuf,
    helpers: PathBuf,
    /// Every question vr-ide's askpass server took from an askpass child, first connects and
    /// restarts alike (both get their askpass side here), as `Debug` (attempt and class).
    asked: Arc<Mutex<Vec<String>>>,
}

impl E2eBackend {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// The real askpass side of an attempt, noting each question it hands to the window.
struct NotedQuestions {
    inner: Box<dyn Questions>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Questions for NotedQuestions {
    fn master_env(&self, exe: &Path) -> Vec<(OsString, OsString)> {
        self.inner.master_env(exe)
    }

    fn register(&mut self, pid: i32, attempt: u64, entry: &SavedConnection, names: &GHost) {
        self.inner.register(pid, attempt, entry, names);
    }

    fn poll(&mut self) -> Vec<Question> {
        let got = self.inner.poll();
        (self.asked.lock().unwrap_or_else(|p| p.into_inner()))
            .extend(got.iter().map(|q| format!("{q:?}")));
        got
    }
}

impl Backend for E2eBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(self.askpass.clone())
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        Ok(Link {
            ep: SshEndpoint::new(
                self.ssh.clone(),
                req.words.clone(),
                clean_path(&req.path_env),
                req.env_remove.clone(),
                req.state_dir.clone(),
            ),
            cm: ControlMaster::plan_owned(&req.state_dir, None)?,
        })
    }

    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        Ok(Box::new(NotedQuestions {
            inner: MasterBackend.questions(cm_dir)?,
            asked: self.asked.clone(),
        }))
    }

    fn spawn_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        MasterBackend.spawn_master(link, spec, cancel)
    }

    fn start_helper(
        &self,
        link: &Link,
        mut opts: ConnectOptions,
        steps: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        helper_options(&mut opts, &self.helpers);
        MasterBackend.start_helper(link, opts, steps, cancel)
    }

    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        MasterBackend.open_root(remote, folder)
    }

    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        MasterBackend.open_root_in(fs, folder)
    }
}

/// vr-ide's real reconnect connectors with the temp helper copy.
struct E2eConnectors {
    helpers: PathBuf,
}

impl Connectors for E2eConnectors {
    fn connector(
        &self,
        link: &Link,
        mut opts: ConnectOptions,
        restart: Box<RestartFn>,
    ) -> Box<dyn Connector> {
        helper_options(&mut opts, &self.helpers);
        SshConnectors.connector(link, opts, restart)
    }

    fn start_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        stop: &Stop,
        spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        SshConnectors.start_master(link, spec, stop, spawned)
    }
}

// --------------------------------------------------------------------------- /proc sampler

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The headless master (`ControlMaster=yes`).
    Master,
    /// Any other ssh call (`-V`, `-G`, `-O`, hidden channels).
    Ssh,
    /// vr-ide run by ssh as `SSH_ASKPASS`.
    Askpass,
    /// The helper on the server.
    Helper,
    /// Any other process of the server: its session processes, the login and `sh -c` shells
    /// that run the probe, upload and launch scripts (the launch shell becomes the helper by
    /// `exec`, so it holds the helper's environment), and the helper's terminal shells.
    Server,
}

/// What reading `/proc/<pid>/environ` gave.
#[derive(Debug, Clone, PartialEq)]
enum Env {
    /// Not read yet, or the program changed (an `exec`) since.
    Unread,
    Read(Vec<u8>),
    /// `EACCES`: the process made itself not dumpable (askpass, helper, sshd's own).
    Denied,
}

#[derive(Debug, Clone)]
struct Sample {
    kind: Kind,
    proc: common::Proc,
    parent: i32,
    /// Every command line the process had (an `exec` changes it), in order.
    cmdlines: Vec<Vec<u8>>,
    /// Of the latest command line.
    env: Env,
    /// The latest read of `env` found the process past that command line's program: ended, or
    /// running another one after an `exec`.
    passed: bool,
    /// What those reads gave: the environment of one of the two programs, unknown which.
    crossed: Vec<Vec<u8>>,
    /// Read errors other than `EACCES` while the process was still there: never expected.
    odd: Vec<String>,
    first_scan: u64,
    last_scan: u64,
    /// Seen in the test's process tree at least once (otherwise only by the machine scan).
    in_tree: bool,
    /// When the latest recorded command line was read.
    cmd_at: Instant,
}

/// What kind of process `cmdline` is; `server` when it descends from the sshd.
fn classify(cmdline: &[u8], askpass: &Path, server: bool) -> Option<Kind> {
    let other = server.then_some(Kind::Server);
    let argv0 = cmdline.split(|b| *b == 0).next().unwrap_or_default();
    let Ok(argv0) = std::str::from_utf8(argv0).map(Path::new) else {
        return other;
    };
    if argv0 == askpass {
        return Some(Kind::Askpass);
    }
    match argv0.file_name().and_then(|n| n.to_str()) {
        Some("vr-server") => Some(Kind::Helper),
        Some("ssh") if cmdline.windows(17).any(|w| w == b"ControlMaster=yes") => Some(Kind::Master),
        Some("ssh") => Some(Kind::Ssh),
        _ => other,
    }
}

/// Parent pid and start time (`/proc/<pid>/stat` fields 4 and 22) of a live, not zombie process.
fn stat(n: i32) -> Option<(i32, u64)> {
    let s = fs::read_to_string(format!("/proc/{n}/stat")).ok()?;
    let (_, rest) = s.rsplit_once(')')?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    if matches!(f.first(), Some(&"Z") | Some(&"X")) {
        return None;
    }
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// Process `n`'s command line, taken in one `read` call (`read_once`): a read in several calls
/// that spans an exec joins the start of the old command line to the end of the new one, a
/// command line no program had.
fn cmdline_of(n: i32) -> io::Result<Vec<u8>> {
    read_once(Path::new(&format!("/proc/{n}/cmdline")))
}

/// The bound of one settled listing of a process's threads ([`children`]).
const SETTLE: Duration = Duration::from_millis(200);

/// The children of process `n`: every thread's `/proc/<n>/task/<tid>/children`, read until two
/// reads agree (`settled_listing`: a one-shot walk can skip a live thread, and its children,
/// while another thread of `n` ends). Empty when `n` is gone; any other read error panics (fail
/// closed: [`Sampler::finish`] passes a sampler thread's panic on).
fn children(n: i32) -> Vec<i32> {
    match settled_listing(Path::new(&format!("/proc/{n}/task")), true, SETTLE) {
        Ok(l) => l.pids.iter().filter_map(|c| c.parse().ok()).collect(),
        Err(_) if !common::alive(n) => Vec::new(),
        Err(e) => panic!("sampler: the children of {n}: {e}"),
    }
}

/// Every live process beneath `root` (not `root` itself) with its parent, walked through the
/// children lists: a few reads per process of this test instead of one per process of the
/// machine, so a scan is short enough to see an askpass child that lives a few milliseconds.
fn tree(root: i32) -> Vec<(common::Proc, i32)> {
    let mut out = Vec::new();
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        for n in children(parent) {
            if let Some((pp, start)) = stat(n)
                && pp == parent
            {
                out.push((common::Proc { pid: n, start }, parent));
                parents.push(n);
            }
        }
    }
    out
}

/// The pids beneath `roots` in `all` (not the roots themselves).
fn below(all: &[(common::Proc, i32)], roots: &[i32]) -> Vec<i32> {
    let mut out = Vec::new();
    let mut parents = roots.to_vec();
    while let Some(parent) = parents.pop() {
        for (p, _) in all.iter().filter(|(_, pp)| *pp == parent) {
            out.push(p.pid);
            parents.push(p.pid);
        }
    }
    out
}

/// One process [`our_procs`] found.
struct Found {
    kind: Kind,
    proc: common::Proc,
    parent: i32,
    cmd: Vec<u8>,
    /// When `cmd` was read.
    at: Instant,
    /// The sampler's scan count right before the process was read, when the scan is slow enough
    /// for the count to move meanwhile; `None` takes the scan's own number.
    scan: Option<u64>,
}

/// The ssh, askpass, helper and server processes of this test: every one descends from this
/// test process (ssh and its askpass children from the window, the server side from the sshd
/// in `servers`, which this test started).
fn our_procs(servers: &[i32], askpass: &Path) -> Vec<Found> {
    let all = tree(std::process::id() as i32);
    let server = below(&all, servers);
    let mut out = Vec::new();
    for n in below(&all, &[std::process::id() as i32]) {
        let Some(&(p, parent)) = all.iter().find(|(p, _)| p.pid == n) else {
            continue;
        };
        let Ok(cmd) = cmdline_of(n) else {
            continue;
        };
        if cmd.is_empty() {
            continue;
        }
        if let Some(kind) = classify(&cmd, askpass, server.contains(&n)) {
            out.push(Found {
                kind,
                proc: p,
                parent,
                cmd,
                at: Instant::now(),
                scan: None,
            });
        }
    }
    out
}

/// This test's processes anywhere on the machine, by folder: for each `(dir, server)` every
/// process whose program or working folder is beneath `dir` (`common::procs_under`), counted as
/// the server's when `server`. A slower scan than [`our_procs`] (all of `/proc`), but it also
/// finds a process that left the test's process tree: one reparented to init or a subreaper
/// once its session ended.
fn procs_in(dirs: &[(PathBuf, bool)], askpass: &Path, scans: Option<&AtomicU64>) -> Vec<Found> {
    let mut out = Vec::new();
    for (dir, server) in dirs {
        for p in common::procs_under_ids(dir) {
            // Taken before the process is read: a thread stalled after the reads cannot label
            // a process with a count that moved while it was alive.
            let scan = scans.map(|s| s.load(Ordering::SeqCst));
            let Some((parent, start)) = stat(p.pid) else {
                continue;
            };
            let Ok(cmd) = cmdline_of(p.pid) else {
                continue;
            };
            if start != p.start || cmd.is_empty() {
                continue;
            }
            if let Some(kind) = classify(&cmd, askpass, *server) {
                out.push(Found {
                    kind,
                    proc: p,
                    parent,
                    cmd,
                    at: Instant::now(),
                    scan,
                });
            }
        }
    }
    out
}

/// Reads the environment of `s` (see [`Env`]) when it is not known for its current program.
fn read_env(s: &mut Sample) {
    if s.env != Env::Unread {
        return;
    }
    let pid = s.proc.pid;
    // In one call (`read_once`): a read in several calls that spans an exec stops short in the
    // old program's environment. It comes first and the process is checked after it: exec only
    // moves forward, so a command line still equal to the latest recorded one means the
    // environment was that program's (or reads empty, opened before an exec and read after it).
    let got = read_once(Path::new(&format!("/proc/{pid}/environ")));
    // Still the same process running the same program: otherwise the answer may belong to
    // another program, and the next scan reads again.
    let now = common::proc_of(pid);
    let same = now == Some(s.proc) && cmdline_of(pid).ok().as_ref() == s.cmdlines.last();
    s.passed = !same;
    if !same {
        // Kept for the secret checks: the process may be gone before the next scan.
        if let Ok(b) = got
            && !b.is_empty()
            && now.is_none_or(|p| p == s.proc)
        {
            s.crossed.push(b);
        }
        return;
    }
    match got {
        Ok(b) if !b.is_empty() => s.env = Env::Read(b),
        // An ending process has no environment left; it is read again while it lives.
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => s.env = Env::Denied,
        Err(e) => {
            if common::alive(pid) {
                s.odd.push(e.to_string());
            }
        }
    }
}

/// Adds what one scan found of a process to `seen` at scan number `scan`. A find whose command
/// line was read before the latest recorded one and differs from it (the program before an
/// `exec` the other scan already recorded) is dropped, so the recorded command lines keep their
/// real order.
fn record(seen: &Mutex<Vec<Sample>>, f: Found, scan: u64, in_tree: bool) {
    let mut all = seen.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(s) = all.iter_mut().find(|x| x.proc == f.proc)
        && f.at < s.cmd_at
        && s.cmdlines.last() != Some(&f.cmd)
    {
        // A program before the latest `exec`: kept (before it) when not recorded yet, so its
        // command line is still checked for a canary.
        if !s.cmdlines.contains(&f.cmd) {
            let last = s.cmdlines.len() - 1;
            s.cmdlines.insert(last, f.cmd);
        }
        return;
    }
    let i = match all.iter().position(|x| x.proc == f.proc) {
        Some(i) => i,
        None => {
            all.push(Sample {
                kind: f.kind,
                proc: f.proc,
                parent: f.parent,
                cmdlines: Vec::new(),
                env: Env::Unread,
                passed: false,
                crossed: Vec::new(),
                odd: Vec::new(),
                first_scan: scan,
                last_scan: scan,
                in_tree: false,
                cmd_at: f.at,
            });
            all.len() - 1
        }
    };
    let sample = &mut all[i];
    sample.last_scan = sample.last_scan.max(scan);
    sample.in_tree |= in_tree;
    sample.cmd_at = sample.cmd_at.max(f.at);
    if sample.cmdlines.last() != Some(&f.cmd) {
        sample.cmdlines.push(f.cmd);
        sample.kind = f.kind;
        sample.env = Env::Unread;
        sample.passed = false;
    }
    read_env(sample);
}

/// Whether a shell last seen at scan `last` outlived its helper, last seen at scan `helper_last`.
/// A shell is read by the slower machine scan, which numbers it with the count at its read, one
/// ahead of the tree walk that last saw the helper when both were alive then.
fn outlived(last: u64, helper_last: Option<u64>) -> bool {
    helper_last.is_some_and(|h| last > h + 1)
}

/// Samples this test's processes until stopped: every command line a process had, and its
/// environment for its latest program. One thread walks the test's process tree
/// ([`our_procs`]) about every millisecond, short enough to see an askpass child that lives a
/// few milliseconds; another scans the whole machine by folder ([`procs_in`] over `dirs`), so a
/// process that left the tree is sampled too. Both number their finds with the tree walk's
/// scan count (the machine scan reads it per find, right before reading the process).
struct Sampler {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Sample>>>,
    threads: Vec<JoinHandle<()>>,
}

impl Sampler {
    fn start(servers: Vec<i32>, askpass: PathBuf, dirs: Vec<(PathBuf, bool)>) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let seen: Arc<Mutex<Vec<Sample>>> = Arc::default();
        let scans = Arc::new(AtomicU64::new(0));
        let tree = {
            let (stop, seen, scans, askpass) =
                (stop.clone(), seen.clone(), scans.clone(), askpass.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let scan = scans.fetch_add(1, Ordering::SeqCst) + 1;
                    for f in our_procs(&servers, &askpass) {
                        record(&seen, f, scan, true);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        let machine = {
            let (stop, seen) = (stop.clone(), seen.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    for f in procs_in(&dirs, &askpass, Some(&scans)) {
                        let scan = f.scan.unwrap_or(0);
                        record(&seen, f, scan, false);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        };
        Sampler {
            stop,
            seen,
            threads: vec![tree, machine],
        }
    }

    /// How many processes of `kind` were sampled so far.
    fn count(&self, kind: Kind) -> usize {
        (self.seen.lock().unwrap_or_else(|p| p.into_inner()).iter())
            .filter(|s| s.kind == kind)
            .count()
    }

    /// Stops the sampling threads and returns what they saw; a sampling thread that panicked
    /// (a `/proc` read it cannot judge) fails the caller with that panic.
    fn finish(mut self) -> Vec<Sample> {
        self.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            if let Err(why) = t.join() {
                std::panic::resume_unwind(why);
            }
        }
        self.seen.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// Everything the sampled processes break of SEC-S2-28 and SEC-S2-12, each as a line:
/// - no canary in any command line any process had, nor in any environment read;
/// - the askpass variables only in the environment of a master and of its askpass child (which
///   inherits it); never in another ssh call, the helper or anything on the server;
/// - every master's environment read (a master is dumpable); the askpass and helper refuse it
///   with `EACCES` (not dumpable) or were read before they hardened; no other read error. Only
///   a helper's fork that was gone before its read is excused (`passing_fork`);
/// - no more askpass children than the `questions` vr-ide's askpass server took (each question
///   comes from one); every one of the `held` questions the test answered in the window (the
///   child waits for the answer, and the test waited for its sample) and at least one of those
///   answered at once from the keyring or the form (a child of a few milliseconds, which a
///   starved sampler may miss);
/// - at least four masters, one helper, and the server side read too (the launch shell's
///   environment is the helper's).
fn sample_problems(samples: &[Sample], questions: usize, held: usize) -> Vec<String> {
    let mut out = Vec::new();
    let masters: Vec<i32> = (samples.iter())
        .filter(|s| s.kind == Kind::Master)
        .map(|s| s.proc.pid)
        .collect();
    // A master's fork before it runs the askpass program carries the master's command line.
    let primary = |s: &Sample| s.kind == Kind::Master && !masters.contains(&s.parent);
    // A helper's fork on its way to run a terminal's shell, past the helper's program at the
    // read: its environment there was a copy of the helper's, so the helper's answer covers it.
    let passing_fork = |s: &Sample| {
        s.passed
            && samples.iter().any(|h| {
                h.kind == Kind::Helper
                    && h.proc.pid == s.parent
                    && h.env != Env::Unread
                    && s.cmdlines.len() == 1
                    && s.cmdlines.last() == h.cmdlines.last()
            })
    };
    for s in samples {
        let shown: Vec<String> = (s.cmdlines.iter())
            .map(|c| String::from_utf8_lossy(c).replace('\0', " "))
            .collect();
        if s.cmdlines.iter().any(|c| canary_in(c).is_some()) {
            out.push(format!(
                "{:?} command line holds a canary: {shown:?}",
                s.kind
            ));
        }
        let latest = match &s.env {
            Env::Read(env) => Some(env),
            _ => None,
        };
        for env in s.crossed.iter().chain(latest) {
            if let Some(c) = canary_in(env) {
                out.push(format!("{:?} environment holds {c}: {shown:?}", s.kind));
            }
            let askpass_env = (env.split(|b| *b == 0))
                .any(|v| v.starts_with(b"VR_IDE_ASKPASS_") || v.starts_with(b"SSH_ASKPASS"));
            if askpass_env && !matches!(s.kind, Kind::Master | Kind::Askpass) {
                out.push(format!("{:?} has askpass variables: {shown:?}", s.kind));
            }
        }
        if !s.odd.is_empty() {
            out.push(format!(
                "{:?} environment read failed other than EACCES: {:?} {shown:?}",
                s.kind, s.odd
            ));
        }
        let unread = s.env == Env::Unread;
        let seen_twice = s.last_scan > s.first_scan;
        if primary(s) && !matches!(s.env, Env::Read(_)) {
            out.push(format!(
                "master environment not read ({:?}): {shown:?}",
                s.env
            ));
        }
        let excused = match s.kind {
            Kind::Helper => passing_fork(s),
            Kind::Askpass => !seen_twice,
            _ => true,
        };
        if unread && !excused {
            out.push(format!("{:?} environment never tried: {shown:?}", s.kind));
        }
    }
    let count = |k: Kind| samples.iter().filter(|s| s.kind == k).count();
    let read = |k: Kind| {
        (samples.iter())
            .filter(|s| s.kind == k && matches!(s.env, Env::Read(_)))
            .count()
    };
    let primaries = samples.iter().filter(|s| primary(s)).count();
    if primaries < 4 {
        out.push(format!(
            "{primaries} masters sampled, want test, connect, reconnect, key"
        ));
    }
    let at_once = usize::from(questions > held);
    if !(held + at_once..=questions).contains(&count(Kind::Askpass)) {
        let seen: Vec<String> = (samples.iter())
            .filter(|s| matches!(s.kind, Kind::Master | Kind::Askpass))
            .map(|s| {
                format!(
                    "{:?} pid {} parent {} scans {}..{}",
                    s.kind, s.proc.pid, s.parent, s.first_scan, s.last_scan
                )
            })
            .collect();
        out.push(format!(
            "{} askpass children sampled, want {}..={questions} ({held} held for the window's \
             answer, {questions} questions): {seen:#?}",
            count(Kind::Askpass),
            held + at_once,
        ));
    }
    if count(Kind::Helper) < 1 {
        out.push("no helper sampled".into());
    }
    if read(Kind::Server) < 1 {
        out.push("no environment of the server side read".into());
    }
    let readable = samples
        .iter()
        .filter(|s| matches!(s.env, Env::Read(_)))
        .count();
    if readable < primaries + 2 {
        out.push(format!(
            "{readable} environments read, want the masters' and more"
        ));
    }
    out
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The sampler follows an `exec`: a process first seen as a master (a master's fork) that then
/// runs the askpass program is kept as askpass, with both command lines and the environment of
/// its latest program. Here `<temp>/ssh` is a link to `/bin/sh` and `/usr/bin/sleep` plays the
/// askpass program.
#[test]
fn sampler_follows_an_exec_from_master_to_askpass() {
    let _one = serial();
    let tmp = tempfile::Builder::new().prefix("e2s-").tempdir().unwrap();
    let ssh = tmp.path().join("ssh");
    std::os::unix::fs::symlink("/bin/sh", &ssh).unwrap();
    let askpass = PathBuf::from("/usr/bin/sleep");
    let sampler = Sampler::start(Vec::new(), askpass.clone(), Vec::new());
    let mut child = std::process::Command::new(&ssh)
        .args([
            "-c",
            "sleep 0.3; exec /usr/bin/sleep 0.3",
            "ControlMaster=yes",
        ])
        .env("E2E_SAMPLER_MARK", "1")
        .spawn()
        .unwrap();
    let pid = child.id() as i32;
    child.wait().unwrap();
    let samples = sampler.finish();
    let s = (samples.iter())
        .find(|s| s.proc.pid == pid)
        .expect("the process was sampled");
    assert_eq!(s.kind, Kind::Askpass, "{s:?}");
    assert_eq!(s.cmdlines.len(), 2, "both programs' command lines: {s:?}");
    assert!(
        matches!(&s.env, Env::Read(e) if e.windows(16).any(|w| w == b"E2E_SAMPLER_MARK")),
        "the latest program's environment read: {:?}",
        s.env
    );
    assert!(s.odd.is_empty(), "{s:?}");
}

// --------------------------------------------------------------------------- the window

/// One window in this process on a private state, config and recovery folder, with the real
/// attempt code (see the module text) and an in-memory keyring.
struct World {
    app: App,
    keyring: Arc<Keyring>,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    recovery: PathBuf,
    work: PathBuf,
    backend: Arc<E2eBackend>,
    connectors: Arc<E2eConnectors>,
    _tmp: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        vr_ide::ssh_conn::lifecycle::disconnect_all(&mut self.app);
        vr_ide::remote::shutdown(&mut self.app);
        vr_ide::commands::terminal::shutdown(&mut self.app);
        common::reap(&self.root, None, None);
    }
}

fn window(w: &World) -> App {
    let mut app = App::new(
        w.work.clone(),
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.state_dir = Some(w.state.clone());
    app.config_dir = Some(w.config.clone());
    app.recovery_dir = Some(w.recovery.clone());
    app.explorer.visible = true;
    let reg = &mut app.ssh.registry;
    reg.set_backend(w.backend.clone());
    reg.set_connectors(w.connectors.clone());
    reg.set_secret_store(w.keyring.clone());
    let entries = (Store::new(&w.state).load().map(|l| l.entries))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| e.conn.ok())
        .collect();
    reg.set_entries(entries);
    // The session keeper of `vr-ide --session` on the state folder: `session.toml` is written
    // as the window changes (SEC-S2-28 names it).
    let started = vr_ide::session::start(&w.state);
    vr_ide::session::restore(&mut app, started.restore);
    app
}

impl World {
    fn new(sshd: &RealSshd, built: Option<&common::Built>) -> World {
        let tmp = tempfile::Builder::new().prefix("e2w-").tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        private_dir(&root);
        let [state, config, recovery, work] =
            ["state", "config", "recovery", "work"].map(|n| root.join(n));
        for d in [&state, &config, &recovery, &work] {
            private_dir(d);
        }
        let helpers = helper_dir(&root, built);
        let backend = Arc::new(E2eBackend {
            ssh: sshd.ssh(),
            askpass: fs::canonicalize(ASKPASS).unwrap(),
            helpers: helpers.clone(),
            asked: Arc::default(),
        });
        let connectors = Arc::new(E2eConnectors { helpers });
        let mut w = World {
            app: App::new(
                work.clone(),
                Keymap::load(None).0,
                Settings::default(),
                Box::new(MemoryClipboard::new()),
            ),
            keyring: Arc::new(Keyring::default()),
            root,
            state,
            config,
            recovery,
            work,
            backend,
            connectors,
            _tmp: tmp,
        };
        w.app = window(&w);
        w
    }

    /// vr-ide closes (saving its session, then letting the session lock go) and starts again
    /// on the same folders and keyring.
    fn restart(&mut self) {
        vr_ide::session::save_on_quit(&mut self.app);
        vr_ide::remote::shutdown(&mut self.app);
        vr_ide::commands::terminal::shutdown(&mut self.app);
        drop(self.app.session.take());
        self.app = window(self);
        assert!(
            self.app.session.as_ref().is_some_and(|k| k.saves()),
            "the restarted window keeps the session"
        );
    }

    /// SEC-S2-28: the window writes its session now; `session.toml` and the session it would
    /// write hold no canary. The file's text.
    fn session_clean(&mut self, what: &str) -> String {
        vr_ide::session::save_now(&mut self.app);
        vr_ide::session::flush(&mut self.app);
        let file = self.state.join(vr_ide::session::SESSION_FILE);
        let body = fs::read(&file).unwrap_or_else(|e| panic!("{what}: session.toml written: {e}"));
        let text = String::from_utf8_lossy(&body).into_owned();
        assert_eq!(canary_in(&body), None, "{what}: session.toml {text}");
        let snap = format!("{:?}", vr_ide::session::snapshot(&self.app));
        assert_eq!(canary_in(snap.as_bytes()), None, "{what}: session {snap}");
        text
    }

    /// The place of connection `id` while it is open.
    fn place_of(&self, id: ConnId) -> Option<PlaceId> {
        (self.app.places.all().iter())
            .find(|s| s.conn == Some(id))
            .map(|s| s.id())
    }

    /// The terminal tabs of connection `id`: its editor-strip terminals and the panel tabs of
    /// `place` (its place, taken while it was open: a tab left behind still names it).
    fn tabs_of(&self, id: ConnId, place: Option<PlaceId>) -> usize {
        let panel = (self.app.terminal.tabs.iter())
            .filter(|t| t.is_remote() && Some(t.place()) == place)
            .count();
        self.app.terminal.editor_ids(id).len() + panel
    }

    fn pass(&mut self) {
        vr_ide::event_loop::background_pass(&mut self.app, Instant::now());
    }

    /// Passes until `done`; `each` sees every pass first (a check that must hold throughout).
    fn until_with(
        &mut self,
        what: &str,
        mut each: impl FnMut(&World),
        done: impl Fn(&World) -> bool,
    ) {
        let end = Instant::now() + WAIT;
        loop {
            self.pass();
            each(self);
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; states {:?}; dialog {:?}; notices {:?}; form {:?}",
                self.states(),
                self.message(),
                self.notices(),
                self.form_lines()
            );
            std::thread::sleep(PASS_GAP);
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        self.until_with(what, |_| {}, done)
    }

    fn states(&self) -> Vec<(String, ConnState)> {
        (vr_ide::ssh_conn::registry::list(&self.app).iter())
            .map(|v| (v.entry.name.clone(), v.state.clone()))
            .collect()
    }

    fn state(&self, id: ConnId) -> Option<ConnState> {
        (vr_ide::ssh_conn::registry::list(&self.app).iter())
            .find(|v| v.entry.id == id)
            .map(|v| v.state.clone())
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    fn ask(&self) -> Option<&SshAsk> {
        match self.app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::Ssh(a)) => Some(a),
            _ => None,
        }
    }

    fn message(&self) -> Option<String> {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => Some(format!("{} | {:?}", c.message, c.buttons)),
            _ => None,
        }
    }

    fn buttons(&self) -> Vec<String> {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => c.buttons.clone(),
            _ => Vec::new(),
        }
    }

    /// Answers the open dialog with button `n`, as its keys do, then one pass.
    fn choose(&mut self, n: usize) {
        let d = self.app.dialog.take().expect("a dialog");
        vr_ide::commands::dialog::answer(&mut self.app, d, Outcome::Chosen(n));
        self.pass();
    }

    /// The button of the open dialog whose label starts with `label`.
    fn button(&self, label: &str) -> usize {
        let b = self.buttons();
        (b.iter()
            .position(|t| t.trim_start_matches('[').starts_with(label)))
        .unwrap_or_else(|| panic!("no {label} button in {b:?}"))
    }

    /// What the row menu asks for, then one pass.
    fn menu(&mut self, action: SshAction, id: ConnId) {
        (self.app.explorer.ssh_requests).push(SshRequest::Do(action, id));
        self.pass();
    }

    fn id_of(&self, name: &str) -> ConnId {
        let list = Store::new(&self.state).load().expect("the store");
        (list.entries.iter())
            .find(|e| e.name() == name)
            .and_then(|e| e.conn.as_ref().ok())
            .unwrap_or_else(|| panic!("{name} saved"))
            .id
    }

    /// Connects `id` and waits until it is up; no secret or host key question may show.
    fn connect_quietly(&mut self, id: ConnId) {
        self.menu(SshAction::Connect, id);
        self.until_with(
            "connected without a question",
            |w| {
                assert!(
                    w.ask().is_none(),
                    "no question on a connect with a kept secret: {:?}",
                    w.message()
                );
                assert!(
                    !matches!(w.state(id), Some(ConnState::Failed { .. })),
                    "{:?}",
                    w.states()
                );
            },
            |w| matches!(w.state(id), Some(ConnState::Connected { .. })),
        );
    }

    /// Disconnects `id` (answering the Disconnect question if one shows) until Idle.
    fn disconnect(&mut self, id: ConnId) {
        self.menu(SshAction::Disconnect, id);
        if matches!(self.ask(), Some(SshAsk::Disconnect { .. })) {
            let n = self.button("Disconnect");
            self.choose(n);
        }
        self.until("idle after Disconnect", |w| {
            matches!(w.state(id), Some(ConnState::Idle))
        });
    }

    /// Saves an entry straight into the store (as an earlier run left it) and, with `secret`,
    /// its secret in the keyring bound to the entry.
    fn saved(&mut self, draft: Draft, secret: Option<(SecretKind, &str)>) -> ConnId {
        let store = Store::new(&self.state);
        let home = self.root.join("local-home");
        let conn = store.save(None, &draft, &home).expect("save").conn;
        let id = conn.id;
        if let Some((kind, text)) = secret {
            store.set_secret_flag(id, kind, true).unwrap();
            let entry = (store.load().unwrap().entries.into_iter())
                .filter_map(|e| e.conn.ok())
                .find(|c| c.id == id)
                .unwrap();
            let kept = StoredSecret {
                binding: binding(&entry, kind),
                secret: Secret::new(text.as_bytes().to_vec()),
            };
            self.keyring.set(&id, kind, &kept).unwrap();
        }
        let entries = (store.load().unwrap().entries.into_iter())
            .filter_map(|e| e.conn.ok())
            .collect();
        self.app.ssh.registry.set_entries(entries);
        self.pass();
        id
    }

    // ---- the add form, by keys

    fn key(&mut self, code: KeyCode) {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// A deliberate Enter: pressed after the window's settle time, as a person does (an Enter
    /// right after a dialog closed or after another Enter is dropped as not deliberate).
    fn enter(&mut self) {
        std::thread::sleep(self.app.enter_settle.max(self.app.enter_repeat_gap) + PASS_GAP);
        self.key(KeyCode::Enter);
    }

    fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    fn focus(&mut self, f: FormFocus) {
        let form = self.app.ssh.form.open.as_mut().expect("an open form");
        form.dialog.set_focus(f);
    }

    fn field(&mut self, i: usize, s: &str) {
        self.focus(FormFocus::Field(i));
        let n = (self.app.ssh.form.open.as_ref())
            .and_then(|f| f.dialog.text(i))
            .unwrap_or_default()
            .chars()
            .count();
        self.key(KeyCode::End);
        for _ in 0..n {
            self.key(KeyCode::Backspace);
        }
        self.typed(s);
    }

    fn result(&self) -> Vec<String> {
        (self.app.ssh.form.open.as_ref())
            .map(|f| f.dialog.result.iter().map(|l| l.text.clone()).collect())
            .unwrap_or_default()
    }

    /// What the open form shows beside its fields (field messages, result lines, Save running),
    /// for a timeout message.
    fn form_lines(&self) -> Vec<String> {
        let Some(f) = self.app.ssh.form.open.as_ref() else {
            return vec!["closed".into()];
        };
        let mut out: Vec<String> = (f.dialog.fields.iter().enumerate())
            .flat_map(|(i, x)| {
                (x.messages.iter())
                    .map(move |m| format!("field {i} (invalid {}): {}", x.invalid, m.text))
            })
            .collect();
        out.extend(self.result());
        out.push(format!("saving {}", self.app.ssh.form.saving.is_some()));
        out
    }

    /// Opens Add and fills a password entry for the server, typing `password`.
    fn fill_password_form(&mut self, name: &str, port: u16, password: &str) {
        self.app.explorer.ssh_requests.push(SshRequest::Add);
        self.until("the add form", |w| ssh_form::is_open(&w.app));
        self.field(NAME, name);
        self.field(HOST, "127.0.0.1");
        self.field(PORT, &port.to_string());
        self.field(USER, &common::user_name());
        self.focus(FormFocus::Field(AUTH));
        self.key(KeyCode::Left);
        self.key(KeyCode::Left);
        self.key(KeyCode::Right);
        self.focus(FormFocus::Field(PASSWORD));
        self.typed(password);
    }
}

fn entry_draft(name: &str, port: u16, auth: AuthChoice, identity: Option<&Path>) -> Draft {
    Draft {
        name: name.into(),
        host: "127.0.0.1".into(),
        port: port.to_string(),
        user: common::user_name(),
        auth,
        identity_file: identity
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        ..Draft::default()
    }
}

/// The live headless masters of a window (by their control socket beneath its state folder).
fn masters_of(state: &Path) -> Vec<common::Proc> {
    let askpass = fs::canonicalize(ASKPASS).unwrap();
    let masters: Vec<Found> = (our_procs(&[], &askpass).into_iter())
        .filter(|f| {
            f.kind == Kind::Master
                && String::from_utf8_lossy(&f.cmd).contains(&*state.to_string_lossy())
        })
        .collect();
    // Not a master's fork on its way to run the askpass program.
    (masters.iter())
        .filter(|f| !masters.iter().any(|m| m.proc.pid == f.parent))
        .map(|f| f.proc)
        .collect()
}

/// The live helpers of `sshd` anywhere on the machine (by their program, installed beneath the
/// server's folder): one that outlived its sshd session is still counted.
fn helpers_of(sshd: &RealSshd) -> Vec<common::Proc> {
    let askpass = fs::canonicalize(ASKPASS).unwrap();
    let helpers: Vec<Found> = (procs_in(&[(sshd.dir.clone(), true)], &askpass, None).into_iter())
        .filter(|f| f.kind == Kind::Helper)
        .collect();
    // Not a helper's fork on its way to run a terminal's shell.
    (helpers.iter())
        .filter(|f| !helpers.iter().any(|h| h.proc.pid == f.parent))
        .map(|f| f.proc)
        .collect()
}

fn live(p: common::Proc) -> bool {
    common::proc_of(p.pid) == Some(p) && common::alive(p.pid)
}

// --------------------------------------------------------------------------- SEC-S2-28

/// SEC-S2-28, AC-3, AC-9, SEC-S2-12: the whole life of a password connection and a
/// passphrase-key connection against the real server, then no canary in any file of the state,
/// config, recovery and server folders, in the captured log, in the keyring's or the window's
/// `Debug`, or in a sampled command line or environment of an ssh, askpass or helper process.
#[test]
fn sec_s2_28_canary_sweep_add_test_connect_drop_reconnect_disconnect_remove() {
    let test = "sec_s2_28_canary_sweep_add_test_connect_drop_reconnect_disconnect_remove";
    let _one = serial();
    let Some(built) = can_run(test, true, true) else {
        return;
    };
    let (log, installed) = common::client_log();
    assert!(installed, "the log capture is this process's subscriber");

    // Fixtures first: the passphrase is a word of this one ssh-keygen call only.
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, CANARY_PP);
    let sshd = RealSshd::start(&SshdSetup {
        password: Some(CANARY_PW.into()),
        authorized: vec![key.with_extension("pub")],
        identity: None,
    });
    let mut w = World::new(&sshd, built.as_ref());
    let askpass = fs::canonicalize(ASKPASS).unwrap();
    let sampler = Sampler::start(
        vec![sshd.pid()],
        askpass,
        vec![(w.state.clone(), false), (sshd.dir.clone(), true)],
    );
    let sampled_from = Instant::now();

    // Add → Test connection: the unknown host key asks with ssh's fingerprint, Accept, ✓.
    w.fill_password_form("srv-a", sshd.port, CANARY_PW);
    w.session_clean("the add form holds the typed password");
    w.focus(FormFocus::Button(BTN_TEST));
    w.enter();
    w.until("the host key question", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    let shown = w.message().unwrap();
    assert!(
        shown.contains(&common::fingerprint(&sshd.host_pub)) && shown.contains("127.0.0.1"),
        "host and fingerprint shown: {shown}"
    );
    // The askpass child of this question waits for the window's answer: it is sampled.
    assert!(
        common::wait_for(common::T, || sampler.count(Kind::Askpass) >= 1),
        "the askpass child asking the host key question was sampled"
    );
    w.choose(0);
    w.until("the test result", |w| {
        w.result()
            .first()
            .is_some_and(|l| l.starts_with('✓') || l.starts_with('✗'))
    });
    assert!(
        w.result()[0].starts_with('✓'),
        "{:?}; sshd log: {}",
        w.result(),
        sshd.log()
    );
    assert!(sshd.known(), "Accept wrote the key through ssh");
    w.focus(FormFocus::Field(NAME));
    w.enter();
    w.until("the form's save", |w| !ssh_form::is_open(&w.app));
    let id = w.id_of("srv-a");
    // The secret is stored on a worker of the window.
    assert!(
        common::wait_for(common::T, || w.keyring.holds(&id, SecretKind::Password)),
        "the password is in the keyring"
    );

    // AC-3: after a restart the password comes from the keyring, no prompt.
    w.restart();
    w.connect_quietly(id);

    // A drop: the master is killed and nothing replaces it until the user chooses Reconnect;
    // then reconnecting (n/3), and up again on a new master.
    let old = masters_of(&w.state);
    assert_eq!(old.len(), 1, "one master: {old:?}");
    let dropped = w.place_of(id).expect("srv-a has its place");
    common::signal_same(old[0], rustix::process::Signal::KILL);
    w.until("the question about the drop", |w| {
        matches!(
            w.app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::Reconnect(p)) if *p == dropped
        )
    });
    assert!(
        masters_of(&w.state).iter().all(|m| *m == old[0]),
        "no new master before the yes"
    );
    let yes = w.button("Reconnect");
    w.choose(yes);
    let mut reconnecting = false;
    w.until_with(
        "reconnected after the drop",
        |w| {
            reconnecting |= matches!(
                w.state(id),
                Some(ConnState::Busy(Busy::Reconnecting { .. }))
            );
            assert!(
                w.ask().is_none(),
                "no question on a reconnect: {:?}",
                w.message()
            );
        },
        |w| {
            matches!(w.state(id), Some(ConnState::Connected { .. }))
                && masters_of(&w.state).iter().any(|m| *m != old[0])
        },
    );
    assert!(reconnecting, "the row showed reconnecting");

    // A key with a passphrase: the passphrase comes from the keyring, no prompt.
    let draft = entry_draft("srv-b", sshd.port, AuthChoice::Key, Some(&key));
    let key_id = w.saved(draft, Some((SecretKind::Passphrase, CANARY_PP)));
    w.connect_quietly(key_id);
    // SEC-S2-28: with both up the session names them, and neither it nor session.toml holds
    // a canary.
    let session = w.session_clean("both connections up");
    assert!(
        session.contains(&id.to_string()) && session.contains(&key_id.to_string()),
        "the session keeps the open connections: {session}"
    );
    w.disconnect(key_id);

    // AC-9: srv-a has SSH terminal tabs whose shells the helper runs; Disconnect closes every
    // tab, then the helper ends, then the master; nothing is left.
    let place = w.place_of(id);
    assert!(place.is_some(), "srv-a has its place");
    let tabs = w.tabs_of(id, place);
    w.menu(SshAction::NewTerminal, id);
    w.until("one more SSH tab", |w| w.tabs_of(id, place) > tabs);
    // srv-b's helper and master end shortly after its Disconnect (the helper within its
    // grace); srv-a's stay.
    let one_each = || helpers_of(&sshd).len() == 1 && masters_of(&w.state).len() == 1;
    assert!(
        common::wait_for(common::T, one_each),
        "one helper and one master left: {:?} {:?}",
        (helpers_of(&sshd).iter())
            .map(|h| (h.pid, common::cmdline(h.pid)))
            .collect::<Vec<_>>(),
        (masters_of(&w.state).iter())
            .map(|m| (m.pid, common::cmdline(m.pid)))
            .collect::<Vec<_>>()
    );
    let helper = helpers_of(&sshd)[0];
    let master = masters_of(&w.state)[0];
    let askpass = w.backend.askpass.clone();
    let shells = || {
        (our_procs(&[sshd.pid()], &askpass).into_iter())
            .filter(|f| f.kind == Kind::Server && f.parent == helper.pid)
            .count()
    };
    assert!(
        common::wait_for(common::T, || shells() >= 1),
        "the helper runs the tabs' shells"
    );
    let mut order = Vec::new();
    // The processes first, then the tabs: a tab seen open after a process was seen ended was
    // open while it ended.
    let mut check = |w: &World| {
        let (h, m) = (live(helper), live(master));
        let open = w.tabs_of(id, place);
        if open > 0 && !(h && m) {
            order.push(format!(
                "{open} SSH tabs open; helper alive {h}, master alive {m}"
            ));
        }
        if h && !m {
            order.push("the master ended before the helper".to_string());
        }
    };
    w.menu(SshAction::Disconnect, id);
    check(&w);
    if matches!(w.ask(), Some(SshAsk::Disconnect { .. })) {
        let n = w.button("Disconnect");
        w.choose(n);
        check(&w);
    }
    w.until_with("idle, helper and master ended", &mut check, |w| {
        matches!(w.state(id), Some(ConnState::Idle)) && !live(helper) && !live(master)
    });
    assert!(order.is_empty(), "AC-9 order: {order:#?}");
    assert_eq!(w.tabs_of(id, place), 0, "every SSH tab closed");
    // Left over: anything of the window's state or the server's folder anywhere on the machine
    // (an orphan reparented to init included), and anything still beneath the sshd.
    let left = || {
        let mut v: Vec<String> = [&w.state, &sshd.dir]
            .into_iter()
            .flat_map(|d| common::procs_under(d))
            .map(|(pid, cmd)| format!("{pid} {cmd}"))
            .collect();
        v.extend((our_procs(&[sshd.pid()], &askpass).iter()).map(|f| {
            format!(
                "{} {}",
                f.proc.pid,
                String::from_utf8_lossy(&f.cmd).replace('\0', " ")
            )
        }));
        v
    };
    assert!(
        common::wait_for(common::T, || left().is_empty()),
        "no ssh, askpass, helper or server process left: {:#?}",
        left()
    );

    // Remove: the entry and its secret go.
    w.menu(SshAction::Remove, id);
    w.until("the remove question", |w| {
        matches!(w.ask(), Some(SshAsk::Remove { .. }))
    });
    let n = w.button("Remove");
    w.choose(n);
    w.until("removed", |w| w.state(id).is_none());
    // The secrets are deleted on a worker of the window (`lifecycle::remove`).
    assert!(
        common::wait_for(common::T, || !w.keyring.holds(&id, SecretKind::Password)),
        "the password left the keyring"
    );

    let samples = sampler.finish();
    let count = |k: Kind| samples.iter().filter(|s| s.kind == k).count();
    let env = |e: fn(&Env) -> bool| samples.iter().filter(|s| e(&s.env)).count();
    eprintln!(
        "sampled: {} masters, {} other ssh, {} askpass, {} helpers, {} server ({} only outside \
         the test's process tree); environments {} read, {} refused (not dumpable), {} not read; \
         {} scans in {:?}",
        count(Kind::Master),
        count(Kind::Ssh),
        count(Kind::Askpass),
        count(Kind::Helper),
        count(Kind::Server),
        samples.iter().filter(|s| !s.in_tree).count(),
        env(|e| matches!(e, Env::Read(_))),
        env(|e| *e == Env::Denied),
        env(|e| *e == Env::Unread),
        samples.iter().map(|s| s.last_scan).max().unwrap_or(0),
        sampled_from.elapsed(),
    );
    // Test (host key, password), restart, reconnect, key passphrase: five questions, each from
    // an askpass child to vr-ide's askpass server; the host key one held for the window's answer.
    let asked = w.backend.asked();
    assert_eq!(
        asked.len(),
        5,
        "questions vr-ide's askpass server took: {asked:#?}"
    );
    let mut problems = sample_problems(&samples, asked.len(), 1);
    // AC-9 as the sampler saw it: the tabs' shells end no later than the helper, the helper no
    // later than the master.
    let last = |p: common::Proc| (samples.iter().find(|s| s.proc == p)).map(|s| s.last_scan);
    let (helper_last, master_last) = (last(helper), last(master));
    if helper_last.is_none() || master_last.is_none() || helper_last > master_last {
        problems.push(format!(
            "AC-9: helper last seen at scan {helper_last:?}, master at {master_last:?}"
        ));
    }
    for s in (samples.iter()).filter(|s| s.kind == Kind::Server && s.parent == helper.pid) {
        if outlived(s.last_scan, helper_last) {
            problems.push(format!(
                "AC-9: a shell of the helper outlived it: {:?}",
                s.cmdlines
            ));
        }
    }
    assert!(problems.is_empty(), "sampled processes: {problems:#?}");
    let files: Vec<_> = [&w.root, &sshd.dir]
        .into_iter()
        .flat_map(|d| files_with_canary(d))
        .collect();
    assert!(files.is_empty(), "files holding a canary: {files:?}");
    assert!(
        w.state.join(vr_ide::session::SESSION_FILE).is_file(),
        "the swept state folder holds session.toml"
    );
    let lines = log.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert!(!lines.is_empty(), "the log capture saw the run");
    let leaked: Vec<_> = (lines.iter())
        .filter(|l| canary_in(l.as_bytes()).is_some())
        .collect();
    assert!(leaked.is_empty(), "log lines holding a canary: {leaked:?}");
    for (what, text) in [
        ("keyring Debug", format!("{:?}", w.keyring)),
        ("window SSH state Debug", format!("{:?}", w.app.ssh)),
        ("notices", format!("{:?}", w.notices())),
        ("sshd log", sshd.log()),
    ] {
        assert_eq!(canary_in(text.as_bytes()), None, "{what}: {text}");
    }
}

// --------------------------------------------------------------------------- forced panic

/// The child of [`forced_panic_with_a_secret_in_the_form_leaks_no_canary`]; does nothing in a
/// normal run. With the product panic hook installed for this thread (as `main` installs it
/// for the main thread), the add form holding the password canary and an unsaved buffer, it
/// panics with the window's SSH state and the keyring in the message.
#[test]
fn panic_child_entry() {
    let Some(dir) = std::env::var_os(PANIC_VAR) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let [state, config, recovery, work] =
        ["state", "config", "recovery", "work"].map(|n| dir.join(n));
    for d in [&state, &config, &recovery, &work] {
        private_dir(d);
    }
    fs::write(work.join("notes.txt"), "draft\n").unwrap();
    let keyring = Arc::new(Keyring::default());
    let mut app = App::new(
        work.clone(),
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.state_dir = Some(state);
    app.config_dir = Some(config);
    app.recovery_dir = Some(recovery.clone());
    app.explorer.visible = true;
    app.ssh.registry.set_secret_store(keyring.clone());
    app.open_path(&work.join("notes.txt")).unwrap();
    app.active_doc_mut()
        .unwrap()
        .buffer
        .insert_text("unsaved\n");
    app.explorer.ssh_requests.push(SshRequest::Add);
    let end = Instant::now() + WAIT;
    while !ssh_form::is_open(&app) {
        assert!(Instant::now() < end, "the add form opens");
        vr_ide::event_loop::background_pass(&mut app, Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    let form = app.ssh.form.open.as_mut().unwrap();
    form.dialog.set_focus(FormFocus::Field(AUTH));
    for code in [KeyCode::Left, KeyCode::Left, KeyCode::Right] {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    let form = app.ssh.form.open.as_mut().unwrap();
    form.dialog.set_focus(FormFocus::Field(PASSWORD));
    for c in CANARY_PW.chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let held = (app.ssh.form.open.as_ref()).and_then(|f| f.dialog.secret(PASSWORD));
    assert!(
        held.is_some_and(|s| !s.is_empty() && !s.is_saved()),
        "the form holds the typed password"
    );
    let rec: &'static vr_ide::recovery::RecoveryState =
        Box::leak(Box::new(vr_ide::recovery::RecoveryState::new()));
    vr_ide::recovery::publish_app(rec, &app);
    vr_ide::recovery::install_hook_for(rec, recovery, || {}, std::thread::current().id());
    panic!(
        "forced panic on the main thread; window SSH state {:?}; keyring {:?}",
        app.ssh, keyring
    );
}

/// SEC-S2-28 (panic part): the panic output, the recovery copies the hook writes and every file
/// of the child's folders hold no canary; the hook did run (it wrote the unsaved buffer).
#[test]
fn forced_panic_with_a_secret_in_the_form_leaks_no_canary() {
    let tmp = tempfile::Builder::new().prefix("e2p-").tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "panic_child_entry",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(PANIC_VAR, &dir)
        .env("RUST_BACKTRACE", "full")
        .env("RUST_LOG", "trace")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the panic child");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        !out.status.success(),
        "the child panicked: {stdout}{stderr}"
    );
    assert!(
        stderr.contains("forced panic on the main thread"),
        "the forced panic ran: {stderr}"
    );
    assert!(
        stderr.contains("unsaved buffer written to"),
        "the product panic hook ran: {stderr}"
    );
    assert_eq!(canary_in(&out.stdout), None, "stdout: {stdout}");
    assert_eq!(canary_in(&out.stderr), None, "stderr: {stderr}");
    let mut copies = 0;
    common::walk(&dir.join("recovery"), &mut |_| copies += 1);
    assert!(copies > 0, "the hook wrote a recovery copy");
    assert_eq!(files_with_canary(&dir), Vec::new());
}

// --------------------------------------------------------------------------- SEC-S2-27

/// SEC-S2-27: no insta snapshot under `crates/` holds a canary.
#[test]
fn no_snapshot_holds_a_canary() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut snaps = Vec::new();
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if p.file_name().is_some_and(|n| n != "target") {
                    visit(&p, out);
                }
            } else if p.to_string_lossy().contains(".snap") {
                out.push(p);
            }
        }
    }
    visit(&crates, &mut snaps);
    assert!(
        snaps.len() > 10,
        "the snapshots were found: {}",
        snaps.len()
    );
    let held: Vec<_> = (snaps.iter())
        .filter(|p| fs::read(p).is_ok_and(|b| b.windows(7).any(|w| w == b"CANARY-")))
        .collect();
    assert!(held.is_empty(), "snapshots holding a canary: {held:?}");
}

// --------------------------------------------------------------------------- AC-4, AC-5

/// The end of a changed key kept in another file than `~/.ssh/known_hosts`, where
/// `ssh-keygen -R` would not look: the blocking class with no hint, and a Details that explains
/// it and offers no command.
fn changed_key_without_a_command(w: &mut World, id: ConnId, sshd: &RealSshd) {
    match w.state(id) {
        Some(ConnState::Failed {
            fail: Fail::HostKeyChanged { hint },
            ..
        }) => assert_eq!(hint, "", "a command for a file it does not edit"),
        other => panic!("not host key changed: {other:?}; sshd log {}", sshd.log()),
    }
    w.menu(SshAction::Details, id);
    let shown = w.message().expect("the Details dialog");
    assert!(shown.contains("is not the one saved for it"), "{shown}");
    assert!(!shown.contains("ssh-keygen"), "{shown}");
    assert!(!shown.contains("known_hosts"), "{shown}");
    assert_eq!(w.buttons().len(), 1, "{shown}");
    let close = w.button("Close");
    w.choose(close);
}

/// AC-4, AC-5 on the real server: an unknown host key asks with ssh's SHA256 fingerprint; Cancel
/// writes nothing, Accept connects and ssh writes the key. A changed key fails without asking,
/// known_hosts untouched, and no removal command: that file is a custom one.
#[test]
fn real_sshd_unknown_host_key_asks_and_changed_key_blocks() {
    let test = "real_sshd_unknown_host_key_asks_and_changed_key_blocks";
    let _one = serial();
    let Some(built) = can_run(test, false, true) else {
        return;
    };
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    let mut w = World::new(&sshd, built.as_ref());
    let id = w.saved(
        entry_draft("srv-k", sshd.port, AuthChoice::Default, None),
        None,
    );
    let fp = common::fingerprint(&sshd.host_pub);

    // Unknown → Cancel: no change.
    w.menu(SshAction::Connect, id);
    w.until("the host key question", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    let shown = w.message().unwrap();
    assert!(
        shown.contains(&fp) && shown.contains("127.0.0.1"),
        "{shown}"
    );
    let cancel = w.button("Cancel");
    w.choose(cancel);
    w.until("the connect ends", |w| {
        !matches!(w.state(id), Some(ConnState::Busy(_)))
    });
    assert!(
        !matches!(w.state(id), Some(ConnState::Connected { .. })),
        "{:?}",
        w.states()
    );
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        b"",
        "Cancel wrote nothing"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "the cancelled master ended"
    );

    // Unknown → Accept: connected, ssh wrote the key.
    let again = match w.state(id) {
        Some(ConnState::Failed { .. }) => SshAction::Retry,
        _ => SshAction::Connect,
    };
    w.menu(again, id);
    w.until("the host key question again", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    w.choose(0);
    w.until("connected", |w| {
        matches!(w.state(id), Some(ConnState::Connected { .. }))
    });
    assert!(sshd.known(), "ssh remembered the accepted key");
    w.disconnect(id);

    // Changed: blocking error, no question, known_hosts untouched.
    sshd.trust_other_key();
    let before = fs::read(&sshd.known_hosts).unwrap();
    w.menu(SshAction::Connect, id);
    w.until_with(
        "host key changed",
        |w| {
            assert!(
                w.ask().is_none(),
                "a changed key never asks: {:?}",
                w.message()
            )
        },
        |w| matches!(w.state(id), Some(ConnState::Failed { .. })),
    );
    changed_key_without_a_command(&mut w, id, &sshd);
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        before,
        "known_hosts untouched"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );
}

/// The private `HOME` of the child process of the test below: its path, under this prefix.
const OWN_HOME: &str = "VR_E2E_OWN_HOME";
const OWN_HOME_PREFIX: &str = "e2h-";

/// AC-5, key in `~/.ssh/known_hosts`: the command offered removes the old key and no other, and
/// the next connect asks about the new one. vr-ide finds that file through `HOME`, so the case
/// runs in a child process of this test binary with a private one.
#[test]
fn real_sshd_changed_key_in_the_default_file_offers_a_command_that_works() {
    let test = "real_sshd_changed_key_in_the_default_file_offers_a_command_that_works";
    let _one = serial();
    let Some(built) = can_run(test, false, true) else {
        return;
    };
    // The child writes `known_hosts` under `HOME`, so a variable that happens to be set must
    // never select it: only a temp home named by it does.
    let own_home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| {
        std::env::var_os(OWN_HOME).is_some_and(|v| v == home.as_os_str())
            && (home.file_name()).is_some_and(|n| n.to_string_lossy().starts_with(OWN_HOME_PREFIX))
    });
    let Some(own_home) = own_home else {
        let tmp = tempfile::Builder::new()
            .prefix(OWN_HOME_PREFIX)
            .tempdir()
            .unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture"])
            .env("HOME", &home)
            .env(OWN_HOME, &home)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{said}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    };

    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let dir = keys.path().canonicalize().unwrap();
    let key = dir.join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    let ssh_dir = own_home.join(".ssh");
    // Fails on an existing `.ssh`: no `known_hosts` that was there before is ever written.
    fs::create_dir(&ssh_dir).unwrap();
    private_dir(&ssh_dir);
    let file = ssh_dir.join("known_hosts");
    let config = sshd.dir.join("ssh_config");
    let text = fs::read_to_string(&config).unwrap();
    let custom = sshd.known_hosts.display().to_string();
    let moved = text.replace(&custom, &file.display().to_string());
    assert_ne!(moved, text, "the client config names the known_hosts file");
    fs::write(&config, moved).unwrap();
    let other = dir.join("other_host_key");
    common::keygen(&other, "");
    let old = fs::read_to_string(other.with_extension("pub")).unwrap();
    let kept = format!("other.example {old}");
    fs::write(&file, format!("[127.0.0.1]:{} {old}{kept}", sshd.port)).unwrap();

    let mut w = World::new(&sshd, built.as_ref());
    let id = w.saved(
        entry_draft("srv-home", sshd.port, AuthChoice::Default, None),
        None,
    );
    w.menu(SshAction::Connect, id);
    w.until("host key changed", |w| {
        matches!(w.state(id), Some(ConnState::Failed { .. }))
    });
    let command = format!("ssh-keygen -R '[127.0.0.1]:{}'", sshd.port);
    match w.state(id) {
        Some(ConnState::Failed {
            fail: Fail::HostKeyChanged { hint },
            ..
        }) => assert_eq!(hint, command),
        other => panic!("not host key changed: {other:?}; sshd log {}", sshd.log()),
    }
    w.menu(SshAction::Details, id);
    let shown = w.message().expect("the Details dialog");
    assert!(shown.contains(&command), "{shown}");
    let copy = w.button("Copy Command");
    w.choose(copy);
    assert_eq!(w.app.clipboard.get(), Some(command.clone()));

    // `-f` because ssh-keygen takes its default file from the password database, not `HOME`.
    let ran = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{command} -f '{}'", file.display()))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), kept);

    w.menu(SshAction::Retry, id);
    w.until("the new key's question", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    w.choose(0);
    w.until("connected", |w| {
        matches!(w.state(id), Some(ConnState::Connected { .. }))
    });
    w.disconnect(id);
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );
}

/// AC-4 with `VerifyHostKeyDNS yes` in the client config: ssh adds its `No matching host key
/// fingerprint found in DNS.` line to the question (no DNS query for the numeric 127.0.0.1),
/// and the question still opens the dialog.
#[test]
fn real_sshd_unknown_host_key_asks_with_verify_host_key_dns() {
    let test = "real_sshd_unknown_host_key_asks_with_verify_host_key_dns";
    let _one = serial();
    let Some(built) = can_run(test, false, true) else {
        return;
    };
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    let config = sshd.dir.join("ssh_config");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("  VerifyHostKeyDNS yes\n");
    fs::write(&config, text).unwrap();
    let mut w = World::new(&sshd, built.as_ref());
    let id = w.saved(
        entry_draft("srv-dns", sshd.port, AuthChoice::Default, None),
        None,
    );

    w.menu(SshAction::Connect, id);
    w.until("the host key question", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    let shown = w.message().unwrap();
    assert!(
        shown.contains(&common::fingerprint(&sshd.host_pub)) && shown.contains("127.0.0.1"),
        "{shown}"
    );
    w.choose(0);
    w.until("connected", |w| {
        matches!(w.state(id), Some(ConnState::Connected { .. }))
    });
    assert!(sshd.known(), "ssh remembered the accepted key");
    w.disconnect(id);
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );
}

/// Test-only resolver stub, preloaded into the test's own ssh: answers the SSHFP query (type 44)
/// for any name with one Ed25519 SHA256 record whose digest is the hex in `SHIM_SSHFP`; any
/// other query, or no `SHIM_SSHFP`, is "not found". No query leaves the machine.
const SSHFP_SHIM: &str = r#"
#include <stdlib.h>
#include <string.h>
#include <netdb.h>

static int hexval(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    return -1;
}

int res_query(const char *dname, int class, int type, unsigned char *answer, int anslen) {
    const char *hex = getenv("SHIM_SSHFP");
    unsigned char *p = answer;
    if (type != 44 || hex == NULL || strlen(hex) != 64 || anslen < 512 || strlen(dname) > 200) {
        h_errno = HOST_NOT_FOUND;
        return -1;
    }
    memset(answer, 0, 12);
    p[2] = 0x81; p[3] = 0x80; p[5] = 1; p[7] = 1;
    p += 12;
    const char *s = dname;
    while (*s) {
        const char *dot = strchr(s, '.');
        size_t n = dot ? (size_t)(dot - s) : strlen(s);
        *p++ = (unsigned char)n; memcpy(p, s, n); p += n;
        s += n; if (*s == '.') s++;
    }
    *p++ = 0;
    *p++ = 0; *p++ = 44; *p++ = 0; *p++ = (unsigned char)class;
    *p++ = 0xc0; *p++ = 12;
    *p++ = 0; *p++ = 44; *p++ = 0; *p++ = (unsigned char)class;
    *p++ = 0; *p++ = 0; *p++ = 1; *p++ = 44;
    *p++ = 0; *p++ = 34;
    *p++ = 4; *p++ = 2;
    for (int i = 0; i < 32; i++)
        *p++ = (unsigned char)(hexval(hex[2 * i]) << 4 | hexval(hex[2 * i + 1]));
    return (int)(p - answer);
}
"#;

/// Makes the server's `bin/ssh` wrapper preload [`SSHFP_SHIM`], with `sshfp` as the record's
/// digest (`None`: no record).
fn ssh_with_sshfp(sshd: &RealSshd, sshfp: Option<&str>) {
    let so = sshd.dir.join("sshfp_shim.so");
    if !so.exists() {
        let src = sshd.dir.join("sshfp_shim.c");
        fs::write(&src, SSHFP_SHIM).unwrap();
        let ok = std::process::Command::new("gcc")
            .args(["-shared", "-fPIC", "-O1", "-o"])
            .arg(&so)
            .arg(&src)
            .status()
            .expect("gcc")
            .success();
        assert!(ok, "gcc builds the SSHFP shim");
    }
    let wrapper = sshd.dir.join("ssh-wrapper");
    let text = fs::read_to_string(&wrapper).unwrap();
    let exec = text.lines().find(|l| l.starts_with("exec ")).unwrap();
    let record = sshfp.map_or(String::new(), |hex| {
        format!("SHIM_SSHFP={hex}\nexport SHIM_SSHFP\n")
    });
    common::write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nLD_PRELOAD='{}'\nexport LD_PRELOAD\n{record}{exec}\n",
            so.display()
        ),
    );
}

/// D-SSH2-79 with `VerifyHostKeyDNS yes` and a host name ssh looks up: an SSHFP record that does
/// not match the server's key → no dialog, the row shows its own blocking reason, known_hosts
/// untouched, no master left. Then with no SSHFP record the same question opens the dialog
/// (AC-4). Last, with another key in known_hosts and the record still not matching, the end is
/// a changed key (F6).
#[test]
fn real_sshd_sshfp_mismatch_is_refused_without_a_dialog() {
    let test = "real_sshd_sshfp_mismatch_is_refused_without_a_dialog";
    let _one = serial();
    let Some(built) = can_run(test, false, true) else {
        return;
    };
    if std::process::Command::new("gcc")
        .arg("--version")
        .output()
        .is_err()
    {
        common::cannot_run(test, "gcc is not installed");
        return;
    }
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    let config = sshd.dir.join("ssh_config");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("  VerifyHostKeyDNS yes\n");
    fs::write(&config, text).unwrap();
    ssh_with_sshfp(&sshd, Some(&"0".repeat(64)));
    let mut w = World::new(&sshd, built.as_ref());
    let draft = Draft {
        host: "localhost".into(),
        ..entry_draft("srv-sshfp", sshd.port, AuthChoice::Default, None)
    };
    let id = w.saved(draft, None);

    w.menu(SshAction::Connect, id);
    w.until_with(
        "the SSHFP mismatch",
        |w| {
            assert!(
                w.ask().is_none(),
                "a mismatch never asks: {:?}",
                w.message()
            )
        },
        |w| matches!(w.state(id), Some(ConnState::Failed { .. })),
    );
    match w.state(id) {
        Some(ConnState::Failed {
            fail: Fail::HostKeyDnsMismatch,
            ..
        }) => {}
        other => panic!("not an SSHFP mismatch: {other:?}; sshd log {}", sshd.log()),
    }
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        b"",
        "known_hosts untouched"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );

    ssh_with_sshfp(&sshd, None);
    w.menu(SshAction::Connect, id);
    w.until("the host key question", |w| {
        matches!(w.ask(), Some(SshAsk::HostKey { .. }))
    });
    let shown = w.message().unwrap();
    assert!(
        shown.contains(&common::fingerprint(&sshd.host_pub)) && shown.contains("localhost"),
        "{shown}"
    );
    let cancel = w.button("Cancel");
    w.choose(cancel);
    w.until("the connect ends", |w| {
        !matches!(w.state(id), Some(ConnState::Busy(_)))
    });
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        b"",
        "Cancel wrote nothing"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );

    // known_hosts holds another key for the host and the SSHFP record does not match either:
    // ssh prints its SSHFP block, then its changed-key block. That is a changed key (F6), still
    // without a dialog.
    let other = sshd.dir.join("other_host_key");
    common::keygen(&other, "");
    let key = fs::read_to_string(other.with_extension("pub")).unwrap();
    fs::write(
        &sshd.known_hosts,
        format!("[localhost]:{} {key}", sshd.port),
    )
    .unwrap();
    let before = fs::read(&sshd.known_hosts).unwrap();
    ssh_with_sshfp(&sshd, Some(&"0".repeat(64)));
    w.menu(SshAction::Connect, id);
    w.until_with(
        "the changed key",
        |w| {
            assert!(
                w.ask().is_none(),
                "a changed key never asks: {:?}",
                w.message()
            )
        },
        |w| {
            matches!(
                w.state(id),
                Some(ConnState::Failed {
                    fail: Fail::HostKeyChanged { .. } | Fail::HostKeyDnsMismatch,
                    ..
                })
            )
        },
    );
    changed_key_without_a_command(&mut w, id, &sshd);
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        before,
        "known_hosts untouched"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );
}

/// Makes the server a jump host: it forwards a client's stdio to a local port (`ssh -W`, as
/// ProxyJump runs it) and sends the userauth banner read from `banner.txt` beside it (sshd reads
/// the file at each login, its config words only at its start). sshd restarts itself on SIGHUP
/// with the same arguments and writes its pid file again once it listens.
fn sshd_as_jump_host(sshd: &RealSshd) {
    let config = sshd.dir.join("sshd_config");
    let mut text = fs::read_to_string(&config)
        .unwrap()
        .replace("AllowTcpForwarding no\n", "AllowTcpForwarding local\n");
    text.push_str(&format!(
        "Banner {}\n",
        sshd.dir.join("banner.txt").display()
    ));
    fs::write(&config, text).unwrap();
    let pid_file = sshd.dir.join("sshd.pid");
    let _ = fs::remove_file(&pid_file);
    let ok = std::process::Command::new("kill")
        .args(["-HUP", &sshd.pid().to_string()])
        .status()
        .expect("kill")
        .success();
    assert!(ok, "SIGHUP sent to sshd");
    assert!(
        common::wait_for(common::T, || pid_file.exists()),
        "sshd listens again: {}",
        sshd.log()
    );
}

/// FR-BANNER: the saved host is reached through a ProxyJump host (the same server under another
/// name, its key known in the jump's own known_hosts) whose userauth banner the jump ssh prints
/// on the master's stderr. A banner holding ssh's SSHFP line or its changed-key line still opens
/// the first-connection dialog. With the same banner, ssh's own changed-key warning still blocks
/// with the `ssh-keygen -R` hint, and ssh's own SSHFP mismatch (resolver stub, needs gcc) is still
/// refused with its own reason.
#[test]
fn real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks() {
    let test = "real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks";
    let _one = serial();
    let Some(built) = can_run(test, false, true) else {
        return;
    };
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    let banner = sshd.dir.join("banner.txt");
    let update = "Update the SSHFP RR in DNS with the new host key to get rid of this message.";
    let changed = "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @";
    fs::write(&banner, "Welcome to jump.example\n").unwrap();
    sshd_as_jump_host(&sshd);
    let d = sshd.dir.display();
    let jump_known = sshd.dir.join("known_hosts_jump");
    let host_key = fs::read_to_string(&sshd.host_pub).unwrap();
    fs::write(&jump_known, format!("[127.0.0.1]:{} {host_key}", sshd.port)).unwrap();
    let config = sshd.dir.join("ssh_config");
    let rest = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!(
            "Host jumpbox\n  HostName 127.0.0.1\n  Port {port}\n  LogLevel INFO\n  \
             UserKnownHostsFile {d}/known_hosts_jump\nHost localhost\n  ProxyJump jumpbox\n{rest}",
            port = sshd.port
        ),
    )
    .unwrap();
    let mut w = World::new(&sshd, built.as_ref());
    let draft = Draft {
        host: "localhost".into(),
        ..entry_draft("srv-jump", sshd.port, AuthChoice::Default, None)
    };
    let id = w.saved(draft, None);
    let fp = common::fingerprint(&sshd.host_pub);
    let ended = |w: &World| !matches!(w.state(id), Some(ConnState::Busy(_)));
    let again = |w: &World| match w.state(id) {
        Some(ConnState::Failed { .. }) => SshAction::Retry,
        _ => SshAction::Connect,
    };

    for line in [update, changed] {
        fs::write(&banner, format!("Welcome to jump.example\n{line}\n")).unwrap();
        let action = again(&w);
        w.menu(action, id);
        w.until("the host key question", |w| {
            matches!(w.ask(), Some(SshAsk::HostKey { .. })) || ended(w)
        });
        let shown = w.message().unwrap_or_else(|| {
            panic!(
                "no dialog with {line:?} in the jump banner: {:?}; sshd log {}",
                w.state(id),
                sshd.log()
            )
        });
        assert!(
            shown.contains(&fp) && shown.contains("localhost"),
            "{shown}"
        );
        let cancel = w.button("Cancel");
        w.choose(cancel);
        w.until("the connect ends", ended);
        assert_eq!(
            fs::read(&sshd.known_hosts).unwrap(),
            b"",
            "Cancel wrote nothing"
        );
        assert!(
            common::wait_for(common::T, || masters_of(&w.state).is_empty()),
            "the cancelled master ended"
        );
    }

    // ssh's own changed-key warning after the same banner: blocking, with the hint, no dialog.
    fs::write(
        &banner,
        format!("Welcome to jump.example\n{changed}\n{update}\n"),
    )
    .unwrap();
    let other = sshd.dir.join("other_host_key");
    common::keygen(&other, "");
    let other_key = fs::read_to_string(other.with_extension("pub")).unwrap();
    fs::write(
        &sshd.known_hosts,
        format!("[localhost]:{} {other_key}", sshd.port),
    )
    .unwrap();
    let before = fs::read(&sshd.known_hosts).unwrap();
    let action = again(&w);
    w.menu(action, id);
    w.until_with(
        "the changed key",
        |w| {
            assert!(
                w.ask().is_none(),
                "a changed key never asks: {:?}",
                w.message()
            )
        },
        |w| {
            matches!(
                w.state(id),
                Some(ConnState::Failed {
                    fail: Fail::HostKeyChanged { .. },
                    ..
                })
            )
        },
    );
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        before,
        "known_hosts untouched"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );

    // ssh's own SSHFP mismatch after the same banner: refused with its own reason, no dialog.
    if std::process::Command::new("gcc")
        .arg("--version")
        .output()
        .is_err()
    {
        common::cannot_run(test, "gcc is not installed (SSHFP part)");
        return;
    }
    fs::write(&sshd.known_hosts, "").unwrap();
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("  VerifyHostKeyDNS yes\n");
    fs::write(&config, text).unwrap();
    ssh_with_sshfp(&sshd, Some(&"0".repeat(64)));
    let action = again(&w);
    w.menu(action, id);
    w.until_with(
        "the SSHFP mismatch",
        |w| {
            assert!(
                w.ask().is_none(),
                "a mismatch never asks: {:?}",
                w.message()
            )
        },
        |w| matches!(w.state(id), Some(ConnState::Failed { .. })),
    );
    match w.state(id) {
        Some(ConnState::Failed {
            fail: Fail::HostKeyDnsMismatch,
            ..
        }) => {}
        other => panic!("not an SSHFP mismatch: {other:?}; sshd log {}", sshd.log()),
    }
    assert_eq!(
        fs::read(&sshd.known_hosts).unwrap(),
        b"",
        "known_hosts untouched"
    );
    assert!(
        common::wait_for(common::T, || masters_of(&w.state).is_empty()),
        "no master left"
    );
}

// --------------------------------------------------------------------------- SEC-S2-22

/// The screen of a vr-term terminal, line by line.
fn screen(t: &vr_term::Terminal) -> Vec<String> {
    let g = t.snapshot();
    (0..g.rows)
        .map(|r| {
            (0..g.cols)
                .map(|c| g.cells[r * g.cols + c].ch.as_str())
                .collect()
        })
        .collect()
}

/// SEC-S2-22, while asking: the master waits on the unknown host key question, its askpass
/// child waits on vr-ide's socket.
#[test]
fn kill_9_of_vr_ide_tui_while_asking_leaves_no_ssh_behind() {
    kill_9_case(
        "kill_9_of_vr_ide_tui_while_asking_leaves_no_ssh_behind",
        false,
    );
}

/// SEC-S2-22, while connected: the host key is known and the key signs in, the helper runs; no
/// askpass child is left, so only the master's parent-death signal ends it.
#[test]
fn kill_9_of_vr_ide_tui_while_connected_leaves_no_ssh_behind() {
    kill_9_case(
        "kill_9_of_vr_ide_tui_while_connected_leaves_no_ssh_behind",
        true,
    );
}

/// SEC-S2-22: the built `vr-ide --tui` in a PTY (private HOME, no keyring bus) connects a saved
/// entry, is killed with `-9` while asking or once `connected`, and leaves no ssh or askpass
/// process; the time it took is printed, the bound is loose for a loaded host.
fn kill_9_case(test: &str, connected: bool) {
    let _one = serial();
    if can_run(test, false, connected).is_none() {
        return;
    }
    let keys = tempfile::Builder::new().prefix("e2k-").tempdir().unwrap();
    let key = keys.path().canonicalize().unwrap().join("id_example");
    common::keygen(&key, "");
    let sshd = RealSshd::start(&SshdSetup {
        password: None,
        authorized: vec![key.with_extension("pub")],
        identity: Some(key.clone()),
    });
    if connected {
        sshd.trust();
    }
    let tmp = tempfile::Builder::new().prefix("e2t-").tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let [home, state, config, work, runtime, cache] =
        ["home", "state", "config", "work", "run", "cache"].map(|n| root.join(n));
    for d in [&home, &state, &config, &work, &runtime, &cache] {
        private_dir(d);
    }
    let draft = entry_draft("srv-kill", sshd.port, AuthChoice::Default, None);
    Store::new(&state).save(None, &draft, &home).expect("save");

    let path = format!("{}:/usr/bin:/bin", sshd.bin.display());
    let env: Vec<(OsString, OsString)> = [
        ("HOME", home.as_os_str()),
        ("XDG_CONFIG_HOME", config.as_os_str()),
        ("XDG_STATE_HOME", state.as_os_str()),
        ("XDG_DATA_HOME", home.as_os_str()),
        ("XDG_CACHE_HOME", cache.as_os_str()),
        ("XDG_RUNTIME_DIR", runtime.as_os_str()),
        ("VR_IDE_STATE_DIR", state.as_os_str()),
        ("VR_IDE_CONFIG_DIR", config.as_os_str()),
    ]
    .into_iter()
    .map(|(k, v)| (OsString::from(k), v.to_os_string()))
    .chain(
        [
            ("PATH", path.as_str()),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/e2e-bus"),
            ("SSH_AUTH_SOCK", "/nonexistent/e2e-agent"),
            ("DISPLAY", ""),
            ("WAYLAND_DISPLAY", ""),
            ("RUST_LOG", "trace"),
            ("SHELL", "/bin/sh"),
            ("TERM", "xterm-256color"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    )
    .collect();
    let exe = fs::canonicalize(ASKPASS).unwrap();
    let term = vr_term::Terminal::spawn(
        vr_term::SpawnOptions {
            shell: exe.clone(),
            args: vec!["--tui".into(), work.clone().into()],
            cwd: work.clone(),
            env,
            cols: 120,
            rows: 36,
            scrollback: 0,
        },
        Arc::new(|| {}),
    )
    .expect("start vr-ide --tui");
    let ide = term.pid().expect("vr-ide pid") as i32;
    let guard = KillOnDrop(ide);

    // The first frame (the welcome page of an empty folder), then the explorer by ctrl+e.
    let drawn = common::wait_for(Duration::from_secs(30), || {
        screen(&term).iter().any(|l| l.contains("vr-ide"))
    });
    assert!(drawn, "vr-ide draws: {:#?}", screen(&term));
    term.write(b"\x05").unwrap();
    // The entry's explorer row (`▸ ○ srv-kill` at the left edge), never the welcome page's
    // host line, which shows the same name before the explorer is drawn and then moves.
    let mut at = None;
    let found = common::wait_for(Duration::from_secs(30), || {
        at = screen(&term).iter().enumerate().find_map(|(y, l)| {
            l.starts_with(['▸', '▾'])
                .then(|| l.find("srv-kill"))
                .flatten()
                .map(|b| (l[..b].chars().count() as u16, y as u16))
        });
        at.is_some()
    });
    assert!(found, "the saved row shows: {:#?}", screen(&term));
    let (x, y) = at.unwrap();
    let click = |c: char| format!("\x1b[<0;{};{}{c}", x + 2, y + 1);
    term.write(click('M').as_bytes()).unwrap();
    term.write(click('m').as_bytes()).unwrap();

    let kind_of = |p: &common::Proc| {
        let cmd = cmdline_of(p.pid).unwrap_or_default();
        classify(&cmd, &exe, false)
    };
    let ours = || {
        (common::descendants(ide).into_iter())
            .filter(|p| kind_of(p).is_some())
            .collect::<Vec<_>>()
    };
    let kinds = |ps: &[common::Proc]| ps.iter().filter_map(kind_of).collect::<Vec<_>>();
    let ready = common::wait_for(Duration::from_secs(30), || {
        let k = kinds(&ours());
        if connected {
            k.contains(&Kind::Master)
                && !k.contains(&Kind::Askpass)
                && !helpers_of(&sshd).is_empty()
        } else {
            k.contains(&Kind::Master) && k.contains(&Kind::Askpass)
        }
    });
    let procs = ours();
    let want = if connected {
        "a master signed in with the helper running and no askpass child"
    } else {
        "a master waiting on the host key question with its askpass child"
    };
    assert!(
        ready,
        "{want}: {:?}; helpers {:?}; screen {:#?}",
        kinds(&procs),
        helpers_of(&sshd),
        screen(&term)
    );
    let k = kinds(&procs);
    if connected {
        assert!(
            k.contains(&Kind::Master) && !k.contains(&Kind::Askpass),
            "{want}: {k:?}"
        );
    }

    let t0 = Instant::now();
    common::signal(ide, rustix::process::Signal::KILL);
    // PDEATHSIG ends them within milliseconds (the time is printed below); the bound is loose
    // for a loaded host and still finite where an orphaned master would live on.
    let gone = common::wait_for(Duration::from_secs(20), || {
        procs
            .iter()
            .all(|p| common::proc_of(p.pid) != Some(*p) || !common::alive(p.pid))
            && common::procs_under(&state).is_empty()
    });
    let left: Vec<_> = (procs.iter())
        .filter(|p| common::proc_of(p.pid) == Some(**p) && common::alive(p.pid))
        .map(|p| common::cmdline(p.pid))
        .collect();
    assert!(
        gone,
        "left after kill -9 of vr-ide: {left:?} {:?}",
        common::procs_under(&state)
    );
    eprintln!(
        "kill -9 of vr-ide ({}): {} ssh/askpass processes {:?} gone in {:?}",
        if connected { "connected" } else { "asking" },
        procs.len(),
        k,
        t0.elapsed()
    );
    drop(guard);
    drop(term);
}

/// Kills vr-ide if the test ends before it did.
struct KillOnDrop(i32);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if common::alive(self.0) {
            common::signal(self.0, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(test)]
mod sampler_bookkeeping {
    use super::*;

    fn found(cmd: &[u8], at: Instant) -> Found {
        Found {
            kind: Kind::Server,
            proc: common::Proc {
                pid: 4242,
                start: 7,
            },
            parent: 1,
            cmd: cmd.to_vec(),
            at,
            scan: None,
        }
    }

    /// A process that ran A and then exec'd B, B recorded first: A is still recorded, before B.
    #[test]
    fn a_stale_command_line_never_seen_is_kept_before_the_latest() {
        let seen = Mutex::new(Vec::new());
        let t = Instant::now();
        record(&seen, found(b"B", t + Duration::from_millis(5)), 1, true);
        record(&seen, found(b"A", t), 1, false);
        record(&seen, found(b"A", t), 2, false);
        let all = seen.lock().unwrap();
        assert_eq!(all[0].cmdlines, vec![b"A".to_vec(), b"B".to_vec()]);
    }

    /// A shell last seen a scan after the helper's last one is not later than it (a slow scan
    /// counts its finds one ahead); two scans after is.
    #[test]
    fn a_shell_outlives_its_helper_only_past_one_scan() {
        assert!(!outlived(10, Some(10)));
        assert!(!outlived(11, Some(10)));
        assert!(outlived(12, Some(10)));
        assert!(!outlived(12, None));
    }

    /// The first of `names` that exists, for a program run by absolute path.
    fn program(names: &[&'static str]) -> &'static str {
        names
            .iter()
            .copied()
            .find(|p| Path::new(p).exists())
            .expect("program")
    }

    /// The tree walk keeps a child of this process's newest thread while older threads end
    /// during the walk (a one-shot walk of the task folder skips the entry after one that ends).
    #[test]
    fn the_children_walk_keeps_a_child_while_threads_end() {
        const ROUNDS: u64 = 5000;
        let _g = serial();
        let sleep = program(&["/bin/sleep", "/usr/bin/sleep"]);
        let me = std::process::id() as i32;
        let mut missed = Vec::new();
        for round in 0..ROUNDS {
            let (enders, gos): (Vec<_>, Vec<_>) = (0..8u64)
                .map(|i| {
                    let (go, wait) = std::sync::mpsc::channel::<()>();
                    let after = Duration::from_micros((round * 8 + i) * 37 % 300);
                    let ender = std::thread::spawn(move || {
                        let _ = wait.recv();
                        std::thread::sleep(after);
                    });
                    (ender, go)
                })
                .unzip();
            let (to_test, from_holder) = std::sync::mpsc::channel();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let holder = std::thread::spawn(move || {
                let kid = std::process::Command::new(sleep).arg("30").spawn().unwrap();
                to_test.send(kid.id() as i32).unwrap();
                let _ = held.recv();
                kid
            });
            let pid = from_holder.recv().unwrap();
            for go in gos {
                let _ = go.send(());
            }
            let listed = children(me).contains(&pid);
            let _ = release.send(());
            let mut kid = holder.join().unwrap();
            let _ = kid.kill();
            let _ = kid.wait();
            for e in enders {
                e.join().unwrap();
            }
            if !listed {
                missed.push(round);
            }
        }
        assert!(
            missed.is_empty(),
            "{} of {ROUNDS} rounds missed the child: {missed:?}",
            missed.len()
        );
    }

    /// A command line read while the process execs is the old one or the new one whole (or
    /// empty while the new program is set up), never the start of one joined to the rest of the
    /// other: a shell with a long command line execs `sleep` with a long one, read over and over
    /// across that exec from the moment the shell runs its own image ([`left_this_image`]).
    #[test]
    fn a_command_line_read_across_an_exec_is_one_program_s() {
        use std::os::unix::fs::MetadataExt;
        const ROUNDS: usize = 300;
        let _g = serial();
        let sh = program(&["/bin/sh", "/usr/bin/sh"]);
        let sleep = program(&["/bin/sleep", "/usr/bin/sleep"]);
        // GNU sleep adds its arguments up: `30 0 0 ...` is 30 s with a long command line.
        let zeros = vec!["0"; 60].join(" ");
        let script = format!("exec {sleep} 30 {zeros}");
        let pad = "p".repeat(200);
        let line = |words: &[&str]| -> Vec<u8> {
            words.iter().flat_map(|w| w.bytes().chain([0])).collect()
        };
        let old = line(&[sh, "-c", &script, &pad]);
        let mut words = vec![sleep, "30"];
        words.extend(["0"; 60]);
        let new = line(&words);
        let file = |p: &str| fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
        let slept = file(sleep);
        let mut torn = Vec::new();
        for round in 0..ROUNDS {
            let mut kid = std::process::Command::new(sh)
                .args(["-c", &script, &pad])
                .spawn()
                .unwrap();
            let pid = kid.id() as i32;
            let exe = format!("/proc/{pid}/exe");
            let until = Instant::now() + Duration::from_secs(30);
            let mut reads = 0;
            if !left_this_image(&pid.to_string(), Duration::from_secs(30)) {
                torn.push(format!("round {round}: still this image after 30 s"));
            }
            loop {
                let cmd = cmdline_of(pid).unwrap_or_default();
                reads += 1;
                if !cmd.is_empty() && cmd != old && cmd != new {
                    torn.push(format!(
                        "round {round} read {reads}: {}",
                        String::from_utf8_lossy(&cmd[..cmd.len().min(80)])
                    ));
                }
                if file(&exe) == slept {
                    break;
                }
                if Instant::now() >= until {
                    torn.push(format!("round {round}: no exec within 30 s"));
                    break;
                }
            }
            let _ = kid.kill();
            let _ = kid.wait();
        }
        assert!(
            torn.is_empty(),
            "{} torn reads: {:?}",
            torn.len(),
            &torn[..torn.len().min(5)]
        );
    }

    /// `sleep <secs>` with only `env`, running its own image with its environment set up.
    struct Kid {
        child: std::process::Child,
        proc: common::Proc,
        cmd: Vec<u8>,
    }

    impl Kid {
        fn start(secs: &str, env: &[(&str, &str)]) -> Kid {
            let sleep = program(&["/bin/sleep", "/usr/bin/sleep"]);
            let child = std::process::Command::new(sleep)
                .arg(secs)
                .env_clear()
                .envs(env.iter().copied())
                .spawn()
                .unwrap();
            let pid = child.id() as i32;
            let cmd = format!("{sleep}\0{secs}\0").into_bytes();
            let environ = format!("/proc/{pid}/environ");
            let up = common::wait_for(common::T, || {
                cmdline_of(pid).is_ok_and(|c| c == cmd)
                    && (env.is_empty()
                        || read_once(Path::new(&environ)).is_ok_and(|e| !e.is_empty()))
            });
            let proc = common::proc_of(pid).unwrap();
            let kid = Kid { child, proc, cmd };
            assert!(up, "sleep {secs} runs");
            kid
        }

        fn end(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Drop for Kid {
        fn drop(&mut self) {
            self.end();
        }
    }

    /// Records `kid` as a helper found with the command line `cmd`, a child of `parent`.
    fn record_helper(seen: &Mutex<Vec<Sample>>, kid: &Kid, cmd: &[u8], parent: i32) {
        let f = Found {
            kind: Kind::Helper,
            proc: kid.proc,
            parent,
            cmd: cmd.to_vec(),
            at: Instant::now(),
            scan: None,
        };
        record(seen, f, 1, true);
    }

    /// What [`sample_problems`] says of the helpers in `seen`.
    fn helper_problems(seen: &Mutex<Vec<Sample>>) -> Vec<String> {
        (sample_problems(&seen.lock().unwrap(), 0, 0).into_iter())
            .filter(|l| l.starts_with("Helper "))
            .collect()
    }

    const PLAIN: &[(&str, &str)] = &[("PLAIN", "1")];

    /// A fork found with its helper's command line that runs its shell, or has ended, by the
    /// time its environment is read, and is never found again: its environment was a copy of
    /// the helper's, which was read.
    #[test]
    fn a_helper_s_fork_gone_before_its_environment_is_read_is_no_unread_helper() {
        let _g = serial();
        let seen = Mutex::new(Vec::new());
        let helper = Kid::start("30", PLAIN);
        let went_on = Kid::start("31", PLAIN);
        let mut ended = Kid::start("30", PLAIN);
        ended.end();
        record_helper(&seen, &helper, &helper.cmd, 1);
        record_helper(&seen, &went_on, &helper.cmd, helper.proc.pid);
        record_helper(&seen, &ended, &helper.cmd, helper.proc.pid);
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert_eq!(helper_problems(&seen), Vec::<String>::new());
    }

    /// Every other helper whose environment was not read is reported.
    #[test]
    fn a_helper_never_read_is_reported() {
        let _g = serial();
        let never = |seen: &Mutex<Vec<Sample>>| {
            (helper_problems(seen).iter())
                .filter(|l| l.starts_with("Helper environment never tried"))
                .count()
        };
        let helper = Kid::start("30", PLAIN);
        let other = Kid::start("31", PLAIN);

        let seen = Mutex::new(Vec::new());
        record_helper(&seen, &helper, &helper.cmd, 1);
        record_helper(&seen, &other, &helper.cmd, 1);
        assert_eq!(never(&seen), 1, "not the child of a sampled helper");

        let seen = Mutex::new(Vec::new());
        let fork = Kid::start("32", PLAIN);
        record_helper(&seen, &helper, &other.cmd, 1);
        record_helper(&seen, &fork, &other.cmd, helper.proc.pid);
        assert_eq!(never(&seen), 2, "the parent helper itself was not read");

        let seen = Mutex::new(Vec::new());
        record_helper(&seen, &helper, &helper.cmd, 1);
        record_helper(&seen, &other, b"sh\0", helper.proc.pid);
        record_helper(&seen, &other, &helper.cmd, helper.proc.pid);
        assert_eq!(never(&seen), 1, "it ran another program before: no fork");

        // An empty environment reads as not read while the program still runs.
        let seen = Mutex::new(Vec::new());
        let stays = Kid::start("30", &[]);
        record_helper(&seen, &helper, &helper.cmd, 1);
        record_helper(&seen, &stays, &helper.cmd, helper.proc.pid);
        assert_eq!(
            never(&seen),
            1,
            "a fork that still runs the helper's program"
        );

        let seen = Mutex::new(Vec::new());
        record_helper(&seen, &helper, &helper.cmd, 1);
        record_helper(&seen, &other, b"vr-server\0--other\0", helper.proc.pid);
        assert_eq!(
            never(&seen),
            1,
            "it ran another command line than its parent"
        );
    }

    /// Bytes read from another process that has the sample's pid are not kept for the sample.
    #[test]
    fn bytes_of_another_process_with_the_pid_are_not_kept() {
        let _g = serial();
        let seen = Mutex::new(Vec::new());
        let mut kid = Kid::start("30", &[("LEAK", CANARY_PW)]);
        kid.proc.start += 1;
        record_helper(&seen, &kid, &kid.cmd, 1);
        let all = seen.lock().unwrap();
        assert!(all[0].passed, "its environment was read");
        assert!(all[0].crossed.is_empty());
    }

    /// A canary or an askpass variable in a helper's environment is reported, also when the
    /// process ran its next program by the time the environment was read.
    #[test]
    fn a_secret_in_a_helper_s_environment_is_reported() {
        let _g = serial();
        let helper = Kid::start("30", PLAIN);
        for (env, want) in [
            (("LEAK", CANARY_PW), "Helper environment holds CANARY-PW"),
            (("LEAK", CANARY_PP), "Helper environment holds CANARY-PP"),
            (
                ("VR_IDE_ASKPASS_SOCK", "/x"),
                "Helper has askpass variables",
            ),
            (("SSH_ASKPASS", "/x"), "Helper has askpass variables"),
        ] {
            let leaky = Kid::start("31", &[env]);
            for (what, cmd) in [("read", &leaky.cmd), ("gone on", &helper.cmd)] {
                let seen = Mutex::new(Vec::new());
                record_helper(&seen, &helper, &helper.cmd, 1);
                record_helper(&seen, &leaky, cmd, helper.proc.pid);
                let got = helper_problems(&seen);
                assert!(
                    got.iter().any(|l| l.starts_with(want)),
                    "{env:?} {what}: {got:?}"
                );
            }
        }
    }
}
