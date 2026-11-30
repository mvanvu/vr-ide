//! R27: the git views of an SSH workspace come from the server (AC-R12, SEC-R10). Branch,
//! ahead/behind, gutter marks and blame are read through the window's `GitExec` (the helper's
//! `GitRun`), `.git` is watched through the window's `WatchSet`, a host without git gives one
//! notice, and server text is sanitized before it is drawn. Every test name starts with
//! `remote_git_`, except `git_scopes_to_active_place`, the name plan ssh-ws §6 gives the
//! AC-S2 test of row S6 (one git per place).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::{DiskState, DocError, Document, FsEvent, OwnWrites, Saved, WatchError};
use vr_fs::ops::{BatchResult, FsOpError};
use vr_fs::{Node, PlaceKind, SaveHow, Seen, WatchSet, WorkspaceFs};
use vr_git::{GitError, GitExec, Limits, Output, PathProbe};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;

use crate::app::{App, NoticeLevel};
use crate::app_tests::test_app;
use crate::git_tests::{Fixture, wait, wait_marks};
use crate::place::RemotePlace;
use crate::places::{Live, SshState, SshWorkspace};
use crate::workspace::Workspace;
use vr_core::place::{At, PlaceId};
use vr_fs::PlaceFs;

/// Counts what reaches the exec, then hands it on.
struct Spy {
    inner: Arc<dyn GitExec>,
    runs: Arc<AtomicUsize>,
}

impl GitExec for Spy {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.inner.run(cwd, args, stdin, lim)
    }
    fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> Option<PathBuf> {
        self.inner.canonicalize(p)
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

/// A host without git: every run answers what vr-remote maps the helper's `NoGit` to.
struct NoGit {
    runs: Arc<AtomicUsize>,
}

impl GitExec for NoGit {
    fn run(&self, _: &Path, _: &[&OsStr], _: Option<&[u8]>, _: &Limits) -> vr_git::Result<Output> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Err(GitError::GitNotFound)
    }
    fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        paths
            .iter()
            .map(|p| {
                let m = std::fs::metadata(p).ok()?;
                Some(PathProbe {
                    is_dir: m.is_dir(),
                    len: m.len(),
                    mtime_ns: 0,
                    head: None,
                    ino: 0,
                })
            })
            .collect()
    }
    fn canonicalize(&self, p: &Path) -> Option<PathBuf> {
        p.canonicalize().ok()
    }
    fn shutdown(&self) {}
}

/// The window's remote file system; counts the watches asked for under a `.git` folder, so a
/// test tells a watch through the window's `WatchSet` from a local one on the same path.
struct Counted {
    inner: RemoteFs,
    git_watches: Arc<AtomicUsize>,
}

impl WorkspaceFs for Counted {
    fn kind(&self) -> PlaceKind {
        self.inner.kind()
    }
    fn open_doc(&self, path: &Path, max: u64, outside: bool) -> Result<Document, DocError> {
        self.inner.open_doc(path, max, outside)
    }
    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
        self.inner.save_doc(doc, how)
    }
    fn seen(&self, path: &Path) -> Result<Seen, DocError> {
        self.inner.seen(path)
    }
    fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError> {
        self.inner.reload_doc(doc)
    }
    fn check_doc(&self, doc: &mut Document) -> DiskState {
        self.inner.check_doc(doc)
    }
    fn children(&self, root: &Path, dir: &Path, h: bool, i: bool) -> io::Result<Vec<Node>> {
        self.inner.children(root, dir, h, i)
    }
    fn is_dir(&self, p: &Path) -> bool {
        self.inner.is_dir(p)
    }
    fn create_file(&self, p: &Path) -> Result<(), FsOpError> {
        self.inner.create_file(p)
    }
    fn create_dir(&self, p: &Path) -> Result<(), FsOpError> {
        self.inner.create_dir(p)
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        self.inner.rename(from, to)
    }
    fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        self.inner.copy(from, to)
    }
    fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError> {
        self.inner.move_to(from, dest_dir)
    }
    fn delete(&self, paths: &[PathBuf]) -> BatchResult {
        self.inner.delete(paths)
    }
    fn watcher(&self, tx: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError> {
        Ok(Box::new(CountedSet {
            inner: self.inner.watcher(tx)?,
            git_watches: self.git_watches.clone(),
        }))
    }
}

struct CountedSet {
    inner: Box<dyn WatchSet>,
    git_watches: Arc<AtomicUsize>,
}

impl CountedSet {
    fn count(&self, p: &Path) {
        if p.components().any(|c| c.as_os_str() == ".git") {
            self.git_watches.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl WatchSet for CountedSet {
    fn watch(&mut self, p: &Path) -> Result<(), WatchError> {
        self.count(p);
        self.inner.watch(p)
    }
    fn unwatch(&mut self, p: &Path) {
        self.inner.unwatch(p)
    }
    fn watch_dir(&mut self, dir: &Path) -> Result<(), WatchError> {
        self.count(dir);
        self.inner.watch_dir(dir)
    }
    fn unwatch_dir(&mut self, dir: &Path) {
        self.inner.unwatch_dir(dir)
    }
    fn watch_dirs(&mut self, dirs: &[PathBuf]) -> Vec<(PathBuf, WatchError)> {
        for d in dirs {
            self.count(d);
        }
        self.inner.watch_dirs(dirs)
    }
    fn unwatch_dirs(&mut self, dirs: &[PathBuf]) {
        self.inner.unwatch_dirs(dirs)
    }
    fn own_writes(&self) -> OwnWrites {
        self.inner.own_writes()
    }
}

/// The in-process helper; it must outlive the window's use of the link.
struct Server {
    _install: tempfile::TempDir,
    _handle: vr_remote::testkit::ServerHandle,
    remote: Remote,
}

/// A local window on `ws` (not started) and a connected helper with `ws`'s roots open.
fn window(ws: Workspace) -> (App, Server) {
    let (mut app, _) = test_app(&ws.primary().unwrap().path.clone());
    app.workspace = ws;
    app.roots_changed();
    app.git.debounce = Duration::ZERO;
    app.git.rest = Duration::ZERO;
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = vr_remote::testkit::remote(install.path());
    (
        app,
        Server {
            _install: install,
            _handle: handle,
            remote,
        },
    )
}

/// Turns `app` remote on `server`, with git run through `exec` (one fresh exec per call).
fn go_remote(
    app: &mut App,
    server: &Server,
    exec: impl Fn() -> Arc<dyn GitExec> + Send + Sync + 'static,
) -> Arc<AtomicUsize> {
    let fs = RemoteFs::new(server.remote.clone());
    for p in app.workspace.paths() {
        fs.open_root(&p).expect("the helper opens the root");
    }
    let git_watches = Arc::new(AtomicUsize::new(0));
    let fs: Arc<dyn WorkspaceFs> = Arc::new(Counted {
        inner: fs,
        git_watches: git_watches.clone(),
    });
    app.git.test_exec = Some(Arc::new(exec));
    app.become_remote(RemotePlace::new(server.remote.clone(), fs))
        .expect("a local window turns remote");
    git_watches
}

/// The server's own exec behind a spy: `runs` counts the git commands sent to the helper.
fn server_exec(
    server: &Server,
    runs: &Arc<AtomicUsize>,
) -> impl Fn() -> Arc<dyn GitExec> + Send + Sync + use<> {
    let (remote, runs) = (server.remote.clone(), runs.clone());
    move || -> Arc<dyn GitExec> {
        Arc::new(Spy {
            inner: remote.git_exec(),
            runs: runs.clone(),
        })
    }
}

/// A remote window on `root`, git started through the helper.
/// Also returns the git commands sent to the helper and the `.git` watches asked of the
/// window's file system.
fn remote_single(root: &Path) -> (App, Server, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let (mut app, server) = window(Workspace::single(root.to_path_buf()));
    let runs = Arc::new(AtomicUsize::new(0));
    let watches = go_remote(&mut app, &server, server_exec(&server, &runs));
    app.start_git();
    (app, server, runs, watches)
}

fn status_text(app: &App) -> String {
    crate::git::status_label(app).map_or_else(String::new, |l| l.full)
}

fn warnings(app: &App) -> Vec<String> {
    app.notices
        .iter()
        .filter(|n| n.level != NoticeLevel::Info)
        .map(|n| n.text.clone())
        .collect()
}

// ---- AC-R12: the server's state ------------------------------------------------------------

#[test]
fn remote_git_branch_and_ahead_behind_come_from_the_server_and_follow_its_git_folder() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "1\n", "c1");
    f.git(&["branch", "up"]);
    f.git(&["branch", "--set-upstream-to=up"]);
    f.commit("a.txt", "2\n", "c2");
    f.commit("a.txt", "3\n", "c3");
    f.git(&["checkout", "-q", "up"]);
    f.commit("b.txt", "b\n", "c4");
    f.git(&["checkout", "-q", "main"]);
    let (mut app, _server, runs, watches) = remote_single(&f.dir);
    app.open_path(&p).unwrap();
    wait(&mut app, "branch", |a| status_text(a) == "main ↑2 ↓1");
    assert!(
        runs.load(Ordering::SeqCst) > 0,
        "git ran through the helper"
    );
    assert!(
        watches.load(Ordering::SeqCst) >= 2,
        "the git folder and refs are watched through the window's WatchSet"
    );
    assert_eq!(app.git.repo_count(), 1);

    // A commit and a branch made on the server: only the `.git` watch through the window's
    // WatchSet tells the window (nothing in the editor changed).
    f.git(&["commit", "-q", "--allow-empty", "-m", "c5"]);
    wait(&mut app, "ahead 3", |a| status_text(a) == "main ↑3 ↓1");
    f.git(&["checkout", "-q", "-b", "feature"]);
    wait(&mut app, "new branch", |a| status_text(a) == "feature");
    assert!(warnings(&app).is_empty(), "{:?}", warnings(&app));
}

#[test]
fn remote_git_gutter_and_blame_come_from_the_server() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "alpha\nbeta\n", "Add alpha");
    let when = f.last_time();
    let (mut app, _server, runs, _) = remote_single(&f.dir);
    app.git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    app.open_path(&p).unwrap();
    assert_eq!(wait_marks(&mut app), vec![]);
    wait(&mut app, "inline blame", |a| {
        crate::git::inline_text(a).is_some()
    });
    assert_eq!(
        crate::git::inline_text(&app).as_deref(),
        Some("Ann Author, 2 days ago • Add alpha")
    );
    // An edit: the server diffs the unsaved text against its index.
    crate::app_tests::ctrl_i(&mut app);
    for c in "x".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let marks = wait_marks(&mut app);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert!(runs.load(Ordering::SeqCst) > 0);
}

#[test]
fn remote_git_local_repos_go_when_the_window_turns_remote() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    let (mut app, server) = window(Workspace::single(f.dir.clone()));
    app.git.options = f.options();
    app.start_git();
    wait(&mut app, "local branch", |a| status_text(a) == "main");
    let runs = Arc::new(AtomicUsize::new(0));
    go_remote(&mut app, &server, server_exec(&server, &runs));
    f.git(&["checkout", "-q", "-b", "on-server"]);
    wait(&mut app, "server branch", |a| status_text(a) == "on-server");
    assert!(
        runs.load(Ordering::SeqCst) > 0,
        "found again through the helper"
    );
    assert_eq!(app.git.repo_count(), 1, "the local repo was dropped");
}

// ---- AC-R12: no git on the host ------------------------------------------------------------

#[test]
fn remote_git_without_git_on_the_host_gives_one_notice_and_the_rest_works() {
    let a = Fixture::new();
    let pa = a.commit("a.txt", "a\n", "a1");
    let b = Fixture::new();
    b.commit("b.txt", "b\n", "b1");
    let (ws, refused) = Workspace::from_paths(&[a.dir.clone(), b.dir.clone()]).unwrap();
    assert!(refused.is_empty());
    let (mut app, server) = window(ws);
    let runs = Arc::new(AtomicUsize::new(0));
    let r = runs.clone();
    go_remote(&mut app, &server, move || -> Arc<dyn GitExec> {
        Arc::new(NoGit { runs: r.clone() })
    });
    app.start_git();
    wait(&mut app, "discovery", |x| !x.git.discovering());
    let t = Instant::now();
    for i in 0..5 {
        app.tick(t + Duration::from_millis(400 * i));
    }
    assert!(runs.load(Ordering::SeqCst) >= 2, "each root asked the host");
    let host = crate::ui::safe_text::sanitize(&server.remote.info().host);
    assert_eq!(
        warnings(&app),
        vec![crate::git::no_git_notice(crate::i18n::Lang::En, &host)],
        "one notice for the window, not one per root"
    );
    assert!(warnings(&app)[0].contains(&host));
    // Everything else works: the file opens and edits, nothing git is drawn.
    app.open_path(&pa).unwrap();
    assert_eq!(app.active_doc().unwrap().path.as_deref(), Some(&*pa));
    assert_eq!(crate::git::status_label(&app), None);
    assert_eq!(app.git.marks_for(&pa), None);
    assert_eq!(app.git.repo_count(), 0);
    // A root added later does not repeat it.
    let c = Fixture::new();
    app.workspace.add(&c.dir).unwrap();
    crate::git::roots_changed(&mut app);
    wait(&mut app, "discovery", |x| !x.git.discovering());
    app.tick(Instant::now());
    assert_eq!(warnings(&app).len(), 1, "{:?}", warnings(&app));
}

#[test]
fn remote_git_no_git_notice_is_translated() {
    let en = crate::git::no_git_notice(crate::i18n::Lang::En, "box");
    let vi = crate::git::no_git_notice(crate::i18n::Lang::Vi, "box");
    assert!(en.contains("box") && vi.contains("box"), "{en} / {vi}");
    assert_ne!(en, vi);
}

// ---- SEC-R10: server text --------------------------------------------------------------------

#[test]
fn remote_git_hostile_server_text_is_drawn_in_safe_forms() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    // git refuses ASCII controls in ref names but takes C1 and BIDI ones.
    f.git(&["checkout", "-q", "-b", "fix\u{9b}\u{202e}gnp.exe"]);
    let (mut app, _server, _runs, _) = remote_single(&f.dir);
    wait(&mut app, "branch", |a| status_text(a).starts_with("fix"));
    let text = status_text(&app);
    assert!(text.contains("<U+202E>"), "{text}");
    assert!(
        !text.chars().any(crate::ui::safe_text::is_unsafe_char),
        "{text:?}"
    );
    // The host name in the no-git notice is server text too.
    let notice = crate::git::no_git_notice(crate::i18n::Lang::En, "evil\x1b[2J\u{202e}\u{2028}box");
    assert!(
        !notice.chars().any(crate::ui::safe_text::is_unsafe_char),
        "{notice:?}"
    );
    assert!(
        notice.contains("^[[2J") && notice.contains("<U+202E>"),
        "{notice}"
    );
    let long = "h".repeat(500);
    assert!(
        crate::git::no_git_notice(crate::i18n::Lang::En, &long)
            .chars()
            .count()
            < 200,
        "the host name is cut"
    );
}

#[test]
fn remote_git_parent_repo_label_is_relative_to_the_server_home() {
    let home = Path::new("/home/srv-user");
    assert_eq!(
        crate::git::home_relative_to(Path::new("/home/srv-user/code/repo"), Some(home)),
        "~/code/repo"
    );
    assert_eq!(
        crate::git::home_relative_to(Path::new("/opt/x\u{202e}y"), Some(home)),
        "/opt/x<U+202E>y"
    );
}

/// The label is relative to the server's home, not this machine's `HOME`: the test helper is
/// given the fixture's parent folder as its home, so the repo reads `~/repo`; with the local
/// `HOME` the path would be left whole.
#[test]
fn remote_git_parent_repo_label_uses_the_server_home_not_the_local_one() {
    let f = Fixture::new();
    f.commit("sub/a.txt", "1\n", "c1");
    let root = f.dir.join("sub");
    let (mut app, _) = test_app(&root);
    app.workspace = Workspace::single(root.clone());
    app.roots_changed();
    app.git.debounce = Duration::ZERO;
    app.git.rest = Duration::ZERO;
    let install = tempfile::tempdir().unwrap();
    let home = f.base.clone();
    let (remote, _handle) = vr_remote::testkit::remote_with_info(
        install.path(),
        None,
        vr_remote::testkit::session_options(),
        move |info| info.home = home,
    );
    assert_ne!(
        Some(remote.info().home.clone()),
        std::env::var_os("HOME").map(PathBuf::from),
        "the server home is not the local HOME"
    );
    let server = Server {
        _install: install,
        _handle,
        remote,
    };
    let runs = Arc::new(AtomicUsize::new(0));
    go_remote(&mut app, &server, server_exec(&server, &runs));
    app.start_git();
    app.open_path(&root.join("a.txt")).unwrap();
    wait(&mut app, "parent label", |a| {
        status_text(a).contains("parent repo")
    });
    let label = crate::git::status_label(&app).unwrap();
    assert!(
        label.full.ends_with("parent repo: ~/repo"),
        "{}",
        label.full
    );
}

/// A helper that reports no git in its handshake gives the notice once, with no discovery
/// that failed to find git behind it.
#[test]
fn remote_git_hello_without_git_gives_the_no_git_notice_once() {
    let f = Fixture::new();
    f.commit("a.txt", "a\n", "a1");
    let (mut app, _) = test_app(&f.dir);
    app.workspace = Workspace::single(f.dir.clone());
    app.roots_changed();
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote_with_info(
        install.path(),
        None,
        vr_remote::testkit::session_options(),
        |info| info.git = None,
    );
    let server = Server {
        _install: install,
        _handle,
        remote,
    };
    let runs = Arc::new(AtomicUsize::new(0));
    go_remote(&mut app, &server, server_exec(&server, &runs));
    app.start_git();
    wait(&mut app, "discovery", |x| !x.git.discovering());
    let t = Instant::now();
    for i in 0..5 {
        app.tick(t + Duration::from_millis(400 * i));
    }
    let host = crate::ui::safe_text::sanitize(&server.remote.info().host);
    assert_eq!(
        warnings(&app),
        vec![crate::git::no_git_notice(crate::i18n::Lang::En, &host)]
    );
}

/// The author and the subject of a blamed commit come from the server's git history.
#[test]
fn remote_git_hostile_blame_author_and_summary_are_drawn_sanitized() {
    let f = Fixture::new();
    let p = f.write("a.txt", "alpha\n");
    f.git(&["add", "--", "a.txt"]);
    f.git_as(
        &f.dir,
        "A\u{202e}B",
        &["commit", "-q", "--cleanup=verbatim", "-m", "Fix\x1b[2Jme"],
    );
    let when = f.last_time();
    let (mut app, _server, _runs, _) = remote_single(&f.dir);
    app.git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    app.open_path(&p).unwrap();
    wait(&mut app, "inline blame", |a| {
        crate::git::inline_text(a).is_some()
    });
    let text = crate::git::inline_text(&app).unwrap();
    assert!(
        !text.chars().any(crate::ui::safe_text::is_unsafe_char),
        "{text:?}"
    );
    assert!(text.contains("<U+202E>"), "{text}");
    assert!(text.contains("^[[2J"), "{text}");
}

// ---- AC-S2, SEC-S1, SEC-S2: one git per place (plan ssh-ws §1, row S6) ---------------------

/// Counts the calls that end an exec (the place's git shutting its runners down).
struct Ends {
    inner: Arc<dyn GitExec>,
    ends: Arc<AtomicUsize>,
}

impl GitExec for Ends {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        self.inner.run(cwd, args, stdin, lim)
    }
    fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> Option<PathBuf> {
        self.inner.canonicalize(p)
    }
    fn shutdown(&self) {
        self.ends.fetch_add(1, Ordering::SeqCst);
        self.inner.shutdown();
    }
}

/// An SSH place of the window beside LOCAL (not the old single-place remote window) on
/// `server`, with `root` as its one folder; its git runs through `exec` and the place is live
/// only when `live`.
fn add_place(
    app: &mut App,
    server: &Server,
    root: &Path,
    live: bool,
    exec: impl Fn() -> Arc<dyn GitExec> + Send + Sync + 'static,
) -> PlaceId {
    let id = app.places.reserve_id();
    let info = server.remote.info().clone();
    let state = if live {
        let fs = RemoteFs::new(server.remote.clone());
        fs.open_root(root).expect("the helper opens the root");
        let fs = PlaceFs::remote(id, Arc::new(fs)).expect("a server file system");
        SshState::Live(Box::new(Live {
            remote: server.remote.clone(),
            fs,
            server: None,
            link: None,
            life: None,
        }))
    } else {
        SshState::Disconnected { gave_up: false }
    };
    let mut ws = SshWorkspace::new(id, "bob@devbox", info.host, info.install_id, state);
    ws.ws.add_checked(root.to_path_buf()).unwrap();
    ws.git.test_exec = Some(Arc::new(exec));
    app.places.insert(ws).expect("a reserved id")
}

/// Opens the server file `path` of place `id` through the place's own file system in a new,
/// active tab of that place.
fn open_in_place(app: &mut App, id: PlaceId, path: &Path) {
    let fs = app.places.fs(id).expect("a live place");
    let doc = fs
        .open_doc(&At::new(id, path), app.settings.max_highlight_bytes, false)
        .expect("the server file opens");
    app.add_doc(doc, path);
    let i = app.active;
    app.views[i].place = id;
}

/// AC-S2: LOCAL keeps `App.git`, an SSH place has a git of its own bound to its link, and
/// what git shows (status bar, gutter marks, blame column) follows the active place. The
/// marks and the branch of one place are never looked up under another place's key, and
/// the place's git goes with the place.
#[test]
fn git_scopes_to_active_place() {
    let local = Fixture::new();
    let pl = local.commit("l.txt", "local\n", "l1");
    let srv = Fixture::new();
    let ps = srv.commit("s.txt", "one\ntwo\n", "s1");
    srv.git(&["checkout", "-q", "-b", "on-server"]);
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    app.open_path(&pl).unwrap();
    wait(&mut app, "the local branch", |a| status_text(a) == "main");

    let (runs, ends) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let spy = server_exec(&server, &runs);
    let e = ends.clone();
    let id = add_place(
        &mut app,
        &server,
        &srv.dir,
        true,
        move || -> Arc<dyn GitExec> {
            Arc::new(Ends {
                inner: spy(),
                ends: e.clone(),
            })
        },
    );
    let srv_root = At::new(id, srv.dir.clone());
    wait(&mut app, "the place's repo", |a| {
        crate::git::branch_at(a, &srv_root).as_deref() == Some("on-server")
    });
    assert!(
        runs.load(Ordering::SeqCst) > 0,
        "found through the place's helper"
    );
    assert_eq!(
        app.git.repo_count(),
        1,
        "LOCAL's git holds only the local repo"
    );
    let as_local = At::new(PlaceId::LOCAL, srv.dir.clone());
    assert_eq!(crate::git::branch_at(&app, &as_local), None);
    assert_eq!(
        status_text(&app),
        "main",
        "a LOCAL document is still active"
    );

    // A document of the place active: its branch, its marks, its blame.
    open_in_place(&mut app, id, &ps);
    assert_eq!(app.active_place(), id);
    wait(&mut app, "the server branch", |a| {
        status_text(a) == "on-server"
    });
    let local_asked = app.git.requests_sent();
    crate::app_tests::ctrl_i(&mut app);
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    let on_srv = At::new(id, ps.clone());
    wait(&mut app, "the server marks", |a| {
        crate::git::shown_marks_at(a, &on_srv).is_some_and(|m| m.len() == 1)
    });
    let same_path_local = At::new(PlaceId::LOCAL, ps.clone());
    assert_eq!(crate::git::shown_marks_at(&app, &same_path_local), None);
    assert_eq!(
        app.git.requests_sent(),
        local_asked,
        "LOCAL's git was asked nothing about a server file"
    );
    crate::git::toggle_annotations(&mut app);
    wait(
        &mut app,
        "the server blame column",
        crate::git::annotations_ready,
    );
    assert!(crate::git::blame_width(&app, 120, 4) > 0);

    // Back on the LOCAL tab: LOCAL's views again.
    app.set_active(0);
    wait(&mut app, "the local branch again", |a| {
        status_text(a) == "main"
    });
    assert_eq!(app.active_place(), PlaceId::LOCAL);

    // The place goes: its git, workers and answers go with it.
    let before = ends.load(Ordering::SeqCst);
    drop(app.places.remove(id));
    assert!(
        ends.load(Ordering::SeqCst) > before,
        "the place's git was shut down"
    );
    app.tick(Instant::now());
    assert_eq!(crate::git::branch_at(&app, &srv_root), None);
    assert_eq!(crate::git::shown_marks_at(&app, &on_srv), None);
    assert_eq!(status_text(&app), "main");
}

/// SEC-S1: an SSH place without a link has no git at all, even when its folder's path is a
/// repo on this disk: nothing runs locally in its name, and nothing is shown for it.
#[test]
fn remote_git_place_without_a_link_runs_no_git_on_this_disk() {
    let decoy = Fixture::new();
    decoy.commit("a.txt", "a\n", "c1");
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    wait(&mut app, "the local branch", |a| status_text(a) == "main");
    let runs = Arc::new(AtomicUsize::new(0));
    let id = add_place(
        &mut app,
        &server,
        &decoy.dir,
        false,
        server_exec(&server, &runs),
    );
    let t = Instant::now();
    for i in 0..5 {
        app.tick(t + Duration::from_millis(100 * i));
    }
    assert!(!crate::git::place_bound(&app, id));
    assert_eq!(
        crate::git::branch_at(&app, &At::new(id, decoy.dir.clone())),
        None
    );
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert_eq!(
        app.git.repo_count(),
        1,
        "LOCAL's git did not take the place's folder"
    );
    // A git of an SSH place that has no server binding refuses to start a discovery: the
    // only git that runs local commands is LOCAL's.
    assert!(crate::git::discovery_starts(PlaceId::LOCAL, &decoy.dir));
    assert!(!crate::git::discovery_starts(id, &decoy.dir));
}

/// A place's link replaced by a new one between two ticks (a reconnect that is never seen
/// disconnected): code binds the place's git again to the new link; the old binding's
/// workers end and nothing more goes through the old link.
#[test]
fn remote_git_place_rebinds_when_its_link_is_replaced() {
    let srv = Fixture::new();
    srv.commit("s.txt", "one\n", "s1");
    srv.git(&["checkout", "-q", "-b", "on-server"]);
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    let (runs, ends) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let spy = server_exec(&server, &runs);
    let e = ends.clone();
    let id = add_place(
        &mut app,
        &server,
        &srv.dir,
        true,
        move || -> Arc<dyn GitExec> {
            Arc::new(Ends {
                inner: spy(),
                ends: e.clone(),
            })
        },
    );
    let root = At::new(id, srv.dir.clone());
    wait(&mut app, "the place's repo", |a| {
        crate::git::branch_at(a, &root).as_deref() == Some("on-server")
    });

    // The new link: another helper connection, the same folder.
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    fs.open_root(&srv.dir)
        .expect("the new helper opens the root");
    let fs = PlaceFs::remote(id, Arc::new(fs)).expect("a server file system");
    let runs2 = Arc::new(AtomicUsize::new(0));
    let before = (runs.load(Ordering::SeqCst), ends.load(Ordering::SeqCst));
    {
        let s = app.places.ssh_mut(id).expect("the place");
        s.state = SshState::Live(Box::new(Live {
            remote: remote.clone(),
            fs,
            server: None,
            link: None,
            life: None,
        }));
        let r2 = runs2.clone();
        s.git.test_exec = Some(Arc::new(move || -> Arc<dyn GitExec> {
            Arc::new(Spy {
                inner: remote.git_exec(),
                runs: r2.clone(),
            })
        }));
    }
    wait(&mut app, "the repo through the new link", |a| {
        runs2.load(Ordering::SeqCst) > 0
            && crate::git::branch_at(a, &root).as_deref() == Some("on-server")
    });
    assert!(
        ends.load(Ordering::SeqCst) > before.1,
        "the old binding was shut down"
    );
    let after = runs.load(Ordering::SeqCst);
    let t = Instant::now();
    for i in 0..5 {
        app.tick(t + Duration::from_millis(100 * i));
    }
    assert_eq!(
        runs.load(Ordering::SeqCst),
        after,
        "nothing more goes through the old link"
    );
    assert!(crate::git::place_bound(&app, id));
}

/// SEC-S1: a git's `.git` watcher is made only from its own place's file system; a file
/// system of another place is refused.
#[test]
fn remote_git_watcher_refuses_another_places_file_system() {
    let f = Fixture::new();
    f.commit("a.txt", "a\n", "c1");
    let (mut app, server) = window(Workspace::single(f.dir.clone()));
    let (a, b) = (app.places.reserve_id(), app.places.reserve_id());
    let fs = RemoteFs::new(server.remote.clone());
    fs.open_root(&f.dir).expect("the helper opens the root");
    let of_b = PlaceFs::remote(b, Arc::new(fs)).expect("a server file system");
    assert!(
        crate::git::watcher_made(b, &server.remote, of_b.clone()),
        "its own place's file system"
    );
    assert!(!crate::git::watcher_made(a, &server.remote, of_b));
}

/// B5: in the old single-place remote window a tab still tagged LOCAL (a `/keys` or AI-diff
/// tab given a server path by Save As) is the window's, as every document there was before
/// places: its gutter and its blame come from the window's git.
#[test]
fn remote_git_local_tagged_tab_in_the_old_window_is_the_window_place() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "alpha\nbeta\n", "Add alpha");
    let when = f.last_time();
    let (mut app, _server, runs, _) = remote_single(&f.dir);
    app.git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    app.open_path(&p).unwrap();
    let i = app.active;
    app.views[i].place = PlaceId::LOCAL;
    wait(&mut app, "inline blame", |a| {
        crate::git::inline_text(a).is_some()
    });
    assert_eq!(status_text(&app), "main");
    crate::app_tests::ctrl_i(&mut app);
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    let marks = wait_marks(&mut app);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert!(runs.load(Ordering::SeqCst) > 0);
}

// ---- QC S6: same path on two places, an unlinked place over a decoy repo ------------------

/// Runs the server helper's git with `from` (a path of this test's LOCAL repo) mapped to `to`
/// (another repo on this disk): the SSH place sees a repo at the same path as LOCAL's, with
/// other content. Paths in answers are mapped back.
struct Remap {
    inner: Arc<dyn GitExec>,
    from: PathBuf,
    to: PathBuf,
}

impl Remap {
    fn fw(&self, p: &Path) -> PathBuf {
        match p.strip_prefix(&self.from) {
            Ok(r) => self.to.join(r),
            Err(_) => p.to_path_buf(),
        }
    }
    fn bw(&self, p: PathBuf) -> PathBuf {
        match p.strip_prefix(&self.to) {
            Ok(r) => self.from.join(r),
            Err(_) => p,
        }
    }
}

impl GitExec for Remap {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        let mut o = self.inner.run(&self.fw(cwd), args, stdin, lim)?;
        let (f, t) = (
            self.from.as_os_str().as_encoded_bytes().to_vec(),
            self.to.as_os_str().as_encoded_bytes().to_vec(),
        );
        let mut out = Vec::new();
        let mut i = 0;
        while i < o.stdout.len() {
            if o.stdout[i..].starts_with(&t) {
                out.extend_from_slice(&f);
                i += t.len();
            } else {
                out.push(o.stdout[i]);
                i += 1;
            }
        }
        o.stdout = out;
        Ok(o)
    }
    fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        let m: Vec<PathBuf> = paths.iter().map(|p| self.fw(p)).collect();
        let r: Vec<&Path> = m.iter().map(|p| p.as_path()).collect();
        self.inner.probe(&r)
    }
    fn canonicalize(&self, p: &Path) -> Option<PathBuf> {
        self.inner.canonicalize(&self.fw(p)).map(|c| self.bw(c))
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

/// Two places with the same repo path: LOCAL's repo at P (branch main, HEAD text "one..") and a
/// server repo at the same path P (branch on-server, HEAD text "ONE.."). The file on disk
/// at P is the LOCAL one, so LOCAL's doc is clean and the server place's doc differs from its
/// own HEAD on every line.
#[test]
fn remote_git_same_path_two_places_follow_their_own_place() {
    let local = Fixture::new();
    let pl = local.commit("a.txt", "one\ntwo\nthree\n", "l1");
    let srv = Fixture::new();
    srv.commit("a.txt", "ONE\nTWO\nTHREE\n", "s1");
    srv.git(&["checkout", "-q", "-b", "on-server"]);
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    app.open_path(&pl).unwrap();
    wait(&mut app, "local branch", |a| status_text(a) == "main");
    let (from, to) = (local.dir.clone(), srv.dir.clone());
    // The helper confines git to its open folders: the mapped repo's folder is one too.
    RemoteFs::new(server.remote.clone())
        .open_root(&srv.dir)
        .expect("helper opens the mapped repo folder");
    let sf = server_exec(&server, &Arc::new(AtomicUsize::new(0)));
    let id = add_place(
        &mut app,
        &server,
        &local.dir,
        true,
        move || -> Arc<dyn GitExec> {
            Arc::new(Remap {
                inner: sf(),
                from: from.clone(),
                to: to.clone(),
            })
        },
    );
    let at_srv = At::new(id, local.dir.clone());
    let at_loc = At::new(PlaceId::LOCAL, local.dir.clone());
    wait(&mut app, "place branch", |a| {
        crate::git::branch_at(a, &at_srv).as_deref() == Some("on-server")
    });
    assert_eq!(
        crate::git::branch_at(&app, &at_loc).as_deref(),
        Some("main")
    );
    // Server doc of the same path, active.
    open_in_place(&mut app, id, &pl);
    wait(&mut app, "server branch shown", |a| {
        status_text(a) == "on-server"
    });
    let k_srv = At::new(id, pl.clone());
    let k_loc = At::new(PlaceId::LOCAL, pl.clone());
    wait(&mut app, "server marks", |a| {
        crate::git::shown_marks_at(a, &k_srv).is_some_and(|m| !m.is_empty())
    });
    let n = crate::git::shown_marks_at(&app, &k_srv).unwrap().len();
    assert!(n >= 1);
    // The LOCAL doc of the same path has no marks (clean against its own HEAD).
    let loc_marks = crate::git::shown_marks_at(&app, &k_loc);
    assert!(
        loc_marks.is_none_or(|m| m.is_empty()),
        "LOCAL marks leaked from the place: {loc_marks:?}"
    );
    // Blame of the active (server) doc comes from the place's git.
    crate::git::toggle_annotations(&mut app);
    wait(&mut app, "blame", crate::git::annotations_ready);
    assert!(crate::git::blame_width(&app, 120, 4) > 0);
    // LOCAL tab: LOCAL branch again, and marks of the LOCAL doc stay empty.
    app.set_active(0);
    wait(&mut app, "local branch again", |a| status_text(a) == "main");
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    // Edit the LOCAL doc: a mark appears for LOCAL only, the place's marks are unchanged.
    crate::app_tests::ctrl_i(&mut app);
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    wait(&mut app, "local marks", |a| {
        crate::git::shown_marks_at(a, &k_loc).is_some_and(|m| m.len() == 1)
    });
    assert_eq!(crate::git::shown_marks_at(&app, &k_srv).unwrap().len(), n);
}

/// A server place without a link, whose folder path is a real repo on this disk and whose
/// path is also nothing LOCAL has open: no git process runs with that cwd (a PATH shim logs
/// every git run of LOCAL's git: the control proves the log works), the decoy is untouched.
#[test]
fn remote_git_unlinked_place_runs_no_git_in_the_decoy() {
    let decoy = Fixture::new();
    decoy.commit("a.txt", "a\n", "c1");
    let snap = |d: &Path| -> String {
        let mut v = Vec::new();
        for e in walk(d) {
            let m = std::fs::metadata(&e).unwrap();
            v.push(format!(
                "{} {} {:?}",
                e.display(),
                m.len(),
                m.modified().unwrap()
            ));
        }
        v.sort();
        v.join("\n")
    };
    fn walk(d: &Path) -> Vec<PathBuf> {
        let mut o = Vec::new();
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                o.extend(walk(&p));
            }
            o.push(p);
        }
        o
    }
    let before = snap(&decoy.dir);
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    // The shim: logs "<cwd>\t<args>" then runs the real git.
    let shim = tempfile::tempdir().unwrap();
    let log = shim.path().join("runs.log");
    let real = String::from_utf8(
        std::process::Command::new("which")
            .arg("git")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let script = format!(
        "#!/bin/sh\nprintf '%s\\t%s\\n' \"$PWD\" \"$*\" >> {}\nexec {} \"$@\"\n",
        log.display(),
        real.trim()
    );
    let sp = shim.path().join("git");
    std::fs::write(&sp, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sp, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut opts = local.options();
    let env = opts.env.as_mut().unwrap();
    for kv in env.iter_mut() {
        if kv.0 == "PATH" {
            kv.1 = format!("{}:{}", shim.path().display(), kv.1.to_string_lossy()).into();
        }
    }
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = opts;
    app.start_git();
    wait(&mut app, "local branch", |a| status_text(a) == "main");
    let runs = Arc::new(AtomicUsize::new(0));
    let id = add_place(
        &mut app,
        &server,
        &decoy.dir,
        false,
        server_exec(&server, &runs),
    );
    let t = Instant::now();
    for i in 0..30 {
        app.tick(t + Duration::from_millis(100 * i));
        std::thread::sleep(Duration::from_millis(20));
    }
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let d = decoy.dir.display().to_string();
    assert!(
        text.contains(&local.dir.display().to_string()),
        "control: {text}"
    );
    assert!(
        !text.lines().any(|l| l.starts_with(&d)),
        "git ran in the decoy: {text}"
    );
    assert!(!text.contains(&d), "decoy path in a git run: {text}");
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert!(!crate::git::place_bound(&app, id));
    assert_eq!(snap(&decoy.dir), before, "decoy touched");
}
