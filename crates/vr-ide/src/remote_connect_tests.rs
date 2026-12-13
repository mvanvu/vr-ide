//! R28c: the connect core without the app wiring — the stage machine over a fake ssh backend,
//! the login and the failures (AC-R2, AC-R4, AC-R5,
//! SEC-R1, SEC-R10, SEC-R24). Every test name starts with
//! `remote_connect_`.
//!
//! No test runs ssh or touches `~/.ssh`: [`Fake`] stands in for vr-remote's bootstrap and
//! returns real `Remote`s from the in-process testkit helper.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::{ConnectOptions, Uninstalled};

use crate::app::App;
use crate::app_tests::test_app;
use crate::remote;
use crate::remote::connect::{
    Backend, Event, HelperSource, Link, PlanRequest, Request, Stage, clean_details,
};

/// What one `connect` call of the fake does.
pub(crate) enum Script {
    /// Sends the steps, then answers.
    Steps(Vec<Step>, Box<Script>),
    /// A started helper (uid 0 when `root`).
    Ok,
    Err(ConnectError),
    /// `RootRefused` until the call carries the root confirmation, then a root helper.
    RootUnlessAllowed,
    /// Waits for the cancel flag, then `Cancelled` (an install that is stopped).
    UntilCancelled,
    /// Like `UntilCancelled`, but after seeing the flag waits for `Fake::release` before it
    /// answers (an install that takes a while to stop).
    UntilCancelledHeld,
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
    /// Set by a connect that saw its cancel flag.
    pub(crate) cancelled_seen: AtomicBool,
    /// `plan` waits while this is set (a slow `ssh -G`).
    pub(crate) plan_hold: AtomicBool,
    /// Lets an `UntilCancelledHeld` install answer.
    pub(crate) release: AtomicBool,
    /// Server paths resolve beneath this local folder (`None`: the real paths).
    pub(crate) prefix: Mutex<Option<PathBuf>>,
    /// The visible login's program and arguments instead of ssh.
    pub(crate) login_cmd: Mutex<Option<(PathBuf, Vec<OsString>)>>,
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
            cancelled_seen: AtomicBool::new(false),
            plan_hold: AtomicBool::new(false),
            release: AtomicBool::new(false),
            prefix: Mutex::new(None),
            login_cmd: Mutex::new(None),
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

    fn run(
        &self,
        script: Script,
        opts: &ConnectOptions,
        progress: &Sender<Step>,
        cancel: &AtomicBool,
    ) -> Result<Remote, ConnectError> {
        match script {
            Script::Steps(steps, then) => {
                for s in steps {
                    let _ = progress.send(s);
                }
                self.run(*then, opts, progress, cancel)
            }
            Script::Ok => Ok(self.remote(1000)),
            Script::Err(e) => Err(e),
            Script::RootUnlessAllowed if opts.allow_root => Ok(self.remote(0)),
            Script::RootUnlessAllowed => Err(ConnectError::RootRefused),
            Script::UntilCancelled => {
                let end = Instant::now() + Duration::from_secs(10);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.cancelled_seen.store(true, Ordering::Relaxed);
                Err(ConnectError::Cancelled)
            }
            Script::UntilCancelledHeld => {
                let end = Instant::now() + Duration::from_secs(10);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.cancelled_seen.store(true, Ordering::Relaxed);
                while !self.release.load(Ordering::Relaxed) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(ConnectError::Cancelled)
            }
        }
    }
}

impl Backend for Fake {
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        self.plans.fetch_add(1, Ordering::Relaxed);
        let end = Instant::now() + Duration::from_secs(10);
        while self.plan_hold.load(Ordering::Relaxed) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(e) = self.plan_err.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(Link {
            ep: SshEndpoint {
                ssh: PathBuf::from("/usr/bin/ssh"),
                target: req.words.clone(),
                path_env: req.path_env.clone(),
                env_remove: req.env_remove.clone(),
                cwd: req.state_dir.clone(),
            },
            // By default the user's own ControlPath: no folder is made.
            cm: ControlMaster::plan(&req.state_dir, None, !self.owned_cm.load(Ordering::Relaxed))
                .unwrap(),
            forward_agent: false,
        })
    }

    fn login(&self, link: &Link) -> (PathBuf, Vec<OsString>) {
        match self.login_cmd.lock().unwrap().clone() {
            Some(cmd) => cmd,
            None => (link.ep.ssh.clone(), link.cm.login_argv(&link.ep)),
        }
    }

    fn master_alive(&self, _link: &Link) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    fn connect(
        &self,
        _link: &Link,
        opts: ConnectOptions,
        progress: Sender<Step>,
        cancel: Arc<AtomicBool>,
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
        self.run(script, &opts, &progress, &cancel)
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

pub(crate) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(crate) fn app_with(fake: &Arc<Fake>) -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.remote_ui.backend = fake.clone();
    (app, dir)
}

pub(crate) fn request(fake: &Fake, target: &str, install_dir: &str) -> Request {
    Request {
        target: target.to_string(),
        folders: Vec::new(),
        install_dir: install_dir.to_string(),
        helper: HelperSource {
            exe_dir: PathBuf::from("/nonexistent/bin"),
            cache_dir: PathBuf::from("/nonexistent/cache"),
            download: false,
        },
        state_dir: fake.state.path().to_path_buf(),
        runtime_dir: None,
        path_env: OsString::from("/usr/bin:/bin"),
        env_remove: vec![OsString::from("VR_IDE_X")],
    }
}

/// Ticks the remote side until `done` holds (at most 5 s); the events seen on the way.
fn pump(app: &mut App, done: impl Fn(&App, &[Event]) -> bool) -> Vec<Event> {
    let end = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    loop {
        remote::tick(app, Instant::now());
        events.extend(remote::take_events(app));
        if done(app, &events) {
            return events;
        }
        assert!(Instant::now() < end, "timed out; events so far: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn wait_for(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !what() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn stage_is(app: &App, f: impl Fn(&Stage) -> bool) -> bool {
    app.remote_ui.connect.as_ref().is_some_and(|c| f(&c.stage))
}

pub(crate) fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

// ---- start checks (SEC-R1, AC-R1, SEC-R17) --------------------------------------------------

#[test]
fn remote_connect_a_bad_target_starts_nothing() {
    let fake = Fake::new(true, vec![]);
    let (mut app, _d) = app_with(&fake);
    for bad in ["-oProxyCommand=x", "bob@h;rm", "a b", "", "bob@h:0"] {
        assert!(!remote::start(
            &mut app,
            request(&fake, bad, "~/.vr-ide-server")
        ));
        assert!(app.remote_ui.connect.is_none());
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        fake.plans.load(Ordering::Relaxed),
        0,
        "no ssh for a bad target"
    );
    assert!(notices(&app).iter().all(|n| n == "SSH: not a valid target"));
}

#[test]
fn remote_connect_a_bad_install_dir_starts_nothing_and_is_not_echoed() {
    let fake = Fake::new(true, vec![]);
    let (mut app, _d) = app_with(&fake);
    for bad in ["/tmp/x", "~/a/../b", "~/a;b", "/run/user/1/x", "relative"] {
        assert!(!remote::start(&mut app, request(&fake, "bob@h", bad)));
        let last = notices(&app).last().cloned().unwrap();
        assert!(
            last.starts_with("SSH: remote.install_dir is not allowed"),
            "{last}"
        );
        assert!(!last.contains(bad), "the value is never echoed: {last}");
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fake.plans.load(Ordering::Relaxed), 0);
    assert!(fake.connects.lock().unwrap().is_empty());
}

#[test]
fn remote_connect_a_second_connect_waits_for_the_first() {
    let fake = Fake::new(false, vec![]);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    assert!(remote::busy(&app));
    assert!(!remote::start(
        &mut app,
        request(&fake, "eve@h", "~/.vr-ide-server")
    ));
    assert_eq!(app.remote_ui.connect.as_ref().unwrap().target, "bob@h");
    remote::abort(&mut app);
}

// ---- login (AC-R2, SEC-R24) -------------------------------------------------------------------

#[test]
fn remote_connect_opens_a_visible_login_and_a_cancelled_login_leaves_the_window_unchanged() {
    let fake = Fake::new(false, vec![]);
    let (mut app, dir) = app_with(&fake);
    let roots_before = app.workspace.roots().to_vec();
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h:2222", "~/.vr-ide-server")
    ));
    let events = pump(&mut app, |a, _| stage_is(a, |s| matches!(s, Stage::Login)));
    let Some(Event::OpenLogin {
        label,
        args,
        cwd,
        env_remove,
        ..
    }) = events.first()
    else {
        panic!("no login tab asked for: {events:?}");
    };
    assert_eq!(label, "SSH login: bob@h:2222");
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
    assert!(args.contains(&"-N".to_string()), "{args:?}");
    assert!(
        args.ends_with(&["-p".into(), "2222".into(), "bob@h".into()]),
        "{args:?}"
    );
    assert_eq!(
        cwd,
        fake.state.path(),
        "ssh runs in the state dir, never a workspace"
    );
    assert_eq!(env_remove, &vec![OsString::from("VR_IDE_X")]);
    // The tab asks its own questions: the keys go to it.
    assert!(!remote::modal(&app));
    assert!(!remote::handle_key(&mut app, &key(KeyCode::Char('x'))));
    // ctrl+c in the tab: ssh ends before the master answers.
    remote::login_exited(&mut app);
    assert!(app.remote_ui.connect.is_none());
    assert_eq!(
        notices(&app),
        vec!["SSH bob@h:2222: login cancelled or failed; the window is unchanged".to_string()]
    );
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
    assert!(app.places.all().is_empty(), "no SSH place");
    assert_eq!(app.workspace.roots(), &roots_before[..]);
    assert!(
        fake.connects.lock().unwrap().is_empty(),
        "nothing was installed"
    );
    drop(dir);
}

#[test]
fn remote_connect_a_master_that_answers_hides_the_login_and_installs() {
    let fake = Fake::new(false, vec![Script::Ok]);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| stage_is(a, |s| matches!(s, Stage::Login)));
    fake.alive.store(true, Ordering::Relaxed);
    let events = pump(&mut app, |a, _| a.remote_ui.connect.is_none());
    assert!(matches!(events[0], Event::HideLogin), "{events:?}");
    assert!(
        matches!(events.last(), Some(Event::Connected(_))),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::CloseLogin)),
        "the login tab keeps the master alive"
    );
    assert_eq!(fake.closes.load(Ordering::Relaxed), 0);
}

#[test]
fn remote_connect_an_auth_request_opens_the_login_once_more_then_fails() {
    let fake = Fake::new(
        true,
        vec![
            Script::Err(ConnectError::AuthNeeded),
            Script::Err(ConnectError::AuthNeeded),
        ],
    );
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    fake.alive.store(false, Ordering::Relaxed);
    // Planning saw the master alive; the install then needed a login.
    let ev = pump(&mut app, |_, ev| {
        ev.iter().any(|e| matches!(e, Event::OpenLogin { .. }))
    });
    assert_eq!(ev.len(), 1, "{ev:?}");
    fake.alive.store(true, Ordering::Relaxed);
    pump(&mut app, |a, _| {
        stage_is(a, |s| matches!(s, Stage::Failed { .. }))
    });
    assert_eq!(fake.connects.lock().unwrap().len(), 2);
    remote::handle_key(&mut app, &key(KeyCode::Esc));
    let ev = remote::take_events(&mut app);
    assert!(matches!(ev.as_slice(), [Event::CloseLogin]), "{ev:?}");
    assert!(app.remote_ui.connect.is_none());
}

// ---- progress (AC-R3, AC-R21) ------------------------------------------------------------------

#[test]
fn remote_connect_progress_esc_stops_the_install_before_the_master() {
    let fake = Fake::new(
        true,
        vec![Script::Steps(
            vec![
                Step::Probing,
                Step::Locating,
                Step::Downloading {
                    got: 50,
                    total: 100,
                },
                Step::Uploading {
                    sent: 30,
                    total: 100,
                },
            ],
            Box::new(Script::UntilCancelledHeld),
        )],
    );
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    let events = pump(&mut app, |a, _| {
        stage_is(
            a,
            |s| matches!(s, Stage::Progress(p) if p.upload == Some(30)),
        )
    });
    assert!(
        events.is_empty(),
        "a live master needs no login: {events:?}"
    );
    assert_eq!(
        fake.connects.lock().unwrap().as_slice(),
        &[(false, "~/.vr-ide-server".to_string())]
    );
    // Keys do nothing while it connects; a paste goes nowhere.
    assert!(remote::handle_key(&mut app, &key(KeyCode::Char('x'))));
    assert!(remote::handle_paste(&mut app, "pasted"));
    assert!(remote::busy(&app));

    remote::handle_key(&mut app, &key(KeyCode::Esc));
    assert!(stage_is(&app, |s| matches!(s, Stage::Cancelling(_))));
    // The install saw the flag but has not stopped yet: the master stays until it has.
    wait_for(|| fake.cancelled_seen.load(Ordering::Relaxed));
    for _ in 0..20 {
        remote::tick(&mut app, Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(stage_is(&app, |s| matches!(s, Stage::Cancelling(_))));
    assert_eq!(
        fake.closes.load(Ordering::Relaxed),
        0,
        "not closed while cancelling"
    );
    fake.release.store(true, Ordering::Relaxed);
    pump(&mut app, |a, _| a.remote_ui.connect.is_none());
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
    assert_eq!(
        notices(&app),
        vec!["SSH bob@h: connecting cancelled; the window is unchanged".to_string()]
    );
}

// ---- failures (AC-R4, SEC-R10) -------------------------------------------------------------------

#[test]
fn remote_connect_an_unsupported_system_is_named_and_esc_closes_the_master() {
    let fake = Fake::new(
        true,
        vec![Script::Err(ConnectError::Unsupported {
            os: "FreeBSD".into(),
            arch: "amd64".into(),
        })],
    );
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| {
        stage_is(a, |s| matches!(s, Stage::Failed { .. }))
    });
    // Enter does nothing without details.
    remote::handle_key(&mut app, &key(KeyCode::Enter));
    assert!(stage_is(&app, |s| matches!(
        s,
        Stage::Failed { open: false, .. }
    )));
    remote::handle_key(&mut app, &key(KeyCode::Esc));
    assert!(app.remote_ui.connect.is_none());
    assert!(notices(&app).is_empty(), "no notice is added");
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
}

#[test]
fn remote_connect_details_keep_the_newest_lines() {
    let long: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let d = clean_details(&long);
    assert_eq!(d.lines().count(), crate::remote::connect::DETAIL_LINES);
    assert!(d.ends_with("line 499"));
}

#[test]
fn remote_connect_a_failed_plan_says_why() {
    let fake = Fake::new(true, vec![]);
    *fake.plan_err.lock().unwrap() = Some(ConnectError::NoSsh);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| {
        stage_is(a, |s| matches!(s, Stage::Failed { .. }))
    });
    remote::handle_key(&mut app, &key(KeyCode::Esc));
    assert!(app.remote_ui.connect.is_none());
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fake.closes.load(Ordering::Relaxed), 0, "no link was made");
}

// ---- root (D36 Q7) and the hand-over (AC-R5) ------------------------------------------------------

#[test]
fn remote_connect_root_asks_first_and_enter_alone_cancels() {
    let fake = Fake::new(true, vec![Script::RootUnlessAllowed]);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "root@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| {
        stage_is(a, |s| matches!(s, Stage::Root(_)))
    });
    remote::handle_key(&mut app, &key(KeyCode::Enter));
    assert!(app.remote_ui.connect.is_none());
    assert_eq!(fake.connects.lock().unwrap().len(), 1, "no second install");
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
    assert_eq!(notices(&app).len(), 1);
}

#[test]
fn remote_connect_confirmed_root_installs_again_and_hands_over_a_root_helper() {
    let fake = Fake::new(
        true,
        vec![Script::RootUnlessAllowed, Script::RootUnlessAllowed],
    );
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "root@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| {
        stage_is(a, |s| matches!(s, Stage::Root(_)))
    });
    remote::handle_key(&mut app, &key(KeyCode::Left));
    remote::handle_key(&mut app, &key(KeyCode::Enter));
    let events = pump(&mut app, |a, _| a.remote_ui.connect.is_none());
    let allow: Vec<bool> = fake.connects.lock().unwrap().iter().map(|c| c.0).collect();
    assert_eq!(allow, vec![false, true]);
    let Some(Event::Connected(c)) = events.last() else {
        panic!("{events:?}");
    };
    assert!(c.root);
    assert_eq!(c.remote.info().uid, 0);
}

#[test]
fn remote_connect_hands_the_helper_and_the_recent_folders_to_the_window() {
    let fake = Fake::new(true, vec![Script::Ok]);
    let (mut app, _d) = app_with(&fake);
    let mut req = request(&fake, "bob@h", "~/.vr-ide-server");
    req.folders = vec![PathBuf::from("/srv/app"), PathBuf::from("/srv/lib")];
    assert!(remote::start(&mut app, req));
    let events = pump(&mut app, |a, _| a.remote_ui.connect.is_none());
    let [Event::Connected(c)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(c.target, "bob@h");
    assert_eq!(
        c.folders,
        vec![PathBuf::from("/srv/app"), PathBuf::from("/srv/lib")]
    );
    assert!(!c.root);
    assert_eq!(c.remote.info().home, Path::new("/home/bob"));
    assert_eq!(c.link.ep.target, vec![OsString::from("bob@h")]);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        fake.closes.load(Ordering::Relaxed),
        0,
        "the window owns the master now"
    );
    assert!(notices(&app).is_empty());
}

#[test]
fn remote_connect_closing_the_window_during_the_login_closes_the_tab_and_the_master() {
    let fake = Fake::new(false, vec![]);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    pump(&mut app, |a, _| stage_is(a, |s| matches!(s, Stage::Login)));
    remote::abort(&mut app);
    let ev = remote::take_events(&mut app);
    assert!(matches!(ev.as_slice(), [Event::CloseLogin]), "{ev:?}");
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
    assert!(!remote::busy(&app));
}

// ---- R28c review riders (R28d) ------------------------------------------------------------------

/// Esc while `ssh -G` still runs: the plan that finishes later closes what it made (its control
/// folder), since nobody is left to take it.
#[test]
fn remote_connect_esc_during_planning_closes_the_late_plan() {
    let fake = Fake::new(true, vec![]);
    fake.plan_hold.store(true, Ordering::Relaxed);
    let (mut app, _d) = app_with(&fake);
    assert!(remote::start(
        &mut app,
        request(&fake, "bob@h", "~/.vr-ide-server")
    ));
    wait_for(|| fake.plans.load(Ordering::Relaxed) == 1);
    remote::handle_key(&mut app, &key(KeyCode::Esc));
    assert!(app.remote_ui.connect.is_none());
    assert_eq!(fake.closes.load(Ordering::Relaxed), 0, "no link yet");
    fake.plan_hold.store(false, Ordering::Relaxed);
    wait_for(|| fake.closes.load(Ordering::Relaxed) == 1);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fake.closes.load(Ordering::Relaxed), 1);
    assert!(fake.connects.lock().unwrap().is_empty());
}
