//! The test double of the ssh side of an SSH place and the harness the place tests share: a
//! [`Fake`] backend, a [`World`] with a fake server, and [`connect_to`], which plans and starts
//! a helper through the backend and hands it to the window ([`remote::start_handover`]), as a
//! finished connect does. Also the kept connect texts (AC-R4, SEC-R10). Every test name starts
//! with `remote_connect_`.
//!
//! No test runs ssh or touches `~/.ssh`: [`Fake`] stands in for vr-remote's bootstrap and
//! returns real `Remote`s from the in-process testkit helper, whose server paths resolve
//! beneath a temp folder.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vr_remote::builds::HelperOptions;
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::{ConnectOptions, Uninstalled};
use vr_remote::ssh::scripts::InstallDir;

use crate::app::App;
use crate::app_tests::test_app;
use crate::remote;
use crate::remote::connect::{Backend, Connected, Link, PlanRequest, clean_details, error_text};

/// What one `connect` call of the fake does.
pub(crate) enum Script {
    /// A started helper.
    Ok,
    Err(ConnectError),
}

/// A fake of the ssh bootstrap with spies on every call.
pub(crate) struct Fake {
    pub(crate) plan_err: Mutex<Option<ConnectError>>,
    /// Whether `ssh -O check` answers.
    pub(crate) alive: AtomicBool,
    pub(crate) scripts: Mutex<VecDeque<Script>>,
    pub(crate) plans: AtomicUsize,
    pub(crate) closes: AtomicUsize,
    /// `allow_root` and the install dir of each connect call.
    pub(crate) connects: Mutex<Vec<(bool, String)>>,
    /// Server paths resolve beneath this local folder (`None`: the real paths).
    pub(crate) prefix: Mutex<Option<PathBuf>>,
    pub(crate) install: tempfile::TempDir,
    pub(crate) handles: Mutex<Vec<vr_remote::testkit::ServerHandle>>,
    pub(crate) state: tempfile::TempDir,
    /// Runs inside each `close`, before it is counted (a test sees what is still alive at that
    /// moment, or holds the close as a hung `ssh -O exit` would).
    pub(crate) on_close: Mutex<Option<CloseHook>>,
    /// The install folder of each `uninstall` call, and the closes counted when it ran.
    pub(crate) uninstalls: Mutex<Vec<(String, usize)>>,
    /// Runs inside each `uninstall`, before it is recorded.
    pub(crate) on_uninstall: Mutex<Option<CloseHook>>,
    /// What each `uninstall` answers; `None`: the helper was removed.
    pub(crate) uninstall_answer: Mutex<Option<Result<Uninstalled, ConnectError>>>,
    /// `plan` makes a control folder vr-ide owns under the state folder (no user ControlPath).
    pub(crate) owned_cm: AtomicBool,
}

/// What a test runs inside the [`Fake`] backend's `close`.
pub(crate) type CloseHook = Arc<dyn Fn() + Send + Sync>;

impl Fake {
    pub(crate) fn new(alive: bool, scripts: Vec<Script>) -> Arc<Fake> {
        Arc::new(Fake {
            plan_err: Mutex::new(None),
            alive: AtomicBool::new(alive),
            scripts: Mutex::new(scripts.into()),
            plans: AtomicUsize::new(0),
            closes: AtomicUsize::new(0),
            connects: Mutex::new(Vec::new()),
            prefix: Mutex::new(None),
            install: tempfile::tempdir().unwrap(),
            handles: Mutex::new(Vec::new()),
            state: tempfile::tempdir().unwrap(),
            on_close: Mutex::new(None),
            uninstalls: Mutex::new(Vec::new()),
            on_uninstall: Mutex::new(None),
            uninstall_answer: Mutex::new(None),
            owned_cm: AtomicBool::new(false),
        })
    }

    pub(crate) fn remote(&self, uid: u32) -> Remote {
        let prefix = self.prefix.lock().unwrap().clone();
        let (r, h) = vr_remote::testkit::remote_with_info(
            self.install.path(),
            prefix.as_deref(),
            vr_remote::testkit::session_options(),
            |info| {
                info.uid = uid;
                info.user = if uid == 0 {
                    "root".into()
                } else {
                    "bob".into()
                };
                info.home = PathBuf::from("/home/bob");
            },
        );
        self.handles.lock().unwrap().push(h);
        r
    }
}

impl Backend for Fake {
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        self.plans.fetch_add(1, Ordering::Relaxed);
        if let Some(e) = self.plan_err.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(Link {
            ep: SshEndpoint {
                ssh: PathBuf::from("/usr/bin/ssh"),
                target: req.words.clone(),
                path_env: req.path_env.clone(),
                env_remove: req.env_remove.clone(),
                cwd: self.state.path().to_path_buf(),
            },
            // By default the user's own ControlPath: no folder is made. The fake's own state
            // folder stands in for vr-ide's.
            cm: ControlMaster::plan(
                self.state.path(),
                None,
                !self.owned_cm.load(Ordering::Relaxed),
            )
            .unwrap(),
            forward_agent: false,
        })
    }

    fn master_alive(&self, _link: &Link) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    fn connect(
        &self,
        _link: &Link,
        opts: ConnectOptions,
        _progress: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        self.connects
            .lock()
            .unwrap()
            .push((opts.allow_root, opts.install_dir.display()));
        let script = self
            .scripts
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Script::Ok);
        match script {
            Script::Ok => Ok(self.remote(1000)),
            Script::Err(e) => Err(e),
        }
    }

    fn close(&self, link: &Link) {
        let hook = self.on_close.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        // What `ControlMaster::close` does after `ssh -O exit`, which a test never runs.
        if let Some(dir) = link.cm.socket().and_then(Path::parent) {
            let _ = std::fs::remove_dir(dir);
        }
        self.closes.fetch_add(1, Ordering::Relaxed);
    }

    fn uninstall(
        &self,
        _link: &Link,
        dir: &vr_remote::ssh::scripts::InstallDir,
    ) -> Result<Uninstalled, ConnectError> {
        let hook = self.on_uninstall.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        let closes = self.closes.load(Ordering::Relaxed);
        self.uninstalls
            .lock()
            .unwrap()
            .push((dir.display(), closes));
        (self.uninstall_answer.lock().unwrap().clone()).unwrap_or(Ok(Uninstalled::Removed))
    }
}

pub(crate) fn app_with(fake: &Arc<Fake>) -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.remote_ui.backend = fake.clone();
    (app, dir)
}

pub(crate) fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// A fake whose server keeps `/home/bob/proj` (with `main.rs`) and `/home/bob/other` beneath a
/// temp folder, and an app that uses it. The temp dirs live in the result.
pub(crate) struct World {
    pub(crate) fake: Arc<Fake>,
    pub(crate) app: App,
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) srv: tempfile::TempDir,
}

pub(crate) fn world(alive: bool, scripts: Vec<Script>) -> World {
    let fake = Fake::new(alive, scripts);
    let srv = tempfile::tempdir().unwrap();
    let home = srv.path().join("home/bob");
    std::fs::create_dir_all(home.join("proj/src")).unwrap();
    std::fs::create_dir_all(home.join("other")).unwrap();
    std::fs::write(home.join("proj/main.rs"), "fn main() {}\n").unwrap();
    *fake.prefix.lock().unwrap() = Some(srv.path().canonicalize().unwrap());
    let (app, dir) = app_with(&fake);
    World {
        fake,
        app,
        _dir: dir,
        srv,
    }
}

/// Runs the window's tick until `done` holds, at most 10 s.
pub(crate) fn run_until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        if done(app) {
            return;
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}; notices {:?}",
            notices(app)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A finished connect to `target` with the server folder `/home/bob/proj`: the backend plans
/// the link and starts the helper (the fake's next script), and the started helper is handed
/// to the window ([`remote::start_handover`]), which adds the place (or fills the place already
/// on `target`) on its next ticks. A failed start is returned and changes nothing.
pub(crate) fn connect_to(app: &mut App, target: &str) -> Result<(), ConnectError> {
    let folders = vec![PathBuf::from("/home/bob/proj")];
    let words = crate::ssh::Target::parse(target)
        .expect("a valid target")
        .words();
    let backend = Arc::clone(&app.remote_ui.backend);
    let link = backend.plan(&PlanRequest {
        words: words.into_iter().map(OsString::from).collect(),
        // The fake plans in its own state folder.
        state_dir: PathBuf::new(),
        runtime_dir: None,
        path_env: OsString::from("/usr/bin:/bin"),
        env_remove: Vec::new(),
    })?;
    let opts = || {
        ConnectOptions::new(
            InstallDir::parse("~/.vr-ide-server").unwrap(),
            HelperOptions {
                exe_dir: PathBuf::from("/nonexistent/bin"),
                cache_dir: PathBuf::from("/nonexistent/cache"),
                download: false,
            },
        )
    };
    let (progress, _steps) = std::sync::mpsc::channel();
    let remote = backend.connect(&link, opts(), progress, Arc::default())?;
    remote::start_handover(
        app,
        Connected {
            target: target.to_string(),
            link,
            remote,
            folders,
            root: false,
            reconnect: opts(),
        },
    );
    Ok(())
}

// ---- the kept connect texts (AC-R4, SEC-R10) -----------------------------------------------

#[test]
fn remote_connect_details_keep_the_newest_lines() {
    let long: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let d = clean_details(&long);
    assert_eq!(d.lines().count(), crate::remote::connect::DETAIL_LINES);
    assert!(d.ends_with("line 499"));
}

/// A link that needs a login again is named as the status row names it; no text sends the
/// user to a login tab.
#[test]
fn remote_connect_a_login_failure_names_the_login_without_a_tab() {
    let lang = crate::i18n::Lang::En;
    let short = crate::i18n::t(lang, "rlife.st_login_short");
    for e in [ConnectError::AuthNeeded, ConnectError::MasterGone] {
        let text = error_text(lang, &e);
        assert_eq!(text, short);
        assert!(!text.contains("tab"), "{text}");
    }
}

/// The start of a helper through the backend becomes a place of the window with the server
/// folder, and nothing else is opened for it but its server tab.
#[test]
fn remote_connect_a_started_helper_becomes_a_place() {
    let mut w = world(true, vec![Script::Ok]);
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the place", |a| a.places.all().len() == 1);
    let s = &w.app.places.all()[0];
    assert_eq!(s.target, "bob@h");
    assert!(s.is_live());
    assert!(w.app.remote_ui.handover.is_none());
    let tabs: Vec<_> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    assert_eq!(tabs, vec![s.id()], "one server tab of the place, no login");
}

/// A failed start through the backend changes nothing: no place, no handover.
#[test]
fn remote_connect_a_failed_start_adds_nothing() {
    let fake = Fake::new(
        true,
        vec![Script::Err(ConnectError::Unsupported {
            os: "FreeBSD".into(),
            arch: "amd64".into(),
        })],
    );
    let (mut app, _d) = app_with(&fake);
    assert!(connect_to(&mut app, "bob@h").is_err());
    remote::tick(&mut app, Instant::now());
    assert!(app.places.all().is_empty());
    assert!(app.remote_ui.handover.is_none());
}
