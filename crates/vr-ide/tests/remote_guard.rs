//! R34: the same-path guard sweep (AC-R17, SEC-R8), skeleton; R35 completes it.
//!
//! A remote window whose folder path string also exists on the local disk as a decoy with its
//! own files, while the server's bytes live elsewhere (`testkit::remote_at`). The process fence
//! is armed by `App::become_remote` (this is an integration binary, so `place::FENCE_ENABLED`
//! holds) and in trap mode, so a refused local path panics even where a caller would swallow the
//! error. Commands run in that window; afterwards:
//! - no fence violation was raised (on any thread: a panic hook records them),
//! - the decoy is unchanged (paths, sizes, mtimes, content hashes),
//! - no local program was started other than ssh / curl (a spy on `PATH` and `SHELL`, and the
//!   process's children in `/proc`),
//! - every `LocalOnly` command showed its "<feature> is not available in an SSH workspace yet".
//!
//! Skeleton limits (R35 removes them): the window's `Workspace` holds no folder yet (adding a
//! server folder to a window is R28; the explorer, file index and watcher go through `App::fs()`
//! in R22), so the folder is opened on the window's `RemoteFs` and the file operations run
//! through `App::fs()` directly; commands not wired to the server yet are on [`PENDING`] with
//! the task that wires them.
//!
//! The fence and the environment are process-wide: every test takes [`LOCK`] first, and sets the
//! environment under it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::{Keymap, Settings};
use vr_core::{Document, motion};
use vr_fs::{SaveHow, WorkspaceFs};
use vr_ide::app::App;
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::commands::CmdArgs;
use vr_ide::commands::registry;
use vr_ide::commands::slash::{ArgKind, SLASH_COMMANDS};
use vr_ide::place::{self, RemotePlace};
use vr_ide::place_table::{self, Where};
use vr_ide::workspace::Workspace;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;
use vr_remote::testkit::{self, ServerHandle};

/// Commands not wired to the server yet, with the task that wires them. The sweep skips them;
/// R35 runs every command and this list goes. A `LocalOnly` command never needs a row here: the
/// guard refuses it before it runs.
const PENDING: &[(&str, &str)] = &[
    ("file.open", "R23"),
    ("terminal.new", "R24"),
    ("terminal.toggle", "R24"),
];

/// Slash commands (by name) not wired to the server yet, as [`PENDING`].
const PENDING_SLASH: &[(&str, &str)] = &[("run", "R24")];

/// Local programs a remote window may start: the ssh connection and the helper download.
const ALLOWED_PROGRAMS: &[&str] = &["ssh", "curl"];

/// Names the spy answers to on `PATH` (anything else is not found, so it cannot run either).
const SPIED: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "git",
    "rg",
    "grep",
    "find",
    "ssh",
    "curl",
    "claude",
    "codex",
    "xdg-open",
    "gio",
    "open",
    "code",
    "env",
    "which",
    "nproc",
    "mkfifo",
    "wl-copy",
    "wl-paste",
    "xclip",
    "xsel",
    "notify-send",
    "less",
    "vi",
    "vim",
    "nano",
];

static LOCK: Mutex<()> = Mutex::new(());
static VIOLATIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HOOK: Once = Once::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Records every fence violation, on whichever thread it panics.
fn record_violations() {
    HOOK.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let msg = info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            // Only the fence's own panic: a failed assertion that quotes one is not another.
            if msg.starts_with("fence violation:") {
                lock(&VIOLATIONS).push(msg);
            }
            default(info);
        }));
    });
}

fn take_violations() -> Vec<String> {
    std::mem::take(&mut *lock(&VIOLATIONS))
}

// ---- the local machine ----------------------------------------------------------------------

/// A file tree as it stands: per entry its kind, size, mtime and a content hash.
type Snapshot = BTreeMap<PathBuf, (char, u64, SystemTime, u64)>;

fn snapshot(dir: &Path) -> Snapshot {
    fn walk(dir: &Path, out: &mut Snapshot) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            let m = std::fs::symlink_metadata(&p).unwrap();
            let mtime = m.modified().unwrap();
            if m.file_type().is_symlink() {
                let target = std::fs::read_link(&p).unwrap();
                out.insert(
                    p,
                    ('l', 0, mtime, hash(target.as_os_str().as_encoded_bytes())),
                );
            } else if m.is_dir() {
                out.insert(p.clone(), ('d', 0, mtime, 0));
                walk(&p, out);
            } else {
                let bytes = std::fs::read(&p).unwrap();
                out.insert(p, ('f', m.len(), mtime, hash(&bytes)));
            }
        }
    }
    let mut out = Snapshot::new();
    let m = std::fs::symlink_metadata(dir).unwrap();
    out.insert(dir.to_path_buf(), ('d', 0, m.modified().unwrap(), 0));
    walk(dir, &mut out);
    out
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// What differs between two snapshots, one line per path.
fn changes(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    for (p, v) in before {
        match after.get(p) {
            None => out.push(format!("removed {}", p.display())),
            Some(w) if w != v => out.push(format!("changed {}", p.display())),
            _ => {}
        }
    }
    for p in after.keys().filter(|p| !before.contains_key(*p)) {
        out.push(format!("created {}", p.display()));
    }
    out
}

/// Programs this process started that are still its children (running or not yet reaped).
fn children() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for t in tasks.flatten() {
        let Ok(list) = std::fs::read_to_string(t.path().join("children")) else {
            continue;
        };
        for pid in list.split_whitespace() {
            let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let argv: Vec<String> = cmd
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            out.push(format!("pid {pid}: {}", argv.join(" ")));
        }
    }
    out
}

fn program_name(line: &str) -> &str {
    let first = line.split(' ').next().unwrap_or("");
    first.rsplit('/').next().unwrap_or(first)
}

/// The test's local machine: a home, vr-ide's own config and state folders, the spy, and the
/// decoy folder whose path string the server also serves.
struct Machine {
    _tmp: tempfile::TempDir,
    decoy: PathBuf,
    /// The server's file system root (`fs_prefix`): the server's copy of `decoy` lives at
    /// `prefix + decoy`.
    prefix: PathBuf,
    server_dir: PathBuf,
    spy_log: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let home = base.join("home");
        let config = home.join(".config/vr-ide");
        let state = home.join(".local/state/vr-ide");
        let decoy = home.join("work/shop");
        let prefix = base.join("host");
        let server_dir = base.join("install");
        let spy = base.join("spy");
        let spy_log = base.join("spy.log");
        for d in [&config, &state, &decoy, &prefix, &server_dir, &spy] {
            std::fs::create_dir_all(d).unwrap();
        }

        // The decoy: same names as the server's folder, other bytes.
        std::fs::write(decoy.join("a.txt"), "local a\n").unwrap();
        std::fs::create_dir_all(decoy.join("src")).unwrap();
        std::fs::write(decoy.join("src/main.rs"), "fn local() {}\n").unwrap();
        std::fs::write(decoy.join(".gitignore"), "target\n").unwrap();
        std::os::unix::fs::symlink("a.txt", decoy.join("link")).unwrap();

        let served = prefix.join(decoy.strip_prefix("/").unwrap());
        std::fs::create_dir_all(served.join("src")).unwrap();
        std::fs::write(served.join("a.txt"), "server a\n").unwrap();
        std::fs::write(served.join("src/main.rs"), "fn server() {}\n").unwrap();

        // The spy: records its name and arguments, starts nothing, fails.
        let script = spy.join("spy");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n{{ printf '%s' \"${{0##*/}}\"; for a in \"$@\"; do printf ' %s' \"$a\"; done; printf '\\n'; }} >> '{}'\nexit 1\n",
                spy_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        for name in SPIED {
            std::os::unix::fs::symlink(&script, spy.join(name)).unwrap();
        }

        // SAFETY: every test of this binary holds LOCK while it sets or reads the environment,
        // and the threads of an earlier test's windows are ended before it releases LOCK.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("VR_IDE_CONFIG_DIR", &config);
            std::env::set_var("VR_IDE_STATE_DIR", &state);
            std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
            std::env::set_var("XDG_STATE_HOME", home.join(".local/state"));
            std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
            std::env::set_var("XDG_CACHE_HOME", home.join(".cache"));
            std::env::set_var("PATH", &spy);
            std::env::set_var("SHELL", spy.join("sh"));
            std::env::remove_var("CLAUDE_CONFIG_DIR");
            std::env::remove_var("CODEX_HOME");
        }
        record_violations();
        Machine {
            _tmp: tmp,
            decoy,
            prefix,
            server_dir,
            spy_log,
        }
    }

    /// The server's copy of a path the window names.
    fn served(&self, path: &Path) -> PathBuf {
        self.prefix.join(path.strip_prefix("/").unwrap())
    }

    fn spawned(&self) -> Vec<String> {
        std::fs::read_to_string(&self.spy_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

// ---- the remote window ----------------------------------------------------------------------

/// The server and its file system, shared by the windows of one test.
struct Host {
    remote: Remote,
    fs: Arc<RemoteFs>,
    /// The folder as the server named it (the decoy's path string).
    root: PathBuf,
    _handle: ServerHandle,
}

impl Host {
    fn serving(m: &Machine) -> Host {
        let (remote, handle) = testkit::remote_at(&m.server_dir, &m.prefix);
        let fs = Arc::new(RemoteFs::new(remote.clone()));
        let root = fs.open_root(&m.decoy).expect("the server opens the folder");
        assert_eq!(
            root, m.decoy,
            "same-path case: the server names the decoy's path"
        );
        Host {
            remote,
            fs,
            root,
            _handle: handle,
        }
    }

    /// A new window, turned remote on this server; the fence is armed and in trap mode.
    fn window(&self) -> App {
        let mut app = App::with_workspace(
            Workspace::empty(),
            Keymap::load(None).0,
            Settings::default(),
            Box::new(MemoryClipboard::new()),
        );
        app.enter_settle = Duration::ZERO;
        app.enter_repeat_gap = Duration::ZERO;
        app.keyboard_enhanced = true;
        let fs: Arc<dyn WorkspaceFs> = self.fs.clone();
        app.become_remote(RemotePlace::new(self.remote.clone(), fs))
            .expect("the window turns remote");
        assert!(
            vr_core::fence::armed(),
            "an integration binary arms the fence"
        );
        vr_core::fence::set_trap(true);
        app
    }
}

fn draw(app: &mut App) {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| vr_ide::ui::render(f, app)).unwrap();
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Ends what a window started: terminals and agents.
fn close(mut app: App) {
    vr_ide::commands::terminal::shutdown(&mut app);
    vr_ide::ai::shutdown(&mut app);
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// The refusal text of a `LocalOnly` rule, when `rule` is one.
fn refusal(app: &App, rule: Where) -> Option<String> {
    match rule {
        Where::LocalOnly(feature) => Some(place::not_available(app.lang(), feature)),
        _ => None,
    }
}

/// The notice a step must show, when it must show one.
type NoticeRule = dyn Fn(&App) -> Option<String>;

/// One step of the sweep: `act` runs in a fresh remote window, then every alarm is read.
/// Returns what went wrong, empty when nothing did.
fn sweep_step(
    m: &Machine,
    host: &Host,
    what: &str,
    expect_notice: Option<&NoticeRule>,
    act: &dyn Fn(&mut App),
) -> Vec<String> {
    let _ = take_violations();
    let before = snapshot(&m.decoy);
    let spawned = m.spawned().len();
    let mut app = host.window();
    let ran = catch_unwind(AssertUnwindSafe(|| {
        draw(&mut app);
        act(&mut app);
        app.tick(Instant::now());
        draw(&mut app);
    }));
    let mut wrong = Vec::new();
    if let Err(p) = &ran {
        let msg = p
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        if !msg.contains(vr_core::fence::VIOLATION) {
            wrong.push(format!("{what}: panicked: {msg}"));
        }
    }
    if let Some(expect) = expect_notice
        && let Some(text) = expect(&app)
        && ran.is_ok()
        && !notices(&app).contains(&text)
    {
        wrong.push(format!(
            "{what}: no notice {text:?}, got {:?}",
            notices(&app)
        ));
    }
    let kids = children();
    let _ = catch_unwind(AssertUnwindSafe(|| close(app)));
    for v in take_violations() {
        wrong.push(format!("{what}: {v}"));
    }
    for line in m.spawned().iter().skip(spawned) {
        if !ALLOWED_PROGRAMS.contains(&program_name(line)) {
            wrong.push(format!("{what}: started a local program: {line}"));
        }
    }
    for k in kids {
        let name = k.split(": ").nth(1).map(program_name).unwrap_or("");
        if !ALLOWED_PROGRAMS.contains(&name) {
            wrong.push(format!("{what}: a local child process: {k}"));
        }
    }
    for c in changes(&before, &snapshot(&m.decoy)) {
        wrong.push(format!("{what}: local decoy {c}"));
    }
    wrong
}

fn pending(id: &str, table: &[(&str, &str)]) -> bool {
    table.iter().any(|(p, _)| *p == id)
}

// ---- the sweep ------------------------------------------------------------------------------

/// AC-R17, SEC-R8: every registered command (not on [`PENDING`]) runs in the remote window,
/// once without an argument and once with a path inside the decoy; nothing local is read,
/// written or started, and a `LocalOnly` command shows its notice.
#[test]
fn remote_guard_sweep_every_registered_command() {
    let _g = lock(&LOCK);
    let m = Machine::new();
    let host = Host::serving(&m);
    let target = host.root.join("a.txt");
    let mut wrong = Vec::new();
    for spec in registry::all_commands() {
        let id = spec.name;
        if pending(id, PENDING) {
            continue;
        }
        let rule = place_table::command(id);
        let expect = move |app: &App| refusal(app, rule);
        for args in [CmdArgs::None, CmdArgs::Path(target.clone())] {
            let what = format!("{id} {args:?}");
            wrong.extend(sweep_step(&m, &host, &what, Some(&expect), &|app| {
                app.run_command(id, args.clone());
            }));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AC-R17, SEC-R8: every slash command (not on [`PENDING_SLASH`]) typed in the command line
/// of the remote window with representative arguments (none, a path inside the decoy, the first
/// choice), then Enter.
#[test]
fn remote_guard_sweep_every_slash_command() {
    let _g = lock(&LOCK);
    let m = Machine::new();
    let host = Host::serving(&m);
    let inside = host.root.join("a.txt").display().to_string();
    let mut wrong = Vec::new();
    for c in SLASH_COMMANDS {
        if pending(c.name, PENDING_SLASH) {
            continue;
        }
        let args: Vec<String> = match c.arg {
            ArgKind::None => vec![String::new()],
            ArgKind::Path { .. } => vec![String::new(), inside.clone(), "a.txt".into()],
            ArgKind::Choice(list) => {
                let mut v = vec![String::new()];
                v.extend(list.iter().take(1).map(|s| s.to_string()));
                v
            }
            _ => vec![String::new(), "1".into(), inside.clone()],
        };
        for arg in args {
            let line = format!("/{} {arg}", c.name).trim_end().to_string();
            let rule = place_table::slash(c.name, &arg);
            let expect = move |app: &App| refusal(app, rule);
            wrong.extend(sweep_step(&m, &host, &line, Some(&expect), &|app| {
                app.run_command("app.palette", CmdArgs::None);
                for ch in line.chars() {
                    key(app, KeyCode::Char(ch));
                }
                key(app, KeyCode::Enter);
            }));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AC-R17: the file operations of the window go to the server's copy: open shows the server's
/// bytes, save, create, rename, copy and delete change the server's folder, the decoy stays as
/// it was. (Through `App::fs()` until R22 / R23 route the explorer and the editor to it.)
#[test]
fn remote_guard_file_operations_reach_the_server_only() {
    let _g = lock(&LOCK);
    let m = Machine::new();
    let host = Host::serving(&m);
    let root = host.root.clone();
    let wrong = sweep_step(&m, &host, "file operations", None, &|app| {
        let fs = app.fs();
        let path = root.join("a.txt");
        let mut doc: Document = fs.open_doc(&path, 1 << 20, false).expect("open");
        assert_eq!(doc.buffer.text().to_string(), "server a\n");
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("saved\n");
        fs.save_doc(&mut doc, SaveHow::Checked).expect("save");
        fs.create_file(&root.join("new.txt")).expect("create");
        fs.create_dir(&root.join("made")).expect("mkdir");
        fs.rename(&root.join("new.txt"), &root.join("made/moved.txt"))
            .expect("rename");
        fs.copy(&root.join("src/main.rs"), &root.join("copy.rs"))
            .expect("copy");
        let gone = fs.delete(&[root.join("copy.rs")]);
        assert!(gone.iter().all(|(_, r)| r.is_ok()), "{gone:?}");
        let names: Vec<OsString> = fs
            .children(&root, &root, true, true)
            .expect("list")
            .into_iter()
            .map(|n| OsString::from(n.name()))
            .collect();
        assert!(names.contains(&OsString::from("made")), "{names:?}");
        assert!(!names.contains(&OsString::from("link")), "{names:?}");
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let served = m.served(&root);
    assert_eq!(
        std::fs::read_to_string(served.join("a.txt")).unwrap(),
        "server a\nsaved\n"
    );
    assert!(served.join("made/moved.txt").is_file());
    assert!(!served.join("copy.rs").exists());
    assert_eq!(
        std::fs::read_to_string(m.decoy.join("a.txt")).unwrap(),
        "local a\n"
    );
}

// ---- the alarms themselves ------------------------------------------------------------------

/// The sweep's alarms go off: a fenced lower-crate call on a decoy path is a recorded violation
/// and writes nothing, a direct `std::fs` write shows in the decoy snapshot, and a program
/// started by name is caught by the spy.
#[test]
fn remote_guard_alarms_catch_a_local_write_and_a_local_spawn() {
    let _g = lock(&LOCK);
    let m = Machine::new();
    let host = Host::serving(&m);
    let decoy = m.decoy.clone();

    let fenced = sweep_step(&m, &host, "fenced", None, &|_| {
        let _ = vr_fs::ops::create_file(&decoy.join("x.txt"));
    });
    assert!(
        fenced.iter().any(|w| w.contains(vr_core::fence::VIOLATION)),
        "{fenced:?}"
    );
    assert!(!decoy.join("x.txt").exists());

    let raw = sweep_step(&m, &host, "raw", None, &|_| {
        std::fs::write(decoy.join("a.txt"), "overwritten\n").unwrap();
    });
    assert!(
        raw.iter().any(|w| w.contains("local decoy changed")),
        "{raw:?}"
    );
    std::fs::write(decoy.join("a.txt"), "local a\n").unwrap();

    let spawn = sweep_step(&m, &host, "spawn", None, &|_| {
        let _ = std::process::Command::new("git").arg("status").status();
    });
    assert!(
        spawn
            .iter()
            .any(|w| w.contains("started a local program: git status")),
        "{spawn:?}"
    );

    let allowed = sweep_step(&m, &host, "ssh", None, &|_| {
        let _ = std::process::Command::new("ssh").arg("-V").status();
    });
    assert!(allowed.is_empty(), "{allowed:?}");

    let quiet = sweep_step(
        &m,
        &host,
        "missing notice",
        Some(&|_| Some("never shown".into())),
        &|_| {},
    );
    assert!(quiet.iter().any(|w| w.contains("no notice")), "{quiet:?}");
}

/// The skeleton's skip lists stay honest: each row names a registered command that the guard
/// lets through (a `LocalOnly` command is refused before it runs and needs no wiring) and the
/// task that wires it.
#[test]
fn remote_guard_pending_rows_name_live_commands() {
    let ids = registry::command_names();
    for (id, task) in PENDING {
        assert!(ids.contains(id), "{id}: not a registered command");
        assert!(
            !matches!(place_table::command(id), Where::LocalOnly(_)),
            "{id}: LocalOnly, so the sweep runs it"
        );
        assert!(task.starts_with('R'), "{id}: {task}");
    }
    for (name, task) in PENDING_SLASH {
        assert!(
            SLASH_COMMANDS.iter().any(|c| c.name == *name),
            "/{name}: not a slash command"
        );
        assert!(task.starts_with('R'), "/{name}: {task}");
    }
}
