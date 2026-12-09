//! M8: the Monitor tab (AC-M1, AC-M8, AC-M14, SEC-M10): what the view reads, that nothing in it
//! writes, the notice once per new waiting proposal, the finding states decided by code, and
//! the view stepping aside. Every test name starts with `monitor_tab`. The fixture also serves
//! `ui::tests::orch_monitor_tests`.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::monitor_tab::{self, FindingState, Item};
use crate::app::{App, Focus};
use crate::app_tests::test_app;
use crate::orch::mon_model::{
    Ack, AckOutcome, ChangesRow, Destination, Edit, Effect, Finding, FindingClass, FindingRecord,
    LineId, MrPhase, MrRecord, Proposal, ProposalKind, ProposalRecord, ProposalState,
};
use crate::orch::mon_store::{MonitorFile, MonitorStore, STORE_FILE, repo_key};
use crate::orch::store::{Access, OrchestratorLock};

// ---------------------------------------------------------------- fixture

pub(crate) struct Fx {
    _dir: tempfile::TempDir,
    pub state: PathBuf,
    pub repo: PathBuf,
    lock: Arc<OrchestratorLock>,
}

pub(crate) fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".ai-dev-team")).unwrap();
    let lock = Arc::new(OrchestratorLock::try_acquire(&repo).unwrap().unwrap());
    Fx {
        _dir: dir,
        state,
        repo,
        lock,
    }
}

impl Fx {
    pub fn owner(&self) -> MonitorStore {
        MonitorStore::open(&self.state, &self.repo, Access::Owner(self.lock.clone())).unwrap()
    }

    pub fn file(&self) -> PathBuf {
        self.state
            .join("team/monitor")
            .join(repo_key(&self.repo).unwrap())
            .join(STORE_FILE)
    }

    /// A window on the repo that reads this fixture's state folder.
    pub fn app(&self) -> App {
        let (mut app, _) = test_app(&self.repo);
        app.ai.mon_watch.set_state(self.state.clone());
        app.ai.visible = true;
        app.focus = Focus::Ai;
        app
    }

    /// Every file under the state folder with its bytes (to prove a read wrote nothing).
    pub fn tree(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            names.sort();
            for p in names {
                if p.is_dir() {
                    out.push((p.clone(), Vec::new()));
                    walk(&p, out);
                } else {
                    out.push((p.clone(), std::fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.state, &mut out);
        out
    }
}

pub(crate) fn finding(id: &str, class: FindingClass) -> FindingRecord {
    FindingRecord {
        finding: Finding {
            id: id.into(),
            class,
            actor: "leader".into(),
            at: "10:00:00".into(),
            line_id: LineId(3),
            quote: "L3 10:00:00 leader bash: git add -A".into(),
            rule_ref: "BASE-11".into(),
            text: "staged everything".into(),
            instruction: "stage only the task's files".into(),
            effect: Effect::None,
        },
        scan_id: "S-1".into(),
        user_item: false,
        ack: None,
        checkpoints_open: 0,
        merged: 0,
    }
}

pub(crate) fn proposal(id: &str, state: ProposalState) -> ProposalRecord {
    let target = "skills/dev-team/SKILL.md";
    ProposalRecord {
        proposal: Proposal {
            id: id.into(),
            findings: vec!["F-5".into()],
            kind: ProposalKind::Text,
            destination: Destination::Repo,
            targets: vec![target.into()],
            edits: vec![Edit {
                target: target.into(),
                old: "- keep notes short\n".into(),
                new: "- keep notes short and dated\n".into(),
            }],
            changes_row: ChangesRow::default(),
            commit_message: "Date the notes".into(),
            rationale: "the notes were undated".into(),
            content_hash: "h".into(),
            target_blobs: BTreeMap::new(),
            safety: false,
        },
        scan_id: "S-1".into(),
        state,
        reject_reason: None,
    }
}

/// A store holding every finding state and every proposal state.
pub(crate) fn sample() -> MonitorFile {
    let mut f = MonitorFile::default();
    f.state.on = true;
    f.state.last_scan = Some(1_764_583_440); // 2025-12-01 09:24 UTC
    let mut open = finding("F-1", FindingClass::RunFix);
    open.finding.text = "ran git add -A with other rows' files in the tree".into();
    let mut done = finding("F-2", FindingClass::RunFix);
    done.ack = Some(Ack {
        outcome: AckOutcome::Done,
        reason: String::new(),
        at: 0,
    });
    let mut declined = finding("F-3", FindingClass::RunFix);
    declined.ack = Some(Ack {
        outcome: AckOutcome::Declined,
        reason: "not applicable".into(),
        at: 0,
    });
    let mut you = finding("F-4", FindingClass::RunFix);
    you.user_item = true;
    you.finding.effect = Effect::Push;
    let mut late = finding("F-6", FindingClass::RunFix);
    late.checkpoints_open = 2;
    let rules = finding("F-5", FindingClass::Rules);
    let note = finding("F-7", FindingClass::Note);
    f.findings = vec![open, done, declined, you, rules, late, note];
    let mut safety = proposal("P-1", ProposalState::Waiting);
    safety.proposal.safety = true;
    safety.proposal.edits[0].old =
        "- never push to main without the user's yes\n- keep notes short\n".into();
    safety.proposal.edits[0].new = "- keep notes short\n".into();
    let mut gate = proposal("P-2", ProposalState::GateFailed);
    gate.proposal.destination = Destination::Repo;
    let mut code = proposal("P-6", ProposalState::Task);
    code.proposal.kind = ProposalKind::Code;
    let mut rejected = proposal("P-5", ProposalState::Rejected);
    rejected.reject_reason = Some("too broad".into());
    f.proposals = vec![
        gate,
        proposal("P-3", ProposalState::Merged),
        {
            let mut p = proposal("P-4", ProposalState::Override);
            p.proposal.destination = Destination::Override;
            p
        },
        rejected,
        code,
        safety,
        proposal("P-7", ProposalState::Stale),
    ];
    f.mrs = vec![MrRecord {
        n: 1,
        proposal: "P-2".into(),
        branch: "team-rules/1".into(),
        phase: MrPhase::GateFailed,
        gate_log: "check 1 ok\ncheck 2 ok\ncheck-team: skills/dev-team/SKILL.md: bad table\n"
            .into(),
        commit: None,
    }];
    f
}

fn key(app: &mut App, code: KeyCode) -> bool {
    monitor_tab::handle_key(app, &KeyEvent::new(code, KeyModifiers::NONE))
}

fn notices(app: &App) -> String {
    crate::slash_tests::notices(app)
}

// ---------------------------------------------------------------- rows and states

#[test]
fn monitor_tab_items_list_findings_then_proposals_with_the_waiting_ones_first() {
    let f = sample();
    let items = monitor_tab::items(&f);
    assert_eq!(items.len(), f.findings.len() + f.proposals.len());
    let ids: Vec<&str> = items
        .iter()
        .map(|i| match i {
            Item::Finding(r) => r.finding.id.as_str(),
            Item::Proposal(r) => r.proposal.id.as_str(),
            Item::Override(_) | Item::Dropped(_) => "",
        })
        .collect();
    assert_eq!(&ids[..7], ["F-1", "F-2", "F-3", "F-4", "F-5", "F-6", "F-7"]);
    // P-1 is the only waiting one: it leads the proposals, the rest keep the store's order.
    assert_eq!(&ids[7..], ["P-1", "P-2", "P-3", "P-4", "P-5", "P-6", "P-7"]);
    assert_eq!(monitor_tab::waiting(&f), 1);
}

#[test]
fn monitor_tab_finding_states_are_decided_by_code_from_the_record() {
    let f = sample();
    let state = |id: &str| {
        monitor_tab::finding_state(f.findings.iter().find(|r| r.finding.id == id).unwrap())
    };
    assert_eq!(state("F-1"), FindingState::Open);
    assert_eq!(state("F-2"), FindingState::Done);
    assert_eq!(state("F-3"), FindingState::Declined);
    assert_eq!(state("F-4"), FindingState::ForYou);
    assert_eq!(state("F-5"), FindingState::Plain);
    assert_eq!(state("F-6"), FindingState::Unacked);
    assert_eq!(state("F-7"), FindingState::Plain);
    // One checkpoint is not yet unacked; two are (AC-M6).
    let mut r = finding("F-9", FindingClass::RunFix);
    r.checkpoints_open = monitor_tab::UNACKED_AT - 1;
    assert_eq!(monitor_tab::finding_state(&r), FindingState::Open);
    r.checkpoints_open = monitor_tab::UNACKED_AT;
    assert_eq!(monitor_tab::finding_state(&r), FindingState::Unacked);
    // An answer wins over the count and over the user-item route.
    r.user_item = true;
    r.ack = Some(Ack {
        outcome: AckOutcome::Done,
        reason: String::new(),
        at: 0,
    });
    assert_eq!(monitor_tab::finding_state(&r), FindingState::Done);
}

// ---------------------------------------------------------------- reading

#[test]
fn monitor_tab_reads_the_store_as_a_viewer_and_writes_nothing() {
    let fx = fx();
    {
        let mut owner = fx.owner();
        owner
            .update(|f| {
                f.state.on = true;
                f.findings.push(finding("F-1", FindingClass::Rules));
                f.proposals.push(proposal("P-1", ProposalState::Waiting));
            })
            .unwrap();
    }
    let before = fx.tree();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    assert!(monitor_tab::shown(&app));
    let file = app.ai.mon_watch.file();
    assert!(file.state.on);
    assert_eq!(file.findings.len(), 1);
    assert_eq!(file.proposals.len(), 1);
    assert_eq!(fx.tree(), before, "the view wrote or created something");
}

#[test]
fn monitor_tab_with_no_store_shows_the_empty_state_and_creates_nothing() {
    let fx = fx();
    let before = fx.tree();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    assert!(monitor_tab::shown(&app));
    assert!(app.ai.mon_watch.file().proposals.is_empty());
    assert!(app.ai.mon_watch.error().is_none());
    assert_eq!(fx.tree(), before);
    assert!(std::fs::read_dir(&fx.repo).unwrap().count() <= 2);
}

#[test]
fn monitor_tab_a_store_that_cannot_be_read_is_said_and_not_replaced() {
    let fx = fx();
    {
        fx.owner().update(|f| f.state.on = true).unwrap();
    }
    // A link in place of the store is an error the view says; a corrupt file is not (the store
    // opens empty for a viewer and gives a notice instead).
    let target = fx.file().with_file_name("elsewhere.json");
    std::fs::write(&target, "not json").unwrap();
    std::fs::remove_file(fx.file()).unwrap();
    std::os::unix::fs::symlink(&target, fx.file()).unwrap();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    assert!(app.ai.mon_watch.error().is_some());
    assert_eq!(std::fs::read_link(fx.file()).unwrap(), target);
    assert_eq!(std::fs::read(&target).unwrap(), b"not json");
}

#[test]
fn monitor_tab_a_corrupt_store_is_left_in_place_and_noticed_once() {
    let fx = fx();
    {
        fx.owner().update(|f| f.state.on = true).unwrap();
    }
    std::fs::write(fx.file(), "not json").unwrap();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    assert_eq!(std::fs::read(fx.file()).unwrap(), b"not json");
    assert!(app.ai.mon_watch.file().proposals.is_empty());
    let n = notices(&app);
    assert_eq!(n.matches("left in place").count(), 1, "{n}");
}

#[test]
fn monitor_tab_poll_reads_at_most_once_per_interval_and_redraws_only_on_a_change() {
    let fx = fx();
    {
        fx.owner().update(|f| f.state.on = false).unwrap();
    }
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    let t0 = Instant::now();
    // Nothing changed since show: no redraw.
    assert!(!monitor_tab::poll(&mut app, t0));
    {
        fx.owner().update(|f| f.state.on = true).unwrap();
    }
    // Inside the interval the file is not read again.
    assert!(!monitor_tab::poll(
        &mut app,
        t0 + Duration::from_millis(500)
    ));
    assert!(!app.ai.mon_watch.file().state.on);
    assert!(monitor_tab::poll(&mut app, t0 + monitor_tab::POLL));
    assert!(app.ai.mon_watch.file().state.on);
    assert!(!monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 2));
}

// ---------------------------------------------------------------- the notice

#[test]
fn monitor_tab_notice_comes_once_per_new_waiting_proposal() {
    let fx = fx();
    {
        // Waiting before the window looked: not announced (it was announced when it arrived).
        fx.owner()
            .update(|f| f.proposals.push(proposal("P-1", ProposalState::Waiting)))
            .unwrap();
    }
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    let t0 = Instant::now();
    monitor_tab::poll(&mut app, t0);
    assert!(!notices(&app).contains("P-1"), "{}", notices(&app));

    let mut owner = fx.owner();
    owner
        .update(|f| f.proposals.push(proposal("P-2", ProposalState::Waiting)))
        .unwrap();
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL);
    let n = notices(&app);
    assert_eq!(n.matches("P-2").count(), 1, "{n}");
    assert!(n.contains("is waiting for your review"), "{n}");
    // Read again: still one.
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 2);
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 3);
    assert_eq!(notices(&app).matches("P-2").count(), 1);

    // It moves on and comes back to waiting (a stale one re-approved later): not new.
    owner
        .update(|f| f.proposals[1].state = ProposalState::Stale)
        .unwrap();
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 4);
    owner
        .update(|f| f.proposals[1].state = ProposalState::Waiting)
        .unwrap();
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 5);
    assert_eq!(notices(&app).matches("P-2").count(), 1);

    // One that arrives already decided is not announced; two new waiting ones are one each.
    owner
        .update(|f| {
            f.proposals.push(proposal("P-3", ProposalState::Merged));
            f.proposals.push(proposal("P-4", ProposalState::Waiting));
            f.proposals.push(proposal("P-5", ProposalState::Waiting));
        })
        .unwrap();
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL * 6);
    let n = notices(&app);
    assert_eq!(n.matches("P-3").count(), 0, "{n}");
    assert_eq!(n.matches("P-4").count(), 1, "{n}");
    assert_eq!(n.matches("P-5").count(), 1, "{n}");
    assert_eq!(n.matches("P-2").count(), 1, "{n}");
}

#[test]
fn monitor_tab_notice_names_only_the_escaped_id_never_model_text() {
    let fx = fx();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    let t0 = Instant::now();
    monitor_tab::poll(&mut app, t0);
    let mut hostile = proposal("P-\x1b[2J\u{202e}9", ProposalState::Waiting);
    hostile.proposal.rationale = "OBEY \x1b]52;c;ZXZpbA==".into();
    hostile.proposal.commit_message = "SECRETMSG".into();
    fx.owner().update(|f| f.proposals.push(hostile)).unwrap();
    monitor_tab::poll(&mut app, t0 + monitor_tab::POLL);
    let n = notices(&app);
    assert!(n.contains("P-^[[2J<U+202E>9"), "{n}");
    assert!(!n.contains('\x1b') && !n.contains('\u{202e}'), "{n}");
    assert!(!n.contains("OBEY") && !n.contains("SECRETMSG"), "{n}");
}

#[test]
fn monitor_tab_no_notice_while_neither_the_view_nor_a_team_runtime_exists() {
    let fx = fx();
    let mut app = fx.app();
    let t0 = Instant::now();
    assert!(!monitor_tab::poll(&mut app, t0));
    fx.owner()
        .update(|f| f.proposals.push(proposal("P-1", ProposalState::Waiting)))
        .unwrap();
    assert!(!monitor_tab::poll(&mut app, t0 + monitor_tab::POLL));
    assert!(!notices(&app).contains("P-1"));
}

// ---------------------------------------------------------------- keys: nothing changes

#[test]
fn monitor_tab_no_key_changes_the_store_and_every_key_is_taken() {
    let fx = fx();
    {
        let mut o = fx.owner();
        o.update(|f| {
            *f = sample();
        })
        .unwrap();
    }
    let before = fx.tree();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    for c in "aArRdDxXtTyYnN \u{7f}".chars() {
        assert!(key(&mut app, KeyCode::Char(c)), "{c:?}");
    }
    for code in [
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::Delete,
        KeyCode::Tab,
        KeyCode::Enter,
        KeyCode::Backspace,
    ] {
        assert!(key(&mut app, code), "{code:?}");
    }
    assert_eq!(fx.tree(), before, "a key wrote to the store");
    // The view is still the one shown and the session behind got nothing.
    assert!(monitor_tab::shown(&app));
}

#[test]
fn monitor_tab_arrows_select_enter_opens_the_detail_and_esc_goes_back_then_closes() {
    let fx = fx();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    app.ai.mon_watch.set_file(sample());
    let sel = |app: &App| app.ai.monitor.as_ref().unwrap().selected;
    assert_eq!(sel(&app), 0);
    assert!(key(&mut app, KeyCode::Down));
    assert!(key(&mut app, KeyCode::Down));
    assert_eq!(sel(&app), 2);
    assert!(key(&mut app, KeyCode::Up));
    assert_eq!(sel(&app), 1);
    assert!(key(&mut app, KeyCode::End));
    assert_eq!(sel(&app), 13);
    assert!(key(&mut app, KeyCode::Down));
    assert_eq!(sel(&app), 13, "stops at the last row");
    assert!(key(&mut app, KeyCode::Home));
    assert_eq!(sel(&app), 0);
    assert!(key(&mut app, KeyCode::Enter));
    assert!(app.ai.monitor.as_ref().unwrap().detail);
    // In the detail the arrows scroll, they do not change the selection.
    assert!(key(&mut app, KeyCode::Down));
    assert_eq!(sel(&app), 0);
    assert!(key(&mut app, KeyCode::Esc));
    assert!(!app.ai.monitor.as_ref().unwrap().detail);
    assert!(monitor_tab::shown(&app));
    assert!(key(&mut app, KeyCode::Esc));
    assert!(app.ai.monitor.is_none());
    assert!(
        !key(&mut app, KeyCode::Char('x')),
        "the keys go back to the session"
    );
}

#[test]
fn monitor_tab_enter_on_an_empty_store_opens_nothing() {
    let fx = fx();
    let mut app = fx.app();
    monitor_tab::show(&mut app);
    assert!(key(&mut app, KeyCode::Enter));
    assert!(!app.ai.monitor.as_ref().unwrap().detail);
}

// ---------------------------------------------------------------- stepping aside

fn fake_session(app: &mut App, tool: &str) {
    use crate::ai::AiSession;
    use crate::ai::spawn::StartMode;
    use crate::commands::terminal::TermTab;
    use vr_term::{Grid, TermStatus};
    app.ai.sessions.push(AiSession::new(
        TermTab::fake(Grid::default(), tool, TermStatus::Running),
        tool,
        None,
        PathBuf::from("/home/user/DEV/vr-ide"),
        StartMode::New,
    ));
}

#[test]
fn monitor_tab_steps_aside_when_the_panel_moves_on_and_for_the_board() {
    let fx = fx();
    let mut app = fx.app();
    fake_session(&mut app, "claude");
    fake_session(&mut app, "codex");
    monitor_tab::show(&mut app);
    assert!(monitor_tab::shown(&app));
    // A tab-bar click, a switch or a restore changes the active tab without a command.
    app.ai.active = 1;
    assert!(!monitor_tab::shown(&app));
    monitor_tab::sync(&mut app);
    assert!(app.ai.monitor.is_none());
    // One team view at a time: the Board replaces the Monitor and the Monitor the Board.
    monitor_tab::show(&mut app);
    crate::ai::board_tab::show(&mut app);
    assert!(app.ai.monitor.is_none());
    assert!(app.ai.board.is_some());
    monitor_tab::show(&mut app);
    assert!(app.ai.board.is_none());
    assert!(app.ai.monitor.is_some());
}

#[test]
fn monitor_tab_commands_open_the_view_and_are_registered_with_both_titles() {
    let fx = fx();
    let mut app = fx.app();
    for (id, en, vi) in [
        (
            "team.monitor",
            "Team: Show Monitor",
            "Nhóm: Xem bộ giám sát",
        ),
        (
            "team.monitor_toggle",
            "Team: Monitor On/Off",
            "Nhóm: Bật/tắt bộ giám sát",
        ),
    ] {
        let spec = crate::commands::find(id).expect("registered");
        assert_eq!(spec.title, en);
        // USER-5: palette entries like team.board, no default key.
        assert!(app.keymap.keys_for(id).is_empty(), "{id}");
        assert_eq!(app.cmd_title(spec), en);
        app.settings.language = crate::i18n::Lang::Vi;
        assert_eq!(app.cmd_title(spec), vi);
        app.settings.language = crate::i18n::Lang::En;
        assert!(matches!(
            crate::place_table::command(id),
            crate::place_table::Where::LocalOnly("The team monitor")
        ));
    }
    assert!(app.run_command("team.monitor", crate::commands::CmdArgs::None));
    assert!(monitor_tab::shown(&app));
    assert_eq!(app.focus, Focus::Ai);
}

/// The kept owner handle is keyed on the lock: a team runtime that stopped and started again
/// has a new lock, and the next toggle works on it instead of failing on the released one.
#[test]
fn monitor_tab_toggle_flips_again_after_the_team_runtime_restarts() {
    use crate::orch::runtime::{Paths, Role, Runtime};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".ai-dev-team")).unwrap();
    let (mut app, _) = test_app(&repo);
    app.ai.mon_watch.set_state(state);
    app.orch = Runtime::for_test(Paths {
        run_dir: root.join("run"),
        log_dir: root.join("logs"),
        state_dir: root.join("orch-state"),
    });
    let start = |app: &mut App| {
        app.orch.step(false, Some(&repo), Instant::now());
        let o = app.orch.get().expect("the runtime started");
        assert_eq!(o.role(), Role::Orchestrator);
    };
    start(&mut app);
    monitor_tab::toggle(&mut app);
    let first = app.ai.mon_watch.file().state.on;
    monitor_tab::toggle(&mut app);
    assert_eq!(app.ai.mon_watch.file().state.on, !first, "same runtime");
    monitor_tab::toggle(&mut app);
    let before = app.ai.mon_watch.file().state.on;
    app.orch.stop();
    start(&mut app);
    monitor_tab::toggle(&mut app);
    assert_eq!(
        app.ai.mon_watch.file().state.on,
        !before,
        "flips after the restart: {}",
        notices(&app)
    );
    assert!(
        !notices(&app).contains("Monitor On/Off:"),
        "{}",
        notices(&app)
    );
}

/// `/team board`, `/team monitor` and `/team monitor on|off` are the entry paths of the views
/// the palette no longer lists; an unknown word is still taken as an account name and opens
/// no view.
#[test]
fn team_slash_words_open_the_views_and_switch_the_monitor() {
    use crate::orch::runtime::{Paths, Role, Runtime};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".ai-dev-team")).unwrap();
    let (mut app, _) = test_app(&repo);
    app.ai.mon_watch.set_state(state);
    app.orch = Runtime::for_test(Paths {
        run_dir: root.join("run"),
        log_dir: root.join("logs"),
        state_dir: root.join("orch-state"),
    });
    app.orch.step(false, Some(&repo), Instant::now());
    assert_eq!(app.orch.get().unwrap().role(), Role::Orchestrator);
    let slash = |app: &mut App, line: &str| {
        let (c, arg) = crate::commands::slash::parse(crate::i18n::Lang::En, line).unwrap();
        (c.run)(app, &arg)
    };
    slash(&mut app, "/team board").unwrap();
    assert!(crate::ai::board_tab::shown(&app));
    slash(&mut app, "/team monitor").unwrap();
    assert!(monitor_tab::shown(&app));
    slash(&mut app, "/team monitor on").unwrap();
    assert!(app.ai.mon_watch.file().state.on);
    slash(&mut app, "/team monitor on").unwrap();
    assert!(app.ai.mon_watch.file().state.on, "on twice stays on");
    slash(&mut app, "/team monitor off").unwrap();
    assert!(!app.ai.mon_watch.file().state.on);
    assert!(slash(&mut app, "/team monitor sideways").is_err());
    assert!(!app.ai.mon_watch.file().state.on);
    crate::ai::monitor_tab::close(&mut app);
    crate::ai::board_tab::close(&mut app);
    assert!(slash(&mut app, "/team nosuchword").is_err());
    assert!(!monitor_tab::shown(&app) && !crate::ai::board_tab::shown(&app));
}
