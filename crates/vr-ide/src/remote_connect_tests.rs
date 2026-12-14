//! The test double of the ssh side of an SSH place and the harness the place tests share: a
//! [`Fake`] backend, a [`World`] with a fake server, and [`connect_to`], which plans and starts
//! a helper through the backend and hands it to the window ([`remote::start_handover`]), as a
//! finished connect does. Also the kept connect texts (AC-R4, SEC-R10), the `[remote]` settings
//! table, and what a new place leaves alone or brings into view. Every test name starts with
//! `remote_connect_`.
//!
//! No test runs ssh or touches `~/.ssh`: [`Fake`] stands in for vr-remote's bootstrap and
//! returns real `Remote`s from the in-process testkit helper, whose server paths resolve
//! beneath a temp folder.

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
use crate::commands::CmdArgs;
use crate::places::PlaceId;
use crate::remote;
use crate::remote::connect::{Backend, Connected, Link, PlanRequest, clean_details, error_text};

/// A fake of the ssh bootstrap with spies on every call.
pub(crate) struct Fake {
    pub(crate) plan_err: Mutex<Option<ConnectError>>,
    /// Whether `ssh -O check` answers.
    pub(crate) alive: AtomicBool,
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
    pub(crate) fn new(alive: bool) -> Arc<Fake> {
        Arc::new(Fake {
            plan_err: Mutex::new(None),
            alive: AtomicBool::new(alive),
            plans: AtomicUsize::new(0),
            closes: AtomicUsize::new(0),
            connects: Mutex::new(Vec::new()),
            prefix: Mutex::new(None),
            install: tempfile::tempdir().unwrap(),
            handles: Mutex::new(Vec::new()),
            state: crate::tmp_tests::short_dir(".tmp"),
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
            ep: SshEndpoint::new(
                PathBuf::from("/usr/bin/ssh"),
                req.words.clone(),
                req.path_env.clone(),
                req.env_remove.clone(),
                self.state.path().to_path_buf(),
            ),
            // By default the user's own ControlPath: no folder is made. The fake's own state
            // folder stands in for vr-ide's.
            cm: ControlMaster::plan(
                self.state.path(),
                None,
                !self.owned_cm.load(Ordering::Relaxed),
            )
            .unwrap(),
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
        Ok(self.remote(1000))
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

pub(crate) fn world(alive: bool) -> World {
    let fake = Fake::new(alive);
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

/// A connection whose master is gone (or whose background call was refused a login) is named
/// as an ended connection, a passing failure a reconnect handles: no login, no tab.
#[test]
fn remote_connect_a_gone_master_is_named_an_ended_connection() {
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Vi] {
        let ended = crate::i18n::t(lang, "rconnect.err_master_gone");
        for e in [ConnectError::AuthNeeded, ConnectError::MasterGone] {
            let text = error_text(lang, &e);
            assert_eq!(text, ended);
            assert_ne!(text, crate::i18n::t(lang, "rlife.st_login_short"));
            assert!(!text.contains("tab"), "{text}");
        }
    }
}

/// The start of a helper through the backend becomes a place of the window with the server
/// folder, and nothing else is opened for it but its server tab.
#[test]
fn remote_connect_a_started_helper_becomes_a_place() {
    let mut w = world(true);
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the place", |a| a.places.all().len() == 1);
    let s = &w.app.places.all()[0];
    assert_eq!(s.target, "bob@h");
    assert!(s.is_live());
    assert!(w.app.remote_ui.handover.is_none());
    let tabs: Vec<_> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    assert_eq!(tabs, vec![s.id()], "one server tab of the place, no login");
}

/// Every ConnectError has its own catalog text in both languages (D102).
#[test]
fn remote_connect_every_connect_error_has_a_catalog_text() {
    use crate::i18n::Lang;
    let all = [
        ConnectError::NoHelperBuild,
        ConnectError::HelperFileMismatch,
        ConnectError::PackageHelperMismatch,
        ConnectError::ExeReplaced,
        ConnectError::HelperFileChanged {
            path: PathBuf::from("/x/vr-server"),
        },
        ConnectError::DownloadOff,
        ConnectError::DownloadFailed { why: "w".into() },
        ConnectError::DownloadMismatch,
        ConnectError::NoCurl,
        ConnectError::StartGarbage {
            details: String::new(),
        },
        ConnectError::Proto { server: 9 },
        ConnectError::Timeout(Step::Probing),
        ConnectError::Ssh {
            code: Some(255),
            tail: String::new(),
        },
        ConnectError::Ssh {
            code: None,
            tail: String::new(),
        },
        ConnectError::Cancelled,
        ConnectError::BadInstallDir,
        ConnectError::NoSsh,
        ConnectError::LocalDir {
            dir: PathBuf::from("/s/cm"),
            why: "is a link",
        },
        ConnectError::ControlPathTooLong {
            dir: PathBuf::from("/s"),
        },
        ConnectError::Unsupported {
            os: "o".into(),
            arch: "a".into(),
        },
        ConnectError::NoExec { dir: "~/d".into() },
        ConnectError::BadDir {
            dir: "~/d".into(),
            why: "link",
        },
        ConnectError::NoParent { dir: "~/d".into() },
        ConnectError::InstallIdRefused { dir: "~/d".into() },
        ConnectError::NotWritable { dir: "~/d".into() },
        ConnectError::NoSpace { dir: "~/d".into() },
        ConnectError::NoHasher,
        ConnectError::HashMismatch,
        ConnectError::AuthNeeded,
        ConnectError::MasterGone,
        ConnectError::RootRefused,
        ConnectError::Elevated,
    ];
    for e in &all {
        let en = error_text(Lang::En, e);
        let vi = error_text(Lang::Vi, e);
        assert!(!en.is_empty() && !en.contains('{'), "{e:?}: {en}");
        assert!(!vi.contains('{'), "{e:?}: {vi}");
        assert_ne!(en, vi, "{e:?} has a Vietnamese text");
    }
}

/// A window left open across an upgrade is told to restart, not to reinstall (PK4); a broken
/// install keeps reinstall advice that names how vr-ide was installed.
#[test]
fn remote_connect_helper_mismatch_texts_say_restart_or_how_to_reinstall() {
    use crate::i18n::Lang;
    let restart_en = error_text(Lang::En, &ConnectError::ExeReplaced);
    assert!(restart_en.contains("restart vr-ide"), "{restart_en}");
    assert!(restart_en.contains("/reload"), "{restart_en}");
    assert!(!restart_en.contains("install"), "{restart_en}");
    let restart_vi = error_text(Lang::Vi, &ConnectError::ExeReplaced);
    assert!(restart_vi.contains("khởi động lại vr-ide"), "{restart_vi}");
    assert!(!restart_vi.contains("install"), "{restart_vi}");
    for lang in [Lang::En, Lang::Vi] {
        let package = error_text(lang, &ConnectError::PackageHelperMismatch);
        assert!(
            package.contains("sudo apt install --reinstall vr-ide"),
            "{package}"
        );
        assert!(!package.contains("scripts/install.sh"), "{package}");
        let script = error_text(lang, &ConnectError::HelperFileMismatch);
        assert!(script.contains("scripts/install.sh"), "{script}");
    }
}

#[test]
fn remote_connect_saving_a_valid_remote_table_applies_it() {
    let (d, _p, mut app, _) = crate::app_tests::app_with_file("one\n");
    let cfg = d.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    let file = cfg.join("settings.toml");
    std::fs::write(&file, "").unwrap();
    app.config_dir = Some(cfg.clone());
    app.open_path(&file).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    crate::app_tests::press(&mut app, "ctrl+a");
    app.handle_paste("[remote]\ninstall_dir = \"~/tools/vr\"\nhelper_download = false\n");
    crate::app_tests::press(&mut app, "ctrl+s");
    assert_eq!(
        app.settings.remote.install_dir,
        "~/tools/vr",
        "{:?}",
        notices(&app)
    );
    assert!(!app.settings.remote.helper_download);
    assert!(
        notices(&app).iter().any(|n| n.contains("remote")),
        "{:?}",
        notices(&app)
    );
    // A bad value keeps the old table and says why (vr-config's per-key check).
    crate::app_tests::press(&mut app, "ctrl+a");
    app.handle_paste("[remote]\ninstall_dir = \"/tmp/x\"\n");
    crate::app_tests::press(&mut app, "ctrl+s");
    assert_eq!(app.settings.remote.install_dir, "~/tools/vr");
}

// ---- the local side stays through a connect (S10a, AC-R2, SEC-R24) ---------------------------

/// A modified local file asks nothing when a place is added: the window stays local and the
/// edit is kept.
#[test]
fn remote_connect_an_unsaved_local_file_asks_nothing_and_stays() {
    let mut w = world(true);
    let local = w._dir.path().join("a.txt");
    std::fs::write(&local, "x\n").unwrap();
    w.app.open_path(&local).unwrap();
    crate::app_tests::ctrl_i(&mut w.app);
    w.app.handle_paste("edit ");
    assert!(w.app.active_doc().unwrap().is_modified());
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(w.app.dialog.is_none(), "no unsaved question");
    assert!(w.app.docs[0].is_modified(), "the edit is kept");
    assert_eq!(w.fake.closes.load(Ordering::Relaxed), 0);
    remote::shutdown(&mut w.app);
}

/// A running local terminal stays when a place is added (no sessions question); the window's
/// folders are unchanged and the place's server tab is added beside the local one.
#[test]
fn remote_connect_a_local_terminal_stays_through_the_connect() {
    let mut w = world(true);
    w.app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    crate::commands::terminal::new_terminal(&mut w.app);
    assert_eq!(w.app.terminal.tabs.len(), 1);
    let roots = w.app.workspace.paths();
    connect_to(&mut w.app, "bob@h").unwrap();
    run_until(&mut w.app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(w.app.dialog.is_none(), "no sessions question");
    assert_eq!(w.app.workspace.paths(), roots, "no server path taken");
    let places: Vec<PlaceId> = w.app.terminal.tabs.iter().map(|t| t.place()).collect();
    let id = w.app.places.all()[0].id();
    assert_eq!(places, vec![PlaceId::LOCAL, id]);
    assert!(w.app.terminal.tabs[0].running(), "the local shell runs on");
    remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

// ---- the new place in view (BUG-SSHSEC: AC-1, AC-4) -----------------------------------------

/// The text of the explorer column of the whole window drawn at `w`×`h` (the component the
/// screen renders, not the explorer's rows): empty when the explorer is not shown.
fn explorer_column(app: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| crate::ui::render(f, app)).unwrap();
    let area = app.layout.explorer;
    let buf = term.backend().buffer();
    (area.y..area.y + area.height)
        .map(|y| {
            (area.x..area.x + area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

/// A finished connect to `target` handed to the window, run until its place is there and the
/// handover is over.
fn connect_and_open(app: &mut App, target: &str) {
    connect_to(app, target).unwrap();
    run_until(app, "the SSH place", |a| !a.places.all().is_empty());
    assert!(
        !remote::busy(app),
        "the handover is over: {:?}",
        notices(app)
    );
}

/// The SSH section's view as the owner of the saved connections will set it: one connection named
/// `name` whose place is the live `id`, then the handover's reveal runs again over it (no owner
/// feeds the view yet, so the reveal at the handover found no connection row).
fn show_connection(app: &mut App, id: crate::places::PlaceId, name: &str) {
    use crate::commands::explorer_ssh::{SshConn, SshView};
    use crate::ssh_conn::model::{ConnId, ConnState};
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns: vec![SshConn {
            id: ConnId([1; 16]),
            name: name.to_string(),
            user: None,
            host: String::new(),
            state: ConnState::Connected { place: id },
            place: Some(id),
        }],
    }));
    crate::commands::explorer::reveal_section(app, id);
}

/// BUG-SSHSEC (AC-1, AC-4): a window whose own tree is taller than the explorer gains the place
/// of `user@host`; the new connection row `bob@h` with its folder is in view right after the
/// connect (not below the local rows), and the place's server tab keeps the keys.
#[test]
fn remote_connect_the_new_section_is_in_view_below_a_long_local_tree() {
    let mut w = world(true);
    let local_root = w._dir.path().canonicalize().unwrap();
    for i in 0..60 {
        std::fs::write(local_root.join(format!("file{i:02}.txt")), "x\n").unwrap();
    }
    assert!(w.app.run_command("explorer.focus", CmdArgs::None));
    assert!(w.app.explorer.visible);
    let before = explorer_column(&mut w.app, 100, 30);
    assert!(before.contains("file00.txt"), "{before}");
    connect_and_open(&mut w.app, "bob@h");
    let id = w.app.places.all()[0].id();
    show_connection(&mut w.app, id, "bob@h");
    let shown = explorer_column(&mut w.app, 100, 30);
    assert!(
        shown.contains("bob@h"),
        "the connection row shows:\n{shown}"
    );
    assert!(shown.contains("src"), "with the folder:\n{shown}");
    assert_eq!(
        w.app.terminal.active_tab().map(|t| t.place()),
        Some(id),
        "the place's server tab keeps the keys"
    );
    remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

/// BUG-SSHSEC (AC-1): a window without a folder (the welcome screen, explorer hidden) gains the
/// place of `user@host`; the explorer comes up with the new connection row `user@host` and its
/// folder.
#[test]
fn remote_connect_a_window_without_a_folder_shows_the_new_section() {
    let mut w = world(true);
    let mut app = crate::app_tests::empty_app();
    app.remote_ui.backend = w.fake.clone();
    w.app = app;
    assert!(!w.app.explorer.visible);
    assert_eq!(
        explorer_column(&mut w.app, 100, 30),
        "",
        "no explorer before"
    );
    connect_and_open(&mut w.app, "dev@192.0.2.10");
    let id = w.app.places.all()[0].id();
    show_connection(&mut w.app, id, "dev@192.0.2.10");
    let shown = explorer_column(&mut w.app, 100, 30);
    assert!(
        shown.contains("dev@192.0.2.10"),
        "the connection row shows:\n{shown}"
    );
    assert!(shown.contains("src"), "with the folder:\n{shown}");
    assert_eq!(w.app.places.all()[0].target, "dev@192.0.2.10");
    remote::shutdown(&mut w.app);
    crate::commands::terminal::shutdown(&mut w.app);
}

/// A refused control socket path names the remedy (XDG_RUNTIME_DIR or a shorter state folder)
/// in both languages.
#[test]
fn remote_connect_control_path_too_long_names_the_remedy() {
    use crate::i18n::Lang;
    let e = ConnectError::ControlPathTooLong {
        dir: PathBuf::from("/s/state"),
    };
    for lang in [Lang::En, Lang::Vi] {
        let text = error_text(lang, &e);
        assert!(text.contains("XDG_RUNTIME_DIR"), "{text}");
        assert!(text.contains("/s/state"), "{text}");
        assert!(!text.contains('{'), "{text}");
    }
    assert_ne!(error_text(Lang::En, &e), error_text(Lang::Vi, &e));
}
