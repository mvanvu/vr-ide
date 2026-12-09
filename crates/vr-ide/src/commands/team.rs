//! Team orchestration commands (P2-11). Every command added here needs a row in
//! [`crate::place_table`].

use super::dialog::DialogAction;
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::App;
use crate::orch::runtime::Role;
use crate::ui::dialog::{DialogWidget, PromptDialog};
use crate::ui::safe_text::sanitize;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "team.board",
        title: "Team: Show Board",
        run: board,
    },
    CommandSpec {
        name: "team.agent",
        title: "Team: Show Agent",
        run: agent,
    },
    CommandSpec {
        name: "team.import_board",
        title: "Team: Import Board",
        run: import_board,
    },
    CommandSpec {
        name: "team.answer",
        title: "Team: Answer Question",
        run: answer,
    },
    CommandSpec {
        name: "team.report",
        title: "Team: Run Report",
        run: report,
    },
    CommandSpec {
        name: "team.monitor",
        title: "Team: Show Monitor",
        run: monitor,
    },
    CommandSpec {
        name: "team.monitor_toggle",
        title: "Team: Monitor On/Off",
        run: monitor_toggle,
    },
    CommandSpec {
        name: "team.monitor_destination",
        title: "Team: Monitor Proposal Destination",
        run: monitor_destination,
    },
];

/// `Team: Show Monitor` (M8, AC-M8): the read-only Monitor view in the AI panel. Local-only like
/// the board: the place table refuses it in a remote window, and while an SSH place is the
/// active one the view is refused with the same notice.
fn monitor(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.monitor") {
        crate::ai::monitor_tab::close(app);
        return Ok(());
    }
    crate::ai::monitor_tab::show(app);
    Ok(())
}

/// `Team: Monitor On/Off` (M8, AC-M1, SEC-M10): flips the repo's monitor switch; the only writer
/// of it. Local-only (AC-M14); only the orchestrating vr-ide writes.
fn monitor_toggle(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.monitor_toggle") {
        return Ok(());
    }
    crate::ai::monitor_tab::toggle(app);
    Ok(())
}

/// `/team monitor on|off`: the switch of `Team: Monitor On/Off` with the value given. The same
/// place rule as the command.
pub(crate) fn monitor_set(app: &mut App, on: bool) {
    if refused_while_ssh_active(app, "team.monitor_toggle") {
        return;
    }
    crate::ai::monitor_tab::switch(app, Some(on));
}

/// `Team: Monitor Proposal Destination` (M9, AC-M12): switches the selected text proposal of the
/// shown Monitor view between the ai-dev-team repository (D1) and a user-level override (D2); it
/// is checked again on the other base and re-hashed before approve can run. Local-only (AC-M14).
fn monitor_destination(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.monitor_destination") {
        return Ok(());
    }
    crate::ai::monitor_tab::destination(app);
    Ok(())
}

/// `Team: Run Report` (R1, AC-T15): rebuilds `.ai-dev-team/workspace/run-report.md` from the
/// board and vr-ide's own run log and opens it. Local-only: the place table refuses it in a
/// remote window and while an SSH place is active.
fn report(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.report") {
        return Ok(());
    }
    if let Err(e) = crate::ai::run_report::command(app) {
        app.warn(e);
    }
    Ok(())
}

/// Longest question text shown in the answer prompt (the Board tab shows it whole).
const PROMPT_QUESTION: usize = 300;

/// `Team: Show Board`: the read-only task board in the AI panel. Local-only: the place table
/// (`team.board`) refuses it in a remote window with the one "not available in an SSH
/// workspace" notice before this runs.
fn board(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.board") {
        crate::ai::board_tab::close(app);
        return Ok(());
    }
    crate::ai::board_tab::show(app);
    Ok(())
}

/// `Team: Show Agent` (P2-13): one worker's stream in the AI panel. Local-only like the board.
fn agent(app: &mut App, _: CmdArgs) -> CmdResult {
    if refused_while_ssh_active(app, "team.agent") {
        crate::ai::board_tab::close(app);
        return Ok(());
    }
    crate::ai::agent_tab::show(app);
    Ok(())
}

/// The team is local-only (plan ssh-ws §3): while an SSH place is the active one (its document,
/// terminal or AI session) the command is refused with the place table's own notice, so the view
/// never sits over a server session. Only commands ask: session restore reopens a saved view
/// without this check.
fn refused_while_ssh_active(app: &mut App, command: &str) -> bool {
    let rule = crate::place_table::command(command);
    if let crate::place_table::Where::LocalOnly(feature) = rule
        && !crate::place::allowed_at(rule, app.active_place())
    {
        app.warn(crate::place::not_available(app.lang(), feature));
        return true;
    }
    false
}

/// `Team: Import Board` (AC-O1): imports the markdown boards of `.ai-dev-team/workspace/` into
/// their JSON even while rows are in progress (the open refuses that and names this command).
/// Only the orchestrating vr-ide writes boards: a second instance on the repo (read-only
/// viewer, AC-O12) refuses with one notice and writes nothing.
fn import_board(app: &mut App, _: CmdArgs) -> CmdResult {
    // place: local-only (SEC-O13).
    // The team is local-only (plan ssh-ws §3): refused while an SSH place is the active one,
    // with the table's own notice, before the board store is touched.
    let rule = crate::place_table::command("team.import_board");
    if let crate::place_table::Where::LocalOnly(feature) = rule
        && !crate::place::allowed_at(rule, app.active_place())
    {
        app.warn(crate::place::not_available(app.lang(), feature));
        return Ok(());
    }
    let done = match app.orch.get_mut() {
        None => None,
        Some(o) if o.role() == Role::Viewer => Some(None),
        Some(o) => Some(o.import_boards()),
    };
    let note = match done {
        None => app.t("team.import_none").to_string(),
        Some(None) => app.t("team.import_viewer").to_string(),
        Some(Some(list)) if list.is_empty() => app.t("team.import_nothing").to_string(),
        Some(Some(list)) => {
            let parts: Vec<String> = list
                .iter()
                .map(|(feature, r)| match r {
                    Ok(rev) => app.tf("team.import_ok", &[("board", feature), ("revision", rev)]),
                    Err(e) => app.tf(
                        "team.import_failed",
                        &[("board", feature), ("error", &sanitize(&e.to_string()))],
                    ),
                })
                .collect();
            app.tf("team.import_done", &[("list", &parts.join("; "))])
        }
    };
    app.info(note);
    app.dirty = true;
    Ok(())
}

/// `Team: Answer Question` (AC-O8, SEC-O12): asks for the answer to the open `ask_user`
/// question (also `a` in the Board tab). The prompt is bound to that question's id, so the
/// answer goes only to the session that asked it.
fn answer(app: &mut App, _: CmdArgs) -> CmdResult {
    // place: local-only (SEC-O13): the questions live in the local orchestrator; the place
    // table refuses `team.answer` in a remote window.
    let ask = app.orch.get().and_then(|o| o.pending_ask().cloned());
    let Some(ask) = ask else {
        app.info(app.t("orch_board.no_question"));
        return Ok(());
    };
    let question: String = ask.question.chars().take(PROMPT_QUESTION).collect();
    let label = app.tf(
        "orch_board.answer_label",
        &[
            ("from", &sanitize(&ask.from)),
            ("text", &sanitize(&question).replace(['\n', '\r'], " ")),
        ],
    );
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(
            app.t("orch_board.answer_title"),
            label,
            "",
        )),
        DialogAction::TeamAnswer { id: ask.id },
    );
    Ok(())
}

/// The answer prompt was submitted with a non-empty text: it goes to question `id` only.
pub fn submit_answer(app: &mut App, id: &str, text: &str) {
    let sent = app.orch.get_mut().is_some_and(|o| o.answer_ask(id, text));
    let note = if sent {
        app.t("orch_board.answered")
    } else {
        app.t("orch_board.answer_gone")
    };
    app.info(note);
    // The Board tab's ask line moves on to the next open question (or the placeholder) now.
    crate::orch::runtime::ask_notice(app);
    app.dirty = true;
}

#[cfg(test)]
mod tests {
    //! P2-17: Team: Import Board (registered, one key, orchestrator only) and the ask_user
    //! notice of the Board tab (event → notice, answer → asking session only, escaped text).
    //! Every test name holds `team`.

    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::app_tests::test_app;
    use crate::commands::dialog::{self, DialogAction};
    use crate::orch::runtime::{self, Paths, Runtime};
    use crate::orch::store::OrchestratorLock;
    use crate::orch::tools::AskTarget;
    use crate::ui::dialog::Outcome;

    /// T1 is in progress: an open refuses the import and names the command.
    const BOARD_MD: &str = "# Tasks\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T1 | one | be | — | — | BASE | `src/a.rs` | `cargo test` | S | sonnet | in progress | 0 |\n\
| T2 | two | be | — | — | BASE | `src/b.rs` | `cargo test` | S | sonnet | queued | 0 |\n";

    struct Team {
        _dir: tempfile::TempDir,
        root: PathBuf,
        app: App,
    }

    impl Team {
        fn json(&self) -> PathBuf {
            self.root.join(".ai-dev-team/workspace/board-main.json")
        }
    }

    /// A window on a repo with `.ai-dev-team/workspace/02_tasks.md` and a runtime that starts in
    /// tests (short paths under /tmp: the control socket lives there).
    fn team() -> Team {
        let dir = tempfile::Builder::new()
            .prefix("p217")
            .tempdir_in("/tmp")
            .unwrap();
        let root = dir.path().canonicalize().unwrap().join("repo");
        let ws = root.join(".ai-dev-team/workspace");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("02_tasks.md"), BOARD_MD).unwrap();
        let (mut app, _) = test_app(&root);
        let base = dir.path().canonicalize().unwrap();
        app.orch = Runtime::for_test(Paths {
            run_dir: base.join("run"),
            log_dir: base.join("logs"),
            state_dir: base.join("state"),
        });
        Team {
            _dir: dir,
            root,
            app,
        }
    }

    /// Runs the event loop's runtime hook until this window has `role`.
    fn started(app: &mut App, role: Role) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            runtime::tick(app, Instant::now());
            if app.orch.get().is_some_and(|o| o.role() == role) {
                return;
            }
            assert!(Instant::now() < end, "the runtime never became {role:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn notices(app: &App) -> String {
        crate::slash_tests::notices(app)
    }

    fn screen(app: &mut App) -> String {
        let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
        t.draw(|f| crate::ui::render(f, app)).unwrap();
        let buf = t.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn team_import_board_is_registered_with_one_key_and_both_titles() {
        let spec = crate::commands::find("team.import_board").expect("registered");
        assert_eq!(spec.title, "Team: Import Board");
        assert!(crate::commands::find("team.answer").is_some());
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = test_app(dir.path());
        // USER-5: one key, free everywhere else.
        let key: vr_config::KeyChord = "ctrl+f11".parse().unwrap();
        assert_eq!(
            app.keymap.keys_for("team.import_board"),
            std::slice::from_ref(&key)
        );
        let users: Vec<_> = app
            .keymap
            .bindings()
            .filter(|(_, k, _)| **k == key)
            .map(|(_, _, c)| c.to_string())
            .collect();
        assert_eq!(users, ["team.import_board"]);
        assert!(app.keymap.keys_for("team.answer").is_empty());
        // Palette title in both languages.
        assert_eq!(app.cmd_title(spec), "Team: Import Board");
        app.settings.language = crate::i18n::Lang::Vi;
        assert_eq!(app.cmd_title(spec), "Nhóm: Nhập bảng công việc");
        // Both are local-only (SEC-O13).
        for id in ["team.import_board", "team.answer"] {
            assert!(matches!(
                crate::place_table::command(id),
                crate::place_table::Where::LocalOnly(_)
            ));
        }
    }

    #[test]
    fn team_import_board_imports_rows_in_progress_in_the_orchestrating_window() {
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        // The open refused it: rows in progress.
        assert!(!t.json().exists());
        assert!(t.app.run_command("team.import_board", CmdArgs::None));
        assert!(t.json().exists(), "{}", notices(&t.app));
        let n = notices(&t.app);
        assert!(
            n.contains("Team: Import Board: main imported (revision 1)"),
            "{n}"
        );
        let rows = t.app.orch.get().unwrap().boards()[0]
            .board()
            .unwrap()
            .rows
            .len();
        assert_eq!(rows, 2);
        // Through its key too, from the editor: the same board, imported again.
        t.app.notices.clear();
        t.app
            .handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::CONTROL));
        assert!(t.app.ran.iter().any(|c| c == "team.import_board"));
        assert!(
            notices(&t.app).contains("main imported"),
            "{}",
            notices(&t.app)
        );
    }

    #[test]
    fn team_store_notices_reach_the_user_escaped() {
        // P2-17 rider: a board JSON that does not parse is set aside by the orchestrator's open,
        // and the markdown with a row in progress is then refused with the notice that names
        // Team: Import Board; both reach the notice row on the UI tick.
        let mut t = team();
        std::fs::write(t.json(), "not json").unwrap();
        started(&mut t.app, Role::Orchestrator);
        runtime::tick(&mut t.app, Instant::now());
        let n = notices(&t.app);
        assert_eq!(n.matches("run Team: Import Board").count(), 1, "{n}");
        assert!(n.contains("board-main.json: not JSON"), "{n}");
        // Drained once.
        runtime::tick(&mut t.app, Instant::now());
        assert_eq!(notices(&t.app).matches("run Team: Import Board").count(), 1);
        // Any notice text is data: filtered before it is shown.
        let env = t.app.orch.get().unwrap().tools().unwrap().clone();
        env.notice("evil \x1b[2J\u{202e}done".into());
        runtime::tick(&mut t.app, Instant::now());
        let n = notices(&t.app);
        assert!(n.contains("evil ^[[2J<U+202E>done"), "{n}");
        assert!(!n.contains('\x1b'));
    }

    #[test]
    fn team_import_board_key_works_from_the_board_view() {
        // Review L3: the Board view takes every key; the team commands' global keys still run.
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        t.app.ai.visible = true;
        t.app.focus = crate::app::Focus::Ai;
        crate::ai::board_tab::show(&mut t.app);
        assert!(crate::ai::board_tab::shown(&t.app));
        let k = KeyEvent::new(KeyCode::F(11), KeyModifiers::CONTROL);
        assert!(crate::ai::board_tab::handle_key(&mut t.app, &k));
        assert!(t.app.ran.iter().any(|c| c == "team.import_board"));
        assert!(t.json().exists(), "{}", notices(&t.app));
        // Another global key is still swallowed here (ctrl+p is Go to File).
        t.app.ran.clear();
        let k = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        assert!(crate::ai::board_tab::handle_key(&mut t.app, &k));
        assert!(t.app.ran.is_empty(), "{:?}", t.app.ran);
    }

    #[test]
    fn team_import_board_is_refused_by_a_second_instance() {
        let mut t = team();
        // Another vr-ide holds the lock: this window is the read-only viewer (AC-O12).
        let end = Instant::now() + Duration::from_secs(10);
        let _lock = loop {
            if let Some(l) = OrchestratorLock::try_acquire(&t.root).unwrap() {
                break Arc::new(l);
            }
            assert!(Instant::now() < end, "the lock was never free");
            std::thread::sleep(Duration::from_millis(20));
        };
        started(&mut t.app, Role::Viewer);
        assert!(t.app.run_command("team.import_board", CmdArgs::None));
        let n = notices(&t.app);
        assert_eq!(
            n.matches("another vr-ide runs this repo's team").count(),
            1,
            "{n}"
        );
        assert!(!t.json().exists());
    }

    /// Plan ssh-ws §3 (SEC-S3): the team is local-only. With an SSH place active the import
    /// writes no board and says so with the table's notice; with LOCAL active again it imports.
    #[test]
    fn team_import_board_is_refused_while_an_ssh_place_is_active() {
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        let ssh = t.app.places.test_add("bob@devbox");
        t.app.places.last = ssh;
        assert_eq!(t.app.active_place(), ssh);
        t.app.notices.clear();
        assert!(t.app.run_command("team.import_board", CmdArgs::None));
        assert!(!t.json().exists());
        let want = crate::place::not_available(t.app.lang(), "The team board");
        assert_eq!(notices(&t.app), want);
        t.app.places.last = crate::places::PlaceId::LOCAL;
        assert!(t.app.run_command("team.import_board", CmdArgs::None));
        assert!(t.json().exists(), "{}", notices(&t.app));
    }

    #[test]
    fn team_import_board_without_a_team_folder_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = test_app(dir.path());
        assert!(app.run_command("team.import_board", CmdArgs::None));
        assert!(
            notices(&app).contains("no .ai-dev-team folder"),
            "{}",
            notices(&app)
        );
    }

    #[test]
    fn team_ask_user_event_reaches_the_board_tab_notice_escaped() {
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        t.app.ai.visible = true;
        crate::ai::board_tab::show(&mut t.app);
        let env = t.app.orch.get().unwrap().tools().unwrap().clone();
        env.asks()
            .ask(
                "leader",
                AskTarget::User,
                "ship \x1b[2J now?\u{202e}evil\u{9b}31m\x07",
            )
            .unwrap();
        runtime::tick(&mut t.app, Instant::now());
        // One notice says who asks; the Board tab's ask line shows the question.
        let n = notices(&t.app);
        assert_eq!(n.matches("leader asks you a question").count(), 1, "{n}");
        let ask = t.app.ai.board.as_ref().unwrap().ask.clone().unwrap();
        assert!(ask.starts_with("leader: ship"), "{ask}");
        // Not announced twice.
        runtime::tick(&mut t.app, Instant::now());
        assert_eq!(notices(&t.app).matches("asks you a question").count(), 1);
        let shown = screen(&mut t.app);
        assert!(shown.contains("? leader: ship"), "{shown}");
        assert!(shown.contains("a answers"), "{shown}");
        assert!(
            !shown
                .lines()
                .any(|l| l.chars().any(crate::ui::safe_text::is_unsafe_char)),
            "{shown}"
        );
    }

    #[test]
    fn team_answer_goes_only_to_the_asking_session() {
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        t.app.ai.visible = true;
        crate::ai::board_tab::show(&mut t.app);
        let env = t.app.orch.get().unwrap().tools().unwrap().clone();
        let books = env.asks();
        let mine = books
            .ask("leader", AskTarget::User, "which account?")
            .unwrap();
        // A worker's question to the leader is not the user's to answer.
        let worker = "worker:T1:developer";
        let other = books
            .ask(worker, AskTarget::Leader, "which crate?")
            .unwrap();
        runtime::tick(&mut t.app, Instant::now());

        // `a` in the Board tab opens the answer prompt, bound to the leader's question.
        let a = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        assert!(crate::ai::board_tab::handle_key(&mut t.app, &a));
        let d = t.app.dialog.take().expect("the answer prompt");
        match &d.action {
            DialogAction::TeamAnswer { id } => assert_eq!(id, &format!("ask-{mine}")),
            other => panic!("{other:?}"),
        }
        // An empty answer keeps the prompt open and sends nothing.
        dialog::answer(&mut t.app, d.clone(), Outcome::Submitted("  ".into()));
        assert!(t.app.dialog.take().is_some());
        assert_eq!(books.open_for(AskTarget::User).len(), 1);
        dialog::answer(&mut t.app, d, Outcome::Submitted("b\x1b[2J".into()));
        assert!(notices(&t.app).contains("Team: answer sent"));

        // Only the asking session collects it, once; no other session sees it.
        assert!(books.collect(worker, mine, Duration::ZERO).is_err());
        assert_eq!(
            books.collect("leader", mine, Duration::ZERO).unwrap(),
            Some("b[2J".into())
        );
        assert!(books.collect("leader", mine, Duration::ZERO).is_err());
        // The worker's question to the leader is still open and unanswered.
        assert_eq!(books.collect(worker, other, Duration::ZERO).unwrap(), None);
        assert_eq!(books.open_for(AskTarget::Leader).len(), 1);
        // The ask line went back to the placeholder; the command has nothing to answer.
        assert_eq!(t.app.ai.board.as_ref().unwrap().ask, None);
        assert!(t.app.run_command("team.answer", CmdArgs::None));
        assert!(t.app.dialog.is_none());
        assert!(notices(&t.app).contains("no question is waiting"));
    }

    /// The state folder of `team()`'s runtime, which the monitor store of these tests uses too.
    fn state_of(t: &mut Team) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let state = t.root.parent().unwrap().join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        t.app.ai.mon_watch.set_state(state.clone());
        state
    }

    fn monitor_on(state: &std::path::Path, root: &std::path::Path) -> Option<bool> {
        use crate::orch::mon_store::MonitorStore;
        use crate::orch::store::Access;
        MonitorStore::open(state, root, Access::ReadOnly)
            .ok()
            .map(|s| s.data().state.on)
    }

    #[test]
    fn team_monitor_toggle_flips_the_switch_in_the_orchestrating_window_and_it_persists() {
        let mut t = team();
        let state = state_of(&mut t);
        started(&mut t.app, Role::Orchestrator);
        assert_eq!(monitor_on(&state, &t.root), Some(false));
        assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
        assert_eq!(
            monitor_on(&state, &t.root),
            Some(true),
            "{}",
            notices(&t.app)
        );
        assert!(
            notices(&t.app).contains("Team monitor: ON"),
            "{}",
            notices(&t.app)
        );
        // The view reads the new state at once.
        assert!(t.app.run_command("team.monitor", CmdArgs::None));
        assert!(screen(&mut t.app).contains("Monitor on"));
        assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
        assert_eq!(monitor_on(&state, &t.root), Some(false));
        assert!(
            notices(&t.app).contains("Team monitor: OFF"),
            "{}",
            notices(&t.app)
        );
        assert!(screen(&mut t.app).contains("Monitor off"));
        // Not under the repo: the switch lives in vr-ide's state (SEC-M10).
        assert!(!t.root.join(".ai-dev-team").join("monitor.json").exists());
    }

    /// D-WS2-5, AC-T1: each toggle says ON or OFF, the status bar's mark is there while the
    /// monitor is on and gone when it is off, whatever has the focus; a new window state (an app
    /// restart) shows it again after its first poll of the store that stayed on.
    #[test]
    fn team_monitor_toggle_says_on_and_off_and_the_status_mark_follows_it_across_a_restart() {
        use crate::ai::monitor_tab::{indicator, poll};
        let mut t = team();
        let state = state_of(&mut t);
        started(&mut t.app, Role::Orchestrator);
        assert_eq!(indicator(&t.app, 200), None, "off until switched on");
        assert!(!screen(&mut t.app).contains("Monitor ON"));
        for round in 0..2 {
            t.app.notices.clear();
            assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
            assert_eq!(
                notices(&t.app).matches("Team monitor: ON").count(),
                1,
                "{round}"
            );
            assert_eq!(indicator(&t.app, 200).as_deref(), Some(" Monitor ON "));
            assert_eq!(indicator(&t.app, 30).as_deref(), Some(" MON "));
            assert_eq!(indicator(&t.app, 10), None, "no room");
            let last = screen(&mut t.app)
                .lines()
                .last()
                .unwrap_or_default()
                .to_string();
            assert!(last.trim_end().ends_with("Monitor ON"), "{last}");
            t.app.notices.clear();
            assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
            assert_eq!(
                notices(&t.app).matches("Team monitor: OFF").count(),
                1,
                "{round}"
            );
            assert_eq!(indicator(&t.app, 200), None);
            assert!(!screen(&mut t.app).contains("Monitor ON"));
        }
        assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
        assert_eq!(monitor_on(&state, &t.root), Some(true));
        // The restart: the window's reader starts empty and reads the switch at its first poll.
        t.app.ai.mon_watch = Default::default();
        t.app.ai.mon_watch.set_state(state.clone());
        assert_eq!(indicator(&t.app, 200), None, "nothing read yet");
        // The view is not shown, yet the poll asks for a redraw: the mark changed.
        assert!(poll(&mut t.app, Instant::now()), "redraw for the mark");
        assert_eq!(indicator(&t.app, 200).as_deref(), Some(" Monitor ON "));
        // The panel's own status bar is replaced while it has the keys; the mark stays.
        t.app.ai.visible = true;
        t.app.focus = crate::app::Focus::Ai;
        let last = screen(&mut t.app)
            .lines()
            .last()
            .unwrap_or_default()
            .to_string();
        assert!(last.contains("Monitor ON"), "{last}");
        // A session that needs the user wins the right end: just wider than its short form
        // needs (17-20 cells with the default key) the badge shows and the mark gets no room;
        // wider, both show, the badge at the end.
        t.app.ai.visible = false;
        t.app.focus = crate::app::Focus::Editor;
        t.app.ai.sessions.push(crate::ai::AiSession::new(
            crate::commands::terminal::TermTab::fake(
                vr_term::Grid::default(),
                "claude",
                vr_term::TermStatus::Running,
            ),
            "claude",
            None,
            t.root.clone(),
            crate::ai::spawn::StartMode::New,
        ));
        let n = t.app.ai.sessions.len() - 1;
        t.app.ai.sessions[n].attention = Some(0);
        let bar = |app: &App, width: u16| {
            let area = ratatui::layout::Rect::new(0, 0, width, 1);
            let mut buf = ratatui::buffer::Buffer::empty(area);
            let theme = crate::theme::Theme::dark();
            crate::ui::status_bar::render(&mut buf, area, app, &theme);
            (0..width)
                .map(|x| buf[(x, 0)].symbol().to_string())
                .collect::<String>()
        };
        let fits = (1..=200u16)
            .find(|w| crate::ai::attention::badge(&t.app, *w).is_some())
            .expect("the attention badge");
        let narrow = bar(&t.app, fits + 2);
        assert!(narrow.contains('\u{25c6}'), "{narrow}");
        assert!(!narrow.contains("MON"), "{narrow}");
        let wide = bar(&t.app, 80);
        let (mark, badge) = (wide.find("Monitor ON"), wide.find('\u{25c6}'));
        assert!(mark.is_some() && badge.is_some() && mark < badge, "{wide}");
    }

    #[test]
    fn team_monitor_toggle_is_refused_by_a_second_instance_and_writes_nothing() {
        let mut t = team();
        let state = state_of(&mut t);
        let end = Instant::now() + Duration::from_secs(10);
        let _lock = loop {
            if let Some(l) = OrchestratorLock::try_acquire(&t.root).unwrap() {
                break Arc::new(l);
            }
            assert!(Instant::now() < end, "the lock was never free");
            std::thread::sleep(Duration::from_millis(20));
        };
        started(&mut t.app, Role::Viewer);
        assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
        let n = notices(&t.app);
        assert_eq!(
            n.matches(
                "another vr-ide runs this repo's team; only that window switches the monitor"
            )
            .count(),
            1,
            "{n}"
        );
        assert_eq!(monitor_on(&state, &t.root), Some(false));
        assert!(!state.join("team").exists(), "a viewer created the store");
        // The view opens read-only and says why; no key in it changes anything.
        assert!(t.app.run_command("team.monitor", CmdArgs::None));
        assert!(screen(&mut t.app).contains("read-only: another vr-ide runs this repo's team"));
        for c in ['a', 'r', 'd', 'x', 't'] {
            let k = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
            assert!(crate::ai::monitor_tab::handle_key(&mut t.app, &k));
        }
        assert!(!state.join("team").exists());
    }

    #[test]
    fn team_monitor_toggle_without_a_team_runtime_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = test_app(dir.path());
        let state = tempfile::tempdir().unwrap();
        app.ai.mon_watch.set_state(state.path().to_path_buf());
        assert!(app.run_command("team.monitor_toggle", CmdArgs::None));
        assert!(
            notices(&app).contains("no team runs for this folder"),
            "{}",
            notices(&app)
        );
        assert!(std::fs::read_dir(state.path()).unwrap().next().is_none());
    }

    /// Plan ssh-ws §3 (AC-M14): the Monitor is local-only; while an SSH place is the active one
    /// both commands are refused with the table's notice, and with LOCAL active again they run.
    #[test]
    fn team_monitor_commands_are_refused_while_an_ssh_place_is_active() {
        let mut t = team();
        let state = state_of(&mut t);
        started(&mut t.app, Role::Orchestrator);
        let ssh = t.app.places.test_add("bob@devbox");
        t.app.places.last = ssh;
        let want = crate::place::not_available(t.app.lang(), "The team monitor");
        for id in ["team.monitor", "team.monitor_toggle"] {
            t.app.notices.clear();
            assert!(t.app.run_command(id, CmdArgs::None));
            assert_eq!(notices(&t.app), want, "{id}");
        }
        assert!(t.app.ai.monitor.is_none());
        assert_eq!(monitor_on(&state, &t.root), Some(false));
        t.app.places.last = crate::places::PlaceId::LOCAL;
        assert!(t.app.run_command("team.monitor_toggle", CmdArgs::None));
        assert_eq!(monitor_on(&state, &t.root), Some(true));
    }

    #[test]
    fn team_monitor_notice_reaches_the_user_with_the_view_closed_once_per_proposal() {
        use crate::ai::monitor_tab_tests::proposal;
        use crate::orch::mon_model::ProposalState;
        use crate::orch::mon_store::MonitorStore;
        use crate::orch::store::Access;
        let mut t = team();
        let state = state_of(&mut t);
        started(&mut t.app, Role::Orchestrator);
        let t0 = Instant::now();
        // The baseline read, then a proposal arrives waiting: one notice, the view not open.
        crate::ai::monitor_tab::poll(&mut t.app, t0);
        assert!(t.app.ai.monitor.is_none());
        let lock = t.app.orch.get().unwrap().lock().unwrap().clone();
        let mut owner = MonitorStore::open(&state, &t.root, Access::Owner(lock)).unwrap();
        owner
            .update(|f| f.proposals.push(proposal("P-1", ProposalState::Waiting)))
            .unwrap();
        crate::ai::monitor_tab::poll(&mut t.app, t0 + crate::ai::monitor_tab::POLL);
        crate::ai::monitor_tab::poll(&mut t.app, t0 + crate::ai::monitor_tab::POLL * 2);
        crate::ai::monitor_tab::poll(&mut t.app, t0 + crate::ai::monitor_tab::POLL * 3);
        let n = notices(&t.app);
        assert_eq!(n.matches("proposal P-1 is waiting").count(), 1, "{n}");
        assert!(n.contains("Team: Show Monitor"), "{n}");
    }

    #[test]
    fn team_answer_to_a_question_that_closed_meanwhile_is_not_sent() {
        let mut t = team();
        started(&mut t.app, Role::Orchestrator);
        let env = t.app.orch.get().unwrap().tools().unwrap().clone();
        env.asks().ask("leader", AskTarget::User, "go?").unwrap();
        runtime::tick(&mut t.app, Instant::now());
        assert!(t.app.run_command("team.answer", CmdArgs::None));
        let d = t.app.dialog.take().expect("the answer prompt");
        // The session ended while the prompt was open.
        env.asks().drop_session("leader");
        dialog::answer(&mut t.app, d, Outcome::Submitted("yes".into()));
        assert!(
            notices(&t.app).contains("no longer open"),
            "{}",
            notices(&t.app)
        );
    }
}
