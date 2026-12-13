//! Saved SSH connections end to end, on a real user-level OpenSSH server (S2-25):
//! - the canary sweep (SEC-S2-28): Add with Test connection → restart → Connect → drop →
//!   reconnect → a passphrase-key connection → Disconnect → Remove, with the password canary
//!   and the passphrase canary, every `tracing` event of this process captured at every level
//!   (what `RUST_LOG=trace` turns on), and the command line and environment of every ssh,
//!   askpass and helper process sampled from `/proc` while it runs; then no canary anywhere;
//! - a forced panic on the main thread with the password in the add form (product panic hook);
//! - no insta snapshot holds a canary (SEC-S2-27);
//! - unknown host key asks with the fingerprint (Cancel changes nothing, Accept writes
//!   known_hosts through ssh), a changed host key blocks with the `ssh-keygen -R` hint
//!   (AC-4, AC-5);
//! - `kill -9` of `vr-ide --tui` while its master waits on a host key question leaves no ssh
//!   or askpass process within 2 s (SEC-S2-22).
//!
//! The window runs in this process on vr-ide's real attempt code with three test-only changes
//! in its backend: ssh is the server's client wrapper (`ssh -F <temp config>`: the user's own
//! ssh config, keys, agent and known hosts are never read), the askpass program is the built
//! `vr-ide` binary (same wire version as this build), and the helper comes from a temp copy of
//! `dist/server` (needs `scripts/build-server.sh`). The keyring is the in-memory store.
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Keymap, Settings};
use vr_ide::app::App;
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::commands::dialog::DialogAction;
use vr_ide::commands::explorer_ssh::SshRequest;
use vr_ide::commands::ssh_dialogs::SshAsk;
use vr_ide::commands::ssh_form::{self, AUTH, BTN_TEST, HOST, NAME, PASSWORD, PORT, USER};
use vr_ide::remote::connect::{Link, PlanRequest};
use vr_ide::ssh_conn::attempt::{Backend, MasterBackend, MasterHandle, Questions};
use vr_ide::ssh_conn::connector::{Connectors, SshConnectors};
use vr_ide::ssh_conn::model::{
    Busy, ConnId, ConnState, Fail, Secret, SecretKind, SecretStore, SshAction, StoreError,
    StoreKind, StoredSecret,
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
}

impl Backend for E2eBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(self.askpass.clone())
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        Ok(Link {
            ep: SshEndpoint {
                ssh: self.ssh.clone(),
                target: req.words.clone(),
                path_env: clean_path(&req.path_env),
                env_remove: req.env_remove.clone(),
                cwd: req.state_dir.clone(),
            },
            cm: ControlMaster::plan_owned(&req.state_dir, None)?,
        })
    }

    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        MasterBackend.questions(cm_dir)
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
}

#[derive(Debug, Clone)]
struct Sample {
    kind: Kind,
    proc: common::Proc,
    cmdline: Vec<u8>,
    /// `None` while unreadable (a process that made itself not dumpable).
    environ: Option<Vec<u8>>,
    last_scan: u64,
}

fn classify(cmdline: &[u8], askpass: &Path) -> Option<Kind> {
    let mut words = cmdline.split(|b| *b == 0);
    let argv0 = Path::new(std::str::from_utf8(words.next()?).ok()?);
    if argv0 == askpass {
        return Some(Kind::Askpass);
    }
    match argv0.file_name()?.to_str()? {
        "vr-server" => Some(Kind::Helper),
        "ssh" if cmdline.windows(17).any(|w| w == b"ControlMaster=yes") => Some(Kind::Master),
        "ssh" => Some(Kind::Ssh),
        _ => None,
    }
}

/// Parent pid (`/proc/<pid>/stat` field 4).
fn ppid(n: i32) -> Option<i32> {
    let s = fs::read_to_string(format!("/proc/{n}/stat")).ok()?;
    s.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn descends_from(mut n: i32, root: i32) -> bool {
    for _ in 0..64 {
        match ppid(n) {
            Some(p) if p == root => return true,
            Some(p) if p > 1 => n = p,
            _ => return false,
        }
    }
    false
}

/// The ssh, askpass and helper processes of this test: descendants of `owner` (ssh and its
/// askpass children) or a program beneath one of `roots` (the helper, by its installed path).
fn our_procs(owner: i32, roots: &[PathBuf], askpass: &Path) -> Vec<(Kind, common::Proc, Vec<u8>)> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(n) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        let Ok(cmd) = fs::read(format!("/proc/{n}/cmdline")) else {
            continue;
        };
        let Some(kind) = classify(&cmd, askpass) else {
            continue;
        };
        let text = String::from_utf8_lossy(&cmd);
        let beneath = roots
            .iter()
            .any(|r| text.starts_with(&format!("{}/", r.display())));
        if (beneath || descends_from(n, owner))
            && common::alive(n)
            && let Some(p) = common::proc_of(n)
        {
            out.push((kind, p, cmd));
        }
    }
    out
}

/// Samples [`our_procs`] about every millisecond until stopped.
struct Sampler {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Sample>>>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    fn start(roots: Vec<PathBuf>, askpass: PathBuf) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let seen: Arc<Mutex<Vec<Sample>>> = Arc::default();
        let (s, k) = (stop.clone(), seen.clone());
        let owner = std::process::id() as i32;
        let thread = std::thread::spawn(move || {
            let mut scan = 0u64;
            while !s.load(Ordering::SeqCst) {
                scan += 1;
                for (kind, p, cmd) in our_procs(owner, &roots, &askpass) {
                    let mut all = k.lock().unwrap();
                    let i = match all.iter().position(|x| x.proc == p) {
                        Some(i) => i,
                        None => {
                            all.push(Sample {
                                kind,
                                proc: p,
                                cmdline: cmd,
                                environ: None,
                                last_scan: scan,
                            });
                            all.len() - 1
                        }
                    };
                    let sample = &mut all[i];
                    sample.last_scan = scan;
                    if sample.environ.is_none() {
                        sample.environ = fs::read(format!("/proc/{}/environ", p.pid))
                            .ok()
                            .filter(|_| common::proc_of(p.pid) == Some(p));
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Sampler {
            stop,
            seen,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Vec<Sample> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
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

    /// vr-ide closes and starts again on the same folders and keyring.
    fn restart(&mut self) {
        vr_ide::remote::shutdown(&mut self.app);
        vr_ide::commands::terminal::shutdown(&mut self.app);
        self.app = window(self);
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
    our_procs(std::process::id() as i32, &[], &askpass)
        .into_iter()
        .filter(|(k, _, cmd)| {
            *k == Kind::Master && String::from_utf8_lossy(cmd).contains(&*state.to_string_lossy())
        })
        .map(|(_, p, _)| p)
        .collect()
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
    let sampler = Sampler::start(vec![w.root.clone(), sshd.dir.clone()], askpass);

    // Add → Test connection: the unknown host key asks with ssh's fingerprint, Accept, ✓.
    w.fill_password_form("srv-a", sshd.port, CANARY_PW);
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
    assert!(w.keyring.holds(&id, SecretKind::Password));

    // AC-3: after a restart the password comes from the keyring, no prompt.
    w.restart();
    w.connect_quietly(id);

    // A drop: the master is killed; reconnecting (n/3), then up again on a new master.
    let old = masters_of(&w.state);
    assert_eq!(old.len(), 1, "one master: {old:?}");
    common::signal_same(old[0], rustix::process::Signal::KILL);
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
    w.disconnect(key_id);

    // AC-9: Disconnect ends the helper, then the master; nothing is left.
    w.disconnect(id);
    let installed_under = sshd.home.clone();
    assert!(
        common::wait_for(common::T, || {
            common::procs_under(&w.state).is_empty()
                && our_procs(
                    std::process::id() as i32,
                    std::slice::from_ref(&installed_under),
                    &w.backend.askpass,
                )
                .is_empty()
        }),
        "no ssh, askpass or helper left: {:?}",
        common::procs_under(&w.state)
    );

    // Remove: the entry and its secret go.
    w.menu(SshAction::Remove, id);
    w.until("the remove question", |w| {
        matches!(w.ask(), Some(SshAsk::Remove { .. }))
    });
    let n = w.button("Remove");
    w.choose(n);
    w.until("removed", |w| w.state(id).is_none());
    assert!(!w.keyring.holds(&id, SecretKind::Password));

    let samples = sampler.finish();
    let count = |k: Kind| samples.iter().filter(|s| s.kind == k).count();
    let environs = samples.iter().filter(|s| s.environ.is_some()).count();
    eprintln!(
        "sampled: {} masters, {} other ssh, {} askpass, {} helpers; {environs} environments readable",
        count(Kind::Master),
        count(Kind::Ssh),
        count(Kind::Askpass),
        count(Kind::Helper)
    );
    assert!(
        count(Kind::Master) >= 4,
        "test, connect, restart, key masters: {samples:?}"
    );
    assert!(count(Kind::Askpass) >= 1, "an askpass child was sampled");
    assert!(count(Kind::Helper) >= 1, "a helper was sampled");
    let last = |k: Kind| {
        (samples.iter().filter(|s| s.kind == k))
            .map(|s| s.last_scan)
            .max()
    };
    assert!(
        last(Kind::Helper) <= last(Kind::Master),
        "the helper ends before the master (AC-9): {:?} {:?}",
        last(Kind::Helper),
        last(Kind::Master)
    );
    for s in &samples {
        let shown = String::from_utf8_lossy(&s.cmdline).replace('\0', " ");
        assert_eq!(canary_in(&s.cmdline), None, "{:?} cmdline {shown}", s.kind);
        if let Some(env) = &s.environ {
            assert_eq!(canary_in(env), None, "{:?} environ of {shown}", s.kind);
            // SEC-S2-12: only the master carries the askpass variables.
            let askpass_env = env
                .split(|b| *b == 0)
                .any(|v| v.starts_with(b"VR_IDE_ASKPASS_") || v.starts_with(b"SSH_ASKPASS"));
            if s.kind != Kind::Master {
                assert!(!askpass_env, "{:?} has askpass variables: {shown}", s.kind);
            }
        }
    }
    let files: Vec<_> = [&w.root, &sshd.dir]
        .into_iter()
        .flat_map(|d| files_with_canary(d))
        .collect();
    assert!(files.is_empty(), "files holding a canary: {files:?}");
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
    app.enter_edit_mode();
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

/// AC-4, AC-5 on the real server: an unknown host key asks with host and ssh's SHA256
/// fingerprint; Cancel aborts and known_hosts stays as it was; Accept connects and ssh wrote the
/// key; a changed key fails with "host key changed" and the `ssh-keygen -R` hint, never asks,
/// and known_hosts is not touched.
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

    // Changed: blocking error with the hint, no question, known_hosts untouched.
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
    match w.state(id) {
        Some(ConnState::Failed {
            fail: Fail::HostKeyChanged { hint },
            ..
        }) => assert!(hint.contains("ssh-keygen -R"), "{hint}"),
        other => panic!("not host key changed: {other:?}; sshd log {}", sshd.log()),
    }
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

/// SEC-S2-22: `vr-ide --tui` (the built binary in a PTY, private HOME / state / config,
/// no keyring bus) connects a saved entry by a click on its row; while the master waits on the
/// unknown host key question (askpass child waiting too), `kill -9` of vr-ide leaves no ssh or
/// askpass process within 2 s.
#[test]
fn kill_9_of_vr_ide_tui_leaves_no_ssh_within_2_s() {
    let test = "kill_9_of_vr_ide_tui_leaves_no_ssh_within_2_s";
    let _one = serial();
    if can_run(test, false, false).is_none() {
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
    let mut at = None;
    let found = common::wait_for(Duration::from_secs(30), || {
        at = screen(&term).iter().enumerate().find_map(|(y, l)| {
            l.find("srv-kill")
                .map(|b| (l[..b].chars().count() as u16, y as u16))
        });
        at.is_some()
    });
    assert!(found, "the saved row shows: {:#?}", screen(&term));
    let (x, y) = at.unwrap();
    let click = |c: char| format!("\x1b[<0;{};{}{c}", x + 2, y + 1);
    term.write(click('M').as_bytes()).unwrap();
    term.write(click('m').as_bytes()).unwrap();

    let ours = || {
        (common::descendants(ide).into_iter())
            .filter(|p| {
                classify(
                    &fs::read(format!("/proc/{}/cmdline", p.pid)).unwrap_or_default(),
                    &exe,
                )
                .is_some()
            })
            .collect::<Vec<_>>()
    };
    let kinds = |ps: &[common::Proc]| {
        (ps.iter())
            .filter_map(|p| {
                classify(
                    &fs::read(format!("/proc/{}/cmdline", p.pid)).unwrap_or_default(),
                    &exe,
                )
            })
            .collect::<Vec<_>>()
    };
    let waiting = common::wait_for(Duration::from_secs(30), || {
        let k = kinds(&ours());
        k.contains(&Kind::Master) && k.contains(&Kind::Askpass)
    });
    let procs = ours();
    assert!(
        waiting,
        "a master waiting on the host key question with its askpass child: {:?}; screen {:#?}",
        kinds(&procs),
        screen(&term)
    );

    let t0 = Instant::now();
    common::signal(ide, rustix::process::Signal::KILL);
    let gone = common::wait_for(Duration::from_secs(2), || {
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
        "kill -9 of vr-ide: {} ssh/askpass processes gone in {:?}",
        procs.len(),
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
