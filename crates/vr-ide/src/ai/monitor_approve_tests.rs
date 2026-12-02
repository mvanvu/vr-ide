//! M9: the Monitor view's writers (AC-M9..AC-M12, SEC-M4, USER-2, USER-5): approve through the
//! confirm dialog only, the stale path and its re-approval, the destination switch re-hashing
//! before approve, the reject reason reaching the next draft digest, the override entry and its
//! removal, nothing approved while away, and `UserApproval` built only by the dialog's Approve.
//! Temp git repos on the local file transport only: a bare origin (the ai-dev-team repository of
//! D1), a seed clone that commits "elsewhere", the plugin fixture's pinned run (D2), and `HOME`
//! a temp folder with a git identity. Every job thread ends inside its test ([`settle`]).

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::ai::monitor_tab_tests::{Fx, finding, fx};
use crate::app::NoticeLevel;
use crate::orch::board::Board;
use crate::orch::mon_digest::{self, Digest, Rejection};
use crate::orch::mon_model::{ChangesRow, Edit, MrPhase, MrRecord, Proposal, Stage};
use crate::orch::mon_validate::{BaseFile, Reject, git_blob_oid};
use crate::orch::runtime::{Paths, Runtime, mon6_identifiers};

/// A code proposal's task board: the feature and the orchestrator lock of its team.
type TaskBoard = (String, Arc<OrchestratorLock>);

const SKILL: &str = "skills/dev-team/SKILL.md";
/// The target on D1's origin; the plugin fixture's snapshot (D2) holds `dev-team skill\n`.
const D1_TEXT: &str = "dev-team skill\n\nKeep the board current.\n";
const D2_TEXT: &str = "dev-team skill\n";
const NEW: &str = "dev-team skill, dated";

// ---------------------------------------------------------------- fixture

struct World {
    fx: Fx,
    _git: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    seed: PathBuf,
    origin: PathBuf,
    work: WorkConfig,
    pin: Option<PinnedRun>,
    store: Arc<Mutex<MonitorStore>>,
}

fn env_of(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn git_in(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .env_clear()
        .envs(env_of(home))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A text proposal of rules finding F-1 on [`SKILL`], not checked yet (no hash, no blobs).
fn text_proposal(id: &str, new: &str) -> ProposalRecord {
    ProposalRecord {
        proposal: Proposal {
            id: id.into(),
            findings: vec!["F-1".into()],
            kind: ProposalKind::Text,
            destination: Destination::Repo,
            targets: vec![SKILL.into()],
            edits: vec![Edit {
                target: SKILL.into(),
                old: "dev-team skill".into(),
                new: new.into(),
            }],
            changes_row: ChangesRow {
                change: "Date the skill line".into(),
                target: "dev-team/SKILL.md".into(),
                reason: "F-1".into(),
            },
            commit_message: "Date the skill line".into(),
            rationale: "The skill line was undated.".into(),
            content_hash: String::new(),
            target_blobs: BTreeMap::new(),
            safety: false,
        },
        scan_id: "S-1".into(),
        state: ProposalState::Waiting,
        reject_reason: None,
    }
}

/// The view's repo with rules finding F-1 and waiting proposal P-1 in the runtime's Owner store,
/// D1's origin (one commit) and, with `pin`, the plugin fixture's pinned run for D2.
fn world(pin: bool) -> World {
    world_with(pin, None)
}

/// [`world`] with `check` as origin's `scripts/check-plugin.py` (the landing's gate).
fn world_with(pin: bool, check: Option<&str>) -> World {
    let fx = fx();
    let git = tempfile::Builder::new()
        .prefix("vr-ide-m9-")
        .tempdir()
        .unwrap();
    let root = git.path().canonicalize().unwrap();
    let home = root.join("home");
    put(
        &home,
        ".gitconfig",
        "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
    );
    let seed = root.join("seed");
    let origin = root.join("origin.git");
    std::fs::create_dir_all(&seed).unwrap();
    git_in(&home, &seed, &["init", "-q", "-b", "main"]);
    put(&seed, SKILL, D1_TEXT);
    if let Some(script) = check {
        put(&seed, mon_apply::CHECK_SCRIPT, script);
    }
    git_in(&home, &seed, &["add", "."]);
    git_in(&home, &seed, &["commit", "-q", "-m", "first"]);
    let o = origin.to_str().unwrap();
    git_in(&home, &root, &["init", "-q", "--bare", "-b", "main", o]);
    git_in(&home, &seed, &["push", "-q", o, "main:main"]);
    let mut owner = fx.owner();
    owner
        .update(|f| {
            f.state.on = true;
            f.findings.push(finding("F-1", FindingClass::Rules));
            f.proposals.push(text_proposal("P-1", NEW));
        })
        .unwrap();
    let work = WorkConfig {
        dir: fx.state.join("team/work"),
        repo: o.to_string(),
        branch: "main".into(),
        timeout: Duration::from_secs(30),
        git_env: Some(env_of(&home)),
    };
    // The plugin fixture keeps its origin next to the state folder it is given: a state folder
    // of its own in the git folder, so the view's state holds only what the actions write.
    let pin = pin.then(|| {
        let pstate = root.join("pstate");
        std::fs::create_dir(&pstate).unwrap();
        std::fs::set_permissions(&pstate, std::fs::Permissions::from_mode(0o700)).unwrap();
        crate::ai::plugin_fixture::pinned(&pstate)
    });
    World {
        fx,
        _git: git,
        root,
        home,
        seed,
        origin,
        work,
        pin,
        store: Arc::new(Mutex::new(owner)),
    }
}

impl World {
    /// A window on the repo whose actions use this world's store, work clone and pinned run, with
    /// the view shown and `P-1` selected.
    fn app(&self) -> App {
        self.app_with(None, None)
    }

    /// [`World::app`] with the leader view's `board` (MON-6) and the `task_board` of code
    /// proposals.
    fn app_with(&self, board: Option<Board>, task_board: Option<TaskBoard>) -> App {
        let mut app = self.fx.app();
        app.ai.mon_watch.set_hooks(Hooks {
            store: Arc::clone(&self.store),
            work: self.work.clone(),
            pin: self.pin.clone(),
            task_board,
            board,
        });
        show(&mut app);
        select(&mut app, "P-1");
        app
    }

    fn rec(&self, id: &str) -> ProposalRecord {
        lock(&self.store)
            .data()
            .proposals
            .iter()
            .find(|p| p.proposal.id == id)
            .cloned()
            .unwrap()
    }

    fn mrs(&self) -> Vec<MrRecord> {
        lock(&self.store).data().mrs.clone()
    }

    /// Another writer changes the store (the leader's monitor, another window).
    fn edit(&self, f: impl FnOnce(&mut MonitorFile)) {
        lock(&self.store).update(f).unwrap();
    }

    /// `SKILL` on origin's main.
    fn on_origin(&self) -> String {
        let spec = format!("main:{SKILL}");
        git_in(&self.home, &self.origin, &["show", &spec])
    }

    /// A commit on origin made elsewhere, changing `SKILL` to `text`.
    fn elsewhere(&self, text: &str) {
        let o = self.origin.to_str().unwrap();
        let (h, s) = (&self.home, &self.seed);
        git_in(h, s, &["fetch", "-q", o, "main"]);
        git_in(h, s, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        put(s, SKILL, text);
        git_in(h, s, &["commit", "-q", "-am", "elsewhere"]);
        git_in(h, s, &["push", "-q", o, "main:main"]);
    }
}

fn select(app: &mut App, id: &str) {
    let i = rows(&app.ai.mon_watch)
        .iter()
        .position(|r| match r {
            Item::Proposal(p) => p.proposal.id == id,
            Item::Override(e) => format!("OVR-{}", e.n) == id,
            _ => false,
        })
        .unwrap_or_else(|| panic!("no row {id}"));
    app.ai.monitor.as_mut().unwrap().selected = i;
}

/// A key in the view (the view's own handler, as the panel routes it).
fn key(app: &mut App, c: char) {
    let ev = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    assert!(handle_key(app, &ev));
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Runs the UI tick until the window's job ended (bounded); the result is taken as the app's
/// event loop takes it.
fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while app.ai.mon_watch.job.is_some() {
        assert!(
            Instant::now() < deadline,
            "the job did not end: {:?}",
            app.ai.mon_watch.busy()
        );
        std::thread::sleep(Duration::from_millis(10));
        poll(app, Instant::now());
    }
    app.ai.mon_watch.polled = None;
    poll(app, Instant::now());
}

fn confirm(app: &App) -> &ConfirmDialog {
    match &app.dialog.as_ref().expect("a dialog").widget {
        DialogWidget::Confirm(c) => c,
        DialogWidget::Prompt(_) => panic!("confirm dialog expected"),
    }
}

/// Chooses the button labelled `label` with the keyboard (the user's keypress and yes).
fn choose(app: &mut App, label: &str) {
    let buttons = confirm(app).buttons.clone();
    let i = buttons
        .iter()
        .position(|b| b == label)
        .unwrap_or_else(|| panic!("no {label:?} in {buttons:?}"));
    for _ in 0..8 {
        press(app, KeyCode::Left);
    }
    let selected = confirm(app).selected;
    let n = buttons.len();
    for _ in 0..(i + n - selected) % n {
        press(app, KeyCode::Right);
    }
    press(app, KeyCode::Enter);
}

/// What the open confirm dialog binds: id, hash, destination, blobs, kind.
type Bound = (String, String, Destination, BTreeMap<String, String>, ProposalKind);

/// The values the open confirm dialog binds (what a forged answer would have to repeat).
fn bound(app: &App) -> Bound {
    match &app.dialog.as_ref().expect("a dialog").action {
        DialogAction::MonitorApprove {
            id,
            hash,
            destination,
            blobs,
            kind,
        } => (id.clone(), hash.clone(), *destination, blobs.clone(), *kind),
        other => panic!("approve dialog expected, got {other:?}"),
    }
}

/// Another writer replaces P-1's edit (the store moved on under the view).
fn set_new(f: &mut MonitorFile, new: &str) {
    f.proposals[0].proposal.edits[0].new = new.into();
}

fn short_blob(text: &str) -> String {
    git_blob_oid(text.as_bytes())[..12].to_string()
}

/// `a`, the check, and the confirm dialog it opens.
fn checked(app: &mut App) {
    key(app, 'a');
    assert_eq!(
        app.ai.mon_watch.busy().map(|(p, k)| (p.to_owned(), k)),
        Some(("P-1".to_owned(), JobKind::Check))
    );
    settle(app);
    assert!(
        app.dialog.is_some(),
        "the confirm dialog opens after the check"
    );
}

// ---------------------------------------------------------------- approve (AC-M9, AC-M10)

#[test]
fn monitor_approve_lands_a_text_proposal_on_the_work_clone_origin_end_to_end() {
    let w = world(false);
    let mut app = w.app();
    assert_eq!(
        hint(&app, false),
        app.t("orch_monitor.hint_proposal"),
        "a window that can act shows the action keys"
    );
    checked(&mut app);
    // The check stored the re-validated body: hash and blob of origin's main as fetched now.
    let r = w.rec("P-1");
    assert_eq!(r.state, ProposalState::Waiting);
    assert_eq!(r.proposal.destination, Destination::Repo);
    assert_eq!(
        r.proposal.content_hash,
        mon_validate::content_hash(&r.proposal)
    );
    assert_eq!(
        r.proposal.target_blobs[SKILL],
        git_blob_oid(D1_TEXT.as_bytes())
    );
    let d = confirm(&app);
    assert_eq!(
        d.buttons,
        [
            app.t("orch_monitor.btn_approve"),
            app.t("orch_monitor.btn_to_override"),
            app.t("orch_monitor.btn_cancel"),
        ]
    );
    assert_eq!(d.selected, 2, "Cancel is selected first");
    assert!(d.message.contains(SKILL), "{}", d.message);
    assert!(d.message.contains(&short_blob(D1_TEXT)), "{}", d.message);
    assert!(
        d.message.contains(&r.proposal.content_hash[..12]),
        "{}",
        d.message
    );
    assert!(w.mrs().is_empty(), "nothing lands before the dialog's yes");

    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    assert_eq!(
        app.ai.mon_watch.busy().map(|(_, k)| k),
        Some(JobKind::Apply)
    );
    // Marked `applying` in the write that took the yes (the thread may have landed it already).
    let state = w.rec("P-1").state;
    assert!(
        matches!(state, ProposalState::Applying | ProposalState::Merged),
        "{state:?}"
    );
    settle(&mut app);
    assert_eq!(w.rec("P-1").state, ProposalState::Merged);
    assert_eq!(
        w.on_origin(),
        "dev-team skill, dated\n\nKeep the board current."
    );
    let mrs = w.mrs();
    assert_eq!(mrs.len(), 1, "{mrs:?}");
    assert_eq!((mrs[0].n, mrs[0].proposal.as_str()), (1, "P-1"));
    assert_eq!(mrs[0].phase, MrPhase::Merged);
    // The view reads the result; a merged proposal has nothing more to approve.
    assert_eq!(
        app.ai.mon_watch.file().proposals[0].state,
        ProposalState::Merged
    );
    key(&mut app, 'a');
    assert!(app.ai.mon_watch.busy().is_none() && app.dialog.is_none());
}

#[test]
fn monitor_approve_a_target_moved_after_the_dialog_goes_stale_and_approves_again() {
    let w = world(false);
    let mut app = w.app();
    checked(&mut app);
    // Origin moves on after the dialog showed the blob: the landing refuses the old yes.
    let moved = "dev-team skill\n\nKeep the board current and short.\n";
    w.elsewhere(moved);
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    settle(&mut app);
    assert_eq!(w.rec("P-1").state, ProposalState::Stale);
    assert_eq!(w.on_origin(), moved.trim_end());

    // `a` again: checked on the new base, a new dialog with the new blob, a new yes.
    select(&mut app, "P-1");
    checked(&mut app);
    assert!(
        confirm(&app).message.contains(&short_blob(moved)),
        "{}",
        confirm(&app).message
    );
    assert_eq!(
        w.rec("P-1").proposal.target_blobs[SKILL],
        git_blob_oid(moved.as_bytes())
    );
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    settle(&mut app);
    assert_eq!(w.rec("P-1").state, ProposalState::Merged);
    assert_eq!(
        w.on_origin(),
        "dev-team skill, dated\n\nKeep the board current and short."
    );
}

// ---------------------------------------------------------------- destination (AC-M12)

#[test]
fn monitor_approve_the_destination_switch_rechecks_and_changes_the_hash() {
    let w = world(true);
    let mut app = w.app();
    checked(&mut app);
    let d1 = w.rec("P-1").proposal;
    // The dialog's second button checks it on the pinned snapshot and opens the dialog again.
    let label = app.t("orch_monitor.btn_to_override");
    choose(&mut app, label);
    assert_eq!(
        app.ai.mon_watch.busy().map(|(_, k)| k),
        Some(JobKind::Check)
    );
    settle(&mut app);
    let d2 = w.rec("P-1").proposal;
    assert_eq!(d2.destination, Destination::Override);
    assert_ne!(d2.content_hash, d1.content_hash, "the switch re-hashes");
    assert_eq!(d2.content_hash, mon_validate::content_hash(&d2));
    assert_eq!(d2.target_blobs[SKILL], git_blob_oid(D2_TEXT.as_bytes()));
    let (_, hash, destination, blobs, _) = bound(&app);
    assert_eq!(hash, d2.content_hash);
    assert_eq!(destination, Destination::Override);
    assert_eq!(blobs, d2.target_blobs);
    let to_repo = app.t("orch_monitor.btn_to_repo").to_owned();
    assert!(confirm(&app).buttons.contains(&to_repo));
    press(&mut app, KeyCode::Esc);
    assert!(app.dialog.is_none());

    // `d` switches back; approve waits while the switch runs (one job at a time).
    select(&mut app, "P-1");
    key(&mut app, 'd');
    assert_eq!(
        app.ai.mon_watch.busy().map(|(_, k)| k),
        Some(JobKind::Switch)
    );
    key(&mut app, 'a');
    approve_confirmed(&mut app, "P-1", &hash, destination, &blobs);
    assert_eq!(
        app.ai.mon_watch.busy().map(|(_, k)| k),
        Some(JobKind::Switch),
        "neither the key nor an answer starts anything while the switch runs"
    );
    settle(&mut app);
    assert!(app.dialog.is_none(), "a switch opens no dialog");
    let back = w.rec("P-1");
    assert_eq!(back.state, ProposalState::Waiting);
    assert_eq!(back.proposal.destination, Destination::Repo);
    assert_eq!(back.proposal.content_hash, d1.content_hash);
    assert!(w.mrs().is_empty());
    assert!(mon_override::list(&w.fx.state).unwrap().kept.is_empty());
}

#[test]
fn monitor_approve_an_override_lands_in_the_user_overrides_and_x_removes_it() {
    let w = world(true);
    let mut app = w.app();
    checked(&mut app);
    let label = app.t("orch_monitor.btn_to_override");
    choose(&mut app, label);
    settle(&mut app);
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    settle(&mut app);
    let r = w.rec("P-1");
    assert_eq!(r.state, ProposalState::Override);
    assert!(w.mrs().is_empty(), "an override pushes nothing");
    assert_eq!(w.on_origin(), D1_TEXT.trim_end());
    let listing = mon_override::list(&w.fx.state).unwrap();
    assert_eq!(listing.kept.len(), 1, "{listing:?}");
    assert_eq!(listing.kept[0].proposal_hash, r.proposal.content_hash);
    let n = listing.kept[0].n;
    assert!(
        rows(&app.ai.mon_watch)
            .iter()
            .any(|i| matches!(i, Item::Override(e) if e.n == n)),
        "the view lists the entry"
    );

    // `x` asks first; Cancel keeps it, Remove takes it out.
    select(&mut app, &format!("OVR-{n}"));
    assert_eq!(hint(&app, false), app.t("orch_monitor.hint_override"));
    key(&mut app, 'x');
    assert_eq!(confirm(&app).selected, 1, "Cancel is selected first");
    press(&mut app, KeyCode::Enter);
    assert_eq!(mon_override::list(&w.fx.state).unwrap().kept.len(), 1);
    key(&mut app, 'x');
    let label = app.t("orch_monitor.btn_remove");
    choose(&mut app, label);
    assert!(mon_override::list(&w.fx.state).unwrap().kept.is_empty());
    assert!(
        !rows(&app.ai.mon_watch)
            .iter()
            .any(|i| matches!(i, Item::Override(_))),
        "the view reads the removal at once"
    );
}

// ---------------------------------------------------------------- reject (AC-M11)

#[test]
fn monitor_approve_the_reject_reason_reaches_the_next_draft_digest() {
    let w = world(false);
    let p2 = text_proposal("P-2", "dev-team skill, short");
    w.edit(|f| f.proposals.push(p2));
    let mut app = w.app();
    key(&mut app, 'r');
    for c in "  too broad for one skill ".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    let r = w.rec("P-1");
    assert_eq!(r.state, ProposalState::Rejected);
    assert_eq!(r.reject_reason.as_deref(), Some("too broad for one skill"));
    // An empty prompt rejects without a reason; the digest says so.
    select(&mut app, "P-2");
    key(&mut app, 'r');
    press(&mut app, KeyCode::Enter);
    assert_eq!(w.rec("P-2").state, ProposalState::Rejected);
    assert_eq!(w.rec("P-2").reject_reason, None);

    let rejections = crate::orch::mon_run::rejections(lock(&w.store).data());
    assert_eq!(
        rejections,
        [
            Rejection {
                proposal: "P-1".into(),
                reason: "too broad for one skill".into(),
            },
            Rejection {
                proposal: "P-2".into(),
                reason: "no reason given".into(),
            },
        ]
    );
    let lines = mon_digest::number_lines(&[]);
    let text = mon_digest::render(&Digest {
        scan_id: "S-2",
        stage: Stage::Draft,
        lines: &lines,
        leads: &[],
        targets: &[],
        rejections: &rejections,
    });
    assert!(text.contains("## Earlier rejections"), "{text}");
    assert!(text.contains("- P-1: too broad for one skill"), "{text}");
    assert!(text.contains("- P-2: no reason given"), "{text}");
    // A rejected proposal is decided: no second reject, no approve.
    select(&mut app, "P-1");
    key(&mut app, 'a');
    key(&mut app, 'r');
    assert!(app.dialog.is_none() && app.ai.mon_watch.busy().is_none());
}

#[test]
fn monitor_approve_a_long_reject_reason_is_capped_and_a_decided_proposal_is_kept() {
    let w = world(false);
    let mut app = w.app();
    reject_confirmed(&mut app, "P-1", &"x".repeat(REASON_MAX + 100));
    let r = w.rec("P-1");
    assert_eq!(r.state, ProposalState::Rejected);
    let kept = r.reject_reason.map(|s| s.chars().count());
    assert_eq!(kept, Some(REASON_MAX));
    w.edit(|f| f.proposals[0].state = ProposalState::Merged);
    reject_confirmed(&mut app, "P-1", "late");
    assert_eq!(
        w.rec("P-1").state,
        ProposalState::Merged,
        "a merged one stays merged"
    );
}

// ---------------------------------------------------------------- the dialog (AC-M9, SEC-M4)

#[test]
fn monitor_approve_nothing_approves_without_the_dialogs_yes() {
    let w = world(false);
    let mut app = w.app();
    let untouched = w.on_origin();
    // A proposal never checked (no hash): an answer naming it binds nothing.
    approve_confirmed(&mut app, "P-1", "", Destination::Repo, &BTreeMap::new());
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(app.ai.mon_watch.busy().is_none());

    // Esc and Cancel answer nothing.
    checked(&mut app);
    press(&mut app, KeyCode::Esc);
    checked(&mut app);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(app.ai.mon_watch.busy().is_none());

    // A forged answer with another hash, destination or blob set is refused.
    let (id, hash, destination, blobs, _) = {
        checked(&mut app);
        let b = bound(&app);
        press(&mut app, KeyCode::Esc);
        b
    };
    approve_confirmed(&mut app, &id, "0000", destination, &blobs);
    approve_confirmed(&mut app, &id, &hash, Destination::Override, &blobs);
    let mut other = blobs.clone();
    other.insert(SKILL.into(), "0".repeat(40));
    approve_confirmed(&mut app, &id, &hash, destination, &other);
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(app.ai.mon_watch.busy().is_none());

    // The stored body changed after the dialog showed it: its Approve is refused.
    checked(&mut app);
    w.edit(|f| set_new(f, "dev-team skill, swapped"));
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(app.ai.mon_watch.busy().is_none());
    assert!(w.mrs().is_empty());
    assert_eq!(w.on_origin(), untouched);
}

#[test]
fn monitor_approve_nothing_approves_while_away() {
    let w = world(false);
    let mut app = w.app();
    // The key is refused: no check runs.
    app.away.on = true;
    key(&mut app, 'a');
    assert!(app.ai.mon_watch.busy().is_none() && app.dialog.is_none());

    // Away turned on while the check runs: no dialog opens.
    app.away.on = false;
    key(&mut app, 'a');
    app.away.on = true;
    settle(&mut app);
    assert!(app.dialog.is_none(), "no confirm dialog while away");
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);

    // A dialog opened before away: its answer is refused.
    app.away.on = false;
    checked(&mut app);
    let (id, hash, destination, blobs, kind) = bound(&app);
    app.dialog = None;
    app.away.on = true;
    answer_confirm(&mut app, &id, &hash, destination, &blobs, kind, 0);
    approve_confirmed(&mut app, &id, &hash, destination, &blobs);
    assert!(app.ai.mon_watch.busy().is_none());
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(w.mrs().is_empty());
    assert_eq!(w.on_origin(), D1_TEXT.trim_end());
}

#[test]
fn monitor_approve_a_code_proposal_without_a_board_here_opens_no_dialog() {
    let w = world(false);
    // A `---` line in the new text classifies it as code (a task, never a landing).
    w.edit(|f| set_new(f, "dev-team skill\n---\nmore"));
    let mut app = w.app();
    key(&mut app, 'a');
    settle(&mut app);
    assert!(app.dialog.is_none(), "no task board here: no dialog");
    let r = w.rec("P-1");
    assert_eq!(r.proposal.kind, ProposalKind::Code);
    assert_eq!(r.state, ProposalState::Waiting);
    let p = r.proposal;
    approve_confirmed(
        &mut app,
        "P-1",
        &p.content_hash,
        p.destination,
        &p.target_blobs,
    );
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(app.ai.mon_watch.busy().is_none());
    // `d` is for text proposals only.
    select(&mut app, "P-1");
    key(&mut app, 'd');
    assert!(app.ai.mon_watch.busy().is_none());
}

// ---------------------------------------------------------------- who may act (SEC-M10)

#[test]
fn monitor_approve_a_window_without_the_runtime_store_writes_nothing() {
    let w = world(false);
    let mut app = w.fx.app();
    show(&mut app);
    select(&mut app, "P-1");
    let before = w.fx.tree();
    assert!(!can_act(&app));
    assert_eq!(hint(&app, false), app.t("orch_monitor.hint"));
    for c in ['a', 'r', 'd', 'x'] {
        key(&mut app, c);
    }
    approve_confirmed(&mut app, "P-1", "h", Destination::Repo, &BTreeMap::new());
    reject_confirmed(&mut app, "P-1", "no");
    assert!(app.dialog.is_none() && app.ai.mon_watch.busy().is_none());
    assert_eq!(
        w.fx.tree(),
        before,
        "nothing under the state folder changed"
    );
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
}

// ---------------------------------------------------------------- the approval (SEC-M4)

/// Non-test source of the crate: `(path, text)` with test modules and test files left out.
fn shipped_source() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "tests") {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&src, &mut files);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let name = f.strip_prefix(&src).unwrap().display().to_string();
        if name.ends_with("_tests.rs") || name.ends_with("plugin_fixture.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        // A file-level test module starts with an unindented `#[cfg(test)]` before `mod`.
        let lines: Vec<&str> = text.lines().collect();
        let cut = (0..lines.len())
            .find(|&i| {
                lines[i] == "#[cfg(test)]"
                    && lines[i + 1..]
                        .iter()
                        .find(|l| !l.starts_with("#["))
                        .is_some_and(|l| l.starts_with("mod ") || l.starts_with("pub mod "))
            })
            .unwrap_or(lines.len());
        out.push((name, lines[..cut].join("\n")));
    }
    out
}

fn file_of<'a>(src: &'a [(String, String)], name: &str) -> &'a str {
    &src.iter().find(|(n, _)| n == name).unwrap().1
}

#[test]
fn monitor_approve_user_approval_is_built_only_by_the_dialogs_approve_and_never_stored() {
    let src = shipped_source();
    assert!(src.iter().any(|(n, _)| n == "ai/monitor_tab.rs"));
    let mut calls = Vec::new();
    for (name, text) in &src {
        for (at, _) in text.match_indices("from_confirm_dialog(") {
            if !text[..at].ends_with("fn ") {
                calls.push((name.clone(), at));
            }
        }
    }
    assert_eq!(
        calls.len(),
        1,
        "UserApproval is built in one place: {calls:?}"
    );
    let (name, at) = &calls[0];
    assert_eq!(name, "ai/monitor_tab.rs");
    let text = file_of(&src, name);
    let start = text
        .find("pub fn approve_confirmed(")
        .expect("the dialog handler");
    let end = text[start + 1..]
        .find("\n}\n")
        .map(|e| start + 1 + e)
        .unwrap();
    assert!(
        (start..end).contains(at),
        "the one construction is inside approve_confirmed"
    );

    // Never serialized or copied: no serde or Clone on the type, and the stored, dialog and
    // runtime-model types never name it.
    let validate = file_of(&src, "orch/mon_validate.rs");
    let def = validate.find("pub struct UserApproval").unwrap();
    let attrs: Vec<&str> = validate[..def]
        .lines()
        .rev()
        .map(str::trim_start)
        .take_while(|l| l.starts_with("#[") || l.starts_with("///"))
        .collect();
    for a in attrs.iter().filter(|a| a.starts_with("#[")) {
        for bad in ["Serialize", "Deserialize", "Clone"] {
            assert!(!a.contains(bad), "UserApproval derives {bad}: {a}");
        }
    }
    for (name, text) in &src {
        for bad in [
            "Clone for UserApproval",
            "Serialize for UserApproval",
            "Deserialize<'de> for UserApproval",
        ] {
            assert!(!text.contains(bad), "{name}: {bad}");
        }
        let model = matches!(
            name.as_str(),
            "orch/mon_model.rs" | "orch/mon_store.rs" | "commands/dialog.rs"
        );
        assert!(
            !model || !text.contains("UserApproval"),
            "{name} names UserApproval: it would be stored or carried by a dialog"
        );
    }
}

// ---------------------------------------------------------------- fix round 1

/// An MR record as an earlier landing left it.
fn earlier_mr(phase: MrPhase, commit: Option<String>) -> MrRecord {
    MrRecord {
        n: 1,
        proposal: "P-0".into(),
        branch: "team-rules/1".into(),
        phase,
        gate_log: String::new(),
        commit,
    }
}

/// A notice with exactly `text` at warning level.
fn warned(app: &App, text: &str) -> bool {
    app.notices
        .iter()
        .any(|n| n.text == text && n.level == NoticeLevel::Warning)
}

#[test]
fn monitor_approve_a_landing_leaves_another_checkouts_gate_folder_alone() {
    let w = world(false);
    // A landing that ended without landing: its commit is only dropped through `Landing::left`.
    let left = "ab".repeat(20);
    w.edit(|f| f.mrs.push(earlier_mr(MrPhase::GateFailed, Some(left))));
    let mut app = w.app();
    checked(&mut app);
    // Another vr-ide's gate checkout in the shared scratch folder, running now.
    let other = w.fx.state.join("team/.vr-ide-gate-other/tree");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("running.txt"), "check in progress\n").unwrap();
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    settle(&mut app);
    assert_eq!(w.rec("P-1").state, ProposalState::Merged);
    assert!(
        other.join("running.txt").is_file(),
        "a landing never removes another checkout's gate folder"
    );
    let mrs = w.mrs();
    assert_eq!(mrs.len(), 2, "{mrs:?}");
    assert_eq!(
        mrs[0].phase,
        MrPhase::GateFailed,
        "the earlier record stays as it was"
    );
    assert_eq!((mrs[1].n, mrs[1].phase), (2, MrPhase::Merged));
}

#[test]
fn monitor_approve_an_unsettled_landing_refuses_the_approve_with_a_notice() {
    let w = world(false);
    w.edit(|f| f.mrs.push(earlier_mr(MrPhase::Pushing, None)));
    let mut app = w.app();
    checked(&mut app);
    app.notices.clear();
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    let expected = app.tf(
        "orch_monitor.landing_unsettled",
        &[("id", &"P-1"), ("n", &1)],
    );
    assert!(warned(&app, &expected), "{:?}", app.notices);
    assert!(
        app.ai.mon_watch.busy().is_none(),
        "nothing lands or settles here"
    );
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    let mrs = w.mrs();
    assert_eq!(mrs.len(), 1, "{mrs:?}");
    assert_eq!(
        mrs[0].phase,
        MrPhase::Pushing,
        "only the next start settles it"
    );
    assert_eq!(w.on_origin(), D1_TEXT.trim_end());
}

const BOARD: &str =
    "| ID | Task | Files | Status |\n|---|---|---|---|\n| X1 | t | `src/shop.rs` | queued |\n";

#[test]
fn monitor_approve_the_scan_and_the_approve_check_share_the_identifiers() {
    let w = world(false);
    let board = crate::orch::board_md::parse(BOARD).unwrap();
    let ids = mon6_identifiers(&w.fx.repo, Some(&board));
    assert_eq!(ids, ["repo", "src/shop.rs"]);
    // P-1 names a Files path of the leader view's board: the scan's validation refuses it…
    let names = "Seen next to src/shop.rs.";
    w.edit(|f| f.proposals[0].proposal.rationale = names.into());
    let p = w.rec("P-1").proposal;
    let mut base = BTreeMap::new();
    base.insert(
        SKILL.to_string(),
        BaseFile {
            text: D1_TEXT.into(),
            blob: git_blob_oid(D1_TEXT.as_bytes()),
            executable: false,
        },
    );
    let rules = vec!["F-1".to_string()];
    let ctx = ProposalContext {
        destination: Destination::Repo,
        identifiers: &ids,
        rules_findings: &rules,
    };
    let scan = mon_validate::validate_proposal(&p, &base, &ctx).err();
    assert_eq!(scan, Some(Reject::Identifier("src/shop.rs".into())));
    // …and so does `a` with the same board: no dialog, nothing stored.
    let mut app = w.app_with(Some(board), None);
    key(&mut app, 'a');
    settle(&mut app);
    assert!(
        app.dialog.is_none(),
        "the approve check refuses what the scan refused"
    );
    assert_eq!(w.rec("P-1").proposal.content_hash, "");
    // Without the board neither refuses.
    let mut plain = w.app();
    checked(&mut plain);

    // One definition, called by the scan and by the view.
    let src = shipped_source();
    let defs: Vec<&String> = src
        .iter()
        .filter(|(_, t)| t.contains("fn mon6_identifiers("))
        .map(|(n, _)| n)
        .collect();
    assert_eq!(defs, ["orch/runtime/monitor.rs"]);
    let runtime = file_of(&src, "orch/runtime/monitor.rs");
    let body = &runtime[runtime.find("fn identifiers(&self)").unwrap()..];
    let body = &body[..body.find("\n    }").unwrap()];
    assert!(body.contains("mon6_identifiers("), "{body}");
    let view = file_of(&src, "ai/monitor_tab.rs");
    assert!(view.contains("mon6_identifiers("));
    assert!(view.contains("o.monitor_identifiers()"));
    assert!(
        !view.contains("r.files"),
        "no second copy of the identifier loop"
    );
}

#[test]
fn monitor_approve_quit_stops_the_check_and_joins_the_landing() {
    // The plugin's check would run far longer than quitting may wait.
    let w = world_with(false, Some("import time\ntime.sleep(60)\n"));
    let mut app = w.app();
    checked(&mut app);
    let label = app.t("orch_monitor.btn_approve");
    choose(&mut app, label);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !w.mrs().iter().any(|m| m.phase == MrPhase::Gates) {
        assert!(Instant::now() < deadline, "no check started: {:?}", w.mrs());
        std::thread::sleep(Duration::from_millis(20));
    }
    let t0 = Instant::now();
    crate::ai::shutdown(&mut app);
    assert!(t0.elapsed() < QUIT_WAIT, "quit waited {:?}", t0.elapsed());
    assert!(app.ai.mon_watch.job.is_none(), "the job thread was joined");
    // The check's process group was killed: the landing failed its gate and pushed nothing,
    // and the gate's checkout was removed.
    assert_eq!(w.rec("P-1").state, ProposalState::GateFailed);
    assert_eq!(w.on_origin(), D1_TEXT.trim_end());
    let gates: Vec<String> = std::fs::read_dir(w.fx.state.join("team"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(".vr-ide-gate-"))
        .collect();
    assert!(gates.is_empty(), "{gates:?}");
}

#[test]
fn monitor_approve_a_code_proposal_offers_create_task_only_with_a_task_board() {
    let w = world(false);
    w.edit(|f| f.proposals[0].proposal.kind = ProposalKind::Code);
    let mut app = w.app();
    assert_eq!(hint(&app, false), app.t("orch_monitor.hint_code"));
    app.ai.monitor.as_mut().unwrap().detail = true;
    assert_eq!(hint(&app, true), app.t("orch_monitor.hint_detail_code"));
    app.ai.monitor.as_mut().unwrap().detail = false;
    // `a` is refused before any fetch or check.
    app.notices.clear();
    key(&mut app, 'a');
    assert!(app.ai.mon_watch.busy().is_none() && app.dialog.is_none());
    let dir = w.work.dir.display().to_string();
    let expected = app.tf(
        "orch_monitor.code_no_board",
        &[("id", &"P-1"), ("dir", &dir)],
    );
    assert!(warned(&app, &expected), "{:?}", app.notices);
    assert_eq!(
        w.rec("P-1").proposal.content_hash,
        "",
        "nothing was checked"
    );

    // With a task board here the footer offers the task.
    let team = w.root.join("board-team");
    std::fs::create_dir_all(team.join(".ai-dev-team")).unwrap();
    let lock = OrchestratorLock::try_acquire(&team).unwrap().unwrap();
    let app = w.app_with(None, Some(("feature".into(), Arc::new(lock))));
    assert_eq!(hint(&app, false), app.t("orch_monitor.hint_task"));
}

/// Every action of the view in `app` is refused with `why` and writes nothing.
fn refused_everywhere(w: &World, app: &mut App, why: &str) {
    assert!(!can_act(app));
    assert_eq!(hint(app, false), app.t("orch_monitor.hint"));
    let actions: [fn(&mut App); 5] = [
        |a: &mut App| key(a, 'a'),
        |a: &mut App| key(a, 'r'),
        |a: &mut App| key(a, 'd'),
        |a: &mut App| approve_confirmed(a, "P-1", "h", Destination::Repo, &BTreeMap::new()),
        |a: &mut App| reject_confirmed(a, "P-1", "no"),
    ];
    for (i, act) in actions.iter().enumerate() {
        app.notices.clear();
        act(app);
        assert!(warned(app, why), "action {i}: {:?}", app.notices);
        assert!(app.dialog.is_none() && app.ai.mon_watch.busy().is_none());
    }
    assert_eq!(w.rec("P-1").state, ProposalState::Waiting);
    assert!(w.mrs().is_empty());
}

fn runtime_paths(root: &Path, name: &str) -> Paths {
    Paths {
        run_dir: root.join(format!("{name}-run")),
        log_dir: root.join(format!("{name}-logs")),
        state_dir: root.join(format!("{name}-state")),
    }
}

#[test]
fn monitor_approve_a_viewer_window_and_a_window_on_another_folder_write_nothing() {
    let w = world(false);
    // A viewer: the fixture holds the repo's orchestrator lock, as another vr-ide would.
    let mut app = w.fx.app();
    app.orch = Runtime::for_test(runtime_paths(&w.root, "viewer"));
    app.orch.step(false, Some(&w.fx.repo), Instant::now());
    assert_eq!(app.orch.get().map(Orchestrator::role), Some(Role::Viewer));
    show(&mut app);
    select(&mut app, "P-1");
    let why = app.t("orch_monitor.act_viewer");
    refused_everywhere(&w, &mut app, why);
    app.orch.stop();

    // The team this vr-ide runs is on another folder than the view.
    let other = w.root.join("other");
    std::fs::create_dir_all(other.join(".ai-dev-team")).unwrap();
    let mut app = w.fx.app();
    app.orch = Runtime::for_test(runtime_paths(&w.root, "other"));
    app.orch.step(false, Some(&other), Instant::now());
    assert_eq!(
        app.orch.get().map(Orchestrator::role),
        Some(Role::Orchestrator)
    );
    show(&mut app);
    select(&mut app, "P-1");
    let why = app.t("orch_monitor.act_other");
    refused_everywhere(&w, &mut app, why);
    app.orch.stop();
}
