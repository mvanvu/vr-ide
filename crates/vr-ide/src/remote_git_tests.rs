//! R27: the git views of an SSH workspace come from the server (AC-R12, SEC-R10). Branch,
//! ahead/behind, gutter marks and blame are read through the window's `GitExec` (the helper's
//! `GitRun`), `.git` is watched through the window's `WatchSet`, a host without git gives one
//! notice, and server text is sanitized before it is drawn. Every test name starts with
//! `remote_git_`.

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
use crate::workspace::Workspace;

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
