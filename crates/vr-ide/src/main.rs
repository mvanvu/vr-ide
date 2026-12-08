use std::io::{self, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use vr_ide::app::App;
use vr_ide::frontend::{self, Crossterm, Frontend, restore_terminal};
use vr_ide::{cli, clipboard, detach, event_loop, recovery, reload, session, ui};

fn main() -> Result<()> {
    let mut argv = std::env::args_os();
    let argv0 = argv.next().unwrap_or_default();
    let mut args: Vec<_> = argv.collect();
    // A login launcher left by an earlier version (a claude it started runs `$BROWSER <url>`):
    // known by its own name, before everything else; under that name the editor never starts.
    match cli::login_launcher(&argv0, &args) {
        cli::LauncherCall::No => {}
        cli::LauncherCall::Refused => {
            eprintln!("vr-ide: a login launcher takes exactly one argument");
            std::process::exit(2);
        }
        cli::LauncherCall::Run(l) => {
            let code = vr_ide::ai::login::run_launcher(&l.state, &l.tool, &l.account, &l.target);
            std::process::exit(code);
        }
    }
    // An IDE reload asks the binary it will start whether it takes the reload (D116): the
    // answer only, nothing else starts.
    if let Some(reply) = reload::probe_reply(&args) {
        println!("{reply}");
        return Ok(());
    }
    // claude's statusLine helper (SEC-23): before the panic hook, session, config and terminal.
    if let Some(report) = cli::ai_statusline(&args) {
        std::process::exit(vr_ide::ai::usage::run_helper(&report));
    }
    // A hook flag an older vr-ide wrote into a still running claude's settings: no answer.
    if cli::retired_hook(&args) {
        std::process::exit(0);
    }
    // The workspace grant's PreToolUse hook (P4-6): the same place, nothing else is loaded.
    if let Some(roots) = cli::ai_roots_hook(&args) {
        std::process::exit(vr_ide::ai::roots::run_hook(&roots));
    }
    // codex's notify program (SEC-32): the same place, the same rules.
    if let Some((report, payload)) = cli::ai_codex_notify(&args) {
        std::process::exit(vr_ide::ai::usage::run_codex_notify(&report, &payload));
    }
    // The supervision shim vr-ide puts in front of heavy and worker children (SEC-O8).
    if let Some(rest) = cli::orch_shim(&args) {
        std::process::exit(vr_ide::orch::shim::main(rest));
    }
    // The team MCP bridge claude runs as its `vr-ide-team` server: stdio relayed to the socket.
    if let Some(socket) = cli::mcp_bridge(&args) {
        std::process::exit(vr_ide::orch::mcp::bridge_main(&socket));
    }
    match cli::desktop_action(&args) {
        Ok(Some(action)) => {
            let result = match action {
                cli::DesktopAction::Install => vr_ide::desktop::run_install(),
                cli::DesktopAction::Uninstall => vr_ide::desktop::run_uninstall(),
            };
            match result {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("vr-ide: {e:#}");
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        Ok(None) => {}
        Err(e) => {
            eprintln!("vr-ide: {e}");
            std::process::exit(2);
        }
    }
    // The most recently installed vr-ide runs (D-WS2-25): a package or source install newer
    // than this binary takes over with the same argv, before anything is opened or locked.
    let prefer = vr_config::Settings::load(Some(&vr_config::config_dir().join("settings.toml")))
        .0
        .prefer_newest_install;
    if let Some(target) = vr_ide::newest::start_target(prefer) {
        let e = vr_ide::newest::exec(&target, &argv0, &args);
        eprintln!(
            "vr-ide: cannot start the newer install {}: {e}",
            target.path.display()
        );
    }
    // The editor starts here: remember the binary's own file, so a remote connect after an
    // upgrade replaced it says "restart" instead of blaming the newer packaged helper (PK4).
    vr_remote::builds::note_exe_at_start();
    // Before anything is listed, walked or opened: the AI account folders never are (SEC-16).
    vr_ide::ai::accounts::protect(&vr_config::state_dir());
    // The window process a launcher started (D95): it reports to the launcher until it shows.
    let detached = detach::take_child_flag(&mut args);
    if detached {
        detach::become_child(vr_config::state_dir().join(detach::LOG_NAME));
    }
    // Every editor form takes `--tui` and `--foreground`; the helper forms above never open a
    // window.
    let tui_flag = cli::take_tui_flag(&mut args);
    let foreground = detach::take_foreground_flag(&mut args);
    let ui = cli::choose_ui(
        tui_flag,
        cfg!(feature = "window"),
        cli::display_available(|k| std::env::var_os(k)),
    );
    let mut window = ui == cli::Ui::Window;
    if detached && !window {
        detach::start_error("no display to open the window on");
    }
    // An IDE reload's new vr-ide (D116): the window state comes from the reload file.
    let reloaded_from = match reload::take_flag(&mut args) {
        Ok(pid) => pid,
        Err(e) => {
            eprintln!("vr-ide: {e}");
            std::process::exit(2);
        }
    };
    // Reload files older than a day (a younger one stays for its recovery command).
    reload::sweep(&vr_config::state_dir(), std::time::SystemTime::now());
    let launch = if reloaded_from.is_some() {
        cli::Launch {
            workspace: vr_ide::workspace::Workspace::empty(),
            open_files: Vec::new(),
            notices: Vec::new(),
            session: false,
        }
    } else {
        match cli::resolve(&args, &std::env::current_dir()?) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("vr-ide: {e}");
                std::process::exit(2);
            }
        }
    };
    // Bad arguments are reported above, in the terminal; from here the window runs in a
    // process of its own and this one returns the prompt once the window shows (D95).
    let smoke = std::env::var_os("VR_IDE_EXIT_AFTER_FIRST_FRAME").is_some();
    if !detached && detach::wanted(window, foreground, smoke, detach::on_terminal()) {
        match leave_terminal(&args) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("vr-ide: {e}; running in the terminal instead");
                window = false;
            }
        }
    }
    // The display connection comes before the session lock and restore: a display that does
    // not answer (a stale DISPLAY under ssh or tmux) is a start error before any terminal or
    // saved AI conversation is resumed, so the terminal UI that takes over resumes them once.
    #[cfg(feature = "window")]
    let mut display = None;
    #[cfg(feature = "window")]
    if window {
        match vr_window::app::connect() {
            Ok(d) => display = Some(d),
            Err(e) if detached => detach::start_error(&e.to_string()),
            Err(e) => {
                eprintln!("vr-ide: {e}; running in the terminal instead");
                window = false;
            }
        }
    }

    if window {
        // The window draws any colour, whatever COLORTERM the launcher had.
        vr_ide::theme::ColorDepth::use_true_color();
    }
    recovery::install_panic_hook(vr_config::state_dir().join("recovery"), restore_if_entered);
    // SEC-T7: old team copies go only at start, on a detached thread (start never waits on
    // its /proc scan); a copy named in a running process's `--plugin-dir` stays.
    drop(vr_ide::ai::team::cleanup_at_start(&vr_config::state_dir()));
    // A5: a launch without a terminal (the desktop icon) has the session's PATH; the login
    // shell's is read meanwhile, for the agents. A terminal launch, the window process it
    // detached included (W1 detaches only from a terminal), keeps the terminal's PATH.
    let login_path = vr_ide::ai::spawn::LoginPath::for_launch(
        detach::is_child() || detach::on_terminal(),
        std::env::var_os("SHELL"),
        session::home_dir(),
    );

    let cli::Launch {
        workspace,
        open_files,
        notices,
        session: keep_session,
    } = launch;
    // `--session` only (D2): lock and read the saved session, which names the roots.
    let (workspace, restore) = if let Some(pid) = reloaded_from {
        let started = session::start_reload(&vr_config::state_dir(), pid);
        (started.workspace, Some(started.restore))
    } else if keep_session {
        let started = session::start(&vr_config::state_dir());
        (started.workspace, Some(started.restore))
    } else {
        (workspace, None)
    };
    // The window has no OSC 52 fallback: there is no terminal to read it.
    let clipboard: Box<dyn clipboard::Clipboard> = if window {
        Box::new(clipboard::WindowClipboard::new())
    } else {
        clipboard::system()
    };
    let (mut app, warnings) = App::load_workspace(workspace, clipboard);
    app.ai.login_path = login_path;
    if !window {
        enter_terminal(&app)?;
    }
    app.report_config(warnings);
    for n in notices {
        app.warn(n.message(app.lang()));
    }
    app.start_watcher();
    if let Some(restore) = restore {
        session::restore(&mut app, restore);
        // After the roots: a saved agent reopens only in one of them.
        vr_ide::ai::restore::from_session(&mut app);
    }
    for file in &open_files {
        if let Err(e) = app.open_path(file) {
            app.error(e.to_string());
        }
    }

    #[cfg(feature = "window")]
    if let Some(display) = display {
        let recovery_dir = vr_config::state_dir().join("recovery");
        match vr_ide::window_frontend::run(display, &mut app, &recovery_dir) {
            Ok(run) => {
                let result = event_loop::exit_with(
                    run.result,
                    &mut app,
                    &recovery_dir,
                    &mut restore_if_entered,
                    &mut || run.sigterm.enable(),
                    vr_ide::commands::search::EXIT_WAIT,
                );
                return restart_if_reloading(result, app, reload::Mode::Window);
            }
            // The launcher, still in the terminal, runs the terminal UI instead.
            Err(e) if detach::is_child() => detach::start_error(&e.to_string()),
            Err(e) => {
                eprintln!("vr-ide: {e}; running in the terminal instead");
                app.clipboard = clipboard::system();
                vr_ide::theme::ColorDepth::use_terminal_depth();
                enter_terminal(&app)?;
            }
        }
    }

    let result = run(&mut app);
    // Terminal and recovery first, then the bounded wait for a project replace, then the
    // exit messages (readable now that the alternate screen is gone).
    let result = event_loop::exit(
        result,
        &mut app,
        &vr_config::state_dir().join("recovery"),
        &mut restore_if_entered,
        vr_ide::commands::search::EXIT_WAIT,
    );
    restart_if_reloading(result, app, reload::Mode::Tui)
}

/// After the exit sequence of a reload (D116): the App is dropped (every lock and socket let
/// go), then the new vr-ide starts (the terminal UI is replaced in the same terminal). A start
/// that still fails is reported with the command that restores the window by hand.
fn restart_if_reloading(result: Result<()>, app: App, mode: reload::Mode) -> Result<()> {
    let mut launcher = reload::System {
        log: vr_config::state_dir().join(detach::LOG_NAME),
    };
    reload::finish(app, result, mode, &mut launcher)
}

/// Starts the window in a process of its own session and waits until it shows: then this
/// process exits 0 (the prompt is back). `Err`: the window could not start (the caller runs
/// the terminal UI). A window process that ends before showing ends this one with its status.
fn leave_terminal(args: &[std::ffi::OsString]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find vr-ide's own path: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(detach::CHILD_FLAG).args(args);
    match detach::launch(cmd) {
        Ok(detach::Started::Shown(_)) => std::process::exit(0),
        Ok(detach::Started::StartError(e)) => Err(e),
        Ok(detach::Started::Ended(status)) => {
            // Its own messages (a panic, recovery) already went to this terminal.
            if !status.success() {
                eprintln!("vr-ide: the window ended before it showed ({status})");
            }
            std::process::exit(status.code().unwrap_or(1))
        }
        Err(e) => Err(format!("cannot start the window process: {e}")),
    }
}

/// Set once the terminal UI took the terminal: a window run never touches the terminal it was
/// started from, on exit or in the panic hook.
static IN_TERMINAL: AtomicBool = AtomicBool::new(false);

fn enter_terminal(app: &App) -> io::Result<()> {
    IN_TERMINAL.store(true, Ordering::SeqCst);
    frontend::enter_terminal(&app.title())?;
    recovery::GLOBAL.set_tui_active(true);
    Ok(())
}

fn restore_if_entered() {
    if IN_TERMINAL.load(Ordering::SeqCst) {
        restore_terminal();
    }
}

fn run(app: &mut App) -> Result<()> {
    let mut terminal: Terminal<CrosstermBackend<Stdout>> =
        Terminal::new(CrosstermBackend::new(io::stdout()))?;
    // The first frame goes out before the keyboard query: a terminal that never answers it
    // makes crossterm wait up to 2 s.
    terminal.draw(|f| ui::render(f, app))?;
    if std::env::var_os("VR_IDE_EXIT_AFTER_FIRST_FRAME").is_some() {
        return Ok(());
    }
    // After the first frame: the index walks the project tree in the background; the folder
    // watches are one per shown folder.
    app.watch_root();
    app.start_index();
    app.start_git();
    app.remember_workspace();
    let mut frontend = Crossterm::stdout(frontend::enhance_keyboard());
    // Without the kitty protocol the startup notice lists the keys that cannot be told apart.
    app.report_keyboard(frontend.keyboard_enhanced());
    event_loop::run(&mut terminal, &mut frontend, app)
}
