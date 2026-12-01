//! R20: the place of a window, the command guard table and what a remote window leaves alone
//! on the local disk (SEC-R8, AC-R17, AC-R19, SEC-R27). Every test name starts with `place_`.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use crossterm::event::KeyCode;
use vr_core::{DiskState, DocError, Document, FsEvent, Saved, WatchError};
use vr_fs::ops::{BatchResult, FsOpError};
use vr_fs::{LocalFs, Node, PlaceKind, SaveHow, Seen, WatchSet, WorkspaceFs};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::registry;
use crate::commands::slash::SLASH_COMMANDS;
use crate::place::{self, BecomeRemoteError, RemotePlace};
use crate::place_table::{self, Where};
use crate::slash_tests::{input, key, notices, set_input_and_enter, slash, titles};

/// A file system that says it is the server's; the calls themselves are the local ones (the
/// fence is never armed: vr-ide arms it nowhere since S10a).
pub(crate) struct ServerFs(pub(crate) LocalFs);

impl WorkspaceFs for ServerFs {
    fn kind(&self) -> PlaceKind {
        PlaceKind::Remote
    }
    fn open_doc(&self, path: &Path, max: u64, outside: bool) -> Result<Document, DocError> {
        self.0.open_doc(path, max, outside)
    }
    fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError> {
        self.0.save_doc(doc, how)
    }
    fn seen(&self, path: &Path) -> Result<Seen, DocError> {
        self.0.seen(path)
    }
    fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError> {
        self.0.reload_doc(doc)
    }
    fn check_doc(&self, doc: &mut Document) -> DiskState {
        self.0.check_doc(doc)
    }
    fn children(&self, root: &Path, dir: &Path, h: bool, i: bool) -> io::Result<Vec<Node>> {
        self.0.children(root, dir, h, i)
    }
    fn is_dir(&self, p: &Path) -> bool {
        self.0.is_dir(p)
    }
    fn create_file(&self, p: &Path) -> Result<(), FsOpError> {
        self.0.create_file(p)
    }
    fn create_dir(&self, p: &Path) -> Result<(), FsOpError> {
        self.0.create_dir(p)
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        self.0.rename(from, to)
    }
    fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError> {
        self.0.copy(from, to)
    }
    fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError> {
        self.0.move_to(from, dest_dir)
    }
    fn delete(&self, paths: &[PathBuf]) -> BatchResult {
        self.0.delete(paths)
    }
    fn watcher(&self, tx: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError> {
        self.0.watcher(tx)
    }
}

/// A connected in-process server; the handle must outlive the window's use of the link.
struct Server {
    _install: tempfile::TempDir,
    handle: vr_remote::testkit::ServerHandle,
}

fn server_place() -> (RemotePlace, Server) {
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = vr_remote::testkit::remote(install.path());
    let fs: Arc<dyn WorkspaceFs> = Arc::new(ServerFs(LocalFs::new()));
    (
        RemotePlace::new(remote, fs),
        Server {
            _install: install,
            handle,
        },
    )
}

fn remote_app(root: &Path) -> (App, Server) {
    let (mut app, _) = test_app(root);
    let (place, server) = server_place();
    app.become_remote(place)
        .expect("a local window turns remote");
    (app, server)
}

fn refused(feature: &str) -> String {
    place::not_available(crate::i18n::Lang::En, feature)
}

/// The project replace refused on a server place's results (SEC-S2); the old window's place
/// has no validated target, so it is named `(ssh)`.
const SERVER_REPLACE_REFUSED: &str =
    "Replace in Project: files of (ssh) cannot be replaced; open the results to edit them";

// ---- the table ------------------------------------------------------------------------------

#[test]
fn place_table_has_one_row_for_every_registered_command_and_nothing_else() {
    let registered: HashSet<&str> = registry::all_commands().iter().map(|c| c.name).collect();
    let mut rows = HashSet::new();
    for (id, _) in place_table::COMMANDS {
        assert!(rows.insert(*id), "{id}: two rows");
        assert!(
            registered.contains(id),
            "{id}: a row for no registered command"
        );
    }
    for id in &registered {
        assert!(
            rows.contains(id),
            "{id}: registered without a place_table row"
        );
    }
}

#[test]
fn place_table_has_one_row_for_every_slash_command_and_nothing_else() {
    let registered: HashSet<&str> = SLASH_COMMANDS.iter().map(|c| c.name).collect();
    let mut rows = HashSet::new();
    for (name, _) in place_table::SLASH {
        assert!(rows.insert(*name), "/{name}: two rows");
        assert!(
            registered.contains(name),
            "/{name}: a row for no slash command"
        );
    }
    for name in &registered {
        assert!(rows.contains(name), "/{name}: no place_table row");
    }
}

#[test]
fn place_table_phase_one_local_only_rows() {
    for id in [
        "search.replace_project",
        "search.replace_workspace_folder",
        "explorer.replace_folder",
        "ai.changes",
        "ai.keep",
        "ai.revert",
        "workspace.save_as",
        "ssh.connect",
    ] {
        assert!(
            matches!(place_table::command(id), Where::LocalOnly(_)),
            "{id}"
        );
    }
    for name in ["config", "keymap", "keys", "recent", "ssh", "ws save"] {
        assert!(
            matches!(place_table::slash(name, ""), Where::LocalOnly(_)),
            "/{name}"
        );
    }
    // A name the table does not know is refused, never let through.
    assert!(matches!(
        place_table::command("no.such"),
        Where::LocalOnly(_)
    ));
    assert!(matches!(
        place_table::slash("nope", ""),
        Where::LocalOnly(_)
    ));
}

#[test]
fn place_table_ai_account_words_are_local_only() {
    let local = |arg: &str| matches!(place_table::slash("ai", arg), Where::LocalOnly(_));
    assert!(local("usage"));
    assert!(local("usage claude"));
    assert!(local("autoswitch on"));
    assert!(local("claude @work"));
    assert!(local("@work"));
    // Starting a tool on the server's own login and naming a session stay usable.
    assert!(!local(""));
    assert!(!local("claude"));
    assert!(!local("rename @ops"));
    assert!(!local("usagex"));
}

/// R31 (review R25 note): every refused feature is named in Vietnamese too ("The team board"
/// was shown in English in a vi window).
#[test]
fn place_every_local_only_feature_is_translated() {
    let mut features: Vec<&str> = place_table::COMMANDS
        .iter()
        .chain(place_table::SLASH)
        .map(|(_, w)| *w)
        .chain([
            place_table::slash("ai", "usage"),
            place_table::command("no.such"),
            place_table::slash("nope", ""),
        ])
        .filter_map(|w| match w {
            Where::LocalOnly(f) => Some(f),
            _ => None,
        })
        .collect();
    features.sort_unstable();
    features.dedup();
    assert!(features.contains(&"The team board"), "{features:?}");
    for f in features {
        let vi = place::not_available(crate::i18n::Lang::Vi, f);
        assert!(!vi.contains(f), "{f}: no vi name ({vi})");
    }
}

/// Review R35 F3 (R31): the functions whose `place: guarded` lines relied on a far-away caller
/// check the place themselves, so a new caller in a remote window reads and writes nothing
/// local through them.
#[test]
fn place_far_caller_guards_hold_in_a_remote_window() {
    use crate::commands::file::{SaveAsError, save_as_doc};
    use crate::folder_picker::PickFor;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "local\n").unwrap();
    let (mut app, _server) = remote_app(&root);

    app.open_folder_picker("Add Folder", PickFor::OpenWorkspace);
    assert!(app.folder_picker.is_none());
    assert!(notices(&app).contains(&refused("Opening a local folder")));

    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let before = app.workspace.paths();
    let entry = vr_config::RecentWorkspace {
        file: None,
        roots: vec![other.clone()],
    };
    assert_eq!(
        crate::commands::slash::open_recent_workspace(&mut app, &entry),
        Ok(())
    );
    assert_eq!(app.open_workspace_from(None, vec![other.clone()]), Ok(()));
    assert_eq!(app.workspace.paths(), before);
    assert!(notices(&app).contains(&refused("Opening a recent workspace")));

    let state = app
        .ai
        .state_dir
        .clone()
        .unwrap_or_else(vr_config::state_dir);
    let accounts = crate::ai::accounts::accounts_dir(&state);
    std::fs::create_dir_all(&accounts).unwrap();
    assert!(!crate::commands::slash::in_accounts(&app, &accounts));

    let ws = dir.path().join("w.vr-workspace");
    assert!(app.save_workspace(&ws, None).is_err());
    assert!(!ws.exists());

    let target = dir.path().join("copy.txt");
    assert!(matches!(
        save_as_doc(&mut app, 0, &target, None),
        Err(SaveAsError::Failed(_))
    ));
    assert!(!target.exists());

    // Refused by the server place's own replace check first (S10a: its notice names the
    // target), before the place guard.
    crate::commands::search::apply(&mut app);
    assert!(notices(&app).contains(SERVER_REPLACE_REFUSED));

    crate::ai::board_tab::show(&mut app);
    assert!(app.ai.board.is_none());
}

/// QC R28e: a picker that adds its pick says so on its button; one that opens keeps "Open".
#[test]
fn place_add_folder_picker_uses_the_add_wording() {
    use crate::folder_picker::{FolderPicker, PickFor};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    for (why, adds) in [
        (PickFor::AddFolder, true),
        (
            PickFor::AiAddFolder {
                tool: "claude".into(),
                account: None,
            },
            true,
        ),
        (PickFor::OpenWorkspace, false),
        (PickFor::RemoteConnect, false),
    ] {
        let reader: crate::folder_picker::Reader = Arc::new(|_: &Path| Ok(Default::default()));
        let picker = FolderPicker::with_reader(
            dir.path(),
            dir.path(),
            reader,
            std::time::Duration::from_millis(1),
        );
        app.show_folder_picker(picker, why.clone());
        let shown = app.folder_picker.as_ref().map(|(p, _)| p.adds());
        assert_eq!(shown, Some(adds), "{why:?}");
        app.folder_picker = None;
    }
}

// ---- becoming remote ------------------------------------------------------------------------

#[test]
fn place_window_starts_local_and_turns_remote_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    assert!(!app.is_remote());
    assert!(app.remote().is_none());
    assert_eq!(app.fs().kind(), PlaceKind::Local);

    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    assert!(app.is_remote());
    assert!(app.remote().is_some());
    assert_eq!(app.fs().kind(), PlaceKind::Remote);

    let (again, _server2) = server_place();
    assert_eq!(
        app.become_remote(again).err(),
        Some(BecomeRemoteError::AlreadyRemote)
    );
}

#[test]
fn place_become_remote_refuses_a_local_file_system() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    let (place, server) = server_place();
    let remote = place.remote().clone();
    let local = RemotePlace::new(remote, Arc::new(LocalFs::new()));
    assert_eq!(
        app.become_remote(local).err(),
        Some(BecomeRemoteError::NotRemoteFs)
    );
    assert!(!app.is_remote());
    drop((place, server));
}

/// S10a: vr-ide arms the process fence nowhere (typed places replace it); the old window's
/// `become_remote` arms nothing either.
#[test]
fn place_no_window_arms_the_process_fence() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _server) = remote_app(dir.path());
    assert!(app.is_remote());
    assert!(!vr_core::fence::armed());
    // What stays usable once armed: vr-ide's own folders.
    let allowed = place::fence_allowed();
    assert!(allowed.contains(&vr_config::config_dir()));
    assert!(allowed.contains(&vr_config::state_dir()));
}

// ---- the guard in run_command ---------------------------------------------------------------

#[test]
fn place_remote_window_refuses_local_only_commands_with_the_notice() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    assert!(app.run_command("search.replace_project", CmdArgs::None));
    assert!(!app.ran.iter().any(|n| n == "search.replace_project"));
    assert!(
        notices(&app).contains(&refused("Replace in files")),
        "{}",
        notices(&app)
    );
    // AC-R19: no plain ssh tab from a remote window.
    let tabs = app.terminal.tabs.len();
    app.run_command("ssh.connect", CmdArgs::None);
    assert!(!app.ran.iter().any(|n| n == "ssh.connect"));
    assert_eq!(app.terminal.tabs.len(), tabs);
    assert!(notices(&app).contains(&refused("A plain SSH tab")));
}

#[test]
fn place_remote_window_runs_commands_that_touch_no_local_path() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    app.run_command("edit.select_all", CmdArgs::None);
    app.run_command("explorer.toggle", CmdArgs::None);
    assert!(app.ran.iter().any(|n| n == "edit.select_all"));
    assert!(app.ran.iter().any(|n| n == "explorer.toggle"));
    assert!(
        !notices(&app).contains("SSH workspace"),
        "{}",
        notices(&app)
    );
}

#[test]
fn place_local_window_runs_local_only_commands() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.run_command("search.replace_project", CmdArgs::None);
    assert!(app.ran.iter().any(|n| n == "search.replace_project"));
    assert!(
        !notices(&app).contains("SSH workspace"),
        "{}",
        notices(&app)
    );
}

// ---- the guard in the slash runner ----------------------------------------------------------

#[test]
fn place_remote_window_refuses_local_only_slash_commands() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let docs = app.docs.len();
    set_input_and_enter(&mut app, "/config");
    assert!(app.palette.is_none(), "the notice replaces the window");
    assert_eq!(app.docs.len(), docs, "settings.toml is not opened");
    assert!(notices(&app).contains(&refused("Editing settings.toml")));

    let tabs = app.terminal.tabs.len();
    set_input_and_enter(&mut app, "/ssh example.org");
    assert_eq!(app.terminal.tabs.len(), tabs, "AC-R19");
    assert!(notices(&app).contains(&refused("A plain SSH tab")));

    set_input_and_enter(&mut app, "/ai usage");
    assert!(notices(&app).contains(&refused("AI accounts, usage and switching")));
}

#[test]
fn place_remote_window_runs_slash_commands_on_the_buffer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "b\na\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.open_path(&path).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    set_input_and_enter(&mut app, "/sort");
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "a\nb\n"
    );
    assert!(
        !notices(&app).contains("SSH workspace"),
        "{}",
        notices(&app)
    );
}

// ---- completion, recents, the welcome monitor -----------------------------------------------

#[test]
fn place_remote_window_completes_no_local_path() {
    let dir = tempfile::tempdir().unwrap();
    for f in ["alpha", "alps"] {
        std::fs::create_dir_all(dir.path().join(f)).unwrap();
    }
    let project = dir.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();

    let (mut local, _) = test_app(&project);
    slash(&mut local, "/ws add ../al");
    key(&mut local, KeyCode::Tab);
    assert_eq!(input(&local), "/ws add ../alp", "local: the common part");

    let (mut app, _server) = remote_app(&project);
    slash(&mut app, "/ws add ../al");
    key(&mut app, KeyCode::Tab);
    assert_eq!(
        input(&app),
        "/ws add ../al",
        "remote: nothing read on the local disk"
    );
    assert!(
        !titles(&app).iter().any(|t| t.contains("alpha")),
        "{:?}",
        titles(&app)
    );
}

#[test]
fn place_remote_window_records_no_recent_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "x").unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let before = app.recent.clone();
    app.open_path(&path).unwrap();
    assert_eq!(
        app.recent, before,
        "SEC-R27: no server path in the local list"
    );
    app.recent_file_renamed(&path, &dir.path().join("b.txt"));
    assert_eq!(app.recent, before);

    // The same open in a local window is recorded.
    let (mut local, _) = test_app(dir.path());
    local.open_path(&path).unwrap();
    assert_eq!(local.recent.first(), Some(&path));
}

#[test]
fn place_remote_window_records_no_recent_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let before = app.recent_workspaces.entries.len();
    app.remember_workspace();
    assert_eq!(app.recent_workspaces.entries.len(), before);

    let (mut local, _) = test_app(dir.path());
    local.remember_workspace();
    assert_eq!(local.recent_workspaces.entries.len(), before + 1);
}

#[test]
fn place_remote_window_samples_no_local_disk_for_the_welcome() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let before = app.monitor.disk_path().to_path_buf();
    app.tick(std::time::Instant::now());
    assert_eq!(app.monitor.disk_path(), before.as_path());
    assert_ne!(app.monitor.disk_path(), dir.path());

    let (mut local, _) = test_app(dir.path());
    local.tick(std::time::Instant::now());
    assert_eq!(local.monitor.disk_path(), dir.path());
}

#[test]
fn place_remote_hooks_are_quiet_until_a_connect_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (app, server) = remote_app(dir.path());
    assert!(!crate::remote::busy(&app));
    // The host shown later in the status bar comes from the server's own report.
    let place = match app.place.get() {
        place::Place::Remote(r) => r,
        place::Place::Local(_) => unreachable!(),
    };
    assert!(!place.host().is_empty());
    drop(app);
    server.handle.kill();
}

// ---- fix round 1: entry points beside the dispatchers ---------------------------------------

/// A window with no folder, as the welcome screen shows it.
fn empty_app() -> App {
    App::with_workspace(
        crate::workspace::Workspace::empty(),
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    )
}

#[test]
fn place_remote_welcome_recent_row_opens_nothing_local() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("web");
    std::fs::create_dir_all(&local).unwrap();
    let mut app = empty_app();
    app.recent_workspaces.push(vr_config::RecentWorkspace {
        file: None,
        roots: vec![local.clone()],
    });
    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    t.draw(|f| crate::ui::render(f, &mut app)).unwrap();
    // The welcome draws the row in a remote window too; its click must refuse.
    let r = app
        .welcome_hits
        .iter()
        .find(|(_, h)| *h == crate::ui::welcome::WelcomeHit::Recent(0))
        .map(|(r, _)| *r)
        .expect("the recent workspace row");
    for kind in [
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        crossterm::event::MouseEventKind::Up(crossterm::event::MouseButton::Left),
    ] {
        app.handle_mouse(crossterm::event::MouseEvent {
            kind,
            column: r.x,
            row: r.y,
            modifiers: crossterm::event::KeyModifiers::NONE,
        });
    }
    assert!(
        notices(&app).contains(&refused("Opening a recent workspace")),
        "{}",
        notices(&app)
    );
    assert!(app.workspace.paths().is_empty(), "no local root opened");
    assert!(app.dialog.is_none());
}

#[test]
fn place_remote_replace_open_refuses_the_project_replace() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    // No file open: ctrl+r is the project replace.
    app.run_command("find.replace_open", CmdArgs::None);
    assert!(!app.search.replace_mode, "no replace row in Project scope");
    assert!(
        notices(&app).contains(SERVER_REPLACE_REFUSED),
        "{}",
        notices(&app)
    );
}

#[test]
fn place_remote_scope_switch_drops_the_file_replace_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "a\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.open_path(&path).unwrap();
    crate::app_tests::ctrl_i(&mut app);
    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    // File scope keeps its replace row: it edits the buffer only.
    app.run_command("find.replace_open", CmdArgs::None);
    assert!(app.find.replace_mode, "file-scope replace stays usable");
    assert!(
        !notices(&app).contains("SSH workspace"),
        "{}",
        notices(&app)
    );
    // ctrl+f in the box: Project scope, where the row would replace in files.
    app.run_command("find.open", CmdArgs::None);
    assert!(app.find.project(), "the scope switched");
    assert!(
        !app.search.replace_mode,
        "the replace row does not carry over"
    );
    assert!(notices(&app).contains(&refused("Replace in files")));
}

#[test]
fn place_become_remote_closes_an_open_project_replace() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "foo\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    // A local Replace in Project with its preview ready, as the window turns remote.
    app.run_command("search.replace_project", CmdArgs::None);
    assert!(app.search.replace_mode);
    crate::slash_tests::typ(&mut app, "foo");
    key(&mut app, KeyCode::Tab);
    crate::slash_tests::typ(&mut app, "bar");
    key(&mut app, KeyCode::Enter);
    crate::search_tests::wait_search(&mut app);
    assert!(app.search.preview.is_some(), "{}", notices(&app));

    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    assert!(!app.search.replace_mode, "the replace row closes");
    assert!(app.search.preview.is_none(), "the preview goes");
    // Enter can no longer reach the confirm and the local write.
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "foo\n");
}

/// P2-11 (SEC-O13): `team.board` reads the local store, so a remote window refuses it with the
/// one notice and opens no view.
#[test]
fn place_remote_window_refuses_the_team_board() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    assert!(app.run_command("team.board", CmdArgs::None));
    assert!(!app.ran.iter().any(|n| n == "team.board"));
    assert!(app.ai.board.is_none());
    assert_eq!(
        notices(&app).matches(&refused("The team board")).count(),
        1,
        "{}",
        notices(&app)
    );
}

/// P2-17 (SEC-O13): `team.import_board` writes the local board store and `team.answer` reaches
/// the local orchestrator's questions: a remote window refuses each with the one notice, and its
/// key does the same.
#[test]
fn place_remote_window_refuses_team_import_board_and_team_answer() {
    for id in ["team.import_board", "team.answer"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".ai-dev-team/workspace")).unwrap();
        std::fs::write(
            dir.path().join(".ai-dev-team/workspace/02_tasks.md"),
            "# Tasks\n",
        )
        .unwrap();
        let (mut app, _server) = remote_app(dir.path());
        assert!(app.run_command(id, CmdArgs::None));
        assert!(!app.ran.iter().any(|n| n == id), "{id}");
        assert!(app.dialog.is_none(), "{id}");
        assert_eq!(
            notices(&app).matches(&refused("The team board")).count(),
            1,
            "{id}: {}",
            notices(&app)
        );
        assert!(
            !dir.path()
                .join(".ai-dev-team/workspace/board-main.json")
                .exists()
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    app.handle_key(crossterm::event::KeyEvent::new(
        KeyCode::F(11),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(!app.ran.iter().any(|n| n == "team.import_board"));
    assert_eq!(
        notices(&app).matches(&refused("The team board")).count(),
        1,
        "{}",
        notices(&app)
    );
}

// ---- S2: the places of the window -----------------------------------------------------------

use crate::app::Focus;
use crate::places::{InsertError, PlaceId, Places, SshState, SshWorkspace};

/// A tab whose program runs on `place` (a server PTY of an SSH place, or a LOCAL program).
fn fake_tab(place: PlaceId) -> crate::commands::terminal::TermTab {
    let mut t = crate::commands::terminal::TermTab::fake(
        vr_term::Grid::default(),
        "bash",
        vr_term::TermStatus::Running,
    );
    t.set_place(place);
    t
}

/// AC-S2 / SEC-S3: while an SSH place is the active one, every local-only feature is refused
/// (with its notice and before it does anything); on LOCAL the same rules let it run.
#[test]
fn local_only_refused_when_ssh_active() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let ssh = app.window_place();
    assert!(!ssh.is_local());
    assert_eq!(
        app.active_place(),
        ssh,
        "the connect makes its place active"
    );

    let rules: Vec<Where> = place_table::COMMANDS
        .iter()
        .chain(place_table::SLASH)
        .map(|(_, w)| *w)
        .collect();
    assert!(rules.iter().any(|w| matches!(w, Where::LocalOnly(_))));
    for rule in rules {
        let local_only = matches!(rule, Where::LocalOnly(_));
        assert_eq!(
            place::allowed_at(rule, app.active_place()),
            !local_only,
            "{rule:?} with the SSH place active"
        );
        assert!(
            place::allowed_at(rule, PlaceId::LOCAL),
            "{rule:?} with LOCAL active"
        );
        assert_eq!(app.place_allows(rule), !local_only, "{rule:?}");
    }

    // Through the command itself: refused with one notice, nothing opened.
    app.notices.clear();
    assert!(app.run_command("workspace.add_workspace", CmdArgs::None));
    assert!(app.folder_picker.is_none());
    assert_eq!(
        notices(&app)
            .matches(&refused("Opening a local folder"))
            .count(),
        1,
        "{}",
        notices(&app)
    );
}

/// S10a: the guard decides by `active_place()` in a local window with an SSH place: the
/// focused tab of the SSH place refuses a local-only command with the notice, a local tab of
/// the same window lets it run (replaces B5's `old_remote_window_still_refuses_local_only`).
#[test]
fn place_allows_follows_the_active_place() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    let id = app.places.test_add("bob@devbox");
    app.terminal.tabs.push(fake_tab(id));
    app.terminal.tabs.push(fake_tab(PlaceId::LOCAL));
    app.focus = Focus::Terminal;
    app.terminal.active = 0;
    assert_eq!(app.active_place(), id);
    assert!(!app.place_allows(place_table::LOCAL_FOLDER));
    assert!(notices(&app).contains(&refused("Opening a local folder")));
    assert!(app.run_command("team.agent", CmdArgs::None));
    assert!(app.ai.board.is_none());
    assert!(notices(&app).contains(&refused("The team agent view")));
    app.notices.clear();
    app.terminal.active = 1;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    assert!(app.place_allows(place_table::LOCAL_FOLDER));
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
    assert!(!app.is_remote(), "the window itself stays local");
}

/// Explorer focus: the active place is the cursor row's section (plan ssh-ws §1 table). A row
/// of `SSH: bob@devbox` makes the SSH place active: local-only refused, a new terminal and a
/// project search start there, and `last` follows. A local row gives LOCAL back.
#[test]
fn place_explorer_cursor_row_decides_the_active_place() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut app);
    let id = app.places.test_add("bob@devbox");
    app.places
        .ssh_mut(id)
        .unwrap()
        .ws
        .add_checked(PathBuf::from("/nonexistent-s10a/home/bob/p"))
        .unwrap();
    crate::commands::explorer::sync_places(&mut app);
    let row_of = |app: &App, place: PlaceId| {
        app.explorer
            .rows
            .iter()
            .position(|r| r.place == place && !r.header)
            .unwrap_or_else(|| panic!("no row of {place:?}"))
    };
    app.focus = Focus::Explorer;

    app.explorer.cursor = row_of(&app, id);
    app.sync_mode();
    assert_eq!(app.active_place(), id);
    assert_eq!(
        app.places.last, id,
        "note_active_place follows the cursor row"
    );
    assert_eq!(crate::commands::terminal::new_tab_place(&app), id);
    assert_eq!(crate::commands::search::scope_place(&app), id);
    assert!(!app.place_allows(place_table::LOCAL_FOLDER));
    assert!(notices(&app).contains(&refused("Opening a local folder")));
    app.notices.clear();
    // The section's header row is in the place too.
    app.explorer.cursor = app
        .explorer
        .rows
        .iter()
        .position(|r| r.header && r.place == id)
        .unwrap();
    assert_eq!(app.active_place(), id);

    app.explorer.cursor = row_of(&app, PlaceId::LOCAL);
    app.sync_mode();
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    assert_eq!(app.places.last, PlaceId::LOCAL);
    assert_eq!(
        crate::commands::terminal::new_tab_place(&app),
        PlaceId::LOCAL
    );
    assert_eq!(crate::commands::search::scope_place(&app), PlaceId::LOCAL);
    assert!(app.place_allows(place_table::LOCAL_FOLDER));
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
}

/// SSH ids come from a counter and are never reused; only a reserved, free id goes in.
#[test]
fn places_ids_are_never_reused() {
    let mut places = Places::default();
    assert_eq!(places.ids(), vec![PlaceId::LOCAL]);
    assert_eq!(places.last, PlaceId::LOCAL);
    let disconnected = || SshState::Disconnected { gave_up: false };
    let a = places.test_add("bob@a");
    let b = places.test_add("bob@b");
    assert!(!a.is_local() && a != b);
    places.last = a;
    assert_eq!(places.remove(a).map(|s| s.target), Some("bob@a".into()));
    assert_eq!(places.last, PlaceId::LOCAL, "a removed place is not active");
    let c = places.test_add("bob@a");
    assert!(c != a && c != b, "{c:?}");
    assert_eq!(places.ids(), vec![PlaceId::LOCAL, b, c]);

    let local = SshWorkspace::new(PlaceId::LOCAL, "x", "x", [0; 16], disconnected());
    assert_eq!(places.insert(local), Err(InsertError::NotReserved));
    let unreserved = SshWorkspace::new(PlaceId(99), "x", "x", [0; 16], disconnected());
    assert_eq!(places.insert(unreserved), Err(InsertError::NotReserved));
    let again = SshWorkspace::new(b, "x", "x", [0; 16], disconnected());
    assert_eq!(places.insert(again), Err(InsertError::Taken));
    assert_eq!(places.ssh(b).map(|s| s.ws.place()), Some(b));
    // A retired id never comes back, not even for the same target.
    let retired = SshWorkspace::new(a, "bob@a", "x", [0; 16], disconnected());
    assert_eq!(places.insert(retired), Err(InsertError::NotReserved));
    assert!(!places.has(a));
    // A reserved id is good for exactly one place: once removed it is retired too.
    places.remove(c);
    let reused = SshWorkspace::new(c, "bob@c", "x", [0; 16], disconnected());
    assert_eq!(places.insert(reused), Err(InsertError::NotReserved));
    assert_eq!(places.ids(), vec![PlaceId::LOCAL, b]);

    assert!(
        places
            .fs(PlaceId::LOCAL)
            .is_some_and(|f| f.place().is_local())
    );
    assert!(
        places.fs(b).is_none(),
        "a disconnected place has no file system"
    );
    assert!(places.fs(a).is_none(), "a removed place has none");
}

/// The old remote window maps onto one SSH place: its id, its file system under that id, the
/// tabs already open, the recovery prefix; going local again removes it.
#[test]
fn place_become_remote_maps_the_window_onto_one_ssh_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    let (mut app, _) = test_app(&root);
    app.open_path(&root.join("a.txt")).unwrap();
    assert_eq!(app.views[0].place, PlaceId::LOCAL);
    assert_eq!(app.window_place(), PlaceId::LOCAL);

    let (place, _server) = server_place();
    app.become_remote(place).unwrap();
    let id = app.window_place();
    assert_eq!(app.places.all().len(), 1);
    assert_eq!(app.places.window(), Some(id));
    assert_eq!(app.places.last, id, "become_remote makes its place last");
    assert_eq!(app.views[0].place, id, "open tabs are the window's place");
    let fs = app.places.fs(id).expect("a live place");
    assert_eq!(fs.place(), id);
    assert!(app.places.ssh(id).is_some_and(|s| s.is_live()));
    assert_eq!(app.recovery_place_of(id), app.recovery_place());
    assert!(app.recovery_place().is_some());
    assert_eq!(app.recovery_place_of(PlaceId::LOCAL), None);

    let (again, _s2) = server_place();
    assert_eq!(
        app.become_remote(again).err(),
        Some(BecomeRemoteError::AlreadyRemote)
    );
    assert_eq!(app.places.all().len(), 1);

    app.close_doc(0);
    app.workspace = crate::workspace::Workspace::empty();
    assert!(app.become_local());
    assert!(app.places.all().is_empty());
    assert_eq!(app.window_place(), PlaceId::LOCAL);
    assert_eq!(app.places.last, PlaceId::LOCAL);
    assert_eq!(app.places.window(), None);
}

/// USER-13: the active place is decided by code from the focus (plan ssh-ws §1 table).
#[test]
fn place_active_place_follows_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    let (mut app, _) = test_app(&root);
    let ssh = app.places.test_add("bob@devbox");

    // No document: the place last active.
    app.places.last = ssh;
    app.focus = Focus::Editor;
    assert_eq!(app.active_place(), ssh);
    // The AI picker has no place of its own.
    app.focus = Focus::Ai;
    assert_eq!(app.active_place(), ssh);
    // A terminal panel without tabs neither.
    app.focus = Focus::Terminal;
    assert_eq!(app.active_place(), ssh);
    // The explorer of the local window lists LOCAL.
    app.focus = Focus::Explorer;
    assert_eq!(app.active_place(), PlaceId::LOCAL);

    // The active document's place, kept as `last` by the next key or event.
    app.focus = Focus::Editor;
    app.open_path(&root.join("a.txt")).unwrap();
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    assert_eq!(app.places.last, PlaceId::LOCAL);
    app.views[0].place = ssh;
    assert_eq!(app.active_place(), ssh);
    app.sync_mode();
    assert_eq!(app.places.last, ssh);
    // The palette answers for the focus it was opened from.
    app.run_command("app.palette", CmdArgs::None);
    assert_eq!(app.focus, Focus::Palette);
    assert_eq!(app.active_place(), ssh);
    crate::commands::palette::close(&mut app);

    // A terminal tab: a local program is LOCAL.
    app.terminal.tabs.push(fake_tab(PlaceId::LOCAL));
    app.terminal.active = 0;
    app.focus = Focus::Terminal;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    // A place no longer in the window is never active: `last` answers.
    app.places.last = PlaceId::LOCAL;
    app.focus = Focus::Editor;
    app.places.remove(ssh);
    assert_eq!(app.active_place(), PlaceId::LOCAL);
}

/// A server PTY tab and the AI sessions of the old remote window are its place's.
#[test]
fn place_active_place_of_remote_tabs_in_the_old_window() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let ssh = app.window_place();
    app.places.last = PlaceId::LOCAL;
    app.terminal.tabs.push(fake_tab(ssh));
    app.terminal.active = 0;
    app.focus = Focus::Terminal;
    assert_eq!(app.active_place(), ssh);
    app.focus = Focus::Explorer;
    assert_eq!(app.active_place(), ssh);
}

/// Unsaved buffers kept on discard are named with their own place's prefix: LOCAL none, an
/// SSH place its own (plan ssh-ws §2 Recovery, B1).
#[test]
fn place_keep_discarded_names_each_buffer_by_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    std::fs::write(root.join("b.txt"), "b\n").unwrap();
    let (mut app, _) = test_app(&root);
    let rec = dir.path().join("recovery");
    app.recovery_dir = Some(rec.clone());
    app.open_path(&root.join("a.txt")).unwrap();
    app.open_path(&root.join("b.txt")).unwrap();
    let ssh = app.places.test_add("bob@devbox");
    app.views[1].place = ssh;
    app.docs[0].buffer.insert_text("x");
    app.docs[1].buffer.insert_text("y");

    let written = app.keep_discarded(&[0, 1]).unwrap();
    assert_eq!(written.len(), 2, "{written:?}");
    let prefix = app.recovery_place_of(ssh).unwrap();
    let names: Vec<String> = written
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names
            .iter()
            .filter(|n| n.contains(&format!("-{prefix}@")))
            .count(),
        1,
        "{names:?} / {prefix}"
    );
    assert_eq!(
        names.iter().filter(|n| n.contains("ssh-")).count(),
        1,
        "{names:?}"
    );
    // A place gone from the window still gets a server prefix, never a local name.
    app.places.remove(ssh);
    assert!(
        app.recovery_place_of(ssh)
            .is_some_and(|p| p.starts_with("ssh-"))
    );
}

/// Watches and the go-to-file index are routed by place: a place without its own gets none of
/// another place's.
#[test]
fn place_watcher_and_index_are_routed_by_place() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    app.start_watcher();
    let ssh = app.places.test_add("bob@devbox");
    assert!(app.watcher_of(PlaceId::LOCAL).is_some());
    assert!(app.watcher_of(ssh).is_none());
    app.file_index = Some(vr_fs::FileIndex::default());
    assert!(app.file_index_of(PlaceId::LOCAL).is_some());
    assert!(app.file_index_of(ssh).is_none());
}

/// The thin place wrappers of the lifecycle: the old window's place gets `remote.retry`; any
/// other id is told it names no SSH workspace and nothing else happens.
#[test]
fn place_lifecycle_wrappers_act_only_on_their_place() {
    use crate::remote::lifecycle::{close_place_asking, reconnect_place, retry};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    let ssh = app.window_place();
    retry(&mut app);
    let by_retry = notices(&app);
    app.notices.clear();
    reconnect_place(&mut app, ssh);
    assert_eq!(notices(&app), by_retry);

    app.notices.clear();
    let not_remote = crate::i18n::t(crate::i18n::Lang::En, "rleave.not_remote");
    for id in [PlaceId::LOCAL, PlaceId(ssh.0 + 7)] {
        close_place_asking(&mut app, id);
        reconnect_place(&mut app, id);
    }
    assert_eq!(
        notices(&app).matches(not_remote).count(),
        4,
        "{}",
        notices(&app)
    );
    assert!(app.is_remote() && app.dialog.is_none());
}

/// `close_place_asking` on the old window's own place is `remote.disconnect`: two windows in
/// the same state end in the same state, and that state is not the one they started in.
#[test]
fn place_close_place_asking_disconnects_its_own_place() {
    use crate::remote::lifecycle::{close_place_asking, disconnect};
    type Shot = (bool, bool, String, Vec<PathBuf>, usize);
    let shot = |app: &App| -> Shot {
        (
            app.is_remote(),
            app.dialog.is_some(),
            notices(app),
            app.workspace.paths(),
            app.places.all().len(),
        )
    };
    // With a folder open (asks first), and with an empty window (goes local at once).
    for empty in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut by_disconnect, _s1) = remote_app(dir.path());
        let (mut by_close, _s2) = remote_app(dir.path());
        if empty {
            by_disconnect.workspace = crate::workspace::Workspace::empty();
            by_close.workspace = crate::workspace::Workspace::empty();
        }
        let start = shot(&by_close);
        disconnect(&mut by_disconnect);
        let ssh = by_close.window_place();
        close_place_asking(&mut by_close, ssh);
        assert_eq!(shot(&by_close), shot(&by_disconnect), "empty: {empty}");
        assert_ne!(shot(&by_close), start, "empty: {empty}: nothing happened");
    }
}

/// SEC-S8: a place's shown name is the validated target only; without one it is a fixed
/// placeholder, never what the server says about itself.
#[test]
fn place_target_is_the_validated_target_or_a_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _server) = remote_app(dir.path());
    let ssh = app.places.ssh(app.window_place()).unwrap();
    let host = app.remote().unwrap().info().host.clone();
    assert_eq!(ssh.target, crate::places::NO_TARGET);
    assert_ne!(ssh.target, host);

    let (mut app, _) = test_app(dir.path());
    let (place, _server) = server_place();
    app.become_remote(place.with_target("bob@devbox")).unwrap();
    let ssh = app.places.ssh(app.window_place()).unwrap();
    assert_eq!(ssh.target, "bob@devbox");
}

/// P2-13 (SEC-O13): `team.agent` reads local runs only, so a remote window refuses it too.
#[test]
fn place_remote_window_refuses_the_team_agent_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _server) = remote_app(dir.path());
    assert!(app.run_command("team.agent", CmdArgs::None));
    assert!(!app.ran.iter().any(|n| n == "team.agent"));
    assert!(app.ai.board.is_none());
    assert_eq!(
        notices(&app)
            .matches(&refused("The team agent view"))
            .count(),
        1,
        "{}",
        notices(&app)
    );
}

/// AC-S1: the guard follows the focused file's place, both ways; no server-only rule exists.
#[test]
fn place_guard_follows_focused_file_place() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(dir.path());
    let local = dir.path().join("l.txt");
    std::fs::write(&local, "x\n").unwrap();
    app.open_path(&local).unwrap();
    let ssh = app.places.test_add("bob@devbox");
    app.focus = Focus::Editor;
    // local file focused
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    for rule in [
        place_table::LOCAL_FOLDER,
        place_table::REPLACE_FILES,
        place_table::RECENT_WORKSPACES,
    ] {
        assert!(app.place_allows(rule), "{rule:?}");
    }
    assert!(notices(&app).is_empty());
    // the same document tagged as a server file
    app.views[app.active].place = ssh;
    assert_eq!(app.active_place(), ssh);
    for rule in [
        place_table::LOCAL_FOLDER,
        place_table::REPLACE_FILES,
        place_table::RECENT_WORKSPACES,
    ] {
        app.notices.clear();
        assert!(!app.place_allows(rule), "{rule:?}");
        assert_eq!(app.notices.len(), 1);
        assert!(notices(&app).contains("not available in an SSH workspace"));
    }
    // Any/Placed rules still pass on the server file.
    assert!(app.place_allows(place_table::Where::Any));
    assert!(app.place_allows(place_table::Where::Placed));
    // back to the local file: allowed again
    app.views[app.active].place = PlaceId::LOCAL;
    app.notices.clear();
    assert!(app.place_allows(place_table::LOCAL_FOLDER));
    // Table has no server-only variant: every row is Any, Placed or LocalOnly.
    assert!(!app.is_remote());
}
