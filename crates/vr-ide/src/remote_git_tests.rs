//! R27: the git views of an SSH workspace come from the server (AC-R12, SEC-R10). Branch,
//! ahead/behind, gutter marks and blame are read through the window's `GitExec` (the helper's
//! `GitRun`), `.git` is watched through the window's `WatchSet`, a host without git gives one
//! notice, and server text is sanitized before it is drawn. Every test name starts with
//! `remote_git_`, except `git_scopes_to_active_place`, the name plan ssh-ws §6 gives the
//! AC-S2 test of row S6 (one git per place).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_git::{GitError, GitExec, Limits, Output, PathProbe};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;

use crate::app::{App, NoticeLevel};
use crate::app_tests::test_app;
use crate::git_tests::{Fixture, WAIT, wait};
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
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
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
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        Ok(paths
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
            .collect())
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        Ok(p.canonicalize().ok())
    }
    fn shutdown(&self) {}
}

/// The in-process helper; it must outlive the window's use of the link.
pub(crate) struct Server {
    _install: tempfile::TempDir,
    _handle: vr_remote::testkit::ServerHandle,
    remote: Remote,
}

impl Server {
    /// The link to the helper: `cut` holds it (calls answer late), `heal` lets it go.
    pub(crate) fn link(&self) -> &vr_remote::testkit::ServerHandle {
        &self._handle
    }
}

/// A local window on `ws` (not started) and a connected helper with `ws`'s roots open.
fn window(ws: Workspace) -> (App, Server) {
    let (mut app, _) = test_app(ws.primary().unwrap().local_path().unwrap());
    app.workspace = ws;
    app.roots_changed();
    app.git.debounce = Duration::ZERO;
    app.git.rest = Duration::ZERO;
    app.git.retry = Duration::ZERO;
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

/// Moves `app`'s LOCAL folders to a new SSH place on `server` (LOCAL keeps none), with the
/// place's git run through `exec` (one fresh exec per call); the place is made active and its
/// git started. The S10a2 form of the old "window turns remote".
fn go_remote(
    app: &mut App,
    server: &Server,
    exec: impl Fn() -> Arc<dyn GitExec> + Send + Sync + 'static,
) -> PlaceId {
    let roots = std::mem::replace(&mut app.workspace, Workspace::empty()).paths();
    app.roots_changed();
    let (first, rest) = roots.split_first().expect("a folder");
    let id = add_place(app, server, first, true, exec);
    let fs = RemoteFs::new(server.remote.clone());
    let s = app.places.ssh_mut(id).unwrap();
    for r in rest {
        fs.open_root(r).expect("the helper opens the root");
        s.ws.add_checked(r.clone()).unwrap();
    }
    s.git.debounce = Duration::ZERO;
    s.git.rest = Duration::ZERO;
    app.places.last = id;
    app.focus = crate::app::Focus::Editor;
    app.start_git();
    crate::git::roots_changed(app);
    id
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

/// An SSH place on `root`, git started through the helper, LOCAL without a folder. Also
/// returns the git commands sent to the helper.
pub(crate) fn remote_single(root: &Path) -> (App, Server, Arc<AtomicUsize>, PlaceId) {
    let (mut app, server) = window(Workspace::single(root.to_path_buf()));
    let runs = Arc::new(AtomicUsize::new(0));
    let id = go_remote(&mut app, &server, server_exec(&server, &runs));
    (app, server, runs, id)
}

/// SSH place `id`'s own git.
fn place_git(app: &App, id: PlaceId) -> &crate::git::GitState {
    crate::git::git_of(app, id).expect("the place's git")
}

/// The marks of the active document (a file of place `id`) for its current text.
fn wait_place_marks(app: &mut App, id: PlaceId) -> Vec<vr_git::LineChange> {
    let mut got = None;
    wait(app, "gutter marks", |a| {
        let Some(doc) = a.active_doc() else {
            return false;
        };
        let Some(path) = doc.path.clone() else {
            return false;
        };
        got = crate::git::marks_for_at(a, &At::new(id, path))
            .filter(|(v, _)| *v == doc.buffer.version())
            .map(|(_, m)| m.to_vec());
        got.is_some()
    });
    got.unwrap()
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
    let (mut app, _server, runs, id) = remote_single(&f.dir);
    open_in_place(&mut app, id, &p);
    wait(&mut app, "branch", |a| status_text(a) == "main ↑2 ↓1");
    assert!(
        runs.load(Ordering::SeqCst) > 0,
        "git ran through the helper"
    );
    assert_eq!(place_git(&app, id).repo_count(), 1);
    assert_eq!(app.git.repo_count(), 0, "LOCAL's git holds nothing");

    // A commit and a branch made on the server: only the place's `.git` watch tells the
    // window (nothing in the editor changed).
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
    let (mut app, _server, runs, id) = remote_single(&f.dir);
    // A place's git takes LOCAL's settings when it is bound to its link (`settings_of`), so
    // the clock goes on both.
    app.git.now_secs = Some(when + 2 * 86_400);
    app.places.ssh_mut(id).unwrap().git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    open_in_place(&mut app, id, &p);
    assert_eq!(wait_place_marks(&mut app, id), vec![]);
    wait(&mut app, "inline blame", |a| {
        crate::git::inline_text(a).is_some()
    });
    assert_eq!(
        crate::git::inline_text(&app).as_deref(),
        Some("Ann Author, 2 days ago • Add alpha")
    );
    // An edit: the server diffs the unsaved text against its index.
    for c in "x".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let marks = wait_place_marks(&mut app, id);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert!(runs.load(Ordering::SeqCst) > 0);
}

#[test]
fn remote_git_explorer_status_comes_from_the_server() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "1\n", "a");
    f.write("a.txt", "2\n");
    f.write("new.txt", "u\n");
    let (mut app, _server, runs, id) = remote_single(&f.dir);
    let at = |name: &str| At::new(id, f.dir.join(name));
    wait(&mut app, "the place's status", |a| {
        crate::git::row_git_at(a, &at("a.txt"), false) == Some(crate::git::RowGit::Modified)
    });
    assert_eq!(
        crate::git::row_git_at(&app, &at("new.txt"), false),
        Some(crate::git::RowGit::Untracked)
    );
    assert_eq!(
        crate::git::row_git_at(&app, &At::new(id, f.dir.clone()), true),
        Some(crate::git::RowGit::FolderChanged)
    );
    // The same path under LOCAL is another file: LOCAL's git knows nothing of it.
    assert_eq!(
        crate::git::row_git_at(&app, &At::new(PlaceId::LOCAL, p.clone()), false),
        None
    );
    assert!(
        runs.load(Ordering::SeqCst) > 0,
        "git ran through the helper"
    );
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
    let id = go_remote(&mut app, &server, move || -> Arc<dyn GitExec> {
        Arc::new(NoGit { runs: r.clone() })
    });
    wait(&mut app, "discovery", |x| !place_git(x, id).discovering());
    let t = Instant::now();
    for i in 0..5 {
        app.tick(t + Duration::from_millis(400 * i));
    }
    assert!(runs.load(Ordering::SeqCst) >= 2, "each root asked the host");
    let host = crate::ui::safe_text::sanitize(&server.remote.info().host);
    assert_eq!(
        warnings(&app),
        vec![crate::git::no_git_notice(crate::i18n::Lang::En, &host)],
        "one notice for the place, not one per root"
    );
    assert!(warnings(&app)[0].contains(&host));
    // Everything else works: the file opens and edits, nothing git is drawn.
    open_in_place(&mut app, id, &pa);
    assert_eq!(app.active_doc().unwrap().path.as_deref(), Some(&*pa));
    assert_eq!(crate::git::status_label(&app), None);
    assert_eq!(
        crate::git::marks_for_at(&app, &At::new(id, pa.clone())),
        None
    );
    assert_eq!(place_git(&app, id).repo_count(), 0);
    // A root added later does not repeat it.
    let c = Fixture::new();
    RemoteFs::new(server.remote.clone())
        .open_root(&c.dir)
        .unwrap();
    let s = app.places.ssh_mut(id).unwrap();
    s.ws.add_checked(c.dir.clone()).unwrap();
    crate::git::roots_changed(&mut app);
    wait(&mut app, "discovery", |x| !place_git(x, id).discovering());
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
    let id = go_remote(&mut app, &server, server_exec(&server, &runs));
    open_in_place(&mut app, id, &root.join("a.txt"));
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

/// BUG-W1 (WALK1): LOCAL on a folder of a parent repo and, beside it, an SSH place on a server
/// folder below its repo's top. The place's watches name a path by an open folder of the
/// place, so the server repo's `.git` (above that folder) is not asked of them: no sticky
/// "cannot watch … is not inside an open remote folder" warning, one info instead. LOCAL's own
/// parent-repo `.git` is still watched by LOCAL's git.
#[test]
fn remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning() {
    let local = Fixture::new();
    let pl = local.commit("lsub/l.txt", "local\n", "l1");
    let local_root = local.dir.join("lsub");
    let srv = Fixture::new();
    srv.commit("ssub/s.txt", "one\n", "s1");
    srv.git(&["checkout", "-q", "-b", "on-server"]);
    let srv_root = srv.dir.join("ssub");
    let (mut app, server) = window(Workspace::single(local_root.clone()));
    app.git.options = local.options();
    app.start_git();
    app.open_path(&pl).unwrap();
    let local_at = At::new(PlaceId::LOCAL, local_root);
    wait(&mut app, "the local branch", |a| {
        crate::git::branch_at(a, &local_at).as_deref() == Some("main")
    });

    let runs = Arc::new(AtomicUsize::new(0));
    let id = add_place(
        &mut app,
        &server,
        &srv_root,
        true,
        server_exec(&server, &runs),
    );
    // Waited for first: an info fades after a few seconds, the branch may take longer.
    let info = app.t("git.parent_not_watched");
    wait(&mut app, "the parent-repo info", |a| {
        a.notices
            .iter()
            .any(|n| n.level == NoticeLevel::Info && n.text == info)
    });
    let srv_at = At::new(id, srv_root);
    wait(&mut app, "the place's parent repo", |a| {
        crate::git::branch_at(a, &srv_at).as_deref() == Some("on-server")
    });
    app.tick(Instant::now());
    assert_eq!(app.active_place(), PlaceId::LOCAL, "LOCAL stays active");

    let w = warnings(&app);
    assert!(
        !w.iter()
            .any(|t| t.contains("cannot watch") || t.contains("open remote folder")),
        "no watch warning for the place's parent repo: {w:?}"
    );
    assert!(
        place_git(&app, id).watched_git_paths().is_empty(),
        "nothing outside the place's folders was asked of its watches"
    );
    let watched = app.git.watched_git_paths();
    for p in [local.dir.join(".git"), local.dir.join(".git/refs")] {
        assert!(
            watched.contains(&p),
            "LOCAL's parent-repo watch is armed: {} in {watched:?}",
            p.display()
        );
    }
}

/// C-2: a kept repo is looked at again when its place's folders change. A linked worktree on
/// the server keeps its git dirs in the main repo's `.git`, outside the worktree's folder, so
/// they are not watched at first. The main repo's folder added to the place brings them in
/// reach: the worktree's repo watches them now. That folder removed again takes every watch
/// through it off.
#[test]
fn remote_git_worktree_git_dirs_follow_the_places_folders() {
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    let srv = Fixture::new();
    srv.commit("s.txt", "one\n", "s1");
    let wt = srv.base.join("wt");
    srv.git(&["worktree", "add", "-b", "wtb", wt.to_str().unwrap()]);
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    let runs = Arc::new(AtomicUsize::new(0));
    let (id, fs) = live_place(&mut app, &server, &wt, server_exec(&server, &runs));
    let wt_at = At::new(id, wt.clone());
    wait(&mut app, "the worktree's branch", |a| {
        crate::git::branch_at(a, &wt_at).as_deref() == Some("wtb")
    });
    // Only the worktree's repo watches its own git dir (the main repo's watches `.git`).
    let wt_git_dir = |a: &App| {
        (place_git(a, id).watched_git_paths().iter()).any(|p| p.ends_with(".git/worktrees/wt"))
    };
    app.tick(Instant::now());
    assert!(
        !wt_git_dir(&app),
        "the worktree's git dir is outside the place's folder"
    );

    // The main repo's folder joins the place, opened on the place's own helper file system as
    // Add Folder does: a watch names its path by a folder open there.
    fs.open_root(&srv.dir).expect("the helper opens the root");
    (app.places.ssh_mut(id).unwrap().ws)
        .add_checked(srv.dir.clone())
        .unwrap();
    wait_watched(&mut app, id, &fs, "the worktree's git dir watched", |a| {
        wt_git_dir(a)
    });
    let watched = place_git(&app, id).watched_git_paths();
    for p in [srv.dir.join(".git"), srv.dir.join(".git/refs")] {
        assert!(watched.contains(&p), "{} in {watched:?}", p.display());
    }

    // And leaves it again.
    {
        let s = app.places.ssh_mut(id).unwrap();
        let rid = s.ws.root_of(&srv.dir).unwrap().id;
        s.ws.remove(rid).unwrap();
    }
    wait_watched(
        &mut app,
        id,
        &fs,
        "no watch through the removed folder",
        |a| place_git(a, id).watched_git_paths().is_empty(),
    );
    let w = warnings(&app);
    assert!(
        !w.iter()
            .any(|t| t.contains("cannot watch") || t.contains("open remote folder")),
        "no watch warning: {w:?}"
    );
}

/// C-2 (P5-U): a folder replaced by its parent. The place holds a linked worktree and the main
/// repo's folder, so the worktree's repo watches its git dir inside the main repo's `.git`.
/// The parent of the main repo's folder then replaces that folder (released on the helper):
/// the git dir is reachable before and after, but the watch held through the released folder
/// is taken off and asked again through the parent.
#[test]
fn remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent() {
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    let srv = Fixture::new();
    srv.commit("s.txt", "one\n", "s1");
    // The worktree lies outside the main repo's parent, so it stays a folder of its own.
    let elsewhere = Fixture::bare_dir("x");
    let wt = elsewhere.base.join("wt");
    srv.git(&["worktree", "add", "-b", "wtb", wt.to_str().unwrap()]);
    let wt_git_dir = srv.dir.join(".git/worktrees/wt");
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();

    // The place's own file system, so the test sees every path it names on the helper.
    let id = app.places.reserve_id();
    let fs = Arc::new(RemoteFs::new(server.remote.clone()));
    let located: Arc<std::sync::Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = located.clone();
    fs.set_locate_hook(move |p| seen.lock().unwrap().push(p.to_path_buf()));
    fs.open_root(&wt).expect("the helper opens the worktree");
    let place_fs = PlaceFs::remote(id, fs.clone()).expect("a server file system");
    let info = server.remote.info().clone();
    let state = SshState::Live(Box::new(Live {
        remote: server.remote.clone(),
        fs: place_fs,
        link: None,
        life: None,
    }));
    let mut ws = SshWorkspace::new(id, "bob@devbox", info.host, info.install_id, state);
    ws.ws.add_checked(wt.clone()).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    ws.git.test_exec = Some(Arc::new(server_exec(&server, &runs)));
    let id = app.places.insert(ws).expect("a reserved id");
    let wt_at = At::new(id, wt.clone());
    wait(&mut app, "the worktree's branch", |a| {
        crate::git::branch_at(a, &wt_at).as_deref() == Some("wtb")
    });

    // The main repo's folder joins the place: the worktree's git dir is watched through it.
    fs.open_root(&srv.dir)
        .expect("the helper opens the main repo");
    (app.places.ssh_mut(id).unwrap().ws)
        .add_checked(srv.dir.clone())
        .unwrap();
    wait_watched(&mut app, id, &fs, "the worktree's git dir watched", |a| {
        place_git(a, id).watched_git_paths().contains(&wt_git_dir)
    });

    // Its parent replaces it, and the main repo's folder is released on the helper.
    fs.open_root(&srv.base)
        .expect("the helper opens the parent");
    located.lock().unwrap().clear();
    (app.places.ssh_mut(id).unwrap().ws)
        .replace_nested(srv.base.clone())
        .unwrap();
    fs.close_root(&srv.dir);
    wait_watched(
        &mut app,
        id,
        &fs,
        "the git dir asked again through the parent",
        |a| {
            located.lock().unwrap().contains(&wt_git_dir)
                && place_git(a, id).watched_git_paths().contains(&wt_git_dir)
        },
    );
    let roots: Vec<PathBuf> = fs.roots().into_iter().map(|r| r.path).collect();
    assert!(
        !roots.contains(&srv.dir),
        "the replaced folder is released: {roots:?}"
    );
    let watched = place_git(&app, id).watched_git_paths();
    assert_eq!(
        watched.iter().filter(|p| **p == wt_git_dir).count(),
        1,
        "held once: {watched:?}"
    );
    let w = warnings(&app);
    assert!(
        !w.iter()
            .any(|t| t.contains("cannot watch") || t.contains("open remote folder")),
        "no watch warning: {w:?}"
    );
}

/// C-3: the parent-repo info is given once per place and repo: a reconnect (a new link, the
/// place's git made again from nothing) does not give it again.
#[test]
fn remote_git_parent_repo_info_is_not_repeated_on_a_reconnect() {
    let local = Fixture::new();
    local.commit("l.txt", "l\n", "l1");
    let srv = Fixture::new();
    srv.commit("ssub/s.txt", "one\n", "s1");
    srv.git(&["checkout", "-q", "-b", "on-server"]);
    let srv_root = srv.dir.join("ssub");
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
    let runs = Arc::new(AtomicUsize::new(0));
    let id = add_place(
        &mut app,
        &server,
        &srv_root,
        true,
        server_exec(&server, &runs),
    );
    let info = app.t("git.parent_not_watched").to_string();
    let infos = |a: &App| {
        (a.notices.iter())
            .filter(|n| n.level == NoticeLevel::Info && n.text == info)
            .count()
    };
    wait(&mut app, "the parent-repo info", |a| infos(a) == 1);
    let srv_at = At::new(id, srv_root.clone());
    wait(&mut app, "the place's parent repo", |a| {
        crate::git::branch_at(a, &srv_at).as_deref() == Some("on-server")
    });

    // A new link to the same folder: the place's git is made again.
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    fs.open_root(&srv_root)
        .expect("the new helper opens the root");
    let fs = PlaceFs::remote(id, Arc::new(fs)).expect("a server file system");
    let runs2 = Arc::new(AtomicUsize::new(0));
    app.notices.clear();
    {
        let s = app.places.ssh_mut(id).expect("the place");
        s.state = SshState::Live(Box::new(Live {
            remote: remote.clone(),
            fs,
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
            && crate::git::branch_at(a, &srv_at).as_deref() == Some("on-server")
    });
    app.tick(Instant::now());
    assert_eq!(infos(&app), 0, "the info is not given again: {:?}", {
        app.notices
            .iter()
            .map(|n| n.text.clone())
            .collect::<Vec<_>>()
    });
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
    let id = go_remote(&mut app, &server, server_exec(&server, &runs));
    wait(&mut app, "discovery", |x| !place_git(x, id).discovering());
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
    let (mut app, _server, _runs, id) = remote_single(&f.dir);
    // A place's git takes LOCAL's settings when it is bound to its link (`settings_of`), so
    // the clock goes on both.
    app.git.now_secs = Some(when + 2 * 86_400);
    app.places.ssh_mut(id).unwrap().git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    open_in_place(&mut app, id, &p);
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

// ---- a git call that fails under load is asked again ---------------------------------------

/// Fails the runs whose arguments hold `marker` with `err` while `left` lasts, then hands them
/// on; `seen` counts the runs that held it. Shared by every exec the factory makes.
struct FailFirst {
    inner: Arc<dyn GitExec>,
    marker: &'static str,
    left: Arc<AtomicUsize>,
    seen: Arc<AtomicUsize>,
    err: MakeErr,
}

impl GitExec for FailFirst {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        if args.iter().any(|a| a.to_str() == Some(self.marker)) {
            self.seen.fetch_add(1, Ordering::SeqCst);
            let fail = self
                .left
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
            if fail {
                return Err((self.err)(self.marker.to_string()));
            }
        }
        self.inner.run(cwd, args, stdin, lim)
    }
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        self.inner.canonicalize(p)
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

/// An SSH place on `f`'s repo whose git runs through the helper, the runs holding `marker`
/// failing `fails` times with `err`. Also returns how many runs held `marker`.
fn failing_place(
    f: &Fixture,
    marker: &'static str,
    fails: usize,
    err: MakeErr,
) -> (App, Server, Arc<AtomicUsize>, PlaceId) {
    let (mut app, server) = window(Workspace::single(f.dir.clone()));
    let left = Arc::new(AtomicUsize::new(fails));
    let seen = Arc::new(AtomicUsize::new(0));
    let (remote, s) = (server.remote.clone(), seen.clone());
    let id = go_remote(&mut app, &server, move || -> Arc<dyn GitExec> {
        Arc::new(FailFirst {
            inner: remote.git_exec(),
            marker,
            left: left.clone(),
            seen: s.clone(),
            err,
        })
    });
    (app, server, seen, id)
}

/// Builds the error a [`FailFirst`] run fails with.
type MakeErr = fn(String) -> GitError;

/// The marks read (`ls-files` marker, i/o error) and the inline blame read (`blame` marker,
/// time-out). An inline blame read runs `ls-files` too, so a test turns inline blame on only
/// for the `blame` one.
const TEXT_READS: [(&str, MakeErr); 2] = [("ls-files", GitError::Io), ("blame", GitError::Timeout)];

/// Ticks for `d` of real time.
fn tick_for(app: &mut App, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A discovery whose git timed out (a loaded host) is not taken as "no repo": it is run again.
#[test]
fn remote_git_a_discovery_that_times_out_is_looked_for_again() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    let (mut app, _server, seen, _) = failing_place(&f, "--show-toplevel", 1, GitError::Timeout);
    wait(&mut app, "branch", |a| status_text(a) == "main");
    assert_eq!(
        seen.load(Ordering::SeqCst),
        2,
        "the first discovery timed out, the second found the repo"
    );
}

/// HEAD and ahead/behind reads that timed out are asked again: the branch shows without any
/// change in `.git` to wake them.
#[test]
fn remote_git_a_branch_read_that_times_out_is_asked_again() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    // HEAD's first two `symbolic-ref` runs fail.
    let (mut app, _server, seen, _) = failing_place(&f, "symbolic-ref", 2, GitError::Timeout);
    wait(&mut app, "branch", |a| status_text(a) == "main");
    assert!(seen.load(Ordering::SeqCst) > 2);
}

/// A marks read that failed on i/o is asked again for the same text: the gutter fills without
/// an edit.
#[test]
fn remote_git_a_marks_read_that_fails_on_io_is_asked_again() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "alpha\n", "c1");
    let (mut app, _server, seen, id) = failing_place(&f, "ls-files", 1, GitError::Io);
    open_in_place(&mut app, id, &p);
    assert_eq!(wait_place_marks(&mut app, id), vec![]);
    assert!(seen.load(Ordering::SeqCst) >= 2);
}

/// An inline blame read that timed out is asked again while the cursor rests on the line.
#[test]
fn remote_git_an_inline_blame_read_that_times_out_is_asked_again() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "alpha\n", "Add alpha");
    let when = f.last_time();
    let (mut app, _server, seen, id) = failing_place(&f, "blame", 1, GitError::Timeout);
    // A place's git takes LOCAL's settings when it is bound to its link (`settings_of`).
    app.git.now_secs = Some(when + 2 * 86_400);
    app.settings.git_inline_blame = true;
    open_in_place(&mut app, id, &p);
    wait(&mut app, "inline blame", |a| {
        crate::git::inline_text(a).is_some()
    });
    assert_eq!(
        crate::git::inline_text(&app).as_deref(),
        Some("Ann Author, 2 days ago • Add alpha")
    );
    assert_eq!(seen.load(Ordering::SeqCst), 2);
}

/// A git that keeps timing out is tried again only a bounded number of times, for the
/// discovery and for the reads; after the last try nothing more runs and nothing is shown.
#[test]
fn remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    let tries = 1 + crate::git::RETRY_TRIES as usize;

    let (mut app, _server, seen, id) =
        failing_place(&f, "--show-toplevel", usize::MAX, GitError::Timeout);
    wait(&mut app, "the last discovery", |a| {
        seen.load(Ordering::SeqCst) >= tries && !place_git(a, id).discovering()
    });
    tick_for(&mut app, Duration::from_millis(500));
    assert_eq!(seen.load(Ordering::SeqCst), tries);
    assert_eq!(place_git(&app, id).repo_count(), 0);
    assert_eq!(status_text(&app), "");

    // HEAD runs `symbolic-ref` first and ahead/behind `@{upstream}` first (and only those
    // reads run them), each tried `tries` times. Without HEAD nothing is shown; without
    // ahead/behind the branch shows alone.
    for (marker, shown) in [("symbolic-ref", ""), ("@{upstream}", "main")] {
        let (mut app, _server, seen, id) = failing_place(&f, marker, usize::MAX, GitError::Timeout);
        wait(&mut app, "the last reads", |a| {
            seen.load(Ordering::SeqCst) >= tries && place_git(a, id).repo_count() == 1
        });
        tick_for(&mut app, Duration::from_millis(500));
        assert_eq!(seen.load(Ordering::SeqCst), tries, "{marker}");
        assert_eq!(status_text(&app), shown, "{marker}");
    }

    // The marks and the inline blame of a file that stays shown.
    let p = f.dir.join("a.txt");
    for (marker, err) in TEXT_READS {
        let (mut app, _server, seen, id) = failing_place(&f, marker, usize::MAX, err);
        // An inline blame read runs `ls-files` too: on only where its own marker is counted.
        app.settings.git_inline_blame = marker == "blame";
        open_in_place(&mut app, id, &p);
        wait(&mut app, "the last reads", |_| {
            seen.load(Ordering::SeqCst) >= tries
        });
        tick_for(&mut app, Duration::from_millis(500));
        assert_eq!(seen.load(Ordering::SeqCst), tries, "{marker}");
        let shown = match marker {
            "ls-files" => crate::git::marks_for_at(&app, &At::new(id, p.clone())).is_some(),
            _ => crate::git::inline_text(&app).is_some(),
        };
        assert!(!shown, "{marker}: nothing is shown after the last try");
    }
}

/// A marks or inline blame try that comes due while its file's tab is hidden keeps its count:
/// showing the file again asks with the tries left, so switching tabs while git keeps failing
/// never starts the count over.
#[test]
fn remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries() {
    let f = Fixture::new();
    let p = f.commit("a.txt", "alpha\n", "c1");
    let tries = 1 + crate::git::RETRY_TRIES as usize;
    for (marker, err) in TEXT_READS {
        let (mut app, _server, seen, id) = failing_place(&f, marker, usize::MAX, err);
        // An inline blame read runs `ls-files` too: on only where its own marker is counted.
        app.settings.git_inline_blame = marker == "blame";
        open_in_place(&mut app, id, &p);
        let file = app.active;
        app.docs.push(vr_core::Document::untitled());
        app.views.push(crate::app::View::default());
        let other = app.docs.len() - 1;
        app.set_active(file);
        wait(&mut app, "the first read", |_| {
            seen.load(Ordering::SeqCst) >= 1
        });
        // One tick with the file shown asks what is due; the fake fails that run at once, and
        // the tab is hidden before its answer is taken, so the next try comes due while hidden.
        let round = |app: &mut App| {
            app.set_active(file);
            let before = seen.load(Ordering::SeqCst);
            app.tick(Instant::now());
            let end = Instant::now() + Duration::from_millis(300);
            while seen.load(Ordering::SeqCst) == before && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
            app.set_active(other);
            tick_for(app, Duration::from_millis(100));
        };
        let end = Instant::now() + WAIT;
        while seen.load(Ordering::SeqCst) < tries {
            assert!(
                Instant::now() < end,
                "timed out waiting for the tries of {marker}"
            );
            round(&mut app);
        }
        for _ in 0..4 {
            round(&mut app);
        }
        app.set_active(file);
        tick_for(&mut app, Duration::from_millis(300));
        assert_eq!(seen.load(Ordering::SeqCst), tries, "{marker}");
    }
}

// ---- a discovery whose folder lookup fails is looked for again -----------------------------

/// Which lookup of the root a [`FailLookup`] fails.
#[derive(Clone, Copy, PartialEq)]
enum Lookup {
    /// The probe of the root alone (the discovery's "is it a folder").
    Probe,
    /// The canonical form of the root.
    Canon,
}

/// Fails the `what` lookups of `path` alone while `left` lasts, as the server exec answers a
/// call it could not make (a link that is down or a call that timed out), then hands them on;
/// `seen` counts those lookups. Shared by every exec the factory makes.
struct FailLookup {
    inner: Arc<dyn GitExec>,
    path: PathBuf,
    what: Lookup,
    left: Arc<AtomicUsize>,
    seen: Arc<AtomicUsize>,
}

impl FailLookup {
    /// Whether this lookup is one to fail now (counted when it is one of `path` alone).
    fn fails(&self, what: Lookup, paths: &[&Path]) -> bool {
        if what != self.what || paths != [self.path.as_path()] {
            return false;
        }
        self.seen.fetch_add(1, Ordering::SeqCst);
        self.left
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
    }
}

impl GitExec for FailLookup {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        self.inner.run(cwd, args, stdin, lim)
    }
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        if self.fails(Lookup::Probe, paths) {
            return Err(GitError::Io("not connected".into()));
        }
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        if self.fails(Lookup::Canon, &[p]) {
            return Err(GitError::Io("not connected".into()));
        }
        self.inner.canonicalize(p)
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

/// An SSH place on `root` whose git runs through the helper, the `what` lookups of `root`
/// failing `fails` times. Also returns how many of those lookups were made.
fn lookup_failing_place(
    root: &Path,
    what: Lookup,
    fails: usize,
) -> (App, Server, Arc<AtomicUsize>, PlaceId) {
    lookup_failing_place_at(root, root, what, fails)
}

/// [`lookup_failing_place`] failing the `what` lookups of `path` instead.
fn lookup_failing_place_at(
    root: &Path,
    path: &Path,
    what: Lookup,
    fails: usize,
) -> (App, Server, Arc<AtomicUsize>, PlaceId) {
    let (mut app, server) = window(Workspace::single(root.to_path_buf()));
    let left = Arc::new(AtomicUsize::new(fails));
    let seen = Arc::new(AtomicUsize::new(0));
    let (remote, s, p) = (server.remote.clone(), seen.clone(), path.to_path_buf());
    let id = go_remote(&mut app, &server, move || -> Arc<dyn GitExec> {
        Arc::new(FailLookup {
            inner: remote.git_exec(),
            path: p.clone(),
            what,
            left: left.clone(),
            seen: s.clone(),
        })
    });
    (app, server, seen, id)
}

/// A discovery whose canonical lookup of the root failed is not taken as "no repo": it is
/// looked for again and finds the repo without any change in the folder to wake it.
#[test]
fn remote_git_a_discovery_whose_folder_lookup_fails_is_looked_for_again() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    let (mut app, _server, seen, id) = lookup_failing_place(&f.dir, Lookup::Canon, 1);
    wait(&mut app, "branch", |a| status_text(a) == "main");
    assert!(
        seen.load(Ordering::SeqCst) >= 2,
        "the lookup was made again"
    );
    assert_eq!(place_git(&app, id).repo_count(), 1);
}

/// A discovery whose probe of the root failed does not take the root for a file (looking in
/// its parent, here another repo): it is looked for again and finds the root's own repo. (The
/// helper also refuses git in that parent, an `Io` error that is retried as well; `vr-git`
/// `tests/exec.rs` `a_failed_lookup_is_a_discovery_error_not_no_repo` pins the discovery
/// itself.)
#[test]
fn remote_git_a_discovery_whose_folder_probe_fails_is_looked_for_again() {
    let f = Fixture::bare_dir("outer");
    f.git(&["init", "-q", "-b", "outer"]);
    f.commit("o.txt", "o\n", "outer c1");
    let inner = f.dir.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("a.txt"), "1\n").unwrap();
    f.git_in(&inner, &["init", "-q", "-b", "main"]);
    f.git_in(&inner, &["add", "--", "a.txt"]);
    f.git_in(&inner, &["commit", "-q", "-m", "c1"]);
    let (mut app, _server, seen, id) = lookup_failing_place(&inner, Lookup::Probe, 1);
    wait(&mut app, "the root's own branch", |a| {
        status_text(a) == "main"
    });
    assert!(seen.load(Ordering::SeqCst) >= 2, "the probe was made again");
    let git = place_git(&app, id);
    assert_eq!(git.repo_count(), 1);
}

/// A root without a repo whose `.git` folder probe failed is looked at again, so its `.git`
/// folder is watched (a repo made in it later is found) instead of being taken as absent.
#[test]
fn remote_git_a_dot_git_probe_that_fails_is_looked_at_again() {
    let f = Fixture::bare_dir("repo");
    let dot_git = f.dir.join(".git");
    std::fs::create_dir_all(&dot_git).unwrap();
    let (mut app, _server, seen, id) = lookup_failing_place_at(&f.dir, &dot_git, Lookup::Probe, 1);
    wait(&mut app, "the .git folder watch", |a| {
        place_git(a, id).unborn_watched() == [dot_git.clone()]
    });
    assert!(seen.load(Ordering::SeqCst) >= 2, "the probe was made again");
}

/// A root lookup that keeps failing is tried again only a bounded number of times; after the
/// last try nothing more runs and nothing is shown.
#[test]
fn remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times() {
    let f = Fixture::new();
    f.commit("a.txt", "1\n", "c1");
    let tries = 1 + crate::git::RETRY_TRIES as usize;
    for what in [Lookup::Canon, Lookup::Probe] {
        let (mut app, _server, seen, id) = lookup_failing_place(&f.dir, what, usize::MAX);
        wait(&mut app, "the last discovery", |a| {
            seen.load(Ordering::SeqCst) >= tries && !place_git(a, id).discovering()
        });
        tick_for(&mut app, Duration::from_millis(500));
        assert_eq!(seen.load(Ordering::SeqCst), tries);
        assert_eq!(place_git(&app, id).repo_count(), 0);
        assert_eq!(status_text(&app), "");
    }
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
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        self.inner.probe(paths)
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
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
    if live {
        return live_place(app, server, root, exec).0;
    }
    let id = app.places.reserve_id();
    let info = server.remote.info().clone();
    let state = SshState::Disconnected { gave_up: false };
    let mut ws = SshWorkspace::new(id, "bob@devbox", info.host, info.install_id, state);
    ws.ws.add_checked(root.to_path_buf()).unwrap();
    ws.git.test_exec = Some(Arc::new(exec));
    app.places.insert(ws).expect("a reserved id")
}

/// A live [`add_place`] and the helper file system its place watches and reads through: a
/// folder the test adds to the place is opened there first, as Add Folder does.
fn live_place(
    app: &mut App,
    server: &Server,
    root: &Path,
    exec: impl Fn() -> Arc<dyn GitExec> + Send + Sync + 'static,
) -> (PlaceId, Arc<RemoteFs>) {
    let id = app.places.reserve_id();
    let info = server.remote.info().clone();
    let remote_fs = Arc::new(RemoteFs::new(server.remote.clone()));
    remote_fs
        .open_root(root)
        .expect("the helper opens the root");
    let fs = PlaceFs::remote(id, remote_fs.clone()).expect("a server file system");
    let state = SshState::Live(Box::new(Live {
        remote: server.remote.clone(),
        fs,
        link: None,
        life: None,
    }));
    let mut ws = SshWorkspace::new(id, "bob@devbox", info.host, info.install_id, state);
    ws.ws.add_checked(root.to_path_buf()).unwrap();
    ws.git.test_exec = Some(Arc::new(exec));
    let id = app.places.insert(ws).expect("a reserved id");
    (id, remote_fs)
}

/// [`wait`] for a condition on place `id`'s git watches; a timeout names what the place's git
/// watches, the place's open folders, the folders open on its helper file system `fs` and the
/// warnings given, so the reason shows in the failure itself.
fn wait_watched(
    app: &mut App,
    id: PlaceId,
    fs: &RemoteFs,
    what: &str,
    mut cond: impl FnMut(&App) -> bool,
) {
    let end = Instant::now() + WAIT;
    loop {
        app.tick(Instant::now());
        if cond(app) {
            return;
        }
        if Instant::now() >= end {
            let watched = place_git(app, id).watched_git_paths();
            let folders = (app.places.ssh(id))
                .map(|s| s.ws.on(id))
                .unwrap_or_default();
            let helper: Vec<PathBuf> = fs.roots().into_iter().map(|r| r.path).collect();
            panic!(
                "timed out waiting for {what}: watched {watched:?}, the place's folders \
                 {folders:?}, open on the helper {helper:?}, warnings {:?}",
                warnings(app)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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
    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        let m: Vec<PathBuf> = paths.iter().map(|p| self.fw(p)).collect();
        let r: Vec<&Path> = m.iter().map(|p| p.as_path()).collect();
        self.inner.probe(&r)
    }
    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        Ok(self.inner.canonicalize(&self.fw(p))?.map(|c| self.bw(c)))
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

/// LOCAL with `local`'s repo open and its git started, and a live SSH place opened at the same
/// path whose git runs on `srv`'s repo through [`Remap`]; returns once both gits found a repo.
pub(crate) fn same_path_places(local: &Fixture, srv: &Fixture) -> (App, Server, PlaceId) {
    let (mut app, server) = window(Workspace::single(local.dir.clone()));
    app.git.options = local.options();
    app.start_git();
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
    let (at_srv, at_loc) = (
        At::new(id, local.dir.clone()),
        At::new(PlaceId::LOCAL, local.dir.clone()),
    );
    wait(&mut app, "both places' branches", |a| {
        crate::git::branch_at(a, &at_srv).is_some() && crate::git::branch_at(a, &at_loc).is_some()
    });
    (app, server, id)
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
    crate::exec_tests::write_executable(&sp, &script);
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
